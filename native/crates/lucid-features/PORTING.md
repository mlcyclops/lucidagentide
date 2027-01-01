# lucid-features porting notes

Feature areas of the engine that do not touch omp (ADR-R001). Each TypeScript module is `src/<name>.rs`, its ported tests are `tests/ts_<name>.rs`, and `tests/differential.rs` replays outputs recorded from the real TypeScript. Regenerate the fixtures from the repo root with `bun native/crates/lucid-features/diff/gen.ts`.

`ask_lucid_screen` and `ask_lucid_briefing` were ported first and keep their tests inside the source file.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/agent_buddy_service.ts` | `c83388c9d0d1d57ccab4830020c844d7d272b3c0` | `90ea84a10c` |
| `desktop/aos.ts` | `cd2a118cdb719d1538cce0812a46405c7aaa33cb` | `fca777babf` |
| `desktop/ask_lucid.ts` | `0e107f55633fac7592ed955b2143ec3b42910e1a` | `90ea84a10c` |
| `desktop/ask_lucid_actions.ts` | `3a76b35d1edd9ef5d88647d36b0b1069ef2b8a59` | `c02b8bbcf0` |
| `desktop/ask_lucid_briefing.ts` | `8720724621b702952acde4bb0ee4afe3ecb6723a` | `15553c74a0` |
| `desktop/ask_lucid_features.ts` | `18c714d73b6c8e6882f84522c345a47a72944ef0` | `d961498a14` |
| `desktop/ask_lucid_followups.ts` | `5d6f686d987e2b00428373e13ee86ef1d3b6a811` | `d961498a14` |
| `desktop/ask_lucid_images.ts` | `7a3946ed9f26633d462b64a6022a6d20d109c5a6` | `90ea84a10c` |
| `desktop/ask_lucid_screen.ts` | `c3f7dd2167ae4154ec0aea8a0b3592cfe0a4b8bb` | `15553c74a0` |
| `desktop/ask_lucid_service.ts` | `66583abeb678377d81a6587223846ab71c2d33a3` | `90ea84a10c` |
| `desktop/ask_lucid_shot.ts` | `b88007db7a0de6e89aa406583a6c1f7e5a88a611` | `90ea84a10c` |
| `desktop/browser_control.ts` | `8e71cf96f5b5710c918092ecd3b388ef9f89c94c` | `71d22c03f8` |
| `desktop/browser_snapshot.ts` | `cd37d44a97f55c5fff0ac99d374bc64ac065624f` | `3ba8dd40e0` |
| `desktop/console_host.ts` | `817225c855f6fa4e8e42d72efa3a2ca92bbc8722` | `f27e8447eb` |
| `desktop/eval_metrics_log.ts` | `037ed091abf1e61d615bf2b35b6cab26335fd695` | `c7fbd4fe54` |
| `desktop/fleet_goal.ts` | `97d6af758c4497df67cff91d5fc50d1d4b9fe844` | `489ce3b5c1` |
| `desktop/lane_review.ts` | `dbd39876bffe359eb9594221717aa4304ea483be` | `ad78ff37e3` |
| `desktop/update_lanes.ts` | `b6618fefbc336daedd2c032bb6545e6008a3add8` | `ad78ff37e3` |
| `desktop/fleet_lanes.ts` | `78ca05c981d91e6e8ac27b411415c78bc8559758` | `c7fbd4fe54` |
| `desktop/lane_worktree.ts` | `90904766632862b59d7374217c3ce39f4db6a661` | `fd36516072` |
| `desktop/controller/remote_policy.ts` | `7c041530f73e9f731c03204f370b5839fd2bb2dd` | `c5788a063b` |
| `desktop/image_edit.ts` | `e27019d150a057b3267864cdbf8940983d03ba26` | `652d1decc6` |
| `desktop/lane_channel.ts` | `c921b72ea8cd274229126b50095d6023f144eca6` | `982e7efc36` |
| `desktop/lane_holder.ts` | `889820a75a3ec1188da683a24f2595d5cfd10f7a` | `c7fbd4fe54` |
| `desktop/tool_approval.ts` | `f6b0fe8337cc2eb22ea899edca7484f9f0b4e0e6` | `c7fbd4fe54` |
| `desktop/update_lanes.ts` | `b6618fefbc336daedd2c032bb6545e6008a3add8` | `9ec6726ba8` |
| `desktop/vault_destinations.ts` | `f11cb5a8468131363a1e53db92f873e25841dde8` | `6984c7b88c` |
| `desktop/vault_env.ts` | `d511a0604f9baadd49cd7e05156acc000a9ebfd1` | `6984c7b88c` |
| `desktop/vault_env_import.ts` | `c2bab1f7dbc3efb5338275d51a7f637c39c3070b` | `6984c7b88c` |
| `desktop/vault_lifecycle.ts` | `c3fa4c999160c46523c0d2a53061d2fdf2fa28bf` | `6984c7b88c` |
| `harness/brief/change_graph.ts` | `8d9de9147a59fdc598ccfcbf4d45caecd26bd78b` | `c7fbd4fe54` |
| `harness/brief/compliance.ts` | `f09db337233f078e2d1d9c91239269e00dc4be34` | `c7fbd4fe54` |
| `harness/brief/engineering_update.ts` | `16571bbb20e2938524b7836f96220f6f1f773f04` | `c7fbd4fe54` |
| `harness/brief/eval_metrics_report.ts` | `9e680943be3d3c51455cfc403564936e7f286564` | `c7fbd4fe54` |
| `harness/brief/eval_report.ts` | `0edcabf6b927ec5b6e750441ff0f893fb32973ae` | `c7fbd4fe54` |
| `harness/brief/evals.ts` | `c363123d196dc729601ca8842ca42fa4e22c006a` | `c7fbd4fe54` |
| `harness/mcp/registry.ts` | `8428074f4aabdbed6c7dd572efafe164b37d2089` | `6984c7b88c` |
| `harness/memory/eval_metrics_ingest.ts` | `ada064a3e22b6bdf28684838c2909268e2b11148` | `c7fbd4fe54` |
| `harness/memory/latency_ingest.ts` | `eca35611c0c5f8948e0632ba025f52182a7b2fd9` | `c7fbd4fe54` |
| `harness/omp/engine_channel.ts` | `d6dcc7aa10ed3141eedf9976bf7328f34b5a01de` | `8a4e9cf4e0` |
| `harness/omp/engine_endpoint.ts` | `53e5889e194e4eaee6b51653ebf432a406f15778` | `8a4e9cf4e0` |

## Shared

- JSON is read with `lucid_base::json::parse` and numbers are rounded with `lucid_base::number::to_fixed`.
- `serde_json` still differs from `JSON.parse` on numbers beyond f64 (JS reads `Infinity`) and nesting deeper than 127: the whole document fails here.
- Lengths count UTF-16 units as in TS.
- `attention_center` reads its file with `lucid_policy::json`, which keeps an unpaired surrogate (as U+FFFD) and an endless number.

## brief (`harness/brief/engineering_update.ts`, `compliance.ts`, `change_graph.ts`)

The three are `src/brief/<name>.rs`, their ported tests `tests/brief_<name>.rs`. `tests/brief_differential.rs` runs the
TypeScript live under Bun (`native/fixtures/lucid-features/brief_cases.ts`) on this repository's PROGRESS.md and
DECISIONS.md and on seeded generated logs, records and git output: markdown, podcast script, CSV, CKL, speech and
annexes byte-equal in every role and report period.

- Log texts, git output, the label, the range and the period's start date are arguments; the module reads no file and no
  clock. `render_ckl` takes its asset name (the TS default has no caller).
- `UpdateItem`, `ActivityLine` and `EngineeringUpdate` are those of `lucid_workspace::repo_activity`, whose
  `fold_activity` adds the measured activity.
- `parse_git_changes` is here with each file's status and in git's order. `repo_activity` keeps a private one that has
  only the line counts.
- `lucid-ui`'s read-aloud has its own `speakable` (`areas/chat/voice/speech.rs`); the UI does not depend on this crate.
- Not ported: `changeGraphSvg` and `schemaSvg`, and the one test line and SVG test that check them. Their only caller is
  the page (`desktop/renderer/app.ts`), which draws them from the Mermaid text; `desktop/dev.ts` and `renderAnnexes` do
  not use them.
- `PodcastBackend` and `ScriptOnlyBackend` are the function `script_only`: the only other backends are TypeScript
  (`tts_backend.ts`, `harness/voice/elevenlabs.ts`). The trait comes with the first one ported.
- `AarLike` has only the fields the update reads. No caller of the engine passes one.
- The empty branch for shipped ADRs in `buildEngineeringUpdate` does nothing and is not ported.
- Kept: `recentWindow: 0` means every entry; a title cut inside a surrogate pair ends in U+FFFD (what the half pair
  becomes in UTF-8); "In the last 1 days" in the podcast.
- Counts are integers: a numstat figure beyond `u64` saturates where JavaScript keeps a float.

Tests: the 26 of `engineering_update.test.ts`, the 8 of `compliance.test.ts`, 6 of the 7 of `change_graph.test.ts`, and
the 6 differential ones.

## session_metrics (`tools/session_metrics.ts`, P-NVIM.3, ADR-0155)

The DuckDB-FREE session/KV-cache/spend numbers behind the fail-closed `lucid` launcher's `lucid stats`
(`harness/launcher/lucid_acp.ts` imports them from `tools/session_metrics.ts`; `tools/memory_data.ts`
re-exports the same functions for the GUI). The module owns: the `CTX_WINDOW` table (kept in sync with
`desktop/renderer/app.ts` `MODEL_CTX`), the `.jsonl` transcript parser, `findSession`'s cwd match and
`sessionPathById`'s filename match, `liveBudgets` (the 2026-08-25 stale-quota fix), `sessionStats` and
`formatStats`. Its tests are inside the source file, like `ask_lucid_screen`.

Deviations from the TypeScript:

- The workspace `cwd` is a parameter. TS reads `process.cwd()`; the Rust engine passes the workspace.
- The omp sessions root is a parameter, not `~/.omp/agent/sessions` hard-wired.
- The shared incremental index (`tools/session_files.ts`) is reduced to the one synchronous walk those
  two lookups need. The async batched walk, the OS watcher and the hot-file re-stat serve callers that
  poll every few seconds; the CLI runs `lucid stats` once. Porting `session_files.ts` itself stays with
  its polling consumers (the sidebar, the usage ledger, the memory snapshot).
- `rateLimits()` becomes `rate_limits(home)`, uncached: the GUI's 8 s TTL cache serves its poll clock,
  which a one-shot CLI does not have. The sqlite read is `rusqlite`, readonly, over omp's `agent.db`.
- The mtime parse cache (TS `_parseCache`) is not ported: one parse per process run, nothing to reuse.

## ask_lucid_actions (`desktop/ask_lucid_actions.ts`)

- An `AskAction` is an enum of parameters plus `id`, `label`, `why` and `risk`. It serializes to the TS shape and has no `Deserialize`, so `validate_action` is the only way the engine builds one.
- The `lucid-actions` fence regex needs a back-reference, so `split_fenced` scans lines, in linear time. `ask_lucid_followups` shares it.
- `KnownIds::images` is a count (TS `images?: number`, absent is 0).
- A lone surrogate inside a proposed text becomes U+FFFD (TS keeps it).
- `Debug` of actions and replies prints ids and lengths, not the texts.
- `lucid-ui/src/areas/ask_lucid/cards.rs` already carries the card side of the same labels (`Kind::label`, `Risk::label`, `setting_label`, detail rows). The UI crate does not depend on this one, so both exist.

Tests: 26 of the 38 in `ask_lucid_actions.test.ts` are ported. Two of them check less: the brief test reads `ASK_ACTIONS_BRIEF` (`ASK_LUCID_SYSTEM` stays in TypeScript) and the label test leaves out the renderer's `droppedLine`. The 12 not ported test code that stays in TypeScript: 8 `answerAskLucid` service tests (`ask_lucid_service.ts` is a gate decision) and 4 that read the sources of `dev.ts`, the renderer and the validator.

## ask_lucid_followups (`desktop/ask_lucid_followups.ts`)

- The module has no test file. The 6 "follow-up questions" tests of `desktop/renderer/lucid_recs.test.ts` are ported (the brief test against `ASK_FOLLOWUPS_BRIEF` alone; `followupRecs` is the UI's).
- Duplicate questions are compared with Rust `to_lowercase`, as TS `toLowerCase`.

## ask_lucid_features (`desktop/ask_lucid_features.ts`)

- TS `view?` and `setting?` are one `FeatureOffer`, so every entry has exactly one way in by type; the TS "explain it" row, which no entry reaches, is gone.
- `FeatureSignals.lanes` is a count.

Tests: 14 of the 24 in `ask_lucid_features.test.ts` are ported, and 2 in part: "the brief names the new kind" without `ASK_LUCID_SYSTEM`, and the question text of one `rank` test (`renderer/lucid_recs.ts` is the UI's). Not ported: 1 catalog test that reads `renderer/app.ts`, the other `rank` test, 2 `answerAskLucid` service tests and the 4 "confirm handler" source tests.

## aos (`desktop/aos.ts`)

- Functions that returned a new object change the goal in place and say whether they did, so the store still skips unchanged writes. `control`, `set_criterion`, `set_task_check` and `cancel_task` change nothing when they refuse.
- `control`, `set_criterion` and `set_task_check` take `AosControl` and `AosMark` instead of raw strings and booleans.
- Integers serialize without `.0`, as `JSON.stringify` writes them. Other magnitudes below 1e-5 or from 1e16 up are spelled differently (`5e-6` for TS `0.000005`, `1e+16` for TS `10000000000000000`); they read back equal, and only there do the goal file's bytes differ from the TS one.
- `parse_goal`, on values only a hand edit produces: the status and budget caps must have their real types, unknown fields are dropped, a task's optional fields of the wrong type read as absent, and unreadable attempt counts allow no further retry.
- A task depending on a task that is not there (hand edit) is cancelled.
- `parse_check_verdict` stops after reading 4 MiB in all and then fails every check. A balanced object that is JSON but that `serde_json` cannot hold (nesting over 128, a number beyond f64) ends the search and fails every check, so no later or inner object answers for it.
- A UTF-16 cut (result tail, error head, verdict detail) drops a surrogate pair it would split; TS keeps half.
- `Debug` of goals, criteria, tasks, checks and dispatches prints ids and lengths, not titles, criteria, blocked reasons, prompts, commands or results.
- `lucid-api::fleet::AosSnapshot` is the client's opaque wire view of the same snapshot.

Tests: all 24 of `aos.test.ts`, plus branch tests. Differential: seeded runs of up to 36 operations each, compared step by step including the goal file text.

## fleet_goal (`desktop/fleet_goal.ts`)

- No timer and no promises: the engine that owns a `FleetGoal` calls `beat()` at start and every `AOS_INTERVAL_S`, `dispatch` starts a turn and returns at once with a `DispatchTicket`, and the engine reports the end with `turn_ended` (as `chat_stream` leaves `tick` to its caller). `turn_ended` takes the ticket, which is not `Clone`, so a turn is reported once.
- `lanes` returns a `Result`; an error is what a throwing tick is in TS (`consecutive_errors` and the `[aos] heartbeat tick failed` line on stderr).
- The write is `lucid_base::atomic_file::write_atomic` (random temp suffix and fsync, where TS names the temp by pid).
- The goal file is read only when it is a regular file of at most 16 MiB (`state_file::read_capped`, which never blocks on a FIFO).
- Dismissing reports a failed delete other than "not found".
- On Windows the home folder is `USERPROFILE` (`lucid_session::util::home_dir`); untested here. Without a home, `fleet_goal_path` is `None`.
- New dependency: `uuid` (already a workspace dependency) for the goal id, TS `randomUUID`.

Tests: all 6 of `fleet_goal.test.ts`, plus disk and dispatch edges.

## browser_snapshot (`desktop/browser_snapshot.ts`)

- The page scripts are the TS template literals as evaluated; the differential holds them and every built script byte for byte.
- In `BrowserAction::from_value` the optional fields must be strings (or absent), `kind` must be a string, and `node` must be a whole number no larger than 2^53. Fields the type does not name are dropped.
- `BrowserPage::from_value` also requires `w`, `h`, both scroll numbers, a `fingerprint` and only valid actions; `is_browser_page_shape` checks the shape only.
- `BrowserFreshness::from_value` reads an `act` body's `fresh`; it keeps `guard: null` apart from a missing guard and drops fields the type does not name.
- Freshness values are compared as parsed JSON. Both sides must go through the same parser, since `serde_json` may differ from JavaScript in the last digit of a long float.
- `Debug` of actions, pages and freshness prints no label, value, address or text.

Tests: all 12 of `browser_snapshot.test.ts`. The 2 "parses as a JS expression" tests are covered by holding the scripts to the TS bytes, which the TS tests parse; no JavaScript engine runs here. Untested: behaviour inside a live page (the TS leaves it to its smoke run).

## browser_control (`desktop/browser_control.ts`)

- The module globals are one `BrowserControl` to share behind an `Arc`; `resetBrowserControl` (a test seam) is a new instance.
- `waitBrowserResult`'s promise is `wait_result`, which registers at once, then `BrowserWaiter::wait`, which blocks the calling thread for at most the timeout (as `chat_gate::when_idle`). Dropping the waiter unregisters it.
- `BrowserCommandResult` is built by the caller; parsing the window's POST body stays with the route (`BrowserPage::from_value` for the page).
- `Debug` prints no typed text, key combination, address, title, picture or error message.
- `lucid-api::remote::BrowserStatusView` is the client's view of the status route.

Tests: all 12 of `browser_control.test.ts`, plus expiry, dropped waiter and `Debug`.

## console_host (`desktop/console_host.ts`)

- `bun:ffi` becomes `extern "system"` declarations of the same kernel32 and user32 calls under `cfg(windows)` (no new dependency); the reasons "FFI unavailable" and "probe threw" cannot happen.
- The Windows sequence runs against a `Console` trait, so its branches are tested on any platform. `ConsoleEvidence` carries `windows` for TS `platform`, and the terminal flag of `shouldAllocateConsole`.
- On Windows, Rust `is_terminal` is also true for an MSYS or Cygwin pseudo-terminal (judged by pipe name). TS `isTTY` is likely false there (not checked), so a windowless engine started from Git Bash would report a terminal here and allocate no console. Development runs only.
- Untested: the Windows calls themselves (no Windows host). Nothing calls `ensure_hidden_console` yet, and `lucid-shell/src/engine/mod.rs` `hide_window` still always passes `CREATE_NO_WINDOW`; an omp spawn should ask `omp_windows_hide`.

Tests: all 7 of `console_host.test.ts`, plus the sequence's branches.

## attention (`desktop/attention.ts`)

- `lucid-shell/src/os/attention.rs` already carries the desktop notifier's slice (`AttentionKind`, `NOTIFY_KINDS`, `AttentionPrefs::parse`, `wants_os_notification`, `attention_text`) and `lucid-ui/src/areas/jobs/attention/mod.rs` `age` is `attentionAge`. This crate depends on neither, so both exist.
- `lucid_relay_client::fleet_status::newly_stuck` reads only the liveness verdict, so the `stuck` flag a phone guest receives is folded into it here.
- `AttentionPrefs::kinds` is indexed like `NOTIFY_KINDS`. `turns` is a `u64`.
- `Debug` of events and lanes leaves the names out.
- `attention_age` of a time that is not a number reads "now" (TS "NaNd").

Tests: all 14 of `attention.test.ts`, plus wording and age.

## attention_center (`desktop/attention_center.ts`)

- No timer: the owner calls `observe` every `ATTENTION_TICK_MS` and shares the center behind a `Mutex`. `fleet_loaded` takes lane ids.
- The saved file is `attention-inbox.json`, the TS format byte for byte: `{"v":1,"epoch":"..","seq":n,"items":[{"lane_id","lane_name","kind","at","notify","seq"}]}` and a newline, written by temp file and rename (`lucid_base::atomic_file`).
- It is read only when it is a regular file of at most 256 KiB, and reading never blocks on a FIFO.
- A lane name is cut at 200 UTF-16 units when read back; a surrogate pair across the cut is dropped (TS keeps half). A lone surrogate becomes U+FFFD. JSON nested deeper than 512 starts empty (TS reads it).
- `attention_routes.ts` is not ported.

Tests: 10 of the 15 in `attention_center.test.ts`; the other 5 test `attention_routes.ts`. Added: the file bytes and hand-edited values.

## call_pulse (`desktop/call_pulse.ts`)

- A process table row (`ProcRow` of `leftover_reaper.ts`) reaches the module through the `PulseProc` trait, so it needs no reaper type.
- `call_pulse_proc.ts` (blob `56a8eb7127ad448f971f7cc09db4cec25cd1ee76`; `workerProcesses`, `stopCallProcesses`) is `src/call_pulse_proc.rs`. On Linux a process has its exact start time, so one that began in the same second as the call is found. TypeScript sees whole seconds and can miss it.
- `stopped_call_note` of a time that is not a number says "about 1 min" (TS "NaN").
- `turn_pending.ts` was ported before, as `lucid-session/src/turn_pending.rs` with all its tests; `oldest_call_start` reads its `OpenCalls`.

Tests: 7 of the 8 in `call_pulse.test.ts` (the other is `workerProcesses`), plus branch tests.

## turn_progress (`desktop/turn_progress.ts`)

- `ProgressInput::new(history)` gives an idle worker; the caller sets the rest. `estimate_from_samples` takes the floor and basis that TS defaults to 2 and "any".
- `ledger_turns` reads a line with `lucid_policy::json`; a model or session id with a lone surrogate reads with U+FFFD, and a label or scope cut never splits a pair (TS keeps half).
- `Debug` of `OpenStep` and `Liveness` prints lengths, since labels carry command text.
- The client side already has parts of it: `human_ms` in `lucid-ui/src/areas/chat/subagent.rs` and `areas/fleet/lane/transcript.rs`, and the line and aging rules in `areas/fleet/lane/progress.rs` and `areas/chat/hud.rs`. `lucid-api::fleet::ProgressView` is the client's view of the serialized shape.

Tests: all 25 of `turn_progress.test.ts`, plus wording and the wire shape.

## eta_backtest (`desktop/eta_backtest.ts`)

- `synthetic_turns` uses the platform `ln`, `cos` and `exp`, then rounds to whole ms; the differential holds four corpora to the TS ones.

Tests: all 3 of `eta_backtest.test.ts`.

## lanes (`src/lanes/`)

The lanes of the Fleet: open, prompt, watch, stop, close, promote and demote, and hold through a restart of the app.

| file | TypeScript |
| --- | --- |
| `channel.rs` | `harness/omp/engine_channel.ts` (the engine's half), `harness/omp/engine_endpoint.ts`, `desktop/lane_channel.ts` |
| `holder.rs` | `desktop/lane_holder.ts`: the link, the process identity, the records, the launch |
| `manager.rs`, `view.rs` | `FleetLaneManager` of `desktop/fleet_lanes.ts`; of `desktop/tool_approval.ts`, `shownPart` |
| `manager/health.rs` | `healthTick`, `healthReport`, `pulseTargets`, `observePulse` and `stopOpenCall` of `desktop/fleet_lanes.ts`, over `lucid_base::health_watch` and `call_pulse`; the caller sets the pace |
| `worktree.rs` | `desktop/lane_worktree.ts`: a lane's own git worktree, made, snapshotted on close, removed |
| `remote_policy.rs` | `desktop/controller/remote_policy.ts`: what a remote lane may do alone, and the check of a remote approval |
| `review.rs` | `desktop/lane_review.ts`: what a lane changed, the prompt its review notes become, and the send |
| `update.rs` | `desktop/update_lanes.ts`; the update routes of `desktop/dev.ts`; `commitInstall` of `desktop/lane_holder.ts` |

Tests: `tests/lanes.rs` (the real `lucid-holder` and a scripted omp, unix), `tests/ts_lanes.rs` (the rules that need neither), `tests/differential/lanes.rs` over `diff/cases_lanes.ts`, `tests/lane_review.rs` (`review.rs` against the TypeScript module on made-up repositories; needs Bun and git), `tests/lane_view.rs` (the view and transcript of one scripted turn against `FleetLaneManager`, unix), `tests/lane_worktree.rs` (against the TypeScript module on made-up repositories; needs Bun and git), `tests/lane_remote_policy.rs` (against the TypeScript module, decisions signed with keys made in the test, unix), `lucid-engine/tests/chat_launch.rs` (a lane of the engine's host, taken back by a second manager; the routes of the group `fleet` through the front door), `tests/lane_update.rs` (against the TypeScript module; needs Bun).

### Design

**What a lane is.** One omp session of its own in one folder, with one model. Its omp is started by `lucid_models::omp_start` (the host gives a `Ready` per start, and is told when the omp runs already), its turns run on `lucid_session::agent_turn::Turns`, and what may run without a person is decided by the `Judge` the host gives for the lane. The lanes add nothing to either: no second start of omp, no second place that allows a tool.

**State of a lane, and who owns it.**

| state | owner | where |
| --- | --- | --- |
| id, folder, name, model, status, turn count, hub, staged prompts, promoted, the bounded transcript (40 turns), the turn in flight | `LaneManager`, one lock per lane | memory |
| the questions that wait, the tool calls that are open, the clocks of a turn | the lane's `Turns` | memory |
| auto mode and the session grants | the lane (`Flags`), read by its judge | memory, auto mode also in the record |
| the omp process, its stdout spool, the endpoint | `lucid-holder`, one per lane | a process, and `<data root>/lane-holders/<holder id>.*` |
| what brings the lane back: endpoint, attach token, channel key, pids with their start times, session, transcript, the handled offset, the turn in flight | `HolderPool` | `<data root>/lane-holders/<lane id>.lane.json`, 0600 in a 0700 folder, the exact text the TypeScript engine writes |
| a lane that gave its omp back | `LaneManager` | `<data root>/lane-holders/<lane id>.parked.json`, 0600 |
| the engine's port, for lanes an earlier engine started | `HolderPool::publish_endpoint` | `<data root>/lane-holders/engine-endpoint.json` |
| the folder omp started in | `omp_start` (`Ready::connect_held`), named in the record, removed when that omp ended | `<own folder>/omp-start-<pid>-<n>` |
| the ledger of lane sessions | the host (`LaneHost::record_lane_session`) | the host's file |

**What is shared with the chat.** One of each, handed in, never made by the lanes: the `WriteClaims` (`LaneConfig::claims`; a lane's claims end with its turn), the `DurationHistory` (`LaneConfig::history`), and the checkout register, which reads the lanes through `LaneManager::sessions_view` and hears their completed writes through `LaneHost::on_write`. The engine builds the register's list of sessions from the main chat plus `sessions_view`, as `desktop/dev.ts` does.

**What a lane costs.**

| lane | processes | threads in the engine |
| --- | --- | --- |
| parked | none | none |
| idle, held | its holder and its omp | one: the link's reader, asleep in `read` |
| in a turn, held | the same | two more for the turn: the caller of `prompt`, and the turn's clock |
| idle, not held (no holder program) | its omp | the four of `lucid_models::acp` per child |

One more thread, for all lanes together, sleeps until the next idle lane is due to be parked and ends when none is. A turn that a reattach resumes has no caller, so it runs on a thread of its own until it ends. Nothing polls: a lane at rest wakes nobody. The times are in the pull request that brought this in; they were measured on one Linux machine.

**Rest.** An idle lane gives its omp back after `LaneConfig::park_after` (a quarter of an hour by default, as long as a holder keeps an idle lane without an engine): holder and omp end, the parked record is written, the status stays. The next prompt starts an omp again: `session/load` when omp says it can, else a new session opened with the recorded conversation. A lane in a turn, with a question waiting, with staged prompts, or attached to the composer is not parked.

**Over a restart.** `LaneManager::shutdown` lets go of held lanes (turn and waiting question included) and ends the others. `LaneManager::restore` takes back every lane with a holder record, replaying a turn in flight from the offset its prompt was sent at, with the requests already answered skipped, and brings every parked lane back parked. A lane whose record does not say `started` is started again at its next prompt, as in the original.

### Differences

- New: parking, and `parked` in the lane view (absent while the lane has its omp). A lane whose holder is gone at a restart, or whose omp ended while no engine was attached, comes back parked when it has a session, instead of being forgotten; what its holder left in the folder is removed.
- Stricter than the original: a process that has ended and is not yet reaped does not count as a running holder (`process_start_id`, `SystemProbe::exists`).
- Stricter than the original: auto mode and a session grant never allow a request the judge refuses or always asks about (`LaneJudge`). A remote lane's questions go to its pairing's policy (`lanes/remote_policy.rs`, `lanes/manager/remote.rs`), which classifies the permission request as it came: its own kind, and every path it names.
- Stricter than the original: a holder record with a missing or mistyped field is not read; it is listed as unreadable and left, as one that names another endpoint is.
- A question is the `Question` of `agent_turn`: `answer(question id, allow, scope)` picks its option that allows one call, `answer_question` takes any of its options. A question waits 10 minutes, as in the original.
- As in the original, an answer names the open question and an allow counts from 500 ms after it opened (`LaneConfig::ask_settle`); `answer_question` holds the same rules. The next question of a lane opens when the one before it is gone.
- `prompt`, `retry`, `drain`, `spawn`, `respawn`, `stop` and `remove` block until done; `stop` and `remove` answer once the end of the omp is confirmed or its holder ended.
- Observers are kept by the manager and hear every lane; the per-lane wrappers are gone.
- The request's target is parsed as a URL before it is signed or matched (`ChannelTarget`), as `new URL(req.url)` does.
- A held lane's start is contained by `omp_start` before the holder gets it, so `HolderPool::launch` takes no sandbox step. Lane runtime copies are not used here: every held lane reports `heldRuntime: "install"`.
- The view's `progress` is there while a turn runs, without `lastHealth`, compaction and the open call evidence (the health piece); a lane whose omp ended shows it as dead. No `progress` events are sent yet, and the view carries no `lastHealth`. `repo` is what `LaneHost::repo` answers; the tracker itself is the host's (`lucid_workspace::repo_tracker`, `repo_probe.ts`).
- Not ported from `fleet_lanes.ts`: the progress ticker (an observed pulse paints at the next look). The host takes the readings of the machine and calls `feel_pressure` on its ticker.
- Stricter than the original: a session grant covers one tool and one kind of call; the original keys a request by its kind and a form by its tool.
- As in the original, a form that is no tool approval is declined. Stricter than the original: the judge decides every tool approval; the original answers one for a tool without a rule (`RULED_TOOLS`) with yes by itself.
- `pendingApproval.kind` and `sessionAllow` hold the tool's name, when omp gives one, where the original has the kind of a permission request.
- A card's summary is the question as the chat shows it, the command or code first and the agent's own words last, cut with the count of what is left out. The line about an allow without a person names the command or code, else omp's description, else the arguments.
- A lane without `started` in its holder record is started again at its next prompt; this engine does not write `started`.
- Not ported: the card does not follow a model omp moves to by itself (`config_option_update`), and a lane has no `webRead`: the route `/api/agent/web-read` is admitted on the channel and its host has to answer it.
- Not ported: `heldLaneAlive` and `processStartIdAsync` of `lane_holder.ts`; `remoteRequest`, `planApproval` and `ASK_ALL_ARGS` of `tool_approval.ts` (the last belongs to omp's start, not to the lanes).
- Not ported here: `desktop/checkout_owners.ts`, `desktop/checkout_registry.ts`, `sendReviewNotes` of `desktop/lane_review.ts` (scan and stage), and the routes of `desktop/dev.ts`.
- Worktrees: the six hex digits of a name come from a random UUID; a relative root is made absolute; removing the folder is tried again only when it is busy or not empty (on Windows also when access is denied).
- Remote policy: a keyword-led line, a bare `env` and `git checkout .` wait for the remote person here, where TypeScript rates some of them lower (the command rules are `lucid_policy`'s). A payload with a lone surrogate escape, a number past a double or more than 127 levels is refused. A compressed-point key is refused. `plainWords`, `notPlainlyNamed` and `fenceUntrusted` are written again in the module.
- The engine's host of lanes is `lucid-engine/src/chat/lanes.rs`: a start is the chat's with the parts of `LANE_SESSION` and the chat's rules over the lane's folder. Not given yet: carried operator notes, the checkout briefing and write record, the held session of the main chat. A lane has the chat's agent token until the front door knows lane keys.
- Review changes: an untracked file that cannot be read is named with this program's error text, not Node's.
- Windows: the link to a holder is a named pipe opened with `interprocess`; it is compiled and checked there, and run only on unix. A link that is let go of on Windows ends when its peer or the engine does.

### TypeScript tests

`lane_holder.test.ts` (26): ported as their own tests on the real holder in `tests/lanes.rs` are the turn in flight over a restart, stopping a lane, the holder that is alive but silent keeping its record (as the lane that is not started over it: `gone` and `unreached`), and the channel surviving its engine; in `tests/ts_lanes.rs` the five identity tests, the record that is not trusted, the squatter, the old holder and the socket's folder. Not ported: the two cases already in `lucid-models` (`acp`), the sandbox and install-folder cases (no lane runtime copy here), the keep-for running out, the cut-off client, the frame over the limit, the connection that never says hello, and the two Windows cases.

`lane_channel.test.ts` (12): the pure rules are replayed from the TypeScript in `diff/cases_lanes.ts` (`authenticate`, `admits`, `round_trip`, `without_agent_token`, `routes`); the malformed key is `ts_lane_channel_a_malformed_key_...`. The tests that drive `engineFetch`, the lane's side, stay in TypeScript.

## controller (`desktop/controller/`, `src/controller/`)

`routes.rs` answers what `routes.ts` answers over the same two files (`controller-pairings.json`, `controller-lanes.json`), which both programs and a second LUCID on the data folder read again for every question. `tests/lanes.rs` (the routes on real lanes) and `tests/controller_stores.rs` (the files against the TypeScript stores).

Stricter than the original:

- Two spawns at once cannot pass a pairing's cap, and two prompts at once cannot both start. A spawn or prompt that a revoke overtook does not run, and no lane is started while the lanes are being taken over.
- A revoke refuses every open question of the pairing. `decide` reads the pairing again under the same lock.
- An unreadable model list or a lane record that cannot be written refuses the spawn. `close` waits for the agent's end before it commits. An allow picks only a choice for one call.
- A pairing whose audit line cannot be written is removed again: its token would be lost with the refusal.
- A lane the restore cannot record is ended (its record stays for a later start) and the others still come back. A held lane that nothing recorded is ended.
- Four token checks run at once. A leftover temporary file of either store is replaced, not written into.

Other differences:

- Half an emoji in a file reads as U+FFFD, and is stored so at the next write.
- Fields this program does not know inside `transcript`, `worktree` and `inFlight` are dropped at the next write; those of a pairing and of a lane record are kept.
- A lane held through a change of owner is marked as in a turn until the program that takes it settles it.
- Without `LUCID_DATA_ROOT` (a development run) a lane runs twice after a change of owner from this program to TypeScript.

## vault_env (`desktop/vault_env.ts`)

- `VaultEnv` is a value: what the process was started with and the changes on top. `apply_to` gives them to a child, `get` and `set` read and change one name. The environment of the running process stays as it is.
- The settings (embeddings, Creator refs, Local Providers) are read through a closure at each refresh; `settings_store.ts` is not part of this crate.
- A key the process was started with is used at every refresh while its provider keeps its vault entry and host. The report's `names` are those from the vault.
- Beside `LUCID_GIT_PAT_<HOST>` goes `LUCID_GIT_HOST_<HOST>`, the host the token was saved for, or `LUCID_GIT_LABEL_HOST_<HOST>` when only the entry's label names one (`lucid_vault::cred_env`). `redact_names` leaves both out.
- `apply_to` is for the start of an agent alone; no other child gets these variables.
- The caller has the names after each change in `VaultEnvReport`.

Tests: 7 `char_vault_env_*`.

## vault_env_import (`desktop/vault_env_import.ts`)

- The module state is `EnvFiles`. The git program is a parameter, since `sandbox_exec.ts` is not ported.
- `materialize` starts one thread that sleeps until its time is over, or until the file is written again or blanked. Dropping `EnvFiles` blanks what it wrote.
- The journal `vault-env-materialized.json` is the TS one; each engine blanks what the other wrote.
- `.gitignore` keeps its bytes and its mode. A `.env` that is not UTF-8 is read and not written.
- A blank after an import is made in the text that was imported; a file that changed meanwhile is reported in `file_problem`.
- An imported git token gets its host.
- Every blank also overwrites and removes the temporary files of that `.env` (`.env.<pid>.<8 hex digits>.tmp`), and nothing else.
- When a digest cannot be computed, no value is blanked, the entry stays in the journal and counts as failed. A journal that is not understood is not written over, and no `.env` is filled while it is there. An entry that is not understood is kept. The journal's folder is made with mode 0700.
- A file counts as the repository's (`tracked`) when git says so, and also when git gives no clear answer and the workspace or a folder above it has a `.git`.
- The timer ends by the time that passed or by the wall clock, whichever comes first. It looks at both at least once a minute.
- `startup_cleanup` runs before anything else in the engine, and `shutdown_cleanup` on every way out.

Tests: 25 `ts_*` for the tests that are not about routes or the start of an agent, 14 `char_*`, and 2 `diff_*` that run the TS under Bun on the same workspace, vault and journal (need `bun` and `git` on PATH).

## vault_destinations (`desktop/vault_destinations.ts`)

- The settings are the `DestinationSettings` trait over the raw JSON list, the connector the `KmsConnector` trait (`AddonConnector` is the add-on's).
- Calls block. The automatic backup runs on one thread that ends when nothing waits; `flush_auto_backup` is for a clean shutdown.
- Entries of one push go out in the order of their names there.
- The problems of a refused input come in the order of the sorted field names.
- `scrub_values` finds a value as it is, inside JSON and in base64, and each of these also percent-encoded or as a web form writes it, in any mix.
- Saving a destination, turning on its automatic backup, an import and `materialize` are actions of a person, never a tool of the model.

Tests: 14 `ts_dest_*` for `vault_destinations.test.ts` without its route tests and the one against an installed add-on, 3 `char_dest_*`, 1 `char_lifecycle_*`, and 1 `diff_*` for the pure functions beside the TS under Bun.

## settings_vault

Joins `lucid-settings` and the vault, which `desktop/settings_store.ts` does in one file: `SettingsVault` is the vault the owner of the settings file keeps its secrets in, and the owner is the `DestinationSettings` of the vault destinations.

Tests: 2 `char_settings_vault_*`.

## vault_lifecycle (`desktop/vault_lifecycle.ts`)

- `startup_cleanup` and `shutdown_cleanup` take the `EnvFiles` and the `HostEnv`. The caller logs the counts.

## remote_agents (`harness/mcp/registry.ts`)

- Entries are JSON values, so a field of another build stays. The file is written by temp file and rename; a file that cannot be read or is not understood is an error for a write. Other fields of the file and entries of another shape are kept.
- `lucidBinPath` is the caller's.

Tests: the 6 of `registry.test.ts` as 5 `ts_registry_*`, and 3 `char_registry_*`.

## evals (`harness/brief/evals.ts`, `eval_report.ts`, `eval_metrics_report.ts`, the two ledger readers, `desktop/eval_metrics_log.ts`)

The evaluation report and its rollup, in `src/evals/`. Its tests are `tests/evals*.rs`; the differential reads `native/fixtures/lucid-features/evals.json`, written by `bun native/fixtures/lucid-features/evals.ts` (needs the repo's packages, for `DuckDB`). Nothing calls the module yet: the two routes are another unit.

- The rollup loads the ledgers in memory, without `DuckDB`. A line is left out where the insert would fail: a time after the year 9999 or before the first JavaScript date, a count outside 32 bits, a whole number outside 64 bits in a number column, half a surrogate pair inside `tiers`, a `sessionId` that is a list or an object, a token count that is no 32 bit number. The first of two rows with one id wins.
- `ORDER BY ts` leaves rows of equal time in no fixed order in `DuckDB`. Here they keep their position in the ledger.
- A ledger line or request body that `serde_json` cannot hold (a number past a double such as `1e999`, nesting past 127) is left out, or the request refused; `JSON.parse` reads `Infinity`.
- A lone surrogate in a request body or a model name becomes U+FFFD (the TS report file gets the same on disk). Two file paths that differ only there merge.
- A value with its own `toString` key where text or a number is read is taken as `[object Object]`: in a request body, where the TS route throws, and in a row's `tiers`, where the TS rollup throws. In `tokensIn`, `tokensOut` and `costUsd` such an object leaves the row out in both; a list that holds one (`costUsd:[{"toString":1}]`) is stored here and left out by the TS.
- Of a row's `tiers` only the ten stored metrics are kept, as the text the report shows. A key repeated inside `tiers` whose earlier value holds half a surrogate pair leaves the row out; `JSON.parse` keeps the later value.
- Functions take the ledger texts, the body and the time. The route saves the report and holds the ledger paths. A ledger file is read as UTF-8 with replacement, as `readFileSync` does, by the caller.
- `subagents` of a turn and `periodStart` of a latency rollup are not carried: nothing shows them. `rollupLatency`'s zone is always `America/New_York`; New York's offset comes from `jiff` (new dependency, already in the workspace).
- The `latency_rollup` view and the table readers' `Db` are not ported.

Tests: all 18 of `evals.test.ts`, all 8 of `eval_report.test.ts`, all 6 of `eval_metrics_report.test.ts`, all 6 of `eval_metrics_ingest.test.ts`, 8 of `latency_ingest.test.ts` (the migration test is "a new ledger holds no rows", the view test "the rollup counts successful calls only") and the 3 of `eval_metrics_log.test.ts` (the non-finite time cannot be typed), plus body coercion and row order.
