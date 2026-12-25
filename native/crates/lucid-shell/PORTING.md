# lucid-shell PORTING notes

Two halves: `engine` (engine start and supervision) and `os` (the OS services behind the `lucid:*` IPC channels).

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/admin_window.ts` | `7445333e20f7c862869462a7c313e874dd5a1222` | `8f8d3229f6` |
| `desktop/attention.ts` | `f9e1ad38980b23b7015dd27ff0a98bf13113a87f` | `8f8d3229f6` |
| `desktop/attention_notifier.ts` | `693ed9ffffaaaa921ec08d206c1ff7c4aacc916c` | `525d3fcd93` |
| `desktop/build_flavor.ts` | `71b2a0bf5cdeb7f4732bf048a7588cacd9ee0e40` | `8f8d3229f6` |
| `desktop/crash_dumps.ts` | `463852c8d9b5daff00e2b5e68701fecef5789fce` | `8f8d3229f6` |
| `desktop/dev.ts` | not ported: named for who writes the discovery files | |
| `desktop/engine_discovery.ts` | `d3c5bb7f0ea118a5fd69500f6adf5c9f34d81220` | `8f8d3229f6` |
| `desktop/engine_launch.ts` | `3a1b80b4a90c66b7b2c8ed0ccf782ab7fd2a56b5` | `8f8d3229f6` |
| `desktop/gpu_watchdog.ts` | `817885bb9a120c852c436fabc8b994b9c1380343` | `8f8d3229f6` |
| `desktop/leftover_reaper.ts` | `ce1d0702b22473b7d1f4c5e6f0a2e900526e7b4f` | `8f8d3229f6` |
| `desktop/main.ts` | `778aeabae491d4e08bb18afbb33eb42abfa06c3f` | `525d3fcd93` |
| `desktop/navigation_policy.ts` | `c7cf4dad3b7c832dc8c56bc948427b0302cdd2eb` | `8f8d3229f6` |
| `desktop/orphan_engine.ts` | `27f08bea26e6253cd822b39784082379e8b3987b` | `8f8d3229f6` |
| `desktop/parent_watch.ts` | `bb6f0dcb33e4947e5a30f9fb496934dcbc0b4e65` | `8f8d3229f6` |
| `desktop/plugins/ports.ts` | `ebb4e18e398dbd933e259c5c2e952f86c6a36288` | `8f8d3229f6` |
| `desktop/port_guard.ts` | `f6b1d47e5d1b8f0776f6935e3c12592389784de6` | `8f8d3229f6` |
| `desktop/preload.ts` | `92dff718018a273cc2a9de3e325d1acd3c02003d` | `525d3fcd93` |
| `desktop/run_ledger.ts` | `755aa0acd27eb0b2741feb7b33bdcfe795da20f4` | `8f8d3229f6` |
| `desktop/runtime.ts` | `f821a6801f4107dc400f3e9982450ef7f08da1cc` | `525d3fcd93` |
| `desktop/splash.ts` | `f868087ef38e71e8c5c360b05bec7398ede3b992` | `525d3fcd93` |

## PORTING notes: `lucid_shell::engine`

The engine half of `desktop/main.ts` and the modules it wires. TypeScript is the spec; golden values come from
`native/fixtures/lucid-shell/engine/export.ts` (run `TZ=UTC bun native/fixtures/lucid-shell/engine/export.ts`),
which imports the TS functions and writes the JSON the Rust tests read with `include_str!`.

### Environment passed to the engine

`startDevServer` builds `{ ...process.env, ...runtimeEnv, ...lpEnv, ...credEnv, ...flavorEnv, <fixed> }`
(`desktop/main.ts:551`); later wins. Rust: `engine::launch::engine_env` (same order) inside `launch::plan`.

| Variable | Value | TS | Rust |
| --- | --- | --- | --- |
| (inherited) | `process.env` after the inherited-LUCID scrub | `desktop/main.ts:64-68`, `:551` | `launch::scrub_inherited_env`, `EngineEnvInputs::inherited` |
| `LUCID_BUN_BIN` | resolved absolute bun | `desktop/runtime.ts:204` | `EngineEnvInputs::runtime_env` (resolution: not in this unit: runtime provisioning owner) |
| `LUCID_OMP_BIN` | probed omp | `desktop/runtime.ts:225` | `EngineEnvInputs::runtime_env` (same) |
| `SCANNER_PYTHON` | scanner interpreter | `desktop/runtime.ts:243` | `EngineEnvInputs::runtime_env` (same) |
| `PATH` | bun dir, `<omp-global>/bin`, inherited PATH, Windows netcat | `desktop/runtime.ts:250-254` | `launch::runtime_path` |
| provider keys | `prepareLocalProviders()` | `desktop/main.ts:509`, `:899` | `EngineEnvInputs::local_provider_env` (not in this unit: vault owner) |
| credential env | `prepareCredEnv()` (`LUCID_FIGMA_TOKEN`, `LUCID_GIT_PAT[_<HOST>]`, ...) | `desktop/main.ts:515`, `:924` | `EngineEnvInputs::cred_env` (not in this unit: vault owner) |
| `LUCID_BUILD_FLAVOR` | `agent` / `creator` | `desktop/main.ts:522` | `engine_env`, `launch::resolve_build_flavor` |
| `LUCID_BUILD_CAPABILITIES` | comma list | `desktop/main.ts:524`, `build_capabilities.ts:109` | `engine_env` (list resolution: not in this unit) |
| `LUCID_APP_ID`, `LUCID_PRODUCT_NAME`, `LUCID_DISPLAY_NAME`, `LUCID_AUTH_PROTOCOL` | flavor info | `desktop/main.ts:525-528` | `engine_env`, `launch::AGENT_FLAVOR` / `CREATOR_FLAVOR` |
| `LUCID_DATA_ROOT` | userData (port-suffixed) | `desktop/main.ts:529`, `:123` | `engine_env`, `launch::user_data_dir` |
| `LUCID_LANE_RUNTIME` | env, else `lean`: the lane runtime copy is made by `lucid-holder stage` when the New agent form opens or at the first lane, not at the engine's start | not set by `desktop/main.ts` | `engine_env` |
| `LUCID_CRED_VAULT_DIR` | env, else Creator `<userData>/lucid-cred-vault`, else `~/.omp/lucid-cred-vault` | `desktop/main.ts:530`, `:879` | `engine_env` |
| `LUCID_GUI_SETTINGS_FILE` | Creator only: env or `<userData>/lucid-gui.json` | `desktop/main.ts:532` | `engine_env` |
| `LUCID_PERSONAL_DIR` | Creator only: env or `<userData>/personal` | `desktop/main.ts:533`, `:978` | `engine_env` |
| `LUCID_CREATOR_DIR` | Creator only: env or `<userData>/creator` | `desktop/main.ts:534` | `engine_env` |
| `LUCID_RELAY_PORT`, `LUCID_WHISPER_PORT` | Creator only: env or flavor default | `desktop/main.ts:535-536` | `engine_env` |
| `LUCID_RESOURCES` | `process.resourcesPath` packaged, else `""` | `desktop/main.ts:551` | `engine_env` |
| `PORT` | bind port (may be rolled) | `desktop/main.ts:551`, `:107` | `engine_env` (`EngineEnvInputs::port`) |
| `LUCID_IDENTITY_PORT` | identity port | `desktop/main.ts:551`, `:106` | `engine_env`, `launch::identity_port` |
| `LUCID_PORT_ROLL_HOLDER` | who held the default port, else `""` | `desktop/main.ts:551`, `:698` | `engine_env`, `orphan::roll_holder` |
| `LUCID_MAIN_TOKEN` | `randomBytes(32)` hex | `desktop/main.ts:551`, `:1121` | `engine_env`, `launch_keys::Token::generate` |
| `LUCID_VAULT_MAIN_TOKEN` | `randomBytes(32)` hex | `desktop/main.ts:551`, `:936` | `engine_env`, `launch_keys::Token::generate` |
| `LUCID_ENGINE_NONCE` | `randomBytes(16)` hex | `desktop/main.ts:551`, `:1133` | `engine_env`, `launch_keys::Nonce::generate` |
| `LUCID_MAIN_PID` | `process.pid` | `desktop/main.ts:551` | `engine_env` |
| `LUCID_HOST_EXE` | `basename(process.execPath)` | `desktop/main.ts:551` | `engine_env` |
| `LUCID_ELECTRON_EXE` | `process.execPath` | `desktop/main.ts:551` | `engine_env`: the Bun of the app (see Quirks) |

### The front door

`engine::front_door` has no original. The Rust app starts `lucid-engine-rs` (crate `lucid-engine`) and that starts the engine
(`docs/parity/engine-start-line.md`); the supervisor watches and stops it in the engine's place.

- `put_in_front` writes the UI token and the vault token on the line for standard input.
- An engine that crashes is started again by the front door. The window says "Engine not started" meanwhile.
- `front_door::waiting` reads from its output what it waits for. The splash shows it (`LatestOutput`).
- `LUCID_ENGINE_DIRECT=1` starts the engine as the table above says, for one release, without an inherited
  `LUCID_ENGINE_HANDOFF`: there is no line on its standard input. The switch is read in
  `lucid-app/src/boot.rs` (`Launch::from_env`) and acts in one place, `front_door::put_in_front`.

### Engine lifecycle

| TS behavior | TS | Rust |
| --- | --- | --- |
| Drop inherited `LUCID_*` (except `LUCID_PORT`) when started inside another LUCID | `desktop/main.ts:64` | `launch::scrub_inherited_env` |
| Flavor: package flavor, then env, then agent | `build_flavor.ts:103-123` | `launch::resolve_build_flavor`, `normalize_build_flavor`, `flavor_info` |
| `PORT_EXPLICIT`, `IDENTITY_PORT`, userData `-<port>` suffix | `desktop/main.ts:105-123` | `launch::port_explicit`, `identity_port`, `user_data_dir` |
| `REPO` root | `desktop/main.ts:1630` | `launch::repo_root` |
| Compiled `bin/lucid-engine` when packaged, else `bun run desktop/dev.ts` | `engine_launch.ts:50` | `launch::resolve_engine_spawn` |
| `engineExeName`, `engineDesktopDir` | `engine_launch.ts:21`, `:30` | `launch::engine_exe_name`, `engine_desktop_dir` |
| `findBun` fallback path | `desktop/runtime.ts:83` | `launch::bun_fallback` |
| Spawn: cwd `REPO`, stdin ignored, stdout/stderr piped, `windowsHide` | `desktop/main.ts:544-557` | `launch::plan`, `supervisor::StdSpawner` |
| Tee output to the console and engine.log; 4000-char tail | `desktop/main.ts:206-213`, `:565-566` | `StdSpawner { log }`, `EngineChild::tail` (the banner line: not in this unit: lead) |
| Spawn error marks exit and lands in the tail | `desktop/main.ts:573-579` | `Supervisor::start` |
| Exit of a replaced child does not mark the new one dead | `desktop/main.ts:568` | `Supervisor` keeps only the current child |
| Record engine in run ledger (spawn time + command, refined from the process table) | `desktop/main.ts:261-269` | `Supervisor::start`, `Supervisor::recorded`, `lucid_base::leftover_reaper::engine_record_from_probe` (ledger file: not in this unit: `os` run ledger) |
| `waitForServer`: 180ms polls, 30s, ready on our nonce, foreign at once, down on exit | `desktop/main.ts:590-607` | `Supervisor::wait_for_server` |
| Health GET `http://127.0.0.1:<PORT>/api/health`, no token header | `desktop/main.ts:594`, dev.ts `/api/health` exemption | `supervisor::http_health`, `LoopbackNet` |
| `healthVerdict` | `port_guard.ts:42` | `port_guard::health_verdict`, `health_body` |
| `engineAnswersHealth` (3s) | `desktop/main.ts:357` | `Supervisor::answers_health` |
| Owner probe command and parse | `port_guard.ts:130`, `:162`, `desktop/main.ts:612` | `port_guard::owner_probe_spec`, `parse_owner_probe` (exec: caller) |
| Port incident block, squatter lines | `port_guard.ts:86`, `:106` | `port_guard::format_port_incident`, `format_squatter` |
| `portAccepting` (500ms TCP connect) | `desktop/main.ts:625` | `supervisor::port_accepting`, `EngineNet::accepting` |
| `pickFreeLoopbackPort` | `desktop/main.ts:673` | `supervisor::pick_free_loopback_port` |
| `rollOffBusyPort` holder text | `desktop/main.ts:695-710` | `orphan::roll_holder` (the sequence: lead) |
| `classifyPortHolder`, `reapSpec`, `orphanDialog` | `orphan_engine.ts:48`, `:66`, `:75` | `orphan::classify_port_holder`, `reap_spec`, `orphan_dialog` |
| Reap orphan flow (dialog, kill, 6s socket wait, SIGKILL after 3s) | `desktop/main.ts:641-665` | not in this unit: lead (dialog); pieces above |
| `pidAlive` (EPERM counts) | `desktop/main.ts:668`, `engine_discovery.ts:224` | `lucid_base::processes::pid_alive` |
| `waitPortFree` (200ms polls) | `desktop/main.ts:283` | `Supervisor::wait_port_free` |
| `stopCurrentEngine` (tree walk, kill by handle, 5s wait, verified rule, event and log text) | `desktop/main.ts:374-413` | `Supervisor::stop`, `StopReport` |
| `restartEngineNow` gates (exiting, healthy, 60s) then stop, port wait 6s, start, wait | `desktop/main.ts:415-447` | `Supervisor::restart`, `RestartReason`, `RESTART_MIN_INTERVAL` |
| Shared in-flight restart | `desktop/main.ts:449` | `&mut self` serializes calls |
| Restart incident record, engine.log lines | `desktop/main.ts:421`, `:431-446` | not in this unit: incident owner (events returned in `RestartOutcome`) |
| `endRun` (vault shutdown 4s, stop, 20s cap, mark clean if verified) | `desktop/main.ts:241-257` | `Supervisor::end_run` (vault request: lead; the 20s cap is `QUIT_BUDGET`) |
| Startup recovery from an unclean run | `desktop/main.ts:296-346` | `lucid_base::leftover_reaper` (incident: incident owner) |
| `leftover_reaper.ts` | whole file | `lucid_base::leftover_reaper` |
| `system32Exe`, `powershellExe` | `exe_path.ts:87`, `:93` | `engine::system32_exe`, `powershell_exe` |
| Parent watchdog config and liveness rule (engine side) | `parent_watch.ts:42`, `:63` | `parent_watch::parent_watch_config`, `parent_alive` |
| Discovery dirs, paths, parse, group, list, verify, prune | `engine_discovery.ts:59-240` | `discovery::*` |
| Discovery and nonce record writes (engine side) | `engine_discovery.ts:115`, `:128` | not in this unit: engine (dev.ts) |
| Run ledger parse, write, clean marking | `run_ledger.ts` | not in this unit: `os` (uses `lucid_base::run_ledger::EngineRecord`) |
| Last-session file, recovery body validation, incident view | `engine_recovery.ts` | not in this unit: engine (dev.ts routes) |
| omp and scanner provisioning (`ensureRuntimes` installs, `findOmp` probing) | `desktop/runtime.ts:120-243` | not in this unit: runtime provisioning owner |

### Quirks kept

- `IDENTITY_PORT` is `Number(LUCID_PORT)`: a blank `LUCID_PORT` gives port 0 (and is not "explicit"), garbage gives
  `NaN`, and the engine then gets `PORT=0` or `PORT=NaN`. `launch::identity_port` returns the JS number; the env
  prints it the JS way.
- `parentWatchConfig` reads pids through `Number()`: `" 0x10 "` is pid 16, `"1e3"` is 1000 (fixture).
- The POSIX owner probe names the process by the first space-separated word of the command, so
  `/opt/Lucid Agent/bin/lucid-engine` is named `Lucid` (fixture).
- `parseOwnerProbe` (Windows) accepts any JSON number as a pid, `5.5` included; pids stay `f64` in `SquatterInfo`.
- A Windows `/Date(<ms>)/` beyond the `Date` range makes `toISOString` throw, so the whole owner probe counts as
  failed (`parse_owner_probe` returns None).
- `resolveNonceGroup` takes a line's third field as the gid only when it is all digits; a matching name with a
  bad gid is "not in" the file (fixture).
- `verifyDiscovery` uses `res.json()`, so a non-JSON body is false even when the status is 200.
- Discovery listings sort by `startedAt` string; TS uses `localeCompare`, Rust byte order. They agree for the ISO
  timestamps the engine writes.
- `LUCID_ELECTRON_EXE` names the program that runs server plugins and their `node` MCP servers (P-PLUGINS.2). The
  Rust app has no Electron and ships no Node, so it names the app's Bun, which runs the same CommonJS entry file and
  ignores `ELECTRON_RUN_AS_NODE`. `desktop/plugins/runtime.ts` (`nodeArgs`) then adds the flags every Bun script of
  LUCID gets. `LUCID_HOST_EXE` still names the host executable.
- Engine name and command matching (`orphan_engine.ts:36-38`, `/i` without the `u` flag) folds ASCII case only:
  JS never maps a non-ASCII char to an ASCII one there, so `lucıd-engine` (dotless i) or the Kelvin sign (U+212A) does
  not match. `orphan::engine_name` uses `to_ascii_lowercase`, the same answer.
- Windows env (`scrub_inherited_env`): case handling of the `LUCID_MAIN_PID` trigger and of the `LUCID_` filter is kept as in the original.

### Deviations (flagged, not silent)

- `orphan::engine_name`, the command match beside it and `lucid_base::leftover_reaper::role_of` also know
  `lucid-engine-rs`, the program in front of the TypeScript engine (crate `lucid-engine`). It holds the port clients know.
- What a stop ends and what it only reports (`StopReport::unproven`, the event and the log) follow
  `lucid_base::leftover_reaper`. The engine gets a process group or job of its own (`lucid_base::owned_child`), and
  `Supervisor::observe` keeps a list of its helpers, which goes into the run ledger and over restarts. Both add to
  what is reported and to when a stop is `verified`: a stop of an engine that had already exited can be, when its group
  or job says that nothing of it is left. Stricter than the original: on Windows the job of a running engine also has a
  veto, a target it does not hold is reported and not ended (`on_windows_only_what_the_job_holds_is_ended`). A process
  list that could not be read leaves the whole run not `verified`, and the user is told so.
- Time budgets (`supervisor` module docs): 10 s for the process work of a start, 10 s for the stop in a restart, 20 s for
  a quit. When one runs out the engine is killed by its handle. A restart gives up between its steps once the run ends.
- `wait_for_server` bounds each health GET at 3 s.
- The end of a run also settles omp's helper (`__omp_worker_daemon`), which every omp of the user shares and which outlives
  the engine: `lucid_base::omp_helper`. It is asked over its own protocol to stop the units that lose their last user in
  the close; its process is never ended from here. `launch::plan` sets `OMP_DAEMON_IDLE_GRACE_MS` to 1000 unless the user has
  set it, so the helper leaves one second after its last user. When the app was killed, the front door (`lucid-engine`)
  does the same. The app asks after the run is on record, for 2 s at most and within the 20 s of a quit. Not on Windows
  (`PORTING.md` of `lucid-base`, "omp_helper").
- Pids in the run ledger and in discovery records must fit `u32`; TS accepts any positive integer. Real pids fit.
- `resolve_nonce_group` errors on a numeric gid beyond `u32` (TS would hand it to `chown`, which fails).
- Windows env merging: Node spawns with the case-insensitively duplicate keys of the spread object and keeps the
  lexicographically first (`PATH` before `Path`); `EnvPlan` on `win32` keeps one key per case-folded name, later
  wins. For the inherited `Path` vs runtime `PATH` case both give the runtime PATH.
- The run ledger's engine record: `Supervisor::start` hands the caller the provisional record right after the spawn and
  the refined one after it looked the process up, both before it returns.
- Concurrent restarts: TS hands every concurrent caller the one in-flight restart's result
  (`desktop/main.ts:449`). `Supervisor::restart` takes `&mut self`, so callers serialize and a second caller
  gets its own answer: `engine-healthy` after a successful restart, `rate-limited` within the minute.
- JSON is parsed by `serde_json`: a lone UTF-16 surrogate escape that `JSON.parse` accepts is a parse error here
  (the input is then "off-shape", the fail-closed answer).

### Platforms

CI runs the tests on Linux, macOS and Windows; the tests of this crate with real processes are unix-only. By platform:
The uid for discovery comes from `id -ru` (unix); the port probe reads `lsof` and `ps` (unix) or PowerShell (Windows).

### Tests

- Goldens: `port_guard.json`, `orphan.json`, `parent_watch.json`, `discovery.json`, `launch.json`. `reaper.json` is
  written by the same `export.ts` and read by `lucid-base/tests/differential/leftover_reaper.rs`.
- Fakes: `Supervisor` start, wait (ready, foreign, down, spawn failure), stop (tree, job and group members, recorded helpers, unknown start times, held lanes, a process list
  that never answers), restart gates.
- Real processes (unix): a crashed engine, a helper started during the stop, a helper without its parent, a helper outside
  the group.
- Real sockets: `http_health` against a loopback server, `pick_free_loopback_port`, `port_accepting`.
- `real_engine_boots_and_stops` boots `bun desktop/dev.ts` on a free port with an isolated data root, sees the
  nonce handshake and a verified stop in about 2.5s (3 runs: 2.49s, 2.62s, 2.48s). It is `#[ignore]` only because
  it needs bun and a `bun install`ed repo, which the Rust workspace CI does not have. Run with
  `LUCID_TEST_BUN=<bun> cargo test -p lucid-shell -- --ignored`. The engine is not reaped before its supervisor lets go of it,
  so `Engineless` leaves it out of every listing once it has exited.

## lucid-shell `os` module: porting notes

Source (read-only spec): `desktop/main.ts`, `desktop/preload.ts`, `desktop/navigation_policy.ts`, `desktop/attention_notifier.ts` (with the parts of `desktop/attention.ts` it uses), `desktop/splash.ts`, plus the pure modules main.ts wires for these behaviors: `desktop/plugins/ports.ts` (`pluginOrigin`), `desktop/admin_window.ts`, `desktop/run_ledger.ts`, `desktop/gpu_watchdog.ts`, `desktop/crash_dumps.ts`.

Golden fixtures: `native/fixtures/lucid-shell/os/gen.ts` imports the TS functions and writes `urls.json` (65 URLs through `externalHttpUrl`, `pluginOrigin`, `adminNavigation` and the app window's open-outside decision), `self_nav.json`, `admin_bounds.json`, `ledger.json`, `gpu.json`, `crash.json` and `attention.json`. Regenerate from the repo root with `bun native/fixtures/lucid-shell/os/gen.ts`. The Rust tests read them with `include_str!`.

### IPC channels

Every channel in `desktop/preload.ts` and every `ipcMain` handler in `desktop/main.ts`.

| Channel | TS | Rust item replacing it |
| --- | --- | --- |
| `lucid:token` (sendSync) | preload.ts:24, main.ts:1126 | not in this unit: lucid-app (the per-launch UI token is the engine/app bridge) |
| `lucid:pickFolder` | preload.ts:26, main.ts:801 | `os::dialogs::FolderPick::from_renderer` + `Dialogs::pick_folder` (`RfdDialogs`) |
| `lucid:pickFile` | preload.ts:28, main.ts:821 | `os::dialogs::FilePick::from_renderer` + `Dialogs::pick_file` |
| `pathForFile` (webUtils, no channel) | preload.ts:31 | not in this unit: lucid-ui (drop target gives the path directly) |
| `lucid:saveTextFile` | preload.ts:33, main.ts:836 | `os::dialogs::save_text_file` |
| `lucid:saveEditedImageAs` | preload.ts:36, main.ts:853 | dialog and copy: `os::dialogs::save_edited_image_as`; the source gate `saveAsSource` (`desktop/ask_lucid_images.ts`) is security policy, not in this unit: owner of the Ask Lucid images (lucid-media) |
| `lucid:credStore` | preload.ts:39, main.ts:951 | not ported: lucid-vault |
| `lucid:credStoreFile` | preload.ts:40, main.ts:1049 | not ported: lucid-vault (its file pick may call `Dialogs::pick_file`) |
| `lucid:credRotate` | preload.ts:41, main.ts:954 | not ported: lucid-vault |
| `lucid:credRotateFile` | preload.ts:42, main.ts:955 | not ported: lucid-vault |
| `lucid:credList` | preload.ts:43, main.ts:968 | not ported: lucid-vault |
| `lucid:credDelete` | preload.ts:44, main.ts:969 | not ported: lucid-vault |
| `lucid:credEncryptionAvailable` (safeStorage) | preload.ts:45, main.ts:971 | not ported: lucid-vault |
| `lucid:kgDeviceStatus` | preload.ts:48, main.ts:1014 | not ported: lucid-vault (device unlock key path) |
| `lucid:kgDeviceEnroll` | preload.ts:49, main.ts:1015 | not ported: lucid-vault |
| `lucid:kgDeviceUnlock` | preload.ts:50, main.ts:1022 | not ported: lucid-vault |
| `lucid:kgDeviceAuto` | preload.ts:51, main.ts:1023 | not ported: lucid-vault |
| `lucid:kgDeviceForget` | preload.ts:52, main.ts:1024 | not ported: lucid-vault |
| `lucid:kgDeviceUnlocked` (main to renderer) | preload.ts:53, main.ts:1044 | not ported: lucid-vault |
| `lucid:capturePreview` | preload.ts:55, main.ts:1074 | not in this unit: lucid-webview (capturePage) |
| `lucid:openExternal` | preload.ts:58, main.ts:1478 | `os::opener::open_external_http` (policy `lucid_base::url_policy::external_http_url` first). The sender check (main window, main frame) belongs to the caller in lucid-app |
| `lucid:openRemoteSpokesAdmin` | preload.ts:60, main.ts:1519 | URL rules: `lucid_base::url_policy::plugin_origin`, `os::url_policy::{admin_navigation, admin_open_action}`; bounds: `os::window_bounds`; the window itself: lucid-app/lucid-webview |
| `lucid:revealPath` | preload.ts:61, main.ts:1554 | `os::opener::reveal_path` |
| `lucid:showInFolder` | preload.ts:63, main.ts:1564 | `os::opener::show_in_folder` |
| `lucid:relaunch` | preload.ts:65, main.ts:1573 | not in this unit: lucid-app (relaunch + quit through endRun) |
| `lucid:engineRestart` | preload.ts:69, main.ts:1543 | not in this unit: `engine` module (ShellEngine) |
| `lucid:gpuInfo` | preload.ts:71, main.ts:1090 | not in this unit: lucid-ui (GPU facts come from the renderer's own context) |
| `lucid:authCallback` (main to renderer) | preload.ts:74, main.ts:198, 783 | `os::deep_link::{AuthUrlInbox, AUTH_CALLBACK_CHANNEL}` |
| `lucid:attentionOpen` (main to renderer) | preload.ts:76, attention_notifier.ts:20 | `os::attention::ATTENTION_OPEN_CHANNEL`; the click callback is `os::notifier::OnClick` |
| `lucid:updateCard`, `lucid:updateNotice` (main to renderer) | preload.ts:79-80 | not ported: lucid-updater |
| `lucid:updateChoice` | preload.ts:81 | not ported: lucid-updater |
| `lucid:checkForUpdates`, `lucid:canCheckForUpdates` | preload.ts:82-83 | not ported: lucid-updater |
| `lucid:win` (minimize, toggleMaximize, close) | preload.ts:85-87, main.ts:1579 | not in this unit: lucid-app/lucid-ui (window controls) |
| `__LUCID_MARKET__`, `setZoom`, `isElectron` (no channel) | preload.ts:19-25 | not in this unit: lucid-ui |

### app and BrowserWindow behavior

| TS behavior | TS | Rust item |
| --- | --- | --- |
| `externalHttpUrl` | navigation_policy.ts:8 | `lucid_base::url_policy::external_http_url` |
| `openExternalHttp` (fail-closed, never throws) | navigation_policy.ts:19 | `os::opener::open_external_http` |
| `pluginSelfNavigation` | navigation_policy.ts:26 | `lucid_base::url_policy::plugin_self_navigation` |
| `pluginOrigin` | plugins/ports.ts:12 | `lucid_base::url_policy::plugin_origin` |
| `installAppNavigation`: `setWindowOpenHandler` | navigation_policy.ts:49 | `AppNavigation::window_open` (always deny) |
| `will-navigate` (always prevented) | navigation_policy.ts:55 | `AppNavigation::will_navigate` |
| `will-frame-navigate` | navigation_policy.ts:63 | `AppNavigation::frame_navigation_allowed` |
| `will-redirect` | navigation_policy.ts:67 | `AppNavigation::redirect_allowed` |
| `dom-ready`, `did-finish-load`, `did-fail-load` startup retry (cap 30, 1 s) | navigation_policy.ts:73-84 | `AppNavigation::{loaded, load_failed, retry_due}` |
| app window navigation install | main.ts:780 | caller in lucid-app builds `AppNavigation::new(app_url)` |
| admin window `adminNavigation`, `adminOpenAction`, `adminBounds` | admin_window.ts:28-73, main.ts:1490-1538 | `os::url_policy::{admin_navigation, admin_open_action}`, `os::window_bounds::admin_bounds` |
| admin bounds save on resized, moved, close (not minimized, maximized, full screen) | main.ts:1505-1511 | `os::window_bounds::save_admin_bounds` |
| main window size 1320x860, min 940x600, frameless | main.ts:720 | not in this unit: lucid-app. The TS app never persists the main window's bounds, so nothing is ported for it |
| `lucid://` scheme claim, default port only, dev vs packaged argv | main.ts:1591-1597 | `os::deep_link::{claims_protocol, register_protocol_client}`: the identity port is compared as a JS number (NaN never claims); the dev branch's `resolve(argv[1])` is the `dev_script` argument on Windows (Linux registers the `.desktop` file, macOS uses `Info.plist`) |
| `firstAuthUrl` (cold launch argv and second-instance argv) | main.ts:194, 1598, 1623 | `os::deep_link::first_auth_url`, `AuthUrlInbox::from_argv` |
| `forwardAuthUrl` + pending flush on `did-finish-load` | main.ts:195-200, 783 | `AuthUrlInbox::{forward, take_on_load}` |
| `open-url` (macOS) | main.ts:1625 | `AuthUrlInbox::forward` (caller wires the macOS event) |
| `requestSingleInstanceLock`, quit when not won | main.ts:1599-1601 | `os::single_instance::acquire` (`Instance::Secondary` means quit) |
| `second-instance`: restore, focus or reopen the window, forward the deep link | main.ts:1618-1624 | `InstanceLock::listen` delivers argv; window restore/reopen is lucid-app |
| run ledger read before overwrite, `freshLedger` on lock | main.ts:1606-1609 | `os::run_ledger::{assess_previous_run, read_ledger_text, RunLedger::fresh, write_ledger}` |
| `saveRunLedger`, `markRunClean` | main.ts:222-231 | `write_ledger` + `RunLedger::mark_clean` |
| ledger port update on a port roll | main.ts:706 | `RunLedger` field `port` (caller rewrites) |
| ledger engine record | main.ts:259+ | `RunLedger::with_engine` with `lucid_base::run_ledger::EngineRecord` |
| clean marking on `session-end`, `powerMonitor` shutdown, deliberate exits | main.ts:789, 1681, 1684, 1720 | caller in lucid-app calls `mark_clean` + `write_ledger` |
| `will-quit` defers until `endRun` | main.ts:1613-1617 | not in this unit: `engine` module (endRun) |
| crash dump folder, prune, `main-pids`, `crashReporter.start` | main.ts:130-150 | `os::crash_dumps::{crash_dump_dir_for, prepare_crash_dump_dir, prune_crash_dumps, plan_dump_prune, is_main_process_dump, next_main_pids}`. No crash reporter exists in the Rust shell yet; starting one is not in this unit |
| `werLocalDumps` registry values | crash_dumps.ts:113 | not in this unit: the Windows installer (lucid-updater packaging) |
| GPU watchdog: flag file at launch, `child-process-gone`, relaunch | main.ts:469-497 | `os::gpu_watchdog::{gpu_sandbox_off, decide_gpu_action, gpu_death_log_line, gpu_flag_path, gpu_flag_text, relaunch_args}`. Event source and the relaunch: lucid-webview / lucid-app |
| renderer watchdog (`render-process-gone`, reload) | main.ts:738-765 | not in this unit: `engine` module (renderer_watchdog) / lucid-webview |
| attention poll every 2 s, `tick`, held notifications, click opens the lane | main.ts:1456-1472, attention_notifier.ts:58-96 | `os::attention::{AttentionTracker::tick, ATTENTION_POLL_MS}`, `os::notifier::{Notifier, SystemNotifier}`. The poll loop and the window restore/focus on click: lucid-app |
| `parseAttentionPrefs`, `wantsOsNotification`, `attentionText` | attention.ts:120, 136, 152 | `os::attention::{AttentionPrefs::parse, wants_os_notification, attention_text}` |
| splash window (`createSplash`, `setSplashStatus`) | splash.ts:53, 64; main.ts:1640-1642 | not in this unit: lucid-ui (a window) |
| spell-check context menu | main.ts:767-776 | not in this unit: lucid-webview |
| `window-all-closed`, `activate`, `closed` quits the app | main.ts:790-798, 1780-1783 | not in this unit: lucid-app |
| startup dialogs (`showMessageBox`, `showErrorBox`, clipboard copy) | main.ts:648, 1659, 1708, 1761 | not in this unit: `engine` module / lucid-app (they report engine failures) |
| per-port userData, `ignore-connections-limit`, Windows `Local State` seed | main.ts:113-175 | not in this unit: lucid-app (Chromium-specific switches have no Rust equivalent); the seed belongs to lucid-vault |

### Quirks kept

- `external_http_url` refuses any character up to U+0020, U+007F and backslash before parsing, so a URL with a trailing tab or an inner space is refused rather than cleaned. A non-ASCII space such as U+00A0 is not in that set and gets percent-encoded (fixture `urls.json`).
- `external_http_url` checks the raw text starts with `http://` or `https://` (any case), so `http:example.com`, which `new URL` would accept, is refused.
- `plugin_origin` reads a default port as 0 (`Number("")`), so `http://localhost/` is never a plugin origin; `http://localhost:047200/` is (the parser normalizes the port).
- `admin_navigation` sends only https elsewhere to the system browser; a plain http page elsewhere is denied, not opened.
- `AppNavigation::will_navigate` prevents every navigation, same-origin included, and opens outside only when the app's main frame started it.
- Attention: an item whose `kind` is an inherited object key (`toString`) is dropped, as `KINDS[i.kind] !== true` does.
- Attention: `seen` takes the highest seq of the reply even when the reply is shown nowhere (unsupported OS), so a later supported tick does not replay it.
- Run ledger: a missing `engine` key voids the whole ledger (TS `parseEngine(undefined)` returns undefined), while `engine: null` is valid.
- Run ledger: its own file, `run-state-native.json`. Electron keeps `run-state.json`. Both apps may run at the same time, and with one file each would stop the engine of the other as a leftover. A crashed Electron run is therefore cleaned up by Electron, not by this app. An engine whose recorded main process still runs is never stopped.
- Run ledger: two keys of its own, written only when not empty: `earlierEngines` (engines not known to be gone) and `children` (helpers when last seen). A run never writes over the ledger of a main process that still runs; it takes the file over once that one is gone.
- Run ledger: on Linux also `mainStartTicks` and, in each engine record, `startTicks`: the start in clock ticks since boot, with the boot they count from in `bootId`. On the same boot they decide whether a process is the recorded one; without them, or on another boot, the start times do (`start_ticks_read_back_on_the_same_boot_only`, `main_is_running_only_for_the_recorded_process`).
- Run ledger: `appVersion` that is not a string reads back as "" instead of voiding the ledger.
- `show_in_folder` returns true once asked, even when the file manager fails, as Electron's `showItemInFolder` reports nothing.
- `admin_bounds` accepts a position only when the title bar lands on a screen, using `x + width > s.x + 40`, `x < s.x + s.width - 40`, `y >= s.y`, `y < s.y + s.height - 40` (all fixture-checked at each edge).
- GPU `format_exit_code` renders 65536 and above (and negatives) as unsigned hex, so a large non-NTSTATUS code also shows as hex.

### Deliberate differences

- Run ledger pids must fit `u32` (TS accepts any positive integer); an OS pid always does.
- Stricter than the original: dialog filters from the renderer drop malformed entries.
- Dialog `buttonLabel` is parsed but not shown: `rfd` has no accept-label option. No parent window is set.
- `crash_dump_dir_for` on `win32` collapses separators but does not resolve `.` or `..` segments, unlike `path.win32.join`; real userData and LOCALAPPDATA paths carry none.
- `is_dump` uses the file extension, so a file named exactly `.dmp` is not a dump (TS: it is).
- `save_text_file` error text is Rust's `io::Error` message, not Node's; both are cut to 200 characters.
- Single instance: see the module docs. Unix socket `<userData>/lucid-instance.sock` instead of Chromium's `SingletonLock`; a stale socket is replaced, and two launches racing on a stale socket can both win. Only argv is forwarded (no working directory or additional data). When the holder accepts the connection but the handoff write fails, the launch still quits as a second instance, as Electron does. On Windows the loopback port file `<userData>/lucid-instance.port` holds `<port>\n<cookie>` (32 random bytes, hex, from `engine::launch_keys::Token`); a second instance sends the cookie first and the holder drops any connection whose cookie does not match (constant-time compare), so another local user cannot inject a forged `lucid://auth` argv. The Unix socket relies on the userData directory's permissions instead.
- Notifications: Linux uses `notify-send --wait --action=default=Open` on a thread per notification instead of libnotify through Chromium; a click is the default action.

### Tests

`cargo test -p lucid-shell os::` covers each TS test case (named in a comment above each Rust test) plus the golden fixtures. TS test files mirrored: `navigation_policy.test.ts`, `attention_notifier.test.ts`, `admin_window.test.ts`, `run_ledger.test.ts`, `gpu_watchdog.test.ts`, `crash_dumps.test.ts` (WER installer cases excepted, not in this unit).

### Platform code

CI runs the tests on Linux, macOS and Windows. These pieces differ by platform:

- `os::opener::SystemOpener` (macOS `open` / `open -R`; Windows `rundll32 url.dll,FileProtocolHandler` and `explorer /select,`).
- `os::notifier::SystemNotifier` (macOS `osascript`, no click; Windows reports unsupported, so no OS notifications there yet).
- `os::single_instance::acquire` on Windows (exclusive lock file plus loopback TCP port file with a cookie; the cookie check itself is tested on Linux). macOS uses the Unix socket path.
- `os::deep_link::register_protocol_client` on Windows (`reg add` under `HKCU\Software\Classes`; the command string is tested on Linux) and macOS (no-op; the bundle's `Info.plist` declares the scheme).
- `os::dialogs::RfdDialogs` on all platforms needs a desktop session (XDG portal on Linux); only its option mapping is unit-tested.
