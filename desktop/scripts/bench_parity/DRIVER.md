# Parity bench drivers

Audience: whoever writes the native (Rust, egui/eframe with wry child webviews) driver. This file defines the driver
interface, says exactly what every signal means, lists which metrics need no driver, documents how the Electron
driver (`driver_electron.mjs`, `views_electron.mjs`) gets each signal, and proposes the native side. Anything marked
"Proposal" is a proposal and has not been built.

The contract between the CLI (`desktop/scripts/bench_parity.mjs`) and a driver is in
`/tmp/laparity/bench/spec.md`, section "Driver interface". The CLI owns the spawn and the process tree; a driver only
says how to launch and how to talk to the app afterwards.

## 1. Interface

A driver module exports `createDriver(options)`, which returns:

```
{ name, capabilities: { paint, interactive, views, frames, input, scroll },
  launchSpec({ appCmd, workDir, port, cdpPort, width, height, cold }) -> { cmd, args, env },
  async attach({ pid, port, cdpPort, workDir, spawnEpochMs }) -> session }
session = { firstMeaningfulPaint, interactive, listViews, openView, closeView,
            sampleFrames, seedTranscript, keyToPaint, scrollFrames, quit }
```

All times are wall-clock epoch milliseconds that compare with `Date.now()` in the CLI. Inside a web page that is
`performance.timeOrigin + performance.now()`. A native app must stamp with the same clock (`CLOCK_REALTIME`).

### Signals and their exact meaning

| Signal | Meaning | Resolution and limits |
| --- | --- | --- |
| `firstMeaningfulPaint()` | Epoch of the first frame in which the main view shows real content: the composer is visible, the rail has its buttons and the session list exists. Not the splash, not an empty shell. | One animation frame (about 16.7 ms at 60 Hz). Electron: the `requestAnimationFrame` callback time of that frame, so a hidden window (no frame callbacks) cannot produce it. |
| `interactive()` | Epoch at which a real key press, dispatched through the automation channel as an input event, landed in the main composer and the composer's value contained the character. First-run dialogs are dismissed first, by real clicks, so on a cold start the number includes dismissing them (section 3). | The input event's own timestamp, so the driver round trip is not in it. |
| `listViews()` | `[{ id, label, evidence }]`, the heavy views this app can open offline. | |
| `openView(id)` | `{ openMs }`: from the dispatched click that opens the view to the first frame in which the view's root, and its canvas when it has one, exists, has a size and (when the view has a loading state) has left it. For a view that lives in an iframe the end is the first frame of that document in which its body has a box and its canvas is sized. | One frame. The click time is the page's own `pointerdown` timestamp. Setup clicks that only navigate to the control (open a rail panel, set a demo flag) are not timed. |
| `closeView(id)` | Closes the view and returns the app to the chat. | |
| `sampleFrames(seconds)` | Intervals in ms between consecutive animation frames in the document that owns the open view, for `seconds`. | Electron: `requestAnimationFrame` timestamps; these are main-thread frame starts, not display presentation times. A frame dropped by the GPU or compositor after the main thread finished it is not seen. |
| `seedTranscript(messages)` | Makes the main chat show a long deterministic transcript made of real rendered messages (at least 400 `.msg` nodes), offline. | |
| `keyToPaint(count)` | Per key press: ms from the browser process receiving the key event to the end of the first frame that shows the character. | See section 4. |
| `scrollFrames(seconds)` | Frame intervals while the seeded transcript is scrolled upward at a fixed 1500 px/s with real wheel events. | Same clock as `sampleFrames`. |
| `quit()` | Clean exit. The CLI kills the process tree if the app is still alive after 10 s. | |

`capabilities` lets a driver offer part of the set. A missing capability turns the dependent metrics into
`skipped` entries with a reason; the CLI never writes a zero for a signal it could not take.

### Metrics that need no driver

The CLI takes these from outside for any binary, and `driver_none.mjs` exposes only these:
`window_shown` (compositor), `engine_ready` (first HTTP 200 on the engine port), every idle number (RSS, PSS, CPU,
threads, processes, wakeups), every memory and CPU number of the views phase (those need view ids, so they need a
driver to open the view, but the numbers themselves are read from `/proc`), installed size and package size.

The native app and the Electron app run the same engine (`desktop/dev.ts`, compiled to `bin/lucid-engine`) behind
the same loopback HTTP API, so `engine_ready` and the process-tree numbers mean the same thing for both.

## 2. Electron driver: how it launches and attaches

Launch, from `launchSpec`:

```
<release binary> --remote-debugging-port=<cdpPort> --user-data-dir=<workDir>/userdata
env: HOME, USERPROFILE, XDG_CONFIG_HOME, XDG_DATA_HOME, XDG_CACHE_HOME = dirs under <workDir>; LUCID_PORT=<port>
     every inherited LUCID_*, PI_*, OMP_* and FAKE_* variable removed
```

Findings, each checked against the 2.8.2-beta.4 release build in `desktop/release/linux-unpacked`:

- The packaged app accepts `--remote-debugging-port`. The log prints `DevTools listening on ws://127.0.0.1:<cdpPort>/...`
  about 1.1 s after spawn. No product change is needed.
- `desktop/main.ts:62` to `65` drops inherited `LUCID_*` variables only when `LUCID_MAIN_PID` is set (the process was
  started inside another LUCID tree). `LUCID_PORT` survives either way. The driver also strips them itself so a bench
  started from an agent shell is clean.
- `desktop/main.ts:123` appends `-<identity port>` to Electron's userData directory. So with `--user-data-dir=<workDir>/userdata`
  the app really writes to `<workDir>/userdata-<port>` (the plain `userdata` directory only holds Chromium's own first
  files). Both are under `workDir`, which is the isolation that matters.
- With `HOME` moved, everything the engine keeps lives under `<workDir>/home/.omp` (settings, sessions, vault, workspaces).
  The default workspace is `<workDir>/home/.omp/lucid-workspaces/default`.
- Display: on this host (Hyprland, `WAYLAND_DISPLAY` set) the window is a native Wayland client:
  `hyprctl clients -j` reports `xwayland: false`, and the result JSON says `run.window.xwayland: false`. Electron 44
  picks the Ozone platform from the environment. `--ozone-platform=x11` forces XWayland; the driver exposes it as
  `createDriver({ ozonePlatform: "x11" })`. Run the baseline with the default.
- The window starts with `show: false` and is shown at `ready-to-show` (`desktop/main.ts:722` and `731`). A window on a
  hidden workspace gets no frame callbacks, so every frame signal would hang; the CLI floats and sizes the window
  first, and every wait in the driver has a timeout that says so.
- `PATH` must keep a `bun`. The lane agents and the main agent run `omp` through a bun shim; the driver keeps the
  inherited `PATH`. Without bun the engine still serves the UI, but no agent can start.
- The app calls the update server at start ("Checking for update" in its log, `desktop/updater.ts`). There is no switch
  to turn it off. Offline it simply fails; online it is one request that is part of the startup being measured.

Attach: poll `http://127.0.0.1:<cdpPort>/json/version` every 20 ms, connect with `puppeteer-core` (already in the root
`node_modules`), then wait for the page whose URL starts with `http://127.0.0.1:<port>`. The engine's own document is
the only page that matters; the splash and other windows are ignored.

## 3. First run on an empty profile

An empty profile shows a chain of modal flows before the composer takes input. Order, and the control the driver
presses (always a real mouse click at the element's centre, never a script call):

| Step | Detect | Press |
| --- | --- | --- |
| Role gate ("Welcome - what's your role?") | `#roleGateSkip` | the button, "Skip - use Developer" |
| Work email | `#emailGateSkip` | "Skip - use <host>" |
| CUI question | `.modal .gov-choice` whose text is "No - standard use" | that button |
| Provider | `[data-prov="later"]` | "I'll do it later" |
| Product tour | `[data-coach-skip]` | "Skip tour" |

Toasts (personalization nudge, theme suggestion, a new-feature note) cover the top-right corner and take clicks meant for
controls under them. The driver closes any toast (the button with no text) before every click. A warm start on the
same data directory shows none of the dialogs.

`interactive()` on a cold start is therefore "dialogs dismissed, then a key lands". This is first-run cost in both
apps; the native app is expected to have its own first-run flow, and the number is comparable only when both are
measured on an empty profile. The list of dialogs handled is kept on `session.firstRun`.

## 4. How each Electron signal is taken

- `firstMeaningfulPaint`: an in-page `requestAnimationFrame` loop waits for `#input` visible, at least five `.rail-btn`
  buttons and `#sessList`, and returns that frame's callback time. If the document is replaced while waiting (load,
  reload) the wait restarts.
- `interactive`: clicks `#input`, installs a one-shot `input` listener, presses `x` with `Input.dispatchKeyEvent`
  (through `page.keyboard`), checks that the textarea value ends in `x`, returns the listener event's timestamp, then
  presses Backspace. A dialog that swallowed the key leads to another round.
- `keyToPaint`: a capture-phase `keydown` listener records `event.timeStamp` (the time the browser process created the
  event from the CDP call), then requests an animation frame and, inside it, posts a `MessageChannel` message; the
  message handler runs after that frame's main-thread work has committed, and records `performance.now()`. The
  difference is the sample, and the driver checks that the character was in the textarea at that moment. Resolution
  is sub-millisecond for the span it covers. It does not include raster, GPU and scan-out, so it is a lower bound of
  what a user perceives; it is the same span a native driver can take (input event timestamp to end of the frame's
  paint callback). Each of the `count` presses is 120 ms apart so frames do not merge.
- `sampleFrames` and `scrollFrames`: `requestAnimationFrame` timestamps collected for the duration, in the document
  that owns the view: the main document, or for the arcade games the sandboxed iframe `#prevFrame` (reached through
  `page.frames()`; the game runs in its own document, so a callback registered in the parent would measure the wrong
  loop). `scrollFrames` sends `Input.dispatchMouseEvent` of type `mouseWheel` at the centre of `#chat`, with the delta
  computed from elapsed time to hold 1500 px/s.
- `openView`: before the click, an in-page script records the next `pointerdown` timestamp and starts a frame loop that
  resolves with the callback time of the first frame in which the catalog's `ready` test holds. Because the renderer's
  CSP forbids `eval`, `ready` is data (selector, canvas selector, loading marker, minimum count), not code.
  Games: the sandboxed document reports no Paint Timing, so the end is the first frame in which its body has a box and
  its canvas is sized.

## 5. Seeding a long transcript offline

Path used: the engine's own session store, no scripting of page state.

1. Write an omp session file, `<HOME>/.omp/agent/sessions/--<workspace path with / as ->--/<stamp>_<id>.jsonl`:
   a `session` header line, then one `message` line per message (`role`, `content: [{ type: "text", text }]`). This
   is the same layout the fake agent writes (`harness/mcp/testing/fake_acp_agent.ts:133`) and `sessionMessages` reads
   (`desktop/sessions.ts:838`).
2. Reload the page so the session list sees it, make sure the sidebar is open, and click the row with the real mouse.
   The renderer fetches `/api/session?id=...` (`desktop/dev.ts:5897`) and renders the tail page of 400 messages into
   `#chat` as `.msg` nodes (user and assistant bubbles, code blocks highlighted). The driver waits for 400 of them.

The bench passes 400 prose messages; the driver adds a fenced code block to every fourth message of the assistant so the
transcript mixes prose and code, deterministically. Without messages it generates 520. Using the fake ACP agent
(`desktop/scripts/fleet_demo/`) was not possible in the release build: `main.ts` overwrites `LUCID_OMP_BIN` with the
bundled omp (`runtimeEnv` is spread after `process.env`, `desktop/main.ts:551`), so the packaged engine cannot be given
the fake agent from outside.

Caveat: the renderer caches a transcript after it first paints one, so a second open of the same session in the same
document paints from the cache first. The `chat-transcript` view reloads the document before the measured open, which
leaves the cache populated by the seeding; its `openMs` is therefore the cached-then-reconciled path.

## 6. The heavy-view catalog

`views_electron.mjs` exports `VIEWS` (`id`, `label`, `evidence`, `open(session)`, `close(session)`, plus the declarative
fields the driver reads) and `UNAVAILABLE`. Offline flags: the packaged app can be given `?vizDemo=1` and `?kgwDemo=1`
without any patch, because Visualize and the Knowledge World read `location.search` when they mount
(`desktop/renderer/viz_view.ts:914`, `desktop/renderer/kgw_view.ts:1775`) and the driver sets them with
`history.replaceState` before the opening click, so the page is not reloaded.

Ranking measurement (CPU percent of one core over 4 s with the view open, split by process type, 2 s after opening,
window 1440x900, no agents running; a throwaway sampler reading `/proc/<pid>/stat` of the tree; idle chat as baseline):

| View | GPU process | Renderer | Evidence of the loop |
| --- | --- | --- | --- |
| idle chat (baseline) | 13 | 10 | none |
| `knowledge-world` | 26 | 37 | three.js, `kgw_scene.ts` |
| `viz-3d-anime` | 22 | 41 | three.js, `viz_scene.ts`, `viz_view.ts:2398` |
| `viz-3d-professional` | 24 | 37 | same scene, other style |
| `arcade-skyhook` | 27 | 40 | canvas game, iframe |
| `arcade-nebula-fusion` | 19 | 18 | canvas game, iframe |
| `arcade-chroma-cadence` | 21 | 18 | canvas game, iframe |
| `viz-2d` | 18 | 29 | canvas, `viz_view.ts:2398` |
| `fleet-orbit` | 16 | 18 | canvas, `orbit_canvas.ts`, `fleet_orbit.ts:212` |
| `fleet-grid` | 1 | 1 | DOM only; kept as the light control |
| `chat-transcript` | n/a | n/a | measured by the scroll phase |

The run used the 2.8.2-beta.4 build at repository commit `e26a4a49` plus the working tree. One run, one machine:
treat the order as evidence, not the digits. Fleet grid is in the catalog to show what a DOM view costs next to the
canvas views, and `chat-transcript` is there because the transcript is the app's most common heavy surface.

Candidates that cannot be opened offline on this build:

- Agent Worlds: Visualize, Worlds says "No worlds installed yet." Installing a world needs the signed store (network
  and an account). Nothing to open.
- Creator Studio: `#railStudio` is hidden unless the build flavor is Creator (`desktop/renderer/app.ts:23195`); the
  release is the Agent flavor.
- Fleet with running agents: spawning a lane starts the agent inside bwrap, and in the sandbox `env: 'bun': No such file
  or directory` (exit code 127) when bun is not under `/usr`. Fleet orbit and grid are therefore measured with no
  lanes. This is a host gap (bun lives under a mise path here), not a product patch to attempt. It makes the Fleet
  numbers a floor.

## 7. Proposal: the native driver

All of this is a proposal for the Rust app (egui/eframe, wry child webviews, AccessKit tree).

- Launch: the same command line for the CLI, `<binary> --bench-port <port> --user-data-dir <dir> --control-port <cdpPort>`,
  with `HOME` and the XDG directories from `launchSpec` so the engine and the app share the isolation. `--control-port`
  opens a loopback JSON-RPC (or WebDriver-style) socket that only exists in this mode, off by default.
- Ready signal: the app prints one line to stdout when the main view has painted real content (`BENCH first-paint <epoch ms>`)
  and another when the composer has taken its first key (`BENCH interactive <epoch ms>`), both stamped from `CLOCK_REALTIME`
  at the end of the egui frame that drew the content. The same events are available over the control socket for
  `firstMeaningfulPaint` and `interactive`.
- Input: real key and pointer events injected into the winit event loop (not calls to widget code), so `interactive` and
  `keyToPaint` cover the same path as a person's key press. AccessKit supplies the widget handles for the composer,
  the rail buttons and the dialogs; the first-run chain of section 3 should have stable accessibility ids so the driver
  does not match text.
- Navigate-to-view hook: `openView(id)` clicks the same control a user does, found by accessibility id with the same
  ids as the Electron catalog (`viz-3d-anime`, `knowledge-world`, `fleet-orbit`, and so on). Views that are web content
  in a wry child webview use the demo flags (`?vizDemo=1`, `?kgwDemo=1`) through the webview's URL, which is the one hook
  that needs a small product seam: a `--bench-query` that is appended to the webview URL, off outside bench mode.
- Frame-time source: for egui, the time between successive `update` calls that actually painted (record
  `Instant`/`CLOCK_REALTIME` at the end of each frame and emit intervals). For a wry child webview, inject a
  `requestAnimationFrame` collector with `evaluate_script` and read the intervals back through an IPC handler, which is
  the same collector the Electron driver runs; name the webview in the result (`raw.frames` key) so the two apps are
  compared on the same document. For presentation times, wgpu present timestamps or the Wayland `wp_presentation`
  feedback are better than frame start and should replace the animation-frame time when available; state it in the
  result.
- `keyToPaint`: stamp the key event when winit delivers it and the end of the egui frame that contains the glyph;
  for text in a webview, use the page-side keydown plus animation-frame plus message-channel recipe of section 4.
- `seedTranscript`: use the same session store on disk (section 5) and open it through the real session list, so both
  apps render the same 400 messages from the same engine.
- Quit: a control-socket `quit` that goes through the normal shutdown path, falling back to the CLI's kill after 10 s.

## 8. Running it

```
bun desktop/scripts/bench_parity.mjs --driver electron \
  --app-cmd "$PWD/desktop/release/linux-unpacked/lucidagentide-desktop" \
  --install-dir desktop/release/linux-unpacked --port 7945 --cdp-port 9345
```

The smoke (`--runs 1 --warmups 0 --idle-seconds 5 --frame-seconds 2`) takes about 2.7 minutes. The driver needs only
`puppeteer-core`, which the repository root already has.
