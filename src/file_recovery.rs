use sha2::{Digest, Sha256};
use simulacrum::recovery::{FileJob, Limits, MonitoredSource, ReadFailure, Source, Stop, recover};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

struct RawFile(File);

impl Source for RawFile {
    fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
        self.0
            .seek(SeekFrom::Start(offset))
            .and_then(|_| self.0.read_exact(buffer))
            .map_err(ReadFailure::Unavailable)
    }
}

pub fn run(
    command: &str,
    source: &Path,
    directory: &Path,
    max_elapsed: Duration,
) -> io::Result<bool> {
    if !fs::metadata(source)?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source must be a regular file",
        ));
    }
    let mut file = File::open(source)?;
    file.try_lock_shared().map_err(io::Error::from)?;
    let size = file.metadata()?.len();
    let limits = Limits {
        max_elapsed,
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
    execute(&mut job, RawFile(file), limits, command == "recover-retry")
}

pub fn execute(
    job: &mut FileJob,
    source: impl Source + Send + 'static,
    limits: Limits,
    retry: bool,
) -> io::Result<bool> {
    let size = job.size();
    if retry {
        job.retry_interrupted()?;
    }
    let mut source = MonitoredSource::new(source, Duration::from_secs(5).min(limits.max_elapsed))?;
    let report = recover(job, &mut source, limits)?;
    println!(
        "Recovered {} of {size} bytes ({:?}).",
        report.recovered_bytes, report.stop
    );
    for (label, ranges) in [
        ("Missing", report.missing),
        ("Unreadable this run", report.unreadable),
        ("Suspect after interruption", report.suspect),
    ] {
        for range in ranges {
            println!(
                "{label}: offset {}, length {} bytes",
                range.offset, range.len
            );
        }
    }
    Ok(report.stop == Stop::Complete)
}
