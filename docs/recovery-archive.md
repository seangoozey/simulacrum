# Recovery archive format, version 1

A recovery archive is a directory containing `recovery.tsv` and the one disk
image named in that file. Keep both files together. The image is published
only after the report is written and the image has been verified against the
confirmed bytes in the working job. Windows publishes the verified image and
report together. If Windows stops before publishing them, export again to the
same destination. An interruption may leave a `.simulacrum-archive-` staging
folder beside it. For an older export with a report but no image, choose a fresh
destination.

`disk.vhdx` is a standalone dynamic VHDX with 512-byte logical sectors. It can
be mounted read-only using Windows Disk Management. `disk.raw` is a flat byte
stream with no container headers. It is used for other sector sizes, or when
an older working journal did not record the sector size. In the latter case,
confirm the original logical sector size before using the raw image to restore
a physical disk.

## Report

`recovery.tsv` is UTF-8 text with LF line endings and tab-delimited columns.
The first line has two fields, `SIMULACRUM-RECOVERY` and `1`. Each of the
following fields appears once before any range records:

| Key | Value |
| --- | --- |
| `image` | `disk.vhdx` or `disk.raw` |
| `state` | `complete` when every source byte was recovered, otherwise `partial` |
| `size_bytes` | Decimal logical capacity in bytes |
| `logical_sector_bytes` | Decimal source logical sector size, or `unknown` for an older journal |
| `recovered_bytes` | Decimal byte count backed by verified checkpoints |
| `logical_sha256` | Lowercase hexadecimal SHA-256 of the entire logical disk byte stream |

Zero or more range records follow. Each has a kind, a decimal starting byte
offset, and a positive decimal length in bytes. All offsets are relative to
the start of the logical disk. `missing` ranges are ordered, non-overlapping,
and cover every byte without a verified checkpoint. `unreadable` ranges were
unsuccessful during the most recent individual sector attempt. `suspect`
ranges were in flight during an interruption or deliberately deferred after
it. The latter two kinds describe portions of the missing data and can
overlap each other.

The image contains zeros throughout every missing range, even if the working
raw file contains uncommitted bytes there. A partial archive may mount and
still be missing data. Use the report to distinguish placeholder zeros from
data read as zero on the source. Verify the digest by hashing the raw image
directly or converting the entire VHDX to raw with a standard disk image
tool and hashing the resulting byte stream. The digest checks integrity and
does not authenticate the archive.

Simulacrum verifies this format with `verify-archive`. Use
`restore-archive --allow-partial` only when the missing ranges are acceptable
for the intended use. The raw restore preserves the archived placeholder
zeros and does not recreate data listed as missing.

If a working job's output digest differs from a checkpoint, use
`export-job <job-directory> <new-archive-directory> --salvage` or enable
**Export verified blocks if any output checkpoint fails** in the desktop app.
The export checks the other checkpoints, publishes matching blocks, and records
each affected block as missing. The output and journal in the original job are
preserved. Journal corruption and unreadable storage still stop the export.
