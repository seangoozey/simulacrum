use crate::progress::ConsoleProgress;
use simulacrum::{
    operations::{RecoveryOptions, recover_raw_file},
    recovery::{
        FileJob, JournalJob, Limits, RecoveryOutput, Report, Source, Stop, recover_with_progress,
    },
};
use std::{io, path::Path, time::Duration};

pub fn run(
    command: &str,
    source: &Path,
    directory: &Path,
    max_elapsed: Duration,
) -> io::Result<bool> {
    let options = RecoveryOptions {
        duration: max_elapsed,
        retry_interrupted: command == "recover-retry",
    };
    let mut console = ConsoleProgress::new();
    let report = recover_raw_file(source, directory, options, |progress| {
        console.observe(progress)
    })?;
    Ok(print_report(report.total_bytes(), &report))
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

pub fn export(directory: &Path, output: &Path, salvage: bool) -> io::Result<bool> {
    let job = if salvage {
        FileJob::salvage_snapshot(directory)?
    } else {
        FileJob::snapshot(directory)?
    };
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
        (
            "Output failed checkpoint verification",
            &report.damaged_output,
        ),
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
