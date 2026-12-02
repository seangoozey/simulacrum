# Simulacrum Windows preview

Extract the ZIP and open PowerShell in the extracted folder. The archive
includes a synthetic file fixture. This walkthrough uses ordinary files.

```powershell
.\simulacrum.exe --version
.\simulacrum.exe --help
.\simulacrum.exe recover bench-fat12.raw example-job
.\simulacrum.exe job-status example-job
.\simulacrum.exe export-job example-job example-archive
.\simulacrum.exe verify-archive example-archive
.\simulacrum.exe restore-archive example-archive example-restored.raw
(Get-FileHash example-restored.raw).Hash -eq (Get-FileHash bench-fat12.raw).Hash
```

The last command should print `True`. Use an NTFS volume and fresh output
paths for another walkthrough. Keep an exported image with its
[recovery report](recovery-archive.md).
During a recovery job, Ctrl+C in a Windows console requests a pause at the
next checkpoint boundary. Run the same recovery command again to resume.

Physical-disk commands are experimental. Start with read-only inventory
using `disks` or `watch-disks 60`. Use a disposable bench setup when
evaluating physical reads, writes, or hot swapping. Read the
[Windows development and disk operation guide](https://github.com/seangoozey/simulacrum/blob/main/docs/development.md)
before running those commands.
