# Creator Studio port notes

Source: `desktop/renderer/creator_studio.ts`, the Studio part of `desktop/renderer/app.ts`, and the
engine modules the rows cite. Slice plan: `docs/parity/creator-design.md`, "Creator Studio track".

## Ported

| Slice | Rows | Files |
| --- | --- | --- |
| CR-1 | 207 (partial), 208..212, 214, 216, 315, 333..354 | `mod.rs`, `integrations.rs`, `gate.rs` |

Fixtures in `fixtures/` are the replies of `creatorRegistryStatus` and `probeProvider`, run once
with fake deps.

## Build gate

`gate.rs` asks `GET /api/build-info` once, on the first frame with a running engine. Until it answers
`creatorBuild: true` with a `features` object, the rail lists neither Creator Studio nor the Design
editor, and an area cannot open them. A failed call hides them for the life of the window, as
Electron's single boot read does.

## Differences from Electron

- The tab strip lists only ported tabs: Integrations. Each later slice adds its tab (row 207).
- The overlay is the shell's modal with a Close button, not the right-edge aside.
- A provider row puts the name on its own line and the chips on the line below, so a narrow window
  never cuts the name. Electron keeps them in one line.
- A usable capability is also named "<id> (usable)" for screen readers. Electron marks it by color.
- While the first read runs, the pane says "Reading the Creator registry…". Electron draws nothing.
  A later read keeps the old rows until it answers.
- "try Refresh" has no Refresh button in either app: pressing the Integrations tab or reopening the
  studio reads again.
- Rows 351 and 354: the registry carries a docs link, transports and a verdict per endpoint.
  Neither app draws them in this list. Endpoint verdicts show in the Video and CAD tabs (CR-8, CR-11).
- Creator and Design hide until the engine answers build-info, so a window with no engine lists
  neither.
