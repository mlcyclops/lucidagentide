# KNOWLEDGE rows without an entry

One line per row: `<id>: <reason>`. "Seen" means observed in the running QA engine (Electron renderer in the harness Chromium).

KNOWLEDGE-018: nothing visible in a still; the live graph calms in place (particles and settle time), no text or layout change. Seen: cycling the chip in KNOWLEDGE-PERF changes only the chip and a toast.
KNOWLEDGE-020: the "system resources" guard card appears only while the host CPU verdict is blocked (load over about 90 percent); the QA engine cannot be told to report it. One take under host load 65 caught it: `/home/alex/laparity-captures/KNOWLEDGE/stills/sysblocked-load65-KNOWLEDGE-PERF-before.png` (card, "Show what's using resources", "Re-check"). Not repeatable on a quiet host. App rows APPC-128 and APPC-130 are the same state.
KNOWLEDGE-042: needs Windows Hello or Touch ID hardware; the Linux QA engine reports no device-unlock provider.
KNOWLEDGE-043: same, device unlock enrolled needs hardware.
KNOWLEDGE-046: error states need the engine's personal-store call to fail; the QA engine does not fail on demand and the harness cannot inject a failure.
KNOWLEDGE-047: the "top N of M nodes" cap needs more nodes than the performance tier's cap; the scripted fake agent learns four.
KNOWLEDGE-086: picker error toasts need the KG registry to fail; not producible.
KNOWLEDGE-106: pending purchase resumes after the browser sign-in deep link; needs a real account and browser.
KNOWLEDGE-107: owned pack download from a signed URL; needs a real entitlement.
KNOWLEDGE-108: pack busy guard and progress toast need a pack to be importing; no pack can be installed (no real pack, file chooser is the native shell's).
KNOWLEDGE-109: pack install success toast; same.
KNOWLEDGE-110: pack failure toasts; same.
KNOWLEDGE-120: import confirm toast needs a ChatGPT, Claude or Gemini export folder inside the engine home; the harness restores the engine folder before every entry and has no file-writing step, and no UI path produces such an export (only the Obsidian vault export, which is not a chat export). The chooser and the "Couldn't read that export" refusal are in KNOWLEDGE-IMPORT-PICKER and KNOWLEDGE-IMPORT-BAD.
KNOWLEDGE-121: import pill "Importing chat history"; same reason (also APPA-219 to APPA-226).
KNOWLEDGE-122: import completion toast; same.
KNOWLEDGE-136: device unlock button in Settings; hardware.
KNOWLEDGE-150: legacy CUI warning needs CUI facts in the main store from before isolation; only an old store file can hold them.
KNOWLEDGE-155: device unlock block in Settings; hardware, and the Linux QA engine renders no block.
KNOWLEDGE-156: device unlock not-supported notes render only when a provider exists; Linux has none, so nothing shows. Confirm in the KNOWLEDGE-SET-PERSONAL take.
KNOWLEDGE-161: automatic device unlock at launch; hardware and a launch of the Electron shell.
KNOWLEDGE-169: engine-only, pre-settle of the layout; nothing visible after settling.
KNOWLEDGE-170: layout reuse on reopen; the positions are the same either way, nothing visible distinguishes it.
KNOWLEDGE-171: physics steps; engine-only.
KNOWLEDGE-173: double-click on the canvas re-fits; the harness has no double-click step.
KNOWLEDGE-175: zoom level of detail needs a graph large enough that labels hide when zoomed out; the harness has no wheel step and the fake agent's graph has four nodes.
KNOWLEDGE-178: draft nodes appear only while Knowledge World crafting is running; the World is a separate 3D scene (see KNOWLEDGE-WORLD for the button).
KNOWLEDGE-179: reduced-motion and calm mode hide particles; not distinguishable in a still.
KNOWLEDGE-180: idle animation loop parks; engine-only.
KNOWLEDGE-185: sector proportions and jitter in Orbit; engine-only maths, visible only as part of the Orbit still.
KNOWLEDGE-194: double-click on empty Orbit space resets the camera; the harness has no double-click step.
KNOWLEDGE-195: Orbit camera remembered per graph; needs a rotate, close and reopen with a visible comparison; the harness cannot compare two states in one still.
KNOWLEDGE-197: draft rings in Orbit need Knowledge World crafting; see KNOWLEDGE-178.
KNOWLEDGE-200: reduced-motion Orbit snaps instead of tweening; not visible in a still.
