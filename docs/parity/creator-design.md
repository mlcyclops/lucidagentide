# Creator Studio and the Design editor on egui: design note and slice cut

Scope: the 384 rows of the CREATOR section of `inventory.md`, all `missing` on `staging/rust-integration` at d19c2619. The Design editor is CREATOR-001 to 183 plus 424 and 425; the rest is the Creator Studio overlay and four attachment rows. This note replaces the planner draft the port lead held outside the repo. It keeps that draft's row assignment (checked: every row in exactly one slice or in "Rows left out") and changes the crate layout, the renderer, the slice order and three of its five dependency questions.

## What exists today

- `lucid-ui/src/areas/creator/mod.rs` and `areas/design/mod.rs` return `NotPorted`. `AreaId::Creator` is an overlay (`areas/mod.rs:205`), `AreaId::Design` is a rail area. `areas::create` (`areas/mod.rs:506`) builds both, so replacing `area()` mounts them in the app.
- Every engine route the two areas call is typed in `lucid-api/src/creator.rs` (design state, ops, ack and export at `:3451-3489`, vision at `:3510`, artifacts at `:1715-1760`).
- `lucid-ui/src/creator_images.rs` and `creator_video.rs` hold tested logic that no area calls.
- `lucid-ui` already depends on `image` 0.25 with png, jpeg, gif, webp and bmp (`lucid-ui/Cargo.toml:20`). The comment in `areas/fleet/shots/strip.rs:15` that says otherwise is stale.
- `Cargo.lock` already holds `vello_cpu` 0.4.0, `skrifa`, `harfrust`, `kurbo` and `peniko`, pulled in by `epaint` 0.38.1.
- `docs/parity/plan.md:115` sizes the Design editor from `renderer/design_*` alone (4,778 lines without tests). The editor also runs `harness/creator/design/*` in the renderer: 6,936 more lines of document model, tiles, blending, masks, paths, tracing and the GIF, APNG, PNG, PSD and SVG code. The port is about 11,700 lines of TypeScript, not 4,800.

## Crate ownership

| Crate | Owns | Notes |
| --- | --- | --- |
| `lucid-design` (new) | The document model (`Doc`, `Layer`, `VShape`, `Timeline`, `DesignOp`, with the same JSON as `harness/creator/design/types.ts`), `validate_doc` and `apply_ops`, the tile store, compositor, masks, paths, undo history, wand, trace, resample, text raster and every encoder and importer. No egui. | Port of `harness/creator/design/*` plus the DOM-free renderer files `design_logic.ts`, `design_tasks.ts`, `design_png.ts`, `design_hyperframes.ts`. The TypeScript tests of those files are the spec and are ported with each module. `native/Cargo.toml` globs `crates/*`, so adding the crate edits no shared file. |
| `lucid-ui/src/areas/design/` | The Design area: canvas widget, tools, panels, timeline, job runner, agent bridge. | Port of `design_view.ts`, `design_pane.ts`, `design_viewport.ts`, `design_timeline.ts`, `design_export.ts`, `design_worker_client.ts`. |
| `lucid-ui/src/areas/creator/` | The Studio overlay: tab strip, one file per tab. | Port of `creator_*.ts` in `desktop/renderer/` and the Studio part of `app.ts`. |
| `lucid-api` | Route calls and reply types. | No change expected. |
| `lucid-audio` | Playback for Listen and the words editor. | Empty today; owned by its own unit. |

`lucid-design` grows one slice at a time, always in the same PR as the UI that calls it. The alternative, a `design` module inside `lucid-ui`, would put about 7,000 lines of pixel code and its tests behind an egui build and keep the Rust engine from reusing `validate_doc`, `svg_check` and `sniff` when `creator_design.ts` is ported. A module in `lucid-media` is the fallback if the lead refuses a new crate (question Q1).

## How the Design editor maps onto egui

### Document and pixels

The renderer owns the document; the engine holds a validated copy for agents and never the pixels (`creator_design.ts:15`). That stays. `Doc` is a plain serde struct. Pixels live in a `TileStore` of 256 px tiles keyed by layer id or `mask:<id>`, with one LRU order and the 1.5 GB default budget of `tiles.ts`; missing tiles read as transparent. Limits come from `limits.ts` unchanged (65,535 px a side, 268,435,456 px per raster, 512 layers).

### Canvas and layers

Electron draws the canvas, the export frames and the layer thumbnails with one renderer, canvas 2D. The Rust port also uses one renderer, on the CPU: `lucid-design::Compositor` builds a `vello_cpu::RenderContext` for the visible document region at the current zoom and renders it to an RGBA buffer. Raster layers are image paints under the layer matrix, vector shapes are filled and stroked `BezPath`s, text is glyph runs, and each layer is pushed with its opacity, its mask and one of the 16 blend modes. vello_cpu implements all 16 (`fine/highp/blend.rs`), and its `u16` surface side equals `maxSide`.

The area uploads that buffer as one egui texture and paints it with `painter.image`. Under it egui paints the checkerboard at a constant screen size and the document background (row 424). Over it egui paints everything that is a line: selection outlines, crop handles, pen preview, path nodes, the brush cursor, label boxes. The mask being traced is pixels and goes through the compositor as a tint layer.

Three reasons for the CPU. The app's eframe uses `glow` and `egui_kittest` uses wgpu (`native/Cargo.toml:37,41`), so a GPU blend path would exist twice. egui fills only convex paths correctly, which rules out its own shapes for pen paths and traced regions. And export must match the screen, which is free when both come from the same code.

Compositing runs off the UI thread and only when something changed (an edit, a tile invalidation, the view, the playhead). While a new frame is in flight the area draws the last texture under the current pan and zoom, so panning and wheel zoom never wait for pixels. A brush stroke re-renders its dirty rectangle and updates the texture with `set_partial`. Below the zoom where a document exceeds the tile cache, the compositor samples a nearest-neighbor preview of at most 2,048 px (row 425), as `design_viewport.ts` does.

### Selection, transforms and input

A layer carries `x`, `y`, a uniform `scale`, `rotation` and an anchor; groups multiply down (`layerWorld`). The area keeps a `View { zoom, pan }` and converts with the ported `screen_to_doc`, `zoom_about` and `fit_view`. One `Sense::click_and_drag` response covers the canvas; the active tool gets pointer events in document coordinates and returns either a preview for the overlay or a finished edit. Hit tests go through the inverted layer matrix. Shortcuts (tool letters, `[` and `]`, Ctrl+Z, Enter, Esc, space to pan) are consumed with `input_mut().consume_key` only while the canvas has focus and no text field does, which is the rule in `design_pane.ts:1876-1898`.

### History

`History` is ported as written (`design_logic.ts:149`): a linear stack of `{label, before, after, patches}` where `before` and `after` are document snapshots and `patches` are the before and after bytes of each touched tile. The cap is 512 MB; past it the oldest steps drop, and a single step larger than the cap clears the history. Snapshots are `Arc<Doc>`, so a step that changes no pixels costs one clone of a small struct. The label feeds the status line ("Undid Hide layer.") and the panel's MB readout. An agent batch is one step.

### Text

A text shape is content (up to 2,000 characters), a size and one of three families. Editing uses an egui `TextEdit` placed over the shape; the committed shape is drawn by the compositor, on screen and in exports, as glyph outlines from `skrifa` shaped by `harfrust`. Fonts are the ones egui already bundles: Ubuntu Light for sans-serif, Hack for monospace. No serif font is bundled (question Q3). Chromium resolves these families to whatever the machine has, so Electron's glyphs already differ between machines, and row evidence compares layout and behavior, not glyph pixels. SVG export keeps `<text>` elements.

### Image and vector files

Decoding uses `image` in strips against the decode budget of `design_tasks.ts:55-90`; a GIF gives its first frame. SVG import is a port of `svg_import.ts` and `svg_check.ts`, which are a hand-written parser over a fixed subset that drops scripts and external references. No SVG crate is needed for the editor. Trace, curve fitting and freehand smoothing (`trace.ts`, `fit.ts`, `freehand.ts`, about 1,300 lines) are ported with their tests.

### Export

Encoders run in `lucid-design` on the job thread and return bytes. PNG goes through the `png` streaming writer strip by strip, so a 268 megapixel document never needs one buffer. APNG uses the `png` crate's animation support. GIF ports the quantizer and the two dithers of `gif.ts`, because row 074 names them, and writes the container with the `gif` crate. PSD and PSB port `psd.ts` (263 lines). SVG, animated SVG and the HyperFrames project are string builders.

Bytes then go two ways, as today. "Store in library" posts base64 to `POST /api/creator/design/export`, where the engine checks magic bytes and SVG safety. "Download" writes to the user's Downloads folder and shows a toast with the path, which is what Electron's anchor download did. `FileDialog::SaveText` is text only, and this plan does not touch it.

### Engine calls and long jobs

There are two kinds of slow work and they stay separate.

Local pixel work (decode, resample, wand, trace, flatten, encode) replaces the design Web Worker with one `std::thread` per task: an `AtomicBool` for Cancel, a channel for progress, `request_repaint` on each message, and the result applied on the UI thread as one history step. One task runs at a time; a second action gets the refusal text of row 021. A panic in the thread surfaces as "The design worker failed." (row 180).

Remote work (DGX vision, ComfyUI render, avatar, OpenFilm, CAD, Drift) is the engine's. The UI posts through `ctx.engine().call(...)`, polls the job route from `Area::background` and applies the answer. The UI never opens a socket to a DGX host, holds no endpoint secret and makes no CUI decision; it shows the engine's verdict. The agent bridge is the same shape: a debounced 1 s `POST /design/state`, a 2 s `GET /design/ops` poll while a document is open, an ack after applying.

## How Creator Studio maps onto egui

The overlay is a tab strip over one pane. Each tab is a file that owns its state, fetches in `ui` on first show and polls in `background` only while visible. Six of the ten Electron tabs (Integrations, Images, Render, Video, Drift, CAD) are forms, lists and status text over engine routes and need nothing beyond what `areas/jobs` and `areas/ask_lucid` already do. The strip lists only ported tabs, so each tab slice adds one enum variant. The Design tab does not embed the editor: it opens the Design area, which gets the full main area in place of Electron's wide fly-out.

Creator and Design exist only in the Creator build. Electron checks `buildInfo.creatorBuild`; the Rust rail is static. CR-1 reads `GET /api/build-info` once and hides both areas when the flag is false or the call fails. That edits `shell/mod.rs` and `shell/nav.rs`.

## Hard parts and how to de-risk them

1. Compositor speed. A 4K canvas with ten layers is about 80 megapixels of blending per frame. DS-1 ships the compositor with a release-mode timing test (4,096 x 4,096, 10 raster layers, viewport 2,560 x 1,440, target under 50 ms off-thread), run with the ADR-R003 spike's method. If it misses, the fallback is a cache of composited tiles per power-of-two zoom level, which changes `Compositor` only.
2. Blend agreement. Electron exports composite whole-pixel layers with `blend.ts` (W3C formulas on straight RGBA8) and use canvas for the rest. DS-4 runs the vectors of `blend.test.ts` through vello_cpu. If any channel is off by more than 1, `blend.ts` (231 lines) is ported for the whole-pixel path and vello_cpu keeps the transformed and vector layers.
3. vello_cpu is version 0.4 and reaches the lock file only through epaint. DS-1 makes it a direct dependency of `lucid-design` at the locked version and runs `cargo deny check` (license Apache-2.0 OR MIT). An egui bump that drops it leaves the direct dependency in place.
4. Text. Shaping through `harfrust` and outlines through `skrifa` are unproven here. DS-9 starts with a 200-line `lucid-design::text` that rasters one line and compares its advance widths with egui's layout of the same string. CR-6 (meme text) reuses it.
5. Stills. A compositor thread makes `egui_kittest` snapshots race. The compositor takes a `sync` switch that the tests set, so a still always shows the finished frame.
6. Memory. Tiles (1.5 GB), history (512 MB) and textures are three budgets. The texture side is capped at the viewport size because only the composite is uploaded, never the layers.
7. PDF markup. Rendering pages and writing standard annotations needs a PDF crate the workspace does not have. It is isolated in CR-14 and CR-15 behind question Q2 and blocks nothing else.
8. Audio. `lucid-audio` is empty. Listen and the words editor's Play are one late slice (CR-16); the editor's waveform and word timing (CR-12) need only decoded samples.

## What stays deferred or out, and why

- Agent Worlds, visualizations, games and the trainer stay `deferred (ADR-R004)`. No CREATOR row is one of them and no slice here touches them.
- DGX, vision and render services are engine work. Their slices (CR-7 to CR-11, DS-15) are forms, polling and result handling.
- No slice embeds a browser (ADR-R005). Video results open in the system player and their rows (269, 283) become `partial` with that gap named. The artifact Preview button (256) waits for the Preview area.
- Rows left out of the cut: 168 and 331 (browser-only states, propose `retired`); 199 and 201 (the `/figma` form belongs to the composer); 202, 332, 378 and 412 (engine behavior, for `engine-behaviors.md`); 203 (needs the IDE area); 256 (Preview); 281 (needs a composer prefill on `AreaCtx`, a shell contract change).

## Slices

Each slice is one PR that a user can see in the running app. Order within a track is the dependency order. Sizes count Rust with tests: S under 400 lines, M 400 to 900, L 900 to 1,500. Paths: `ui/` is `native/crates/lucid-ui/src/areas/`, `ld/` is `native/crates/lucid-design/src/`, tests are in `native/crates/lucid-ui/tests/` unless they start with `ld`. TypeScript files are in `desktop/renderer/` unless prefixed; `h/` is `harness/creator/design/`. Routes omit the `/api/creator` prefix. Every acceptance test is `cargo test -p lucid-ui --test <name>` against a fake engine and writes four after stills for its first row.

### Design editor track

| Id | Title | Rows | TS sources | Engine routes | Rust files | Depends | Acceptance test | Size |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| DS-1 | Design area mounts: new document, canvas, zoom | 001-008, 015, 016, 019, 020, 084, 086, 087, 424, 425 | `design_view.ts:60-100, 385-413`; `design_pane.ts:195-215, 540-556, 1911-1953`; `design_viewport.ts:1-140`; `h/types.ts`, `h/limits.ts`, `h/tiles.ts` | none | new crate `ld/{lib,doc,tiles,compose}.rs`; `ui/design/{mod,view,newdoc}.rs`, `ui/design/PORTING.md` | none (row 001 needs CR-1's tab; whichever merges second adds the one line) | `design_area`: empty stage text; New, 1920 x 1080, White gives "New 1920 x 1080 document." and a white page on the checkerboard; Fit and 100% change the readout; `ld` timing test | M |
| DS-2 | Open, place, drop and paste an image | 009-011, 013, 014, 088, 090, 092, 167 | `design_pane.ts:556-602, 1858-1877, 1900-1909`; `design_tasks.ts:55-90`; `h/sniff.ts` | none | `ld/{decode,sniff}.rs`; `ui/design/import.rs` | DS-1 | `design_area open_`: a fixture PNG shows its pixels and "Opened W x H."; a `.psd` and a text file get the Electron refusals; Place adds a second layer | S |
| DS-3 | Layers panel and undo history | 017, 018, 027, 052-058, 081, 083, 119-121, 165 | `design_view.ts:82-84, 230-310`; `design_pane.ts:180-195, 400-450, 1650-1680, 1815-1866`; `design_logic.ts:139-196, 362-440, 482-506` | none | `ld/{history,edit}.rs`; `ui/design/layers.rs` | DS-2 | `design_layers`: two placed images; Hide then Ctrl+Z restores with "Undid Hide layer."; drag reorder changes the canvas; MB readout | M |
| DS-4 | Move tool, pan and zoom input, blend modes | 031, 032, 093, 094, 144, 163 | `design_pane.ts:960-1010, 1190-1230, 1876-1898`; `design_viewport.ts:140-285`; `h/blend.ts` | none | `ld/compose.rs` (blend, opacity, matrix); `ui/design/tools/move_tool.rs` | DS-3 | `design_tools move_`: a drag moves the layer in one undo step; a locked layer gives "Select an unlocked layer to move."; `ld` test runs the `blend.test.ts` vectors | M |
| DS-5 | Brush mask, eraser and overlay | 028, 034-040, 095, 096, 110, 164 | `design_view.ts:120-130`; `design_pane.ts:385-395, 630-670, 1100-1150`; `h/mask.ts` | none | `ld/mask.rs`; `ui/design/tools/brush.rs` | DS-3 | `design_tools brush_`: a stroke makes a canvas-sized mask shown as a tint; Alt subtracts; `]` grows the size | M |
| DS-6 | Wand, crop, resize, cut to layer, busy and cancel | 021-023, 041-044, 082, 097-099, 112, 113, 169, 171, 172, 179, 180 | `design_view.ts:28-41, 131-147, 405-413`; `design_pane.ts:230-245, 345-352, 671-698, 734-825`; `design_tasks.ts:1-120`; `design_worker_client.ts`; `h/resample.ts` | none | `ld/{wand,resample}.rs`; `ui/design/{tasks,tools/wand,tools/crop}.rs` | DS-5 | `design_tools heavy_`: Resize shows progress and Cancel leaves the document unchanged; a second action gets the "still running" refusal | L |
| DS-7 | Hints for agents | 059, 060, 115-118 | `design_view.ts:315-365`; `design_pane.ts:700-732, 1740-1752` | none | `ui/design/hints.rs` | DS-5 | `design_tools hint_`: Create hint with no label shows "Type a short label for what you traced."; Delete undoes | S |
| DS-8 | Vector shapes: rectangle, ellipse, line, select, paint | 030, 046, 049, 100-102, 106, 107, 109, 111 | `design_view.ts:150-158`; `design_pane.ts:315-340, 370-380, 850-890, 1030-1075, 1160-1170, 1800-1815`; `design_draw.ts`; `h/path.ts` | none | `ld/{path,vector}.rs`; `ui/design/tools/{shape,select}.rs` | DS-3 | `design_vector`: a rectangle drag makes "Vector 1"; a 2 px drag is ignored; a fill change is one undo step "Paint" | M |
| DS-9 | Pen, freehand, text, node editing, tool shortcuts | 024, 026, 029, 033, 047, 048, 103-105, 108 | `design_view.ts:28-50, 156, 157, 398`; `design_pane.ts:338-384, 925-955, 1075-1100, 1892-1898`; `design_logic.ts:217-312`; `h/freehand.ts`, `h/fit.ts` | none | `ld/{text,freehand,fit}.rs`; `ui/design/tools/{pen,freehand,text,nodes}.rs` | DS-8 (DS-6 for row 026 only) | `design_vector pen_`: clicks then Enter make an open path; clicking the first point closes it; `T`, typing, Enter adds text that shows on the canvas | L |
| DS-10 | SVG import and trace to vector | 012, 045, 089, 091, 114, 170 | `design_view.ts:74, 148`; `design_pane.ts:604-626, 827-845`; `h/svg_import.ts`, `h/svg_check.ts`, `h/trace.ts` | none | `ld/{svg_in,svg_check,trace}.rs`; `ui/design/import.rs` | DS-8, DS-6 (job runner) | `design_vector svg_`: an SVG with a script element imports its shapes only; tracing a two-color raster adds a "(traced)" layer | L |
| DS-11 | Still export: PNG, layer PNG, PSD, PSB, SVG | 076, 079, 140, 141, 173, 176-178 | `design_view.ts:200-210`; `design_export.ts:1-110, 139-158`; `design_tasks.ts:43-51, 197-230`; `h/png_stream.ts`, `h/psd.ts`, `h/svg_export.ts` | `POST /design/export` | `ld/export/{png,psd,svg}.rs`; `ui/design/export.rs` | DS-8, DS-6 | `design_export still_`: PNG export writes a file that decodes to the canvas pixels and posts the artifact; a second click during export is refused | M |
| DS-12 | Motion mode, timeline, ease editor | 025, 050, 051, 085, 135-139, 145-162 | `design_timeline.ts`; `design_pane.ts:205-212, 975-990, 1230-1305, 1640-1650`; `design_logic.ts:575-620`; `h/anim.ts` | none | `ld/anim.rs`; `ui/design/timeline.rs` | DS-4 | `design_timeline`: an auto-key move writes x and y keys at the playhead; dragging a key snaps to the frame grid; playback loops. Over 1,200 lines: split rows 159, 161, 162 into DS-12b | L |
| DS-13 | Animated export: GIF, APNG, animated SVG, HyperFrames | 072-075, 077, 078, 080, 142, 143, 174, 175, 183 | `design_export.ts:108-202`; `design_hyperframes.ts`; `h/gif.ts`, `h/apng.ts` | `POST /design/export`, `POST /hyperframes/render` | `ld/export/{gif,apng,svg_anim,hyperframes}.rs` | DS-11, DS-12 | `design_export anim_`: 2 s at 10 fps gives a GIF with 20 frames; over the cap shows "A GIF holds at most N frames"; HyperFrames shows the queued job id | L |
| DS-14 | Agent bridge: push state, pull ops, requests | 068-071, 132, 133, 166 | `design_pane.ts:395-402, 1567-1640`; `design_view.ts:365-381`; `h/doc.ts` (applyOps), `h/agent_view.ts` | `POST /design/state`, `GET /design/ops`, `POST /design/ops/ack` | `ld/ops.rs`; `ui/design/agents.rs` | DS-3 | `design_agents`: a pulled rename is one undo step with the "Agent edit" toast; ops for another document are ignored | M |
| DS-15 | DGX vision actions | 061-067, 122-131, 134, 182 | `design_view.ts:165-195`; `design_pane.ts:1305-1565, 1592-1632`; `design_png.ts`; `design_api.ts` | `POST /vision/<op>`, `GET /vision/job`, `GET /registry` | `ld/mask_png.rs`; `ui/design/dgx.rs` | DS-5, DS-14 | `design_dgx`: lockdown shows "Refused under CUI lockdown"; a Decompose reply builds the group "Decomposed (DGX)"; a malformed reply changes nothing | L |

### Creator Studio track

| Id | Title | Rows | TS sources | Engine routes | Rust files | Depends | Acceptance test | Size |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| AT-1 | Office attachment chips in chat | 205, 206, 428 | `desktop/ooxml_text.ts:57-260, 338-466`; `desktop/attachments.ts:34` | `POST /api/attachments` | `tests/chat_attach.rs` only | none | `chat_attach creator_`: docx, xlsx and pptx chips show the extracted preview; encrypted and ZIP-bomb files show the refusal | S |
| CR-1 | Studio overlay mounts with the Integrations list | 207-212, 214, 216, 315, 333-354 | `app.ts:8236-8335`; `creator_studio.ts:1-220, 315-316`; `desktop/creator_registry.ts:35-63, 654, 719-737` | `GET /registry`, `GET /api/build-info` | `ui/creator/{mod,integrations}.rs`, `ui/creator/PORTING.md`; `shell/mod.rs`, `shell/nav.rs` (build gate) | none | `creator_studio`: a three-group registry draws groups, badges and the CUI banner; a failed call shows the registry error; `creatorBuild: false` hides Creator and Design and makes no creator call | M |
| CR-2 | Probes and declare endpoint | 213, 215, 217-219, 314, 355-357, 361-372 | `creator_studio.ts:105-219`; `app.ts:9301-9311, 9353-9388, 9427-9473` | `POST /probe`, `POST /endpoint` | `ui/creator/{probe,endpoint}.rs` | CR-1 | `creator_probe`: Probe posts the provider id and repaints; lockdown disables it with "Probe refused"; endpoint save shows the engine's error text | M |
| CR-3 | Recent jobs and audio library | 220-226, 228-233, 316, 379-384, 386 | `creator_studio.ts:222-301`; `app.ts:9312-9329, 9389-9426` | `POST /jobs`, `POST /library` | `ui/creator/{jobs,library}.rs` | CR-1 | `creator_library`: Stop posts the cancel and the row reads "(stopping)"; a 4 star rating posts the patch; empty state text | M |
| CR-4 | Resources chip and flyout | 234-247, 373-377 | `creator_monitor.ts`; `app.ts:4640-4700` | `GET /resources`, `POST /target` | `ui/creator/monitor.rs` | CR-1 | `creator_monitor`: CPU 92% shows the pressure band; no GPU shows "--" and the warning; a failed call shows the telemetry error | M |
| CR-5 | Images tab: generate and artifact grid | 248-252, 255, 258 | `creator_images.ts:58-149`; `app.ts:8992-9016, 9097-9118, 9175-9192` | `GET /models`, `POST /image`, `GET /artifacts` | move `creator_images.rs` to `ui/creator/images.rs` | CR-1 | `creator_images`: Generate posts the form and the new artifact shows its decoded thumbnail; "no models discovered" when empty | M |
| CR-6 | Images tab: staging, sprite sheet, GIF, meme | 253, 254, 257 | `creator_images.ts:63-123`; `app.ts:9082-9300` | `POST /sheet`, `POST /gif`, `POST /artifact` | `ui/creator/{images,images_build}.rs` | CR-5, `ld/text.rs` from DS-9 | `creator_images build_`: two selected images post a sheet; a meme stores a PNG with the drawn text | M |
| CR-7 | Render tab (ComfyUI pipeline) | 259-264, 327-330 | `creator_pipeline.ts`; `app.ts:9017-9081` | `GET /models`, `POST /render` | `ui/creator/render.rs` | CR-1 | `creator_render`: no attesting probe disables Render with the gate text; two refused outputs show "none of them stored" | M |
| CR-8 | Video tab: Avatar | 265-269, 273, 413-415 | `creator_video.ts:1-127, 193-251, 288`; `app.ts:8337-8455, 8790-8802` | `GET /avatar/templates`, `POST /avatar/render`, `GET /avatar/job`, `POST /endpoint/import-mailbox` | move `creator_video.rs` to `ui/creator/video.rs` | CR-2 | `creator_video avatar_`: the gate lists the missing input; Render polls the job to done | M |
| CR-9 | Video tab: HyperFrames and OpenFilm | 270-272, 406-409, 411, 434, 435 | `creator_video.ts:128-189, 261-285`; `app.ts:8456-8552` | `POST /hyperframes/render`, `POST /openfilm/look`, `POST /openfilm/render`, `GET /openfilm/job` | `ui/creator/{video,video_film}.rs` | CR-8 | `creator_video film_`: an empty project directory shows the prompt text; a look reply with errors shows "Look found film errors." | M |
| CR-10 | Drift tab | 274-280, 282-284 | `creator_drift_view.ts` (minus 161-166); `app.ts:8577-8789` | `GET /drift/status`, `POST /drift/call`, `POST /drift/library` | `ui/creator/drift.rs` | CR-2 | `creator_drift`: not listening shows the enable steps; leaving the tab stops status calls; export shows "Rendering N%..." | M |
| CR-11 | CAD tab | 285-288, 416-418, 436 | `creator_cad.ts`; `app.ts:8803-8911` | `GET /cad/inspect`, `POST /cad/model`, `GET /cad/artifact` | `ui/creator/cad.rs` | CR-2, `ld/svg_in.rs` from DS-10 (preview) | `creator_cad`: Run without a result assignment shows the gate text; an inspect reply draws layers, extents and the preview | M |
| CR-12 | Editor tab: words timeline without playback | 303, 305-307, 322-326 | `creator_editor.ts`; `app.ts:9474-9537, 9608-9815` | `POST /editor/open`, `POST /align`, `POST /editor/save`, `GET /track` | `ui/creator/editor.rs` | CR-3 | `creator_editor`: shift-click selects "3 words selected"; Delete then Undo restores; Save posts the document | L |
| CR-13 | Mixer tab | 308-313, 423 | `creator_mixer.ts`; `app.ts:9816-9999` | `GET /mixer/tracks`, `POST /mixer/render` | `ui/creator/mixer.rs` | CR-3 | `creator_mixer`: mismatched formats show "cannot mix"; Render posts the graph and shows peak and clipping | L |
| CR-14 | Markup tab: open, view, draw | 289-296, 301, 302, 317-321 | `creator_markup.ts`; `creator_markup_view.ts:1-380, 477-485` | none | `ui/creator/markup/{mod,model,view}.rs` | CR-1, Q2 | `creator_markup`: a two-page PDF opens; a rectangle drawn on page 1 is still there after Next and back | L |
| CR-15 | Markup tab: Save PDF and XFDF | 297-300 | `creator_markup_view.ts:383-442`; `creator_markup_pdf.ts` | none | `ui/creator/markup/{pdf_out,xfdf}.rs` | CR-14 | `creator_markup save_`: the saved PDF reopens with standard annotations; XFDF round-trips every markup | M |
| CR-16 | Audio playback: Listen and editor Play | 227, 304, 385 | `app.ts:9330-9352, 9538-9607` | `GET /track` | `ui/creator/{library,editor}.rs` | CR-3, CR-12, `lucid-audio` playback | `creator_editor play_`: Play advances the clock and highlights the current word; a missing file shows the Electron text | S |

The two tracks share no file except the one-line Design tab in `ui/creator/mod.rs`, so DS-1 and CR-1 start together. After DS-3, the slices DS-4, DS-5, DS-8 and DS-14 run in parallel; after CR-1, so do CR-2 to CR-5 and CR-7. Only CR-1 edits shared shell files.

## Open questions for the lead

- Q1. A new `lucid-design` crate, with `vello_cpu` 0.4 as a direct dependency at the version already locked. Needed before DS-1. Fallback: `lucid-media::design`.
- Q2. A PDF crate for Markup (render pages, write annotations). Candidates from the draft: `hayro` with `lopdf`, or `pdfium-render`. Needed before CR-14 only.
- Q3. Serif text. Either bundle one OFL serif font (a few hundred KB) or map serif to the sans face and mark row 047 `partial`. Needed before DS-9.
- Q4. Binary saves go to Downloads with a toast. If a save-as dialog is wanted, `FileDialog` gains a bytes variant in `areas/mod.rs` and the lucid-app dialog backend before DS-11.

The draft's image codec question is closed: `image` is already a `lucid-ui` dependency. Its SVG crate question is closed for the editor by porting `svg_import.ts`; CR-11 reuses that importer for CAD previews and asks again only if a DXF preview uses SVG the importer refuses.
