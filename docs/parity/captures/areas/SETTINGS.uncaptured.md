# SETTINGS rows not shown by an entry

Reasons from source reading (parts) or first-wave keyword sort (marked [first-wave], to be hand-checked on the running app).

SETTINGS-045: The fixed-copy line ("LUCID could not read omp's own warning text...") renders only when `loginWarningFor` gets `source: "fallback"`, which happens only when the dynamic import of `@oh-my-pi/pi-ai/registry/oauth` throws (desktop/auth_status.ts gatedWarning, readOmpLoginWarning). The engine (dev.ts) imports it from the repo's node_modules, where it is installed (node_modules/@oh-my-pi/pi-ai/src/registry/oauth/index.ts:118 exports loginRiskWarning), so the gated cards show omp's own text or LUCID's notice. Reachable only with a broken omp install; no route or setting forces the fallback.
SETTINGS-047: The paste step appears only after `startOauthBroker` resolves with a sign-in URL. For a risk-gated login (Antigravity, Google AI Ultra) `loginUrlPattern` accepts only `https://accounts.google.com/...` (auth_status.ts loginUrlPattern, dev.ts ~3015). The QA fake broker (harness/mcp/testing/fake_auth_broker.ts) prints `http://127.0.0.1:9/lucid-qa-oauth?...` and never exits, so the gated card sits on "Starting..." for the 240 s gated timeout and then shows "Sign-in did not start."
SETTINGS-048: Follows SETTINGS-047 (the waiting copy is set only after a code is sent from the paste step), so it is unreachable for the same reason.
SETTINGS-065: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): Repair CLI `bun run tools/omp_auth_reenable.ts <provider-id> [agent.db]` clears a stale logout flag:
SETTINGS-085: The amber dot needs `reloginNeed` to return "expired" (a row omp disabled with a refresh-failure cause) or "missing" (a provider in oauthMemory.seen whose OAuth row vanished) (desktop/oauth_relogin.ts:56-66). The QA vault has no OAuth rows, and the fake broker cannot land one: its INSERT needs omp's `auth_credentials` table, which the engine never creates (only demo_p_acct_1.ts / demo_p_acct_2.mjs create it before seeding). Every UI way to remove a row (Disconnect, account Remove, Sign out of all) is deliberate and forgets the provider (dev.ts /api/auth/logout, /api/accounts/remove:6315, /api/auth/logout-all), so no step sequence produces a lost sign-in.
SETTINGS-113: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): Credentials are identified by at most their last 4 characters; PEM armor lines are stripped first
SETTINGS-115: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): Credential listing merges engine entries with not-yet-migrated safeStorage entries; with the engine 
SETTINGS-117: Legacy on-disk vault files (`~/.omp/lucid-cred-vault/<ref>.bin` + `.meta.json`) are written by Electron main's `desktop/cred_vault.ts` storeCredential through safeStorage. The capture runs the renderer in Chromium with no Electron main, and the files are not shown anywhere in the UI.
SETTINGS-120: The MAC-checked engine vault client is `desktop/cred_engine_client.ts` engineCredClient, used only by Electron main (`main.ts`). The browser bridge never calls it (`bridge.credStore` falls back to `{error: "os-encryption-unavailable"}`, `bridge.ts:2834`), and a spoofed or downed engine reply cannot be staged by a manifest step.
SETTINGS-125: Meeting Hub token to `LUCID_MEETING_HUB_TOKEN` is an env var on the engine (`desktop/cred_env.ts:52-53`). Pairing needs a reachable Meeting Hub, and storing its token goes through `bridge.credStore`, which is Electron-only (`app.ts:10844`). Nothing on screen shows the env var.
SETTINGS-126: `LUCID_CREATOR_TARGET_<REF>` is an env var read in the Creator flavor (`desktop/cred_env.ts:56-60`). The QA engine runs the standard flavor and the value never reaches the UI.
SETTINGS-132: DIALOG-UNREACHABLE (title "A secret is needed", requester and purpose come from the request).
SETTINGS-134: DIALOG-UNREACHABLE (the masked field and help text are inside the dialog). The kind pem/json textarea variant also needs a request with that kind.
SETTINGS-135: DIALOG-UNREACHABLE (eye toggle lives in the dialog).
SETTINGS-136: DIALOG-UNREACHABLE (Save to vault submits `/api/secret/submit` for a pending id).
SETTINGS-137: DIALOG-UNREACHABLE (Enter handler on the dialog field).
SETTINGS-138: DIALOG-UNREACHABLE (Escape handler is added only while a dialog is open).
SETTINGS-139: DIALOG-UNREACHABLE (Cancel button in the dialog).
SETTINGS-140: DIALOG-UNREACHABLE. The replace box also needs the request's derived ref to exist in the vault already (`secret_intake.ts` open, `existing(ref)`), which the seeded provider key could satisfy once a request can be made.
SETTINGS-141: DIALOG-UNREACHABLE, and the native picker runs only when `bridge.isElectron` (`renderer/secret_intake.ts:221`); the capture is a plain Chromium page.
SETTINGS-143: DIALOG-UNREACHABLE. The wait step also needs `xdg-open` to open an editor on the capture host; with DISPLAY and WAYLAND_DISPLAY unset that is unlikely to work, so the engine would probably answer with a refusal instead (not run).
SETTINGS-145: DIALOG-UNREACHABLE; the 500 ms watcher and wipe are engine-side and need a real editor save.
SETTINGS-147: Orphan `lucid-secret-*` sweep runs at engine start (`secret_fallback.ts:246-286` sweepOrphanTempDirs). Nothing is shown on screen.
SETTINGS-148: DIALOG-UNREACHABLE (enter-step error line).
SETTINGS-149: DIALOG-UNREACHABLE (the 3 s pending poll and the "Secret request ended" toast run only inside an open dialog).
SETTINGS-150: DIALOG-UNREACHABLE (stored line is painted after a successful submit).
SETTINGS-153: DIALOG-UNREACHABLE (Skip and Save answer are in the dialog's manager step).
SETTINGS-155: DIALOG-UNREACHABLE. When a request can be made this note shows in the QA engine, because the kms add-on is not installed there (see SETTINGS-651).
SETTINGS-158: Needs the dialog itself to throw while rendering (`renderer/secret_intake.ts:73-86`), which no input causes, on top of DIALOG-UNREACHABLE.
SETTINGS-159: DIALOG-UNREACHABLE. Withdraw is the agent's `{id, withdraw: true}` POST on Stop (`secret_routes.ts:156`), also only reachable with the master token.
SETTINGS-402: Poll cadence (3 s / 20 s / 60 s hidden, reprobe on OS online/offline or visibility) is timer behavior inside net_monitor.ts schedule(); a still shows no cadence, and the harness cannot hide the window or flip the OS online state.
SETTINGS-409: Needs a cold boot on a bad link while the model list has not landed, plus a Reconnect button (#ctReconnect) shown because the engine stopped answering (app.ts:23118-23139). Every entry boots from the restored snapshot on a working probe, the fake agent hands its model list over at once, and no step can stop the engine. The staged outage in SETTINGS-NET-* starts after boot, when the boot latch is already set.
SETTINGS-502: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): A provider's secret reaches omp only as env var LUCID_LP_<ID>_KEY on the omp child, referenced by na
SETTINGS-503: The skip reasons ("disabled", "basic auth is not yet supported", "needs a credential in the vault", "duplicate provider id") are produced by toOmpRuntimeOverlay / materializeLocalProviders (desktop/local_providers.ts:378-438) and written only to engine.log by the Electron main process (main.ts prepareLocalProviders). The renderer never shows them (grep of desktop/renderer finds none), and the QA engine runs dev.ts, not main.ts.
SETTINGS-506: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): Metadata-only local-agent manifest local-agent-manifest.json (schema lucid.local-agent-manifest/1: v
SETTINGS-509: needs the Electron shell (GPU child process, relaunch): GPU sandbox self-heal: on the 2nd fatal GPU child death before the first window renders, the app rel
SETTINGS-510: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): Persistent flag file gpu-sandbox-off.flag in userData ("GPU sandbox disabled <iso> after N GPU child
SETTINGS-511: nothing visible on screen (CLI, file, log line or internal rule; checked inventory row and source location): engine.log line "[gpu-watchdog] <iso> GPU child gone reason=<r> exitCode=0xC0000022 death #N -> rela
SETTINGS-512: needs the Electron shell (GPU child process, relaunch): Launch argument --disable-gpu-sandbox is honored and carried across the relaunch
SETTINGS-527: The favorites-only model list is offered to a guest through the share room (dev.ts:872-883 offeredModels, app.ts buildRendererCollabOptions) and shown only in the PWA guest view (desktop/collab/pwa_view.ts:483-489), served by the relay on its own port (COLLAB entries host it on 8128). The desktop join dock has no model picker, and `navigate` refuses any origin but the run's engine. Favorites also need a listed model (QA_AGENT_MODEL run).
SETTINGS-534: Apple on-device models are listed only when /api/build-info reports macOS (providerAllowedOnPlatform, app.ts:22396-22403). Captures run on Linux, so the only thing to film is the absence.
SETTINGS-543: `openOptionDropdown` (app.ts:22970), the composer model chip dropdown with the refresh button and "Refreshing models..." toast, has no caller in this build: the only call is its own reopen after a refresh (app.ts:23001). No control opens it. Worth a decision whether the Rust port needs it at all.
SETTINGS-548: The "Connect an AI provider" modal shows only while uiPrefs `lucid.provPromptLater` is unset (app.ts:5413). The Electron backend's priming launch clicks "I'll do it later" itself (electron_backend.mjs:245, regex `i.ll do it later`) before the snapshot every entry restores, and that choice is engine-kept (ui_pref_keys.ts:40), so the modal never appears in an entry. No UI control clears the key. The renderer has a debug hook `window.__lucidShowProviderPrompt` (app.ts:157), but the manifest has no eval step. Options for the lead: screenshot during the first priming launch, or a harness step that calls the hook.
SETTINGS-651: The Add destination form, including the "Application (client) id" field, is rendered only when the kms connector is installed (`renderer/vault_dest_card.ts:136-142`). `addon_seam.ts` connectorStatus looks for `<LUCID_ADDON_DIR or repo/../lucidagentIDEaddon>/connectors/kms/{package.json,src/cli.ts}`. start_qa_fleet.mjs drops every LUCID_* variable, and `lucidagentide-wt/lucidagentIDEaddon` does not exist beside this worktree, so the card shows only "Enterprise add-on not installed". The add-on checkout exists at `/home/alex/projects/personal/lucidagentIDEaddon` with `connectors/kms`; a symlink would make it installed (lead decision, see notes).
SETTINGS-655: Same add-on gate as SETTINGS-651. "Cancel edit" also needs a saved destination to Edit; `/api/vault/destinations/save` answers 409 "Enterprise add-on not installed" without the connector (`vault_destinations.ts:223-226`).
SETTINGS-670: Scan rows need a `.env` in the workspace. The QA sample workspace (start_qa_fleet.mjs SAMPLE) has none, and no step can make one: the fake agent's `create` step only emits a tool card, the IDE panel saves only files it opened (`/api/editor/save`), and "Write .env temporarily" needs `ws:` vault entries, which only an import or the secret dialog create.
SETTINGS-677: "Nothing selected" fires from the Import selected button, which is drawn only with scan rows (`renderer/vault_env_view.ts:66-91`); no `.env` in the QA workspace, as SETTINGS-670.
SETTINGS-678: Needs a `.env` to import (as SETTINGS-670) and a vault write that fails (an unreadable or locked key store) at import time; neither can be staged from the UI.
SETTINGS-697: Needs a broken OS key store at engine start, and the only output is an engine.log line (`desktop/vault_env.ts:63-68`); nothing is on screen.

## app.ts rows

APPA-562: OAuth identity shows only when p.oauthActive (auth_status.ts reads omp OAuth store); needs a real provider sign-in, QA has none
APPA-563: Add another account renders only with oauthActive; needs a real OAuth sign-in
APPA-564: Disconnect renders only with oauthActive; needs a real OAuth sign-in
APPA-567: Sign-in failed note needs p.oauthError from a broker attempt; clicking Connect via OAuth starts a real provider flow (network), not allowed
APPA-569: Guide unavailable toast needs the bundled guide path to be unresolvable; QA engine resolves the repo guides, no hook to remove them
APPA-578: remove uses native window.confirm (app.ts:5229); harness has no dialog-accept step and a native dialog is not in a page screenshot
APPA-579: switch needs two accounts and restarts omp (app.ts:5191-5200); toast is transient while omp restarts; lead may add a second Add account and click Switch to this account to try
APPA-583: background repaint after account action, nothing distinct to see beyond SETTINGS-PROVACCOUNT stills
APPA-585: AskSage usage block needs an AskSage key and gov gateway (network)
APPA-586: 5-minute timer refresh, background, needs AskSage key
APPA-588: Gov datasets accordion needs a live AskSage account listing datasets
APPA-589: datasets empty state needs a connected AskSage account with no datasets
APPA-590: RAG persona picker inside Gov datasets, needs AskSage account
APPA-591: skeleton placeholders are transient while sections hydrate over real time network; virtual clock does not hold the fetch
APPB-049: Providers error state needs the auth endpoint to fail; QA engine serves it
APPB-081: Whisper install downloads a model over the network
APPB-129: Rotate popover needs a stored vault credential; renderer vault ops are desktop-only (bridge), see APPB-221; plain Chromium against the QA engine has no OS vault
APPB-130: same as APPB-129 (Rotate popover)
APPB-131: same as APPB-129 (Rotate popover)
APPB-132: same as APPB-129, and needs an encryption failure
APPB-133: same as APPB-129 (Rotate success)
APPB-136: oversize background upload needs a native file chooser; harness has no upload step
APPB-154: needs a special seasonal theme active; fixed_time 2026-01-15 has none and no hook forces one
APPB-159: Special themes menu keyboard focus move; only a focus ring changes, needs a season preview menu (check SETTINGS-THEME for the trigger); low value
APPB-172: Recycle trivia button is disabled without state.model (app.ts:7320), so the Pick a model first toast cannot fire by click
APPB-173: trivia re-seed needs a real model call
APPB-174: trivia re-seed failure needs a model call
APPB-182: Relaunch toast after saving a bearer/apikey embedding key; vault save is desktop-only in plain Chromium
APPB-185: skeletons transient, same as APPA-591
APPB-203: Manage shows for an already connected server; connecting a catalog server writes MCP config to a real vendor endpoint
APPB-205: blocked Not offered tile only for non-official org catalog entries; community catalog is official-only and QA has no managed org catalog
APPB-206: empty category impossible: chips list only categories present (app.ts:7592)
APPB-209: background refetch without flash, nothing distinct in a still
APPB-221: Vault is desktop-only toast: reachable in plain Chromium by Add provider with a key (lpKey); not included, lead may add to SETTINGS-LPFORM
APPB-225: button disable during add is a sub-second race
APPB-226: needs the endpoints file to change between draw and confirm
APPB-233: needs a live endpoint requiring auth
APPB-234: needs a live endpoint reporting no models
APPB-235: needs a live OpenAI-compatible endpoint
APPB-237: needs an added provider with a live endpoint
APPB-245: needs device unlock enrolled (Windows Hello/Touch ID hardware)
APPB-248: info-dot hover tooltip; .info-dot span has no role or name (app.ts:7997), only selector reach; lead may add a hover still
APPB-250: needs legacy CUI facts in the main store, no seed route known
APPB-254: device provider problem state depends on host platform; on Linux QA one of 254/255 shows, 255 assumed in SETTINGS-PERSONALSTORE
APPB-256: needs device unlock enrolled (hardware)
APPB-257: macOS Secure Enclave only
APPB-258: needs device unlock enrolled
APPB-259: enroll form only when device unlock is supported; Linux QA host assumed unsupported
APPC-267: live API-key rate-limit gauges need a real provider API key and probe response; QA engine has no providers
APPC-293: background 5-min budget poll (refreshBudget/scheduleBudgetPoll); no visible state distinct from the budget card
APPD-358: accordion open state surviving a repaint is timing behavior; a still is identical to SETTINGS-PROVIDERS with the accordion open
APPD-419: #chinaRelock renders only when omp lists China-origin models and chinaAck is set (app.ts:6434-6443, 7661); QA engine has no providers so the sovereignty card stays empty
APPD-550: startup default model choice is background logic; result only visible as the model chip label, shown in CHAT/SHELL captures
APPD-554: OAuth opens the system browser; needs a real provider OAuth flow and Electron shell
APPD-555: OAuth landing poll is background; needs real OAuth
APPD-556: sign-in failed toast needs a real OAuth attempt failing at the provider
APPD-557: Connected toast needs a completed real OAuth sign-in
APPD-558: re-login callout needs a lost real sign-in (expired OAuth credential); QA engine has none
APPD-559: depends on APPD-558 callout
APPD-560: background throttle, no visible state
APPD-562: needs re-login landing after an outage switch; real OAuth
APPD-566: sticky default persisted across launch; needs a relaunch, no distinct still
APPD-594: Restart now relaunches LUCID via the Electron shell; needs a discovered pending local model
APPD-598: needs an expired real OAuth sign-in
APPD-599: depends on the re-login callout (APPD-558)
APPD-620: hub focus is set by a Login click for a gated provider from the picker (app.ts:21914); the hub state itself matches SETTINGS-HUB
APPD-624: needs bridge.oauthLoginWarning to return nothing (engine silent); QA engine answers with fallback copy
APPD-625: needs the provider login helper (Antigravity CLI) to fail after Continue; launches an external CLI
APPD-626: paste box appears after Continue starts the real Antigravity CLI login
APPD-627: depends on APPD-626 and real code submission
APPD-628: toast fires on a real browser OAuth start; opens the system browser
APPD-630: needs a device sign-in helper to fail; external helper
APPD-634: background poll after a real OAuth sign-in
