# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Makes LucidAgent-Setup.exe (NSIS, installer.nsi) and LucidAgent-<version>-x64.msi (WiX, installer.wxs) from the
# app's folder. It signs nothing and reads no credential: `cargo xtask package` calls it for the unsigned build, and
# the signing job calls it on the signed programs, twice:
#   -UninstallerOut <file>    writes only the Setup's uninstaller there, to be signed
#   -SignedUninstaller <file> puts that one into the Setup instead of its own
# -Record first writes the sizes and hashes of the programs as they are now into resources\parts.json.
# LUCID_PACK_FAST=1 packs with a fast, weaker compression, for installers that are never shipped (a trial run, the
# unsigned ones of the package job).
param(
  [Parameter(Mandatory = $true)] [string] $App,
  [Parameter(Mandatory = $true)] [string] $Out,
  [Parameter(Mandatory = $true)] [string] $Icon,
  [Parameter(Mandatory = $true)] [string] $Tools,
  [string] $UninstallerOut = '',
  [string] $SignedUninstaller = '',
  [switch] $Record
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
. "$PSScriptRoot\tools.ps1"

function Full([string] $path) { $ExecutionContext.SessionState.Path.GetUnresolvedProviderPathFromPSPath($path) }
$App = (Full $App).TrimEnd('\')
$Out = Full $Out
$Icon = Full $Icon
$Tools = Full $Tools
New-Item -ItemType Directory -Force $Out, $Tools | Out-Null
# The one word the updater reads: each kind of package says what it is before it is packed.
function Set-Kind([string] $kind) { [IO.File]::WriteAllText("$App\resources\install-kind", "$kind`n") }
Set-Kind 'nsis'

$version = (Get-Item -LiteralPath "$App\LucidAgentIDE.exe").VersionInfo.ProductVersion
if ($version -notmatch '^\d+\.\d+\.\d+$') { throw "LucidAgentIDE.exe has the version '$version', not one like 1.2.3" }

if ($Record) {
  $list = "$App\resources\parts.json"
  $parts = Get-Content -LiteralPath $list -Raw -Encoding UTF8 | ConvertFrom-Json
  foreach ($need in $parts.needs.PSObject.Properties) {
    $file = Join-Path "$App\resources" $need.Name
    $need.Value.size = (Get-Item -LiteralPath $file).Length
    $need.Value.sha256 = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
  }
  # Without a byte order mark, which the app's reader does not take.
  [IO.File]::WriteAllText($list, (($parts | ConvertTo-Json -Depth 10) + "`n"))
}

$files = @(Get-ChildItem -LiteralPath $App -Recurse -File -Force | ForEach-Object { $_.FullName.Substring($App.Length + 1) })
[Array]::Sort($files, [StringComparer]::OrdinalIgnoreCase)
$folders = @(Get-ChildItem -LiteralPath $App -Recurse -Directory -Force | ForEach-Object { $_.FullName.Substring($App.Length + 1) })

# In a NSIS string `$` starts a variable.
function Nsis([string] $text) { $text.Replace('$', '$$') }

# The files as a tree: what the uninstaller removes, folder by folder, so that it never goes through a link.
function New-Node { @{ Files = New-Object Collections.Generic.List[string]; Folders = [ordered] @{} } }
$tree = New-Node
function Get-Node([string[]] $names) {
  $node = $tree
  foreach ($name in $names) {
    if (-not $node.Folders.Contains($name)) { $node.Folders[$name] = New-Node }
    $node = $node.Folders[$name]
  }
  $node
}
foreach ($file in $files) {
  $names = $file.Split('\')
  (Get-Node @($names | Select-Object -SkipLast 1)).Files.Add($names[-1])
}
# An empty folder too: left behind, it would keep every folder above it.
foreach ($folder in $folders) { [void] (Get-Node $folder.Split('\')) }

$removal = New-Object Text.StringBuilder
function Add-Line([string] $line) { [void] $removal.AppendLine($line) }
function Add-Folder([string] $folder, [scriptblock] $inside) {
  Add-Line "  Push `"$folder`""
  Add-Line '  Call un.IsFolder'
  Add-Line '  Pop $R2'
  Add-Line '  ${If} $R2 == 1'
  & $inside
  Add-Line "  RMDir `"$folder`""
  Add-Line '  ${EndIf}'
}
function Add-Removal($node, [string] $at) {
  $python = $false
  foreach ($name in $node.Files) {
    Add-Line "  Delete `"$at\$(Nsis $name)`""
    if ($name.EndsWith('.py', [StringComparison]::OrdinalIgnoreCase)) { $python = $true }
  }
  # PSBase: a folder named keys would be what `.Keys` gives.
  foreach ($name in $node.Folders.PSBase.Keys) {
    $folder = "$at\$(Nsis $name)"
    Add-Folder $folder { Add-Removal $node.Folders[$name] $folder }
  }
  # Python writes these beside its modules when it runs them.
  if ($python -and -not $node.Folders.Contains('__pycache__')) {
    Add-Folder "$at\__pycache__" { Add-Line "  Delete `"$at\__pycache__\*.pyc`"" }
  }
}
Add-Line '!macro ProbeProgramFiles'
foreach ($name in @($tree.Folders.PSBase.Keys) + @($tree.Files)) {
  Add-Line "  Push `"$(Nsis $name)`""
  Add-Line '  Call un.Probe'
}
Add-Line '!macroend'
Add-Line '!macro RemoveProgramFiles'
Add-Removal $tree '$INSTDIR'
Add-Line '!macroend'

$setup = Join-Path $Out 'LucidAgent-Setup.exe'
$size = [long] 0
foreach ($file in $files) { $size += (Get-Item -LiteralPath (Join-Path $App $file) -Force).Length }
$values = [ordered] @{
  VERSION = $version; OUTFILE = $setup; APP_SOURCE = $App; ICON = $Icon; SIZE_KB = [string] [long] ($size / 1024)
}
if ($UninstallerOut) {
  $values.OUTFILE = Join-Path $Tools 'uninstaller-only.exe'
  $values.UNINSTALLER_OUT = Full $UninstallerOut
  [void] (New-Item -ItemType Directory -Force -Path (Split-Path -Parent $values.UNINSTALLER_OUT))
  $values.UNINSTALLER_ONLY = '1'
}
if ($SignedUninstaller) { $values.SIGNED_UNINSTALLER = Full $SignedUninstaller }
$fast = $env:LUCID_PACK_FAST -eq '1'
if ($fast) { $values.PACK_FAST = '1' }
$compression = if ($fast) { 'low' } else { 'high' }
$defines = New-Object Text.StringBuilder
foreach ($name in $values.Keys) { [void] $defines.AppendLine("!define $name `"$(Nsis $values[$name])`"") }
$defined = Join-Path $Tools 'defines.nsh'
# With a byte order mark, by which NSIS reads it as UTF-8.
[IO.File]::WriteAllText($defined, "$defines$removal", [Text.Encoding]::UTF8)

$nsis = Expand-Pinned 'https://downloads.sourceforge.net/project/nsis/NSIS%203/3.11/nsis-3.11.zip' `
  'c7d27f780ddb6cffb4730138cd1591e841f4b7edb155856901cdf5f214394fa1' $Tools 'nsis'
& "$nsis\nsis-3.11\makensis.exe" /V3 /WX "/DDEFINES=$defined" "$PSScriptRoot\installer.nsi"
if ($LASTEXITCODE -ne 0) { throw 'makensis failed' }
if ($UninstallerOut) {
  Remove-Item -LiteralPath $values.OUTFILE -Force
  if (-not (Test-Path -LiteralPath $values.UNINSTALLER_OUT)) { throw 'makensis wrote no uninstaller' }
  exit 0
}

$wix = Expand-Pinned 'https://github.com/wixtoolset/wix3/releases/download/wix3141rtm/wix314-binaries.zip' `
  '6ac824e1642d6f7277d0ed7ea09411a508f6116ba6fae0aa5f2c7daa2ff43d31' $Tools 'wix'
function Invoke-Wix([string] $tool, [string[]] $arguments) {
  & "$wix\$tool" @arguments
  if ($LASTEXITCODE -ne 0) { throw "$tool failed" }
}
Set-Kind 'msi'
$list = Join-Path $Tools 'files.wxs'
Invoke-Wix 'heat.exe' @('dir', $App, '-nologo', '-cg', 'AppFiles', '-dr', 'INSTALLFOLDER', '-ag', '-srd', '-sfrag',
  '-sreg', '-scom', '-var', 'var.Source', '-out', $list)
$objects = Join-Path $Tools 'wix-objects'
if (Test-Path -LiteralPath $objects) { Remove-Item -LiteralPath $objects -Recurse -Force }
Invoke-Wix 'candle.exe' @('-nologo', '-arch', 'x64', '-ext', 'WixUtilExtension', "-dVersion=$version", "-dSource=$App",
  "-dIcon=$Icon",
  "-dCompression=$compression", '-out', "$objects\", "$PSScriptRoot\installer.wxs", $list)
# ICE61: an upgrade over the same version is wanted. ICE43, ICE57, ICE69: the shortcuts are for every user.
Invoke-Wix 'light.exe' @('-nologo', '-ext', 'WixUtilExtension', '-sice:ICE61', '-sice:ICE43', '-sice:ICE57', '-sice:ICE69',
  '-out', (Join-Path $Out "LucidAgent-$version-x64.msi"), "$objects\installer.wixobj", "$objects\files.wixobj")
