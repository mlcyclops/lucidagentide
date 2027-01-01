# CREATOR uncaptured rows

Reason and what was tried, per row (from the slice ledgers).

## slice DESIGNA
CREATOR-009: waiting on harness step file-upload | tried: Open image only clicks hidden input[data-dsn-file] (design_pane.ts:1708); the tooltip (types, decode budget) is in OPEN open-tip
CREATOR-010: waiting on harness step file-upload (needs a .psd fed to [data-dsn-file]) | tried: PSD refusal text also appears in OPEN open-tip tooltip only
CREATOR-011: waiting on harness step file-upload ([data-dsn-place-file]) | tried: Place image button visible (disabled without doc) in OPEN
CREATOR-012: waiting on harness step file-upload ([data-dsn-svg-file]) | tried: no other route builds a doc from SVG text
CREATOR-013: waiting on harness step OS file-drop (the drag step moves the pointer only, no DataTransfer files); unlock: a file-drop step (CDP Input.dispatchDragEvent with files) | tried: drag step
CREATOR-014: waiting on harness step clipboard (paste listener reads clipboardData.files, design_pane.ts:1903); unlock: a paste-file step that dispatches a paste event with an image file | tried: key Control+v has an empty clipboard
CREATOR-018: NEWDOC (0 MB readout). Over-budget status part: UNCAPTURED, needs one step bigger than the byte cap, only raster-sized patches get there (file upload)
CREATOR-031: PAN (part, new: key_down Space + drag). Middle-button half: UNCAPTURED harness defect, the drag step has no button option (always left); unlock: a `button` field on drag
CREATOR-032: waiting on harness step wheel; unlock: a `wheel` step kind (target, at, dx/dy, modifiers via key_down) | tried: scroll dy only sets scrollTop and fires no WheelEvent; onWheel (design_pane.ts:1203) needs deltaY with ctrl/shift
CREATOR-041: IMAGE-ERRORS main (wand error); SHORTCUTS w (Tolerance, Contiguous). Other wand errors: UNCAPTURED, need a raster layer (file upload)
CREATOR-044: waiting on harness step file-upload | tried: needs a raster layer; rasters come only from Open/Place/drop/paste/DGX Decompose; a New doc background is a doc color, not a layer (harness/creator/design/doc.ts:430). Disabled button visible in NEWDOC
CREATOR-045: waiting on harness step file-upload (same raster need) | tried: as 044; disabled button visible in NEWDOC
CREATOR-049: SELECT-DELETE; LAYER-ROWS. Max-shapes error: UNCAPTURED, 20000 shapes per layer is not reachable by hand
CREATOR-053: LAYER-PROPS (user chip). "model:" chip: UNCAPTURED hardware (DGX Label layers)
CREATOR-062: hardware: dgx-vision service | tried: QA verdict reads "allowed (enclave)" and Decompose is enabled with a doc, but a click only reaches a dead endpoint
CREATOR-063: hardware: dgx-vision service (also needs a raster layer)
CREATOR-064: hardware: dgx-vision service (button needs a mask; HINT/BRUSH-TRACE make one)
CREATOR-065: hardware: dgx-vision service
CREATOR-066: hardware: dgx-vision service (also raster)
CREATOR-067: hardware: dgx-vision service; the max-side pre-check runs only with a raster layer selected (design_pane.ts:1495-1502), so file upload too
CREATOR-068: nothing on screen | tried: debounced POST /api/creator/design/state; the error line shows only on refusal; navigate to the route has no UI token (401)
CREATOR-077: EXPORT-PNG (stem.png in status); other names in CREATOR-DESIGNB-EXPORT-GIF/APNG/PSD/LAYERS statuses (DESIGNB). Auto-PSB over 30000 px: UNCAPTURED, a 30001 x 8000 doc is allowed but encoding it needs about 1 GB in the capture browser (RAM gate)
CREATOR-079: nothing reachable on screen | tried: design_export.ts:93 refusal fires only when the engine safety check fails; the renderer builds SVG from escaped shapes and sanitized imports, so a UI-made doc always passes
CREATOR-087: waiting on harness step window-resize (viewport fixed 1440x900); unlock: a viewport-resize step (page.setViewport mid-walk) | tried: the Motion timeline shrinks the stage (MODES motion) but nothing distinguishes the ResizeObserver redraw on screen
CREATOR-088: waiting on harness step file-upload (non-image fed to the input)
CREATOR-089: waiting on harness step file-upload (.svg via [data-dsn-file])
CREATOR-090: waiting on harness step file-upload
CREATOR-091: waiting on harness step file-upload
CREATOR-092: waiting on harness step file-upload (large image)
CREATOR-096: content needs over 1.6 GB of tiles (limits.ts defaultTileBudgetBytes) | tried: brush masks only, would need several fully painted 268M-px masks, past the host RAM gate; rasters need file upload
CREATOR-097: waiting on harness step file-upload (wand needs a raster) | tried: no-raster error is in IMAGE-ERRORS
## slice DESIGNB
CREATOR-100: CREATOR-DESIGNB-SHAPES (tiny drag ignored shown). Live drag preview outline UNCAPTURED: harness `drag` presses and releases in one step, no still mid-drag (harness gap: no pointer-hold step)
CREATOR-103: CREATOR-DESIGNB-FREEHAND still ink + main (smooth). Trail preview while drawing UNCAPTURED, same harness gap as 100
CREATOR-112: CREATOR-DESIGNB-RESIZE (Keep aspect, Resize). Lanczos cancel and "Layer pixels would exceed" UNCAPTURED: need a raster layer | tried: rasters come only from Open/Place image, drop, paste or DGX (design_pane.ts 584, 595, 1440)
CREATOR-113: waiting on harness step file-upload: no file-upload step (harness defect): button disabled without a raster layer, raster only from Open/Place image file inputs, drop or paste | tried: layerFromMask needs raster; DGX decompose needs provider
CREATOR-114: same as 113 (Trace to vector disabled while !hasRaster)
CREATOR-122: CREATOR-DESIGNB-DGX (allowed-enclave line). The three failure lines UNCAPTURED: need an engine without dgx-vision or without the Creator registry | tried: QA engine declares dgx-vision
CREATOR-123: state the QA engine does not reach: endpoint is enclave so allowed under CUI lockdown; refused DGX buttons are disabled, so the reason reaches the status line only from an agent request's Allow | tried: dgxHtml dis(), requireDgx callers
CREATOR-124: needs dgx-vision provider and hardware
CREATOR-125: needs dgx-vision replies
CREATOR-126: needs dgx-vision (Refine disabled without allowed provider)
CREATOR-127: needs dgx-vision
CREATOR-128: waiting on harness step file-upload: needs dgx-vision and a raster layer (no file-upload step)
CREATOR-129: needs dgx-vision and a raster layer
CREATOR-130: needs dgx-vision and a raster layer
CREATOR-131: needs dgx-vision
CREATOR-132: engine-only, nothing on screen (state push with thumbnail)
CREATOR-133: ops arrive only via POST /api/creator/design/ops with the agent token; the scripted fake agent replays canned events and posts nothing; navigate is GET only | tried: fake_acp_agent script steps, dev.ts 5512
CREATOR-134: same as 133 (no request, no Allow button). Existing entry CREATOR-DESIGNB-AGENT-OPS clicks Allow that never appears: drop it
CREATOR-166: engine-only (snapshot push)
CREATOR-167: waiting on harness step file-upload: no file-upload step (harness defect): decode runs on a picked or dropped file
CREATOR-168: needs a browser without 2D canvas
CREATOR-169: waiting on harness step file-upload: no raster layer (no file-upload step); doc resize itself is RESIZE
CREATOR-170: as 114
CREATOR-171: waiting on harness step file-upload: wand needs a raster layer (no file-upload step)
CREATOR-172: as 113
CREATOR-180: needs the design worker to crash
CREATOR-182: needs dgx-vision mask round trip
CREATOR-199: real Figma token and api.figma.com
CREATOR-201: board exists only after a real Figma import
CREATOR-202: engine-only (prompt injection of DESIGN.md)
CREATOR-203: scripted fake agent writes no files, so no design-available event | tried: fleet_demo scripts (read/write steps are canned)
CREATOR-205: waiting on harness step file-upload: no file-upload step (harness defect) to attach an Office file; extraction is engine-side
CREATOR-206: as 205, plus malformed fixtures
CREATOR-428: as 205
## slice STUDIO
CREATOR-210: engine fault: needs GET /api/creator/registry to fail | tried: renderCreatorStudio shows it only when bridge.creatorStudio() returns null; no UI path breaks the route
CREATOR-212: different build: registry with zero providers | tried: CREATOR_INTEGRATIONS is a fixed 21-entry list in desktop/creator_registry.ts
CREATOR-222: product defect P1: no Creator job row ever renders, so Stop is unreachable | tried: registry payload (dev.ts creatorRegistryData) has no jobs; renderer never GETs /api/creator/jobs; Video pane reads the same empty studio.jobs; a long probe (TEST-NET endpoint) would give a running job but nothing lists it
CREATOR-237: hardware state: CPU/GPU/memory held at 90% for 30 s on the capture host | tried: pressureRailHtml shows the line only when admission.ok is false
CREATOR-246: engine fault: GET /api/creator/resources must fail | tried: creatorFlyoutHtml(null) is the only path
CREATOR-253: waiting on harness step clipboard-paste: STUDIO-IMAGES-ARTIFACT staged (Use as input path); paste path UNCAPTURED, harness has no clipboard step
CREATOR-263: real provider: Render stays disabled until a ComfyUI probe attests the kind | tried: creator_pipeline gate; no local stand-in answers /object_info with output nodes
CREATOR-264: real provider: run report needs a finished ComfyUI run | tried: same as 263
CREATOR-315: different engine: an engine that omits the CUI verdict | tried: current engine always sends cui per provider
CREATOR-331: CLI launcher: `bun desktop/creator_dev.ts`; captures load the same flavor by preload | tried: nothing on screen
CREATOR-332: engine only: guidance text goes into the agent prompt tail | tried: nothing renders it
CREATOR-362: engine timing: fresh/stale/expired at 2 and 15 min | tried: probe line shows only the age; expiry needs a 15 min wait
CREATOR-375: no UI: only POST /api/creator/target | tried: bridge.creatorTarget exists, no renderer caller
CREATOR-377: hardware state: sustained 90% pressure or a VRAM shortfall | tried: same as 237
CREATOR-380: product defect P1: Stop never shows, so cancel cannot be clicked | tried: see 222
CREATOR-406: real tool: render needs the hyperframes CLI, Chromium and FFmpeg | tried: the refusal side is in VIDEO-REFUSALS
CREATOR-408: real tool: needs the openfilm CLI and a film.html | tried: refusals only
CREATOR-409: real tool: as 408
CREATOR-412: engine only: marker file and OPENFILM_HOME are filesystem effects of a real OpenFilm job
CREATOR-413: real provider: DGX avatar host | tried: a closed-port endpoint gives only an error (PANES-VIDEO-ENDPOINT)
CREATOR-414, CREATOR-415: UNCAPTURED real provider: DGX avatar host
CREATOR-416..CREATOR-418: UNCAPTURED real provider: DGX CAD host (inspect also needs the native file picker)
## slice PANES
CREATOR-269: real provider (dgx-avatar service) | tried: endpoint preload imports an endpoint at a dead port; Render stays gated on "Pick a template" because the template list comes from the service; no other route creates a job
CREATOR-272: VIDEO-OPENFILM (only "No OpenFilm executable is declared"); "Look passed", "Look found film errors", "render complete" UNCAPTURED real provider (openfilm program) | tried: declaring /usr/bin/false as the executable gets past the executable check, but preflight then needs a film.html folder and none exists in the repo or on the host, and a real verdict needs the openfilm CLI
CREATOR-279: nothing on screen (background poll) | tried: the poll changes the feed only when Drift answers
CREATOR-280: real provider (live Drift with an undoable agent edit) | tried: refused pane calls add no feed entry (dev.ts drift/call returns before the activity push unless the lockdown policy refuses the op)
CREATOR-283: real provider (Drift finishing an export) | tried: Export with a declared endpoint is refused before any job ("No Drift token")
CREATOR-286: waiting on harness step file-upload (no file-upload step for the hidden file input) and real provider (dgx-cad) | tried: Open file is a native picker only; no agent op or route opens a drawing
CREATOR-291: waiting on harness step file-upload (no file-upload step; a PDF opens only through the `data-cmk-file` input) | tried: no drop, paste, library or agent path opens a PDF in Markup (creator_markup_view.ts onChange is the only caller of openPdf)
CREATOR-295: waiting on harness step file-upload (no file-upload step); the drag step itself now exists | tried: as CREATOR-291
CREATOR-296: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291
CREATOR-301: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291
CREATOR-302: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291
CREATOR-305: EDITOR-OPEN, EDITOR-EDIT (chips, select, span); drag to retime UNCAPTURED harness defect (the drag step sends mouse events; the chip move is an HTML5 dragstart/drop, which CDP mouse input does not start without Input.setInterceptDrags) | tried: the drag step with `at`/`to` inside the chip strip
CREATOR-318: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291
CREATOR-319: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291; drawing is a drag on the page canvas, which the drag step could now do once a PDF is open
CREATOR-320: waiting on harness step file-upload (no file-upload step) | tried: as CREATOR-291
CREATOR-321: nothing on screen (lazy load of pdf.js/pdf-lib) | tried: happens only on open/save of a PDF
CREATOR-322: engine fault, not reachable from the UI | tried: the message shows only when the editor view cannot be built from the engine's answer
CREATOR-326: EDITOR-OPEN (derived dotted chips), EDITOR-SEEK (current word lit after a seek); measured solid underline UNCAPTURED real provider (Whistle model download, which the capture blocks to stay off the network) | tried: no fixture holds a measured document
CREATOR-327: real provider (ComfyUI run in flight) | tried: Render tab Run needs a probed ComfyUI
CREATOR-328: real provider (ComfyUI outputs) | tried: as CREATOR-327
CREATOR-329: real provider (ComfyUI media) | tried: as CREATOR-327
CREATOR-330: real provider (finished ComfyUI run) | tried: as CREATOR-327
CREATOR-286 carries two reasons).
CREATOR-305)
CREATOR-415: real provider: DGX avatar host (not on the QA engine) | tried: ledger PANES
CREATOR-417: real provider: DGX CAD host | tried: ledger PANES
CREATOR-418: real provider: DGX CAD host; inspect also needs the native file picker | tried: ledger PANES
