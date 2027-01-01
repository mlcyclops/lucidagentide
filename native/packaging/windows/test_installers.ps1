# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Tries the built Windows installers on one of our Windows runners, with administrator rights: it installs and removes
# for real, and test_remove.ps1 runs before and after it. Never run this on a computer somebody uses.
#   test_installers.ps1 -Dir <folder with the signing job's LucidAgent-Setup.exe and LucidAgent-<version>-x64.msi>
#     -Released 2.8.4
# Setup: over the released Electron app with a file held, then while it runs, as electron-updater starts it; the start
# of the new app and its `lucid`; over itself while it runs, with a file held, stopped in the middle and beside files
# that are not ours; the uninstaller, with a junction in the folder; a folder the user picked; a full disk; back to
# the released app; over the released MSI. MSI: a failed upgrade of the released one, the upgrade, removal.
param(
  [Parameter(Mandatory = $true)] [string] $Dir,
  [Parameter(Mandatory = $true)] [string] $Released
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$script:failed = 0

function Check([bool] $ok, [string] $what) {
  if ($ok) { Write-Host "ok    $what" } else { Write-Host "::error::$what"; $script:failed++ }
}
function Run([string] $file, [string[]] $arguments) {
  $p = Start-Process -FilePath $file -ArgumentList $arguments -PassThru
  if (-not $p.WaitForExit(600000)) {
    # What hangs, and the window it may wait in.
    $hung = Get-CimInstance Win32_Process |
      Where-Object { $_.Name -match 'Lucid|Uninstall|Un_|msiexec|old-' } |
      ForEach-Object { "$($_.ProcessId) $($_.CommandLine) [$((Get-Process -Id $_.ProcessId).MainWindowTitle)]" }
    Write-Host "::error::$file $arguments did not end: $($hung -join '%0A')"
    $p.Kill()
    throw "$file did not end"
  }
  $p.ExitCode
}
# The program's own check of what lies beside it; what it says is the failure's text.
function Check-Install([string] $folder) {
  $said = Join-Path $work 'check-install.txt'
  Use-Blank-Home
  $p = Start-Process "$folder\LucidAgentIDE.exe" '--check-install' -Wait -PassThru -RedirectStandardOutput $said
  Use-Real-Home
  Get-Content $said
  Check ($p.ExitCode -eq 0) "--check-install $(Get-Content $said -Tail 3)"
}
function Wait-Until([scriptblock] $done, [int] $seconds) {
  for ($i = 0; $i -lt $seconds * 5; $i++) {
    if (& $done) { return $true }
    Start-Sleep -Milliseconds 200
  }
  $false
}

$work = Join-Path $env:RUNNER_TEMP 'lucid-installers'
New-Item -ItemType Directory -Force $work | Out-Null
$setup = (Resolve-Path (Join-Path $Dir 'LucidAgent-Setup.exe')).Path
$msi = (Resolve-Path (Join-Path $Dir 'LucidAgent-*-x64.msi')).Path
$from = "https://github.com/mlcyclops/lucidagentide/releases/download/v$Released"
$oldSetup = Join-Path $work 'old-Setup.exe'
$oldMsi = Join-Path $work 'old.msi'
Invoke-WebRequest "$from/LucidAgent-Setup.exe" -OutFile $oldSetup
Invoke-WebRequest "$from/LucidAgent-$Released-x64.msi" -OutFile $oldMsi

$app = "$env:LOCALAPPDATA\Programs\LucidAgentIDE"
$uninstaller = "$app\Uninstall LucidAgentIDE.exe"
$uninstallKey = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\06dfb053-4084-54aa-85ca-1f4e4d9425da'
$links = @("$([Environment]::GetFolderPath('Desktop'))\Lucid Agent.lnk", "$([Environment]::GetFolderPath('Programs'))\Lucid Agent.lnk")
$marker = "$env:APPDATA\lucidagentide-desktop\installer-test-data.txt"
New-Item -ItemType Directory -Force (Split-Path $marker) | Out-Null
Set-Content -LiteralPath $marker 'kept'
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
function Get-Running { Get-CimInstance Win32_Process | Where-Object { $_.ExecutablePath -and $_.ExecutablePath.StartsWith("$app\", 'OrdinalIgnoreCase') } }
function Get-Job-Task { Get-ScheduledTask -TaskName 'LUCID Job installer-test' -ErrorAction SilentlyContinue }

# The app is started with an empty home of its own.
$real = @{ USERPROFILE = $env:USERPROFILE; APPDATA = $env:APPDATA; LOCALAPPDATA = $env:LOCALAPPDATA }
$blank = Join-Path $work 'home'
New-Item -ItemType Directory -Force "$blank\AppData\Roaming", "$blank\AppData\Local" | Out-Null
function Use-Blank-Home { $env:USERPROFILE = $blank; $env:APPDATA = "$blank\AppData\Roaming"; $env:LOCALAPPDATA = "$blank\AppData\Local" }
function Use-Real-Home { foreach ($k in $real.Keys) { Set-Item "env:$k" $real[$k] } }
function Start-App { Use-Blank-Home; $env:LUCID_JOB_OS_TASKS = '0'; Start-Process "$app\LucidAgentIDE.exe"; Use-Real-Home }

Write-Host "--- released app $Released"
Check ((Run $oldSetup '/S', '/currentuser') -eq 0) 'the released Setup installs'
Check (Test-Path "$app\resources\app.asar") 'the released app is installed'
schtasks /Create /TN 'LUCID Job installer-test' /SC ONCE /ST 23:59 /TR 'cmd /c exit' /F | Out-Null
Start-App
Check (Wait-Until { Get-Running } 60) 'the released app runs'

Write-Host '--- an update that fails: a file of the old app is held'
Get-Running | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }
# Readable, so that the app starts again, but neither renamed nor removed.
$held = [IO.File]::Open("$app\resources\app.asar", 'Open', 'Read', 'Read')
# The app Setup starts again gets the empty home too.
Use-Blank-Home
$code = Run $setup '/S', '--updated', '--force-run'
Use-Real-Home
Check ($code -eq 2) 'Setup says it failed'
Check (Wait-Until { Get-Running } 60) 'the installed app is started again'
Check (Test-Path "$app\resources\app.asar") 'the installed app is whole'
Check (-not (Test-Path "$app.new")) 'the unpacked copy is removed'
$held.Close()

Write-Host '--- update, as electron-updater starts it'
Check ((Run $setup '/S', '--updated') -eq 0) 'Setup installs over the running released app'
Check (-not (Test-Path "$app\resources\app.asar")) 'the old program is gone'
Check ((Get-Content "$app\resources\install-kind" -Raw).Trim() -eq 'nsis') 'install-kind is nsis'
foreach ($signed in "$app\LucidAgentIDE.exe", $uninstaller) {
  Check ($null -ne (Get-AuthenticodeSignature -LiteralPath $signed).SignerCertificate) "$signed is signed"
}
Check ((Get-Item "$app\LucidAgentIDE.exe").VersionInfo.CompanyName -eq 'TECHLEAD 187 LLC') 'the program names its maker'
Check ((icacls $app | Out-String) -match 'ALL APPLICATION PACKAGES') 'sandboxes may read the program'
Check ((Get-Content $marker) -eq 'kept') 'the old data is untouched'
Check ([bool](Get-Job-Task)) "the scheduled job's task stays"
Check (@($links | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 2) 'desktop and Start menu shortcuts'

Write-Host '--- the new app'
Check-Install $app
Start-App
Check (Wait-Until { try { (Invoke-RestMethod -TimeoutSec 2 http://127.0.0.1:5319/api/health).ok } catch { $false } } 180) 'the app starts and its engine answers on the release port'
Use-Blank-Home
# cmd joins the two outputs: Windows PowerShell would stop at the first line the program says on stderr.
$version = cmd /c "`"$app\resources\repo\bin\lucid.exe`" --no-engine --version 2>&1" | Out-String
$code = $LASTEXITCODE
Use-Real-Home
Write-Host $version
Check ($code -eq 0) 'lucid --version'
Check (Wait-Until { Test-Path "$blank\AppData\Local\Microsoft\WindowsApps\lucid.cmd" } 30) 'the lucid command is written'
Check (Wait-Until { (Get-ItemProperty 'HKCU:\Software\Classes\lucid\shell\open\command' -ErrorAction SilentlyContinue).'(default)' -like "*$app*" } 30) 'lucid:// opens this app'

Write-Host '--- over itself, while it runs'
Check ((Run $setup '/S') -eq 0) 'Setup installs over the running app'
Check (-not (Get-Running)) 'the running app was closed'

Write-Host '--- an update while a file of the new app is held'
$held = [IO.File]::Open("$app\resources\repo\desktop\dev.ts", 'Open', 'Read', 'Read')
Check ((Run $setup '/S', '--updated') -eq 2) 'Setup says it failed'
$held.Close()
Check (-not (Test-Path "$app.new")) 'the unpacked copy is removed'
Check-Install $app

Write-Host '--- Setup stopped in the middle'
$p = Start-Process -FilePath $setup -ArgumentList '/S', '--updated' -PassThru
Check (Wait-Until { Test-Path "$app.new\resources" } 120) 'Setup was unpacking'
& taskkill.exe /T /F /PID $p.Id | Out-Null
$p.WaitForExit()
Check (Test-Path "$app.new") 'a partial copy is left'
Check-Install $app
Check ((Run $setup '/S', '--updated') -eq 0) 'Setup runs again'
Check (-not (Test-Path "$app.new")) 'and takes the partial copy away'

Write-Host '--- beside a program that is not ours'
Copy-Item "$env:SystemRoot\System32\PING.EXE" "$app\mine.exe"
$mine = Start-Process -FilePath "$app\mine.exe" -ArgumentList '-n', '900', '127.0.0.1' -PassThru -WindowStyle Hidden
Check ((Run $setup '/S') -eq 0) 'Setup installs'
Check (-not $mine.HasExited) 'the program that is not ours runs on'
Check-Install $app

Write-Host '--- an update leaves an install for all users and an MSI alone'
function Get-Msi { Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue | Where-Object DisplayName -eq 'LucidAgentIDE' }
function Msi([string] $verb, [string] $package) { Run 'msiexec.exe' $verb, "`"$package`"", '/qn', '/norestart', '/l*v', "`"$work\msi.log`"" }
Check ((Msi '/i' $oldMsi) -eq 0) 'the released MSI installs beside this one'
# The entry of an install for all users; its uninstaller only leaves a mark that it was run.
$forAll = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\06dfb053-4084-54aa-85ca-1f4e4d9425da'
Set-Content -LiteralPath "$work\for-all.cmd" "@echo ran> `"$work\for-all-ran`"" -Encoding Ascii
New-Item -Path $forAll -Force | Out-Null
Set-ItemProperty -LiteralPath $forAll UninstallString "`"$work\for-all.cmd`" /allusers"
Check ((Run $setup '/S', '--updated') -eq 0) 'Setup updates this user''s install'
Check (@(Get-Msi).Count -eq 1) 'the MSI stays installed'
Check (-not (Test-Path "$work\for-all-ran")) 'the uninstaller for all users is not run'
Remove-Item -LiteralPath $forAll -Recurse -Force
Check ((Msi '/x' $oldMsi) -eq 0) 'the MSI removes'

Write-Host '--- uninstall'
# A folder of ours is now a junction to one of the user's, with a file of the same name as ours.
$theirs = Join-Path $work 'theirs'
New-Item -ItemType Directory -Force $theirs | Out-Null
$gl = "$app\resources\software-gl"
Copy-Item "$gl\opengl32.dll" $theirs
Set-Content -LiteralPath "$theirs\keep.txt" 'mine'
Remove-Item -LiteralPath $gl -Recurse -Force
cmd /c "mklink /J `"$gl`" `"$theirs`"" | Out-Null
# The lucid command was written into the empty home. The uninstaller runs in the real one, where its shortcuts are.
$command = "$env:LOCALAPPDATA\Microsoft\WindowsApps\lucid.cmd"
Copy-Item "$blank\AppData\Local\Microsoft\WindowsApps\lucid.cmd" $command
[void](Run $uninstaller '/currentuser', '/S')
Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path $uninstaller) } 90) 'the uninstaller ends'
function Get-Names([string] $folder) { (@(Get-ChildItem -LiteralPath $folder -Force | ForEach-Object Name) | Sort-Object) -join ' ' }
$left = "$(Get-Names $app): $(Get-Names "$app\resources")"
Check ($left -eq 'mine.exe resources: software-gl') "only what is not ours is left, $left"
if ($left -ne 'mine.exe resources: software-gl') { cmd /c "dir /s /b /a-d `"$app`"" | Select-Object -First 30 }
Check ((Test-Path "$theirs\opengl32.dll") -and (Test-Path "$theirs\keep.txt")) 'nothing was removed through the junction'
$mine.Kill()
$mine.WaitForExit()
cmd /c "rmdir `"$gl`""
Remove-Item -LiteralPath $app -Recurse -Force
Check (@($links | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 0) 'no shortcut is left'
Check (-not (Get-Job-Task)) 'no task is left'
Check (-not (Test-Path $command)) 'no lucid command is left'
Check (-not (Test-Path 'HKCU:\Software\Classes\lucid')) 'no lucid:// link is left'
Check ([Environment]::GetEnvironmentVariable('Path', 'User') -eq $userPath) 'PATH is as before'
Check ((Get-Content $marker) -eq 'kept') 'the data stays'

Write-Host '--- a folder the user picked'
$picked = Join-Path $work 'picked'
New-Item -ItemType Directory -Force $picked | Out-Null
Set-Content -LiteralPath "$picked\mine.txt" 'mine'
Check ((Run $setup '/S', "/D=$picked") -eq 0) 'Setup installs into it'
Check (Test-Path "$picked\LucidAgentIDE\LucidAgentIDE.exe") 'in a folder of its own'
[void](Run "$picked\LucidAgentIDE\Uninstall LucidAgentIDE.exe" '/currentuser', '/S')
Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path "$picked\LucidAgentIDE") } 90) 'the uninstaller ends and leaves no program'
Check ((@(Get-ChildItem -LiteralPath $picked -Force | ForEach-Object Name) -join ' ') -eq 'mine.txt') "the user's file is all that is left"

Write-Host '--- a full disk'
$vhd = Join-Path $work 'disk.vhd'
function Disk([string[]] $commands) {
  Set-Content -LiteralPath "$work\disk.txt" $commands -Encoding Ascii
  diskpart /s "$work\disk.txt" | Out-Null
}
if (-not (Test-Path 'V:\')) {
  Disk "create vdisk file=`"$vhd`" maximum=2000 type=expandable", 'attach vdisk', 'create partition primary', 'format fs=ntfs quick', 'assign letter=V'
}
if (-not (Test-Path $vhd) -or -not (Test-Path 'V:\')) {
  Write-Host '::warning title=Full disk not tried::no virtual disk could be made here'
} else {
  Check ((Run $setup '/S', '/D=V:\') -eq 0) 'Setup installs on the small disk'
  Check (Test-Path 'V:\LucidAgentIDE\LucidAgentIDE.exe') 'in a folder of its own'
  $free = ([IO.DriveInfo] 'V:\').AvailableFreeSpace
  fsutil file createnew V:\filler ($free - 200MB) | Out-Null
  Check ((Run $setup '/S', '--updated') -eq 2) 'the update fails on the full disk'
  Check (-not (Test-Path 'V:\LucidAgentIDE.new')) 'the unpacked copy is removed'
  Check-Install 'V:\LucidAgentIDE'
  [void](Run 'V:\LucidAgentIDE\Uninstall LucidAgentIDE.exe' '/currentuser', '/S')
  Check (Wait-Until { -not (Test-Path $uninstallKey) } 90) 'the uninstaller ends'
  Disk "select vdisk file=`"$vhd`"", 'detach vdisk'
}

Write-Host '--- back to the released app'
Check ((Run $setup '/S') -eq 0) 'Setup installs'
Check ((Run $oldSetup '/S', '/currentuser') -eq 0) 'the released Setup installs over it'
Check (Test-Path "$app\resources\app.asar") 'the released app is back'
Check (-not (Test-Path "$app\resources\install-kind")) 'the Rust app is gone'
Check ((Get-Content $marker) -eq 'kept') 'the data stays'
[void](Run $uninstaller '/currentuser', '/S')
Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path $uninstaller) } 90) 'the released app uninstalls'

$all = "$env:ProgramFiles\LucidAgentIDE"

Write-Host '--- Setup over the released MSI'
Check ((Msi '/i' $oldMsi) -eq 0) 'the released MSI installs'
Check ((Run $setup '/S') -eq 0) 'Setup installs'
Check (@(Get-Msi).Count -eq 0) "the released MSI's entry is gone"
Check (-not (Test-Path "$all\resources\app.asar")) "the released MSI's program is gone"
[void](Run $uninstaller '/currentuser', '/S')
Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path $uninstaller) } 90) 'the uninstaller ends'

Write-Host '--- MSI'
Check ((Msi '/i' $oldMsi) -eq 0) 'the released MSI installs'
# A folder where one of ours is to be written: the upgrade fails after the old version is taken out.
New-Item -ItemType Directory -Force "$all\resources\install-kind" | Out-Null
Check ((Msi '/i' $msi) -eq 1603) 'an upgrade that cannot write a file fails'
Check ((Test-Path "$all\resources\app.asar") -and (Test-Path "$all\LucidAgentIDE.exe")) 'and the released program is back'
Check (@(Get-Msi).Count -eq 1) 'and is the one installed'
Remove-Item -LiteralPath "$all\resources\install-kind" -Recurse -Force
Check ((Msi '/i' $msi) -eq 0) 'the MSI installs over it'
Check (@(Get-Msi).Count -eq 1) 'one installed program'
Check (-not (Test-Path "$all\resources\app.asar")) 'the old program is gone'
Check ((Get-Content "$all\resources\install-kind" -Raw).Trim() -eq 'msi') 'install-kind is msi'
Check-Install $all
schtasks /Create /TN 'LUCID Job installer-test' /SC ONCE /ST 23:59 /TR 'cmd /c exit' /F | Out-Null
Check ((Msi '/x' $msi) -eq 0) 'the MSI removes'
Check (-not (Test-Path $all)) 'no program is left'
Check (@(Get-Msi).Count -eq 0) 'no entry is left'
Check (-not (Get-Job-Task)) 'no task is left'
Check (-not (Test-Path 'HKLM:\Software\Classes\lucid')) 'no lucid:// link is left'
Check ((Get-Content $marker) -eq 'kept') 'the data stays'
if ($script:failed) { Get-Content "$work\msi.log" -Tail 60 -ErrorAction SilentlyContinue }

Write-Host "$($script:failed) checks failed"
exit ([int] ($script:failed -gt 0))
