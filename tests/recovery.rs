use simulacrum::recovery::{
    FileJob, Limits, MonitoredSource, Range, ReadFailure, Source, Stop, TargetJob, recover,
};
use std::{
    fs::{self, OpenOptions},
    io::{self, Seek, SeekFrom, Write},
    ops::Range as Span,
    process::Command,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

struct Disk {
    bytes: Vec<u8>,
    bad: Span<u64>,
    disconnect_at: Option<u64>,
    fail_once: Option<u64>,
    attempts: Vec<Span<u64>>,
}

impl Disk {
    fn new(sectors: usize) -> Self {
        Self {
            bytes: (0..sectors * 512).map(|i| (i % 251 + 1) as u8).collect(),
            bad: 0..0,
            disconnect_at: None,
            fail_once: None,
            attempts: Vec::new(),
        }
    }
}

impl Source for Disk {
    fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
        let end = offset + buffer.len() as u64;
        self.attempts.push(offset..end);
        if self.disconnect_at == Some(offset) {
            return Err(ReadFailure::Unavailable(io::ErrorKind::NotConnected.into()));
        }
        if self
            .fail_once
            .is_some_and(|point| (offset..end).contains(&point))
        {
            self.fail_once = None;
            return Err(ReadFailure::Media);
        }
        if !self.bad.is_empty() && offset < self.bad.end && self.bad.start < end {
            buffer.fill(0xA5);
            return Err(ReadFailure::Media);
        }
        buffer.copy_from_slice(&self.bytes[offset as usize..end as usize]);
        Ok(())
    }
}

fn limits() -> Limits {
    Limits {
        block_bytes: 2048,
        max_skip_bytes: 8192,
        retry_reads_per_region: 14,
        retry_reads: 20,
        ..Limits::default()
    }
}

#[test]
fn skips_long_bad_region_and_budgets_probes() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let mut disk = Disk::new(1024);
    disk.bad = 4096..(disk.bytes.len() as u64 - 8192);
    disk.fail_once = Some(0);
    let mut job = FileJob::open(&directory, disk.bytes.len() as u64, [0; 32]).unwrap();
    let report = recover(&mut job, &mut disk, limits()).unwrap();
    let last = disk.bytes.len() - 4096;
    let tail_probe = disk
        .attempts
        .iter()
        .position(|range| range.end > last as u64)
        .unwrap();
    let first_refinement = disk
        .attempts
        .iter()
        .position(|range| range.end - range.start < 2048)
        .unwrap();
    assert!(tail_probe < first_refinement);
    assert!(
        disk.attempts
            .iter()
            .filter(|range| disk.bad.contains(&range.start))
            .count()
            < 90
    );
    assert_eq!(report.stop, Stop::Incomplete);
    assert!(!report.unreadable.is_empty());
    drop(job);
    let output = fs::read(directory.join("recovered.raw")).unwrap();
    assert_eq!(output[..4096], disk.bytes[..4096]);
    assert_eq!(output[last..], disk.bytes[last..]);
    assert!(output[4096..last - 4096].iter().all(|&byte| byte == 0));
}

#[test]
fn torn_checkpoint_defers_in_flight_range_and_preserves_committed_bytes() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let mut disk = Disk::new(16);
    let size = disk.bytes.len() as u64;
    disk.disconnect_at = Some(2048);
    {
        let mut job = FileJob::open(&directory, size, [7; 32]).unwrap();
        let report = recover(&mut job, &mut disk, limits()).unwrap();
        assert_eq!(report.stop, Stop::Unavailable(io::ErrorKind::NotConnected));
        assert_eq!(report.recovered_bytes, 2048);
    }
    // Simulate payload reaching disk, followed by a torn journal commit.
    let mut output = OpenOptions::new()
        .write(true)
        .open(directory.join("recovered.raw"))
        .unwrap();
    output.seek(SeekFrom::Start(2048)).unwrap();
    output.write_all(&disk.bytes[2048..4096]).unwrap();
    drop(output);
    OpenOptions::new()
        .append(true)
        .open(directory.join("ranges.log"))
        .unwrap()
        .write_all(&[2; 40])
        .unwrap();

    assert!(FileJob::open(&directory, size, [8; 32]).is_err());
    disk.disconnect_at = None;
    disk.attempts.clear();
    let mut job = FileJob::open(&directory, size, [7; 32]).unwrap();
    let report = recover(&mut job, &mut disk, limits()).unwrap();
    assert_eq!(
        report.suspect,
        [Range {
            offset: 2048,
            len: 2048
        }]
    );
    assert_eq!(report.missing, report.suspect);
    assert!(disk.attempts.iter().all(|range| range.start >= 4096));
    drop(job);

    let mut job = FileJob::open(&directory, size, [7; 32]).unwrap();
    job.retry_interrupted().unwrap();
    disk.attempts.clear();
    assert_eq!(
        recover(&mut job, &mut disk, limits()).unwrap().stop,
        Stop::Complete
    );
    assert_eq!(disk.attempts.len(), 1);
    assert_eq!(disk.attempts[0], 2048..4096);
    drop(job);
    assert_eq!(
        fs::read(directory.join("recovered.raw")).unwrap(),
        disk.bytes
    );
}

#[test]
fn resumed_sweep_preserves_adaptive_skips() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let mut disk = Disk::new(32);
    let size = disk.bytes.len() as u64;
    disk.bad = 0..4096;
    disk.disconnect_at = Some(4096);
    {
        let mut job = FileJob::open(&directory, size, [0; 32]).unwrap();
        assert_eq!(
            recover(&mut job, &mut disk, limits()).unwrap().stop,
            Stop::Unavailable(io::ErrorKind::NotConnected)
        );
    }
    disk.disconnect_at = None;
    disk.attempts.clear();
    let mut job = FileJob::open(&directory, size, [0; 32]).unwrap();
    let report = recover(&mut job, &mut disk, limits()).unwrap();
    assert_eq!(disk.attempts[0].start, 6144);
    assert_eq!(
        report.missing,
        [Range {
            offset: 0,
            len: 6144
        }]
    );
}

#[test]
fn paused_sweep_keeps_the_consecutive_failure_stride() {
    use simulacrum::recovery::recover_with_progress;
    use std::ops::ControlFlow;

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let size = 64 * 512;
    let open = || FileJob::open(&directory, size, [4; 32]).unwrap();
    let mut disk = Disk::new(64);
    disk.bad = 0..size;
    let limits = Limits {
        retry_reads: 0,
        ..limits()
    };
    let paused = recover_with_progress(&mut open(), &mut disk, limits, |progress| {
        if progress.next_offset == 12_288 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap();
    assert_eq!(paused.stop, Stop::Cancelled);
    disk.attempts.clear();
    recover(&mut open(), &mut disk, limits).unwrap();
    let starts: Vec<_> = disk.attempts.iter().map(|attempt| attempt.start).collect();
    assert_eq!(starts, [12_288, 20_480, 28_672]);
}

#[test]
fn refinement_spends_its_budget_across_one_long_gap() {
    use simulacrum::recovery::{RecoveryPhase, recover_with_progress};
    use std::ops::ControlFlow;

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let size = 64 * 512;
    let open = || FileJob::open(&directory, size, [4; 32]).unwrap();
    let mut disk = Disk::new(64);
    disk.bad = 0..size;
    let limits = Limits {
        retry_reads_per_region: 2,
        retry_reads: 8,
        ..limits()
    };
    let mut refinement = Vec::new();
    recover_with_progress(&mut open(), &mut disk, limits, |progress| {
        if progress.phase == RecoveryPhase::Refine {
            refinement.push(progress.next_offset);
        }
        ControlFlow::Continue(())
    })
    .unwrap();
    assert_eq!(refinement.len(), 8);
    for (region, attempts) in refinement.as_chunks::<2>().0.iter().enumerate() {
        assert!(
            attempts
                .iter()
                .all(|&offset| offset / 8192 == region as u64)
        );
    }
}

#[test]
fn removal_during_read_rejects_replacement_and_isolates_late_completion() {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    struct Lost {
        removed: Arc<AtomicBool>,
        release: mpsc::Receiver<()>,
        finished: mpsc::Sender<()>,
        disk: Disk,
    }
    impl Source for Lost {
        fn removal_signal(&self) -> Option<Arc<AtomicBool>> {
            Some(self.removed.clone())
        }
        fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
            if offset == 0 {
                return self.disk.read(offset, buffer);
            }
            assert_eq!(offset, 2048);
            self.removed.store(true, Ordering::Release);
            self.release.recv_timeout(Duration::from_secs(30)).unwrap();
            buffer.fill(0xa5);
            self.finished.send(()).unwrap();
            Ok(())
        }
    }
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("job");
    let (release, wait) = mpsc::channel();
    let (finished, done) = mpsc::channel();
    let lost = Lost {
        removed: Arc::new(AtomicBool::new(false)),
        release: wait,
        finished,
        disk: Disk::new(12),
    };
    let mut stale = MonitoredSource::new(lost, Duration::from_secs(5)).unwrap();
    let mut job = FileJob::open(&path, 6144, [1; 32]).unwrap();
    let report = recover(&mut job, &mut stale, limits()).unwrap();
    assert_eq!(report.stop, Stop::Unavailable(io::ErrorKind::NotConnected));
    assert_eq!(report.recovered_bytes, 2048);
    drop(job);
    assert!(FileJob::open(&path, 6144, [2; 32]).is_err());
    let mut job = FileJob::open(&path, 6144, [1; 32]).unwrap();
    let mut returned = Disk::new(12);
    let report = recover(&mut job, &mut returned, limits()).unwrap();
    assert_eq!(report.stop, Stop::Incomplete);
    assert_eq!(
        report.suspect,
        [Range {
            offset: 2048,
            len: 2048
        }]
    );
    assert_eq!(returned.attempts.len(), 1);
    assert_eq!(returned.attempts[0], 4096..6144);
    job.retry_interrupted().unwrap();
    assert_eq!(
        recover(&mut job, &mut returned, limits()).unwrap().stop,
        Stop::Complete
    );
    assert_eq!(returned.attempts, [4096..6144, 2048..4096]);
    release.send(()).unwrap();
    done.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(stale.read(0, &mut [0; 512]).is_err());
    drop(job);
    assert_eq!(
        fs::read(path.join("recovered.raw")).unwrap(),
        returned.bytes
    );
}

#[test]
fn timed_out_reader_cannot_publish_late_data() {
    struct Blocked(mpsc::Receiver<()>);
    impl Source for Blocked {
        fn read(&mut self, _: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
            self.0.recv().unwrap();
            buffer.fill(0xA5);
            Ok(())
        }
    }
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let (release, blocked) = mpsc::channel();
    let mut source = MonitoredSource::new(Blocked(blocked), Duration::from_millis(30)).unwrap();
    let mut job = FileJob::open(&directory, 4096, [0; 32]).unwrap();
    let report = recover(&mut job, &mut source, limits()).unwrap();
    assert_eq!(report.stop, Stop::Unavailable(io::ErrorKind::TimedOut));
    assert_eq!(report.recovered_bytes, 0);
    release.send(()).unwrap();
    drop(job);
    assert!(
        fs::read(directory.join("recovered.raw"))
            .unwrap()
            .iter()
            .all(|&byte| byte == 0)
    );
}

#[test]
fn resumes_after_worker_process_is_killed() {
    const CHILD_DIRECTORY: &str = "SIMULACRUM_CRASH_TEST_DIRECTORY";
    const IDENTITY: [u8; 32] = [42; 32];
    let mut disk = Disk::new(16);
    let size = disk.bytes.len() as u64;
    if let Some(directory) = std::env::var_os(CHILD_DIRECTORY) {
        struct CrashPoint<'a> {
            disk: Disk,
            marker: &'a std::path::Path,
        }
        impl Source for CrashPoint<'_> {
            fn read(&mut self, offset: u64, buffer: &mut [u8]) -> Result<(), ReadFailure> {
                if offset == 2048 {
                    fs::write(self.marker, []).unwrap();
                    loop {
                        thread::park();
                    }
                }
                self.disk.read(offset, buffer)
            }
        }
        let directory = std::path::PathBuf::from(directory);
        let marker = directory.join("in-flight");
        let mut job = FileJob::open(&directory, size, IDENTITY).unwrap();
        let mut source = CrashPoint {
            disk,
            marker: &marker,
        };
        recover(&mut job, &mut source, limits()).unwrap();
        panic!("child should wait for termination at the second read");
    }

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let marker = directory.join("in-flight");
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "resumes_after_worker_process_is_killed"])
        .env(CHILD_DIRECTORY, &directory)
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !marker.exists() && Instant::now() < deadline && child.try_wait().unwrap().is_none() {
        thread::sleep(Duration::from_millis(10));
    }
    let reached_crash_point = marker.exists();
    let _ = child.kill();
    child.wait().unwrap();
    assert!(reached_crash_point, "child did not reach the second read");

    let mut job = FileJob::open(&directory, size, IDENTITY).unwrap();
    let report = recover(&mut job, &mut disk, limits()).unwrap();
    assert_eq!(report.recovered_bytes, size - 2048);
    assert_eq!(
        report.suspect,
        [Range {
            offset: 2048,
            len: 2048
        }]
    );
    assert!(disk.attempts.iter().all(|range| range.start >= 4096));
}

#[test]
fn cli_reopens_job_and_rejects_changed_output() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bench-fat12.raw");
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_simulacrum"))
            .arg("recover")
            .arg(&source)
            .arg(&directory)
            .output()
            .unwrap()
    };
    for _ in 0..2 {
        let output = run();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    assert!(fs::read(directory.join("recovered.raw")).unwrap() == fs::read(&source).unwrap());
    OpenOptions::new()
        .write(true)
        .open(directory.join("recovered.raw"))
        .unwrap()
        .write_all(&[0xA5])
        .unwrap();
    let output = run();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("checkpoint does not match"));
}

#[test]
fn pause_during_validation_leaves_the_existing_job_unchanged() {
    use simulacrum::{
        operations::{RecoveryOptions, recover_raw_file},
        recovery::RecoveryPhase,
    };
    use std::ops::ControlFlow;

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let source =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bench-fat12.raw");
    let options = RecoveryOptions {
        duration: Duration::from_secs(15),
        retry_interrupted: false,
    };
    let attempt = recover_raw_file(&source, &directory, options, |_| ControlFlow::Break(()));
    assert_eq!(attempt.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert!(!directory.exists());

    recover_raw_file(&source, &directory, options, |_| ControlFlow::Continue(())).unwrap();
    let journal = directory.join("ranges.log");
    OpenOptions::new()
        .append(true)
        .open(&journal)
        .unwrap()
        .write_all(&[2; 20])
        .unwrap();
    let before = fs::read(&journal).unwrap();
    let interrupted = recover_raw_file(&source, &directory, options, |progress| {
        if progress.phase == RecoveryPhase::VerifyOutput && progress.recovered_bytes > 0 {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    })
    .unwrap_err();
    assert_eq!(interrupted.kind(), io::ErrorKind::Interrupted);
    assert_eq!(fs::read(&journal).unwrap(), before);
    let resumed =
        recover_raw_file(&source, &directory, options, |_| ControlFlow::Continue(())).unwrap();
    assert_eq!(resumed.stop, Stop::Complete);
    assert_eq!(fs::read(&journal).unwrap().len(), before.len() - 20);
}

#[test]
fn salvage_exports_verified_blocks_without_changing_a_damaged_job() {
    use simulacrum::archive::Archive;

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let archive_path = scratch.path().join("archive");
    let restored = scratch.path().join("salvaged.raw");
    let mut disk = Disk::new(16);
    {
        let mut job = FileJob::open(&directory, disk.bytes.len() as u64, [1; 32]).unwrap();
        assert_eq!(
            recover(&mut job, &mut disk, limits()).unwrap().stop,
            Stop::Complete
        );
    }
    let raw = directory.join("recovered.raw");
    let journal = directory.join("ranges.log");
    let mut damaged = disk.bytes.clone();
    damaged[2520] ^= 0xFF;
    fs::write(&raw, &damaged).unwrap();
    let log = fs::read(&journal).unwrap();
    let export = || {
        let mut command = Command::new(env!("CARGO_BIN_EXE_simulacrum"));
        command.arg("export-job").arg(&directory).arg(&archive_path);
        command
    };
    assert!(!export().output().unwrap().status.success());
    assert!(!archive_path.exists());
    let result = export().arg("--salvage").output().unwrap();
    assert_eq!(result.status.code(), Some(3));
    assert!(
        String::from_utf8_lossy(&result.stdout)
            .contains("Output failed checkpoint verification: offset 2048")
    );
    assert_eq!(fs::read(&raw).unwrap(), damaged);
    assert_eq!(fs::read(&journal).unwrap(), log);
    let archive = Archive::open(&archive_path).unwrap();
    archive.verify().unwrap();
    assert_eq!(archive.recovered(), 6144);
    assert!(archive.restore(&restored, false).is_err());
    archive.restore(&restored, true).unwrap();
    let output = fs::read(restored).unwrap();
    assert_eq!(&output[..2048], &disk.bytes[..2048]);
    assert_eq!(&output[2048..4096], &[0; 2048]);
    assert_eq!(&output[4096..], &disk.bytes[4096..]);

    // A bad interior journal record must still fail even in salvage mode.
    let mut corrupted_log = log;
    corrupted_log[90] ^= 0xFF;
    fs::write(journal, corrupted_log).unwrap();
    assert!(FileJob::salvage_snapshot(&directory).is_err());
}

#[test]
fn partial_archive_excludes_uncommitted_output_and_retains_bad_sectors() {
    use sha2::{Digest, Sha256};
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let archive = scratch.path().join("archive");
    let mut disk = Disk::new(16);
    disk.bad = 0..512;
    let size = disk.bytes.len() as u64;
    {
        let mut job = FileJob::open(&directory, size, [2; 32]).unwrap();
        let report = recover(&mut job, &mut disk, limits()).unwrap();
        assert_eq!(
            report.missing,
            [Range {
                offset: 0,
                len: 512
            }]
        );
        assert_eq!(report.unreadable, report.missing);
    }
    // Uncommitted bytes are not valid, even when present in the raw output.
    OpenOptions::new()
        .write(true)
        .open(directory.join("recovered.raw"))
        .unwrap()
        .write_all(&[0xA5; 512])
        .unwrap();
    let mut journal = OpenOptions::new()
        .append(true)
        .open(directory.join("ranges.log"))
        .unwrap();
    journal.write_all(&[1; 12]).unwrap();
    let original_len = journal.metadata().unwrap().len();
    drop(journal);

    let cli = env!("CARGO_BIN_EXE_simulacrum");
    let status = Command::new(cli)
        .arg("job-status")
        .arg(&directory)
        .output()
        .unwrap();
    assert_eq!(status.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&status.stdout).contains("Unreadable on last sector attempt"));
    let result = Command::new(cli)
        .arg("export-job")
        .arg(&directory)
        .arg(&archive)
        .output()
        .unwrap();
    assert_eq!(
        result.status.code(),
        Some(3),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let restored = scratch.path().join("restored.raw");
    assert!(
        Command::new(cli)
            .arg("restore")
            .arg(archive.join("disk.vhdx"))
            .arg(&restored)
            .status()
            .unwrap()
            .success()
    );
    let bytes = fs::read(restored).unwrap();
    assert!(bytes[..512].iter().all(|&byte| byte == 0));
    assert_eq!(bytes[512..], disk.bytes[512..]);
    let manifest = fs::read_to_string(archive.join("recovery.tsv")).unwrap();
    assert!(manifest.contains("state\tpartial\n"));
    assert!(manifest.contains("missing\t0\t512\nunreadable\t0\t512\n"));
    assert!(manifest.contains(&format!("logical_sha256\t{:x}\n", Sha256::digest(&bytes))));
    assert_eq!(
        fs::metadata(directory.join("ranges.log")).unwrap().len(),
        original_len
    );
}

#[test]
fn older_job_still_resumes_and_exports_with_unknown_sector_size() {
    use sha2::{Digest, Sha256};
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    fs::create_dir(&directory).unwrap();
    let mut disk = Disk::new(8);
    let size = disk.bytes.len() as u64;
    let id = [3; 32];
    let mut header = b"SIMRES01".to_vec();
    header.extend_from_slice(&size.to_le_bytes());
    header.extend_from_slice(&id);
    let checksum = Sha256::digest(&header);
    header.extend_from_slice(&checksum);
    fs::write(directory.join("ranges.log"), header).unwrap();
    fs::write(directory.join("recovered.raw"), vec![0; size as usize]).unwrap();
    {
        let mut job = FileJob::open(&directory, size, id).unwrap();
        assert_eq!(
            recover(&mut job, &mut disk, limits()).unwrap().stop,
            Stop::Complete
        );
    }
    let snapshot = FileJob::snapshot(&directory).unwrap();
    let archive = scratch.path().join("archive");
    assert_eq!(snapshot.export(&archive).unwrap(), "disk.raw");
    assert_eq!(fs::read(archive.join("disk.raw")).unwrap(), disk.bytes);
    assert!(
        fs::read_to_string(archive.join("recovery.tsv"))
            .unwrap()
            .contains("logical_sector_bytes\tunknown")
    );
    assert_eq!(
        snapshot.export(&archive).unwrap_err().kind(),
        io::ErrorKind::AlreadyExists
    );
}

#[test]
fn journaled_clone_resumes_and_rejects_changed_targets_without_writing() {
    use simulacrum::transfer::{Geometry, RestoreTarget};
    use std::sync::{Arc, Mutex};

    struct Target(Arc<Mutex<Vec<u8>>>);
    impl RestoreTarget for Target {
        fn geometry(&self) -> Geometry {
            Geometry {
                bytes: self.0.lock().unwrap().len() as u64,
                sector_bytes: 512,
            }
        }

        fn write_exact_at(&mut self, offset: u64, bytes: &[u8]) -> io::Result<()> {
            let offset = offset as usize;
            self.0.lock().unwrap()[offset..offset + bytes.len()].copy_from_slice(bytes);
            Ok(())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }

        fn read_exact_at(&mut self, offset: u64, bytes: &mut [u8]) -> io::Result<()> {
            let offset = offset as usize;
            bytes.copy_from_slice(&self.0.lock().unwrap()[offset..offset + bytes.len()]);
            Ok(())
        }
    }

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("clone");
    let mut source = Disk::new(20);
    let storage = Arc::new(Mutex::new(vec![0xca; source.bytes.len()]));
    let open = |id| {
        TargetJob::open_target_checked(
            &directory,
            Target(Arc::clone(&storage)),
            [4; 32],
            id,
            |_| Ok(()),
        )
    };
    source.disconnect_at = Some(2048);
    {
        let mut job = open([5; 32]).unwrap();
        let report = recover(&mut job, &mut source, limits()).unwrap();
        assert_eq!(report.stop, Stop::Unavailable(io::ErrorKind::NotConnected));
        assert_eq!(report.recovered_bytes, 2048);
    }
    assert!(open([6; 32]).is_err());
    storage.lock().unwrap()[0] ^= 1;
    assert!(
        open([5; 32])
            .err()
            .unwrap()
            .to_string()
            .contains("checkpoint does not match")
    );
    storage.lock().unwrap()[0] ^= 1;

    source.disconnect_at = None;
    source.attempts.clear();
    {
        let mut job = open([5; 32]).unwrap();
        let report = recover(&mut job, &mut source, limits()).unwrap();
        assert_eq!(
            report.suspect,
            [Range {
                offset: 2048,
                len: 2048
            }]
        );
        assert!(source.attempts.iter().all(|range| range.start >= 4096));
        assert!(job.verify_target().is_err());
    }
    assert!(
        storage.lock().unwrap()[2048..4096]
            .iter()
            .all(|&byte| byte == 0xca)
    );
    let mut job = open([5; 32]).unwrap();
    job.retry_interrupted().unwrap();
    assert_eq!(
        recover(&mut job, &mut source, limits()).unwrap().stop,
        Stop::Complete
    );
    job.verify_target().unwrap();
    assert_eq!(*storage.lock().unwrap(), source.bytes);
}

#[test]
fn one_retry_per_run_still_reaches_later_sectors_and_refines_coarse_failures() {
    use std::collections::BTreeSet;

    struct MostlyUnreadable {
        probes: Vec<(u64, u64)>,
    }
    impl Source for MostlyUnreadable {
        fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), ReadFailure> {
            self.probes.push((offset, bytes.len() as u64));
            if offset == 13 * 512 && bytes.len() == 512 {
                bytes.fill(99);
                Ok(())
            } else {
                Err(ReadFailure::Media)
            }
        }
    }

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let mut source = MostlyUnreadable { probes: Vec::new() };
    let mut limits = limits();
    let open = || FileJob::open(&directory, 16 * 512, [9; 32]).unwrap();
    limits.retry_reads = 0;
    recover(&mut open(), &mut source, limits).unwrap();
    source.probes.clear();
    limits.retry_reads = 1;
    limits.retry_reads_per_region = 1;
    for _ in 0..40 {
        let report = recover(&mut open(), &mut source, limits).unwrap();
        if report.recovered_bytes != 0 {
            assert_eq!(report.recovered_bytes, 512);
            assert!(source.probes.contains(&(13 * 512, 512)));
            let coarse: Vec<_> = source.probes.iter().filter(|range| range.1 > 512).collect();
            assert_eq!(coarse.len(), coarse.iter().collect::<BTreeSet<_>>().len());
            return;
        }
    }
    panic!("small retry budgets never reached the recoverable sector");
}

#[test]
fn progress_callback_can_pause_at_a_checkpoint_and_resume_cleanly() {
    use simulacrum::recovery::{RecoveryPhase, recover_with_progress};
    use std::ops::ControlFlow;

    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let mut disk = Disk::new(16);
    let size = disk.bytes.len() as u64;
    let mut updates = Vec::new();
    {
        let mut job = FileJob::open(&directory, size, [7; 32]).unwrap();
        let report = recover_with_progress(&mut job, &mut disk, limits(), |progress| {
            updates.push((
                progress.phase,
                progress.next_offset,
                progress.recovered_bytes,
            ));
            if progress.recovered_bytes >= 2048 {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        })
        .unwrap();
        assert_eq!(report.stop, Stop::Cancelled);
        assert_eq!(report.recovered_bytes, 2048);
        assert!(report.suspect.is_empty());
        assert_eq!(
            updates,
            [
                (RecoveryPhase::Sweep, 0, 0),
                (RecoveryPhase::Sweep, 2048, 2048)
            ]
        );
    }
    disk.attempts.clear();
    let mut job = FileJob::open(&directory, size, [7; 32]).unwrap();
    assert_eq!(
        recover(&mut job, &mut disk, limits()).unwrap().stop,
        Stop::Complete
    );
    assert_eq!(disk.attempts[0].start, 2048);
}

#[test]
fn archive_preserves_4k_logical_sector_size_and_restores_raw_bytes() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("job");
    let archive = scratch.path().join("archive");
    let mut disk = Disk::new(24);
    let size = disk.bytes.len() as u64;
    let identity = [27; 32];
    let limits = Limits {
        sector_bytes: 4096,
        block_bytes: 4096,
        max_skip_bytes: 8192,
        ..Limits::default()
    };
    {
        let mut job = FileJob::open_checked(&directory, size, 4096, identity, |_| Ok(())).unwrap();
        assert_eq!(
            recover(&mut job, &mut disk, limits).unwrap().stop,
            Stop::Complete
        );
    }
    assert!(FileJob::open(&directory, size, identity).is_err());
    let snapshot = FileJob::snapshot(&directory).unwrap();
    assert_eq!(snapshot.export(&archive).unwrap(), "disk.raw");
    let archive = simulacrum::archive::Archive::open(&archive).unwrap();
    assert_eq!(archive.complete_geometry().unwrap().sector_bytes, 4096);
    let restored = scratch.path().join("restored.raw");
    archive.restore(&restored, false).unwrap();
    assert_eq!(fs::read(restored).unwrap(), disk.bytes);
}
