param([Parameter(Mandatory)][string]$ImagePath)

$ErrorActionPreference = 'Stop'
$ImagePath = (Resolve-Path -LiteralPath $ImagePath).Path
if ((Get-DiskImage -ImagePath $ImagePath).Attached) {
    throw 'Use an unattached test image.'
}

$expected = "Recoverable without Simulacrum.`r`n"
$mounted = Mount-DiskImage -ImagePath $ImagePath -Access ReadOnly -PassThru
try {
    for ($attempt = 0; $attempt -lt 20; $attempt++) {
        foreach ($volume in ($mounted | Get-Disk | Get-Partition | Get-Volume)) {
            if ($volume.FileSystem -notin @('FAT', 'FAT12')) { continue }
            $root = if ($volume.DriveLetter) { "$($volume.DriveLetter):\" } else { $volume.Path }
            if (!$root) { continue }
            try {
                $actual = [IO.File]::ReadAllText([IO.Path]::Combine($root, 'RECOVER.TXT'))
            } catch [IO.IOException] {
                continue
            }
            if ($actual -cne $expected) { throw 'RECOVER.TXT contents differ from the fixture.' }
            Write-Output 'Windows read RECOVER.TXT from the read-only VHDX.'
            return
        }
        Start-Sleep -Milliseconds 500
    }
    throw 'Windows did not expose the expected FAT volume and recovery file.'
} finally {
    Dismount-DiskImage -ImagePath $ImagePath
}
