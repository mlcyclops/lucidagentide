# lucid-cli fixtures

Files the TypeScript launcher (`harness/launcher/lucid_acp.ts`) wrote. The tests of `native/crates/lucid-cli` compare
the Rust program with them.

`export.ts` writes `help.txt`, the `stats*` files (from `session.jsonl`) and `check.json`. `export_run.ts` writes the
folder `run/`, one file per mode.

## Regenerating

From the repo root:

```sh
~/.bun/bin/bun install --frozen-lockfile
~/.bun/bin/bun native/fixtures/lucid-cli/export.ts
~/.bun/bin/bun native/fixtures/lucid-cli/export_run.ts
```

Both scripts overwrite their files, and `export_run.ts` removes `run/` first. Afterwards
`git diff native/fixtures/lucid-cli` is what changed in the TypeScript since the files were last written. A mode added
to `CASES` in `export_run.ts` also needs its name in the `modes!` list of
`native/crates/lucid-cli/tests/golden_run.rs`; a test there fails while the two differ.

`export_run.ts` stops when the checkout lies under `/tmp`. It builds its fixture folders beside itself, and the
sandbox treats LUCID's own folders under `/tmp` differently (one more bind), which would end up in the files. The
Rust test builds its folders under the build folder for the same reason.

## What a file in `run/` holds

`export_run.ts` calls the launcher's `main(argv, env, deps)` in a process that was started the way `lucid` is: with
the fixture environment and the workspace as its working folder. The spawn, the scanner probe, the sandbox lookup,
the egress proxy and the engine are replaced, so nothing is started and no port is opened.

| Field | Content |
| --- | --- |
| `source.sha` | the staging commit the launcher was read at: the merge base of the checkout with `origin/staging/rust-integration` |
| `mode` | the file's name |
| `argv` | the arguments after `lucid` |
| `env` | the environment `lucid` was started with, the same eight names in every file |
| `cwd` | the folder `lucid` was started in |
| `stubs` | what stood in for the scanner, the repo's files, the sandbox, the proxy and the engine (below) |
| `calls` | the replaced parts in the order the launcher called them: `preflight`, `attach`, `proxy`, `spawn`, `detach` |
| `spawn` | `cmd`, `args` and `cwd` of the child, and `env`; `null` when the launcher refused |
| `spawn.env` | the child's environment as its difference to `env`: `set` (new names), `changed` (`from` and `to`), `removed` (with the value they had) |
| `stderr` | the lines the launcher wrote to stderr |
| `exit` | the exit code; the replaced child always ends with 0 |

`stubs`:

| Field | Content |
| --- | --- |
| `preflight` | `null`: the scanner probe passes. A string: it fails with that reason |
| `absent` | files of the fixture repo that were taken away before the run |
| `sandbox` | `none`: no bwrap on `PATH`. `bwrap`: a working one. `required`: none, and the managed policy requires isolation |
| `proxy` | the port of the egress proxy, or `null` when it did not come up or was not asked for. It has no `resolv.conf` |
| `engine` | the engine's answer to the attach (`clientId`, `env`, `capabilities`), or `null`: no engine is found and none starts |

The launcher's own step before the scanner probe, `resolveScannerEnv`, runs in every mode, so `LUCID_SCANNER_DIR` is
in `spawn.env.set`. The fixture repo has no Python, so `SCANNER_PYTHON` is not.

## Placeholders

Paths differ from machine to machine, so the files name them by placeholder. The fixture folders lie like this, and
a reader has to lay its own out the same way, because the sandbox arguments depend on which folder holds which:

| Placeholder | Folder or file | In the fixture |
| --- | --- | --- |
| `<repo>` | the repo LUCID runs from | `<root>/repo`: a copy of `harness/omp`, and omp as `node_modules/.bin/omp`, a link to a script that names Bun |
| `<home>` | the home folder (`HOME`) | `<root>/home`, with an empty `bin` as the only folder on `PATH` |
| `<ws>` | the workspace | `<root>/ws` |
| `<start>` | the start folder | `<home>/data/omp-start`; `LUCID_DATA_ROOT` is `<home>/data` |
| `<bun>` | the Bun omp runs on (`LUCID_BUN_BIN`) | `<home>/.bun/bin/bun`, an empty executable file |
| `<platform>` | Node's name for the platform, in the line that says exec is not isolated | `linux` or `darwin` |

A reader replaces the longer path first: the start folder and the Bun lie inside the home folder.

## Modes

| File | Started as | Replaced parts |
| --- | --- | --- |
| `session_bare` | `lucid` | defaults: probe passes, no bwrap, no engine |
| `session_prompt` | `lucid -p x` | defaults |
| `session_resume` | `lucid --resume fixture-session` | defaults |
| `session_session_id` | `lucid --session-id fixture-session` | defaults |
| `session_continue` | `lucid -c` | defaults |
| `session_attended` | `lucid --attended` | defaults |
| `session_no_engine` | `lucid --no-engine` | defaults; the engine is not asked for |
| `session_attached_headless` | `lucid` | an engine without a window answers |
| `session_attached_window` | `lucid` | an engine with a window, Creator and the code graph answers |
| `acp` | `lucid acp` | defaults |
| `acp_isolate` | `lucid acp --isolate` | defaults |
| `rpc` | `lucid --mode rpc` | defaults |
| `refused_foreign_extension` | `lucid -e mine.ts` | defaults; exit 2 |
| `refused_missing_overlay` | `lucid` | `harness/omp/cache_config.yml` is absent; exit 1 |
| `refused_preflight` | `lucid` | the probe fails; exit 1 |
| `refused_no_omp` | `lucid` | `node_modules/.bin/omp` is absent; exit 1 |
| `refused_sandbox_required` | `lucid` | the policy requires isolation and there is no bwrap; exit 1 |
| `sandbox_bwrap_proxy` | `lucid` | a working bwrap, the proxy on port 43128 |
| `sandbox_bwrap_network_off` | `lucid` | a working bwrap, the proxy does not come up |

The session's lines on stderr start with `[lucid tui]` in these files. The Rust program writes `[lucid]` (ADR-R012
point 10), and `golden_run.rs` expects that in place of the TypeScript's prefix. Nothing else is translated.
