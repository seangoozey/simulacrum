use std::{env, io, path::Path, process::ExitCode};

use virtdisk::{Image, ImageFormat, compare_images, convert_image};

const USAGE: &str = "Usage:\n  simulacrum image <source.raw> <new.vhdx>\n  simulacrum restore <source.vhdx> <new.raw>\n  simulacrum verify <source.raw> <image.vhdx>";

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

fn main() -> ExitCode {
    let args: Vec<_> = env::args_os().skip(1).collect();
    if args.len() == 1 && matches!(args[0].to_str(), Some("--help" | "-h")) {
        println!("{USAGE}");
        return ExitCode::SUCCESS;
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
