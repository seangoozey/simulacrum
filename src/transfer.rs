//! Sector-aligned transfer with flush and full destination readback.

use sha2::{Digest, Sha256};
use std::{fmt, io};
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
