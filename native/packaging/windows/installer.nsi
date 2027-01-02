; Copyright (c) 2026 TechLead 187 LLC
; SPDX-License-Identifier: BUSL-1.1
;
; LucidAgent-Setup.exe: per user, no administrator. pack.ps1 writes defines.nsh (version, folders and what the
; uninstaller removes) and compiles this; with UNINSTALLER_ONLY only to get the uninstaller out and signed, which a
; second compile puts into the Setup in place of its own (SIGNED_UNINSTALLER).
;
; The new app is unpacked beside the install folder and takes its place only when it is whole and the old one could
; be removed: a full disk or a held file leaves the installed app as it was. A Setup that is stopped after it began to
; remove the old app is finished by a copy of itself at the next sign-in (RunOnce, --resume). One Setup runs at a time.
;
; It takes the place of the released Electron app, which electron-builder installed with the same registry keys,
; program name and shortcuts, and of an older version of itself. It runs the installed version's own uninstaller
; with `--updated`, as electron-builder's installer does, so the data, the scheduled jobs' tasks and the shortcuts
; stay. electron-updater starts it with `--updated` and `--force-run` to start the app afterwards, from 2.8.4 without
; `/S`: it shows no pages then either. The app has ended by then, so with `--force-run` every failure also starts the
; app that is still installed. Going back, the old Setup runs this uninstaller the same way.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
!include "StrFunc.nsh"
!include "${DEFINES}"

; electron-builder's key for the app id com.lucidagentide.desktop (UUID version 5).
!define APP_GUID "06dfb053-4084-54aa-85ca-1f4e4d9425da"
!define INSTALL_KEY "Software\${APP_GUID}"
!define UNINSTALL_ROOT "Software\Microsoft\Windows\CurrentVersion\Uninstall"
!define UNINSTALL_KEY "${UNINSTALL_ROOT}\${APP_GUID}"
!define EXE "LucidAgentIDE.exe"
!define UNINSTALLER "Uninstall LucidAgentIDE.exe"
!define LINK "Lucid Agent.lnk"
!define POWERSHELL "$SYSDIR\WindowsPowerShell\v1.0\powershell.exe"
!define RUN_SCRIPT '"${POWERSHELL}" -NoProfile -NonInteractive -ExecutionPolicy Bypass -WindowStyle Hidden -File'
; Beside the folder that is being unpacked, which is Setup's own to remove while this file is there.
!define MARKER ".lucid-setup"
; What finishes a Setup that was stopped: a copy of it, and the folder it installs into.
!define RESUME_KEY "Software\LucidAgentSetup"
!define RESUME_EXE "$LOCALAPPDATA\LucidAgentIDE-resume-setup.exe"
!define RUNONCE_KEY "Software\Microsoft\Windows\CurrentVersion\RunOnce"
!define RUNONCE_NAME "!LucidAgentSetup"
${StrStr}

Name "Lucid Agent"
OutFile "${OUTFILE}"
RequestExecutionLevel user
ManifestDPIAware true
!ifdef PACK_FAST
  SetCompressor /SOLID zlib
!else
  SetCompressor /SOLID lzma
!endif
; A file that cannot be written ends the installation (.onInstFailed): a silent one would skip it.
AllowSkipFiles off
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "LucidAgentIDE"
VIAddVersionKey "CompanyName" "TECHLEAD 187 LLC"
VIAddVersionKey "FileDescription" "Lucid Agent Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 TechLead 187 LLC"
!ifdef UNINSTALLER_OUT
  !uninstfinalize 'cmd /c copy /y "%1" "${UNINSTALLER_OUT}"' = 0
!endif
!ifdef SIGNED_UNINSTALLER
  !uninstfinalize 'cmd /c copy /y "${SIGNED_UNINSTALLER}" "%1"' = 0
!endif

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
!define MUI_PAGE_CUSTOMFUNCTION_LEAVE PickedFolder
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_RUN "$INSTDIR\${EXE}"
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Var Updated
Var ForceRun
Var KeepShortcuts
Var OldDir
Var OldUninstaller
Var NewDir
Var Held
Var OwnUpdate
Var Unattended
Var Resume
Var Shared
Var Armed

; $R9 = "1" when the flag is among the arguments.
!macro HasFlag FLAG OUT
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "${FLAG}" $R1
  ${If} ${Errors}
    StrCpy ${OUT} ""
  ${Else}
    StrCpy ${OUT} "1"
  ${EndIf}
!macroend

; The path between the quotes at the start of an UninstallString.
!macro QuotedPath FROM OUT
  StrCpy ${OUT} ${FROM} "" 1
  StrCpy $R0 0
  ${Do}
    StrCpy $R1 ${OUT} 1 $R0
    ${If} $R1 == ""
    ${OrIf} $R1 == '"'
      ${ExitDo}
    ${EndIf}
    IntOp $R0 $R0 + 1
  ${Loop}
  StrCpy ${OUT} ${OUT} $R0
!macroend

; A failure is told to whoever started Setup, also when it shows no pages; a /S run has nobody to read it.
!macro Say TEXT
  ${If} $Unattended != "1"
    MessageBox MB_OK|MB_ICONSTOP "${TEXT}"
  ${EndIf}
!macroend

; A folder the user picked, on the folder page or with /D=, gets a folder of the app's own below it: sandboxes are
; given the right to read the install folder, and what runs from it is ended. A folder with the app's name is that
; only when it is missing, empty or holds the uninstaller: else it is something of the user's with the same name.
Function OwnFolder
  ${Do}
    StrCpy $R0 $INSTDIR 1 -1
    ${If} $R0 != "\"
      ${ExitDo}
    ${EndIf}
    StrCpy $INSTDIR $INSTDIR -1
  ${Loop}
  ${Do}
    ${GetFileName} "$INSTDIR" $R0
    ${If} $R0 == "LucidAgentIDE"
      ${DirState} "$INSTDIR" $R0
      ${If} $R0 <> 1
      ${OrIf} ${FileExists} "$INSTDIR\${UNINSTALLER}"
        ${ExitDo}
      ${EndIf}
    ${EndIf}
    StrCpy $INSTDIR "$INSTDIR\LucidAgentIDE"
  ${Loop}
FunctionEnd

; Where the app is installed already, it stays.
Function PickedFolder
  ReadRegStr $R1 HKCU "${INSTALL_KEY}" "InstallLocation"
  ${If} $INSTDIR != $R1
    Call OwnFolder
  ${EndIf}
FunctionEnd

Function .onInit
  StrCpy $Unattended ""
  ${If} ${Silent}
    StrCpy $Unattended "1"
  ${EndIf}
  ; The released Setup's name for the same, so that an old and a new one exclude each other too.
  System::Call 'kernel32::CreateMutex(i 0, i 1, t "${APP_GUID}") i .R0 ?e'
  Pop $R0
  ${If} $R0 = 183
    !insertmacro Say "Lucid Agent Setup is already running."
    SetErrorLevel 2
    Quit
  ${EndIf}
  !insertmacro HasFlag "--updated" $Updated
  !insertmacro HasFlag "--force-run" $ForceRun
  !insertmacro HasFlag "--resume" $Resume
  SetShellVarContext current
  ${If} $Resume == "1"
    ReadRegStr $INSTDIR HKCU "${RESUME_KEY}" "Folder"
    ${If} $INSTDIR == ""
      Quit
    ${EndIf}
    StrCpy $Updated "1"
  ${ElseIf} $INSTDIR != ""
    Call PickedFolder
  ${Else}
    ReadRegStr $INSTDIR HKCU "${INSTALL_KEY}" "InstallLocation"
    ${If} $INSTDIR == ""
      StrCpy $INSTDIR "$LOCALAPPDATA\Programs\LucidAgentIDE"
    ${EndIf}
  ${EndIf}
  ; The update of 2.8.4 comes without /S.
  ${If} $Updated == "1"
  ${AndIf} $ForceRun == "1"
    SetSilent silent
  ${EndIf}
FunctionEnd

; The updater waits for no answer: after a failure the user still has an app, if one is left.
Function StartInstalled
  ${If} $ForceRun == "1"
    ${If} ${FileExists} "$INSTDIR\${EXE}"
      Exec '"$INSTDIR\${EXE}"'
    ${ElseIf} ${FileExists} "$OldDir\${EXE}"
      Exec '"$OldDir\${EXE}"'
    ${EndIf}
  ${EndIf}
FunctionEnd

; The new folder, when it is one Setup made. The marker stays as long as a part of the folder does.
Function RemoveNewDir
  ${If} $NewDir != ""
  ${AndIf} ${FileExists} "$NewDir${MARKER}"
    SetOutPath "$PLUGINSDIR"
    RMDir /r "$NewDir"
    ${IfNot} ${FileExists} "$NewDir\*.*"
      Delete "$NewDir${MARKER}"
    ${EndIf}
  ${EndIf}
FunctionEnd

; Should Setup be stopped from here on, the next sign-in runs a copy of it again. The copy, because the file that was
; started may be gone by then (the updater's cache, Downloads).
Function ArmResume
  ${If} $EXEPATH != "${RESUME_EXE}"
    ClearErrors
    CopyFiles /SILENT "$EXEPATH" "${RESUME_EXE}"
    ${If} ${Errors}
      Return
    ${EndIf}
  ${EndIf}
  WriteRegStr HKCU "${RESUME_KEY}" "Folder" "$INSTDIR"
  StrCpy $R0 '"${RESUME_EXE}" /S --resume'
  ${If} $ForceRun == "1"
    StrCpy $R0 "$R0 --force-run"
  ${EndIf}
  WriteRegStr HKCU "${RUNONCE_KEY}" "${RUNONCE_NAME}" $R0
  StrCpy $Armed "1"
FunctionEnd

; The copy cannot delete itself: the next Setup or the uninstaller does.
!macro DisarmResume
  DeleteRegValue HKCU "${RUNONCE_KEY}" "${RUNONCE_NAME}"
  DeleteRegKey HKCU "${RESUME_KEY}"
  Delete "${RESUME_EXE}"
!macroend

Function Fail
  Call RemoveNewDir
  ; Nothing is to be finished while the old app is whole.
  ${If} $Armed == "1"
  ${AndIf} ${FileExists} "$OldDir\${EXE}"
    !insertmacro DisarmResume
  ${EndIf}
  Call StartInstalled
  SetErrorLevel 2
  Quit
FunctionEnd

Function .onInstFailed
  Call RemoveNewDir
  Call StartInstalled
FunctionEnd

; A version installed for all users lies in Program Files; only its own uninstaller, elevated, removes it. Without
; that a new installation stops, so that the computer does not get two. SetRegView takes no variable: one copy per view.
!macro RemoveForAllUsersIn VIEW
  SetRegView ${VIEW}
  ReadRegStr $R2 HKLM "${UNINSTALL_KEY}" "UninstallString"
  ${If} $R2 != ""
    !insertmacro QuotedPath $R2 $R3
    ${GetParent} $R3 $OldDir
    ExecShellWait "runas" "$R3" "/S /KEEP_APP_DATA /allusers --updated" SW_HIDE
    ; The uninstaller goes on from a copy of itself; wait for its last step, two minutes at most.
    ${For} $R4 1 120
      ReadRegStr $R2 HKLM "${UNINSTALL_KEY}" "UninstallString"
      ${If} $R2 == ""
        ${ExitFor}
      ${EndIf}
      Sleep 1000
    ${Next}
    ${If} $R2 != ""
      SetRegView default
      !insertmacro Say "The version of Lucid Agent installed for all users could not be removed. Remove it in Windows Settings, then run this setup again."
      Call Fail
    ${EndIf}
  ${EndIf}
  SetRegView default
!macroend

; The MSI, the Electron app's or ours, installs for the whole computer too; only Windows Installer removes it,
; elevated. Its entry is keyed by a product code, found by name: $R2 is the code, or empty.
Function FindMsi
  StrCpy $R4 0
  ${Do}
    EnumRegKey $R2 HKLM "${UNINSTALL_ROOT}" $R4
    ${If} $R2 == ""
      ${ExitDo}
    ${EndIf}
    ReadRegStr $R3 HKLM "${UNINSTALL_ROOT}\$R2" "DisplayName"
    ReadRegDWORD $R5 HKLM "${UNINSTALL_ROOT}\$R2" "WindowsInstaller"
    ${If} $R3 == "LucidAgentIDE"
    ${AndIf} $R5 == 1
      ${ExitDo}
    ${EndIf}
    IntOp $R4 $R4 + 1
  ${Loop}
FunctionEnd

!macro RemoveMsiIn VIEW
  SetRegView ${VIEW}
  Call FindMsi
  ${If} $R2 != ""
    StrCpy $OldDir "$PROGRAMFILES64\LucidAgentIDE"
    nsExec::ExecToLog '${RUN_SCRIPT} "$PLUGINSDIR\cleanup.ps1" -InstallDir "$OldDir"'
    Pop $R0
    ExecShellWait "runas" "$SYSDIR\msiexec.exe" "/x $R2 /qn /norestart" SW_HIDE
    ReadRegStr $R3 HKLM "${UNINSTALL_ROOT}\$R2" "DisplayName"
    ${If} $R3 != ""
      SetRegView default
      !insertmacro Say "The Lucid Agent installed for all users could not be removed. Remove it in Windows Settings, then run this setup again."
      Call Fail
    ${EndIf}
  ${EndIf}
  SetRegView default
!macroend

; Sets $Shared, and $OldDir to its folder, when Lucid Agent is installed for the whole computer.
!macro FindSharedIn VIEW
  SetRegView ${VIEW}
  ReadRegStr $R2 HKLM "${UNINSTALL_KEY}" "UninstallString"
  ${If} $R2 != ""
    !insertmacro QuotedPath $R2 $R3
    ${GetParent} $R3 $OldDir
    StrCpy $Shared "1"
  ${EndIf}
  Call FindMsi
  ${If} $R2 != ""
    StrCpy $OldDir "$PROGRAMFILES64\LucidAgentIDE"
    StrCpy $Shared "1"
  ${EndIf}
  SetRegView default
!macroend

; Removing it takes the app from everybody on the computer, so its user decides, before anything is done. An update
; with nobody to ask (/S) keeps it; a /S run that is no update is the choice of whoever started it.
Function AskShared
  ${If} $Unattended != "1"
    MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Lucid Agent is installed for everyone on this computer. If you continue, that installation is removed and Lucid Agent is installed for you only: other people who use this computer will no longer have it." IDOK go
    Call Fail
    go:
  ${ElseIf} $Updated == "1"
    Call Fail
  ${EndIf}
FunctionEnd

; Before anything is done: a user who cancels here loses nothing.
Function AskRunning
  ${If} $Updated != "1"
    ReadEnvStr $R1 USERNAME
    nsExec::ExecToStack '"$SYSDIR\tasklist.exe" /FI "IMAGENAME eq ${EXE}" /FI "USERNAME eq $R1" /NH'
    Pop $R0
    Pop $R2
    ${StrStr} $R3 $R2 "${EXE}"
    ${If} $R3 != ""
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Lucid Agent is running. It will be closed." /SD IDOK IDOK stop
      SetErrorLevel 1
      Quit
      stop:
    ${EndIf}
  ${EndIf}
FunctionEnd

; Ends what runs from the install folder.
Function StopApp
  ${If} $Updated == "1"
    ; The app that started the update is ending by itself.
    Sleep 2000
  ${EndIf}
  File "/oname=$PLUGINSDIR\cleanup.ps1" "${APP_SOURCE}\resources\windows\cleanup.ps1"
  File "/oname=$PLUGINSDIR\programs.txt" "${APP_SOURCE}\resources\windows\programs.txt"
  nsExec::ExecToLog '${RUN_SCRIPT} "$PLUGINSDIR\cleanup.ps1" -InstallDir "$INSTDIR"'
  Pop $R0
FunctionEnd

; The installed version's own uninstaller, from a copy so that it can delete its folder.
Function RemoveOld
  StrCpy $KeepShortcuts ""
  ReadRegStr $R2 HKCU "${UNINSTALL_KEY}" "UninstallString"
  ${If} $R2 == ""
    Return
  ${EndIf}
  !insertmacro QuotedPath $R2 $OldUninstaller
  ${IfNot} ${FileExists} "$OldUninstaller"
    Return
  ${EndIf}
  ReadRegStr $OldDir HKCU "${INSTALL_KEY}" "InstallLocation"
  ${If} $OldDir == ""
    ${GetParent} $OldUninstaller $OldDir
  ${EndIf}
  StrCpy $R3 "/S /KEEP_APP_DATA /currentuser --updated"
  ReadRegStr $R4 HKCU "${INSTALL_KEY}" "KeepShortcuts"
  ${If} $R4 == "true"
  ${AndIf} ${FileExists} "$OldDir\${EXE}"
    StrCpy $KeepShortcuts "1"
    StrCpy $R3 "$R3 --keep-shortcuts"
  ${EndIf}
  CopyFiles /SILENT "$OldUninstaller" "$PLUGINSDIR\old-uninstaller.exe"
  ${For} $R5 1 5
    ClearErrors
    ExecWait '"$PLUGINSDIR\old-uninstaller.exe" $R3 _?=$OldDir' $R0
    ${IfNot} ${Errors}
    ${AndIf} $R0 == 0
      Return
    ${EndIf}
    Sleep 1000
  ${Next}
  !insertmacro Say "The installed Lucid Agent could not be removed. Close it, then run this setup again."
  Call Fail
FunctionEnd

; The new app beside the install folder, whole, before anything of the old one is touched.
Function Unpack
  ; A name that is free, or Setup's own from a run that was stopped. A folder of another's is never touched.
  ${For} $R1 1 9
    ${If} $R1 == 1
      StrCpy $NewDir "$INSTDIR.new"
    ${Else}
      StrCpy $NewDir "$INSTDIR.new$R1"
    ${EndIf}
    RMDir "$NewDir"
    ${IfNot} ${FileExists} "$NewDir\*.*"
    ${OrIf} ${FileExists} "$NewDir${MARKER}"
      ${ExitFor}
    ${EndIf}
    StrCpy $NewDir ""
  ${Next}
  ${If} $NewDir == ""
    !insertmacro Say "$INSTDIR.new is in the way. Move it elsewhere, then run this setup again."
    Call Fail
  ${EndIf}
  Call RemoveNewDir
  SetOutPath "$NewDir"
  FileOpen $R0 "$NewDir${MARKER}" w
  FileClose $R0
  SetOverwrite on
!ifndef UNINSTALLER_ONLY
  File /r "${APP_SOURCE}\*.*"
!endif
  ; It compares its files with its own list; nothing of the user's is read or written.
  ClearErrors
  ExecWait '"$NewDir\${EXE}" --check-package' $R0
  ${If} ${Errors}
  ${OrIf} $R0 != 0
    !insertmacro Say "The new Lucid Agent did not unpack completely or cannot start here. Nothing was changed."
    Call Fail
  ${EndIf}
  SetOutPath "$PLUGINSDIR"
FunctionEnd

; The new folder takes the install folder's place. When something else is left in it, the files are moved in.
Function Swap
  RMDir "$INSTDIR"
  ${IfNot} ${FileExists} "$INSTDIR\*.*"
    ; A virus scanner may still be reading a new file.
    ${For} $R1 1 20
      ClearErrors
      Rename "$NewDir" "$INSTDIR"
      ${IfNot} ${Errors}
        Delete "$NewDir${MARKER}"
        Return
      ${EndIf}
      Sleep 500
    ${Next}
  ${EndIf}
  CreateDirectory "$INSTDIR"
  ; Nothing is written through a link that lies where a folder of the app belongs.
  nsExec::ExecToLog '${RUN_SCRIPT} "$PLUGINSDIR\cleanup.ps1" -InstallDir "$INSTDIR" -From "$NewDir"'
  Pop $R0
  ; What could not be moved is copied.
  ${DirState} "$NewDir" $R0
  ${If} $R0 == 1
    ClearErrors
    CopyFiles /SILENT "$NewDir\*.*" "$INSTDIR"
    ${If} ${Errors}
      !insertmacro Say "Lucid Agent could not be put in its folder. Run this setup again."
      SetErrorLevel 2
      Quit
    ${EndIf}
  ${EndIf}
  Call RemoveNewDir
FunctionEnd

; A shortcut the user deleted stays deleted when the old ones are kept.
!macro Shortcut PATH
  ${If} $KeepShortcuts != "1"
  ${OrIf} ${FileExists} "${PATH}"
    CreateShortcut "${PATH}" "$INSTDIR\${EXE}"
  ${EndIf}
!macroend

Section "install"
  InitPluginsDir
  ; An update of this user's own install leaves an install for all users and an MSI as they are: somebody else may
  ; have put them there. A run that finishes a stopped one leaves them too.
  StrCpy $OwnUpdate $Resume
  ${If} $Updated == "1"
    ReadRegStr $R2 HKCU "${UNINSTALL_KEY}" "UninstallString"
    ${If} $R2 != ""
      !insertmacro QuotedPath $R2 $R3
      ${If} ${FileExists} "$R3"
        StrCpy $OwnUpdate "1"
      ${EndIf}
    ${EndIf}
  ${EndIf}
  ${If} $OwnUpdate != "1"
    !insertmacro FindSharedIn 64
    !insertmacro FindSharedIn 32
    ${If} $Shared == "1"
      Call AskShared
    ${EndIf}
  ${EndIf}
  Call AskRunning
  Call Unpack
  ReadRegStr $R2 HKCU "${UNINSTALL_KEY}" "UninstallString"
  ${If} $R2 != ""
  ${OrIf} $Shared == "1"
    Call ArmResume
  ${EndIf}
  ${If} $OwnUpdate != "1"
    !insertmacro RemoveForAllUsersIn 64
    !insertmacro RemoveForAllUsersIn 32
  ${EndIf}
  Call StopApp
  ${If} $OwnUpdate != "1"
    !insertmacro RemoveMsiIn 64
    !insertmacro RemoveMsiIn 32
  ${EndIf}
  Call RemoveOld
  Call Swap
  ; The shortcuts start in this folder.
  SetOutPath "$INSTDIR"
  ; Sandboxes (AppContainers) read the app's programs, as they may everything in Program Files (ADR-0458).
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" "$INSTDIR" /grant *S-1-15-2-1:(OI)(CI)(RX) /Q'
  Pop $R0
  WriteUninstaller "$INSTDIR\${UNINSTALLER}"
  !insertmacro Shortcut "$DESKTOP\${LINK}"
  !insertmacro Shortcut "$SMPROGRAMS\${LINK}"
  WriteRegStr HKCU "${INSTALL_KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${INSTALL_KEY}" "KeepShortcuts" "true"
  WriteRegStr HKCU "${INSTALL_KEY}" "ShortcutName" "Lucid Agent"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayName" "LucidAgentIDE ${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "UninstallString" '"$INSTDIR\${UNINSTALLER}" /currentuser'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "QuietUninstallString" '"$INSTDIR\${UNINSTALLER}" /currentuser /S'
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "DisplayIcon" "$INSTDIR\${EXE},0"
  WriteRegStr HKCU "${UNINSTALL_KEY}" "Publisher" "TECHLEAD 187 LLC"
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "NoRepair" 1
  WriteRegDWORD HKCU "${UNINSTALL_KEY}" "EstimatedSize" ${SIZE_KB}
  !insertmacro DisarmResume
SectionEnd

Function .onInstSuccess
  ${If} ${Silent}
  ${AndIf} $ForceRun == "1"
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
FunctionEnd

; Pushes 1 for the path on the stack when it is a folder and no link or junction.
Function un.IsFolder
  Exch $R3
  Push $R4
  System::Call 'kernel32::GetFileAttributes(t R3) i .R4'
  StrCpy $R3 0
  ${If} $R4 <> -1
    IntOp $R4 $R4 & 0x410
    ${If} $R4 = 0x10
      StrCpy $R3 1
    ${EndIf}
  ${EndIf}
  Pop $R4
  Exch $R3
FunctionEnd

; Sets $Held when the file or folder at the top of the install folder, named on the stack, cannot be renamed:
; something in it is open, and removing it would leave half an app.
Function un.Probe
  Exch $R3
  ${If} ${FileExists} "$INSTDIR\$R3"
    ClearErrors
    Rename "$INSTDIR\$R3" "$INSTDIR\$R3.lucid-probe"
    ${If} ${Errors}
      StrCpy $Held 1
    ${Else}
      ; A virus scanner may have opened it in that moment.
      ${For} $R4 1 20
        ClearErrors
        Rename "$INSTDIR\$R3.lucid-probe" "$INSTDIR\$R3"
        ${IfNot} ${Errors}
          ${ExitFor}
        ${EndIf}
        Sleep 500
      ${Next}
    ${EndIf}
  ${EndIf}
  Pop $R3
FunctionEnd

Function un.onInit
  !insertmacro HasFlag "--updated" $Updated
  !insertmacro HasFlag "--keep-shortcuts" $KeepShortcuts
  SetShellVarContext current
FunctionEnd

Section "Uninstall"
  nsExec::ExecToLog '${RUN_SCRIPT} "$INSTDIR\resources\windows\cleanup.ps1" -InstallDir "$INSTDIR"'
  Pop $R0
  StrCpy $Held ""
  !insertmacro ProbeProgramFiles
  ${If} $Held == "1"
    MessageBox MB_OK|MB_ICONSTOP "Files of Lucid Agent are in use. Close them, then try again. Nothing was removed." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  ; An update removes the program only; a real uninstall also its tasks, its `lucid` command and its links.
  ${If} $Updated != "1"
    nsExec::ExecToLog '${RUN_SCRIPT} "$INSTDIR\resources\windows\cleanup.ps1" -InstallDir "$INSTDIR" -Uninstall'
    Pop $R0
    !insertmacro DisarmResume
  ${EndIf}
  ; Only what was installed, and nothing through a link: the folder may hold other things.
  !insertmacro RemoveProgramFiles
  Delete "$INSTDIR\${UNINSTALLER}"
  RMDir "$INSTDIR"
  ${If} $KeepShortcuts != "1"
    Delete "$DESKTOP\${LINK}"
    Delete "$SMPROGRAMS\${LINK}"
  ${EndIf}
  DeleteRegKey HKCU "${UNINSTALL_KEY}"
  DeleteRegKey HKCU "${INSTALL_KEY}"
SectionEnd
