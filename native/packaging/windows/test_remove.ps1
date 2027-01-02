# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Takes away everything test_installers.ps1 puts on a machine, whatever state it stopped in. Our Windows runners stay
# between runs, so the workflow runs it before the test and after it, always. Never run it on a computer somebody uses.
# It touches neither the runner nor its folders.
$ErrorActionPreference = 'SilentlyContinue'
$app = "$env:LOCALAPPDATA\Programs\LucidAgentIDE"
$all = "$env:ProgramFiles\LucidAgentIDE"

function Stop-Installed {
  Get-CimInstance Win32_Process |
    Where-Object { $_.ExecutablePath -and ($_.ExecutablePath.StartsWith("$app\", 'OrdinalIgnoreCase') -or $_.ExecutablePath.StartsWith("$all\", 'OrdinalIgnoreCase')) } |
    ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
}
Stop-Installed

# The MSI, ours or the released one.
Get-ChildItem 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall' |
  Where-Object { $p = Get-ItemProperty $_.PSPath; $p.DisplayName -like 'LucidAgentIDE*' -and $p.WindowsInstaller -eq 1 } |
  ForEach-Object { Start-Process msiexec.exe '/x', $_.PSChildName, '/qn', '/norestart' -Wait }

# The Setup's install, by its own uninstaller.
$uninstaller = "$app\Uninstall LucidAgentIDE.exe"
if (Test-Path $uninstaller) {
  Start-Process $uninstaller '/currentuser', '/S' -Wait
  for ($i = 0; $i -lt 90 -and (Test-Path $uninstaller); $i++) { Start-Sleep 1 }
}
Stop-Installed

# The small disk of the full-disk test.
$work = Join-Path $env:RUNNER_TEMP 'lucid-installers'
if (Test-Path -LiteralPath "$work\disk.vhd") {
  Set-Content -LiteralPath "$work\disk.txt" "select vdisk file=`"$work\disk.vhd`"", 'detach vdisk' -Encoding Ascii
  diskpart /s "$work\disk.txt" | Out-Null
}

Remove-Item -LiteralPath 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\06dfb053-4084-54aa-85ca-1f4e4d9425da' -Recurse -Force

$command = "$env:LOCALAPPDATA\Microsoft\WindowsApps\lucid.cmd"
if ((Get-Content -LiteralPath $command -Raw) -like "*$app*") { Remove-Item -LiteralPath $command -Force }
Get-ScheduledTask -TaskName 'LUCID Job *' | Unregister-ScheduledTask -Confirm:$false
Remove-Item -LiteralPath $app, $all, "$app.new", "$app.new2", "$app.new.lucid-setup" -Recurse -Force
Remove-ItemProperty -LiteralPath 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce' -Name '!LucidAgentSetup' -Force
Remove-Item -LiteralPath 'HKCU:\Software\LucidAgentSetup' -Recurse -Force
Remove-Item -LiteralPath "$env:LOCALAPPDATA\LucidAgentIDE-resume-setup.exe" -Force
foreach ($folder in 'Desktop', 'Programs', 'CommonDesktopDirectory', 'CommonPrograms') {
  Remove-Item -LiteralPath "$([Environment]::GetFolderPath($folder))\Lucid Agent.lnk" -Force
}
Remove-Item -LiteralPath 'HKCU:\Software\06dfb053-4084-54aa-85ca-1f4e4d9425da', 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\06dfb053-4084-54aa-85ca-1f4e4d9425da', 'HKCU:\Software\Classes\lucid', 'HKLM:\Software\Classes\lucid' -Recurse -Force
# What only a released app that ran or an updater leaves; the test's own data marker with its folder, if empty.
Remove-Item -LiteralPath "$env:LOCALAPPDATA\lucidagentide-desktop-updater" -Recurse -Force
Remove-Item -LiteralPath "$env:APPDATA\lucidagentide-desktop\installer-test-data.txt" -Force
$data = "$env:APPDATA\lucidagentide-desktop"
if ((Test-Path $data) -and -not (Get-ChildItem -LiteralPath $data -Force)) { Remove-Item -LiteralPath $data -Force }
Remove-Item -LiteralPath (Join-Path $env:RUNNER_TEMP 'lucid-installers') -Recurse -Force
# A sandbox test can leave its right on the user's temp folder, and `lucid` then refuses a package there. The SID is
# that of the profile LucidAgentIDE.Sandbox.v1, the same on every machine.
icacls "$env:LOCALAPPDATA\Temp" /remove '*S-1-15-2-3802126936-2795746403-775501944-2433948917-173682076-3874550610-2678893739' | Out-Null
exit 0
