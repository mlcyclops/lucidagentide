# lucid-cli

The terminal program `lucid` (ADR-R012): a port of `harness/launcher/lucid_acp.ts`, one slice at a time. What is not
ported yet runs the TypeScript launcher on Bun (`src/delegate.rs`), so the program has every mode from the first slice
on.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`main`: which mode an argv is, the help text, `hub`, the usage line of `agent-firewall`, the `stats` branch; `assets`, `resolveOmp`, `launcherBun`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `2aa3af25` |
| `desktop/omp_bin.ts` (`bunIsolation`, `bunFlags`: the flags, not the folder they name) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `2aa3af25` |
| `desktop/start_folder.ts` (`src/start_folder.rs`: `startRoot`, `startFolder` and its check, `startBunfig`, `startTsconfig`, `userHome`, the env file reader, `ompFolders`, the user's own names, `assertNoProjectValues`, `startEnv`, `lucidStart`, `headLength`, `inWorkspace`) | `2a78495f8eb7a7bf669db4cba658eb6fb75e308e` | `fd19459c` |
| `desktop/omp_bin.ts` (`src/omp_launch.rs`: `bunIsolation`, `bunFlags` with the start folder's files, the POSIX half of the shim reader, `ompLaunchArgv`, `ompLaunch`, `ompSessionLaunch`, `ompEntryOf`, `ompHeadLength`) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `fd19459c` |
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
- The start of omp (`src/start_folder.rs`, `src/omp_launch.rs`) has no caller yet: the session modes still run the
  TypeScript launcher. The slice that starts omp calls `lucid_start` and `omp_session_launch`.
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
  through a link (`lucid_start` without a root). The TypeScript compares the names only.
- Newly refused, where the TypeScript starts: a `HOME` that is not an absolute path, or an omp agent folder
  (`PI_CODING_AGENT_DIR`, from the environment or the user's env files) that is not (`lucid_start`,
  `assert_no_project_values`). The message names the variable. The TypeScript reads such a folder from the working
  folder (`relative_folders` in `start.json`). `start_env` alone reads no `.env` from such a folder.
- Newly refused, where the TypeScript starts: an omp that is a Bun script when there is no Bun (`omp_session_launch`
  with `None`). The TypeScript starts it on the Bun it runs on. On Windows, where the shim is not read, any omp with
  an `omp.bunx` beside it is refused.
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
  absolute path of a file that is there); `omp_session_launch` does so only for a name, as said above for `None`.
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
- The Windows half is not ported, as the program is for Linux and macOS: the `omp.exe` and `omp.bunx` shim is not
  read (omp starts as `[omp]` there), and paths are resolved by the POSIX rules. `start_root` and
  `assert_no_project_values` keep their platform argument.

## Tests

From `harness/launcher/lucid_acp.test.ts`: the help flags, the default to the session, `acp`, the relay host and
`--mode rpc`, `hub`, `assets`, `resolveOmp` (in `src/cli.rs` and `src/repo.rs`). The TypeScript tests pass runners
in and check which one ran; here `cli::mode` returns the mode. `tests/lucid.rs` runs the built program against
`tests/fake_bun.sh`: arguments, environment, working folder, exit code, the two signals, and the refusal without Bun.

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
