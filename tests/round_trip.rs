use std::{fs, path::Path, process::Command};

fn cli(command: &str, source: &Path, destination: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_simulacrum"))
        .arg(command)
        .arg(source)
        .arg(destination)
        .output()
        .expect("launch Simulacrum")
}

#[test]
fn partitioned_disk_round_trip() {
    let scratch = tempfile::tempdir().unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/bench-fat12.raw");
    let image = scratch.path().join("bench.vhdx");
    let restored = scratch.path().join("restored.raw");
    for (command, input, output) in [
        ("image", &source, &image),
        ("verify", &source, &image),
        ("restore", &image, &restored),
    ] {
        let result = cli(command, input, output);
        assert!(
            result.status.success(),
            "{command}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
    let expected = fs::read(&source).unwrap();
    assert!(fs::read(&restored).unwrap() == expected);

    assert!(!cli("restore", &image, &restored).status.success());
    assert!(fs::read(&restored).unwrap() == expected);

    let mut altered = expected;
    altered[1024 * 1024] ^= 1;
    fs::write(&restored, altered).unwrap();
    let mismatch = cli("verify", &restored, &image);
    assert!(!mismatch.status.success());
    assert!(String::from_utf8_lossy(&mismatch.stderr).contains("differ"));
}

#[test]
fn restore_checked_in_archive() {
    let scratch = tempfile::tempdir().unwrap();
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let restored = scratch.path().join("restored.raw");
    let result = cli("restore", &fixture.join("bench-fat12.vhdx"), &restored);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(fs::read(restored).unwrap() == fs::read(fixture.join("bench-fat12.raw")).unwrap());
}
