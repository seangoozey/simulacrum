# Simulacrum Windows preview

Extract the ZIP. The archive includes a synthetic file fixture named
`bench-fat12.raw`. This walkthrough uses ordinary files.

## Desktop

1. Open `simulacrum-gui.exe`. In **Recovery**, choose **Raw file** and select
   `bench-fat12.raw`. Enter a job folder on healthy storage and select **Start
   or resume**.
2. In **Archives**, select **Export**. Provide a fresh archive folder path or
   choose its parent and edit the proposed name. Select **Export archive**.
3. Choose **Verify**, select the archive folder, and select **Verify archive**.
4. Choose **Restore to file**, select the archive folder and a fresh raw output
   path, and select **Restore to file**.

**Pause** stops recovery at a checkpoint. Select the same source and job folder
to resume after a pause or restart. The **Recent jobs** list remembers folder
paths on this Windows account. Choose the source after opening a recent folder.
Physical disk recovery may require running
the app as administrator. Use **Devices** to inspect source identity before
starting a read.

## Command line

Open PowerShell in the extracted folder.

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
