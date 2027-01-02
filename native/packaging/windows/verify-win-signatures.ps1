# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# native/packaging/windows/verify-win-signatures.ps1 - the "Verify Authenticode signatures" step of build-desktop.yml
# and build-creator.yml, run on the Windows runner after electron-builder and before anything uploads.
#
# P-RELEASE.6 (ADR-0447): every installer and the app exe carry a VALID Authenticode signature from the
# Artifact Signing profile AND a timestamp (the certificate itself lives 72 hours).
# P-RELEASE.7 (ADR-0450): those also NAME the publisher in their version resource (CompanyName).
# P-RELEASE.10 (ADR-0870): every other PE image the app ships (.exe, .dll, .node, .pyd anywhere under
# win-unpacked) carries a valid, timestamped signature. Smart App Control blocks an unsigned one when a
# signed exe loads it; pi_natives.win32-x64.node shipped unsigned and the agent could not start. The
# signer may be us or the vendor who shipped it signed (Microsoft, the PSF, DuckDB): win-signing.cjs
# signs only what came unsigned. resources/mxc must still be MICROSOFT's signature: mxc_runtime.ts pins
# those bytes, and re-signing them is what broke MXC in issue #735.
param(
  [Parameter(Mandatory = $true)] [string] $ReleaseDir,
  [string[]] $InstallerExtensions = @('.exe'),
  [string] $UnpackedDir = '',
  # What else must be signed under it (the Rust app's PowerShell scripts).
  [string[]] $MoreExtensions = @()
)
$ErrorActionPreference = "Stop"

$Publisher = 'TECHLEAD 187 LLC'
$PeExtensions = @('.exe', '.dll', '.node', '.pyd') + $MoreExtensions
$unpacked = if ($UnpackedDir) { $UnpackedDir } else { Join-Path $ReleaseDir 'win-unpacked' }
$mxcPrefix = (Join-Path $unpacked 'resources\mxc') + [IO.Path]::DirectorySeparatorChar

$installers = @(Get-ChildItem -LiteralPath $ReleaseDir -File | Where-Object { $_.Extension -in $InstallerExtensions })
$appExes = @(Get-ChildItem -LiteralPath $unpacked -File -Filter *.exe)
if ($installers.Count -eq 0 -or $appExes.Count -eq 0) { throw "no Windows artifacts found under $ReleaseDir" }

$bad = 0
# $signer: a CN the signature must carry, or '' for any valid signer.
function Test-Signed([IO.FileInfo] $f, [string] $signer) {
  $s = Get-AuthenticodeSignature -LiteralPath $f.FullName
  $subject = if ($s.SignerCertificate) { $s.SignerCertificate.Subject } else { '<none>' }
  $ok = $s.Status -eq 'Valid' -and [bool]$s.TimeStamperCertificate
  if ($signer) { $ok = $ok -and $subject -like "CN=$signer,*" }
  return [pscustomobject]@{ Ok = $ok; Line = "$($s.Status)  $subject  ts=$([bool]$s.TimeStamperCertificate)" }
}

foreach ($f in $installers + $appExes) {
  $r = Test-Signed $f $Publisher
  $company = if ($f.Extension -eq '.exe') { $f.VersionInfo.CompanyName } else { $Publisher }
  Write-Host "$($r.Line)  company=$company  $($f.Name)"
  if (-not $r.Ok) { $bad++ }
  if ($company -ne $Publisher) { $bad++ }
}

$top = @{}
foreach ($f in $appExes) { $top[$f.FullName] = $true }
$loaded = @(Get-ChildItem -LiteralPath $unpacked -File -Recurse | Where-Object { $_.Extension -in $PeExtensions -and -not $top.ContainsKey($_.FullName) })
$bySigner = @{}
foreach ($f in $loaded) {
  $mxc = $f.FullName.StartsWith($mxcPrefix, [StringComparison]::OrdinalIgnoreCase)
  $r = Test-Signed $f $(if ($mxc) { 'Microsoft Corporation' } else { '' })
  $cn = $r.Line -replace '^\S+\s+CN="?([^,"]+).*$', '$1'
  $bySigner[$cn] = 1 + [int]$bySigner[$cn]
  if (-not $r.Ok) {
    Write-Host "$($r.Line)  $($f.FullName.Substring($unpacked.Length + 1))"
    $bad++
  }
}
Write-Host "$($loaded.Count) more PE images under win-unpacked checked ($($PeExtensions -join ', ')), by signer:"
foreach ($k in $bySigner.Keys | Sort-Object) { Write-Host "  $($bySigner[$k])  $k" }

if ($bad -gt 0) { throw "$bad Windows artifact check(s) failed: every installer and app exe must be validly signed and timestamped by $Publisher and name it as CompanyName; every other PE image must carry a valid timestamped signature (MXC: Microsoft's)" }
