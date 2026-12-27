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
- While the child runs, SIGTERM and SIGHUP are passed on to it, and SIGINT is left to the terminal, which sends it
  to the child as well. A child that a signal ended gives exit code 128 plus the signal.
- `stats`: the numbers print as `JSON.stringify` prints them (`121984`, not `121984.0`). The home folder and the
  working folder are arguments of `stats::render`. What `lucid_features::session_metrics` does differently is in that
  crate's `PORTING.md`.
- `assets` and `resolve_omp` take the repo and the home folder as arguments. `resolve_omp` has no caller yet: the
  slices that start omp call it.
- Not ported in this slice: `userDataDir` (the scanner's Python lookup needs it, with the preflight).
- The start of omp (`src/start_folder.rs`, `src/omp_launch.rs`) has no caller yet: the session modes still run the
  TypeScript launcher. The slice that starts omp calls `lucid_start`, `omp_session_launch` and `in_workspace`.
- The start folder is an argument: `bun_flags(start)`, `omp_launch(bin, bun, repo, start)`. The TypeScript checks the
  folder again each time it names one of its files; here the caller checks it once (`lucid_start`) and passes it on.
  The repo and Bun are arguments too; no Bun (`None`, or a name that is not an absolute path of a file that is there)
  starts omp as `[omp]`.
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
  (`$constructor`) is filled with nothing here.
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
