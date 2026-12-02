# Development setup

## Required

1. Git for Windows.
2. Rust installed through rustup, using the stable x86_64-pc-windows-msvc
   toolchain. Include rustfmt and Clippy.
3. Visual Studio Build Tools with the Desktop development with C++ workload,
   x64/x86 MSVC tools, and a Windows SDK. The full Visual Studio IDE is optional.

Official setup: https://learn.microsoft.com/en-us/windows/dev-environment/rust/setup

Once installed, verify with:

```powershell
git --version
rustup show
rustc --version
cargo --version
rustup component add rustfmt clippy
```

## Recommended

- VS Code with rust-analyzer, or another Rust-capable editor.
- GitHub CLI for pull requests and CI inspection; Git alone can push commits.
- A Windows VM with disposable virtual disks for restore and clone testing.
- Dedicated disposable physical disks and a USB/SATA adapter for hot-swap tests.
- WinDbg and Sysinternals Process Monitor when native I/O debugging is needed.

Start tests with file-backed disk fixtures. Physical-disk write tests must use
explicitly selected disposable targets. Never infer write authorization from a
disk number alone; validate device identity immediately before writing.

## Repository workflow

Remote: https://github.com/seangoozey/simulacrum

Keep completed development work committed and pushed to origin. Do not force-push
or overwrite remote changes. Fetch before integrating remote work and report
authentication or push failures explicitly. Do not commit secrets, generated
build output, or large disk images. Store small deterministic archive fixtures
under version control when format implementation begins.

## File-only prototype

Use a stable Rust toolchain at version 1.96 or later. The CLI works with
regular files and requires an output filesystem that supports hard links, such
as NTFS. Keep input files unchanged during conversion. Each conversion verifies
the logical bytes before publishing its output and refuses to replace an
existing file. The prototype writes standalone dynamic VHDX with 512-byte
logical sectors. It has no physical disk or partition editing commands.

```powershell
cargo run --locked -- image tests/fixtures/bench-fat12.raw bench.vhdx
cargo run --locked -- verify tests/fixtures/bench-fat12.raw bench.vhdx
cargo run --locked -- restore bench.vhdx restored.raw
```

The regression fixtures are a synthetic 3 MiB MBR disk with one FAT12 partition
and its standalone VHDX counterpart. The volume contains `RECOVER.TXT` with a
known payload. Keep the checked-in VHDX unchanged so future builds restore the
same archive. Windows CI tests restoration and attempts a native, read-only
mount of a freshly generated fixture. To repeat the native check, use an
elevated PowerShell session:

```powershell
./tests/windows-mount.ps1 -ImagePath bench.vhdx
```

7-Zip can also recover `RECOVER.TXT` independently from the VHDX.

### Resumable recovery prototype

```powershell
cargo run --locked -- recover tests/fixtures/bench-fat12.raw bench-job 300
```

Run the same command again to resume. Use a job directory on healthy local
storage. Keep the input unchanged and keep `recovered.raw` with `ranges.log`.
The prototype hashes the entire source file before opening a job to check its
identity. This is for file testing. A future physical-disk adapter will need
an identity check that works without reading the entire failing disk.

An incomplete run returns exit code 3 and prints the missing byte ranges.
The working raw image may contain zeros or unconfirmed bytes in these ranges.
Only a complete job establishes that the entire image was recovered.
After an interruption the normal command defers suspect ranges. Use
`recover-retry` with the same arguments to explicitly make them eligible.
If committed output fails verification, the prototype stops and preserves
the job. The optional seconds argument sets the elapsed limit checked between
attempts. A read has its own deadline, and initial hashing and journal
verification occur before the recovery timer starts.

The recovery tests inject intermittent failures, long bad regions, a stalled
worker, a disconnect, and a torn checkpoint. The prototype isolates late
reads in a worker thread and has no physical device or kernel cancellation
integration. Reboot testing in a disposable Windows VM remains a separate
acceptance check.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

## Read-only Windows disk inventory

```powershell
cargo run --locked -- disks
cargo run --locked -- watch-disks 60
```

The command lists currently present disk interfaces, disk numbers, sizes,
logical sector sizes, and models. It requests device metadata without reading
sectors. Disk numbers are temporary. A reported descriptor fingerprint is
advisory, and duplicate or missing identifying metadata is flagged. An
incomplete metadata scan returns exit code 3 and prints the devices it could
query. Recovery still takes raw files as its source.

The watcher uses Windows Plug and Play notifications for arrival and removal.
Windows CI attaches and detaches a read-only VHDX to exercise these
notifications. An event queue overflow signals that the inventory needs to
be refreshed.

The experimental Windows source adapter opens a disk with read access only,
rechecks its fingerprint on the opened handle, and uses aligned unbuffered
reads. The test runner compares sectors from a disposable read-only VHDX mount
with the original raw fixture. The adapter is not connected to a physical
recovery CLI yet. Descriptor fingerprints are provisional and devices that
present ambiguous metadata need stronger identity checks.
