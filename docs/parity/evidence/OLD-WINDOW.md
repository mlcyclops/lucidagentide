<!-- Copyright (c) 2026 TechLead 187 LLC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The old window in a web view of the Rust app

ADR-R010 keeps some pages with today's code. This is the trial of one way to show them: the Rust app opens the whole
old window (`desktop/renderer`) in the system's web view at one place, for example a World, and drops it when it is
closed. The engine is the one that runs anyway.

The trial program is `native/crates/lucid-webview/examples/old_pages`. Nothing of it is in `lucid-app` yet. How to run
it is at the end.

## Result

It works on Linux, Windows and an ARM Mac. On a real GPU a World runs at 58 to 60 frames a second, as in
Electron.

Linux: Radeon 8060S, WebKitGTK 2.54.3, XWayland, a window of 1400 by 940. Memory is the proportional set size of all
processes of the user interface, without the engine, which both apps have. "Again" is the middle of 20 openings.
"After" is 30 seconds after closing. Script minified for Rust, Electron as released (v2.8.2-beta.4, Creator 0.1.2).

| Place | Rust: open, again (ms) | Electron: open, again (ms) | Rust: frames/s | Electron: frames/s | Rust: before, open, after (MB) | Electron: before, open, after (MB) |
| --- | --- | --- | --- | --- | --- | --- |
| World | 1744, 1773 | 1666, 466 | 58 to 60 | 58 to 59 | 54, 484, 101 | 561, 690, 550 |
| Visualize | 1142, 1017 | 644, 144 | 56 to 59 | 62 | 54, 478, 100 | 681, 805, 543 |
| Game | 586, 727 | 94, 57 | 59 to 60 | 62 | 59, 412, 115 | 686, 629, 586 |
| Design | 1483, 896 | 114, 41 | 54 to 57 | 62 | 57, 442, 108 | 554, 568, 587 |
| Guide | 811, 723 | 60, 38 | 55 to 61 | 59 | 57, 370, 106 | 690, 525, 553 |
| Trainer | 776, 723 | 32, 26 | 60 to 62 | 60 | 58, 383, 108 | 685, 535, 536 |
| Reports | 669, 653 | 33, 25 | 59 to 60 | 62 | 59, 366, 109 | 684, 514, 508 |

Electron opens a place faster because its window is already there and stays. The Rust app has nothing of it before the
first opening and gives it back after: the last of 20 closes left 103 to 112 MB, the second one about the same. Graphics
memory while open is 300 to 660 MB, after closing 78. The slowest 1 % of frames took 18 to 42 ms in Rust and 17 to 33
in Electron. Runs with a load of over 40 on the 32-core machine are left out: Visualize and Design fall to 20 to 30
frames there, because each needs about one whole core.

ARM Mac (CI runner, its own GPU, WKWebView, script not minified; memory as Activity Monitor counts it):

| Place | Open, again (ms) | Frames/s | Before, open, after (MB) |
| --- | --- | --- | --- |
| World | 1992, not measured with the present code | 59 | 73, 1461, 139 |
| Game | 1027, 546 | window 60, game 22 | 75, 986, 127 |

Windows (GitHub's runner, no GPU, WebView2, script not minified, private memory):

| Place | Open, again (ms) | Frames/s | Before, open, after (MB) |
| --- | --- | --- | --- |
| World | 7748 to 10687 | 8 | 14, 352, 15 |
| Visualize | 4656, 3717 | 42 | 14, 428, 15 |
| Game | 1416, 1401 | 64 | 15, 218, 16 |
| Design | 1700, 1457 | 64 | 15, 267, 15 |
| Guide | 1317, 1411 | 64 | 15, 223, 15 |
| Trainer | 1364, 1376 | 64 | 14, 239, 15 |
| Reports | 1427, 1254 | 64 | 15, 227, 15 |

## The script file decides how fast it opens

The old engine builds the window's script at each start from source, and a release serves a file of 49.9 MB because
its source map is inside. The same script minified without the map is 7.8 MB. Opening Reports seven times on Linux:

| Script file | First opening (ms) | Later openings (ms) | Memory open (MB) |
| --- | --- | --- | --- |
| Built by the engine from source | 1390 | 1271 to 1902 | 465 |
| As a release has it, map inside | 1425 | 1446 to 2034 | 519 |
| Minified, no map | 1052 | 616 to 747 | 361 |

A Rust app that ships the old window needs `bun build renderer/app.ts --target=browser --minify` in its packaging
and nothing else for this.

## How the window is told where it is

Two switches, both set by the Rust app. Without them Electron runs the same code as before; `companion.test.ts`,
`frame_tickets.test.ts`, `turn_recovery.test.ts` and `skills.test.ts` hold that.

- `LUCID_COMPANION=1` in the engine's environment. The engine then takes frame tickets, tells every window when a
  question was answered, and answers `GET /api/skills/overrides`.
- `window.lucid.companion` in the page, set by the web view's start script. The window then skips onboarding and
  startup recovery, opens at the wanted place, follows a turn the other window started, and takes the skill choices
  from the engine.

A place is a name from `desktop/renderer/companion.ts`: `world`, `viz`, `reports`, `creator`, `design`, `trainer`,
`preview`, `games`, `meetings`, `skills`, `knowledge`, `settings` or `plugins`.

The page gets the token through its start script. A frame, an image or a download link cannot send a header, so its
address carries a random ticket that opens this one address.

## Two windows on one session

Both windows talk to the same engine session. `two_windows.ts` drives them with a fake agent. All 20 checks pass on
Linux and Windows, 19 on the Mac:

- A turn sent in either window shows in both, with its text and its question. The old window looks every 2 seconds.
- A question can be answered in either window. Its card goes away in the other, and a second answer has no effect.
- A second text while a turn runs joins that turn, as with one window.
- Closing the old window does not stop the turn. Opened again, it shows the running turn and the open question.
- An unsent draft is handed to the Rust app on close.
- Opening and closing leaves session, mode, folder and skill choices as they were.

Not solved: the engine has no event for "the session or the folder changed". If the user switches either in the old
window, the Rust window must ask the engine again, at the latest when the old one closes.

## What the page needs from Electron's preload

| `window.lucid` | In the web view |
| --- | --- |
| `token`, `setZoom`, `openExternal`, `win.*` | given by the trial |
| `companion` | new, only here |
| `pickFolder`, `pickFile`, `saveTextFile`, `saveEditedImageAs` | to do: `lucid-app` has the dialogs |
| `revealPath`, `showInFolder` | to do: `lucid-app` has the opener |
| `cred*` | to do: `lucid-vault` |
| `kgDevice*`, `onKgDeviceUnlocked` | to do |
| `capturePreview` | to do: the web view takes the picture |
| `relaunch`, `restartEngine`, `update*` | stay with the Rust window; the old one should hide these buttons |
| `onAuthCallback`, `onAttentionOpen` | go to the Rust window |
| `gpuInfo`, `openRemoteSpokesAdmin`, `pathForFile` | not given; the page falls back |

`bridge.ts` treats a missing function as "not available", so the page runs without them and the button does nothing or
says so. All of them fit the call and answer path that `openExternal` uses in the trial.

Three things do not go through the preload and are also open:

- Downloads by link. Visualize saves a recording and Design saves an export this way; the web view starts none yet.
- `location.reload()` after some settings: the host has to open the window again.
- The microphone (Talk, dictation) has not been tried.

## Engine routes

Every owner in `engine-owners.json` is still `typescript`, so today each place needs the old engine. When the old
window starts it reads 48 routes in nine groups, whatever the place: `center` (24), `settings` (11), `usage` (4),
`skills` (3), `reports` (2), and one each of `creator`, `personal`, `sharing`, `voice`. That start is the price of
showing the whole window: it ties every place to those groups until they have a Rust owner.

What a place reads on top while it opens:

| Place | Routes (group) |
| --- | --- |
| World | `/api/kb/ingest-batch/status`, `/api/kgw/groom/active`, `/api/kgw/system` (`knowledge`), `/api/worlds` (`center`) |
| Visualize | `/api/voices` (`voice`), `/api/worlds` (`center`), `POST /api/ui/prefs` (`settings`) |
| Game | `/api/arcade/games` (`extras`), `/api/preview/serve` (`center`) |
| Guide | `/api/guides` (`bundled`), `/api/preview/serve` (`center`) |
| Trainer | `/api/trainer`, `POST /api/trainer/role` (`extras`) |
| Design | `/api/creator/design/ops`, `/api/creator/registry` (`creator`) |
| Reports | none |

The routes a place calls in use are in [`kept-areas.md`](../kept-areas.md).

## The whole window or an entry per page

An earlier step of this trial gave each page an HTML entry of its own.

| | Whole window | Own entry |
| --- | --- | --- |
| World | opens in 1.7 s, 484 MB | opens in 1.1 s, 424 to 458 MB |
| Visualize | opens in 1.0 to 1.1 s, 478 MB | opens in 0.8 to 1.0 s, 388 to 419 MB |
| Design | opens in 0.9 to 1.5 s, 442 MB | opens in 0.3 s, 320 MB |
| Game, guide, trainer | opens in 0.6 to 0.8 s, 370 to 412 MB | opens in 0.3 to 0.4 s, 251 to 303 MB |
| Routes at start | 48 plus the place's | the place's only |
| Work | done here, but for the open points above | an entry per page; Creator Studio's other tabs have about 1,700 to 2,000 lines of wiring inside `app.ts` |

Own entries were measured with the unminified script, so their real gap is a little larger. The whole window is the cheaper way now. An own entry is worth its work for a page
that has to open before the groups above are ported.

## Per system

Linux:

- X11 only. On Wayland the app runs through XWayland. Without either, the view does not open.
- GTK's main loop runs the program and egui is a guest in it. The other way round a World had fewer frames.
- WebKit draws a sandboxed frame at half rate until the user clicks into it once.
- Sound needs the GStreamer "good" plugins. Without them a page is silent.
- A click decides who has the keyboard, the page or the Rust window (`two_toolkits_x11.rs`).
- About 50 MB of WebKit's libraries stay in the app after the first opening. No process stays.

Windows:

- WebView2 must be installed; Windows 11 has it. Measured on GitHub's runner, which has no GPU: a World opens in 8 to
  11 s there and draws 8 frames a second. A machine with a GPU has not been measured.
- Scaled displays, sound and the keyboard have not been tried by hand.

macOS:

- Measured on an M-series runner with its GPU. The game's
  frame ran at 22 frames a second while the window itself ran at 60: WebKit slows a sandboxed frame down until the user
  clicks into it, as on Linux.
- Memory there includes graphics memory, so it is higher than in the Linux table.
- A closing window ends its requests first (`window.stop()`). Without that the next opening waited 6 to 8 seconds for a
  free connection to the engine.
- One of the 20 two-window checks still fails: opened again in the middle of a turn, the window shows it later than the
  15 seconds the check waits.

All systems: an egui menu or window over the page hides the page while it is open (ADR-R002, item 3).

## If a page is too slow somewhere

None is, on the machines with a GPU. In order of cost:

1. Ship the minified script. One packaging line.
2. Keep the view after closing for a minute or two. The next opening is instant and the memory stays that long.
3. Lower the World's quality tier for that system. The setting exists.
4. Give the page its own entry. Days per page, see the table above.
5. Open the page in the user's browser. The page then needs another way to get its token, and the system integration
   above is gone.

## Run it

```sh
cd native/crates/lucid-webview/examples/old_pages
cargo build --release
bun two_windows.ts --bin target/release/lucid-old-pages
bun measure.ts rust --bin target/release/lucid-old-pages --pages world,game --out rust.json
bun measure.ts electron --bin <released app> --out electron.json
bun table.ts rust.json electron.json
bun linux_checks.ts --bin target/release/lucid-old-pages   # X11, needs xdotool
```

`.github/workflows/old-pages.yml` runs the first two on Windows or the Mac, by hand, one run at a time.
