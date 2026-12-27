# CREATOR ledger, slice DESIGNB (CREATOR-099..206, 424, 425, 428)

Part manifest: `CREATOR.part-DESIGNB.manifest.json` (23 entries, validate ok). New: PEN-CURVE, SHAPES, FREEHAND, LOCKED, CROP, LAYERS-GROUP, AUTOKEY, TL-RETIME, EXPORT-PLAYING. Fixed (replace at merge): CANVAS, PEN, SELECT-NODES, TEXT, SHORTCUTS, LAYERS-ACTIONS, PAINT, BRUSH-HINT, HINT-ROW, HINT-DISCARD, TL-KEYS, TL-CUBIC, TL-PLAY, EXPORT-GIF. Unchanged from the main manifest: LAYERS-PROPS, DGX, RESIZE, TL-OVERVIEW, TL-SETTINGS, TL-DELETE-KEY, EXPORT-APNG, EXPORT-PNG, EXPORT-PSD, EXPORT-LAYERS, EXPORT-HYPERFRAMES. To drop: AGENT-OPS (see 133/134).

Fixed and new entries draw the triangle with `click ... at` on the canvas (A 0.40,0.65 / B 0.60,0.65 / C 0.60,0.45) instead of clicking the centers of `.dsn-body` and `.dsn-pane`; the unchanged entries still use that selector hack, which the native backend cannot replay.

## (a) Inventory rows

- CREATOR-099: CREATOR-DESIGNB-CROP (still rect + main). Crop-rule error text not forced | tried: cropDoc error needs a degenerate rect the drag cannot make
- CREATOR-100: CREATOR-DESIGNB-SHAPES (tiny drag ignored shown). Live drag preview outline UNCAPTURED: harness `drag` presses and releases in one step, no still mid-drag (harness gap: no pointer-hold step)
- CREATOR-101: CREATOR-DESIGNB-SHAPES (line in fill color, stroke none); CREATOR-DESIGNB-FREEHAND
- CREATOR-102: CREATOR-DESIGNB-PEN, CREATOR-DESIGNB-SHAPES still rect
- CREATOR-103: CREATOR-DESIGNB-FREEHAND still ink + main (smooth). Trail preview while drawing UNCAPTURED, same harness gap as 100
- CREATOR-104: CREATOR-DESIGNB-PEN still open + main (corners, close); CREATOR-DESIGNB-PEN-CURVE still handles + main (drag handles, open path stroke only)
- CREATOR-105: CREATOR-DESIGNB-TEXT still enter + main (click-away commit, empty dropped)
- CREATOR-106: CREATOR-DESIGNB-SELECT-NODES still selected, still moved
- CREATOR-107: CREATOR-DESIGNB-SELECT-NODES still selected
- CREATOR-108: CREATOR-DESIGNB-SELECT-NODES main (node drag)
- CREATOR-109: CREATOR-DESIGNB-LOCKED still locked + main
- CREATOR-110: CREATOR-DESIGNB-BRUSH-HINT still ring
- CREATOR-111: CREATOR-DESIGNB-PAINT still width + main
- CREATOR-112: CREATOR-DESIGNB-RESIZE (Keep aspect, Resize). Lanczos cancel and "Layer pixels would exceed" UNCAPTURED: need a raster layer | tried: rasters come only from Open/Place image, drop, paste or DGX (design_pane.ts 584, 595, 1440)
- CREATOR-113: UNCAPTURED no file-upload step (harness defect): button disabled without a raster layer, raster only from Open/Place image file inputs, drop or paste | tried: layerFromMask needs raster; DGX decompose needs provider
- CREATOR-114: UNCAPTURED same as 113 (Trace to vector disabled while !hasRaster)
- CREATOR-115: CREATOR-DESIGNB-BRUSH-HINT still refused + main (intent select visible in form)
- CREATOR-116: CREATOR-DESIGNB-HINT-DISCARD still traced + main
- CREATOR-117: CREATOR-DESIGNB-HINT-ROW still shown
- CREATOR-118: CREATOR-DESIGNB-HINT-ROW main
- CREATOR-119: CREATOR-DESIGNB-LAYERS-ACTIONS (Hide, Show, Lock, Unlock, Down, Up, Delete); CREATOR-DESIGNB-LAYERS-GROUP (Group, Ungroup via Ctrl+click with key_down)
- CREATOR-120: CREATOR-DESIGNB-LAYERS-PROPS
- CREATOR-121: CREATOR-DESIGNB-LAYERS-ACTIONS still two
- CREATOR-122: CREATOR-DESIGNB-DGX (allowed-enclave line). The three failure lines UNCAPTURED: need an engine without dgx-vision or without the Creator registry | tried: QA engine declares dgx-vision
- CREATOR-123: UNCAPTURED state the QA engine does not reach: endpoint is enclave so allowed under CUI lockdown; refused DGX buttons are disabled, so the reason reaches the status line only from an agent request's Allow | tried: dgxHtml dis(), requireDgx callers
- CREATOR-124: UNCAPTURED needs dgx-vision provider and hardware
- CREATOR-125: UNCAPTURED needs dgx-vision replies
- CREATOR-126: UNCAPTURED needs dgx-vision (Refine disabled without allowed provider)
- CREATOR-127: UNCAPTURED needs dgx-vision
- CREATOR-128: UNCAPTURED needs dgx-vision and a raster layer (no file-upload step)
- CREATOR-129: UNCAPTURED needs dgx-vision and a raster layer
- CREATOR-130: UNCAPTURED needs dgx-vision and a raster layer
- CREATOR-131: UNCAPTURED needs dgx-vision
- CREATOR-132: UNCAPTURED engine-only, nothing on screen (state push with thumbnail)
- CREATOR-133: UNCAPTURED ops arrive only via POST /api/creator/design/ops with the agent token; the scripted fake agent replays canned events and posts nothing; navigate is GET only | tried: fake_acp_agent script steps, dev.ts 5512
- CREATOR-134: UNCAPTURED same as 133 (no request, no Allow button). Existing entry CREATOR-DESIGNB-AGENT-OPS clicks Allow that never appears: drop it
- CREATOR-135: CREATOR-DESIGNB-AUTOKEY main
- CREATOR-136: CREATOR-DESIGNB-TL-PLAY; CREATOR-DESIGNB-AUTOKEY (ruler sets time); CREATOR-DESIGNB-TL-OVERVIEW
- CREATOR-137: CREATOR-DESIGNB-TL-KEYS, CREATOR-DESIGNB-TL-RETIME, CREATOR-DESIGNB-TL-CUBIC, CREATOR-DESIGNB-TL-DELETE-KEY
- CREATOR-138: CREATOR-DESIGNB-TL-SETTINGS
- CREATOR-139: CREATOR-DESIGNB-TL-PLAY (play, snapped stop). Restart-from-0 at end not stilled
- CREATOR-140: CREATOR-DESIGNB-EXPORT-PLAYING still playing + main. Wave 1 called Export unreachable in Motion mode; reveal walks both scrollers (.dsn-side, then .set-body), so it should land. Unverified until run
- CREATOR-141: CREATOR-DESIGNB-EXPORT-GIF still busy + main (second click optional; timing-dependent)
- CREATOR-142: CREATOR-DESIGNB-EXPORT-LAYERS (one layer, "layer 1 / 1" flashes)
- CREATOR-143: CREATOR-DESIGNB-EXPORT-HYPERFRAMES (QA engine likely shows the renderer-did-not-start error)
- CREATOR-144: CREATOR-DESIGNB-SHORTCUTS still r, still pen-open + main. "Ignored when a field is focused" not shown
- CREATOR-145..149: CREATOR-DESIGNB-TL-OVERVIEW; 149 also TL-PLAY, AUTOKEY still scrubbed
- CREATOR-150: CREATOR-DESIGNB-TL-OVERVIEW (click); CREATOR-DESIGNB-AUTOKEY still scrubbed (drag)
- CREATOR-151..153: CREATOR-DESIGNB-TL-OVERVIEW; 151 also TL-PLAY
- CREATOR-154: CREATOR-DESIGNB-TL-KEYS
- CREATOR-155: CREATOR-DESIGNB-TL-KEYS still tooltip
- CREATOR-156: CREATOR-DESIGNB-TL-RETIME
- CREATOR-157, 158, 161: CREATOR-DESIGNB-TL-KEYS
- CREATOR-159: CREATOR-DESIGNB-TL-CUBIC still editor
- CREATOR-160: CREATOR-DESIGNB-TL-DELETE-KEY
- CREATOR-162: CREATOR-DESIGNB-TL-CUBIC main
- CREATOR-163: CREATOR-DESIGNB-CANVAS, CREATOR-DESIGNB-PEN (rotated-layer preview fallback not shown: no rotate control in the UI)
- CREATOR-164: CREATOR-DESIGNB-BRUSH-HINT still traced; CREATOR-DESIGNB-HINT-ROW still shown
- CREATOR-165: CREATOR-DESIGNB-LAYERS-ACTIONS
- CREATOR-166: UNCAPTURED engine-only (snapshot push)
- CREATOR-167: UNCAPTURED no file-upload step (harness defect): decode runs on a picked or dropped file
- CREATOR-168: UNCAPTURED needs a browser without 2D canvas
- CREATOR-169: UNCAPTURED no raster layer (no file-upload step); doc resize itself is RESIZE
- CREATOR-170: UNCAPTURED as 114
- CREATOR-171: UNCAPTURED wand needs a raster layer (no file-upload step)
- CREATOR-172: UNCAPTURED as 113
- CREATOR-173: CREATOR-DESIGNB-EXPORT-GIF (flatten per frame, background work)
- CREATOR-174: CREATOR-DESIGNB-EXPORT-GIF still options
- CREATOR-175: CREATOR-DESIGNB-EXPORT-APNG
- CREATOR-176: CREATOR-DESIGNB-EXPORT-PNG
- CREATOR-177: CREATOR-DESIGNB-EXPORT-PSD
- CREATOR-178: CREATOR-DESIGNB-EXPORT-LAYERS ("no pixels" error not forced)
- CREATOR-179: CREATOR-DESIGNB-EXPORT-GIF still busy (worker fallback not forced)
- CREATOR-180: UNCAPTURED needs the design worker to crash
- CREATOR-182: UNCAPTURED needs dgx-vision mask round trip
- CREATOR-183: CREATOR-DESIGNB-EXPORT-HYPERFRAMES
- CREATOR-199: UNCAPTURED real Figma token and api.figma.com
- CREATOR-201: UNCAPTURED board exists only after a real Figma import
- CREATOR-202: UNCAPTURED engine-only (prompt injection of DESIGN.md)
- CREATOR-203: UNCAPTURED scripted fake agent writes no files, so no design-available event | tried: fleet_demo scripts (read/write steps are canned)
- CREATOR-205: UNCAPTURED no file-upload step (harness defect) to attach an Office file; extraction is engine-side
- CREATOR-206: UNCAPTURED as 205, plus malformed fixtures
- CREATOR-424: CREATOR-DESIGNB-CANVAS main, still zoom-100, still white-bg
- CREATOR-425: CREATOR-DESIGNB-CANVAS (zoom out). Nearest-neighbor preview on a large doc is not visibly distinct in a still
- CREATOR-428: UNCAPTURED as 205

## (b) app.ts rows

- APPB-280 (Studio widens for Design): CREATOR-DESIGNB-CANVAS (every Design still shows the wide Studio)
- Visible on every DESIGNB still but owned elsewhere: APPB-278 and APPD-235 (Studio tab strip, CREATOR-DESIGNA-OPEN), APPB-279 (CUI lockdown banner, STUDIO slice)
- Other areas: APPB-301..308, 328, APPD-253 (Drift tab: STUDIO/PANES); APPB-365, 370, 371, 376, 384, APPD-262 (Editor/Mixer: STUDIO); APPC-095..103 (Preview markup: PANES); APPB-291, 347, 348, APPD-255, 293 (Studio panes: STUDIO). No app.ts row covers the Design pane internals.

## (c) Old stills (/home/alex/laparity-captures/CREATOR/DESIGNB/parity/evidence)

- CANVAS: good (one zoom level only; fix adds zoom-100 and white-bg stills)
- PEN: good
- SELECT-NODES: good (Select state itself not stilled; fix adds selected and moved)
- PAINT: retake. Taken from an older walk (caption differs from the manifest); fill none and stroke none both checked, so the triangle is invisible and only the selection box shows
- TEXT: retake. Text 200 at the canvas center runs off the right edge ("Hello Lucic")
- SHORTCUTS: good
- LAYERS-ACTIONS: retake. End state is one plain row; no action's effect is visible
- LAYERS-PROPS: good
- BRUSH-HINT: retake. Hint creation shown, but the ring and the empty-label refusal the caption claims are not
- HINT-ROW: retake. Only the after-Delete state; Show never stilled
- HINT-DISCARD: retake. Dab and hint form still present, contradicting the caption (Discard did not land)
- DGX: good
- RESIZE: good
- TL-OVERVIEW: good
- TL-KEYS: retake. Key editor below the window; only "X @ 1.500 s" visible
- `.work/raw/*-raw.png`: unannotated copies of the same 13 shots, not evidence; not judged separately
- No stills exist for TL-CUBIC, TL-PLAY, TL-SETTINGS, TL-DELETE-KEY, EXPORT-*, AGENT-OPS (never captured)
