# Simulacrum development roadmap

The critical path is recoverable physical-disk imaging. The Windows CLI
preview now covers image, restore, healthy-disk cloning, and resumable
cloning. Real-drive and whole-system crash tests remain the release gates.

| Stage | Deliverable | Evidence before proceeding |
| --- | --- | --- |
| Archive baseline | Standalone VHDX creation and restoration | Byte-for-byte round trip, retained archive fixture, independent Windows mount |
| Recovery baseline | File-backed recovery with durable checkpoints and bounded retries | Fault injection for failed reads, lost devices, late I/O, torn records, and abrupt process death |
| Windows disk discovery | Read-only inventory and detection of device changes | Device metadata works without reading sectors; a missing or duplicate identity cannot authorize automatic resume |
| Windows source reads | Read-only disk adapter bound to the verified opened device | Correct geometry and media-error mapping, bounded response on a stalled read, removal and reconnect on disposable hardware, and rejection of a different disk reusing the same number |
| Recovery after reboot | Resume from healthy storage after abrupt Windows interruption | Power off a disposable VM at read, write, and journal boundaries; preserve committed data, verify the output, and defer the suspect read |
| Recovery archives | Export complete and partial jobs with documented recovery metadata | Independent mounting and restoration; gaps are explicit and their offsets survive export; old archives still restore |
| Restore and clone | Explicit physical target selection and verification | Tests on disposable drives for target identity, wrong-device protection, partial writes, disconnects, and end-to-end bootability |

Current Windows CI attaches and removes disposable VHDX disks, reads a
mounted source, and restores and clones to offline virtual targets. It also
mounts an exported VHDX independently of Simulacrum. Fixture and process
tests cover torn checkpoints, timeouts, interrupted reads, and output
verification. These tests cover Windows integration and simulated failures.

Next bench checks, in order:

1. Run the [power-off test matrix](windows-powercut.md) in a disposable Windows
   VM and record the storage cache configuration and results.
2. Verify active reads, removal, reconnect, and resume on a disposable drive
   using the intended USB and SATA adapters. Include an unstable source and a
   second drive with the same capacity.
3. Verify restore and clone on specifically authorized disposable drives.
   Include 512-byte and 4 KiB logical sectors, both GPT and MBR, and boot the
   restored disk with the original disconnected.
4. Use those results to tune timeouts, retry budgets, and checkpoint size.
   Measure throughput on a healthy drive and useful recovery on damaged regions.

The desktop preview covers resumable recovery, read-only device inventory,
and inspection, export, verification, and file restoration of recovery archives.
Physical-disk restore and cloning remain available in the CLI. After recovery
and target validation are reliable, evaluate further desktop workflows,
allocation-aware copying, smaller-target migration, and compression. Preserve
continued support for every released archive format throughout.
