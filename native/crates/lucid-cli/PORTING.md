# lucid-cli

The terminal program `lucid` (ADR-R012): a port of `harness/launcher/lucid_acp.ts`, one slice at a time. What is not
ported yet runs the TypeScript launcher on Bun (`src/delegate.rs`), so the program has every mode from the first slice
on.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/launcher/lucid_acp.ts` (`main`: which mode an argv is, the help text, `hub`, the usage line of `agent-firewall`, the `stats` branch; `assets`, `resolveOmp`, `launcherBun`) | `1874330c11ff0e5cabf6ca1d62393cec70e70fcc` | `2aa3af25` |
| `desktop/omp_bin.ts` (`bunIsolation`, `bunFlags`: the flags, not the folder they name) | `477365f2c94e7014bfb13a8ef624f7c5c09c75d8` | `2aa3af25` |
| `harness/runs/sandbox_exec.ts` (`resolveBackend`, `wrapForProfile`, `sandboxDisclosure`, `proxyChildEnv`, `BwrapBackend`, `seatbeltProfile`, `SeatbeltBackend`, `NoopBackend`, `installFolders`, `readOnlyRoots`, `pathCovered`, `bwrapExecRoot`, `bwrapHostBinds`, the two probes) | `d4298c19af63182777ebae21cd1a302675e526a3` | `fd19459c` |
| `harness/runs/profiles.ts` (`ProfileCaps` without `isolation`, `caps("trusted-local")`) | `00c149168365cbd13a9659b67cbedc66bf9e870c` | `fd19459c` |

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

## Tests

From `harness/launcher/lucid_acp.test.ts`: the help flags, the default to the session, `acp`, the relay host and
`--mode rpc`, `hub`, `assets`, `resolveOmp` (in `src/cli.rs` and `src/repo.rs`). The TypeScript tests pass runners
in and check which one ran; here `cli::mode` returns the mode. `tests/lucid.rs` runs the built program against
`tests/fake_bun.sh`: arguments, environment, working folder, exit code, the two signals, and the refusal without Bun.

## Sandbox (`src/sandbox/`)

`resolve_backend` picks bubblewrap on Linux and Seatbelt on macOS, each only when it is on PATH and a real probe run
passes; else the passthrough, which the caller discloses with `sandbox_disclosure`, or a refusal when the managed
policy requires isolation (`lucid_policy::managed_config`). `wrap_for_profile` returns the program, arguments and
variables to start, or the refusal. No mode calls it yet: the slice that starts omp does.

Deviations from the TypeScript:

- Windows has no backend here. `resolve_backend` answers there as the TypeScript does when no `lucid-appcontainer`
  helper and no MXC executor is found: the disclosed passthrough, or the refusal that names the helper. The
  AppContainer and MXC code of `sandbox_exec.ts` (arguments, grants, git and shell lookup, lane rules, the list of
  reasons a Windows runtime was passed over) is not ported.
- The home folder is a field of `SandboxCtx` and an argument of `install_folders`; the TypeScript asks the system
  where it is not given.
- `live_resolution` looks for `bwrap` and `sandbox-exec` in the absolute folders of PATH
  (`lucid_base::exe_path::program_path`); the TypeScript asks `Bun.which`. The plan names the program by its bare
  name, as the TypeScript's does.
- `SandboxProxy` has the proxy's address and its `resolv.conf`; `host` and `httpPort`, which no plan reads, are
  left out. `ProfileCaps` has no `isolation`.
- A backend is a value of `Backend`, not an object with `which` and a probe inside: `bwrap::available` and
  `seatbelt::available` take the two as arguments.
- `wrap_for_profile` refuses an empty argument list, where the TypeScript passthrough would start `undefined`.
- Paths are text handled as Node's `path.posix` handles them, on every host.

Tests: the resolve, bwrap, Seatbelt, folders and wrap cases of `harness/runs/sandbox_exec.test.ts` and the bwrap and
Seatbelt cases of `harness/runs/sandbox_start_folder.test.ts` (`src/sandbox/tests.rs`, `src/sandbox/folders.rs`); the
two launcher cases of `lucid_acp.test.ts` (a refusal under required isolation, the disclosed passthrough with the
same arguments) are held here at `wrap_for_profile` and come whole with the slice that starts omp.
`native/fixtures/lucid-cli/sandbox.json` holds what the TypeScript builds for ten fixed starts (bwrap arguments,
Seatbelt profile, variables: with and without a proxy, with DNS on port 53, a packaged install, an AppImage, names
that need escaping), every `resolveBackend` answer per platform, the disclosure lines and the refusals; the Rust must
equal each byte. `tests/sandbox_bwrap.rs` runs the bwrap plan for real on Linux: `/bin/true` starts, a write to the
workspace lands, a write to LUCID's own folder, to the start folder and to a folder outside the plan fails, and no
network interface but loopback is there. It prints why and passes on a host where bwrap is missing or cannot build a
sandbox.
