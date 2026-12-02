//! Sector-aligned transfer with flush and full destination readback.

use crate::{
    deadline::Worker,
    recovery::{MonitoredSource, ReadFailure, Source},
};
use sha2::{Digest, Sha256};
use std::{fmt, io, sync::Mutex, time::Duration};
use virtdisk::ReadAt;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Geometry {
    pub bytes: u64,
    pub sector_bytes: u32,
}

/// A destination already selected and checked by its platform adapter.
pub trait RestoreTarget {
    fn geometry(&self) -> Geometry;
    fn write_exact_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()>;
    fn flush(&mut self) -> io::Result<()>;
    fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()>;

    fn removal_signal(&self) -> Option<std::sync::Arc<std::sync::atomic::AtomicBool>> {
        None
    }
}

enum TargetRequest {
    Write(u64, Vec<u8>),
    Flush,
    Read(u64, usize),
}

/// Runs destination I/O on a dedicated worker with a per-operation deadline.
/// After a timeout, any outstanding write can still finish inside Windows.
/// No further transfer request is issued to the target once that happens.
pub struct MonitoredTarget {
    geometry: Geometry,
    worker: Worker<TargetRequest, io::Result<Vec<u8>>>,
}

impl MonitoredTarget {
    pub fn new(
        mut target: impl RestoreTarget + Send + 'static,
        deadline: Duration,
    ) -> io::Result<Self> {
        let geometry = target.geometry();
        let removed = target.removal_signal();
        let worker = Worker::new("target I/O", deadline, move |request| match request {
            TargetRequest::Write(offset, bytes) => {
                target.write_exact_at(offset, &bytes).map(|()| Vec::new())
            }
            TargetRequest::Flush => target.flush().map(|()| Vec::new()),
            TargetRequest::Read(offset, len) => {
                let mut buffer = vec![0; len];
                target.read_exact_at(offset, &mut buffer).map(|()| buffer)
            }
        })?
        .watch_removal(removed);
        Ok(Self { geometry, worker })
    }
}

impl RestoreTarget for MonitoredTarget {
    fn geometry(&self) -> Geometry {
        self.geometry
    }

    fn write_exact_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.worker
            .call(TargetRequest::Write(offset, bytes.to_vec()))??;
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.worker.call(TargetRequest::Flush)??;
        Ok(())
    }

    fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        let result = self
            .worker
            .call(TargetRequest::Read(offset, bytes.len()))??;
        bytes.copy_from_slice(&result);
        Ok(())
    }
}

struct DirectSource {
    bytes: u64,
    reader: Mutex<MonitoredSource>,
}

impl ReadAt for DirectSource {
    fn len(&self) -> u64 {
        self.bytes
    }

    fn read_exact_at(&self, offset: u64, bytes: &mut [u8]) -> virtdisk::io::Result<()> {
        let mut reader = self
            .reader
            .lock()
            .map_err(|_| io::Error::other("source worker lock failed"))?;
        reader.read(offset, bytes).map_err(|error| match error {
            ReadFailure::Media => io::Error::new(
                io::ErrorKind::InvalidData,
                "source media error; use recover-disk to salvage this source",
            ),
            ReadFailure::Unavailable(error) => error,
        })?;
        Ok(())
    }
}

/// Clone a stable source without an intermediate image. On a source error,
/// the destination remains an incomplete clone and the error names the offset.
pub fn copy_direct(
    source: impl Source + Send + 'static,
    geometry: Geometry,
    target: &mut impl RestoreTarget,
    source_deadline: Duration,
) -> io::Result<()> {
    let source = DirectSource {
        bytes: geometry.bytes,
        reader: Mutex::new(MonitoredSource::new(source, source_deadline)?),
    };
    copy_verified(&source, geometry, target, None).map_err(io::Error::other)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Preflight,
    SourceRead,
    TargetWrite,
    TargetFlush,
    TargetReadback,
}

#[derive(Debug)]
pub struct TransferError {
    pub phase: Phase,
    pub offset: u64,
    /// Fully submitted chunks. A failed or timed-out write may also have
    /// modified bytes beyond this count. Flushing determines persistence.
    pub bytes_written: u64,
    pub error: io::Error,
}

impl fmt::Display for TransferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:?} failed at byte {}: {}",
            self.phase, self.offset, self.error
        )?;
        if self.bytes_written != 0 || self.phase == Phase::TargetWrite {
            write!(
                f,
                ". Target may be incomplete after {} bytes were written",
                self.bytes_written
            )?;
        }
        Ok(())
    }
}

impl std::error::Error for TransferError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

/// Restore data to a same-sized disk with the same logical sector size.
/// Complete only after the destination is flushed and reads back with the
/// expected SHA-256. Without a known digest, the copied source stream supplies
/// the reference. Callers authorizing writes must preflight their source.
pub fn copy_verified(
    source: &dyn ReadAt,
    source_geometry: Geometry,
    target: &mut impl RestoreTarget,
    expected: Option<[u8; 32]>,
) -> Result<(), TransferError> {
    let sector = u64::from(source_geometry.sector_bytes);
    if source_geometry != target.geometry()
        || source_geometry.bytes != source.len()
        || source.is_empty()
        || !(512..=65536).contains(&sector)
        || !sector.is_power_of_two()
        || !source_geometry.bytes.is_multiple_of(sector)
    {
        return Err(TransferError {
            phase: Phase::Preflight,
            offset: 0,
            bytes_written: 0,
            error: io::Error::new(
                io::ErrorKind::InvalidInput,
                "restore requires equal, valid disk sizes and logical sector sizes",
            ),
        });
    }

    let mut buffer = vec![0u8; 1024 * 1024];
    let mut source_hash = Sha256::new();
    let mut offset = 0;
    while offset < source_geometry.bytes {
        let count = (source_geometry.bytes - offset).min(buffer.len() as u64);
        let bytes = &mut buffer[..count as usize];
        let failure = |phase, error| TransferError {
            phase,
            offset,
            bytes_written: offset,
            error,
        };
        source
            .read_exact_at(offset, bytes)
            .map_err(|error| failure(Phase::SourceRead, error.into()))?;
        source_hash.update(&*bytes);
        target
            .write_exact_at(offset, bytes)
            .map_err(|error| failure(Phase::TargetWrite, error))?;
        offset += count;
    }
    let written = offset;
    let failure = |phase, offset, error| TransferError {
        phase,
        offset,
        bytes_written: written,
        error,
    };
    target
        .flush()
        .map_err(|error| failure(Phase::TargetFlush, written, error))?;
    let source_hash: [u8; 32] = source_hash.finalize().into();
    if expected.is_some_and(|expected| expected != source_hash) {
        return Err(failure(
            Phase::SourceRead,
            written,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "source bytes changed after verification",
            ),
        ));
    }

    let mut target_hash = Sha256::new();
    let mut offset = 0;
    while offset < written {
        let count = (written - offset).min(buffer.len() as u64);
        let bytes = &mut buffer[..count as usize];
        target
            .read_exact_at(offset, bytes)
            .map_err(|error| failure(Phase::TargetReadback, offset, error))?;
        target_hash.update(bytes);
        offset += count;
    }
    let target_hash: [u8; 32] = target_hash.finalize().into();
    if source_hash != target_hash {
        return Err(failure(
            Phase::TargetReadback,
            written,
            io::Error::new(
                io::ErrorKind::InvalidData,
                "target checksum differs after readback",
            ),
        ));
    }
    Ok(())
}
