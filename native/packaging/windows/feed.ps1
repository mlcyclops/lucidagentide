# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# After signing: writes the Setup's size and hash into latest.yml, which `cargo xtask package` wrote for the unsigned
# one and which lists only the Setup.
param(
  [Parameter(Mandatory = $true)] [string] $Feed,
  [Parameter(Mandatory = $true)] [string] $Setup
)
$ErrorActionPreference = 'Stop'
$text = Get-Content -LiteralPath $Feed -Raw -Encoding UTF8
if (@([regex]::Matches($text, '(?m)^\s*- url: ')).Count -ne 1 -or $text -notmatch '(?m)^\s*- url: LucidAgent-Setup\.exe\s*$') {
  throw "$Feed does not list the Setup alone"
}
$stream = [IO.File]::OpenRead((Resolve-Path -LiteralPath $Setup).Path)
try {
  $hash = [Convert]::ToBase64String([Security.Cryptography.SHA512]::Create().ComputeHash($stream))
  $size = $stream.Length
} finally {
  $stream.Close()
}
$text = $text -replace '(?m)^(\s*sha512: )[^\r\n]*', "`${1}$hash" -replace '(?m)^(\s*size: )[^\r\n]*', "`${1}$size"
[IO.File]::WriteAllText((Resolve-Path -LiteralPath $Feed).Path, $text)
