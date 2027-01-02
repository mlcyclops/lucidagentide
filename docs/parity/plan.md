# Port plan: every area of `desktop/` to a crate, a host and a wave

This is the contract between the teams porting the Electron desktop app to Rust (ADR-R001). It says which crate
each part of `desktop/` goes to, which host's team ports it, in what order, and which paths a unit may write.
Counts are from `staging/rust-integration` at 83896e85 (`wc -l`, tests excluded).

## Ground rules

- Nothing under `desktop/` is edited on `staging/rust-integration`. The TypeScript is the specification; it
  changes only when `master` is merged in.
- A unit owns target paths, listed below. Two units never write the same path. A path nobody owns belongs to the
  integration lead: ask before creating it.
- Every unit's pull request is based on `staging/rust-integration` (a chain uses `gh stack`), ports the tests of
  its modules before the code (the `rust` skill's port reference), and updates the rows it moves in
  `docs/parity/inventory.md` in the same pull request, with the after capture.
- A crate not in ADR-R001 needs a row here first.
- ADR-R010 keeps five areas with today's code. A row below that names one of them is not a port unit.
- An ADR written during the port takes the next `ADR-R` number from the integration lead, who appends it to
  `DECISIONS.md`. Units send the text; they do not edit `DECISIONS.md`.

## Shared paths and their one owner

| Path | Owner |
| --- | --- |
| `native/Cargo.toml`, `native/Cargo.lock`, `native/clippy.toml`, `native/deny.toml`, `native/xtask/`, `.github/workflows/rust-app.yml` | integration lead (r630). A unit that needs a workspace dependency adds it in its own pull request and nothing else in that file; the lead resolves `Cargo.lock` at merge |
| `DECISIONS.md`, `docs/parity/README.md`, `docs/parity/plan.md` | integration lead |
| `docs/parity/inventory.md` | parity lead (frmwrk) owns the structure and the Electron columns; a porting unit edits only the `Rust equivalent`, `Status` and OS cells of its own rows |
| `docs/parity/evidence/<ID>-before.*` | parity lead |
| `docs/parity/evidence/<ID>-after.*` | the unit that ports the row |
| `docs/parity/modules.md` | core lead (3090 host) |
| `native/fixtures/<crate>/` | the unit that owns the crate or area: golden files exported from the TypeScript |
| `native/crates/lucid-ui/src/lib.rs`, `src/areas/mod.rs`, `native/crates/lucid-app/` | integration lead. Every area module below is declared there once, in the skeleton pull request, so area units never touch these files |

## Engine modules (3090 host, core lead)

Every `desktop/` source module has exactly one owner: a crate row or the "Moves last" list in `modules.md`,
one unit below, or "Not ported". Every `harness/` source file has a crate there or is in that list. A `renderer/` file with a crate row in `modules.md` (a pure file an engine
module imports) belongs to that crate, and the area globs below skip it. `bun tools/parity_owners.ts` checks this.

The engine modules that do not touch the UI or the harness are mapped module by module in `docs/parity/modules.md`. Crates,
dependency order and waves are as written there and are adopted here unchanged:

| Wave | Crates | Owns |
| --- | --- | --- |
| C1 | `lucid-base` | `native/crates/lucid-base/` |
| C2 | `lucid-attach` | its crate folder |
| C3 | `lucid-policy` | its crate folder |
| C4 | `lucid-vault`, `lucid-models`, `lucid-workspace`, `lucid-media` (it needs creator_registry.ts in `lucid-policy`) | their crate folders |
| C5 | `lucid-jobs`, `lucid-skills` | their crate folders |
| C6 | `lucid-session`, `lucid-relay-client` | their crate folders |
| C7 | `lucid-features` | its crate folder |

These crates are the engine, which moves to Rust too (ADR-R001 amendment 3), except what ADR-R010 keeps in TypeScript
(`modules.md`, "Kept in TypeScript"). Until the cutover ships, the app runs
the TypeScript engine, and a crate with its own tests does not change the status of an inventory row by itself.

The modules that depend on omp, the gate or prompt assembly move last, unless ADR-R010 keeps them: `dev.ts`, a module with a value import from
`@oh-my-pi/*` or from a harness module that reaches a hook, a custom tool, the gate, the scanner client, prompt
assembly or the event log, a router that wires one, and a source that acts on a gate verdict or a trust label.
The list is the "Moves last" section of `modules.md` (`bun tools/parity_engine_boundary.ts --check`).

### Order: the engine before the UI (ADR-R011)

1. U0 and U1 (done).
2. Engine waves C1 to C7 above.
3. The "Moves last" modules that ADR-R010 does not keep.
4. The cutover: one pull request per group of `engine-owners.json`, in ascending `step`, flips its `owner` to
   `rust`. The group `agent` (the extensions' routes and `/api/tui/attach`) flips with `center`, in the same pull
   request as the omp spawn: `lucid-engine` starts omp through `harness/launcher/lucid_acp.ts` with today's argv,
   extension list and `MASTER_ENGINE_ENV`, every URL pointing at the public port.
5. UI waves U2, U3 and U4.

### What moves with the chat step

Two things of `center` need the Main chat and are not groups of their own.

Automations (`/api/automations*`, `desktop/automations.ts`). A run is a goal loop on the Main chat or a built agent
run through `startAgentRun`, so the Rust chat needs, at that step:

- a goal loop and an agent run that `runAutomation`'s callers can ask for, with its refusals (a run, goal or
  question already on; another run of the folder; the spec's trust and approval checkpoints; the model lock);
- the full-auto digest of a schedule and the unattended rules of a run nobody watches;
- the schedule itself: `lucid_jobs::run` has a store and timer, but asks for `budgetUsd`, which
  `POST /api/automations` does not take, and never runs an agent schedule. It has to take what TypeScript takes.

Checkout and check-in (`/api/checkout/*`, `/api/checkin*`). They read and change what the Main chat and the lanes
hold in memory, so one program has to own `chat`, `fleet` and these routes:

- one set of write claims for Main and every lane (`writeClaims`), freed at each turn's end;
- the queue of peer notes and replies, delivered into a Main or lane turn;
- the wait notice on Main's status and on a lane's card;
- the registry of who writes in which checkout (`checkout_registry.ts`, `checkout_owners.ts`).

### Open: scheduled jobs on a day the clock changes

Both engines share these, so neither is ahead. A fix needs one rule for a skipped and a repeated local time, applied
to the in-app due check, the wake's early-arrival check and the OS task alike.

- A job at a time the spring change skips does not run that day (`0 0 * * *` in Cairo on 30 April 2027).
- A job in the repeated autumn hour runs in both passes (`0,30 2 * * *` in Berlin runs four times on 31 October 2027).
- With LUCID closed, systemd skips a wake that falls in the skipped hour, and in autumn a wake comes an hour early and
  is refused. A Windows task registered for a skipped time starts an hour late and is refused every day until it is
  registered again.

### The lucid CLI (ADR-R012)

`lucid` in a terminal is the program of `native/crates/lucid-cli/`. It runs beside the engine waves, not after
them: it needs no engine group to flip. One unit per row; a row's files are its own, and rows A to F start after
the skeleton is merged. The skeleton adds the crate's section to `modules.md` and moves the `harness/launcher/` folder
row to it; until then that row still names `lucid-features`.

| Slice | Source | Target (owned) |
| --- | --- | --- |
| Skeleton | the dispatch of lucid_acp.ts (main), stats, the repository and Bun lookup; every other mode passed on to lucid_acp.ts | `lucid-cli/Cargo.toml`, `src/main.rs`, `cli.rs`, `repo.rs`, `delegate.rs`, `stats.rs` |
| A, arguments | omp_start.ts, master_extensions.ts, the argv builders and policy constants of lucid_acp.ts, protection_refusal.ts | `src/session_args.rs`, `argv.rs`, `policy.rs`, `refusal.rs`, `policy/` |
| B, start | desktop/start_folder.ts, the launch argv of desktop/omp_bin.ts | `src/start_folder.rs`, `omp_launch.rs` |
| C, preflight | the scanner environment and probe of lucid_acp.ts, the spawn and one round trip of scanner_client.ts | `src/preflight.rs`, `scanner_probe.rs` |
| D, sandbox | harness/runs/sandbox_exec.ts (bubblewrap, Seatbelt, install folders), profiles.ts | `src/sandbox/` |
| E, engine | tui_attach.ts, job_cli.ts, data_root.ts | `src/attach.rs`, `job.rs`, `data_root.rs` |
| G, egress rules | harness/runs/egress_proxy.ts, desktop/egress_policy.ts, desktop/egress_audit.ts at this branch | `lucid-policy/src/egress_proxy.rs`, `egress_policy.rs` and their tests |
| F, run (last) | the session, acp and rpc runs of lucid_acp.ts, check, signals; the demo switch; packaging | `src/run.rs`, `egress.rs`, `signals.rs`, `cli.rs`, `native/xtask/src/package.rs` |

## App and UI (r630, frmwrk, the Mac)

Waves run in order; everything inside a wave runs at once. U2 to U4 start after the engine cutover (ADR-R011).

### Wave U0: foundations (r630, integration lead)

| Unit | Result | Owns |
| --- | --- | --- |
| Scaffold | the workspace, lints, `cargo xtask parity`, CI for pull requests into staging | the shared paths above |
| Skeleton (after Scaffold) | `lucid-app` opens a window on `lucid-ui`'s shell with every area module declared and empty | `lucid-ui/src/lib.rs`, `src/areas/mod.rs`, `lucid-app/` |

### Wave U1: leaves and spikes (all parallel, after Scaffold)

| Unit | Source in `desktop/` | Lines | Target (owned) | Host |
| --- | --- | --- | --- | --- |
| API client | `renderer/bridge.ts`, `ndjson_stream.ts`, `swr*.ts`, `stream_end.ts` | 3,490 | `lucid-api/` | r630 |
| Theme and kit | `renderer/styles.css` (tokens, 10 palettes), `theme.ts`, `ui.ts`, `ui_*.ts`, `popover*.ts`, `tip*.ts`, `toast_stack.ts`, `ctxmenu.ts`, `icons.ts`, `dom.ts`, `format.ts`, `scroll*.ts`, `palette*.ts` | 13,900 with CSS | `lucid-ui-kit/src/{theme,widgets,audit}/` | r630 |
| Markdown and math | `renderer/markdown.ts`, `md_*.ts`, `linediff.ts`, `svg_sanitize.ts`, KaTeX use | 320 plus the libraries it wraps | `lucid-ui-kit/src/markdown/` | r630 |
| Engine supervision | `main.ts` (engine spawn, token, nonce, port guard, restart, crash markers), `runtime.ts`, `splash.ts`, `engine_boot.ts`, `gpu_watchdog.ts`, `renderer_watchdog.ts` | about 900 of 1,784 | `lucid-shell/src/engine/` | r630 |
| OS integration | `main.ts` (dialogs, open and reveal, single instance, `lucid://`, window state, context menu, the credential vault handlers `lucid:credStore`, `lucid:credStoreFile`, `lucid:credRotate`, `lucid:credRotateFile`, `lucid:credList`, `lucid:credDelete`, `lucid:credEncryptionAvailable` over `safeStorage`, and the device unlock handlers `lucid:kgDeviceStatus`, `lucid:kgDeviceEnroll`, `lucid:kgDeviceUnlock`, `lucid:kgDeviceAuto`, `lucid:kgDeviceForget`; kg_device_unlock.ts itself is a `lucid-vault` row in modules.md), `preload.ts`, `attention_notifier.ts` | about 900 | `lucid-shell/src/os/` | r630; the Mac lead verifies macOS behavior |
| Spike: web content | preview iframe, plugin tab, agent browser window (`app.ts:826`, `:19069`, `main.ts:1172`) | | `lucid-webview/`; report becomes ADR-R002 | r630 (Linux, Windows runner), Mac (WKWebView) |
| Web content | `admin_window.ts`, `navigation_policy.ts` (ADR-R002 item 4: the policy lives in `lucid-webview`, not `lucid-shell`), `preview_bridge.ts`, `preview_electron.ts`, `preview_capture.ts`, `preview_mute.ts`, `preview_serve.ts` | | `lucid-webview/` | r630, after ADR-R002 |
| Spike: editor | `renderer/ide_panel.ts` (Monaco) | 370 | `lucid-ui/src/areas/ide/`; report becomes ADR-R003 | r630 |
| Spike: 3D scene | one `kgw_scene.ts` view and one `viz_scene.ts` view | | none: ADR-R010 keeps both views | |
| Audio | `renderer/dictation.ts`, `dictation_mic.ts`, `audio_clip.ts`, `voice_*.ts`, `speech*.ts` | 950 | `lucid-audio/` | Mac lead (CoreAudio) with Linux and Windows checked in CI |
| One press, one answer | `collab/ask_press.ts` (a held key never answers a request) | 61 | `lucid-ui-kit/src/parts/settle.rs` | r630 |

### Wave U2: areas of `lucid-ui` (all parallel, after Skeleton, API client and Theme and kit)

Each unit owns `native/crates/lucid-ui/src/areas/<module>/` and `native/fixtures/lucid-ui/<module>/`. The
matching part of `renderer/app.ts` (23,285 lines, one file for many areas) goes with the area its inventory
rows belong to.

| Area module | Source in `desktop/renderer/` (prefix globs) | Lines | Host |
| --- | --- | --- | --- |
| `shell` | `titlebar*`, `boot_*`, `status*`, `overlays`, `platform`, `first_*`, `enter_*`, app chrome in `app.ts` | 720 plus `app.ts` share | r630 |
| `chat` | `composer_*`, `chat_*`, `left_out.ts`, `answer_*`, `queue*`, `timeline*`, `steps*`, `tool_*`, `toolfail*`, `turn_*`, `stall*`, `stop_guard`, `subagent_*`, `judgment*`, `result_*`, `image_*`, `attach_ui`, transcript and composer in `app.ts` | 2,750 plus `app.ts` share | r630 |
| `settings` | `settings_*`, `config_*`, `personal_*`, `gov_*`, `sec_*`, `sandbox_*`, `net_*`, `budget_*`, `usage_*`, `token_*`, `perf_*`, `system_*`, `gpu_*`, settings cards in `app.ts` | 2,320 plus `app.ts` share | r630 |
| `providers` | `provider_*`, `model_*`, `local_*`, `role_*`, `relogin`, `mcp_*` | 1,640 | r630 |
| `vault` | `vault_*`, `secret_*` | 1,330 | r630 |
| `fleet` | `fleet_*` (not `fleet_orbit`), `lane_*`, `agents_*`, `agent_*`, `review_*`, `mini_*` | 10,700 | r630 |
| `ask_lucid` | `ask_*`, `dock*`, `screen_*`, `capture_*` | 2,370 | r630 |
| `jobs` | `jobs_*`, `attention_*`, `incident_*`, `recovery_*`, `update_*`, `release_*`, `whats_*`, `about` | 1,900 | r630 |
| `skills_plugins` | `skills*`, `plugin_*`, `plugins_*`, `market_*`, `pack_*`, `import_*` | 3,960 | r630 |
| `knowledge_flat` | `kg_*`, `kb_*`, `graph*` (the flat views; the World is `lucid-scene`) | 1,920 | r630 |
| `repo_git` | `repo_*`, `git_*`, `session_*`, `share_*` | 1,160 | r630 |
| `remote` | `remote_*`, `collab_*`, `spoke_*`, `meetings_*`, `phone_*`, `firebase_*` | 2,170 | r630 |
| `preview` | `preview_*`, `browser_*`, `docs_*` (hosts `lucid-webview`) | 1,480 | r630, after ADR-R002 |
| `ide` | `ide_panel` | 370 | r630, after ADR-R003 |
| `onboarding` | `tour`, `trivia*`, `season*`, `seasons*`, `techlead_*` | 1,400 | frmwrk |
| `mascot` | `mascot*`, `lucid_*` | 5,960 | frmwrk |

Trivia Wire (`trivia*`) and the arcade (`mascot_game.ts`, `mascot_minigames.ts`) are games: ADR-R010 keeps them,
so the `onboarding` and `mascot` units do not port them.

### Wave U3: canvas and 3D

Only Fleet Orbit is ported. The other rows are kept (ADR-R010): their pages open in `lucid-webview`, and a trial per
system comes first. What `lucid-design` and `lucid-ui` already hold of them stays.

| Unit | Source | Lines | Target (owned) | Host |
| --- | --- | --- | --- | --- |
| Fleet Orbit | `renderer/orbit_*`, `fleet_orbit.ts` | 3,600 | `lucid-ui/src/areas/orbit/` | frmwrk |
| Design editor | `renderer/design_*`, `harness/creator/design/*` | 11,700 | kept (ADR-R010); `lucid-design/` stays as merged | |
| Creator | `renderer/creator_*`, `pdfjs_*` | 4,200 | kept (ADR-R010) | |
| Knowledge World | `renderer/kgw_*` (73 modules), `world_*`, `scenes/` | 45,200 | kept (ADR-R010) | |
| Agent Worlds and Visualize | `renderer/viz_*` (37 modules), `scene_*`, `games/` | 25,000 | kept (ADR-R010) | |
| Old window beside the Rust app | `renderer/companion.ts` | 50 | kept (ADR-R010) | |

### Wave U4: shipping (after U2)

| Unit | Source | Target (owned) | Host |
| --- | --- | --- | --- |
| Updater | `desktop/updater.ts`, `desktop/update_loop.ts`, electron-updater feed (update_progress.ts and update_schedule.ts are in `lucid-workspace`, update_lanes.ts in `lucid-features`, see `modules.md`) | `lucid-updater/` | r630 |
| Packaging, Windows and Linux | `desktop/package.json` build block, `desktop/build/`, `.github/workflows/build-desktop.yml` | `native/packaging/{windows,linux}/`, `native/xtask/src/package.rs` | r630 |
| Packaging, macOS | the same, macOS targets, signing and notarization | `native/packaging/macos/` | Mac |
| Remove Electron | `desktop/main.ts`, `preload.ts`, `renderer/` except what the kept pages load (ADR-R010), electron-builder config | a draft pull request into staging, merged last | r630 |

## Not ported

`desktop/scripts/` (335 QA drivers that puppeteer the Electron renderer; the Rust UI is checked with
`egui_kittest` snapshots and the box audit in `lucid-ui-kit`), `desktop/build/` scripts that fetch runtimes
(kept while the engine ships on Bun) and `desktop/.mascot-qa/`. UI and shell crates hold no security policy
(ADR-R001 item 8): they display the engine's decisions.

## Where the Rust code differs

- The TypeScript app gives up a session start after 38 s (`SESSION_START_MS`). On a heavily loaded machine a start that slow may name no part of omp as the cause; that is accepted.
- A sub-agent's shell command. The TypeScript engine's security gate sends it to the engine, which asks the user. The
  chat of the Rust engine has the same route. An agent card (lane) that Rust starts has none yet, and omp, which can ask
  nobody in a sub-agent, refuses the command. What
  the user's or a project's rules deny is refused by the gate in both.
