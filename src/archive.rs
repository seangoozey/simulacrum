//! Reader and verifier for versioned recovery archives.

use crate::recovery::Range;
use crate::transfer::{Geometry, RestoreTarget, copy_verified};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    path::Path,
};
use virtdisk::{Image, ImageFormat, InspectImage, ReadAt, convert_image};

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn number(text: &str) -> io::Result<u64> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(invalid("expected a decimal byte count in recovery report"));
    }
    text.parse()
        .map_err(|_| invalid("invalid byte count in recovery report"))
}

fn hash(text: &str) -> io::Result<[u8; 32]> {
    if text.len() != 64
        || !text
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(invalid("invalid logical SHA-256 in recovery report"));
    }
    let mut result = [0; 32];
    for (index, byte) in result.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .map_err(|_| invalid("invalid logical SHA-256 in recovery report"))?;
    }
    Ok(result)
}

fn line(reader: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut line = String::new();
    if reader.take(256).read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if !line.ends_with('\n') {
        return Err(invalid(
            "recovery report has an incomplete or oversized line",
        ));
    }
    line.pop();
    if line.ends_with('\r') {
        line.pop();
    }
    Ok(Some(line))
}

fn end(range: Range) -> u64 {
    range.offset + range.len
}

struct Manifest {
    format: ImageFormat,
    name: &'static str,
    size: u64,
    sector: Option<u64>,
    recovered: u64,
    digest: [u8; 32],
    missing: Vec<Range>,
    unreadable: Vec<Range>,
}

impl Manifest {
    fn read(reader: &mut impl BufRead) -> io::Result<Self> {
        if line(reader)?.as_deref() != Some("SIMULACRUM-RECOVERY\t1") {
            return Err(invalid("unsupported recovery report format or version"));
        }
        let mut fields = HashMap::with_capacity(6);
        for _ in 0..6 {
            let field =
                line(reader)?.ok_or_else(|| invalid("recovery report is missing fields"))?;
            let (key, value) = field
                .split_once('\t')
                .ok_or_else(|| invalid("invalid recovery report field"))?;
            if fields.insert(key.to_owned(), value.to_owned()).is_some() {
                return Err(invalid("duplicate recovery report field"));
            }
        }
        let get = |key| {
            fields
                .get(key)
                .map(String::as_str)
                .ok_or_else(|| invalid("recovery report is missing a required field"))
        };
        let (name, format) = match get("image")? {
            "disk.vhdx" => ("disk.vhdx", ImageFormat::Vhdx),
            "disk.raw" => ("disk.raw", ImageFormat::Raw),
            _ => return Err(invalid("unexpected image name in recovery report")),
        };
        let complete = match get("state")? {
            "complete" => true,
            "partial" => false,
            _ => return Err(invalid("unknown recovery state")),
        };
        let size = number(get("size_bytes")?)?;
        let recovered = number(get("recovered_bytes")?)?;
        let sector = match get("logical_sector_bytes")? {
            "unknown" => None,
            value => Some(number(value)?),
        };
        let digest = hash(get("logical_sha256")?)?;
        if size == 0
            || recovered > size
            || complete != (recovered == size)
            || sector.is_some_and(|value| {
                !(512..=65536).contains(&value)
                    || !value.is_power_of_two()
                    || !size.is_multiple_of(value)
            })
            || (format == ImageFormat::Vhdx && sector != Some(512))
        {
            return Err(invalid(
                "inconsistent geometry or completion status in recovery report",
            ));
        }

        let mut missing = Vec::new();
        let mut suspect = Vec::new();
        let mut unreadable = Vec::new();
        let mut missing_bytes = 0;
        while let Some(line) = line(reader)? {
            let mut fields = line.split('\t');
            let (Some(kind), Some(offset), Some(length), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                return Err(invalid("invalid recovery report range"));
            };
            let range = Range {
                offset: number(offset)?,
                len: number(length)?,
            };
            if range.len == 0
                || range.offset >= size
                || range.len > size - range.offset
                || sector.is_some_and(|sector| {
                    !range.offset.is_multiple_of(sector) || !range.len.is_multiple_of(sector)
                })
            {
                return Err(invalid("recovery report range exceeds geometry"));
            }
            match kind {
                "missing" => {
                    if missing.last().is_some_and(|last| end(*last) > range.offset) {
                        return Err(invalid("missing ranges overlap or are out of order"));
                    }
                    missing_bytes += range.len;
                    missing.push(range);
                }
                "suspect" => suspect.push(range),
                "unreadable" => unreadable.push(range),
                _ => return Err(invalid("unknown recovery report range kind")),
            }
        }
        if size - recovered != missing_bytes {
            return Err(invalid("missing ranges do not match recovered byte count"));
        }
        if unreadable.iter().copied().chain(suspect).any(|range| {
            let index = missing.partition_point(|gap| end(*gap) <= range.offset);
            missing
                .get(index)
                .is_none_or(|gap| gap.offset > range.offset || end(*gap) < end(range))
        }) {
            return Err(invalid(
                "unreadable or suspect range is not contained in missing data",
            ));
        }
        Ok(Self {
            format,
            name,
            size,
            sector,
            recovered,
            digest,
            missing,
            unreadable,
        })
    }

    fn verify(&self, image: &dyn ReadAt) -> io::Result<()> {
        let mut digest = Sha256::new();
        let mut bytes = vec![0; 256 * 1024];
        let mut offset = 0;
        let mut first_gap = 0;
        while offset < self.size {
            let count = (self.size - offset).min(bytes.len() as u64);
            let bytes = &mut bytes[..count as usize];
            image.read_exact_at(offset, bytes)?;
            digest.update(&*bytes);
            let end_offset = offset + count;
            while self
                .missing
                .get(first_gap)
                .is_some_and(|range| end(*range) <= offset)
            {
                first_gap += 1;
            }
            for gap in self.missing[first_gap..]
                .iter()
                .take_while(|gap| gap.offset < end_offset)
            {
                let from = gap.offset.max(offset) - offset;
                let until = end(*gap).min(end_offset) - offset;
                if bytes[from as usize..until as usize]
                    .iter()
                    .any(|byte| *byte != 0)
                {
                    return Err(invalid("archive contains data in a missing range"));
                }
            }
            offset = end_offset;
        }
        let actual: [u8; 32] = digest.finalize().into();
        if actual != self.digest {
            return Err(invalid("archive logical SHA-256 does not match the report"));
        }
        Ok(())
    }
}

/// A validated archive report and a handle to its standard image.
pub struct Archive {
    manifest: Manifest,
    image: Image,
    #[cfg(windows)]
    report_file: File,
    #[cfg(windows)]
    image_file: File,
}

impl Archive {
    pub fn open(directory: &Path) -> io::Result<Self> {
        let report_file = archive_file(&directory.join("recovery.tsv"))?;
        let manifest = Manifest::read(&mut BufReader::new(&report_file))?;
        let path = directory.join(manifest.name);
        #[cfg(windows)]
        let image_file = archive_file(&path)?;
        let image = Image::open(path, Some(manifest.format))?;
        if image.len() != manifest.size
            || (manifest.format == ImageFormat::Vhdx
                && image
                    .inspection()
                    .geometry
                    .logical_sector_size
                    .map(u64::from)
                    != manifest.sector)
        {
            return Err(invalid("archive image geometry does not match the report"));
        }
        Ok(Self {
            manifest,
            image,
            #[cfg(windows)]
            report_file,
            #[cfg(windows)]
            image_file,
        })
    }

    pub fn is_complete(&self) -> bool {
        self.manifest.missing.is_empty()
    }

    pub fn size(&self) -> u64 {
        self.manifest.size
    }

    pub fn recovered(&self) -> u64 {
        self.manifest.recovered
    }

    pub fn missing_ranges(&self) -> &[Range] {
        &self.manifest.missing
    }

    pub fn unreadable_ranges(&self) -> &[Range] {
        &self.manifest.unreadable
    }

    pub fn verify(&self) -> io::Result<()> {
        self.manifest.verify(&self.image)
    }

    pub fn complete_geometry(&self) -> io::Result<Geometry> {
        if !self.is_complete() {
            return Err(invalid("physical restore requires a complete archive"));
        }
        let sector = self
            .manifest
            .sector
            .ok_or_else(|| invalid("archive does not record its sector size"))?;
        Ok(Geometry {
            bytes: self.manifest.size,
            sector_bytes: sector as u32,
        })
    }

    #[cfg(windows)]
    pub fn backing_disks(&self) -> io::Result<[u32; 2]> {
        use crate::windows_disks::backing_disk;
        Ok([
            backing_disk(&self.report_file)?,
            backing_disk(&self.image_file)?,
        ])
    }

    pub fn restore_to_disk(&self, target: &mut impl RestoreTarget) -> io::Result<()> {
        let geometry = self.complete_geometry()?;
        self.verify()?;
        copy_verified(&self.image, geometry, target, Some(self.manifest.digest))
            .map_err(io::Error::other)
    }

    /// Restore a verified raw file without replacing an existing path.
    pub fn restore(&self, destination: &Path, allow_partial: bool) -> io::Result<()> {
        if !allow_partial && !self.is_complete() {
            return Err(invalid(
                "archive is partial; use --allow-partial to restore it",
            ));
        }
        if fs::symlink_metadata(destination).is_ok() {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "restore output already exists",
            ));
        }
        let parent = destination
            .parent()
            .filter(|path| !path.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        let stage = tempfile::Builder::new()
            .prefix(".simulacrum-restore-")
            .tempdir_in(parent)?;
        let raw = stage.path().join("verified.raw");
        convert_image(&self.image, &raw, ImageFormat::Raw)?;
        let copied = Image::open(&raw, Some(ImageFormat::Raw))?;
        self.manifest.verify(&copied)?;
        drop(copied);
        fs::hard_link(raw, destination)?;
        #[cfg(unix)]
        File::open(parent)?.sync_all()?;
        Ok(())
    }
}

fn archive_file(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(invalid("archive must contain ordinary files"));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}
