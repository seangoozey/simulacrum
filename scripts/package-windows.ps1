param([string]$OutputDirectory)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
if (!$OutputDirectory) { $OutputDirectory = Join-Path $repo 'dist' }
$OutputDirectory = [IO.Path]::GetFullPath($OutputDirectory)

git -C $repo diff --quiet HEAD -- .
if ($LASTEXITCODE -ne 0) { throw 'Commit tracked source changes before packaging.' }
$revision = git -C $repo rev-parse --short=12 HEAD
if ($LASTEXITCODE -ne 0 -or $revision -notmatch '^[0-9a-f]{12}$') {
    throw 'Could not identify the source commit.'
}
$archive = Join-Path $OutputDirectory "simulacrum-$revision-windows-x64.zip"
$checksum = "$archive.sha256"
if ((Test-Path -LiteralPath $archive) -or (Test-Path -LiteralPath $checksum)) {
    throw "Package already exists. Use a different output directory: $archive"
}

$previousFlags = $env:CARGO_ENCODED_RUSTFLAGS
Push-Location $repo
try {
    $env:CARGO_ENCODED_RUSTFLAGS = "-C$([char]31)target-feature=+crt-static"
    cargo build --locked --release --features gui --bins --target x86_64-pc-windows-msvc
    if ($LASTEXITCODE -ne 0) { throw 'Windows release build failed.' }
    $executable = Join-Path $repo 'target/x86_64-pc-windows-msvc/release/simulacrum.exe'
    $desktop = Join-Path $repo 'target/x86_64-pc-windows-msvc/release/simulacrum-gui.exe'
    & $executable --version
    if ($LASTEXITCODE -ne 0) { throw 'Windows preview could not run.' }
    [void](New-Item -ItemType Directory -Path $OutputDirectory -Force)
    Compress-Archive -LiteralPath @(
        $executable
        $desktop
        (Join-Path $repo 'docs/quickstart.md')
        (Join-Path $repo 'docs/recovery-archive.md')
        (Join-Path $repo 'tests/fixtures/bench-fat12.raw')
    ) -DestinationPath $archive
    $hash = (Get-FileHash -LiteralPath $archive -Algorithm SHA256).Hash.ToLowerInvariant()
    $name = Split-Path -Leaf $archive
    $contents = [Text.Encoding]::ASCII.GetBytes("$hash *$name`n")
    $file = [IO.File]::Open($checksum, [IO.FileMode]::CreateNew)
    try { $file.Write($contents, 0, $contents.Length) } finally { $file.Dispose() }
    Write-Output $archive
    Write-Output $checksum
} finally {
    Pop-Location
    $env:CARGO_ENCODED_RUSTFLAGS = $previousFlags
}
