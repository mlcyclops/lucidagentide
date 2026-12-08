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
!macro customInstall
  nsExec::ExecToLog '"$SYSDIR\icacls.exe" "$INSTDIR" /grant *S-1-15-2-1:(OI)(CI)(RX) /Q'
  Pop $0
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
    ${if} $installMode == "all"
      SetShellVarContext all
    ${endif}
  ${endif}
!macroend
