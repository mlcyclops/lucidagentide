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
| `harness/runs/sandbox_exec.ts` (`gitRootCandidates`, `discoverGitRoot`, `hostGitPath`) | `7631a99da3b08e3710e516b43d9d8ccc9e5abfba` | `e9cd8d82` |
| `desktop/workspace.ts` (`currentWorkspace`, `defaultWorkspace`) | `7190fb1459e3747c69a6e440fe9d96f67f10c67c` | `c7fbd4fe` |
| `desktop/settings_store.ts` (`settingsFile`) | `c4ed1314673dcfa6d0ba36cad736141d93b5bd7a` | `c7fbd4fe` |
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
`9cb9e2bef8657b6d9f174c7177304c101456b61f`, `session_metrics.ts` at `c13b1736ac98a712aa473f5c89b64622c3de4a76` and
`session_files.ts` at `3d41abd25613566ecf220c241df948f61a5773b3`. A change to one of them on `master` has to be
carried here by hand.

The routes come from `desktop/dev.ts`. The meter's parsing and view are `lucid_models::usage_meter`, the AI-written
lines `lucid_session::ailoc_read`.

## What stays with the TypeScript engine when this program owns the group

| Request | Why |
|---|---|
| `/api/ratelimits` | It reads and writes a setting and calls the providers with the stored keys. Settings and keys move with their own groups. |
| `POST /api/usage/limits/report` | The sender is a held lane or an agent, and only the engine that started them can check which. It checks and answers; this program keeps the reading when the answer says it was taken. A report over 64 KiB, or of unknown length, is passed on and not kept here. |
| `/api/memory`, sometimes | The harness memory is in a DuckDB file. This program reads the summary the gate writes beside it. When there is a database and the summary is missing or older than the database or its log, the request is passed on. |
| `GET /api/session/busy` | Asked by this program to learn which session is open, for `/api/memory`. |

So the TypeScript side of the switch has to keep answering these, the two that are posts included. Neither writes one
of the group's two files.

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

A request takes the group's guard once its body is in and holds it until its work is done, so a change of owner waits
for it, and one whose body ends after the group has gone is refused.

The gate is asked here: the same Python scanner, through `lucid_base::scanner_sidecar`. The rest is asked of the
TypeScript engine:

| What | How, and without an answer |
|---|---|
| The skills omp would load | `/internal/skills/discover`; the list is empty |
| A refusal, for the Security panel | `/internal/security/block`, once more when it did not reach the engine, with `reason` and `findings` cut to 4,000 characters; one request waits 30 s for all its records; the refusal stands and the log names the tool only |
| What became of a drafted command | `/internal/command/event`, with the reason cut to 300 characters; logged |
| Restarting the agent after a switch | `/internal/agent/restart`; logged, the switch is stored |
| Whether a chat turn runs | `GET /api/chat/status` with the UI token; a turn counts as running |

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
| The audit record of a fetch or a PR list | `/internal/security/event`; one the engine did not get is sent once more after 1 s, and the log says when it is lost |
| `reportRepos` | the settings link (`src/settings_link.rs`), confirmed before the answer |

The last brief's update is kept in memory, as the engine does, for the two exports and the audio. Until the
TypeScript engine has come up once in this run, a route that reads the settings or the workspace answers 503
(`engine_down`), for the reason given for `skills`. The report copies are cleaned each time this program gets the group, and a young one again 60 s later if it still has it.
A look at the copies takes the guard below.
A route that runs git or writes a file takes the group's guard once its body is in and holds it to its end
(`owner_switch`). A change of owner waits up to 30 s for it, with the TypeScript engine still running, and is then
refused: the collector's git runs are not ended for it, so a long collection has that effect.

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

`LUCID_ENGINE_COMPARE=1` turns it on; it is off otherwise. While the TypeScript engine owns the group, each of its
reads is asked a second time with `x-lucid-compare: 1`, answered here from copies of the two files in
`<data folder>/engine-compare/`, and compared. A read that starts work (`/api/code-activity?count=1`) is not repeated.
The log names where two answers differ and never what is there. `ALLOWED` in `src/compare.rs` lists what may differ.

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
