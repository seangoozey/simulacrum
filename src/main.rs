#[cfg(windows)]
mod disk_recovery;
mod file_recovery;
mod progress;

use std::{env, io, path::Path, process::ExitCode, time::Duration};

use simulacrum::archive::Archive;
use virtdisk::{Image, ImageFormat, compare_images, convert_image};

const USAGE: &str = "Usage:\n  simulacrum image <source.raw> <new.vhdx>\n  simulacrum restore <source.vhdx> <new.raw>\n  simulacrum verify <source.raw> <image.vhdx>\n  simulacrum recover <source.raw> <job-directory> [seconds]\n  simulacrum recover-retry <source.raw> <job-directory> [seconds]\n  simulacrum job-status <job-directory>\n  simulacrum export-job <job-directory> <new-archive-directory> [--salvage]\n  simulacrum verify-archive <archive-directory>\n  simulacrum restore-archive <archive-directory> <new.raw> [--allow-partial]\n  simulacrum disks [--identity | --usb-nvme] (Windows)\n  simulacrum identify-disk <number> <native|realtek|jmicron|sat> (Windows)\n  simulacrum watch-disks <seconds> (Windows)\n  simulacrum recover-disk <disk-number> <fingerprint> <job-directory> [seconds] (Windows)\n  simulacrum recover-disk-retry <disk-number> <fingerprint> <job-directory> [seconds] (Windows)\n  simulacrum restore-disk <archive-directory> <disk-number> <fingerprint> --overwrite-target (Windows)\n  simulacrum clone-disk <source-number> <source-fingerprint> <target-number> <target-fingerprint> --overwrite-target (Windows)\n  simulacrum clone-recover <source-number> <source-fingerprint> <target-number> <target-fingerprint> <journal-directory> --overwrite-target [seconds] (Windows)\n  simulacrum clone-recover-retry uses the same arguments";

fn run(command: &str, source: &Path, destination: &Path) -> io::Result<()> {
    match command {
        "image" => convert_image(
            &Image::open(source, Some(ImageFormat::Raw))?,
            destination,
            ImageFormat::Vhdx,
        )
        .map_err(Into::into),
        "restore" => convert_image(
            &Image::open(source, Some(ImageFormat::Vhdx))?,
            destination,
            ImageFormat::Raw,
        )
        .map_err(Into::into),
        "verify" => {
            let raw = Image::open(source, Some(ImageFormat::Raw))?;
            let image = Image::open(destination, Some(ImageFormat::Vhdx))?;
            if !compare_images(&raw, &image)? {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "raw disk and VHDX differ",
                ));
            }
            println!("Raw disk and VHDX match byte for byte.");
            Ok(())
        }
        _ => unreachable!("command was validated"),
    }
}

#[cfg(windows)]
fn watch_disks(seconds: u64) -> io::Result<()> {
    use simulacrum::windows_disks::{DiskEvents, interface_paths};
    use std::{io::Write, time::Instant};

    let events = DiskEvents::register()?;
    println!(
        "Watching {} present disk interfaces.",
        interface_paths()?.len()
    );
    io::stdout().flush()?;
    let started = Instant::now();
    let limit = Duration::from_secs(seconds);
    while let Some(event) = events.next(limit.saturating_sub(started.elapsed()))? {
        println!("{event:?}");
        io::stdout().flush()?;
        if started.elapsed() >= limit {
            break;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    #[cfg(windows)]
    if simulacrum::windows_disks::discovery_worker() {
        return ExitCode::SUCCESS;
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--version" | "-V")) {
        println!("Simulacrum {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
    }
    match args.as_slice() {
        [command, job] if command == "job-status" => {
            return recovery_exit("job-status", file_recovery::status(Path::new(job)));
        }
        [command, job, output, flags @ ..] if command == "export-job" => {
            let salvage = match flags {
                [] => false,
                [flag] if flag == "--salvage" => true,
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            };
            return recovery_exit(
                "export-job",
                file_recovery::export(Path::new(job), Path::new(output), salvage),
            );
        }
        [command, directory] if command == "verify-archive" => {
            return recovery_exit(
                "verify-archive",
                archive_command(Path::new(directory), None),
            );
        }
        [command, directory, output, rest @ ..] if command == "restore-archive" => {
            let allow_partial = match rest {
                [] => false,
                [flag] if flag == "--allow-partial" => true,
                _ => {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                }
            };
            return recovery_exit(
                "restore-archive",
                archive_command(
                    Path::new(directory),
                    Some((Path::new(output), allow_partial)),
                ),
            );
        }
        _ => {}
    }
    #[cfg(windows)]
    if let [command, seconds] = args.as_slice()
        && command == "watch-disks"
    {
        let Some(seconds) = seconds
            .to_str()
            .and_then(|value| value.parse::<u64>().ok())
            .filter(|&n| n > 0)
        else {
            eprintln!("Watch time must be a positive integer number of seconds.");
            return ExitCode::from(2);
        };
        return match watch_disks(seconds) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("simulacrum watch-disks: {error}");
                ExitCode::FAILURE
            }
        };
    }
    #[cfg(windows)]
    if let [command, rest @ ..] = args.as_slice()
        && let Some(command) = command.to_str()
    {
        match (command, rest) {
            ("disks", [option]) if option == "--usb-nvme" => {
                return recovery_exit(command, disk_recovery::print_inventory(true, true));
            }
            ("identify-disk", [number, method]) => {
                let (Some(number), Some(method)) = (
                    number.to_str().and_then(|s| s.parse::<u32>().ok()),
                    method.to_str(),
                ) else {
                    eprintln!("{USAGE}");
                    return ExitCode::from(2);
                };
                return recovery_exit(
                    command,
                    simulacrum::windows_disks::identify_disk(number, method).map(|report| {
                        println!("{report}");
                        true
                    }),
                );
            }
            ("disks", []) => {
                return recovery_exit(command, disk_recovery::print_inventory(false, false));
            }
            ("disks", [option]) if option == "--identity" => {
                return recovery_exit(command, disk_recovery::print_inventory(true, false));
            }
            ("recover-disk" | "recover-disk-retry", _) => {
                return disk_recovery::command(command, rest);
            }
            ("restore-disk", _) => return disk_recovery::restore_command(rest),
            ("clone-disk" | "clone-recover" | "clone-recover-retry", _) => {
                return disk_recovery::clone_command(command, rest);
            }
            _ => {}
        }
    }
    if let [command, source, directory, rest @ ..] = args.as_slice()
        && let Some(command @ ("recover" | "recover-retry")) = command.to_str()
    {
        let Some(duration) = recovery_duration(rest) else {
            eprintln!("Recovery time must be a positive integer number of seconds.");
            return ExitCode::from(2);
        };
        return recovery_exit(
            command,
            file_recovery::run(command, Path::new(source), Path::new(directory), duration),
        );
    }
    let [command, source, destination] = args.as_slice() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let Some(command @ ("image" | "restore" | "verify")) = command.to_str() else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    match run(command, Path::new(source), Path::new(destination)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("simulacrum {command}: {error}");
            ExitCode::FAILURE
        }
    }
}

fn archive_command(directory: &Path, restore: Option<(&Path, bool)>) -> io::Result<bool> {
    let archive = Archive::open(directory)?;
    match restore {
        Some((output, allow_partial)) => {
            archive.restore(output, allow_partial)?;
            println!("Published verified raw image at {}.", output.display());
        }
        None => archive.verify()?,
    }
    println!(
        "Archive verified. {} of {} source bytes recovered.{}",
        archive.recovered(),
        archive.size(),
        if archive.is_complete() {
            ""
        } else {
            " See recovery.tsv for missing ranges."
        }
    );
    Ok(archive.is_complete())
}

fn recovery_duration(args: &[std::ffi::OsString]) -> Option<Duration> {
    match args {
        [] => Some(300),
        [seconds] => seconds.to_str().and_then(|value| value.parse::<u64>().ok()),
        _ => None,
    }
    .filter(|&seconds| seconds > 0)
    .map(Duration::from_secs)
}

fn recovery_exit(command: &str, result: io::Result<bool>) -> ExitCode {
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(3),
        Err(error) if error.kind() == io::ErrorKind::Interrupted => {
            eprintln!("simulacrum {command}: {error}");
            ExitCode::from(3)
        }
        Err(error) => {
            eprintln!("simulacrum {command}: {error}");
            ExitCode::FAILURE
        }
    }
}
