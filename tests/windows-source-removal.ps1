param([Parameter(Mandatory)][string]$ImagePath)

$ErrorActionPreference = 'Stop'
$image = (Resolve-Path -LiteralPath $ImagePath).Path
if ((Get-DiskImage -ImagePath $image).Attached) {
    throw 'Use an unattached test image.'
}

$ready = Join-Path $env:RUNNER_TEMP "simulacrum-removal-$([guid]::NewGuid())"
$stdout = New-TemporaryFile
$stderr = New-TemporaryFile
$worker = $null
$attached = $false
try {
    $mounted = Mount-DiskImage -ImagePath $image -Access ReadOnly -PassThru
    $attached = $true
    $disk = $mounted | Get-Disk
    if (@($disk).Count -ne 1 -or $disk.Size -ne 3MB -or !$disk.IsReadOnly) {
        throw 'Expected a single read-only 3 MiB fixture.'
    }
    $env:SIMULACRUM_TEST_VHDX_NUMBER = [string]$disk.Number
    $env:SIMULACRUM_TEST_REMOVAL_READY = $ready
    $testArgs = '+stable', 'test', '--locked', '--lib', 'mounted_source_observes_removal', '--', '--ignored'
    $worker = Start-Process -FilePath (Get-Command cargo.exe).Source -ArgumentList $testArgs `
        -WindowStyle Hidden -PassThru -RedirectStandardOutput $stdout -RedirectStandardError $stderr
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while (!(Test-Path -LiteralPath $ready) -and !$worker.HasExited -and $timer.Elapsed.TotalSeconds -lt 20) {
        Start-Sleep -Milliseconds 100
    }
    if (!(Test-Path -LiteralPath $ready)) {
        throw "The fixture handle did not open. $(Get-Content -LiteralPath $stdout, $stderr | Out-String)"
    }
    Dismount-DiskImage -ImagePath $image
    $attached = $false
    if (!$worker.WaitForExit(15000) -or $worker.ExitCode -ne 0) {
        throw "The open handle did not observe removal. $(Get-Content -LiteralPath $stdout, $stderr | Out-String)"
    }
    Write-Output 'The opened Windows disk handle observed removal.'
} finally {
    if ($worker -and !$worker.HasExited) { $worker.Kill($true); $worker.WaitForExit() }
    if ($attached) { Dismount-DiskImage -ImagePath $image }
    Remove-Item -LiteralPath $ready, $stdout, $stderr -ErrorAction SilentlyContinue
}
