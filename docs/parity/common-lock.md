# One lock for the Electron app and the Rust app

Status: designed and tested, called by nothing. Code: `desktop/common_lock.ts` (Bun, Node, Electron) and
`native/crates/lucid-base/src/common_lock.rs` (Rust). Tests: `native/crates/lucid-base/tests/common_lock.rs` runs both
sides against each other as real processes; `desktop/common_lock.test.ts` runs the TypeScript side alone.

Both apps use the same data folder, and each has a lock of its own that the other does not know. There are two questions,
and they get two kinds of lock.

| | App lock | Group lock |
|---|---|---|
| Question | Is an app already open on this data folder? | May this process write this group of files? |
| File | `<data folder>/lucid-app.lock` | `<folder of the files>/locks/<group>.lock` |
| Held by | the app (Electron main or Rust), for the run | the engine that owns the group, for the run |
| Second one | hands over its arguments and quits | gets nothing and does not write |

A table decides which engine owns a group. The lock does not replace the table; it catches the case where two processes
both believe they own a group, for example after an update that moved a group while an old engine was still running.

The group lock lies beside the files and not always in the data folder. Files under `~/.omp` are shared by instances on
different ports, which have different data folders and are allowed to run together. For such a group, only one instance can
own the lock for its whole run, so there everyone takes the lock around each write instead and lets go after it.

## Decided

1. Electron gets the new lock beside its old one, in a small pull request of its own on `master`, later. This change does
   not contain it; what it needs is listed under "What Electron would have to change".
2. The Rust app also guards against older Electron versions, by holding their lock. This starts once it is tested on
   Windows and macOS.
3. Shared files under `~/.omp` get a lock for each write, not one owner for the whole run.
4. `lucid://` links stay with Electron until the Rust app is the released one.
5. No lock, no start: the app says why in one clear sentence and ends. That holds for an error as well as for a lock held
   by an app that does not answer. The sentences are under "When the app does not start".

## How it works

Both kinds are an operating system lock on a file. The system drops such a lock when its process ends, by any means.
Nothing has to be cleaned up after a crash, so there is no moment in which two launches both clean up and both win.

Node has no call for such a lock, but it has SQLite built in, and SQLite takes one. An open `BEGIN EXCLUSIVE` on an empty
database holds a write lock on fixed bytes of the file. The transaction also changes one number and is never committed.
That makes a read-only file an error, because SQLite would open it and hold nothing. Nothing is ever written; the file
stays 0 bytes long.

| | Call underneath | TypeScript | Rust |
|---|---|---|---|
| Linux, macOS | `fcntl` byte range lock | `node:sqlite` in Electron and Node, `bun:sqlite` in Bun | `rustix::fs::fcntl_lock` on all bytes |
| Windows | `LockFileEx` | the same | `LockFileEx` on SQLite's 512 bytes at 0x40000000 |

Rust must not lock the whole file on Windows, as `File::try_lock` of std does. A Windows lock also stops others from
reading, and SQLite reads the start of the file before it asks for its lock.

Electron needs no new native module: 44.5.1, the version in `desktop/package.json`, brings Node 24.21 with `node:sqlite`.
Other ways were ruled out. `flock` cannot be called from Node. A lock file that holds a process id needs cleaning up.
Socket names that vanish with their process exist on Linux but not on macOS.

The app lock also has an address. The holder listens on a free port of 127.0.0.1 and writes the port and two random
tokens to `lucid-app.endpoint`, readable by its user only. The second start connects, checks that the listener knows the
first token, sends the second token with its arguments as JSON, and quits once the holder has answered `ok`. The address
file never decides who holds the lock. When it is missing, old or damaged, that means "no answer yet". When the holder
cannot write it, the holder is still the app, and its result says so (`unreachable`) for the log.

The first token keeps the arguments from a program that got the old holder's port by chance. It is no proof of identity:
every local program that connects to a holder is shown it.

The holder's `on_second` answers yes or no. It says no until the app holds all its locks and can use the arguments, and
again from the moment it starts to quit. On a no there is no `ok`, and the second start keeps trying: it takes over when
the first one ends in time. A failure inside `on_second` counts as a no.

A start therefore repeats three steps until its time is up (5 seconds by default in TypeScript): try the lock, try to
hand over, wait 5 to 25 ms. It ends in one of four ways: this process is the app; the arguments were handed over;
somebody holds the lock and does not answer; or an error.

## When the app does not start

Without the lock the app does not start. It shows one sentence in a system dialog, writes it to the log, and ends with an
exit code other than 0. `<file>` is the full path of `lucid-app.lock`, `<reason>` the text of the error.

| Case | Result of the call | Sentence |
|---|---|---|
| Another app holds the lock and does not answer | `Held`, `"held"` | LUCID is already running but does not answer, so it was not started again: close it, or end it in the task manager, and then start LUCID once more. |
| The lock file cannot be created, opened or locked | an error | LUCID could not start because it cannot use the file `<file>` (`<reason>`): make sure that your user may write to it and that the disk is not full, and then start LUCID once more. |
| Another app holds the lock and the arguments are longer than 64 KiB | an error, "arguments too long to hand over" | LUCID is already running, and what you opened is too long to pass on to it: open it from inside LUCID instead. |

## What happens when

| Case | Result |
|---|---|
| Crash, `kill -9` | The app lock is free at once. The next start replaces the old address. An engine that outlives its app goes on writing until its parent watch ends it; until step 5 below nothing in this design stops a second engine in that time. |
| Stale lock | Does not exist. The files stay on disk and mean nothing by themselves. |
| Two starts at the same moment | One wins, the other hands over. If both refuse each other, both try again after a random pause. |
| Suspended or hanging holder | It keeps the lock. The second start gives up when its time is up and does not take over. When the holder is ended, a waiting start wins. |
| Copied data folder | The copy has its own lock and starts free. The copied address is deleted by the first start there. |
| Folder renamed or replaced while held | The new folder has a lock of its own, so there are two owners, as with a deleted lock file. The old one leaves the new one's address alone when it ends. Windows refuses to rename the folder while the lock file is open. |
| Same folder by another path or a symlink | Same file, same lock. |
| Network folder | Depends on the server. Where locks reach the other machine, the second machine is refused and cannot hand over, because the address is local. Where the server ignores locks, nothing protects the folder. Not tested, not supported. |
| Synced folder (OneDrive, Dropbox) | Each machine has its own copy, so each gets a lock. As with the locks of today. |
| Different user | Cannot open the owner-only file: an error, not a won lock. A start as root creates files that the user cannot open afterwards; the sentence for the user names the file. |
| Read-only lock file | An error on both sides, not a won lock. |
| Lock file with content | The Rust side takes the lock, the TypeScript side reports "file is not a database" and does not start. Nothing of ours writes there. To recover, quit every LUCID app and engine on this folder, and then delete the file. |
| Full disk, address cannot be written | The app starts and later starts are told that it does not answer. If the lock file itself cannot be created, that is an error. |
| Container (Snap, Flatpak) that shares the folder but not the network | The lock holds, the address leads nowhere: the second start ends as "does not answer". |
| Lock file deleted while held | The next start creates a new file and wins. Nothing may delete `*.lock` while an app or an engine may run, a cleanup or a reset included. |

Two rules for the code of the holder:

- On Linux and macOS a process loses its lock when it opens and closes the same file elsewhere, for example in a backup
  that reads the whole data folder. Such code has to skip `lucid-app.lock` and `locks/`.
- In JavaScript, garbage collection closes a database nobody refers to. The module keeps a reference; a test covers it.

The holder's answer means that its listener works, not that its window does. Bringing the window to the front stays the
app's work. Windows and Wayland only allow it with the help of the second process, and the handover message has room for
what that needs.

## Old versions

An installed old version does not know the new lock, so during the change each app takes the new lock first and then its
own old one, and lets go of both if the old one is taken. Until it has both, its `on_second` says no; otherwise a third
start could hand its arguments to an app that is about to let go. That covers old and new versions of the same app. Across the
two apps:

- **Old Electron, new Rust.** The Rust app can hold Electron's own lock as well. On Linux this was tried with an
  unmodified Electron 44.5.1 and a foreign process that had created `SingletonLock`, `SingletonCookie` and
  `SingletonSocket` in the data folder: Electron sent its arguments, got `ACK` and reported that it does not have the
  lock. After that process had ended, Electron started normally. macOS uses the same scheme in Chromium but was not
  tried. On Windows, Chromium opens a file named `lockfile` in the data folder for itself alone; holding that file should
  have the same effect, without the handover. Not tried.

  Holding that lock has two conditions, both tried on Linux with the same Electron and a process of ours as the holder:
  - **Always answer the socket.** Electron waits 20 seconds for `ACK`. Then it ends the process whose id is in
    `SingletonLock` with `SIGKILL` and takes the lock. An answer after 5 seconds was still accepted. If the connection is
    closed without `ACK`, it does the same at once. So the Rust app needs a thread for this socket that never waits for
    anything else and answers for as long as the lock is held, also while quitting. A Rust app that is suspended or hangs
    as a whole for 20 seconds is ended by such a start.
  - **Never hold the lock without the socket.** When the socket cannot be reached and the process id is not that of a
    Chrome program, Electron treats the lock as left over, removes it and starts, while the holder lives on. So the
    socket has to listen before `SingletonLock` appears, and it goes last. Where it cannot be created (path too long, no
    temporary folder), the Rust app must not start.
- **Old Rust, new Electron.** On Linux and macOS the old Rust app answers on `lucid-instance.sock`, which Node can connect
  to. On Windows it holds `lucid-instance.lock` open.

None of this is in the code yet, because it depends on which old versions have to be supported.

## Order of work

1. This change: both sides and tests, no caller.
2. The Rust app takes the new lock, then its old one, then Electron's, the last after the tests on Windows and macOS. No
   Rust app from before this step may be released: it knows only `lucid-instance.sock` or `lucid-instance.lock`, which
   Electron does not ask for. If one has been released by then, step 3 has to take that lock too.
3. Electron takes the new lock, then its old one. From here on both apps know each other, under the condition of step 2.
4. Both engines take the group locks they own according to the table, at first with only a log line when one is refused.
   A log without refusals is the condition for the next step.
5. A refused group lock means no writes to that group. Only now may a route move to the Rust engine.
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
- Release the lock last on quit, after the engine has stopped, and before a relaunch starts the next process.
- On macOS, deep links arrive as the `open-url` event of the running app and not as arguments. Electron stays the app
  registered for `lucid://` until the Rust app is the released one.
- Put `desktop/common_lock.ts` into the packaged main process.

The Bun engine takes the group locks at its start and answers with an error on routes whose group it was refused.

## Tested on

| System | What ran |
|---|---|
| Linux x64 | all tests, with Rust, Bun 1.5.0, Node 26.15.0, and Electron 44.5.1 as Node |
| macOS arm64 | nothing by hand; the `macos-arm64` row of `rust-app.yml` runs the Rust and Bun part, and Node if it is there |
| Windows x64 | nothing by hand; the `windows-x64` row of `rust-app.yml` runs the Rust, Bun and Node part, and logs what SQLite makes of a lock on the whole file |
