# Builds Rust Taskbar from one source state and writes ..\..\Executables\RustTaskbar-<ver>-setup.exe.
# -Test also writes a test setup (own id, fake taskbar target) to %TEMP%\rtb-installer-test for hidden-desktop tests.
# The version comes from bar\Cargo.toml (core\Cargo.toml must match).
# Usage: powershell -File tools\release.ps1 [-Test] [-TestVersion 0.3.9]
param([switch]$Test, [string]$TestVersion = "", [string]$EverythingSetup = "Everything-1.4.1.1032.x64-Setup.exe")
$ErrorActionPreference = "Stop"
$src = Split-Path -Parent $PSScriptRoot
$out = Join-Path (Split-Path -Parent $src) "Executables"
$nsis = @(
  (Join-Path $env:LOCALAPPDATA "tauri\NSIS\makensis.exe"),
  (Join-Path $env:LOCALAPPDATA "tauri\NSIS\Bin\makensis.exe"),
  "C:\Program Files (x86)\NSIS\makensis.exe",
  "C:\Program Files\NSIS\makensis.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $nsis) { throw "makensis.exe (NSIS) not found" }

$ver = (Select-String -Path (Join-Path $src "bar\Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$cver = (Select-String -Path (Join-Path $src "core\Cargo.toml") -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
if ($ver -ne $cver) { throw "bar is $ver but core is ${cver}: one version for everything" }

Push-Location $src
& cargo build --release --offline
if ($LASTEXITCODE -ne 0) { Pop-Location; throw "cargo build failed" }
Pop-Location

# a build directory moved elsewhere (CARGO_TARGET_DIR, e.g. when E: is full) is where the new exes are
$bin = if ($env:CARGO_TARGET_DIR) { Join-Path $env:CARGO_TARGET_DIR "release" } else { Join-Path $src "target\release" }
$stage = Join-Path $env:TEMP "rtb-stage"
New-Item -ItemType Directory -Force $stage | Out-Null
foreach ($f in "RustTaskbar.exe", "rtb.exe", "rtb-guard.exe") { Copy-Item (Join-Path $bin $f) $stage -Force }
Copy-Item (Join-Path $src "installer\LICENSES.txt") $stage -Force
$icon = Join-Path $src "installer\rtb.ico"
$nsi = Join-Path $src "installer\rusttaskbar.nsi"

# Everything (voidtools, MIT): installed by the setup when missing. The same signed file the Rust File Explorer setup ships.
$ev = Join-Path $src "installer\third-party\$EverythingSetup"
if (-not (Test-Path $ev)) {
  $wt = Join-Path (Split-Path -Parent (Split-Path -Parent $src)) "Rust File Explorer - Opus 5.5\Source Code\installer\third-party\$EverythingSetup"
  if (-not (Test-Path $wt)) { throw "missing $ev" }
  New-Item -ItemType Directory -Force (Split-Path -Parent $ev) | Out-Null
  Copy-Item $wt $ev
}
$sig = Get-AuthenticodeSignature $ev
if ($sig.Status -ne "Valid" -or $sig.SignerCertificate.Subject -notlike "CN=voidtools*") { throw "Everything setup signature is not voidtools: $($sig.Status)" }

New-Item -ItemType Directory -Force $out | Out-Null
$setup = Join-Path $out ("RustTaskbar-{0}-setup.exe" -f $ver)
& $nsis /V2 "/DVERSION=$ver" "/DSTAGE=$stage" "/DOUTFILE=$setup" "/DICON=$icon" "/DEVERYTHING=$ev" $nsi
if ($LASTEXITCODE -ne 0) { throw "makensis failed" }

if ($Test) {
  $tdir = Join-Path $env:TEMP "rtb-installer-test"
  New-Item -ItemType Directory -Force $tdir | Out-Null
  $tv = if ($TestVersion) { $TestVersion } else { $ver }
  & $nsis /V2 "/DVERSION=$tv" "/DSTAGE=$stage" "/DOUTFILE=$(Join-Path $tdir "RustTaskbar-$tv-test-setup.exe")" "/DICON=$icon" "/DTEST=1" $nsi
  if ($LASTEXITCODE -ne 0) { throw "makensis failed (test)" }
}
Get-ChildItem $out | Select-Object Name, Length | Format-Table -AutoSize
