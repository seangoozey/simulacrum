# Windows controller identity diagnostics

Use this command to investigate a missing or suspicious disk identity. It
does not open a recovery job, read user sectors or issue media writes.
Normal inventory and the desktop do not send these additional commands.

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

## Interpreting a result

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
does not automatically block other commands. Stop manually on disagreement.

## USB bench, 29 December 2026

Both disposable sources reported 512,110,190,592 bytes and 512-byte sectors.
The native query returned Windows errors 87 and 1 respectively. The bridge
commands required elevation. Each returned a repeatable tag on two consecutive
queries, and the two tags differed.

| Connection | Windows descriptor | Controller evidence |
| --- | --- | --- |
| SKUD0501-US, Realtek 0BDA:9210 | Truncated Samsung model, sixteen zero serial digits | SAMSUNG MZVLQ512HALU-000H1. Model and serial suffix agree with the supplied CrystalDiskInfo capture. |
| JMicron 152D:0562 | Generic Tech product, serial differs from controller | BC901 NVMe SK hynix 512GB |

These were stationary probes. Reconnect and cross-enclosure stability,
active removal, wrong-device rejection on physical media and native SATA
remain untested. Before using controller evidence for job selection, bind
it to the actual opened source, check geometry and namespace, reject
duplicates, and preserve existing job identities. Never silently downgrade
from controller evidence to a bridge serial.

Protocol references include [Windows NVMe queries](https://learn.microsoft.com/en-us/windows/win32/fileio/working-with-nvme-devices),
[Windows SCSI passthrough](https://learn.microsoft.com/en-us/samples/microsoft/windows-driver-samples/scsi-pass-through-interface-tool),
[smartmontools bridge protocols](https://github.com/smartmontools/smartmontools/blob/master/smartmontools/scsinvme.cpp)
and the [shared JMicron product ID](https://github.com/smartmontools/smartmontools/issues/286).
