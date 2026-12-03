//! High-level recovery workflows shared by the CLI and desktop.

use crate::recovery::{
    FileJob, Limits, MonitoredSource, Progress, ReadFailure, Report, Source, recover_with_progress,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::Path,
    time::Duration,
};

#[derive(Clone, Copy)]
pub struct RecoveryOptions {
    pub duration: Duration,
    pub retry_interrupted: bool,
}

struct RawFile(File);

impl Source for RawFile {
    fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
        self.0
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.0.read_exact(buffer))
            .map_err(ReadFailure::Unavailable)
    }
}

pub fn recover_raw_file(
    source: &Path,
    directory: &Path,
    options: RecoveryOptions,
    observe: impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    if !fs::metadata(source)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source must be a regular file",
        ));
    }
    let mut open = OpenOptions::new();
    open.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        open.share_mode(FILE_SHARE_READ);
    }
    let mut file = open.open(source)?;
    file.try_lock_shared().map_err(io::Error::from)?;
    let size = file.metadata()?.len();
    let limits = Limits {
        max_elapsed: options.duration,
        ..Limits::default()
    };
    if size == 0 || !size.is_multiple_of(limits.sector_bytes) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source length must be a nonzero multiple of 512 bytes",
        ));
    }
    let mut identity = Sha256::new();
    io::copy(&mut file, &mut identity)?;
    let mut job = FileJob::open(directory, size, identity.finalize().into())?;
    execute(
        &mut job,
        RawFile(file),
        limits,
        options.retry_interrupted,
        observe,
    )
}

#[cfg(windows)]
pub fn recover_windows_disk(
    number: u32,
    fingerprint: [u8; 32],
    directory: &Path,
    options: RecoveryOptions,
    observe: impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    use crate::windows_disks::{RecoveryLocation, WindowsDiskSource};
    let source = WindowsDiskSource::open(number, fingerprint, Duration::from_secs(10))?;
    let location = RecoveryLocation::check(directory, source.disk().number)?;
    let sector_bytes = u64::from(source.disk().sector_bytes);
    let mut job = FileJob::open_checked(
        location.job_path(),
        source.disk().bytes,
        sector_bytes,
        fingerprint,
        |file| location.check_opened_file(file),
    )?;
    let limits = Limits {
        max_elapsed: options.duration,
        sector_bytes,
        ..Limits::default()
    };
    execute(&mut job, source, limits, options.retry_interrupted, observe)
}

fn execute(
    job: &mut FileJob,
    source: impl Source + Send + 'static,
    limits: Limits,
    retry: bool,
    observe: impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    if retry {
        job.retry_interrupted()?;
    }
    let mut source = MonitoredSource::new(source, Duration::from_secs(5).min(limits.max_elapsed))?;
    recover_with_progress(job, &mut source, limits, observe)
}
