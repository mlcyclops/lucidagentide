# Parity gate for the Rust desktop app

`staging/rust-integration` replaces the Electron desktop app with a native Rust app (ADR-R001 in `DECISIONS.md`).
Its pull request into `master` stays a draft, and is not merged, until the parity table says the Rust app does
everything the Electron app does.

## The rule

The pull request is ready for review when every row of `docs/parity/inventory.md` has status `parity`,
`retired` or `deferred`, and every `parity` row reads `yes` (or `n/a`) for Windows, macOS and Linux, all at one
commit of `staging/rust-integration`. A `kept` row keeps the gate open. A person marks it ready. Nobody working on
the port merges it.

Some areas are not ported: today's code keeps doing them, and the Rust app has to reach them (ADR-R010,
[`kept-areas.md`](kept-areas.md)). No row reads `deferred` today. Both apps must be able to run at the same time
before the merge (ADR-R004 item 8).

## Files

| File | Holds | Owner |
| --- | --- | --- |
| `docs/parity/README.md` | this gate | integration lead |
| `docs/parity/inventory.md` | one row per user-visible function of the Electron app | parity lead |
| `docs/parity/modules.md` | the engine modules under `desktop/` that do not touch omp, and the crate each goes to | core lead |
| `docs/parity/creator-design.md` | how Creator Studio and the Design editor map onto egui, and their slices in order | the Creator and Design port units |
| `docs/parity/kept-areas.md` | the engine routes of the areas ADR-R010 keeps | integration lead |
| `docs/parity/plan.md` | every area of `desktop/` mapped to a crate, a host and a port order, with the files each unit owns | integration lead |
| `docs/parity/engine-owners.json` | which group owns each engine route and state file | the unit that adds the route or the file |
| `docs/parity/evidence/` | before and after captures, named by row id | parity lead (before), the unit that ports the row (after) |

## Inventory rows

One row is one thing a user can do or see: a screen, a dialog, a control, a shortcut, a setting, an installer
or updater behavior, a launch argument. Rows are grouped by area and numbered within it (`SHELL-001`,
`FLEET-014`). A row is written from the Electron source at a named `master` commit and cites the file and line.

| Column | Content |
| --- | --- |
| ID | area prefix and number; never reused |
| Function | what the user does or sees, in one line |
| Electron location | file and line in `desktop/` |
| Rust equivalent | crate, file and line, and the test that covers it |
| Status | `parity`, `partial` (say what is missing), `missing`, `kept` (name the ADR), `retired`, or `deferred` (name the decision) |
| Windows, macOS, Linux | `yes`, `no`, `n/a` (by design), or `untested` (code exists, no test or CI run on that OS) |

Status meanings:

- `parity`: same function, in the same place, with the same effect. A deliberate difference counts as parity
  only when an ADR in the R series accepts it and the row names that ADR.
- `partial`: some of it works. The row says what does not.
- `missing`: nothing in the Rust app yet.
- `retired`: an ADR removes the function. The row names the ADR.
- `kept`: the function stays with today's code and is not yet reachable from the Rust app, written
  `kept (ADR-R010)`. It counts on its own line, neither as missing nor as done, and the gate stays open while there
  is one. A row whose page opens from the Rust app, works, and gives the memory back when closed becomes `parity`
  and names the ADR (ADR-R010 condition a).
- `deferred`: the function stays in the product but its port waits until after this merge, written
  `deferred (ADR-R00N)`. An ADR names the areas it covers. Deferred rows do not count against the gate; the Electron
  app keeps serving them until a later port moves them back to `missing`.

`untested` is not `yes`. A row with code and no CI run on an OS does not count toward the gate on that OS.

## Evidence

Every row that reaches `parity` or `partial` gets a before capture of the Electron app and an after capture of
the Rust app showing the same steps, stored as `docs/parity/evidence/<ID>-before.*` and `<ID>-after.*`. The
pull request body links a side-by-side video per area. Rows that cannot be filmed (installer signing, the
updater feed) show the command and its output instead.

## Counting

`cargo xtask parity` reads `inventory.md`, prints the counts per status and per OS, and the `kept` rows per area,
and exits non-zero while the gate is not met. CI runs it on every push to staging and posts the counts; the pull request body repeats
them with the commit they were taken at.

## Which TypeScript a port copied

`master` changes the TypeScript after a port copied it. Each crate's `PORTING.md` therefore has one line per
ported module that holds the source path and the full 40-character git blob hash of the version that was copied,
normally as a table row:

```
| TypeScript source | blob | as of |
|---|---|---|
| `desktop/cron.ts` | `e91c7308a052da22f0b7978a08460f23e778e335` | `1a2b3c4d5e` |
```

`git rev-parse HEAD:desktop/cron.ts` prints the blob. The tool reads any line, table row or prose, that holds
exactly one `desktop/` or `harness/` source path and one 40-character hash; a commit hash or a file checksum is
not a blob hash. The last column is for people. When the port catches up with a change, replace the hash. Where
the copied version cannot be known, compare the code and write the hash with `checked against` in the last column.
A source that a module header names but the crate does not port gets a row whose second cell starts with
`not ported`.

`bun tools/port_drift.ts [ref] [--since <base>]` compares every line with the same path at `ref` (default
`origin/master`) and prints each module as `current`, `changed` (with the commits in between), `moved` or
`deleted`. `unrecorded` is a ported module without a line: a source that a Rust module header names, or a
`desktop/` module with the Rust file's name where the header names no script. `--since` lists only the crates
changed since `base`. A note that the copied blob is not in the ref's history means the port copied a version
the ref does not have, from staging or from another branch. CI posts the report on pull requests and never
fails on it.

## Keeping up with master

`master` keeps shipping the Electron app. `staging/rust-integration` takes it by `git merge origin/master`,
never by rebase. After each merge the parity lead diffs `desktop/` between the two `master` commits and adds or
updates the rows the change touches, so a feature that shipped during the port cannot be lost by the switch.

## The engine

The engine (`desktop/dev.ts`, the desktop modules and `harness/`) moves to Rust too (ADR-R001 amendment 3), except
what ADR-R010 keeps in TypeScript. What
a user can observe it do is listed in `engine-behaviors.md`. Those rows are open work and count beside the rows
of `inventory.md`; a row with nothing on screen is proven by a test in place of the captures. `cargo xtask parity`
reads only `inventory.md` today, so its totals leave them out.

Until the cutover ships, the TypeScript engine keeps running behind `lucid-engine-rs` ("Engine owners" below), and
the Rust app talks to that program over the same loopback HTTP API as the Electron renderer. It answers the groups the
table gives to it and passes every other request on. The TypeScript engine is not a Rust equivalent: rows marked
`parity` on its proof alone are still open, and their status is corrected in a later change.

## Engine owners

`engine-owners.json` says which engine answers each route and writes each state file while the TypeScript and the
Rust engine run side by side. `bun tools/engine_owners.ts` checks it against the source on every pull request that
touches `desktop/`, `harness/` or the table: add a route or a file to a group in the same change, or the check fails.
`bun tools/engine_owners.ts --list` prints what it reads from the source.

The file is `{ "version": 1, "groups": [...] }`. A group has these keys, and a reader refuses any other:

| Key | Value |
| --- | --- |
| `name` | unique, `[a-z][a-z0-9-]`, at most 32 characters |
| `step` | 0 to 5, the step of the engine port in which the group moves. A group moves as a whole |
| `owner` | `typescript` or `rust` |
| `routes` | `"METHOD /path"` strings. METHOD is `GET`, `HEAD`, `POST`, `PUT`, `PATCH`, `DELETE`, or `ANY` for a handler that takes every method (it may still answer 405) |
| `lent` | optional: `"GET /path"` or `"POST /path"` strings without `*`, each one of `routes`. What the TypeScript engine still answers when the Rust engine owns the group, see below |
| `files` | `{ "file": "root:path", "by": [modules] }`. `by` names the TypeScript modules that write or delete it; only the check reads it |

In a path `*` stands for any run of characters without `/`, and a last `/**` for that folder and everything under it.
A request belongs to one entry: of the entries for its method or `ANY` whose path matches, an exact path wins over a
pattern, then the pattern with more text before its first `*`, then the method over `ANY`.

File roots: `data` is `LUCID_DATA_ROOT`, `settings` the folder of `LUCID_GUI_SETTINGS_FILE` and `personal`
`LUCID_PERSONAL_DIR` (each `~/.omp` when unset); `omp` is `~/.omp` and `agent` is `~/.omp/agent`; `home` is the home folder; `workspace` is
the folder a session or agent works in; `temp` the system temp folder; `os` a place the operating system reads,
such as scheduled tasks; `user` a folder the user picks.

### While both engines run

`lucid-engine-rs` decides who owns what and tells the TypeScript engine in its start line. Only that program sends the
field; an engine started by the Electron app owns everything and does nothing of the following.

| What | The TypeScript engine, for a group it does not own (`desktop/engine_owners.ts`) |
| --- | --- |
| requests | answers 409 with `{"ok": false, "error": ..., "code": "not_owner", "group": ..., "owner": "rust"}`, reads as well |
| files | the modules under `by` ask `mustOwn("<group>")` before they write, and refuse. A database of the group is not opened at all, because DuckDB lets one process in |
| timers and programs it starts by itself | ask `owns("<group>")` and do not start |
| appending to the events, audit and blocks files, recording a new incident | always allowed; deleting old incidents is the owner's work |

`bun tools/engine_owners.ts` fails when a module that writes a file of a group does not ask. `settings` has its own rule
([settings-path.md](settings-path.md)): an engine that does not own it needs the part of a sender, which `lucid-engine-rs`
gives it. An owners file that gives `center` away is refused, because the engine does not start without it.

**The locks** ([common-lock.md](common-lock.md)) lie in `locks/` in the data folder. A TypeScript engine with a start line that
names owners holds `engine-<port>` for its whole run, and then makes sure that nobody holds one of its groups. One without
such a start line holds the first free `alone-<n>` for its whole run in the same way. `lucid-engine-rs` holds the lock of each group
with state files that it owns:

- `usage`, `incidents`, `skills`, `voice`, `reports`, `settings`, `fleet-boards`, `code-graph`, `network-rules`, `personal`, `browser-relay` and `left-out` stay sound when several processes write their files, so their locks are shared: every
  `lucid-engine-rs` on the folder may own them at the same time. A TypeScript engine asks for a group alone, which a shared
  lock refuses. The list is `SHARED` in `native/crates/lucid-engine/src/owner_switch.rs`; a group joins it when its writes
  allow that. The lock of any other group belongs to one `lucid-engine-rs`.
- While it takes or gives the locks of groups it holds `owner-switch` alone. Another one waits up to 12 s for that,
  longer than the holder waits for anything: up to 5 s for shared groups, all of them together (only a TypeScript engine
  that looks whether one is free can have it alone, and that one can stand still). Until it has the lock of a group,
  `lucid-engine-rs` does not answer for it: a request gets 503, as while the engine is away.
- Before a group goes to it, it makes sure that no `engine-<port>` and no `alone-<n>` is held. It takes a shared group
  first and then sees whether another `lucid-engine-rs` had it already ([common-lock.md](common-lock.md)): if so it does
  not ask, because that one has asked, and no TypeScript engine can have taken the group since.
- An `engine-<its own port>` that is held is the engine of a `lucid-engine-rs` that was killed, which ends a moment later:
  it is waited for, and until it has ended the new one does not keep `front-door-<port>`. So is an `engine-<port>` of
  another port whose `front-door-<port>` is free, for up to 10 s and before anything is taken; one that does not end by
  then counts as an engine that runs, and is not waited for again until the owners change. Only a regular file counts as
  the lock of an engine; one that cannot be opened counts as held.
- A TypeScript engine that is in the way before `lucid-engine-rs` has had an engine of its own up (the Electron app, an
  older release) does not stop the start: for this run every group with state files goes to TypeScript, and the log names
  the other one. A shared group that a `lucid-engine-rs` has stays with it. An engine that ends at such a start is started
  once more with the locks looked at anew, because another `lucid-engine-rs` can have taken a shared group meanwhile.
  Later, a change of owners that brings a group here is refused while that engine runs, and the user is told.

A group without state files, like `bundled`, has nothing to lock: every `lucid-engine-rs` on the folder answers its routes.
So two LUCIDs share a folder when both give each group with state files to the same engine and those in Rust are shared
ones. No other group with state files moves while both run: the user is told the port of the other one, or that it has no
start line. A shared group goes back to TypeScript only when no other `lucid-engine-rs` has it; else the engine does not
start with it and the last owners count again.

An older release of the Rust app, one whose engine still wants `usage`, `incidents`, `skills`, `voice`, `reports` or `settings` for itself, ends with a message and
does not start while a newer one runs on the folder. The newer one starts beside an older one that runs already.

An engine that is given no owners first looks into that folder. When a `lucid-engine-rs` runs on it (it holds
`front-door-<port>` for its whole run), or an engine behind one, or somebody holds a group of the table, it does not start and
says what to do. Nothing else in the folder stops it, and without the folder it starts as ever.

An engine that proves itself to `lucid-engine-rs` ([engine-start-line.md](engine-start-line.md), "The proof") also names its
groups. One that does not is from another release: it is not used, and the log says so.

**Lent routes.** A group in Rust may still need a single answer from the TypeScript engine. `lent` lists those requests. The
TypeScript engine answers one only when it comes over the private socket with the token of the internal calls
([internal-calls.md](internal-calls.md)) in `x-lucid-internal`; for everybody else it is refused like the rest of the group.
All other checks stay, so the request also carries the token of the one who sent it. A lent route writes no file of a
group its engine does not own, and `mustOwn` refuses that. It may write files of its engine's own groups and call out to
the network.

**Changing the owner while the app runs.** `lucid-engine-rs --owners FILE` reads a JSON object from group to owner that
counts before the table, at the start and again for each line `owners` on standard input. The TypeScript engine ends as a
whole, whichever group moves, and with it everything it does in the background. So `lucid-engine-rs` first asks it whether
it is busy ([internal-calls.md](internal-calls.md)): a chat turn, a goal loop, an agent, a scheduled job, an import, the
grooming of a knowledge graph or a render. While it is, the change waits, the log says for what, and
everything goes on as before. After a minute the user is told too. An engine that refuses the question counts as busy; one
that is silent for 5 seconds hangs and is ended. A file that names the present owners again takes the wish back.

A request that `lucid-engine-rs` answers for a group with state files takes a guard once its body is in, before it does
anything, and keeps it to the end of its work, also when the client has gone; so does the deletion of old incidents.
`voice` takes none: a model download would hold a change for as long as it takes; `lucid-engine-rs` ends its server,
starts and downloads before the other engine starts instead. A change is made only while no guard
is out, of any group: a request can have something to record in the TypeScript engine. Until then the change waits as
for a busy engine, and everything goes on; after a minute the user is told. It is found out by holding the guards back
for up to 1 s, at later tries for 100 ms; a request that comes meanwhile waits for it. From then until an engine is up
again, over the tries to start one and the way back to the last owners too, a request that comes to take a guard waits for
up to 30 s, and not past the moment at which that start has taken 30 s, and then gets 503, and nothing is done. That ends
earlier when the change is taken back, or no other owners are left to try. An engine that does not answer is ended without
all this. A group goes only while no guard is out. An engine that ended by itself or by that, while a request is at work
on a group that is to go, starts with the owners it had; once it is up the change waits for the request as any change does.

Then `lucid-engine-rs` refuses new requests, gives those on their way 3 seconds, ends the engine, takes or gives the locks
and starts the engine again. Cut is what the engine does not count as busy and what begins in those 3 seconds: a long
download, for example. A request in between gets an error and is not kept; nothing is sent twice. Measured on Linux with
the real engine: the other groups were away for about a second. When the engine does not come up with the new owners twice
in a row, the last ones that worked count again, until the next line `owners`. When none have worked since
`lucid-engine-rs` started, the table does. The user is told once the engine is up.

What the user is told is a line `[front-door] for the user: <text>` in the output of `lucid-engine-rs`. `lucid-app` shows it
as a notice (`front_door::for_the_user`).

**Programs that write files of a group.** A renderer that the engine has started ends with it, also when the engine is
killed: `desktop/owned_program.ts`. Its time limit ends the programs it has started as well. The next engine that owns `creator` marks the jobs such a program was doing as failed.

## What the gate does not cover

Herd, the relay and the lane holder are separate programs and are out of scope.
