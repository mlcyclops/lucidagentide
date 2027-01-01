APPA-001: Electron updater only. initUpdateCard subscribes through window.lucid, the Electron preload bridge (update_card.ts:62-64, 214-218); in the harness's headless Chromium window.lucid is undefined, so no updater state arrives and the Updates toast never renders.
APPA-313: the reload follows a supervisor engine restart through bridge.restartEngine() (app.ts:2652-2657), which returns null without the Electron shell's restartEngine (bridge.ts:3229-3230); in headless Chromium the engine-restarted path is unreachable.
APPA-502: the skeleton paints only while state.lastOk === 0 (app.ts:4689); boot calls refresh() at once (app.ts:23253) and an entry starts only after #input plus 1.5 s and the toast sweep (electron_backend.mjs:241-262), by which time the local QA engine has answered. A navigate step cannot hold the engine's reply, so no step reliably lands before the first poll.
APPA-594: first-run email dialog shows only while state.attribution.decided is false (app.ts:5342); the harness's priming launch clicks its Skip off camera (electron_backend.mjs:244-249) and every entry restores the engine snapshot taken after that, with the decision stored. Only runOnboarding opens it (app.ts:5397, 5400).
APPA-595: needs a managed install policy (state.attribution.managed, app.ts:5348-5350), which the QA engine does not have; the email dialog is also already decided at priming (see APPA-594).
APPA-596: Save and its validation errors live inside the first-run email dialog (app.ts:5369-5376), which priming dismissed with Skip; nothing in the UI reopens it (see APPA-594).
APPA-597: Skip - use WORKSTATION is the button the harness itself clicks in priming, off camera (electron_backend.mjs:245, /^skip/); the Using workstation name toast it raises is cleared by the priming toast sweep, and the stored decision keeps the dialog away from every entry.
APPA-598: needs a managed policy with allowSkip false (app.ts:5345, 5384); the QA engine has no managed policy, and the email step is decided at priming.
APPA-599: needs the boot cinematic (LUCID Agent role) over an undecided first-run modal on the same launch (app.ts:5340, 5384); entries set the role only after priming has decided every first-run step, so no modal sits under the cinematic. The plain Esc skip is SHELL-BOOT-SKIP.
APPA-600: the onboarding chain runs on a fresh install only (app.ts:5393-5401); the harness walks it off camera in its priming launch, clicking Skip, No - standard use and I'll do it later on each gate (electron_backend.mjs:244-249), and every entry starts from the snapshot taken after it. The tour at its end is captured from About by SHELL-TOUR-STEPS.
APPA-602: Connect an AI provider shows only with no provider and no stored later choice (app.ts:5413); priming clicks I'll do it later, stored engine-side (app.ts:5437) and kept in the snapshot. The only other opener is window.__lucidShowProviderPrompt (app.ts:157), a script hook no manifest step can call.
APPA-603: Connect a provider is a choice inside the first-run provider dialog (app.ts:5427, 5436), which never shows in an entry (see APPA-602).
APPA-604: I'll do it later is the button the harness clicks in priming, off camera (electron_backend.mjs:245); the stored choice is what keeps the dialog from returning (app.ts:5437), so neither the click nor the reload after it can be shown.
APPA-605: the docs link lives in the first-run provider dialog (app.ts:5430), which never shows in an entry (see APPA-602), and it opens in the system browser through the Electron navigation policy, which headless Chromium lacks.
APPA-613: the role picker shows only when no role is saved (app.ts:5397, 5549); priming clicks Skip - use Developer and the role is saved engine-side for every entry. The Settings > Profile role chips are a different control (SHELL-PROFILE-ROLE).
APPA-614: Skip - use Developer is clicked by the harness in priming, off camera (electron_backend.mjs:245); no entry sees the role picker (see APPA-613).
APPA-615: role cards exist only in the first-run picker (app.ts:5569-5578), cleared at priming. The same landing on the role's default tab, from Settings > Profile, is captured by SHELL-APP-ROLE-INSPECTOR (APPB-036).
APPB-017: the holiday offer is one per occasion and is marked asked the moment it shows (app.ts:6071, noteHolidayAnswer "later"); the harness's priming launches show and dismiss one-time suggestions until a launch shows none (electron_backend.mjs:296-299; the SHELL run log has 4 such launches), so any offer live at the pinned clock (2026-01-15) is used up before the first entry.
APPB-018: needs a theme Lucid pinned through Wear it and a clock past its occasion (expireSuggestedTheme, app.ts:6041-6048); the offer is used up at priming without Wear it (see APPB-017), and the page clock is pinned to the manifest's fixed_time, so no launch sees an occasion end.
APPB-019: the What's new note toast is marked seen the moment it shows (app.ts:6086, noteNewsSeen); priming shows and dismisses every one-time suggestion before the first entry (see APPB-017).
APPB-411: one-time toast gated by uiPrefs lucid.personalNudged (app.ts:10180-10181), set engine-side on the first launch; the priming launch's toast sweep dismisses it and the snapshot keeps the flag, so no entry shows it.
APPC-290: background refresh() (app.ts:15193-15224) has no screen of its own; the values it loads show in the inspector and rail stills (SHELL-APP-INSPECTOR-SECURITY, SHELL-APP-RAIL-PULSE).
APPD-044: the Check for updates button renders only when updatesPossible() is true (app.ts:17903), which needs the Electron preload's canCheckForUpdates (update_card.ts:218); in headless Chromium window.lucid is absent. SHELL-ABOUT-NO-UPDATE records the About modal without it.
APPD-047: the Open About / Got it toast is raised only when the upgrade What's new closes with hint=true (app.ts:17931-17933), opened only by maybeWhatsNew after a version change; the About replay passes hint=false (app.ts:17910, openWhatsNew(..., false)) and the QA engine runs one version.
APPD-142: same as SHELL-164: the toast needs /api/release-cleanup to report a dev-to-release move (app.ts:19034-19048); the QA engine boots this dev worktree from a fresh data root, so the bridge returns nothing.
APPD-150: the palette fallback (app.ts:19199) is unreachable in this build: every .rail-btn[data-rail] in the markup (app.ts:540-560: chat, security, memory, knowledge, meetings, remote, preview, trainer, agentBuilder, skills, dev, settings) has its own branch above it.
APPD-220: the notice lists providers whose sign-in omp disabled (relogin.ts:31-33, p.relogin); the QA engine's fake omp has no OAuth sign-in to lose, so reloginTargets is empty and no notice renders.
APPD-221: boot call of the release cleanup notice (app.ts:19507); nothing to show for the reason given for APPD-142.
APPD-522: the QA engine's fake ACP agent never sends available_commands_update, so acp_backend.ts:1486 keeps the command list empty and the palette has no /name rows to run (app.ts:21501); /task is a proforma with its own action.
APPD-546: needs a running web or server plugin (app.ts:21519-21526); the QA home has none, and installing one from a file needs the desktop app (PLUGINS.uncaptured.md, Electron shell group).
APPD-549: during an entry the status bar reads Waiting for a stable network (SHELL-ZOOM still of the SHELL run), and readinessPending reports the network before the models (net_status.ts:160-166); the Loading models line would need the network ready and the fake omp's model list still pending, and no step can hold that reply.
APPD-551: needs an install whose only provider is a local one, with omp sitting on an unchosen local model (app.ts:21628-21635); the QA engine's fake omp reports its own scripted model (claude-opus-5-5 in the titlebar), and a local provider needs a reachable local model server.
APPD-654: same as SHELL-180: buildInfo.portRolledFrom is set only when the default port was busy at launch and the engine rolled off it; the harness pins the engine port with --port, so the toast (app.ts:23186-23194) never shows.
APPD-660: same as SHELL-167: What's new shows once for a version newer than the engine's seen version (app.ts:23230-23232, 17946); a fresh install records it silently, priming dismisses anything shown, and the QA engine runs one version. The modal itself is SHELL-WHATS-NEW.
APPD-664: boot call of the first-run onboarding chain (app.ts:23251); walked off camera by the harness at priming (see APPA-600).
APPD-668: the adaptive poll cadence (app.ts:23264-23284) is timing with no screen of its own; its skip-when-hidden and battery stretch need a hidden page and a battery tier the headless harness never has.
APPD-669: the visibilitychange refresh (app.ts:23285) needs the window to go hidden and come back; the harness's headless page stays visible and no step kind can hide it.
SHELL-001: needs the Electron shell: BrowserWindow size, frame and ready-to-show are main-process; the harness renders the renderer in a plain Chromium tab, no native window to film.
SHELL-002: needs the Electron shell and build flavor: window/taskbar icon is set by main and shown by the OS, not in the page.
SHELL-009: needs the Electron shell: window close quits the app (main-process lifecycle), nothing on screen.
SHELL-010: another platform (macOS Dock) plus Electron main-process lifecycle.
SHELL-012: needs the Electron shell: the spell-check menu is a native Menu built by main on webContents context-menu; harness Chromium has no such menu and right-click steps are not supported.
SHELL-013: needs the Electron shell: native spell-check menu suggestion (same as SHELL-012).
SHELL-014: needs the Electron shell: native spell-check menu item (same as SHELL-012).
SHELL-015: needs the Electron shell: native spell-check menu item plus session dictionary API (main-process).
SHELL-016: needs the Electron shell: the row is the BrowserWindow webPreferences plugins:true flag; the QA workspace holds no PDF and the harness has no file-write step, and a plain Chromium PDF render would not prove the Electron setting.
SHELL-017: nothing visible on screen: setWindowOpenHandler routes to the OS browser from main; result happens outside the app.
SHELL-018: nothing visible on screen: will-navigate cancel is main-process; the window simply stays.
SHELL-019: nothing visible on screen: will-frame-navigate block in main; the frame simply does not move.
SHELL-020: nothing visible on screen: will-redirect block in main.
SHELL-021: nothing visible on screen: URL filter before shell.openExternal in main.
SHELL-022: needs the Electron shell: did-fail-load retry loop during launch, main-process, no UI.
SHELL-024: needs the Electron shell: render-process-gone watchdog reload in main; nothing to still beyond a normal reloaded app.
SHELL-025: needs the Electron shell: crash-loop cap writes an engine.log line, no UI.
SHELL-026: needs the Electron shell: watchdog reload retry, engine.log only.
SHELL-027: needs the Electron shell: unresponsive/responsive log lines in engine.log, no UI.
SHELL-028: another platform (Windows GPU sandbox crash) and main-process relaunch, no UI.
SHELL-029: nothing visible on screen: flag file in userData written by main.
SHELL-030: needs the Electron shell: Electron launch argument, no UI.
SHELL-031: needs the Electron shell: crashReporter dumps on disk, no UI.
SHELL-032: nothing visible on screen: startup prune of dump files by main.
SHELL-033: needs the Electron shell: the Developer card note renders only when main sets LUCID_CRASH_DUMP_DIR after crashReporter.start(); start_qa_fleet.mjs strips every LUCID_* var from the engine env (start_qa_fleet.mjs:106), so /api/build-info returns crashDumpDir "" and crashDumpNote() (app.ts:6497) renders nothing on the QA engine.
SHELL-034: needs the Electron shell: dev env forced main-process crash, no UI.
SHELL-035: installer (Windows NSIS registry), another platform.
SHELL-036: needs the Electron shell: first-run splash is a separate main-process BrowserWindow (splash.ts) shown only on an unprovisioned machine; the harness boots an already-provisioned QA engine.
SHELL-037: needs the Electron shell: splash status line, same window as SHELL-036.
SHELL-038: needs the Electron shell: native dialog.showErrorBox from main.
SHELL-039: another platform (Windows console hiding) and main-process spawn, nothing visible.
SHELL-040: nothing visible on screen: engine.log file written by main.
SHELL-041: nothing visible on screen: main waits for the health nonce before loading.
SHELL-042: needs the Electron shell: native engine-failed dialog from main.
SHELL-043: needs the Electron shell: native engine-failed dialog from main.
SHELL-044: needs the Electron shell: native engine-failed dialog from main.
SHELL-045: needs the Electron shell: native port-busy dialog from main.
SHELL-046: needs the Electron shell: native foreign-port dialog from main.
SHELL-047: needs the Electron shell: native dialog button plus clipboard from main.
SHELL-048: needs the Electron shell: native dialog button, quits the app.
SHELL-049: needs the Electron shell: native orphaned-engine dialog from main.
SHELL-050: needs the Electron shell: native dialog button, kills old engine.
SHELL-051: needs the Electron shell: native dialog button, quits.
SHELL-052: nothing visible on screen: port roll by main, engine.log only.
SHELL-053: needs the Electron shell: LUCID_PORT launch identity handled by main, no UI.
SHELL-054: another platform (Windows Local State key sharing), main-process.
SHELL-055: needs the Electron shell: env scrubbing at main start, no UI.
SHELL-056: main-process env handling at launch (desktop/main.ts:520-537); nothing visible on screen, the QA engine is started by the harness, not by the Electron main.
SHELL-057: Creator build flavor; the QA engine and renderer run the default flavor, app name/AppUserModelId/scheme are Electron shell identity, nothing in the renderer to show.
SHELL-058: build capabilities resolved in main.ts:94-98 and passed to the engine; nothing visible on screen.
SHELL-059: Electron session connection-limit switch (main.ts:116-121); main-process only, no visible state of its own.
SHELL-060: OS protocol handler registration (setAsDefaultProtocolClient); needs the installed Electron shell.
SHELL-061: cold-launch lucid:// deep link held in main.ts; needs the Electron shell and a real hosted marketplace sign-in.
SHELL-062: second-instance/open-url deep link; needs the Electron shell and real hosted sign-in credentials.
SHELL-063: single-instance lock; Electron main-process only, the harness runs one headless Chromium.
SHELL-064: reopen window on relaunch; Electron main-process only (no window lifecycle in the harness).
SHELL-065: unclean-exit recovery runs in main.ts before the engine starts; main-process only, the harness starts its own engine.
SHELL-066: incident file is written by main.ts recordIncident into Electron userData; the window reads it via GET /api/recovery/state (bridge.ts:3189, startupRecovery app.ts:14019). The harness restores a clean engine copy per entry and has no step that plants a file, and the QA engine has no unclean Electron run, so no unseen incident exists to offer. Renderer offer is reachable only with a planted incident (harness gap).
SHELL-067: quit sequence (endRun, will-quit); main-process only, nothing on screen.
SHELL-068: OS shutdown/log off marked clean; needs the Electron shell and an OS session event.
SHELL-069: restart path is the lucid:engineRestart IPC (main.ts:348-452); the reconnect banner needs the engine to stop answering, and the harness owns and must keep its engine alive for the entry (killing it ends the run). Restart itself is main-process only.
SHELL-070: lucid:relaunch IPC relaunches the Electron app; the Relaunch toast only appears after vaulting a cloud embeddings key (app.ts:7405), which needs a real provider key; the relaunch itself is main-process.
SHELL-071: Windows packaged CLI forwarder; another platform and packaged build only.
SHELL-073: native OS file picker; Electron native dialog, the renderer only calls bridge.pickFile.
SHELL-074: native save dialog for the vault backup; Electron native dialog (vault card itself is SETTINGS-VAULT).
SHELL-075: native save dialog for session history; Electron native dialog.
SHELL-076: native "Save image as" dialog; Electron native dialog, also needs a real Ask Lucid image edit (provider).
SHELL-080: legacy safeStorage credential migration logged by main.ts; nothing visible on screen.
SHELL-081: credential env prepared in main.ts at engine start; nothing visible on screen.
SHELL-082: Local Providers written to models.yml at engine start by main.ts; nothing visible on screen (card is SETTINGS-LOCALPROV).
SHELL-083: Windows Hello / Touch ID prompt at launch; hardware and another platform (Linux QA engine reports no device provider).
SHELL-084: launch unlock toast fires from lucid:kgDeviceUnlocked IPC after the device prompt; needs Windows Hello / Touch ID hardware.
SHELL-085: device unlock enrol row; personalDeviceHtml (app.ts:8028) renders nothing when the device status has no provider, which is the case on Linux in the QA engine (checked the Personalization card, SETTINGS-PERSONAL).
SHELL-086: Unlock with <label> button; same as SHELL-085, only rendered when a Windows Hello / Touch ID provider is enrolled.
SHELL-087: auto-unlock checkbox; same as SHELL-085, hardware provider required.
SHELL-088: Turn off <label> unlock; same as SHELL-085, hardware provider required.
SHELL-090: GPU info read via the Electron gpuInfo IPC; nothing visible on screen of its own.
SHELL-091: shell.openPath of a folder/file; the OS opens it outside the window, main-process only (browser bridge has no revealPath).
SHELL-092: Show in folder opens the OS file manager; main-process only, nothing in the window changes.
SHELL-093: real on-disk path comes from Electron webUtils.getPathForFile in preload; the harness has no preload and drag steps are not allowed, so the chip would show no path.
SHELL-094: real purchase config is injected by the Electron preload (__LUCID_MARKET__, read in market_boot.ts:158) and needs real Stripe/Firebase credentials; without it the browser storefront shows only the hint, which is a KNOWLEDGE/PLUGINS storefront still, not this row.
SHELL-095: OS notification from the main-process attention loop; native notification, Electron shell only.
SHELL-096: auto-update prompt; packaged Electron build only, needs a real release feed.
SHELL-097: separate BrowserWindow "Remote Agents admin"; Electron shell window, and needs the Remote Spokes plugin installed.
SHELL-098: admin window bounds persistence; Electron shell window only.
SHELL-099: admin window navigation guard; Electron shell window only.
SHELL-100: agent browser is a separate Electron BrowserWindow opened by main.ts; not a renderer screen.
SHELL-101: glow border CSS injected into that Electron BrowserWindow; not a renderer screen.
SHELL-102: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-103: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-104: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-105: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-106: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-107: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-108: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-109: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-110: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-111: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-112: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-113: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-114: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-115: needs the Electron shell. Only renderer surface is #browserPill (app.ts:13156), shown when /api/browser/status is active; that is set only after Electron main's agent window answers /api/browser/open (dev.ts:4635). The scripted fake agent has no browser tool step (fleet_demo README step kinds). Probe SHELL-BROWSER-PILL-HIDDEN asks the agent to open a page and waits for the pill.
SHELL-116: another platform (Windows console host).
SHELL-117: another platform (Windows headed-browser revealer).
SHELL-118: native dialog (OS picker from the engine). Without it the renderer falls back to the in-app folder browser (app.ts:17853-17855), already captured by SHELL-FOLDER-BROWSE.
SHELL-119: native dialog cancel; renderer fallback is the same in-app browser (SHELL-FOLDER-BROWSE).
SHELL-121: another platform (Windows Constrained Language Mode).
SHELL-122: native dialog. Add folder buttons render only with Windows sandbox control (sandbox_panel.ts:121-128); probe SHELL-SANDBOX-SECTION searches for it.
SHELL-123: native dialog timeout, nothing on screen.
SHELL-124: resolved in the engine; probe SHELL-STARTUP-MODEL shows the resulting model badge on a new session. 126/127 need a fresh install without the QA provider (QA engine always has one).
SHELL-125: resolved in the engine; probe SHELL-STARTUP-MODEL shows the resulting model badge on a new session. 126/127 need a fresh install without the QA provider (QA engine always has one).
SHELL-126: resolved in the engine; probe SHELL-STARTUP-MODEL shows the resulting model badge on a new session. 126/127 need a fresh install without the QA provider (QA engine always has one).
SHELL-127: resolved in the engine; probe SHELL-STARTUP-MODEL shows the resulting model badge on a new session. 126/127 need a fresh install without the QA provider (QA engine always has one).
SHELL-128: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-129: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-130: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-131: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-132: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-133: harness gap / bridge: About renders the button only when bridge canCheckForUpdates() is true (update_card.ts:209-218); probe SHELL-ABOUT-NO-UPDATE shows About without it.
SHELL-134: needs the Electron shell (macOS native menu), another platform.
SHELL-135: needs the Electron shell: notice sent by main via onUpdateNotice after the About button that is not rendered here (see SHELL-133).
SHELL-136: needs the Electron shell: notice sent by main via onUpdateNotice after the About button that is not rendered here (see SHELL-133).
SHELL-137: needs the Electron shell: notice sent by main via onUpdateNotice after the About button that is not rendered here (see SHELL-133).
SHELL-138: needs the Electron shell: notice sent by main via onUpdateNotice after the About button that is not rendered here (see SHELL-133).
SHELL-139: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-140: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-141: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-142: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-143: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-144: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-145: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-146: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-147: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-148: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-149: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-150: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-151: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-152: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-153: harness gap: update card is renderer UI (update_card.ts) driven only by main's onUpdateCard; window.__lucidUpdateCard exists but the harness has no eval step and navigate refuses javascript: URLs. Hidden state: no card anywhere in any still.
SHELL-154: needs the Electron shell: notice sent by main via onUpdateNotice after the About button that is not rendered here (see SHELL-133).
SHELL-155: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-156: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-157: needs the Electron shell: electron-updater in main, packaged only, no renderer state.
SHELL-158: native dialog (dialog.showMessageBox in main, updater.ts:87).
SHELL-159: Electron main-process updater (desktop/update_loop.ts); the QA engine in the harness has no updater and no release feed, so no manual download can fail on screen.
SHELL-160: needs a fleet lane with heldRuntime "previous", which only exists after an in-place app update kept a lane running; the QA engine starts fresh with no update, so showPreviousVersionLanes finds no lane and shows nothing (checked app.ts:19050).
SHELL-161: background release cleanup at engine start; nothing visible on screen (its notice is SHELL-164).
SHELL-162: background retry marker; nothing visible on screen.
SHELL-163: files on disk only; nothing visible on screen.
SHELL-164: toast appears only when /api/release-cleanup reports a dev-to-release move (last-run version x.y.z-dev.N, now a release); the QA engine boots this dev worktree from a fresh data root, so the bridge returns nothing and no toast shows (app.ts:19034).
SHELL-167: automatic What's new fires only on the first start of a newer version than last seen; the capture boot primes and dismisses it once (harness launch loop), and a version change needs a different build. The modal itself is captured by SHELL-WHATS-NEW (About > What's new).
SHELL-168: source-only change log in desktop/version.ts; nothing visible on screen.
SHELL-169: build flavor is fixed at packaging (Agent vs Creator); the QA engine runs one dev flavor, ports and deep-link scheme are not on screen.
SHELL-170: Creator flavor surfaces need the Creator build flavor; the QA engine runs the standard build, where they are simply absent (nothing to box).
SHELL-172: token-gated JSON API; nothing visible on screen.
SHELL-173: build capability stamp; the engine hides absent capabilities, so there is nothing visible for the missing ones; QA engine build flavor fixed.
SHELL-174: log line in engine.log / console only; nothing visible on screen.
SHELL-175: Electron main-process port handshake; nothing visible on screen.
SHELL-176: native Electron error dialog (main.ts) on a foreign port holder; needs the Electron shell.
SHELL-177: background owner probe (lsof/ps, Get-NetTCPConnection); nothing visible on screen.
SHELL-178: native Electron error dialog on engine bind failure; needs the Electron shell.
SHELL-179: native Electron dialog about an orphaned engine; needs the Electron shell.
SHELL-180: Electron main-process port roll at launch; the harness pins the engine port (--port), so main.ts never runs and no roll toast shows.
SHELL-181: Electron main-process startup recovery after an unclean exit; nothing visible on screen.
SHELL-182: engine parent watchdog (LUCID_MAIN_PID); nothing visible on screen.
SHELL-183: Windows-only safeStorage key convergence; another platform, nothing visible.
SHELL-184: Windows-only lucid.cmd PATH forwarder; another platform, nothing visible.
SHELL-190: environment scrubbing for host git; nothing visible on screen.
SHELL-191: spawn path lookup; its error text only surfaces through callers when a tool is missing, and every tool the QA engine uses is installed; no screen of its own.
SHELL-193: JSON API behind the Processes view; nothing visible on screen by itself.
SHELL-194: background connection routing for utility completions; nothing visible on screen.
SHELL-195: atomic file writes; nothing visible on screen.
SHELL-196: macOS installer packages; installer, another platform.
SHELL-197: Windows NSIS installer; installer, another platform.
SHELL-198: Windows portable exe; installer, another platform.
SHELL-199: Windows MSI; installer, another platform.
SHELL-200: Windows MSIX/AppX; installer, another platform.
SHELL-201: Linux AppImage/deb/rpm packaging; installer, not part of the renderer.
SHELL-202: bundled extra resources in the packaged app; installer, nothing visible on screen.
SHELL-203: Authenticode signing and publisher check; installer/updater, Windows.
SHELL-204: app icon on exe, installer, taskbar and bundle; needs the Electron shell and OS chrome.
SHELL-205: OS deep-link scheme registration; Electron main process, nothing visible.
SHELL-206: lucid:// link hand-off (second-instance / open-url); Electron main process, needs the OS browser.
SHELL-207: single-instance lock on a second launch; Electron main process.
SHELL-217: double-click on the dock header; the capture harness has no double-click step (click sends clickCount 1, no dblclick event) (electron_backend.mjs page.mouse.click), so the dblclick handler cannot fire. Harness gap.
SHELL-243: touch or pen long-press only (bindItemMenu ignores mouse); the harness has no touch or pen step, and the right-click equivalent is also outside its step kinds.
SHELL-287: role picker modal appears only on first run; the harness clears the first-run dialogs before every entry and no step can clear the engine-kept role (Settings > Profile shows the role cards without the Skip button, see SHELL-PROFILE-ROLE).
SHELL-289: first-run provider prompt; the harness answers it before entries and "later" is stored in engine-kept UI prefs (PROV_LATER_KEY), so it never shows again in a capture run.
SHELL-290: nothing visible: a stored preference that suppresses SHELL-289 on later launches.
SHELL-291: first-run email prompt; consumed by the harness's first-run pass before every entry, and attribution stays set afterwards.
SHELL-303: About shows Check for updates only in packaged builds (updatesPossible); the QA engine is a dev build, About in SHELL-ABOUT-MODAL has no such button.
SHELL-308: needs a version upgrade between two launches of the packaged app; the QA engine always runs one dev version, so What's new never auto-opens (manual open is SHELL-WHATS-NEW).
SHELL-310: update progress card is driven by the Electron auto-updater (main process); no updater exists against the QA engine.
SHELL-311: choice buttons come from the Electron updater; same as SHELL-310.
SHELL-312: placement of the updater card; needs the Electron updater, same as SHELL-310.
SHELL-313: screen-reader live-region announcement, nothing visible; also needs the updater.
SHELL-314: Updates toast comes from Check for updates, packaged build only (see SHELL-303).
SHELL-318: needs OS prefers-reduced-motion; the harness has no media emulation step and its Chromium runs without reduce motion, so the boot cinematic always plays the full variant (SHELL-BOOT-CINEMATIC).
SHELL-319: window title and CSP are document metadata, nothing visible in the page; the title shows only in the Electron native title bar.
SHELL-320: first-paint color-scheme before the theme loads lasts one frame on a light OS theme; the harness Chromium is fixed to dark and stills are taken after load.
SHELL-333: applied from an Ask Lucid settings card that a real model proposes; the QA fake agent does not emit settings actions, so no card to confirm (Settings > Appearance theme is SHELL-THEME-SWITCH).
SHELL-334: same path as SHELL-333 (Ask Lucid settings card from a real model); the dropdown equivalent is SHELL-SPECIAL-DROPDOWN.
SHELL-367: backdrop frame-rate and pause on hidden window, nothing visible in a still (backdrop itself is SHELL-SPECIAL-BACKDROP).
SHELL-371: automatic tier choice from battery and GPU, nothing visible beyond the perf chip already in SHELL-PERF-CHIP.
SHELL-372: frame-time governor needs sustained slow real frames in Visualize; the harness virtual clock steps frames, so the governor never sees slow frames; nothing visible but the chip.
SHELL-373: polling interval change, nothing visible.
SHELL-374: graph node cap on reduced tiers; tier is chosen from host hardware the harness cannot set, and the cap is not visibly marked.
SHELL-380: needs 2 min of engine wall-clock provider silence; the scripted agent streams steadily except during its approval wait, and desktop/acp_backend.ts:2187 pauses the slow-notice clock while an approval is pending, so the QA engine never emits the slow event.
SHELL-381: same cause as SHELL-380 (no slow event from the QA engine); the toast also times out after 9 s.
SHELL-387: restore of reading position on session switch, nothing visibly distinct in a still from a normal scroll position.
SHELL-390: cache-first paint then revalidate, nothing visible (sub-second difference).
SHELL-391: UI prefs kept by the engine across ports, nothing visible.
SHELL-397: SVG import in the Design editor goes through a native file picker; the harness has no file upload step.
SHELL-398: SVG preview needs an attached SVG file, which needs a file picker or drag and drop; no step kind for either.
SHELL-399: engine.log written by the Electron main process, file only, nothing on screen.
SHELL-400: engine spawn failure handled in desktop/main.ts (Electron main process); the QA engine always starts.
SHELL-401: Windows NSIS installer, another platform and outside the renderer.
SHELL-402: Windows installer icacls step, no UI.
SHELL-403: Windows uninstaller file cleanup, no UI.
SHELL-404: Windows uninstaller forwarder cleanup, no UI.
SHELL-405: Windows uninstaller crash dump cleanup, no UI.
SHELL-406: Windows uninstaller scheduled task cleanup, no UI.
SHELL-407: Windows auto-update uninstaller behavior, no UI.
