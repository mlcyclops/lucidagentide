# CHAT rows not captured (one per line: id, reason)

CHAT-002: needs a managed policy with attachments off; the policy is read from /etc/lucidagentide/managed-config.json (root-owned) or LUCID_MANAGED_CONFIG, and start_qa_fleet.mjs:106 drops every LUCID_* variable before it starts the QA engine, so the "+" is always shown (seen in every CHAT-PLUS-* still)
CHAT-009: Ctrl+U clicks a hidden <input type=file> (attach_ui.ts:659-670 pickFiles), which opens the OS file picker; the native dialog is not part of the renderer page and the harness has no file-chooser step; not yet tried in the running app: probe entry CHAT-ATT-PROBE-PICKERS (/home/alex/laparity-captures/CHAT/att-fixtures/CHAT.att-probe.manifest.json) is written and validated but captures were stopped before it ran
CHAT-010: pasting files needs files on the clipboard (attach_ui.ts:675 clipboardFiles); the harness has no clipboard step and a key Control+V pastes only what the page itself copied, which is never a file
CHAT-011: the drop highlight appears only for a drag whose DataTransfer types include "Files" (attach_ui.ts:683 hasFiles); the harness drag is mouse events only; probe CHAT-ATT-PROBE-PICKERS (drag across main.center) written, not run (captures stopped)
CHAT-012: needs a folder dropped from the OS file manager (DataTransfer entry isDirectory); harness drag carries no files
CHAT-013: "+" > Add folder opens the OS folder picker (webkitdirectory input), so the notice cannot be reached; probe CHAT-ATT-PROBE-PICKERS (click Add folder) written, not run (captures stopped)
CHAT-015: only the Markdown icon is reachable: the one file source the browser-run renderer can produce is Preview Pick element, which always makes picked-element-N.md (preview_pick.ts:345); pdf, word, sheet, slides, code and image icons need files from the OS picker, clipboard or a drop
CHAT-018: needs a managed policy with attachments off (see CHAT-002) and a file added through the OS picker, clipboard or drop
CHAT-019: needs a file over 25 MB from the OS picker, clipboard or drop; a picked element's Markdown is a few KB (pick capped HTML)
CHAT-021: needs a file the browser cannot read (OS picker or drop of a vanished file); not producible from the page
CHAT-022: needs .doc/.xls/.ppt/.exe/.dll/.msi/.zip files from the OS picker, clipboard or drop; the pick source always makes a .md
CHAT-023: needs .docx/.xlsx/.pptx/.pdf/.ts and other files from the OS picker, clipboard or drop; the pick source always makes a .md
CHAT-024: needs a managed policy that lowers the limits (see CHAT-002)
CHAT-034: adoptStagedIds runs only on a Fleet lane bar or the Visualize bar (fleet_grid.ts:2216, viz_view.ts), whose files come only from their own "+" picker, paste or drop; Pick element attaches to the main composer only (app.ts:19316), and the missing-file note also needs a staged copy expired after 7 days
CHAT-035: needs an image file from the clipboard or a drop; the browser build's Pick attaches no screenshot (capture is null outside Electron, app.ts:19315)
CHAT-036: needs 7 images or an image over 12 MB from the clipboard or a drop (see CHAT-035)
CHAT-037: needs a staged image thumbnail (see CHAT-035)
CHAT-038: the scripted fake agent never returns a tool-result image: no "image" content in desktop/scripts/fleet_demo/scripts/*.json, and fake_acp_agent.ts only counts prompt images (line 76) and echoes "[images: N]" as text
CHAT-039: needs an inline tool-result image (see CHAT-038)
CHAT-040: needs an inline tool-result image to open in Preview (see CHAT-038)
CHAT-048: nothing visible on screen: the note goes through POST /api/interject into the engine's interject store, which only the agent's own interject extension drains (app.ts:4193, 4234); no renderer code lists pending operator notes (grep of desktop/renderer for api/interject finds only the POST)
CHAT-054: nothing visible on screen: dev.ts:4159 reroutes the "Add an Anthropic, OpenAI, or Gemini API key ..." result through the omp util session (`/Add an Anthropic/.test(r.error)`), so the card shows the util-session answer (CHAT-TLDR, no keys set) or "Could not explain right now ...", never this text; tried TLDR on the release-notes approval card with no keys.
CHAT-055: nothing visible on screen: the same reroute (dev.ts:4159, `r.lockdown`) sends the locked request to the util session, so the card shows its pin error or answer, never EXPLAIN_LOCKDOWN_REFUSAL; turning CUI lockdown on also needs an AskSage account (real provider credentials).
CHAT-056: real provider credentials: the Edit image card is proposed by the Ask Lucid model and Confirm calls GPT Image / Nano Banana / Grok Imagine with that provider's key; the QA fake agent never proposes an edit_image action (no such step in desktop/scripts/fleet_demo/scripts) and the harness has no step that attaches an image file.
CHAT-063: hardware (mic): getUserMedia is refused in the harness Chromium (CHAT-MIC-CLICK, CHAT-MIC-ASK show Microphone blocked), so no dictation session starts on any bar and there is none to end.
CHAT-064: hardware (mic): no session starts (Microphone blocked), so no utterance is recorded or transcribed.
CHAT-065: hardware (mic): the silence auto-stop runs only inside a live session; none starts (Microphone blocked).
CHAT-066: hardware (mic): capture constraints and the 16 kHz WAV re-encode run only on a granted stream; nothing visible on screen besides that.
CHAT-067: hardware (mic): the waveform chip (.ct-wave) is unhidden only by a started session; clicking Dictate and Ctrl+D in the composer and Ask Lucid only gave Microphone blocked.
CHAT-068: hardware (mic): the Listening toast follows a granted getUserMedia; in the harness the same click shows Microphone blocked instead.
CHAT-069: another platform: "No microphone" shows only when navigator.mediaDevices, MediaRecorder or AudioContext is missing; Chromium on the loopback engine (a secure context) has all three, so the click always reaches getUserMedia (CHAT-MIC-CLICK).
CHAT-071: hardware (mic): the warning needs a recorded utterance (blob >= 1400 bytes) whose transcription failed; no recording starts (Microphone blocked).
CHAT-072: hardware (mic): button of the CHAT-071 toast, which needs a recorded utterance; also needs a whisper-server binary (the QA engine has none, see CHAT-091).
CHAT-073: hardware (mic): button of the CHAT-071 toast, which needs a recorded utterance.
CHAT-074: hardware (mic): reached from the CHAT-071 toast only; starting Whisper also needs a whisper-server binary the QA engine lacks.
CHAT-075: hardware (mic): conversation-mode auto-send fires when a dictation session ends on silence; Ctrl+G turns the mode on (CHAT-VOICE-CONV-KEY) but its mic open is refused.
CHAT-076: real provider credentials: clips are queued only when the TTS engine returns audio; every engine needs a key (ElevenLabs, OpenAI) or a running local server (Kokoro on :8880, dots.tts), and the QA engine has none (CHAT-SPEAK-FAIL shows the failure instead).
CHAT-080: hardware (mic and audio out): needs a reply spoken to its natural end (a working TTS engine) and then a granted mic; neither exists in the harness.
CHAT-082: hardware (mic and audio out): the approval prompt is spoken through TTS and answered by voice; TTS returns nothing in the QA engine and the mic is refused, and the card itself is the same visual card as without voice.
CHAT-083: hardware (mic and audio out): spoken text only, needs a working TTS engine (see CHAT-082).
CHAT-084: hardware (mic and audio out): spoken text only, needs a working TTS engine (see CHAT-082).
CHAT-085: hardware (mic): the verdict is a transcribed utterance; no session starts (Microphone blocked), so "Approved by voice" never labels a card.
CHAT-086: hardware (mic and audio out): reprompt is spoken after a transcribed "yes"; needs mic and TTS.
CHAT-087: hardware (audio out): the 14-band spectrum animates from the speech element's audio; no engine in the QA run returns audio, so the strip and panel canvases stay flat (CHAT-SPEAK-DOCK shows them at rest).
CHAT-091: build flavor: Install & start is disabled because the QA engine resolves no whisper-server (desktop/whisper is empty, none on PATH, start_qa_fleet drops LUCID_WHISPER_BIN; the packaged app bundles one); enabling it means downloading the binary and model from the internet.
CHAT-092: nothing visible on screen: this machine is capable (the readout in CHAT-SETTINGS-VOICE recommends a tier), and the picker offers only tiny, base and small, so neither the constrained-machine nor the unoffered-tier message can be asked for from the UI.
CHAT-094: nothing visible on screen: the size and content checks run inside a model download, which needs Install & start (disabled, see CHAT-091) and a real network response.
CHAT-095: build flavor: adoption happens when Whisper starts while a server already listens on 9111; start needs the whisper-server binary the QA engine lacks.
CHAT-096: build flavor: the Stop button replaces Install & start only while the server runs; the server cannot start without a whisper-server binary (CHAT-091).
CHAT-097: build flavor: Remove is listed only for downloaded models; the QA home has none and downloading needs Install & start (disabled, CHAT-091).
CHAT-098: build flavor: autostart at launch needs a resolvable whisper-server; the QA engine has none, and the launch itself is engine-side with nothing on screen.
CHAT-100: build flavor: staging downloads the pinned whisper-server from the internet when Install & start runs; that button is disabled in the QA engine (CHAT-SETTINGS-VOICE), and the staging shows nothing beyond the install progress.
CHAT-101: nothing visible on screen: Whistle asset resolution and download happen in the engine on first word-alignment or Whistle STT use (dev.ts ensureWhistleDir); no renderer view shows it, and Whistle STT needs a mic.
CHAT-102: nothing visible on screen: `bun run whistle` is a packaging CLI step in desktop/, not part of the app.
CHAT-104: needs the Electron shell: a chat link opens through openAppLink -> bridge.openExternal (OS browser); in the browser renderer it falls back to window.open, a separate tab the still cannot show, and target=_blank/rel=noopener are attributes with nothing on screen. The link itself renders in CHAT-MD-RENDER.
CHAT-108: nothing to show with the QA engine: answer sections need an assistant answer with ## headings or --- rules (shouldSectionize, answer_sections.ts:56); grepped every fake-agent script answer (desktop/scripts/fleet_demo/scripts/*.json "say" steps), none has one, and a user prompt never sectionizes (app.ts:1145).
CHAT-117: needs an image in the composer: the harness has no clipboard, drag or file-chooser step, and Preview Pick element attaches only a Markdown file in the browser build (its screenshot is Electron-only, app.ts:19315; checked with ChatAttach).
CHAT-118: no entry in this part: the only harness path to a file in the composer is Preview > Pick element (a Markdown file, browser build), which part att's entry CHAT-ATT-PICK-QUEUE walks into a staged pill with ".q-files 1 file" (docs/parity/captures/areas/CHAT.part-att.manifest.json); the row is covered there once that entry is captured.
CHAT-126: nothing visible on screen: a carried note is prefixed to the prompt the engine sends (interject_store.ts carryPendingNotes, CARRIED_MARKER); the user bubble shows only the typed text and the session title strips it.
CHAT-128: no harness step can cut the engine stream mid-turn (steps are navigate, click, hover, drag, type, scroll, key, wait_for, settle); navigate reloads the page and takes the adopt path instead (CHAT-TURN-ADOPT).
CHAT-129: same as CHAT-128: the stream must end without done and without a re-attach; the harness cannot drop the socket.
CHAT-130: nothing visible on screen: the 15 s heartbeat pings are NDJSON keep-alives (desktop/chat_stream.ts); their effect is the absence of a drop.
CHAT-132: needs a slow engine start: the Reconnect button (#ctReconnect) shows only when the engine does not answer the boot status probe; the harness boots a ready engine before it loads the page.
CHAT-144: needs a real omp: the output-window line needs a tool result omp cut (spillFromRawOutput on rawOutput, acp_backend.ts:1473); the scripted fake agent never reports a cut result.
CHAT-146: nothing visible on screen: the overlay is written into the omp config at spawn (desktop/result_window_overlay.ts) and needs a local-provider model.
CHAT-150: needs two real agents writing one file: write claims are taken by omp's write hook (desktop/write_claims.ts); the fake agent's edit steps are replayed tool calls that write nothing, so no claim is ever held.
CHAT-159: needs over 100 non-self-test sessions on disk; the QA engine starts with none and each one costs a full fake-agent chat turn (about 10 s each, over 15 min in one entry), and the harness has no step that seeds session files. Paging line "Showing the newest N of M." only paints when total > PAGE (100, timeline_dock.ts:31,315)
CHAT-162: nothing visible on screen: engine-only file write of ~/.omp/lucid-turns.jsonl (desktop/turns_log.ts:31-111); no renderer code reads lucid-turns (grep desktop/renderer: no hit); listed in docs/parity/engine-behaviors.md:42
CHAT-165: nothing the harness can supply: the error needs a >9 MB image chosen through the hidden <input type=file id=bgFile>; the harness step kinds (navigate, click, hover, drag, type, scroll, key, key_down, key_up, wait_for, settle) have no file chooser input.
CHAT-166: nothing visible on screen: ChatGate is used only in desktop/acp_backend.ts (engine side, grep finds no renderer reference); background extraction just waits, with no indicator.
CHAT-167: needs a real provider: the segment is fed only by POST /api/usage/limits/report (dev.ts:3491, agent token) from omp's usage_capture_extension reading real rate-limit headers; the fake ACP agent never posts there (grep usage/limits/report over harness/mcp/testing and desktop/scripts/fleet_demo: no hit)
CHAT-168: needs a real provider: colour levels need rate-limit readings near a quota (same feed as CHAT-167, empty on the QA engine)
CHAT-169: needs a real provider: the hover tip belongs to the usage segment, which never mounts without a reading (CHAT-167)
CHAT-170: needs a real provider: no usage segment to focus without a reading (CHAT-167)
CHAT-171: needs a real provider: the popover opens from the usage segment, absent without rate-limit headers (CHAT-167)
CHAT-172: needs a real provider: honesty note and Refresh live in the usage popover (CHAT-171)
CHAT-173: nothing visible on screen: background polling of /api/usage/limits; on the QA engine every poll returns an empty view, so the status bar never changes (checked usage_meter_seg.ts:32-52)
CHAT-174: needs a real provider: the budget pill needs an API key for the active model's provider plus cached subscription budgets (state.memory.budgets, read from omp's own rate-limit cache); saving a key would also let the opt-in live probe call the provider, which this capture must not do
CHAT-175: needs a real provider: providerBudgetRows lists state.memory.budgets, which omp fills only from a real subscription provider's cached usage reports; the QA home has none, so no budget row renders (app.ts:14804, 5027)
CHAT-178: nothing visible on screen: meterRows/toolRows/modelRows (token_meter.ts:222-320) have no caller in desktop/renderer (grep: only their definitions; fleet_grid.ts:83 imports fmtTokens, fmtUsd, meterBadge, newMeter, onUsage only), so no token popover exists in the running app
CHAT-179: needs the real omp judgment extension: the trace window is created only on a "judgment" stream event (app.ts:3265) from reports POSTed to /api/judgment/trace (dev.ts:4272); the fake ACP agent and its scripts never post one (grep judgment/trace over harness/mcp/testing and desktop/scripts/fleet_demo: no hit). Not run in the app (captures stopped by the lead before the first run)
CHAT-180: needs the real omp judgment extension: the detail block is the expanded trace window of CHAT-179
CHAT-181: needs the real omp judgment extension: the settled summary is the trace window of CHAT-179 after finish()
CHAT-185: needs a real local provider that fails as judge twice: the "Not asked any more" list reads the judge-failure ledger, written only from failed judgment reports (dev.ts:4269-4278), which the fake agent never sends
CHAT-186: nothing visible on screen: a non-persistence rule in desktop/thinking_governance.ts (what is learned or exported); a still cannot show an absence
CHAT-211: needs the engine to stop answering mid-entry; the harness cannot stop or stall the QA engine during an entry's steps
CHAT-217: needs a nameless clipboard blob (paste); the harness has no clipboard step
CHAT-218: nothing visible on screen beyond the chip disappearing (CHAT-ATT-PICK-CHIP walks the x removal); the discarded late result and the deleted engine copy are engine-side, and a picked Markdown file stages in well under the time a click takes
CHAT-220: nothing visible on screen: the one-at-a-time order needs several files added in one go (picker, paste or drop); every Pick adds a single file, so there is never a second file waiting
CHAT-221: needs an .svg or .heic file from the OS picker, clipboard or drop
CHAT-226: needs a folder dropped from the OS file manager onto Ask Lucid; harness drag carries no files
CHAT-227: needs a Fleet lane queued prompt with files (see CHAT-034) and the engine down during Update
CHAT-228: needs a Fleet lane queued prompt with files (see CHAT-034) and a managed policy change (see CHAT-002)
CHAT-230: lane-turn file chips come only from files on the Fleet lane card's own bar (fleet_grid.ts:2156 run.turns files), which takes files only from its "+" picker, paste or drop; Pick element always attaches to the main composer
CHAT-257: needs turn-length history: the overrun and whole-prompt ETA wording needs earlier turns and helper runs on record (DurationHistory) with the experimental estimate on; every entry starts from a fresh engine copy with no history.
CHAT-258: needs a state the QA engine cannot reach: Push now's "no workspace folder" route needs state.workspace.current empty; the engine always has a workspace and Settings > Workspace only switches folders (workspace.ts setWorkspace ignores a missing path).
CHAT-261: nothing visible on screen: where a push from a worktree lane creates its worktree (mainCheckoutCwd) is a path on disk; the lane card and badge show only the lane name and branch.
CHAT-269: nothing visible on screen. The adopted criteria only change the checker's prompt (desktop/acp_backend.ts:2884 criteriaBlock); the renderer keeps them in adoptedCriteria (app.ts:17533) and never displays them. The scripted fake checker cannot echo them back. Tried: Pre-Flight Adopt as goal in CHAT-GOAL-PREFLIGHT; only the toast "the checker will grade against your criteria" shows, which is CHAT-199.
CHAT-270: needs a real provider: "<Name> not reported" is a usage segment label (CHAT-167), absent without readings
CHAT-271: needs a real provider: percent precision shows only in the usage segment/popover with readings near a limit
CHAT-272: needs a real provider: needs an Anthropic allowed_warning rate-limit header
CHAT-273: needs a real provider: display names show only for providers that reported rate-limit headers, in the usage popover
CHAT-274: needs a real provider: reset and seen-ago phrasing lives in the usage popover (CHAT-171)
CHAT-252: transient: "Reading the transcript..." is gone before the still on the QA engine's small sessions (CHAT-TL-SESSIONS loading still showed the loaded transcript)
