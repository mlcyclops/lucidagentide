# lucid-cli

The terminal program `lucid` (ADR-R012): a port of `harness/launcher/lucid_acp.ts`, one slice at a time. What is not
ported yet runs the TypeScript launcher on Bun (`src/delegate.rs`), so the program has every mode from the first slice
on.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`main`: which mode an argv is, the help text, `hub`, the usage line of `agent-firewall`, the `stats` branch; `assets`, `resolveOmp`, `launcherBun`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `2aa3af25` |
| `desktop/omp_bin.ts` (`bunIsolation`, `bunFlags`: the flags, not the folder they name) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `2aa3af25` |
| `harness/launcher/lucid_acp.ts` (`userDataDir`, `scannerPythonCandidates`, `resolveScannerEnv`, `probeScanner`, `preflight`, the `check` branch of `main`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `fd19459c` |
| `harness/security/scanner_client.ts` (`chooseSidecarDir`, `resolveSidecarDir`, `resolvePython`, `scannerSpawnSpec`, and of `ScannerClient` what one `start`, `scan`, `stop` does) | `fb9c0d3b5deac26fa1c5ff101ff6700483a078b9` | `fd19459c` |
| `harness/omp/protection_refusal.ts` (the one sentence for a missing security gate) | `7ad4ad693257976771a844e27f2934cc249a7670` | `fd19459c` |
| `harness/launcher/tui_attach.ts` (`parseReply`, `spawnHeadless`, `attachEngine` with its detach; of `tuiEngineWanted` the variable) | `cd3026564d4c2f6c7610ae15eb9c92f748181ab6` | `fd19459c` |
| `harness/launcher/job_cli.ts` (all of it) | `c6b0e268c52031341ad1a62a1703e6c508ef60e9` | `fd19459c` |
| `harness/launcher/herd_cli.ts` (`herdDataRoot`, `IDE_USER_DATA`) | `0d7443bbc56775efaa600cbdbc19261575af4e1d` | `fd19459c` |
| `harness/launcher/hub_tui.ts` (`findEngine`, and of `attachOrSpawnEngine` the start and the wait) | `860afb82cc4ab5e88ae545d5361faa84012d551b` | `fd19459c` |
| `desktop/scheduled_jobs.ts` (`storeFile`, and of `loadJobs` what finds one job's `wakeNonce`) | `70ce22e6fce5cb1e2e85f9024d400ced06878cec` | `fd19459c` |

Sources that a module header names and that this crate does not port:

| TypeScript source | |
|---|---|
| `desktop/repo_root.ts` | not ported here: `src/repo.rs` calls `lucid_base::repo_root` |
| `desktop/exe_path.ts` | not ported here: `src/repo.rs` calls `lucid_base::exe_path` |

`tools/session_metrics.ts` lies under `tools/`, which `tools/port_drift.ts` does not read. `src/stats.rs` calls its
port in `lucid_features::session_metrics`; that crate's `PORTING.md` holds the blob.

## Modes

| Mode | Where it runs |
|---|---|
| `-h`, `--help`, `help` | here (`src/cli.rs`): the usage on stderr, exit 0 |
| `hub` | here: one line on stderr, exit 2 |
| `agent-firewall` without `--conn <id>` | here: the usage line on stderr, exit 2 |
| `stats [--json] [--budgets] [--session <file>]` | here (`src/stats.rs`) |
| bare `lucid`, `session`, `acp`, `--mode rpc`, `check`, `job`, `herd`, `kb`, `agent-firewall --conn <id>`, `browser-relay native-host` | the TypeScript launcher on Bun (`src/delegate.rs`) |

The help text, and what `stats` prints for one session, are compared with files the TypeScript wrote:
`native/fixtures/lucid-cli/`, made again with `bun native/fixtures/lucid-cli/export.ts`.

## Deviations from the TypeScript

- The session in a terminal is `lucid` or `lucid session`. The TypeScript launcher's word for the explicit spelling
  is still accepted and is what the launcher is handed, but the help text does not show it: four lines of the help
  (the usage line, `(default)`, `session`, `Fail-closed`) differ from the TypeScript's, and a test holds the rest
  equal.
- Bun: `LUCID_BUN_BIN`, else `<repo>/../runtimes/bun`, else the `bun` in an absolute folder of PATH. The TypeScript's
  last choice is the Bun it runs on, which this program does not have. Without a Bun a mode that is not ported
  refuses with one line and exit 1. A `LUCID_BUN_BIN` that is not an absolute path refuses too.
- The Bun flags of the TypeScript launcher's start name `harness/omp/empty_bunfig.toml` and
  `harness/omp/empty_tsconfig.json`, the files `harness/omp/omp_bun` names, where `bunFlags` names the two files of
  LUCID's start folder. The start folder (`desktop/start_folder.ts`) comes with the slice that ports the start of omp.
- The TypeScript launcher is started without `BUN_OPTIONS`, as `startEnv` of `desktop/start_folder.ts` starts every
  program of LUCID's.
- While the child runs, SIGTERM and SIGHUP are passed on to it, and SIGINT is left to the terminal, which sends it
  to the child as well. A child that a signal ended gives exit code 128 plus the signal.
- `stats`: the numbers print as `JSON.stringify` prints them (`121984`, not `121984.0`). The home folder and the
  working folder are arguments of `stats::render`. What `lucid_features::session_metrics` does differently is in that
  crate's `PORTING.md`.
- `assets` and `resolve_omp` take the repo and the home folder as arguments. `resolve_omp` has no caller yet: the
  slices that start omp call it.
- Not ported in this slice: `userDataDir` (the scanner's Python lookup needs it, with the preflight).

## Tests

From `harness/launcher/lucid_acp.test.ts`: the help flags, the default to the session, `acp`, the relay host and
`--mode rpc`, `hub`, `assets`, `resolveOmp` (in `src/cli.rs` and `src/repo.rs`). The TypeScript tests pass runners
in and check which one ran; here `cli::mode` returns the mode. `tests/lucid.rs` runs the built program against
`tests/fake_bun.sh`: arguments, environment, working folder, exit code, the two signals, and the refusal without Bun.

## The check before a start (`src/preflight.rs`, `src/scanner_probe.rs`)

`preflight::check` is `lucid check`, and `preflight::preflight` is what `session`, `acp` and `--mode rpc` ask before
they start omp. Neither has a caller in `src/cli.rs` yet: those modes still run the TypeScript launcher.

The probe starts the Python sidecar (`scanner-sidecar/server.py`), the one the gate inside omp asks, and not
`native/lucid-scanner` (ADR-R012 point 6).

Deviations from the TypeScript:

- `resolve_scanner_env`, `probe_scanner` and `check` take the environment, the repo and the home folder as
  arguments; nothing is written to the process environment. The caller hands the changed map to the omp child.
- `preflight` takes the probe as a closure and returns the reason as an `Err`. For a missing gate the reason is one
  fixed sentence, the TypeScript's for `security_extension.ts`; the TypeScript builds it from the file's name, which
  is always that one. A test reads the pieces of the sentence out of `harness/omp/protection_refusal.ts`.
- One probe is one start, one request (id `s1`) and one kill. The client's respawn, backoff, exit reports and the
  Rust scanner beside it (`LUCID_SCANNER_BESIDE`) are for a client that lives on, and are not here.
- The sidecar's stderr goes nowhere; the TypeScript keeps its tail for an exit report the probe never reads.
- A sidecar that is gone before the request is written: the reason is always how it ended
  (`scanner sidecar unavailable: exited code=3 signal=null`). The TypeScript gives that or `pipe error: ...`,
  whichever event comes first.
- The output ends and the sidecar lives on: the probe waits for its exit until the time is up, then
  `scan timeout after 4000ms`, as the TypeScript does.
- A line over 1 MiB is passed over like a line that is not JSON. The TypeScript has no limit.
- A line that `JSON.parse` takes and `serde_json` does not (a lone surrogate escape, nesting over 128) is passed
  over, so the probe refuses with the timeout where the TypeScript would read the answer.
- The signal in `exited code=null signal=<name>` has Node's name for the numbers Linux and macOS share (HUP, INT,
  QUIT, ILL, TRAP, ABRT, FPE, KILL, SEGV, PIPE, ALRM, TERM) and `SIG<number>` for any other.
- `String(error)` of an `error` that is a number with a fraction or an exponent prints as `serde_json` prints it.

Tests:

- `harness/launcher/lucid_acp.test.ts`: the four `resolveScannerEnv` cases and the three `preflight` cases
  (`src/preflight.rs`), plus the whole lookup order as one list.
- `harness/security/scanner_client.test.ts`: the four `chooseSidecarDir` cases, with the notes compared in full;
  the stale `LUCID_SCANNER_DIR` and the no-folder cases run against a started sidecar in `tests/preflight.rs`.
  `harness/security/scanner_process.test.ts`: the three `scannerSpawnSpec` cases (`src/scanner_probe.rs`).
- `tests/preflight.rs` starts sidecars. `tests/fake_sidecar.sh` stands in for Python and answers as `SCANNER_FAKE`
  says: a good answer, an `error`, a malformed answer, an exit before or after the request, a kill, no answer,
  garbage, an answer for another id. `native/fixtures/lucid-cli/check.json` holds what the TypeScript launcher's
  `lucid check` prints and returns for the same fake, and `check` is compared with it, the 4000 ms refusal included.
  One test runs `scanner-sidecar/server.py` on the checkout's Python, or `python3` of PATH, and prints why it is
  skipped when there is none.

## The engine (`src/attach.rs`, `src/job.rs`, `src/data_root.rs`, `src/loopback.rs`)

`attach::attach_here` is what a session calls after its preflight, and `job::run_here` is `lucid job`. Neither has a
caller in `src/cli.rs` yet: the session and `job` still run the TypeScript launcher. The discovery file, its health
check and the engine's command line are `lucid_models::engine_discovery` and `lucid_models::engine_launch`.

HTTP is `src/loopback.rs`: one HTTP/1.0 request to `127.0.0.1` over `std::net`, with one deadline for the whole
exchange and a size cap, as `lucid_models::engine_discovery` asks `/api/health`. Both read the reply with
`engine_discovery::parse_http_reply`, a narrower reader than Bun's `fetch`. No dependency was added for it.

Names (ADR-R012 point 10), both ends in the same change:

- The route is `/api/cli/attach`. The program posts there first and asks `/api/tui/attach` when an engine answers 404;
  the detach goes to the path that answered. `desktop/dev.ts` answers both paths with the same checks.
- `LUCID_CLI_ENGINE` turns the attach off; `LUCID_TUI_ENGINE` is read too (`attach::engine_off`).
- A headless engine the program starts gets `LUCID_CLI_SPAWNED=1` and `LUCID_TUI_SPAWNED=1`; `desktop/dev.ts` reads
  either.
- The engine names a client `cli-<random>`. `desktop/tui_attach.ts` and its two test files are `cli_attach*.ts`, and
  `TuiClients`, `tuiAttachRequestOk`, `TUI_DROPPED_ENV`, `TUI_CLIENT_PREFIX` and the `Tui*` types are `Cli*`.
- Left as they are: the audit event names `tui_attach`, `tui_detach`, `tui_reaped` (records already written carry
  them), and the prefix `[lucid tui]` of the three lines, which ADR-R012 gives to the change that joins the modes
  (`attach::PREFIX`).

Deviations from the TypeScript:

- `attach_engine` returns what the engine can do (`Capabilities`), not the list of extensions: the list is
  `cliMasterSession`, which lies with the session arguments. The caller joins the two.
- `engine_off` reads the variable only. The `--no-engine` flag is taken out of the arguments where the other
  launcher flags are.
- No Bun and no `bin/lucid-engine`: no engine is started, and the line says so. The TypeScript falls back to the
  Bun it runs on; this program has none and never starts itself as the engine (ADR-R012 point 7). Bun is
  `repo::launcher_bun` (`LUCID_BUN_BIN`, the bundled one, PATH), where the TypeScript's `herdBun` has no
  `LUCID_BUN_BIN`.
- Installed or checkout: the TypeScript tells by its module folder (a compiled program has a virtual one). Here the
  program is installed when it lies in `<repo>/bin`, links resolved.
- A reply's variables are taken only when the attach route sends them (`attach::REPLY_NAMES`). Another `LUCID_*`
  name is left out and the rest of the reply is used; the TypeScript takes every `LUCID_*` name. `tests/engine.rs`
  reads `desktop/cli_attach.ts`, `desktop/master_extensions.ts` and the two channel constants and fails when the list
  differs from what they send.
- A discovery file whose process number is dead is never trusted on the health answer. The file is removed only when
  the answer is wrong too.
- A `LUCID_DATA_ROOT`, app data variable (`XDG_CONFIG_HOME` on Linux, `APPDATA` on Windows) or home folder without a
  full path (`data_root::relative_value`): no folder stands in for the one it names, `job wake` starts no engine, and a
  session that finds no running engine in the folders with a full path starts none and says so in one line. The
  TypeScript reads the relative path from the working folder.
- A headless engine for a session is started without `BUN_OPTIONS`.
- `job wake` keeps a started engine up for at most 24 hours and five minutes from when it starts to watch it,
  whatever caps and job ids the engine names.
- A reply of the engine is read only when it is HTTP/1.0 or 1.1 with a status from 200, one space before it, lines
  that end in CR LF, at most 100 headers in at most 16 KiB, no `Transfer-Encoding`, no `Content-Encoding` but
  `identity`, and `Content-Length` at most once. `fetch` also takes other 1.x versions, a 1xx before the reply, bare
  LF, chunked and longer heads.
- A redirect is not followed. `job wake` counts no 3xx answer as woken (exit code 1).
- `data_root::discovery_files` lists the regular files `engine-discovery-*.json` of the searched and the default
  folders, and the `.json.tmp-*` copies a cut-off write leaves, for a sandbox to hide.
- Capabilities that are a list and not an object make the reply malformed. The TypeScript takes a list as "nothing
  is on".
- A reply that is not JSON: `attach failed: the engine's reply is not JSON`. The TypeScript's line carries the
  message of its JSON parser.
- A failed request carries the message of the system's error, where the TypeScript's carries Bun's.
- A started engine that a signal ended: `the headless engine exited (by a signal)`. The TypeScript keeps waiting
  until the 45 seconds are over, since it sees no exit code.
- A header value with a line break is not sent (`loopback::send`).
- Ending a started engine is SIGTERM on Linux and macOS, as Bun's `kill()`. A process that has already ended is not
  signalled.
- `job wake`: an engine that does not answer the wake gives one JSON line (`{"ok":false,"error":"the engine did not
  answer: ..."}`) and exit code 1, and a started engine is stopped. In the TypeScript the error leaves `main`.
- `job wake`: each request has a deadline of five minutes (Bun's own for `fetch`), the shutdown one of ten seconds.
- `job wake`: the engine's answer is printed as `serde_json` prints it, in the engine's key order. A number with a
  fraction or an exponent can differ from `JSON.stringify`.
- `job wake`: the engine it starts gets the environment without `BUN_OPTIONS`. The TypeScript's `startEnv` also
  names the user's own `PI_SHELL_PREFIX`, `CLAUDE_CODE_SHELL_PREFIX` and `PI_CONFIG_FILES` from his env files; that
  lookup lies with the start folder, and the engine does it itself when it starts omp.
- `wake_nonce` reads the one job's nonce and does not build the job list. A job the engine would not take (no
  `name`, `prompt`, `cron` or `target.cwd`) has no nonce here either.
- The clock and the sleep of `job::run` are arguments, as in the TypeScript; the time is a number of milliseconds.

Tests:

- `harness/launcher/tui_attach.test.ts` A7 (headless, with a window, refused, 404 from an engine without the route,
  no second engine after another refusal) in `tests/engine.rs`; A5's variable in `src/attach.rs`. A5's and A6's
  `runTui` cases belong to the change that joins the modes.
- `harness/launcher/job_cli.test.ts` and `job_cli_accept.test.ts`: the engine's command line and its environment
  (`src/job.rs`), the folders (`src/data_root.rs`), the two keep-alive cases, the acceptance case and the two
  shutdown cases (`tests/engine.rs`). The `publishTokenDiscovery` case is the engine's.
- `harness/launcher/herd_cli.test.ts`: the three data root cases (`src/data_root.rs`).
- `desktop/cli_attach_route.test.ts`: the wire shape. `tests/engine.rs` checks the path, the token header, that no
  header a browser sends goes out, the body, and the detach; the TypeScript test gained a case for the earlier path.
- `tests/engine.rs` runs a small engine on a loopback port inside the test, and shell scripts as the started
  engine. It needs no network beyond `127.0.0.1`.
- `native/fixtures/lucid-cli/engine.json` holds what the TypeScript gives for 38 attach replies, 18 sets of data
  folders, 11 wakes, 10 argument lists and 45 raw replies (byte for byte, recorded from `fetch` over a socket). Four tests put the same cases through this crate and count the cases in
  which it allows what the TypeScript refuses (a reply taken, a variable handed on, a window seen, an engine rooted,
  a wake counted as woken): the count has to be 0. A case this crate refuses and the TypeScript allows has to be
  named in the test: in the attach replies a variable the route does not send and capabilities that are a list, in
  the data folders a value without a full path, and in the raw replies the narrower reader and the redirect that is
  not followed.
