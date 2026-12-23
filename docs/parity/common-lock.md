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
own the lock for its whole run; whether the others go without it, or everyone locks around each write, is decided per
group in the table.

## How it works

Both kinds are an operating system lock on a file. The system drops such a lock when its process ends, by any means.
Nothing has to be cleaned up after a crash, so there is no moment in which two launches both clean up and both win.

Node has no call for such a lock, but it has SQLite built in, and SQLite takes one. An open `BEGIN EXCLUSIVE` on an empty
database holds a write lock on fixed bytes of the file. Nothing is ever written; the file stays 0 bytes long.

| | Call underneath | TypeScript | Rust |
|---|---|---|---|
| Linux, macOS | `fcntl` byte range lock | `node:sqlite` in Electron and Node, `bun:sqlite` in Bun | `rustix::fs::fcntl_lock` on all bytes |
| Windows | `LockFileEx` | the same | `File::try_lock` of std, all bytes |

Electron needs no new native module: 44.5.1, the version in `desktop/package.json`, brings Node 24.21 with `node:sqlite`.
Other ways were ruled out. `flock` cannot be called from Node. A lock file that holds a process id needs cleaning up.
Socket names that vanish with their process exist on Linux but not on macOS.

The app lock also has an address. The holder listens on a free port of 127.0.0.1 and writes the port and two random
tokens to `lucid-app.endpoint`, readable by its user only. The second start connects, checks that the listener knows the
first token, sends the second token with its arguments as JSON, and quits once the holder has answered `ok`. The address
file never decides who holds the lock. When it is missing, old or damaged, that means "no answer yet".

A start therefore repeats three steps until its time is up (5 seconds by default in TypeScript): try the lock, try to
hand over, wait 5 to 25 ms. It ends in one of three ways: this process is the app; the arguments were handed over; or
somebody holds the lock and does not answer. In the third case the app must not start and should say so.

## What happens when

| Case | Result |
|---|---|
| Crash, `kill -9` | The lock is free at once. The next start replaces the old address. |
| Stale lock | Does not exist. The files stay on disk and mean nothing by themselves. |
| Two starts at the same moment | One wins, the other hands over. If both refuse each other, both try again after a random pause. |
| Suspended or hanging holder | It keeps the lock. The second start gives up when its time is up and does not take over. When the holder is ended, a waiting start wins. |
| Copied data folder | The copy has its own lock and starts free. The copied address is deleted by the first start there. |
| Same folder by another path or a symlink | Same file, same lock. |
| Network folder | Depends on the server. Where locks reach the other machine, the second machine is refused and cannot hand over, because the address is local. Where the server ignores locks, nothing protects the folder. Not tested, not supported. |
| Synced folder (OneDrive, Dropbox) | Each machine has its own copy, so each gets a lock. As with the locks of today. |
| Different user | Cannot open the owner-only file: an error, not a won lock. A start as root creates files that the user cannot open afterwards; the error names the file. |
| Lock file deleted while held | The next start creates a new file and wins. Nothing may delete `*.lock`, a cleanup or a reset included. |

Two rules for the code of the holder:

- On Linux and macOS a process loses its lock when it opens and closes the same file elsewhere, for example in a backup
  that reads the whole data folder. Such code has to skip `lucid-app.lock` and `locks/`.
- In JavaScript, garbage collection closes a database nobody refers to. The module keeps a reference; a test covers it.

The holder's answer means that its listener works, not that its window does. Bringing the window to the front stays the
app's work. Windows and Wayland only allow it with the help of the second process, and the handover message has room for
what that needs.

## Old versions

An installed old version does not know the new lock, so during the change each app takes the new lock first and then its
own old one, and lets go of both if the old one is taken. That covers old and new versions of the same app. Across the
two apps:

- **Old Electron, new Rust.** The Rust app can hold Electron's own lock as well. On Linux this was tried with an
  unmodified Electron 44.5.1 and a foreign process that had created `SingletonLock`, `SingletonCookie` and
  `SingletonSocket` in the data folder: Electron sent its arguments, got `ACK` and reported that it does not have the
  lock. After that process had ended, Electron started normally. macOS uses the same scheme in Chromium but was not
  tried. On Windows, Chromium opens a file named `lockfile` in the data folder for itself alone; holding that file should
  have the same effect, without the handover. Not tried.
- **Old Rust, new Electron.** On Linux and macOS the old Rust app answers on `lucid-instance.sock`, which Node can connect
  to. On Windows it holds `lucid-instance.lock` open.

None of this is in the code yet, because it depends on which old versions have to be supported.

## Order of work

1. This change: both sides and tests, no caller.
2. The Rust app takes the new lock, then its old one, then Electron's.
3. Electron takes the new lock, then its old one. From here on both apps know each other.
4. Both engines take the group locks they own according to the table, at first with only a log line when one is refused.
   A log without refusals is the condition for the next step.
5. A refused group lock means no writes to that group. Only now may a route move to the Rust engine.
6. When no supported version is without the new lock, the old locks go.

To take a step back, release a version without the call. The files left behind do no harm and need no migration. Steps 4
and 5 go back before step 3 does.

## What Electron would have to change

A list for the owner, not a decision:

- Call `appLock` with the data folder where `requestSingleInstanceLock` is called today, after the folder name has its
  port suffix, and keep the old call right after it. `appLock` is asynchronous, so what follows it at the top level of
  `main.ts` moves behind an `await`.
- Use the same code for the arguments of `onSecond` as for the `second-instance` event.
- Show a message for `held`, and choose what happens on an error.
- Release the lock last on quit, after the engine has stopped, and before a relaunch starts the next process.
- On macOS, deep links arrive as the `open-url` event of the running app and not as arguments. Which app the system starts
  for `lucid://` when both are installed is a separate question.
- Put `desktop/common_lock.ts` into the packaged main process.

The Bun engine takes the group locks at its start and answers with an error on routes whose group it was refused.

## Tested on

| System | What ran |
|---|---|
| Linux x64 | all tests, with Rust, Bun 1.5.0, Node 26.15.0, and Electron 44.5.1 as Node |
| macOS arm64 | nothing by hand; the `macos-arm64` row of `rust-app.yml` runs the Rust and Bun part, and Node if it is there |
| Windows x64 | type check only, until the `windows-x64` row exists |
