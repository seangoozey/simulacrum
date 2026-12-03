//! Recovery policy and durable storage for image and direct disk recovery.

mod journal;
mod monitored;
mod snapshot;
mod staging;

use std::{
    collections::VecDeque,
    io,
    ops::ControlFlow,
    time::{Duration, Instant},
};

pub use journal::{FileJob, JournalJob, RecoveryOutput, TargetJob};
pub use monitored::MonitoredSource;
pub use snapshot::JobSnapshot;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Range {
    pub offset: u64,
    pub len: u64,
}

impl Range {
    fn end(self) -> u64 {
        self.offset + self.len
    }
}

#[derive(Debug)]
pub enum ReadFailure {
    Media,
    Unavailable(io::Error),
}

pub trait Source {
    /// Success means the entire buffer is valid. Failed reads may change the buffer.
    fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure>;

    fn removal_signal(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        None
    }
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub sector_bytes: u64,
    pub block_bytes: u64,
    pub max_skip_bytes: u64,
    pub retry_reads_per_region: usize,
    pub retry_reads: usize,
    pub max_elapsed: Duration,
    pub max_without_progress: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            sector_bytes: 512,
            block_bytes: 1024 * 1024,
            max_skip_bytes: 64 * 1024 * 1024,
            retry_reads_per_region: 128,
            retry_reads: 4096,
            max_elapsed: Duration::from_secs(300),
            max_without_progress: Duration::from_secs(30),
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum Stop {
    Complete,
    Incomplete,
    TimeLimit,
    Cancelled,
    Unavailable(io::ErrorKind),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecoveryPhase {
    HashSource,
    VerifyOutput,
    Sweep,
    Refine,
    RetryKnown,
}

#[derive(Clone, Copy, Debug)]
pub struct Progress {
    pub phase: RecoveryPhase,
    pub next_offset: u64,
    pub recovered_bytes: u64,
    pub total_bytes: u64,
    pub elapsed: Duration,
}

impl Progress {
    pub fn processed_bytes(self) -> u64 {
        if self.phase == RecoveryPhase::HashSource {
            self.next_offset
        } else {
            self.recovered_bytes
        }
    }
}

struct RecoveryClock {
    start: Instant,
    last_progress: Instant,
}

impl RecoveryClock {
    fn elapsed(&self, limits: Limits) -> bool {
        self.start.elapsed() >= limits.max_elapsed
            || self.last_progress.elapsed() >= limits.max_without_progress
    }

    fn progress(
        &self,
        job: &JournalJob<impl RecoveryOutput>,
        phase: RecoveryPhase,
        offset: u64,
    ) -> Progress {
        Progress {
            phase,
            next_offset: offset,
            recovered_bytes: job.saved_bytes(),
            total_bytes: job.size(),
            elapsed: self.start.elapsed(),
        }
    }
}

/// Recovered and unconfirmed ranges. Suspect ranges are excluded from this run
/// until the operator explicitly clears them.
#[derive(Debug)]
pub struct Report {
    pub stop: Stop,
    pub recovered_bytes: u64,
    pub missing: Vec<Range>,
    pub unreadable: Vec<Range>,
    pub suspect: Vec<Range>,
    pub damaged_output: Vec<Range>,
}

impl Report {
    pub fn total_bytes(&self) -> u64 {
        self.recovered_bytes + self.missing.iter().map(|range| range.len).sum::<u64>()
    }
}

fn gaps(size: u64, ranges: impl IntoIterator<Item = Range>) -> Vec<Range> {
    let mut blocked: Vec<_> = ranges.into_iter().collect();
    blocked.sort_unstable_by_key(|range| range.offset);
    let mut cursor = 0;
    let mut result = Vec::new();
    for range in blocked {
        if range.offset > cursor {
            result.push(Range {
                offset: cursor,
                len: range.offset - cursor,
            });
        }
        cursor = cursor.max(range.end());
    }
    if cursor < size {
        result.push(Range {
            offset: cursor,
            len: size - cursor,
        });
    }
    result
}

enum Attempt {
    Saved,
    Media,
    Unavailable(io::ErrorKind),
}

enum Pass {
    Sweep { skip: Range },
    Retry { single_sector: bool },
}

fn attempt(
    job: &mut JournalJob<impl RecoveryOutput>,
    source: &mut impl Source,
    range: Range,
    buffer: &mut [u8],
    pass: Pass,
) -> io::Result<Attempt> {
    job.begin(range)?;
    let buffer = &mut buffer[..range.len as usize];
    match source.read(range.offset, buffer) {
        Ok(()) => {
            job.save(range, buffer)?;
            Ok(Attempt::Saved)
        }
        Err(ReadFailure::Media) => {
            match pass {
                Pass::Sweep { skip } => job.defer(skip)?,
                Pass::Retry { single_sector } => job.finish_attempt(single_sector)?,
            }
            Ok(Attempt::Media)
        }
        // Keep the durable in-flight record. Loss of the interface can be
        // caused by this range, just like a host crash.
        Err(ReadFailure::Unavailable(error)) => Ok(Attempt::Unavailable(error.kind())),
    }
}

pub fn recover(
    job: &mut JournalJob<impl RecoveryOutput>,
    source: &mut impl Source,
    limits: Limits,
) -> io::Result<Report> {
    recover_with_progress(job, source, limits, |_| ControlFlow::Continue(()))
}

/// Observe each attempt before it touches the source. Returning Break pauses
/// the job without leaving an in-flight record for that attempt.
pub fn recover_with_progress(
    job: &mut JournalJob<impl RecoveryOutput>,
    source: &mut impl Source,
    limits: Limits,
    mut observe: impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    let Limits {
        sector_bytes,
        block_bytes,
        max_skip_bytes,
        ..
    } = limits;
    if sector_bytes == 0
        || !job.size().is_multiple_of(sector_bytes)
        || block_bytes == 0
        || !block_bytes.is_multiple_of(sector_bytes)
        || !(block_bytes..=64 * 1024 * 1024).contains(&max_skip_bytes)
        || !max_skip_bytes.is_multiple_of(sector_bytes)
        || !job.aligned_to(sector_bytes)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid recovery geometry",
        ));
    }
    job.quarantine_interrupted()?;
    let start = Instant::now();
    let mut clock = RecoveryClock {
        start,
        last_progress: start,
    };
    let mut buffer = vec![0; block_bytes as usize];

    // Sweep readable areas before retrying. Consecutive failures increase
    // the stride, and the gaps are still eligible for the second pass.
    for gap in job.unswept() {
        let mut offset = gap.offset;
        let mut stride = job.previous_skip(offset).clamp(block_bytes, max_skip_bytes);
        while offset < gap.end() {
            if observe(clock.progress(job, RecoveryPhase::Sweep, offset)).is_break() {
                return Ok(job.report(Stop::Cancelled));
            }
            if clock.elapsed(limits) {
                return Ok(job.report(Stop::TimeLimit));
            }
            let range = Range {
                offset,
                len: block_bytes.min(gap.end() - offset),
            };
            let next_stride = (stride * 2).min(max_skip_bytes);
            let skipped = Range {
                offset,
                len: next_stride.min(gap.end() - offset),
            };
            match attempt(
                job,
                source,
                range,
                &mut buffer,
                Pass::Sweep { skip: skipped },
            )? {
                Attempt::Saved => {
                    clock.last_progress = Instant::now();
                    stride = block_bytes;
                }
                Attempt::Media => stride = next_stride,
                Attempt::Unavailable(kind) => {
                    return Ok(job.report(Stop::Unavailable(kind)));
                }
            }
            offset += stride.min(gap.end() - offset);
        }
    }

    retry_pass(job, source, limits, &mut buffer, &mut clock, &mut observe)
}

fn retry_order(ranges: Vec<Range>, position: u64) -> impl Iterator<Item = Range> {
    let mut later = Vec::new();
    let mut earlier = Vec::new();
    for range in ranges {
        if range.end() <= position {
            earlier.push(range);
        } else if range.offset >= position {
            later.push(range);
        } else {
            earlier.push(Range {
                offset: range.offset,
                len: position - range.offset,
            });
            later.push(Range {
                offset: position,
                len: range.end() - position,
            });
        }
    }
    later.into_iter().chain(earlier)
}

fn refinement_regions(gap: Range, region_bytes: u64) -> impl Iterator<Item = Range> {
    let mut offset = gap.offset;
    std::iter::from_fn(move || {
        if offset == gap.end() {
            return None;
        }
        let len = (region_bytes - offset % region_bytes).min(gap.end() - offset);
        let region = Range { offset, len };
        offset += len;
        Some(region)
    })
}

fn split(range: Range, sector_bytes: u64, queue: &mut VecDeque<Range>) {
    let left = (range.len / sector_bytes / 2) * sector_bytes;
    queue.push_front(Range {
        offset: range.offset + left,
        len: range.len - left,
    });
    queue.push_front(Range {
        offset: range.offset,
        len: left,
    });
}

fn retry_pass(
    job: &mut JournalJob<impl RecoveryOutput>,
    source: &mut impl Source,
    limits: Limits,
    buffer: &mut [u8],
    clock: &mut RecoveryClock,
    observe: &mut impl FnMut(Progress) -> ControlFlow<()>,
) -> io::Result<Report> {
    let mut retry_reads = limits.retry_reads;
    if retry_reads == 0 || limits.retry_reads_per_region == 0 {
        return Ok(job.report(Stop::Incomplete));
    }
    let mut next_region = job.retry_cursor();

    // Prefer ranges that have not failed at single-sector granularity.
    // Stored coarse failures are split without repeating the same reads.
    let regions = retry_order(job.unprobed(), next_region)
        .flat_map(|gap| refinement_regions(gap, limits.max_skip_bytes));
    for region in regions {
        let mut offset = region.offset;
        let mut queued = VecDeque::new();
        let mut region_reads = 0;
        while retry_reads > 0 && region_reads < limits.retry_reads_per_region {
            if clock.elapsed(limits) {
                job.move_retry_cursor(next_region)?;
                return Ok(job.report(Stop::TimeLimit));
            }
            let range = if let Some(range) = queued.pop_front() {
                range
            } else if offset < region.end() {
                let range = Range {
                    offset,
                    len: limits.block_bytes.min(region.end() - offset),
                };
                offset = range.end();
                next_region = offset;
                range
            } else {
                break;
            };
            let single_sector = range.len == limits.sector_bytes;
            if !single_sector && job.failed_probe(range) {
                split(range, limits.sector_bytes, &mut queued);
                continue;
            }
            if observe(clock.progress(job, RecoveryPhase::Refine, range.offset)).is_break() {
                job.move_retry_cursor(range.offset)?;
                return Ok(job.report(Stop::Cancelled));
            }
            region_reads += 1;
            retry_reads -= 1;
            match attempt(job, source, range, buffer, Pass::Retry { single_sector })? {
                Attempt::Saved => clock.last_progress = Instant::now(),
                Attempt::Media if single_sector => {}
                Attempt::Media => split(range, limits.sector_bytes, &mut queued),
                Attempt::Unavailable(kind) => return Ok(job.report(Stop::Unavailable(kind))),
            }
        }
        if retry_reads == 0 {
            job.move_retry_cursor(next_region)?;
            break;
        }
        next_region = region.end();
        job.move_retry_cursor(next_region)?;
    }

    // Once all eligible ranges have been classified, spend any remaining
    // budget rotating through individually failed sectors, at most once each.
    if retry_reads > 0 && job.unprobed().is_empty() {
        let count = retry_reads.min(limits.retry_reads_per_region);
        for range in retry_order(job.known_bad(), job.retry_cursor()).take(count) {
            if clock.elapsed(limits) {
                return Ok(job.report(Stop::TimeLimit));
            }
            if observe(clock.progress(job, RecoveryPhase::RetryKnown, range.offset)).is_break() {
                return Ok(job.report(Stop::Cancelled));
            }
            match attempt(
                job,
                source,
                range,
                buffer,
                Pass::Retry {
                    single_sector: true,
                },
            )? {
                Attempt::Saved => clock.last_progress = Instant::now(),
                Attempt::Media => {}
                Attempt::Unavailable(kind) => return Ok(job.report(Stop::Unavailable(kind))),
            }
            job.move_retry_cursor(range.end())?;
        }
    }
    Ok(job.report(Stop::Incomplete))
}
