# Simulacrum

A Windows-native disk imaging and cloning utility for repair benches.

## Scope

- Disk to archived image, archived image to disk, and direct disk cloning.
- Robust device arrival, removal, and identity validation during hot swapping.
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

See [development setup](docs/development.md). This repository currently contains
project requirements and setup documentation; the imaging engine is not implemented.
