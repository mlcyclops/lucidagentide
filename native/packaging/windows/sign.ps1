# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# The signing job's signer: Azure Artifact Signing with the account, profile and timestamp server of the old build
# (ADR-0447, ADR-0870), through signtool and Microsoft's signing library. Both are downloaded into -Tools, and every
# run that signs compares them with the pins below and unpacks them anew just before it uses them. It loads no module
# of the machine's beside Windows PowerShell's own.
#   sign.ps1 -Tools <new folder> -Stage            downloads the tools; no credential
#   sign.ps1 -Tools <folder> -Folder <app folder>  signs what Windows loads or runs under it
#   sign.ps1 -Tools <folder> -File <file>          signs this one
# The library reads AZURE_TENANT_ID, AZURE_CLIENT_ID and AZURE_CLIENT_SECRET; nothing here reads or prints them.
# -Throwaway signs with a certificate made for this run instead, so that a run without the secrets goes the same way.
# A file that already has a valid, timestamped signature keeps it (Microsoft, the PSF, DuckDB).
param(
  [Parameter(Mandatory = $true)] [string] $Tools,
  [switch] $Stage,
  [string] $Folder = '',
  [string] $File = '',
  [switch] $Throwaway
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$env:PSModulePath = "$PSHOME\Modules"
. "$PSScriptRoot\tools.ps1"

$sdk = Join-Path $Tools 'sdk'
$client = Join-Path $Tools 'client'
$signtool = Join-Path $sdk 'bin\10.0.22621.0\x64\signtool.exe'

# The versions and pins of stage-trusted-signing.ps1. The download is kept and compared; what is unpacked from it is
# written over whatever lay there.
[void] (Expand-Pinned 'https://api.nuget.org/v3-flatcontainer/microsoft.windows.sdk.buildtools/10.0.22621.3233/microsoft.windows.sdk.buildtools.10.0.22621.3233.nupkg' `
    '333109862e342aa04c217c91ebb2d550d8a5decdcb0a7e8b83f115623c830e0b' $Tools 'sdk')
[void] (Expand-Pinned 'https://api.nuget.org/v3-flatcontainer/microsoft.trusted.signing.client/1.0.53/microsoft.trusted.signing.client.1.0.53.nupkg' `
    'b5abe405d1464e59c2c4f4fe8b4653bf184fe3e975a75c9628d366ed384c6979' $Tools 'client')
if ($Stage) { exit 0 }

if ($Folder) {
  $root = (Resolve-Path -LiteralPath $Folder).Path.TrimEnd('\')
  # Microsoft's files, whose bytes mxc_runtime.ts pins (issue #735), stay as they are.
  $files = @(Get-ChildItem -LiteralPath $root -Recurse -File -Force |
      Where-Object { $_.Extension -in '.exe', '.dll', '.node', '.pyd', '.ps1', '.msi' -and -not $_.FullName.StartsWith("$root\resources\mxc\", [StringComparison]::OrdinalIgnoreCase) } |
      ForEach-Object FullName)
} else {
  $files = @($File | Where-Object { $_ } | ForEach-Object { (Resolve-Path -LiteralPath $_).Path })
}
if ($files.Count -eq 0) { throw 'nothing to sign' }

function Test-Signed([string] $path) {
  $s = Get-AuthenticodeSignature -LiteralPath $path
  $s.Status -eq 'Valid' -and $null -ne $s.TimeStamperCertificate
}
$todo = @($files | Where-Object { -not (Test-Signed $_) })
if ($todo.Count -eq 0) { exit 0 }

$certificate = $null
if ($Throwaway) {
  $certificate = New-SelfSignedCertificate -Type CodeSigningCert -Subject 'CN=LUCID dry run' `
    -CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(1)
  $how = @('/fd', 'SHA256', '/sha1', $certificate.Thumbprint)
} else {
  $metadata = Join-Path $Tools 'metadata.json'
  [IO.File]::WriteAllText($metadata, '{"Endpoint":"https://eus.codesigning.azure.net/","CodeSigningAccountName":"techlead187signing","CertificateProfileName":"techlead187-public"}')
  $how = @('/fd', 'SHA256', '/tr', 'http://timestamp.acs.microsoft.com', '/td', 'SHA256',
    '/dlib', (Join-Path $client 'bin\x64\Azure.CodeSigning.Dlib.dll'), '/dmdf', $metadata)
}
try {
  # As many files a call as a command line holds.
  $batch = New-Object Collections.Generic.List[string]
  $length = 0
  for ($i = 0; $i -lt $todo.Count; $i++) {
    $batch.Add($todo[$i])
    $length += $todo[$i].Length + 3
    if ($length -gt 20000 -or $i -eq $todo.Count - 1) {
      & $signtool sign @how $batch.ToArray()
      if ($LASTEXITCODE -ne 0) { throw "signtool failed" }
      $batch.Clear()
      $length = 0
    }
  }
} finally {
  if ($certificate) { Remove-Item -LiteralPath "Cert:\CurrentUser\My\$($certificate.Thumbprint)" -DeleteKey -Force }
}
$unsigned = @($todo | Where-Object {
    if ($Throwaway) { $null -eq (Get-AuthenticodeSignature -LiteralPath $_).SignerCertificate } else { -not (Test-Signed $_) }
  })
if ($unsigned.Count -gt 0) { throw "$($unsigned.Count) files were not signed, the first: $($unsigned[0])" }
Write-Host "signed $($todo.Count) files"
