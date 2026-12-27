# CREATOR ledger, slice DESIGNA (CREATOR-001..098)

Entry ids are `CREATOR-DESIGNA-*` (prefix dropped below). "part" = new or fixed in CREATOR.part-DESIGNA.manifest.json. A still name after the entry id is an extra still of that walk.

## (a) Inventory rows

- CREATOR-001: OPEN
- CREATOR-002: OPEN (main still; the old still had the Open image tooltip over the banner, fixed)
- CREATOR-003: OPEN
- CREATOR-004: TAB-SWITCH
- CREATOR-005: NEWDOC; NEWDOC-CANCEL form
- CREATOR-006: OPEN (defaults 1920 x 1080); NEWDOC (1280 x 720 typed)
- CREATOR-007: NEWDOC (White picked)
- CREATOR-008: NEWDOC (Create, status "New 1280 x 720 document."); NEWDOC-CANCEL form (Cancel only with a doc open)
- CREATOR-009: UNCAPTURED harness defect: no file-upload step | tried: Open image only clicks hidden input[data-dsn-file] (design_pane.ts:1708); the tooltip (types, decode budget) is in OPEN open-tip
- CREATOR-010: UNCAPTURED harness defect: no file-upload step (needs a .psd fed to [data-dsn-file]) | tried: PSD refusal text also appears in OPEN open-tip tooltip only
- CREATOR-011: UNCAPTURED harness defect: no file-upload step ([data-dsn-place-file]) | tried: Place image button visible (disabled without doc) in OPEN
- CREATOR-012: UNCAPTURED harness defect: no file-upload step ([data-dsn-svg-file]) | tried: no other route builds a doc from SVG text
- CREATOR-013: UNCAPTURED harness defect: no OS file-drop step (the drag step moves the pointer only, no DataTransfer files); unlock: a file-drop step (CDP Input.dispatchDragEvent with files) | tried: drag step
- CREATOR-014: UNCAPTURED harness defect: no clipboard step (paste listener reads clipboardData.files, design_pane.ts:1903); unlock: a paste-file step that dispatches a paste event with an image file | tried: key Control+v has an empty clipboard
- CREATOR-015: NEWDOC (name, 1280 x 720, worker chip); OPEN ("No document")
- CREATOR-016: MODES vector, motion, main
- CREATOR-017: BRUSH-TRACE undo-tip; MOVE-DRAG; BRUSH-ERASE; PEN-ENTER
- CREATOR-018: NEWDOC (0 MB readout). Over-budget status part: UNCAPTURED, needs one step bigger than the byte cap, only raster-sized patches get there (file upload)
- CREATOR-019: ZOOM zoomed-in, actual-size, main
- CREATOR-020: NEWDOC; BRUSH-TRACE; IMAGE-ERRORS (error tone)
- CREATOR-021: PROGRESS refused (part, new: Export stays clickable as "Export (busy)", design_view.ts:209)
- CREATOR-022: PROGRESS busy (part, new); EXPORT-PNG
- CREATOR-023: IMAGE-TOOLTIPS move, brush, eraser, wand, main (Crop)
- CREATOR-024: VECTOR-TOOLTIPS select..text, main (Nodes)
- CREATOR-025: MODES motion; MOTION
- CREATOR-026: SHORTCUTS w, c, p, n, main
- CREATOR-027: BRUSH-TRACE (Ctrl+Shift+Z, Ctrl+Z, Ctrl+Y)
- CREATOR-028: BRUSH-OPTIONS
- CREATOR-029: PEN-ENTER (part, new: Enter); PEN anchor + main (Esc); TEXT-ESC
- CREATOR-030: SELECT-DELETE selected, main
- CREATOR-031: PAN (part, new: key_down Space + drag). Middle-button half: UNCAPTURED harness defect, the drag step has no button option (always left); unlock: a `button` field on drag
- CREATOR-032: UNCAPTURED harness defect: no wheel step; unlock: a `wheel` step kind (target, at, dx/dy, modifiers via key_down) | tried: scroll dy only sets scrollTop and fires no WheelEvent; onWheel (design_pane.ts:1203) needs deltaY with ctrl/shift
- CREATOR-033: TEXT (Enter commits); TEXT-ESC typing, main
- CREATOR-034: BRUSH-OPTIONS (ring cursor); BRUSH-TRACE stroke (tint)
- CREATOR-035: BRUSH-OPTIONS
- CREATOR-036: BRUSH-OPTIONS
- CREATOR-037: BRUSH-OPTIONS; BRUSH-ERASE alt-subtract (part, new)
- CREATOR-038: BRUSH-OPTIONS
- CREATOR-039: BRUSH-OPTIONS
- CREATOR-040: HINT (New mask); BRUSH-TRACE stroke (Clear mask enabled)
- CREATOR-041: IMAGE-ERRORS main (wand error); SHORTCUTS w (Tolerance, Contiguous). Other wand errors: UNCAPTURED, need a raster layer (file upload)
- CREATOR-042: CROP; CROP-DRAG (part, new)
- CREATOR-043: RESIZE resized, main
- CREATOR-044: UNCAPTURED harness defect: no file-upload step | tried: needs a raster layer; rasters come only from Open/Place/drop/paste/DGX Decompose; a New doc background is a doc color, not a layer (harness/creator/design/doc.ts:430). Disabled button visible in NEWDOC
- CREATOR-045: UNCAPTURED harness defect: no file-upload step (same raster need) | tried: as 044; disabled button visible in NEWDOC
- CREATOR-046: MODES vector; TEXT
- CREATOR-047: MODES vector
- CREATOR-048: MODES vector
- CREATOR-049: SELECT-DELETE; LAYER-ROWS. Max-shapes error: UNCAPTURED, 20000 shapes per layer is not reachable by hand
- CREATOR-050: MOTION; MODES motion
- CREATOR-051: MOTION
- CREATOR-052: LAYER-ROWS; MODES ("No layers yet.")
- CREATOR-053: LAYER-PROPS (user chip). "model:" chip: UNCAPTURED hardware (DGX Label layers)
- CREATOR-054: LAYER-ROWS
- CREATOR-055: LAYER-ROWS (click); LAYER-GROUP multi (part, new: key_down Control + click)
- CREATOR-056: LAYER-REORDER (part, new). Unverified: rows use HTML5 drag and drop; whether CDP mouse down/move/up starts a native drag in headless Chromium is not proven. If the still shows the old order, it is a harness defect (drag step does not drive HTML5 DnD)
- CREATOR-057: LAYER-PROPS
- CREATOR-058: LAYER-ROWS (Up, Down); LAYER-PROPS (Delete); LAYER-GROUP multi, grouped, main (Group N, Ungroup)
- CREATOR-059: HINT; BRUSH-TRACE stroke (form opens)
- CREATOR-060: HINT
- CREATOR-061: DGX; OPEN
- CREATOR-062: UNCAPTURED hardware: dgx-vision service | tried: QA verdict reads "allowed (enclave)" and Decompose is enabled with a doc, but a click only reaches a dead endpoint
- CREATOR-063: UNCAPTURED hardware: dgx-vision service (also needs a raster layer)
- CREATOR-064: UNCAPTURED hardware: dgx-vision service (button needs a mask; HINT/BRUSH-TRACE make one)
- CREATOR-065: UNCAPTURED hardware: dgx-vision service
- CREATOR-066: UNCAPTURED hardware: dgx-vision service (also raster)
- CREATOR-067: UNCAPTURED hardware: dgx-vision service; the max-side pre-check runs only with a raster layer selected (design_pane.ts:1495-1502), so file upload too
- CREATOR-068: UNCAPTURED nothing on screen | tried: debounced POST /api/creator/design/state; the error line shows only on refusal; navigate to the route has no UI token (401)
- CREATOR-069: AGENT-OPS (part, new; prerequisite: engine preload /tmp/laparity/designb/agent_ops_preload.ts stands in for design_apply/design_request, same fixture as CREATOR-DESIGNB-AGENT-OPS). Main still: Undo names "Agent edit" (one undo step)
- CREATOR-070: AGENT-OPS toast
- CREATOR-071: AGENT-OPS toast (Agent requests panel with Allow/Dismiss)
- CREATOR-072: EXPORT-OPTIONS; OPEN (select shows PNG)
- CREATOR-073: EXPORT-OPTIONS
- CREATOR-074: EXPORT-OPTIONS
- CREATOR-075: EXPORT-OPTIONS
- CREATOR-076: EXPORT-PNG
- CREATOR-077: EXPORT-PNG (stem.png in status); other names in CREATOR-DESIGNB-EXPORT-GIF/APNG/PSD/LAYERS statuses (DESIGNB). Auto-PSB over 30000 px: UNCAPTURED, a 30001 x 8000 doc is allowed but encoding it needs about 1 GB in the capture browser (RAM gate)
- CREATOR-078: GIF-CAP
- CREATOR-079: UNCAPTURED nothing reachable on screen | tried: design_export.ts:93 refusal fires only when the engine safety check fails; the renderer builds SVG from escaped shapes and sanitized imports, so a UI-made doc always passes
- CREATOR-080: CREATOR-DESIGNB-EXPORT-HYPERFRAMES (DESIGNB owns it; if HyperFrames is not installed on the host this is real provider)
- CREATOR-081: BRUSH-TRACE
- CREATOR-082: PROGRESS refused (Undo/Redo disabled beside the status line); EXPORT-PNG
- CREATOR-083: BRUSH-TRACE undo-tip (Brush trace); MOVE-DRAG (Move layer); BRUSH-ERASE (Brush erase); PEN-ENTER (Pen path); SELECT-DELETE
- CREATOR-084: BRUSH-OPTIONS; NEWDOC (40 px, 80%, tint)
- CREATOR-085: SHORTCUTS p, main; MODES main
- CREATOR-086: NEWDOC (fresh layers, history, fit); NEWDOC-CANCEL
- CREATOR-087: UNCAPTURED harness defect: no window-resize step (viewport fixed 1440x900); unlock: a viewport-resize step (page.setViewport mid-walk) | tried: the Motion timeline shrinks the stage (MODES motion) but nothing distinguishes the ResizeObserver redraw on screen
- CREATOR-088: UNCAPTURED harness defect: no file-upload step (non-image fed to the input)
- CREATOR-089: UNCAPTURED harness defect: no file-upload step (.svg via [data-dsn-file])
- CREATOR-090: UNCAPTURED harness defect: no file-upload step
- CREATOR-091: UNCAPTURED harness defect: no file-upload step
- CREATOR-092: UNCAPTURED harness defect: no file-upload step (large image)
- CREATOR-093: IMAGE-ERRORS move-error
- CREATOR-094: MOVE-DRAG (part, new: rectangle drawn by drag, then Move drag)
- CREATOR-095: BRUSH-TRACE stroke (now a drag); BRUSH-ERASE stroke, alt-subtract, main (Eraser). Pen pressure has no visible trace (mouse pressure 0.5)
- CREATOR-096: UNCAPTURED content needs over 1.6 GB of tiles (limits.ts defaultTileBudgetBytes) | tried: brush masks only, would need several fully painted 268M-px masks, past the host RAM gate; rasters need file upload
- CREATOR-097: UNCAPTURED harness defect: no file-upload step (wand needs a raster) | tried: no-raster error is in IMAGE-ERRORS
- CREATOR-098: CROP-DRAG (part, new)

Totals: 98 rows; 73 captured (some partial, noted), 25 UNCAPTURED: file upload 12 (009-012, 044, 045, 088-092, 097), OS drop 013, clipboard 014, wheel 032, window resize 087 (all harness defects); hardware 6 (062-067); nothing on screen 2 (068, 079); tile budget 096.

## (b) app.ts rows

On DESIGNA screens:
- APPA-052 (rail Creator Studio button): OPEN
- APPA-124 (Creator Studio panel with Close): OPEN
- APPB-276 (fly-out, rail lit, sidebar collapsed): OPEN
- APPB-278 (Studio tab strip): OPEN
- APPB-280 (Studio widens for Design): OPEN (row added in part)
- APPD-223 (rail button opens Studio): OPEN
- APPD-235 (tab strip, lazy loads per tab): OPEN; TAB-SWITCH (Images and back)

Other CREATOR slices, not DESIGNA:
- STUDIO: APPB-277, APPB-279, APPB-281, APPB-331..363, APPD-224..234, APPD-285..296, APPD-655 (close, CUI banner, Integrations, Images, Render, probes, library, connect dialogs)
- PANES: APPB-282..330 (Video avatar/HyperFrames/OpenFilm, Drift, CAD), APPB-364..393 (Editor, Mixer), APPD-236..284, APPD-297
- Markup in the Preview panel: APPC-095..103 (PANES Markup tab or the Preview area, not Design)

## (c) Old stills (/home/alex/laparity-captures/CREATOR/DESIGNA/evidence, identical copies in runs/L1-a1)

- OPEN: retake. The Open image tooltip covers the CUI and privacy banners (row 002 unreadable). Fixed: hover moved to an extra still, main still taken with the pointer on the empty stage
- NEWDOC: good. 1280 x 720 white doc, status line boxed
- NEWDOC-CANCEL: good, but the form with Cancel was never shown; extra still "form" added
- TAB-SWITCH: good. Traced dot and Undo survive the tab switch
- ZOOM: retake. End state equals the start (Fit, 26.7%); stills after Zoom in and 100% added
- MODES: retake. Only Image mode shown; vector and motion stills added
- IMAGE-TOOLTIPS: retake. Only the Crop tooltip shows while the caption claimed all; per-tool stills added, caption now Crop only
- VECTOR-TOOLTIPS: retake. Only the Nodes tooltip shows and it covers Line..Text; per-tool stills added
- SHORTCUTS: retake. End state equals the start (Brush); stills after W, C, P, N added
- BRUSH-OPTIONS: good. 63 px readout, ring cursor, overlay unchecked, Add back on
- BRUSH-TRACE: retake. Status "Redid Brush trace." but no mask is drawn (product defect below), and the stroke itself is never in frame; stroke now a drag with a "stroke" still and an "undo-tip" still
- CROP: good. Note "Drag the new canvas rectangle on the image."; Apply crop boxed
- IMAGE-ERRORS: retake. Shows only the wand error; caption claimed the Move error and Crop too. Move error still added, Crop dropped (CROP covers it)
- PEN: retake. End state after Esc is empty; "anchor" still added
- TEXT-ESC: retake. Input with "Draft" never shown; "typing" still added
- SELECT-DELETE: retake. The shape is never in frame; "selected" still added
- RESIZE: good. 960 x 540 in header and fields, "That is already the size." boxed
- review/*-sheet.png, review/bt-*.png, review/bt-grid.png: video-era review contact sheets, not evidence stills. bt-grid confirms the BRUSH-TRACE redo defect
- No still exists yet for HINT, TEXT, LAYER-ROWS, LAYER-PROPS, DGX, EXPORT-OPTIONS, EXPORT-PNG, GIF-CAP, MOTION

## Product defects seen

- Redo of the first brush trace leaves the mask undrawn: Undo removes the mask record, afterHistoryMove clears st.activeMaskId (design_pane.ts:446), redo restores the record but never the active id, so the tint and the hint form are gone while the status says "Redid Brush trace." (review/bt-grid.png, BRUSH-TRACE still)
- At 1440x900 the Design stage runs below the fold: the fitted 1920 x 1080 doc is cut off at the bottom of every still (the Studio pane scrolls; Fit uses the stage's full height)
- The overlay canvas, the zoom in/out buttons, the layer rows and the layer list have no accessible name (selector fallback only)
