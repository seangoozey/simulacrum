use super::{Range, Report, Stop, staging::publish_new_directory};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{self, BufWriter, Read, Seek, SeekFrom, Write},
    path::Path,
    sync::Mutex,
};
use virtdisk::{ImageFormat, ReadAt, convert_image, hash_image};

/// A read-only view of all verified, committed bytes in a recovery job.
pub struct JobSnapshot {
    _journal_lock: File,
    output: Mutex<File>,
    size: u64,
    sector: Option<u64>,
    saved: BTreeMap<u64, Range>,
    report: Report,
}

impl JobSnapshot {
    pub(super) fn new(
        journal: File,
        output: File,
        size: u64,
        sector: Option<u64>,
        saved: BTreeMap<u64, Range>,
        report: Report,
    ) -> Self {
        Self {
            _journal_lock: journal,
            output: Mutex::new(output),
            size,
            sector,
            saved,
            report,
        }
    }

    pub fn report(&self) -> &Report {
        &self.report
    }

    pub fn into_report(self) -> Report {
        self.report
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    /// Export a standard image and a separate versioned recovery report.
    /// Only the published image and its report together form an archive.
    pub fn export(&self, directory: &Path) -> io::Result<&'static str> {
        let (name, format) = match self.sector {
            Some(512) => ("disk.vhdx", ImageFormat::Vhdx),
            _ => ("disk.raw", ImageFormat::Raw),
        };
        publish_new_directory(directory, ".simulacrum-archive-", |staged| {
            let hash = hash_image(self)?;
            let report = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(staged.join("recovery.tsv"))?;
            let mut writer = BufWriter::new(report);
            self.write_report(&mut writer, name, hash)?;
            writer.flush()?;
            writer.get_ref().sync_all()?;
            drop(writer);
            #[cfg(unix)]
            {
                File::open(staged)?.sync_all()?;
                let parent = staged
                    .parent()
                    .filter(|path| !path.as_os_str().is_empty())
                    .unwrap_or_else(|| Path::new("."));
                File::open(parent)?.sync_all()?;
            }
            convert_image(self, staged.join(name), format).map_err(Into::into)
        })?;
        Ok(name)
    }

    fn write_report(&self, writer: &mut impl Write, name: &str, hash: [u8; 32]) -> io::Result<()> {
        let state = if self.report.stop == Stop::Complete {
            "complete"
        } else {
            "partial"
        };
        let sector = self
            .sector
            .map_or_else(|| String::from("unknown"), |value| value.to_string());
        writeln!(writer, "SIMULACRUM-RECOVERY\t1")?;
        writeln!(writer, "image\t{name}")?;
        writeln!(writer, "state\t{state}")?;
        writeln!(writer, "size_bytes\t{}", self.size)?;
        writeln!(writer, "logical_sector_bytes\t{sector}")?;
        writeln!(writer, "recovered_bytes\t{}", self.report.recovered_bytes)?;
        write!(writer, "logical_sha256\t")?;
        for byte in hash {
            write!(writer, "{byte:02x}")?;
        }
        writeln!(writer)?;
        for (kind, ranges) in [
            ("missing", &self.report.missing),
            ("unreadable", &self.report.unreadable),
            ("suspect", &self.report.suspect),
        ] {
            for range in ranges {
                writeln!(writer, "{kind}\t{}\t{}", range.offset, range.len)?;
            }
        }
        Ok(())
    }
}

impl ReadAt for JobSnapshot {
    fn len(&self) -> u64 {
        self.size
    }

    fn read_exact_at(&self, offset: u64, bytes: &mut [u8]) -> virtdisk::io::Result<()> {
        let end = offset
            .checked_add(bytes.len() as u64)
            .filter(|end| *end <= self.size)
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "archive read exceeds job size",
                )
            })?;
        bytes.fill(0);
        let first = self
            .saved
            .range(..=offset)
            .next_back()
            .map_or(offset, |(&start, _)| start);
        let mut output = self
            .output
            .lock()
            .map_err(|_| io::Error::other("recovery output lock failed"))?;
        for range in self.saved.range(first..end).map(|(_, range)| range) {
            let start = offset.max(range.offset);
            let until = end.min(range.end());
            if start < until {
                output.seek(SeekFrom::Start(start))?;
                output
                    .read_exact(&mut bytes[(start - offset) as usize..(until - offset) as usize])?;
            }
        }
        Ok(())
    }
}
