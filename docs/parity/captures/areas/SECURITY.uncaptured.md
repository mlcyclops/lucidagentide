# SECURITY rows not captured (part: panel, policy, exec)

Slice: SECURITY-001 to 135, 240 to 249, 266 to 271. One line per row not covered by an entry in
SECURITY.part-panel.manifest.json. "Managed run" means the separate run under a private /etc overlay holding
/etc/lucidagentide/managed-config.json (see the entries' prerequisite); start_qa_fleet.mjs drops every LUCID_* variable,
so LUCID_MANAGED_CONFIG never reaches the engine.

SECURITY-002: nothing visible on screen; and start_qa_fleet.mjs strips LUCID_* from the engine env, so the env-var path cannot even be exercised (tried: read start_qa_fleet.mjs env filter).
SECURITY-003: nothing visible on screen (a writable policy file only makes the app run unmanaged; there is no indicator).
SECURITY-004: nothing visible on screen (malformed file reads as unmanaged, no indicator).
SECURITY-005: other platform (Windows Group Policy registry).
SECURITY-006: other platform (GPO flat registry values).
SECURITY-007: nothing visible on screen in the QA engine (Commit refusal on a damaged policy needs the Fleet commit panel with a real repo hook run; the refusal is an audit event, not a distinct screen).
SECURITY-009: tried in design: requireEmail removes Skip from the first-run email prompt, which the harness clears off camera by clicking Skip, so the run cannot start; needs a harness first-run path that types an email.
SECURITY-011: needs the Electron shell (updates are only possible in a packaged app; the browser renderer never shows the update button either way).
SECURITY-012: nothing visible on screen (per-command auto-run ceiling has no settings control in the renderer; the managed run sets maxAutoTier but no screen shows it).
SECURITY-013: nothing visible on screen (danger-mode refusal happens in the engine; with disableDangerMode the dialog still lists the choice, and exec is blocked anyway by requireIsolation in the managed run).
SECURITY-014: real provider/credentials (model allow/deny routing only shows when a provider with real models is connected).
SECURITY-017: other platform (Windows sandbox switch).
SECURITY-018: other platform (Windows sandbox folder grants).
SECURITY-019: other platform (the Add folder buttons and their lock note render only where the Windows sandbox is available).
SECURITY-020: not tried: requireFips makes every crypto op fail closed (vault, sessions), which would break the shared QA run for every other managed entry; nothing on screen beyond the failures.
SECURITY-023: not tried in the managed run: workspaceRoots confines workspace selection and would put the QA workspace itself at risk for the other managed entries.
SECURITY-028: nothing visible on screen beyond the collab refusal captured in SECURITY-MANAGED-COLLAB (bind allowlist checks run when the relay starts, which allowServe false already forbids).
SECURITY-029: needs a second machine/relay to join (relay connect allowlist refusal).
SECURITY-031: nothing visible on screen (the SIEM accordion subtitle is fixed text; the managed sink is engine config).
SECURITY-032: nothing visible on screen in the QA engine (skill publishing needs a skill registry flow the QA engine has no skills for).
SECURITY-033: nothing visible on screen (read-only commands auto-run without a dialog; absence of a prompt).
SECURITY-035: scripted fake agent has no catastrophic command: every ask step in desktop/scripts/fleet_demo/scripts/*.json is a plain or compound command (bun run ..., git push -u, git tag && git push), so the HIGH-RISK dialog variant never appears.
SECURITY-036: nothing visible on screen (classification result only; no script pipes curl into python).
SECURITY-042: nothing visible on screen (file under ~/.omp).
SECURITY-043: managed run has requireIsolation, so exec is blocked before the denylist applies; scripted agent never runs curl; nothing distinct on screen.
SECURITY-044: scripted fake agent has no eval tool step.
SECURITY-046: scripted fake agent runs no officecli command; classification has no screen.
SECURITY-047: belongs with the /goal loop dial (Goal form, peer part SECURITY bell/goal); engine verdicts not on screen.
SECURITY-048: belongs with the /goal loop dial (peer part); the managed clamp shows there if at all.
SECURITY-049: nothing visible on screen (unattended block happens in a /goal loop with no prompt).
SECURITY-050: nothing visible on screen (auto-answered omp elicitation).
SECURITY-051: scripted fake agent has no catastrophic command (see 035).
SECURITY-052: scripted fake agent has no browser/web_search/fetch tool step (step kinds: say, think, read, search, edit, create, bash, ask, task, join, usage, pause), so the egress dialog never opens.
SECURITY-053: as 052 (egress dialog).
SECURITY-054: as 052 (egress dialog).
SECURITY-055: as 052; also the current dialog no longer offers an "always ask" choice (EGRESS_OPTIONS in desktop/acp_backend.ts).
SECURITY-056: as 052 (egress dialog).
SECURITY-057: as 052 (egress dialog).
SECURITY-058: nothing visible on screen (file under ~/.omp).
SECURITY-059: as 052 (local-file egress dialog).
SECURITY-061: nothing visible on screen (auto-allow of a whitelisted site is the absence of a prompt; and no scripted web step).
SECURITY-066: nothing visible on screen (audit reason text; the 5-minute timeout path is not walkable in a stills run).
SECURITY-067: needs the Electron shell (OS "Needs you" notifications; the managed run sets features.agentNames false but the renderer shows no reason).
SECURITY-068: needs the Electron shell (the blocked-reason strings only feed OS notifications; grep shows no renderer consumer).
SECURITY-069: real provider/credentials and a Creator cloud provider under real CUI lockdown (lockdown cannot be turned on without an AskSage key).
SECURITY-070: as 069.
SECURITY-071: as 069.
SECURITY-072: needs a DGX enclave endpoint (hardware).
SECURITY-073: as 069.
SECURITY-074: as 069.
SECURITY-075: nothing visible on screen (HTTP API).
SECURITY-091: not reachable: the Security snapshot always carries the sandbox state by the time the panel paints in the QA engine.
SECURITY-092: the QA harness strips bwrap from PATH (the scripted agent cannot run inside bubblewrap), so the panel always shows the disclosed passthrough; seen by hand with bwrap on PATH (isolated via Linux bubblewrap), not capturable in the harness.
SECURITY-094: other platform (Windows sandbox off).
SECURITY-095: other platform (Windows container fallback causes).
SECURITY-097: as 092 (mediated egress row only when isolated).
SECURITY-098: as 092 (network-off row only when isolated without proxy).
SECURITY-099: as 092, and needs a refused subprocess DNS/CONNECT.
SECURITY-100: as 092 (empty reach-outs line shows only when isolated).
SECURITY-101: other platform (Windows).
SECURITY-102: other platform (Windows).
SECURITY-103: other platform (Windows).
SECURITY-104: other platform (the policy lock row renders only where the Windows sandbox control is available; on Linux the managed run shows exec blocked instead).
SECURITY-105: other platform (Windows sandbox switch toasts).
SECURITY-106: other platform (Windows MXC).
SECURITY-107: other platform (Windows MXC).
SECURITY-108: other platform (Windows MXC).
SECURITY-109: other platform (Windows folder picker grant).
SECURITY-110: other platform (Windows).
SECURITY-111: other platform (Windows).
SECURITY-112: other platform (Windows).
SECURITY-113: other platform (Windows UAC).
SECURITY-114: other platform (folder lock row renders only with the Windows sandbox available).
SECURITY-115: other platform (directory grants exist only with the Windows sandbox).
SECURITY-116: other platform (Windows).
SECURITY-117: other platform (Windows legacy grants).
SECURITY-118: nothing visible on screen (boot-time import, stderr).
SECURITY-119: other platform (the Always allowed list renders with the Windows sandbox control).
SECURITY-120: other platform (sandbox_grant_dir on Windows).
SECURITY-121: nothing visible on screen (file).
SECURITY-122: nothing visible on screen (launch-time grants, log line).
SECURITY-123: other platform (MXC launch).
SECURITY-124: nothing visible on screen in the QA engine (needs a workspace holding the LUCID data folder; the harness owns the workspace).
SECURITY-130: nothing visible on screen (acks file; the visible acks are 266 to 270).
SECURITY-132: real provider/credentials (lockdown routing needs an AskSage key).
SECURITY-134: real provider/credentials (voice refusals under real lockdown).
SECURITY-135: nothing visible on screen (egress exemption under lockdown).
SECURITY-249: belongs elsewhere (Executive role Trivia Wire, SHELL/PLAY status bar), and needs live defense trade press feeds (network).
SECURITY-266: the Quarantine review and Approval queue fill from the harness provenance DB, which the omp gate extension writes; the scripted fake agent never loads that extension, so no rows exist (tried: KB import blocks land in Live blocks, not in these queues).
SECURITY-267: as 266 (needs two or more queue rows).
SECURITY-268: as 266 (reviewed shelf needs reviewed rows).
SECURITY-270: as 266 (findings come from the same provenance DB; the Mark seen button appears only with findings).

# SECURITY part "bell": rows not captured

Slice: SECURITY-136 to 236 and 254 to 265 (the inventory has no SECURITY-237 to 239 or 250 to 253).
Entries: SECURITY.part-bell.manifest.json. Run B entries (INCIDENT-*, CUI-*) need the seed watcher beside the
capture: docs/parity/captures/areas/SECURITY.fixtures/bell-seed-watch.mjs (seeds 7 incident records with the product's own
incident_store into the snapshot's data root, and keeps `govconCui` out of the engine settings so the first-run
gov question is asked again on reload). No harness change.

- SECURITY-136: nothing visible on screen. Host/origin guard on every engine request; a refused request never reaches the window.
- SECURITY-137: nothing visible on screen. Per-launch UI token and agent token checks on /api; no UI.
- SECURITY-145: nothing visible on screen. The goal panel only offers controls valid for the goal's state, so "There is no fleet goal." and "The goal is already <status>." come back only from a direct API call; tried every control in SECURITY-GOAL-CONTROLS, none produces them.
- SECURITY-147: nothing visible on screen in a true state. The heartbeat line and dot are on every goal still, but the harness pins the page clock to fixed_time 2026-01-15 while the engine stamps beats with the real time, so the age is negative and the liveness always reads "dead" (harness defect, see report). alive/late cannot be shown without a harness change.
- SECURITY-149: nothing visible on screen. Per-lane spend is charged from usage events; the scripted agent's quick scripts report no cost, so the goal's spend stays $0.00.
- SECURITY-152: nothing visible on screen. The verification turn for "$ " command checks runs in the agent's session; the board only shows "verifying". Needs a command check the fake agent can answer with a strict JSON verdict, which its scripts do not produce.
- SECURITY-153: needs live data the scripted fake agent cannot produce: a failed acceptance check to feed back and retry.
- SECURITY-157: nothing visible on screen. Engine restart during a task turn; the harness restarts the engine only between entries.
- SECURITY-158: needs Electron shell. Separate BrowserWindow (partition lucid-remote-spokes-admin); Remote Agents is also a paid add-on (plugin_catalog "remote-spokes", available false) the QA engine lacks.
- SECURITY-159: needs Electron shell. Admin window bounds file.
- SECURITY-160: needs Electron shell. Admin window navigation policy.
- SECURITY-161: needs Electron shell. Admin window reuse.
- SECURITY-163: needs real provider/credentials. The QA fake broker (fake_auth_broker.ts) prints a loopback URL and no code, the engine blanks a non-allowlisted URL, so the card says the device sign-in did not start (shown in SECURITY-DEVICE-LOGIN); a real XXXX-XXXX code needs omp's broker against auth.openai.com.
- SECURITY-164: nothing visible on screen. Allowlist check on the device URL.
- SECURITY-177: needs live data the scripted fake agent cannot produce: a toast showing while the dropdown is open. The harness dismisses launch toasts, and no step after a spawn raises one while the bell is open.
- SECURITY-178: nothing visible on screen. 3 s poll and focus refresh.
- SECURITY-180: needs managed policy (build flavor the QA engine lacks). Regulated posture with agent names hidden; start_qa_fleet.mjs drops every LUCID_* variable of the caller, so LUCID_MANAGED_CONFIG cannot reach the engine.
- SECURITY-182: needs live data the scripted fake agent cannot produce: a running tool call silent long enough to be "likely stuck"; every scripted step finishes in seconds.
- SECURITY-185: needs live data the scripted fake agent cannot produce: a turn that ends in error.
- SECURITY-186: nothing visible on screen. The absence of an item after answering an approval or a Stop.
- SECURITY-187: nothing visible on screen. Replace/cap/drop rules of the inbox store (one agent in every bell entry).
- SECURITY-188: nothing visible on screen. 1.5 s fleet look and restart baseline.
- SECURITY-189: nothing visible on screen. attention-inbox.json persistence.
- SECURITY-190: nothing visible on screen. 403 for agent and query tokens.
- SECURITY-191 to 194: needs Electron shell. OS desktop notifications.
- SECURITY-195: needs Electron shell (OS notification title) and managed policy.
- SECURITY-196: needs Electron shell. OS notification suppression.
- SECURITY-197: needs Electron shell. Clicking an OS notification.
- SECURITY-198: needs Electron shell. Main-process 2 s poll.
- SECURITY-211: needs live data the scripted fake agent cannot produce: an automatic engine/agent recovery that succeeds without recording an incident.
- SECURITY-221: nothing visible on screen in the QA engine. The engine always builds the issue link for the LUCID repository, so isIncidentIssueUrl never refuses it; no seeded record can change the link (it is rebuilt on read).
- SECURITY-222: needs Electron shell. "Show report file" is rendered only when bridge.canShowInFolder() (desktop); absent in the browser view (see SECURITY-INCIDENT-SUBMIT).
- SECURITY-226: nothing visible on screen. Files under <data root>/incidents (the seed watcher writes them with the product's incident_store).
- SECURITY-228: nothing visible on screen. Redaction rules inside the report text.
- SECURITY-229: nothing visible on screen. Keep-newest-20 pruning.
- SECURITY-230: nothing visible on screen. Report record of kind unclean-shutdown (its notice headline is under SECURITY-212).
- SECURITY-232 to 235: nothing visible on screen. Report records per kind (their notice headlines are under SECURITY-212).
- SECURITY-236: nothing visible on screen. engine.log lines.
- SECURITY-257: needs managed policy (build flavor the QA engine lacks) for the auto-record path; the second-launch skip shows nothing.
- SECURITY-263: needs real provider/credentials. Save & turn on Lockdown with a key loads AskSage gov models from api.civ.asksage.ai; no real key and no provider calls in captures.
- SECURITY-213: transient "Restoring your previous session" notice; it is gone before the first still (the launch settles first).
- SECURITY-215, SECURITY-216: other startup outcomes; one launch shows one outcome, and the seeded run shows the restored one (SECURITY-214).
- SECURITY-224: copy error toasts; the report is readable and the clipboard works in headless Chromium.
- APPA-400: the "Tool call quarantined" toast is wired to agent gate blocks; a knowledge import block shows no such toast, and the scripted agent raises none.
