use super::{
    Disk, control, discovery::operation_inventory, invalid, notifications::DiskRemoval, probe,
};
use crate::{
    deadline::Worker,
    recovery::{ReadFailure, Source},
};
use std::{
    fs::{File, OpenOptions},
    io,
    mem::{offset_of, size_of},
    os::windows::fs::{FileExt, OpenOptionsExt},
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{ERROR_CRC, ERROR_READ_FAULT, ERROR_SECTOR_NOT_FOUND, ERROR_WRITE_PROTECT},
    Storage::FileSystem::{FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, FILE_SHARE_WRITE},
    System::Ioctl::{
        DISK_ATTRIBUTE_OFFLINE, DISK_ATTRIBUTE_READ_ONLY, GET_DISK_ATTRIBUTES,
        IOCTL_DISK_GET_DISK_ATTRIBUTES, IOCTL_DISK_IS_WRITABLE,
    },
};

const MAX_READ: usize = 64 * 1024 * 1024;
const BUFFER_ALIGNMENT: usize = 64 * 1024;

/// A source handle opened with read access only. The identity is confirmed
/// on the opened handle. A caller must still make sure the source is stable
/// and use a deadline and journal when reading sectors.
pub struct WindowsDiskSource {
    removal: DiskRemoval,
    device: File,
    info: Disk,
    buffer: Vec<u8>,
}

impl WindowsDiskSource {
    pub fn open_usb_nvme(number: u32, fingerprint: [u8; 32]) -> io::Result<Self> {
        // Reject stalled companions before any USB pass-through. Only the
        // subsequent controller and namespace check can authorize this source.
        let current = operation_inventory()?;
        let mut matches = current.disks.iter().filter(|disk| disk.number == number);
        if !matches.next().is_some_and(|disk| disk.needs_usb_nvme) || matches.next().is_some() {
            return Err(invalid("USB NVMe source missing or ambiguous"));
        }
        super::identify::open_usb_nvme(number, fingerprint)
    }

    pub(super) fn from_verified_usb(
        device: File,
        removal: DiskRemoval,
        info: Disk,
    ) -> io::Result<Self> {
        let source = Self {
            device,
            removal,
            info,
            buffer: Vec::new(),
        };
        source.check_offline_or_read_only()?;
        Ok(source)
    }

    /// Open a currently present disk with the fingerprint selected by the
    /// operator. The fingerprint is descriptor evidence, not proof of global
    /// uniqueness. Refuse an incomplete inventory or ambiguous selection.
    pub fn open(number: u32, fingerprint: [u8; 32], timeout: Duration) -> io::Result<Self> {
        let mut worker = Worker::new("source open", timeout, move |()| {
            Self::open_from_inventory(number, fingerprint)
        })?;
        worker.call(())?
    }

    fn open_from_inventory(number: u32, fingerprint: [u8; 32]) -> io::Result<Self> {
        let current = operation_inventory()?;
        if !current.unavailable.is_empty()
            || current
                .disks
                .iter()
                .filter(|disk| disk.number == number)
                .count()
                != 1
            || !current
                .disks
                .iter()
                .any(|disk| disk.number == number && disk.fingerprint == Some(fingerprint))
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "selected disk was missing or its identity was ambiguous",
            ));
        }
        let source = Self::open_read_only(number)?;
        if source.info.fingerprint != Some(fingerprint) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "disk identity changed while opening",
            ));
        }
        source.check_offline_or_read_only()?;
        Ok(source)
    }

    pub(super) fn open_read_only(number: u32) -> io::Result<Self> {
        let device = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_NO_BUFFERING)
            .open(format!(r"\\.\PhysicalDrive{number}"))?;
        let info = probe(&device)?;
        if info.number != number {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "opened disk number differs",
            ));
        }
        Ok(Self {
            removal: DiskRemoval::register(&device)?,
            device,
            info,
            buffer: Vec::new(),
        })
    }

    pub fn disk(&self) -> &Disk {
        &self.info
    }

    pub(super) fn check_offline_or_read_only(&self) -> io::Result<()> {
        let flags = disk_attributes(&self.device)?;
        if flags & (DISK_ATTRIBUTE_OFFLINE | DISK_ATTRIBUTE_READ_ONLY) != 0 {
            return Ok(());
        }
        // An attachment can enforce write protection without setting the
        // persistent disk attributes, as read-only VHDX mounts do.
        match control(&self.device, IOCTL_DISK_IS_WRITABLE, &[], &mut []) {
            Err(error) if error.raw_os_error() == Some(ERROR_WRITE_PROTECT as i32) => Ok(()),
            Err(error) => Err(error),
            Ok(_) => Err(invalid(
                "source disk must be offline or read-only in Windows",
            )),
        }
    }
}

pub(super) fn disk_attributes(device: &File) -> io::Result<u64> {
    let mut attributes = [0; size_of::<GET_DISK_ATTRIBUTES>()];
    let count = control(device, IOCTL_DISK_GET_DISK_ATTRIBUTES, &[], &mut attributes)?;
    let start = offset_of!(GET_DISK_ATTRIBUTES, Attributes);
    let raw = attributes[..count]
        .get(start..start + 8)
        .ok_or_else(|| invalid("short disk attributes response"))?;
    Ok(u64::from_le_bytes(
        raw.try_into().expect("eight-byte attributes"),
    ))
}

fn classify(error: io::Error) -> ReadFailure {
    match error.raw_os_error().map(|code| code as u32) {
        Some(ERROR_CRC | ERROR_SECTOR_NOT_FOUND | ERROR_READ_FAULT) => ReadFailure::Media,
        _ => ReadFailure::Unavailable(error),
    }
}

impl Source for WindowsDiskSource {
    fn removal_signal(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        Some(self.removal.signal())
    }

    fn read(&mut self, offset: u64, output: &mut [u8]) -> Result<(), ReadFailure> {
        let len = output.len() as u64;
        let sector = u64::from(self.info.sector_bytes);
        if output.is_empty()
            || output.len() > MAX_READ
            || !offset.is_multiple_of(sector)
            || !len.is_multiple_of(sector)
            || offset > self.info.bytes
            || len > self.info.bytes - offset
        {
            return Err(ReadFailure::Unavailable(io::Error::new(
                io::ErrorKind::InvalidInput,
                "read exceeds disk geometry or alignment",
            )));
        }

        // Windows requires unbuffered offsets, lengths, and buffer addresses
        // to be aligned. Keep the aligned bounce buffer owned by this source.
        self.buffer.resize(output.len() + BUFFER_ALIGNMENT - 1, 0);
        let start = self.buffer.as_ptr().align_offset(BUFFER_ALIGNMENT);
        let buffer = &mut self.buffer[start..start + output.len()];
        let count = self.device.seek_read(buffer, offset).map_err(classify)?;
        if count != output.len() {
            return Err(ReadFailure::Unavailable(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "device returned a short disk read",
            )));
        }
        output.copy_from_slice(buffer);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recovery::MonitoredSource;

    #[test]
    #[ignore = "requires a mounted read-only VHDX fixture on an isolated test host"]
    fn mounted_source_observes_removal() {
        use crate::recovery::{FileJob, Limits, Range, Stop, recover, recover_with_progress};
        use std::{ops::ControlFlow, path::PathBuf, sync::atomic::Ordering, thread, time::Instant};
        const BLOCK: u64 = 1024 * 1024;
        let fixture = include_bytes!("../../tests/fixtures/bench-fat12.raw");
        let number = std::env::var("SIMULACRUM_TEST_VHDX_NUMBER")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let open_fixture = |number| {
            let source = WindowsDiskSource::open_read_only(number).unwrap();
            assert_eq!(source.disk().bytes, 3 * BLOCK);
            assert_eq!(source.disk().sector_bytes, 512);
            source.check_offline_or_read_only().unwrap();
            source
        };
        let source = open_fixture(number);
        let fingerprint = source.disk().fingerprint;
        // Only this isolated fixture may rely on the harness remounting the
        // same image when the virtual adapter supplies no serial number.
        let id = fingerprint.unwrap_or([0; 32]);
        let signal = source.removal_signal().unwrap();
        let ready = PathBuf::from(std::env::var_os("SIMULACRUM_TEST_REMOVAL_READY").unwrap());
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("job");
        let limits = Limits {
            block_bytes: BLOCK,
            ..Limits::default()
        };
        let mut job = FileJob::open(&path, 3 * BLOCK, id).unwrap();
        let mut reader = MonitoredSource::new(source, Duration::from_secs(5)).unwrap();
        let stopped = recover_with_progress(&mut job, &mut reader, limits, |progress| {
            if progress.next_offset == BLOCK {
                std::fs::write(&ready, b"ready").unwrap();
                let deadline = Instant::now() + Duration::from_secs(20);
                while !signal.load(Ordering::Acquire) {
                    assert!(Instant::now() < deadline, "no removal notification");
                    thread::sleep(Duration::from_millis(25));
                }
            }
            ControlFlow::Continue(())
        })
        .unwrap();
        assert_eq!(stopped.stop, Stop::Unavailable(io::ErrorKind::NotConnected));
        assert_eq!(stopped.recovered_bytes, BLOCK);
        drop(reader);
        drop(job);

        let returned = ready.with_extension("returned");
        let deadline = Instant::now() + Duration::from_secs(45);
        while !returned.exists() {
            assert!(Instant::now() < deadline, "fixture was not remounted");
            thread::sleep(Duration::from_millis(25));
        }
        let current = std::fs::read_to_string(returned)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let source = open_fixture(current);
        assert_eq!(source.disk().fingerprint, fingerprint);
        let mut reader = MonitoredSource::new(source, Duration::from_secs(5)).unwrap();
        let mut job = FileJob::open(&path, 3 * BLOCK, id).unwrap();
        let resumed = recover(&mut job, &mut reader, limits).unwrap();
        assert_eq!(resumed.stop, Stop::Incomplete);
        assert_eq!(resumed.recovered_bytes, 2 * BLOCK);
        assert_eq!(
            resumed.suspect,
            [Range {
                offset: BLOCK,
                len: BLOCK
            }]
        );
        job.retry_interrupted().unwrap();
        assert_eq!(
            recover(&mut job, &mut reader, limits).unwrap().stop,
            Stop::Complete
        );
        drop(job);
        assert!(std::fs::read(path.join("recovered.raw")).unwrap() == fixture.as_slice());
    }

    #[test]
    fn classifies_known_media_errors_and_disconnects_separately() {
        use windows_sys::Win32::Foundation::{ERROR_DEVICE_NOT_CONNECTED, ERROR_NOT_READY};
        for media in [ERROR_CRC, ERROR_SECTOR_NOT_FOUND, ERROR_READ_FAULT] {
            assert!(matches!(
                classify(io::Error::from_raw_os_error(media as i32)),
                ReadFailure::Media
            ));
        }
        for unavailable in [ERROR_DEVICE_NOT_CONNECTED, ERROR_NOT_READY] {
            assert!(matches!(
                classify(io::Error::from_raw_os_error(unavailable as i32)),
                ReadFailure::Unavailable(_)
            ));
        }
    }

    #[test]
    #[ignore = "requires a mounted read-only VHDX fixture on an isolated test host"]
    fn read_externally_mounted_fixture() {
        use crate::recovery::{FileJob, Limits, Stop, recover};
        use crate::windows_disks::RecoveryLocation;
        let number = std::env::var("SIMULACRUM_TEST_VHDX_NUMBER")
            .unwrap()
            .parse::<u32>()
            .unwrap();
        let fixture = include_bytes!("../../tests/fixtures/bench-fat12.raw");
        let source = WindowsDiskSource::open_read_only(number).unwrap();
        assert_eq!(source.disk().bytes, fixture.len() as u64);
        assert_eq!(source.disk().sector_bytes, 512);
        source.check_offline_or_read_only().unwrap();
        let identity = source.disk().fingerprint;
        let source = match identity {
            Some(identity) => {
                WindowsDiskSource::open(number, identity, Duration::from_secs(10)).unwrap()
            }
            None => source, // The test runner independently selected its own disposable VHDX.
        };
        let identity = identity.unwrap_or([0; 32]);
        let scratch = tempfile::tempdir().unwrap();
        let directory = scratch.path().join("job");
        let location = RecoveryLocation::check(&directory, number).unwrap();
        let mut job = FileJob::open_checked(
            location.job_path(),
            fixture.len() as u64,
            512,
            identity,
            |file| location.check_opened_file(file),
        )
        .unwrap();
        let mut source = MonitoredSource::new(source, Duration::from_secs(5)).unwrap();
        assert_eq!(
            recover(&mut job, &mut source, Limits::default())
                .unwrap()
                .stop,
            Stop::Complete
        );
        drop(job);
        let actual = std::fs::read(directory.join("recovered.raw")).unwrap();
        assert!(actual == fixture.as_slice());
    }
}
