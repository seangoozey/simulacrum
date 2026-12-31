# Windows controller identity diagnostics

Use this command to investigate a missing or suspicious disk identity. It
does not open a recovery job, read user sectors or issue media writes.
Ordinary desktop and CLI refreshes do not send these additional commands.

1. Identify the physical device and its current disk number with `simulacrum disks`.
   Recheck after every reconnect. Close other storage diagnostic utilities.
2. Choose one method that matches the actual hardware. Run
   `simulacrum identify-disk <number> <method>` from an elevated console for
   bridge methods. Never cycle through arbitrary protocols on a failing disk.

| Method | Hardware | Request |
| --- | --- | --- |
| `native` | Windows NVMe or USB | Windows adapter protocol property, NVMe Identify Controller |
| `realtek` | USB 0BDA:9210 with NVMe | Realtek NVMe Identify Controller |
| `jmicron` | USB 152D:0562 with NVMe | JMicron NVMe Identify Controller with completion check |
| `sat` | USB 152D:0562 with confirmed SATA media | ATA IDENTIFY DEVICE via SAT, hardware validation pending |

Windows SCSI passthrough requires a handle with read and write access.
The JMicron NVMe request sends a 512-byte command envelope to the bridge.
It contains the Identify command and no sector data. The command checks
the USB ancestor and opened disk metadata, limits each SCSI request to
three seconds and bounds the caller's wait to twelve seconds. A timeout
does not prove a wedged driver has finished. Stop and check the hardware
before retrying. Errors produce a nonzero exit status.

## USB NVMe recovery preview

Only use this mode if **all** attached 0BDA:9210 and 152D:0562 bridges
contain NVMe media. The product IDs alone cannot distinguish SATA. Ordinary
refreshes issue no passthrough requests and withhold descriptor fingerprints
for both bridge types, including for restore and clone. Other USB adapters
still use provisional descriptor evidence. Stop if it is unreliable.

In an elevated desktop, select **Check USB NVMe** in Devices or Windows disk
recovery. Confirm the connected hardware, then select the verified model.
Refresh or a device change clears the selection. Recheck after reconnecting.
The equivalent elevated CLI workflow is:

```powershell
simulacrum disks --usb-nvme
simulacrum recover-disk <current-number> usb-nvme:<64-hex-digits> <job-folder> 300
```

Retain the complete prefixed fingerprint locally. Use the original key,
current disk number and same job directory on resume. Only use
`recover-disk-retry` to explicitly revisit interrupted ranges. Never use
the shorter diagnostic tag. The source must be offline or write protected
and job storage must be independent. This preview cannot authorize targets.

The explicit scan and source opening check all supported bridges. Both use
a 20-second caller deadline. The program requires one namespace (NSID 1),
compares namespace size and LBA format with Windows geometry, and derives
the journal key from the controller model, serial, namespace ID, NGUID,
EUI-64, capacity and sector size. Zero namespace identifiers contribute no
additional uniqueness. Matching keys on multiple devices block selection.
An incomplete check aborts the scan. A read-only duplicate of the file
object used for Identify stays open for recovery. A separate reopen by
number could select the wrong drive after a hot swap.

An older descriptor-bound job cannot be silently resumed with this new key.
Preserve the job. Inspection and export remain available without the disk.
No archive format or journal reader changed.

## Interpreting an identify-disk result

Success means the controller returned parsable evidence. The command
compares the full trimmed serial with the Windows descriptor and prints
only a suffix, the controller model and a 32-hex-digit comparison tag.
The tag uses the first 128 bits of SHA-256 over a version label, protocol
family, model, a zero separator and serial. It excludes the enclosure, disk
number and capacity. Keep tags and serials local.

An unavailable or different descriptor requires investigation. A tag can
be shared across namespaces on one controller. It cannot prove medium
identity or authorize a resume, restore or clone. The existing 64-digit
descriptor fingerprints and journal readers have not changed. The diagnostic
does not automatically enable recovery. Use the separate recovery check above.

## USB bench, 29 December 2026

Both disposable sources reported 512,110,190,592 bytes and 512-byte sectors.
The native query returned Windows errors 87 and 1 respectively. The bridge
commands required elevation. Each returned a repeatable tag on two consecutive
queries, and the two tags differed.

| Connection | Windows descriptor | Controller evidence |
| --- | --- | --- |
| SKUD0501-US, Realtek 0BDA:9210 | Truncated Samsung model, sixteen zero serial digits | SAMSUNG MZVLQ512HALU-000H1. Model and serial suffix agree with the supplied CrystalDiskInfo capture. |
| JMicron 152D:0562 | Generic Tech product, serial differs from controller | BC901 NVMe SK hynix 512GB |

## Cross-enclosure swap, 30 December 2026

On build `ba3cdcd` the operator exchanged the two NVMe drives between
the same enclosures. Two elevated Identify requests per drive after the
swap reproduced the same tag recorded twice for that drive on 29 December.
Neither drive matched the previous occupant of its new enclosure.

| Drive | Before | After | Controller tag |
| --- | --- | --- | --- |
| Samsung MZVLQ512HALU-000H1 | Disk 3, Realtek | Disk 3, JMicron | Unchanged |
| SK hynix BC901 | Disk 4, JMicron | Disk 4, Realtek | Unchanged |

The Realtek descriptor again lacked a usable serial. The JMicron descriptor
again differed from the controller serial. Its fingerprint had the same
eight-character prefix as before despite the change of drive. The full old
fingerprint was unavailable for comparison. Do not rely on either descriptor
for resume or target selection in this setup.

This was a metadata-only reconnect test. Neither drive changed disk number.

## Source preflight, 30 December 2026

Both swapped drives returned single-namespace evidence matching Windows
geometry. Each rejected the other drive's recovery key before opening any
job. Each accepted its own key and then stopped at the offline or read-only
requirement as expected. The drives remained online and writable. No
imaging started during preflight.

## Physical timed resume, 30 December 2026

Build `da7a9e3`, Samsung through JMicron 152D:0562, 512-byte sectors,
separate NTFS job storage. The first PowerShell harness stopped on a
progress message before publication. Only a staging directory was present.
The corrected harness collected stdout and stderr separately and reused
the original unpublished job path after matching the saved source key.

With only the Samsung offline in Windows, two separate two-second
`recover-disk` processes stopped at the time limit with exit code 3.
The first committed 7,340,032 bytes. The next began reading at offset
7,340,032 and reached 14,680,064 bytes. After the Samsung returned online,
`job-status` verified those blocks and reported one remaining gap of
512,095,510,528 bytes. The other USB drive stayed mounted throughout.

This was a partial recovery. It did not exercise active removal.

## Live USB interruption, 30 December 2026

Build `da7a9e3` matched the original Samsung key on Disk 4 after the
earlier job on Disk 3. The SK hynix occupied Disk 3 at startup. With the
Samsung offline in Windows, the CLI continued the same job on independent
NTFS storage. The operator disconnected the JMicron USB cable while
recovery was active. The watcher reported removal.

| Check | Observed result |
| --- | --- |
| Recovery stop | Exit 3, `Unavailable(Uncategorized)`, 936 MiB committed |
| Independent job verification | 936 MiB verified, 1 MiB suspect at offset 981467136 |
| Reconnect | Original key matched on Disk 4 again |
| Ordinary resume | First read at offset 982515712, immediately after the suspect range |
| Final verification | 941 MiB committed, 1 MiB still suspect, remaining tail 511122432000 bytes |

The source was returned online. No suspect retry or full-image comparison
was attempted. The number changed between the earlier job and this test,
not across this unplug. The exact removal-to-stop latency was not measured.

The wider bench did not recover cleanly. During the interruption the
other USB disk stopped returning metadata. Inventory reported an incomplete
scan, but the CLI processes and Windows storage queries remained blocked
for minutes. Queries returned when the other disk disappeared from inventory.
The cause is unresolved. A log sharing error stopped the external test
harness, so a separate process ran the successful resume. The negative
selection attempt occurred with Disk 3 absent and cannot count as a
live replacement test. Keep the physical gate open for stalled inventory,
replacement during resume, cross-bridge key stability, failing media and SATA.

Protocol references include [Windows NVMe queries](https://learn.microsoft.com/en-us/windows/win32/fileio/working-with-nvme-devices),
[Windows SCSI passthrough](https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/scsi-pass-through-interface-tool),
[smartmontools bridge protocols](https://github.com/smartmontools/smartmontools/blob/master/smartmontools/scsinvme.cpp)
and the [shared JMicron product ID](https://github.com/smartmontools/smartmontools/issues/286).
