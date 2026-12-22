FLEET-004 | drag the dock header: the harness step set has no drag (pointer down, move, up)
FLEET-005 | resize the dock from an edge: needs a drag step, which the harness lacks
FLEET-006 | dock re-clamps on window resize: needs the app window resized (Electron shell); the harness has a fixed 1440x900 viewport and no resize step
FLEET-017 | "fleet offline": engine-only failure state; the QA engine cannot be made to stop answering mid-take
FLEET-043 | board change failure toast: needs the engine to refuse a board change; the QA engine accepts every valid change
FLEET-044 | boards reload every 10 s / board deleted elsewhere: engine-only background, needs a second client editing boards; nothing on screen to film
FLEET-045 | gone agents pruned off boards once a minute: engine-only background, nothing on screen
FLEET-049 | Side by side edge drag: needs a drag step, which the harness lacks
FLEET-050 | double-click a card edge: the harness has no double-click step
FLEET-051 | Free layout card resize: needs a drag step, which the harness lacks
FLEET-052 | drag a card by its grip to reorder: needs a drag step, which the harness lacks
FLEET-057 | Remote section: needs a remote hub with spokes connected; the QA engine has none
FLEET-063 | health chip probed/recovered: needs the harness health monitor to act on a silent lane; the scripted fake agent never goes silent long enough
FLEET-064 | quiet Nm chip: needs 90 s+ with no output mid-turn; no scripted agent pauses that long
FLEET-081 | Restart this agent on a dead/stuck lane: needs a lane process to die or stall; the scripted agent does neither
FLEET-082 | Stop command on a likely-stuck tool call: needs a stuck tool call; the scripted agent has none
FLEET-083 | waiting-for-a-file line: needs two workers writing the same file under the file lock; not scriptable with the fake agent
FLEET-086 | catch-up jump buttons: need the transcript scrolled up mid-stream; the harness has no scroll/wheel step
FLEET-087 | transient card note for refused actions: needs an engine refusal of a lane action; the QA engine does not refuse the actions reachable here
FLEET-090 | stage failure note: needs a slow engine that times out the stage request; engine-only failure state
FLEET-091 | busy-lane notice: a send/busy race that cannot be timed from the harness
FLEET-096 | paste images into a lane composer: the harness has no clipboard paste step
FLEET-098 | lane file chip tray: files are added through the OS file dialog, paste or drop, none of which the harness can drive
FLEET-099 | drop files onto a lane card: the harness has no drag-and-drop step
FLEET-100 | Ctrl+U opens the OS file picker: a native dialog outside the renderer (Electron shell / OS)
FLEET-116 | real provider: Ask Lucid must propose the open_view orbit action, which needs a live model; the QA engine has none
FLEET-130 | engine-only behavior with nothing on screen: the frame-rate guard measures 2 s of frames once per session and only stores a verdict; its only visible effect is Lite mode, shown under FLEET-129 in FLEET-HUBMAP-EMPTY
FLEET-133 | add-on: remote spoke lines need the hub add-on with remote spokes, absent in the QA engine
FLEET-146 | engine-only timing: likely stuck needs a tool call quiet past the stuck threshold; no QA script has a stalled call
FLEET-147 | engine-only data: the estimate shows only after enough recorded turn history on this machine; a fresh QA engine has none
FLEET-154 | engine race: the refusal needs a turn to start between the X click and the stop call; no deterministic UI path
FLEET-159 | engine-only timing: needs the goal heartbeat to reap an agent that went silent mid-turn; the scripted agent never goes silent
FLEET-169 | add-on: the remote hub row needs the hub add-on with remote spokes
FLEET-170 | add-on: Remote task shows only for a hub that may drive and has remote spokes (hub add-on)
FLEET-171 | add-on: remote spoke nodes need the hub add-on with remote spokes
FLEET-174 | unreachable in the product: the Recover button (the only way into the panel) is hidden when the ledger has no past, archived or hidden agents, so the empty text never shows; reported as a product defect
FLEET-139 | not shown: the hub's repo chip stayed hidden in the FLEET-HUBMAP-EMPTY take (sample-platform is a git repo); needs a check once captures resume, possible product defect
FLEET-205 | needs the CUI notice, which shows only under AskSage lockdown; the QA engine has no lockdown build flavor
FLEET-206 | needs an agent in a repo with a hosted (GitHub) remote; the QA workspace has no remote and a clone needs network and credentials
FLEET-211 | transient: openVitals awaits a status poll before painting, so the empty state shows only if the engine has never listed the lane; not reachable from the UI
FLEET-220 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-221 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-222 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-223 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-224 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-225 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-226 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-227 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-228 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-229 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-230 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-231 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-232 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-233 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-234 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-235 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-236 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-237 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-238 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-239 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-240 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-241 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-242 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-243 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-244 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-245 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-246 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-247 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-248 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-249 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-250 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-251 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-252 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-253 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-254 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-255 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-256 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-257 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-258 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-259 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-260 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-261 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-262 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-263 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-264 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-265 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-266 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-267 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-268 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-269 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-270 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-271 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-272 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-273 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-274 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-275 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-276 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-277 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-278 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-279 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-280 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-281 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-282 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-283 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-284 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-285 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-286 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-287 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-288 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-289 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-290 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-291 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-292 | needs the Remote Agents (remote-spokes) add-on and a hub with enrolled remote agents; the QA engine has no such plugin (GET /api/remote-spokes answers plugin: missing, rail button hidden)
FLEET-300 | random timer: the first glance fires 5 to 55 s after the rail shows (glanceDelay), not triggerable from the UI within a 5-20 s take
FLEET-301 | calm mode only shows as a working Agent figure that stops stepping on the minimal perf tier or OS reduced motion; the QA engine has no long-running working Agent to compare and the capture browser cannot toggle OS reduced motion (engine-only behavior with nothing distinct in a still)
FLEET-302 | scroll arrows only appear with more Agents than fit the 900 px rail (about 14); every Agent beyond Main needs a full Change folder copy in setup, and the browser storage that holds them leaks into every later entry (harness keeps one Chromium profile per run); not filmed in this slice
FLEET-303 | drag-to-reorder needs a pointer drag; the harness has no drag step (click, hover, type, key, wait_for, settle only)
FLEET-320 | Activate failure needs a lane spawn the engine refuses (missing folder or sustained load); the QA engine starts every lane and no UI path deletes an Agent's folder while it stays on the rail
FLEET-337 | Stop shows only while a folder copy is still cancellable; the QA sample repo copies in well under the 400 ms progress poll, so the button never appears
FLEET-345 | refusal needs CPU or memory held at 90%+ for 30 s on the host (hardware load); not reproducible on purpose
FLEET-411 | engine-only pruning when a lane is dismissed; no distinct on-screen state beyond the card leaving
FLEET-412 | engine-only: boards file ~/.omp/fleet-boards.json on disk, nothing on screen
FLEET-413 | needs a corrupted boards file on disk; no UI path writes one
FLEET-419 | goal task cancel x has no accessible name (data-tip only, product a11y defect); not in an entry
FLEET-421 | engine-only: goal file ~/.omp/lucid-fleet-goal.json on disk, nothing on screen
FLEET-427 | needs panning or orbiting Agent Worlds with a pointer drag; the harness has no drag step
FLEET-430 | buddy calm needs the minimal render tier; visually a still buddy, nothing distinct in a still (engine-only behavior with nothing on screen)
FLEET-432 | buddy drag needs a pointer drag; the harness has no drag step
FLEET-433 | persistence across an app restart of dragged positions; needs a drag first (no drag step) and a restart
FLEET-434 | double-click reset; the harness has no double-click step and there is no dragged position to reset
FLEET-440 | error state needs the ideas request to fail after the bubble is open; the QA fake agent always answers the buddy prompt (09_buddy_ideas.json), so no UI path makes it fail
FLEET-441 | withheld state needs lane context that fails the security scan; the scripted QA lanes produce clean context
FLEET-442 | empty state needs the ideas model to answer zero ideas; the QA fake agent always answers three
FLEET-445 | needs an idea run with no workspace open; the QA engine always has the sample workspace and no UI path closes it
FLEET-446 | needs the worktree spawn to fail (non-git folder); the QA workspace is a git repo
FLEET-452 | keyboard focus kept on the same bubble button across a repaint; nothing distinct on screen in a still or clip
FLEET-457 | spin-up walker hides the buddy only while an agent handshake is slow; the QA fake agent starts at once (QA_AGENT_START_MS is not settable through the harness)
FLEET-458 | engine-only polling cadence, nothing distinct on screen
FLEET-459 | relayout on window or card resize; the capture viewport is fixed and card resize needs a drag
FLEET-469 | real provider: ideas come from a smaller model on a real provider; purpose steering is in the engine prompt (agent_buddy_service.ts:71-75), nothing on screen
FLEET-471 | not recorded: entry FLEET-SPINUP-MAIN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-472 | not recorded: entry FLEET-AGTRAIL-FLEETSTART is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-473 | not recorded: entry FLEET-AGTRAIL-WORLDSTART is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-474 | not recorded: entry FLEET-SPINUP-MAIN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-475 | not recorded: entry FLEET-SPINUP-SLOW is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-476 | not recorded: entry FLEET-SPINUP-MAIN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-477 | not recorded: entry FLEET-SPINUP-MAIN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-478 | engine fault: needs a lane that errors or is stopped while starting; the QA fake agent always starts
FLEET-479 | not recorded: entry FLEET-SPINUP-MAIN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-480 | screen-reader only: aria-live announcement, nothing on screen
FLEET-483 | not recorded: entry FLEET-TAKEOVER-IDLE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-484 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-485 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-486 | not recorded: entry FLEET-TAKEOVER-BUSY-NOW is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-487 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-488 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-489 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-490 | engine fault: a queued handoff that fails after the turn ends
FLEET-491 | not recorded: entry FLEET-TAKEOVER-BUSY-QUEUE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-492 | engine fault: Main must refuse to stop its turn for about 10 s
FLEET-493 | engine fault: a folder Main cannot open
FLEET-494 | engine fault: the handoff lane must fail to start
FLEET-495 | not recorded: entry FLEET-TAKEOVER-IDLE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-496 | not recorded: entry FLEET-TAKEOVER-IDLE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-497 | not recorded: entry FLEET-AGTRAIL-FLEETSTART is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-498 | not recorded: entry FLEET-AGTRAIL-WORLDSTART is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-499 | engine fault: the engine must refuse a Fleet or world session
FLEET-500 | engine fault: a world session whose node never appears within 45 s
FLEET-515 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-516 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-517 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-518 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-519 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-520 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-521 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-522 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-523 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-524 | not recorded: entry FLEET-LUCIDROLE-ENTER is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-525 | not authored: leaving the LUCID Agent role needs a second role switch after FLEET-LUCIDROLE-ENTER; capture stopped before it was added
FLEET-527 | harness has no drag step: resizing from the left edge is a pointer drag
FLEET-531 | not recorded: entry FLEET-ABUILD-BRANCHEDIT is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-533 | not recorded: entry FLEET-ABUILD-VALIDATE is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-534 | not recorded: entry FLEET-ABUILD-TOOLS is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-535 | not recorded: entry FLEET-ABUILD-TOOLS is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-536 | not recorded: entry FLEET-ABUILD-TOOLS is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-537 | not recorded: entry FLEET-ABUILD-TOOLS is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-539 | needs a recorded agent run; FLEET-ABUILD-RUN (the only way to make one) was not recorded
FLEET-540 | needs a missing or corrupt trace file on disk; the UI cannot produce it
FLEET-542 | not recorded: entry FLEET-ABUILD-TEMPLATES is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-544 | not recorded: entry FLEET-ABUILD-TEMPLATES is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-548 | needs an agent that declares a credential: bundled templates declare none, other sources are Import (OS file chooser) or a chat-drafted spec from a real provider; the vault is Electron-only (the take shows the desktop-only note)
FLEET-549 | needs an agent that declares a credential (see FLEET-548)
FLEET-550 | needs a shared agent with provisioning guidance, loaded through Import (OS file chooser)
FLEET-552 | not recorded: entry FLEET-ABUILD-RUN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-553 | not recorded: entry FLEET-ABUILD-RUN is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-554 | not recorded: entry FLEET-ABUILD-EXPORT is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-555 | not recorded: entry FLEET-ABUILD-EXPORT is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-556 | OS file chooser: Import opens the native file picker (input type=file)
FLEET-557 | not recorded: entry FLEET-ABUILD-EXPORT is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-558 | not recorded: entry FLEET-ABUILD-EXPORT is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-560 | not recorded: entry FLEET-ABUILD-TEMPLATES is authored in the manifest, capture stopped by owner order before it was recorded
FLEET-569 | needs a real provider: only a live model calls the agent_builder_open tool after the /agent interview; the scripted QA agent never does
FLEET-571 | engine-only behavior with nothing on screen: localStorage lucid.agents.v1 persistence across an app restart
FLEET-581 | engine-only behavior with nothing on screen: the 30 s scheduler tick; its visible result (a run) is in FLEET-JOBSHEET-RUN
FLEET-590 | engine-only behavior with nothing on screen: cron evaluation in local time; its output is the next-fire text in FLEET-JOBSHEET-CREATE
FLEET-592 | engine-only behavior: lane revival from the ledger happens inside the scheduler; no distinct screen beyond a history line
FLEET-593 | needs the job's folder deleted outside LUCID at fire time; nothing in the app can do that
FLEET-594 | needs the jobs store file edited by hand outside LUCID after arming
FLEET-599 | engine-only behavior with nothing on screen: ~/.omp/lucid-scheduled-jobs.json write and file mode
FLEET-600 | engine-only behavior with nothing on screen: cross-process fire claim between two engines
FLEET-602 | engine-only behavior with nothing on screen: security audit records of job start/end
FLEET-604 | needs the OS scheduler: the QA engine runs with LUCID_JOB_OS_TASKS=0 so no launchd/systemd/Task Scheduler task is ever registered
FLEET-606 | build flavor the QA engine lacks: refusal shows only on AppImage, portable, translocated, temp-folder or MSI/Store installs
FLEET-607 | engine-only behavior at launch: legacy armed job without an arm record is disarmed at engine start
FLEET-608 | needs the OS scheduler (LUCID_JOB_OS_TASKS=0 on the QA engine): removing an OS task has nothing to remove
FLEET-609 | CLI run by an OS task or cloud trigger (`lucid job wake`), not a UI surface
FLEET-610 | engine-only behavior: wake timing after an accepted `lucid job wake`
FLEET-611 | engine-only behavior: headless wake-spawned engine shutdown
FLEET-612 | engine-only behavior with nothing on screen: arm key derivation from the vault or job-arm.key
FLEET-619 | engine-only timer: the in-app automation timer fires at the earliest one minute after enabling; the enable itself is in FLEET-GOALAUTO-SAVE
FLEET-620 | engine-only behavior on the automation tick (agent automation gate); agent automations need a trusted saved Builder agent run on the timer
FLEET-635 | the QA workspace copies in well under a second, so the Stop button (shown only while a copy is still cancellable) never appears
FLEET-636 | needs two folder changes running on one folder at once; the QA copy finishes before a second can start
FLEET-638 | engine-only behavior with nothing on screen: git worktree repair after a Move
FLEET-639 | needs a crash mid folder change and a restart (journal recovery at engine start)
FLEET-651 | build flavor the QA engine lacks: versioned lane runtime copy is made only on a packaged install
FLEET-652 | engine-only log lines from the packaged-install lane runtime copy
FLEET-653 | build flavor the QA engine lacks: lane runtime cleanup runs only on a packaged install
FLEET-654 | build flavor the QA engine lacks: held lane Python overlay applies only on a packaged install
FLEET-655 | non-Linux platform: Windows ALL APPLICATION PACKAGES grant
FLEET-658 | needs a git repository with no commits; the QA workspace is committed and the app cannot make an empty repo
FLEET-659 | needs git itself to fail or a refused repo config key in the QA repo; not reachable from the app
FLEET-660 | engine-only cleanup after the engine refuses a worktree spawn; nothing on screen beyond the refusal
FLEET-661 | needs a remote controller (second machine) starting a lane
FLEET-662 | engine-only behavior with nothing on screen: snapshot commit on close of a worktree lane
FLEET-663 | needs a nested git repository or populated submodule inside a worktree lane; the scripted agent never makes one
FLEET-664 | needs git status/add/commit to fail inside the worktree; not reachable from the app
FLEET-669 | needs a diff over 4000 lines per file or 4 MB total; the scripted agents write small files
FLEET-670 | needs a pointer drag in the gutter; the capture harness has no drag step (click, hover, type, key only)
FLEET-677 | needs a lane turn started by another client while the grid is open; the harness drives one tab
FLEET-686 | needs remote computers (spokes) on boards
FLEET-703 | role picker shows only on first run; the harness clears it with Skip before the snapshot every entry starts from, so no entry can reach it
FLEET-722 | engine data: every QA fake-agent tool call carries code or input, so no chip without a body (no chevron) is ever drawn
FLEET-723 | engine data: no QA script emits a diff over 400 rows, so the "[truncated: N more rows]" note never appears
FLEET-724 | engine data: no QA script emits a command over 4 KB, so the "[truncated: N more characters]" note never appears
FLEET-727 | needs a pasted image; the harness has no clipboard-image paste step
FLEET-728 | needs files attached through the lane "+" menu, which opens the OS file picker (Electron shell / native dialog)
FLEET-730 | engine data: QA scripts never fail a turn (Deny and Cancel both end cleanly with no error line)
FLEET-737 | needs an older persisted lane transcript with "[ran: ...]" lines (pre-L7 record format); the QA engine starts empty
FLEET-739 | Agent Worlds node panel: the lane node is a 3D canvas object with no accessible role or name, so no step can open it
FLEET-743 | background race (draft typed while Update is in flight); not reproducible with scripted steps
FLEET-745 | Steer button lives on the Agent Worlds node panel staged chip (the Fleet card shows Push now instead); same canvas reach problem as FLEET-739
FLEET-752 | needs a pasted image in the lane composer; the harness has no clipboard-image paste step
FLEET-753 | needs pasting an unsupported or oversized image; the harness has no clipboard-image paste step
FLEET-755 | drag of the card right edge; the harness has no drag step
FLEET-756 | drag of the card bottom edge; the harness has no drag step
FLEET-758 | drag a card header to reorder; the harness has no drag step
FLEET-761 | needs a pre-L12 saved layout in localStorage at launch; the QA engine starts with none and steps cannot seed storage
FLEET-762 | drag of the floating dock's north or west edge; the harness has no drag step
FLEET-764 | drag of a card edge in Side by side; the harness has no drag step
FLEET-782 | drag from the gutter "+" across rows; the harness has no drag step
FLEET-783 | Shift-click / Shift-drag; the harness click step has no modifier keys and there is no drag step
FLEET-759 | needs an app restart; a "navigate" step inside a live take crashed the harness screenshot loop (Page.captureScreenshot: Not attached to an active page), so reload persistence is not filmed
FLEET-772 | same as FLEET-759: group persistence needs a reload, which crashes the live-take screenshot loop
FLEET-794 | QA fixture gap: the sample repo is committed clean and the scripted fake agent never writes files, so Review changes has no diff lines to put notes on Untried route: edit a file through the IDE editor's Save (/api/editor/save, dev.ts:7196) in setup to make the lane folder dirty
FLEET-795 | QA fixture gap: the sample repo is committed clean and the scripted fake agent never writes files, so Review changes has no diff lines to put notes on (and needs the agent to change noted lines afterwards) Untried route: edit a file through the IDE editor's Save (/api/editor/save, dev.ts:7196) in setup to make the lane folder dirty
FLEET-796 | QA fixture gap: the sample repo is committed clean and the scripted fake agent never writes files, so Review changes has no diff lines to put notes on Untried route: edit a file through the IDE editor's Save (/api/editor/save, dev.ts:7196) in setup to make the lane folder dirty
FLEET-797 | QA fixture gap: the sample repo is committed clean and the scripted fake agent never writes files, so Review changes has no diff lines to put notes on Untried route: edit a file through the IDE editor's Save (/api/editor/save, dev.ts:7196) in setup to make the lane folder dirty
FLEET-799 | QA fixture gap: the sample repo is committed clean and the scripted fake agent never writes files, so Review changes has no diff lines to put notes on; also needs an app restart Untried route: edit a file through the IDE editor's Save (/api/editor/save, dev.ts:7196) in setup to make the lane folder dirty
FLEET-800 | engine/renderer-only: notes pruning has nothing on screen
FLEET-801 | needs Electron shell: lane preview snapshots come from capturePage (app.ts:12059 bridge.isElectron gate)
FLEET-802 | needs Electron shell: thumbnails are made from capturePage shots (app.ts:12059)
FLEET-803 | needs Electron shell: the snapshot strip only fills from capturePage shots (app.ts:12059)
FLEET-804 | needs Electron shell: no snapshot thumbnails without capturePage (app.ts:12059)
FLEET-857 | harness gap: per-layout card sizes are set by dragging card edges; the harness has no drag step
FLEET-859 | harness gap: narrowing the dock needs a pointer drag on its edge; the harness has no drag step
FLEET-861 | harness gap: dock edge drag; the harness has no drag step
FLEET-862 | hardware: needs a microphone for Dictate
FLEET-863 | engine/renderer-only: discarding saved notes of a removed lane has nothing on screen
FLEET-865 | engine timing: needs the engine to hold a prompt in staging under load; the QA engine confirms at once
FLEET-869 | engine fault: needs the engine to error or refuse a send; no fault injection on the QA engine
FLEET-870 | engine timing: needs a parallel push still starting when the second Push now lands
FLEET-871 | engine fault: needs an unresponsive engine or unreadable staged item
FLEET-872 | engine timing: needs the source agent to start the chip as its next turn in the same instant as Push now
FLEET-873 | engine/renderer-only: drain pause while a push is in flight has nothing distinct on screen
FLEET-875 | engine fault: needs the new agent to error on its first turn; the fake agent always takes it
FLEET-876 | needs image attachments staged on a busy agent; file chooser upload is not a harness step
FLEET-877 | engine timing: the scripted fake agent's tool calls finish in seconds, never flat long enough for the amber pill
FLEET-881 | OS key store fault: needs the vault write to fail; Remember is left off so no token reaches the host keyring
FLEET-884 | engine fault: needs the transcript read to fail after a followed turn
FLEET-885 | OS key store fault: needs the vault write to fail (see FLEET-881)
FLEET-888 | real provider: needs a slow real clone from a reachable remote
FLEET-897 | real provider: picking a GitHub repo needs the GitHub CLI signed in
FLEET-904 | engine timing: needs a tool call flat for the stuck threshold; scripted calls finish in seconds
FLEET-909 | not attempted before the stop order: needs to drive an agent from a hub that is not on screen (a second session with its own agent)
FLEET-915 | filesystem fault: needs a file to change during the copy
FLEET-916 | filesystem fault: needs a full disk or unreadable file
FLEET-917 | filesystem fixture: needs a socket or pipe inside the folder; nothing in the UI can make one
FLEET-918 | filesystem fixture: needs a leftover staging folder beside the target
FLEET-919 | non-Linux platform: Windows locked-folder message
FLEET-920 | filesystem fault: needs the rename to fail
FLEET-921 | filesystem fault: needs the settings write to fail
FLEET-922 | filesystem fault: needs a cross-drive move with a locked file
FLEET-938 | engine-only: managed policy jobs.enabled=false stops firing; nothing on screen beyond the switch note
FLEET-940 | engine-only: the automation kind field is stored by createAutomation; no screen shows the kind as such
FLEET-941 | OS key store fault: needs the vault master key to be unavailable
FLEET-942 | engine-only: corrupt job-arm.key fixture, refusal is in the engine
FLEET-943 | engine-only: two engines racing for the fallback key
FLEET-944 | OS key store fault: needs a host with no OS key store
FLEET-945 | engine-only/CLI: lucid job wake nonce check
FLEET-946 | build flavor: needs a Creator-flavor engine sharing the store
FLEET-947 | engine-only/CLI: legacy armed job wake refusal
FLEET-948 | engine-only/CLI: wake audit row
FLEET-949 | engine-only: /api/engine/shutdown refusals
FLEET-950 | engine-only: wake-spawned engine token handling
FLEET-951 | engine-only/CLI: cloud wake templates
FLEET-952 | engine-only: OS task reconcile at engine start
FLEET-953 | engine-only: needs the LUCID install moved or updated
FLEET-954 | registers real OS scheduled tasks on the host for armed jobs; not done from a capture run
FLEET-955 | engine-only: needs the OS to refuse a task re-register
