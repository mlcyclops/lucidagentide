; Copyright (c) 2026 TechLead 187 LLC
; SPDX-License-Identifier: BUSL-1.1
;
; LucidAgent-Setup.exe: per user, no administrator. `cargo xtask package windows --release` writes defines.nsh
; (version, folders, the signing command and the list of the app's files) and compiles this.
;
; It takes the place of the released Electron app, which electron-builder installed with the same registry keys,
; program name and shortcuts, and of an older version of itself. It runs the installed version's own uninstaller
; with `--updated`, as electron-builder's installer does, so the data, the scheduled jobs' tasks and the shortcuts
; stay. electron-updater starts it with `--updated /S`, and `--force-run` to start the app afterwards; the app has
; ended by then, so with `--force-run` every failure also starts the app that is still installed. Going back, the old
; Setup runs this uninstaller the same way.

Unicode true
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"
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

Name "Lucid Agent"
OutFile "${OUTFILE}"
RequestExecutionLevel user
ManifestDPIAware true
SetCompressor /SOLID lzma
; A file that cannot be written ends the installation (.onInstFailed): a silent one would skip it.
AllowSkipFiles off
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "LucidAgentIDE"
VIAddVersionKey "CompanyName" "TECHLEAD 187 LLC"
VIAddVersionKey "FileDescription" "Lucid Agent Setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Copyright (c) 2026 TechLead 187 LLC"
!ifdef SIGN
  !uninstfinalize '${SIGN}' = 0
!endif

!define MUI_ICON "${ICON}"
!define MUI_UNICON "${ICON}"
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

Function .onInit
  !insertmacro HasFlag "--updated" $Updated
  !insertmacro HasFlag "--force-run" $ForceRun
  SetShellVarContext current
  ${If} $INSTDIR == ""
    ReadRegStr $INSTDIR HKCU "${INSTALL_KEY}" "InstallLocation"
    ${If} $INSTDIR == ""
      StrCpy $INSTDIR "$LOCALAPPDATA\Programs\LucidAgentIDE"
    ${EndIf}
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

Function Fail
  Call StartInstalled
  SetErrorLevel 2
  Quit
FunctionEnd

Function .onInstFailed
  Call StartInstalled
FunctionEnd

; A version installed for all users lies in Program Files; only its own uninstaller, elevated, removes it. Without
; that the installation stops, so that the computer never has two. SetRegView takes no variable: one copy per view.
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
      MessageBox MB_OK|MB_ICONSTOP "The version of Lucid Agent installed for all users could not be removed. Remove it in Windows Settings, then run this setup again." /SD IDOK
      Call Fail
    ${EndIf}
  ${EndIf}
  SetRegView default
!macroend

; The MSI, the Electron app's or ours, installs for the whole computer too; only Windows Installer removes it,
; elevated. Its entry is keyed by a product code, found by name.
!macro RemoveMsiIn VIEW
  SetRegView ${VIEW}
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
      StrCpy $OldDir "$PROGRAMFILES64\LucidAgentIDE"
      nsExec::ExecToLog '${RUN_SCRIPT} "$PLUGINSDIR\cleanup.ps1" -InstallDir "$OldDir"'
      Pop $R0
      ExecShellWait "runas" "$SYSDIR\msiexec.exe" "/x $R2 /qn /norestart" SW_HIDE
      ReadRegStr $R3 HKLM "${UNINSTALL_ROOT}\$R2" "DisplayName"
      ${If} $R3 != ""
        SetRegView default
        MessageBox MB_OK|MB_ICONSTOP "The Lucid Agent installed for all users could not be removed. Remove it in Windows Settings, then run this setup again." /SD IDOK
        Call Fail
      ${EndIf}
      ${ExitDo}
    ${EndIf}
    IntOp $R4 $R4 + 1
  ${Loop}
  SetRegView default
!macroend

; Ends what runs from the install folder, after asking unless the updater started this.
Function StopApp
  ${If} $Updated == "1"
    ; The app that started the update is ending by itself.
    Sleep 2000
  ${Else}
    nsExec::Exec '"$SYSDIR\cmd.exe" /c tasklist /FI "IMAGENAME eq ${EXE}" /FI "USERNAME eq %USERNAME%" /NH | "$SYSDIR\find.exe" /I "${EXE}"'
    Pop $R0
    ${If} $R0 == 0
      MessageBox MB_OKCANCEL|MB_ICONEXCLAMATION "Lucid Agent is running. It will be closed." /SD IDOK IDOK stop
      SetErrorLevel 1
      Quit
      stop:
    ${EndIf}
  ${EndIf}
  File "/oname=$PLUGINSDIR\cleanup.ps1" "${APP_SOURCE}\resources\windows\cleanup.ps1"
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
  MessageBox MB_OK|MB_ICONSTOP "The installed Lucid Agent could not be removed. Close it, then run this setup again." /SD IDOK
  Call Fail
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
  !insertmacro RemoveForAllUsersIn 64
  !insertmacro RemoveForAllUsersIn 32
  Call StopApp
  !insertmacro RemoveMsiIn 64
  !insertmacro RemoveMsiIn 32
  Call RemoveOld
  SetOutPath "$INSTDIR"
  SetOverwrite on
  File /r "${APP_SOURCE}\*.*"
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
SectionEnd

Function .onInstSuccess
  ${If} ${Silent}
  ${AndIf} $ForceRun == "1"
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
FunctionEnd

Function un.onInit
  !insertmacro HasFlag "--updated" $Updated
  !insertmacro HasFlag "--keep-shortcuts" $KeepShortcuts
  SetShellVarContext current
FunctionEnd

Section "Uninstall"
  ; An update removes the program only; a real uninstall also its tasks, its `lucid` command and its links.
  StrCpy $R1 ""
  ${If} $Updated != "1"
    StrCpy $R1 "-Uninstall"
  ${EndIf}
  nsExec::ExecToLog '${RUN_SCRIPT} "$INSTDIR\resources\windows\cleanup.ps1" -InstallDir "$INSTDIR" $R1'
  Pop $R0
  ; Only what was installed: the folder may be one the user chose.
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
