param(
    [Parameter(Mandatory)][string]$ImagePath,
    [Parameter(Mandatory)][string]$Executable
)

$ErrorActionPreference = 'Stop'
$ImagePath = (Resolve-Path -LiteralPath $ImagePath).Path
$Executable = (Resolve-Path -LiteralPath $Executable).Path
if ((Get-DiskImage -ImagePath $ImagePath).Attached) {
    throw 'Use an unattached test image.'
}

function Wait-WatcherOutput([string]$Pattern) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($timer.Elapsed.TotalSeconds -lt 10) {
        if ((Get-Content -LiteralPath $stdout) -match $Pattern) { return }
        if ($watcher.HasExited) { break }
        Start-Sleep -Milliseconds 100
    }
    $observed = Get-Content -LiteralPath $stdout, $stderr | Out-String
    throw "The disk watcher did not report '$Pattern'. Output: $observed"
}

$stdout = New-TemporaryFile
$stderr = New-TemporaryFile
$watcher = $null
$attached = $false
try {
    $watcher = Start-Process -FilePath $Executable -ArgumentList 'watch-disks', '35' `
        -WindowStyle Hidden -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    Wait-WatcherOutput '^Watching \d+ present disk interfaces\.$'
    Mount-DiskImage -ImagePath $ImagePath -Access ReadOnly
    $attached = $true
    Wait-WatcherOutput '^Arrived$'
    Dismount-DiskImage -ImagePath $ImagePath
    $attached = $false
    Wait-WatcherOutput '^Removed$'
    Write-Output 'Windows reported disk arrival and removal for a read-only VHDX.'
} finally {
    if ($watcher -and !$watcher.HasExited) { $watcher.Kill(); $watcher.WaitForExit() }
    if ($attached) { Dismount-DiskImage -ImagePath $ImagePath }
    Remove-Item -LiteralPath $stdout, $stderr
}
