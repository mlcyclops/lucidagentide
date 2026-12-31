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

## Release

| system | files | installs to |
|---|---|---|
| Windows | `LucidAgent-Setup.exe` (NSIS, per user), `LucidAgent-win-x64.msi` (per machine) | `%LOCALAPPDATA%\Programs\LucidAgentIDE`, `Program Files\LucidAgentIDE` |
| macOS arm64 | `LucidAgent-mac-arm64.zip`, ad-hoc signed | `LucidAgentIDE.app`, bundle id `com.lucidagentide.desktop` |
| Linux x64 | `LucidAgent-x86_64.AppImage`, deb and rpm `lucidagentide-desktop` | `/opt/LucidAgentIDE`, `/usr/bin/lucidagentide-desktop` |

A release also writes `latest.yml`, `latest-mac.yml` and `latest-linux.yml` for the updater
(`native/xtask/src/package/feed.rs`); nothing uploads them yet.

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
  the Rust app. An install for all users is removed by its uninstaller with elevation, else Setup stops. Going back, the
  old Setup uninstalls the Rust app the same way.
- **MSI**: the old MSI's upgrade code, so it replaces that one; it writes over every file, else a file of the old app
  with a version number counts as newer and goes with the old product. A Setup over an MSI install removes the MSI,
  elevated, else it stops: the old app's updater would leave both (deliberate change). An MSI over a per-user Setup
  install lands beside it, as before: a management tool cannot remove a user's install.
- **Uninstall** (`windows/cleanup.ps1`, both installers): ends what runs from the folder, removes the `LUCID Job *`
  tasks, the `lucid.cmd` with the marker, `lucid://` and the browser relay host when they point into the folder, the
  local agent manifests and crash dumps. The data stays. The old app also removed a per-machine Windows Error Reporting
  key that the Rust app never writes.
- **Linux**: the deb and rpm replace the old packages in place (nfpm). An upgrade over the old rpm registers, then
  removes, the `update-alternatives` entry that the old package's uninstall script expects; without it dnf 5 fails the
  upgrade. The tar.gz with `install.sh` stays for the preview.
- **macOS**: the zip as before. The cask at the switch is `native/packaging/macos/lucidagentide.rb`.
- **Signing**: Windows programs and installers are signed with Azure Artifact Signing (`windows/sign.ps1`, the
  account and profile of the old build) when `LUCID_WIN_AZURE_SIGN=1`; CI sets it only on `package/sign-*` branches with
  the secrets. Otherwise everything is unsigned and the run says so. macOS stays ad-hoc signed (no Apple certificate).
- **Version**: the release version of `desktop/version.ts`; the release step raises it before building.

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
  `install.sh` does this on Linux. On Windows a held agent's own copy (`lane-runtime`) keeps the folder free.
- The app must know that it may write its folder. A package manager's install, or one for all users, is not replaced.
