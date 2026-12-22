# CREATOR ledger, slice STUDIO

Part manifest: `CREATOR.part-STUDIO.manifest.json` (19 entries, validate ok). Fixed entries reuse their ids and replace the
main manifest's: INTEGRATIONS, CATALOG-VIDEO, CATALOG-3D-CAD, JOBS-LIBRARY-EMPTY, PROBE-RESULTS, PROBE-JOBS,
CONNECT-SECRET, MIXER-HEADROOM, IMAGES, LIBRARY-REVIEW, LIBRARY-REMIX. New: PROBE-EXECUTABLE, PROBE-VIDEO-CLI,
PROBE-NETWORK, VIDEO-REFUSALS, IMAGES-ARTIFACT, IMAGES-MEME, IMAGES-BUILDERS, CLOSE. Entry ids below drop the
`CREATOR-` prefix. All runs need the creator flavor preload.

Why the fixes:
- INTEGRATIONS: adds stills for the consent and posture tooltips (rows 214, 216 were never on one frame).
- CATALOG-VIDEO, CATALOG-3D-CAD, JOBS-LIBRARY-EMPTY, PROBE-RESULTS, PROBE-JOBS: PageDown walks and `annotate.box`
  replaced by `scroll` to headings or to a row's Connect/Probe button (nth), with target boxes and one still per row
  group. The old box came out as a 17 px bar at the top edge (see c).
- PROBE-JOBS: caption now states what the frame shows (empty Recent jobs after probes, product defect P1 below).
- CONNECT-SECRET: the fake key went into "Vault credential name", which `scanForInlineSecret` does not scan, so the
  toast said "vaultRef must be a credential NAME" plus "baseUrl is required", never row 357's sentence. Now the key
  goes into Label and Base URL is filled, so the only error is "a secret looks pasted into label ...".
- MIXER-HEADROOM: file path was `/tmp/laparity/captures/areas/CREATOR/STUDIO/quick_fox.wav`, which does not exist;
  now `/home/alex/laparity-captures/CREATOR/STUDIO/quick_fox.wav` like the other library entries.
- IMAGES: hover target name `Re-probe` (the real aria-label from its data-tip), adds row APPB-339 (Generation refused toast).
- LIBRARY-REVIEW, LIBRARY-REMIX: extra still of the Review / Add a remix dialog (APPB-361, APPB-360).

## (a) Inventory rows

- CREATOR-207: STUDIO-TABS
- CREATOR-208: STUDIO-CUI-TOGGLE; STUDIO-CUI-REFUSED
- CREATOR-209: STUDIO-TABS
- CREATOR-210: UNCAPTURED engine fault: needs GET /api/creator/registry to fail | tried: renderCreatorStudio shows it only when bridge.creatorStudio() returns null; no UI path breaks the route
- CREATOR-211: STUDIO-INTEGRATIONS; STUDIO-CATALOG-VIDEO; STUDIO-CATALOG-3D-CAD
- CREATOR-212: UNCAPTURED different build: registry with zero providers | tried: CREATOR_INTEGRATIONS is a fixed 21-entry list in desktop/creator_registry.ts
- CREATOR-213: STUDIO-INTEGRATIONS; STUDIO-PROBE-ALL
- CREATOR-214: STUDIO-INTEGRATIONS (stills consent-tip, posture-tip, main = capability tooltip)
- CREATOR-215: STUDIO-CONNECT-DIALOG; STUDIO-CONNECT-SAVE-PROBE ("Endpoints" after declaring); STUDIO-PROBE-EXECUTABLE
- CREATOR-216: STUDIO-INTEGRATIONS consent-tip
- CREATOR-217: STUDIO-PROBE-ONE; STUDIO-CUI-REFUSED (disabled + "Probe refused" tip)
- CREATOR-218: STUDIO-PROBE-ALL; STUDIO-PROBE-RESULTS; STUDIO-PROBE-ONE; STUDIO-CONNECT-SAVE-PROBE
- CREATOR-219: STUDIO-CUI-REFUSED
- CREATOR-220: STUDIO-JOBS-LIBRARY-EMPTY (empty only); STUDIO-PROBE-JOBS is defect evidence (P1): a job row never renders
- CREATOR-221: STUDIO-PROBE-JOBS defect evidence only (P1): stats chips never render
- CREATOR-222: UNCAPTURED product defect P1: no Creator job row ever renders, so Stop is unreachable | tried: registry payload (dev.ts creatorRegistryData) has no jobs; renderer never GETs /api/creator/jobs; Video pane reads the same empty studio.jobs; a long probe (TEST-NET endpoint) would give a running job but nothing lists it
- CREATOR-223: STUDIO-JOBS-LIBRARY-EMPTY
- CREATOR-224: STUDIO-JOBS-LIBRARY-EMPTY; STUDIO-LIBRARY-ADD
- CREATOR-225: STUDIO-JOBS-LIBRARY-EMPTY; STUDIO-LIBRARY-ADD
- CREATOR-226: STUDIO-JOBS-LIBRARY-EMPTY
- CREATOR-227: STUDIO-LIBRARY-PLAY-REMOVE
- CREATOR-228: STUDIO-LIBRARY-REVIEW
- CREATOR-229: STUDIO-LIBRARY-REMIX
- CREATOR-230: STUDIO-LIBRARY-REVIEW review-dialog
- CREATOR-231: STUDIO-LIBRARY-REMIX remix-dialog
- CREATOR-232: STUDIO-LIBRARY-REPROMPT
- CREATOR-233: STUDIO-LIBRARY-PLAY-REMOVE
- CREATOR-234: STUDIO-RESOURCES
- CREATOR-235: STUDIO-RESOURCES
- CREATOR-236: STUDIO-RESOURCES (only if the first sample is late; normally the chips are already up)
- CREATOR-237: UNCAPTURED hardware state: CPU/GPU/memory held at 90% for 30 s on the capture host | tried: pressureRailHtml shows the line only when admission.ok is false
- CREATOR-238..CREATOR-245: STUDIO-RESOURCES-FLYOUT (243/245 show the no-GPU-counters branch on a host without nvidia-smi)
- CREATOR-246: UNCAPTURED engine fault: GET /api/creator/resources must fail | tried: creatorFlyoutHtml(null) is the only path
- CREATOR-247: STUDIO-RESOURCES-FLYOUT
- CREATOR-248..CREATOR-252: STUDIO-IMAGES
- CREATOR-253: STUDIO-IMAGES-ARTIFACT staged (Use as input path); paste path UNCAPTURED, harness has no clipboard step
- CREATOR-254: STUDIO-IMAGES-ARTIFACT selected; STUDIO-IMAGES-BUILDERS two-selected; STUDIO-IMAGES-MEME
- CREATOR-255: STUDIO-IMAGES-ARTIFACT card (artifact made by a Design PNG export, no provider)
- CREATOR-256: STUDIO-IMAGES-ARTIFACT (main)
- CREATOR-257: STUDIO-IMAGES-ARTIFACT staged
- CREATOR-258: STUDIO-IMAGES (empty grid, "No image provider" status); grid state in STUDIO-IMAGES-ARTIFACT; read-error variant needs a failing route
- CREATOR-259..CREATOR-262: STUDIO-RENDER
- CREATOR-263: UNCAPTURED real provider: Render stays disabled until a ComfyUI probe attests the kind | tried: creator_pipeline gate; no local stand-in answers /object_info with output nodes
- CREATOR-264: UNCAPTURED real provider: run report needs a finished ComfyUI run | tried: same as 263
- CREATOR-314: STUDIO-PROBE-ALL; STUDIO-PROBE-RESULTS; STUDIO-PROBE-EXECUTABLE (proven, not on disk); STUDIO-PROBE-NETWORK (no answer, credential refused); STUDIO-PROBE-VIDEO-CLI
- CREATOR-315: UNCAPTURED different engine: an engine that omits the CUI verdict | tried: current engine always sends cui per provider
- CREATOR-316: STUDIO-LIBRARY-ADD; STUDIO-LIBRARY-REVIEW; STUDIO-LIBRARY-REMIX
- CREATOR-331: UNCAPTURED CLI launcher: `bun desktop/creator_dev.ts`; captures load the same flavor by preload | tried: nothing on screen
- CREATOR-332: UNCAPTURED engine only: guidance text goes into the agent prompt tail | tried: nothing renders it
- CREATOR-333..CREATOR-336: STUDIO-INTEGRATIONS (audio group)
- CREATOR-337: STUDIO-CATALOG-VIDEO comfyui
- CREATOR-338..CREATOR-340: STUDIO-CATALOG-3D-CAD (3d, main)
- CREATOR-341, CREATOR-342: STUDIO-CATALOG-VIDEO openfilm
- CREATOR-343..CREATOR-345: STUDIO-CATALOG-VIDEO heygen
- CREATOR-346, CREATOR-347: STUDIO-CATALOG-VIDEO main
- CREATOR-348..CREATOR-350: STUDIO-CATALOG-3D-CAD cad, cad-catalog
- CREATOR-351, CREATOR-352: STUDIO-INTEGRATIONS; STUDIO-CATALOG-VIDEO; STUDIO-CATALOG-3D-CAD; 352 "configured/ready" in STUDIO-CONNECT-SAVE-PROBE and STUDIO-PROBE-EXECUTABLE
- CREATOR-353: STUDIO-INTEGRATIONS; STUDIO-PROBE-EXECUTABLE blender (proven caps go live)
- CREATOR-354: STUDIO-CUI-TOGGLE; STUDIO-CUI-REFUSED
- CREATOR-355: STUDIO-CONNECT-DIALOG; STUDIO-CONNECT-SAVE-PROBE; PROBE-EXECUTABLE; PROBE-VIDEO-CLI; PROBE-NETWORK; VIDEO-REFUSALS
- CREATOR-356: STUDIO-CONNECT-INVALID
- CREATOR-357: STUDIO-CONNECT-SECRET (fixed)
- CREATOR-361: STUDIO-PROBE-ONE; STUDIO-PROBE-ALL; STUDIO-PROBE-EXECUTABLE; STUDIO-PROBE-NETWORK; STUDIO-PROBE-VIDEO-CLI
- CREATOR-362: UNCAPTURED engine timing: fresh/stale/expired at 2 and 15 min | tried: probe line shows only the age; expiry needs a 15 min wait
- CREATOR-363: STUDIO-PROBE-NETWORK comfyui ("did not answer" variant); node-list and credential variants need a ComfyUI install
- CREATOR-364: STUDIO-PROBE-ONE; STUDIO-PROBE-ALL ("No ElevenLabs API key is present"); key accepted/refused need a real key
- CREATOR-365: STUDIO-CONNECT-SAVE-PROBE
- CREATOR-366: STUDIO-PROBE-EXECUTABLE (Blender /usr/bin/true "responded", Unreal "not on disk")
- CREATOR-367: STUDIO-PROBE-RESULTS drift still (Design built in above Drift)
- CREATOR-368: STUDIO-PROBE-ALL
- CREATOR-369: STUDIO-PROBE-ALL; STUDIO-PROBE-RESULTS (main: cataloged-only reasons)
- CREATOR-370: STUDIO-PROBE-VIDEO-CLI (HyperFrames /usr/bin/false "did not answer --version", OpenFilm npx launcher refusal); "responded" variant not filmed
- CREATOR-371: STUDIO-PROBE-RESULTS (not found); STUDIO-PROBE-NETWORK drift (declared, no token)
- CREATOR-372: STUDIO-PROBE-NETWORK main (no answer + SSH forward hint); readiness lines need a DGX host
- CREATOR-373: STUDIO-RESOURCES; STUDIO-RESOURCES-FLYOUT
- CREATOR-374: STUDIO-RESOURCES-FLYOUT (when the capture host has no NVIDIA GPU)
- CREATOR-375: UNCAPTURED no UI: only POST /api/creator/target | tried: bridge.creatorTarget exists, no renderer caller
- CREATOR-376: STUDIO-RESOURCES
- CREATOR-377: UNCAPTURED hardware state: sustained 90% pressure or a VRAM shortfall | tried: same as 237
- CREATOR-378: STUDIO-PROBE-JOBS (ledger is written; not shown, P1)
- CREATOR-379: STUDIO-PROBE-JOBS defect evidence only (P1)
- CREATOR-380: UNCAPTURED product defect P1: Stop never shows, so cancel cannot be clicked | tried: see 222
- CREATOR-381: STUDIO-JOBS-LIBRARY-EMPTY; STUDIO-LIBRARY-ADD
- CREATOR-382: STUDIO-LIBRARY-ADD-ERROR
- CREATOR-383: STUDIO-LIBRARY-REVIEW
- CREATOR-384, CREATOR-385: STUDIO-LIBRARY-PLAY-REMOVE (missing-file variant needs a deleted file)
- CREATOR-386: STUDIO-LIBRARY-ADD; STUDIO-LIBRARY-REMIX; STUDIO-LIBRARY-REPROMPT
- CREATOR-406: UNCAPTURED real tool: render needs the hyperframes CLI, Chromium and FFmpeg | tried: the refusal side is in VIDEO-REFUSALS
- CREATOR-407: STUDIO-VIDEO-REFUSALS hyperframes (no index.html); no-exe variant in PANES-VIDEO-HYPERFRAMES
- CREATOR-408: UNCAPTURED real tool: needs the openfilm CLI and a film.html | tried: refusals only
- CREATOR-409: UNCAPTURED real tool: as 408
- CREATOR-411: STUDIO-VIDEO-REFUSALS main (package runner); no-exe variant in PANES-VIDEO-OPENFILM
- CREATOR-412: UNCAPTURED engine only: marker file and OPENFILM_HOME are filesystem effects of a real OpenFilm job
- CREATOR-413: UNCAPTURED real provider: DGX avatar host | tried: a closed-port endpoint gives only an error (PANES-VIDEO-ENDPOINT)
- CREATOR-414, CREATOR-415: UNCAPTURED real provider: DGX avatar host
- CREATOR-416..CREATOR-418: UNCAPTURED real provider: DGX CAD host (inspect also needs the native file picker)
- CREATOR-423: STUDIO-MIXER-HEADROOM (fixed path)

## (b) app.ts rows

On STUDIO screens:
- APPA-124, APPB-276, APPB-278, APPD-235, APPD-655: STUDIO-TABS
- APPB-277: STUDIO-CLOSE; APPD-223: STUDIO-TABS + STUDIO-CLOSE
- APPB-279: STUDIO-CUI-TOGGLE; STUDIO-CUI-REFUSED
- APPB-281: STUDIO-INTEGRATIONS
- APPB-331, APPB-336, APPD-285, APPD-286: STUDIO-IMAGES; APPB-339: STUDIO-IMAGES (Generate with no endpoint)
- APPB-332, APPD-258: STUDIO-RENDER
- APPB-335, APPB-347, APPB-349, APPB-350, APPD-291..APPD-295: STUDIO-IMAGES-ARTIFACT
- APPB-338, APPB-345, APPD-289: STUDIO-IMAGES-MEME
- APPB-341, APPB-343, APPD-287, APPD-288, APPD-290, APPD-292: STUDIO-IMAGES-BUILDERS
- APPB-351, APPD-233: STUDIO-PROBE-ALL; APPD-232: STUDIO-PROBE-ONE
- APPB-355, APPB-359, APPD-225: STUDIO-LIBRARY-ADD (+ ADD-ERROR); APPB-356, APPD-224, APPD-230: STUDIO-LIBRARY-PLAY-REMOVE
- APPB-358, APPB-362, APPD-231: STUDIO-CONNECT-DIALOG; APPB-363: CONNECT-INVALID/SECRET/SAVE-PROBE
- APPB-360: STUDIO-LIBRARY-REMIX remix-dialog (+ REPROMPT); APPB-361, APPD-226, APPD-227: STUDIO-LIBRARY-REVIEW; APPD-228: REMIX; APPD-229: REPROMPT
- APPB-392, APPD-274, APPD-279: STUDIO-MIXER-HEADROOM (also PANES-MIXER-*)
- APPB-333, APPB-334, APPB-337, APPD-259: UNCAPTURED real provider (Render/Generate need a ComfyUI install)
- APPB-340, APPB-346: UNCAPTURED UI cannot produce: buttons are disabled below the minimum selection; decode errors need a broken artifact file
- APPB-342, APPB-344, APPB-348, APPB-352: UNCAPTURED engine fault (route must fail)
- APPB-353, APPB-354, APPD-234: UNCAPTURED product defect P1 (no job row, no Stop)
- APPB-357: UNCAPTURED needs a deleted library file or an autoplay refusal
- APPD-296: UNCAPTURED harness gap: no clipboard paste step

Other slice (PANES, same area): APPB-280, APPB-282..APPB-330 (Video, Drift, CAD panes), APPB-364..APPB-391, APPB-393
(Editor, Mixer), APPD-236..APPD-257, APPD-260..APPD-273, APPD-275..APPD-284, APPD-297.
Other area: APPC-095..APPC-103 are the Preview panel's markup menu (#prevMarkup), not Creator Studio.

## (c) Old stills (/home/alex/laparity-captures/CREATOR/STUDIO/parity/evidence/)

- CREATOR-STUDIO-TABS-before.png: good. Box on the Integrations tab, lockdown-off banner, caption true.
- CREATOR-STUDIO-INTEGRATIONS-before.png: retake. Made by an older manifest (box on Probe everything, other caption);
  the visible tooltip is the Probe button's, not the consent, posture or capability tooltip the entry is about.
- CREATOR-STUDIO-CATALOG-VIDEO-before.png: retake. The `annotate.box` [873,110,552,758] is drawn as a 552x17 bar at
  y=0 over the title bar; the Image and video heading is scrolled off; the caption names HeyGen, Design and Drift,
  none of which are on screen (only ComfyUI tail, HyperFrames, OpenFilm, DGX avatar).

## Product defects seen (from source, not yet filmed)

- P1: Creator "Recent jobs" can never list a job. `/api/creator/registry` (creatorRegistryData) returns providers,
  probes, cui and library only; the renderer never calls GET /api/creator/jobs; Integrations and the Video pane both
  read `studio.jobs` (always undefined). So job rows, stats chips, Stop and cancel (220-222, 379, 380) are dead UI,
  and pollHyperframesJob / Video "Recent jobs" cannot see their own jobs either.
- P2: a probe job never honors a stop request: the probe route calls finishJob "done"/"failed" regardless of
  cancel-request (moot while P1 stands).
- P3: after any library op, creatorLibraryOp sets `#studioBody` to creatorStudioHtml(view) without studioTabsHtml(),
  so the tab strip and CUI banner vanish until the next full render (visible in LIBRARY-* stills).
- P4 (a11y): track star buttons, Studio chips (posture, consent, capability, sha256) and provider rows have no
  accessible name; entries reach them by selector.
