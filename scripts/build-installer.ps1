param(
    [string]$Version,
    [switch]$SkipCargoBuild
)

$ErrorActionPreference = "Stop"

$RepoRoot = Split-Path -Parent $PSScriptRoot
Push-Location $RepoRoot

try {
    if (-not $Version) {
        $cargoToml = Get-Content -Path (Join-Path $RepoRoot "Cargo.toml") -Raw
        if ($cargoToml -match '(?ms)\[workspace\.package\].*?^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not determine version from Cargo.toml [workspace.package]."
        }
    }

    if (-not $SkipCargoBuild) {
        Write-Host "Building release binary (v$Version)..." -ForegroundColor Cyan
        cargo build --release -p devdock
        if ($LASTEXITCODE -ne 0) {
            throw "cargo build --release -p devdock failed with exit code $LASTEXITCODE"
        }
    }

    $ExePath = Join-Path $RepoRoot "target\release\devdock.exe"
    if (-not (Test-Path $ExePath)) {
        throw "Release executable not found at $ExePath"
    }

    $DistDir = Join-Path $RepoRoot "dist"
    New-Item -ItemType Directory -Force -Path $DistDir | Out-Null

    # Create portable ZIP package
    $PortableName = "DevDock-v$Version-windows-x64-portable.zip"
    $PortablePath = Join-Path $DistDir $PortableName
    $StagingDir = Join-Path $DistDir "portable-staging"
    if (Test-Path $StagingDir) {
        Remove-Item -Recurse -Force $StagingDir
    }
    New-Item -ItemType Directory -Force -Path $StagingDir | Out-Null

    Copy-Item -Path $ExePath -Destination (Join-Path $StagingDir "devdock.exe")
    Copy-Item -Path (Join-Path $RepoRoot "README.md") -Destination (Join-Path $StagingDir "README.md")
    Copy-Item -Path (Join-Path $RepoRoot "LICENSE") -Destination (Join-Path $StagingDir "LICENSE")
    Copy-Item -Path (Join-Path $RepoRoot "examples") -Destination (Join-Path $StagingDir "examples") -Recurse

    if (Test-Path $PortablePath) {
        Remove-Item -Force $PortablePath
    }
    Compress-Archive -Path (Join-Path $StagingDir "*") -DestinationPath $PortablePath -CompressionLevel Optimal
    Remove-Item -Recurse -Force $StagingDir
    Write-Host "Created portable package: $PortablePath" -ForegroundColor Green

    # Locate Inno Setup compiler (ISCC.exe)
    $IsccCmd = Get-Command iscc -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -First 1
    if (-not $IsccCmd) {
        $CandidatePaths = @(
            "C:\Program Files (x86)\Inno Setup 6\ISCC.exe",
            "C:\Program Files\Inno Setup 6\ISCC.exe"
        )
        $IsccCmd = $CandidatePaths | Where-Object { Test-Path $_ } | Select-Object -First 1
    }

    if ($IsccCmd) {
        $IssPath = Join-Path $RepoRoot "installer\devdock.iss"
        Write-Host "Building Windows installer with $IsccCmd..." -ForegroundColor Cyan
        & $IsccCmd "/DAppVersion=$Version" "/DSourceExe=..\target\release\devdock.exe" $IssPath
        if ($LASTEXITCODE -ne 0) {
            throw "Inno Setup compiler failed with exit code $LASTEXITCODE"
        }
        $SetupPath = Join-Path $DistDir "DevDock-v$Version-windows-x64-setup.exe"
        Write-Host "Created Windows installer: $SetupPath" -ForegroundColor Green
    } else {
        Write-Warning "Inno Setup (ISCC.exe) was not found. Portable ZIP was built, but setup .exe was skipped."
        Write-Host "Install Inno Setup 6 locally with: winget install JRSoftware.InnoSetup" -ForegroundColor Yellow
    }
} finally {
    Pop-Location
}
