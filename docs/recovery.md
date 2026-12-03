# Recovery from failing disks

Physical-disk imaging and cloning must recover as much data as practical
within an operator-controlled time budget. Healthy disks and failing disks
use the same rules for tracking completed and missing data. These requirements
apply to the physical-disk engine.

## Read strategy

- Read the easy regions first in large blocks. A small retry allowance can
  recover a transient failure. When errors cluster or reads stall, defer the
  region and increase the skip distance within a bounded range. Record skipped
  space as deferred so it can be revisited.
- Return to deferred regions in later passes. Narrow failed ranges with
  smaller reads and retry selected sectors under per-region and overall
  budgets. Refinement divides a long contiguous gap into spatial regions and
  advances to other regions when one uses its allowance. A run of thousands
  of failures must not consume the full per-sector retry allowance before the
  engine moves on.
- Persist sweep skips, retry position, and coarse media errors. After a restart, continue
  around the disk and split known failed blocks into smaller probes. Prioritize
  sectors without an individual read result before retrying known bad sectors.
- Track recently recovered bytes and time without progress. Pause or stop
  expensive probing when the configured budget or no-progress threshold is
  reached. Let the operator inspect progress and choose whether to continue.
  Set numerical defaults after measuring simulated failures and disposable
  hardware.

## Hangs, removal, and restart

- Distinguish a data read error from a stalled request, disconnect, or lost
  controller. Drive disappearance pauses the affected job. Keep pending ranges
  eligible for recovery and avoid submitting repeated I/O to the stale handle.
- Isolate device I/O from the user interface and job supervision. Request
  cancellation when a deadline expires, and expect a driver may leave the
  operation pending. Contain outstanding work and prevent late I/O from
  updating a resumed job. If Windows cannot make the device available again,
  preserve the job and report that reconnecting the hardware may be necessary.
- Persist a versioned range map and job identity on healthy storage. A range
  becomes durably recovered only after its output is durably written. Resume
  after cancellation, removal, or process restart from the last valid
  checkpoint.
- Reopen and verify device identity and geometry before resuming. A reused
  disk number or matching capacity is insufficient. If identity is ambiguous,
  pause for operator review. Revalidate a physical destination before writing.

## Whole-system crash and reboot

Assume Windows can blue-screen or reset during any read, output write, or
checkpoint update. Recovery must work without a shutdown handler or a final
checkpoint. Treat power loss the same way.

- Keep the job journal on healthy storage. Persist output data and any image
  metadata needed to locate it before committing a checkpoint that marks
  those ranges recovered. Make checkpoints verifiable and preserve a prior
  valid checkpoint so a torn update can be detected and discarded.
- On Windows, initialize and flush new job files in a sibling staging folder
  before publishing the job with one same-volume move. A crash before
  publication can leave a `.simulacrum-job-` staging folder. Start again using
  the original job path.
- New working images use sparse allocation on filesystems that support it.
  Untouched ranges read as zeros, and the journal still determines which bytes
  were recovered. Available storage must cover the data the job actually saves.
- Before submitting reads, record a bounded in-flight range or batch on
  healthy storage. After an unclean shutdown, treat that range as incomplete
  unless a valid checkpoint confirms it. Defer suspect reads until other
  regions have been tried so resuming does not immediately repeat the read
  that may have crashed Windows.
- After reboot, present interrupted jobs for operator review. Revalidate
  source and destination identity, geometry, and the output state referenced
  by the checkpoint before further I/O. If the output cannot substantiate a
  checkpoint, fall back to a valid one or flag affected ranges as uncertain.
  Never report uncertain or uncommitted bytes as recovered.
- If a working-image block has a digest mismatch, an explicit salvage export
  can produce a partial archive from the other verified blocks and report the
  excluded bytes as missing. The working job is preserved for investigation.
- Bound the amount of work that may need to be repeated by checkpointing
  periodically. If the recovery storage cannot confirm durable writes, pause
  the job and report the problem.

## Output and verification

Keep recovered, deferred, and unreadable ranges distinguishable. An image or
clone with gaps must report partial recovery and identify the affected ranges.
Any placeholders in an image must be distinguishable from recovered data
through durable, documented metadata. Successful container verification does
not establish that every source sector was recovered.

## Acceptance tests

Use a simulated source to exercise intermittent read errors, long contiguous
failure ranges, stalled requests that ignore cancellation, unplug and reconnect,
a different disk reusing the same number, and a process crash between writing
data and checkpointing it. Verify that the job continues past damaged regions,
preserves recovered bytes across restarts, and reports gaps accurately.

Test abrupt shutdown and reboot in a disposable Windows VM. Interrupt at
read submission, during output writes, and before and during checkpoint
commit. Verify that torn checkpoints are rejected, previously committed
ranges remain usable, and suspect reads are deferred after restart.
The [Windows power-off procedure](windows-powercut.md) documents a reusable
file-backed fixture. CI runs the same boundaries with process termination.

References for implementation include the
[GNU ddrescue recovery algorithm](https://www.gnu.org/software/ddrescue/manual/ddrescue_manual.html)
and [Windows I/O cancellation behavior](https://learn.microsoft.com/en-us/windows/win32/api/ioapiset/nf-ioapiset-cancelioex).
