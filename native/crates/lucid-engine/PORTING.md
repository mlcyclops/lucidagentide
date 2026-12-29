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
| `desktop/lean_start.ts` (`IdleStop`, `WhisperOnDemand`) | `15221f0935bc4073c669c736baa454239096122f` | `c7fbd4fe` |
| `desktop/workspace.ts` (`currentWorkspace`, `defaultWorkspace`) | `7190fb1459e3747c69a6e440fe9d96f67f10c67c` | `c7fbd4fe` |
| `desktop/settings_store.ts` (`settingsFile`) | `c4ed1314673dcfa6d0ba36cad736141d93b5bd7a` | `c7fbd4fe` |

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

| Request | Why the TypeScript engine answers it; the table lends it |
|---|---|
| `GET /api/voices`, `POST /api/tts/speak`, `POST /api/transcribe` | Keys, sign-ins, the lockdown and its audit; Whistle runs its model in the engine. |

The TypeScript engine starts no server while this program owns `voice` (its start line has no `whisperIdleMs`), and it
cannot fetch Whistle's files (`mustOwn`). For a request with the UI token the front door does both, whoever owns the
route:

| Request | What the front door does |
|---|---|
| `POST /api/transcribe` | Before it passes the request on: the server up, when the settings ask for the managed one (`transcribeClip`), or Whistle's files for the provider `whistle`. The server counts as used until the answer is through. One that does not come up does not hold the clip back: the engine says what is wrong. |
| `POST /api/creator/align`, `POST /api/creator/probe` | In the Creator build, before it passes the request on: Whistle's files, for a probe only when Whistle is among the probed. |
| `POST /api/collab/start`, `stop` | After the answer it asks `GET /api/collab/status`, then once a minute while guests may drive the share. Meanwhile the server is started, or Whistle's files fetched, and the server is not stopped for being idle while the settings ask for it: a guest's clip reaches the engine over the relay and not through this program. |

Whistle's files are fetched into `~/.omp/whistle` when none of the folders the engine looks in has them. One fetch runs
at a time, and every request that needs the files meanwhile waits for it, 45 seconds at most, as a clip does for the
server.

Before each start of the TypeScript engine `Voice` is told whose the group is (`OldEngine::starting`):

- **The group comes to this program:** the servers that ended engines left are ended, and the model a clip will need is
  fetched, as `desktop/dev.ts` does when its start line has an idle time.
- **It goes to the other engine, or this program ends:** the servers this program started are stopped, and starts and
  downloads under way are ended. The release waits for each server to end, kills one that takes 2 seconds (Windows: the
  ask already ends it), and only then does that engine start and are the group's locks let go (`OwnerSwitch::left`; at
  the end of the program `main` holds them until then). A server that was found on the port is left alone.
- The port is the one the TypeScript engine is given: `LUCID_WHISPER_PORT` of this program, or a free one while another
  LUCID has that port.

Only the owner of the group starts a server or writes its files. Until this program holds the group's lock the front
door passes its routes on.

A start points the STT at the server (`setSttUrl`) through the settings link, sends nothing when the settings say so
already, and answers with the reason when their owner does not confirm. The server is then up all the same, until it is
idle. A change of owner does not wait for that confirmation, and the change is then not sent any more. Without `LUCID_RESOURCES` the bundled Whisper
is in `desktop/whisper` of the engine's folder. A relative `LUCID_WHISPER_BIN` is read from that folder. Downloads use
the system `curl` (HTTPS only, `~/.curlrc` not read), and memory comes from `/proc/meminfo`, `sysctl hw.memsize` or
`GlobalMemoryStatusEx`. An upload over the limit is answered with 413 and one that stands still with 408, as for
requests that are passed on.

Where this differs from `desktop/dev.ts`:

- One install or start runs at a time, so two never write one part file. A later one waits.
- While the group goes from one engine to the other, `install`, `start` and `remove` answer that the engine of voice is
  changing.
- The server is this program's, so it stays when the TypeScript engine alone starts again.
- A settings file that cannot be read asks for no server.
- A share that may edit (`Voice::keep_up`) is not carried over to a group that comes back: the restart ends the share.
- The server for a guest's clips starts with a share that guests may drive and stays up while it is on; `dev.ts`
  starts it for the first clip. A share tries once: after a start or a fetch that failed, or a server that ended, a
  guest's clips find none until a clip through the front door or another share brings it.
- A fetch of Whistle's files that failed is tried again by the next request that needs them; `dev.ts` tries once per
  engine run. Why it failed is in this program's log only: the engine, asked next, may not fetch either and answers
  that `voice` is the Rust engine's.
- A probe whose body is over 4 KiB or of unknown length is passed on unread, and nothing is fetched for it.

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
not start with it. A running front door then goes on with the last owners that worked. At its start, one without a start
line falls back to the built-in table after two tries, and one with a start line ends with the reason.

`bun native/crates/lucid-engine/tests/real_incidents.ts` (its first lines say how) shows an agent's death recorded, the
four routes and the way back with the real engine.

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
  one is refused (`reports` passes the request on). After a good read the copy read last counts while the file is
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

## Whisper on demand

`src/voice/on_demand.rs` has two inputs that `WhisperOnDemand` in the TypeScript does not: `keep_up(true)` holds off
the idle stop while a share that may edit is active, and `released()`, for the group going to the other engine, ends a
start under way, lets no new one begin and disarms the idle stop, for good. A group that comes back gets a new one.
A server that comes up after every clip is gone and the idle wait has ended is stopped after the idle time; the
TypeScript leaves it running until the next clip.

Its test compares every call with the TypeScript's and the time of it. Clips that one start lets go on at the same
moment are compared without regard to their order, which the two runtimes do not share.

## Switching

The table is built into the program. `--owners FILE` names a JSON object from group to owner that counts before it, so
a switch and the way back need a restart and no build. It is read at the start. The TypeScript engine has to be told
the same owners.

## Tests

`cargo test -p lucid-engine` needs `bun` and `git` on the PATH and no installed packages: the tests that run
TypeScript replace the DuckDB module with an empty one. The ignored tests start the real engine and need the packages;
`tests/voice_live.rs` says how to run it.
