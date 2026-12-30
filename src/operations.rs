//! High-level recovery workflows shared by the CLI and desktop.

use crate::recovery::{
    FileJob, Limits, MonitoredSource, Progress, ReadFailure, RecoveryPhase, Report, Source,
    recover_with_progress,
};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom},
    ops::ControlFlow,
    path::Path,
    time::{Duration, Instant},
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
    mut observe: impl FnMut(Progress) -> ControlFlow<()>,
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
    let started = Instant::now();
    let mut hash = Sha256::new();
    let mut hashed = 0;
    {
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut progress = preparation(RecoveryPhase::HashSource, size, started, &mut observe);
        loop {
            progress(hashed, 0)?;
            let count = match file.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => count,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            };
            hash.update(&buffer[..count]);
            hashed += count as u64;
        }
    }
    if hashed != size {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "source file length changed while hashing",
        ));
    }
    let mut verify = preparation(RecoveryPhase::VerifyOutput, size, started, &mut observe);
    verify(0, 0)?;
    let mut job = FileJob::open_checked_observed(
        directory,
        size,
        limits.sector_bytes,
        hash.finalize().into(),
        |_| Ok(()),
        verify,
    )?;
    execute(
        &mut job,
        RawFile(file),
        limits,
        options.retry_interrupted,
        observe,
    )
}

#[cfg(windows)]
#[derive(Clone, Copy)]
pub enum SourceIdentity {
    Descriptor([u8; 32]),
    UsbNvme([u8; 32]),
}

#[cfg(windows)]
impl From<[u8; 32]> for SourceIdentity {
    fn from(value: [u8; 32]) -> Self {
        Self::Descriptor(value)
    }
}

#[cfg(windows)]
pub fn recover_windows_disk(
    number: u32,
    identity: impl Into<SourceIdentity>,
    directory: &Path,
    options: RecoveryOptions,
    mut observe: impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    use crate::windows_disks::{RecoveryLocation, WindowsDiskSource};
    let started = Instant::now();
    let (source, fingerprint) = match identity.into() {
        SourceIdentity::Descriptor(id) => (
            WindowsDiskSource::open(number, id, Duration::from_secs(10))?,
            id,
        ),
        SourceIdentity::UsbNvme(id) => (WindowsDiskSource::open_usb_nvme(number, id)?, id),
    };
    let location = RecoveryLocation::check(directory, source.disk().number)?;
    let sector_bytes = u64::from(source.disk().sector_bytes);
    let mut verify = preparation(
        RecoveryPhase::VerifyOutput,
        source.disk().bytes,
        started,
        &mut observe,
    );
    verify(0, 0)?;
    let mut job = FileJob::open_checked_observed(
        location.job_path(),
        source.disk().bytes,
        sector_bytes,
        fingerprint,
        |file| location.check_opened_file(file),
        verify,
    )?;
    let limits = Limits {
        max_elapsed: options.duration,
        sector_bytes,
        ..Limits::default()
    };
    execute(&mut job, source, limits, options.retry_interrupted, observe)
}

fn preparation(
    phase: RecoveryPhase,
    total_bytes: u64,
    started: Instant,
    observe: &mut impl FnMut(Progress) -> ControlFlow<()>,
) -> impl FnMut(u64, u64) -> io::Result<()> {
    move |next_offset, recovered_bytes| {
        if observe(Progress {
            phase,
            next_offset,
            recovered_bytes,
            total_bytes,
            elapsed: started.elapsed(),
        })
        .is_break()
        {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "paused during source or checkpoint validation",
            ));
        }
        Ok(())
    }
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
