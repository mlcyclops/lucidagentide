# Packages of the Rust app

`cargo xtask package <linux|macos|windows>` (`native/xtask/src/package.rs`) builds the app and packs it with the engine
it starts, on the system it is for. In CI: `git push origin HEAD:refs/heads/package/<name>`
(`.github/workflows/package-rust.yml`), files kept for 14 days. No Electron, no Chromium.

`native/packaging/parts.json` is the only list of what goes in. It starts from the files `desktop/package.json` ships and
says what to leave out and why. The packages under `node_modules` are not listed anywhere: Bun follows the imports of the
programs in `run`, and the same is done once more inside the finished package, so an import that leads nowhere stops the
build.

## Layout

| | Linux, Windows | macOS |
|---|---|---|
| program | `lucid-app` | `Contents/MacOS/lucid-app` |
| everything else | `resources/` | `Contents/Resources/` |

`repo/` is the engine, `runtimes/bun` and `runtimes/python-<os>-<arch>` run it, `parts.json` lists what a start needs.
The app (`crates/lucid-app/src/packaged.rs`) checks that list at each start and refuses with the name of a missing part.
It uses its own Bun, omp and Python, never one of the user's; the build tries that on the finished package.
`lucid-app --check-install` prints what a start would use.

omp comes from the registry with the hash in `bun.lock`, and only in a version the gate probe has passed
(`harness/omp/gate_probe/passed.json`). To raise it: change the pin, then
`bun run harness/omp/gate_probe/run.ts --record`.

## Decided

- **Bun runs the engine, there is no compiled `lucid-engine`.** That was made because Bun 1.3 could not read a `.ts` or
  `.js` in a protected folder (ADR-0260). Bun 1.4.4 can: tried on a GitHub Windows runner in `C:\Program Files` with
  writing denied, where 1.3.14 still fails with EPERM. It saves a second Bun in the package.
- **On Windows the engine is one file**, `desktop/dev.js`. On Linux and macOS it runs from its sources, which there is
  faster and takes less memory. On Windows the file costs about 110 MB of memory and saves about a second; taking its
  line out of `parts.json` goes back to the sources.
- **An instance of its own**, with identity port 5329 and the data folder `LucidAgentIDE-5329`, so that it runs beside the
  released app. `~/.omp` is shared, as between any two instances. `LUCID_PORT=5319` takes the released app's folder.
  This ends when the Rust app becomes the released one, which needs an import of the old data folder.
- **`lucid://` stays with the released app**: no package registers it.
- **WebKitGTK is not linked into the Linux app.** The web view is `resources/liblucid_webview.so`, loaded with the first
  page. Without WebKitGTK 4.1 the app works, and a page says what to install. No screen opens a page yet.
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
