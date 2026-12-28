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
- An install is expected to be a whole checkout or package in a folder of its own, outside the folders that sessions
  work in.
- Bun: `LUCID_BUN_BIN`, else the file `<repo>/../runtimes/bun`, else the `bun` in an absolute folder of PATH. The TypeScript's
  last choice is the Bun it runs on, which this program does not have. Without a Bun a mode that is not ported
  refuses with one line and exit 1. A `LUCID_BUN_BIN` that is not an absolute path refuses too.
- The Bun flags of the TypeScript launcher's start name `harness/omp/empty_bunfig.toml` and
  `harness/omp/empty_tsconfig.json`, the files `harness/omp/omp_bun` names, where `bunFlags` names the two files of
  LUCID's start folder. The start folder (`desktop/start_folder.ts`) comes with the slice that ports the start of omp.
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
- `assets` and `resolve_omp` take the repo and the home folder as arguments. `resolve_omp` has no caller yet: the
  slices that start omp call it.
- `userDataDir` is in `src/preflight.rs`, with the scanner's Python lookup.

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
- `harness/security/scanner_client.test.ts`: the four `chooseSidecarDir` cases, with the notes compared in full;
  the stale `LUCID_SCANNER_DIR` and the no-folder cases run against a started sidecar in `tests/preflight.rs`.
  `harness/security/scanner_process.test.ts`: the three `scannerSpawnSpec` cases (`src/scanner_probe.rs`).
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
