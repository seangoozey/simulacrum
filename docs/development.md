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
logical sectors. These commands do not edit partitions.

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
Raw-file recovery hashes the entire source before opening a job. Physical
recovery uses hardware identity and geometry so it can validate the source
without reading all sectors.

An incomplete run returns exit code 3 and prints the missing byte ranges.
The working raw image may contain zeros or unconfirmed bytes in these ranges.
Only a complete job establishes that the entire image was recovered.
After an interruption the normal command defers suspect ranges. Use
`recover-retry` with the same arguments to explicitly make them eligible.
If committed output fails verification, the prototype stops and preserves
the job. The optional seconds argument sets the elapsed limit checked between
attempts. A read has its own deadline, and initial hashing and journal
verification occur before the recovery timer starts.
During recovery the CLI shows the current phase and committed byte count.
In a Windows console, Ctrl+C requests a pause at the next checkpoint boundary.
Raw source fingerprinting and checkpoint revalidation also report progress and
can pause between blocks. An in-progress device read waits for its usual
deadline. Run the same command again to continue.

The recovery tests inject intermittent failures, long bad regions, a stalled
worker, a disconnect, and a torn checkpoint. The prototype isolates late
reads in a worker thread. On Windows it requests cancellation of pending
synchronous I/O when a read times out. A driver can leave I/O pending, so
the job stops and the abandoned worker cannot publish any bytes. Reboot
testing in a disposable Windows VM remains a separate acceptance check.

```powershell
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

### Desktop preview

```powershell
cargo run --locked --features gui --bin simulacrum-gui
cargo clippy --locked --features gui --all-targets -- -D warnings
cargo test --locked --features gui
```

The desktop and CLI use the same recovery workflows and archive format. The
portable Windows ZIP includes both executables and the file-only quickstart.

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
query.

The CLI `disks` command and desktop Devices scans run in a separate copy of
the executable. Ordinary probes share four seconds. The parent allows seven
seconds after launch for a complete response, or 23 seconds for the explicit
20-second USB NVMe check. It reads one framed response without waiting for
process exit. A missing or truncated response fails the scan. Partial results
retain their errors and cannot enable desktop selection.

Windows may keep a terminated worker alive while a driver finishes I/O.
The next scan allows up to 250 ms for that worker to exit, then refuses to
start if it remains pending. This limit applies within one process.

### Checks before opening or resuming a physical job

The CLI and desktop request fresh isolated inventories for source, target,
job location and archive backing checks. Any missing metadata blocks the
operation, even if the selected disk appears in the partial list. USB NVMe
recovery first checks ordinary metadata without sending controller commands.
It still checks controller and namespace identity and retains the verified
source handle. A successful inventory alone never authorizes a disk.

Job directory resolution, validation of each opened output file and archive
backing checks each have a 15-second deadline. These checks use the original
handles or duplicates of them. On timeout, the app requests cancellation,
discards late results and refuses overlapping storage checks until the
previous check returns. Retry after the device responds or is safely removed.

Only inventory runs in a separate process. Handle checks and USB controller
queries still run on worker threads. A driver ignoring cancellation can
delay process exit. These deadlines do not cover file creation, journal
replay, data verification or output writes. Library callers outside the two
executables use in-process inventory unless they dispatch the worker protocol.

For Realtek 0BDA:9210 and JMicron 152D:0562, ordinary inventory withholds
bridge fingerprints. When **all** such enclosures contain NVMe media, use
[Check USB NVMe](controller-identity.md#usb-nvme-recovery-preview) or elevated
`disks --usb-nvme`. Its `usb-nvme:` fingerprint is for source recovery only.
The shorter `identify-disk` comparison tag cannot authorize any operation.

The watcher uses Windows Plug and Play notifications for arrival and removal.
Windows CI attaches and detaches a read-only VHDX to exercise these
notifications. An event queue overflow signals that the inventory needs to
be refreshed.
Active Windows reads and writes watch the selected device handle for removal
and ask Windows to cancel pending I/O when it disappears. Recovery leaves an
uncommitted range in the journal for operator review on the next run.

## Experimental Windows source recovery

Use an elevated terminal and confirm the source is offline or read-only in
Windows. List disk metadata with `disks --identity` (or the USB check above), identify the correct disk,
and copy its full fingerprint. Select a new job directory on separate healthy
local storage. For example:

```powershell
cargo run --locked -- recover-disk <disk-number> <fingerprint> D:\bench-job 300
```

The adapter rechecks identity on the opened file object and uses aligned
unbuffered reads. The journal and raw output must reside on one extent on a
different directly attached disk. The command rejects incomplete source
identity checks, duplicate fingerprints among connected disks, unverifiable
destinations, and job-file aliases. Descriptor fingerprints are provisional,
especially with bridges that report their own serial number. Verify the
physical drive before starting or resuming, and use a hardware write blocker
if the drive must remain immutable even if Windows configuration changes.

After a disconnect or restart, list disks again and verify the identity. Use
the current disk number, the original fingerprint, and the same job directory.
Use `recover-disk-retry` only when you want to retry a range that was in flight
during an interruption. The tool leaves output as a raw working file with
the associated journal. The Windows CI fixture is a disposable virtual disk.
The [guest power-off matrix](windows-powercut.md#results) passed. Use the
[hot-swap procedure](hot-swap.md) for the remaining physical source checks.

## Inspect and export a recovery job

```powershell
cargo run --locked -- job-status bench-job
cargo run --locked -- export-job bench-job bench-archive
cargo run --locked -- verify-archive bench-archive
cargo run --locked -- restore-archive bench-archive bench-restored.raw
```

Both commands verify committed output against the journal without opening the
source. Stop the recovery job first. Export to a new directory on healthy
storage. A partial export is usable and returns exit code 3, the same as
inspecting an incomplete job. A complete job returns 0. An error returns 1.
Keep the image together with its [recovery report](recovery-archive.md).

Verification checks the report's geometry, missing ranges, and logical
SHA-256. Restore publishes a new raw file only after the staged copy passes
those checks and refuses to replace an existing path. For partial archives,
pass `--allow-partial` to restore. A verified partial archive or partial
restore returns exit code 3, and the archive report identifies the gaps.

## Experimental Windows disk restore

Use a complete recovery archive with a recorded logical sector size. An
elevated Windows terminal can restore it to an offline, writable target
with exactly the same byte capacity and sector size. Inspect the current
disk number and fingerprint with `disks --identity` and verify the target
before explicitly authorizing its overwrite.

```powershell
cargo run --locked -- restore-disk bench-archive <target-number> <target-fingerprint> --overwrite-target
```

The target stays offline. The command refuses boot, system, and clustered
disks and the disks holding the archive. It verifies the archive before
writing, then flushes and reads back the entire target. An interrupted
restore may leave the target partially written. Keep it offline and use
the verified archive again. This command does not resize partitions or
test bootability.

For a stable, readable source disk, direct cloning uses the same target
authorization and exact geometry checks:

```powershell
cargo run --locked -- clone-disk <source-number> <source-fingerprint> <target-number> <target-fingerprint> --overwrite-target
```

Keep the source offline or write-protected. This command copies directly
without an intermediate image, flushes the target, and verifies its entire
contents against the bytes read from the source. A media error stops direct
cloning and reports an incomplete target. Restore and clone request cancellation if a target
operation exceeds 15 seconds. An outstanding write may still complete in
the driver after timeout, so keep the target offline and recheck it before
attempting another operation.

For a failing source, use resumable direct cloning with a journal directory
on a third, healthy local disk. No working image is created:

```powershell
cargo run --locked -- clone-recover <source-number> <source-fingerprint> <target-number> <target-fingerprint> D:\clone-job --overwrite-target 300
```

The journal binds both fingerprints and the disk geometry. Run the same
command with the current disk numbers to continue. Use `clone-recover-retry`
to revisit ranges that were in flight during an interruption. The job verifies
previously committed target bytes before resuming and reads back all committed
ranges before reporting completion. A partial clone can still contain old
target bytes in the missing ranges. Keep it offline and keep the journal.
