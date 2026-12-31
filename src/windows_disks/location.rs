use super::{control, discovery::operation_inventory, invalid, u32_at};
use crate::deadline::Worker;
use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::{ffi::OsStringExt, fs::OpenOptionsExt, io::AsRawHandle},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, BusTypeAta, BusTypeNvme, BusTypeSas, BusTypeSata, BusTypeScsi,
        BusTypeUsb, FILE_FLAG_BACKUP_SEMANTICS, FILE_SHARE_READ, FILE_SHARE_WRITE,
        GetFileInformationByHandle, GetFinalPathNameByHandleW,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, VOLUME_NAME_GUID,
    },
    System::Ioctl::{DISK_EXTENT, VOLUME_DISK_EXTENTS},
};

const STORAGE_TIMEOUT: Duration = Duration::from_secs(15);
static STORAGE_CHECK: Mutex<()> = Mutex::new(());

// Only read-only checks belong here. A driver can finish after cancellation.
// Hold the guard inside the worker until the actual check has returned.
fn bounded<T: Send + 'static, F: FnOnce() -> io::Result<T> + Send + 'static>(
    gate: &'static Mutex<()>,
    timeout: Duration,
    check: F,
) -> io::Result<T> {
    Worker::new("storage validation", timeout, move |request: F| {
        let _guard = gate.try_lock().map_err(|_| {
            io::Error::new(
                io::ErrorKind::WouldBlock,
                "Another storage check is still pending",
            )
        })?;
        request()
    })?
    .call(check)?
}

/// A job path on a directly attached, independently resolved destination.
/// Keep the directory handle alive while creating or opening the job.
pub struct RecoveryLocation {
    directory: Arc<File>,
    job: PathBuf,
    volume: Vec<u16>,
    volume_file: Arc<File>,
    destination: u32,
}

impl RecoveryLocation {
    pub fn check(job: &Path, source_disk: u32) -> io::Result<Self> {
        Self::check_excluding(job, &[source_disk])
    }

    pub fn check_excluding(job: &Path, excluded: &[u32]) -> io::Result<Self> {
        let job = job.to_owned();
        let excluded = excluded.to_owned();
        bounded(&STORAGE_CHECK, STORAGE_TIMEOUT, move || {
            Self::resolve(&job, &excluded)
        })
    }

    fn resolve(job: &Path, excluded: &[u32]) -> io::Result<Self> {
        // Resolve ordinary relative paths before inspecting the final component.
        let job = std::path::absolute(job)?;
        let (anchor, child) = match fs::symlink_metadata(&job) {
            Ok(metadata) if metadata.is_dir() && !is_reparse(&metadata) => (job.as_path(), None),
            Ok(_) => return Err(invalid("recovery job must be an ordinary directory")),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                let parent = job
                    .parent()
                    .ok_or_else(|| invalid("job needs an existing parent"))?;
                let child = job
                    .file_name()
                    .ok_or_else(|| invalid("job needs a directory name"))?;
                (parent, Some(child))
            }
            Err(error) => return Err(error),
        };
        let directory = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(anchor)?;
        if !directory.metadata()?.is_dir() {
            return Err(invalid("recovery job parent must be a directory"));
        }
        let path = guid_path(&directory)?;
        let volume = volume_prefix(&path)?.to_vec();
        let volume_name = OsString::from_wide(&volume);
        let volume_file = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(volume_name)?;
        let destination = single_extent_disk(&volume_file)?;
        if excluded.contains(&destination) {
            if excluded.len() != 1 {
                return Err(invalid(
                    "clone journal must be on a disk separate from source and target",
                ));
            }
            return Err(invalid("recovery job is on the source disk"));
        }
        let inventory = operation_inventory()?;
        let mut matching = inventory
            .disks
            .iter()
            .filter(|disk| disk.number == destination);
        let disk = matching
            .next()
            .ok_or_else(|| invalid("recovery destination disk is unavailable"))?;
        if matching.next().is_some() || !direct_bus(disk.bus_type) {
            return Err(invalid(
                "recovery destination must be on a directly attached disk",
            ));
        }
        let mut job = PathBuf::from(OsString::from_wide(&path));
        if let Some(child) = child {
            job.push(child);
        }
        Ok(Self {
            directory: Arc::new(directory),
            job,
            volume,
            volume_file: Arc::new(volume_file),
            destination,
        })
    }

    pub fn job_path(&self) -> &Path {
        &self.job
    }

    pub fn check_opened_file(&self, file: &File) -> io::Result<()> {
        // Duplicate the live handle, never reopen a potentially replaced path.
        let file = file.try_clone()?;
        let directory = self.directory.clone();
        let volume_file = self.volume_file.clone();
        let volume = self.volume.clone();
        let destination = self.destination;
        bounded(&STORAGE_CHECK, STORAGE_TIMEOUT, move || {
            let metadata = file.metadata()?;
            if !metadata.is_file() || is_reparse(&metadata) {
                return Err(invalid("recovery output must be a regular file"));
            }
            let mut details = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: the file handle and writable details structure stay live.
            if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut details) } == 0 {
                return Err(io::Error::last_os_error());
            }
            if details.nNumberOfLinks != 1 {
                return Err(invalid("recovery job files must not have other hard links"));
            }
            let expected = guid_path(&directory)?;
            let path = guid_path(&file)?;
            if volume_prefix(&expected)? != volume
                || volume_prefix(&path)? != volume
                || single_extent_disk(&volume_file)? != destination
            {
                return Err(invalid("recovery output volume changed"));
            }
            Ok(())
        })
    }
}

pub(crate) fn is_reparse(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

pub(crate) fn backing_disk(file: &File) -> io::Result<u32> {
    let file = file.try_clone()?;
    bounded(&STORAGE_CHECK, STORAGE_TIMEOUT, move || {
        resolve_backing_disk(&file)
    })
}

fn resolve_backing_disk(file: &File) -> io::Result<u32> {
    let path = guid_path(file)?;
    let volume = OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(OsString::from_wide(volume_prefix(&path)?))?;
    let number = single_extent_disk(&volume)?;
    let current = operation_inventory()?;
    let mut matches = current.disks.iter().filter(|disk| disk.number == number);
    let Some(disk) = matches.next() else {
        return Err(invalid("archive backing disk could not be resolved"));
    };
    if matches.next().is_some() || !direct_bus(disk.bus_type) {
        return Err(invalid(
            "archive must be stored on one directly attached disk",
        ));
    }
    Ok(number)
}

fn guid_path(file: &File) -> io::Result<Vec<u16>> {
    let mut buffer = vec![0u16; 32_768];
    // SAFETY: output holds the specified number of UTF-16 code units and
    // the synchronous file handle stays open throughout the call.
    let len = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            VOLUME_NAME_GUID,
        )
    } as usize;
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    if len >= buffer.len() {
        return Err(invalid("destination path is too long"));
    }
    buffer.truncate(len);
    Ok(buffer)
}

fn volume_prefix(path: &[u16]) -> io::Result<&[u16]> {
    let start = r"\\?\Volume{".encode_utf16().collect::<Vec<_>>();
    const GUID_LENGTH: usize = 36;
    let brace = start.len() + GUID_LENGTH;
    if !path.starts_with(&start)
        || path.get(brace..brace + 2) != Some(&[u16::from(b'}'), u16::from(b'\\')])
    {
        return Err(invalid(
            "recovery destination is not a local volume GUID path",
        ));
    }
    Ok(&path[..=brace])
}

fn single_extent_disk(volume: &File) -> io::Result<u32> {
    // Large enough to distinguish single and multi-extent volumes in ordinary
    // configurations. A larger or partial result also fails closed.
    let mut extents = [0; 4096];
    let count = control(
        volume,
        IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
        &[],
        &mut extents,
    )?;
    parse_single_extent(&extents[..count])
}

fn parse_single_extent(extents: &[u8]) -> io::Result<u32> {
    let count = u32_at(
        extents,
        offset_of!(VOLUME_DISK_EXTENTS, NumberOfDiskExtents),
    )?;
    let start = offset_of!(VOLUME_DISK_EXTENTS, Extents);
    if count != 1 || extents.len() < start + size_of::<DISK_EXTENT>() {
        return Err(invalid(
            "recovery destination must have one physical disk extent",
        ));
    }
    u32_at(extents, start + offset_of!(DISK_EXTENT, DiskNumber))
}

#[allow(non_upper_case_globals)]
fn direct_bus(bus: u32) -> bool {
    matches!(
        bus as i32,
        BusTypeAta | BusTypeNvme | BusTypeSas | BusTypeSata | BusTypeScsi | BusTypeUsb
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stalled_storage_check_cannot_publish_or_overlap_a_retry() {
        use std::{sync::mpsc, thread, time::Instant};
        static GATE: Mutex<()> = Mutex::new(());
        let (started, ready) = mpsc::channel();
        let (release, blocked) = mpsc::channel();
        let first = thread::spawn(move || {
            bounded(&GATE, Duration::from_millis(500), move || {
                started.send(()).unwrap();
                blocked.recv_timeout(Duration::from_secs(10)).unwrap();
                Ok(17)
            })
        });
        ready.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(
            first.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        let retry = || bounded(&GATE, Duration::from_secs(2), || Ok(42));
        assert_eq!(retry().unwrap_err().kind(), io::ErrorKind::WouldBlock);
        release.send(()).unwrap();
        let start = Instant::now();
        while GATE.try_lock().is_err() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(retry().unwrap(), 42);
    }

    #[test]
    fn refuses_multi_extent_and_truncated_storage_responses() {
        let mut bytes = [0; size_of::<VOLUME_DISK_EXTENTS>()];
        bytes[..4].copy_from_slice(&1u32.to_le_bytes());
        let offset = offset_of!(VOLUME_DISK_EXTENTS, Extents) + offset_of!(DISK_EXTENT, DiskNumber);
        bytes[offset..offset + 4].copy_from_slice(&123u32.to_le_bytes());
        assert_eq!(parse_single_extent(&bytes).unwrap(), 123);
        assert!(parse_single_extent(&bytes[..offset]).is_err());
        bytes[..4].copy_from_slice(&2u32.to_le_bytes());
        assert!(parse_single_extent(&bytes).is_err());
    }

    #[test]
    fn resolves_local_path_and_refuses_matching_source_disk() {
        let scratch = tempfile::tempdir().unwrap();
        let file = OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(scratch.path())
            .unwrap();
        let path = guid_path(&file).unwrap();
        let volume = OpenOptions::new()
            .access_mode(0)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(OsString::from_wide(volume_prefix(&path).unwrap()))
            .unwrap();
        let disk = single_extent_disk(&volume).unwrap();
        let job = scratch.path().join("uncreated");
        let error = RecoveryLocation::check(&job, disk)
            .err()
            .expect("same disk rejected");
        assert!(error.to_string().contains("source disk"), "{error}");
        assert!(!job.exists());
    }
}
