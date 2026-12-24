# Where every area opens

The place and form each area has in the Electron app, and what the Rust shell does about it. Every number is a CSS px from `desktop/renderer/styles.css` (short: `css`) or a constant from the named renderer module. The app draws them all at its default text zoom of 1.08 (`ZOOM_BASE`, `app.ts:23027`), which is why old pictures measure 58 px for the 54 px rail.

`native/crates/lucid-ui/src/shell/places.rs` is this table as code: `form(AreaId)`.

## The frame

| Part | Size | Behaviour | Source |
| --- | --- | --- | --- |
| Title bar | 40 high | drags the window, double-click maximizes; never covered by a dock, a panel or Settings | `css:1014`, `share_dock.ts:26` |
| Rail | 54 wide, buttons 40 x 40 | 55% opaque while the sidebar is collapsed, full on hover | `css:1161`, `css:1172`, `css:1169` |
| Sessions sidebar | 236, drag 180 to 520 | collapses to 0; remembered (`lucid.sidebar-collapsed`, `lucid.sidebar-w`); open on first launch | `css:1208`, `app.ts:23076`, `app.ts:23109` |
| Center | the rest | the conversation; side panels squeeze it, they never replace it | `css:1158`, `css:1343` |
| Inspector | 440, drag 300 to 720 | starts collapsed to the metrics rail (54 to 168 wide) | `css:2716`, `css:3866`, `app.ts:23110` |
| Status bar | 30 high | context ring, network, usage, then the minimized docks | `css:2935`, `app.ts:14839` |

## The areas

Forms: **view** (the center), **side** (a column beside the chat, takes the inspector's place), **dock** (floats over the chat and stays while you work), **drawer** (slides from the right edge over the chat), **dialog** (over a dimmed window), **popover** (hangs from its button), **full** (everything under the title bar), **frame** (part of the window).

| Area | Old form | Size | Opens from | Closes with | Source |
| --- | --- | --- | --- | --- | --- |
| Chat | view | the center | rail, or closing whatever covers it | never | `app.ts:580` |
| Settings | dialog (or a right panel, by its own button) | min(1100, 94vw) x min(760, 100vh - 64); panel min(560, 92vw) | rail, Ctrl+K | Esc, X, press on the dimmed window, rail again; focus returns to the opener | `css:4356`, `app.ts:8087` |
| Providers: hub | dialog | min(680, 92vw), at most 86vh | model picker "Add or manage providers", Settings | Esc, X, press on the dimmed window | `css:5606`, `app.ts:22699` |
| Providers: model picker | popover | 366 wide | the model chip | Esc, press outside | `css:3031`, `app.ts:22844` |
| Vault: cards | inside Settings, Security & secrets | the card | Settings | with Settings | `settings_nav.ts:62` |
| Vault: credential request | dialog | min(520, 92vw) | an agent asks | Cancel or Esc, which **refuses**; a press outside does nothing | `css:4938`, `secret_intake.ts:164` |
| Fleet | dock | min(760, vw - 24) x 480 at right 16, bottom 60; at least 296 x 200 | bolt under the message box | the button in its head or Esc minimizes it to a pill in the status bar; bolt closes it | `fleet_grid.ts:321`, `css:6458`, `share_dock.ts:19` |
| Agents rail | frame, in the collapsed inspector | 54 to 168 | its toggle at the top of the metrics rail | the same toggle | `app.ts:666`, `css:3930` |
| Agent Builder | side | min(900, 70vw), leaves 580 for the chat | rail | rail again, X | `css:4441`, `app.ts:12391` |
| Fleet Orbit | full | all under the title bar | bolt when pinned, Fleet head | Esc, X | `css:8044` |
| Ask Lucid | dock right (420), bottom (320) or floating (420 x 560) | see `dock.ts` | title bar chip, Ctrl+Shift+L | Esc inside it, X, chip again; it can minimize to a pill | `css:9073`, `dock.ts:22` |
| Jobs | dialog | the sheet | Jobs tile, Ctrl+K | Esc, X, press outside | `app.ts:4817` |
| About, What's new | dialog | min(540, 94vw), at most 92vh | rail foot | Esc, X, press outside | `css:4990`, `app.ts:17901` |
| Needs you | popover | 300 | the bell | Esc, press outside | `attention_bell.ts` |
| Skills | side | min(540, 46vw) | rail | rail again, X | `css:4341`, `app.ts:10000` |
| Plugins | drawer | min(1180, 88vw), right edge on Preview's left edge or on the work area's right edge | rail, Preview head | Esc, X, press outside, rail again | `css:2023`, `plugins_flyout.ts:72` |
| Knowledge graph | side | min(900, 70vw), at least 360, leaves 580 for the chat (816 with the sidebar) | rail | rail again, X | `css:4435`, `css:4441`, `app.ts:10650` |
| Knowledge World | full | all under the title bar | "World" in the graph's head | Esc, X | `css:9428` |
| Visualize | full | all under the title bar | orbit glyph under the message box | Esc, X | `css:9428` |
| Remote agents | side | min(960, 70vw), drag from 420 | rail, only with the Remote Spokes plugin | rail again, X | `css:4525`, `app.ts:10700` |
| Meetings | side | min(520, 40vw) | rail | rail again, X | `css:4460`, `app.ts:10741` |
| Preview | side | min(760, 50vw), never over half the window | rail, "Preview ready" chip | rail again, X; focus returns to the chip | `css:4448`, `app.ts:10887` |
| Editor | drawer | 560 of at most 92vw, drag from 360, full height | "View in IDE" on a code block | Esc, X, opening any side panel | `css:6000`, `ide_panel.ts:183` |
| Repository and sessions | frame: the sidebar | see the frame | sidebar button, the LUCID mark | the same, or its collapse button | `app.ts:563` |
| Repository chip | popover | the card | title bar | Esc, press outside | `repo_chip.ts` |
| Security, Memory | frame: inspector tabs | 440 | rail | collapse button in the tab row | `css:2716`, `app.ts:4633` |
| Creator Studio | side, Creator build only | min(540, 46vw) | rail | rail again, X | `app.ts:8236` |
| Design editor | a tab of Creator Studio | the studio's body | the studio | with the studio | `app.ts:8259` |
| Trainer | full, beside the rail | everything right of the rail | rail | Esc, rail again | `css:4757`, `app.ts:11073` |
| Tour | card beside what it explains | 300 wide | first run, About | Skip, Esc | `css:3813` |
| Mascot | on the message box | the figure | role and setting | setting | `css:1885` |
| Timeline | dock | min(880, vw - 24), vh - 140 high, 60 from the top | clock under the message box | Esc, X, clock again | `timeline_dock.ts:58` |
| Search | dialog without a frame | min(580, 92vw), 16% from the top | title bar field, `/`, Ctrl+K, rail | Esc, press outside | `css:2996` |
| Toasts | corner stack | min(340, 100vw - 36), right 18, top 52 | events | their timer or button | `css:3129` |
| Tooltip | bubble with an arrow | at most 248 | hover, focus | leaving | `css:2976` |

## Rules

- **One side panel at a time.** Opening one closes the others and the Editor, collapses the sidebar and hides the inspector; closing it brings the inspector back (`openKnowledge`, `app.ts:10650`). Settings is not a side panel: what is open stays open under it (`app.ts:19188`).
- **A second press on the rail closes** what the first one opened (`app.ts:19176`).
- **Docks outlive panels.** Fleet stays open while a side panel opens; the panel draws over it (`css:4448`, ADR-0645).
- **Stacking**, low to high: chat, docks 55, Trainer 80, side panels and Editor 90, Orbit 92, full views 93, popovers 95, zoom 99, Settings 97 and 98, Plugins 115, tour 140, update card 190, dialogs 200, Ask Lucid 250, search 255, toasts 310, menus 1000, tooltips 1200 (`css:4349`).
- **One Esc closes one thing**, the top one. A menu or popover takes it first, then a dialog, then the surface that has the focus (`app.ts:8217`, `share_dock_dom.ts:31`).
- **Fail closed.** Leaving an approval or a credential request without an answer refuses it. No press outside answers either. The shell draws these in their own slot above everything but toasts, whatever is open.
