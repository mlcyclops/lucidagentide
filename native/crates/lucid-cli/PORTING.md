# lucid-cli

The terminal program `lucid` (ADR-R012): a port of `harness/launcher/lucid_acp.ts`, one slice at a time. What is not
ported yet runs the TypeScript launcher on Bun (`src/delegate.rs`), so the program has every mode from the first slice
on.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`main`: which mode an argv is, the help text, `hub`, the usage line of `agent-firewall`, the `stats` branch; `assets`, `resolveOmp`, `launcherBun`) | `7e72cde79fb33372efc7a622e15dc04a3100df96` | `2aa3af25`, then the two renames of the arguments slice |
| `desktop/omp_bin.ts` (`bunIsolation`, `bunFlags`: the flags, not the folder they name) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `2aa3af25` |
| `harness/launcher/lucid_acp.ts` (`APPENDED_POLICY`, `buildAcpArgs`, `buildRpcArgs`, `buildTuiArgs`, the refusal of an extension option, `tuiAttended`: `src/argv.rs`, `src/policy.rs`) | `7e72cde79fb33372efc7a622e15dc04a3100df96` | `fd19459c`, with the two renames |
| `harness/launcher/omp_start.ts` (`sessionArgs` and the five session kinds: `src/session_args.rs`) | `626e58a8f1798afd7cbfc9a8fd9cd186fd7ad8e0` | `fd19459c` |
| `harness/launcher/tui_attach.ts` (`takeLauncherFlag`, `tuiEngineWanted`: `src/argv.rs`; the rest comes with the engine slice) | `11545444f613ba426b95ceb2f922b7d1e8b9265b` | `fd19459c`, with the rename |
| `desktop/master_extensions.ts` (`MASTER_APPENDED_POLICY`, `MASTER_ENGINE_ENV`, `cliMasterSession` and its three lists: `src/policy.rs`) | `6e3c06b7271f80f7fdbda157e75a14c815d28a87` | `fd19459c`, with the rename |
| `harness/omp/protection_refusal.ts` (`REPAIR`, the labels, `partLabel`, `protectionRefusal`: `src/refusal.rs`) | `7ad4ad693257976771a844e27f2934cc249a7670` | `fd19459c` |
| `harness/prompt/assembler.ts` (the eight policy texts, copied to `policy/appended.txt` and `policy/master.txt`) | `4c416b7022e6913ff53d6f336dde1c3b9b6d4140` | `fd19459c` |
| `harness/launcher/lucid_acp.ts` (`userDataDir`, `scannerPythonCandidates`, `resolveScannerEnv`, `probeScanner`, `preflight`, the `check` branch of `main`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `fd19459c` |
| `harness/security/scanner_client.ts` (`chooseSidecarDir`, `resolveSidecarDir`, `resolvePython`, `scannerSpawnSpec`, and of `ScannerClient` what one `start`, `scan`, `stop` does) | `fb9c0d3b5deac26fa1c5ff101ff6700483a078b9` | `fd19459c` |
| `harness/omp/protection_refusal.ts` (the one sentence for a missing security gate) | `7ad4ad693257976771a844e27f2934cc249a7670` | `fd19459c` |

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
- Arguments (`src/argv.rs`, `src/session_args.rs`): the builders take the check that a file is on disk as an
  argument, where the TypeScript's `buildAcpArgs` and `buildTuiArgs` always ask the disk. A refusal is a
  `SessionRefusal` value where the TypeScript throws. The refusal of an extension option is two functions: the flag
  that is named, and the sentence without the program's prefix, which the slice that runs the session prints.
- Stricter than the TypeScript, in three kinds of case (`tests/looser.rs` counts them):
  - Where the options end (`options_end`): a `--` does not end them when the argument before it is an option that
    may take it as its value (`--model -- -e x`). An option counts as one that may unless it holds its value
    (`--model=x`) or is one of omp's options without a value (the list `NO_VALUE`, from the option tables of omp
    19.6.0, `src/cli/flag-tables.ts`). An extension option before that end is refused.
  - A `--config` of the user where the end of the options is not certain (`settings_end_uncertain`: a `--` follows
    an option that may take it, the last argument is such an option, or an argument starts with `--=`) starts no
    session, exit code 2 (`SessionRefusal::exit_code`, which the slice that runs the session has to use). Otherwise
    LUCID's session settings follow the user's options once more, as in the TypeScript.
  - `build_rpc_args` takes `--mode rpc` and `--mode rpc --resume <id>`, which is what omp's panel host passes, and
    refuses every other argument list.
  `lucid`'s own flags (`--attended`, `--no-engine`) are still taken only before the first `--`, as in the TypeScript.
- `attended` and `engine_wanted` read their variable with JavaScript's `trim`. The off switch of the attach is read
  under the name the TypeScript launcher reads; its new name (ADR-R012 point 10) comes with the engine slice.
- `cli_master_session` gives the reason an extension is left out as a value (`Omitted`), not as a sentence: nothing
  prints it. The list `NEVER_IN_A_TERMINAL` is the keys of the TypeScript's table of exclusions.
- `refusal.rs` has no `refusalIn`, `leftOutLine` and `extensionLeftOut`: they read what omp reports while it runs,
  which the engine does and this program does not.
- The policy texts are files (`policy/appended.txt`, `policy/master.txt`) that `export.ts` writes from the TypeScript
  constants. A test reads the template literals out of `harness/prompt/assembler.ts` and fails when a file differs.

## Tests

From `harness/launcher/lucid_acp.test.ts`: the help flags, the default to the session, `acp`, the relay host and
`--mode rpc`, `hub`, `assets`, `resolveOmp` (in `src/cli.rs` and `src/repo.rs`). The TypeScript tests pass runners
in and check which one ran; here `cli::mode` returns the mode. `tests/lucid.rs` runs the built program against
`tests/fake_bun.sh`: arguments, environment, working folder, exit code, the two signals, and the refusal without Bun.

The arguments slice (`src/argv.rs`, `src/session_args.rs`, `src/policy.rs`, `src/refusal.rs`): the cases of
`harness/launcher/lucid_acp.test.ts` for `buildAcpArgs`, `--isolate`, `APPENDED_POLICY`, `buildRpcArgs`,
`buildTuiArgs` (theme, welcome, the user's own `--config`, the browser approval), the attended flag and the flags
after `--`; `harness/launcher/omp_start.test.ts` (`sessionArgs`); `desktop/master_extensions.test.ts` and
`desktop/master_extensions_parity.test.ts`; `harness/launcher/tui_cache_bytes.test.ts`, where the settings files are
read by their keys and not merged. `tests/args.rs` compares, for the session without an engine, attached to an engine
without a window and with one, with the user's own `--config`, `acp`, `acp --isolate` and `--mode rpc`, the whole
argument list with `native/fixtures/lucid-cli/argv.json`, the refusal words with `refusal.json`, the policy texts,
the lists of `desktop/master_extensions.ts` and the session kinds, lists and file order of
`harness/launcher/omp_start.ts` with the TypeScript sources of the checkout.

`tests/looser.rs` puts the inputs of `native/fixtures/lucid-cli/looser.json` (the user's arguments with extension
options in every spelling and place, `--config`, `--`, the panel's arguments, `lucid`'s own flags with their
variables, every kind of session with files missing, every kind of engine) through the Rust rules and compares with
what the TypeScript decided for them. A case where Rust starts what the TypeScript refuses, or hands omp other
arguments, is counted as looser and fails the test. The kinds where Rust is stricter are a list in the test, and a
kind that is not in it fails the test as well. `looser.json` also holds, for each of the user's
argument lists, what omp's own profile step and option parser read out of every argument list the Rust rule may
build from it (the user's arguments as they are, or with LUCID's settings once more before one of them): the test
judges the arguments Rust did build by that reading. The file also holds omp's list of options without a value: `NO_VALUE` has to be that list, so a newer omp with
other options fails the test once `export.ts` has run.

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
