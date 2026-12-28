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
## Environment (`src/repo.rs`)

`process_env` keeps every variable: what is not Unicode in a name or a value shows as U+FFFD, as Bun shows it to the
TypeScript. A value that then names nothing is refused by what reads it, where leaving the variable out would take
the default. A name that had to be changed never replaces a variable that has it exactly. The sandbox reads PATH
itself, byte for byte. `tests/env_bytes.rs` starts a child with such values.

## Sandbox (`src/sandbox/`)

`resolve_backend` picks bubblewrap on Linux and Seatbelt on macOS, each only when it is on PATH and a real probe run
passes; else the passthrough, which the caller discloses with `sandbox_disclosure`, or a refusal when the managed
policy requires isolation (`lucid_policy::managed_config`). `wrap_for_profile` returns the program, arguments and
variables to start, or the refusal. No mode calls it yet: the slice that starts omp does.

Deviations from the TypeScript:

- Windows has no backend here. `resolve_backend` answers there as the TypeScript does when no `lucid-appcontainer`
  helper and no MXC executor is found: the disclosed passthrough, or the refusal that names the helper. When a
  `lucid-appcontainer` helper is found it refuses, with or without a policy, because this program cannot start
  the helper. The AppContainer and MXC code of `sandbox_exec.ts` (arguments, grants, git and shell lookup, lane
  rules, the list of reasons a Windows runtime was passed over) is not ported.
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
- `SandboxCtx.hidden` names files the child is kept from reading and writing; the TypeScript has no such list.
  bubblewrap puts `/dev/null` over each one that exists at the start, after every mount that could show it. It does
  not cover a file that appears later, nor one put in a hidden file's place by a rename while the child runs.
  Seatbelt denies `file-read*` and `file-write*` on each name after the allows, and the removal or renaming of the
  folders above it; a file that is not there at the start is covered under the name as given. A relative path, a
  path that ends in `/`, and anything that exists and is not a regular file are a refusal. The passthrough hides
  nothing. With an empty list the plan is unchanged.
- More folders are read-only than in the TypeScript's plan: those of `SandboxCtx.read_only` (for the programs the
  next start trusts), and the folder of the program a start names when it lies inside the home folder. A folder
  that is the home folder or holds it is left out.
- `SandboxProxy` has the proxy's address and its `resolv.conf`; `host` and `httpPort`, which no plan reads, are
  left out. `ProfileCaps` has no `isolation`.
- A backend is a value of `Backend`, not an object with `which` and a probe inside: `resolve_backend` takes the
  lookup and the probe.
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
network interface but loopback is there, and a hidden file under home cannot be read. It prints why and passes on a
host where bwrap is missing or cannot build a sandbox. `tests/sandbox_path.rs` puts a `bwrap` and a `true` in the
working folder with `.` first on PATH: neither is started, and a `bwrap` that only a relative folder provides is a
refusal. `tests/sandbox_bytes.rs` has `/bin/bash` set a PATH with an entry that is not text: the system's `bwrap`
is found behind it, and one inside it is a refusal.

The differential test (`src/sandbox/differential.rs`) runs the 1520 `decisions` of `sandbox.json` (four
platforms, with and without the policy, the sandbox program missing, not working and working; on Linux and macOS
also the program only in a relative folder or only in the home folder, and one of the user's own ahead of a system
one that does not work; on Linux also no `true` program, and a `true` of the user's own ahead of the system's;
three profiles, no proxy, a proxy and a proxy with DNS on port 53, a program outside and inside the home folder and
none, the workspace outside and inside the home folder) through the Rust and compares each answer with the
TypeScript's, and the 27 `linked` starts of a folder layout with links made on disk. It fails on any case where the
Rust lets more through: a start where the TypeScript refuses, a start that is not contained where the TypeScript's
is, a plan with a network, a visible path, a writable path, a mount that may be skipped or a missing rule that the
TypeScript's plan does not have, or another refusal sentence. `src/sandbox/differential_selftest.rs` checks that
the comparison says so for each of these. It also fails when the Rust is stricter in a way that is not one of the
six listed kinds, read
from what differs:

1. an empty argument list is refused;
2. Windows with a `lucid-appcontainer` helper installed is refused;
3. a `bwrap` that cannot be tried for want of a `true` program is refused;
4. a sandbox program only where it is not trusted to be started is refused: in a relative folder of PATH, in a
   folder whose name is not text, where the current user, a group or others can write it (for root: not root's
   own, or in the home folder or the workspace), for `sandbox-exec` anywhere but `/usr/bin`, or a lookup answer
   that is not absolute;
5. a sandbox that does not start while PATH has another program that is not run is refused;
6. the folder of a program inside the home folder is read-only.

A managed policy that is present and cannot be used requires isolation on both sides. `SandboxCtx.hidden` is not
in the grid, because the TypeScript has no counterpart. `native/fixtures/lucid-cli/sandbox_export.test.ts`
(`bun test`) fails when `sandbox.json` is not what the TypeScript builds today.
