# Simulacrum feature list

Use this list to capture ideas and track work across Codex sessions. See the
[roadmap](roadmap.md) for implementation order and release gates. Update the
status in the table as work moves and add an issue or PR link when there is one.

| Status | Meaning |
| --- | --- |
| Complete | Implemented and covered by the current automated checks. Physical bench checks are tracked below. |
| WIP | Available as a preview or still missing part of the intended workflow. |
| Planned | A candidate for implementation with a concrete next step. |
| Reasonable | A feasible idea to scope before scheduling. |
| Wishful | An idea to explore before committing to a design. |
| Pie in the sky | A speculative idea with substantial technical unknowns. |

## Imaging, cloning, and recovery

| Feature | Status | Current state or next step |
| --- | --- | --- |
| Standalone VHDX imaging and file restore | Complete | File-backed round trips, a retained archive fixture, and an independent Windows mount check. |
| Resumable recovery from raw files | Complete | Durable checkpoints, missing-range reporting, and simulated read failures, timeouts, and interruptions. |
| Recovery archive export, verification, and file restore | Complete | Complete and partial jobs export to VHDX with a documented report. Partial restores require explicit opt-in. |
| Physical source recovery and hot-swap | WIP | Windows inventory, change notifications, and identity checks exist. Exercise removal during active I/O and resume through real USB and SATA adapters. |
| Physical archive restore and direct cloning | WIP | CLI supports restore, healthy-source cloning, and resumable cloning. Validate real targets, both sector sizes, and bootability. |
| Desktop recovery workspace | WIP | Desktop preview covers inventory, recovery, inspection, export, verification, and file restore. Gather bench feedback. |
| Desktop physical restore | Planned | Reuse CLI safeguards. Show the archive and exact target identity before confirmation and report read-back verification. |
| Desktop direct clone | Planned | Show source and target side by side. Make healthy and resumable clone modes clear, including the separate journal location for resumable cloning. |
| Read-only archive browser | Wishful | Open an archive to locate and extract individual files. Show when missing ranges may affect a volume. |
| BitLocker recovery key management | Reasonable | Securely store a recovery key associated with a drive and use it when a recovery or clone operation needs to unlock a volume. Keep keys out of logs and archives. |
| Clone a BitLocker volume to an unencrypted target | Pie in the sky | Offer an optional clone mode that unlocks the source with its stored key and writes an unencrypted destination. Explore filesystem consistency and Windows bootability. |
| Native Windows mounting | Wishful | Explore a Windows driver that presents supported Simulacrum image files as read-only disks so their volumes can be opened in Explorer. Document the existing native route for standalone VHDX. |
| Allocation-aware imaging and cloning | Wishful | Prototype with a synthetic NTFS fixture. Fall back to raw copying when allocation metadata is unreadable, unsupported, or encrypted. |
| Clone to a smaller drive | Wishful | Automatically shrink supported Windows volumes to fit when their data and required partitions fit. Handle cases involving hibernation files or other immovable data without asking the operator to delete files or shrink the source manually. Preview the layout, leave the source unchanged, and verify the cloned Windows installation boots. |
| Clone to a larger drive | Wishful | Offer to grow a selected Windows volume as part of cloning, including layouts with a recovery partition after it. Update both the partition layout and filesystem. For GPT disks, verify the backup GPT is at the end of the destination. Confirm Windows reports the expanded capacity and boots with the source disconnected. |
| Compressed archive packaging | Wishful | Measure savings and restore speed on representative images. Keep an independently documented extraction path and verify permanent archive fixtures. |

## Repair-bench ideas

| Feature | Status | Current state or next step |
| --- | --- | --- |
| Resume a job from the device list | Wishful | When a drive returns, show matching jobs and require confirmation. Surface ambiguous bridge or device identifiers. |
| Recovery range map | Wishful | Show recovered, missing, and deferred regions alongside partition boundaries. Make it easy to inspect what the missing ranges intersect. |
| Job summary for repair tickets | Wishful | Copy a short summary of bytes recovered, unresolved gaps, and verification results. Leave customer filenames out of the summary by default. |
| Destination space estimate | Wishful | Show worst-case workspace and export requirements before a job starts. Recheck space before starting export. |
| Recover a disk that stalls the bench PC | Pie in the sky | Explore a separate acquisition host for cases where a failing drive or driver blocks the main workstation. |

## Longer-term bench tools

| Feature | Status | Current state or next step |
| --- | --- | --- |
| Standalone partition tools | Wishful | Explore inspecting, moving, shrinking, and extending partitions from the app. Evaluate integrating an established partition tool as a backend. Require a layout preview, explicit target confirmation, and post-operation verification. |
| File recovery from damaged filesystems | Wishful | Explore recovering files from disk images or recovery archives with an established tool integrated into the app. Start with read-only scans and extraction to separate healthy storage. |

## Release validation

| Check | Status | Evidence to capture |
| --- | --- | --- |
| Windows VM power cut and resume | Planned | Record the storage cache configuration and results from the [power-off matrix](windows-powercut.md). |
| Physical hot-swap and identity handling | Planned | Exercise active reads, disconnect, reconnect, and resume with USB and SATA. Try a second disk of the same capacity. |
| Physical restore and clone | Planned | Use specifically authorized disposable targets. Cover 512-byte and 4 KiB logical sectors, GPT and MBR, and boot with the original disconnected. |
| Recovery defaults and throughput | Planned | Measure healthy throughput and useful recovery on damaged regions before tuning timeouts, retries, and checkpoints. |

Every archive format Simulacrum releases must remain restorable without
migration. Keep released readers and compatibility fixtures when adding features.
