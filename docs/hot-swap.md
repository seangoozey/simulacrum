# Physical source removal and resume

Use disposable sources only. Run the [simulated faults](recovery.md#acceptance-tests)
first with `cargo test --locked --features gui`. The Windows CI removal
fixture detaches a read-only VHDX between reads and remounts the same file.
It can reuse a disk number and may lack a hardware serial. It cannot establish
physical hot-swap readiness.

## Prepare each run

1. Use a dedicated bench with a hot-swap capable bay or USB adapter. Repeat
   with each supported transport. Never disconnect a host, job or system disk.
   Use a known-good source with a trusted full-disk hash first. Reserve a
   second, visibly labelled drive of identical capacity and different identity.
2. Use a write blocker or an already offline or read-only source. Keep the
   job on a separate healthy local disk with space for the entire source.
   Use a new folder name for each run. Do not initialize or format any device.
3. Record the build, Windows version, adapter, capacity, logical sector size,
   disk number and source label. Keep full identifiers local. Compare
   `simulacrum disks --identity` with the physical label and Devices details.
   Stop on missing, duplicate or inconsistent identities. If the bridge
   presents the same identity for both drives, reject that setup for resume.
   For supported NVMe bridges use [the explicit controller and namespace
   check](controller-identity.md#usb-nvme-recovery-preview) instead of the
   Windows descriptor. Record the full prefixed key locally and require a
   match after reconnecting. A diagnostic tag alone is insufficient.
   The physical reconnect gate remains open even if two stationary probes agree.

## Exercise removal

1. In an elevated console, start `simulacrum watch-disks 600`. In another,
   run `simulacrum recover-disk <number> <original-fingerprint> <job> 300`.
   For a separate desktop run select the disk and a fresh job in Recovery.
2. After progress advances, remove only the labelled source during active
   reads. Record the last saved count, elapsed time until pause, stop reason
   and whether the UI still responds. Stop the test on repeated stale reads.
3. Once the job has stopped, run `simulacrum job-status <job>`. Record durable
   coverage, missing and suspect ranges. Exit code 3 indicates an incomplete
   job. An interruption between reads can leave no suspect range.
4. Connect the alternate drive. Refresh inventory and verify distinct
   fingerprints before attempting the negative test. With the alternate's
   number and the **original** fingerprint, the command must reject it.
   Confirm the saved job is unchanged. Never select a substitute to override
   a mismatch. Record whether the old number was reused.
5. Leave the alternate connected and reconnect the original through the same
   adapter configuration. Confirm its label, geometry and fingerprint. Use
   its current number, original fingerprint and existing job. Record a
   renumbering pass only if the number changed. In the desktop refresh and
   reselect explicitly. Verify saved coverage survives and suspect ranges
   remain deferred while fresh data is available.
6. On the healthy fixture, use `recover-disk-retry` with the same arguments
   for interrupted ranges after ordinary resume. Check complete coverage and
   compare `Get-FileHash <job>\recovered.raw` with the original SHA-256.
   For an unstable source, bound retries and record remaining gaps, elapsed
   time and useful bytes recovered. Avoid another full read for hashing.

Record each transport and workflow separately in the bench log. Mark any
unobserved condition untested. Keep target writes, clone and restore outside
this read-only procedure.
