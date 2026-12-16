# Kairux CLI bootstrap installer for Windows (KCLI.1 §27).
# Downloads a verified precompiled binary from GitHub
# Releases; does NOT require Rust or Cargo.
# Usage: .\install.ps1 [version]   (default: latest release)
param(
    [string]$Version = $(if ($env:KAIRUX_CLI_VERSION) { $env:KAIRUX_CLI_VERSION } else { "latest" })
)

$ErrorActionPreference = "Stop"
$Repo = "kairuxdev/kairux-cli"
$InstallDir = if ($env:KAIRUX_INSTALL_DIR) { $env:KAIRUX_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }

$arch = $env:PROCESSOR_ARCHITECTURE
$target = switch ($arch) {
    "AMD64" { "x86_64-pc-windows-msvc" }
    "ARM64" { "aarch64-pc-windows-msvc" }
    default { throw "Unsupported Windows architecture: $arch" }
}

$archive = "kairux-$target.zip"
if ($Version -eq "latest") {
    $base = "https://github.com/$Repo/releases/latest/download"
} else {
    $base = "https://github.com/$Repo/releases/download/$Version"
}

$tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("kairux-install-" + [guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
    Write-Host "Downloading $archive ($Version)..."
    Invoke-WebRequest -Uri "$base/$archive" -OutFile (Join-Path $tmp $archive)
    Invoke-WebRequest -Uri "$base/SHA256SUMS" -OutFile (Join-Path $tmp "SHA256SUMS") -ErrorAction SilentlyContinue
    $expected = $null
    $sums = Join-Path $tmp "SHA256SUMS"
    if (Test-Path $sums) {
        foreach ($line in Get-Content $sums) {
            if ($line -match "^([0-9a-fA-F]{64})\s+\*?$([regex]::Escape($archive))$") {
                $expected = $Matches[1].ToLowerInvariant()
                break
            }
        }
    }
    if (-not $expected) {
        $extra = Invoke-WebRequest -Uri "$base/$archive.sha256" -UseBasicParsing
        $expected = ($extra.Content -split '\s+')[0].ToLowerInvariant()
    }
    $actual = (Get-FileHash -Algorithm SHA256 -Path (Join-Path $tmp $archive)).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "Checksum mismatch (expected $expected, got $actual); refusing to install"
    }
    Write-Host "Checksum verified."
    Expand-Archive -Path (Join-Path $tmp $archive) -DestinationPath $tmp -Force
    New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
    Copy-Item (Join-Path $tmp "kairux-$target\kairux.exe") (Join-Path $InstallDir "kairux.exe") -Force
    Write-Host "Installed kairux to $InstallDir\kairux.exe"
    Write-Host "Next: run `kairux setup --yes` to install the Rust toolchain, then `kairux new my-app`."
    if (($env:PATH -split ';') -notcontains $InstallDir) {
        Write-Host "Note: add $InstallDir to your PATH."
    }
} finally {
    Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
