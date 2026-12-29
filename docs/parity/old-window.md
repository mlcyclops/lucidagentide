<!-- Copyright (c) 2026 TechLead 187 LLC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# The old window inside the Rust app

What the Rust app does not have yet opens in the old window: `desktop/renderer`, the whole of it, as one web view under
the title bar, at the place that was asked for. A bar above it names the place and leads back. The view and its
processes exist only while it is open. ADR-R010 decides this; the measurements that led to it are in
[`evidence/OLD-WINDOW.md`](evidence/OLD-WINDOW.md).

It is off by default. "Open missing pages in the old window" in Settings, Developer turns it on from the next start.
`LUCID_OLD_WINDOW=1` or `0` in the environment wins over the setting. While it is off, every entry says what it said
before: that the page is not in this version.

## Which entry opens what

A place is a name in `desktop/renderer/companion.ts`, or `name/rest` for the openers in `app.ts`. "Seen" means opened by
mouse or by Search in a packaged Linux build and looked at.

| Entry in the Rust app | Place | Seen |
| --- | --- | --- |
| Search: Knowledge World | `world` | yes |
| Search and message box: Visualize | `viz` | yes |
| Search: Fleet Orbit | `orbit` | yes |
| Search: Tour | `tour` | yes |
| Search: Mascot | `settings/miniLucid` | yes |
| Search: Creator Studio, Design editor | `creator`, `design` | Creator build only; Search leaves them out in the Agent build |
| Rail and Search: Meetings | `meetings` | yes |
| Rail and Search: Trainer | `trainer` | yes |
| Rail and Search: Engineering Reports | `reports` | yes |
| Rail and Search: Agent Builder | `agentBuilder` | yes |
| Search: Games and guides | `games` | yes |
| Search: Plugin store; buy, sign in or install in the store | `plugins` | yes |
| Open on a plugin that runs in a tab | `plugin/<id>` | yes, with a small trial plugin |
| Search: Share session (live); "Sign in and share" at a relay that asks for an account | `share` | yes |
| Search: Role KG Packs | `kgpacks` | yes |
| Search: System resources | `resources` | yes |
| Inspector: Memory & context | `memory` | yes |
| Message box: Dictate | `chat` | yes |
| Message box: Voice | `settings/voice` | yes |
| Settings: a card that is not ported | `settings/<card>` | none at present: every card is ported |

An entry whose area is ported opens the Rust screen. When an area is ported, its line goes from `of_area` or `MORE` in
`native/crates/lucid-ui/src/old_window.rs`, or its rail entry becomes `Press::Open`.

Not reachable from the Rust app itself, but inside the old window once it is open: the code editor (from a file in a
session or the code graph), remote agents (with its plugin) and the developer logs.

## What the page can call

The page has the engine's token, as in Electron, and these functions of `window.lucid`
(`native/crates/lucid-app/src/calls.rs`, `NAMES`):

| Function | What it does here |
| --- | --- |
| `openExternal` | opens an http or https address in the user's browser |
| `pickFile`, `pickFolder`, `saveTextFile` | the system's dialog; the page gets the path that was picked |
| `revealPath`, `showInFolder` | opens an existing path with the system's program, or shows it in the file manager |
| `setZoom`, `win.minimize`, `win.toggleMaximize`, `win.close` | this window; `close` leads back |
| `companion` | place, frame tickets, what leaving would lose |

Everything else of the preload is absent, and `bridge.ts` then does what it does in a browser: the credential vault and
the device unlock (the Rust Settings have them), restart and updates (the Rust window's), the picture of the preview,
`gpuInfo`, `saveEditedImageAs`, `openRemoteSpokesAdmin` and `pathForFile`.

The view itself allows:

- one address, the engine's own page, and in frames what that page gives them (`WindowGate`);
- a link to the web, which goes to the user's browser;
- a file the page made or the engine serves, saved to the Downloads folder under a new name if there is one already;
- the microphone (Dictate records in the page on Linux and stops with the button or with Back) and reading the
  clipboard. The camera, the place, notifications and the rest are refused;
- its own settings, kept in `old-window` in the app's data folder.

## Leaving

"Back to LUCID" and Escape ask the page what would be lost. Text typed into a form, a file with changes in the editor and
a running dictation are named, and the user decides. An unsent prompt moves to the message box here. A turn goes on. The
page ends its requests before it goes; a page that does not answer within 0.7 seconds goes anyway.

What the two windows hand each other on the way back:

- **A question answered in the other window.** The engine tells every window of a turn that a question was answered
  (`permission-resolved`). The card of a question that was not answered here goes, and a replay of the turn does not
  bring it back (`chat/approvals.rs`, `resolved`).
- **Prompts that wait.** The page hands over its staged prompts with their pictures and files, and the pictures and
  files of its message box. They wait above the message box here, behind those staged here, and a notice says how many
  came along (`chat/parts/old_window.rs`).
  Prompts staged while the message box there pointed at a Fleet agent wait for that agent's turn, so they stay behind,
  and the page names them as what would be lost (`unsentPrompts` in `desktop/renderer/companion.ts`).
  Main's own prompts are then in the stack the page keeps for Main (`parkedStacks`), and those are handed over.
- **A turn that still runs.** When the old window has closed, the conversation asks the engine which session Main is on
  and opens it as a press in the session list does: its messages are read and its running turn is followed, with its
  question and Stop (`ChatArea::on_return`). The opening is raised for the whole app, so the bar reads the mode of that
  session again too.

While the old window is open the app's own notices wait, because anything drawn over a web view hides it. A saved file is
named in the bar.

## Memory and processes

The packaged Linux app holds 61 MB before the first opening, 602 with a World open and 144 after closing it. After 50
more openings of Engineering Reports by mouse it held 150 MB, and no WebKit process was left. About 80 MB of that are
WebKit's and GTK's libraries, which stay loaded.

## Keyboard

A click decides who has the keyboard, the page or the Rust window. While the page has it, its own shortcuts work, which
are those of the old app, and the Rust window's do not.

On Wayland the app runs through XWayland, and there the view takes the keyboard with a grab while the window is the
active one. The grab reaches XWayland windows only. Input methods inside the page are GTK's: with `GTK_IM_MODULE=cyrillic_translit` the page's message box
writes Cyrillic from Latin keys. One with a candidate window (fcitx5, ibus) has not been tried.

Copy and paste work between the page and the Rust window. Text that was copied in the page is handed to the Rust side
when the user goes back, as plain text; a copied picture is not.

## One loop

On Linux the window (winit) and the view (GTK) each want the program's main loop. While a view is open the app sleeps in
GTK's, which also watches winit's descriptor (`lucid_webview::host::wait`); otherwise in winit's. Before that a World ran
at 38 frames a second in the app, now at 50 on a machine with a load of 56.
