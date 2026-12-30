use crate::{file_recovery, progress::ConsoleProgress, recovery_duration, recovery_exit};
use simulacrum::{
    archive::Archive,
    operations::{RecoveryOptions, SourceIdentity, recover_windows_disk},
    recovery::{Limits, MonitoredSource, Stop, TargetJob},
    transfer::{Geometry, MonitoredTarget, copy_direct},
    windows_disks::{RecoveryLocation, WindowsDiskSource, WindowsDiskTarget, inventory},
};
use std::{ffi::OsString, io, path::Path, process::ExitCode, time::Duration};

pub fn print_inventory(show_id: bool, usb: bool) -> io::Result<bool> {
    let inventory = if usb {
        simulacrum::windows_disks::usb_nvme_inventory()?
    } else {
        inventory()?
    };
    for disk in inventory.disks {
        let model = disk.model.as_deref().unwrap_or("unknown model");
        let identity = match disk.fingerprint {
            Some(id) if show_id => {
                let prefix = if disk.needs_usb_nvme { "usb-nvme:" } else { "" };
                format!(
                    "{prefix}{}",
                    id.iter()
                        .map(|byte| format!("{byte:02x}"))
                        .collect::<String>()
                )
            }
            Some(_) => String::from("reported"),
            None if disk.needs_usb_nvme && !usb => {
                String::from("USB check required (disks --usb-nvme for NVMe only)")
            }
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

pub fn restore_command(args: &[OsString]) -> ExitCode {
    let [archive, number, identifier, authorization] = args else {
        eprintln!(
            "Usage: restore-disk <archive-directory> <disk-number> <fingerprint> --overwrite-target"
        );
        return ExitCode::from(2);
    };
    if authorization != "--overwrite-target" {
        eprintln!("Physical restore needs explicit --overwrite-target authorization.");
        return ExitCode::from(2);
    }
    let Some(number) = number.to_str().and_then(|value| value.parse::<u32>().ok()) else {
        eprintln!("Specify a valid Windows target disk number.");
        return ExitCode::from(2);
    };
    let Some(identifier) = identifier.to_str().and_then(fingerprint) else {
        eprintln!("Specify the 64-digit target fingerprint from disks --identity.");
        return ExitCode::from(2);
    };
    recovery_exit(
        "restore-disk",
        restore(Path::new(archive), number, identifier).map(|()| true),
    )
}

fn restore(directory: &Path, number: u32, identity: [u8; 32]) -> io::Result<()> {
    let archive = Archive::open(directory)?;
    let geometry = archive.complete_geometry()?;
    let protected = archive.backing_disks()?;
    let target = WindowsDiskTarget::open(number, identity, geometry, &protected)?;
    let mut target = MonitoredTarget::new(target, Duration::from_secs(15))?;
    archive.restore_to_disk(&mut target)?;
    println!(
        "Restored, flushed and verified {} bytes on offline disk {number}.",
        geometry.bytes
    );
    Ok(())
}

type DiskSelection = (u32, [u8; 32]);

enum CloneMode<'a> {
    Direct,
    Recovery {
        directory: &'a Path,
        duration: Duration,
        retry: bool,
    },
}

fn selection(number: &OsString, identity: &OsString) -> Option<DiskSelection> {
    Some((
        number.to_str()?.parse::<u32>().ok()?,
        fingerprint(identity.to_str()?)?,
    ))
}

pub fn clone_command(command: &str, args: &[OsString]) -> ExitCode {
    let [source, source_id, target, target_id, rest @ ..] = args else {
        eprintln!("Specify source and target numbers and fingerprints from disks --identity.");
        return ExitCode::from(2);
    };
    let mode = match (command, rest) {
        ("clone-disk", [flag]) if flag == "--overwrite-target" => CloneMode::Direct,
        ("clone-recover" | "clone-recover-retry", [directory, flag, rest @ ..])
            if flag == "--overwrite-target" =>
        {
            let Some(duration) = recovery_duration(rest) else {
                eprintln!("Recovery time must be a positive integer number of seconds.");
                return ExitCode::from(2);
            };
            CloneMode::Recovery {
                directory: Path::new(directory),
                duration,
                retry: command == "clone-recover-retry",
            }
        }
        _ => {
            eprintln!(
                "Specify --overwrite-target and, for resumable cloning, a journal directory first."
            );
            return ExitCode::from(2);
        }
    };
    let (Some(source), Some(target)) = (selection(source, source_id), selection(target, target_id))
    else {
        eprintln!("Specify Windows disk numbers and 64-digit fingerprints from disks --identity.");
        return ExitCode::from(2);
    };
    recovery_exit(command, clone(source, target, mode))
}

fn clone(
    (source_number, source_id): DiskSelection,
    (target_number, target_id): DiskSelection,
    mode: CloneMode<'_>,
) -> io::Result<bool> {
    if source_number == target_number || source_id == target_id {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "choose distinct source and target disks",
        ));
    }
    let source = WindowsDiskSource::open(source_number, source_id, Duration::from_secs(10))?;
    let geometry = Geometry {
        bytes: source.disk().bytes,
        sector_bytes: source.disk().sector_bytes,
    };
    let open_target = || {
        let target = WindowsDiskTarget::open(target_number, target_id, geometry, &[source_number])?;
        MonitoredTarget::new(target, Duration::from_secs(15))
    };
    if let CloneMode::Recovery {
        directory,
        duration,
        retry,
    } = mode
    {
        let location =
            RecoveryLocation::check_excluding(directory, &[source_number, target_number])?;
        let mut job = TargetJob::open_target_checked(
            location.job_path(),
            open_target()?,
            source_id,
            target_id,
            |file| location.check_opened_file(file),
        )?;
        if retry {
            job.retry_interrupted()?;
        }
        let mut source = MonitoredSource::new(source, Duration::from_secs(5).min(duration))?;
        let limits = Limits {
            max_elapsed: duration,
            sector_bytes: u64::from(geometry.sector_bytes),
            ..Limits::default()
        };
        let report = file_recovery::run_with_progress(&mut job, &mut source, limits)?;
        if report.stop == Stop::Complete {
            job.verify_target()?;
        } else {
            eprintln!("The clone is incomplete. Keep the target offline and retain the journal.");
        }
        return Ok(file_recovery::print_report(geometry.bytes, &report));
    }
    copy_direct(
        source,
        geometry,
        &mut open_target()?,
        Duration::from_secs(5),
    )?;
    println!(
        "Cloned, flushed and verified {} bytes on offline disk {target_number}.",
        geometry.bytes
    );
    Ok(true)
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
    let Some(identifier) =
        identifier
            .to_str()
            .and_then(|text| match text.strip_prefix("usb-nvme:") {
                Some(hex) => fingerprint(hex).map(SourceIdentity::UsbNvme),
                None => fingerprint(text).map(SourceIdentity::Descriptor),
            })
    else {
        eprintln!("Use the original source fingerprint from disks --identity or disks --usb-nvme.");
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
    identity: SourceIdentity,
    directory: &Path,
    max_elapsed: Duration,
    retry: bool,
) -> io::Result<bool> {
    let options = RecoveryOptions {
        duration: max_elapsed,
        retry_interrupted: retry,
    };
    let mut console = ConsoleProgress::new();
    let report = recover_windows_disk(number, identity, directory, options, |progress| {
        console.observe(progress)
    })?;
    Ok(file_recovery::print_report(report.total_bytes(), &report))
}
