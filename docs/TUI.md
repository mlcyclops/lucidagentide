# LUCID in the terminal: Cockpit (`lucid cockpit`)

Cockpit is the terminal view over the engine (ADR-0750). The old name is gone from everything terminal-side (commands, error codes such as `no_cockpit`, the `x-lucid-cockpit-token` header, files such as `cockpit-spaces.json`), because Lucid Hub is a separate LUCID product. Layout, priority, key and saved-layout files written by older builds are moved to their new names on first use.

Design document. Nothing here is built yet; each increment below ships with its own
ADR and demo per AGENTS.md. This is the map.

## What this is

A full terminal UI for LUCID: every capability of the desktop app, driven from a
terminal instead of an Electron window. Not a second product and not a fork of the
GUI. One sentence of architecture makes the whole thing tractable:

**The desktop renderer is already just an HTTP client of the engine.**

`desktop/dev.ts` serves the entire capability surface (about 280 `/api/*` routes plus
the `/api/chat` NDJSON stream) over loopback, token-gated, and the renderer talks to
it exactly the way any other client would. The browser build (`bun run desktop:web`)
already proves the engine runs and serves everything without Electron. So the TUI is
a third client of the same engine, not a reimplementation of anything. Capability
parity is structural, not aspirational: if a feature exists, it is a route, and the
TUI calls the route.

```
                       ┌────────────────────────────┐
  Electron renderer ──▶│                            │
  Browser build     ──▶│  dev.ts engine (loopback,  │──▶ omp acp child
  lucid cockpit     ──▶│  token-gated /api surface) │    (gate in-process)
                       └────────────────────────────┘
```

## What already exists (do not rebuild)

- **Bare `lucid` / `lucid tui`** (ADR-0161, `harness/launcher/lucid_acp.ts`): omp's
  native terminal UI running the byte-identical gated command as every other LUCID
  surface. Token streaming, thinking blocks, tool-call rendering, Plan/Ask/Agent
  modes, tool-approval prompts, the LUCID theme (P-THEME.1). Fail-closed preflight.
  This stays the zero-setup, single-session path.
- **`lucid kb`, `lucid stats`, `lucid check`**: KB browsing, session metrics, and the
  gate preflight as plain CLI subcommands.
- **`@oh-my-pi/pi-tui` 18.4.4**: already a pinned dependency. The TUI renders with
  it. No new dependency, no second widget toolkit, and the look matches omp's own
  terminal UI that `lucid tui` users already know.

The gap between `lucid tui` and the desktop app is Cockpit: dashboards, fleet,
sessions, settings, approvals, reports, KB/KG management, and everything else the
engine serves. `lucid cockpit` closes that gap.

## Boot and attach

Two modes, decided by whether an engine is already running:

1. **Attach.** The desktop app (or a previous `lucid cockpit`) already runs an engine.
   The engine writes a discovery file at boot (userData dir, mode 0600): port, the
   `/api/health` nonce, and a Cockpit token. `lucid cockpit` reads it, verifies
   `/api/health` answers with the matching nonce, and connects. Two clients on one
   engine is already the daily reality (Electron window + browser build), so shared
   state costs nothing new. The discovery file is a new engine seam and gets its own
   increment and ADR; today only Electron `main.ts` learns the token.
2. **Standalone.** No engine running: `lucid cockpit` spawns `dev.ts` itself, headless,
   exactly as the browser build does, mints the token, and owns the child's
   lifetime. Terminal closes, engine exits (same parent-watch discipline as
   `parent_watch.ts`).

Everything security-relevant is unchanged: loopback bind, Origin/Host checks where
they apply, `x-lucid-token` on every request, and the omp child still loads the gate
in-process (invariant 4). The TUI holds the UI token, never the agent token.

On a Homebrew install, `lucid` and `lucid-cockpit` are both on PATH (`lucid-cockpit` execs
`lucid cockpit`), so Cockpit starts from any terminal, including inside herdr, with no
bundle path and no `bun` invocation.

## Interaction model

- **Panes, not pages.** Cockpit is a pane multiplexer in the herdr/tmux idiom: split
  the terminal into panes, put any capability deck in any pane, move focus between
  them, zoom one, close one. Layout is a binary split tree; `|` splits right, `-`
  splits down, `tab` walks the focus ring, `z` zooms the focused pane, `x` closes
  it, and a number key rebinds the focused pane to another deck. Every deck is a
  renderer over the same engine routes, so any combination of capabilities can sit
  side by side (chat next to Security next to Fleet). A persistent status line
  names the attached engine and carries a red badge when a security block or lane
  approval is pending anywhere.
- **Palette (P-TUI.6, ADR-0435).** `Ctrl+K` (or `:palette`) opens a centered fuzzy finder over
  ONE fused list: spaces (switch), tabs shown as `space › tab` (focus), agents (Enter attaches
  the lane into the focused pane), and decks (rebind the focused pane). The scorer is a pure
  subsequence matcher (cockpit_palette.ts): rank by consecutive-run length, then word-boundary hits,
  then the shorter target; case-insensitive. Arrows or `ctrl+n`/`ctrl+p` move, Enter acts, Esc
  closes, and the palette only opens from cockpit-owned focus (the same guard as the `:` prompt), so
  a composer never loses keystrokes to it. The GUI's omp slash commands and Cockpit actions ("spawn
  lane", "start goal run", "export brief as POA&M") are a later increment of this same surface.
- **Approvals interrupt everywhere.** A gate block, a chat permission request, or a
  lane's pending approval raises a modal on whatever deck is open, with the same
  approve / dismiss / explain choices as the GUI toast. Fail-closed rules identical:
  the modal releases nothing by itself; `/api/security/approve` is the only release
  path and stays audited.
- **Lists follow invariant 11's spirit.** One row, one line: primary label takes the
  width and ellipsizes; chips render as short bracketed tags. No wrapped columns.
- **`$EDITOR` replaces Monaco.** Anywhere the GUI opens the embedded editor (design
  doc, agent specs, skill studio drafts), the TUI writes a temp file, opens
  `$EDITOR`, and posts the result back through the same save route.
- **Spaces, tabs and the control plane (P-TUI.3, ADR-0436; P-TUI.5, ADR-0433).** Cockpit
  holds named spaces (tmux sessions); each space holds named tabs (tmux windows), and each tab
  has its own split tree. Ids never come back meaning something else: spaces `s1`, tabs
  `s1:t2`, panes `s1:p2` (pane ids are per space, not per tab). `:` opens a command prompt.
  The same commands drive a running Cockpit from outside: `lucid cockpit split-window -h`,
  `lucid cockpit pane read -t s1:p2`, `lucid cockpit new-window -n logs` (a tab),
  `lucid cockpit new-session -s work` (a space), `lucid cockpit agent prompt <lane> <text>`, and the
  rest of the grouped (`status`, `space`, `tab`, `pane`, `agent`) and tmux vocabularies.
  Output is JSON; errors are JSON on stderr with exit 1,
  and `{"error":"no_cockpit"}` when nothing is running. Cockpit publishes `cockpit-discovery-<pid>.json`
  (0600) and a client must win the same nonce handshake as P-TUI.0 before it sends the token.
  `lucid cockpit --headless` runs Cockpit with no terminal for agents and CI. Agent commands call
  a fixed set of engine fleet routes; nothing on the control plane approves, dismisses,
  answers asks, or changes the whitelist, and `send-keys` only types into agent panes.
- **The rail (P-TUI.5).** A left column lists every space with its tabs indented beneath:
  `◆` and an accent bar mark the focused space, the tab on screen is cyan, each row counts its
  panes (`3▣`), and a tab hosting agent panes carries a `◎n` badge (green while one works,
  amber while one waits on you). Below it sits the AGENTS section (P-TUI.5 E2, ADR-0434):
  every fleet lane as one row - status glyph in the LaneStatus hues (waiting-on-you amber,
  working green, error red), name, model short-name, the `space:tab` hosting its live pane,
  elapsed, and a `p<n>` badge - sorted by priority (highest first), then status (a lane
  waiting on a human outranks its equals), then name. Priority is a user-set 1-9 per lane
  NAME, saved in `cockpit-agent-priorities.json`: select a row and press a digit, or
  `lucid cockpit agent priority <name|id> <1-9>`. It is DISPLAY ORDER only, never scheduling -
  the engine and the lanes never see it. Click a row once to select it, click again (or `⏎`)
  to attach that agent into the focused pane; `c` cancels its running turn via the existing
  route. Approval prompts are never answered from the panel. `b` opens or closes the
  rail (closed, the deck list is back; the choice is saved in `cockpit-spaces.json`). Clicks work:
  a space or tab row focuses it, a pane focuses the pane. `B` puts the keyboard on the rail
  (`j`/`k`, `⏎` focus, `r` rename inline, `n` new tab, or a new space on the SPACES header,
  `esc` back to the panes).
- **The deck strip (P-TUI.6, ADR-0435).** One line at the bottom, directly above the status bar:
  every deck as `digit glyph name count`, the same live counts the deck sidebar's badges carry
  (Security quarantined, Fleet/Agents lanes, Sessions on disk, Spaces). The focused pane's deck is
  highlighted; digits 1-9,0 keep rebinding the focused pane and the strip makes them discoverable;
  a click on an entry rebinds too. On narrow terminals the strip drops names first, then glyphs,
  then counts - the digits stay. With the rail open the strip is the one deck surface (the deck
  sidebar only renders while the rail is closed), so the decks live in one consistent place.

## Driving Cockpit from a coding agent

`lucid cockpit` also has a JSON control CLI (P-TUI.3): `lucid cockpit status | space | tab |
pane | agent ...`, plus the tmux verbs (`split-window`, `list-panes`, `send-keys`,
`new-session`, ...) as top-level aliases, where a tmux session is a Cockpit space and a
tmux window is a Cockpit tab. The agent skill at
[`.agents/skills/lucid-cockpit/SKILL.md`](../.agents/skills/lucid-cockpit/SKILL.md) teaches any
coding agent to use it the way the herdr skill teaches herdr: verify with `lucid cockpit
status` first, learn flags from `--help`, pass explicit ids, and leave approvals, the
engine, and the UI token alone. `lucid cockpit --skill` prints the same file, so an agent
on any machine with LUCID installed can load it without the repo.

## Herd, the optional add-on (P-HERD, ADR-0541)

Herd is a free, optional add-on that makes Cockpit a server that outlives its terminal,
in the Herdr and tmux idiom. It is not part of the default install: `lucid cockpit` stays the
classic Cockpit (one process, `q` quits, no server, no OSC 7501). Install Herd in the IDE:
Plugins, Free, Herd, Install (the package is offered inside the app and signed; nothing
installs it for you). Without it, `lucid herd` prints how to install it and exits 2.

- **Attach, detach, reattach.** `lucid herd` attaches this terminal to the Herd server,
  starting it (detached) when none runs. `Q` (also `q`, `ctrl+c`) detaches: the server,
  the engine it spawned and every lane keep running. `lucid herd` again reattaches to the
  same panes. Any number of terminals can attach; they share one layout, rendered at the
  smallest attached size. Herd uses the classic Cockpit's keymap, decks and `:` commands.
- **Server verbs.** `lucid herd server list`, `lucid herd server start [--name <n>]` (in
  this terminal), `lucid herd server stop [--name <n>]` (an engine the server spawned stops
  with it; one it only attached to is left alone). `lucid herd [--name <n>] <command>` takes
  the same JSON control commands as `lucid cockpit <command>`.
- **Named instances.** `--name <n>` picks an instance (default `main`); each has its own
  server, layout, agent priorities and discovery file.
- **Files.** Everything Herd writes lives in the add-on's data folder
  (`<data root>/plugin-data/herd/`): `cockpit-<name>-spaces.json` with a `.bak` and the last
  ten writes under `cockpit-snapshots/<name>/` (a truncated or corrupt layout restores from the
  newest snapshot that parses, and the status line says so), `cockpit-<name>-agent-priorities.json`,
  and `run/<name>/cockpit-discovery-<pid>.json` (0600). The classic `cockpit-spaces.json` is only
  read, once, to seed `main` the first time it starts; it is never moved or written.
- **In the IDE.** The Herd card's Open starts the add-on through the plugin runtime (instance
  `main`, health at `/healthz`) and shows the `lucid herd` command to run in a terminal.
- **Security.** The same control plane as Cockpit: Cockpit token, a loopback Host, no
  browser Origin, a timing-safe compare, and the nonce handshake before the token leaves
  a client. A terminal client holds Cockpit token only, never the engine's UI token. The
  Security deck's `a` (release) and `i` (dismiss) are refused in Herd and send nothing:
  security decisions are made in the IDE (ADR-0563; the classic Cockpit keeps them). A parked
  ask (Main's or a lane's) is answered in the IDE, never in Herd: an attached client holds
  the same token any same-user script does, so `y`, `s` and `d` are refused there and send
  nothing; the pane shows the ask's kind and summary and points at the IDE. Engine text
  (titles, model, tool and option names, turn text) is sanitized before it reaches the
  terminal. Stopping or removing the add-on stops every Herd server it can verify, and one
  name runs one server (an exclusive lock in the data folder).

### Layouts and keys (P-HERD.2 and P-HERD.3, ADR-0491 and ADR-0492)

- **Layouts are files.** `cockpit-layouts/<name>.json` in the add-on's data folder:
  `{ v: 1, name, tree, rail? }`, where `tree` is a split tree of `{ dir: "h"|"v", ratio, a, b }`
  and panes `{ deck }` or `{ deck: "agent", slot }`. A slot is `{ by: "priority", index }` (that
  place in the rail's agents list) or `{ by: "name", pattern }` (a `*`/`?` glob on the lane
  name). An agent pane whose slot has no lane yet says what it waits for and fills when the
  lane appears. A layout never carries a lane id, a cwd, a model or a prompt: such a file is
  refused, as is one over 32 panes or 64 KiB. Names are 1-40 of `a-z 0-9 - _`.
- **Presets.** `solo`, `columns-3`, `columns-4`, `review`, `orbit` and `command` (Main beside
  two agents) are read-only and copied under `cockpit-layouts/builtin/`. A new instance opens on
  `solo`.
- **Verbs.** `lucid herd layout list | show <name> | save <name> [-t <tab>] | apply <name>
  [-t <tab>] | delete <name> | tree [-t <tab>] | export <name> <path> | import <path> [--as
  <name>]`, also in the `:` prompt and the palette (`layout <name>`). List, show, delete,
  export and import work on the files without a server; export never overwrites; import
  takes a new name (`-2`, `-3`) when its name is taken. Over the control plane an agent can
  save and apply, but not export or import (they name files).
- **The prefix.** `ctrl+b`, then one key, works from a composer too, and a composer never
  loses a printed key to Cockpit. Defaults: `c` new tab, `v` split right, `-` split down,
  `h j k l` focus by geometry, `H J K L` swap, `z` zoom, `x` close, `r` resize mode (`h j k l`
  move the divider one cell, capitals five, `esc` ends), `[` copy mode, `,` name the pane,
  `!` pane to a new tab, `n`/`p` next and previous tab, `1`-`9` a tab, `T`/`X` rename and close
  the tab, `N`/`W`/`D` new, rename and close space, `w` the spaces panel, `g` the palette, `b`
  the rail, `space` the next layout, `a` the next lane waiting on you, `q` detach, `?` the live
  bindings. Bare keys without the prefix work as in the classic Cockpit.
- **`cockpit-keys.json`** in the data folder: `{ v: 1, prefix, bindings: { <action>: [<key>, ...] },
  direct: { <action>: [...] }, mouse, notify }`. `direct` keys act without the prefix and need
  `ctrl` or `alt`. Unknown actions and unreadable keys are skipped and named in the status line
  and in `ctrl+b ?`, which shows the table as the file has it now. `lucid herd --default-keys`
  prints the defaults. `mouse: false` leaves mouse capture off so the terminal selects text.
- **Copy mode.** `h j k l`, `w b`, `0 $`, `g G`, page keys, `/` search with `n N`, `v` select,
  `y` (or enter) yank, `q`/`esc` leave. A yank goes to the clipboard of the terminal that
  pressed it (OSC 52) and to the OS clipboard command when there is one (not over SSH).
- **Pane verbs.** `pane focus|swap [-t <pane>] --direction left|right|up|down` (and tmux
  `select-pane -L|-R|-U|-D`), `pane resize [-t <pane>] -L|-R|-U|-D --cells <n>`, `pane move
  <pane> --tab <tab> --split right|down`, `pane move <pane> --new-tab [-n <name>]` (the id
  stays; into another space the pane gets a new id there) and `pane rename <pane> <label> |
  --clear`. Dragging a divider with the mouse resizes it.

### Fleet status for the terminal (OSC 7501, P-HERD-OSC.1, ADR-0536)

The Herd client tells the terminal it runs in what the fleet is doing, with the
[Program Status Protocol](https://www.superlogical.com/rex/docs/build/program-status)
(OSC 7501). A terminal that speaks it (Herdr, Ghostty, Rex) can show a badge, a
spinner or a "needs you" mark on the pane or tab; any other terminal ignores the
sequence. The classic `lucid cockpit` writes none of it.

- **Records.** One root record for the whole fleet, plus one record per lane: id =
  the lane id (cut to the protocol's `[A-Za-z0-9_.+-]{1,32}`), title = the lane name,
  `app=lucid`.
- **Lane states.** `needs-approval` is `blocked` with `kind=permission`; `working` and
  `starting` are `working`; `done` is `done`; `error` is `error`; `awaiting-input` is
  `idle` (the lane is ready for its next prompt, it asked nothing); `stopped` is
  `idle` with the message "Stopped" (the lane is still in the fleet). Lane messages
  are fixed phrases: approval summaries and agent output never leave LUCID this way.
- **Root.** `blocked` when any lane waits for an approval ("2 lanes need you"), else
  `working` when any lane works, else `done` when any finished, else `idle`. Failed
  lanes are added to the message ("1 lane failed").
- **When.** Each poll tick (2 s) writes only the records that changed, through the
  client's own terminal output, never inside a frame. A lane that leaves the fleet is
  cleared (`state=clear:id=<lane>`); detaching clears every record.
- **Off switch.** `LUCID_PROGRAM_STATUS=0` (or `false`, `off`, `no`) turns it off.
  Nothing is written when stdout is not a TTY.

## Capability map

Every GUI surface, its TUI counterpart, and the transport it already has. "Same
route" means zero engine work.

| GUI surface | TUI counterpart | Transport |
| --- | --- | --- |
| Chat thread + composer | Chat deck: NDJSON stream, markdown to ANSI, tool-call rows, attachments by path | `/api/chat`, `/api/chat/attach`, `/api/chat/cancel`, `/api/chat/permission` |
| Model / mode / thinking picker | Picker overlay, same ordering rules (P-OWN.1 follow-up) | `/api/config`, `/api/model/*`, `/api/modes` |
| Security dashboard | Security deck: active blocks, approve/dismiss/ack, sandbox mode + grants, egress posture, whitelist CRUD | `/api/security*`, `/api/sandbox/*`, `/api/whitelist*` |
| Audit stream | Scrolling audit tail with sink status | `/api/audit` |
| Memory & context dashboard | Memory deck: gauges, snapshot, subagent runs, timeline | `/api/memory`, `/api/subagents`, `/api/timeline*` |
| Usage / budget / rate limits | Usage deck; also already partly `lucid stats` | `/api/usage`, `/api/budget`, `/api/ratelimits`, `/api/headroom` |
| Fleet (orbit + grid) | Fleet deck: lane table (status, cwd, turns, pending approval), attach-to-lane chat, queue reorder, spawn/promote/demote/stop/retry/respawn, Cockpit grouping (ADR-0410) | `/api/fleet/*` |
| Sessions + recovery | Session deck: list, load, delete, ingest timeline, recovery flow | `/api/sessions*`, `/api/session*`, `/api/recovery/*` |
| Goal loop | Goal deck: preflight, launch, live run log, cancel, budget kill switch state | `/api/goal*` |
| Reports / briefs / AAR | Reports deck: list, read (markdown to ANSI), archive/restore/delete, POA&M CSV and STIG .ckl export to a path | `/api/reports`, `/api/report*`, `/api/brief*` |
| Automations | List, enable, run-now, delete | `/api/automations*` |
| KB | KB deck built on the `lucid kb` cores plus ingest, packs, graph view as an indented tree | `/api/kb/*`, `tools/kb_cli.ts` |
| Personal KG | KG deck: scopes, lock/unlock (CUI flows keep their explicit confirm wording), import with progress, forget, relate | `/api/personal/*`, `/api/kg/*` |
| Settings: providers/auth | Settings deck, one screen per namespace; secrets prompted with echo off, stored via the same vault routes, never displayed | `/api/auth*`, `/api/accounts*`, `/api/local-providers*`, `/api/asksage*` |
| Settings: MCP / remote agents | Same CRUD; engine restart on change, surfaced as a one-line notice | `/api/mcp*`, `/api/agents*` |
| Settings: voice / whisper / embeddings / judgment / uimode | Same routes, same toggles | `/api/voice*`, `/api/whisper/*`, `/api/embeddings*`, `/api/judgment`, `/api/uimode` |
| Agent Builder | Builder deck: spec list, `$EDITOR` for the spec JSON, validate on save, templates, import/export with the same scan + trust flow, runs + traces, run approvals | `/api/agent/*` |
| Skills | Skills deck: list, inspect, import, rescan, publish, studio drafts via `$EDITOR` | `/api/skill*` |
| Workspace switcher | Workspace deck: recents, clone, setup profile; folder choice via a path prompt completing against `/api/fs/list` (no native dialog in a terminal) | `/api/workspace*`, `/api/fs/list` |
| Preview panel | Degraded, honestly: text/HTML source view, `open`/`xdg-open` to the OS browser for a real render, screenshot cache shown inline where the terminal supports images | `/api/preview/file`, `/api/preview/shot`, OS `open` |
| Agent's visible browser | Not available (it is an Electron BrowserWindow). `browser_open` from a TUI-attached engine returns its normal honest error; the browser deck shows latest shots when a GUI client is also attached | `/api/browser/status`, `/api/browser/shot` |
| Voice input / TTS | Record via OS capture (`sox`/`ffmpeg`), post to transcribe; play TTS via `afplay`/`paplay` | `/api/transcribe`, `/api/tts/speak` |
| Incidents / processes / system | Ops deck: incident list + report, process table, system verdict | `/api/incidents*`, `/api/processes`, `/api/system` |
| Code activity / codegraph | Repo deck: diffstat summary, graph as tree/adjacency text | `/api/code-activity`, `/api/codegraph*` |
| Collab share | Collab deck: start/stop, status, guest inbox, authorize-connect prompts | `/api/collab/*` |
| Meetings hub | Meetings deck: list, detail, pair, todos | `/api/meetings*` |
| Creator Studio (Creator build) | Creator deck: registry, probes, jobs, library; artifacts open via OS; mixer/editor stay GUI-first (a waveform mixer in cells is a toy, not parity) | `/api/creator/*` |
| Intel news, trivia, guides | Read-only decks | `/api/intel-news`, `/api/guides`, `/api/trivia/*` |
| Mascot, arcade, chat background | Cosmetic. Out of scope for parity; the arcade is HTML games and the mascot is a canvas stage. A one-line status-bar mascot glyph is allowed to exist for fun, nothing more | none |

Three honest non-parity items, called out so nobody discovers them in anger:

1. **Live HTML preview and the preview inspect/act relay.** The relay needs a real
   DOM host (the renderer's sandboxed iframe polls `/api/preview/inspect/next` and
   executes there). A TUI has no DOM. When only the TUI is attached, the preview
   tools return their existing "no preview is open" error, which is already the
   engine's fail-closed answer. A headless DOM host is a possible later increment;
   it is not promised here.
2. **The visible agent browser** (`browser_*`): same shape, Electron main owns the
   window and the command poll. Same honest error path when absent.
3. **Creator mixer/editor**: job control and library yes, timeline editing no.

Everything else is the same route the GUI calls today.

## Rendering specifics

- **Markdown**: `marked` (already a dep) to an ANSI renderer in pi-tui. KaTeX
  degrades to the raw TeX source in a dim span; a terminal is not going to typeset
  math and pretending otherwise is worse.
- **Images** (preview shots, browser shots, creator artifacts): kitty graphics
  protocol and iTerm2 inline images where detected, sixel as fallback, and a
  "saved to /tmp/… (press o to open)" line where none of that exists.
- **Streams**: `/api/chat` NDJSON is consumed exactly as `renderer/bridge.ts` does;
  the dashboard polls reuse the engine's existing memoized snapshots (P-PERF.3), so
  a TUI client adds no new load pattern.
- **Theme**: the P-THEME.1 LUCID skin tokens, so `lucid tui` and `lucid cockpit` look
  like one family.

## Security posture (unchanged, verified per increment)

- Gate in-process in the omp child; the TUI never scans, never releases, never
  fabricates a verdict (invariants 3 and 4).
- The TUI is a token-holding loopback client like the renderer: same H1/H2 gates,
  same UI-token/agent-token split (P-SANDBOX.15).
- Secrets: prompted with echo off, sent only to existing vault-backed routes, never
  written to TUI state or logs.
- The fail-closed demo for Cockpit is the same as the GUI's: kill the sidecar
  mid-run, watch the block modal appear, assert nothing released.

## Increment plan

One per session, each with its own ADR and `make demo-*`:

- **P-TUI.0** Engine discovery seam: the discovery file (port + nonce + Cockpit token,
  0600), written by `dev.ts`, honored by Electron boot and standalone boot. Demo:
  two clients, one engine, both healthy.
- **P-TUI.1** `lucid cockpit` shell: pi-tui app, attach/spawn, status line, palette,
  chat deck end to end (stream, cancel, permission modal, model picker).
- **P-TUI.2** Security deck + global approval modal + audit tail. Includes the
  sidecar-kill demo.
- **P-TUI.3** Cockpit control plane: spaces, stable pane ids, the `lucid cockpit <cmd>` CLI with
  tmux verbs, the `:` prompt, and the loopback control server (shipped, ADR-0436). The
  fleet-deck work first planned under this number (table, attach, spawn, pending approvals)
  shipped with the P-TUI.1 Cockpit; queue reorder and stop are still open.
- **P-TUI.4** Sessions, timeline, memory, usage decks.
- **P-TUI.5** Settings decks (providers, MCP, agents, whitelist, voice, whisper).
- **P-TUI.6** The deck strip + the fuzzy palette (shipped, ADR-0435; the numbers drifted from
  this plan as operator direction reshaped 4-6). The goal/reports/automations decks and the
  POA&M/.ckl export move to a later number.
- **P-TUI.7** KB and personal KG decks (reusing `kb_cli` cores; CUI confirm flows).
- **P-TUI.8** Builder, skills, workspace decks (`$EDITOR` seam).
- **P-TUI.9** Media: inline images, voice capture, TTS playback, preview
  degradations wired and documented.
- **P-TUI.10** Ops, collab, meetings, creator (build-gated), read-only decks; docs
  pass and the parity table above re-audited against reality.

Ship order is negotiable; the P-TUI.0 seam and the P-TUI.2 fail-closed demo are not.

## Herdr parity roadmap (P-HERD, ADR-0489)

Cockpit borrows Herdr's idiom on purpose, and ADR-0489 maps what Herdr still has
that Cockpit does not. Eight increments, each its own ADR and session, in build
order: P-HERD.1 Cockpit as a server that outlives its terminal, with attach,
detach, several clients and named instances (ADR-0490); P-HERD.2 named layouts
as files with presets and agent slots (ADR-0491); P-HERD.3 the prefix key model,
three modes, a bindings file, directional focus and resize, copy mode, pane move
and rename (ADR-0492); P-HERD.4 `agent wait`, `agent prompt --wait`, the
`agent_blocked` refusal and `agent events` (ADR-0493); P-HERD.5 attention: done
means not yet seen, `prefix+a` for the next lane waiting on you, notifications
(ADR-0494); P-HERD.6 Main as a pane beside its spokes and sessions opened into
panes (ADR-0495); P-HERD.7 machines: several engines in one Cockpit (ADR-0496);
P-HERD.8 the GUI Fleet dock mirroring the same layouts and attention
(ADR-0497). Vocabulary: a Herdr "session" is a Cockpit INSTANCE (`--name`) here,
because a LUCID session is a conversation on disk.

All eight are built in Herd, the optional add-on (`lucid herd`, ADR-0541,
ADR-0545), each proven by `make demo-P-HERD.<n>`; the classic `lucid cockpit` is
unchanged. ADR-0549 closes P-HERD.7 and P-HERD.8: other engines on this box are
added by `--dir`, and a box elsewhere joins as a Remote Spoke instead of an SSH
machine; `machine add spokes` lists the Remote Spokes hub's tasks through the
engine's `/api/remote-spokes` routes, and Herd may submit a task or a follow-up
there, while every decision stays a person's (`human_only`). P-HERD.8 is Herd's
read-only mirror page; the core Fleet dock does not read Herd's files.
