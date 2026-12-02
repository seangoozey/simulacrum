//! Recovery policy and durable storage for file-backed rescue jobs.

mod journal;
mod monitored;
mod snapshot;

use std::{
    collections::VecDeque,
    io,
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
    Unavailable(io::ErrorKind),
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
    let Limits {
        sector_bytes,
        block_bytes,
        max_skip_bytes,
        retry_reads_per_region,
        mut retry_reads,
        max_elapsed,
        max_without_progress,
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
    let mut last_progress = start;
    let mut buffer = vec![0; block_bytes as usize];

    // Sweep readable areas before retrying. Consecutive failures increase
    // the stride, and the gaps are still eligible for the second pass.
    for gap in job.unswept() {
        let mut offset = gap.offset;
        let mut stride = block_bytes;
        while offset < gap.end() {
            if start.elapsed() >= max_elapsed || last_progress.elapsed() >= max_without_progress {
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
                    last_progress = Instant::now();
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

    // Refine failed blocks down toward individual sectors. Use a bounded
    // number of probes per gap as well as a global retry budget.
    for gap in job.eligible() {
        let mut cursor = gap.offset;
        let mut queued = VecDeque::new();
        for _ in 0..retry_reads_per_region {
            if start.elapsed() >= max_elapsed || last_progress.elapsed() >= max_without_progress {
                return Ok(job.report(Stop::TimeLimit));
            }
            if retry_reads == 0 {
                break;
            }
            let range = if let Some(range) = queued.pop_front() {
                range
            } else if cursor < gap.end() {
                let range = Range {
                    offset: cursor,
                    len: block_bytes.min(gap.end() - cursor),
                };
                cursor = range.end();
                range
            } else {
                break;
            };
            retry_reads -= 1;
            let single_sector = range.len == sector_bytes;
            match attempt(
                job,
                source,
                range,
                &mut buffer,
                Pass::Retry { single_sector },
            )? {
                Attempt::Saved => last_progress = Instant::now(),
                Attempt::Media if single_sector => {}
                Attempt::Media => {
                    let left = (range.len / sector_bytes / 2) * sector_bytes;
                    queued.push_front(Range {
                        offset: range.offset + left,
                        len: range.len - left,
                    });
                    queued.push_front(Range {
                        offset: range.offset,
                        len: left,
                    });
                }
                Attempt::Unavailable(kind) => {
                    return Ok(job.report(Stop::Unavailable(kind)));
                }
            }
        }
    }
    Ok(job.report(Stop::Incomplete))
}
