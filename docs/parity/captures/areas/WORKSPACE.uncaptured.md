# WORKSPACE rows not captured

WORKSPACE-001: needs the Electron shell: the "LUCID agent browser" BrowserWindow is created by main.ts agentBrowserOpen; no main process in the capture.
WORKSPACE-002: needs the Electron shell plus an agent browser_open call; the error is a tool result, not on screen, and no fake script calls browser_open.
WORKSPACE-003: needs the Electron shell: setWindowOpenHandler of the agent BrowserWindow.
WORKSPACE-004: needs the Electron shell: the glow CSS is inserted into pages of the agent BrowserWindow.
WORKSPACE-005: needs the Electron shell: the flash runs in the agent BrowserWindow on browser_screenshot.
WORKSPACE-006: needs the Electron shell: compositor capture of the agent BrowserWindow (capturePage).
WORKSPACE-007: needs the Electron shell: scroll executed by main.ts in the agent BrowserWindow.
WORKSPACE-008: needs the Electron shell: click executed by main.ts in the agent BrowserWindow.
WORKSPACE-009: needs the Electron shell: typing executed by main.ts in the agent BrowserWindow.
WORKSPACE-010: needs the Electron shell: drag executed by main.ts in the agent BrowserWindow.
WORKSPACE-011: needs the Electron shell: key combos sent by main.ts to the agent BrowserWindow.
WORKSPACE-012: needs the Electron shell and an agent tool call; the error is a tool result with nothing on screen.
WORKSPACE-013: needs the Electron shell: snapshot JS runs in the agent BrowserWindow's isolated world; tool result only.
WORKSPACE-014: needs the Electron shell: browser_run act runs in the agent BrowserWindow; tool result only.
WORKSPACE-015: needs the Electron shell: the refusal is a tool result from the agent BrowserWindow.
WORKSPACE-016: needs the Electron shell: browser_close closes the agent BrowserWindow.
WORKSPACE-017: needs the Electron shell: the kill switch is the user closing the agent BrowserWindow with its X.
WORKSPACE-019: needs the Electron shell and an agent browser call; the timeout is a tool result, nothing on screen.
WORKSPACE-020: needs the Electron shell: title and URL are pushed by main.ts page-title-updated / did-navigate.
WORKSPACE-021: needs the Electron shell: the 500 ms queue poll runs in main.ts; nothing on screen.
WORKSPACE-022: needs the Electron shell: the "Agent browser - <title>" pill shows only while /api/browser/status says active, which only main.ts sets; checked app.ts browserPillTick and dev.ts /api/browser/status.
WORKSPACE-023: needs the Electron shell: the pill pulse needs the pill (022) and shots counted by main.ts.
WORKSPACE-024: needs the Electron shell: "Close tab" lives on the pill, which never shows without main.ts.
WORKSPACE-025: needs the Electron shell: "Stop agent" lives on the pill, which never shows without main.ts.
WORKSPACE-026: needs the Electron shell (agent browser shots) and a live phone share; neither exists in the capture.
WORKSPACE-030: needs a live relay endpoint file under ~/.omp/browser-relay/endpoints in the QA engine's temp HOME, which the harness recreates per entry and no UI step can write; nothing visible otherwise.
WORKSPACE-031: another platform: the "not available on <platform>" state needs a platform other than win32/darwin/linux.
WORKSPACE-032: needs the engine's /api/browser-relay/status call to fail; the QA engine answers it, and no UI step can break it.
WORKSPACE-037: needs a managed config with browserRelay "off": the QA starter drops every LUCID_* variable (LUCID_MANAGED_CONFIG) and the system policy path needs root.
WORKSPACE-038: needs a managed config with browserRelayExtensionDir, same reason as 037.
WORKSPACE-039: Background: needs a read-only admin extension folder from managed config (037); the host-only install path writes manifests, nothing on screen.
WORKSPACE-040: Background: launcher repointing happens only after a real omp registers a host; the fake omp registers none, so the "host launcher runs ..." status line never renders.
WORKSPACE-041: Background: native host manifest files written during a real install; the fake omp writes none and nothing shows them on screen.
WORKSPACE-043: Background: engine-start auto registration under policy "auto" needs a managed config (037); nothing on screen.
WORKSPACE-044: Background: the re-hydrate refresh repaints the card in place with the same content; no visible difference to capture.
WORKSPACE-051: needs an agent preview_open call on a non-previewable path; the refusal is a tool result, no script makes the call.
WORKSPACE-052: needs an agent preview_open call; the blocked-assets sentence is a tool result (the same text on screen is the banner captured for 106).
WORKSPACE-053: needs a tool call titled "preview_open: <path>"; no shipped script emits one.
WORKSPACE-054: needs the agent to call a preview tool while the panel is open; no script does, so the "Reviewing / testing" pill and glow never fire.
WORKSPACE-055: needs an agent preview_open call (pill label "Opening the preview"); no script makes it.
WORKSPACE-056: needs an agent preview_screenshot call (GET /api/preview/shot with the agent token); no script makes it.
WORKSPACE-057: needs an agent preview_inspect call; no script makes it.
WORKSPACE-058: needs an agent preview_click or preview_type call; no script makes it.
WORKSPACE-059: needs the pill (054) to appear first; it never does in the capture.
WORKSPACE-060: needs tool titles such as "preview_screenshot" or "testing the UI"; no shipped script emits one.
WORKSPACE-062: needs an agent preview_screenshot call; the reply is a tool result, nothing on screen.
WORKSPACE-063: needs the Electron shell: the shot cache uses window.lucid capturePreview (Electron only); Background, nothing on screen.
WORKSPACE-064: needs the Electron shell: the 1.5 s refresh captures through Electron; Background, nothing on screen.
WORKSPACE-065: needs the Electron shell: lucid:capturePreview crop in main.ts; Background.
WORKSPACE-066: needs the Electron shell: "Screenshot → chat" is disabled in the browser build the capture runs (see 071, captured).
WORKSPACE-067: needs the Electron shell: the "Preview screenshot" chat card follows a capture the browser build cannot make.
WORKSPACE-068: needs the Electron shell: the "Screenshot added to chat" toast follows a desktop capture.
WORKSPACE-069: needs the Electron shell: the button that would raise "Nothing to capture" is disabled in the browser build.
WORKSPACE-070: needs the Electron shell: "Capture failed" follows a failed capturePage.
WORKSPACE-072: needs an agent preview_inspect call; the summary is a tool result, nothing on screen.
WORKSPACE-073: needs an agent preview_inspect call with a selector; tool result only.
WORKSPACE-074: needs an agent preview_inspect what=errors call; tool result only.
WORKSPACE-075: needs an agent preview_inspect what=title call; tool result only.
WORKSPACE-076: needs an agent preview_inspect call with a bad selector; tool result only.
WORKSPACE-077: needs agent inspect/act calls; the viewport rides in tool results only.
WORKSPACE-078: needs an agent preview_inspect call with no page; tool result only.
WORKSPACE-079: Background: the 450 ms relay poll only has work when the agent queues a command; nothing on screen.
WORKSPACE-080: Background: FIFO and caps of the engine's inspect queue; nothing on screen.
WORKSPACE-081: needs an agent preview_click call; no script makes it.
WORKSPACE-082: needs an agent preview_type call; no script makes it.
WORKSPACE-083: Background: no agent tool exposes focus/scroll actions and the route needs the agent token; nothing on screen.
WORKSPACE-084: needs agent preview_click/preview_type calls; the errors are tool results.
WORKSPACE-110: the in-memory storage note is pushed into the page's error buffer, readable only through an agent preview_inspect what=errors call; on screen the storage shim itself is captured (109).
WORKSPACE-122: the "Couldn't launch" toast is unreachable from the UI: Run with Electron only shows when a runtime is found, the launch route re-detects identically, and a non-executable runtime makes spawn emit EACCES asynchronously (it does not throw), so the route still answers launched. Checked dev.ts /api/preview/electron-launch and a bun spawn test.
WORKSPACE-132: needs /api/preview/egress-check to fail; the QA engine answers it for any URL, and no UI step can break it.
WORKSPACE-136: Background: the stat-only probe feeds the curtain gate and phone sends; it draws nothing of its own (the curtain it gates is the subject of entry WORKSPACE-A-AGENT-HTML-WRITE).
WORKSPACE-137: no such row in docs/parity/inventory.md (the WORKSPACE numbering skips from 136 to 138).
WORKSPACE-138: needs the Electron shell: sendPreviewToPhone stops at the "Desktop app only" toast (bridge.isElectron is false in the browser renderer, desktop/renderer/app.ts:13121) before the probe that shows "Nothing to send yet"; it also needs a live Session Share.
WORKSPACE-139: needs the Electron shell and a live share: phoneAutoSend returns at once without bridge.capturePreview (desktop/renderer/app.ts:13094); the skip itself shows nothing on screen.
WORKSPACE-147: Ctrl/Meta+wheel inside the page: the capture harness has no wheel step (STEP_KINDS, desktop/scripts/parity_capture/manifest.mjs:11), so no input can reach it; harness gap, not a product limit.
WORKSPACE-167: the picked-element context file is staged on the composer tray and fenced at send; the UI shows only its chip (file name, selector label), never the Markdown body (desktop/renderer/preview_pick_ui.ts:205-213). The chip itself is in WORKSPACE-B-PICK-MODE.
WORKSPACE-172: needs a real provider: the Ask Lucid image comes from an edit_image action that calls bridge.imageEdit with an image model (desktop/renderer/app.ts:5924-5934); the QA engine has no credentials. The menu also needs a right-click, which the harness has no step for.
WORKSPACE-173: same as 172 (Ask Lucid image menu needs an image-model edit and a right-click).
WORKSPACE-174: same as 172.
WORKSPACE-175: same as 172; "Show in folder" also needs the desktop shell (bridge.canShowInFolder).
WORKSPACE-177: curtain re-probe timing (5 tries 700 ms apart) has no state of its own on screen: the chip stays "Preparing preview" throughout, which WORKSPACE-B-CHIP-MAIN-loading shows; the fake agent's page exists on disk from start (start_qa_fleet.mjs:97-104), so no retry happens.
WORKSPACE-178: a blank page never surfaces (no tab, no chip): the outcome is an absence, and the scripted agent's only page (games/penalty-shootout/index.html) renders; the fake agent writes nothing to disk (fake_acp_script.ts:279 emits a tool_call only) and the engine rewrites its workspace at start, so no blank page can be put behind the curtain.
WORKSPACE-179: same as 178 for a broken page (script error, sandbox-blocked, never loaded).
WORKSPACE-180: the 0.7 s and 2.2 s paint looks are internal timing with nothing distinct on screen; the ready verdict they lead to is WORKSPACE-B-CHIP-MAIN-ready.
WORKSPACE-181: the ready side of the canvas readback (a drawn canvas passes, with its thumbnail) is visible in WORKSPACE-B-CHIP-MAIN-ready; the blank side (solid or transparent canvas) needs the agent to write such a page, which the scripted agent cannot (see 178).
WORKSPACE-182: needs the agent to open an http(s) URL through preview_open; no fake-agent script does (desktop/scripts/fleet_demo/scripts/*.json have no preview_open step).
WORKSPACE-183: probe-frame concurrency by perf tier: hidden frames, nothing on screen.
WORKSPACE-190: chip and swing motion tiers differ only in animation (orbit dots, 3D depth, instant swing); the harness has no prefers-reduced-motion emulation and a still cannot show motion. Not attempted.
WORKSPACE-200: the 8-lane-tab cap needs nine fleet lanes each writing a page in one walk; not attempted (captures stopped by lead order 2026-12-22 before it could be tried; spawning repeats the WORKSPACE-B-CHIP-LANE spawn steps nine times).
WORKSPACE-202: needs an installed plugin with a loopback app; the QA engine has none and installs come from the signed store (network and sign-in).
WORKSPACE-203: needs a real provider: the Ask Lucid tab is created only by a confirmed edit_image action (desktop/renderer/app.ts:5934 showAskLucidImage).
WORKSPACE-210: Ctrl/Meta+wheel zoom: the harness has no wheel step (manifest.mjs:11); the button zoom it shares steps with is in WORKSPACE-B-ZOOM-WIDE.
WORKSPACE-228: background: the screen digest goes to the model with the question; nothing on screen shows it, and an answer needs a real provider.
WORKSPACE-229: background timer sampling for suggestions and feature-seen tracking; nothing on screen.
WORKSPACE-230: needs the Electron shell (captureScreen goes through bridge.capturePreview, desktop/renderer/app.ts:5855-5857) and a vision-capable real model.
WORKSPACE-245: needs an org managed-config file (/etc/lucidagentide/managed-config.json or LUCID_MANAGED_CONFIG) with ExecRequireIsolation; the QA engine drops every LUCID_* variable and no UI sets machine policy (read desktop/managed_config.ts:261-268).
WORKSPACE-251: "The engine did not answer" appears only when the fetch to /api/git-ai/* throws (engine down mid-panel); the harness cannot stop the engine during a walk, and a stopped lane still gets an engine answer.
WORKSPACE-261: draft errors need git to fail reading a staged diff or the model to return nothing; the QA model stub (15_commit_draft.json) always answers, and Draft is disabled when nothing is staged, so "Nothing is staged" from Draft is unreachable by clicking.
WORKSPACE-275: git broker runs only for a Windows AppContainer sandboxed session (desktop/git_broker.ts:477 refuses elsewhere); other platform.
WORKSPACE-276: the refusal text is returned to a brokered call, which only a Windows AppContainer agent makes; nothing on screen on Linux.
WORKSPACE-277: brokered git refusal (exit 128, stderr) is seen only by a Windows AppContainer agent's git shim; other platform.
WORKSPACE-278: subcommand allowlist of the Windows-only git broker; other platform, nothing on screen.
WORKSPACE-279: global-option refusal of the Windows-only git broker; other platform.
WORKSPACE-280: program-running option refusal of the Windows-only git broker; other platform.
WORKSPACE-281: workspace path confinement of the Windows-only git broker; other platform.
WORKSPACE-282: git remote verb rules of the Windows-only git broker; other platform.
WORKSPACE-283: git config scope refusal of the Windows-only git broker; other platform.
WORKSPACE-284: --set-upstream refusal of the Windows-only git broker; other platform.
WORKSPACE-285: push -u upstream handling of the Windows-only git broker; other platform.
WORKSPACE-286: tracking checkout/switch handling of the Windows-only git broker; other platform.
WORKSPACE-287: .git/config key allowlist of the Windows-only git broker; other platform.
WORKSPACE-288: file holds of the Windows-only git broker (Windows share modes); other platform.
WORKSPACE-289: alternates check of the Windows-only git broker; other platform.
WORKSPACE-290: forced git settings of the Windows-only git broker; other platform, nothing on screen.
WORKSPACE-291: environment scrubbing of the Windows-only git broker; other platform, nothing on screen.
WORKSPACE-292: egress-proxy routing of the Windows-only git broker; other platform.
WORKSPACE-293: "no git installed" search list (Git for Windows, MinGit, scoop, winget) of the Windows-only broker; other platform.
WORKSPACE-294: repository discovery rules of the Windows-only git broker; other platform.
WORKSPACE-295: lane worktree gitfile check of the Windows-only git broker; other platform.
WORKSPACE-296: lane scope of the Windows-only git broker; other platform.
WORKSPACE-297: per-repo serialization of the Windows-only git broker; other platform, nothing on screen.
WORKSPACE-298: output cap and timeout of the Windows-only git broker; other platform.
WORKSPACE-300: commit gate acts on the agent's real bash tool (GET /api/checkout/gate from the omp hook); the QA agent is the scripted fake whose bash steps are canned output, so no git add ever reaches the gate and nothing is refused on screen.
WORKSPACE-301: same as 300 for git commit -a; the scripted agent runs no real git.
WORKSPACE-302: same as 300 for git stash; the scripted agent runs no real git.
WORKSPACE-303: refusal text goes to the agent's bash tool output, produced only by a real agent running git in a shared checkout; scripted agent output is canned.
WORKSPACE-304: scoped add -u weighing is gate logic inside the bash hook; no real agent git call in the QA engine.
WORKSPACE-305: sweep detection parsing of real agent commands; nothing on screen and no real agent command in the QA engine.
WORKSPACE-306: git -C gating of real agent commands; no real agent git in the QA engine.
WORKSPACE-307: gate enforcement and checkout_gate audit events need a real agent bash git call; the scripted agent makes none, so no block or event exists to show.
WORKSPACE-308: fail-open paths of the gate (git status failure, shim without a target) are engine-internal with nothing on screen.
WORKSPACE-316: saving the token to the vault needs the Electron desktop build's credential store; the QA browser build has none (vaultAvailable() is bridge.isElectron && credStore), so the Remember box is disabled (shown in WORKSPACE-SPAWN-REPO-URL-before-github.png).
WORKSPACE-319: launch-time injection of vaulted git tokens is done by the Electron main process (cred_env.ts); needs the Electron shell and its vault, nothing on screen.
WORKSPACE-331: "Couldn't read that folder." shows only when the /api/fs/list request itself fails (engine unreachable); an unreadable path falls back to home (row 322) instead.
WORKSPACE-333: WorkspaceRoots confinement needs an org managed-config file; the QA engine cannot be given machine policy from the UI.
WORKSPACE-356: the zero-git-process read and the 5 s refresh after a branch switch made outside LUCID need an outside actor changing the repo mid-walk; the chip's branch read itself is shown in WORKSPACE-REPO-CHIP.
WORKSPACE-358: the GitHub repository list needs a GitHub CLI sign-in or a saved GitHub token (credentials); the QA home has neither, so the picker shows the sign-in prompt (row 360).
WORKSPACE-359: the "Fetch the list again" refresh button is drawn only when the list came from gh or a token (repo_picker.ts:154); needs GitHub credentials.
WORKSPACE-361: cloning a private GitHub repo with the gh token needs a GitHub sign-in and a private repo (credentials, network).
WORKSPACE-362: the repo_list audit event is emitted only when gh is signed in or a token is saved (repo_probe.ts:309, 321); with neither nothing is requested and no event exists.
WORKSPACE-363: needs an install missing harness/omp/security_extension.ts; the capture rule forbids editing the tree and the QA engine runs from the full checkout.
WORKSPACE-365: secret notepad fallback temp files are only created when the masked secret dialog is unavailable (Electron secret intake); temp-folder choice has nothing on screen.
WORKSPACE-368: The "loading workspace…" pill shows only on a launch with no cached workspace answer; the harness's priming launches cache it before the first entry, and the live answer replaces the pill within milliseconds. Tried: every entry starts from the primed snapshot, so the pill never paints.
WORKSPACE-369: Painting the bar from the cached answer gives the same name and icon the live answer paints a moment later; no screen tells the cached paint from the live one.
WORKSPACE-387: The token Remove button renders only when a git_pat credential is in the OS vault; the QA engine is the browser build, whose Save answers "Vault is desktop-only" (WORKSPACE-D-GITPAT), so no token can be saved and Remove never appears. Needs the Electron vault.
WORKSPACE-389: A token typed in the field rides into the clone request as an http.extraHeader; nothing on screen shows it, and the local git server only answers http (a token is sent for https URLs only).
WORKSPACE-409: The 15 s titlebar chip refresh repaints the same chip unless git state changes outside the app; nothing visible marks a refresh.
WORKSPACE-411: The repo chip drops its push target only when the window is narrow; the harness viewport is fixed at 1440x900 and no step resizes the window.
WORKSPACE-428: GitHub rows need a GitHub CLI sign-in or a GitHub token; the QA engine's home has neither (the list shows the sign-in prompt, WORKSPACE-D-FIND-REPOS).
WORKSPACE-430: The "Fetch the list again" refresh button is drawn only on a GitHub list that loaded; needs GitHub credentials.
WORKSPACE-432: Picking a GitHub row needs GitHub rows; needs GitHub credentials.
WORKSPACE-439: DESIGN.md opens in the IDE only from a successful Figma import (Figma token, real provider) or the "DESIGN.md is ready" toast after an agent writes DESIGN.md; no QA script writes one.
WORKSPACE-454: The 20 s save timeout needs the scanner sidecar to hang; the QA scanner answers at once and the harness may not be patched.
WORKSPACE-458: Pop out opens a separate browser window (window.open); the still is a screenshot of the main page only, which shows no change.
WORKSPACE-462: The Monaco load failure needs the vendored editor assets to fail to load; they are served by the engine and cannot be broken without editing the build.
WORKSPACE-477: The symbol-graph ingest pauses only when the system status verdict is "blocked" (CPU starved); the capture host is kept under the load gate on purpose.
WORKSPACE-478: The empty-graph fallback needs a machine with no TypeScript compiler; the repo ships one.
WORKSPACE-486: The stall warning appears after 90 s without import progress; the scripted fake agent answers each extraction call within seconds, so the AI import never stalls.
WORKSPACE-501: The five-card skeleton paints only while the first /api/sessions call is in flight AND no cached list exists; the capture profile always holds a cached list after the priming launches and the local QA engine answers in milliseconds, so the skeleton is never on screen when a still can be taken (renderSessions, app.ts:1064-1072).
WORKSPACE-502: Background. The cached list is painted and then replaced by the identical engine list within the same frame; no still can tell the cached paint from the live one.
WORKSPACE-504: Needs /api/sessions to fail with no cache (engine down or an out-of-date GUI server); the QA engine always answers and no UI control stops it.
WORKSPACE-527: Needs the engine to be down while a search runs; no UI control stops the QA engine.
WORKSPACE-544: "Couldn't restore" needs the rename back to fail (file in use or the name already taken in the sessions folder); nothing in the UI can create that clash.
WORKSPACE-559: Ask Lucid proposes sessions.autoArchive only when a model answers with that suggestion; the scripted fake agent has no script that returns it (desktop/scripts/fleet_demo/scripts has none), and real providers are out of scope.
WORKSPACE-567: Background. The agent-activity sidecar is a file under ~/.omp/lucid-steps; deleting it changes nothing on screen beyond the deleted row, which WORKSPACE-DELETE-CONFIRM shows.
WORKSPACE-570: Background. The cached transcript paint and the fresh one are identical in the QA app, so nothing visible marks which one is on screen.
WORKSPACE-571: Background. The idle prefetch fetches transcripts with no visible change; its only effect is speed.
WORKSPACE-577: "The agent could not start" needs the spawn to be refused (workspace folder gone, pressure admission); the switch sheet only offers sessions no agent holds, and the QA engine admits every spawn.
WORKSPACE-580: Needs a race (Main starts work between the preflight and the load) or an unreachable engine; neither can be produced on purpose through the UI.
WORKSPACE-581: Needs the turn-status call to fail when a session is opened (engine unreachable); no UI control stops the QA engine.
WORKSPACE-585: Needs an imported session; importing needs a file picked in the offline file chooser (input type=file), and the capture harness has no file-chooser or upload step.
WORKSPACE-586: Same as WORKSPACE-585: the consent toast appears only on an imported session's row.
WORKSPACE-588: Background routing in the Fleet orbit Hubs panel; it opens a session through the same guarded switch, so the visible result is the one WORKSPACE-SESS-OPEN shows, and the Hubs panel itself is the Fleet area's.
WORKSPACE-595: CLI. LUCID_STEPS_DIR is an environment variable of the engine; the capture engine's environment is fixed by start_qa_fleet.mjs and nothing shows the folder in the UI.
WORKSPACE-596: Background. Re-syncing turn numbers matters only when turns came from the TUI or another machine; the QA app writes every turn itself, so the anchoring it fixes is never off.
WORKSPACE-598: Background. The 30 agents / 50 notes / 4,000 chars caps act only when storage is full; nothing on screen shows the cap.
WORKSPACE-599: Needs the agent's diff to change under a saved note after a restart; the scripted agents make no further edit to a noted file after their approval ask, so the "no longer matches" message cannot be reached.
WORKSPACE-600: Background. Pruning notes of agents the fleet no longer has happens in local storage; nothing on screen shows it.
WORKSPACE-601: Background. Removing an agent drops its notes from local storage; the agent and its review panel are gone, so nothing on screen shows the deletion.
WORKSPACE-607: Needs the engine to fail /api/sessions/transfer-info; no UI control stops the QA engine.
WORKSPACE-620: Import needs a file picked in the offline file chooser; the capture harness has no file-chooser or upload step.
WORKSPACE-621: Same as WORKSPACE-620: the toast follows a picked file.
WORKSPACE-625: Same as WORKSPACE-585: needs an imported session.
WORKSPACE-626: Same as WORKSPACE-620: the result dialog follows a picked file.
WORKSPACE-628: The recovery supervisor starts only when the turn stream reports reconnecting or failed, or a send is refused (already running, unreachable); the QA engine and scripted agent never drop the stream, and the composer never sends while a turn runs.
WORKSPACE-629: Same trigger as WORKSPACE-628.
WORKSPACE-630: Same trigger as WORKSPACE-628, plus a dead or wedged agent child; the scripted agent does not die.
WORKSPACE-631: Needs three unreachable engine probes and window.lucid.restartEngine, which only the Electron main process provides.
WORKSPACE-632: The thread-tail progress notice shows only during a recovery run (WORKSPACE-628).
WORKSPACE-633: The success notice shows only after a recovery run (WORKSPACE-628).
WORKSPACE-634: The give-up notice shows only after a failed recovery run (WORKSPACE-628).
WORKSPACE-635: The Submit report / Try again actions sit on the give-up notice (WORKSPACE-634).
WORKSPACE-636: Startup incidents (unclean shutdown, leftover processes) are written by the Electron main process (desktop/main.ts:338); the others follow a recovery run (WORKSPACE-628).
WORKSPACE-047: the agent reading an .html surfaces nothing; the read chip is folded into the turn summary, so no still can show the read apart from the later write.
WORKSPACE-130: the "Checking whether the site is approved" message is replaced as soon as the local egress check returns, before a still can be taken.
WORKSPACE-611: the Export button reads "Scanning..." only until the local engine answers, which is faster than a still can be taken.
