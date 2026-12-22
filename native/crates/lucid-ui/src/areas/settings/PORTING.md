# Settings area: porting notes

Source: `desktop/renderer/settings_nav.ts`, the Settings parts of `desktop/renderer/app.ts` (`settingsShell`, `setCard`, `openSettings`, `openSettingsTo`, `closeSettings`, `showSettingsCat`, `renderSetNav`, `applySettingsLayout`, `initSettingsChrome`, the `sec*` card builders), the `settings_*`, `config_*`, `personal_*`, `gov_*`, `sec_*`, `sandbox_*`, `net_*`, `budget_*`, `usage_*`, `token_*`, `perf_*`, `system_*`, `gpu_*` modules, and `styles.css` (`#settings`, `.set-*`). Inventory: `origin/parity/inventory` `docs/parity/inventory.md` (PR #921), areas SETTINGS and SECURITY.

## How rows were assigned

SETTINGS and SECURITY hold 911 rows. A row is taken here when the first renderer file it cites is one of this module's files or only `app.ts`, or when it cites no renderer file and its location is in Settings. Rows whose first renderer file belongs to another plan.md module stay with that module: vault (126: `vault_*`, `secret_*`), providers (119: `provider_*`, `model_*`, `local_*`, `mcp_*`, `relogin`), jobs (40: `attention_*`, `incident_*`, `recovery_*`), fleet (3: `mini_*`) and five single rows of other modules. 246 rows describe only engine or Electron main-process code (`desktop/*.ts` outside `renderer/`, no Settings location): the engine stays TypeScript, so they are not ported here; the card that shows their result closes them with it.

Taken: 372. Done in PR 1: 27. Left: 345.

## Quirks kept from the original

- Search ranks a title that starts with the first word above one that merely contains every word, so "vault" lists "Vault destinations (Enterprise)" before "Credential vault" (`searchSettings`).
- Search matches substrings, so "key" also finds "keys" and "api key" finds the vault card through "keys".
- `parseSettingsLayout` and `parseSettingsCat` are case-sensitive: "PANEL" is the window, "Overview" is not a category.
- A deep link to the unlisted `asksageQuota` strip resolves to Models with that id as the card, though the strip has no header to scroll to.
- Esc clears the search only while the search box has focus and holds text (`app.ts:8220`); elsewhere Esc closes Settings even with text in the box.
- Choosing a category resets the body scroll only when the category changes; the original also resets it on a click of the category already shown.

## Gaps the area cannot close alone

- Panel geometry (SETTINGS-164): the original docks a 560 px panel on the right with no scrim. The shell draws every overlay as a centered modal, so the area draws the panel arrangement (nav in a row on top) inside it. Needs an overlay placement hook in the shell.
- Persisted layout and last category (SETTINGS-172, SETTINGS-173): the original keeps them in localStorage. The Rust app has no preferences store an area can reach yet; state lives for the window.
- Focus trap and focus return (SETTINGS-169, SETTINGS-170), scrim click (SETTINGS-165) and other fly-outs closing Settings (SETTINGS-195) belong to the shell overlay.
- Command palette entries "Settings: <card>" (SETTINGS-197 to SETTINGS-228): the palette lives in the shell; `SettingsArea::open_to` is the deep link they call once the shell can reach the area.

## PR 1: Frame: navigation, search, layouts, card frame, deep links (this PR) (68 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-199 | Settings card "Notifications" (sub "needs you · sound · per kind") in the Appearance category, searchable b... | planned |
| SETTINGS-162 | Settings overlay with header "Settings" (sliders icon), opening over every panel without closing them (flee... | done |
| SETTINGS-163 | Window layout (default): large centered modal window with categories on the left, dimmed scrim behind, aria... | done |
| SETTINGS-164 | Side panel layout: full-height right panel over the other panels, no scrim, not modal | partial: arrangement only, placement needs the shell |
| SETTINGS-165 | Clicking the scrim closes Settings (window layout) | planned |
| SETTINGS-167 | Header layout toggle button: sidebar icon "Side panel" or square icon "Window", with its tip | done: short text instead of the icon (no icon renderer in the kit), same accessible names |
| SETTINGS-168 | Esc closes Settings; with text in the search box Esc clears the search first; an open child overlay or popo... | done |
| SETTINGS-169 | Tab and Shift+Tab focus trap inside the window layout | planned |
| SETTINGS-170 | On close, focus returns to the control that opened Settings and the previously lit rail button lights again... | planned |
| SETTINGS-171 | On open, keyboard focus lands on the active category in the nav | done |
| SETTINGS-172 | Settings layout choice persisted in localStorage `lucid.settings.layout` | planned |
| SETTINGS-173 | Last-viewed category remembered in localStorage `lucid.settings.category`; a deep link overrides it | planned |
| SETTINGS-175 | Category "Overview" (gauge icon, blurb "What's connected") | done |
| SETTINGS-176 | Category "Workspace & profile" (folder icon, "Folder, name, personalization") | done |
| SETTINGS-177 | Category "Models & providers" (spark icon, "Providers, gateway, local models") | done |
| SETTINGS-178 | Category "Connectors" (plugins icon, "MCP servers and remote agents") | done |
| SETTINGS-179 | Category "Knowledge" (graph icon, "Semantic search") | done |
| SETTINGS-180 | Category "Security & secrets" (shield icon, "Vault, .env import, whitelist") | done |
| SETTINGS-181 | Category "Voice" (volume icon, "Read aloud and dictation") | done |
| SETTINGS-182 | Category "Appearance" (eye icon, "Theme, background, layout") | done |
| SETTINGS-183 | Category "Developer" (logs icon, "Logs and diagnostics") | done |
| SETTINGS-184 | Selecting a category shows only that category's section (h2 heading = category label, its cards in fixed or... | done |
| SETTINGS-185 | Search box "Search settings" (search icon) in the header; typing swaps the nav for matching cards | done |
| SETTINGS-186 | Search results: each hit shows the card title plus its category label; every word must appear in the title,... | done |
| SETTINGS-187 | Search empty state "No setting matches “<query>”." | done |
| SETTINGS-188 | Enter in the search box clears it and opens the first hit | done |
| SETTINGS-189 | Clicking a search hit clears the search and deep-links to that card | done |
| SETTINGS-190 | Deep link: opens the card's category, expands the card, smooth-scrolls it to the top, flashes it (about 1.6... | done |
| SETTINGS-191 | Collapsible cards: header button with title, sub and chevron; every card starts collapsed; open state kept... | done |
| SETTINGS-192 | Loading skeleton (two shimmer bars) in each card until its data arrives | planned |
| SETTINGS-193 | Progressive hydration: each card fetches independently and is swapped in place (the old content stays until... | planned |
| SETTINGS-195 | Opening another fly-out (e.g. Creator Studio) closes Settings | planned |
| SETTINGS-197 | Command palette entry "Settings: What's connected" (deep link) | planned |
| SETTINGS-198 | Command palette entry "Settings: Workspace" | planned |
| SETTINGS-199 | Command palette entry "Settings: Profile" | planned |
| SETTINGS-200 | Command palette entry "Settings: Personalization" | planned |
| SETTINGS-201 | Command palette entry "Settings: Providers" | planned |
| SETTINGS-202 | Command palette entry "Settings: AskSage gov gateway" | planned |
| SETTINGS-203 | Command palette entry "Settings: Local Providers" | planned |
| SETTINGS-204 | Command palette entry "Settings: More providers" | planned |
| SETTINGS-205 | Command palette entry "Settings: Restricted-origin models" | planned |
| SETTINGS-206 | Command palette entry "Settings: Subagents" | planned |
| SETTINGS-207 | Command palette entry "Settings: Judgment" | planned |
| SETTINGS-208 | Command palette entry "Settings: Token compression" | planned |
| SETTINGS-209 | Command palette entry "Settings: Quick connect" | planned |
| SETTINGS-210 | Command palette entry "Settings: MCP connectors" | planned |
| SETTINGS-211 | Command palette entry "Settings: Remote agents" | planned |
| SETTINGS-212 | Command palette entry "Settings: Chrome browser relay" | planned |
| SETTINGS-213 | Command palette entry "Settings: Semantic search" | planned |
| SETTINGS-214 | Command palette entry "Settings: Credential vault" | planned |
| SETTINGS-215 | Command palette entry "Settings: Vault destinations (Enterprise)" | planned |
| SETTINGS-216 | Command palette entry "Settings: Import from .env" | planned |
| SETTINGS-217 | Command palette entry "Settings: Network Whitelist" | planned |
| SETTINGS-218 | Command palette entry "Settings: Voice" | planned |
| SETTINGS-219 | Command palette entry "Settings: Theme" | planned |
| SETTINGS-220 | Command palette entry "Settings: Chat background" | planned |
| SETTINGS-221 | Command palette entry "Settings: Chat scrolling" | planned |
| SETTINGS-222 | Command palette entry "Settings: Working status" | planned |
| SETTINGS-223 | Command palette entry "Settings: Notifications" | planned |
| SETTINGS-224 | Command palette entry "Settings: Mini Lucid" | planned |
| SETTINGS-225 | Command palette entry "Settings: Floating Agents" | planned |
| SETTINGS-226 | Command palette entry "Settings: Trivia Wire" | planned |
| SETTINGS-227 | Command palette entry "Settings: Settings window" | planned |
| SETTINGS-228 | Command palette entry "Settings: Developer" | planned |
| SETTINGS-433 | Settings search finds Local Providers by "local", "self-hosted", "ollama", "vllm", "lm studio", "offline",... | done |
| SETTINGS-565 | Settings search finds the Credential vault card by keywords vault, credentials, secrets, keys, rotate, back... | done |
| SETTINGS-621 | Settings search finds the destinations card by vault, destination, enterprise, hashicorp, azure key vault,... | done |
| SETTINGS-662 | Settings search finds the .env card by .env, env, dotenv, import, secrets | done |

## PR 2: Overview and Appearance cards, Developer (48 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-240 | Logs panel accordion "Security event export (SIEM)" (sub "OCSF-aligned · metadata only · file sink", badge... | planned |
| SECURITY-241 | SIEM accordion table of recent events (up to 60, newest first): when (US Eastern), source, decision, sev, t... | planned |
| SETTINGS-229 | Overview card "What's connected", sub "click a tile to open its card", not collapsible | planned |
| SETTINGS-230 | Overview tile loading state: badge "Checking", detail "Reading the current state" until that card's fetch h... | planned |
| SETTINGS-231 | Overview tile "Workspace": "Open" + path / "No folder" "Pick a folder to work in" | planned |
| SETTINGS-232 | Overview tile "Providers": "<n> connected" + names / "Not connected" "Sign in or paste a key to start chatt... | planned |
| SETTINGS-233 | Overview tile "AskSage gateway": "Connected" (lockdown on/off detail) / "Not set up" "For Government and CU... | planned |
| SETTINGS-234 | Overview tile "Local providers": "<n> added" + names / "None" "Ollama, vLLM or another self-hosted endpoint" | planned |
| SETTINGS-235 | Overview tile "MCP servers": "<on>/<total> on" + names / "None" "Quick connect lists official servers" | planned |
| SETTINGS-236 | Overview tile "Remote agents": "<on>/<total> on" / "None" "Hermes or OpenClaw through the agent firewall" | planned |
| SETTINGS-237 | Overview tile "Voice": "Auto-speak on" or "Selected", detail "Read aloud: <engine>, dictation: <engine>" | planned |
| SETTINGS-238 | Overview tile "Credential vault": "Protected" (Keys encrypted by Windows DPAPI/macOS Keychain/Secret Servic... | planned |
| SETTINGS-239 | Overview tile "Semantic search": "On" + model / "Needs attention" "Saved, but needs a key or a relaunch" /... | planned |
| SETTINGS-240 | Clicking an Overview tile deep-links to its card (aria "<title>: <badge>. Open its settings") | planned |
| SETTINGS-241 | Overview repaints at most once per frame as other cards load, keeping keyboard focus on the focused tile | planned |
| SETTINGS-358 | Theme card: tile grid with "Match system" ("Follows your OS. Currently <scheme>.") plus Light and Dark grou... | planned |
| SETTINGS-359 | Picking a theme turns off an active special theme; toast "<label> theme turned off" | planned |
| SETTINGS-360 | Special themes: "Change with U.S. holidays and events" checkbox and a "Today:" / "Next up:" status line | planned |
| SETTINGS-361 | Special themes listbox dropdown (Follow the calendar/None, then each holiday/event with swatch, kind, dates... | planned |
| SETTINGS-362 | "Backdrop" select (Match the theme, scenes, No backdrop) and "Show it" select (On the LUCID Agent stage / B... | planned |
| SETTINGS-363 | Live season preview tile animating the hovered, pinned or next season, with caption | planned |
| SETTINGS-364 | Chat background card: thumbnail or "no image", "Choose image…"/"Replace image…" (png/jpeg/webp/gif under 9... | planned |
| SETTINGS-365 | Chat background "Display" select: Off / Ambient - faint 25% wash / Flashlight - reveal on hover (black back... | planned |
| SETTINGS-366 | Chat scrolling "Switching agents" select: Jump to the newest message / Return to where I left off | planned |
| SETTINGS-367 | Working status "While the agent works" select: One status line (Details opens more) / Full detail | planned |
| SETTINGS-368 | Working status "Show a time estimate (experimental)" checkbox | planned |
| SETTINGS-369 | Working status "Show a progress ring" checkbox | planned |
| SETTINGS-379 | Floating Agents "Show floating Agents" checkbox (live) | planned |
| SETTINGS-380 | Floating Agents "Suggest ideas after each turn" checkbox (at most every 3 minutes per agent) | planned |
| SETTINGS-381 | Trivia Wire "Show the Trivia Wire" toggle; toast "Trivia Wire on/off"; off-state note | planned |
| SETTINGS-382 | Trivia sources checkboxes "Past sessions & chats", "Knowledge Graph", "Code graph" | planned |
| SETTINGS-383 | "Recycle trivia" (disabled without a model, "Generating…"); toasts "Fresh trivia ready", "Re-seed blocked",... | planned |
| SETTINGS-384 | Trivia pack status "Using a generated <role> pack (<n> questions)" + "Use built-in" (toast "Back to the bui... | planned |
| SETTINGS-385 | Settings window card radios "Window" (recommended) / "Side panel" | planned |
| SETTINGS-386 | Developer card "Developer mode" checkbox: respawns the agent, shows/hides the Logs rail panel, AskSage tool... | planned |
| SETTINGS-387 | Developer crash-dump note naming the dump folder and its caveat | planned |
| SETTINGS-388 | Logs > "Network diagnostics" accordion ("OAuth localhost callback · live capture"), auto-opens on a callbac... | planned |
| SETTINGS-389 | Netdiag summary: capture live/off, callback probe ":1455=open/closed/timeout" (1455, 54545, 8085), listener... | planned |
| SETTINGS-390 | Netdiag "Listening sockets" table, watched OAuth ports starred and pinned | planned |
| SETTINGS-391 | Netdiag "OAuth / port <ports> events" table (newest first, "callback?" flag) and empty state "no OAuth-rele... | planned |
| SETTINGS-392 | Netdiag "Other network activity" table | planned |
| SETTINGS-393 | Netdiag "DNS resolutions" pills (Windows, last 30); clicking opens a "Whitelist <host>" popover with kind,... | planned |
| SETTINGS-432 | Settings overview tile "Local providers": badge "N added" with the provider names, "None" with "Ollama, vLL... | planned |
| SETTINGS-615 | Settings Overview tile "Credential vault" while loading: Checking | planned |
| SETTINGS-616 | Overview tile "Credential vault" badge "Not reported" / "The engine did not report its key store" | planned |
| SETTINGS-617 | Overview tile "Credential vault" warn badge "Unavailable" / "{detail}" or "The {custody} store could not be... | planned |
| SETTINGS-618 | Overview tile "Credential vault" warn badge "Plain file" / "Keys are kept in a plain file on this machine" | planned |
| SETTINGS-619 | Overview tile "Credential vault" ok badge "Protected" / "Keys encrypted by {custody}". Clicking a tile open... | planned |

## PR 3: Workspace and profile, Personalization (26 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-255 | Gov dialog choice "Yes - set up CUI (gov) mode" ("Route through AskSage gov gateway (lockdown). We'll help... | planned |
| SECURITY-256 | Gov dialog choice "No - standard use"; toast "Standard mode" / "You can enable AskSage gov lockdown any tim... | planned |
| SETTINGS-196 | Workspace pill (folder/git icon, folder name, sliders icon, repo push line) opens Settings > Workspace card | planned |
| SETTINGS-242 | Workspace card, titled with the folder name: current folder name with git/folder icon and "git" badge, full... | planned |
| SETTINGS-243 | Workspace "Folder path" input with "Browse" (native dialog "Choose or create a workspace folder", confirm "... | planned |
| SETTINGS-244 | Workspace "Clone a git repo" URL input + "Clone"; toasts "Cloning…", "Cloned & opened" "Agent now works in... | planned |
| SETTINGS-245 | Workspace "Git access token" password field + "Save" (to the OS vault as git_pat) + "Remove" when saved; no... | planned |
| SETTINGS-246 | Recent workspaces chip row (tooltip = path), click opens, small X "Remove from recents" | planned |
| SETTINGS-247 | Profile card: "Name" and "Email" fields with "Save"; invalid email toast "Check the email"; success toast "... | planned |
| SETTINGS-248 | Profile managed-policy note "Managed by <org> - a corporate email is required (@domains)" | planned |
| SETTINGS-249 | Profile attribution note "Code activity is attributed to <identity>" (workstation hint when no email) | planned |
| SETTINGS-250 | Profile Role chips "Developer", "Security engineer", "Manager", "Executive" plus hero "LUCID Agent" "immers... | planned |
| SETTINGS-251 | Profile "Take the tour" link replays the first-run walkthrough | planned |
| SETTINGS-252 | Profile refresh from disk is skipped while the user is typing in Name/Email | planned |
| SETTINGS-253 | Personalization card toggle "Learn about me to tailor responses" (off by default); off-state note "Nothing... | planned |
| SETTINGS-254 | Personalization unavailable state "Personalization is unavailable - update the GUI server." | planned |
| SETTINGS-256 | Personalization unlock row: "Passphrase" + "Unlock" (Enter submits), optional "Unlock with <Windows Hello/T... | planned |
| SETTINGS-257 | Compartment selector Personal Life / Work / Combined / CUI with tone notes; switching asks for confirmation... | planned |
| SETTINGS-258 | KG hero button (active KG name, "select · edit · upload") opens the knowledge-graph picker | planned |
| SETTINGS-259 | Personalization stat tiles with per-KG page counts filled in a second pass | planned |
| SETTINGS-260 | Toggle "Richer graph (uses the model)" (one extra model call per turn, off by default) | planned |
| SETTINGS-261 | "Change passphrase" collapsible (current/new/confirm + "Change") for the main and the CUI store; mismatch t... | planned |
| SETTINGS-262 | Device unlock block: enroll "Turn on <label>" with passphrase, "Also allow my Apple Watch", "Unlock with <l... | planned |
| SETTINGS-263 | "Lock" button wipes both in-memory keys; toast "Locked" | planned |
| SETTINGS-264 | CUI store: create, unlock, lock, "Destroy CUI records" (confirmation toast, irreversible), "Move into the C... | planned |
| SETTINGS-265 | Personalization card auto-expands on open while unconfigured; "Set up personalization" prompt deep-links | planned |

## PR 4: Models and providers category: Providers, AskSage, More providers, Restricted-origin, Subagents, Judgment, Token compression, Local Providers card in Settings (105 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-111 | Add folder toasts: "Folder added" / warn "Folder not added" with refusal reason; cancel of picker shows no... | planned |
| SECURITY-162 | Show-code device login for OpenAI Codex (openai-codex-device, stored as openai-codex) | planned |
| SECURITY-248 | Command palette entry "Open AI-authored code ledger" opens Memory with the section expanded | planned |
| SETTINGS-001 | AskSage gateway key card "AskSage · Gov gateway" (ASKSAGE_API_KEY password box, Save, Clear), shown inside... | planned |
| SETTINGS-002 | Providers card listing the U.S. frontier providers as collapsible per-provider cards, subtitle "U.S. fronti... | planned |
| SETTINGS-003 | "OpenAI · ChatGPT" card: OPENAI_API_KEY box, "Connect via OAuth" (openai-codex) and "Connect with a device... | planned |
| SETTINGS-004 | "Google · Gemini" card, key only (GEMINI_API_KEY), no OAuth button | planned |
| SETTINGS-005 | "Google · Antigravity (AI Pro / Ultra)" card, OAuth only, no key box, button "Sign in with Antigravity CLI"... | planned |
| SETTINGS-006 | "Google · AI Ultra plan (pilot)" card, OAuth only, button "Sign in with Google (AI Ultra)" (risk-gated, LUC... | planned |
| SETTINGS-007 | "Anthropic · Claude" card: ANTHROPIC_API_KEY box plus "Connect via OAuth" | planned |
| SETTINGS-008 | "xAI · Grok" card: XAI_API_KEY box plus OAuth (xai-oauth, paste-the-device-code flow: "Paste device code he... | planned |
| SETTINGS-009 | "GitHub · Copilot" card, OAuth only: "GitHub Enterprise domain (blank for github.com)" input + "Start Copil... | planned |
| SETTINGS-010 | "Azure · OpenAI" card, AZURE_OPENAI_API_KEY box | planned |
| SETTINGS-011 | Azure "Sign-in" select: "API key" (default) / "Microsoft Entra ID: managed identity (Azure VM)" / "Microsof... | planned |
| SETTINGS-012 | Azure "Managed identity client ID (optional)" field, placeholder "user-assigned identity; blank = the VM's... | planned |
| SETTINGS-013 | Azure "Resource name" field, placeholder "my-resource → my-resource.openai.azure.com" | planned |
| SETTINGS-014 | Azure "…or full base URL" field (AZURE_OPENAI_BASE_URL) | planned |
| SETTINGS-015 | Azure "API version" field, placeholder "v1 (default)" | planned |
| SETTINGS-016 | Azure "Deployment map (optional)" field, placeholder "gpt-4o=my-deploy,o3=my-o3" | planned |
| SETTINGS-017 | "Google Cloud · Gemini Enterprise" card, GOOGLE_CLOUD_API_KEY box | planned |
| SETTINGS-018 | Vertex "GCP project ID" field (GOOGLE_CLOUD_PROJECT) | planned |
| SETTINGS-019 | Vertex "Location" field, placeholder "us-central1 (or global)" | planned |
| SETTINGS-020 | Vertex "Service-account JSON (blank = gcloud OAuth / ADC)" field (GOOGLE_APPLICATION_CREDENTIALS) | planned |
| SETTINGS-021 | Vertex "Private CA bundle (air-gapped / GDC zone CA)" field (NODE_EXTRA_CA_CERTS) | planned |
| SETTINGS-022 | "Perplexity · Sonar" card, key only (PERPLEXITY_API_KEY), OAuth button hidden | planned |
| SETTINGS-023 | "Amazon · Bedrock" card, AWS_BEARER_TOKEN_BEDROCK box; Bedrock models stay hidden in the picker until a key... | planned |
| SETTINGS-024 | Bedrock "Access key ID" field, secret (masked, last4 only), placeholder "AKIA…" | planned |
| SETTINGS-025 | Bedrock "Secret access key" field, secret, placeholder "wJalr…" | planned |
| SETTINGS-026 | Bedrock "Region (optional)" field, placeholder "us-east-1" | planned |
| SETTINGS-027 | "More providers" card listing the third-party providers, hidden behind "Type ACKNOWLEDGE to reveal" + "Reve... | planned |
| SETTINGS-028 | "OpenRouter" card: OPENROUTER_API_KEY plus OAuth | planned |
| SETTINGS-029 | "DeepSeek" card, key only | planned |
| SETTINGS-030 | "Moonshot · Kimi" card, key only | planned |
| SETTINGS-031 | "Alibaba · Qwen" card: QWEN_PORTAL_API_KEY plus OAuth (qwen-portal) | planned |
| SETTINGS-032 | "Z.AI · GLM" card, key only | planned |
| SETTINGS-033 | "MiniMax" card, key only | planned |
| SETTINGS-034 | "Groq" card, key only | planned |
| SETTINGS-036 | "TypeSafe · Jev judgment" key card in the Judgment card; whether its key is saved drives the judge chain (t... | planned |
| SETTINGS-037 | Per-provider status badges "OAuth active", "key ••<last4>", "configured" (only extra fields set), "not set" | planned |
| SETTINGS-038 | Saved fields pre-fill: non-secret values fill the input; secret fields show placeholder "saved ••<last4> -... | planned |
| SETTINGS-039 | A connected card shows the OAuth identity (identity_key) or "connected" | planned |
| SETTINGS-040 | Key custody note from the auth snapshot: "Keys are encrypted by the OS vault (Windows DPAPI / macOS Keychai... | planned |
| SETTINGS-041 | Risk-gated sign-in box inside the card: "Reading the account-risk warning…", then copy title, warning text,... | planned |
| SETTINGS-045 | When omp's warning text cannot be read, the fixed copy is shown with "LUCID could not read omp's own warnin... | planned |
| SETTINGS-046 | Continue stays disabled until the box is ticked; the engine refuses without acceptance: "This sign-in needs... | planned |
| SETTINGS-047 | Gated paste step: "Finish in your browser, then paste the code here", copy.paste text, input "Paste the aut... | planned |
| SETTINGS-048 | After the code is sent, the card shows copy.waiting ("Code sent. Waiting for Google… This card updates on i... | planned |
| SETTINGS-052 | Gated cards have no "Add another account" button | planned |
| SETTINGS-053 | A Login click from the re-login notice or picker for a gated, device-code or Copilot provider opens the Pro... | planned |
| SETTINGS-054 | Card note "Sign-in failed: <reason> <next step>" on a not-connected card for 15 minutes after a failed attempt | planned |
| SETTINGS-055 | Persistent toast "<Provider>: sign-in failed" with reason plus hint and an OK button | planned |
| SETTINGS-061 | Sign-in poll (2 s, about 5 min, re-checks when the window becomes visible) ends with toast "Connected - mod... | planned |
| SETTINGS-063 | Always-visible "Sign out of all providers" button with tip "Delete EVERY saved OAuth login - all providers,... | planned |
| SETTINGS-064 | Confirm toast "Sign out of all providers?" with "Sign out of all" / "Cancel"; then "Signed out of all provi... | planned |
| SETTINGS-066 | Per-provider account list: row with active dot, name plus dim " · <identity>" or "••<last4>", "parked" badg... | planned |
| SETTINGS-067 | Provider accordion summary pill "<N> account(s) · <active name>" | planned |
| SETTINGS-068 | Switch account by clicking its dot (aria "Switch to this account" / "Active: omp is using this account"): O... | planned |
| SETTINGS-069 | Add a named API-key account: "Name, e.g. Work" + "Paste <ENV>…" + "Add account"; toasts "Name and key requi... | planned |
| SETTINGS-070 | Rename account prompt "Rename account", label "Name", placeholder "e.g. Work"; toasts "Account renamed" / "... | planned |
| SETTINGS-071 | Remove account confirm: OAuth "Disconnect this account from omp: remove "<name>"?", key "Remove "<name>" an... | planned |
| SETTINGS-075 | Account hint note: "Add another account below signs in a second subscription account without signing out th... | planned |
| SETTINGS-079 | "Continue on" click: toast "A turn is still running" if busy; "The account did not switch" on failure; on s... | planned |
| SETTINGS-086 | Re-login re-check (throttled to 15 s) on boot, window focus and every config adopt | planned |
| SETTINGS-091 | After a re-login the displaced model comes back, toast "Back on <model>" / "You logged in to <provider> aga... | planned |
| SETTINGS-093 | AskSage base URL input (placeholder "https://api.civ.asksage.ai/server") + "Save URL"; toast "AskSage base... | planned |
| SETTINGS-096 | Gateway status note "Gov gateway active - AskSage models appear in the picker, with monthly-usage and scann... | planned |
| SETTINGS-097 | "AskSage Monthly Token Usage" bar above Providers: "<used> / <limit>", "<pct>% used · <n> left", green/ambe... | planned |
| SETTINGS-100 | Gov usage refreshes on the 5-minute budget poll | planned |
| SETTINGS-102 | "RAG persona" button and dropdown ("RAG persona native · /query", "No persona - plain grounded RAG"); toast... | planned |
| SETTINGS-103 | Titlebar datasets chip "Datasets" / "<n> dataset(s)": dropdown "RAG datasets ground the AskSage RAG model",... | planned |
| SETTINGS-104 | Composer "Persona" chip and dropdown "Persona scanned before use" with "No persona - default behavior", per... | planned |
| SETTINGS-105 | Applying a persona scans it first (blocked if unscannable); toasts "Persona: <title>" / "Scanned clean - ad... | planned |
| SETTINGS-161 | Left-rail Settings button (sliders icon, tooltip "Settings"): first click opens Settings, second click clos... | planned |
| SETTINGS-194 | Models category footer note "Keys are stored on this machine and passed to omp as env vars - never sent any... | done in PR 1 |
| SETTINGS-266 | Providers card mount (skeleton, then hydrated; "Open the Provider Hub", "Sign out of all providers") | planned |
| SETTINGS-267 | AskSage gov gateway card mount, plus the unlisted monthly-tokens strip shown only when configured | planned |
| SETTINGS-268 | Local Providers card mount (auto-collapsed, filled by hydrateLocalProviders) | planned |
| SETTINGS-269 | "More providers" gate: danger note + "Type ACKNOWLEDGE to reveal" input, "Reveal" enabled only for exact te... | planned |
| SETTINGS-270 | "Restricted-origin models" card (only when China-origin models exist): "<n> hidden" + "Type ACKNOWLEDGE to... | planned |
| SETTINGS-273 | Token compression card: "Compress context with headroom" toggle with "running · :<port>" badge when install... | planned |
| SETTINGS-409 | Model list re-loaded once the link stabilizes during boot (at most every 15 s); engine probe recovery hides... | planned |
| SETTINGS-434 | Ask Lucid action open_view "local-models" opens Settings at Local Providers | planned |
| SETTINGS-442 | Enclave toggle toasts: "Marked as a DGX enclave host", "Enclave attestation removed", or "Couldn't save the... | planned |
| SETTINGS-444 | Reachability toasts: "Testing connection…", "Endpoint reachable" ("HTTP n · auth required (the key is sent... | planned |
| SETTINGS-446 | Row Discover toasts: "Asking the endpoint…", "Not reachable", "The endpoint refused the key", "No models re... | planned |
| SETTINGS-448 | Inline key field "Paste the key/token → OS-encrypted vault" plus "Save key" stores it in the vault; toasts... | planned |
| SETTINGS-454 | Tool output window save toasts "Tool output window saved" ("It applies the next time LUCID starts.") or "Co... | planned |
| SETTINGS-457 | Preset chip click appends its model id to Model ids (deduped), switches auth from none to Bearer token, nam... | planned |
| SETTINGS-479 | Discover-models toasts: "Enter a base URL first", "Asking the endpoint…", "Not reachable", "This endpoint n... | planned |
| SETTINGS-496 | Endpoint add result toasts: "Confirm the host first", "Already added", "Couldn't add the endpoint", "Local... | planned |
| SETTINGS-498 | Mailbox file rejections shown as reasons: credential-like field, unsupported version, bad id slug, baseUrl... | planned |
| SETTINGS-519 | Family header click collapses/expands the section; state persists in localStorage "lucid.model-fam-collapse... | planned |
| SETTINGS-531 | "Restricted-origin models" Settings card: "N hidden" with danger note, input "Type ACKNOWLEDGE to unlock",... | planned |
| SETTINGS-544 | Provider Hub modal "Connect a provider" ("Sign in with a subscription (OAuth) or paste an API key. Models a... | planned |
| SETTINGS-545 | Hub entry point: Settings Providers button "Open the Provider Hub" | planned |
| SETTINGS-547 | Hub entry point: command palette "Connect a provider…" (hint "providers") | planned |
| SETTINGS-549 | Hub onboarding block "New here? Open the guided setup ... or type /providers" with button "Guided setup: ch... | planned |
| SETTINGS-553 | "Re-lock" link on the unlocked open section; the acknowledgment stays in sync with Settings "More providers" | planned |
| SETTINGS-556 | Tile click expands an inline accordion with the accounts block and the provider's OAuth/key config (one ope... | planned |
| SETTINGS-557 | Hub tile config actions: save key (toasts "Nothing to save", "<ENV> saved", "<ENV> not saved"), clear key,... | planned |
| SETTINGS-558 | Empty hub section text "none available" | planned |
| SETTINGS-559 | Hub section "Local & self-hosted" ("your hardware · unified NGINX endpoint"): a tile per configured local p... | planned |
| SETTINGS-560 | Hub local preset tiles (one per preset, badge = params such as "~120B MoE") open Settings > Local Providers... | planned |
| SETTINGS-561 | Hub tile "Add a custom endpoint" (badge "manual") opens Settings > Local Providers | planned |
| SETTINGS-696 | Local Providers: models.yml is rewritten with vault-held keys and LUCID_LP_<ID>_KEY is set. A provider rebo... | planned |

## PR 5: Connectors (Quick connect, MCP, Remote agents, Chrome relay), Knowledge (Semantic search), Voice (32 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-022 | Managed `mcpCatalog`: org-authorized https MCP servers replace community catalog in Settings > Connectors "... | planned |
| SETTINGS-035 | "ElevenLabs · Voice" key card, shown in the Voice card and never in the model-provider lists | planned |
| SETTINGS-124 | Embeddings key reaches the engine as LUCID_EMBEDDINGS_KEY only when embeddings are enabled with bearer or a... | planned |
| SETTINGS-274 | Quick connect card "Quick connect", sub "official MCP servers", not collapsible | planned |
| SETTINGS-277 | Quick connect empty filter state "Nothing in this category." | planned |
| SETTINGS-278 | Quick connect tile: name, vendor, category badge, auth badge ("OAuth sign-in" / "Token" / "No sign-in"), no... | planned |
| SETTINGS-279 | Tile already configured: badge "Connected" or "Added, off", button "Manage" jumps to MCP connectors | planned |
| SETTINGS-281 | Token-auth tile: first Connect reveals an inline password field "<name> token" (Enter connects); empty toke... | planned |
| SETTINGS-283 | Quick connect footnote: connecting adds to MCP connectors below; tool output still scanned | planned |
| SETTINGS-318 | MCP connectors card: per-server row with name, transport badge, "on"/"off" badge, "token ••<last4>", URL, "... | planned |
| SETTINGS-319 | MCP connectors empty state "No MCP servers yet. Add one below - it's handed to the agent via omp's native M... | planned |
| SETTINGS-320 | "Add an MCP server" form: Name, Server URL, Transport (HTTP/SSE), Bearer token (optional), "Connect"; toast... | planned |
| SETTINGS-321 | MCP connectors note "Auth + config only - omp owns the MCP connection ... Authorization: Bearer header..." | planned |
| SETTINGS-323 | Remote agents card: row with name, kind badge, on/off, "perm: <policy>", command line, Disable/Enable, Remo... | planned |
| SETTINGS-324 | Remote agents empty state "No remote agents yet. Add a hermes/openclaw connection below..." | planned |
| SETTINGS-325 | "Add a remote agent" form: Name, kind (hermes/openclaw/acp), Command, Args, permissions deny/allow, "Connec... | planned |
| SETTINGS-326 | Remote agents firewall note (scanned both ways, UNTRUSTED_CONTENT, default deny, prefer --token-file) | planned |
| SETTINGS-328 | Semantic search card: intro note with active/off/"needs a key / relaunch" pill; "Enable semantic search" to... | planned |
| SETTINGS-329 | Semantic search fields Base URL, Embedding model, Dims, Auth (No auth/Bearer key/API-key header), key field... | planned |
| SETTINGS-330 | Semantic search "Test": probes one vector, fills Dims; toasts "Endpoint reachable", "Couldn't reach the end... | planned |
| SETTINGS-331 | Semantic search "Save": vaults a key, toasts "Semantic search saved/off" with "Relaunch"/"Later" when a clo... | planned |
| SETTINGS-332 | Semantic search "Re-index knowledge graphs" (only when active); toasts "Semantic index rebuilt" (<n> passag... | planned |
| SETTINGS-347 | Voice card: ElevenLabs key row, STT note, "STT engine" select (Offline Whisper - air-gap / DoD; Whistle (in... | planned |
| SETTINGS-348 | "Whisper URL" field (only for Offline Whisper), default http://localhost:9000 | planned |
| SETTINGS-349 | Local Whisper block: hardware summary, model tier select (unrunnable tiers greyed with reason), "Install &... | planned |
| SETTINGS-350 | "TTS engine" select: ElevenLabs, ChatGPT / OpenAI, Kokoro - offline, dots.tts; engines that cannot speak ar... | planned |
| SETTINGS-351 | "dots.tts URL" field (only for dots.tts), default http://127.0.0.1:8084 | planned |
| SETTINGS-352 | Imported voice endpoints: "Endpoints" select (choosing one activates it, toast "Endpoint activated"), "Impo... | planned |
| SETTINGS-353 | "Voice" picker (Favorites optgroup first, then All voices; "loading voices…"; "no voices to list" with an e... | planned |
| SETTINGS-354 | "Auto-speak" checkbox: read every reply aloud as it streams | planned |
| SETTINGS-355 | "Conversation" checkbox (hands-free turn-taking), disabled unless auto-speak | planned |
| SETTINGS-356 | "Spoken digest" checkbox, disabled unless auto-speak | planned |

## PR 6: Security: Network Whitelist, sandbox panel, CUI and gov onboarding, security review, network monitor and status, GPU probe, config warm, meters (93 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-024 | Managed `browserRelay` mode `off` (refuse install) / `user` (default, install from Settings) / `auto` (regi... | planned |
| SECURITY-030 | Managed locks disable exec, egress, loop dial, models and collab controls in UI | planned |
| SECURITY-090 | "Runtime sandbox" accordion in Security panel (key sec.sandbox), subtitle "runtime-isolated" / "not isolate... | planned |
| SECURITY-091 | Runtime sandbox section before agent start: subtitle "N directory grant(s)" or "not started" | planned |
| SECURITY-092 | Posture row "isolated" pill: "Exec runs runtime-isolated via <backend> (<tier>) - declared network/exec cap... | planned |
| SECURITY-093 | Posture row "exec blocked" pill: "Exec is fail-closed BLOCKED: <reason>" | planned |
| SECURITY-094 | Posture row "off" pill: "Exec is not runtime-isolated: you turned the Windows sandbox off. The argv gate +... | planned |
| SECURITY-095 | Posture row "not isolated" with fallback headline per cause (e.g. "Not isolated yet: this PC needs a one-ti... | planned |
| SECURITY-096 | Posture row generic "not isolated": "Exec is not runtime-isolated on <platform> (disclosed passthrough)..." | planned |
| SECURITY-097 | Egress row "mediated" pill: "Subprocess egress is routed through the loopback proxy..." | planned |
| SECURITY-098 | Egress row "network-off" pill: "No egress proxy this session - subprocess network is denied (fail-closed)." | planned |
| SECURITY-099 | "Subprocess reach-outs refused (this session)" list: channel pill (dns/connect), host, reason; ring of last 50 | planned |
| SECURITY-100 | Empty state "No subprocess reach-outs have been refused this session." | planned |
| SECURITY-101 | Windows sandbox switch text "The Windows sandbox is on when this host can run the agent inside it." with "T... | planned |
| SECURITY-102 | "You turned the sandbox off..." with "Turn on" button (first time asks for Windows admin approval to regist... | planned |
| SECURITY-103 | "Remove from Windows" button removes loopback registration via elevated helper (--unregister-loopback); ref... | planned |
| SECURITY-104 | Policy lock row "Your organization's policy keeps the sandbox on. It cannot be turned off here." (switch hi... | planned |
| SECURITY-105 | Toasts after mode change: "Sandbox off" / "Sandbox on" / "Registration removed", or warn "Sandbox unchanged... | planned |
| SECURITY-106 | MXC host prep card: "The Microsoft eXecution Container executor is staged (...) but this host still needs N... | planned |
| SECURITY-107 | "Prepare host (administrator)" button: one UAC prompt runs wxc-host-prep, loopback registration, NUL device... | planned |
| SECURITY-108 | MXC prepared row "MXC executor staged (...); the host is prepared." with boot-task note | planned |
| SECURITY-109 | "Add folder (read-only)" button opens Windows folder picker, grants rx ACE | planned |
| SECURITY-110 | "Add folder (read-write)" button, grants rw ACE | planned |
| SECURITY-114 | Org-managed folders lock row "Your organization manages which folders the sandbox can reach. Ask your admin... | planned |
| SECURITY-115 | "Directory grants (standing, until revoked)" list: mode pill read-only/read-write, path with tooltip, reaso... | planned |
| SECURITY-116 | Grant "Revoke" button removes ACE then saved row; toast "Grant revoked" ("...Restart affected MXC agents...... | planned |
| SECURITY-117 | "not confirmed" pill on grants imported from old ~/.omp list, note "Found in an old grant list the agent co... | planned |
| SECURITY-119 | "Always allowed (LUCID's runtime and your organization's policy)" list: workspace rw, policy folders, agent... | planned |
| SECURITY-127 | Approve & retry one block: status approved, SIEM event block_approved | planned |
| SECURITY-129 | "Dismiss all N" two-click armed button acknowledging every active block | planned |
| SECURITY-131 | CUI lockdown label "CUI lockdown" / "Only AskSage (CUI-authorized) and local DGX enclave services" | planned |
| SECURITY-213 | Startup recovery after an unclean exit: notice "<headline> Restoring your previous session…" while the prev... | planned |
| SECURITY-214 | Startup recovery outcome "<headline> Your previous session was restored." (incident settled as recovered) | planned |
| SECURITY-215 | Startup recovery outcome "Your previous session could not be recovered. A new session was started." (incide... | planned |
| SECURITY-216 | Startup recovery skips the restore when there was no previous session (settled recovered) or a live turn wa... | planned |
| SECURITY-217 | Other unseen incidents (up to 3) each get their own notice at launch and are marked seen | planned |
| SECURITY-243 | Memory panel accordion "AI-authored code" with header "+N / −M lines" and badge = model count, always prese... | planned |
| SECURITY-244 | AI-authored code empty state: header "none yet" and "No AI-authored lines recorded yet - they'll appear her... | planned |
| SECURITY-245 | AI-authored code summary: added (+, green), removed (−, red), edits, "N models · M repos", attribution line... | planned |
| SECURITY-246 | AI-authored code per-model table (model, added, removed, edits), sorted by lines added | planned |
| SECURITY-247 | AI-authored code "by repo · identity" table (repo basename with full-path tooltip, model, who with "⌂" for... | planned |
| SECURITY-249 | Intel Wire: executive Trivia Wire interleaves "INTEL" headline lines (source, headline, age) from curated d... | planned |
| SECURITY-254 | First-run dialog "Do you handle Government CUI?" with explanation text, asked once after the email/attribut... | planned |
| SECURITY-257 | Gov question skipped when already answered; auto-recorded as CUI without asking when enterprise policy forc... | planned |
| SECURITY-258 | CUI setup dialog "Set up CUI (gov) mode" with lockdown explanation; opening it saves the CIV endpoint https... | planned |
| SECURITY-259 | CUI setup "How to get your AskSage API token" numbered steps (sign in at asksage.ai, Settings > Account, "M... | planned |
| SECURITY-260 | CUI setup field "AskSage API key" (masked, placeholder "Paste your AskSage API key", autofocused) | planned |
| SECURITY-261 | CUI setup field "Gov (CIV) routing endpoint" ("prefilled for you"), editable | planned |
| SECURITY-262 | CUI setup note "This lives in Settings → AskSage gov gateway → "<lockdown label>". We'll take you there so... | planned |
| SECURITY-263 | "Save & turn on Lockdown" saves the key, endpoint and lockdown, switches the model to a gov model, shows th... | planned |
| SECURITY-264 | Error "Paste your AskSage API key to turn on lockdown, or choose "I'll add it later"." when saving with an... | planned |
| SECURITY-265 | "I'll add it later" keeps the endpoint but does not enable lockdown; toast "Finish CUI setup in Settings" /... | planned |
| SECURITY-267 | "Mark all N reviewed" bulk button when more than one active row; toast "N marked reviewed" / "Cleared from... | planned |
| SECURITY-268 | Reviewed shelf: collapsed "N reviewed · still isolated · audit kept" details holding already-reviewed rows | planned |
| SECURITY-269 | Quarantine review / Approval queue empty states "Nothing awaiting review" / "No approvals waiting"; accordi... | planned |
| SECURITY-270 | Findings overview "Mark all seen" / "Mark N seen" button; chip switches to "new findings" counting only fin... | planned |
| SETTINGS-094 | "CUI lockdown" toggle ("Only AskSage (CUI-authorized) and local DGX enclave services. Direct providers are... | planned |
| SETTINGS-095 | Managed note "Managed by <org> - gov-gateway-only routing is enforced." | planned |
| SETTINGS-099 | Status-bar "Gov <pct>%" chip (lock tag when lockdown on); click re-checks with toast "Gov usage refreshed"... | planned |
| SETTINGS-101 | "Gov datasets & persona" accordion: dataset chips toggle RAG grounding, "<n>/<m> selected", empty "No datas... | planned |
| SETTINGS-109 | Store-from-file native dialog "Choose an auth file (token / PEM / API key / config)" with filters "Keys & t... | planned |
| SETTINGS-112 | Rotation badges "expired", "rotation due" (danger), "expires in Nd", "rotate in Nd" (warn), "rotated Nd ago... | planned |
| SETTINGS-271 | Subagents card select "Subagents may pick their model": Off (default) / Only in eval agents / On; lockdown... | planned |
| SETTINGS-272 | Judgment card select "Judgment backend": None / Auto / Jev (TypeSafe) / Your models; lockdown note; effecti... | planned |
| SETTINGS-333 | Credential vault, Vault destinations (Enterprise) and Import from .env card mounts | planned |
| SETTINGS-334 | Network Whitelist toggle "Allow web search" (pre-checked) with shield info tooltip; toast "Web search on/off" | planned |
| SETTINGS-335 | Network Whitelist toggle "Allow all websites + local LAN" (pre-checked); toast "Allow all on" / "Whitelist... | planned |
| SETTINGS-336 | Managed lock: both posture toggles disabled, note "Managed by your organization - the curated whitelist is... | planned |
| SETTINGS-337 | With "Allow all" on, the entry list and form are dimmed (standby) | planned |
| SETTINGS-338 | Whitelist entry row: pattern, Domain/IP badge, zone badge, scope badge (Always/Project/This loop with toolt... | planned |
| SETTINGS-339 | Whitelist empty state "No whitelisted sites yet. Add a domain or IP range below..." | planned |
| SETTINGS-340 | "Add to whitelist" form: pattern, kind, zone, scope, calls/loop budget, "Add"; toasts "Pattern required", "... | planned |
| SETTINGS-341 | "Requires an auth token? (optional)" disclosure: auth kind (JWT/OAuth/SAML/PEM/API key/User/Pass), label, u... | planned |
| SETTINGS-342 | Whitelist entry "Rotate" popover: paste a new secret or "From file"; toasts "Credential rotated", "Rotation... | planned |
| SETTINGS-343 | Whitelist entry "Remove"; toast "Removed" | planned |
| SETTINGS-344 | Whitelist footnote: a match auto-allows under the managed ceiling, anything else asks per site | planned |
| SETTINGS-395 | Status-bar network segment right of the context ring: dot plus "84 ms" / "Slow <lat>" / "Unstable <n>% loss... | planned |
| SETTINGS-396 | Boot standby text in the segment: "Connecting to the LUCID engine…", "Waiting for a stable network…", "Load... | planned |
| SETTINGS-398 | Network popover: tone title, detail, round-trip sparkline (failed bars red), rows Provider host, Last round... | planned |
| SETTINGS-399 | Popover "Getting ready" checklist: LUCID engine, Stable network, Models, Settings | planned |
| SETTINGS-400 | Popover "Check now" button probes immediately | planned |
| SETTINGS-401 | Warning toasts during an outage are held (security notices never are); held count badge on the segment and... | planned |
| SETTINGS-402 | Poll cadence: 3 s while unsettled, 20 s when stable, 60 s when hidden; reprobe on OS online/offline and win... | planned |
| SETTINGS-404 | Probe host by model family (Anthropic, Google, xAI, OpenRouter, OpenAI, AskSage base, else msftconnecttest)... | planned |
| SETTINGS-405 | Network stand-by card replaces a failed reply: "Waiting for a stable connection" or "LUCID is still startin... | planned |
| SETTINGS-406 | Stand-by "Send now" and "Stop waiting" buttons; "Sent again."; auto-resend once stable, at most 2 times, th... | planned |
| SETTINGS-407 | Offline send hold: Send while offline keeps the prompt and attachments in a stand-by card ("You are offline... | planned |
| SETTINGS-408 | Failure classification: offline/unstable or socket/DNS/TLS errors mean network; acp handshake timeouts mean... | planned |
| SETTINGS-410 | Model-picker cold-start warm poll: re-poll every 1.5 s up to 6 tries per cycle; deliberate loads re-arm; th... | planned |
| SETTINGS-411 | No provider connected: warm poll settles at once and the status bar stops showing "Loading models" | planned |
| SETTINGS-505 | Each enabled provider's host is added to the network whitelist as entry "lp_<id>" (domain or IP, zone inter... | planned |
| SETTINGS-514 | GPU class (from the WebGL renderer, Chromium feature status, GL string or PCI vendor id) drives the Auto pe... | planned |
| SETTINGS-515 | Fleet Orbit picks Lite automatically on a software renderer or when WebGL is missing (shared probe) | planned |

## Rows of these areas left to other modules

- vault (126): SETTINGS-132, SETTINGS-133, SETTINGS-134, SETTINGS-135, SETTINGS-136, SETTINGS-137, SETTINGS-138, SETTINGS-139, SETTINGS-140, SETTINGS-141, SETTINGS-142, SETTINGS-143, SETTINGS-146, SETTINGS-148, SETTINGS-149, SETTINGS-150, SETTINGS-151, SETTINGS-152, SETTINGS-153, SETTINGS-155, SETTINGS-157, SETTINGS-158, SETTINGS-563, SETTINGS-564, SETTINGS-566, SETTINGS-567, SETTINGS-569, SETTINGS-570, SETTINGS-571, SETTINGS-572, SETTINGS-573, SETTINGS-575, SETTINGS-576, SETTINGS-577, SETTINGS-578, SETTINGS-580, SETTINGS-581, SETTINGS-582, SETTINGS-583, SETTINGS-584, SETTINGS-586, SETTINGS-587, SETTINGS-588, SETTINGS-589, SETTINGS-590, SETTINGS-591, SETTINGS-592, SETTINGS-593, SETTINGS-594, SETTINGS-595, SETTINGS-596, SETTINGS-597, SETTINGS-598, SETTINGS-599, SETTINGS-600, SETTINGS-602, SETTINGS-603, SETTINGS-604, SETTINGS-605, SETTINGS-606, SETTINGS-607, SETTINGS-608, SETTINGS-609, SETTINGS-610, SETTINGS-611, SETTINGS-612, SETTINGS-620, SETTINGS-622, SETTINGS-623, SETTINGS-624, SETTINGS-625, SETTINGS-626, SETTINGS-627, SETTINGS-628, SETTINGS-631, SETTINGS-632, SETTINGS-633, SETTINGS-634, SETTINGS-635, SETTINGS-636, SETTINGS-638, SETTINGS-639, SETTINGS-640, SETTINGS-641, SETTINGS-642, SETTINGS-643, SETTINGS-645, SETTINGS-646, SETTINGS-647, SETTINGS-648, SETTINGS-649, SETTINGS-650, SETTINGS-651, SETTINGS-652, SETTINGS-653, SETTINGS-654, SETTINGS-655, SETTINGS-656, SETTINGS-657, SETTINGS-658, SETTINGS-661, SETTINGS-663, SETTINGS-664, SETTINGS-665, SETTINGS-666, SETTINGS-667, SETTINGS-668, SETTINGS-669, SETTINGS-670, SETTINGS-671, SETTINGS-672, SETTINGS-673, SETTINGS-674, SETTINGS-675, SETTINGS-676, SETTINGS-677, SETTINGS-678, SETTINGS-679, SETTINGS-680, SETTINGS-683, SETTINGS-684, SETTINGS-685, SETTINGS-686, SETTINGS-687, SETTINGS-690, SETTINGS-691
- providers (119): SETTINGS-082, SETTINGS-083, SETTINGS-084, SETTINGS-085, SETTINGS-087, SETTINGS-089, SETTINGS-090, SETTINGS-275, SETTINGS-276, SETTINGS-280, SETTINGS-282, SETTINGS-284, SETTINGS-285, SETTINGS-286, SETTINGS-287, SETTINGS-288, SETTINGS-289, SETTINGS-290, SETTINGS-291, SETTINGS-292, SETTINGS-293, SETTINGS-294, SETTINGS-295, SETTINGS-296, SETTINGS-297, SETTINGS-298, SETTINGS-299, SETTINGS-300, SETTINGS-301, SETTINGS-302, SETTINGS-303, SETTINGS-304, SETTINGS-305, SETTINGS-306, SETTINGS-307, SETTINGS-308, SETTINGS-309, SETTINGS-310, SETTINGS-311, SETTINGS-312, SETTINGS-313, SETTINGS-314, SETTINGS-315, SETTINGS-316, SETTINGS-317, SETTINGS-431, SETTINGS-435, SETTINGS-436, SETTINGS-437, SETTINGS-438, SETTINGS-439, SETTINGS-440, SETTINGS-441, SETTINGS-443, SETTINGS-445, SETTINGS-447, SETTINGS-449, SETTINGS-450, SETTINGS-451, SETTINGS-452, SETTINGS-453, SETTINGS-455, SETTINGS-456, SETTINGS-459, SETTINGS-460, SETTINGS-461, SETTINGS-462, SETTINGS-463, SETTINGS-464, SETTINGS-465, SETTINGS-466, SETTINGS-467, SETTINGS-468, SETTINGS-469, SETTINGS-470, SETTINGS-472, SETTINGS-473, SETTINGS-474, SETTINGS-475, SETTINGS-476, SETTINGS-477, SETTINGS-478, SETTINGS-481, SETTINGS-487, SETTINGS-489, SETTINGS-491, SETTINGS-492, SETTINGS-493, SETTINGS-494, SETTINGS-495, SETTINGS-497, SETTINGS-518, SETTINGS-520, SETTINGS-521, SETTINGS-522, SETTINGS-523, SETTINGS-524, SETTINGS-526, SETTINGS-527, SETTINGS-528, SETTINGS-529, SETTINGS-530, SETTINGS-532, SETTINGS-533, SETTINGS-534, SETTINGS-535, SETTINGS-536, SETTINGS-537, SETTINGS-538, SETTINGS-539, SETTINGS-541, SETTINGS-542, SETTINGS-548, SETTINGS-550, SETTINGS-551, SETTINGS-552, SETTINGS-554, SETTINGS-555, SETTINGS-562
- jobs (40): SETTINGS-370, SETTINGS-371, SETTINGS-372, SETTINGS-373, SECURITY-166, SECURITY-167, SECURITY-168, SECURITY-169, SECURITY-170, SECURITY-171, SECURITY-173, SECURITY-174, SECURITY-175, SECURITY-176, SECURITY-177, SECURITY-178, SECURITY-179, SECURITY-180, SECURITY-197, SECURITY-200, SECURITY-201, SECURITY-202, SECURITY-203, SECURITY-204, SECURITY-205, SECURITY-206, SECURITY-207, SECURITY-208, SECURITY-209, SECURITY-210, SECURITY-211, SECURITY-212, SECURITY-218, SECURITY-219, SECURITY-220, SECURITY-221, SECURITY-222, SECURITY-223, SECURITY-224, SECURITY-225
- fleet (3): SETTINGS-374, SETTINGS-375, SETTINGS-376
- other single rows: SETTINGS-255 (enter_submit), SETTINGS-327 (browser_relay_settings), SETTINGS-377 (lucid_suggest), SETTINGS-378 (screen_shot), SETTINGS-412 (agent_builder)
- engine or main process only (246): SETTINGS-042, SETTINGS-043, SETTINGS-044, SETTINGS-049, SETTINGS-050, SETTINGS-051, SETTINGS-056, SETTINGS-057, SETTINGS-058, SETTINGS-059, SETTINGS-060, SETTINGS-062, SETTINGS-065, SETTINGS-072, SETTINGS-073, SETTINGS-074, SETTINGS-076, SETTINGS-077, SETTINGS-078, SETTINGS-080, SETTINGS-081, SETTINGS-088, SETTINGS-092, SETTINGS-098, SETTINGS-108, SETTINGS-110, SETTINGS-111, SETTINGS-113, SETTINGS-114, SETTINGS-115, SETTINGS-116, SETTINGS-117, SETTINGS-118, SETTINGS-119, SETTINGS-120, SETTINGS-121, SETTINGS-122, SETTINGS-123, SETTINGS-125, SETTINGS-126, SETTINGS-127, SETTINGS-144, SETTINGS-145, SETTINGS-147, SETTINGS-154, SETTINGS-159, SETTINGS-166, SETTINGS-174, SETTINGS-345, SETTINGS-346, SETTINGS-394, SETTINGS-397, SETTINGS-403, SETTINGS-413, SETTINGS-458, SETTINGS-471, SETTINGS-480, SETTINGS-482, SETTINGS-483, SETTINGS-484, SETTINGS-485, SETTINGS-486, SETTINGS-488, SETTINGS-490, SETTINGS-499, SETTINGS-500, SETTINGS-501, SETTINGS-502, SETTINGS-503, SETTINGS-504, SETTINGS-506, SETTINGS-507, SETTINGS-508, SETTINGS-509, SETTINGS-510, SETTINGS-511, SETTINGS-512, SETTINGS-513, SETTINGS-516, SETTINGS-517, SETTINGS-525, SETTINGS-540, SETTINGS-543, SETTINGS-546, SETTINGS-568, SETTINGS-574, SETTINGS-579, SETTINGS-585, SETTINGS-614, SETTINGS-629, SETTINGS-630, SETTINGS-637, SETTINGS-644, SETTINGS-659, SETTINGS-660, SETTINGS-693, SETTINGS-694, SETTINGS-695, SETTINGS-697, SETTINGS-705, SETTINGS-706, SETTINGS-707, SECURITY-001, SECURITY-002, SECURITY-003, SECURITY-004, SECURITY-005, SECURITY-006, SECURITY-007, SECURITY-008, SECURITY-009, SECURITY-010, SECURITY-011, SECURITY-012, SECURITY-013, SECURITY-014, SECURITY-015, SECURITY-016, SECURITY-017, SECURITY-018, SECURITY-019, SECURITY-020, SECURITY-021, SECURITY-023, SECURITY-025, SECURITY-026, SECURITY-027, SECURITY-028, SECURITY-029, SECURITY-031, SECURITY-032, SECURITY-033, SECURITY-034, SECURITY-035, SECURITY-036, SECURITY-037, SECURITY-038, SECURITY-039, SECURITY-040, SECURITY-041, SECURITY-042, SECURITY-043, SECURITY-044, SECURITY-045, SECURITY-046, SECURITY-047, SECURITY-048, SECURITY-049, SECURITY-050, SECURITY-051, SECURITY-052, SECURITY-053, SECURITY-054, SECURITY-055, SECURITY-056, SECURITY-057, SECURITY-058, SECURITY-059, SECURITY-060, SECURITY-061, SECURITY-062, SECURITY-063, SECURITY-066, SECURITY-067, SECURITY-068, SECURITY-069, SECURITY-070, SECURITY-071, SECURITY-072, SECURITY-073, SECURITY-074, SECURITY-075, SECURITY-112, SECURITY-113, SECURITY-118, SECURITY-120, SECURITY-121, SECURITY-122, SECURITY-123, SECURITY-124, SECURITY-130, SECURITY-132, SECURITY-133, SECURITY-134, SECURITY-135, SECURITY-136, SECURITY-137, SECURITY-138, SECURITY-139, SECURITY-140, SECURITY-141, SECURITY-142, SECURITY-143, SECURITY-144, SECURITY-145, SECURITY-146, SECURITY-147, SECURITY-148, SECURITY-149, SECURITY-150, SECURITY-151, SECURITY-152, SECURITY-153, SECURITY-154, SECURITY-155, SECURITY-156, SECURITY-157, SECURITY-158, SECURITY-159, SECURITY-160, SECURITY-161, SECURITY-163, SECURITY-164, SECURITY-165, SECURITY-172, SECURITY-181, SECURITY-182, SECURITY-183, SECURITY-184, SECURITY-185, SECURITY-186, SECURITY-187, SECURITY-188, SECURITY-189, SECURITY-190, SECURITY-191, SECURITY-192, SECURITY-193, SECURITY-194, SECURITY-195, SECURITY-196, SECURITY-198, SECURITY-226, SECURITY-227, SECURITY-228, SECURITY-229, SECURITY-230, SECURITY-231, SECURITY-232, SECURITY-233, SECURITY-234, SECURITY-235, SECURITY-236, SECURITY-242, SECURITY-266, SECURITY-271
