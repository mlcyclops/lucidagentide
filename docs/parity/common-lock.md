# One lock for the Electron app and the Rust app

Status: the group locks are in use, the app lock is not. `lucid-engine-rs` holds the group lock `front-door-<port>` in the data
folder for its run, so a data folder has one front door on a port and LUCIDs on other ports run beside it. At its first
start of an engine it takes two more when they are free. When another LUCID has them, its engines do without what they
stand for during its whole run: `lane-holders` in the data folder (its agents then end with the engine) and
`whisper-<port>` under `~/.omp` (its dictation server then gets another port). The TypeScript engine holds
`controller-lanes` in the data folder for its run; an engine that does not get it brings no controller lane back,
takes none back from a holder and starts none, and asks again every 2 s, so it has them once the other LUCID has closed.
A change of `controller-pairings.json` or `controller-lanes.json` is made under `locks/<file name>.lock`, held for that
one change. So is a change of the settings file, under `locks/settings-file.lock` beside it: the vault's own locks are taken
inside this one, never the other way round. While both engines run side by side, `lucid-engine-rs` also holds the lock of each group with state files
it owns, shared for the groups that several of them own together, and `owner-switch` while it takes or gives those
locks; the TypeScript engine behind it holds `engine-<port>` ([README.md](README.md), "Engine owners"). Code:
`desktop/common_lock.ts` (Bun, Node, Electron) and
`native/crates/lucid-base/src/common_lock.rs` (Rust). Tests: `native/crates/lucid-base/tests/common_lock.rs` runs both
sides against each other as real processes; `desktop/common_lock.test.ts` runs the TypeScript side alone.

Both apps use the same data folder, and each has a lock of its own that the other does not know. There are two questions,
and they get two kinds of lock.

| | App lock | Group lock |
|---|---|---|
| Question | Is an app already open on this data folder? | May this process write this group of files? |
| File | `<data folder>/lucid-app.lock` | `<folder of the files>/locks/<group>.lock` |
| Held by | the app (Electron main or Rust), for the run | the Rust engine that owns the group, for the run, and every one that does for a shared group (a TypeScript engine holds `engine-<port>`, or `alone-<n>` without a start line, instead, see [README.md](README.md)); under `~/.omp` whoever writes, for that write |
| Second one | hands over its arguments and quits | gets nothing and does not write; a second Rust engine shares a shared group |

A table decides which engine owns a group. The lock does not replace the table; it catches the case where two processes
both believe they own a group, for example after an update that moved a group while an old engine was still running.

The group lock lies beside the files and not always in the data folder. Files under `~/.omp` are shared by instances on
different ports, which have different data folders and are allowed to run together. For such a group, only one instance can
own the lock for its whole run, so there everyone takes the lock around each write instead and lets go after it.
Such a lock for one write has a name of its own (`skills-write-<hash>`, `usage-write`, `agent-builder-write`), because an engine holds
`skills.lock` and `usage.lock` for its run and the files may lie in its data folder. The same holds for what is fetched into
`~/.omp/whisper`: `whisper-server` is held while the pinned server is staged there, `whisper-model` while a model is
downloaded.

A standing answer to an approval question is saved under `~/.omp/locks/policy-write.lock`. `lucid-exec.json` and
`lucid-egress.json` are each loaded, changed and saved while it is held, by every writer of either engine, so no saved
"allow" or "never" is dropped by another writer. A save that cannot have the lock within two seconds writes nothing:
the request the answer was about is denied and the chat says that nothing was saved. Code: `desktop/policy_lock.ts`
and `store_lock::policy_write` of `lucid-policy`; test: `native/crates/lucid-policy/tests/policy_lock.rs`. The egress
and whitelist files also keep their own `<file>.lock`, taken inside it.

The writes of the group `skills` go to folders that must not take a lock file: a workspace is the user's own folder,
often a git repository, where `git add` stops at a file without access rights, and an agent writes there; the folder
above a registry of the organization's policy may not be writable. So all their write locks lie in `~/.omp/locks`,
which every LUCID of a user shares whatever its data folder is. There is one per folder written to, named
`skills-write-<16 hex>.lock`: the first 16 hex digits of the SHA-256 of the folder's real path (links resolved; of a
folder that is not there yet, the real path of the nearest one above it, then the rest). The folders are a workspace's
`.omp`, `~/.omp`, the folder of the switches, that of the scan ledger and a registry's root. Two users who publish into
one registry take a lock each, so their writes do not take turns, as with the TypeScript engine, which takes none. A
development build may have left `<workspace>/.omp/locks/skills-write.lock` behind; nothing reads or deletes it. Code:
`native/crates/lucid-skills/src/lock.rs`.

## Decided

1. Electron gets the new lock beside its old one, in a small pull request of its own on `master`, later. This change does
   not contain it; what it needs is listed under "What Electron would have to change".
2. The Rust app also guards against older Electron versions, by holding their lock. This starts once it is tested on
   Windows and macOS.
3. Shared files under `~/.omp` get a lock for each write, not one owner for the whole run.
4. `lucid://` links stay with Electron until the Rust app is the released one.
5. No lock, no start: the app says why in one clear sentence and ends. That holds for an error as well as for a lock held
   by an app that does not answer. The sentences are under "When the app does not start".
6. Paths in the arguments are absolute. The message does not say in which folder the second start was made, so a start
   turns relative paths into absolute ones before it asks for the lock.

## How it works

Both kinds are an operating system lock on a file. The system drops such a lock when its process ends, by any means.
Nothing has to be cleaned up after a crash, so there is no moment in which two launches both clean up and both win.

Node has no call for such a lock, but it has SQLite built in, and SQLite takes one. An open `BEGIN EXCLUSIVE` on an empty
database holds a write lock on fixed bytes of the file. The transaction also changes one number, which makes a
read-only file an error, and is never committed. Nothing is ever written; the file stays 0 bytes long.

| | Call underneath | TypeScript | Rust |
|---|---|---|---|
| Linux, macOS | `fcntl` byte range lock | `node:sqlite` in Electron and Node, `bun:sqlite` in Bun | `rustix::fs::fcntl_lock` on all bytes |
| Windows | `LockFileEx` | the same | `LockFileEx` on SQLite's 512 bytes at 0x40000000 |

On Linux and macOS the file of a group has no access rights (mode 000) except for the moment in which a process opens it for
its lock. The holder's lock belongs to the process and not to the handle, so the holder must not open the file a second
time, and like this it cannot. The holder looks after these rights every 5 seconds. A file system that refuses to change them does not
stop a start. A backup of the data folder may report the empty file as unreadable.

Two processes that try a group's lock at once can shut the file on each other, so that the open of one is refused. That
try is crossed when this is shown: before the open the file had access rights (the try saw them, or set 0600 itself),
and after the refusal it has mode 000 again, asked before the try shuts it itself. A crossed try means that somebody
else is at the lock, not that something is wrong: the next one follows after the pause, and after the deadline such
tries go on for at most a quarter of a second more before the answer is "held". Any other refusal is told as an error
once it has come back for a quarter of a second with no answer and no crossed try in between: a folder in the file's
place, a file of another user, a read-only file system. SQLite opens a file read-only when it may not write it, so a
try of the TypeScript side can also end with "attempt to write a readonly database", when the rights come back between
its two opens. Nothing shows that one to be crossed, so it counts like any other refusal. Windows has no such rights,
and nothing of this happens there.

Rust must not lock the whole file on Windows, as `File::try_lock` of std does. A Windows lock also stops others from
reading, and SQLite reads the start of the file before it asks for its lock.

A group that several processes write safely together is held shared (`group_lock_shared`): a `fcntl` read lock on all
bytes, on Windows `LockFileEx` without `LOCKFILE_EXCLUSIVE_LOCK` on the same bytes. Any number of processes hold it at
once, and while one does, every try for the group alone is refused, SQLite's `BEGIN EXCLUSIVE` too. Only the Rust side
takes shared locks. On Linux and macOS a process holds each file once, so a lock it has is never changed from shared to
alone.

Who takes a shared lock learns whether another such holder was there. That has to be asked with the lock already held,
so that the other one cannot end in between, and a try of SQLite, which holds its shared lock on the way to the one it
wants, must not count. The two are told apart by the bytes SQLite never locks:

- Linux, macOS: a front door's read lock covers all bytes, SQLite's never the first one. The new holder asks
  (`F_GETLK`, a write lock on byte 0) whether another process has a lock there.
- Windows, where a lock also stops others from reading and SQLite reads the start of the file: a holder also locks the
  byte after SQLite's 512, at 0x40000200, and tries to have it alone before that. SQLite never locks that byte.

Electron needs no new native module: 44.5.1, the version in `desktop/package.json`, brings Node 24.21 with `node:sqlite`.
Other ways were ruled out. `flock` cannot be called from Node. A lock file that holds a process id needs cleaning up.
Socket names that vanish with their process exist on Linux but not on macOS.

The app lock also has an address. The holder listens on a free port of 127.0.0.1 and writes the port and two random
tokens to `lucid-app.endpoint`, readable by its user only. The second start connects, checks that the listener knows the
first token, sends the second token with its arguments as JSON, and quits once the holder has answered `ok`. The address
file never decides who holds the lock. When it is missing, old or damaged, that means "no answer yet". When the holder
cannot write it, the holder is still the app, and its result says so (`unreachable`) for the log. A process that is killed
while it writes the address leaves a temporary file (`lucid-app.endpoint.*.tmp`); the next holder deletes it.

Many files opened at once can mean many starts at once. Once a start has shown the second token, the holder does not close
its connection in favor of another, so each is heard exactly once.

The holder's `on_second` answers yes or no. It says no until the app holds all its locks and can use the arguments, and
again from the moment it starts to quit. On a no there is no `ok`, and the second start keeps trying: it takes over when
the first one ends in time. A failure inside `on_second` counts as a no.

A start therefore repeats three steps until its time is up (5 seconds by default in TypeScript): try the lock, try to
hand over, wait 5 to 25 ms. It ends in one of four ways: this process is the app; the arguments were handed over;
somebody holds the lock and does not answer; or an error.

`on_second` only puts the arguments in a queue and returns at once; the window is a matter for later. A start whose time
runs out while `on_second` works is told "does not answer", although its arguments are still used.

## When the app does not start

Without the lock the app does not start. It shows one sentence in a system dialog, writes it to the log, and ends with an
exit code other than 0. `<file>` is the full path of `lucid-app.lock`, `<reason>` the text of the error.

| Case | Result of the call | Sentence |
|---|---|---|
| Another app holds the lock and does not answer | `Held`, `"held"` | LUCID is already running but does not answer, so it was not started again: close it, or end it in the task manager, and then start LUCID once more. |
| The lock file cannot be created, opened or locked | an error | LUCID could not start because it cannot use the file `<file>` (`<reason>`): make sure that your user may write to it and that the disk is not full, and then start LUCID once more. |
| The old lock is left over from a crash (Rust app, step 2) | see "Old versions" | LUCID could not start because it did not end properly last time and left the file `<data folder>/SingletonLock` behind: make sure that no LUCID window is open, delete that file and `SingletonSocket` beside it, and then start LUCID once more. |
| An old Electron version runs (Rust app, step 2) | see "Old versions" | An older LUCID is still open and has taken what you opened: quit it, and then start LUCID once more to use this version. |
| Another app holds the lock and the arguments are longer than 64 KiB | an error, "arguments too long to hand over" | LUCID is already running, and what you opened is too long to pass on to it: open it from inside LUCID instead. |

## What happens when

| Case | Result |
|---|---|
| Crash, `kill -9` | The app lock is free at once. The next start replaces the old address. Engines have their group locks, from step 5 below on. |
| Stale lock | Does not exist. The files stay on disk and mean nothing by themselves. |
| Two starts at the same moment | One wins, the other hands over. If both refuse each other, both try again after a random pause. |
| A second `lucid-engine-rs` on the folder | It shares the groups that are shared; any other group with files stays with one ([README.md](README.md)). |
| Suspended or hanging holder | It keeps the lock. The second start gives up when its time is up and does not take over. When the holder is ended, a waiting start wins. |
| Copied data folder | The copy has its own lock and starts free. The copied address is deleted by the first start there. |
| Folder renamed or replaced while held | Not supported: do it with every LUCID app closed. An app that ends deletes only the address it wrote itself. |
| Same folder by another path or a symlink | Same file, same lock. |
| Network folder | Not tested, not supported. |
| Synced folder (OneDrive, Dropbox) | Not supported: the lock is for one machine. |
| Different user | Cannot open the owner-only file: an error, not a won lock. A start as root creates files that the user cannot open afterwards; the sentence for the user names the file. |
| Read-only lock file | An error on both sides, not a won lock. |
| Something that is no file in place of a group's lock file | The engine that needs the group does not start. An engine that needs none ignores it. |
| Lock file of a group with mode 000 | The normal state on Linux and macOS, held or not. |
| A pipe or something else that is no file in place of the lock file | An error on both sides, not a won lock. |
| Lock file with content | The Rust side takes the lock, the TypeScript side reports "file is not a database" and does not start if it needs that group. Nothing of ours writes there. To recover, quit every LUCID app and engine on this folder, and then delete the file. |
| Full disk, address cannot be written | The app starts and later starts are told that it does not answer. If the lock file itself cannot be created, that is an error. |
| Container (Snap, Flatpak) that shares the folder but not the network | The lock holds, the address leads nowhere: the second start ends as "does not answer". |
| Lock file deleted while held | Not supported: nothing may delete `*.lock` while an app or an engine may run, a cleanup or a reset included. |

Two rules for the code of the holder:

- The holding process never opens `lucid-app.lock` or a file in `locks/` elsewhere, for example in a backup that reads
  the whole data folder.
- In JavaScript, garbage collection closes a database nobody refers to. The module keeps a reference; a test covers it.

The holder's answer means that its listener works, not that its window does. Bringing the window to the front stays the
app's work. Windows and Wayland only allow it with the help of the second process, and the handover message has room for
what that needs.

## Old versions

An installed old version does not know the new lock, so during the change each app holds the old locks too.

**Starting.** An app takes the common lock first and then the old ones: Electron its own; the Rust app its own old one and
then Electron's. Until it has all of them, its `on_second` says no; otherwise a third start could hand its arguments to an
app that is about to let go. If an old lock is taken, the start lets go of everything it holds and tries again until its
time is up. When the old app has already taken the arguments, the start does not send them again: it only watches
whether the old lock goes away. If it does, the old app was quitting, and the start begins again with the common lock.
If it stays, the start ends.

**Quitting.** From the first moment `on_second` says no. The engine stops. Then the old locks go, Electron's first and the
old Rust one after it, and the common lock last. The simplest way to do that is never to release the common lock: it ends
with the process. In the other order, a start could win the common lock, hand its arguments to the app that is just
ending, and end too, and nothing would run.

Both rules are the same for both apps.

### The Rust app and Electron's lock

On Linux and macOS, Chromium's lock is three links in the data folder. `SingletonLock` names a computer and a process,
`SingletonSocket` leads to a socket in a private folder under the temp folder, and `SingletonCookie` holds a number that is
also in that private folder. The rules below come from the Chromium source of Electron 44.5.1 and were tried on Linux with
that Electron, unmodified, against a small program in the place of the Rust app.

- **Holding it.** The socket listens and `SingletonCookie` and `SingletonSocket` exist before `SingletonLock` does. Each
  link is created only if there is none. A `SingletonCookie` that is still there is kept, and its number used. If one of the
  steps fails, the Rust app does not hold the lock. Each connection has a thread of its own that never waits for the
  window, and each gets an answer: `ACK` once the arguments are in the queue. An answer after 5 seconds was accepted.
- **An old Electron is running.** The Rust app connects to its socket and sends its arguments as Electron does. On `ACK` the
  old app uses them and comes to the front, and the Rust app shows the sentence for it above and ends with exit code 0. On
  `SHUTDOWN`, and without an answer, it tries again until its time is up and then ends as "does not answer". It never ends
  the other app.
- **A lock is left over from a crash**, of either app. This is the case when `SingletonLock` or `SingletonSocket` is there,
  nothing answers on the socket until the time is up, and `SingletonLock` names no running LUCID. The Rust app then
  changes nothing, does not start, and shows the sentence for it above. It never deletes a lock that is not its own: a
  delete goes by name, and the system has no call that ties it to what the link said a moment before. Deleting the
  files by hand works, and so does starting the old LUCID once and quitting it, which removes all three.
- **The Rust app is quitting.** Callers wait while the engine stops. Then `SingletonLock` goes, then `SingletonSocket`, then
  the socket itself. `SingletonCookie` stays; the next holder uses or replaces it. After that every caller that is still
  connected gets `SHUTDOWN`, and the process ends once all have been answered. Electron takes `SHUTDOWN` as "start
  yourself", and can, because the lock is gone. A caller that has waited 10 seconds gets `SHUTDOWN` before that; the
  old Electron then ends without starting, and the Rust app quits undisturbed.

| Tried with real processes, Linux | Result |
|---|---|
| Rust stand-in runs, old Electron starts | `ACK`, arguments heard, Electron ends |
| Old Electron runs, stand-in starts | `ACK`, arguments heard as `second-instance`, stand-in ends |
| Old Electron is quitting and has said `ACK`, stand-in starts | the stand-in sees the lock go and runs |
| Stand-in quits, old Electron starts at a random moment, 120 rounds | Electron runs each time |
| Stand-in quits, a second stand-in starts at a random moment, 20 rounds | the second runs each time |
| `SHUTDOWN` while `SingletonLock` is still there | Electron ends; this is why the lock goes first |
| Engine needs 25 seconds to stop | Electron gets `SHUTDOWN` twice, 10 seconds apart, and ends; the stand-in goes on |
| Stand-in or Electron killed, stand-in starts | it refuses and changes none of the three links |
| Then the old Electron started and quit, or the files deleted by hand | the next stand-in runs |
| Old Electron and stand-in start on a leftover lock, 20 rounds | Electron runs, the stand-in hands over |
| New Electron (both locks) quits, a new or an old Electron starts before it has ended | the second runs |
| Old Electron quits, new Electron starts | the new one lets go of both, tries again and runs |
| Two new Electrons at once, 40 rounds | one runs each time |

macOS uses the same scheme in Chromium but was not tried. On Windows, Chromium opens a file named `lockfile` in the data
folder for itself alone, and the system deletes it with the process, so nothing is left over. Holding that file should have
the same effect, without the handover: there the Rust app would only say that an older LUCID is still open and has to be
quit first. Not tried.

### Electron and the old Rust lock

On Linux and macOS the old Rust app answers on `lucid-instance.sock`, which Node can connect to. On Windows it holds
`lucid-instance.lock` open.

None of this is in the code yet, because it depends on which old versions have to be supported.

## Order of work

1. Both sides and tests, no caller. Done.
2. The Rust app takes the new lock, then its old one, then Electron's, the last after the tests on Windows and macOS. All
   rules under "Old versions" come with it. No Rust app from before this step is released. If one has been by then, step 3
   takes its old lock too (`lucid-instance.sock`, on Windows `lucid-instance.lock`).
3. Electron takes the new lock, then its old one. From here on both apps know each other, if step 2 is complete.
4. The Rust engine takes the locks of the groups it owns for its whole run, and the TypeScript engine one lock for its port.
   Neither starts to own a group while the other's lock is held. Done, in the data folder
   (`desktop/engine_owners.ts`, `native/crates/lucid-engine/src/owner_switch.rs`), and only in an engine that the Rust
   program in front has started.
5. A refused group lock means no writes to that group. Done, and stricter: the TypeScript engine does not start while somebody holds one of its groups. Still to do before a group with files under `~/.omp` moves: the lock around each write there, for instances with
   other data folders. `lucid-engine-rs` takes it for the groups `usage` and `skills`; a TypeScript engine takes none.
6. When no supported version is without the new lock, the old locks go.

To take a step back, release a version without the call. The files left behind do no harm and need no migration. Steps 4
and 5 go back before step 3 does.

## What Electron would have to change

For the later pull request on `master`; nothing of it is in this change:

- Call `appLock` with the data folder where `requestSingleInstanceLock` is called today, after the folder name has its
  port suffix, and keep the old call right after it. `appLock` is asynchronous, so what follows it at the top level of
  `main.ts` moves behind an `await`.
- Use the same code for the arguments of `onSecond` as for the `second-instance` event, and return true. Return false
  until the old lock is held too, and from `before-quit` on.
- Show the sentences above for `held` and for an error, and quit. Log `unreachable`.
- When `requestSingleInstanceLock` says no, let go of the new lock and follow the rule under "Old versions". It sends the
  arguments each time it is called, so call it again only once `SingletonLock` (on Windows `lockfile`) is gone.
- On quit, call `releaseSingleInstanceLock` once the engine has stopped, and do not release the new lock at all: it ends
  with the process. After a relaunch the next process tries until the old one has ended.
- On macOS, deep links arrive as the `open-url` event of the running app and not as arguments. Electron stays the app
  registered for `lucid://` until the Rust app is the released one.
- Put `desktop/common_lock.ts` into the packaged main process.

## Tested on

| System | What ran |
|---|---|
| Linux x64 | all tests, with Rust, Bun 1.4.4 and 1.5.0, Node 26.15.0, and Electron 44.5.1 as Node; by hand what is listed under "Old versions" |
| macOS arm64 | nothing by hand; the `macos-arm64` row of `rust-app.yml` runs the Rust and Bun part, and Node if it is there |
| Windows x64 | nothing by hand; the `windows-x64` row of `rust-app.yml` runs the Rust, Bun and Node part, and logs what SQLite makes of a lock on the whole file |
