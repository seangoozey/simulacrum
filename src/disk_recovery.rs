use crate::{file_recovery, recovery_duration, recovery_exit};
use simulacrum::{
    recovery::{FileJob, Limits},
    windows_disks::{RecoveryLocation, WindowsDiskSource, inventory},
};
use std::{ffi::OsString, io, path::Path, process::ExitCode, time::Duration};

pub fn print_inventory(show_id: bool) -> io::Result<bool> {
    let inventory = inventory()?;
    for disk in inventory.disks {
        let model = disk.model.as_deref().unwrap_or("unknown model");
        let identity = match disk.fingerprint {
            Some(id) if show_id => id.iter().map(|byte| format!("{byte:02x}")).collect(),
            Some(_) => String::from("reported"),
            None => String::from("unavailable"),
        };
        println!(
            "Disk {}: {model:?}, {} bytes, {}-byte sectors, bus {}, identity {identity}",
            disk.number, disk.bytes, disk.sector_bytes, disk.bus_type
        );
    }
    for error in &inventory.unavailable {
        eprintln!("Disk metadata unavailable: {error}");
    }
    Ok(inventory.unavailable.is_empty())
}

fn fingerprint(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let mut id = [0u8; 32];
    for (index, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).ok()?;
    }
    Some(id)
}

pub fn command(command: &str, args: &[OsString]) -> ExitCode {
    let [number, identifier, job, rest @ ..] = args else {
        eprintln!("Usage: {command} <disk-number> <fingerprint> <job-directory> [seconds]");
        return ExitCode::from(2);
    };
    let Some(number) = number.to_str().and_then(|value| value.parse::<u32>().ok()) else {
        eprintln!("Specify a valid Windows disk number.");
        return ExitCode::from(2);
    };
    let Some(identifier) = identifier.to_str().and_then(fingerprint) else {
        eprintln!("Specify the 64-digit fingerprint from disks --identity.");
        return ExitCode::from(2);
    };
    let Some(duration) = recovery_duration(rest) else {
        eprintln!("Recovery time must be a positive integer number of seconds.");
        return ExitCode::from(2);
    };
    recovery_exit(
        command,
        run(
            number,
            identifier,
            Path::new(job),
            duration,
            command == "recover-disk-retry",
        ),
    )
}

fn run(
    number: u32,
    identity: [u8; 32],
    directory: &Path,
    max_elapsed: Duration,
    retry: bool,
) -> io::Result<bool> {
    let source = WindowsDiskSource::open(number, identity, Duration::from_secs(10))?;
    let location = RecoveryLocation::check(directory, source.disk().number)?;
    let mut job = FileJob::open_checked(
        location.job_path(),
        source.disk().bytes,
        u64::from(source.disk().sector_bytes),
        identity,
        |file| location.check_opened_file(file),
    )?;
    let limits = Limits {
        max_elapsed,
        sector_bytes: u64::from(source.disk().sector_bytes),
        ..Limits::default()
    };
    file_recovery::execute(&mut job, source, limits, retry)
}
