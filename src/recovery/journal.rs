use super::{Range, Report, Stop, gaps};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

const MAGIC: &[u8; 8] = b"SIMRES01";
const HEADER: usize = 80;
const RECORD: usize = 81;
const BEGIN: u8 = 1;
const SAVED: u8 = 2;
const FINISHED: u8 = 3;
const SUSPECT: u8 = 4;
const CLEAR_SUSPECT: u8 = 5;
const DEFER: u8 = 6;

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().expect("fixed-width field"))
}

/// Stores a raw working image and a checked append-only range journal.
pub struct FileJob {
    journal: File,
    output: File,
    size: u64,
    saved: BTreeMap<u64, Range>,
    suspect: BTreeMap<u64, Range>,
    deferred: BTreeMap<u64, Range>,
    pending: Option<Range>,
    journal_failed: bool,
}

impl FileJob {
    /// The job directory must reside on healthy storage and belong to this job.
    /// Identity is supplied by the source adapter and must be stable on resume.
    pub fn open(directory: &Path, size: u64, identity: [u8; 32]) -> io::Result<Self> {
        Self::open_checked(directory, size, identity, |_| Ok(()))
    }

    /// Check each opened handle before initialization, replay, or payload writes.
    pub fn open_checked(
        directory: &Path,
        size: u64,
        identity: [u8; 32],
        check: impl Fn(&File) -> io::Result<()>,
    ) -> io::Result<Self> {
        if size == 0 {
            return Err(invalid("empty recovery source"));
        }
        let creating = match fs::create_dir(directory) {
            Ok(()) => true,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
            Err(error) => return Err(error),
        };
        if !fs::symlink_metadata(directory)?.file_type().is_dir() {
            return Err(invalid("recovery job requires a regular directory"));
        }
        let open = |name: &str| {
            let path = directory.join(name);
            if !creating && !fs::symlink_metadata(&path)?.file_type().is_file() {
                return Err(invalid("recovery job requires regular files"));
            }
            OpenOptions::new()
                .read(true)
                .write(true)
                .create_new(creating)
                .open(path)
        };
        let journal = open("ranges.log")?;
        check(&journal)?;
        journal.try_lock().map_err(io::Error::from)?;
        let output = open("recovered.raw")?;
        check(&output)?;
        output.try_lock().map_err(io::Error::from)?;
        let mut job = Self {
            journal,
            output,
            size,
            saved: BTreeMap::new(),
            suspect: BTreeMap::new(),
            deferred: BTreeMap::new(),
            pending: None,
            journal_failed: false,
        };
        let mut header = [0; HEADER];
        header[..8].copy_from_slice(MAGIC);
        header[8..16].copy_from_slice(&size.to_le_bytes());
        header[16..48].copy_from_slice(&identity);
        let checksum = digest(&header[..48]);
        header[48..].copy_from_slice(&checksum);
        if creating {
            job.output.set_len(size)?;
            job.output.sync_all()?;
            job.journal.write_all(&header)?;
            job.journal.sync_all()?;
        } else {
            let mut actual = [0; HEADER];
            job.journal.read_exact(&mut actual)?;
            if actual != header || job.output.metadata()?.len() != size {
                return Err(invalid("recovery job identity, size, or header changed"));
            }
            job.replay()?;
        }
        Ok(job)
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub(super) fn aligned_to(&self, sector: u64) -> bool {
        self.saved
            .values()
            .chain(self.suspect.values())
            .chain(self.deferred.values())
            .chain(self.pending.iter())
            .all(|range| range.offset.is_multiple_of(sector) && range.len.is_multiple_of(sector))
    }

    fn check_defer(&self, range: Range) -> io::Result<()> {
        if !self
            .pending
            .is_some_and(|pending| pending.offset == range.offset && pending.len <= range.len)
            || range.len > self.size - range.offset
            || Self::overlaps(&self.deferred, range)
            || Self::overlaps(&self.saved, range)
            || Self::overlaps(&self.suspect, range)
        {
            return Err(invalid("invalid deferred sweep range"));
        }
        Ok(())
    }

    fn overlaps(map: &BTreeMap<u64, Range>, range: Range) -> bool {
        map.range(..range.end())
            .next_back()
            .is_some_and(|(_, existing)| existing.end() > range.offset)
    }

    fn check_begin(&self, range: Range) -> io::Result<()> {
        if self.pending.is_some()
            || range.len == 0
            || range.len > 64 * 1024 * 1024
            || range.offset > self.size
            || range.len > self.size - range.offset
            || Self::overlaps(&self.saved, range)
            || Self::overlaps(&self.suspect, range)
        {
            return Err(invalid("invalid or overlapping recovery attempt"));
        }
        Ok(())
    }

    fn replay(&mut self) -> io::Result<()> {
        let total = self.journal.metadata()?.len();
        let mut position = HEADER as u64;
        let mut record = [0; RECORD];
        let mut buffer = Vec::new();
        while total - position >= RECORD as u64 {
            self.journal.read_exact(&mut record)?;
            if digest(&record[..49]) != record[49..] {
                if total - position < 2 * RECORD as u64 {
                    break;
                }
                return Err(invalid("corruption inside recovery journal"));
            }
            let range = Range {
                offset: read_u64(&record[1..9]),
                len: read_u64(&record[9..17]),
            };
            match record[0] {
                BEGIN => {
                    self.check_begin(range)?;
                    self.pending = Some(range);
                }
                SAVED if self.pending == Some(range) => {
                    buffer.resize(range.len as usize, 0);
                    self.output.seek(SeekFrom::Start(range.offset))?;
                    self.output.read_exact(&mut buffer)?;
                    if digest(&buffer) != record[17..49] {
                        return Err(invalid("checkpoint does not match recovered output"));
                    }
                    self.saved.insert(range.offset, range);
                    self.pending = None;
                }
                FINISHED if self.pending == Some(range) => self.pending = None,
                DEFER => {
                    self.check_defer(range)?;
                    self.deferred.insert(range.offset, range);
                    self.pending = None;
                }
                SUSPECT if self.pending == Some(range) => {
                    self.pending = None;
                    self.suspect.insert(range.offset, range);
                }
                CLEAR_SUSPECT
                    if self.pending.is_none() && range == (Range { offset: 0, len: 0 }) =>
                {
                    self.suspect.clear();
                }
                _ => return Err(invalid("invalid recovery journal state transition")),
            }
            position += RECORD as u64;
        }
        if position != total {
            self.journal.set_len(position)?;
            self.journal.sync_all()?;
        }
        self.journal.seek(SeekFrom::Start(position))?;
        Ok(())
    }

    fn append(&mut self, kind: u8, range: Range, data_hash: [u8; 32]) -> io::Result<()> {
        if self.journal_failed {
            return Err(io::Error::other(
                "reopen the recovery job after a journal write failure",
            ));
        }
        let mut record = [0; RECORD];
        record[0] = kind;
        record[1..9].copy_from_slice(&range.offset.to_le_bytes());
        record[9..17].copy_from_slice(&range.len.to_le_bytes());
        record[17..49].copy_from_slice(&data_hash);
        let checksum = digest(&record[..49]);
        record[49..].copy_from_slice(&checksum);
        let result = self
            .journal
            .write_all(&record)
            .and_then(|()| self.journal.sync_all());
        self.journal_failed = result.is_err();
        result
    }

    pub(super) fn begin(&mut self, range: Range) -> io::Result<()> {
        self.check_begin(range)?;
        self.append(BEGIN, range, [0; 32])?;
        self.pending = Some(range);
        Ok(())
    }

    pub(super) fn save(&mut self, range: Range, bytes: &[u8]) -> io::Result<()> {
        if self.pending != Some(range) || range.len != bytes.len() as u64 {
            return Err(invalid("output does not match pending range"));
        }
        self.output.seek(SeekFrom::Start(range.offset))?;
        self.output.write_all(bytes)?;
        self.output.sync_data()?;
        self.append(SAVED, range, digest(bytes))?;
        self.saved.insert(range.offset, range);
        self.pending = None;
        Ok(())
    }

    pub(super) fn finish_attempt(&mut self) -> io::Result<()> {
        let range = self.pending.ok_or_else(|| invalid("no pending read"))?;
        self.append(FINISHED, range, [0; 32])?;
        self.pending = None;
        Ok(())
    }

    pub(super) fn defer(&mut self, range: Range) -> io::Result<()> {
        self.check_defer(range)?;
        self.append(DEFER, range, [0; 32])?;
        self.deferred.insert(range.offset, range);
        self.pending = None;
        Ok(())
    }

    pub(super) fn quarantine_interrupted(&mut self) -> io::Result<()> {
        if let Some(range) = self.pending {
            self.append(SUSPECT, range, [0; 32])?;
            self.suspect.insert(range.offset, range);
            self.pending = None;
        }
        Ok(())
    }

    /// Explicitly allow ranges that were in flight during an interruption.
    pub fn retry_interrupted(&mut self) -> io::Result<()> {
        self.quarantine_interrupted()?;
        if !self.suspect.is_empty() {
            self.append(CLEAR_SUSPECT, Range { offset: 0, len: 0 }, [0; 32])?;
            self.suspect.clear();
        }
        Ok(())
    }

    pub(super) fn eligible(&self) -> Vec<Range> {
        gaps(
            self.size,
            self.saved.values().chain(self.suspect.values()).copied(),
        )
    }

    pub(super) fn unswept(&self) -> Vec<Range> {
        gaps(
            self.size,
            self.saved
                .values()
                .chain(self.suspect.values())
                .chain(self.deferred.values())
                .copied(),
        )
    }

    pub(super) fn report(&self, stop: Stop, unreadable: BTreeMap<u64, Range>) -> Report {
        let missing = gaps(self.size, self.saved.values().copied());
        let recovered_bytes = self.size - missing.iter().map(|range| range.len).sum::<u64>();
        Report {
            stop: if missing.is_empty() {
                Stop::Complete
            } else {
                stop
            },
            recovered_bytes,
            missing,
            unreadable: unreadable.into_values().collect(),
            suspect: self.suspect.values().copied().chain(self.pending).collect(),
        }
    }
}
