# Simulacrum development roadmap

The critical path is recoverable physical-disk imaging. Build and verify
the read path before enabling physical writes.

| Stage | Deliverable | Evidence before proceeding |
| --- | --- | --- |
| Archive baseline | Standalone VHDX creation and restoration | Byte-for-byte round trip, retained archive fixture, independent Windows mount |
| Recovery baseline | File-backed recovery with durable checkpoints and bounded retries | Fault injection for failed reads, lost devices, late I/O, torn records, and abrupt process death |
| Windows disk discovery | Read-only inventory and detection of device changes | Device metadata works without reading sectors; a missing or duplicate identity cannot authorize automatic resume |
| Windows source reads | Read-only disk adapter bound to the verified opened device | Correct geometry and media-error mapping, bounded response on a stalled read, removal and reconnect on disposable hardware, and rejection of a different disk reusing the same number |
| Recovery after reboot | Resume from healthy storage after abrupt Windows interruption | Power off a disposable VM at read, write, and journal boundaries; preserve committed data, verify the output, and defer the suspect read |
| Recovery archives | Export complete and partial jobs with documented recovery metadata | Independent mounting and restoration; gaps are explicit and their offsets survive export; old archives still restore |
| Restore and clone | Explicit physical target selection and verification | Tests on disposable drives for target identity, wrong-device protection, partial writes, disconnects, and end-to-end bootability |

The next work sequence is native discovery, binding a read-only handle to its
device identity, and testing the adapter against a disposable virtual disk.
Keep raw physical writes out of the test path until a specific target is
authorized. When hardware or reboot testing is unavailable, advance the
simulation and CI coverage and record which behavior still needs a bench test.

After recovery and target validation are reliable, evaluate allocation-aware
copying, smaller-target migration, compression, and the repair-bench GUI
against the existing project scope. Preserve continued support for every
released archive format throughout.
