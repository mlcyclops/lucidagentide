# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# Tries the built Windows installers on one of our Windows runners, with administrator rights: it installs and removes
# for real, and test_remove.ps1 runs before and after it. Never run this on a computer somebody uses.
#   test_installers.ps1 -Dir <folder with the signing job's LucidAgent-Setup.exe and LucidAgent-<version>-x64.msi>
#     -Released 2.8.4 [-Only <groups>] [-Unsigned]
# Setup: over the released Electron app with a file held, then while it runs, as electron-updater starts it; the start
# of the new app and its `lucid`; as 2.8.4 starts it; over itself while it runs, with a file held, twice at once,
# stopped while it unpacks and while it removes the old app, and beside files and links that are not ours; the
# uninstaller; an update that would take an install for all users; folders the user picked; a full disk; back to the
# released app; over the released MSI. MSI: a failed upgrade of the released one, the upgrade, removal.
# -Only runs the named groups, each of which needs no other: update (from the released app to the uninstaller),
# picked, disk, back, over-msi, msi. -Unsigned is for installers made without a certificate. Each case has 30 minutes
# (the MSI case alone takes 14); one that takes longer is named and ends the test.
param(
  [Parameter(Mandatory = $true)] [string] $Dir,
  [Parameter(Mandatory = $true)] [string] $Released,
  [ValidateSet('update', 'picked', 'disk', 'back', 'over-msi', 'msi')] [string[]] $Only,
  [switch] $Unsigned
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
$script:failed = 0

function Wanted([string] $group) { -not $Only -or $Only -contains $group }
# A case begins. A process of its own watches the clock: the case may hang anywhere, and this one cannot look.
$script:watch = $null
function Case([string] $name) {
  if ($script:watch) { Stop-Process -Id $script:watch.Id -Force -ErrorAction SilentlyContinue }
  Write-Host "--- $(Get-Date -Format HH:mm:ss) $name"
  $code = "if (-not (Get-Process -Id $PID).WaitForExit(1800000)) { Write-Output '::error::the case `"$($name -replace "'", "''")`" did not end'; taskkill.exe /T /F /PID $PID }"
  $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($code))
  $script:watch = Start-Process powershell.exe -NoNewWindow -PassThru -ArgumentList '-NoProfile', '-EncodedCommand', $encoded
}
function Check([bool] $ok, [string] $what) {
  if ($ok) { Write-Host "ok    $what" } else { Write-Host "::error::$what"; $script:failed++ }
}
function Run([string] $file, [string[]] $arguments) {
  $p = Start-Process -FilePath $file -ArgumentList $arguments -PassThru
  # The released Setup takes four minutes on our runner, and two of these jobs run side by side.
  if (-not $p.WaitForExit(1200000)) {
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
  if (-not (Test-Path -LiteralPath "$folder\LucidAgentIDE.exe")) { Check $false "a program is in $folder"; return }
  $said = Join-Path $work 'check-install.txt'
  Use-Blank-Home
  $p = Start-Process "$folder\LucidAgentIDE.exe" '--check-install' -Wait -PassThru -RedirectStandardOutput $said
  Use-Real-Home
  Get-Content $said
  Check ($p.ExitCode -eq 0) "--check-install $(Get-Content $said -Tail 3)"
}
# What an uninstaller left, in one note on the run's page: it takes only ten errors from a step.
function Show-Left([string] $folder) {
  $left = @(Get-ChildItem -LiteralPath $folder -Recurse -Force -ErrorAction SilentlyContinue)
  $names = @($left | Select-Object -First 40 | ForEach-Object { $_.FullName.Substring($folder.Length + 1) }) -join '%0A'
  if ($left.Count) { Write-Host "::notice title=$($left.Count) left in $folder::$names" }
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
function Get-Job-Task([string] $name = 'installer-test') { Get-ScheduledTask -TaskName "LUCID Job $name" -ErrorAction SilentlyContinue }
# A job's task as the app registers it (desktop/os_schedule.ts), for the install in $folder.
function New-Job-Task([string] $folder, [string] $name = 'installer-test') {
  $action = New-ScheduledTaskAction -Execute "$env:SystemRoot\System32\conhost.exe" -Argument "--headless `"$folder\resources\repo\bin\lucid.exe`" jobs"
  Register-ScheduledTask -TaskName "LUCID Job $name" -Action $action -Trigger (New-ScheduledTaskTrigger -Once -At '23:59') -Force | Out-Null
}
$runOnce = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\RunOnce'
function Get-Resume { (Get-ItemProperty -LiteralPath $runOnce -ErrorAction SilentlyContinue).'!LucidAgentSetup' }
$forAll = 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\06dfb053-4084-54aa-85ca-1f4e4d9425da'
# The entry of an install for all users; its uninstaller only leaves a mark that it was run.
function New-For-All {
  Set-Content -LiteralPath "$work\for-all.cmd" "@echo ran> `"$work\for-all-ran`"" -Encoding Ascii
  New-Item -Path $forAll -Force | Out-Null
  Set-ItemProperty -LiteralPath $forAll UninstallString "`"$work\for-all.cmd`" /allusers"
}

# The app is started with an empty home of its own.
$real = @{ USERPROFILE = $env:USERPROFILE; APPDATA = $env:APPDATA; LOCALAPPDATA = $env:LOCALAPPDATA }
$blank = Join-Path $work 'home'
New-Item -ItemType Directory -Force "$blank\AppData\Roaming", "$blank\AppData\Local" | Out-Null
function Use-Blank-Home { $env:USERPROFILE = $blank; $env:APPDATA = "$blank\AppData\Roaming"; $env:LOCALAPPDATA = "$blank\AppData\Local" }
function Use-Real-Home { foreach ($k in $real.Keys) { Set-Item "env:$k" $real[$k] } }
function Start-App { Use-Blank-Home; $env:LUCID_JOB_OS_TASKS = '0'; Start-Process "$app\LucidAgentIDE.exe"; Use-Real-Home }
function Get-Msi { Get-ItemProperty 'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*', 'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue | Where-Object DisplayName -eq 'LucidAgentIDE' }
function Msi([string] $verb, [string] $package) { Run 'msiexec.exe' $verb, "`"$package`"", '/qn', '/norestart', '/l*v', "`"$work\msi.log`"" }

if (Wanted 'update') {
  Case "released app $Released"
  Check ((Run $oldSetup '/S', '/currentuser') -eq 0) 'the released Setup installs'
  Check (Test-Path "$app\resources\app.asar") 'the released app is installed'
  New-Job-Task $app
  # Another install's.
  New-Job-Task (Join-Path $work 'another') 'installer-other'
  Start-App
  Check (Wait-Until { Get-Running } 60) 'the released app runs'

  Case 'an update that fails: a file of the old app is held'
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

  Case 'update, as electron-updater starts it'
  Check ((Run $setup '/S', '--updated') -eq 0) 'Setup installs over the running released app'
  Check (-not (Test-Path "$app\resources\app.asar")) 'the old program is gone'
  Check ((Get-Content "$app\resources\install-kind" -Raw).Trim() -eq 'nsis') 'install-kind is nsis'
  foreach ($signed in "$app\LucidAgentIDE.exe", $uninstaller) {
    $certificate = (Get-AuthenticodeSignature -LiteralPath $signed).SignerCertificate
    Check (($null -eq $certificate) -eq $Unsigned.IsPresent) "$signed is $(if ($Unsigned) { 'not ' })signed"
  }
  Check ((Get-Item "$app\LucidAgentIDE.exe").VersionInfo.CompanyName -eq 'TECHLEAD 187 LLC') 'the program names its maker'
  Check ((icacls $app | Out-String) -match 'ALL APPLICATION PACKAGES') 'sandboxes may read the program'
  Check ((Get-Content $marker) -eq 'kept') 'the old data is untouched'
  Check ([bool](Get-Job-Task)) "the scheduled job's task stays"
  Check (@($links | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 2) 'desktop and Start menu shortcuts'

  Case 'the new app'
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

  Case 'as 2.8.4 starts it, without /S'
  Use-Blank-Home
  Check ((Run $setup '--updated', '--force-run') -eq 0) 'Setup ends without a page to answer'
  Use-Real-Home
  Check (Wait-Until { Get-Running } 60) 'and starts the app'
  Get-Running | ForEach-Object { Stop-Process -Id $_.ProcessId -Force }

  Case 'over itself, while it runs'
  Check ((Run $setup '/S') -eq 0) 'Setup installs over the running app'
  Check (-not (Get-Running)) 'the running app was closed'

  Case 'an update while a file of the new app is held'
  $held = [IO.File]::Open("$app\resources\repo\desktop\dev.ts", 'Open', 'Read', 'Read')
  Check ((Run $setup '/S', '--updated') -eq 2) 'Setup says it failed'
  $held.Close()
  Check (-not (Test-Path "$app.new")) 'the unpacked copy is removed'
  Check (-not (Get-Resume)) 'and nothing is left for the next sign-in'
  Check-Install $app

  Case 'a second Setup while one runs'
  $p = Start-Process -FilePath $setup -ArgumentList '/S', '--updated' -PassThru
  $null = $p.Handle
  Check (Wait-Until { Test-Path "$app.new\resources" } 120) 'the first is unpacking'
  Check ((Run $setup '/S') -eq 2) 'the second says it did nothing'
  Check ($p.WaitForExit(600000) -and $p.ExitCode -eq 0) 'the first installs'
  Check-Install $app

  Case 'Setup stopped in the middle'
  $p = Start-Process -FilePath $setup -ArgumentList '/S', '--updated' -PassThru
  Check (Wait-Until { Test-Path "$app.new\resources" } 120) 'Setup was unpacking'
  & taskkill.exe /T /F /PID $p.Id | Out-Null
  $p.WaitForExit()
  Check (Test-Path "$app.new") 'a partial copy is left'
  Check-Install $app
  Check ((Run $setup '/S', '--updated') -eq 0) 'Setup runs again'
  Check (-not (Test-Path "$app.new") -and -not (Test-Path "$app.new.lucid-setup")) 'and takes the partial copy away'

  Case 'a folder of the name Setup unpacks into, not its own'
  New-Item -ItemType Directory -Force "$app.new" | Out-Null
  Set-Content -LiteralPath "$app.new\mine.txt" 'mine'
  Check ((Run $setup '/S', '--updated') -eq 0) 'Setup installs'
  Check ((Get-Content -LiteralPath "$app.new\mine.txt") -eq 'mine') 'and leaves it alone'
  Check (-not (Test-Path "$app.new2")) 'and takes its own away'
  Remove-Item -LiteralPath "$app.new" -Recurse -Force

  Case 'Setup stopped while it removes the old app, and the next sign-in'
  $p = Start-Process -FilePath $setup -ArgumentList '/S', '--updated' -PassThru
  # The program goes first, and the rest takes seconds.
  for ($i = 0; $i -lt 20000 -and -not ((Test-Path "$app.new\resources") -and -not (Test-Path "$app\LucidAgentIDE.exe")); $i++) { Start-Sleep -Milliseconds 10 }
  & taskkill.exe /T /F /PID $p.Id | Out-Null
  $p.WaitForExit()
  Check (-not (Test-Path "$app\LucidAgentIDE.exe")) 'it was stopped with no app installed'
  $entry = Get-Resume
  Check ($entry -match '^"([^"]+)" (.+)$') "the next sign-in is to finish it: $entry"
  if ($Matches) {
    $copy, $arguments = $Matches[1], $Matches[2].Split(' ')
    Check (Test-Path -LiteralPath $copy) 'the Setup it starts is there'
    # What Windows does at the sign-in.
    Check ((Run $copy $arguments) -eq 0) 'and finishes the update'
  }
  Check-Install $app
  Check (Test-Path $uninstallKey) 'the app is registered'
  Check (-not (Get-Resume)) 'nothing is left for the next sign-in'

  Case 'beside a program that is not ours'
  Copy-Item "$env:SystemRoot\System32\PING.EXE" "$app\mine.exe"
  $mine = Start-Process -FilePath "$app\mine.exe" -ArgumentList '-n', '3600', '127.0.0.1' -PassThru -WindowStyle Hidden
  Check ((Run $setup '/S') -eq 0) 'Setup installs'
  Check (-not $mine.HasExited) 'the program that is not ours runs on'
  # Moved in beside it: nothing of the unpacked copy is left.
  Check (Test-Path -LiteralPath "$app\mine.exe") 'and is still there'
  Check (-not (Test-Path -LiteralPath "$app.new")) 'the unpacked copy is gone'
  Check-Install $app
  # Beside a file that is not its own Setup copies the app in, file by file, which takes minutes: the cases up to the
  # uninstall, which do not need it, run without.
  if (-not $mine.HasExited) { $mine.Kill(); $mine.WaitForExit() }
  Remove-Item -LiteralPath "$app\mine.exe" -Force

  Case 'an update writes nothing through a link'
  $linked = Join-Path $work 'linked'
  New-Item -ItemType Directory -Force $linked | Out-Null
  Set-Content -LiteralPath "$linked\opengl32.dll" 'mine'
  Remove-Item -LiteralPath "$app\resources\software-gl" -Recurse -Force
  cmd /c "mklink /J `"$app\resources\software-gl`" `"$linked`"" | Out-Null
  Check ((Run $setup '/S') -eq 0) 'Setup installs'
  Check ((Get-Content -LiteralPath "$linked\opengl32.dll") -eq 'mine') "the user's file is as it was"
  Check-Install $app

  Case 'an update leaves an install for all users and an MSI alone'
  Check ((Msi '/i' $oldMsi) -eq 0) 'the released MSI installs beside this one'
  New-For-All
  Check ((Run $setup '/S', '--updated') -eq 0) 'Setup updates this user''s install'
  Check (@(Get-Msi).Count -eq 1) 'the MSI stays installed'
  Check (-not (Test-Path "$work\for-all-ran")) 'the uninstaller for all users is not run'
  Remove-Item -LiteralPath $forAll -Recurse -Force
  Check ((Msi '/x' $oldMsi) -eq 0) 'the MSI removes'

  Case 'uninstall'
  Copy-Item "$env:SystemRoot\System32\PING.EXE" "$app\mine.exe"
  $mine = Start-Process -FilePath "$app\mine.exe" -ArgumentList '-n', '3600', '127.0.0.1' -PassThru -WindowStyle Hidden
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
  if ($left -ne 'mine.exe resources: software-gl') { Show-Left $app }
  Check ((Test-Path "$theirs\opengl32.dll") -and (Test-Path "$theirs\keep.txt")) 'nothing was removed through the junction'
  Check (-not $mine.HasExited) 'and still runs'
  if (-not $mine.HasExited) { $mine.Kill(); $mine.WaitForExit() }
  cmd /c "rmdir `"$gl`""
  Remove-Item -LiteralPath $app -Recurse -Force
  Check (@($links | Where-Object { Test-Path -LiteralPath $_ }).Count -eq 0) 'no shortcut is left'
  Check (-not (Get-Job-Task)) 'no task is left'
  Check ([bool](Get-Job-Task 'installer-other')) "another install's task stays"
  Unregister-ScheduledTask -TaskName 'LUCID Job installer-other' -Confirm:$false
  Check (-not (Test-Path $command)) 'no lucid command is left'
  Check (-not (Test-Path 'HKCU:\Software\Classes\lucid')) 'no lucid:// link is left'
  Check ([Environment]::GetEnvironmentVariable('Path', 'User') -eq $userPath) 'PATH is as before'
  Check ((Get-Content $marker) -eq 'kept') 'the data stays'

  Case 'an update with nobody to ask keeps an install for all users'
  New-For-All
  Check ((Run $setup '/S', '--updated') -eq 2) 'Setup does nothing'
  Check (-not (Test-Path "$work\for-all-ran")) 'the uninstaller for all users is not run'
  Check (-not (Test-Path "$app\LucidAgentIDE.exe")) 'and no second install appears'
  Remove-Item -LiteralPath $forAll -Recurse -Force
}

if (Wanted 'picked') {
  Case 'a folder the user picked'
  $picked = Join-Path $work 'picked'
  New-Item -ItemType Directory -Force $picked | Out-Null
  Set-Content -LiteralPath "$picked\mine.txt" 'mine'
  Check ((Run $setup '/S', "/D=$picked") -eq 0) 'Setup installs into it'
  Check (Test-Path "$picked\LucidAgentIDE\LucidAgentIDE.exe") 'in a folder of its own'
  [void](Run "$picked\LucidAgentIDE\Uninstall LucidAgentIDE.exe" '/currentuser', '/S')
  Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path "$picked\LucidAgentIDE") } 90) 'the uninstaller ends and leaves no program'
  if (Test-Path "$picked\LucidAgentIDE") { Show-Left "$picked\LucidAgentIDE" }
  Check ((@(Get-ChildItem -LiteralPath $picked -Force | ForEach-Object Name) -join ' ') -eq 'mine.txt') "the user's file is all that is left"

  Case "a folder of the user's own with the app's name"
  $named = Join-Path $work 'proj\lucidagentide'
  New-Item -ItemType Directory -Force $named | Out-Null
  Set-Content -LiteralPath "$named\README.txt" 'mine'
  Check ((Run $setup '/S', "/D=$named") -eq 0) 'Setup installs'
  Check (Test-Path "$named\LucidAgentIDE\LucidAgentIDE.exe") 'into a folder below it'
  [void](Run "$named\LucidAgentIDE\Uninstall LucidAgentIDE.exe" '/currentuser', '/S')
  Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path "$named\LucidAgentIDE") } 90) 'the uninstaller ends'
  Check ((Get-Content -LiteralPath "$named\README.txt") -eq 'mine') "the user's file is as it was"
}

if (Wanted 'disk') {
  Case 'a full disk'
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
    Check ((Run $setup '/S', '/D=V:\apps') -eq 0) 'Setup installs on the small disk'
    Check (Test-Path 'V:\apps\LucidAgentIDE\LucidAgentIDE.exe') 'in a folder of its own'
    $free = ([IO.DriveInfo] 'V:\').AvailableFreeSpace
    fsutil file createnew V:\filler ($free - 200MB) | Out-Null
    Check ((Run $setup '/S', '--updated') -eq 2) 'the update fails on the full disk'
    Check (-not (Test-Path 'V:\apps\LucidAgentIDE.new')) 'the unpacked copy is removed'
    Check-Install 'V:\apps\LucidAgentIDE'
    [void](Run 'V:\apps\LucidAgentIDE\Uninstall LucidAgentIDE.exe' '/currentuser', '/S')
    Check (Wait-Until { -not (Test-Path $uninstallKey) } 90) 'the uninstaller ends'
    Disk "select vdisk file=`"$vhd`"", 'detach vdisk'
  }
}

if (Wanted 'back') {
  Case 'back to the released app'
  Check ((Run $setup '/S') -eq 0) 'Setup installs'
  Check ((Run $oldSetup '/S', '/currentuser') -eq 0) 'the released Setup installs over it'
  Check (Test-Path "$app\resources\app.asar") 'the released app is back'
  Check (-not (Test-Path "$app\resources\install-kind")) 'the Rust app is gone'
  Check ((Get-Content $marker) -eq 'kept') 'the data stays'
  [void](Run $uninstaller '/currentuser', '/S')
  Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path $uninstaller) } 90) 'the released app uninstalls'
}

$all = "$env:ProgramFiles\LucidAgentIDE"

if (Wanted 'over-msi') {
  Case 'Setup over the released MSI'
  Check ((Msi '/i' $oldMsi) -eq 0) 'the released MSI installs'
  Check ((Run $setup '/S') -eq 0) 'Setup installs'
  Check (@(Get-Msi).Count -eq 0) "the released MSI's entry is gone"
  Check (-not (Test-Path "$all\resources\app.asar")) "the released MSI's program is gone"
  [void](Run $uninstaller '/currentuser', '/S')
  Check (Wait-Until { -not (Test-Path $uninstallKey) -and -not (Test-Path $uninstaller) } 90) 'the uninstaller ends'
}

if (Wanted 'msi') {
  Case 'MSI'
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
  New-Job-Task $all
  New-Job-Task $app 'installer-other'
  Check ((Msi '/x' $msi) -eq 0) 'the MSI removes'
  Check (-not (Test-Path $all)) 'no program is left'
  Check (@(Get-Msi).Count -eq 0) 'no entry is left'
  Check (-not (Get-Job-Task)) 'no task is left'
  Check ([bool](Get-Job-Task 'installer-other')) "a user's own install keeps its task"
  Unregister-ScheduledTask -TaskName 'LUCID Job installer-other' -Confirm:$false
  Check (-not (Test-Path 'HKLM:\Software\Classes\lucid')) 'no lucid:// link is left'
  Check ((Get-Content $marker) -eq 'kept') 'the data stays'
  if ($script:failed) { Get-Content "$work\msi.log" -Tail 60 -ErrorAction SilentlyContinue }
}

if ($script:watch) { Stop-Process -Id $script:watch.Id -Force -ErrorAction SilentlyContinue }
Write-Host "$($script:failed) checks failed"
exit ([int] ($script:failed -gt 0))
