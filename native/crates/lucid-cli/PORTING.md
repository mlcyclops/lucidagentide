# lucid-cli

The terminal program `lucid` (ADR-R012): a port of `harness/launcher/lucid_acp.ts`, one slice at a time. A mode that
is not ported runs the TypeScript launcher on Bun (`src/delegate.rs`), so the program has every mode.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`main`: which mode an argv is, the help text, `hub`, the usage line of `agent-firewall`, the `stats` branch; `assets`, `resolveOmp`, `launcherBun`) | `fcbd63d53eedec29d0dbbce0e95beb230bb72ebf` | `2aa3af25`, then the two renames of the arguments slice |
| `desktop/omp_bin.ts` (`bunIsolation`, `bunFlags`: the flags, not the folder they name) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `2aa3af25` |
| `harness/launcher/lucid_acp.ts` (`APPENDED_POLICY`, `buildAcpArgs`, `buildRpcArgs`, `buildTuiArgs`, the refusal of an extension option, `tuiAttended`: `src/argv.rs`, `src/policy.rs`) | `fcbd63d53eedec29d0dbbce0e95beb230bb72ebf` | `fd19459c`, with the two renames |
| `harness/launcher/omp_start.ts` (`sessionArgs` and the five session kinds: `src/session_args.rs`) | `626e58a8f1798afd7cbfc9a8fd9cd186fd7ad8e0` | `fd19459c` |
| `harness/launcher/tui_attach.ts` (`takeLauncherFlag`, `tuiEngineWanted`: `src/argv.rs`) | `11545444f613ba426b95ceb2f922b7d1e8b9265b` | `fd19459c`, with the rename |
| `desktop/master_extensions.ts` (`MASTER_APPENDED_POLICY`, `MASTER_ENGINE_ENV`, `cliMasterSession` and its three lists: `src/policy.rs`) | `d7053df6b7c9569d2f6c793b3d3c5747819d970c` | `fd19459c`, with the rename |
| `harness/omp/protection_refusal.ts` (`REPAIR`, the labels, `partLabel`, `protectionRefusal`: `src/refusal.rs`) | `7ad4ad693257976771a844e27f2934cc249a7670` | `fd19459c` |
| `harness/prompt/assembler.ts` (the eight policy texts, copied to `policy/appended.txt` and `policy/master.txt`) | `4c416b7022e6913ff53d6f336dde1c3b9b6d4140` | `fd19459c` |
| `desktop/start_folder.ts` (`src/start_folder.rs`: `startRoot`, `startFolder` and its check, `startBunfig`, `startTsconfig`, `userHome`, the env file reader, `ompFolders`, the user's own names, `assertNoProjectValues`, `startEnv`, `lucidStart`, `headLength`, `inWorkspace`) | `2a78495f8eb7a7bf669db4cba658eb6fb75e308e` | `fd19459c` |
| `desktop/omp_bin.ts` (`src/omp_launch.rs`: `bunIsolation`, `bunFlags` with the start folder's files, the POSIX half of the shim reader, `ompLaunchArgv`, `ompLaunch`, `ompSessionLaunch`, `ompEntryOf`, `ompHeadLength`) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `fd19459c` |
| `harness/launcher/lucid_acp.ts` (`userDataDir`, `scannerPythonCandidates`, `resolveScannerEnv`, `probeScanner`, `preflight`, the `check` branch of `main`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `fd19459c` |
| `harness/security/scanner_client.ts` (`chooseSidecarDir`, `resolveSidecarDir`, `resolvePython`, `scannerSpawnSpec`, and of `ScannerClient` what one `start`, `scan`, `stop` does) | `fb9c0d3b5deac26fa1c5ff101ff6700483a078b9` | `fd19459c` |
| `harness/omp/protection_refusal.ts` (the one sentence for a missing security gate) | `7ad4ad693257976771a844e27f2934cc249a7670` | `fd19459c` |
| `harness/runs/sandbox_exec.ts` (`resolveBackend`, `wrapForProfile`, `sandboxDisclosure`, `proxyChildEnv`, `BwrapBackend`, `seatbeltProfile`, `SeatbeltBackend`, `NoopBackend`, `installFolders`, `readOnlyRoots`, `pathCovered`, `bwrapExecRoot`, `bwrapHostBinds`, the two probes) | `d4298c19af63182777ebae21cd1a302675e526a3` | `fd19459c` |
| `harness/runs/profiles.ts` (`ProfileCaps` without `isolation`, `caps("trusted-local")`) | `00c149168365cbd13a9659b67cbedc66bf9e870c` | `fd19459c` |
| `harness/launcher/tui_attach.ts` (`parseReply`, `spawnHeadless`, `attachEngine` with its detach; of `tuiEngineWanted` the variable) | `cd3026564d4c2f6c7610ae15eb9c92f748181ab6` | `fd19459c` |
| `harness/launcher/job_cli.ts` (all of it) | `c6b0e268c52031341ad1a62a1703e6c508ef60e9` | `fd19459c` |
| `harness/launcher/data_root.ts` (`herdDataRoot`, `IDE_USER_DATA`; in `herd_cli.ts` until 2026-12-30, same code) | `2cf43a94cbe63418e94f960c3c15812eed1de5f0` | `fd19459c` |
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
| bare `lucid`, `session`, `acp`, `--mode rpc` | here (`src/run.rs`) |
| `check`, `job` | here (`src/preflight.rs`, `src/job.rs`) |
| `herd`, `kb`, `agent-firewall --conn <id>`, `browser-relay native-host` | the TypeScript launcher on Bun (`src/delegate.rs`) |

The help text, and what `stats` prints for one session, are compared with files the TypeScript wrote:
`native/fixtures/lucid-cli/`, made again with `bun native/fixtures/lucid-cli/export.ts`.

## Deviations from the TypeScript

- The session in a terminal is `lucid` or `lucid session`. The older word `tui` is still accepted, with a one-line
  notice on stderr in both programs; the help text does not show it, and a test holds the two help texts equal.
- An install is expected to be a whole checkout or package in a folder of its own, outside the folders that sessions
  work in.
- Bun: `LUCID_BUN_BIN`, else the file `<repo>/../runtimes/bun`, else the `bun` in an absolute folder of PATH. The TypeScript's
  last choice is the Bun it runs on, which this program does not have. Without a Bun a mode that is not ported
  refuses with one line and exit 1. A `LUCID_BUN_BIN` that is not an absolute path refuses too.
- The Bun flags of the TypeScript launcher's start name `harness/omp/empty_bunfig.toml` and
  `harness/omp/empty_tsconfig.json`, the files `harness/omp/omp_bun` names, where `bunFlags` names the two files of
  LUCID's start folder (`desktop/start_folder.ts`), which `src/start_folder.rs` makes for the runs that start omp here.
- The TypeScript launcher is started without `BUN_OPTIONS`, as `startEnv` of `desktop/start_folder.ts` starts every
  program of LUCID's.
- While the child runs, SIGTERM and SIGHUP are passed on to it. SIGINT is passed on when stdin is not a terminal (a
  program that started `lucid acp` stops it that way); at a terminal Ctrl-C reaches the child by itself. With stdin
  redirected at a terminal, Ctrl-C reaches the child twice. A signal that was set to be ignored when `lucid` started
  (`nohup`, a background job of a script) stays ignored, in `lucid` and in the child. A child that a signal ended
  gives exit code 128 plus the signal.
- The repo is found from the executable's real path, with links resolved, and only a folder that holds the security
  gate file under an absolute path counts. Without one, every mode that needs LUCID's files refuses with one line and
  exit 1.
- `LUCID_OMP_ONLY` and `LUCID_OMP_BIN` count only when they are absolute paths. A relative `LUCID_OMP_BIN` is passed
  over; a relative `LUCID_OMP_ONLY` means no omp.
- `stats`: the numbers print as `JSON.stringify` prints them (`121984`, not `121984.0`). The home folder and the
  working folder are arguments of `stats::render`. What `lucid_features::session_metrics` does differently is in that
  crate's `PORTING.md`.
- `assets` and `resolve_omp` take the repo and the home folder as arguments.
- `userDataDir` is in `src/preflight.rs`, with the scanner's Python lookup.
- Arguments (`src/argv.rs`, `src/session_args.rs`): the builders take the check that a file is on disk as an
  argument, where the TypeScript's `buildAcpArgs` and `buildTuiArgs` always ask the disk. A refusal is a
  `SessionRefusal` value where the TypeScript throws. The refusal of an extension option is two functions: the flag
  that is named, and the sentence without the program's prefix, which `src/run.rs` prints.
- Stricter than the TypeScript, in three kinds of case (`tests/looser.rs` counts them):
  - Where the options end (`options_end`): a `--` does not end them when the argument before it is an option that
    may take it as its value (`--model -- -e x`). An option counts as one that may unless it holds its value
    (`--model=x`) or is one of omp's options without a value (the list `NO_VALUE`, from the option tables of omp
    19.6.0, `src/cli/flag-tables.ts`). An extension option before that end is refused.
  - A `--config` of the user where the end of the options is not certain (`settings_end_uncertain`: a `--` follows
    an option that may take it, the last argument is such an option, or an argument starts with `--=`) starts no
    session, exit code 2 (`SessionRefusal::exit_code`). Otherwise
    LUCID's session settings follow the user's options once more, as in the TypeScript.
  - `build_rpc_args` takes `--mode rpc` and `--mode rpc --resume <id>`, which is what omp's panel host passes, and
    refuses every other argument list.
  `lucid`'s own flags (`--attended`, `--no-engine`) are still taken only before the first `--`, as in the TypeScript.
- `attended` and `engine_wanted` read their variable with JavaScript's `trim`. The off switch of the attach is read
  in `src/argv.rs` under the name the TypeScript launcher reads; the attach (`src/attach.rs`) reads that one and its
  new name, `LUCID_CLI_ENGINE` (ADR-R012 point 10).
- `cli_master_session` gives the reason an extension is left out as a value (`Omitted`), not as a sentence: nothing
  prints it. The list `NEVER_IN_A_TERMINAL` is the keys of the TypeScript's table of exclusions.
- `refusal.rs` has `refusal_in` and `extension_left_out` for the engine, which reads what omp reports while it runs.
  `leftOutLine` stays with the TypeScript extension that writes the line.
- The policy texts are files (`policy/appended.txt`, `policy/master.txt`) that `export.ts` writes from the TypeScript
  constants. A test reads the template literals out of `harness/prompt/assembler.ts` and fails when a file differs.
- The start of omp (`src/start_folder.rs`, `src/omp_launch.rs`) is called by `src/run.rs`: `lucid_start`, then
  `omp_session_launch`.
- `omp_session_launch` gives the whole argv: what starts omp, then omp's own arguments as `in_workspace` gives them.
  The TypeScript launcher joins the two itself.
- Newly refused, where the TypeScript starts: a data root (the folder that holds `omp-start`) that is not the user's
  own or that group or others may write to. `start_folder` then says `LUCID could not make its start folder ..., so
  nothing was started (the folder ... is not yours alone: it must be your own, and no one else may write to it)`, and
  for the user's own folder names the `chmod` that fixes it. A user whose umask lets the group write (`002`) may have
  to run it once on a folder the desktop app made.
- Newly refused, where the TypeScript starts: a folder above the data root (on its real path) that is neither the
  user's nor root's, or that group or others may write to and that is not sticky.
- Newly refused, where the TypeScript starts: a data root that is not an absolute path (a start root worked out from
  a home folder that is not absolute).
- Newly refused, where the TypeScript starts: more than one `--cwd` among omp's arguments.
- Newly refused, where the TypeScript starts: a data root worked out from the environment that leads into `~/.omp`
  through a link, or by a name there that begins `..\` (`lucid_start` without a root). The TypeScript compares the
  names only, and takes such a name as outside `~/.omp`.
- Newly refused, where the TypeScript starts: a `HOME` that is not an absolute path, or an omp agent folder
  (`PI_CODING_AGENT_DIR`, from the environment or the user's env files) that is not (`lucid_start`,
  `assert_no_project_values`). The message names the variable. The TypeScript reads such a folder from the working
  folder (`relative_folders` in `start.json`). `start_env` alone reads no `.env` from such a folder.
- Newly refused, where the TypeScript starts: an omp that is a Bun script when there is no Bun it can be started on
  (`omp_session_launch`): a `bun` that is `None`, an empty name, not an absolute path, or not a file this user can run.
  The TypeScript starts it on the Bun it runs on. On Windows, where the shim is not read, any omp with an `omp.bunx`
  beside it is refused.
- Whether `omp_bun` can be run is the system's answer (`access`), as in the TypeScript: a `noexec` mount refuses.
- The start folder is kept only when reading it lists exactly `bunfig.toml` and `tsconfig.json`, also on a disk that
  does not tell upper from lower case.
- Newly refused, where the TypeScript starts: with an omp that does not start on LUCID's Bun, a folder that a `--cwd`
  among omp's arguments names and whose env files set `PI_SHELL_PREFIX`, `CLAUDE_CODE_SHELL_PREFIX` or
  `PI_CONFIG_FILES` while the user does not. The TypeScript reads the workspace's env files only; here the workspace
  and every folder a `--cwd` names are read (`work_folders`).
- The start folder is an argument: `bun_flags(start)`, `omp_launch(bin, bun, repo, start)`. The TypeScript checks the
  folder again each time it names one of its files; here the caller checks it once (`lucid_start`) and passes it on.
  The repo and Bun are arguments too. `omp_launch` starts omp as `[omp]` for no Bun (`None`, or a name that is not an
  absolute path of a file this user can run); `omp_session_launch` does so only for a name, as said above.
- `in_workspace` takes the folder the user is in as an argument, where the TypeScript reads the process's working
  folder.
- `lucid_start` without a data root takes the start root from the environment it is given (`LUCID_DATA_ROOT`,
  `XDG_CONFIG_HOME`) and the system's home folder. The TypeScript reads the process's environment for it. The
  temp folders the TypeScript uses under `bun test` (`defaultRoot`, `userHome`) are not ported.
- The text in brackets after "so nothing was started" is the system's error as Rust words it (`File exists (os error
  17)`), not as Node words it (`EEXIST: file already exists, mkdir ...`). The sentence before it is the same.
- The new folder that is renamed into place is named `omp-start-<pid>-<time>-<count>`, not with six random letters.
  It is made with `mkdir`, which fails when the name is taken, and is set to mode 0700 whatever the umask is.
- Env files are read as Bun 1.4.4 and 1.5.0 read them (`util.parseEnv`, Bun's `src/dotenv/env_loader.rs`); the cases
  in `start.json` hold the two equal. A name in a value that is a property of every JavaScript object
  (`$constructor`), and that the file does not set, is filled as the TypeScript fills it, with the text of that
  property (`filled_names` in `start.json`).
- On Windows the start folder and its environment, which `lucid-engine` uses too, follow `path.win32`, without
  the folder Windows keeps for each drive, and environment names count in any case. `start_root` and `assert_no_project_values` keep their platform argument.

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

The start of omp, in `src/start_folder.rs` and `src/omp_launch.rs`. From `desktop/start_folder.test.ts`: the project's
env file that names a shell prefix, the user's own values, the launch on LUCID's Bun and by omp's own launcher, the
relative workspace, the start folder that cannot be made (both ways), LUCID's own file that is missing or not
executable, and the start folder that holds anything else. Its tests of the engine's ACP client and of jobs are not
this program's. From `desktop/omp_bin.test.ts`: the POSIX cases of `ompLaunchArgv`, with real files where the
TypeScript passes readers in, and the entry and head of an argv; the Windows cases are not ported. From
`harness/launcher/lucid_acp.test.ts`: the first nine entries of a Bun shim's launch, a relative workspace, a `--cwd`
the user passes, and the run of a real Bun (the `bun` on PATH) with the flags in a project that plants a preload, env
files and `tsconfig.json` paths. From `harness/launcher/launch_env.test.ts`: a start takes nothing from the project's
`.env`; the part about omp's packages loading in the launcher has no counterpart. `start.json` holds what the
TypeScript gives for a made-up install: the launch argv with a Bun, without one, with a launcher that is no Bun
script, the refusals, and the tables for `inWorkspace`, `headLength`, `startRoot`, `parseEnv` and `startEnv`.

Two tests hold the Rust rules against the TypeScript's, case by case, and fail when Rust lets through what the
TypeScript does not. `project_values` in `start.json` is 690 project folders with the user's environment and
the TypeScript's verdict; Rust must refuse each one the TypeScript refuses, with the same text, and refuses no other.
`start_folders` is 91 data roots with something where the start folder goes, and whether the TypeScript keeps it,
puts a new one there or starts nothing; Rust may answer more strictly, never less, and the 30 cases where it does
are the data roots, or folders above them, that someone else may write to.

## The check before a start (`src/preflight.rs`, `src/scanner_probe.rs`)

`preflight::check` is `lucid check`, and `preflight::preflight` is what `session`, `acp` and `--mode rpc` ask before
they start omp: `src/cli.rs` calls the first, `src/run.rs` the second.

The probe starts the Python sidecar (`scanner-sidecar/server.py`), the one the gate inside omp asks, and not
`native/lucid-scanner` (ADR-R012 point 6). It asks through `lucid_base::scanner_sidecar`, the client for the engine's own
scans (the folder, the Python lookup, the start command and the protocol are there), with `Scanner::check`: it reads that
the request was answered and does not look into the findings.

Deviations from the TypeScript:

- `resolve_scanner_env`, `probe_scanner` and `check` take the environment, the repo and the home folder as
  arguments; nothing is written to the process environment. The caller hands the changed map to the omp child.
- `preflight` takes the probe as a closure and returns the reason as an `Err`. For a missing gate the reason is one
  fixed sentence, the TypeScript's for `security_extension.ts`; the TypeScript builds it from the file's name, which
  is always that one. A test reads the pieces of the sentence out of `harness/omp/protection_refusal.ts`.
- One probe is one client for one request: one start, one request (id `s1`) and one kill, so the client's restart and
  pause never come into it. Exit reports and the Rust scanner beside it (`LUCID_SCANNER_BESIDE`) are not ported.
- The sidecar's stderr goes nowhere; the TypeScript keeps its tail for an exit report the probe never reads.
- On Windows the sidecar is started without a console window.
- A sidecar that is gone before the request is written: the reason is always how it ended
  (`scanner sidecar unavailable: exited code=3 signal=null`). The TypeScript gives that or `pipe error: ...`,
  whichever event comes first.
- A Python that cannot be started always gives `scanner stdin not writable`. The TypeScript gives that,
  `spawn error: ...` or `pipe error: ...`, whichever event comes first.
- Paths that are not absolute are not looked up in the working folder or on PATH. A `SCANNER_PYTHON` that is not an
  absolute path (a relative path, a bare name) refuses: `resolve_scanner_env` returns the reason and takes the value
  out, `check` prints it, and the probe starts nothing. A relative `LUCID_SCANNER_DIR` or repo holds no `server.py`;
  a relative gate path counts as a missing gate; a relative `XDG_CONFIG_HOME` or `APPDATA` names no config folder,
  and no other folder stands in for it, so the app's venv is not looked for. The TypeScript takes each of them as it is.
- Only absolute paths are candidates for the scanner's Python and for omp, so a relative or empty repo or home folder
  supplies neither.
- `check` returns 1 when its line cannot be written. The TypeScript returns the preflight's code.
- `LUCID_SCANNER_DIR`, `LUCID_OMP_ONLY` and a line of the sidecar are trimmed as JavaScript trims (U+FEFF is white
  space, U+0085 is not).
- The output ends and the sidecar lives on: the probe waits for its exit until the time is up, then
  `scan timeout after 4000ms`, as the TypeScript does.
- A line over 1 MiB is passed over like a line that is not JSON. The TypeScript has no limit.
- A line that `JSON.parse` takes and `serde_json` does not (a lone surrogate escape, nesting over 128) is passed
  over, so the probe refuses with the timeout where the TypeScript would read the answer.
- The signal in `exited code=null signal=<name>` has Node's name for HUP, INT, QUIT, ILL, TRAP, ABRT, BUS, FPE, KILL,
  USR1, SEGV, USR2, PIPE, ALRM, TERM, XCPU, XFSZ and SYS, by this platform's numbers, and `SIG<number>` for any other.
- `String(error)` of an `error` that is a number with a fraction or an exponent prints as `serde_json` prints it.

Tests:

- `harness/launcher/lucid_acp.test.ts`: the four `resolveScannerEnv` cases and the three `preflight` cases
  (`src/preflight.rs`), plus the whole lookup order as one list.
- `harness/security/scanner_client.test.ts`: the four `chooseSidecarDir` cases, with the notes compared in full, are in
  `lucid-base`'s `tests/scanner_sidecar.rs`; the stale `LUCID_SCANNER_DIR` and the no-folder cases also run through
  the probe against a started sidecar in `tests/preflight.rs`. `harness/security/scanner_process.test.ts`: the three
  `scannerSpawnSpec` cases are in `lucid-base`'s `src/scanner_sidecar/start.rs`.
- `tests/preflight.rs` starts sidecars. `tests/fake_sidecar.sh` stands in for Python and answers as `SCANNER_FAKE`
  says: a good answer, an `error`, a malformed answer, an exit before or after the request, a kill, no answer,
  garbage, an answer for another id. `native/fixtures/lucid-cli/check.json` holds what the TypeScript launcher's
  `lucid check` prints and returns for the same fake, and `check` is compared with it, the 4000 ms refusal included.
  One test runs `scanner-sidecar/server.py` on the checkout's Python, or `python3` of PATH, and prints why it is
  skipped when there is none; with `CI` set a missing Python fails it.
- `native/fixtures/lucid-cli/preflight_cases.json` holds what the TypeScript decides for a list of cases: lines a
  sidecar writes (through `lucid check`), variable names (`scannerSpawnSpec`), sidecar folders (`chooseSidecarDir`)
  gate file with probe (`preflight`), probes in environments that differ in `SCANNER_PYTHON`, PATH and
  `LUCID_SCANNER_DIR` (`probeScanner`), whole checks in made-up installs (`resolveScannerEnv`, then `preflight`) and
  which omp is found (`resolveOmp`). `export.test.ts` beside it writes the file again and fails when it differs from
  what is checked in. One test decides each case again here and fails when this program lets
  through a case the TypeScript refuses. The cases where it is the stricter one are a fixed list in the test: a reply
  with a lone surrogate escape, with nesting over 128, or with a number beyond a double or over 1 MiB, a `SCANNER_PYTHON` that
  is not an absolute path, and a relative `LUCID_OMP_BIN` or `LUCID_OMP_ONLY`.

## Environment (`src/repo.rs`, `src/environment.rs`)

`process_env` holds one value for each name the system shows with a `=`: what is not Unicode in a value shows as
U+FFFD, as Bun shows it to the TypeScript. A value that then names nothing is refused by what reads it, where
leaving the variable out would take the default. A variable whose name is not Unicode is left out and does not
reach omp, as under Bun 1.4.4, which the app ships; Bun 1.5.0 passes it on under the name with U+FFFD, so there
this program is stricter. The sandbox reads PATH itself, byte for byte. Its readers take the last of a variable that is there
twice, as Bun does (`env_value` of `lucid-policy`, which also reads `LUCID_MANAGED_CONFIG`). `tests/env_bytes.rs`
starts a child with values that are not text and compares them with `env_bytes.json`, the text Bun shows;
`tests/sandbox_env.rs` starts one with a variable there twice.

Newly refused, where the TypeScript starts: the session, `acp`, `--mode rpc`, `check` and `job` do nothing with an
environment that holds a name twice with different values, or an entry without `=`, which Bun reads as an empty
value and `process_env` does not see. The sentence names the variable and never a value, and the exit code is 1.
The same value twice is taken. The modes the TypeScript launcher runs look too, since starting it builds the
environment anew and such an entry would be gone. `-h`, `hub`, `stats` and the usage line of `agent-firewall` do
not look. The entries are read from the process's own `environ` on Linux and macOS, which needs no `/proc`; on
Windows only the names that are there twice are judged. `tests/env_block.rs` starts `lucid` with such blocks, also
as a copy that may be run and not read.

A `LUCID_MANAGED_CONFIG` that is not text is a policy that cannot be used: the strictest policy applies. This is
stricter than the TypeScript, which opens the file named by the text reading and finds no policy when there is
none.

## Sandbox (`src/sandbox/`)

`resolve_backend` picks bubblewrap on Linux and Seatbelt on macOS, each only when it is on PATH and a real probe run
passes; else the passthrough, which the caller discloses with `sandbox_disclosure`, or a refusal when the managed
policy requires isolation (`lucid_policy::managed_config`). `wrap_for_profile` returns the program, arguments and
variables to start, or the refusal. `src/run.rs` calls it for the session, `acp` and `--mode rpc`.

Deviations from the TypeScript:

- On Windows `live_resolution` chooses as the engine does and not as the TypeScript launcher, see "Windows
  containers" below. `resolve_backend` finds nothing there. The lane rules of `sandbox_exec.ts` are not ported: this
  program starts no lanes.
- The home folder is a field of `SandboxCtx` and an argument of `install_folders`; the TypeScript asks the system
  where it is not given.
- The sandbox program is looked up once, and the absolute path of that lookup is what the probe runs and what the
  plan starts (`Backend::Bwrap(path)`, `Backend::Seatbelt(path)`); the TypeScript asks `Bun.which` and starts the
  bare name. `locate_program` (`src/sandbox/lookup.rs`) reads PATH as the system holds it, text or not, and counts
  an entry when the current user can start the program there, with nothing normalised. It takes `bwrap` from the
  first absolute folder where the current user can change neither the folder, the file nor the file's folder (real
  paths: not the owner, no write for group or others), and names that folder by its real path. For root they must
  belong to root, be closed to group and others, and lie outside the home folder and the workspace.
- A program that is only in other places is never started, and the answer is a refusal that names it, not the
  passthrough. That includes root in a user namespace where the system folders have an owner the namespace does not
  map: root does not own them there, so `/usr/bin/bwrap` is refused.
- When the sandbox does not start and PATH has another program that was passed over (an earlier `bwrap` or
  `sandbox-exec`, any other `true`), the answer is a refusal, not the passthrough: the TypeScript may start a
  sandbox with that one.
- `sandbox-exec` is started only at `/usr/bin/sandbox-exec`, also where PATH does not hold that folder. One that is
  only elsewhere is a refusal.
- The bwrap probe runs an absolute `true` (found the same way, else `/usr/bin/true` or `/bin/true`); without one
  the answer is a refusal. Both probes run with `/` as working folder.
- `SandboxCtx.hidden` names files the child is kept from reading and writing. A run that starts omp puts the token
  files of engines from before ADR-R014 there. bubblewrap puts `/dev/null` over each one, at every name a mount
  shows it under, after every such mount. Seatbelt denies `file-read*` and `file-write*` on each name after the
  allows, and the removal or renaming of the folders above it. A relative path, a path that ends in `/`, and
  anything that exists and is not a regular file are a refusal.
- The folder of the engines' token files, `<home>/.lucid-engine`, is covered for the whole run, whatever is written
  in it later, as in the TypeScript, byte for byte (ADR-R014). For a contained start `wrap_for_profile` makes it
  and names it in `SandboxCtx.engine_files`. It refuses when the folder cannot be made, when a file or a link has
  its name, and when the workspace or the start folder is or lies in it. bubblewrap puts an empty read-only folder over it at
  every name a mount shows it under; the folders on the way to it keep their place and name. Seatbelt denies every
  file operation on it. Without a home folder there
  is nothing to cover. The passthrough covers nothing.
- More folders are read-only than in the TypeScript's plan: those of `SandboxCtx.read_only` (for the programs the
  next start trusts), and the folder of the program a start names when it lies inside the home folder. A folder
  that is the home folder or holds it is left out. Bubblewrap mounts such a folder only where the TypeScript's
  plan already shows it, by its name and its real path, so it never shows more of the disk; it mounts `/tmp/<name>`
  for LUCID's install folders only.
- omp's daemon folders are covered as in the TypeScript, byte for byte (ADR-R013): `src/sandbox/daemon.rs` has
  `Daemons`, which `find` reads once, with one list per backend (`covered`), the daemon a variable puts outside it
  (`elsewhere`) and what a start makes (`prepare`). `SandboxCtx.daemons` and `daemon_dir` carry them, because this
  crate hands the environment in where the TypeScript reads it in the wrap.
- `SandboxProxy` has the proxy's address and its `resolv.conf`; `host` and `httpPort`, which no plan reads, are
  left out. `ProfileCaps` has no `isolation`.
- A backend is a value of `Backend`, not an object with `which` and a probe inside: `resolve_backend` takes the
  lookup and the probe.
- `wrap_for_profile` refuses an empty argument list, where the TypeScript passthrough would start `undefined`.
- Paths are text handled as Node's `path.posix` handles them, on every host.

Tests: the resolve, bwrap, Seatbelt, folders and wrap cases of `harness/runs/sandbox_exec.test.ts` and the bwrap and
Seatbelt cases of `harness/runs/sandbox_start_folder.test.ts` (`src/sandbox/tests.rs`, `src/sandbox/folders.rs`); the
two launcher cases of `lucid_acp.test.ts` (a refusal under required isolation, the disclosed passthrough with the
same arguments) are held here at `wrap_for_profile` and whole in `src/run/tests.rs`.
`native/fixtures/lucid-cli/sandbox.json` holds what the TypeScript builds for eleven fixed starts (bwrap arguments,
Seatbelt profile, variables: with and without a proxy, with DNS on port 53, a packaged install, an AppImage, names
that need escaping), every `resolveBackend` answer per platform, the disclosure lines and the refusals; the Rust must
equal each byte. `tests/sandbox_bwrap.rs` runs the bwrap plan for real on Linux: `/bin/true` starts, a write to the
workspace lands, a write to LUCID's own folder, to the start folder and to a folder outside the plan fails, and no
network interface but loopback is there, and a hidden file under home cannot be read. It prints why and passes on a
host where bwrap is missing or cannot build a sandbox. `tests/sandbox_path.rs` puts a `bwrap` and a `true` in the
working folder with `.` first on PATH: neither is started, and a `bwrap` that only a relative folder provides is a
refusal. `tests/sandbox_bytes.rs` has `/bin/bash` set a PATH with an entry that is not text: the system's `bwrap`
is found behind it, and one inside it is a refusal.

The differential test (`src/sandbox/differential.rs`) runs the 1524 `decisions` of `sandbox.json` (four
platforms, with and without the policy, the sandbox program missing, not working and working; on Linux and macOS
also the program only in a relative folder or only in the home folder, and one of the user's own ahead of a system
one that does not work; on Linux also no `true` program, and a `true` of the user's own ahead of the system's;
three profiles, no proxy, a proxy and a proxy with DNS on port 53, a program outside and inside the home folder and
none, the workspace outside and inside the home folder; and on Linux and macOS a home folder under `/tmp` with the
program inside it and in a folder beside it whose name goes on with a backslash) through the Rust and compares each
answer with the TypeScript's, and the 27 `linked` starts of a folder layout with links made on disk. It fails on any case where the
Rust lets more through: a start where the TypeScript refuses, a start that is not contained where the TypeScript's
is, a plan with a network, a visible path, a writable path, a mount that may be skipped or a missing rule that the
TypeScript's plan does not have, or another refusal sentence. A mount covers a path by path parts, and a new empty
`/tmp` shows nothing of the host. `src/sandbox/differential_selftest.rs` checks that
the comparison says so for each of these. It also fails when the Rust is stricter in a way that is not one of the
six listed kinds, read
from what differs:

1. an empty argument list is refused;
2. a Windows container is not given the home folder to read, which the TypeScript launcher does and the engine does not;
3. a `bwrap` that cannot be tried for want of a `true` program is refused;
4. a sandbox program only where it is not trusted to be started is refused: in a relative folder of PATH, in a
   folder whose name is not text, where the current user, a group or others can write it (for root: not root's
   own, or in the home folder or the workspace), where the home folder or the workspace is not an absolute path,
   for `sandbox-exec` anywhere but `/usr/bin`, or a lookup answer
   that is not absolute;
5. a sandbox that does not start while PATH has another program that is not run is refused;
6. the folder of a program inside the home folder is read-only.

A managed policy that is present and cannot be used requires isolation on both sides. The files of
`SandboxCtx.hidden` are not in the grid.
`native/fixtures/lucid-cli/sandbox_export.test.ts` (`bun test`) fails when `sandbox.json` is not what the TypeScript
builds today.

The folder of the engines' token files: the bwrap and Seatbelt rows of `covered` in `sandbox.json` (starts over
home folders that are on disk, with what `wrapForProfile` decides for them) have to equal what `wrap_for_profile`
decides, byte for byte; in the AppContainer rows without the home folder the TypeScript launcher gives.
`src/sandbox/tests.rs` holds the cover and the
refusals on every Unix. `tests/sandbox_bwrap.rs` runs a program while token files are written, new and over old
ones: it reads none, changes nothing in the folder and renames neither it nor a folder on the way, for a home folder
that is plain, a link, the workspace, below the workspace, or without the folder before the start. `tests/run.rs`
does the same with the built program, and a second session finds nothing the first one wrote.

### Windows containers

The specification is what the engine does for its own agent: `resolveAgentSandbox` and `agentSandboxCtx` of
`desktop/acp_backend.ts`, `desktop/mxc_runtime.ts`, and the functions of `sandbox_exec.ts` and `sandbox_mxc.ts` that
they call. The TypeScript launcher knows no MXC and gives a container no folders; it is not what is compared here.

`windows_host.rs` asks the machine, `windows.rs` decides, `mxc.rs` and `appcontainer.rs` make the start, `win_grants.rs`
says what a session is given. The order: the user's Off switch in the Security panel, the MXC executor, the
`lucid-appcontainer` helper, then the passthrough with `[sandbox] not isolated (<kind>): <detail>` or, under a policy
that requires isolation, the refusal. Each container first has to start `cmd.exe`, with its own
folder as working folder, then the agent with `--version`. The passthrough is for a computer on which no container
works. When one works and only the agent does not start in it, `lucid` refuses and names the switch that turns the
sandbox off.

omp runs in a job that ends with `lucid`. From a container nothing leaves that job: omp starts its daemon with
`CREATE_BREAKAWAY_FROM_JOB`, Windows refuses, omp starts it in the job, and it ends with the session, whose daemon folder
is its own. The checks before a start (`run_held`) run in such a job too. Without a container a process may leave, so the
daemon the user's other sessions share lives on.

What a session is given is judged by name and by real place: no folder may be, hold or lie in LUCID's data folder or the
folder of MXC's requests, and the folder of temporary files has to lie in `~/.omp`. The `shellPath` of omp's settings
adds the folder of that shell only when the file is there, by its real place, and not when it lies in the workspace or
`~/.omp` (`pinnedShell` in `sandbox_exec.ts`, `windows_host::pinned_shell`); the engine and `lucid` look, not the session.

`lucid-appcontainer.exe` is the TypeScript helper, started as the engine starts it. It takes Ctrl+C without ending, so
the session gets the key and its exit code still reaches `lucid`.

Which helper and executor are started (`lookup::distrust`). Both run outside every sandbox, so a session must not be able
to change them:

- They are taken from LUCID's own folder only: `<repo>/bin/lucid-appcontainer.exe`, and `<resources>/mxc/<system>` of a
  package or `desktop/mxc/<system>` of a checkout. A helper on PATH, `LUCID_MXC_DIR` and `~/.omp/mxc` are not used.
- They, the folders they lie in and what they load may not lie, by real path, in a folder a session may write:
  the workspace, `~/.omp`, a folder the policy gives to write.
- The owner is the system, Administrators, TrustedInstaller or the owner of the running `lucid.exe`. An installation for
  one user belongs to that user, and who may change `lucid.exe` gains nothing from changing the helper.
- No other party of these may change them: Everyone, Users, Guests, Anonymous, a container or a container capability
  (`S-1-15-*`). An access list that cannot be read in full counts as open to all, and so does a disk without them.
- Trusted are therefore the system, the administrators, whoever installed LUCID, and the people signed in to this
  computer as far as the folder's rights let them: the group Authenticated Users (`S-1-5-11`), which Windows gives rights
  on folders beside `Program Files`, is no reason against a program, and neither is the right to add a file to its
  folder. The same people can change `lucid.exe` there. An installation in `Program Files` leaves administrators only.
- One that is there and not trusted refuses the session when no other container works, with or without a policy, unless
  the user turned the sandbox off. A LUCID checkout with a built helper is such a case when it is itself the workspace.

What differs from the engine:

- When a container works and the agent does not start in it, `lucid` refuses; the engine starts the chat beside it and
  says so (`wrapAgentLaunch`). A terminal has no panel that keeps showing it. The Rust engine starts no Windows container
  yet (`lucid_models::omp_start::Sandbox` only takes the answer); whoever adds it follows `lucid` here.
- Folders the user approved for a chat are not given to a session in a terminal.
- The Off switch counts only in a data folder outside `~/.omp`, and not from `LUCID_GUI_SETTINGS_FILE`.
- The session also gets `TERM`, `COLORTERM`, `TERM_PROGRAM`, `WT_SESSION` and `NO_COLOR`.
- With no loopback exemption for the helper, a required isolation names that as the reason; the TypeScript says no
  helper is installed.

Limits, the same as in the engine: a variable of the shell that is not LUCID's or omp's, an API key among them, does not
reach a session in an MXC container (one in an AppContainer has them all), and a `SCANNER_PYTHON` outside the folders
above is not readable in either. `git` in a session goes through the engine's broker; a session without an engine has
none, and `git` says so. Ctrl+C as a signal ends MXC's executor, and the container with it, also when the agent would
have handled it; one in an AppContainer goes on. A program that reads the keys itself gets Ctrl+C as a key.

No program in a container is told a real path (`realpathSync.native`: EPERM), and omp asks for one of every extension.
`harness/omp/start_preload.ts` answers for the files beside it (`realPathsIn` in `desktop/omp_bin.ts`); without that omp
ends at once in both containers, whichever launcher started it.

`differential_windows.rs` compares with the `windows` part of `sandbox.json`: requests, arguments, folders, variables,
choice and sentences. `native/fixtures/lucid-cli/windows_sandbox_proof.ts` tries on a real Windows machine what a session
must not be able to do; how to run it is at its top.

## The engine (`src/attach.rs`, `src/job.rs`, `src/data_root.rs`, `src/loopback.rs`)

`attach::attach_here` is what a session calls after its preflight (`src/run/live.rs`), and `job::run_here` is
`lucid job` (`src/cli.rs`). The discovery file, its health
check and the engine's command line are `lucid_models::engine_discovery` and `lucid_models::engine_launch`.

HTTP is `src/loopback.rs`: one HTTP/1.0 request to `127.0.0.1` over `std::net`, with one deadline for the whole
exchange and a size cap, as `lucid_models::engine_discovery` asks `/api/health`. Both read the reply with
`engine_discovery::parse_http_reply`, a narrower reader than Bun's `fetch`. No dependency was added for it.

Where an engine is looked for (ADR-R014): an engine publishes `engine-discovery-<port>.json` in
`<home>/.lucid-engine/<key>/`, the key made of the real path of its data folder. A session and `job wake` search the
data folders in the order of `data_root::dirs_on_disk`, each through its key (`data_root::token_dirs`). A token file
in a data folder or in `~/.omp` is not read: its engine is neither asked nor joined. Those old places have one use
left: `data_root::discovery_files` lists their regular files `engine-discovery-*.json`, of the searched and the
default data folders, and the `.json.tmp-*` copies a cut-off write leaves, for a contained start to hide.

An engine that a lucid command started ends when it cannot publish its file. So before it starts one, and only then,
the program makes the data folder and the key folder and a file in it (`engine_discovery::prepare_discovery_dir`),
where the TypeScript starts its engine and sees it end. Where that fails nothing is started: a session starts without
the engine's tools after one line that names the folder, and `job wake` answers `no engine: <the error>` and exits 1.
The TypeScript `job wake` makes the folders first too, and makes a file in the key folder as this program does.
Something else under the folder's name reads the same in both. The text for a folder that cannot be made
(`cannot make <folder>: ...`), or for a key folder that is there and cannot be written (`cannot write in
<folder>: ...`), is this program's where the TypeScript prints Bun's (`EACCES: permission denied, ...`); both name the
folder, neither starts an engine.

The engine of `job wake` (ADR-R014 point 4), with the same steps in both languages:

- The first one keeps the caller's `PORT` (the engine's default without one) and has the lane holders.
- It ends with exit code 48 when the port is taken, or when another wake's engine has the data folder. Then the
  engines of the searched data folders are looked for for 3 s; one that appears is joined and not stopped.
- With none, a second and last one is started with `PORT=0` and `LUCID_LANE_HOLDERS=0`. When it ends with 48 too,
  an engine is looked for until 45 s after the first start.
- Any other exit, and an engine that does not come up in time, give `no engine: none running and starting one failed`.
- An engine that appears while the command's own is still starting is joined, the own one ended. Only the command's
  own engine is stopped at the end.
- When the wake request gets no answer from a joined engine (another wake stopped its own meanwhile), the command
  attaches once more and asks again.

The lines a session says about its engine (`engine unavailable (...)`, the notices, the secret notice) are held until
the start is decided and then said in their order, just before the disclosure line or the start of omp. A refused
start says none of them. The sentence of an attach after which the session does not start is said at once. A signal
that arrives while the proxy or the sandbox is set up: this program says the lines and exits with the signal's code
(143 for `SIGTERM`) without starting omp; the TypeScript ends in its handler and says none of them.

Names (ADR-R012 point 10), both ends in the same change:

- The route is `/api/cli/attach`. The program posts there first and asks `/api/tui/attach` after every answer that is
  no attach; that second answer decides, as it is the only path the TypeScript asks. The detach goes to the path that
  attached. `desktop/dev.ts` answers both paths with the same checks.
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
- No Bun and no `bin/lucid-engine`, or an engine that cannot be spawned: the session does not start, and the sentence
  names `LUCID_BUN_BIN` and `--no-engine`; `job wake` exits 1. The TypeScript falls back to the
  Bun it runs on; this program has none and never starts itself as the engine (ADR-R012 point 7). Bun is
  `repo::launcher_bun` (`LUCID_BUN_BIN`, the bundled one, PATH), where the TypeScript's `herdBun` has no
  `LUCID_BUN_BIN`.
- Installed or checkout: the TypeScript tells by its module folder (a compiled program has a virtual one). Here the
  program is installed when it lies in `<repo>/bin`, links resolved.
- A reply's variables are taken only when the attach route sends them (`attach::REPLY_NAMES`). Another `LUCID_*`
  name is left out and the rest of the reply is used; the TypeScript takes every `LUCID_*` name. An older engine's
  `LUCID_WEB_READ_URL` is taken too (`attach::OLDER_REPLY_NAMES`). `tests/engine.rs`
  reads `desktop/cli_attach.ts`, `desktop/master_extensions.ts` and the two channel constants and fails when the list
  differs from what they send.
- A session starts without an engine only when there is none the TypeScript would have joined. Where this program sees
  a sign of an engine it does not join and cannot rule out that the TypeScript would, the session does not start.
  `attach_here` and `attach_engine` return the sentence as `Err`; the caller prints it and exits 1. It names the
  reason, the file and the ways out. The signs:
  - An engine that answers the health check for a process number that is not visible here. The number is never
    trusted on the answer alone. The TypeScript attaches to it.
  - A reply that begins with `HTTP/1.` and this program cannot read: one its reader refuses, one that ends in a
    reset, a redirect of the attach, an attach reply that starts as a JSON object and is not taken as JSON,
    capabilities as a list. Some of these Bun refuses too. A reply that does not begin with `HTTP/1.` is no engine.
  - A health reply in an encoding that was not asked for (`gzip`, `deflate`) whose decoded body holds the nonce, or
    in another encoding; a health reply that is JSON this program cannot hold.
  - A discovery file this program does not judge and the TypeScript may: over 64 KiB, a process number past 32 bits,
    a `startedAt` that is no ISO time as the engine writes it (no order between such files is guessed), or a number
    past a double or nesting past 128 in a file that names a `port` and a `token`
    (`engine_discovery::unread_discoveries`). It counts only when what listens at the port it names answers a health
    check with `HTTP/1.` within two seconds; otherwise, and when no port is found in it, the file is left alone. A file
    over 4 MiB is not looked through and always counts.
- A headless engine for a session that exits or never answers ends the session when it was started on a Bun named by
  `LUCID_BUN_BIN` or found on PATH; the sentence names the reason, `LUCID_BUN_BIN` and `--no-engine`. The TypeScript
  starts its engine on the Bun it runs on, and goes on without one only when that engine fails. In
  an install, on `bin/lucid-engine` or the Bun beside the repo, this program goes on the same way. `job wake` exits 1 in every case.
- Such a sign counts when it comes before the engine that would be joined, in an earlier folder or a newer file, or
  when there is none to join. A file that cannot be read has no date and counts as the newest of its folder.
- A discovery file is stale, and removed when its process is gone, when the health reply is not the engine's. The
  port of a leftover file is often another program's: a redirect is followed on `127.0.0.1` and `localhost`
  only, and only the nonce at its end makes it an engine. A redirect that leads anywhere else is no engine. The
  check, redirects included, has two seconds.
- An engine that did not prove itself at the first health check (it timed out, say) is judged by a second one.
- No engine, a 404 on both paths, a refusing status and a reply that is off-shape for both leave the session
  unattached or give it an own engine, as before.
- Before an own engine replaces one that answered 404, the discovery folders are walked again, past the verified
  engine: beside one that cannot be used no engine is started, and the session does not start.
- A `LUCID_DATA_ROOT`, app data variable (`XDG_CONFIG_HOME` on Linux, `APPDATA` on Windows) or home folder without a
  full path (`data_root::relative_value`): a session that wants the engine does not start, and `job wake` starts no
  engine. No folder stands in for the one it names. The TypeScript reads the relative path from the working folder.
- A headless engine the program started whose health reply it does not accept is ended at once: the session does not
  start, and `job wake` exits 1. An engine that never answers is waited for as long as in the TypeScript.
- A headless engine for a session is started without `BUN_OPTIONS`.
- `job wake` keeps a started engine up for at most 24 hours and five minutes from when it starts to watch it,
  whatever caps and job ids the engine names.
- A reply of the engine is read only when it is HTTP/1.0 or 1.1 with a status from 200, one space before it, lines
  that end in CR LF, at most 100 headers in at most 16 KiB, no `Transfer-Encoding`, no `Content-Encoding` but
  `identity`, and `Content-Length` at most once. `fetch` also takes other 1.x versions, a 1xx before the reply, bare
  LF, chunked and longer heads.
- Apart from the health check a redirect is not followed. `job wake` counts no 3xx answer as woken (exit code 1), and a 3xx on a look at the job
  list is no answer.
- A gzip reply, a `Content-Encoding` that is empty or `identity` twice, are not read. In the attach and the wake
  neither is JSON with a lone surrogate escape, a number past a double or nesting past 128; the health check takes
  no reply over 64 KiB.
- The watch of a started engine stops sooner than the TypeScript's: it ends with exit code 1 and the engine stopped
  when a look gets a reply this program cannot read, or JSON it cannot hold. As in the TypeScript, a `running` or
  `jobs` of the wrong type ends it that way, and so does a `running` entry or job entry of the wrong type (a number,
  a text, a list, a boolean or null where the watch reads a text or an object), a job without an `id` that is a text or whose
  truthy `maxMinutes` is no number, and a wake reply's `fireAt` that is no number. A missing value stays as it is.
- Capabilities that are a list and not an object stop the session's start. The TypeScript takes a list as "nothing
  is on".
- A reply that is not JSON and does not start as an object: `attach failed: the engine's reply is not JSON`. The TypeScript's line carries the
  message of its JSON parser.
- A failed request carries the message of the system's error, where the TypeScript's carries Bun's.
- A started engine that a signal ended: `the headless engine exited (by a signal)`. The TypeScript keeps waiting
  until the 45 seconds are over, since it sees no exit code.
- A header value with a line break is not sent (`loopback::send`).
- Ending a started engine is SIGTERM on Linux and macOS, as Bun's `kill()`. A process that has already ended is not
  signalled. This program then waits up to ten seconds for it and ends it by force after
  that, so none is left running. The TypeScript waits
  without a limit after `job wake` and does not wait at the end of a session.
- Every attach request carries `x-lucid-client: job-wake`, which the TypeScript sends only from `job wake`. An engine
  does not count such a request as a sign of its window (`isUiHeartbeat`), so an engine started for a terminal,
  an older one without `/api/cli/attach` too, stops when its last client leaves.
- `job wake`: the shutdown request carries `content-type: application/json`, which the engine's front gate asks of a
  POST. The TypeScript of this branch lacks the header (fixed on `master` by #1337).
- `job wake`: an engine that does not answer the wake gives one JSON line (`{"ok":false,"error":"the engine did not
  answer: ..."}`) and exit code 1, and a started engine is stopped. In the TypeScript the error leaves `main`.
- `job wake`: each request has a deadline of five minutes (Bun's own for `fetch`), the shutdown one of ten seconds.
- `job wake`: the engine's answer is printed as `serde_json` prints it, in the engine's key order. A number with a
  fraction or an exponent can differ from `JSON.stringify`.
- `job wake`: the engine it starts gets the environment without `BUN_OPTIONS`. The TypeScript's `startEnv` also
  names the user's own `PI_SHELL_PREFIX`, `CLAUDE_CODE_SHELL_PREFIX` and `PI_CONFIG_FILES` from his env files; that
  lookup lies with the start folder, and the engine does it itself when it starts omp.
- `wake_nonce` reads the one job's nonce and does not build the job list. A job the engine would not take (no
  `name`, `prompt`, `cron` or `target.cwd`) has no nonce here either. The store is read as `JSON.parse` reads it
  (`lucid_base::json`); a number that cannot be held does not spoil the other jobs.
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
- `native/fixtures/lucid-cli/engine.json` holds what the TypeScript gives for 40 attach replies, 18 sets of data
  folders, 11 wakes, 10 argument lists, 54 raw replies and 64 watches (byte for byte, recorded from `fetch` over a
  socket), 12 engines whose two paths differ and 24 layouts of engines over data folders and files. Seven tests put
  the same cases through this crate and count the cases in which it allows what the TypeScript refuses (a reply
  taken, a variable handed on, a window seen, an engine rooted,
  a wake counted as woken): the count has to be 0. A case this crate refuses and the TypeScript allows has to be
  named in the test: in the attach replies a variable the route does not send and capabilities that are a list, in
  the data folders a value without a full path, and in the raw replies the narrower reader and the redirect that is
  not followed.

## The runs that start omp (`src/run.rs`, `src/egress.rs`, `src/signals.rs`)

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`liveSandboxResolution`, `liveProxyStart`, `execGated`, `runAcp`, `runTui`, `runRpc`, and of `main` the branches that call them, `check` and `job`) | `fcbd63d53eedec29d0dbbce0e95beb230bb72ebf` | `3091e43f`, with the renames of the arguments slice |
| `desktop/egress_audit.ts` (`egressAuditSink`: the audit event; the row of the Security panel has no reader in this program) | `5a6b0b92f60ce4a1e308e91976382dc097c10d56` | `3091e43f` |
| `desktop/audit_export.ts` (`toOcsf`, `defaultAuditPath`, `FileSink`, and of `AuditDispatcher.emit` and `sinksFor` what one `egress` event needs) | `37807d0cb3f5e8529aae91444b52b224f6b3da2e` | `3091e43f` |

`src/cli.rs` runs the session, `acp`, `--mode rpc`, `check` and `job` in this program on every platform. `herd`,
`kb`, `agent-firewall` and `browser-relay native-host` are passed on to the TypeScript launcher.

`run::run_session`, `run_acp` and `run_rpc` take what touches the machine through `run::Host`: the scanner check,
the engine attach, the signals, the sandbox, the proxy and the start of the child. `run::start_here` hands in the
real ones. The order is the TypeScript's: the check before a start, the omp to run, then for the session the
refusal of an extension option, the two settings files, the welcome, attended, the engine; then omp's arguments,
the proxy, the start folder, the launch, the sandbox's decision and the start. A session that does not start beside
an engine (under The engine) ends at the engine's place with exit code 1, and nothing of the start exists yet.

Deviations from the TypeScript:

- The session's lines on stderr start with `[lucid]` (ADR-R012 point 10). The attach writes its lines with the
  TypeScript's prefix and `run::live` puts the session's in its place.
- The child's environment is the map this program read and changed, set on a cleared environment
  (`process_env`, under Environment above).
- The home folder has to be an absolute path: a run that starts omp refuses with
  `FAIL-CLOSED: the home folder (..) must be an absolute path` before the scanner, omp or an engine is looked
  for, `check` answers the same, and `job` prints it after `lucid:`; exit code 1.
- Without a Bun (`LUCID_BUN_BIN`, `<repo>/../runtimes/bun`, `bun` on PATH) an omp that is a Bun script is not
  started. Any other omp starts by its own launcher, after the check of the env files of the folders it works in,
  as the compiled TypeScript launcher does.
- A contained start covers `<home>/.lucid-engine` for the whole run (under Sandbox). It also hides the
  `engine-discovery-*.json` files of engines from before ADR-R014 in the folders an engine is looked for in
  (`data_root::discovery_files`).
- The folders of the programs a start trusted are read-only in the sandbox: those of omp, of omp's script when it
  runs on Bun, of Bun, of the scanner's Python, each by its name and by its real path, and the sidecar folder.
  Only those inside the home folder or the workspace are, by name and by real path: the sandbox shows them already.
  A folder anywhere else is not mounted for this, so the session sees of it what it sees under the TypeScript.
  One that is the home folder or holds it stays as it is.
- A signal: SIGTERM and SIGHUP are passed on to omp in every run, not only in a session with an engine. SIGINT
  is passed on when stdin is not a terminal. A signal that was ignored when this program started stays ignored.
  The rules are those of `src/delegate.rs`. Before omp exists a signal ends the start with 130, 143 or 129, with
  or without an engine; the signals are watched from the start of `execGated`'s part on, not during the attach.
- A child that a signal ended gives 128 plus the signal. The TypeScript gives 0.
- `failed to launch omp: <reason>` has the operating system's words for the reason, not Node's.
- The proxy is `lucid_policy::egress_proxy::ensure_egress_proxy`, stopped before this program exits. The audit
  line is written by `egress::AuditFile`: the fields and their order are `toOcsf`'s; the id is 16 hex digits made
  of the time, the process and a count, where the TypeScript takes omp's `Snowflake`. The organization's
  `logging.enabled: false` turns the file off, as `sinksFor` does. The ring of recent events and the Security
  panel's rows are kept by the engine's own process and have no counterpart here.
- `acp` reads `--isolate` anywhere after `acp`, as the TypeScript does; `--mode rpc` takes the whole argv.
- Settings of the user with an uncertain end of the options refuse, exit code 2, before an engine is asked.
- When LUCID's files are not found (`repo::repo_root`), `check` prints `[lucid check] FAIL-CLOSED: <reason>` and
  the runs print `lucid: <reason>.`, exit code 1.

On Windows (`src/signals/windows.rs`, `src/omp_launch.rs`):

- omp runs in a job that ends every process in it when this program ends or is killed; what asks to leave the
  job leaves. The job ends too when omp exits, so a background program omp left behind ends with the session.
- Only an `.exe` is started. An omp that PATH gives as `omp.cmd` does not start: exit code 127.
- An `omp.exe` with an `omp.bunx` beside it is started as its script on LUCID's Bun, or not at all. The
  TypeScript starts it as it is when the `.bunx` file cannot be read.
- Every name of the environment is in capitals, and two that differ only in case with other values refuse.
- The sandbox is an MXC container or an AppContainer, with the egress proxy ("Windows containers" above).
- An exit code is passed on with all its 32 bits.

In a package of the Rust app, on every system, `LUCID_BUN_BIN`, `LUCID_OMP_BIN`, `LUCID_OMP_ONLY` and
`SCANNER_PYTHON` name the package's own programs, whatever was set, and `PATH` has its `runtimes` first, as the
app does it. When one of the programs is not there, nothing starts and `check` says so.

Tests:

- `src/run/refusals.rs`: a missing gate, a silent scanner and required isolation start nothing, on every system.
- `src/run/tests.rs`: the cases of `harness/launcher/lucid_acp.test.ts` for `runAcp`, `runRpc` and `runTui`
  (never a start with a scanner that is down or a policy that requires a sandbox there is none for, the start in
  the start folder with the workspace as `--cwd`, the exit code and 127, the disclosure, the wrap with the proxy
  and without, the look and the welcome, the refusal of an extension option, attended, the words after `--`),
  of `harness/launcher/tui_attach.test.ts` what a session with and without an engine hands omp, each refusal
  line in full, and the order in which the machine is asked.
- `tests/run.rs`: the built program with `tests/fake_omp.sh` as omp and `tests/fake_sidecar.sh` as the scanner's
  Python: arguments, working folder and environment of omp for the three runs, the refusals with exit codes 1, 2
  and 127, `check`, `job` and the runs with a relative home folder, the signals, and that the proxy is stopped
  before the program exits (skipped without a working `/usr/bin/bwrap`). And `harness/launcher/tui_unattended.test.ts`: the web gate of
  `harness/omp/web_read_gate.ts` is run on Bun with the `LUCID_*` variables this program handed omp. These two
  tests print why they are skipped when there is no Bun on PATH or no `node_modules`, and fail then with
  `LUCID_BOTH_PROGRAMS` set.
- `tests/both_programs.rs`: the built program and `bun harness/launcher/lucid_acp.ts` started with the same
  variables, byte for byte, contained and not: exit code, omp's arguments, folder and environment. It needs Bun,
  a bubblewrap that works and `node_modules`. Without Bun or bubblewrap it fails with `CI` or
  `LUCID_BOTH_PROGRAMS` set; without the packages it fails with `LUCID_BOTH_PROGRAMS` set only; else it prints
  why and passes. CI installs the packages after the workspace's tests and runs both files again with
  `LUCID_BOTH_PROGRAMS=1`: with the packages there during the whole run, the tests of lucid-models that start a
  real omp run too, which the runner's 4 CPUs do not carry beside the others.
- `tests/golden_run.rs`: every mode of `native/fixtures/lucid-cli/run/` through `run::run_argv`. A difference to
  the TypeScript launcher is one of two kinds in which this program protects more (the sandbox program by its
  absolute path, folders the TypeScript's sandbox already shows made read-only), or it counts as looser, and the
  count has to be 0: a mount of a folder the TypeScript does not show is looser.
  The engine of a case is the test's own: what the attach gives the run for the reply in the file; the attach
  itself is compared in `tests/engine.rs`.
