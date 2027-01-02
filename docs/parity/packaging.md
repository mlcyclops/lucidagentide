# Packages of the Rust app

`cargo xtask package <linux|macos|windows>` (`native/xtask/src/package.rs`) builds the app and packs it with the engine
it starts, on the system it is for. In CI: `git push origin HEAD:refs/heads/package/<name>`
(`.github/workflows/package-rust.yml`), files kept for 14 days. No Electron, no Chromium.

Without `--release` the build is a preview: it runs beside the released app and registers nothing. With `--release` it
takes the released app's place (below). `resources/parts.json` records which, and the app and `lucid` read it;
`resources/install-kind` says how the app was installed (`folder`, `nsis`, `msi`, `mac-zip`, `appimage`, `deb`, `rpm`).

`native/packaging/parts.json` is the only list of what goes in (it no longer depends on `desktop/package.json` or on
scripts that go away with Electron). The packages under `node_modules` are not listed anywhere: Bun follows the imports of the
programs in `run`, and the same is done once more inside the finished package, so an import that leads nowhere stops the
build.

## Layout

| | Linux, Windows | macOS |
|---|---|---|
| program | `lucid-app` | `Contents/MacOS/lucid-app` |
| everything else | `resources/` | `Contents/Resources/` |

`repo/` is the engine, `runtimes/bun` and `runtimes/python-<os>-<arch>` run it, `parts.json` lists what a start needs.
The app (`crates/lucid-app/src/packaged.rs`) looks at each start whether every file of that list is there with its size,
and refuses with the name of the part and "Install LUCID again". The hashes are compared at the first start of an installed
version, and again when the engine did not start.
It uses its own Bun, omp and Python, never one of the user's; the build tries that on the finished package.
`lucid-app --check-install` prints what a start would use.

omp comes from the registry with the hash in `bun.lock`, and only in a version the gate probe has passed
(`harness/omp/gate_probe/passed.json`). To raise it: change the pin, then
`bun run harness/omp/gate_probe/run.ts --record`.

A workspace may hold files that configure Bun. The build starts the finished package's engine on such a workspace
(`tools/package_workspace_check.ts`), lets omp answer a chat there, and stops when one of the files was read.

## Licences

`LICENSE.txt` is LUCID's. `licenses/` has the notices of what others made, gathered by the build
(`native/xtask/src/licenses.rs`) from what is in the package: the parts of `parts.json` by its field `license`, the crates of
each program from `cargo metadata`, the npm packages from `node_modules` and from what the bundles took in, and the fonts. A
package that only names its licence gets the text in `native/packaging/licenses/text`. Anything without a notice stops the
build, and so does a new version of Bun or Python until its licence file is there.

## Against the Electron package 2.8.4

`resources/whisper` (speech-to-text server), `resources/whistle` (Whistle model and engine) and `resources/addons` (list
of offered add-ons) are in the package as before, made by the same scripts, with downloads pinned by hash
(`desktop/whisper_binaries.ts`, `desktop/whistle_assets.ts`). Whisper's speech models are still downloaded on first use.

The build reads the file and folder names written in the programs Bun loads and in the Rust sources. It stops when one
names something that is in the repository, or a folder of `resources/`, and is not in the package
(`native/xtask/src/package/opens.rs`). `opened_elsewhere` in `parts.json` lists the exceptions with their reason. A name
put together at run time is not seen; what a start cannot do without is also in `needs`.

Left out:

| left out | reason |
|---|---|
| tests, their fixtures and fakes, `desktop/.mascot-qa` | nothing in an install runs them |
| `desktop/scripts`, `harness/scripts`, `desktop/build`, `tools/creator-backend`, `scanner-sidecar/demo*` | developer and build scripts |
| TypeScript of `desktop/renderer` that `run` does not import | bundled into `app.bundle.js` and `design_worker.bundle.js` |
| `desktop/renderer/assets/plugins/*.mp4`, 64 MB | films of the add-on store; the stills stay, so the old window shows no film |
| `harness/launcher`, but the modules the engine imports (a release adds `lucid_acp.ts`) | `lucid` is the Rust program |
| `tools/relay` | the stand-alone relay, installed on a server; the engine has its own (`desktop/collab/relay_server.ts`) |
| `tools/remote-pwa` | the phone's web app, deployed on its own |
| `app.asar`, `app-update.yml`, `package-type` | Electron's files |
| `runtimes/uv` | made the scanner's environment when no Python was bundled; Python always is |
| `repo/bin/lucid-engine` | see "Decided" |

From Python: `share/` (manual pages and terminfo; curses reads the system's terminfo), Tk with `tkinter`, IDLE and
`turtledemo`, `lib2to3`, the help topics of `pydoc`, the shared `libpython` and `config-*` (for programs that embed
Python), and the `pip`, `idle`, `pydoc` and `2to3` commands. `python3 -m pip`, `venv`, `ensurepip` and the headers to
build extensions are there. Tried on the Linux package: the scanner, a new venv with pip, a C extension built against it,
curses. A Python tool that opens a Tk window does not run on the bundled Python.

## Release

| system | files | installs to |
|---|---|---|
| Windows | `LucidAgent-Setup.exe` (NSIS, per user), `LucidAgent-<version>-x64.msi` (per machine) | `%LOCALAPPDATA%\Programs\LucidAgentIDE`, `Program Files\LucidAgentIDE` |
| macOS arm64 | `LucidAgent-mac-arm64.zip`, ad-hoc signed | `LucidAgentIDE.app`, bundle id `com.lucidagentide.desktop` |
| Linux x64 | `LucidAgent-x86_64.AppImage`, deb and rpm `lucidagentide-desktop` | `/opt/LucidAgentIDE`, `/usr/bin/lucidagentide-desktop` |

A release also writes `latest.yml`, `latest-mac.yml` and `latest-linux.yml` for the updater
(`native/xtask/src/package/feed.rs`). `.github/workflows/release-rust.yml` checks the finished set
(`cargo xtask release-check`) and puts it into a draft release (`docs/RUST-RELEASE.md`).

A build stops when the engine opens a file by name that the package does not hold. `cargo xtask package
--check-opens` runs that check alone in well under a minute, without building or downloading: run it with the other local
checks (fmt, clippy, test, parity) before a pull request that adds such a file or changes
`native/packaging/parts.json`. It needs `bun` and `bun install`, and answers for the system it runs on.

It uses the released app's port 5319, the data folder `LucidAgentIDE` (the Rust app's own; the old one is copied once),
registers `lucid://`, and owns the scheduled jobs' system tasks and the browser relay host: it does not set
`LUCID_JOB_TASK_OWNER`, so at its start the engine registers the tasks again with this install's `lucid`. For both it also
ships `harness/launcher/lucid_acp.ts`, run by the package's Bun.

- **`lucid://`**: a link on the command line, from a second start (which hands it to the running window) or from macOS
  is held until the engine is up and its sign-in saved in the engine's vault (`crates/lucid-app/src/links.rs`). The window
  says "Signed in" only when the engine took it; the old window said it before asking. An interrupted purchase is not
  resumed yet: the Rust market area keeps none.
- **Windows `lucid`**: each start writes `%LOCALAPPDATA%\Microsoft\WindowsApps\lucid.cmd` to `bin\lucid.exe`, as the old
  app did; a `lucid.cmd` without the marker line stays (`crates/lucid-app/src/cli_forwarder.rs`).
- **Setup over the old app**: same registry keys, name and shortcuts as electron-builder. It runs the installed version's
  own uninstaller with `--updated`, so data, tasks and shortcuts stay; `--updated /S` from electron-updater ends with
  the Rust app, and so does 2.8.4's start without `/S`, which shows no pages. An install for all users is removed by its
  uninstaller with elevation, else Setup stops. An update of the user's own install leaves an install for all users and
  an MSI as they are. Going back, the old Setup uninstalls the Rust app the same way.
- **Nothing is lost on a failed update**: Setup unpacks into `<folder>.new`, has the new program compare its files
  (`--check-package`), and only then removes the old one and renames the new folder into its place. A full disk or a
  held file leaves the installed app whole. While the old one is being removed there is none: a copy of Setup is
  registered in `RunOnce`, and the next sign-in finishes what was stopped. One Setup runs at a time, with the released
  Setup's mutex.
- **Installed for all users** (a Setup install or an MSI): removing it takes the app from everybody, so the user is
  asked, also when 2.8.4 started the update. An update with nobody to ask (`/S`) keeps it.
- **The folder**: a folder picked on the folder page or with `/D=` gets `LucidAgentIDE` below it, unless it has that
  name and is missing, empty or holds the uninstaller. Only programs named in `resources/windows/programs.txt` are
  ended. The uninstaller first renames each file and folder at the top and back, and removes nothing when one is held;
  then it removes the files it installed (and Python's `__pycache__`), and goes into no folder that is a junction or
  link.
- **MSI**: the old MSI's upgrade code, so it replaces that one; the removal is part of the transaction, so a failed
  upgrade brings the old app back. It writes over every file, else a file of the old app
  with a version number counts as newer and goes with the old product. A Setup over an MSI install removes the MSI,
  elevated, else it stops: the old app's updater would leave both (deliberate change). An MSI over a per-user Setup
  install lands beside it, as before: a management tool cannot remove a user's install.
- **Uninstall** (`windows/cleanup.ps1`, both installers): ends our programs that run from the folder; removes the
  `LUCID Job *` tasks, the `lucid.cmd` with the marker, `lucid://` and the browser relay host when they point into the
  folder; the local agent manifests and crash dumps. The data stays. The old app also removed a per-machine Windows Error Reporting
  key that the Rust app never writes.
- **Linux**: the deb and rpm replace the old packages in place (nfpm). An upgrade over the old rpm registers, then
  removes, the `update-alternatives` entry that the old package's uninstall script expects; without it dnf 5 fails the
  upgrade. The tar.gz with `install.sh` stays for the preview.
- **macOS**: the zip as before. The cask at the switch is `native/packaging/macos/lucidagentide.rb`.
- **Signing**: a job of its own (`sign-windows`) takes the built app's folder and runs no build script. It downloads
  signtool and Microsoft's signing library, compares them with pins in every step that signs, signs the programs, libraries and PowerShell
  scripts, makes the uninstaller and the installers again (`windows/pack.ps1`), signs them and rewrites `latest.yml`.
  The account and profile are the old build's. The secrets reach only its signing steps, and only on `package/sign-*`
  branches; else it signs with a certificate made for the run, so that every run goes the same way. macOS stays ad-hoc
  signed (no Apple certificate).
- **Linux needs glibc 2.35** (Ubuntu 22.04, Debian 12, Fedora 36): the release is linked against 22.04's libraries
  (`linux/jammy_sysroot.sh`), and the build refuses a program that needs more (`package/glibc.rs`).
- **Version**: the release version of `desktop/version.ts`; the release step raises it before building.

## For the release notes

- Linux needs glibc 2.35 or newer (Ubuntu 22.04, Debian 12, Fedora 36).
- An AppImage of 2.8.4 or older does not update itself to the Rust app: download the new AppImage and start it instead
  of the old one. The old one offers nothing; a check by hand says the download failed. Its file stays as it is on
  every system. (`latest-linux.yml` names the AppImage under `appImage`, which only the Rust updater reads.)
- On an older Linux the 2.8.4 deb offers the update at every start: choose Later, 2.8.4 keeps working.
- There is no build for Intel Macs: the Mac update feed lists only arm64, so an Intel Mac reports "ZIP file not
  provided" and keeps the old app.
- There is no Linux arm64 build and no `latest-linux-arm64.yml`.
- The Windows portable exe, the appx and the Mac pkg are gone.
- After an update by MSI, deb or rpm, scheduled jobs stop until the app has been opened once; the app then says that
  they run again.
- The MSI keeps its name, `LucidAgent-<version>-x64.msi`.
- A Python tool that opens a Tk window no longer runs on the bundled Python.

## Decided

- **Bun runs the engine, there is no compiled `lucid-engine`.** That was made because Bun 1.3 could not read a `.ts` or
  `.js` in a protected folder (ADR-0260). Bun 1.4.4 can: tried on a GitHub Windows runner in `C:\Program Files` with
  writing denied, where 1.3.14 still fails with EPERM. It saves a second Bun in the package.
- **The engine runs from its sources on every system.** As one file it answered about a second earlier on Windows, but took
  110 MB more memory for as long as it runs, and 44 MB on disk beside the sources, which agents need anyway.
- **The Windows sandbox helper has no Bun of its own.** `bin/lucid-appcontainer.exe` is a small program that starts
  `tools/appcontainer/lucid_appcontainer.ts` on the Bun of the package.
  `lucid` in a terminal starts it and the MXC executor from the package only, never from PATH or `~/.omp`, and only when
  nobody but the package's owner and administrators can have changed them
  (`native/crates/lucid-cli/PORTING.md`, "Windows containers").
- **An instance of its own**, with identity port 5329 and the data folder `LucidAgentIDE-5329`, so that it runs beside the
  released app. `~/.omp` is shared, as between any two instances. `LUCID_PORT=5319` takes the folder `LucidAgentIDE`.
  The Rust app keeps a folder of its own when it becomes the released one (owner, 2026-12-30): then neither app can damage
  the other's data, and going back to the old app always works.
- **The old app's data is copied once**, at the first start with a data folder that was never used
  (`crates/lucid-app/src/old_data.rs`): all of `lucidagentide-desktop` but Chromium's files, programs, logs and locks. The
  old folder is only read. While the old app is open the first start stops and asks the user to quit it, because its
  database would change under the copy. An interrupted copy is finished by the next start. The window's own settings
  (Chromium's Local Storage) are not in it.
- **A preview leaves `lucid://` with the released app**: it registers nothing.
- **A preview leaves scheduled jobs with the installed LUCID.** Both use one job list. A task of the system (systemd timer, launchd
  agent, Task Scheduler) belongs to the install that registered it: the packaged app names itself to the engine
  (`LUCID_JOB_TASK_OWNER`), changes at its start only tasks that carry its name, and registers none, because it is removed
  by deleting its folder. A job armed in it runs while it is open.
- **The `lucid` command** is the Rust program (`crates/lucid-cli`) at `resources/repo/bin/lucid`, on macOS and Linux. It
  takes Bun, omp and Python from the package. Where `resources/parts.json` lies it also names the package's resources and
  in a preview the job task owner to what it starts, as the app does. Of `harness/launcher` only the modules the engine imports go in,
  so `herd`, `kb`, `agent-firewall` and `browser-relay` are refused. While the data folder it would use is the old app's, it starts no omp and no engine. Windows has no `lucid`: there the session, `acp` and
  `--mode rpc` still run the TypeScript launcher. `tools/package_start.sh` runs the packaged command after the app. In a preview no
  system task is registered for a job, and no browser relay host (the installed LUCID keeps its own).
- **A copy before the first start.** Settings, the vault's file and the job list in `~/.omp` are used by the installed
  LUCID too. Before its first start a packaged app copies the three to `~/.omp/lucid-preview-backup-<date>` (folder 0700,
  each copy with the mode of its original), once: a mark in its own data folder remembers it, and a backup folder that
  is there is never written over. When a copy cannot be made the app does not start and says why
  (`packaged::backup_once`). The package's README says how to put them back.
- **WebKitGTK is not linked into the Linux app.** The web view is `resources/liblucid_webview.so`, loaded with the first
  page. Without WebKitGTK 4.1 the app works, and a page says what to install. The Preview and the agent's browser open pages.
- **The app draws with OpenGL (glow) on all systems.** A Windows without OpenGL 2 (virtual machine, remote desktop, no
  graphics driver) gets Mesa's OpenGL in software from `resources/software-gl`: the window fails to open, the app starts
  once more with `--software-drawing`, and only then are those files loaded (`crates/lucid-app/src/software_gl.rs`). The window then
  opens after about 0.6 s. The files are 62 MB of the package, 22 MB of the download.

## Measured

Engine alone, from start to the first answer, new home folder:

| engine | Linux x64, 3 runs | Windows x64 in a protected folder, 4 runs |
|---|---|---|
| sources, `bun run desktop/dev.ts` | 0.35 to 0.45 s, 105 MB | 2.2 to 2.4 s, 117 MB |
| one file, `dev.js` | 0.97 to 1.08 s, 209 MB | 1.4 to 1.6 s, 230 MB |
| compiled `lucid-engine` | 0.97 to 1.12 s, 186 MB | not measured |

Linux memory is PSS after 6 s, on a workstation. Windows is the working set after 5 s, on a GitHub runner.

Drawing on Windows without a graphics card, the whole app at rest, on a GitHub runner (4 processors), 5 runs each:

| | glow with Mesa (llvmpipe) | wgpu on DirectX 12 (WARP) |
|---|---|---|
| first window | 65 to 77 ms | 21 to 90 ms |
| private memory | 77 to 78 MB | 144 to 147 MB |
| working set | 97 to 98 MB | 93 to 96 MB |
| processor at rest, of one core | 12 to 17 % | 164 to 182 % |

Both draw about four pictures per second at rest; one costs WARP about ten times as much. Without vertical sync or with a
shorter queue it was the same. There was no Windows with a graphics card to measure on.

## What an update function needs

- A list per release and system: version, file name, size, hash.
- The new folder is unpacked beside the old one and renamed into its place when the app and its engine have ended:
  `install.sh` does this on Linux, the Setup on Windows. On Windows a held agent's own copy (`lane-runtime`) keeps the
  folder free.
- The app must know that it may write its folder. A package manager's install, or one for all users, is not replaced.
