# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Dot-sourced by pack.ps1 and sign.ps1: a tool is used only with the SHA-256 written beside its address, which is
# compared on every run.

# The file at $Url, saved as $Dir\$Name. One that is there and has the hash is kept.
function Get-Pinned([string] $Url, [string] $Sha256, [string] $Dir, [string] $Name) {
  $to = Join-Path $Dir $Name
  if ((Test-Path -LiteralPath $to) -and (Get-FileHash -LiteralPath $to -Algorithm SHA256).Hash -eq $Sha256) { return $to }
  New-Item -ItemType Directory -Force $Dir | Out-Null
  & "$env:SystemRoot\System32\curl.exe" --fail --silent --show-error --location --retry 3 --output "$to.part" $Url
  if ($LASTEXITCODE -ne 0) { throw "could not download $Url" }
  $have = (Get-FileHash -LiteralPath "$to.part" -Algorithm SHA256).Hash
  if ($have -ne $Sha256) {
    Remove-Item -LiteralPath "$to.part" -Force
    throw "$Url has the SHA-256 $have, not $Sha256"
  }
  Move-Item -LiteralPath "$to.part" -Destination $to -Force
  $to
}

# The zip at $Url unpacked into $Dir\$Name, which is emptied first.
function Expand-Pinned([string] $Url, [string] $Sha256, [string] $Dir, [string] $Name) {
  $zip = Get-Pinned $Url $Sha256 $Dir "$Name.zip"
  $to = Join-Path $Dir $Name
  if (Test-Path -LiteralPath $to) { Remove-Item -LiteralPath $to -Recurse -Force }
  New-Item -ItemType Directory -Force $to | Out-Null
  # Windows' own tar reads zip files; Git's does not.
  & "$env:SystemRoot\System32\tar.exe" -xf $zip -C $to
  if ($LASTEXITCODE -ne 0) { throw "could not unpack $zip" }
  $to
}
