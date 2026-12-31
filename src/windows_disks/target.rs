use super::{
    discovery::operation_inventory, invalid, notifications::DiskRemoval, probe,
    source::disk_attributes,
};
use crate::{
    deadline::Worker,
    transfer::{Geometry, RestoreTarget},
};
use std::{
    ffi::OsString,
    fs::{File, OpenOptions},
    io::{self, Read},
    os::windows::{
        ffi::OsStringExt,
        fs::{FileExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::PathBuf,
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_FLAG_WRITE_THROUGH},
    System::{
        Ioctl::{DISK_ATTRIBUTE_OFFLINE, DISK_ATTRIBUTE_READ_ONLY},
        SystemInformation::GetSystemDirectoryW,
        Threading::CREATE_NO_WINDOW,
    },
};

const ALIGN: usize = 65536;
const MAX_TRANSFER: usize = 1024 * 1024;

/// A destination bound to an explicitly selected offline disk.
pub struct WindowsDiskTarget {
    removal: DiskRemoval,
    file: File,
    geometry: Geometry,
    scratch: Vec<u8>,
}

impl WindowsDiskTarget {
    pub fn open(
        number: u32,
        fingerprint: [u8; 32],
        geometry: Geometry,
        protected: &[u32],
    ) -> io::Result<Self> {
        if protected.contains(&number) {
            return Err(invalid("target disk contains the restore source"));
        }
        let mut worker = Worker::new("target open", Duration::from_secs(20), move |()| {
            Self::open_from_inventory(number, fingerprint, geometry)
        })?;
        worker.call(())?
    }

    fn open_from_inventory(
        number: u32,
        fingerprint: [u8; 32],
        geometry: Geometry,
    ) -> io::Result<Self> {
        let current = operation_inventory()?;
        if !current.unavailable.is_empty()
            || current
                .disks
                .iter()
                .filter(|disk| disk.number == number)
                .count()
                != 1
            || !current.disks.iter().any(|disk| {
                disk.number == number
                    && disk.fingerprint == Some(fingerprint)
                    && geometry.bytes == disk.bytes
                    && geometry.sector_bytes == disk.sector_bytes
            })
        {
            return Err(invalid("target identity or geometry cannot be confirmed"));
        }
        Self::open_checked(number, Some(fingerprint), geometry)
    }

    fn open_checked(
        number: u32,
        fingerprint: Option<[u8; 32]>,
        geometry: Geometry,
    ) -> io::Result<Self> {
        require_non_system_offline_disk(number)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_NO_BUFFERING | FILE_FLAG_WRITE_THROUGH)
            .open(format!(r"\\.\PhysicalDrive{number}"))?;
        let opened = probe(&file)?;
        if opened.number != number
            || fingerprint.is_some_and(|id| opened.fingerprint != Some(id))
            || geometry.bytes != opened.bytes
            || geometry.sector_bytes != opened.sector_bytes
        {
            return Err(invalid("target identity changed while opening"));
        }
        require_offline_writable(&file)?;
        Ok(Self {
            removal: DiskRemoval::register(&file)?,
            file,
            geometry,
            scratch: Vec::new(),
        })
    }

    fn check_range(&self, offset: u64, len: usize) -> io::Result<()> {
        let sector = u64::from(self.geometry.sector_bytes);
        if len == 0
            || len > MAX_TRANSFER
            || !offset.is_multiple_of(sector)
            || !(len as u64).is_multiple_of(sector)
            || offset > self.geometry.bytes
            || len as u64 > self.geometry.bytes - offset
        {
            return Err(invalid("target I/O exceeds disk geometry or alignment"));
        }
        Ok(())
    }
}

fn require_offline_writable(file: &File) -> io::Result<()> {
    let attributes = disk_attributes(file)?;
    if attributes & DISK_ATTRIBUTE_OFFLINE == 0 || attributes & DISK_ATTRIBUTE_READ_ONLY != 0 {
        return Err(invalid(
            "target must remain offline and writable in Windows",
        ));
    }
    Ok(())
}

fn require_non_system_offline_disk(number: u32) -> io::Result<()> {
    let mut path = [0u16; 4096];
    // SAFETY: the output has space for the specified UTF-16 count.
    let size = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    if size == 0 || size >= path.len() {
        return Err(invalid("Windows system directory could not be resolved"));
    }
    let powershell = PathBuf::from(OsString::from_wide(&path[..size]))
        .join(r"WindowsPowerShell\v1.0\powershell.exe");
    // Only a parsed numeric disk number is interpolated. Require explicit
    // false values for boot/system state, including when the provider fails.
    let check = format!(
        r#"$ErrorActionPreference='Stop'; $disk=@(Storage\Get-Disk -Number {number});
        if ($disk.Count -eq 1 -and $disk[0].Number -eq {number} -and
            $disk[0].IsBoot -eq $false -and $disk[0].IsSystem -eq $false -and
            $disk[0].BootFromDisk -eq $false -and $disk[0].IsClustered -eq $false -and
            $disk[0].IsOffline -eq $true -and $disk[0].IsReadOnly -eq $false) {{
            'simulacrum-target-ready'
        }} else {{ exit 1 }}"#
    );
    let mut child = Command::new(powershell)
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &check,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait()? {
            Some(status) if status.success() => {
                let mut output = String::new();
                child
                    .stdout
                    .take()
                    .ok_or_else(|| invalid("target check output missing"))?
                    .take(256)
                    .read_to_string(&mut output)?;
                if output.trim() == "simulacrum-target-ready" {
                    return Ok(());
                }
                return Err(invalid("target role check had an unexpected result"));
            }
            Some(_) => {
                return Err(invalid(
                    "Windows could not confirm an offline, writable, non-system target",
                ));
            }
            None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
            None => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "target role check exceeded its deadline",
                ));
            }
        }
    }
}

fn aligned_buffer(scratch: &mut Vec<u8>, len: usize) -> &mut [u8] {
    scratch.resize(len + ALIGN - 1, 0);
    let start = scratch.as_ptr().align_offset(ALIGN);
    &mut scratch[start..start + len]
}

impl RestoreTarget for WindowsDiskTarget {
    fn removal_signal(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        Some(self.removal.signal())
    }

    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn write_exact_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.check_range(offset, bytes.len())?;
        require_offline_writable(&self.file)?;
        let aligned = aligned_buffer(&mut self.scratch, bytes.len());
        aligned.copy_from_slice(bytes);
        if self.file.seek_write(aligned, offset)? != bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "target returned a short write",
            ));
        }
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.sync_all()
    }

    fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        self.check_range(offset, bytes.len())?;
        let aligned = aligned_buffer(&mut self.scratch, bytes.len());
        if self.file.seek_read(aligned, offset)? != bytes.len() {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "target returned a short read",
            ));
        }
        bytes.copy_from_slice(aligned);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        archive::Archive,
        transfer::{MonitoredTarget, copy_direct},
        windows_disks::WindowsDiskSource,
    };

    fn fixture_target(number: u32, geometry: Geometry, protected: &[u32]) -> WindowsDiskTarget {
        use windows_sys::Win32::Storage::FileSystem::{BusTypeFileBackedVirtual, BusTypeVirtual};
        assert!(!protected.contains(&number));
        let devices = crate::windows_disks::inventory().unwrap();
        let disk = devices
            .disks
            .iter()
            .find(|disk| disk.number == number)
            .unwrap();
        assert!([BusTypeFileBackedVirtual, BusTypeVirtual].contains(&(disk.bus_type as i32)));
        let mut target = match disk.fingerprint {
            Some(fingerprint) => WindowsDiskTarget::open(number, fingerprint, geometry, protected),
            None => WindowsDiskTarget::open_checked(number, None, geometry),
        }
        .unwrap();
        assert!(
            WindowsDiskSource::open_read_only(number).is_err(),
            "target must be exclusive"
        );
        let mut first = [0; 512];
        target.read_exact_at(0, &mut first).unwrap();
        assert_eq!(first, [0; 512], "disposable fixture should start blank");
        target
    }

    #[test]
    #[ignore = "requires a disposable offline VHDX target on an isolated runner"]
    fn restore_to_disposable_vhdx_target() {
        let number = std::env::var("SIMULACRUM_TEST_TARGET_NUMBER")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let directory = PathBuf::from(std::env::var_os("SIMULACRUM_TEST_TARGET_ARCHIVE").unwrap());
        let archive = Archive::open(&directory).unwrap();
        let geometry = archive.complete_geometry().unwrap();
        assert_eq!(
            geometry,
            Geometry {
                bytes: 3 * 1024 * 1024,
                sector_bytes: 512
            }
        );
        let protected = archive.backing_disks().unwrap();
        let target = fixture_target(number, geometry, &protected);
        let mut target = MonitoredTarget::new(target, Duration::from_secs(15)).unwrap();
        archive.restore_to_disk(&mut target).unwrap();
        let mut first = [0; 512];
        target.read_exact_at(0, &mut first).unwrap();
        assert_eq!(&first[510..], &[0x55, 0xaa]);
    }

    #[test]
    #[ignore = "requires two disposable VHDX disks on an isolated runner"]
    fn clone_between_disposable_vhdx_disks() {
        use windows_sys::Win32::Storage::FileSystem::{BusTypeFileBackedVirtual, BusTypeVirtual};
        let source_number = std::env::var("SIMULACRUM_TEST_CLONE_SOURCE_NUMBER")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let target_number = std::env::var("SIMULACRUM_TEST_TARGET_NUMBER")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let source = WindowsDiskSource::open_read_only(source_number).unwrap();
        assert!(
            [BusTypeFileBackedVirtual, BusTypeVirtual].contains(&(source.disk().bus_type as i32))
        );
        source.check_offline_or_read_only().unwrap();
        let geometry = Geometry {
            bytes: 3 * 1024 * 1024,
            sector_bytes: 512,
        };
        assert_eq!(source.disk().bytes, geometry.bytes);
        assert_eq!(source.disk().sector_bytes, geometry.sector_bytes);
        let target = fixture_target(target_number, geometry, &[source_number]);
        let mut target = MonitoredTarget::new(target, Duration::from_secs(15)).unwrap();
        copy_direct(source, geometry, &mut target, Duration::from_secs(5)).unwrap();
        let mut first = [0; 512];
        target.read_exact_at(0, &mut first).unwrap();
        assert_eq!(&first[510..], &[0x55, 0xaa]);
    }

    #[test]
    #[ignore = "requires two disposable VHDX disks on an isolated runner"]
    fn resume_clone_between_disposable_vhdx_disks() {
        use crate::recovery::{Limits, ReadFailure, Source, Stop, TargetJob, recover};
        struct Interrupted(WindowsDiskSource);
        impl Source for Interrupted {
            fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), ReadFailure> {
                if offset == 1024 * 1024 {
                    return Err(ReadFailure::Unavailable(io::ErrorKind::NotConnected.into()));
                }
                self.0.read(offset, bytes)
            }
        }
        let number = |name| std::env::var(name).unwrap().parse::<u32>().unwrap();
        let source_number = number("SIMULACRUM_TEST_CLONE_SOURCE_NUMBER");
        let target_number = number("SIMULACRUM_TEST_TARGET_NUMBER");
        let geometry = Geometry {
            bytes: 3 * 1024 * 1024,
            sector_bytes: 512,
        };
        let scratch = tempfile::tempdir().unwrap();
        let location = crate::windows_disks::RecoveryLocation::check_excluding(
            &scratch.path().join("job"),
            &[source_number, target_number],
        )
        .unwrap();
        let open = |target| {
            TargetJob::open_target_checked(location.job_path(), target, [4; 32], [5; 32], |file| {
                location.check_opened_file(file)
            })
            .unwrap()
        };
        {
            let source = WindowsDiskSource::open_read_only(source_number).unwrap();
            source.check_offline_or_read_only().unwrap();
            let mut job = open(fixture_target(target_number, geometry, &[source_number]));
            let report = recover(&mut job, &mut Interrupted(source), Limits::default()).unwrap();
            assert_eq!(report.recovered_bytes, 1024 * 1024);
            assert_eq!(report.stop, Stop::Unavailable(io::ErrorKind::NotConnected));
        }
        // This disk was already selected and verified as a disposable virtual
        // disk above. No number is reused or retargeted in the test harness.
        let target = WindowsDiskTarget::open_checked(target_number, None, geometry).unwrap();
        let mut job = open(target);
        let mut source = WindowsDiskSource::open_read_only(source_number).unwrap();
        let incomplete = recover(&mut job, &mut source, Limits::default()).unwrap();
        assert_eq!(incomplete.recovered_bytes, 2 * 1024 * 1024);
        assert_eq!(incomplete.suspect.len(), 1);
        job.retry_interrupted().unwrap();
        assert_eq!(
            recover(&mut job, &mut source, Limits::default())
                .unwrap()
                .stop,
            Stop::Complete
        );
        job.verify_target().unwrap();
    }
}
