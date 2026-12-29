# lucid-engine

The front door itself is new code. `src/usage/` is a port: the routes of the group `usage`
(`docs/parity/engine-owners.json`) and what they read. `src/voice/` answers the managed Whisper of the group `voice`
with `lucid_media`'s `whisper_*` modules.

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `harness/memory/obs_mirror.ts` (`readHarnessMirror`) | `55ae3bba4896c959ff1985cbc2fdedc81b026951` | `e9cd8d82` |
| `harness/memory/obs_path.ts` (`obsDbPath`) | `371a5b83d47c49847ba8f7d2a966c68a1316bcb0` | `e9cd8d82` |
| `harness/runs/sandbox_exec.ts` (`gitRootCandidates`, `discoverGitRoot`, `hostGitPath`) | `7631a99da3b08e3710e516b43d9d8ccc9e5abfba` | `e9cd8d82` |

Sources that a module header or a file name points to and that this crate does not port:

| TypeScript source | |
|---|---|
| `desktop/dev.ts` | not ported as a module: `src/usage/` and `src/voice/` answer their groups' routes only, the rest is passed on |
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

`bun native/crates/lucid-engine/tests/real_usage.ts` (its first lines say how) shows all of this with the real engine.

## The group `voice`

Answered here when the table gives `voice` to this program: `/api/whisper/status`, `POST /api/whisper/install`,
`start`, `stop` and `remove`, with the answers of `desktop/dev.ts`, and the files under `~/.omp/whisper`. The group
cannot move yet: the rest of it writes `lucid-gui.json`, a file of the group `settings`, or needs the stored keys, the
sign-ins in `agent.db` and the CUI lockdown.

| Request | Why it stays with the TypeScript engine |
|---|---|
| `/api/voice-settings`, `POST /api/voice/endpoints/import`, `activate`, `remove` | They write the voice settings in `lucid-gui.json`. |
| `/api/voice/endpoints` | It imports what the handoff folder holds into `lucid-gui.json`. |
| `/api/voices`, `POST /api/tts/speak`, `POST /api/transcribe` | Keys, sign-ins, the lockdown and its audit; Whistle runs its model in the engine. |

What a start does not do here, and the TypeScript engine does:

- It does not point the STT at the server (`setSttUrl`): that is a write of `lucid-gui.json`. The log says so.
- The server is not started at this program's start, nor for the first clip and stopped when idle
  (`docs/parity/lean-start.md`): both belong to `/api/transcribe`.

The server this program started ends with it, on a stop signal, the end of its parent or an error; a start under way
then is waited for and ended, and no new one begins. A relative `LUCID_WHISPER_BIN` is read from the TypeScript
engine's folder, its working folder. Downloads use the system `curl` (HTTPS only, `~/.curlrc` not read), and memory
comes from `/proc/meminfo`, `sysctl hw.memsize` or `GlobalMemoryStatusEx`. An upload over the limit is answered with
413 and one that stands still with 408, as for requests that are passed on.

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

`cargo test -p lucid-engine` needs `bun` and `git` on the PATH and no installed packages: the tests that run
TypeScript replace the DuckDB module with an empty one.
