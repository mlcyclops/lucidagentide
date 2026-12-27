# SETTINGS part appa: check on first run

- Provider accordions are <details><summary>; role button by name likely misses (summary name includes badges), so the Electron side relies on the selector fallback details[data-prov-acc=ID] > summary. Provider ids openai and azure from desktop/auth_status.ts.
- SETTINGS-PROVACCOUNT adds a fake key account (sk-parity-fake-...) and saves a fake OPENAI_API_KEY into the QA temp home. Check the add and save succeed in plain Chromium (vault may be desktop-only, see APPB-221); if not, drop APPA-572/576/577 stills and move them to uncaptured.
- APPA-560 empty quota text is assumed visible on an OAuth-capable card with no budget reports.
- Rename prompt is promptText (app.ts:17825, in-page dialog), unverified: the rename-prompt still assumes it exposes role dialog named Rename account, and the next step assumes Escape cancels it. If Escape does not close it, the following key type goes into the open dialog; replace Escape with a click on its Cancel button.
- SETTINGS-PERSONALSTORE assumes the QA engine backs personalEnable/setup/scope/lock routes and that the device unlock on the Linux host renders the not-set-up note (APPB-255). Switching to CUI goes through a confirm toast with Switch to CUI.
- SETTINGS-LPFORM: Add provider writes a provider to the QA temp config; unreachable test uses 127.0.0.1:9.
- SETTINGS-MCPQTOKEN: clicks Developer tools chip, then GitHub Connect (first developer entry, mcp_catalog.ts:99). The role name Connect may hit nth 0 of all visible Connect buttons; verify it is GitHub.
- Existing rows to add: APPA-592, APPB-242 to SETTINGS-PERSONAL; APPB-052, APPB-186 to SETTINGS-PROVIDERS; APPB-153 to SETTINGS-THEME; APPB-184, APPB-264 to SETTINGS-WINDOW; APPB-265 to SETTINGS-SEARCH; APPB-202 to SETTINGS-QUICKCONNECT. APPA-112, APPA-508 belong to SHELL (inspector).
# SETTINGS part appb notes

- SETTINGS-PROVKEYCLEAR types a fake key into textbox "OPENAI_API_KEY" and clicks button "Save". The OpenAI card may be collapsed (optional click on "OpenAI"), and "Save" may match an earlier provider's Save button first. Check which row gets the key. The entry cleans up after itself: the still is taken after the settle that follows Save (still_at 12), then it clicks "Clear". Check the key is really gone so later entries in the same engine boot do not show "saved ••0000".
- SETTINGS-PROVGUIDE assumes at least one provider card shows "Which plan do I need? Open the guide" (GUIDE_FILES) and that the guide opens in the Preview panel; the annotate box [720,60,700,800] is a guess, adjust after the first frame.
- SETTINGS-RISKGATE assumes the engine lists a riskGated provider whose button reads "Sign in with Antigravity CLI" (default copy, app.ts:5075) and answers oauthLoginWarning with fallback text. If the button name differs, take it from the engine's signInCopy.button.
- APPB-410 is mapped to SETTINGS-PERSONAL on the assumption the fresh QA profile counts as unconfigured.
- Most rows here are model picker, config popover and Inspector Memory rows that belong to CHAT and WORKSPACE.
# SETTINGS part netmodels: notes for the first run

Manifest: `SETTINGS.part-netmodels.manifest.json` (14 entries, validates). Uncaptured rows with reasons: `SETTINGS.part-netmodels.uncaptured.md`. Row 502 (secret reaches omp as LUCID_LP_<ID>_KEY) is left to the secrets part.

## Three runs, not one

The entries need three different engine environments. Each group carries a `prerequisite` line.

1. No prerequisite (8 entries: NET-SEGMENT, NET-POPOVER, PICKER-NOPROVIDER, NORESP-HINT, NORESP-HINT-STRONG, GOAL-ESTIMATE, VIZ-GPU, ORBIT-LITE): the plain QA engine.
2. `QA_AGENT_MODEL=xai/grok-5-mini` (PICKER-HOVERCARD, PICKER-FAVS, PICKER-SEARCH). The plain QA engine lists no model at all (the fake agent sends no `model` config option unless FAKE_ACP_MODEL is set, and start_qa_fleet.mjs maps QA_AGENT_MODEL to it; cli.mjs passes its own environment through). `xai/grok-5-mini` is not in MODEL_INFO, so the hover card is the inferred one (row 536), and it passes every picker filter.
3. `QA_AGENT_MODEL=asksage/gpt-5.6-luna` (NET-OFFLINE, NET-HOLD, NET-HELD-TOASTS). An AskSage model makes /api/net-status probe the AskSage base URL (probeTargetFor), and the steps set that URL to `http://127.0.0.1:9/server` through Settings, so the HEAD probe is refused and two failed probes make the state "offline". No key and no lockdown are set. NET-HOLD restores the default base URL and needs internet for the recovery.

Run groups 2 and 3 each with their own `--port`, `--out` and `--only`, so their model does not leak into other areas' stills and their localStorage (stars, collapsed families) does not leak into later runs.

## Assumptions to check on the first run

- Virtual clock at entry start: NET-SEGMENT's `boot` still assumes the renderer's 3 s poll timer has not fired yet when the walk starts (only the boot probe ran, so `view.stable` is false and the segment reads "Waiting for a stable network... <ms>"). If the boot latch is already set, the still shows plain latency and its caption is wrong; then drop row 396 to uncaptured.
- The probe host in the plain run is `www.msftconnecttest.com` (no model selected). The capture host needs internet, or every plain entry shows "Offline".
- The segment target is `role button` with a name containing "Network:" (aria-label `<title>. <text>`), selector `#netSeg`. The popover has role dialog without a name, so it is boxed by `.popover:has(.net-pop)`.
- NET-POPOVER `keyboard` still: assumes the click left focus on the segment, so Escape then Enter reopens the popover. If focus moved, the still shows no popover; the main still (`still_at: 4`) does not depend on it.
- `#modelBadge` has no aria-label; its name is the model label, so the target uses `exact` with a non-matching name to force the selector.
- Star buttons and model rows have no accessible name (icon only); they are reached by selector (`#cfgModelList [data-fav]`, `[data-model]`). Worth reporting as an a11y gap for the Rust app.
- PICKER-FAVS and PICKER-SEARCH undo their own changes after the main still (unstar, re-expand the family) so a re-run with `--only` starts clean. A run that died mid-entry leaves a star or a collapsed family in the profile; delete `<out>/.work/chromium-profile` before re-running.
- NORESP-HINT-STRONG saves a dummy `XAI_API_KEY` ("xai-qa-dummy-key-0000") in the Provider Hub so one cloud provider counts as configured while no models are listed. It assumes the QA engine's vault accepts a key (a "XAI_API_KEY not saved" toast means it does not; then keep only the mild variant).
- VIZ-GPU and ORBIT-LITE rely on the harness Chromium flags (`--headless=new --disable-gpu`): WebGL is SwiftShader or missing, so Auto picks a low tier and Orbit opens in Lite. If WebGL is missing, the chip shows no GPU name in parentheses and the tip says "GPU: unknown, software."; adjust the caption. ORBIT-LITE assumes no earlier entry in the same profile clicked Lite/Motion (FLEET-HUBMAP-HEADER does), which stores an override in localStorage.
- NET-HOLD: "Send now" on a held prompt while still offline only re-holds it (send() checks the network again), so the entry shows Stop waiting on the first held prompt and the automatic send of the second once the link is stable (about 20 s of settles). The "Sent again." line and the "LUCID is still starting up" / "Details: <reason>" variants of row 405 belong to failed replies, which the fake agent never produces on the network; only the held variant is filmed.
- NET-HELD-TOASTS raises a warning toast with Local Providers > Add a local provider > Test connection on an empty URL ("Enter a base URL first", tone warn, no never-hold word), while offline.
- Settings search + Enter already opens the card (openSettingsTo adds it to SET_OPEN), so the outage steps do not click the card header; a header click would collapse it.
# SETTINGS part secrets: notes for the lead

Four entries, validated (`cli.mjs validate`: ok, 4 entries). Nothing was run: no engine, browser or capture.

| Entry | Rows | How the state is reached |
| --- | --- | --- |
| SETTINGS-VAULTLIST | 566, 568, 574, 585, 586, 587 | saves OPENAI_API_KEY (31 chars) and GEMINI_API_KEY (8 chars) in the Providers card, then opens Credential vault, hovers, removes the OpenAI row |
| SETTINGS-VAULTROTATE | 579, 580, 581, 582, 584 | same OpenAI seed, then Rotate: tooltip, popover, empty Rotate, value + Enter |
| SETTINGS-VAULTDESKTOP | 119 | Workspace card, Git access token, Save |
| SETTINGS-VAULTREFUSE | 118 | Network Whitelist add form with an API-key secret |

## Check on the first run

1. Vault custody. Provider keys go through `POST /api/auth/key` into the engine vault, which on Linux keeps its
   master key in the Secret Service through `secret-tool` (`engine_vault.ts` libsecretStore). The QA engine
   inherits `DBUS_SESSION_BUS_ADDRESS` (start_qa_fleet.mjs only drops LUCID_, PI_, OMP_ and FAKE_ variables), and
   gnome-keyring-daemon with the secrets component runs on this host. If the keyring is locked or missing, the
   status is not "ok", the key save shows "OPENAI_API_KEY not saved", and VAULTLIST and VAULTROTATE fail at the
   vault rows. The 568 still then shows the 569 error note instead.
2. Side effect: the first vault write in each QA engine stores an item in the owner's real login keyring
   (service `lucid-engine-vault`, account derived from the vault folder, so one item per port folder). Decide
   whether that is acceptable, and clean up afterwards with `secret-tool clear service lucid-engine-vault` if not.
3. Settings in window layout is `role=dialog aria-modal=true` (`app.ts` applySettingsLayout). Toasts (`#toasts`),
   the tooltip (`#tip`) and the Rotate popover are appended outside it and may be hidden from the accessibility
   tree. Every target outside Settings, and every per-row vault button, therefore has a `(by selector)` name so
   the CSS fallback is used. That fallback is a real Electron defect: each vault row's buttons are named only
   "Rotate" and "Remove", with no entry name, so assistive tech cannot tell rows apart. The Rust app should name
   them per entry.
4. The vault may already hold entries before the walk (anything the first-run pass writes). Selectors are by ref
   (`key:OPENAI_API_KEY`, `key:GEMINI_API_KEY`) and captions give no counts, so extra rows do not break the walk.
5. VAULTREFUSE picks the auth kind with `Shift+Tab` from "Auth label" and then `a`, relying on Chromium's
   typeahead on a focused closed `<select>` ("API key"). Not verified. If the select stays on "No auth", Add
   succeeds and the toast reads "Added to whitelist", a wrong still. Fallback: five `ArrowDown` presses.
6. VAULTREFUSE shows 118 through the browser bridge: `bridge.credStore` answers `{error: "os-encryption-unavailable"}`
   outside Electron (`bridge.ts:2834`) and the whitelist path, which has no isElectron gate, turns it into the
   "Couldn't store secret" toast. The Electron refusal comes from `cred_vault.ts` with the same code and the same
   toast. "invalid-ref" and "empty-secret" are not shown (an empty field never calls the store).
7. Warn and danger toasts are held while the network monitor reports offline or unstable, but the titles and
   descriptions used here match `NEVER_HOLD` (secret, secur, credential), so they show either way.
8. Settle lengths after the key saves (2.0 s) assume `backend.restart()` and the Settings repaint finish in that
   time; lengthen if the vault rows are missing at step 19.

## Rows other entries claim but cannot show

- SETTINGS-VAULT claims 572, 573, 575-584 and 154 with a walk that adds no entry and opens no popover. VAULTLIST's
  main still shows 572, 573, 575-578 for real and VAULTROTATE shows 579-582 and 584; move them. 583 stays open.
- SETTINGS-WORKSPACE claims 133, 144, 146, 669, 676 and 679; SETTINGS-DEVELOPER claims 157; SETTINGS-AGENTS
  claims 127. All are secret-dialog or `.env` import states that the QA engine cannot reach (reasons in
  SETTINGS.part-secrets.uncaptured.md).
- SETTINGS-VAULTDEST claims 645-658; without the kms add-on the card shows only "Enterprise add-on not installed".

## Decisions that would unblock rows

1. Secret dialog (132-159). Needs a change to the fake agent, outside capture scope: a script step `secret` in
   `harness/mcp/testing/fake_acp_script.ts` that POSTs `{name, kind, purpose, envName}` to
   `LUCID_SECRET_REQUEST_URL` with header `x-lucid-token: $LUCID_SECRET_REQUEST_TOKEN` (both already in the
   master fake agent's env, `acp_backend.ts:1318`) and polls until answered, plus a keyword script in
   `desktop/scripts/fleet_demo/scripts/`. Entries that would then work, each starting with a prompt in the main
   composer and `wait_for` dialog "A secret is needed":
   - SECRETDLG: still of the open dialog (132, 133, 134); type into textbox "Secret value"; click
     "Show or hide what you pasted" (135); Enter (136, 137); still of the stored line and the manager step
     (150, 151, and 155 while the add-on is missing); choose Azure Key Vault (152); Save answer, done step (153, 154).
   - SECRETEMPTY: click "Save to vault" with an empty field, error line (148).
   - SECRETCANCEL: Escape (138), and a second request closed with "Cancel" (139).
   - SECRETREPLACE: seed OPENAI_API_KEY first, request `envName: OPENAI_API_KEY` so the derived ref exists, Save
     without ticking, error and checkbox (140).
   - SECRETSTOP: press Stop while the dialog is open: dialog closes, "Secret request ended" toast (149, 159).
   - SECRETFILE: "Use a text file instead" shows either the wait step (143) or the refusal line (146),
     depending on whether `xdg-open` works headless.
   141, 142, 144, 145, 147 and 158 stay uncaptured either way.
2. `.env` import rows (670, 677, 678 and 679, plus VAULTENV's own rows). Add a `.env` to `SAMPLE` in
   start_qa_fleet.mjs, for example `OPENAI_API_KEY`, `GH_TOKEN`, `GITHUB_TOKEN` (same-slot block), an empty value,
   and one plain workspace name. Cost: the one-time offer toast (`offerVaultEnvImport`, `app.ts:13849`) would
   then appear in every entry of every area.
3. Vault destinations (651, 655, and the VAULTDEST rows). A symlink
   `lucidagentide-wt/lucidagentIDEaddon -> /home/alex/projects/personal/lucidagentIDEaddon` (which has
   `connectors/kms`) makes the connector "installed" for this worktree. Then: select auth "App registration +
   client secret" in the unnamed `#vdAuth` select (651); save a destination, Edit, still of "Cancel edit" (655).
   Cost: SECRETDLG would lose the 155 note, and VAULTDEST stills change for every run.

## Considered and not designed on: an out-of-band sidecar

A script beside the run could read `LUCID_SECRET_REQUEST_URL` and `LUCID_SECRET_REQUEST_TOKEN` from
`/proc/<fake agent pid>/environ` and POST a request, or write a `.env` into the QA workspace under `/tmp`. I did
not build entries on that, for four reasons:
- Every entry starts from a restore of the engine folder and an engine restart (README). The token is minted
  again per engine process and the pending request lives in engine memory, so the sidecar would have to find
  the new agent pid and post inside each entry's walk, racing the steps. The same restore wipes a `.env`
  written beforehand.
- No manifest step can trigger or wait on it, so the entry would not be reproducible on the Rust side, and
  `compare` would pair a staged before-still with an after-still that has no equivalent.
- Lifting the master token from a process environment works around the SECRET-INTAKE-REQUESTER-SPOOF boundary
  the route was built to enforce. That needs your say-so, not a capture agent's.
- The pause order bars starting anything, so it could not be tried.
If you want it anyway, the dialog entry drafts above apply unchanged once a request is pending; add a
`wait_for` dialog "A secret is needed" with a long `timeout_s` as their first step.
# SETTINGS retake notes (2026-12-22)

- `QA_AGENT_MODEL` set in the shell never reaches the engine: `cli.mjs` builds the engine environment from the allow list in `env.mjs`. Until the harness passes it, put a wrapper named `bun` first in PATH that exports it and execs the real bun (`/home/alex/laparity-captures/SETTINGS/fix-shim/{plain,xai,sage}/bun`).
- Entries that save a key or create a store run with a file-backed `secret-tool` first in PATH (same folders), so no run can write the login keyring.
- Settings search plus Enter already opens the card; a following click on its header collapses it.
- A success toast covers the Settings close button: dismiss it before clicking "Close settings", or the next click lands on the scrim.
- Escape in the Rename account prompt also closes Settings: use the prompt's Cancel button.
- SETTINGS-SOVEREIGNTY renders only when a China-origin model is listed (see its `prerequisite`).
- SETTINGS-VIZ-GPU: the Quality tooltip shows in a real browser but not in the harness still.
