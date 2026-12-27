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
  definitions: { frameSource, keyToPaint, firstMeaningfulPaint, interactive },   // one sentence each, copied to run.definitions
  launchSpec({ appCmd, workDir, port, cdpPort, width, height, cold }) -> { cmd, args, env },   // env: additions only
  async attach({ pid, port, cdpPort, workDir, spawnEpochMs, logPath }) -> session }
session = { firstMeaningfulPaint, interactive, listViews, openView, closeView, sampleFrames, seedTranscript(count),
            keyToPaint, scrollFrames, detach, quit }
```

`detach()` drops the driver's client connection; the CLI calls it before the idle sample window. `logPath` is the file the
app's stdout and stderr go to. `launchSpec().env` carries only additions (for example `LUCID_PORT`): the CLI builds the
rest of the environment from an allowlist and the driver never strips anything.

All times are wall-clock epoch milliseconds that compare with `Date.now()` in the CLI. Inside a web page that is
`performance.timeOrigin + performance.now()`. A native app must stamp with the same clock (`CLOCK_REALTIME`).

### Signals and their exact meaning

| Signal | Meaning | Resolution and limits |
| --- | --- | --- |
| `firstMeaningfulPaint()` | Epoch of the first frame in which the main view shows real content: the composer is visible, the rail has its buttons and the session list exists. Not the splash, not an empty shell. | One frame. Taken from the page's own clock, never from when the driver attached (section 4). Electron: needs a visible window, because frames drive the stamp. |
| `interactive()` | Epoch at which a real key press, dispatched through the automation channel as an input event, landed in the main composer and the composer's value contained the character. Measured on a primed profile, so no first-run dialog is in it. | The input event's own timestamp. Late by the poll interval plus the click and key round trips, no bench-side waiting; the exact wording is `definitions.interactive`. |
| `listViews()` | `[{ id, label, evidence }]`, the heavy views this app can open offline. | |
| `openView(id)` | `{ openMs }`: from the dispatched click that opens the view to the first frame in which the view's root, and its canvas when it has one, exists, has a size and (when the view has a loading state) has left it. For a view that lives in an iframe the end is the first frame of that document in which its body has a box and its canvas is sized. | One frame. The click time is the page's own `pointerdown` timestamp. Setup clicks that only navigate to the control (open a rail panel, set a demo flag) are not timed. |
| `closeView(id)` | Closes the view and returns the app to the chat. | |
| `sampleFrames(seconds)` | Intervals in ms between consecutive animation frames in the document that owns the open view, for `seconds`. | Electron: `requestAnimationFrame` timestamps; these are main-thread frame starts, not display presentation times. A frame dropped by the GPU or compositor after the main thread finished it is not seen. |
| `seedTranscript(count)` | Makes the main chat show a long deterministic transcript (`count` messages, at least 400; the driver owns the content) made of real rendered messages (at least 400 `.msg` nodes), offline. | |
| `keyToPaint(count)` | Per key press: ms from the browser process receiving the key event to the end of the first frame that shows the character. | See section 4. |
| `scrollFrames(seconds)` | Frame intervals while the seeded transcript is scrolled at a fixed 1500 px/s with real wheel events. It starts upward and reverses within 50 px of either end (position re-read every 250 ms), so no idle frames are counted whatever the transcript height and window length. | Same clock as `sampleFrames`. |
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
env: LUCID_PORT=<port> (the only addition; HOME, the XDG directories and TMPDIR come from the CLI under the work dir)
```

Findings, each checked against the 2.8.2-beta.4 release build in `desktop/release/linux-unpacked`:

- The packaged app accepts `--remote-debugging-port`. The log prints `DevTools listening on ws://127.0.0.1:<cdpPort>/...`
  about 1.1 s after spawn. No product change is needed.
- `desktop/main.ts:62` to `65` drops inherited `LUCID_*` variables only when `LUCID_MAIN_PID` is set (the process was
  started inside another LUCID tree). `LUCID_PORT` survives either way. The CLI builds the app environment from an
  allowlist, so nothing inherited reaches the app; the driver does no stripping.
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

`interactive()` runs the chain only in the priming launch (empty profile), which the CLI does once per bench invocation and
never measures; every measured launch restores the primed profile and shows no dialog. The list of dialogs handled is kept
on `session.firstRun`. The driver recognises the priming launch because `<workDir>/userdata-<port>` does not exist yet.

## 4. How each Electron signal is taken

- `firstMeaningfulPaint`: the page's own clock. A hook injected at document start (`evaluateOnNewDocument`, so it runs before the
  app's first line in every document, reloads included) watches DOM mutations; when the content test holds (`#input`
  visible, at least five `.rail-btn` buttons, `#sessList`) it stamps `performance.timeOrigin` plus the timestamp of the next
  `requestAnimationFrame` callback, the first frame that can draw the view. Attach latency is not a floor. If the hook runs
  when the view is already shown (attach after the fact) the run fails instead of reporting the driver's first look. Why
  not Paint Timing or Largest Contentful Paint: Chromium stamps those from compositor presentation feedback; on this host
  (Hyprland, one headless FALLBACK output) a headed Chromium and the Electron app produced no paint entry for minutes, so
  they are unavailable there. The signal is main-thread frame start, like `frameSource`; it excludes raster and scan-out,
  which a native app can mirror by stamping its first submitted frame with the view.
- `interactive`: on a primed profile there are no bench-side waits: a 10 ms poll until `#input` is visible with no modal
  up, then a real mouse click on it, a one-shot `input` listener, `x` through `Input.dispatchKeyEvent`, a check that the
  textarea value ends in `x`, and the listener event's timestamp is returned (then Backspace). The error is the poll interval
  plus the click and key round trips (the number is read late by that much, never early), stated in
  `definitions.interactive`. A dialog or toast that swallowed the key leads to another round. On an empty profile (the
  unmeasured priming launch only) the first-run chain of section 3 runs first, with its quiet waits.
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

The bench passes a message count (at least 400; the chat renders a tail page of 400). The driver owns the content: it
generates alternating user and assistant messages and adds a fenced code block to every fourth message of the assistant so the
transcript mixes prose and code, deterministically. The default count is 520. Using the fake ACP agent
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

Everything in this section is a proposal for LaRustLead and the Rust app (egui/eframe, wry child webviews, AccessKit
tree). Nothing here exists yet. Each flag, method and id below that the app does not have today is a product seam the
Rust app must add; the bench cannot add it and the spec's non-goals forbid patching product code from here. Seams are
marked **[seam]**.

### Transport: one control socket

The driver talks to the app over a control socket. It does not read the app's log (`logPath` is given to `attach`
only so the driver can quote the log tail in an error). Reasons: a socket is request and reply, so a stamp taken
before the driver attached is still returned; a log tail is one way and needs its own parsing and timeouts.

- **[seam]** `--control-port <n>`: the app binds a TCP listener on `127.0.0.1:<n>` and nothing else, only when this flag
  is given. The CLI passes its `--cdp-port` value as `<n>` (the option keeps its name for both drivers). The driver
  adds the flag in `launchSpec` and returns `env: { LUCID_PORT: "<port>" }` only; HOME and the XDG directories come
  from the CLI exactly as for Electron.
- **[seam]** Wire format: UTF-8 JSON, one object per line, both directions, one connection, requests answered in order.
  Request: `{"id": 1, "method": "interactive", "params": {}}`. Success: `{"id": 1, "result": <value>}`. Failure:
  `{"id": 1, "error": {"code": "timeout", "message": "..."}}`. Error codes: `timeout`, `unknown_view`, `not_ready`,
  `unsupported`, `internal`. No other fields.
- **[seam]** Methods, each one the session method of the same name (section 1) with these results:
  `ping` -> `"pong"`; `firstMeaningfulPaint` and `interactive` -> epoch ms (float); `openView {id}` -> `{openMs}`;
  `closeView {id}` -> `null`; `sampleFrames {seconds}` and `scrollFrames {seconds}` -> array of interval ms;
  `seedTranscript {count}` -> `{messages}`; `keyToPaint {count}` -> array of ms; `detach` -> `null`, after which the
  app closes the connection and keeps no per-bench work running; `quit` -> `null`, then the normal shutdown path.
- Latched events: `firstMeaningfulPaint` and `interactive` return the stamp the app took itself (`CLOCK_REALTIME` at the
  end of the egui frame that drew the content, and at winit delivery of the key that reached the composer). If the
  event already happened the call returns the earlier stamp at once. This is what makes the number independent of when
  the driver connected (the Electron driver gets the same property from the page's paint entries).
- Timeouts: the driver retries `connect` every 20 ms for 60 s. Default per call 60 s; `sampleFrames` and
  `scrollFrames` allow `seconds + 10 s`; `openView` 35 s. The app answers `timeout` itself shortly before the driver
  gives up, so the driver reports the app's reason, not a bare socket timeout.
- The listener and its code are compiled out of, or refuse to start in, a build without bench mode; with the flag
  absent nothing listens.

### Launch and isolation

`<binary> --control-port <cdpPort> --user-data-dir <workDir>/userdata` (**[seam]** both flags). The engine port comes
from `LUCID_PORT`, as for Electron, and the app starts the same engine. The CLI's allowlisted environment, its
isolated HOME and XDG directories and its offline namespace apply unchanged.

### Input and views

- Input is real: key and pointer events injected into the winit event loop, not calls to widget code. AccessKit supplies
  the widget handles for the composer, the rail and the first-run controls. **[seam]** Stable accessibility ids, the same
  strings as the Electron catalog (`viz-3d-anime`, `knowledge-world`, `fleet-orbit`, and so on), on every control
  that opens or closes a heavy view.
- `openView(id)` presses the control with that id. The click time depends on where the control lives. An egui control:
  the `CLOCK_REALTIME` stamp taken when the pointer-press event is handed to the winit loop. A control inside a wry
  child webview: the page's own `pointerdown` timestamp (`performance.timeOrigin + event.timeStamp`), recorded by a
  page script injected with the webview's initialization script, the same recipe the Electron driver runs. The end is
  the first frame in which the view's root exists with a size and, if it has a canvas, a sized canvas.
- Views that are web content in a wry child webview need the demo flags (`?vizDemo=1`, `?kgwDemo=1`). **[seam]**
  `--bench-query <q>`, appended to the URL of each child webview, honoured only in bench mode.
- Views the native app does not implement yet are left out of `listViews()`; the CLI then lists their metrics as
  skipped. A view that is in `listViews()` but cannot be opened is an error, never a zero.

### Frames: what the clock is

The Electron driver counts `requestAnimationFrame` callbacks, which Chromium delivers at vsync even for a static page.
An egui app in its default reactive mode runs `update` only when something changed, so a static view would show no
frames or huge intervals, and the two apps would not measure the same thing. Rules for the native side:

- **[seam]** In bench mode the app requests continuous repaint (`ctx.request_repaint()` at the end of every `update`)
  for the whole of `sampleFrames` and `scrollFrames`, and returns to the default afterwards. The idle phase runs in
  default mode, so idle CPU and wakeups are the app's real ones.
- The frame clock for egui is the time between the ends of successive `update` calls that were presented, from a
  monotonic clock. Better, when available, the wgpu present time or `wp_presentation` feedback; if used, say so in
  `definitions.frameSource` so the report shows which clock each app used.
- For a view that is a wry child webview, inject a `requestAnimationFrame` collector with `evaluate_script`, read
  the intervals back through the IPC handler, and key the result by the webview name, so the two apps are compared on the
  same document.
- The result carries `definitions.frameSource` from the driver. A driver that cannot state its clock must not
  report frames.

### First run

The CLI primes a profile once (one unmeasured launch on an empty data dir in which the driver gets through the
first-run chain, then a clean quit) and every measured launch restores that profile. So a measured `interactive` never
contains a first-run dialog on either app. The native driver gets through whatever first-run flow the Rust app has by
pressing the controls found through AccessKit, and records them in `session.firstRun`. If the Rust app has fewer
dialogs than the five in section 3, or none, the list is shorter or empty and nothing else changes; record the count in
`--meta firstRunDialogs=<n>` so the report states that the unmeasured priming launch differed. The driver decides it is
in the priming launch from the profile being empty (as `driver_electron.mjs` does with the userData directory);
outside it, `interactive()` takes no bench-side waits.

### Other signals

- `keyToPaint`: stamp the key event when winit delivers it and the end of the egui frame that contains the glyph; for
  text in a webview use the keydown, animation frame, message channel recipe of section 4. State the end point in
  `definitions.keyToPaint`.
- `seedTranscript(count)`: write the same session files to the isolated HOME (section 5) and open the session through
  the real session list, so both apps render the same messages from the same engine. The driver owns the content; the
  CLI only passes the count.
- `detach()`: close the control connection and stop any bench-side timers. The control listener may stay open and idle.
- `quit()`: the control `quit` goes through the normal shutdown path, with the CLI's kill after 10 s as the fallback.

### What needs a driver, and what does not

The memory and CPU numbers of the views phase are read from `/proc` and need no driver to take. Reaching the state they
describe (the view open) needs `openView`, so without a driver the views phase is skipped as a whole. First paint,
interactive, key to paint and the frame metrics need the driver's signals themselves.

## 8. Running it

```
bun desktop/scripts/bench_parity.mjs --driver electron \
  --app-cmd "$PWD/desktop/release/linux-unpacked/lucidagentide-desktop" \
  --install-dir desktop/release/linux-unpacked --port 7945 --cdp-port 9345
```

The smoke (`--runs 1 --warmups 0 --idle-seconds 5 --frame-seconds 2`) takes a few minutes. The driver needs only
`puppeteer-core`. It is declared in neither `package.json`; it resolves from the repository root `node_modules`
(hoisted), the same undeclared pattern the `desktop/scripts/demo_*.mjs` scripts already use.
