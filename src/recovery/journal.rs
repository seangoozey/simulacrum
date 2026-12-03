use super::{Range, Report, Stop, gaps};
use crate::transfer::RestoreTarget;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};

mod initialize;
use initialize::{create_checked, initialize_job, initialize_output, open_existing};

#[cfg(test)]
mod powercut;

const MAGIC_V1: &[u8; 8] = b"SIMRES01";
const MAGIC: &[u8; 8] = b"SIMRES02";
const HEADER_V1: usize = 80;
const HEADER: usize = 88;
const RECORD: usize = 81;
const BEGIN: u8 = 1;
const SAVED: u8 = 2;
const FINISHED: u8 = 3;
const SUSPECT: u8 = 4;
const CLEAR_SUSPECT: u8 = 5;
const DEFER: u8 = 6;
const BAD_SECTOR: u8 = 7;
const RETRY_CURSOR: u8 = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Replay {
    Resume,
    Verify,
    Salvage,
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn digest(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

fn read_u64(bytes: &[u8]) -> u64 {
    u64::from_le_bytes(bytes.try_into().expect("fixed-width field"))
}

fn encode_record(kind: u8, range: Range, data_hash: [u8; 32]) -> [u8; RECORD] {
    let mut record = [0; RECORD];
    record[0] = kind;
    record[1..9].copy_from_slice(&range.offset.to_le_bytes());
    record[9..17].copy_from_slice(&range.len.to_le_bytes());
    record[17..49].copy_from_slice(&data_hash);
    let checksum = digest(&record[..49]);
    record[49..].copy_from_slice(&checksum);
    record
}

struct Header {
    size: u64,
    identity: [u8; 32],
    sector: Option<u64>,
}

impl Header {
    fn read(journal: &mut File) -> io::Result<Self> {
        let mut bytes = [0; HEADER];
        journal.read_exact(&mut bytes[..8])?;
        let len = match &bytes[..8] {
            magic if magic == MAGIC => HEADER,
            magic if magic == MAGIC_V1 => HEADER_V1,
            _ => return Err(invalid("unrecognized recovery journal version")),
        };
        journal.read_exact(&mut bytes[8..len])?;
        let checksum = len - 32;
        if digest(&bytes[..checksum]) != bytes[checksum..len] {
            return Err(invalid("recovery journal header checksum mismatch"));
        }
        let size = read_u64(&bytes[8..16]);
        let sector = (len == HEADER).then(|| read_u64(&bytes[48..56]));
        if size == 0 || sector.is_some_and(|sector| !valid_geometry(size, sector)) {
            return Err(invalid("invalid recovery journal geometry"));
        }
        Ok(Self {
            size,
            identity: bytes[16..48].try_into().unwrap(),
            sector,
        })
    }

    fn write(size: u64, sector: u64, identity: [u8; 32], journal: &mut File) -> io::Result<()> {
        let mut bytes = [0; HEADER];
        bytes[..8].copy_from_slice(MAGIC);
        bytes[8..16].copy_from_slice(&size.to_le_bytes());
        bytes[16..48].copy_from_slice(&identity);
        bytes[48..56].copy_from_slice(&sector.to_le_bytes());
        let checksum = digest(&bytes[..56]);
        bytes[56..].copy_from_slice(&checksum);
        journal.write_all(&bytes)?;
        journal.sync_all()
    }
}

pub(super) fn valid_geometry(size: u64, sector: u64) -> bool {
    size > 0
        && (512..=65536).contains(&sector)
        && sector.is_power_of_two()
        && size.is_multiple_of(sector)
}

fn check_regular_directory(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.file_type().is_dir() {
        return Err(invalid("recovery job requires a regular directory"));
    }
    Ok(())
}

fn check_regular_file(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(invalid("recovery job requires regular files"));
    }
    Ok(())
}

pub type FileJob = JournalJob<File>;
pub type TargetJob<T> = JournalJob<TargetOutput<T>>;

/// Storage for verified recovery blocks. Persist must make bytes durable before
/// returning. A failure leaves the journal range uncommitted.
pub trait RecoveryOutput {
    fn read_into(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()>;
    fn persist(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()>;
}

impl RecoveryOutput for File {
    fn read_into(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.read_exact(bytes)
    }

    fn persist(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.seek(SeekFrom::Start(offset))?;
        self.write_all(bytes)?;
        self.sync_data()
    }
}

pub struct TargetOutput<T> {
    target: T,
    verification: Vec<u8>,
}

impl<T: RestoreTarget> RecoveryOutput for TargetOutput<T> {
    fn read_into(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        self.target.read_exact_at(offset, bytes)
    }

    fn persist(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        let write = self
            .target
            .write_exact_at(offset, bytes)
            .and_then(|()| self.target.flush());
        if let Err(error) = write {
            return Err(io::Error::new(
                error.kind(),
                format!(
                    "target write or flush failed at byte {offset}. This range is uncommitted: {error}"
                ),
            ));
        }
        self.verification.resize(bytes.len(), 0);
        self.target.read_exact_at(offset, &mut self.verification)?;
        if self.verification != bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("target readback differs at byte {offset}. This range is uncommitted"),
            ));
        }
        Ok(())
    }
}

/// Checked append-only range journal backed by a local file or a disk target.
pub struct JournalJob<T: RecoveryOutput> {
    journal: File,
    output: T,
    size: u64,
    expected_sector: Option<u64>,
    saved_bytes: u64,
    saved: BTreeMap<u64, Range>,
    suspect: BTreeMap<u64, Range>,
    deferred: BTreeMap<u64, Range>,
    unreadable: BTreeMap<u64, Range>,
    failed_probes: BTreeSet<(u64, u64)>,
    retry_cursor: u64,
    pending: Option<Range>,
    journal_failed: bool,
}

impl JournalJob<File> {
    /// The job directory must reside on healthy storage and belong to this job.
    /// Identity is supplied by the source adapter and must be stable on resume.
    pub fn open(directory: &Path, size: u64, identity: [u8; 32]) -> io::Result<Self> {
        Self::open_checked(directory, size, 512, identity, |_| Ok(()))
    }

    /// Check each opened handle before initialization, replay, or payload writes.
    pub fn open_checked(
        directory: &Path,
        size: u64,
        sector: u64,
        identity: [u8; 32],
        check: impl Fn(&File) -> io::Result<()>,
    ) -> io::Result<Self> {
        Self::open_checked_observed(directory, size, sector, identity, check, |_, _| Ok(()))
    }

    pub(crate) fn open_checked_observed(
        directory: &Path,
        size: u64,
        sector: u64,
        identity: [u8; 32],
        check: impl Fn(&File) -> io::Result<()>,
        verify: impl FnMut(u64, u64) -> io::Result<()>,
    ) -> io::Result<Self> {
        if !valid_geometry(size, sector) {
            return Err(invalid("invalid recovery source geometry"));
        }
        initialize_job(directory, |staged| {
            let output = create_checked(&staged.join("recovered.raw"), &check)?;
            initialize_output(&output, size)?;
            let mut journal = create_checked(&staged.join("ranges.log"), &check)?;
            Header::write(size, sector, identity, &mut journal)
        })?;
        check_regular_directory(directory)?;
        let mut journal = open_existing(&directory.join("ranges.log"), &check)?;
        let output = open_existing(&directory.join("recovered.raw"), &check)?;
        let actual = Header::read(&mut journal)?;
        if actual.size != size
            || actual.identity != identity
            || actual.sector.is_some_and(|value| value != sector)
            || output.metadata()?.len() != size
        {
            return Err(invalid(
                "recovery job identity, size, or sector geometry changed",
            ));
        }
        let mut job = Self::new(journal, output, size, Some(sector));
        job.replay(Replay::Resume, verify)?;
        Ok(job)
    }

    pub fn snapshot(directory: &Path) -> io::Result<super::JobSnapshot> {
        Self::read_snapshot(directory, Replay::Verify)
    }

    /// Verify the journal and exclude recovered blocks whose output digest
    /// differs. The resulting snapshot leaves the recovery job untouched.
    pub fn salvage_snapshot(directory: &Path) -> io::Result<super::JobSnapshot> {
        Self::read_snapshot(directory, Replay::Salvage)
    }

    fn read_snapshot(directory: &Path, replay: Replay) -> io::Result<super::JobSnapshot> {
        check_regular_directory(directory)?;
        let open = |name: &str| {
            let path = directory.join(name);
            check_regular_file(&path)?;
            let mut options = OpenOptions::new();
            options.read(true);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                use windows_sys::Win32::Storage::FileSystem::FILE_SHARE_READ;
                options.share_mode(FILE_SHARE_READ);
            }
            let file = options.open(path)?;
            file.try_lock_shared().map_err(io::Error::from)?;
            Ok::<_, io::Error>(file)
        };
        let mut journal = open("ranges.log")?;
        let output = open("recovered.raw")?;
        let header = Header::read(&mut journal)?;
        if output.metadata()?.len() != header.size {
            return Err(invalid("recovery output size changed"));
        }
        let mut job = Self::new(journal, output, header.size, header.sector);
        let damaged = job.replay(replay, |_, _| Ok(()))?;
        for range in &damaged {
            job.saved.remove(&range.offset);
            job.saved_bytes -= range.len;
        }
        let mut report = job.report(Stop::Incomplete);
        report.damaged_output = damaged;
        Ok(super::JobSnapshot::new(
            job.journal,
            job.output,
            job.size,
            header.sector,
            job.saved,
            report,
        ))
    }
}

impl<T: RestoreTarget> JournalJob<TargetOutput<T>> {
    /// Binds the journal to the ordered source and target fingerprints.
    /// Check the journal handle belongs to independent healthy storage.
    pub fn open_target_checked(
        directory: &Path,
        target: T,
        source_id: [u8; 32],
        target_id: [u8; 32],
        check: impl Fn(&File) -> io::Result<()>,
    ) -> io::Result<Self> {
        if source_id == target_id {
            return Err(invalid(
                "clone requires distinct source and target identities",
            ));
        }
        let geometry = target.geometry();
        let size = geometry.bytes;
        let sector = u64::from(geometry.sector_bytes);
        if !valid_geometry(size, sector) {
            return Err(invalid("invalid clone target geometry"));
        }
        let mut hash = Sha256::new();
        hash.update(b"Simulacrum direct clone v1");
        hash.update(source_id);
        hash.update(target_id);
        let identity: [u8; 32] = hash.finalize().into();

        initialize_job(directory, |staged| {
            let mut journal = create_checked(&staged.join("clone-ranges.log"), &check)?;
            Header::write(size, sector, identity, &mut journal)
        })?;
        check_regular_directory(directory)?;
        let mut journal = open_existing(&directory.join("clone-ranges.log"), &check)?;
        let actual = Header::read(&mut journal)?;
        if actual.identity != identity || actual.size != size || actual.sector != Some(sector) {
            return Err(invalid(
                "clone journal source, target, or disk geometry changed",
            ));
        }
        let output = TargetOutput {
            target,
            verification: Vec::new(),
        };
        let mut job = Self::new(journal, output, size, Some(sector));
        job.replay(Replay::Resume, |_, _| Ok(()))?;
        Ok(job)
    }

    /// Re-read every committed target range before declaring the clone complete.
    pub fn verify_target(&mut self) -> io::Result<()> {
        self.journal.seek(SeekFrom::Start(0))?;
        Header::read(&mut self.journal)?;
        self.saved.clear();
        self.saved_bytes = 0;
        self.suspect.clear();
        self.deferred.clear();
        self.unreadable.clear();
        self.failed_probes.clear();
        self.retry_cursor = 0;
        self.pending = None;
        self.replay(Replay::Verify, |_, _| Ok(()))?;
        if !self.report(Stop::Incomplete).missing.is_empty() {
            return Err(invalid(
                "clone verification found uncommitted target ranges",
            ));
        }
        Ok(())
    }
}

impl<T: RecoveryOutput> JournalJob<T> {
    fn new(journal: File, output: T, size: u64, expected_sector: Option<u64>) -> Self {
        Self {
            journal,
            output,
            size,
            expected_sector,
            saved_bytes: 0,
            saved: BTreeMap::new(),
            suspect: BTreeMap::new(),
            deferred: BTreeMap::new(),
            unreadable: BTreeMap::new(),
            failed_probes: BTreeSet::new(),
            retry_cursor: 0,
            pending: None,
            journal_failed: false,
        }
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn saved_bytes(&self) -> u64 {
        self.saved_bytes
    }

    pub(super) fn aligned_to(&self, sector: u64) -> bool {
        self.expected_sector
            .is_none_or(|expected| expected == sector)
            && self
                .saved
                .values()
                .chain(self.suspect.values())
                .chain(self.deferred.values())
                .chain(self.unreadable.values())
                .chain(self.pending.iter())
                .all(|range| {
                    range.offset.is_multiple_of(sector) && range.len.is_multiple_of(sector)
                })
    }

    fn check_defer(&self, range: Range) -> io::Result<()> {
        if !self
            .pending
            .is_some_and(|pending| pending.offset == range.offset && pending.len <= range.len)
            || range.len > self.size - range.offset
            || !self.range_aligned(range)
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

    fn range_aligned(&self, range: Range) -> bool {
        self.expected_sector.is_none_or(|sector| {
            range.offset.is_multiple_of(sector) && range.len.is_multiple_of(sector)
        })
    }

    fn remember_saved(&mut self, range: Range) {
        let now_readable: Vec<_> = self
            .unreadable
            .range(range.offset..range.end())
            .map(|(&offset, _)| offset)
            .collect();
        for offset in now_readable {
            self.unreadable.remove(&offset);
        }
        self.saved.insert(range.offset, range);
        self.saved_bytes += range.len;
        self.pending = None;
    }

    fn check_begin(&self, range: Range) -> io::Result<()> {
        if self.pending.is_some()
            || range.len == 0
            || range.len > 64 * 1024 * 1024
            || range.offset > self.size
            || range.len > self.size - range.offset
            || !self.range_aligned(range)
            || Self::overlaps(&self.saved, range)
            || Self::overlaps(&self.suspect, range)
        {
            return Err(invalid("invalid or overlapping recovery attempt"));
        }
        Ok(())
    }

    fn replay(
        &mut self,
        mode: Replay,
        mut verify: impl FnMut(u64, u64) -> io::Result<()>,
    ) -> io::Result<Vec<Range>> {
        let total = self.journal.metadata()?.len();
        let mut position = self.journal.stream_position()?;
        let mut record = [0; RECORD];
        let mut buffer = Vec::new();
        let mut damaged = Vec::new();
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
                    verify(range.offset, self.saved_bytes)?;
                    buffer.resize(range.len as usize, 0);
                    self.output.read_into(range.offset, &mut buffer)?;
                    if digest(&buffer) != record[17..49] {
                        if mode != Replay::Salvage {
                            return Err(io::Error::new(
                                io::ErrorKind::InvalidData,
                                format!(
                                    "checkpoint does not match recovered output at byte {}",
                                    range.offset
                                ),
                            ));
                        }
                        // Retain the historical commit while validating state
                        // transitions. The read-only snapshot removes it after replay.
                        damaged.push(range);
                    }
                    self.remember_saved(range);
                }
                FINISHED if self.pending == Some(range) => {
                    self.failed_probes.insert((range.offset, range.len));
                    self.pending = None;
                }
                BAD_SECTOR
                    if self.pending == Some(range)
                        && self
                            .expected_sector
                            .is_none_or(|sector| range.len == sector) =>
                {
                    self.unreadable.insert(range.offset, range);
                    self.pending = None;
                }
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
                RETRY_CURSOR
                    if self.pending.is_none()
                        && range.len == 0
                        && range.offset < self.size
                        && self.range_aligned(range) =>
                {
                    self.retry_cursor = range.offset;
                }
                _ => return Err(invalid("invalid recovery journal state transition")),
            }
            position += RECORD as u64;
        }
        if position != total && mode == Replay::Resume {
            self.journal.set_len(position)?;
            self.journal.sync_all()?;
        }
        self.journal.seek(SeekFrom::Start(position))?;
        Ok(damaged)
    }

    fn append(&mut self, kind: u8, range: Range, data_hash: [u8; 32]) -> io::Result<()> {
        if self.journal_failed {
            return Err(io::Error::other(
                "reopen the recovery job after a journal write failure",
            ));
        }
        let record = encode_record(kind, range, data_hash);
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
        self.output.persist(range.offset, bytes)?;
        self.append(SAVED, range, digest(bytes))?;
        self.remember_saved(range);
        Ok(())
    }

    pub(super) fn finish_attempt(&mut self, bad_sector: bool) -> io::Result<()> {
        let range = self.pending.ok_or_else(|| invalid("no pending read"))?;
        let kind = if bad_sector { BAD_SECTOR } else { FINISHED };
        self.append(kind, range, [0; 32])?;
        if bad_sector {
            self.unreadable.insert(range.offset, range);
        } else {
            self.failed_probes.insert((range.offset, range.len));
        }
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

    pub(super) fn unprobed(&self) -> Vec<Range> {
        gaps(
            self.size,
            self.saved
                .values()
                .chain(self.suspect.values())
                .chain(self.unreadable.values())
                .copied(),
        )
    }

    pub(super) fn known_bad(&self) -> Vec<Range> {
        self.unreadable
            .values()
            .filter(|&&range| !Self::overlaps(&self.suspect, range))
            .copied()
            .collect()
    }

    pub(super) fn failed_probe(&self, range: Range) -> bool {
        self.failed_probes.contains(&(range.offset, range.len))
    }

    pub(super) fn retry_cursor(&self) -> u64 {
        self.retry_cursor
    }

    pub(super) fn move_retry_cursor(&mut self, offset: u64) -> io::Result<()> {
        let offset = if offset == self.size { 0 } else { offset };
        if offset != self.retry_cursor {
            let position = Range { offset, len: 0 };
            if self.pending.is_some() || offset >= self.size || !self.range_aligned(position) {
                return Err(invalid("invalid retry cursor"));
            }
            self.append(RETRY_CURSOR, position, [0; 32])?;
            self.retry_cursor = offset;
        }
        Ok(())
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

    pub(super) fn previous_skip(&self, offset: u64) -> u64 {
        self.deferred
            .range(..offset)
            .next_back()
            .filter(|(_, range)| range.end() == offset)
            .map_or(0, |(_, range)| range.len)
    }

    pub(super) fn report(&self, stop: Stop) -> Report {
        let missing = gaps(self.size, self.saved.values().copied());
        Report {
            stop: if missing.is_empty() {
                Stop::Complete
            } else {
                stop
            },
            recovered_bytes: self.saved_bytes,
            missing,
            unreadable: self.unreadable.values().copied().collect(),
            suspect: self.suspect.values().copied().chain(self.pending).collect(),
            damaged_output: Vec::new(),
        }
    }
}
