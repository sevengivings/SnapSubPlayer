param(
    [string]$Lang = "ja",
    [string]$Model = "7b"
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

    $Bin = Join-Path $ProjectRoot "target\release\snapsub.exe"
    if (-not (Test-Path $Bin)) {
        Write-Host "Building snapsub release binary..."
        cargo build --release
    }

    Write-Host "Running snapsub setup (lang=$Lang, model=$Model)..."
    & $Bin setup --lang $Lang --model $Model
} finally {
    Pop-Location
}
