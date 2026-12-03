//! File-only abrupt termination fixture. The prepare phase deliberately waits
//! for a process kill or a forced power-off from an isolated VM's host.

use super::*;
use crate::recovery::{Limits, ReadFailure, Source, recover};
use std::{
    process::{Command, Stdio},
    thread,
    time::{Duration, Instant},
};

const CASES: &[&str] = &[
    #[cfg(windows)]
    "initialize-output",
    "initialize-complete",
    "read-armed",
    "payload-partial",
    "payload-flushed",
    "commit-torn",
    "commit-complete",
];
const TEST_NAME: &str = "recovery::journal::powercut::vm_powercut_fixture";
const SIZE: u64 = 1536;
const ID: [u8; 32] = [0xac; 32];
const FIRST: Range = Range {
    offset: 0,
    len: 512,
};
const SECOND: Range = Range {
    offset: 512,
    len: 512,
};

fn prepare(root: &Path, cut: &str) -> ! {
    fs::create_dir(root).expect("choose a fresh fixture directory");
    let job_path = root.join("job");
    if cut == "initialize-output" {
        initialize_job(&job_path, |staged| {
            let output = File::create_new(staged.join("recovered.raw"))?;
            output.set_len(SIZE)?;
            output.sync_all()?;
            ready(root, cut);
        })
        .unwrap();
        panic!("the unfinished job was unexpectedly initialized");
    }
    let mut job = FileJob::open(&job_path, SIZE, ID).unwrap();
    if cut == "initialize-complete" {
        ready(root, cut);
    }
    job.begin(FIRST).unwrap();
    job.save(FIRST, &[1; 512]).unwrap();
    job.begin(SECOND).unwrap();
    match cut {
        "read-armed" => {}
        "payload-partial" => job.output.persist(SECOND.offset, &[2; 256]).unwrap(),
        "payload-flushed" => job.output.persist(SECOND.offset, &[2; 512]).unwrap(),
        "commit-torn" => {
            job.output.persist(SECOND.offset, &[2; 512]).unwrap();
            let record = encode_record(SAVED, SECOND, digest(&[2; 512]));
            job.journal.write_all(&record[..64]).unwrap();
            job.journal.sync_all().unwrap();
        }
        "commit-complete" => job.save(SECOND, &[2; 512]).unwrap(),
        _ => panic!("unsupported crash boundary"),
    }
    ready(root, cut);
}

fn ready(root: &Path, cut: &str) -> ! {
    let mut marker = File::create_new(root.join("ready")).unwrap();
    marker.write_all(cut.as_bytes()).unwrap();
    marker.sync_all().unwrap();
    println!("READY {cut}. Force off only this disposable VM from its host.");
    io::stdout().flush().unwrap();
    loop {
        thread::park();
    }
}

struct FixtureSource {
    starts: Vec<u64>,
}

impl Source for FixtureSource {
    fn read(&mut self, offset: u64, bytes: &mut [u8]) -> Result<(), ReadFailure> {
        self.starts.push(offset);
        bytes.fill((offset / 512 + 1) as u8);
        Ok(())
    }
}

fn verify(root: &Path, cut: &str) {
    assert_eq!(fs::read_to_string(root.join("ready")).unwrap(), cut);
    let job_path = root.join("job");
    if cut == "initialize-output" {
        assert_eq!(
            fs::symlink_metadata(&job_path).unwrap_err().kind(),
            io::ErrorKind::NotFound
        );
    } else if cut == "initialize-complete" {
        assert_eq!(
            FileJob::snapshot(&job_path)
                .unwrap()
                .into_report()
                .recovered_bytes,
            0
        );
    }
    let mut job = FileJob::open(&job_path, SIZE, ID).unwrap();
    let limits = Limits {
        block_bytes: 512,
        max_skip_bytes: 512,
        ..Limits::default()
    };
    let mut source = FixtureSource { starts: Vec::new() };
    let report = recover(&mut job, &mut source, limits).unwrap();
    if cut.starts_with("initialize-") {
        assert_eq!(source.starts, [0, 512, 1024]);
        assert_eq!(report.stop, Stop::Complete);
        assert!(report.suspect.is_empty());
    } else {
        // The first checkpoint must survive. The only immediate read is the
        // never-tried final sector, regardless of the second sector's outcome.
        assert_eq!(source.starts, [1024]);
        if cut == "commit-complete" {
            assert_eq!(report.stop, Stop::Complete);
            assert!(report.suspect.is_empty());
        } else {
            assert_eq!(report.stop, Stop::Incomplete);
            assert_eq!(report.recovered_bytes, 1024);
            assert_eq!(report.suspect, [SECOND]);
            assert_eq!(report.missing, [SECOND]);
            source.starts.clear();
            job.retry_interrupted().unwrap();
            let report = recover(&mut job, &mut source, limits).unwrap();
            assert_eq!(source.starts, [512]);
            assert_eq!(report.stop, Stop::Complete);
        }
    }
    drop(job);
    let output = fs::read(job_path.join("recovered.raw")).unwrap();
    assert_eq!(output, [[1; 512], [2; 512], [3; 512]].concat());
}

#[test]
#[ignore = "run manually for an abrupt Windows VM shutdown or from the process-kill matrix"]
fn vm_powercut_fixture() {
    let root = std::env::var_os("SIMULACRUM_POWERCUT_ROOT").expect("set a fixture root");
    let root = Path::new(&root);
    let cut = std::env::var("SIMULACRUM_POWERCUT_CASE").expect("set a crash boundary");
    assert!(CASES.contains(&cut.as_str()), "unsupported crash boundary");
    match std::env::var("SIMULACRUM_POWERCUT_PHASE").as_deref() {
        Ok("prepare") => prepare(root, &cut),
        Ok("verify") => verify(root, &cut),
        _ => panic!("set SIMULACRUM_POWERCUT_PHASE to prepare or verify"),
    }
}

#[test]
fn checkpoint_cut_matrix_survives_process_termination() {
    let scratch = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    for &cut in CASES {
        let root = scratch.path().join(cut);
        let mut worker = Command::new(&exe)
            .args([TEST_NAME, "--exact", "--ignored"])
            .env("SIMULACRUM_POWERCUT_ROOT", &root)
            .env("SIMULACRUM_POWERCUT_CASE", cut)
            .env("SIMULACRUM_POWERCUT_PHASE", "prepare")
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        let ready = root.join("ready");
        let mut reached = false;
        while Instant::now() < deadline && worker.try_wait().unwrap().is_none() {
            // Avoid terminating between creation of the marker and its write.
            if fs::read_to_string(&ready).is_ok_and(|marker| marker == cut) {
                reached = true;
                break;
            }
            thread::sleep(Duration::from_millis(20));
        }
        let _ = worker.kill();
        worker.wait().unwrap();
        assert!(reached, "worker never reached {cut}");
        verify(&root, cut);
    }
}
