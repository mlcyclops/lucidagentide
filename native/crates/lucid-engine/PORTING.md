# lucid-engine

The front door itself is new code. `src/usage/` is a port: the routes of the group `usage`
(`docs/parity/engine-owners.json`) and what they read. `src/voice/` answers the managed Whisper of the group `voice`
with `lucid_media`'s `whisper_*` modules, `src/skills/` the group `skills` with `lucid_skills::routes`, and
`src/reports/` the group `reports` with `lucid_workspace::repo_collect` and `lucid_features::{brief, evals}`.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/personal.ts` | `4339946e922951d854e57565595894f48adb2f95` | `8f636e19ea` |

## Sources

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/browser_relay_host.ts` | `ed3296bcac41cd7f06816ed6155f6a3b2d52a5a7` | `023c1bb41` with the change of this port |
| `harness/memory/obs_mirror.ts` (`readHarnessMirror`) | `55ae3bba4896c959ff1985cbc2fdedc81b026951` | `e9cd8d82` |
| `harness/memory/obs_path.ts` (`obsDbPath`) | `371a5b83d47c49847ba8f7d2a966c68a1316bcb0` | `e9cd8d82` |
| `desktop/workspace.ts` (`currentWorkspace`, `defaultWorkspace`) | `7190fb1459e3747c69a6e440fe9d96f67f10c67c` | `c7fbd4fe` |
| `desktop/settings_store.ts` (`settingsFile`) | `c4ed1314673dcfa6d0ba36cad736141d93b5bd7a` | `c7fbd4fe` |
| `harness/runs/sandbox_exec.ts` (`gitRootCandidates`, `discoverGitRoot`, `hostGitPath`) | `694478da8b353300d9d201061fa3f228c515138b` | `a5f9f4d6` |
| `desktop/dev.ts` (the routes this program answers, those of their groups only; the rest is passed on) | `67c42ffd8e491aceccf65da40fe29ba0240f37cc` | checked against `e8f7b1684` |
| `desktop/engine_recovery.ts` (the checks of the incident routes) | `291572b80aa4afb0ba4dd0a9bfcfb85fed51ed57` | `c7fbd4fe` |
| `desktop/lean_start.ts` (`IdleStop`, `WhisperOnDemand`, the idle times `src/start_line.rs` names) | `15221f0935bc4073c669c736baa454239096122f` | `c7fbd4fe` |
| `desktop/attachments.ts` (staging, describing, removing, the retention sweep) | `12d96f5d8a2692ece9c7f2e74af3db07119de8b2` | `c99b27f15` with the change of this port |
| `harness/agent/file_store.ts` | `b895a6a4670c1642d28e4141f4c4015fcf7f9dfb` | `35a74059e` |
| `harness/agent/spec.ts` (`validateSpec`) | `41333b9dcb7200bc80841fa03db41b63848789c6` | `35a74059e` |
| `harness/agent/secret_guard.ts` (`assertSecretFree`) | `91d7d138b4b216ab3f8b141e3496ee54b8fb899c` | `35a74059e` |
| `harness/agent/import_gate.ts` | `6a1c0f400f72040cba06b8d577b55d699d79b6f1` | `35a74059e` |
| `harness/agent/portable.ts` | `9bfe893aab72cd69c2b73319a41a19e03848c748` | `35a74059e` |
| `harness/agent/compiler.ts` | `ab8e881e9044ca658f407a88edb92d32b62d3e09` | `35a74059e` |
| `harness/agent/export.ts` | `198ba3d7487733c0d3b95b1f3465fc9e461faff7` | `35a74059e` |
| `harness/agent/n8n.ts` | `f371b3ebcebeca78fb19d317dd8ff23cea8acfee` | `35a74059e` |
| `harness/agent/trace.ts` (`listTraces`, `loadTrace`) | `551ec29df0e3c16a1a8846886dbbc88823c826b0` | `35a74059e` |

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
| `desktop/chat_link.ts` | `dc43321d6b4ba139e630f3653297a7dfa68bb38b` | `90ea84a10` |
| `desktop/sessions.ts` (`archiveSession`, `deleteSession`, `autoArchive`, `archivePolicy`) | `bde2b4cc1ce23aa3e6beec6c183912f6c19334e6` | `90ea84a10` |
| `desktop/plugins/runtime.ts` | `39f6e92f6dbeddf3e1d5dd9cf7cf1ee78c53000f` | with the port |
| `desktop/plugins/intent.ts` | `2841848c919444667c635529f4340c2f6a5375e3` | with the port |
| `desktop/plugins/ports.ts` | `ebb4e18e398dbd933e259c5c2e952f86c6a36288` | with the port |
| `desktop/remote_spokes.ts` | `b6f444d56cc923fc6f7fdd062e63b09f0eea7a38` | with the port |
| `desktop/renderer/remote_spokes_model.ts` (what `remote_spokes.ts` uses) | `72256b36f4174eb3817c8187c691dde0a0f80908` | with the port |
| `desktop/controller/remote_policy.ts` (`askDigest`, `MAX_REMOTE_INPUT`) | `7c041530f73e9f731c03204f370b5839fd2bb2dd` | with the port |
| `harness/prompt/untrusted.ts` (`neutralizeDelimiters`) | `9930859f93bca73b34055386b62b5e242dbf4421` | with the port |

## Lent requests

A path with a lent request lends its other methods too (not the other of GET and POST), in every group: a route that
takes any method in the TypeScript engine answers as it did while that engine owned the group, where this program has
no part for the method.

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

The built-in table gives it to this program. It answers `/api/whisper/status`, `POST /api/whisper/install`, `start`,
`stop` and `remove`, with the answers of `desktop/dev.ts`, and is the writer of the files under `~/.omp/whisper` and
`~/.omp/whistle`. `/api/voice-settings` and `/api/voice/endpoints*` belong to the group `settings`, because they write
`lucid-gui.json`.

Every front door on a data folder may own the group at once, each with a server and a port of its own. Those on one
data folder share the setting `sttUrl`. They also share the two folders: the pinned server is staged into
`~/.omp/whisper` under the lock `whisper-server` of that folder and a model is downloaded under `whisper-model`, so of
two that want one file the second waits and then finds it whole. A Whistle file is written beside its place and renamed. One that starts while a TypeScript engine of somebody else runs
leaves the group to its own engine for that run. In the other order, a TypeScript engine that was given no owners (the
Electron app) and starts while a front door runs on the folder does not start: its message says to quit every LUCID
that uses the folder.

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

What goes on in the TypeScript engine while it does not own the group:

- The routes of the group that are not lent get 409 `not_owner`.
- It answers the lent routes, and with them transcribes the microphone's clips. A phone's clip over the relay is
  transcribed there too. Both post to the STT URL of the settings.
- It runs Whistle from the files it finds, and fetches none (`mustOwn`).
- It reads the voice settings and writes them, which belong to the group `settings`.

Way back: `--owners` with `{"voice": "typescript"}` gives the group to the TypeScript engine, at the start or, for a
running front door, with the line `owners` on standard input. Each engine reads the files the other wrote. The Rust app
passes no owners file: there `LUCID_ENGINE_DIRECT=1` starts the engine without the front door, which then owns
everything.

Beside a second LUCID the way back does not happen: while another front door has the group, the TypeScript engine does
not start with it. A running front door then goes on with the last owners that worked. At its start it falls back to
the built-in table after two tries. An older release of the Rust app that starts while this one runs on the folder ends
with a message and does not start: its engine finds a group in use that this program holds.

`bun native/crates/lucid-engine/tests/real_voice.ts` (its first lines say how) shows all of this with the real engine.

Where this differs from `desktop/dev.ts`:

- One install or start runs at a time, so two never write one part file. A later one waits, also for the download or
  staging of another front door, for 10 minutes at most, and gives the wait up when the group goes to the other engine.
- A TypeScript engine on another data folder, such as the Electron app's, fetches into `~/.omp` without these locks, as
  two such engines do among themselves.
- A clip, and a share that guests may drive, point the STT at this program's server only where the settings name none,
  or one on this computer that accepts no connection within 200 ms; any other address stays, and no server is started
  for it. `dev.ts` points it at each start of its server, also away from a server of the user's on this computer when
  nothing answers on the managed port, and leaves a server that is up where it is.
  Whatever accepts on the stored port counts as the user's server. If that is another program, clips fail until the user
  presses Start in the settings.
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

## The group `skills`

The built-in table gives it to this program. It answers its 14 routes, the Skill Studio draft and `/api/skill/activated` (a line of `~/.omp/lucid-events.ndjson`) among them, with the
answers of `desktop/dev.ts`. The routes are `lucid_skills::routes`; `src/skills/` gives them what is around them. The
UI token counts in the header only. `/api/left-out` and `/api/skill` are of the group
`center` and stay with the TypeScript engine.

Every front door on a data folder may own the group at once: each write of it (the switches, a skill's folder, a
command, a line of the scan ledger, a version in the publish folder) is made under a write lock in `~/.omp/locks`, one
per folder written to (`docs/parity/common-lock.md`), so the writes of several front doors take turns
(`tests/owner_switch.rs` shows it with two processes).
One that starts while a TypeScript engine of somebody else runs leaves the group to its own engine for that run. In
the other order, a TypeScript engine that was given no owners (the Electron app) and starts while a front door runs on
the folder does not start: its message says to quit every LUCID that uses the folder.

A request takes a guard (`owner_switch::Guards`) once its body is in and holds it until its work is done, so a change
of owner waits for it. One whose body ends while a change is made waits for that change, and is refused when the group
has gone.

The gate is asked here: the same Python scanner, through `lucid_base::scanner_sidecar`. The rest is asked of the
TypeScript engine:

| What | How, and without an answer |
|---|---|
| The skills omp would load | `/internal/skills/discover`; 503 `engine_down` when the engine cannot be asked, an empty list when it refuses |
| The names in use, hidden skills included, for a draft | `/internal/skills/discover` with `names`; 503 `engine_down` when the engine cannot be asked, the draft is refused when it refuses |
| A refusal, for the Security panel | `/internal/security/block`, with `reason` and `findings` cut to 4,000 characters; one that did not reach the engine is kept and sent once an engine is up (`docs/parity/internal-calls.md`, "Once"); one request waits 30 s for all its records; the refusal stands and the log names the tool only |
| What became of a drafted command | `/internal/command/event`, with the reason cut to 300 characters; kept in the same way; logged |
| Restarting the agent after a switch | `/internal/agent/restart`; logged, the switch is stored |
| Whether a chat turn runs | `GET /api/chat/status` with the UI token; 503 `engine_down` without an answer, and an answer that says neither counts as a running turn |

While the TypeScript engine owns the settings it copies an old settings file to its new place when it starts (`migrateLegacySettings`). Until it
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
- A TypeScript engine on another data folder, such as the Electron app's, writes the files under `~/.omp` and in a
  workspace's `.omp` without the write locks, as two such engines do among themselves.

What goes on in the TypeScript engine while it does not own the group:

- Every route of the group gets 409 `not_owner`.
- An agent start still reads the switches and writes its own overlay file, which is not of the group.
- The agent's `slash_command_create` call still reaches the window, which saves the command with
  `POST /api/usercommand`.
- omp and the agent's file tools write `.omp/skills` themselves, as before.

Way back: `--owners` with `{"skills": "typescript"}` gives the group to the TypeScript engine, at the start or, for a
running front door, with the line `owners` on standard input. Each engine reads the files the other wrote. The Rust app
passes no owners file: there `LUCID_ENGINE_DIRECT=1` starts the engine without the front door, which then owns
everything. One thing does not carry over to this program: a `trusted` verdict that the TypeScript engine wrote to the
scan ledger names no content. The skill is listed `untrusted` here, with `scanAgain`, until it is scanned again.

Beside a second LUCID the way back does not happen: while another front door has the group, the TypeScript engine does
not start with it. A running front door then goes on with the last owners that worked. At its start it falls back to
the built-in table after two tries. An older release of the Rust app that starts while this one runs on the folder ends
with a message and does not start: its engine finds a group in use that this program holds.

`bun native/crates/lucid-engine/tests/real_skills.ts` (its first lines say how) shows the routes, what the TypeScript
engine still does, and the way there and back with the real engine. It does not show a second LUCID, an older release or
`LUCID_ENGINE_DIRECT`.

## The group `fleet`

The lane routes of `desktop/dev.ts` over `lucid_features::lanes`: `status`, `spawn`, `prompt`, `retry`, `drain`,
`watch`, `queue` and its four, `review`, `review/send`, `respawn`, `answer`, `auto`, `cancel`, `stop`, `remove`,
`model`, `promote`, `demote`, `promoted`, `transcript`, `update-check`, `stop-for-update`, `commit-install`. The
owner table gives the group to the TypeScript engine. The goal routes and `/api/session-health` are not in it.

The lanes' calls (their channel routes) stay with the TypeScript engine, so it has their keys: this program
registers each over `/internal/lanes/channel` before the lane starts (no answer, no lane), takes it back when the lane
goes, and registers all again after that engine started again. A lane that is this program's own child gets a key the
same way and no agent token.

Not in the group yet, so it must not be switched: write claims shared with `/api/checkout/write`, the lane writes of
the TypeScript engine's own tools, goal, jobs and controller as requests to these routes, the lane's card, folder and
session for the channel routes that name them (`/api/agent/beat`, `tool-approval`, `web-read`, `/api/git/exec`: the
TypeScript engine refuses all but the first for a lane it does not run, and the beat does not reach the stall ladder),
and the state files' claims in the owner table.

Where this differs:

- Nothing is read or started before the first request; that request takes back the held lanes. `status` never says
  `restoring`.
- The block of the staged files comes from the TypeScript engine's `/internal/chat/ask`, which also refuses a model
  with no account and tells of guests who watch.
- A dismissed controller lane is not forgotten by the controller.
- A clone that git stops at a redirect is refused; the window is told to paste the new address.
- Every holder here runs from the install folder, so a committed install refuses every held start.

`tests/real_fleet.ts` runs every lane route against this program with the group `fleet` off and again with it on, the
same scripted omp both times, and prints where the answers differ (`bun native/crates/lucid-engine/tests/real_fleet.ts`,
with this program and `lucid-holder` built). On purpose: the permission card of a Rust lane shows what runs, and its
`kind` is the tool's name, where TypeScript names the tool and gives `execute`; TypeScript answers `remove` with an empty
`ended`; a new lane's first views have the repository at once; a `queue/move` with no `index` TypeScript answers ok and this
program refuses. The machine's load is read on Linux only, so elsewhere no lane is refused for pressure.

## The group `fleet-goal`

`fleet/goal.rs`: `/api/fleet/goal*` over `lucid_features::fleet_goal`, off in the built-in table. Its agents are the
lanes of the group `fleet`, so switch the two together: with `fleet` on the TypeScript side this group sees no agents
and dispatches nothing. The goal is read and its heartbeat starts at the first request, and no beat is taken before the
lanes are open. Before the switch, `desktop/dev.ts` must take the orbit view's goal from this program.

## The group `fleet-boards`

The built-in table gives it to this program. It answers the eight `/api/fleet/boards*` routes over
`<data folder>/fleet-boards.json` with `lucid_workspace::fleet_boards`. Every front door on a data folder may own the
group at once: each change holds the lock `fleet-boards-write`. The TypeScript engine does not write the file while it
does not own the group. Way back: `--owners` with `{"fleet-boards": "typescript"}`.

Differences: a body that is no JSON gets 500 `{"ok":false,"error":"internal error"}`, where the engine's own server
answers with its error page.

## The group `folders`

The built-in table gives it to this program. It answers `/api/fs/list` with `lucid_attach::fs_browse` inside the
managed `workspaceRoots`, and `POST /api/fs/pickfolder` with the system's folder dialog. It has no state files.

Differences: the one-dialog-at-a-time rule holds in each program by itself, so the TypeScript engine's dialog for a
sandbox folder grant and this one can be open at once.

## The group `attachments`

The built-in table gives it to this program. It answers `/api/attachments`, `/api/attachments/policy`,
`/api/attachments/remove` and `/api/attachments/describe` as `desktop/attachments.ts` and `desktop/dev.ts` do, and
deletes the staged files past the policy's retention, two minutes after its start and then every six hours, while it has
the group. The folders under `~/.omp/attachments` keep their layout and their records byte for byte: the TypeScript
engine reads them when a message is sent. Every front door on a data folder may own the group at once.

What it asks of the TypeScript engine:

| What | How, and without an answer |
|---|---|
| The text of a PDF, whose reader is there | `/internal/attachments/pdf`; the file is not added |
| The audit record of a file the scan blocked | `/internal/security/event`; one that did not reach the engine is kept and sent once an engine is up |

Differences:

- The policy is read at the first request and kept, by each program for itself.
- A record whose `createdAt` is not written as both engines write it is dated by its folder.
- The words of an error of the operating system differ.
- A name cut to length ends on a whole character. The TypeScript engine now does the same.

`tests/attachments_door.rs` compares both engines on the same files, and
`bun native/crates/lucid-engine/tests/real_attachments.ts` (its first lines say how) runs every route with the real
engine.

## The group `goal-reads`

The built-in table gives it to this program. It answers `/api/goal/reports`, `resumable`, `stats` and `scopes` from the
loop files of the current workspace; the loop and the moves of reports are the TypeScript engine's. `scopes` runs git
under host git's rules, with the saved key names the TypeScript engine gives (`GET /api/vault/list`).

Differences: on a repository that borrows objects from outside itself (a `--shared` or `--reference` clone) this program
does not run git (`lucid-workspace/PORTING.md`): `scopes` gives empty lists and says why in the log. The TypeScript
engine lists its branches.

## The group `code-graph`

The built-in table gives it to this program. It answers `/api/codegraph` on the current workspace with
`lucid_workspace::code_graph`: both levels are read, and the file graph is built and saved as `.omp/codegraph.json`.
`POST` with `{"level": "symbol"}` is lent to the TypeScript engine, which alone writes `.omp/codegraph-symbol.json`.
Every front door on a data folder may own the group at once: the file lies in the workspace, which apps on other data
folders write as well, so a lock of the data folder would not keep it to one writer.

Differences: this program lists a folder by name, the TypeScript engine under bun as the system gives it, so nodes and
edges can come in another order.

## The group `editor`

The built-in table gives it to this program. It answers `/api/editor/file` and `/api/editor/save` (`src/editor.rs`, as
`desktop/editor.ts`). A save is scanned by the Python scanner first, and a scan that cannot be had refuses it. Paths are
held to the home folder by name, as there: a link inside it is followed. A save refuses a pipe or a device, and a file on
disk over 32 MB is a conflict without being read, in both engines. It has no state files.

Differences: a write the system refuses is answered with the system's words, which differ between the runtimes. A read
of a pipe is answered "That path is not a file." at once, where the TypeScript engine waits for a writer. A body with a lone
surrogate is no JSON here and gets 500.

## The group `preview-files`

The built-in table gives it to this program. It answers `/api/preview/file`, `/api/preview/probe`,
`/api/preview/image`, `/api/preview/electron-detect` and `/api/preview/electron-launch` (`src/preview_files.rs`, as
`desktop/preview_file.ts`, `desktop/preview_electron.ts` and their handlers). A file is read only when its extension is
one the panel renders, up to 5 MB of text or 25 MB of an image or a PDF, and what is no regular file is refused. An app
is started only for a folder whose `package.json` names Electron, with this program's environment, not the TypeScript
engine's, and the start goes into its audit (`/internal/security/event`). `shot`, `shot-cache`, `inspect` and `act`
are the group `preview-relay`; `open` stays with the TypeScript engine.

`/api/preview/serve` (`src/preview_files/frame.rs`, as `desktop/preview_serve.ts`) answers the document of the preview
frame: any local file the panel renders, to a request with the UI token in the header or in the address (`t`), with
the frame's own content security policy (no network) and a page's own files folded in. The scripts a page carries are
written in TypeScript; `bun tools/gen_preview_frame.ts` copies them beside the Rust source, and the module's test
compares both engines' documents. Two requests are lent: a markdown file, which the TypeScript engine renders with
`marked`, and one with a frame ticket (`k`) instead of a token, which only that engine can check (ADR-R010).

Differences: a relative target is answered as not found, and holds no app, where the TypeScript engine reads it from its
own folder. An `https` address of `?remote=1`, and one with a user name, is lent back to the TypeScript engine.

## The group `network-rules`

The built-in table gives it to this program. It answers `/api/whitelist`, `/api/whitelist/remove` and
`/api/whitelist/posture`, and `/api/preview/egress-check` (`src/network_rules.rs`), over `~/.omp/lucid-whitelist.json` with
`lucid_policy::network_whitelist`. Several front doors may own the group, and the TypeScript engine writes the file
too (the entry of a local provider, and the posture when a website question is answered over an unreadable store):
every writer loads and saves under `lucid-whitelist.json.lock`.

Differences: `lucid-policy` follows the network rules of a later commit (its `PORTING.md`), so an entry whose scope or
call budget cannot be read is left out, where `desktop/network_whitelist.ts` of this branch reads it as `always` and
without a budget. The three answers about a name's address that the later rules add are not taken from a request.

Way back for the three: `--owners` with
`{"editor": "typescript", "preview-files": "typescript", "network-rules": "typescript"}`.

## The groups that only read

`design-doc` (`GET /api/design`, the workspace's `DESIGN.md`), `kgw-reads` (`GET /api/kgw/assets`) and `creator-reads`
(the artifact, job, library and track lists of Creator; `POST` of jobs and library is lent) write no file. They read
what the TypeScript engine writes by rename or append. `GET /api/arcade/games` is of `bundled`, `GET /api/kgw/system`
of `system`. An artifact row that names a file outside the artifacts folder reads as missing, and an oversized asset
index lists nothing.

## The group `meetings`

`/api/meetings`, `/detail`, `/pair` and `/todo`, over the local Meeting Hub. Only these routes use its token.

## The group `agent-builder`

The built-in table gives it to this program. It answers the file routes of the Agent Builder (`src/agents/`, as
`harness/agent/file_store.ts`, `spec.ts`, `secret_guard.ts`, `portable.ts`, `compiler.ts`, `export.ts`, `n8n.ts`,
`import_gate.ts` and their handlers in `desktop/dev.ts`): `/api/agent`, `delete`, `history`, `history/restore`,
`templates`, `template-use`, `import`, `trust`, `traces`, `trace`, `export`, `share`, `n8n-export` and `n8n-push`,
which writes the workflow as an export does and runs the add-on's connector on it. An imported spec
is scanned by the Python scanner first, and one it could not look at is saved as quarantined. `/api/agent/run`,
`run/approve` and `tools` stay with the TypeScript engine (they start omp or ask MCP servers). Every front door on a data folder may own the group at once: each file is written
beside its place and renamed, and a change holds the lock `agent-builder-write`. The TypeScript engine reads the specs
to run an agent and writes the run traces.

Differences:

- A spec file that is a link is replaced, not written through.
- `n8n-push` never overwrites the workflow file of another agent of the same name; the TypeScript engine does.
- A number too large for a double, or a value nested more than 127 deep, is refused as no JSON. Half an emoji in a
  text reads as U+FFFD.
- An import writes the trust label before the spec, so a spec from outside is never on disk without it.
- The parameters an n8n import quotes are cut before an emoji, not inside it.

Way back: `--owners` with `{"agent-builder": "typescript"}`. Each engine reads the files the other wrote.

## The group `system`

The built-in table gives it to this program. On Linux it answers `/api/system` from `/proc` and `ps`; on other systems
the request is lent to the TypeScript engine. It has no state files.

## The group `market`

The built-in table gives it to this program. It answers the store sign-in and world receipt routes with
`lucid_vault::market_auth_store`, on the engine vault, which every program writes under the vault's own lock.
`POST /api/market/auth/renew` asks Google with the updates' HTTPS client (`lucid_updater::Web`): the system's
certificates, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY` and the system's proxy settings, no redirect followed.

When the vault cannot be opened, a sign-in and a change of the receipts are refused and nothing is changed, here and in
the TypeScript engine. The vault is that of the group `settings`, opened once for both.

## The group `sign-in`

The built-in table gives it to this program (`src/settings/sign_in.rs`). It answers `/api/accounts`, its `add`, `rename`,
`switch`, `remove` and `after-limit`, and `/api/auth/key`, `/api/auth/logout-all` and `/api/auth/relogin-restored`, as `desktop/dev.ts`.
It writes the settings through this program's `settings` group, so all its routes are lent: while the TypeScript engine
has `settings`, each request goes to it unread. A stored key reaches the engine and the agent by
`/internal/credentials/reload` and then `/internal/agent/restart`. omp's `agent.db` is written by both engines; SQLite's
own lock holds them apart, and both wait 2 s for it. `src/settings/sign_in_providers.json` is the provider table of
`auth_status.ts`; the differential tests compare every row.

`switch` and `remove` are refused while something runs, which `GET /api/session/busy` says whoever has the chat. After
the change the agent restarts without ending the open chat: `/internal/agent/restart` with `{"keep": true}`. Removing
the account whose key sits in a variable the engine was started with is passed to the engine. Live test:
`tests/real_accounts.ts`.

Staying with the TypeScript engine (group `center`): `/api/auth/login-warning`, whose words come from omp's modules.

Differences of `switch` and `remove`: the question whether something runs comes first, so a request that names no
account gets that refusal while something runs; a turn that begins between the question and the restart is ended by
it; when the key cannot be stored, no sign-in is set aside (the TypeScript engine has done that by then).

Differences: clearing a key whose variable the engine was started with is passed to the engine, which also removes the
variable from itself; a later answer of this program still shows that variable until the next start. A new key under a
name no provider has and the engine reserves is stored but not put into the environment. A new account's key is named
in the vault `account:<id>@<random>` and the file says so (`keyRef`), where the TypeScript owner keeps the implied name;
both engines read both. A save that fails says "Nothing was saved: ..." as in the group `settings`.

## The group `provider-sign-in`

The built-in table gives it to this program (`src/settings/sign_in/provider.rs`, `broker.rs`). It answers
`GET /api/auth`, `/api/auth/oauth`, `oauth-code` and `logout`. It writes the settings, so all its routes are lent as
those of `sign-in`. It runs `omp auth-broker login <id>` itself and keeps in memory the programs that run and why the
last sign-in of a provider failed. When the owner table gives this group or `settings` to the TypeScript engine, the
sign-ins that run are ended, since no code could reach them any more, and the card of each provider says why, in both
engines (`/internal/auth/broker`, `ended`). The programs end with this one too: their input is closed, and after 500 ms
each is killed with all it started (its process group, on Windows its job). A sign-in ended so is no landing: the
accounts of its provider stay as they are. A code over 8 KiB is refused, in both.

Two things come from the TypeScript engine, which is asked per request. `/internal/auth/broker` says whether a sign-in
may start (CUI lockdown, which it audits, and the acceptance of a risk-gated login) and gives the program, its folder
and its environment as that engine would start it. `/internal/auth/seen` gives the model chosen, the model used last
and the version that ran before; without an answer `GET /api/auth` notes no lost sign-in this time.

Differences: a program that ended is noticed by looking every 20 ms while the request waits, then every 500 ms; the output of a program that it started and that
holds its pipes open is waited for 500 ms. Of each stream the last 256 KiB are kept, where the TypeScript engine keeps
all. A logout whose omp cannot be started still removes the credential, in both. `GET /api/auth` looks once for the
sign-ins when asked; the look at the start of the program stays with the TypeScript engine, which makes it too.

## The group `security-review`

The built-in table gives it to this program (`src/security_review.rs`): `/api/security/approve`, `dismiss`,
`dismiss-all` and `ack`, what the user does with a row of the Security panel. The block ledger
(`~/.omp/lucid-blocks.jsonl`) and the ledger of reviewed rows (`lucid-sec-acks.jsonl`) are only ever added to, by both
programs: the TypeScript engine writes each block and reads a ledger again when its size changed. The audit is that
engine's, so the acts of one request are told to it through `/internal/security/event` as one record (`reviews`), which
takes one place among the records kept for an engine that is down. That route takes the kind of each act, the tool, the
severity and the session, derives the decision itself and audits one entry per act. `ack` with `findings: true` needs the provenance database and
goes to the TypeScript engine as a whole (it is lent).

Differences: both ledgers are read anew for each request. A last line that was cut off is closed before a mark is added,
so the mark is not lost with it. In both engines a line of the block ledger that cannot be read is now passed over;
before, everything after it was hidden.

## The group `browser-relay`

The built-in table gives it to this program (`src/browser_relay.rs`). It answers `/api/browser-relay/status` and
`POST /api/browser-relay/install`, as `desktop/dev.ts` over `browser_relay_host.ts`: it runs `omp browser-relay install`,
writes LUCID's launcher in `~/.omp/browser-relay/lucid` and the browsers' `sh.omp.browser.json` manifests (on Windows
also the registry value), and at each start of the TypeScript engine registers or repairs the host as that engine does
when it owns the group. The browser relay policy and `LUCID_JOB_TASK_OWNER` it reads itself.
`/internal/browser-relay/host` gives what only the TypeScript engine knows: the omp it resolved and the gated launcher's
command, which names its Bun. It is asked before the first write.

In both engines: an install that fails is checked like one that worked, so that a launcher omp registered before it
failed is pointed at the gated one; one that is out of time is ended with all it started (asked first on unix, killed
after 1 s); a launcher, a manifest or the install registry is read only when it is a plain file of at most 1 MiB; and
the TypeScript engine does not restart to update while it installs.

Differences: omp gets this program's environment, without what the TypeScript engine has added to its own (vault
credentials among it). An omp that writes more than 4 MiB on a stream has failed, and its streams are read at most as
long as it may run. Installs run one at a time, and every front door on a data folder may own the group at once. The file staged beside each written file, and the probe of the extension folder, are
new files: a link waiting at such a name is removed, where the TypeScript engine writes through it. A failed system call
is worded nearly as Bun words it. A manifest that only Node's JSON reader takes (a lone surrogate) counts as damaged.

## The group `workspace`

The built-in table gives it to this program (`src/workspaces.rs`): the current workspace and its recents
(`/api/workspace`, `recent-remove`), the clone, the setup offer (`setup-profile`, `agents-init`, `setup-dismiss`), the
session mode and the local repository choices. It has no state files of its own. The settings are written through the
group `settings` (or the engine, when that one owns them), and after a switch of the folder the engine is asked
(`/internal/workspace/changed`) to start its agent again and to tell the guests of a shared session. The current
session comes from `GET /api/session/busy`, the lanes' folders from `GET /api/fleet/status`.

A clone runs git here with the token rules of `lucid-workspace` (`clone_token.rs`). Both engines take the lock
`~/.omp/locks/clone-<hash of the folder>.lock` around it, so the window, a fleet spawn and `/internal/workspace/clone`
do not write one folder at a time. A folder that holds something and is no repository is never removed to make room,
in either engine: the clone is refused and says so. Lent to the TypeScript engine: `/api/repo/github`, and a clone that git gave up at a
redirect while it carried a token (that engine has the HTTPS client that asks where the repository went).

## The group `net-status`

The built-in table gives it to this program. `src/netstat.rs` answers `/api/net-status?model=` as
`desktop/net_probe.ts` does, with the same client and proxy rules. A request without a model is lent to the TypeScript
engine, which alone knows the chat's. The AskSage gateway is read from the settings file, then `ASKSAGE_BASE_URL`. It
has no state files: the window of samples is in memory.

Differences: a probe of a new target waits for one under way to end, where TypeScript answers it with an empty summary.
An `https` proxy address is reached without TLS to the proxy itself, as the updates reach it.

## The group `git-ai`

The built-in table gives it to this program. It answers `/api/git-ai/status` and `commit` (`src/git_ai.rs`, as
`desktop/git_ai.ts`): git runs as the user with `lucid_workspace::host_git`, a commit runs the repository's hooks
unless the organization's policy forbids it, and each decision goes to the TypeScript engine's audit. An agent's folder
is asked of `GET /api/fleet/status`. `POST /api/git-ai/draft` asks a model and is lent to the TypeScript engine.

Differences: the output of a hook that refused a commit is kept by this program, so it does not survive a change of the
owner. While the TypeScript engine is down, status and commit answer 500.

On a repository that borrows objects from outside itself (a `--shared` or `--reference` clone) this program does not run
git (`lucid-workspace/PORTING.md`): status and commit refuse with the reason, where the TypeScript engine works.

Kept as they are, also known: a hook that runs longer than 180 s is reported as a rejected commit, as by the TypeScript
engine, even where git had already made the commit.

Kept as they are, also known: the 500 of a status or commit without the TypeScript engine does not say that the engine
is restarting.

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

The built-in table gives it to this program. It answers the group's 14 routes but the lent ones, with the answers of
`desktop/dev.ts`, `HEAD` and a request without the UI token among them, and is the writer of `~/.omp/lucid-briefs`,
`report-copies` in the data folder and `~/.omp/lucid-eval-metrics.jsonl`. The table lends the rest:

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
(`engine_down`), for the reason given for `skills`. The report copies are cleaned each time this program gets the group,
and a young one again 60 s later if it still has it.

Every route answered here takes a guard (`owner_switch::Guards`) once its body is in and holds it to the end of its
work, the podcast over all its turns, and so does each look at the copies. A change of owner is made only when no guard
is out, with the TypeScript engine running until then. Neither the collector's git runs nor the speech of a podcast are
ended for it, so a change waits for them.

Every front door on a data folder may own the group at once, since each of its writes is safe beside the same one of
another program: a brief is written beside its place and moved there by a step that replaces none, so one saved while
its name is taken gets the next millisecond's, which the answer names (`dev.ts` replaces the one there); an archive or
restore is one rename that never replaces a file (on Windows, and where a file system has no such call, a hard link and
a removal); a delete is one removal; a report copy is written under its own lock, the picker's empty repository, which
has none, file by file into place; the eval ledger gets one appended line. The list of report repositories is a setting,
which the engine of each front door stores. One that starts while a TypeScript engine of somebody else runs leaves the
group to its own engine for that run. In the other order, a TypeScript engine that was given no owners (the Electron
app) and starts while a front door runs on the folder does not start: its message says to quit every LUCID that uses the
folder.

The group's lock is `locks/reports.lock` in the data folder, and each copy's one lies in `report-copies/locks`. None is
in a repository or a workspace.

What goes on in the TypeScript engine while it does not own the group:

- Every request of the group but the lent ones gets 409 `not_owner`.
- At its start it cleans no report copy and removes no old one; this program does both.
- `/api/report/to-kg`, a route of the group `personal`, reads a brief and writes none.
- The GitHub repository list and the clone of a lane ask whether `gh` is signed in (`ghAvailable`), which writes
  nothing. Each engine keeps its own answer for a minute.
- The start's repair of a report move that stopped half way works on `.omp/loops`, which is `center`'s.
- `bun tools/compliance/evidence.ts` is a program of its own and reads what `GET /api/compliance/report` does.

Way back: `--owners` with `{"reports": "typescript"}` gives the group to the TypeScript engine, at the start or, for a
running front door, with the line `owners` on standard input. Each engine reads the files the other wrote; this program
forgets the last brief, so the exports and the audio then describe the workspace until the next one. The Rust app passes
no owners file: there `LUCID_ENGINE_DIRECT=1` starts the engine without the front door, which then owns everything.

Beside a second LUCID the way back does not happen: while another front door has the group, the TypeScript engine does
not start with it. A running front door then goes on with the last owners that worked. At its start it falls back to
the built-in table after two tries. An older release of the Rust app that starts while this one runs on the folder ends
with a message and does not start: its engine finds a group in use that this program holds.

`bun native/crates/lucid-engine/tests/real_reports.ts` (its first lines say how) shows all of this with the real engine.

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

In the group `workspace`:
- git gets the environment of this program and of the app's start line. A token from the vault reaches git only as the
  header for its own address, never as a variable, where the engine's git also has the `LUCID_GIT_PAT*` variables.
- Repository choices read the repositories again for each request (the engine keeps them for a few seconds), look at
  the first 60 folders by name where a folder has more (the engine takes the file system's order), and sort names
  without ICU.
- A relative folder given to `/api/workspace` is answered joined to the engine's folder.
- `/api/repo/github` answers only `GET` and `POST`.

## Comparing before a switch

`LUCID_ENGINE_COMPARE=1` turns it on; it is off otherwise. While the TypeScript engine owns the group (given back with
`--owners`), each of its reads is asked a second time with `x-lucid-compare: 1`, answered here from copies of the two
files in `<data folder>/engine-compare/`, and compared. A read that starts work (`/api/code-activity?count=1`) is not
repeated. The log names where two answers differ and never what is there. `ALLOWED` in `src/compare.rs` lists what may
differ.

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

`cargo test -p lucid-engine` needs `bun`, `git` and `python3` on the PATH and no installed packages: the tests that run
TypeScript replace the DuckDB module with an empty one. The ignored tests start the real engine and need the packages:
`tests/voice_live.rs` runs a clip through it, `tests/skills_live.rs` compares the group `skills` with `desktop/dev.ts`;
the head of each says how to run it.

The live tests, `tests/real_*.ts`, run the front door with the real engine. One command builds `lucid-engine-rs` and runs
all of them, each without a network: `bun tools/live_tests.ts`, from the root (Linux; with the packages of both
`bun install`, `python3`, `git` and `openssl`; `LUCID_TEST_BUN` picks the bun they run with). It prints a line for each,
the output of the ones that fail, and exits 1 when one does. A new `real_*.ts` is run without being listed.

## The group `history`

`src/history/` answers the routes that read, search, restore, archive, delete, tidy, export and import saved
sessions, as `desktop/dev.ts` does. Which sessions a chat or an agent holds is asked of the TypeScript engine
(`/internal/history/held`), which also opens a new session before the main chat's own one is deleted. The archive rule
runs here too, two minutes after the start and then every six hours; `scheduleAutoArchive` of that engine does
nothing while the group is not its own.

Where it differs:

- Archiving and deleting move or remove only a file that lies inside the sessions or archive folder once links are
  resolved.
- A session file that holds no chat is listed as "Damaged session file", and one that cannot be read right now as
  "Session file can't be read right now", with its last title if this run has read it. The TypeScript engine lists
  neither. Both windows say why such a row does not open, and an export names what it left out.
- A value nested more than 100 deep in a transcript is replaced by "[nested too deeply to keep]", and a number too
  large for JSON by null. The rest of the line is kept, and an export says so. The TypeScript engine keeps the deep value.

`cargo test --release -p lucid-engine --lib history::differential::speed -- --ignored --nocapture` compares the two on
18,000 sessions.

## The group `chat-files`

`src/chat_files.rs` answers `POST /api/chat/file-link` and `GET /api/chat/media` as `desktop/chat_link.ts` does. The
media route also takes the UI token as `t` in its query, for a player's `src`. Its bytes are streamed
(`src/file_body.rs`).

## The group `plugins`

`src/plugins/routes.rs` answers the routes of `/api/plugins`. Agent Worlds stay in the TypeScript engine (ADR-R010):
`/api/worlds*` and `/worlds/**`. A world is a package of the same store and ledger, so while Rust owns the group that
engine writes a world under the write locks Rust takes (`desktop/plugins/write_lock.ts`). The packages are
`lucid_skills::plugins`; the running ones are `src/plugins/{runtime,process,web,intent,ports,probe,leftovers}.rs`.
Rust starts the plugins and ends them with itself. What of them the TypeScript engine needs, their MCP servers, it
is told at `/internal/plugins/state`, again after every start of that engine. `tests/plugins_runtime.rs` and
`tests/plugins_differential.rs` cover the runtime, `tests/real_plugins.ts` the group before the real engine.

`src/plugins/spokes.rs` answers `/api/remote-spokes*` as `desktop/remote_spokes.ts` does, and opens the hub's panel
when the plugin starts; the hub's replies are mapped in `spokes_model.rs`. What a spoke wrote passes the gate of the
group `skills`, and blocks are recorded at `/internal/security/block`. `spokes_differential.rs` compares the two on
one fake hub and scanner.

Where it differs:

- A file or web root that a link takes out of its folder is not served.
- A port of `ports.json` outside the plugin range is ignored; the file is written whole or not at all.
- The health check follows a redirect only to the plugin's own origin.
- A plugin's process is recorded in `plugin-data/.running-processes/`, and the next engine ends what a killed one
  left of its process group (Linux: also once the leader is gone; macOS: while it lives; Windows: the job ends with
  the engine). A child that started a session of its own (`setsid`) is not ended, as in TypeScript.
- A stop the user asked for gives the whole process group the 3 seconds, not only the plugin's own process.
- Windows: a `.bat` or `.cmd` is refused as a plugin program.
- The hub is reached without a proxy, its redirects are not followed (`fetch` would send the host token on), and a
  reply over 32 MiB is refused.
- Half a surrogate pair from the window or the hub, and one that a length limit would cut off, is U+FFFD or left out.
- A hub reply that JSON readers here cannot hold (a number past a double, nesting past 127) counts as no JSON.
- `/api/remote-spokes/constructor` and other names every JavaScript object has are not found.

## The group `settings`

`src/settings/` answers the routes of the group, and `src/settings/differential.rs` compares them with the TypeScript
modules, bun beside Rust, on the same files. Who writes the file and what the engine behind this program does is in
[settings-path.md](../../../docs/parity/settings-path.md). Headroom, the AskSage lists, the persona, the limits probe and the test and search
of own model servers stay with TypeScript for now (`lent` in the owner table).

What differs on purpose:

- A save that fails says that nothing was saved, and why in the log; the TypeScript engine says `internal error`.
- `/api/settings` writes all its changes at once.
- An agents or chat background file that cannot be read is left as it is, and the change is refused. TypeScript takes a
  damaged agents file for an empty one and replaces it.
- A list of favorite voices that is no list is refused, and so is a vault name `key:` with a name that no environment
  variable can have.
- The files of the voice mailbox are read in the order of their names.
- After an endpoint for the search is saved, the new key counts at once.
- The view of the search endpoint writes no lockdown event. The engine still writes one when the endpoint is used.
- A key store that does not answer within a second is asked on in the background, up to a minute, and the vault is
  unreadable until then. TypeScript waits only at its start; both keep no key in plain text meanwhile.

- `savedNote` beside `data`: a change is saved, but the TypeScript engine does not answer, so the running agent still has
  the old setting. The restart is sent once that engine answers (`src/settings/agent.rs`) and dropped when a new one has
  started. Both windows show the note as a toast.

The same on both sides:

- One lock for each change of the settings file, `locks/settings-file.lock` beside it, keeps several LUCIDs from writing
  at once ([common-lock.md](../../../docs/parity/common-lock.md)). Whoever does not get it within 5 s saves nothing and says so.
- A new address for the search endpoint with a stored key is saved after the same yes as an own model server's
  (`confirm` in the answer, `confirmOrigin` and `confirmVaultRef` in the next request).
- Secrets stay in the settings file only where there is no key store at all: `secret-tool` or `security` is not installed, or
  no program offers the Secret Service. When a key store refuses or is silent, a new secret is not saved and the
  answer says so. Everything else is, and secrets the file holds already stay there.
- The first copy of an older settings file never replaces a file that is there.

Good to know:

- `/api/asksage/datasets`, `personas` and `tokens` are lent for `GET` and `POST`: the TypeScript engine answers every
  method there, and checks the token.
- The journal of filled `.env` files belongs to all LUCIDs on the folder: one that starts or ends blanks the values another one filled in.
- A keyring prompt that nobody answers for a minute can come up again at the next read.

## The chat

Not switched over yet: the owner table gives the chat to the TypeScript engine. The source is `desktop/acp_backend.ts`, read at blob `d916bf3fee894db9cd07153083dfeefa38129aa9`.

`src/chat/launch.rs` makes a start of the main agent: what `start()` and `ompConfigs()` do up to the process. The start
itself is `lucid_models::omp_start`, the sandbox that of `lucid_cli::run`. Before each start the TypeScript engine
prepares it (`/internal/agent/prepare`): the skills of the workspace as omp's own SDK finds them, and the addresses for
the extensions.

`src/chat/host.rs` is what `prompt()` does around a turn: the rule for the model before every prompt, and three questions
to the TypeScript engine (`/internal/chat/preamble`, `ended`, `usage-limit`), which still keeps the persona, the profile
and the logs of turns.

`src/chat/beside.rs` says what a turn makes besides its answer: the picture of how far it is (`turn_progress.ts`, sent
after each call and every 5 s), previews, design documents, blocks of the gate and extensions left out (from the error
output of omp), and why a provider refused. The agent's tools and extensions report to the TypeScript engine, which
holds their tokens; it hands the reports on (`/internal/chat/events`, asked again and again while a turn runs) and
checks the agents and slash commands a call drafts (`/internal/chat/handoff`).

`src/chat/config.rs` keeps the models, modes and commands of omp and answers `/api/config`, `/api/config/refresh`,
`/api/setConfig`, `/api/modes`, `/api/uimode` and `/api/commands`. It writes `omp-catalog.json` of
`desktop/lean_start.ts` (blob `15221f0935bc4073c669c736baa454239096122f`), `lastModel`, `modelsSeen` and `mainFullAuto`.
Which model a new session starts on depends on the connected accounts, so TypeScript is asked
(`/internal/chat/startup-model`).

`src/chat/routes.rs` answers `/api/chat`, `attach`, `cancel`, `permission` and `status` when the table gives the group
`chat` to this program, `src/chat/stream.rs` is `ndjsonStream` of `desktop/chat_stream.ts`. What a message is for the
model, the window and a running turn (`askOfChat` in `desktop/dev.ts`) is asked of the TypeScript engine
(`/internal/chat/ask`). `bun tests/real_chat.ts` sends the same requests to both owners before the real engine and
compares every answer, every card with each answer it offers, what is kept of an answer, and the audit.

`src/chat/approve.rs` says what the agent may do: `Rules` of `lucid-session` over the user's files, the settings and the
policy, read at every question, and the audit through `/internal/security/event`. Full auto is off while words of a guest
are in the turn and the user said so (`guestSpoke`). A call omp does not ask about reaches the TypeScript engine, which
holds the agent's token; it comes here as a `decide` among the events of the turn, and `/internal/chat/answer` takes the
answer back. That is no when the turn ends, the agent gives the call up, or no turn asks for events any more.

`src/chat/link.rs` keeps the two engines at one answer to "which session is open" (`desktop/outside_chat.ts`, blob
`8b368aa2b5ede4e0c78e41d6a25744399db42471`, is the other end). The chat tells its session, its turn and its model over
`/internal/chat/sync` and gets back what the TypeScript engine wants of it: a restart, a restart that keeps the
session, a new session, no start while the folder changes, a note. So the settings, the skills and the history ask one
owner, whoever it is. `/api/session/archive` refuses a session that the Rust chat has open.

The agent's own tools have a token of this program, made anew at each start of the engine. With it they get the notes
sent into a turn and say what omp still works on (`/api/agent/open-work`); their other calls go on to the TypeScript
engine, marked as the chat's.

`src/chat/secrets.rs` answers `/api/secret/*` but `manager`: `desktop/secret_intake.ts` (blob
`cd3a021509253c6a7718bba52ca6e0a170690107`) and `desktop/secret_routes.ts` (blob `af13a0483ef67dcb4ea21901f9447f298aeea808`). Each start of the chat's agent gets a
token of its own in `LUCID_SECRET_REQUEST_TOKEN`, which the extension takes out of its environment again; a lane gets
none. The dialog is an event of the turn (`secret-request`), and a request ends with its turn. The value goes into the
vault through `SettingsGroup`; the text-file fallback is `lucid_vault::secret_fallback`. The audit goes through
`/internal/security/event` (`secret_intake`). `bun tests/real_secrets.ts` runs it with the real omp. On purpose
different: a request ends with the turn that asked, also when the dialog is still open (TypeScript keeps it for up to
10 minutes), and the token is new at each start of the agent (TypeScript: at each start of the engine).

`src/chat/grants.rs` answers `/api/sandbox/grant` and `/api/security/sandbox-grant/add` and `revoke`:
`desktop/sandbox_grants.ts` (blob `538247d71c690b6d9d0214d7a8aaa7176ebe8b20`) and those routes of `desktop/dev.ts`. The user's yes is parked
here, in memory. The saved list (`sandbox-grants.json`) is of this group: the TypeScript engine reads it and writes it
only while it has the chat, and the start of the chat's agent takes the list of before over. `bun
tests/real_grants.ts` sends the same requests to both owners. The right on a folder itself is Windows only: its decisions
are tested on the text of the paths and of the calls, and were not run on Windows. On purpose different: the elevated
helper gets each argument quoted, so a folder with a space stays one argument.

`src/chat/idle.rs` ends an omp that nobody needed for 10 minutes (`ompWork` and `turnEnded` of `desktop/lean_start.ts`,
blob `15221f0935bc4073c669c736baa454239096122f`) and looks at the processes of a call that says nothing. Whatever it
cannot learn keeps omp. The TypeScript engine says what only it knows (`/internal/chat/needed`): a guest, a goal, an
automation. The next message opens the same session again.

`src/chat/recovery.rs` answers `/api/newSession`, `/api/session/load`, `/api/session/busy`, `/api/needed`,
`/api/session-health`, `/api/recovery/*` and `/api/liveness/stop-call`, from `desktop/acp_backend.ts` at blob
`cfa7588c4cbb513d3d0a79bca0bda38028877c45`, and writes the incidents. Whether an agent has a session open is asked of
the TypeScript engine (`/internal/chat/held`).

On purpose different:

- The settings files for omp are written to `engine-chat` in the start folder's root, so the two engines never write
  the same one.
- A sandbox that is required and missing refuses the start. TypeScript starts and refuses the shell commands.
- A policy that permits no known model refuses the start. TypeScript starts omp and refuses the turn.
- "Refresh models" starts a new omp and goes on with the same conversation, model, mode and thinking. TypeScript opens
  a new session.
- When a new omp does not go back to Plan mode, no message goes to it until the user chooses the mode again.
- What came in the 4 ms after a write goes to the window in one piece. TypeScript writes one for each event. An answer
  of 100,000 pieces: some 240 reads for the window, and 12,000 with TypeScript.
- A window that is 4,096 events behind is let go and attaches again. TypeScript keeps everything in memory.
- A line omp writes to its error output counts also when it comes in two pieces. TypeScript misses it then.
- How long earlier turns took is read from the end of `lucid-latency.jsonl` when the chat begins.
- A `session/load` that omp refuses answers 422 with the reason. TypeScript answers that it went well, and the next
  message starts a new session.
- The incident of a restart says that the agent process had ended. TypeScript says that it exited, also when LUCID
  ended it.
- `/api/config/refresh` does not restart the helper omp of the TypeScript engine.
- The lines `[ASKSAGE_DIAG]` are not kept for the error of a turn yet.
- On Windows the agent first answers `--version` inside its container, at each start; TypeScript keeps the answer. When
  it does not answer, nothing starts, as with `lucid` in a terminal; TypeScript may go on without the container. The
  TypeScript engine looks again at the folders the user gave before each such start (`/internal/chat/folders`).
  Run on Windows Server 2022 with the real omp in the real container: start, questions, stop, a rest, a folder given for
  good, the end (`tests/real_chat_contained.ts`). First answer after about 18 to 24 s, TypeScript 18 to 21 s; after a
  rest 12 to 13 s and 11 s. LUCID's check of the container is 2 to 2.5 s of it.
- On Windows an agent counts as ended when `taskkill` ended its whole tree or nothing is left in its job. TypeScript
  goes by the answer of `taskkill` alone, which reports a failure also when a process was gone before its turn.
- The card of a tool without a card of its own names that tool and lists every argument. TypeScript names omp's kind of
  tool. No card offers what omp would keep by itself ("Always allow"), so every call comes back to the rules. A card for
  a command that asks every time has no `program`.
- "Allow for the rest of this turn" covers what starts the same programs and reaches no further. In TypeScript the
  answer to a command of several parts covers every later command of the turn.
- A tool that omp asks about because of a folder the user set to ask every time asks. TypeScript lets it run by its mode.
- The policy is read at every question, TypeScript reads it when it starts.
- Goals, automations, sharing and the scheduler stay in the TypeScript engine, which asks for their turns at the front
  door like the window. What a goal allows comes with its message (`goal` of `/internal/chat/ask`), and its dial is
  applied here (`agent_turn/dial.rs`, from `goal_dial.ts` and `exec_policy.ts`). A sub-agent goes by the dial as well.
- The chat changes its owner while LUCID runs: the one that loses it ends its turn and its omp, and the other opens the
  same session at the next need, in the mode of the composer. A session without a prompt is not handed over, because omp
  has not written it down. Notes that wait without a turn go along, each once, and a guest's stays a guest's. When the
  engine before did not say what it had open, or a note is not taken, the next turn tells the user.
- A goal's checker model is chosen in the TypeScript engine from the models the chat offers, whichever engine has it
  (`listsThere` in `desktop/acp_backend.ts` asks `/api/config`), so the choice is the same.

## The groups `assist`, `model-choice`, `ask` and `image-edit`

What asks a model beside the chat (`src/side/`), the two model choices (`src/settings/model_choice.rs`) and the image
editor (`src/image_edit.rs`). `bun tests/real_side.ts` sends the same requests to both owners before the real engine.

| TypeScript source | here |
|---|---|
| `desktop/explain_command.ts`, `harness/voice/spoken_digest.ts`, `analyzeWork` of `desktop/skill_studio.ts` | `src/side/assist.rs` |
| `desktop/ask_lucid_service.ts`, `desktop/agent_buddy_service.ts` | `src/side/ask.rs`, over `lucid_features` |
| `Backend.complete` and `pinSessionModel` of `desktop/acp_backend.ts` | `src/side/`, over `lucid_models::short_answers` |
| `desktop/image_edit.ts`, `desktop/ask_lucid_images.ts` | `src/image_edit.rs`, over `lucid_features::image_edit` |

What the TypeScript engine holds (the open session, the model list, the fleet, the goal, the knowledge graph, stored
sessions, the work of the last week) is read with `/internal/side/view`, one named view per call.

Differences:

- The block of a question's attached files is built and scanned by the TypeScript engine (the side view `attached`).
  Without it the question is refused.
- The organization's list of models also counts for the keyed request that explains a command.
- A screen that gives no readable summary sends no picture of it.
- A cut of a long text drops a character that would be split; the original keeps half of it.
- The image editor follows no redirect, refuses a linked image folder and reads no file over the output limit.
- The short-answer process is started by code that repeats `src/chat/launch.rs`. To be shared.
- An image provider that answers and closes while a large upload is still being sent reads "Could not reach OpenAI";
  the TypeScript engine shows the provider's answer. Seen with a test server only.

The short-answer process starts again after a restart of the TypeScript engine's agent. It is ended, and none starts,
while `/api/agents/folder` is with that engine, and it is ended when neither `ask` nor `assist` is owned here.

## The group `browser`

`src/browser.rs` is the mailbox of `desktop/browser_control.ts` and the fifteen `/api/browser/*` routes. The window
side was already ported (`lucid-app/src/agent_browser.rs`). Who sent a tool's request only the TypeScript engine
knows for its own agents and held lanes, so `src/agent_sender.rs` asks it (`/internal/browser`, `sender`) and has it
prove the answer to a lane (`prove`); the chat of this program is named by the front door. The list of processes stays
there, so each change of the window's status is sent over (`status`). A `close` stays queued until the window takes it.
Checked by `tests/real_browser.ts`.

A change of owner from the TypeScript engine to this program forgets that a window is open: `/api/browser/close` then
answers `closed: true` and queues nothing. The Rust app closes such a window by itself; the Electron app leaves it open
until the user closes it or an agent opens a page.

## The group `preview-relay`

`src/preview_relay.rs` holds an agent's `preview_inspect`, `preview_act` and `preview_screenshot` for the window.
The glow of the panel belongs to the chat of the TypeScript engine, which is told (`activity`). `preview/open` stays
there, since it speaks into that chat and reads the file with `preview_inline.ts`. Checked by
`tests/real_preview_relay.ts`.

## The groups `build-info` and `release-notice`

The built-in table gives both to this program (`src/app_facts.rs`). `/api/build-info` is said from this program's own
build and environment; the port is the front door's. `/api/release-cleanup` reads the report that the TypeScript engine
writes at a start after a move from a development build to a release, and `ack` marks it. Both programs replace the file
whole.

Differences: a `LUCID_IDENTITY_PORT` that is not a plain port number counts as none.

## The group `left-out`

The built-in table gives it to this program (`src/left_out.rs`): `/api/left-out`, the files made for omp that a LUCID
session does not load. The agents' folders it asks the TypeScript engine for (`GET /api/fleet/status`). Once the Fleet
is this program's, that route has to be lent to the TypeScript engine or the folders asked within this program. What the user was
told is kept in `lucid-left-out.json` with the same keys (`Bun.hash` of the paths), so a note read once stays read
whichever program owns the group.

Differences: `config.yml` is read as a stream of events, so an alias is never unfolded; of its types only the string
matters, and the two YAML readers differ on some files that are broken. The folders are searched one after another, each with its own 3 s. A file that is no plain file is not opened.

## `/api/secret/manager`, in the group `settings`

The dialog's question about another secrets manager (`src/settings/manager_question.rs`). It is of the group `settings`
because a manager named with the enterprise add-on becomes a vault destination in the settings file. The other
`/api/secret/*` routes are of the group `chat` (see "The chat"): a question that waits belongs to the turn that asked.

## The groups `share-guest` and `share-host`

Sharing a session (`/api/collab/*`). `share-guest` is this device in another one's session, `share-host` is others in
this one's. The protocol, the cryptography and the rules are the crate `lucid-relay-client`; `src/share/` has the
socket, the routes and one thread for each share. A released app and this program join each other's shares.

| What | Where it is |
|---|---|
| Room, key, links, roster, the relay and hosting policy, the guest inbox, the relay token | `share-host`, in memory |
| What guests see of the session, and what they may do to it | The TypeScript engine: `/internal/share/taps` (asked over and over while a share runs), `context`, `lane`, `act`, `transcribe`, `state`, `audit` (`desktop/outside_share.ts`) |
| Serving a relay from this device | The group `sharing`, still the TypeScript engine's; `share-host` asks `/api/collab/relay/status` |

Without an answer of the TypeScript engine the posture is unknown, which guests get as the strictest, nothing of a lane
is replayed and nothing is done. Each question to it has a time limit. A share ends when its group goes back to the
TypeScript engine, when its relay closes the room for good, when this device stops serving the relay it runs on, and
when a relay sends far more than a share needs (`FLOOD_*` in `relay_client.rs`).

Differences, all on the strict side:

- A guest's link is checked as the whole room address: user names, queries, fragments and other schemes than `ws` and
  `wss` are refused, and the room id is made of letters, digits, `_` and `-`. No redirect is followed.
- A message of a relay is at most 8 MiB, and what waits to be sent or read is bounded.
- A join whose room was closed and opened again goes on watching only: the write token of the link is not said again,
  and the window is told to join anew. The TypeScript guest ends when the room closes.

Differences in what guests see:

- After the host's connection came back, guests that the relay kept are back with their right without a new hello.
- The window of a joined session says when it is being dialed again, and nothing is reported as sent meanwhile.

Live test: `tests/real_share.ts`.

## The group `subagents`

`GET /api/subagents` (`?laneId=`), what the delegation card reads of the subtasks of Main's session or an agent's:
`lucid_session::subagent_activity` over omp's folder, in `src/subagents.rs`. It has no state and writes nothing. The
session is the one `/api/session/busy` or `/api/fleet/status` names, asked through the front door, so it holds
whichever program has the chat and the lanes. A session nobody names has no runs.

Live test: `tests/real_subagents.ts`.
