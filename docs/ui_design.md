# Simulacrum UI design and screen catalogue

Windows 10/11 x64 · One-off disk imaging, cloning and recovery · Design draft

The [Simulacrum Bench Mockups in Canva](https://www.canva.com/design/DAHcp9NCDJw/R-3LnAxxVR2m_pehlIPOIA/view) are the source of truth for the intended UI. This repository catalogue records implementation status, operational constraints, and pending work. Implemented behavior was audited against desktop and CLI code at `a8a75ca`. Planned surfaces draw from the [roadmap](roadmap.md) and [feature backlog](https://github.com/seangoozey/simulacrum/blob/feature-backlog/docs/features.md). Complete refers to engine workflows covered by automated checks. Physical bench gates remain open.

## Shared components

| Component | Visual specification |
|---|---|
| Shell | The app opens with a 1381 × 864 content area at 100% scaling, matching the Canva canvas. Its minimum content area is 780 × 550. The native title bar sits above a dark #172A31 header with a Settings gear. The white navigation rail highlights the active entry in mint #DCEFE8. Physical write workflows remain in the CLI. |
| Workspace | Pale #ECF1F2 background, 24 px inset, 16 px section spacing. White cards with #D2DEE0 1 px borders, 6 px corners and 16 px inset. Stack source above target at narrow widths. |
| Type | Segoe UI or close substitute. 28 px page title, 16 px card heading, 14 px body, 12 px helper. #172A31 text, #42585F secondary. Tabular byte totals and monospace fingerprints, hashes, technical logs and offsets. |
| Controls | Teal #0E6C60 primary button, outlined secondary, red #9B272B target-named overwrite. Center button text vertically. Disabled control with adjacent reason and visible keyboard focus. Segmented mode pickers, exceptional checkboxes off by default, uppercase-free field labels. |
| Paths | Label, editable or copyable path, Browse button, optional helper/error below. Native Windows file, folder and Save As pickers. Long paths disclose the full value on focus. |
| Device row / identity card | Align number, model, capacity, bus and eligibility. Mint row selection. Show the full copyable fingerprint and sector size in details. Explicit Source and Target headings with an arrow. Muted disabled rows include a specific reason. |
| Status / progress | Teal success, amber #953E0D partial/warning, red blocked/error. Always include a text label. Progress bars have named phase and count, spinners have opening/scanning labels. Keep processed, recovered and verified bytes separately labeled. |
| Dense data | Thin table rules, right-aligned numeric columns, explicit units and bounded scroll. Partition/range strips have labeled legends with patterns and a keyboard-accessible table. Disclosure rows show item counts. |

## Capacity display

**Design convention.** The desktop formats capacities in B, KiB, MiB, GiB and TiB. Exact byte offsets and lengths remain available in range details and reports.

**Future consideration.** Show both decimal and binary capacities for physical disks, for example **1 TB · 931.32 GiB**. The decimal value helps operators match the drive in the UI to the capacity printed on its label. The binary value keeps the same disk recognizable elsewhere in the app. Review placement in device rows and source and target details at the minimum window width before adopting dual labels.

Use exact byte capacity and sector geometry for clone and restore eligibility. Two drives with the same displayed capacity can differ in usable bytes.

## Complete workflows and current desktop preview

| ID · Surface | Status | Subelements and appearance |
|---|---|---|
| R01 · Recovery from raw file | Complete engine · desktop preview | Recovery heading and short helper. White setup card with Raw file / Windows disk segmented selector, raw source and job folder pickers, healthy-storage helper, optional time limit, unchecked Retry suspect ranges and teal Start or resume. |
| R02 · Recent jobs | Desktop preview | Collapsible list above setup, each row showing full path and Use folder. Load the job folder and clear stale source/retry selection. Amber inline history error. |
| R03 · Recovery from Windows disk | WIP physical · desktop preview | Reuse R01 with disk picker replacing file input. Refresh, available count, source eligibility helper and mint selection row. Show elevation and read-only/offline requirements. |
| D01 · Devices | Desktop preview · WIP physical | Refresh and attached count above the disk, model, capacity, bus, and identity table. Selected devices show the copyable full fingerprint and logical sector size. Incomplete inventory blocks selection. An active job can defer a refresh. |
| J01 · Active job | Desktop preview | Shared card across pages. Title left, Pause right only for stoppable recovery. Opening spinner. Phase title, next offset and progress for fingerprint, revalidation, sweep, refinement and retry. Pause-pending line and disabled Pause during current work. |
| J02 · Job report | Desktop preview | Status banner, capacity cards, disk coverage, largest unreadable region, exact range details, copyable summary, and a separate TSV range report. A physical source that becomes unavailable can be checked again from Devices. |
| A01 · Inspect job | Desktop preview | Four archive tabs. Job-folder picker and Inspect job button. J02 displays job path and range report. |
| A02 · Export archive | Complete engine · desktop preview | Job and new archive folder pickers, parent selection and editable name, image/report pairing helper, unchecked salvage verified blocks option, Export archive button. Result shows output folder and coverage. |
| A03 · Verify archive | Complete engine · desktop preview | Archive-folder picker and Verify archive. Result shows path and coverage. Verified partial coverage stays amber. Integrity failure is red. |
| A04 · Restore to file | Complete engine · desktop preview | Archive and new raw file selectors, unchecked Allow restoring a partial archive with gap explanation, Restore to file. Show occupied path error and output path with resulting coverage. |
| S01 · Native dialogs | Desktop preview | Windows open, folder select and Save As; preserve values on cancel. Export path chooser selects the parent. |
| I01 · Standalone VHDX | Complete CLI · proposed desktop surface | Image / Verify / Restore mode tabs with raw and VHDX fields as appropriate. New output path where needed, teal action, progress and result. Add a clear distinction between a standalone VHDX and a recovery archive folder with a report. |

## Recovery results redesign

Use a whole-disk map and byte totals to summarize recovered, unreadable and unconfirmed data. Label ranges as unscanned only when the job can establish they were untouched. Expose deferred or suspect ranges and damaged output verification when present. Identify the largest confirmed contiguous unreadable region and offer zoom to it. Aggregate fragmented ranges into a fixed number of display buckets so the overview stays readable even with thousands of ranges. Mixed buckets should look distinct and expose counts by state. Allow zoom, reset to full disk, keyboard inspection, and export of exact offsets. Keep exact offsets and lengths inside the selected region or range report.

Show the reason the operation stopped, how much durable progress was saved, and the next action. For a disconnected source, offer Check for source and require identity verification before Resume. Report output verification separately from source coverage and bootability. A partial archive or clone retains visible gap figures even when its stored data verifies.

## Settings and job defaults

The Settings gear opens implemented recovery settings. The optional overall time limit can be saved as a per-user default, and recovery safeguards remain automatic. The additional settings groups shown in Canva are planned. Keep tuning values at Automatic until bench testing defines defaults.

| ID · Group | Controls and behavior |
|---|---|
| P01 · Recovery | Separate Max retries per region, Total retries per pass, Source read timeout and Pause after no progress. Label units on manual overrides. The read timeout applies to an individual request and the no-progress limit applies to the job. |
| P02 · Advanced recovery | Read block size, maximum skip distance and checkpoint interval. Include concise helpers describing what each value controls. Every risky read requires a durable in-flight record, and output must be flushed before a range is committed. Those rules apply at every interval. |
| P03 · Storage | Default journal and image/archive paths, Browse actions, and minimum free-space reserve. Validate availability before starting. Resumable physical clones require the journal on a separate disk. |
| P04 · Device disconnects | Notify only, offer Resume, or resume automatically after verifying the original drive. Proposed default offers Resume after validation. Keep ambiguous identities blocked. |
| P05 · Reports | Opt-in automatic job summary and default report folder. Full byte-range export remains on demand. |

The desktop overall elapsed limit is off by default, with a per-job override. The CLI keeps its current elapsed default. The no-progress budget and individual request deadline apply even when the overall limit is off.

## Additional surfaces found in code

| ID · Surface | Current behavior and design consequence |
|---|---|
| E01 · Window close during work | The close dialog shows whether the app is waiting for a recovery pause, finishing an operation, or ready to close. Recovery requests pause and archive operations and range exports can finish before closing. |
| E02 · Recent job history | Loads asynchronously from the Windows user profile and displays up to eight entries. It can remember paths to absent jobs and can fail to read or save. Preserve manual Browse, distinguish loading and unavailable states, and describe history errors without implying job-data loss. |
| E03 · Device refresh lifecycle | Refresh and arrival/removal events clear selection. Refresh is deferred during active work or an existing scan. A partial metadata scan can list devices while blocking selection. Explain why selection or Refresh is disabled, show manual refresh after watcher failure, and make reselection explicit. |
| E04 · File picker and path validation | Export uses a parent folder chooser and appends a suggested archive subfolder name. Raw restore uses a Save As filter. Native picker cancellation preserves the current path; editing the field clears the previously picked path. Show occupied or unsafe destinations beside the affected field and keep full paths available. |
| E05 · Operation start and worker failures | Current result card reports launch and worker failures under a generic heading. Preserve entered paths, summarize what failed and what was saved, and disclose copyable technical details. Pause during validation has its own outcome and should offer the original source and job as the next step. |
| E06 · Portable launch and CLI help | CLI has help, version, usage errors and command-specific argument errors. Keep it discoverable in the quickstart. The desktop smoke-test launch is an engineering hook and has no operator-facing screen. |
| E07 · CLI device watch and result contracts | Device watch prints arrival/removal and inventory changes; identity output names ambiguous or unavailable devices. CLI jobs distinguish success, incomplete, usage errors and failures through exit status. Desktop translations should retain those distinctions, including successful verification of partial coverage. |
| E08 · Physical operation eligibility | Physical source needs to be offline or read-only; an exact-copy target stays offline and writable. CLI requires verified fingerprints, explicit overwrite authorization and compatible geometry. UI needs per-device rejection reasons and a clear no-write preflight, with a separate interrupted-target outcome when writes already began. |
| E09 · Controller diagnostics | [identify-disk](controller-identity.md) remains diagnostic only. Devices and Windows disk recovery offer Check USB NVMe on supported bridges. Explicit confirmation probes controller and namespace. Refresh clears selection without passthrough. CLI uses disks --usb-nvme and the prefixed source key. |

USB NVMe preview review, 30 December 2026. Checked the running Devices page
at 1381 × 864 and 780 × 550, cancellation, compact recovery selection,
administrator denial and return to standard inventory. Elevated success and
wrong-source rejection were checked via CLI. Elevated desktop selection,
timeout and live removal still need visual checks. Canva page 4 was approved,
saved and verified on 30 December 2026. It shows Check USB NVMe, NVMe verified,
Check required and the prefixed source identity. The permission and timeout
banners use the existing incomplete-scan treatment.

## WIP and planned physical workflows

| ID · Surface | Status | Subelements and appearance |
|---|---|---|
| D02 · Disconnect / reconnect | WIP backend · proposed UI refinement | Amber interruption card with saved bytes, expected identity, last seen drive and Refresh. Returning drive row displays its current number; explicitly reselect and resume after identity validation. Block mismatch, ambiguous identity and incomplete scan. |
| T01 · Physical restore setup | Planned desktop · WIP CLI | Archive card with coverage and geometry beside target selection. Checklist for complete archive, exact byte and sector match, offline writable target, protected disk and archive location. Review restore button. |
| T02 · Physical clone setup | Planned desktop · WIP CLI | Source → Target identity cards, Direct / Resumable selector. Resumable adds a journal folder on a healthy third disk, run limit and suspect retry. Show source protection, target eligibility and distinct identity checks before Review clone. |
| T03 · Target overwrite review | Planned | Side-by-side source and target, full target identity, red warning immediately above Back and Overwrite Disk N. Verify identity against the opened handle before write. Invalidate review on device change. |
| T04 · Copy and verify | Planned | Sticky source → target strip, phase rows for input/journal verification, copy, flush and read-back; named progress and byte counts. Pause only where supported. |
| T05 · Physical result or interruption | Planned | Headline, copied and verified totals, flush and read-back status, boot check if performed. If interrupted, show offline-target guidance, missing ranges, journal/archive path and supported resume option. |
| T06 · Blocked physical preflight | Planned | Error summary and per-check explanation beside candidates. Refresh or Select another target. Disable overwrite on protected target, geometry mismatch, source/target overlap, identity problem or removal. |

## Further catalogue

| ID · Surface | Status | Subelements and appearance |
|---|---|---|
| B01 · Browse and mount archive | Wishful | Read-only header, partition list, folder tree, files and coverage callout, Extract path, mount/Explorer link and unmount. Document native VHDX handling. |
| B02 · Filesystem recovery and carving | Wishful | Image/partition picker, read-only scan bar, folder or file-type results, preview, multi-select and separate output picker. Label reconstructed names and unknown paths. |
| B03 · BitLocker | Reasonable / speculative | Locked-volume row, obscured key dialog, show toggle, save/forget and validation. Exclude secrets from logs/archives. Separate unencrypted-clone option with explicit target state and boot result. |
| B04 · Allocation-aware / partition copy | Reasonable / wishful | Exact / Allocated selector, selectable partition strip, boot and recovery dependency indicators, partition-level validation and exact-copy fallback. |
| B05 · Resize / layout editor | Reasonable / wishful | Before/after partition strips, exact/proportional/custom modes, size and offset fields, minimum-destination callout and limiting partition/filesystem. Flag grow/shrink, recovery moves, alignment and GPT end placement. |
| B06 · Partition tools | Wishful | Disk picker, existing/proposed maps, Move/Shrink/Extend, pending changes table, explicit write review and post-write verification. |
| B07 · Compressed package | Wishful | Export format and compression selectors, size estimate, package contents, checksums, version and independent extraction guide. |
| B08 · Range map / targeted recovery | Wishful | Patterned map with partition overlays, offset/length table, start/end controls, forward/reverse choice, retry budget and provenance labels for imported maps. |
| B09 · File impact / folder priority | Wishful / speculative | File or folder name, overlap and recovered/missing/unknown columns. Folder selector and prioritized extent list with coverage uncertainty. |
| B10 · Job matches / adapter history | Wishful | Device details show matching jobs, coverage, adapter comparisons, latency and disconnects. Manual resume confirmation and identity recheck. |
| B11 · Capacity / ticket summary | Wishful | Inline required and available space near destinations; recheck before export. Report drawer with Copy summary, coverage, verification and opt-in filenames. |
| B12 · Acceptance / VM boot | Reasonable / wishful | Pass, Fail, Skipped or Unavailable rows for read-back, partition/filesystem geometry, EFI/recovery and observed boot. VM firmware and disposable-overlay setup. |
| B13 · Offline rescue | Reasonable | Startup launcher for desktop/CLI, storage and archive discovery, driver diagnostics. If a builder is added, USB selector and explicit overwrite review. |
| B14 · Live capture | Wishful | Healthy-source mode, snapshot readiness, included boot volumes, freeze and copy stages, verification and snapshot failure. |
| B15 · Boot repair / Windows rebuild | Wishful / speculative | Destination-only workflow with EFI/BCD diagnosis, CHKDSK, offline DISM/SFC, ordered steps and repair log. Scaffold candidate match fields for edition, build, servicing, language and architecture; preserved profiles/hives, remaining gaps and boot/sign-in result. |
| B16 · Scaffold compression | Speculative | Package dependencies, hash and location table, storage comparison, self-contained/exportable choice, offline dependency resolution. Exact independent restore and retained fixtures gate release. |
| B17 · Separate host / on-demand recovery | Speculative | Source identity, host confirmation, durable output path and connection state. Read-only requested-range queue with cache coverage, read budget and pause. |

## Interaction requirements

- Keep the three one-off paths visible: disk to archived image, archived image to disk, and disk to disk. Recovery with durable checkpoints remains resumable. Released archives remain restorable without migration.
- On source loss, preserve committed data and expose the next safe action. Never silently retarget an operation based on disk number after a hot swap.
- Maintain independent labels for recovered coverage, integrity verification and verified bootability. Preserve missing ranges through partial export and restore.
- Review layouts with healthy imaging, failing-source reconnect, ambiguous same-capacity disks and partial archive verify/restore. Real hardware and crash validation remain release gates.
- The current mockup set includes the component sheet, core workspaces, active recovery and disk-coverage results, physical restore and clone, and all three Settings tabs.
- Review layout changes in the running app at 1381 × 864 and 780 × 550. Verify centered action labels, long paths, large numbers, keyboard traversal, and coverage status without relying on color alone. Update the affected Canva layouts and components when app testing reveals a design problem. Keep the larger Canva canvas.
- The current pass checked the full-size inventory and partial-archive result, plus raw-file recovery and Settings at minimum size. The compact layout uses smaller insets and places Recent jobs below the Recovery form to prioritize its action. Physical write mockups and the remaining Settings tabs are still planned.
