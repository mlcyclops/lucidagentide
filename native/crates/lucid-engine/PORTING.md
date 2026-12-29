# lucid-engine

The front door itself is new code. `src/usage/` is a port: the routes of the group `usage`
(`docs/parity/engine-owners.json`) and what they read. `src/voice/` answers the managed Whisper of the group `voice`
with `lucid_media`'s `whisper_*` modules, `src/skills/` the group `skills` with `lucid_skills::routes`, and
`src/reports/` the group `reports` with `lucid_workspace::repo_collect` and `lucid_features::{brief, evals}`.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/memory/obs_mirror.ts` (`readHarnessMirror`) | `55ae3bba4896c959ff1985cbc2fdedc81b026951` | `e9cd8d82` |
| `harness/memory/obs_path.ts` (`obsDbPath`) | `371a5b83d47c49847ba8f7d2a966c68a1316bcb0` | `e9cd8d82` |
| `desktop/workspace.ts` (`currentWorkspace`, `defaultWorkspace`) | `7190fb1459e3747c69a6e440fe9d96f67f10c67c` | `c7fbd4fe` |
| `desktop/settings_store.ts` (`settingsFile`) | `c4ed1314673dcfa6d0ba36cad736141d93b5bd7a` | `c7fbd4fe` |
| `harness/runs/sandbox_exec.ts` (`gitRootCandidates`, `discoverGitRoot`, `hostGitPath`) | `694478da8b353300d9d201061fa3f228c515138b` | `a5f9f4d6` |
| `desktop/dev.ts` (the routes this program answers, those of their groups only; the rest is passed on) | `7af581236c76dbd732081426bc68ffa4b1c55a30` | `c7fbd4fe` |
| `desktop/engine_recovery.ts` (the checks of the incident routes) | `781e1d37de8dbd352ff30c1abfdb04554dfb25ee` | `c7fbd4fe` |
| `desktop/lean_start.ts` (the idle times `src/start_line.rs` names) | `15221f0935bc4073c669c736baa454239096122f` | `c7fbd4fe` |

Sources that a module header or a file name points to and that this crate does not port:

| TypeScript source | |
|---|---|
| `desktop/collab/host.ts` | not ported: `src/skills/host.rs` is new code that shares the name |
| `desktop/usage_meter.ts` | not ported here: `lucid_models::usage_meter` has it |
| `desktop/parent_watch.ts` | not ported here: `src/parent.rs` calls the rule in `lucid_base::parent_watch` |
| `desktop/collab/link.ts` | not ported: `src/link.rs` is new code that shares the name |
| `desktop/controller/store.ts` | not ported: `src/usage/store.rs` is new code that shares the name |

Three more sources lie under `tools/`, which `tools/port_drift.ts` does not read: `memory_data.ts` at
`3c36e49987a6786ed3b06eb3af116500c2a541f2`, `session_metrics.ts` at `c13b1736ac98a712aa473f5c89b64622c3de4a76` and
`session_files.ts` at `3d41abd25613566ecf220c241df948f61a5773b3`. A change to one of them on `master` has to be
carried here by hand.

The routes come from `desktop/dev.ts`. The meter's parsing and view are `lucid_models::usage_meter`, the AI-written
lines `lucid_session::ailoc_read`. omp is started by the rules of `desktop/start_folder.ts`, ported in
`lucid_cli::start_folder`, and git by those of `desktop/host_git.ts`, ported in `lucid_workspace::host_git`.

## The group `usage`

The built-in table gives it to this program. It answers `/api/usage`, `/api/usage/limits`, `/api/budget`,
`/api/code-activity` and `/api/memory`, keeps the readings of the usage meter, and is the one writer of
`lucid-usage-ledger.json` and `lucid-code-activity.json` in `~/.omp/agent`. Every front door on a data folder may own
the group at once. One that starts while a TypeScript engine of somebody else runs leaves it to its own engine for that
run.

What it lends from the TypeScript engine (`lent` in the table, sent with the mark of the internal calls):

| Request | Why |
|---|---|
| `POST /api/usage/limits/report` | The sender is a held lane or an agent, and only the engine that started them can check which. It checks and answers; this program keeps the reading when the answer says it was taken. A report over 64 KiB, or of unknown length, is passed on and not kept here. |
| `GET /api/memory`, sometimes | The harness memory is in a DuckDB file. This program reads the summary the gate writes beside it. When there is a database and the summary is missing or older than the database or its log, the request is passed on. |

For `/api/memory` it also asks which session is open (`GET /api/session/busy`, a route of the group `center`).
`/api/ratelimits` is not of this group: it belongs to `settings`, whose keys and settings it uses.

What goes on in the TypeScript engine while it does not own the group:

- Every request of the group but the lent ones gets 409 `not_owner`.
- It still reads the transcripts and the usage ledger to pick a model, for Skill Studio, the knowledge graph and its
  ingest (`usageLedger`). Those answer as before and write nothing: the save asks `mustOwn("usage")`, and a refused
  save is dropped.
- The web dashboard and the memory view of the terminal (`tools/web/data.ts`, `tools/memory_tui.ts`) are programs of
  their own. They read the memory view and write neither file.

Way back: `--owners` with `{"usage": "typescript"}` gives the group to the TypeScript engine, at the start or, for a
running front door, with the line `owners` on standard input. Each engine reads the files the other wrote. The Rust app
passes no owners file: there `LUCID_ENGINE_DIRECT=1` starts the engine without the front door, which then owns
everything.

Beside a second LUCID the way back does not happen: while another front door has the group, the TypeScript engine does
not start with it. A running front door then goes on with the last owners that worked. At its start it falls back to
the built-in table after two tries. An older release of the Rust app that starts while this one runs on the folder ends with a message and does not start: its engine finds
a group in use that this program holds.

`bun native/crates/lucid-engine/tests/real_usage.ts` (its first lines say how) shows all of this with the real engine.

## The group `voice`

Answered here when the table gives `voice` to this program: `/api/whisper/status`, `POST /api/whisper/install`,
`start`, `stop` and `remove`, with the answers of `desktop/dev.ts`, and the files under `~/.omp/whisper`.
`/api/voice-settings` and `/api/voice/endpoints*` belong to the group `settings`, because they write `lucid-gui.json`.

The group cannot move yet, because of the server. The TypeScript engine starts a whisper-server for a lent
`/api/transcribe` although it gave the group up (`whisperOnDemand` in `desktop/dev.ts`; `mustOwn` guards the download
of a model there, not the start of the server), and `stop` here does not reach that server.

| Request | Why the TypeScript engine answers it; the table lends it |
|---|---|
| `GET /api/voices`, `POST /api/tts/speak`, `POST /api/transcribe` | Keys, sign-ins, the lockdown and its audit; Whistle runs its model in the engine. |

What a start does not do here, and the TypeScript engine does:

- It does not point the STT at the server (`setSttUrl`): that is a write of `lucid-gui.json`. The log says so.
- The server is not started at this program's start, nor for the first clip and stopped when idle
  (`docs/parity/lean-start.md`): both belong to `/api/transcribe`.

The server this program started ends with it, on a stop signal, the end of its parent or an error; a start under way
then is waited for and ended, and no new one begins. A relative `LUCID_WHISPER_BIN` is read from the TypeScript
engine's folder, its working folder. Downloads use the system `curl` (HTTPS only, `~/.curlrc` not read), and memory
comes from `/proc/meminfo`, `sysctl hw.memsize` or `GlobalMemoryStatusEx`. An upload over the limit is answered with
413 and one that stands still with 408, as for requests that are passed on.

## The group `skills`

Answered here when the table gives `skills` to this program: its 13 routes, the Skill Studio draft among them, with
the answers of `desktop/dev.ts`. The routes are `lucid_skills::routes`; `src/skills/` gives them what is around them.
The UI token counts in the header only. `/api/skill/activated`, `/api/left-out` and `/api/skill` are of the group
`center` and stay with the TypeScript engine.

A request takes a guard (`owner_switch::Guards`) once its body is in and holds it until its work is done, so a change
of owner waits for it. One whose body ends while a change is made waits for that change, and is refused when the group
has gone.

The gate is asked here: the same Python scanner, through `lucid_base::scanner_sidecar`. The rest is asked of the
TypeScript engine:

| What | How, and without an answer |
|---|---|
| The skills omp would load | `/internal/skills/discover`; the list is empty |
| The names in use, hidden skills included, for a draft | `/internal/skills/discover` with `names`; the draft is refused |
| A refusal, for the Security panel | `/internal/security/block`, with `reason` and `findings` cut to 4,000 characters; one that did not reach the engine is kept and sent once an engine is up (`docs/parity/internal-calls.md`, "Once"); one request waits 30 s for all its records; the refusal stands and the log names the tool only |
| What became of a drafted command | `/internal/command/event`, with the reason cut to 300 characters; kept in the same way; logged |
| Restarting the agent after a switch | `/internal/agent/restart`; logged, the switch is stored |
| Whether a chat turn runs | `GET /api/chat/status` with the UI token; no answer counts as a running turn |

The TypeScript engine copies an old settings file to its new place when it starts (`migrateLegacySettings`). Until it
has come up once in this run, a route that works on the current workspace answers as a request to an engine that is
starting (503, `engine_down`).

Differences from the TypeScript engine, beside those in the `PORTING.md` of `lucid-skills`:

- A turn can start between the question about it and the restart of the agent. In the TypeScript engine they are one
  step.
- The organization's policy is read at each publish; the TypeScript engine reads it once.
- A remote publisher that the private add-on registers inside the TypeScript process is not known here, so its target
  answers that no publisher is configured.
- One scanner process answers every route, one text at a time; the TypeScript engine starts one in each module that
  scans.
- Settings that are damaged and have no copy answer `internal error`; the TypeScript engine goes on with defaults.

## The group `incidents`

The built-in table gives it to this program. It answers `/api/incidents`, `/api/incidents/report`,
`/api/incidents/seen` and `/api/incidents/update` over the records in `<data folder>/incidents`, and deletes what lies
beyond the newest `INCIDENT_KEEP` ("Differences"). Every front door on a data folder may own the group at once. One that
starts while a TypeScript engine of somebody else runs leaves it to its own engine for that run. In the other order, a
TypeScript engine that was given no owners (the Electron app) and starts while a front door runs on the folder does not
start: its message says to quit every LUCID that uses the folder.

What goes on in the TypeScript engine while it does not own the group:

- Every route of the group gets 409 `not_owner`.
- It records each new incident, such as that of an agent that died, and deletes none.
- `/api/recovery/state`, a route of the group `center`, reads the unseen incidents and writes nothing.

Way back: `--owners` with `{"incidents": "typescript"}` gives the group to the TypeScript engine, at the start or, for a
running front door, with the line `owners` on standard input. Each engine reads the files the other wrote. The Rust app
passes no owners file: there `LUCID_ENGINE_DIRECT=1` starts the engine without the front door, which then owns
everything.

Beside a second LUCID the way back does not happen: while another front door has the group, the TypeScript engine does
not start with it. A running front door then goes on with the last owners that worked. At its start it falls back to
the built-in table after two tries.

`bun native/crates/lucid-engine/tests/real_incidents.ts` (its first lines say how) shows an agent's death recorded, the
four routes and the way back with the real engine.

## The group `reports`

Answered here when the table gives `reports` to this program: its 14 routes, with the answers of `desktop/dev.ts`.
`HEAD` and a request without the UI token are answered here too. The table lends the rest:

| Request | Why the TypeScript engine answers it |
|---|---|
| Archive, restore and delete of an After-Action Report | The files are in `<workspace>/.omp/loops`, which `center` writes. |
| `GET /api/compliance/report` | It describes the vault, the crypto module and the audit of the engine that writes them. |

What this program asks the engine it started, over its socket file:

| What | How, and without an answer |
|---|---|
| The names of the saved keys, which git never sees | `GET /api/vault/list` with the UI token. Without an answer no git runs, and the brief and the picker answer as a request that could not be passed on: `engine_down` while the engine is not running, `engine_no_answer` when it breaks off or takes over 30 s |
| The speech of the podcast | `POST /api/tts/speak`, one per turn, with the mark of a lent route |
| A clone | `/internal/workspace/clone` |
| The audit record of a fetch or a PR list | `/internal/security/event`; one that did not reach the engine is kept and sent once an engine is up (`docs/parity/internal-calls.md`) |
| `reportRepos` | the settings link (`src/settings_link.rs`), confirmed before the answer |

The last brief's update is kept in memory, as the engine does, for the two exports and the audio. Until the
TypeScript engine has come up once in this run, a route that reads the settings or the workspace answers 503
(`engine_down`), for the reason given for `skills`. The report copies are cleaned each time this program gets the group, and a young one again 60 s later if it still has
it.

A route that runs git or writes a file takes a guard (`owner_switch::Guards`) once its body is in and holds it to the end
of its work, and so does each look at the copies. A change of owner is made only when no guard is out, with the
TypeScript engine running until then. The collector's git runs are not ended for it, so a change waits for a long
collection to end.

Differences from the TypeScript engine, beside those of `lucid-workspace`, `lucid-features` and `lucid-media`:

- The audio comes from `/api/tts/speak`, not from a backend of this route. ElevenLabs answers MP3 there, so its podcast
  is the MP3 parts one after the other (`audio/mpeg`), not a WAV. An engine that cannot speak answers with that route's
  reason: a speech server that is not running is named so, not `TTS unavailable`. A turn over 8000 UTF-16 units is cut.
- The speech server's address in the note is read from this program's environment.
- A move of a brief with a body over 64 KiB is refused with 413. A body of unknown length is read up to that.
- Settings that are damaged and have no copy answer `internal error`; the TypeScript engine goes on with defaults.
- A setting the owner does not confirm is said in `data.error` of `/api/report/repos/add`, beside the list.
- A `PROGRESS.md` or `DECISIONS.md` that is not a regular file is not read.
- A relative path of a picked repository is read from two folders: its logs from the TypeScript engine's, its git from
  this program's. The picker gives full paths.

Tests: `tests/reports_door.rs` (each route before a stand-in, the three tests of `desktop/report_copy.test.ts` that are
about the brief among them: one branch's log, the settings that are not read, the line totals) and
`tests/reports_live.rs` (all 14 routes beside the real `desktop/dev.ts`, answers and files; by hand).

## Differences

- There is no file watcher. The session folder is walked at most every 15 seconds, and between walks the files written
  in the last 30 seconds and their folders are looked at again. A new session in a folder without recent work shows up
  to 15 seconds late.
- Two transcripts with the same file time are ordered by path.
- A count in a transcript that is not a number counts as nothing.
- A line of a transcript that is not an object is left out.
- An entry of the remembered ledger that is not whole is read again from its transcript.
- A transcript line over 64 MiB is left out.
- Git for the code activity is given only `PATH`, `HOME`, `XDG_CONFIG_HOME` and `LD_LIBRARY_PATH` of this program's
  environment, `DEVELOPER_DIR` on macOS, and on Windows what git needs beside them. The TypeScript engine gives it its
  environment without the tokens and keys. A `git` on the `PATH` that is a shim needing a variable of its own (a
  version manager's, for example) fails here: its repositories are left out and the log says so.
- A repository that borrows the objects of another one (`git clone --shared`, `--reference`) is left out of the code
  activity; the TypeScript engine counts it.
- omp is not asked for the compaction settings, and the view shows none, when LUCID's start folder cannot be trusted:
  the data folder or one above it can be written by others, leads into `~/.omp`, or the home folder or omp's agent
  folder is not absolute (`lucid_cli::start_folder::lucid_start`). The TypeScript engine starts it for a data folder
  that the group may write. The Rust app makes its data folder for the user alone.
- Each of the two files is written under the common lock (`locks/usage-write.lock` beside them) and synced before the
  rename.
- The workspace is read without repairing. At the first read a damaged settings file counts as its `.bak`, and without
  one is refused (`reports` answers `internal error`). After a good read the copy read last counts while the file is
  damaged, where the TypeScript engine takes `.bak`, or without one the default workspace. The file is not copied out of
  `~/.omp` here; the app and the TypeScript engine do that at start.
- The incidents beyond the newest `INCIDENT_KEEP` are deleted each time this program gets the group and before
  `GET /api/incidents` answers. The TypeScript engine deletes only when it records one, which this program never does.
- `seen`, `update` and that deleting run under the lock `incidents-write` in the incident folder, since several front
  doors can own the group. When it is not free within 2 seconds, `seen` answers false and `update` null, and nothing is
  deleted.

## Comparing before a switch

`LUCID_ENGINE_COMPARE=1` turns it on; it is off otherwise. While the TypeScript engine owns the group (given back with
`--owners`), each of its reads is asked a second time with `x-lucid-compare: 1`, answered here from copies of the two
files in `<data folder>/engine-compare/`, and compared. A read that starts work (`/api/code-activity?count=1`) is not
repeated. The log names where two answers differ and never what is there. `ALLOWED` in `src/compare.rs` lists what may
differ.

Writes are compared by the tests: `src/usage/differential.rs` runs this module and the TypeScript on the same
generated files and compares answers and files byte for byte.

## Switching

The table is built into the program. `--owners FILE` names a JSON object from group to owner that counts before it, so
a switch and the way back need a restart and no build. It is read at the start. The TypeScript engine has to be told
the same owners.

## Tests

`cargo test -p lucid-engine` needs `bun`, `git` and `python3` on the PATH and no installed packages: the tests that run
TypeScript replace the DuckDB module with an empty one. `tests/skills_live.rs` compares the group `skills` with the real
`desktop/dev.ts` and runs by hand (its head says how).
