# CREATOR uncaptured rows

## slice DESIGNA

# CREATOR DESIGNA (CREATOR-001..098): rows not captured

## Needs a file-upload step (harness gap): Open/Place/Import SVG are hidden <input type=file> elements, so CDP setFileInputFiles could feed them, but the harness has no upload step; OS drop and image clipboard have no step either. A raster layer comes only from these, so wand/trace/layer-from-mask rows sit here too
- CREATOR-009: Open image needs a file fed to [data-dsn-file]
- CREATOR-010: PSD refusal needs a .psd fed to [data-dsn-file]
- CREATOR-011: Place image needs a file fed to [data-dsn-place-file]
- CREATOR-012: Import SVG needs a file fed to [data-dsn-svg-file]
- CREATOR-013: drop of an OS file onto the stage; no drag-drop step kind
- CREATOR-014: Ctrl+V needs an image on the system clipboard; no clipboard step kind
- CREATOR-088: open/place decode errors need a non-image file fed to the file input
- CREATOR-089: .svg through Open image needs a file fed to the file input
- CREATOR-090: Place image needs a file fed to the file input
- CREATOR-091: SVG import with no document needs a file fed to the file input
- CREATOR-092: "Decoding" progress needs a large image opened through the file input
- CREATOR-044: New layer from mask needs a raster layer, which only Open/Place/drop/paste create (all file-input paths above)
- CREATOR-045: Trace to vector needs a raster layer (same reason)
- CREATOR-097: magic wand selection needs a raster layer (same reason); the no-raster error is captured in CREATOR-DESIGNA-IMAGE-ERRORS

## Needs drag step (harness gap): pointer drag, wheel or held key; step kinds are click/hover/type/key only and a click lands at the target center
- CREATOR-031: Space-hold or middle-button drag to pan
- CREATOR-032: wheel pan, Ctrl+wheel zoom, Shift+wheel brush size
- CREATOR-056: drag a layer row onto a sibling to reorder
- CREATOR-094: Move tool drag preview and its single undo step (needs a drag on a raster/vector layer)
- CREATOR-098: crop rectangle drag overlay; Crop options without a drag are captured in CREATOR-DESIGNA-CROP

## Needs hardware or a provider (DGX vision service)
- CREATOR-062: DGX Decompose needs the dgx-vision service; the refused section is in CREATOR-DESIGNA-DGX
- CREATOR-063: DGX Remove background needs the dgx-vision service
- CREATOR-064: DGX Refine mask needs the dgx-vision service
- CREATOR-065: DGX Label layers needs the dgx-vision service
- CREATOR-066: DGX Vectorize needs the dgx-vision service
- CREATOR-067: DGX Upscale needs the dgx-vision service

## Engine-only or needs an agent editing the design (nothing the QA scripted agent drives)
- CREATOR-068: doc state push to the engine, debounced; background, nothing on screen unless it fails
- CREATOR-069: agent op polling every 2 s; needs an agent that issues design ops
- CREATOR-070: "Agent edit" toast; needs an agent that issues design ops
- CREATOR-071: Agent requests panel; needs an agent requesting DGX pixel work
- CREATOR-077: export file names are download names; a headless download has nothing on screen beyond the status line (PNG name shown in CREATOR-DESIGNA-EXPORT-PNG)
- CREATOR-080: HyperFrames MP4 export queues a render job on the HyperFrames render service (needs the render provider)

## Needs content the UI cannot produce
- CREATOR-079: SVG export safety refusal needs a document whose SVG fails the engine safety check; shapes drawn in the UI always pass
- CREATOR-096: tile budget full needs a document past the tile budget, which needs large raster layers (file input)

## Needs a window resize
- CREATOR-087: canvas resize follows a window resize; the harness viewport is fixed at 1440x900


## slice DESIGNB

# CREATOR DESIGNB: rows not captured

## Needs a pointer drag; the harness has no drag step (harness gap)
- CREATOR-099: Apply crop needs a crop rectangle, which only a drag on the canvas defines (a click is a zero-size crop).
- CREATOR-100: Rectangle, Ellipse and Line draw only on drag; a click is the ignored tiny drag.
- CREATOR-101: Line and Freehand strokes are drawn by dragging.
- CREATOR-103: Freehand trail and fitted curve need a drag.
- CREATOR-109: "selectable but not movable" on a locked layer is shown by a failed drag.
- CREATOR-135: Motion Move with Auto-key writes x/y keys only during a canvas drag.
- CREATOR-156: Retiming a keyframe is a drag along the lane.

## Needs a raster layer, which only a native file picker (Open image, Place image) or the DGX service creates
- CREATOR-113: New layer from mask is disabled without a raster layer.
- CREATOR-114: Trace to vector is disabled without a raster layer.
- CREATOR-167: Image decode runs on a file from the Open image picker.
- CREATOR-169: Raster resample only runs when a raster layer exists (the doc resize itself is in CREATOR-DESIGNB-RESIZE).
- CREATOR-170: Raster trace task, as CREATOR-114.
- CREATOR-171: Magic wand works on the selected raster layer only.
- CREATOR-172: Apply mask to a raster layer.

## Needs the dgx-vision provider and hardware (not declared on the QA engine; buttons disabled, see CREATOR-DESIGNB-DGX)
- CREATOR-124: DGX job polling.
- CREATOR-125: DGX reply validation errors.
- CREATOR-126: Refine mask.
- CREATOR-127: Decompose.
- CREATOR-128: Remove background (also needs a raster layer).
- CREATOR-129: Upscale.
- CREATOR-130: Vectorize.
- CREATOR-131: Label layers.
- CREATOR-182: Mask PNGs sent to and returned from the vision service.

## Needs an agent that writes files through its tools (the scripted fake agent does not)
- CREATOR-203: Agent writes DESIGN.md and the engine emits design-available.

## Engine-only or background, nothing on screen
- CREATOR-132: Doc push with a 256 px thumbnail to the engine.
- CREATOR-166: Doc snapshot pushed to the engine.
- CREATOR-180: "The design worker failed." needs the worker to crash.
- CREATOR-202: DESIGN.md injected into each turn's prompt.

## Needs an environment the QA engine does not have
- CREATOR-168: "This environment has no 2D canvas." needs a browser without a 2D canvas.

## Needs real credentials and network
- CREATOR-199: Figma import needs a Figma personal access token and api.figma.com.
- CREATOR-201: Figma board exists only after a real import.

## Needs a native file picker to attach an Office file; the extraction itself is engine-only
- CREATOR-205: docx/xlsx/pptx text extraction.
- CREATOR-206: Office file refusal errors.
- CREATOR-428: xlsx text layout.

## State the QA engine does not reach
- CREATOR-123: the QA engine reports dgx-vision allowed (enclave posture), so the refusal-in-status path needs CUI lockdown on with a non-enclave endpoint; clicking a DGX op while allowed would call the vision service.

## Export section unreachable at 1440x900 (product layout defect, see report)
- CREATOR-140: export while playing needs the Export button, which sits below the window in Motion mode and cannot be scrolled into view.


## slice STUDIO

# CREATOR STUDIO slice: rows not captured

## needs a real provider or installed tool (ComfyUI, Blender, Unreal, HyperFrames, OpenFilm, DGX services); the QA engine has none and makes no provider calls
- CREATOR-253: staging inputs needs an artifact (ComfyUI generation) or a clipboard image paste the harness cannot drive
- CREATOR-255: artifact grid cards need generated artifacts (ComfyUI)
- CREATOR-256: artifact Preview needs a generated artifact (ComfyUI)
- CREATOR-257: artifact Use as input needs a generated artifact (ComfyUI)
- CREATOR-263: Render live progress needs a running ComfyUI render
- CREATOR-264: Render run report needs a finished ComfyUI render
- CREATOR-363: ComfyUI probe node list needs a ComfyUI install
- CREATOR-222: job Stop shows only on a running or queued job; every job the QA engine can start (probes) finishes before a click
- CREATOR-380: cancel needs a running job (see CREATOR-222)
- CREATOR-406: HyperFrames render needs HyperFrames installed; API route
- CREATOR-407: HyperFrames refusals surface on the Video pane (PANES slice); API route
- CREATOR-408: OpenFilm look needs OpenFilm installed; API route
- CREATOR-409: OpenFilm render needs OpenFilm installed; API route
- CREATOR-411: OpenFilm refusals surface on the Video pane (PANES slice); API route
- CREATOR-413: DGX avatar template list needs a DGX avatar host
- CREATOR-414: DGX avatar render needs a DGX avatar host
- CREATOR-415: DGX avatar job status needs a DGX avatar host
- CREATOR-416: DGX CAD inspect needs a DGX CAD host
- CREATOR-417: DGX CAD model run needs a DGX CAD host
- CREATOR-418: CAD artifact download needs a DGX CAD run

## needs hardware state the capture host cannot be put in
- CREATOR-237: admission refusal line needs CPU/GPU/memory held at 90% or more for 30 s
- CREATOR-377: job admission refusals need a loaded box (sustained 90% pressure or a VRAM shortfall)
- CREATOR-246: flyout 'telemetry is not answering' needs the telemetry sampler to fail

## engine-only behavior with nothing on screen (API, ledger, background, CLI)
- CREATOR-331: CLI launcher bun desktop/creator_dev.ts; the capture runs the same flavor through a preload instead
- CREATOR-332: Creator Mode guidance is appended to the agent prompt tail; nothing renders
- CREATOR-362: probe freshness windows (2 min / 15 min) are engine timing; not observable inside a 20 s take
- CREATOR-375: remote telemetry target is registered by POST /api/creator/target only; no control in the Resources flyout
- CREATOR-412: OpenFilm marker file and OPENFILM_HOME are filesystem side effects of an OpenFilm job

## needs a different engine or build (error states the UI cannot force)
- CREATOR-210: registry-unreadable error needs the registry call to fail
- CREATOR-212: empty-registry state needs a build with no providers
- CREATOR-315: 'posture unknown' chip needs an older engine that reports no CUI posture

## not attempted before the stop order: probe of a declared executable or DGX endpoint (the Connect buttons have to be scrolled into view; draft not written)
- CREATOR-366: Blender/Unreal executable probe ('<cmd> is not on disk.')
- CREATOR-370: HyperFrames/OpenFilm probe via --version
- CREATOR-372: DGX health probe of a declared endpoint


## slice PANES

# CREATOR, slice PANES: rows not captured

## Needs a real provider service (DGX avatar, DGX CAD, ComfyUI) to produce a result
- CREATOR-269: avatar job card and result player appear only after a dgx-avatar service accepts a render; the QA engine has no avatar service (the imported test endpoint is a dead loopback port, so Render stays gated on "Pick a template").
- CREATOR-286: CAD inspect result needs a file picked in the native file dialog and a live dgx-cad service to inspect it.
- CREATOR-327: Render progress "interrupted / stale percent" line needs a ComfyUI run in flight.
- CREATOR-328: Render refused-outputs list needs a ComfyUI run that returns outputs.
- CREATOR-329: Render media card needs a ComfyUI run that stores media.
- CREATOR-330: Render run empty lines need a finished ComfyUI run.

## Needs the CutWire Drift app running with agent access (not installed on the QA host)
- CREATOR-279: Drift activity polling is background engine traffic while the tab shows; nothing on screen changes without a live Drift.
- CREATOR-280: "Undo last agent batch" shows only when Drift's activity log has an undoable agent edit.
- CREATOR-283: "Save to library" and the result player show only after Drift finishes a real export.

## Needs a PDF opened through the native file picker (no file-input step kind in the harness)
- CREATOR-291: Text tool inline editor needs an open PDF page to click on.
- CREATOR-296: Delete button and Delete/Backspace need a selected markup on an open PDF.
- CREATOR-301: Markup status lines (Opened N pages, could not open, save/XFDF results) need an opened PDF.
- CREATOR-302: open document surviving a tab switch needs an opened PDF.
- CREATOR-318: text box commit on blur needs an open PDF page.
- CREATOR-320: blue dashed selection outline needs a markup on an open PDF.
- CREATOR-321: lazy pdf.js/pdf-lib load happens on first open or save; engine-side and offline, nothing on screen without a PDF.

## Needs a drag step (harness gap) as well as an open PDF
- CREATOR-295: Select tool drag-to-move a markup.
- CREATOR-319: a click under 2 pt draws nothing; drawing tools are drag gestures on an open PDF.

## Needs an engine fault (state route failing), not reachable from the UI
- CREATOR-322: "The editor could not read its state..." shows only when the editor state cannot be built.

## Partly covered: the entry films the row, one variant is missing
- CREATOR-272: OpenFilm status is filmed only as "No OpenFilm executable is declared"; "Look passed", "Look found film errors" and "render complete" need the openfilm program installed and a film folder.
- CREATOR-309: Add track is filmed with one 16 kHz mono WAV; the "cannot mix" option for a track in another format needs a second WAV with a different sample rate in the library (none in the repo; MIXER-ADD would need one generated and added in setup).
- CREATOR-326: word chips are derived only (dotted underline); the solid underline for words Whistle measured needs the Whistle model, which this capture blocks from downloading.


