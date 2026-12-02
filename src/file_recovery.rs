use sha2::{Digest, Sha256};
use simulacrum::recovery::{
    FileJob, JournalJob, Limits, MonitoredSource, ReadFailure, RecoveryOutput, Report, Source,
    Stop, recover_with_progress,
};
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
    let report = run_with_progress(job, &mut source, limits)?;
    Ok(print_report(size, &report))
}

pub fn run_with_progress(
    job: &mut JournalJob<impl RecoveryOutput>,
    source: &mut impl Source,
    limits: Limits,
) -> io::Result<Report> {
    let mut console = ConsoleProgress::new();
    recover_with_progress(job, source, limits, |progress| console.observe(progress))
}

pub fn status(directory: &Path) -> io::Result<bool> {
    let job = FileJob::snapshot(directory)?;
    Ok(print_report(job.size(), job.report()))
}

pub fn export(directory: &Path, output: &Path) -> io::Result<bool> {
    let job = FileJob::snapshot(directory)?;
    let image = job.export(output)?;
    println!(
        "Published {image} with recovery.tsv in {}.",
        output.display()
    );
    Ok(print_report(job.size(), job.report()))
}

pub fn print_report(size: u64, report: &Report) -> bool {
    println!(
        "Recovered {} of {size} bytes ({:?}).",
        report.recovered_bytes, report.stop
    );
    for (label, ranges) in [
        ("Missing", &report.missing),
        ("Unreadable on last sector attempt", &report.unreadable),
        ("Suspect after interruption", &report.suspect),
    ] {
        for range in ranges {
            println!(
                "{label}: offset {}, length {} bytes",
                range.offset, range.len
            );
        }
    }
    report.stop == Stop::Complete
}
use crate::progress::ConsoleProgress;
