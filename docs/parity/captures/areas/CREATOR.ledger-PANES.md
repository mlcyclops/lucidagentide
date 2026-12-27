# CREATOR ledger, slice PANES

Entry ids below drop the `CREATOR-PANES-` prefix (VIDEO = CREATOR-PANES-VIDEO). New and fixed entries are in
`CREATOR.part-PANES.manifest.json` (validate: ok, 9 entries). New: EDITOR-RERENDER, EDITOR-SEEK, MIXER-EDIT,
MIXER-FORMATS, DRIFT-CAPTURE, VIDEO-HF-RUN, CUI-ENDPOINTS. Fixed (same id, replaces the main one): EDITOR-SAVE,
VIDEO-OPENFILM.

## Preload per entry

Every run sets `LUCID_BUILD_FLAVOR=creator` through one of the two preloads in
`/home/alex/laparity-captures/CREATOR/PANES/` (run.sh A = offline, B = endpoint).

- preload endpoint (`endpoint_preload.ts`, drops a dgx-avatar and a dgx-cad endpoint at 127.0.0.1:9 into the QA mailbox): VIDEO-ENDPOINT, CAD-ENDPOINT, CAD-APPROVAL, CAD-RUNFAIL
- preload offline (`offline_preload.ts`, Creator flavor, Whistle model download blocked): VIDEO, VIDEO-IMPORT, VIDEO-HYPERFRAMES, VIDEO-OPENFILM, DRIFT, DRIFT-EXPORT, DRIFT-ASK, DRIFT-CONNECT, DRIFT-HEADLESS-EXPORT, CAD, MARKUP, EDITOR, MIXER, EDITOR-OPEN, EDITOR-EDIT, EDITOR-SAVE, EDITOR-NOWORDS, MIXER-ADD, MIXER-RENDER, and the new EDITOR-RERENDER, EDITOR-SEEK, MIXER-EDIT, MIXER-FORMATS, DRIFT-CAPTURE, VIDEO-HF-RUN, CUI-ENDPOINTS
- VIDEO and CAD must stay on the offline preload: with the endpoint preload the no-endpoint gate they film is gone.

Host files the new entries read: `/usr/share/sounds/alsa/Front_{Center,Left,Right}.wav` (16-bit mono 48 kHz, from
alsa; the repo holds only one WAV, 16 kHz), `/usr/bin/false`, and the repo's `mockups/agents-rail/index.html`.

Library state per entry: each entry starts on a fresh copy of the engine folder (cli.mjs snapshot/restore copies
the whole QA root, and the Creator library lives inside it at HOME/.omp/creator or DATA/creator), so tracks one entry
adds never reach the next. EDITOR-SAVE therefore sees one WAV in a full run as well as with --only, and the 48 kHz
adds in EDITOR-RERENDER and MIXER-FORMATS cannot change another entry's mixer format vote. No ordering or grouping is
needed beyond the preload split.

## (a) Inventory rows

- CREATOR-265: VIDEO, VIDEO-IMPORT, VIDEO-ENDPOINT
- CREATOR-266: VIDEO
- CREATOR-267: VIDEO, VIDEO-ENDPOINT
- CREATOR-268: VIDEO, VIDEO-ENDPOINT (no-endpoint and template gates; the CUI variant needs a non-enclave avatar endpoint, see note 1)
- CREATOR-269: UNCAPTURED real provider (dgx-avatar service) | tried: endpoint preload imports an endpoint at a dead port; Render stays gated on "Pick a template" because the template list comes from the service; no other route creates a job
- CREATOR-270: VIDEO-HYPERFRAMES, VIDEO-HF-RUN
- CREATOR-271: VIDEO-OPENFILM
- CREATOR-272: VIDEO-OPENFILM (only "No OpenFilm executable is declared"); "Look passed", "Look found film errors", "render complete" UNCAPTURED real provider (openfilm program) | tried: declaring /usr/bin/false as the executable gets past the executable check, but preflight then needs a film.html folder and none exists in the repo or on the host, and a real verdict needs the openfilm CLI
- CREATOR-273: VIDEO-OPENFILM (empty list), VIDEO-HF-RUN (a failed HyperFrames job row)
- CREATOR-274: DRIFT, DRIFT-CONNECT, CUI-ENDPOINTS still drift-refused (CUI refusal line)
- CREATOR-275: DRIFT, DRIFT-CONNECT
- CREATOR-276: DRIFT (no summary yet), DRIFT-CONNECT (refused inspect); the facts list needs a live Drift
- CREATOR-277: DRIFT, DRIFT-EXPORT, DRIFT-CAPTURE (capture time field, Capture, Contact sheet, Undo, Redo pressed); captured images need a live Drift
- CREATOR-278: DRIFT (empty state); a feed row needs a Drift call that answers
- CREATOR-279: UNCAPTURED nothing on screen (background poll) | tried: the poll changes the feed only when Drift answers
- CREATOR-280: UNCAPTURED real provider (live Drift with an undoable agent edit) | tried: refused pane calls add no feed entry (dev.ts drift/call returns before the activity push unless the lockdown policy refuses the op)
- CREATOR-281: DRIFT, DRIFT-ASK
- CREATOR-282: DRIFT-EXPORT (gate), DRIFT-HEADLESS-EXPORT (Ready to export, refusal), CUI-ENDPOINTS (lockdown gate); "Rendering N%" and "Exported" need a live Drift
- CREATOR-283: UNCAPTURED real provider (Drift finishing an export) | tried: Export with a declared endpoint is refused before any job ("No Drift token")
- CREATOR-284: DRIFT-EXPORT
- CREATOR-285: CAD, CAD-ENDPOINT
- CREATOR-286: UNCAPTURED harness defect (no file-upload step for the hidden file input) and real provider (dgx-cad) | tried: Open file is a native picker only; no agent op or route opens a drawing
- CREATOR-287: CAD, CAD-ENDPOINT, CAD-APPROVAL
- CREATOR-288: CAD-RUNFAIL ("Model failed" path via the unreachable service); "Model built", downloads and SVG preview need a real dgx-cad
- CREATOR-289: MARKUP
- CREATOR-290: MARKUP
- CREATOR-291: UNCAPTURED harness defect (no file-upload step; a PDF opens only through the `data-cmk-file` input) | tried: no drop, paste, library or agent path opens a PDF in Markup (creator_markup_view.ts onChange is the only caller of openPdf)
- CREATOR-292: MARKUP
- CREATOR-293: MARKUP
- CREATOR-294: MARKUP
- CREATOR-295: UNCAPTURED harness defect (no file-upload step); the drag step itself now exists | tried: as CREATOR-291
- CREATOR-296: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291
- CREATOR-297: MARKUP (button shown, disabled without a PDF)
- CREATOR-298: MARKUP (same)
- CREATOR-299: MARKUP (button only); the import result needs an XFDF through the same file input: harness defect
- CREATOR-300: MARKUP
- CREATOR-301: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291
- CREATOR-302: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291
- CREATOR-303: EDITOR, EDITOR-OPEN
- CREATOR-304: EDITOR-OPEN, EDITOR-SAVE, EDITOR-SEEK
- CREATOR-305: EDITOR-OPEN, EDITOR-EDIT (chips, select, span); drag to retime UNCAPTURED harness defect (the drag step sends mouse events; the chip move is an HTML5 dragstart/drop, which CDP mouse input does not start without Input.setInterceptDrags) | tried: the drag step with `at`/`to` inside the chip strip
- CREATOR-306: EDITOR-EDIT (Split, Lock, Unlock, Delete), EDITOR-RERENDER (Re-render dialog and replace)
- CREATOR-307: EDITOR-EDIT, EDITOR-SAVE
- CREATOR-308: MIXER, MIXER-ADD, MIXER-FORMATS
- CREATOR-309: MIXER, MIXER-ADD, MIXER-FORMATS still cannot-mix (the "cannot mix" option, from a 48 kHz alsa WAV next to the 16 kHz fixture)
- CREATOR-310: MIXER-ADD, MIXER-RENDER, MIXER-EDIT (fade out, Ramp, remove)
- CREATOR-311: MIXER, MIXER-ADD, MIXER-RENDER, MIXER-EDIT, MIXER-FORMATS
- CREATOR-312: MIXER-ADD, MIXER-RENDER, MIXER-EDIT
- CREATOR-313: MIXER-RENDER
- CREATOR-317: MARKUP
- CREATOR-318: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291
- CREATOR-319: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291; drawing is a drag on the page canvas, which the drag step could now do once a PDF is open
- CREATOR-320: UNCAPTURED harness defect (no file-upload step) | tried: as CREATOR-291
- CREATOR-321: UNCAPTURED nothing on screen (lazy load of pdf.js/pdf-lib) | tried: happens only on open/save of a PDF
- CREATOR-322: UNCAPTURED engine fault, not reachable from the UI | tried: the message shows only when the editor view cannot be built from the engine's answer
- CREATOR-323: EDITOR
- CREATOR-324: EDITOR-NOWORDS
- CREATOR-325: EDITOR-OPEN, EDITOR-EDIT, EDITOR-RERENDER
- CREATOR-326: EDITOR-OPEN (derived dotted chips), EDITOR-SEEK (current word lit after a seek); measured solid underline UNCAPTURED real provider (Whistle model download, which the capture blocks to stay off the network) | tried: no fixture holds a measured document
- CREATOR-327: UNCAPTURED real provider (ComfyUI run in flight) | tried: Render tab Run needs a probed ComfyUI
- CREATOR-328: UNCAPTURED real provider (ComfyUI outputs) | tried: as CREATOR-327
- CREATOR-329: UNCAPTURED real provider (ComfyUI media) | tried: as CREATOR-327
- CREATOR-330: UNCAPTURED real provider (finished ComfyUI run) | tried: as CREATOR-327
- CREATOR-434: VIDEO-HYPERFRAMES (project gate, Ready), VIDEO-HF-RUN, CUI-ENDPOINTS (CUI refusal)
- CREATOR-435: VIDEO-OPENFILM (project gate, FPS gate, Ready; stills project-gate and fps-gate); CUI variant not drafted (same recipe as CUI-ENDPOINTS with openfilm)
- CREATOR-436: CAD, CAD-ENDPOINT (endpoint, output and script gates); CUI and busy variants not drafted (CUI: same recipe as CUI-ENDPOINTS with a dgx-cad endpoint in the external zone)

Note 1: CUI refusals are reachable: CUI-ENDPOINTS turns lockdown on in Settings (recipe of CREATOR-STUDIO-CUI-REFUSED)
and declares endpoints in the external zone. Only Drift and HyperFrames are drafted.

Counts: 66 rows; 47 mapped to entries (12 of them partly, the missing variant named); 19 fully UNCAPTURED (real provider 8, harness defect no-upload 9, nothing on screen 2, engine fault 1; CREATOR-286 carries two reasons).

## (b) app.ts rows

On this slice's screens:

- APPB-278: VIDEO; APPB-280: DRIFT, CAD, MARKUP; APPB-282: VIDEO; APPB-283: VIDEO-ENDPOINT
- APPB-284: UNCAPTURED real provider (avatar template list) ; APPB-285: UNCAPTURED real provider (avatar job)
- APPB-286: VIDEO-HYPERFRAMES (no executable), VIDEO-HF-RUN (start line); APPB-287: VIDEO-HF-RUN (failed state)
- APPB-288: VIDEO-OPENFILM; APPB-289, APPB-290, APPB-291: UNCAPTURED real provider (openfilm / finished render)
- APPB-292: VIDEO-OPENFILM, VIDEO-HF-RUN
- APPB-293: DRIFT; APPB-294: UNCAPTURED nothing on screen; APPB-295: DRIFT-CONNECT
- APPB-296: DRIFT-CONNECT, DRIFT-HEADLESS-EXPORT, DRIFT-CAPTURE; APPB-297: DRIFT-CAPTURE still bad-time
- APPB-298, APPB-299: DRIFT-CAPTURE (refusal only; "Contact sheet updated." needs a live Drift)
- APPB-300: DRIFT-ASK; APPB-301: DRIFT-HEADLESS-EXPORT
- APPB-302 to APPB-309: UNCAPTURED real provider (a Drift export that runs)
- APPB-310: VIDEO-IMPORT, CAD; APPB-311: UNCAPTURED engine fault (mailbox route down)
- APPB-312: CAD, CAD-ENDPOINT; APPB-313: UNCAPTURED real provider (SVG from dgx-cad)
- APPB-314, APPB-315, APPB-316: UNCAPTURED harness defect (no file-upload step for CAD Open file); 316 also needs only the dead endpoint, so it is one upload step away
- APPB-317, APPB-318: CAD-APPROVAL; APPB-319: CAD-RUNFAIL; APPB-320: CAD-APPROVAL, CAD-RUNFAIL; APPB-321: CAD-APPROVAL; APPB-322: CAD-RUNFAIL
- APPB-323, APPB-324: UNCAPTURED real provider (model artifacts)
- APPB-325: VIDEO, VIDEO-ENDPOINT; APPB-326: VIDEO-HYPERFRAMES; APPB-327: VIDEO-OPENFILM; APPB-328: DRIFT-EXPORT; APPB-329: CAD, CAD-ENDPOINT
- APPB-330: VIDEO-HYPERFRAMES, VIDEO-OPENFILM, DRIFT-HEADLESS-EXPORT, CAD-ENDPOINT, VIDEO-HF-RUN, CUI-ENDPOINTS
- APPB-364: EDITOR, EDITOR-OPEN; APPB-365: EDITOR-OPEN, EDITOR-SEEK; APPB-366: EDITOR-SAVE, EDITOR-SEEK; APPB-367: EDITOR-SAVE
- APPB-368: UNCAPTURED state not forceable (headless autoplay policy decides; EDITOR-SAVE shows it only if Chromium refuses)
- APPB-369: EDITOR-SEEK; APPB-370: EDITOR-OPEN; APPB-371: EDITOR-NOWORDS; APPB-372: EDITOR-OPEN (refusal note; model blocked)
- APPB-373 to APPB-378: EDITOR-EDIT (APPB-378 success variant also EDITOR-SEEK); APPB-379: EDITOR-RERENDER still dialog
- APPB-380: EDITOR-SAVE still rerender-refused ("no other track"), EDITOR-RERENDER still bad-length
- APPB-381: EDITOR-EDIT; APPB-382: EDITOR-SAVE; APPB-383, APPB-384: MIXER; APPB-385: MIXER-FORMATS
- APPB-386, APPB-387: MIXER-ADD (387 also MIXER-FORMATS); APPB-388: MIXER-EDIT; APPB-389 to APPB-392: MIXER-RENDER; APPB-393: MIXER-EDIT still no-title
- APPD-235: VIDEO; APPD-236: VIDEO-IMPORT; APPD-237: VIDEO; APPD-238: VIDEO-ENDPOINT
- APPD-239: VIDEO-HYPERFRAMES (avatar Render shown disabled; pressing it needs a template, real provider)
- APPD-240: VIDEO-HYPERFRAMES, VIDEO-HF-RUN; APPD-241: VIDEO-OPENFILM; APPD-242: VIDEO-OPENFILM (button shown enabled, not pressed)
- APPD-243, APPD-244: DRIFT; APPD-245: DRIFT-CONNECT, CUI-ENDPOINTS; APPD-246: DRIFT-CONNECT
- APPD-247, APPD-248, APPD-250, APPD-251: DRIFT-CAPTURE; APPD-249: UNCAPTURED real provider (agent batch in Drift)
- APPD-252: DRIFT-ASK; APPD-253: DRIFT-HEADLESS-EXPORT; APPD-254: UNCAPTURED real provider (finished export)
- APPD-255: CAD (disabled Open file); APPD-256: CAD-APPROVAL; APPD-257: UNCAPTURED real provider (model artifact)
- APPD-260: EDITOR-EDIT; APPD-261: EDITOR-SEEK; APPD-262: EDITOR-OPEN; APPD-263: EDITOR-SAVE; APPD-264: EDITOR-EDIT, EDITOR-SEEK
- APPD-265, APPD-266, APPD-268, APPD-269: EDITOR-EDIT; APPD-267: EDITOR-RERENDER, EDITOR-SAVE; APPD-270: EDITOR-SAVE; APPD-271: EDITOR-OPEN
- APPD-272: EDITOR-SEEK (drag on the scrub slider)
- APPD-273: UNCAPTURED harness defect (HTML5 drag and drop between chips; see CREATOR-305)
- APPD-274: MIXER-ADD, MIXER-FORMATS; APPD-275, APPD-276, APPD-277, APPD-279, APPD-281, APPD-282: MIXER-RENDER (277 also MIXER-EDIT)
- APPD-278: MIXER-EDIT; APPD-280: MIXER-ADD; APPD-283: MIXER-ADD; APPD-284: MIXER-EDIT
- APPD-297: VIDEO-ENDPOINT, CAD-ENDPOINT

Other areas or slices:

- APPA-124, APPB-276, APPB-277, APPB-279, APPB-281, APPD-223 to APPD-234, APPD-655: CREATOR slice STUDIO (Studio shell, Integrations, library, jobs, rail)
- APPB-332, APPB-333, APPB-334, APPD-258, APPD-259: CREATOR slice STUDIO (Render tab, CREATOR-STUDIO-RENDER)
- APPB-331, APPB-335 to APPB-350, APPD-285 to APPD-296: CREATOR Images tab (STUDIO or DESIGN slice)
- APPB-352 to APPB-363: CREATOR slice STUDIO (probe, stop job, library, entry modal, Connect dialog)
- APPC-095 to APPC-103: WORKSPACE (Preview panel markup toolbar, not Creator Markup)

## (c) Existing still PNGs

Stills in `/home/alex/laparity-captures/CREATOR/PANES/outA/parity/evidence/` (video-era run A, offline preload):

- CREATOR-PANES-VIDEO-before.png: good. Avatar section, no-endpoint gate, Import boxed, engine chips, template, voice, typed script.
- CREATOR-PANES-VIDEO-IMPORT-before.png: good. Toast "No new endpoint files." over the panel, Import boxed.
- CREATOR-PANES-VIDEO-HYPERFRAMES-before.png: good. Project boxed, webm/high set, gate "Ready to render." and the "No HyperFrames executable is declared" status.
- CREATOR-PANES-VIDEO-OPENFILM-before.png: retake. The frame is good but the caption claims the project and FPS gates, which are not on screen at the end (gate reads Ready); the fixed entry adds stills project-gate and fps-gate.
- CREATOR-PANES-DRIFT-before.png: good. Not installed, agent access off, enable steps, probe line "not on disk", Probe boxed, project and feed empty states, ask chips.
- No still exists for the other 18 PANES entries (run A stopped after DRIFT; run B never ran).
- `review/*.png` are 4-wide frame strips made from the mp4s by strip.sh (review aids, not stills); `review/hf-last.jpg` likewise. Not judged as stills.

## Defects seen

- Product: the HyperFrames and OpenFilm gates read "Ready to render." / "Ready to look or render." with no executable declared; pressing the button then says none is declared (HYPERFRAMES and OPENFILM stills). The gate functions in creator_video.ts never check the executable.
- Product: Drift's connection line reads "Drift's session file could not be read: Agent access is off (no session file)." for a session file that does not exist (DRIFT still); the missing-file case is reported as a read error.
- Manifest (fixed here): EDITOR-SAVE claimed the Re-render dialog, but with one library WAV the editor offers no replacement source (desktop/creator_editor.ts renderableSources skips the open track), so Re-render shows "The library has no other track..." instead.
- Harness: no file-upload step (Markup PDF and XFDF, CAD Open file); the drag step cannot start an HTML5 drag; a manifest cannot name per-run paths (QA workspace under $TMPDIR/lucid-qa-fleet-<port>), so new entries lean on repo and host files.
