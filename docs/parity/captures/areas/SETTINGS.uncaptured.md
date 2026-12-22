# SETTINGS rows not filmed

Rows not in any entry of SETTINGS.manifest.json. Reasons are assigned by wording; each row is still open for a hand check.

## needs a real provider or credentials, or an agent secret request the scripted fake agent does not make (30)

- SETTINGS-045 When omp's warning text cannot be read, the fixed copy is shown with "LUCID could not read omp's own
- SETTINGS-047 Gated paste step: "Finish in your browser, then paste the code here", copy.paste text, input "Paste 
- SETTINGS-085 Model pill dot turns amber (needs-login) while any sign-in is lost, even after "Not now"
- SETTINGS-113 Credentials are identified by at most their last 4 characters; PEM armor lines are stripped first
- SETTINGS-115 Credential listing merges engine entries with not-yet-migrated safeStorage entries; with the engine 
- SETTINGS-119 "Can a credential be stored?" check reports engine-vault availability; vault-needing UI says "Vault 
- SETTINGS-120 Engine-vault replies that fail MAC checks are refused: "the engine vault reply (HTTP n) is not authe
- SETTINGS-126 A Creator endpoint or remote-target credential is read from LUCID_CREATOR_TARGET_<REF>
- SETTINGS-132 Secret dialog "A secret is needed": "<requester> asks for <name>. In its words:" plus the agent's pu
- SETTINGS-135 Eye button "Show or hide what you pasted" toggles masking
- SETTINGS-136 "Save to vault" button stores the value (field cleared at once) in the engine vault (source agent-re
- SETTINGS-137 Enter in the single-line field saves
- SETTINGS-138 Escape cancels the request
- SETTINGS-139 "Cancel" button ends the request unanswered (agent gets "cancelled")
- SETTINGS-140 Replace confirmation checkbox "Replace my saved <label (ends in xxxx)>"; without it: "This replaces 
- SETTINGS-141 "Choose a key file": native picker "Choose the file for <name>" (Key files: pem, key, json, crt, p8,
- SETTINGS-143 "Use a text file instead": wait step "<Notepad/TextEdit/your text editor> opened an empty private fi
- SETTINGS-145 The watcher polls every 500 ms, reads a save stable across two polls (UTF-8 or UTF-16), zeroes and d
- SETTINGS-147 Leftover `lucid-secret-*` temp folders from a crash or kill are wiped at engine start; own folders a
- SETTINGS-148 Enter-step errors "Nothing was captured. Paste it again, or use a text file instead." and "<error>. 
- SETTINGS-149 Every 3 s the dialog checks the request is still pending; if not it closes with toast "Secret reques
- SETTINGS-150 Stored confirmation "<label> is in the vault as <ENV> (ends in xxxx). <how>"
- SETTINGS-153 "Skip" closes; "Save answer" shows a done step with the outcome sentence and "Close" (fallback "Your
- SETTINGS-155 Note "Copying secrets to another manager is an Enterprise feature. Your answer is still remembered."
- SETTINGS-158 If the dialog fails to render, the text file opens instead: toast "The secret dialog failed to open,
- SETTINGS-159 Pressing Stop on the agent withdraws its request and the open dialog closes
- SETTINGS-503 Providers are left out of omp with a reason: "disabled", "basic auth is not yet supported", "needs a
- SETTINGS-562 Picker Login row opens by default when no chat provider is configured
- SETTINGS-678 Toast "Import refused" / "{reason}. Nothing in the file was changed." when the vault write fails
- SETTINGS-697 An unreadable vault changes no env; one log line "[vault] engine-side credentials not applied: {prob

## needs real data or state the QA engine lacks (model list, vault entries, .env file, sign-in) (22)

- SETTINGS-048 After the code is sent, the card shows copy.waiting ("Code sent. Waiting for Google… This card updat
- SETTINGS-117 Legacy vault on disk: `~/.omp/lucid-cred-vault/<ref>.bin` + `<ref>.meta.json` (mode 0600); Creator f
- SETTINGS-118 Store refuses without OS encryption ("os-encryption-unavailable"), with a bad ref ("invalid-ref") or
- SETTINGS-411 No provider connected: warm poll settles at once and the status bar stops showing "Loading models"
- SETTINGS-485 Pasted-secret guard: "a <PEM private key \
- SETTINGS-506 Metadata-only local-agent manifest local-agent-manifest.json (schema lucid.local-agent-manifest/1: v
- SETTINGS-517 /goal cost estimate "~$X · ~N tokens · N loops", tooltip "Estimated run cost\
- SETTINGS-520 Picker search "Search N models…" filters by id and display name; empty state 'No models match "q"'
- SETTINGS-524 "Favorites" section above the families (collapsible, count) listing starred models in curated order;
- SETTINGS-525 Per-row star toggle, tooltip "Star\
- SETTINGS-527 Session Share guests see only favorites plus the current model (the full list when there are no favo
- SETTINGS-536 Hover card Intelligence stars and token-expense rating inferred from the shared capability tier when
- SETTINGS-543 Composer model chip dropdown: the same family list, stars and pending rows, plus a refresh button (t
- SETTINGS-566 Vault list loads when Settings opens (GET /api/vault/list with the UI token) and is repainted in pla
- SETTINGS-574 Last-4 badge "••••abcd" with tooltip "Last 4\
- SETTINGS-585 "Remove" button per row with tooltip "Remove\
- SETTINGS-586 Confirm toast "Remove this secret?" / "{ref} is deleted from the vault. Anything that uses it stops 
- SETTINGS-587 After removal: toast "Secret removed" (ok) or "Already gone" (info) with the ref, then a list refres
- SETTINGS-651 Field "Application (client) id", shown only for client-secret auth
- SETTINGS-655 "Cancel edit" button resets the form to Add mode (visible only while editing)
- SETTINGS-670 Row status badge: "new", "already stored", "replaces stored" (warn); or a blocked reason badge "empt
- SETTINGS-677 Toast "Nothing selected" / "Tick the names to move into the vault."

## engine-only behavior or persistence with nothing on screen (7)

- SETTINGS-065 Repair CLI `bun run tools/omp_auth_reenable.ts <provider-id> [agent.db]` clears a stale logout flag:
- SETTINGS-125 Meeting Hub token reaches the engine as LUCID_MEETING_HUB_TOKEN
- SETTINGS-502 A provider's secret reaches omp only as env var LUCID_LP_<ID>_KEY on the omp child, referenced by na
- SETTINGS-519 Family header click collapses/expands the section; state persists in localStorage "lucid.model-fam-c
- SETTINGS-526 Favorites persist in localStorage "lucid.model-favs", capped at 24 (oldest dropped); stars of tempor
- SETTINGS-541 No-response restart hint: strong "If you just signed in, your cloud providers may still be loading. 
- SETTINGS-548 First-run modal "Connect an AI provider" with "Connect a provider" (opens hub) and "I'll do it later

## needs hardware, GPU service or a platform other than Linux (10)

- SETTINGS-134 Masked value field (password input, or textarea for pem/json), aria "Secret value", help "Copy the k
- SETTINGS-509 GPU sandbox self-heal: on the 2nd fatal GPU child death before the first window renders, the app rel
- SETTINGS-510 Persistent flag file gpu-sandbox-off.flag in userData ("GPU sandbox disabled <iso> after N GPU child
- SETTINGS-511 engine.log line "[gpu-watchdog] <iso> GPU child gone reason=<r> exitCode=0xC0000022 death #N -> rela
- SETTINGS-512 Launch argument --disable-gpu-sandbox is honored and carried across the relaunch
- SETTINGS-513 Visualize quality chip names the detected GPU in Auto mode ("Auto · <tier> (RTX 4070)"); tooltip add
- SETTINGS-514 GPU class (from the WebGL renderer, Chromium feature status, GL string or PCI vendor id) drives the 
- SETTINGS-515 Fleet Orbit picks Lite automatically on a software renderer or when WebGL is missing (shared probe)
- SETTINGS-534 Apple on-device models (apple/...) listed only when the engine runs on macOS
- SETTINGS-568 Status note when the vault is OK: "Sealed with AES-256-GCM under a key held by {Windows DPAPI \

## needs a real provider connection or a controlled network outage (13)

- SETTINGS-395 Status-bar network segment right of the context ring: dot plus "84 ms" / "Slow <lat>" / "Unstable <n
- SETTINGS-396 Boot standby text in the segment: "Connecting to the LUCID engine…", "Waiting for a stable network…"
- SETTINGS-397 Segment tooltip "<title>\
- SETTINGS-398 Network popover: tone title, detail, round-trip sparkline (failed bars red), rows Provider host, Las
- SETTINGS-399 Popover "Getting ready" checklist: LUCID engine, Stable network, Models, Settings
- SETTINGS-400 Popover "Check now" button probes immediately
- SETTINGS-401 Warning toasts during an outage are held (security notices never are); held count badge on the segme
- SETTINGS-402 Poll cadence: 3 s while unsettled, 20 s when stable, 60 s when hidden; reprobe on OS online/offline 
- SETTINGS-403 Engine probe: HEAD to the active model's provider host without credentials, any HTTP answer counts a
- SETTINGS-405 Network stand-by card replaces a failed reply: "Waiting for a stable connection" or "LUCID is still 
- SETTINGS-406 Stand-by "Send now" and "Stop waiting" buttons; "Sent again."; auto-resend once stable, at most 2 ti
- SETTINGS-407 Offline send hold: Send while offline keeps the prompt and attachments in a stand-by card ("You are 
- SETTINGS-409 Model list re-loaded once the link stabilizes during boot (at most every 15 s); engine probe recover

