# Simulacrum

A Windows-native disk imaging and cloning utility for repair benches.

## Scope

- Disk to archived image, archived image to disk, and direct disk cloning.
- Robust device arrival, removal, and identity validation during hot swapping.
- [Fault-resistant recovery](docs/recovery.md) for failing disks, with bounded
  retries, durable progress, and explicit reporting of missing data.
- Raw copying and allocation-aware copying; GPT and MBR support.
- Integrity verification, explicit read-error reporting, and cancellation.
- No scheduling, incremental backups, accounts, or network dependency.
- No Acronis TIB compatibility requirement.

Rust is the preferred implementation language, targeting Windows 10/11 x64.
VHDX, Zstandard compression, and egui/eframe are provisional design choices.
Licensing remains undecided.

## Archive durability

Every release must restore archives from every previously released format.
Formats must be versioned, openly documented, and recoverable independently
of Simulacrum. Existing archives must never require migration. Release checks
must include restoration and integrity tests against permanent format fixtures.
Compressed packaging must preserve an independently documented recovery path.

## Development

The Windows preview includes a desktop recovery workspace and a CLI. The
desktop app can recover a raw file or disk, inspect a recovery job, export and
verify an archive, and restore it to a raw file. The CLI also supports resumable
disk cloning and guarded physical disk restore.
Recovery archives include a [documented recovery report](docs/recovery-archive.md).
See [development setup and CLI examples](docs/development.md).
The [roadmap](docs/roadmap.md) gives the implementation order and acceptance checks.
The [UI design catalogue](docs/ui_design.md) links to the authoritative Canva
design and tracks implementation status.

Passing Windows CI runs on `main` publish a portable x64 preview in the
[Actions artifacts](https://github.com/seangoozey/simulacrum/actions).
See the [file-only quickstart](docs/quickstart.md) for a first run.
