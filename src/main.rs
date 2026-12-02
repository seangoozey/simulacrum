mod file_recovery;

use std::{env, io, path::Path, process::ExitCode, time::Duration};

use virtdisk::{Image, ImageFormat, compare_images, convert_image};

const USAGE: &str = "Usage:\n  simulacrum image <source.raw> <new.vhdx>\n  simulacrum restore <source.vhdx> <new.raw>\n  simulacrum verify <source.raw> <image.vhdx>\n  simulacrum recover <source.raw> <job-directory> [seconds]\n  simulacrum recover-retry <source.raw> <job-directory> [seconds]\n  simulacrum disks (Windows)\n  simulacrum watch-disks <seconds> (Windows)";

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
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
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
    if args.len() == 1 && args[0] == "disks" {
        return match simulacrum::windows_disks::inventory() {
            Ok(inventory) => {
                for disk in inventory.disks {
                    let model = disk.model.as_deref().unwrap_or("unknown model");
                    let identity = disk.fingerprint.map_or("unavailable", |_| "reported");
                    println!(
                        "Disk {}: {model:?}, {} bytes, {}-byte sectors, bus {}, identity {identity}",
                        disk.number, disk.bytes, disk.sector_bytes, disk.bus_type
                    );
                }
                for error in &inventory.unavailable {
                    eprintln!("Disk metadata unavailable: {error}");
                }
                if inventory.unavailable.is_empty() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(3)
                }
            }
            Err(error) => {
                eprintln!("simulacrum disks: {error}");
                ExitCode::FAILURE
            }
        };
    }
    if let [command, source, directory, rest @ ..] = args.as_slice()
        && let Some(command @ ("recover" | "recover-retry")) = command.to_str()
    {
        let seconds = match rest {
            [] => Some(300),
            [seconds] => seconds.to_str().and_then(|value| value.parse::<u64>().ok()),
            _ => None,
        };
        let Some(seconds) = seconds.filter(|&seconds| seconds > 0) else {
            eprintln!("Recovery time must be a positive integer number of seconds.");
            return ExitCode::from(2);
        };
        return match file_recovery::run(
            command,
            Path::new(source),
            Path::new(directory),
            Duration::from_secs(seconds),
        ) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::from(3),
            Err(error) => {
                eprintln!("simulacrum {command}: {error}");
                ExitCode::FAILURE
            }
        };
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
