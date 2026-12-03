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

## Features from other tools

These candidates apply to one-off repair-bench jobs. The references describe
existing products. The proposed behavior is for Simulacrum.

| Feature | Status | Proposed behavior and reference |
| --- | --- | --- |
| Clone layout editor | Reasonable | Preview original sizes, proportional sizing, and per-partition sizing and placement before writing. For smaller targets, evaluate omission of recreatable Windows system files, including hiberfil.sys, on the destination. [Acronis clone wizard](https://dl.acronis.com/u/pdf/ATI2026_userguidewindows_en-US.pdf#page=188), [Hasleo layout and alignment](https://www.easyuefi.com/disk-clone/resource/adjust-partition-size-during-disk-cloning.html) |
| Partition-only image, restore, or clone | Reasonable | Let the operator select a volume or partition. For a Windows system migration, show which boot and recovery partitions will also be copied. [Clonezilla](https://clonezilla.org/), [Acronis system and disk cloning](https://www.acronis.com/en/blog/posts/system-clone-vs-disk-clone/) |
| Allocation-aware copy preflight | Reasonable | Build on the existing allocation-aware idea. Validate filesystem allocation metadata before trusting it, identify the affected partition if validation fails, and offer an exact copy when feasible. [Macrium cloning options](https://kbx.macrium.com/macrium-reflect-x/cloning-options), [Clonezilla](https://clonezilla.org/) |
| Offline rescue USB | Reasonable | Run the portable CLI and desktop on a bootable recovery environment when Windows will not boot or the source must stay offline. Test access to local archive storage and common storage controllers. [Macrium rescue media](https://kbx.macrium.com/macrium-reflect-x/getting-started-with-macrium-reflect-x), [Rescuezilla](https://rescuezilla.com/features.html) |
| Repair Windows boot on the clone | Wishful | Diagnose EFI and boot configuration problems and offer a separate, explicitly authorized repair on the selected destination. [Macrium boot repair](https://kbx.macrium.com/macrium-reflect-x/fixing-windows-boot-problems) |
| Live capture of a running Windows system | Wishful | For healthy sources, evaluate VSS-backed capture of Windows volumes and verify that the resulting image includes the required boot partitions. [Acronis active cloning](https://care.acronis.com/s/article/61665-Acronis-Cyber-Protect-Home-Office-Active-Cloning-in-Windows?language=en_US), [Microsoft VSS](https://learn.microsoft.com/en-us/windows/win32/vss/shadow-copies-and-shadow-copy-sets) |
| Range-limited and reverse recovery | Wishful | Allow a pass over selected byte ranges or partitions and allow reverse traversal for difficult regions. Retain the existing verification and resume rules. Evaluate mapfile interchange while preserving provenance and distinguishing imported range claims from verified bytes. [GNU ddrescue](https://www.gnu.org/software/ddrescue/manual/ddrescue_manual.html) |
| Report which files intersect unread ranges | Wishful | On a partial image with readable filesystem metadata, map gaps to affected files where possible and label coverage unknown when metadata is missing. [DMDE manual](https://dmde.com/docs/dmde-3.8.0-manual.pdf#page=22) |
| Test-boot an archive in a VM | Wishful | Launch a supported Windows image using a disposable write overlay. Record whether Windows starts under the selected virtual firmware. [Macrium viBoot](https://kbx.macrium.com/macrium-reflect-x/macrium-viboot) |
| Recover selected files before finishing a full acquisition | Pie in the sky | Explore a read-only, demand-driven view that fills requested ranges into a resumable image under a strict read budget. [OpenSuperClone Virtual Disk Mode](https://github.com/ISpillMyDrink/OpenSuperClone/wiki/Basics-of-Operation) |

For the existing archive browser, Rescuezilla demonstrates extraction from
multiple image formats. For longer-term file recovery, evaluate a separate
signature-carving fallback when filesystem-based recovery fails. Carved files
may lose their original names and directory structure.
[Rescuezilla](https://rescuezilla.com/features.html) ·
[PhotoRec](https://www.cgsecurity.org/testdisk_doc/photorec.html)

## Simulacrum brainstorm

| Feature | Status | Proposed behavior |
| --- | --- | --- |
| Explain the smallest safe destination | Reasonable | Show the minimum size separately for an exact copy and for a supported resized clone. Pinpoint the limiting partition, filesystem constraint, or encryption state before any destination writes. |
| Clone and restore acceptance report | Reasonable | Record separate results for read-back verification, GPT and filesystem geometry, expected EFI and recovery partitions, and Windows boot. Mark checks that were skipped or unavailable. |
| Prioritize customer folders during recovery | Pie in the sky | If the partial image contains enough filesystem metadata, prioritize extents for named folders during the next pass. Report recovered, missing, and unknown coverage for those folders. |
| Compare USB and SATA recovery attempts | Wishful | Record read latency, timeouts, and disconnects by adapter across a job. Show whether a connection change improved access while requiring fresh identity confirmation before resume. |

| Rebuild Windows on a clone | Pie in the sky | Offer an optional repair stage after cloning a failing drive. On the destination, integrate CHKDSK for filesystem repair and offline DISM and SFC for Windows component and system-file repair, as applicable. Record each result and keep missing source ranges visible. If repairs fall short, explore reconstruction from a Windows scaffold matching the installed edition, architecture, language, build, and servicing level while preserving registry hives, user profiles, and personal data. Check whether Windows boots and can sign in to an existing profile. |
| Windows scaffold-based archive compression | Pie in the sky | Explore representing byte-identical Windows content as references to a verified shared scaffold, retaining machine-specific data and every difference needed for exact restoration. Measure storage savings across multiple archives including the cost of the scaffold. Keep the exact scaffold content with the archive or in an explicitly preserved, exportable content store. Verify it by hash and provide a documented offline restore path with permanent compatibility fixtures. |

## Release validation

| Check | Status | Evidence to capture |
| --- | --- | --- |
| Windows VM power cut and resume | Planned | Record the storage cache configuration and results from the [power-off matrix](windows-powercut.md). |
| Physical hot-swap and identity handling | Planned | Exercise active reads, disconnect, reconnect, and resume with USB and SATA. Try a second disk of the same capacity. |
| Physical restore and clone | Planned | Use specifically authorized disposable targets. Cover 512-byte and 4 KiB logical sectors, GPT and MBR, and boot with the original disconnected. |
| Resize regression tests on virtual disks | Planned | Exercise larger-to-smaller and smaller-to-larger clones with disposable VHDX targets. Verify partition boundaries, filesystem capacity as seen by Windows, and GPT placement where applicable. Use bootable fixtures to check Windows boot. |
| Recovery defaults and throughput | Planned | Measure healthy throughput and useful recovery on damaged regions before tuning timeouts, retries, and checkpoints. |

Every archive format Simulacrum releases must remain restorable without
migration. Keep released readers and compatibility fixtures when adding features.
