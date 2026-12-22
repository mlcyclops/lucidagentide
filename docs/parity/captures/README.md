# Parity captures

The capture harness runs the same scripted steps against the Electron app (the before side) and the Rust app
(the after side) and takes annotated screenshots. Each manifest entry produces one annotated still, named by its
id, in the layout `docs/parity/README.md` sets for evidence; an entry may ask for more stills at other points of
its walk. The code is in `desktop/scripts/parity_capture/`; the entries are in `docs/parity/captures/manifest.json`.

## Stills are the default

By owner order of 2026-12-21 this project records no video until told otherwise: the Rust port is too large to
film, and its visible changes are checked with annotated before and after screenshots. So `capture` runs in
stills mode. It walks each entry's setup and steps exactly as a recording would, records nothing, and writes the
annotated still or stills. `--stills` says the same thing explicitly.

`--video` is the old behavior: it also records one clip per entry (frame-stepped on the Electron side, an x11grab
recording on the native side) and `compare --video` joins two clips side by side. The code is still there. It is
off, the check below does not run it, and its unit tests are skipped unless `LUCID_PARITY_VIDEO_TESTS=1` is set.
Nobody should pass `--video` while the order stands.

A stills run takes no recording slot, so several runs may go at once, each on its own `--port`. The only brake
is memory: `capture` refuses to start when under 8 GB is available (the figure `free -g` shows) and says so.

## Requirements

Linux, with `node`, `bun`, `ffmpeg`, and `/usr/bin/chromium` on the PATH. ffmpeg draws the box and the caption on
each screenshot and builds the contact sheet; it encodes no video in stills mode. The stills path is
self-contained: its virtual page clock and pointer overlay (`page_clock.mjs`, `vclock.js`, `overlay.js`) are
vendored in `desktop/scripts/parity_capture/`, so a stills capture, `validate`, `sheet`, `compare` and the whole
test suite run from a fresh clone with nothing under `~/.agents`. It needs a built renderer too: `bun install` at
the root and in `desktop/`, then `cd desktop && bun run build-renderer`. The native side needs `Xvfb`, `xdotool`,
`dbus-daemon`, `busctl`, `gdbus`, at-spi2-core and ImageMagick's `import`.

Only the `--video` path, which is off by owner order of 2026-12-21 and not vendored, loads external scripts: the
frame-stepped recorder `frame-step.mjs` from `~/.agents/skills/frame-stepped-capture/scripts` (`LUCID_FSC_DIR`
overrides) and, on the native side, `record-slot.mjs` from `~/.agents/skills/record-review-fix/scripts`
(`LUCID_RRF_DIR` overrides). When they are absent, `--video` fails with one sentence naming the file, the path it
looked in and the override variable; the default stills mode never touches them.

The CLI is run with node, which is what the check below and the runs so far used. The harness starts the engine
with bun on its own.

## Before side: the Electron app

```sh
node desktop/scripts/parity_capture/cli.mjs capture --side before --backend electron --out /home/me/parity-out
node desktop/scripts/parity_capture/cli.mjs sheet --side before --out /home/me/parity-out
```

The first command is the whole boot. It starts an isolated QA engine with
`bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841` (temp HOME, temp data root, the scripted fake agent, no
provider calls) and a headless Chromium with its own profile under `<out>/.work/`, at 1440x900 in the dark theme
with the page clock pinned to the manifest's `fixed_time`. `--port N` moves the engine to another port;
Chromium's debugging port is N + 1500. The engine wipes its temp folder for that port at start, so two runs at
once need two ports. `--only ID,ID` captures a subset and adds its records to the index already in `--out`:
records of other entries stay, and a re-captured entry replaces its old record. Several runs may write into one
`--out` at the same time.

The run stops the engine and the Chromium it started when it ends, when an entry fails, and on Ctrl+C, SIGTERM
or SIGHUP. `--keep` leaves the engine running after a normal end and prints its URL and PID; stop it with `kill
<PID>` before the next run on that port. A run killed with SIGKILL cannot clean up. The next run on the same
`--out` and port then removes the dead Chromium's profile lock by itself, and if the old engine or Chromium is
still alive it stops before starting anything and names the PID to kill. The harness never signals a process it
did not start.

The renderer runs in Chromium against the QA engine, the same way the repo's `demo_*.mjs` scripts drive it. The
Electron shell itself (native title bar, tray, menus, installer) is not in these captures.

Before the first entry the backend goes through the first-run dialogs and the one-time suggestion toasts with
real clicks, then stops the engine and copies its folder, and notes what the app's `localStorage` holds. Every entry
starts from a restore of both (the engine restarted, `sessionStorage` empty), so no entry sees another's chat,
toasts or settings, and `--only` gives the same still as a full run. A run deletes the Chromium profile an earlier
run on the same `--out` left. This costs about 20 s per entry.

The page runs on a virtual clock. Timers, `requestAnimationFrame` and CSS animations move only when the harness
steps the clock, 1/30 s at a time, and a `settle` of 1.5 s is 45 steps. No frame is captured at a step; the one
screenshot is taken at `still_at`. Each step is followed by a real pause of the same length, so the engine, which
answers over the network in real time, gets the wall time the manifest's settles name. An animation therefore
stands at the same point of its run in every still of an entry, on every run and machine, which a walk in real
time cannot promise. `wait_for` polls in real time and does not step the clock. An entry marked `live` is walked
in real time instead, without the virtual clock.

Two runs of the 10 manifest entries on 2026-12-21 gave the same layout and content in every still and differed in
80 to 650 of 1.36 million pixels per still. The differences were the status bar's latency figure (80 ms in one
run, 88 ms in the other), the tint of the workspace avatar (blue in one run, orange in the other), and scattered
pixels of the Visualize 3D stage. The Fleet dock's CPU and memory meters show the host's real load and vary too.
None of it moves or hides a control.

A control below the fold, or scrolled out of its pane, is scrolled into view before `click`, `hover` or `type`
goes to it.

The QA engine runs the scripted fake agent without the bubblewrap sandbox. Inside the sandbox HOME is the QA home
and the agent script, which lives in this repository, cannot be read, so the agent exits before it answers. The
harness starts the engine with a PATH that has no `bwrap`, and the engine falls back to running the agent directly.
This applies to the QA engine of a capture run only.

## After side: the Rust app

```sh
node desktop/scripts/parity_capture/cli.mjs capture --side after --backend native \
  --cmd "<command that starts the Rust app>" --out /home/me/parity-out
node desktop/scripts/parity_capture/cli.mjs sheet --side after --out /home/me/parity-out
node desktop/scripts/parity_capture/cli.mjs compare --id SHELL-BOOT --out /home/me/parity-out
```

`--cmd` runs without a shell. Quotes group words; pipes, redirects, variables, `~`, `VAR=value` prefixes and
`sh -c` are refused, so put those in a script and pass the script.

The native backend starts its own Xvfb display (numbered from :90, 1440x900), its own D-Bus session and
accessibility bus, and a private HOME, then launches the command there. It finds controls by role and name in the
AT-SPI tree, which is where egui's AccessKit tree and WebKitGTK webview content both appear on Linux. Input goes
through `xdotool`. The still is one screenshot of that display, taken with ImageMagick's `import`, without the
pointer. A native window has no virtual clock, so the walk is in real time.

The QA engine is started for the Rust app too, and its URL is passed in the `LUCID_ENGINE_URL` environment
variable. That name is provisional until the Rust app settles how it finds its engine. `--no-engine` skips it.

What has been run end to end, against a zenity dialog as a stand-in for the Rust app: `click`, `hover`, `type`,
`key`, `key_down`, `key_up`, a `hover` with `at`, `wait_for` (visible and gone), `settle`, and the still. What
waits on the Rust app:

- `navigate`. The Rust app has no routes yet, so the step fails with a message saying so.
- `scroll`. With a target, the backend asks the control to scroll itself into view through AT-SPI
  (`Component.ScrollTo`). A toolkit that does not offer that call makes the step fail with "unsupported", and so
  does a scroll by `dy`, which AT-SPI cannot express. No toolkit has answered this call in a run yet. `click`,
  `hover` and `type` do not scroll on this backend.
- `--hook-url`. With it, each step is first POSTed to that URL as JSON, and a 200 means the app performed it. The
  code path exists and has never met a real hook. Whether the Rust app offers one is an open question.
- Pointer clicks at a control's own coordinates. GTK 4 reports unusable screen positions, so on the stand-in the
  backend clicks through the accessibility action instead, and the annotation box is 20 to 45 px off (the index
  marks it `box_approximate`). AccessKit is expected to report real positions; that is unverified.
- `click` with `at` and `drag`. They send pointer input through `xdotool` at a point of the control's AT-SPI
  extents. Where a toolkit reports approximate extents (GTK 4, above) the point is off by the same 20 to 45 px
  and the run logs that. Neither has been run against a real canvas.
- Windows and macOS. The native backend is Linux only.

## Output

Everything goes into `<out>/parity/evidence/`:

| File | Content |
| --- | --- |
| `<ID>-before.png`, `<ID>-after.png` | the still: the 1440x900 screenshot with a box on the control, and a 44 px caption strip under it |
| `<ID>-before-<name>.png`, `<ID>-after-<name>.png` | an extra still of the same walk (see below) |
| `index-before.json`, `index-after.json` | per entry: `mode: "stills"`, its still files, row ids and the source commit |
| `contact-sheet-<side>.png` | every still of one side, extras included, from `cli.mjs sheet --out DIR --side before` |
| `<ID>-compare.png` | the before still on the left, the after still on the right, from `cli.mjs compare --out DIR --id ID` |

`compare` fails and names the missing side when only one exists. Profiles, raw screenshots and engine logs stay
under `<out>/.work/`. Nothing is written into the repository; the parity lead publishes the evidence directory to
the `pr-assets` branch. A `--video` run adds `<ID>-<side>.mp4` and frame counts in the index, and `compare
--video` adds `<ID>-compare.mp4`.

## Adding an entry

An entry is one object in `entries`:

```json
{
  "id": "SEARCH-PALETTE",
  "rows": ["SHELL-249", "SHELL-250"],
  "title": "Command palette opens by shortcut, takes a query, lists results",
  "setup": [],
  "steps": [
    { "do": "key", "keys": "Control+K" },
    { "do": "settle", "seconds": 1.5 },
    { "do": "type", "target": { "role": "textbox", "name": "Search views, settings, sessions, agents and commands" }, "text": "fleet" },
    { "do": "settle", "seconds": 2.5 }
  ],
  "still_at": "end",
  "annotate": { "target": { "role": "textbox", "name": "Search views, settings, sessions, agents and commands" }, "caption": "Ctrl+K search lists matching views and commands" }
}
```

`setup` runs first and `steps` after it, following a half-second hold; `defaults.setup`, when present, runs
before every entry's own setup. The first-run dialogs are not in the manifest: the Electron backend clears them
itself, and the Rust app will need its own way to start past them. The step kinds are `navigate`, `click`,
`hover`, `drag`, `type`, `scroll`, `wheel`, `upload`, `drop`, `paste`, `resize`, `key`, `key_down`, `key_up`,
`wait_for` and `settle`. A step with `"optional":
true` is skipped when its target is absent, hidden, or cannot be brought into view, and the run logs `skip
optional ...` with the reason. Any other failure of an optional step still fails the entry.

`navigate` takes `"to"`: a path such as `/phone`, or a full URL on the run's own engine (same host and port).
The Electron backend refuses any other address.

`scroll` has two forms. `{ "do": "scroll", "target": {...} }` brings that control into view. `{ "do": "scroll",
"dy": 400, "container": {...} }` scrolls a pane by `dy` CSS pixels, down when positive: the pane is the named
control if it scrolls, otherwise the nearest scrolling pane around it, and without `container` the page. Both
take an optional `"seconds"` (default 0.6) for the time the clock runs while the pane settles.

Canvas and 3D surfaces have no controls inside them, so `click` and `hover` take an optional `"at": { "x": 0.5,
"y": 0.62 }`: a point inside the target's box as fractions of its width and height, from the top left corner.
The target is still the canvas by role and name, and the entry works at any resolution. Without `at` the pointer
goes to the center, as before. `{ "do": "drag", "target": {...}, "at": {...}, "to": {...} }` presses at `at`
(default: the center), moves to `to` in the same box over `"seconds"` (default 0.8) and releases; on the Electron
side the pointer moves once per clock step. `drag` takes an optional `"button": "middle" | "right"` (default left).

`wheel` turns the mouse wheel over the target: `{ "do": "wheel", "target": {...}, "dy": 300 }`, positive `dy`
scrolls down, with an optional `"dx"` and an optional `"at"` point inside the box.

`upload`, `drop` and `paste` carry a fixture file that travels with the manifest. A fixture path is relative to
the manifest's own folder and must resolve inside it (an absolute path or a `..` escape is refused), so entries
never hard-code a host path. `upload` sets a file input from one or more fixtures: `{ "do": "upload", "target":
{...}, "files": ["avatar.png"] }`. `drop` drops one fixture onto the target. `paste` pastes `"text"`, or an image
from a `"file"` fixture, into the focused target through a synthetic clipboard event, never the host clipboard.
`type` accepts `"text": { "fixture": "note.txt" }` to type the fixture's absolute path (same inside-the-folder
check), for a file-path field. On the native backend `upload`, `drop` and `paste` are unsupported until the Rust
app exposes them through a hook, like `navigate`.

`resize` sets the window (viewport) size for the rest of the entry: `{ "do": "resize", "width": 390, "height":
844 }`. The manifest default size is restored after the entry's stills, so the next entry starts at the default.

`key_down` and `key_up` take `"keys"` like `key` and hold a key across the steps between them, for example
`W` while a `settle` lets the movement happen. A key still held when the entry's steps end is released by the
harness, and the run logs `released held key ...`.

`still_at` is `"end"` or the index of the step after which the still is taken. `annotate` names the control to
box, or gives `box: [x, y, w, h]`, plus a one-line caption.

### Extra stills

One walk often passes through more than one state worth showing: a menu open, then the dialog it leads to. An
entry lists those in `stills`:

```json
"stills": [
  { "after_step": 1, "name": "menu-open", "annotate": { "target": { "role": "menu", "name": "Worlds" }, "caption": "The Worlds menu lists the saved worlds" } }
]
```

Each one is a screenshot taken right after step `after_step` (an index into `steps`) and written as
`<ID>-<side>-<name>.png` with its own box and caption. `name` is lower-case letters, digits and hyphens, and
unique within the entry. Without `annotate` the entry's own box and caption are used. The main still is taken as
before, the index lists every file under `stills`, and the contact sheet shows them all. An entry without
`stills` behaves as it always did.

### Targets

A target is an ARIA role and an accessible name. That pair is the only thing both backends understand, so it is
required. The Electron backend takes a name equal to it, ignoring case and outer space, and only when no name is
equal takes the names that contain it. `selector` is a CSS fallback the Electron backend tries when the role and name find nothing; the native
backend never reads it. A control that can only be reached by selector has no accessible name, which is a defect
worth reporting against the Electron app and a gap the Rust app should not copy. `nth` picks among several matches
(0-based), by role and name and by the `selector` fallback alike.

`node desktop/scripts/parity_capture/cli.mjs validate` checks the manifest and lists every problem it finds.

## Fixing a failing entry

When an entry's target cannot be found, `inspect` shows what the page actually offers, so a fix is a name change
rather than a guess:

```sh
node desktop/scripts/parity_capture/cli.mjs inspect --id SEARCH-PALETTE --backend electron
```

It boots like a stills capture, runs the entry's setup and steps up to `--upto N` (default: up to the first step
that fails, or all of them), takes no still, and prints JSON: the step that failed and its error; the page's
accessible tree reduced to `role`, `name`, `visible` and `inViewport` for interactive roles and landmarks (capped
at about 400 nodes); and, for a failed target, the ten nearest names by edit distance among nodes of the same
role. It is read-only and electron-only for now (the native app has no routes yet).

## Row ids

An entry id is either an inventory row id (`SHELL-012`) or a screen id (`SEARCH-PALETTE`) whose `rows` array lists
the inventory rows that one entry covers. Files are named by the entry id, and the index maps each entry to its
rows, so the evidence for a row is found by looking the row up in `index-before.json`. `docs/parity/README.md`
names evidence `<ID>-before.*` and `<ID>-after.*` by row id: a row with its own entry matches that directly, and a
row covered by a screen entry points to the screen's files. An entry written before its rows exist carries
`"rows": []` and a `rows_pending` note.

## Check

`make demo-P-PARITY-CAPTURE` runs the unit tests, then three things, all in stills mode. It starts a capture and
sends it SIGTERM, and checks that the run exits and leaves the engine port and Chromium's debugging port free. It
walks two entries from `desktop/scripts/parity_capture/fixtures/electron.manifest.json` on the Electron backend,
into the same `--out` and port: `SEARCH-PALETTE`, and `SCROLL-REVEAL`, whose target is the last card of a long
Settings category and has to be scrolled into view; the same entry drags in the search box, clicks the card off
center, leaves a key held and takes an extra still. It walks the zenity stand-in on the native backend. For every
entry it asserts that each still the index lists exists, is 1440x944 and is not blank, that the index says `mode:
"stills"` with no frame data, and that no `.mp4` was written anywhere under the output.
