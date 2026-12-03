use sha2::{Digest, Sha256};
use simulacrum::{archive::Archive, recovery::Range};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

const V1_REPORT: &str = include_str!("fixtures/recovery-v1.tsv");
const V1_IMAGE: &[u8] = include_bytes!("fixtures/bench-fat12.vhdx");
const V1_RAW: &[u8] = include_bytes!("fixtures/bench-fat12.raw");

fn cli(command: &str, args: &[&Path]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_simulacrum"))
        .arg(command)
        .args(args)
        .output()
        .unwrap()
}

#[test]
fn restores_oldest_recovery_archive_and_refuses_overwrite() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path().join("archive");
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("recovery.tsv"), V1_REPORT).unwrap();
    fs::write(directory.join("disk.vhdx"), V1_IMAGE).unwrap();
    assert!(cli("verify-archive", &[&directory]).status.success());
    let output = scratch.path().join("restored.raw");
    assert!(
        cli("restore-archive", &[&directory, &output])
            .status
            .success()
    );
    assert!(fs::read(&output).unwrap() == V1_RAW);
    assert_eq!(
        cli("restore-archive", &[&directory, &output]).status.code(),
        Some(1)
    );
    assert!(fs::read(&output).unwrap() == V1_RAW);
}

fn raw_report(bytes: &[u8], state: &str, recovered: usize, records: &str) -> String {
    format!(
        "SIMULACRUM-RECOVERY\t1\nimage\tdisk.raw\nstate\t{state}\nsize_bytes\t{}\nlogical_sector_bytes\t512\nrecovered_bytes\t{recovered}\nlogical_sha256\t{:x}\n{records}",
        bytes.len(),
        Sha256::digest(bytes)
    )
}

#[test]
fn partial_restore_requires_opt_in_and_preserves_zeros() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path();
    let mut bytes = [0; 1024];
    bytes[..512].fill(0xC5);
    fs::write(directory.join("disk.raw"), bytes).unwrap();
    fs::write(
        directory.join("recovery.tsv"),
        raw_report(
            &bytes,
            "partial",
            512,
            "missing\t512\t512\nsuspect\t512\t512\nunreadable\t512\t512\n",
        ),
    )
    .unwrap();
    let archive = Archive::open(directory).unwrap();
    let gap = Range {
        offset: 512,
        len: 512,
    };
    assert_eq!(archive.missing_ranges(), &[gap]);
    assert_eq!(archive.unreadable_ranges(), &[gap]);
    drop(archive);
    let output = directory.join("restored.raw");
    assert_eq!(cli("verify-archive", &[directory]).status.code(), Some(3));
    assert_eq!(
        cli("restore-archive", &[directory, &output]).status.code(),
        Some(1)
    );
    assert!(!output.exists());
    assert_eq!(
        cli(
            "restore-archive",
            &[directory, &output, Path::new("--allow-partial")]
        )
        .status
        .code(),
        Some(3),
    );
    assert_eq!(fs::read(output).unwrap(), bytes);
}

#[test]
fn a_tampered_payload_is_never_published() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path();
    let bytes = [0u8; 1024];
    fs::write(
        directory.join("recovery.tsv"),
        raw_report(&bytes, "complete", 1024, ""),
    )
    .unwrap();
    fs::write(directory.join("disk.raw"), [11u8; 1024]).unwrap();
    let output = directory.join("restored.raw");
    let result = cli("restore-archive", &[directory, &output]);
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&result.stderr).contains("SHA-256"));
    assert!(!output.exists());
}

#[test]
fn a_matching_digest_cannot_hide_invalid_missing_ranges() {
    let scratch = tempfile::tempdir().unwrap();
    let directory = scratch.path();
    let bytes = [42u8; 1024];
    fs::write(directory.join("disk.raw"), bytes).unwrap();
    let report = directory.join("recovery.tsv");
    for (records, expected) in [
        ("missing\t512\t512\n", "data in a missing range"),
        ("missing\t512\t512\nsuspect\t0\t512\n", "not contained"),
        ("missing\t0\t512\nmissing\t0\t512\n", "overlap"),
        ("missing\t512\t18446744073709551615\n", "exceeds geometry"),
    ] {
        fs::write(&report, raw_report(&bytes, "partial", 512, records)).unwrap();
        let result = cli("verify-archive", &[directory]);
        assert_eq!(result.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&result.stderr).contains(expected));
    }
}
