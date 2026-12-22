# Parity captures

The capture harness records the same scripted steps against the Electron app (the before side) and the Rust app
(the after side). Each manifest entry produces one clip and one annotated still, named by its id, in the layout
`docs/parity/README.md` sets for evidence. The code is in `desktop/scripts/parity_capture/`; the entries are in
`docs/parity/captures/manifest.json`.

## Requirements

Linux, with `node`, `bun`, `ffmpeg`, and `/usr/bin/chromium` on the PATH. The Electron side also needs the
frame-stepped-capture scripts under `~/.agents/skills/frame-stepped-capture/scripts` (`LUCID_FSC_DIR` points
elsewhere) and a built renderer: `bun install` at the root and in `desktop/`, then `cd desktop && bun run
build-renderer`. The native side needs `Xvfb`, `xdotool`, `dbus-daemon`, `busctl`, `gdbus` and at-spi2-core.

The CLI is run with node, which is what the check below and the takes so far used. The harness starts the engine
with bun on its own.

## Before side: the Electron app

```sh
node desktop/scripts/parity_capture/cli.mjs capture --side before --backend electron --out /tmp/parity-out
```

That one command is the whole boot. It starts an isolated QA engine with
`bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7841` (temp HOME, temp data root, the scripted fake agent, no
provider calls) and a headless Chromium with its own profile under `/tmp/parity-out/.work/`, at 1440x900 in the
dark theme with the page clock pinned to the manifest's `fixed_time`. `--port N` moves the engine to another port;
Chromium's debugging port is N + 1500. The engine wipes its temp folder for that port at start, so two runs at
once need two ports. `--only ID,ID` captures a subset and adds its records to the index already in `--out`:
records of other entries stay, and a re-recorded entry replaces its old record. Several runs may write into one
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
real clicks, off camera, then stops the engine and copies its folder. Every entry starts from a restore of that
copy and an engine restart, so no entry sees another's chat or toasts, and `--only` gives the same clip as a full
run. This costs about 20 s per entry.

Clips are frame-stepped. A virtual clock holds the page still, advances it 1/30 s, and takes one screenshot per
step, so a clip has the same frame count on every run and machine. The engine answers over the network in real
time, so `wait_for` polls in real time and records no frames while it waits: a clip cuts from the action to its
result, however long the engine took. An entry marked `live` is recorded in real time instead, and its index
record says `frame_stepped: false`.

A control below the fold, or scrolled out of its pane, is scrolled into view before `click`, `hover` or `type`
goes to it. In a frame-stepped take the scroll is on film (0.6 s per pane). In setup and in a `live` take the
pane jumps.

The QA engine runs the scripted fake agent without the bubblewrap sandbox. Inside the sandbox HOME is the QA home
and the agent script, which lives in this repository, cannot be read, so the agent exits before it answers. The
harness starts the engine with a PATH that has no `bwrap`, and the engine falls back to running the agent directly.
This applies to the QA engine of a capture run only.

## After side: the Rust app

```sh
node desktop/scripts/parity_capture/cli.mjs capture --side after --backend native \
  --cmd "<command that starts the Rust app>" --out /tmp/parity-out
```

The native backend starts its own Xvfb display (numbered from :90, 1440x900), its own D-Bus session and
accessibility bus, and a private HOME, then launches the command there. It finds controls by role and name in the
AT-SPI tree, which is where egui's AccessKit tree and WebKitGTK webview content both appear on Linux. Input goes
through `xdotool`; the display is recorded with ffmpeg at 30 fps. This is a live take, since a native window has
no virtual clock, and `index-after.json` records `frame_stepped: false`.

The QA engine is started for the Rust app too, and its URL is passed in the `LUCID_ENGINE_URL` environment
variable. That name is provisional until the Rust app settles how it finds its engine. `--no-engine` skips it.

What has been run end to end, against a zenity dialog as a stand-in for the Rust app: `click`, `hover`, `type`,
`key`, `key_down`, `key_up`, a `hover` with `at`, `wait_for` (visible and gone), `settle`, the still, and the
recording. What waits on the Rust app:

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
| `<ID>-before.mp4`, `<ID>-after.mp4` | the clip: H.264, yuv420p, 30 fps, under 10 MB |
| `<ID>-before.png`, `<ID>-after.png` | the still, with a box on the control and a caption strip |
| `index-before.json`, `index-after.json` | id to files, row ids, frame count, and the source commit |
| `contact-sheet-<side>.png` | every still of one side, from `cli.mjs sheet --out DIR --side before` |
| `<ID>-compare.png`, `<ID>-compare.mp4` | before on the left, after on the right, from `cli.mjs compare --out DIR --id ID` |

`compare` fails and names the missing side when only one exists. Profiles, raw frames and engine logs stay under
`<out>/.work/`. Nothing is written into the repository; the parity lead publishes the evidence directory to the
`pr-assets` branch.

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

`setup` runs off camera and `steps` on camera, after a half-second hold so the first action is on film;
`defaults.setup`, when present, runs before every entry's own setup. The first-run dialogs are not in the manifest:
the Electron backend clears them itself, and the Rust app will need its own way to start past them. The step kinds
are `navigate`, `click`, `hover`, `drag`, `type`, `scroll`, `key`, `key_down`, `key_up`, `wait_for` and `settle`. A step
with `"optional": true` is skipped when its target is absent, hidden, or cannot be brought into view, and the run
logs `skip optional ...` with the reason. Any other failure of an optional step still fails the entry.

`navigate` takes `"to"`: a path such as `/phone`, or a full URL on the run's own engine (same host and port).
The Electron backend refuses any other address.

`scroll` has two forms. `{ "do": "scroll", "target": {...} }` brings that control into view. `{ "do": "scroll",
"dy": 400, "container": {...} }` scrolls a pane by `dy` CSS pixels, down when positive: the pane is the named
control if it scrolls, otherwise the nearest scrolling pane around it, and without `container` the page. Both
take an optional `"seconds"` for the filmed scroll (default 0.6).

Canvas and 3D surfaces have no controls inside them, so `click` and `hover` take an optional `"at": { "x": 0.5,
"y": 0.62 }`: a point inside the target's box as fractions of its width and height, from the top left corner.
The target is still the canvas by role and name, and the entry works at any resolution. Without `at` the pointer
goes to the center, as before. `{ "do": "drag", "target": {...}, "at": {...}, "to": {...} }` presses at `at`
(default: the center), moves to `to` in the same box over `"seconds"` (default 0.8) and releases; in a
frame-stepped take the pointer moves once per frame.

`key_down` and `key_up` take `"keys"` like `key` and hold a key across the steps between them, for example
`W` while a `settle` films the movement. A key still held when the entry's steps end is released by the harness,
and the run logs `released held key ...`.

`still_at` is `"end"` or the index of the step after
which the still is taken. `annotate` names the control to box, or gives `box: [x, y, w, h]`, plus a one-line
caption.

A target is an ARIA role and an accessible name. That pair is the only thing both backends understand, so it is
required. `selector` is a CSS fallback the Electron backend tries when the role and name find nothing; the native
backend never reads it. A control that can only be reached by selector has no accessible name, which is a defect
worth reporting against the Electron app and a gap the Rust app should not copy. `nth` picks among several matches.

`node desktop/scripts/parity_capture/cli.mjs validate` checks the manifest and lists every problem it finds.

## Row ids

An entry id is either an inventory row id (`SHELL-012`) or a screen id (`SEARCH-PALETTE`) whose `rows` array lists
the inventory rows that one clip covers. Files are named by the entry id, and the index maps each entry to its
rows, so the evidence for a row is found by looking the row up in `index-before.json`. `docs/parity/README.md`
names evidence `<ID>-before.*` and `<ID>-after.*` by row id: a row with its own entry matches that directly, and a
row covered by a screen entry points to the screen's files. An entry written before its rows exist carries
`"rows": []` and a `rows_pending` note.

## Check

`make demo-P-PARITY-CAPTURE` runs the unit tests, then three things. It starts a capture and sends it SIGTERM, and
checks that the run exits and leaves the engine port and Chromium's debugging port free. It captures two entries
from `desktop/scripts/parity_capture/fixtures/electron.manifest.json` on the Electron backend, into the same
`--out` and port: `SEARCH-PALETTE`, and `SCROLL-REVEAL`, whose target is the last card of a long Settings category
and has to be scrolled into view on film; the same entry drags in the search box, clicks the card off center and
leaves a key held. It captures the zenity stand-in on the native backend. For every clip it
asserts that the clip and still exist, that the frame count equals the count in the index, and that nothing is
blank.
