# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Signs Windows files with Azure Artifact Signing, as desktop/build/win-signing.cjs has electron-builder do
# (ADR-0447, ADR-0870): the same account, profile and timestamp server, the module TrustedSigning 0.4.1
# (stage-trusted-signing.ps1 stages its tools first). A file that already has a valid, timestamped signature keeps it
# (Microsoft, the PSF, DuckDB). The credential is read by the module from AZURE_TENANT_ID, AZURE_CLIENT_ID and
# AZURE_CLIENT_SECRET; nothing here reads or prints it.
#   sign.ps1 -File <one file>
#   sign.ps1 -List <text file with one path a line>
# `cargo xtask package` runs it only when LUCID_WIN_AZURE_SIGN is 1.
param(
  [string] $File,
  [string] $List
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

function Test-Signed([string] $path) {
  $s = Get-AuthenticodeSignature -LiteralPath $path
  $s.Status -eq 'Valid' -and $null -ne $s.TimeStamperCertificate
}

$files = if ($List) { Get-Content -LiteralPath $List -Encoding UTF8 | Where-Object { $_ } } else { @($File) }
$todo = @($files | Where-Object { -not (Test-Signed $_) })
if ($todo.Count -eq 0) { exit 0 }

if (-not (Get-Module -ListAvailable TrustedSigning | Where-Object Version -eq '0.4.1')) {
  Install-PackageProvider -Name NuGet -MinimumVersion 2.8.5.201 -Force -Scope CurrentUser | Out-Null
  Install-Module -Name TrustedSigning -RequiredVersion 0.4.1 -Force -Repository PSGallery -Scope CurrentUser
}
$catalog = Join-Path ([IO.Path]::GetTempPath()) "lucid-sign-catalog-$PID.txt"
[IO.File]::WriteAllLines($catalog, [string[]] $todo)
try {
  Invoke-TrustedSigning -Endpoint 'https://eus.codesigning.azure.net/' `
    -CodeSigningAccountName 'techlead187signing' -CertificateProfileName 'techlead187-public' `
    -FileDigest SHA256 -TimestampRfc3161 'http://timestamp.acs.microsoft.com' -TimestampDigest SHA256 `
    -FilesCatalog $catalog
} finally {
  Remove-Item -LiteralPath $catalog -Force
}
$unsigned = @($todo | Where-Object { -not (Test-Signed $_) })
if ($unsigned.Count -gt 0) { throw "$($unsigned.Count) files were not signed, the first: $($unsigned[0])" }
Write-Host "signed $($todo.Count) files"
