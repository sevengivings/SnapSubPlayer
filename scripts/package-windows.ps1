param(
    [string]$Version = "",
    [string]$OutputDir = "dist",
    [switch]$SkipBuild,
    [switch]$Portable
)

$ErrorActionPreference = "Stop"
$ProjectRoot = Split-Path -Parent $PSScriptRoot

Push-Location $ProjectRoot
try {
    if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
        $CargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
        if (Test-Path $CargoBin) {
            $env:PATH = "$CargoBin;$env:PATH"
        }
    }

    if ([string]::IsNullOrWhiteSpace($Version)) {
        $CargoTomlPath = Join-Path $ProjectRoot "Cargo.toml"
        $CargoToml = Get-Content -Path $CargoTomlPath -Raw
        if ($CargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not determine version from Cargo.toml."
        }
    }
    $Version = $Version.Trim() -replace '^v', ''
    if ([string]::IsNullOrWhiteSpace($Version)) {
        throw "Resolved package version is empty."
    }
    if ($Version.StartsWith('-')) {
        throw "Invalid version '$Version' (looks like a switch parameter; use hashtable splatting for named args)."
    }
    if ($OutputDir.Trim().StartsWith('-')) {
        throw "Invalid OutputDir '$OutputDir' (looks like a switch parameter)."
    }

    if (-not $SkipBuild) {
        $running = Get-Process -Name "SnapSubPlayer" -ErrorAction SilentlyContinue
        if ($running) {
            throw "SnapSubPlayer.exe is currently running. Please close it before building."
        }
        Write-Host "Building release binaries (cargo build --release --locked)..."
        cargo build --release --locked
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release --locked failed with exit code $LASTEXITCODE."
        }
    }

    $ReleaseDir = Join-Path $ProjectRoot "target\release"
    $GuiExe = Join-Path $ReleaseDir "SnapSubPlayer.exe"
    $CliExe = Join-Path $ReleaseDir "snapsub.exe"
    if (-not (Test-Path $GuiExe)) {
        throw "Missing release binary: $GuiExe"
    }
    if (-not (Test-Path $CliExe)) {
        throw "Missing release binary: $CliExe"
    }

    if ([System.IO.Path]::IsPathRooted($OutputDir)) {
        $OutRoot = $OutputDir
    } else {
        $OutRoot = Join-Path $ProjectRoot $OutputDir
    }
    if (-not (Test-Path $OutRoot)) {
        New-Item -ItemType Directory -Path $OutRoot -Force | Out-Null
    }

    $BundleName = "SnapSubPlayer-v$Version-win-x64"
    $StageDir = Join-Path $OutRoot $BundleName
    $ZipPath = Join-Path $OutRoot "$BundleName.zip"
    $ShaPath = "$ZipPath.sha256"

    if (Test-Path $StageDir) { Remove-Item -Recurse -Force $StageDir }
    if (Test-Path $ZipPath) { Remove-Item -Force $ZipPath }
    if (Test-Path $ShaPath) { Remove-Item -Force $ShaPath }

    New-Item -ItemType Directory -Path $StageDir -Force | Out-Null

    $FilesToCopy = @(
        $GuiExe,
        $CliExe,
        (Join-Path $ProjectRoot "README.md"),
        (Join-Path $ProjectRoot "LICENSE"),
        (Join-Path $ProjectRoot "THIRD_PARTY_NOTICES.md")
    )
    foreach ($File in $FilesToCopy) {
        if (-not (Test-Path $File)) {
            throw "Required file missing: $File"
        }
        Copy-Item -Path $File -Destination $StageDir -Force
    }

    if ($Portable) {
        Set-Content -Path (Join-Path $StageDir ".portable") -Value "" -NoNewline
    }

    Write-Host "Creating archive $ZipPath..."
    Compress-Archive -Path $StageDir -DestinationPath $ZipPath -CompressionLevel Optimal -Force
    Remove-Item -Recurse -Force $StageDir

    $Hash = (Get-FileHash -Path $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
    $Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
    [System.IO.File]::WriteAllText($ShaPath, "$Hash  $BundleName.zip`n", $Utf8NoBom)

    $SizeMiB = [math]::Round((Get-Item $ZipPath).Length / 1MB, 2)
    Write-Host ""
    Write-Host "Package created successfully:"
    Write-Host "  Archive : $ZipPath ($SizeMiB MiB)"
    Write-Host "  SHA-256 : $Hash"
    Write-Host "  Checksum: $ShaPath"
    Write-Host "  Portable: $([bool]$Portable)"
} finally {
    Pop-Location
}
