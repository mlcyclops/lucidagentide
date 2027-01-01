# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# What both Windows installers (installer.nsi, installer.wxs) do around the app's files. It is installed with the app
# at resources\windows\cleanup.ps1.
#   cleanup.ps1 -InstallDir <folder>             ends the programs of ours (programs.txt, beside this file) that run
#                                                from the folder, which would keep their files locked
#   cleanup.ps1 -InstallDir <folder> -Uninstall  and takes away what the app set up for this user outside the folder:
#                                                scheduled jobs' tasks, the `lucid` command, links and the browser
#                                                relay host that lead into the folder, and what an endpoint collector
#                                                would take for an install. The data stays.
# It does what it can and never stops an installer.
param(
  [Parameter(Mandatory = $true)] [string] $InstallDir,
  [switch] $Uninstall
)
$ErrorActionPreference = 'SilentlyContinue'
$dir = [IO.Path]::GetFullPath($InstallDir).TrimEnd('\') + '\'
function Test-Inside([string] $text) { $text -and $text.IndexOf($dir, [StringComparison]::OrdinalIgnoreCase) -ge 0 }

$ours = @{}
foreach ($name in Get-Content -LiteralPath (Join-Path $PSScriptRoot 'programs.txt')) { if ($name) { $ours[$name] = $true } }
Get-CimInstance Win32_Process |
  Where-Object { $_.ProcessId -ne $PID -and $_.ExecutablePath -and $_.ExecutablePath.StartsWith($dir, [StringComparison]::OrdinalIgnoreCase) -and $ours.ContainsKey($_.Name) } |
  ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
if (-not $Uninstall) { exit 0 }

# Each armed scheduled job has a task "LUCID Job <id>" that may wake the computer (ADR-0483).
Get-ScheduledTask -TaskName 'LUCID Job *' | Unregister-ScheduledTask -Confirm:$false

# The `lucid` command the app writes (cli_forwarder), only with its marker on the second line.
$forwarder = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\lucid.cmd'
$second = @(Get-Content -LiteralPath $forwarder -TotalCount 2)[1]
if ($second -and $second.StartsWith('rem LUCID-CLI-FORWARDER')) { Remove-Item -LiteralPath $forwarder -Force }

# lucid:// links, when they lead here.
$scheme = 'HKCU:\Software\Classes\lucid'
if (Test-Inside (Get-ItemProperty -LiteralPath "$scheme\shell\open\command").'(default)') {
  Remove-Item -LiteralPath $scheme -Recurse -Force
}

# The browser relay host: registry, then manifest, then the launcher it names, which runs the app's Bun.
$hostKey = 'HKCU:\Software\Google\Chrome\NativeMessagingHosts\sh.omp.browser'
$manifest = (Get-ItemProperty -LiteralPath $hostKey).'(default)'
if ($manifest) {
  $launcher = (Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json).path
  if ($launcher -and (Test-Inside (Get-Content -LiteralPath $launcher -Raw))) { Remove-Item -LiteralPath $hostKey -Force }
}

# What names an install for endpoint collectors (ADR-0384) and crash dumps, which can hold secrets (ADR-0748), in the
# data folders of this app and of the one before it, on any port.
foreach ($name in 'lucidagentide-desktop', 'LucidAgentIDE') {
  Get-ChildItem -LiteralPath $env:APPDATA -Directory |
    Where-Object { $_.Name -eq $name -or $_.Name -like "$name-*" } |
    ForEach-Object { Get-ChildItem -LiteralPath $_.FullName -File -Filter 'local-agent-manifest.json*' | Remove-Item -Force }
  Get-ChildItem -LiteralPath $env:LOCALAPPDATA -Directory |
    Where-Object { $_.Name -eq $name -or $_.Name -like "$name-*" } |
    ForEach-Object { Remove-Item -LiteralPath (Join-Path $_.FullName 'crash-dumps') -Recurse -Force }
}
exit 0
