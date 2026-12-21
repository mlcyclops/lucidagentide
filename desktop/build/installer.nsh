# Copyright (c) 2026 TechLead 187 LLC
# SPDX-License-Identifier: BUSL-1.1

# desktop/build/installer.nsh - electron-builder NSIS include (package.json build.nsis.include; the
# Creator overlay inherits it through its `...cfg.nsis` spread).
#
# P-LEGIBLE.1 (ADR-0384): every launch writes `local-agent-manifest.json` into the app's userData dir,
# and endpoint collectors (Intune remediation, Defender live response) read that file to identify the
# install. userData deliberately survives an uninstall (settings, vault key, logs), so without this hook
# the manifest would keep reporting an install that is gone. On a real uninstall we delete ONLY the
# manifest (and a temp file a crashed write could have left), never the directory or anything else in it.
#
# Which directories: Electron names userData after the app name. The standard build never calls
# app.setName, so it is the package name (APP_PACKAGE_NAME = lucidagentide-desktop); the Creator flavor
# calls app.setName(productName) (PRODUCT_FILENAME = LucidCreator). A non-default LUCID_PORT suffixes the
# dir with -<port> (desktop/main.ts). Both names come from electron-builder's own defines, so this file
# holds no flavor-specific string; clearing the manifest from a dir a flavor never writes to is a no-op.

!define LUCID_AGENT_MANIFEST "local-agent-manifest.json"

# Delete the manifest from $APPDATA\<BASE> and every $APPDATA\<BASE>-<port> sibling.
!macro lucidRemoveAgentManifest BASE
  Push $R0
  Push $R1
  Delete "$APPDATA\${BASE}\${LUCID_AGENT_MANIFEST}"
  Delete "$APPDATA\${BASE}\${LUCID_AGENT_MANIFEST}.*.tmp"
  FindFirst $R0 $R1 "$APPDATA\${BASE}-*"
  ${DoWhile} $R1 != ""
    Delete "$APPDATA\$R1\${LUCID_AGENT_MANIFEST}"
    Delete "$APPDATA\$R1\${LUCID_AGENT_MANIFEST}.*.tmp"
    FindNext $R0 $R1
  ${Loop}
  FindClose $R0
  Pop $R1
  Pop $R0
!macroend

# P-TUI.2: the app writes a `lucid` forwarder into the per-user WindowsApps folder (desktop/cli_forwarder.ts).
# Delete it only when its second line carries our marker, so a lucid.cmd the user wrote themselves survives.
!define LUCID_CLI_FORWARDER "$LOCALAPPDATA\Microsoft\WindowsApps\lucid.cmd"
!define LUCID_CLI_MARKER "rem LUCID-CLI-FORWARDER"
!macro lucidRemoveCliForwarder
  Push $R0
  Push $R1
  IfFileExists "${LUCID_CLI_FORWARDER}" 0 lucid_cli_done
    FileOpen $R0 "${LUCID_CLI_FORWARDER}" r
    FileRead $R0 $R1
    FileRead $R0 $R1
    FileClose $R0
    StrCpy $R1 $R1 23
    StrCmp $R1 "${LUCID_CLI_MARKER}" 0 lucid_cli_done
    Delete "${LUCID_CLI_FORWARDER}"
  lucid_cli_done:
  Pop $R1
  Pop $R0
!macroend

# P-PORTGUARD.4 (ADR-0458): Electron refuses to start (FATAL install_dir_access: "Sandboxed processes
# cannot read <dir>") when the install dir's ACL carries an AppContainer package SID but no entry for ALL
# APPLICATION PACKAGES. Per-user installs under %LOCALAPPDATA%\Programs inherit such a SID on machines
# where anything once granted an AppContainer access there (the ADR-0246 zombie SID), and the check runs
# in C++ before any app code, so only the installer can fix it. The grant is the one Electron names and
# the read/execute access Windows already gives every AppContainer on Program Files. It runs on every
# install and update, because an NSIS update recreates the folder.

# P-CRASHDUMP.1 (ADR-0748): WER LocalDumps so fast-fail crashes (/GS, 0xc0000409) that bypass Electron 44's
# in-process crashpad handler still leave a minidump. Windows reads LocalDumps from HKLM only (Microsoft Learn,
# "Collecting User-Mode Dumps"), so only a per-machine install registers it; per-user installs rely on
# crashReporter alone. Values mirror werLocalDumps() in desktop/crash_dumps.ts: mini dump, 5 kept, under the
# folder name of the app's userData (the Creator flavor's is its product name, the standard build's its package
# name), under %LOCALAPPDATA%, never the Roaming profile: a roaming or redirected profile would copy dumps, which
# can hold secrets, off the machine. REG_EXPAND_SZ so %LOCALAPPDATA% expands for the user whose process crashed.
# The key is per executable, so it names the DEFAULT-port folder: WER dumps from an instance on another
# LUCID_PORT also land there, not in that instance's <name>-<port> folder (its crashpad dumps do go there).
# desktop/crash_dumps_installer.test.ts pins these lines to werLocalDumps().
!define LUCID_WER_KEY "SOFTWARE\Microsoft\Windows\Windows Error Reporting\LocalDumps\${APP_EXECUTABLE_FILENAME}"
!if "${PRODUCT_FILENAME}" == "LucidCreator"
  !define LUCID_DATA_DIR_NAME "${PRODUCT_FILENAME}"
!else
  !define LUCID_DATA_DIR_NAME "${APP_PACKAGE_NAME}"
!endif
# Removes %LOCALAPPDATA%\<data dir name>\crash-dumps and every -<port> sibling's (current user context).
!macro lucidRemoveCrashDumps
  Push $R0
  Push $R1
  RMDir /r "$LOCALAPPDATA\${LUCID_DATA_DIR_NAME}\crash-dumps"
  FindFirst $R0 $R1 "$LOCALAPPDATA\${LUCID_DATA_DIR_NAME}-*"
  ${DoWhile} $R1 != ""
    RMDir /r "$LOCALAPPDATA\$R1\crash-dumps"
    FindNext $R0 $R1
  ${Loop}
  FindClose $R0
  Pop $R1
  Pop $R0
!macroend
!macro customInstall
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" "$INSTDIR" /grant *S-1-15-2-1:(OI)(CI)(RX) /Q'
  Pop $0
  ${if} $installMode == "all"
    # WER reads LocalDumps from the 64-bit view; pin it here rather than trust the caller's view.
    SetRegView 64
    WriteRegExpandStr HKLM "${LUCID_WER_KEY}" "DumpFolder" "%LOCALAPPDATA%\${LUCID_DATA_DIR_NAME}\crash-dumps"
    WriteRegDWORD HKLM "${LUCID_WER_KEY}" "DumpCount" 5
    WriteRegDWORD HKLM "${LUCID_WER_KEY}" "DumpType" 1
    SetRegView lastused
  ${endif}
!macroend

!macro customUnInstall
  # An auto-update runs the old uninstaller with --updated; the app is still installed, so keep it.
  ${ifNot} ${isUpdated}
    # P-WAKE.1 (ADR-0483): every armed scheduled job owns a per-user task "LUCID Job <id>" that carries WakeToRun.
    # Left behind, it would keep waking the machine for a missing exe. schtasks has no wildcard delete, so the
    # Task Scheduler cmdlets remove them all. A per-user uninstall sees only that user's tasks; a per-machine
    # (elevated) uninstall sees every user's, so it removes every user's LUCID Job tasks. Nothing else matches the prefix.
    nsExec::ExecToLog `"$SYSDIR\WindowsPowerShell\v1.0\powershell.exe" -NoProfile -NonInteractive -WindowStyle Hidden -Command "Get-ScheduledTask -TaskName 'LUCID Job *' -ErrorAction SilentlyContinue | Unregister-ScheduledTask -Confirm:$$false"`
    Pop $0
    # Electron always uses per-user app data, even for a per-machine install (same switch as
    # electron-builder's own --delete-app-data path).
    ${if} $installMode == "all"
      SetShellVarContext current
    ${endif}
    !insertmacro lucidRemoveAgentManifest "${APP_PACKAGE_NAME}"
    !insertmacro lucidRemoveAgentManifest "${PRODUCT_FILENAME}"
    !insertmacro lucidRemoveCliForwarder
    # Crash dumps can hold secrets: a real uninstall removes them with the app (ADR-0748).
    !insertmacro lucidRemoveCrashDumps
    ${if} $installMode == "all"
      SetRegView 64
      DeleteRegKey HKLM "${LUCID_WER_KEY}"
      SetRegView lastused
      SetShellVarContext all
    ${endif}
  ${endif}
!macroend
