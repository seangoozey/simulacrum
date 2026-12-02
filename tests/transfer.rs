use simulacrum::{
    recovery::{ReadFailure, Source},
    transfer::{Geometry, MonitoredTarget, Phase, RestoreTarget, copy_direct, copy_verified},
};
use std::{io, sync::mpsc, time::Duration};
use virtdisk::ReadAt;

struct Image(Vec<u8>);
impl ReadAt for Image {
    fn len(&self) -> u64 {
        self.0.len() as u64
    }

    fn read_exact_at(&self, offset: u64, bytes: &mut [u8]) -> virtdisk::io::Result<()> {
        let offset = offset as usize;
        bytes.copy_from_slice(&self.0[offset..offset + bytes.len()]);
        Ok(())
    }
}

struct Target {
    bytes: Vec<u8>,
    sector: u32,
    flushed: bool,
    corrupt_on_readback: bool,
    fail_write_at: Option<u64>,
    writes: usize,
}

impl Target {
    fn new(bytes: usize, sector: u32) -> Self {
        Self {
            bytes: vec![0; bytes],
            sector,
            flushed: false,
            corrupt_on_readback: false,
            fail_write_at: None,
            writes: 0,
        }
    }
}

impl RestoreTarget for Target {
    fn geometry(&self) -> Geometry {
        Geometry {
            bytes: self.bytes.len() as u64,
            sector_bytes: self.sector,
        }
    }

    fn write_exact_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
        self.writes += 1;
        if self.fail_write_at == Some(offset) {
            return Err(io::ErrorKind::NotConnected.into());
        }
        let start = offset as usize;
        self.bytes[start..start + bytes.len()].copy_from_slice(bytes);
        Ok(())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.flushed = true;
        Ok(())
    }

    fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
        assert!(self.flushed);
        let start = offset as usize;
        bytes.copy_from_slice(&self.bytes[start..start + bytes.len()]);
        if self.corrupt_on_readback {
            bytes[0] ^= 1;
        }
        Ok(())
    }
}

#[test]
fn incompatible_targets_fail_before_the_first_write() {
    let source = Image(vec![1; 4096]);
    let geometry = Geometry {
        bytes: 4096,
        sector_bytes: 512,
    };
    for mut target in [Target::new(8192, 512), Target::new(4096, 4096)] {
        let error = copy_verified(&source, geometry, &mut target, None).unwrap_err();
        assert_eq!(error.phase, Phase::Preflight);
        assert_eq!(error.bytes_written, 0);
        assert_eq!(target.writes, 0);
    }
}

#[test]
fn write_failure_reports_which_chunks_reached_the_target() {
    let source = Image(vec![1; 2 * 1024 * 1024]);
    let mut target = Target::new(source.len() as usize, 512);
    target.fail_write_at = Some(1024 * 1024);
    let error = copy_verified(&source, target.geometry(), &mut target, None).unwrap_err();
    assert_eq!(error.phase, Phase::TargetWrite);
    assert_eq!(error.offset, 1024 * 1024);
    assert_eq!(error.bytes_written, error.offset);
    assert!(!target.flushed);
}

#[test]
fn readback_detects_corruption_after_flush() {
    let source = Image(vec![1; 4096]);
    let mut target = Target::new(4096, 512);
    target.corrupt_on_readback = true;
    let error = copy_verified(&source, target.geometry(), &mut target, None).unwrap_err();
    assert_eq!(error.phase, Phase::TargetReadback);
    assert!(target.flushed);
    target.corrupt_on_readback = false;
    copy_verified(&source, target.geometry(), &mut target, None).unwrap();
    assert_eq!(target.bytes, source.0);
}

#[test]
fn direct_clone_stops_at_a_media_error_and_reports_the_incomplete_target() {
    struct Damaged;
    impl Source for Damaged {
        fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), ReadFailure> {
            if offset != 0 {
                return Err(ReadFailure::Media);
            }
            bytes.fill(26);
            Ok(())
        }
    }
    let mut target = Target::new(2 * 1024 * 1024, 512);
    let error = copy_direct(
        Damaged,
        target.geometry(),
        &mut target,
        Duration::from_secs(1),
    )
    .unwrap_err();
    assert!(error.to_string().contains("source media error"));
    assert_eq!(target.writes, 1);
    assert!(target.bytes[..1024 * 1024].iter().all(|&byte| byte == 26));
    assert!(target.bytes[1024 * 1024..].iter().all(|&byte| byte == 0));
}

#[test]
fn timed_out_write_abandons_target_and_never_submits_more_io() {
    struct SlowTarget {
        release: mpsc::Receiver<()>,
        events: mpsc::Sender<&'static str>,
    }
    impl RestoreTarget for SlowTarget {
        fn geometry(&self) -> Geometry {
            Geometry {
                bytes: 4096,
                sector_bytes: 512,
            }
        }

        fn write_exact_at(&mut self, _: u64, _: &[u8]) -> io::Result<()> {
            self.events.send("started").unwrap();
            self.release.recv().unwrap();
            self.events.send("finished").unwrap();
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            self.events.send("flushed").unwrap();
            Ok(())
        }

        fn read_exact_at(&mut self, _: u64, _: &mut [u8]) -> io::Result<()> {
            unreachable!()
        }
    }
    let (release, gate) = mpsc::channel();
    let (events, observed) = mpsc::channel();
    let target = SlowTarget {
        release: gate,
        events,
    };
    let mut target = MonitoredTarget::new(target, Duration::from_millis(150)).unwrap();
    assert_eq!(
        target.write_exact_at(0, &[1; 512]).unwrap_err().kind(),
        io::ErrorKind::TimedOut
    );
    assert!(target.flush().is_err());
    release.send(()).unwrap();
    assert_eq!(
        observed.recv_timeout(Duration::from_secs(1)).unwrap(),
        "started"
    );
    assert_eq!(
        observed.recv_timeout(Duration::from_secs(1)).unwrap(),
        "finished"
    );
    assert_eq!(
        observed.recv_timeout(Duration::from_secs(1)),
        Err(mpsc::RecvTimeoutError::Disconnected)
    );
}
