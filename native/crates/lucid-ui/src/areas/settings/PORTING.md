# Settings area: porting notes

Source: `desktop/renderer/settings_nav.ts`, the Settings parts of `desktop/renderer/app.ts` (`settingsShell`, `setCard`, `openSettings`, `openSettingsTo`, `closeSettings`, `showSettingsCat`, `renderSetNav`, `applySettingsLayout`, `initSettingsChrome`, the `sec*` card builders), the `settings_*`, `config_*`, `personal_*`, `gov_*`, `sec_*`, `sandbox_*`, `net_*`, `budget_*`, `usage_*`, `token_*`, `perf_*`, `system_*`, `gpu_*` modules, and `styles.css` (`#settings`, `.set-*`). Inventory: `origin/parity/inventory` `docs/parity/inventory.md` (PR #921), areas SETTINGS and SECURITY.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/browser_relay_host.ts` | not ported: engine side; the card calls its routes | |
| `desktop/chat_bg.ts` | `3317c9d23c48cf9245fb0d50496ba176b75886cb` | `2fde8987a5` |
| `desktop/dev.ts` | not ported: named for the routes the screens call | |
| `desktop/fs_browse.ts` | not ported: engine side; the browser shows its listing | |
| `desktop/network_whitelist.ts` | not ported: engine side; the card shows its verdict | |
| `desktop/renderer/app.ts` | `7d0a8c5473e169a95b33b977cb4687b8280a4bac` | `951503efe6` |
| `desktop/renderer/browser_relay_settings.ts` | `6aff87e2f94712a9dd14ae2a45c9fd858c8f2588` | `2fde8987a5` |
| `desktop/renderer/budget_gate.ts` | `b15c1016299ad98830d328cf7599e5c0fbb96bf6` | `d60a8d5f15` |
| `desktop/renderer/config_warm.ts` | `a24e72ac864a0fb20f5e1203e77bcce9551b3f8e` | `d60a8d5f15` |
| `desktop/renderer/gov_onboarding.ts` | `409d14354d0dd563f3884c6ffa9741fe4f1b3747` | `d60a8d5f15` |
| `desktop/renderer/gpu_probe.ts` | `53297cf9d9feb87d0ddad6f0042f9c2e584c5e25` | `d60a8d5f15` |
| `desktop/renderer/lucid_suggest.ts` | `0f405f35f23a0646e85593ec71e40b50c9d11fd8` | `2fde8987a5` |
| `desktop/renderer/mini_lucid.ts` | `b05fe15b8fd2fe12ec1105ff76659c291bf39218` | `2fde8987a5` |
| `desktop/renderer/net_monitor.ts` | `2699ca117a7bc903fb92aa2e682fcdcd7e16c264` | `d60a8d5f15` |
| `desktop/renderer/net_status.ts` | `5b06789c80707fa2701172ee503ee69ea1e44f89` | `d60a8d5f15` |
| `desktop/renderer/perf_tier.ts` | `1f49ad19c064d13c81fb82b0248d299fa0785a94` | `d60a8d5f15` |
| `desktop/renderer/personal_stats.ts` | `68b1d35d413978c055f5de13a3a62332561b94ec` | `2fde8987a5` |
| `desktop/renderer/sandbox_panel.ts` | `dd6a35a8263af06c411f45028eefb2a678ddc69e` | `d60a8d5f15` |
| `desktop/renderer/sec_review.ts` | `9ccf68efcbd1d668d91ef945c69617dc6cdf0711` | `d60a8d5f15` |
| `desktop/renderer/settings_nav.ts` | `0fe86af889edffbe11b609e3d4b0654440d7bb0d` | `91d18abea6` |
| `desktop/renderer/system_guard.ts` | `fcd1f1fb204c7fe423f403077ca12dd0ed34e04e` | `d60a8d5f15` |
| `desktop/renderer/token_meter.ts` | `13a6ee9d79e2be583339b39d7e9f86c137c9eb2d` | `d60a8d5f15` |
| `desktop/renderer/usage_meter_seg.ts` | `d5bb2f1c3a954c3ae897d4f206fd499562bd0780` | `d60a8d5f15` |
| `desktop/settings_store.ts` | not ported: engine side; holds the flag the card calls for | |
| `desktop/usage_meter.ts` | not ported here: `lucid_models::usage_meter` has it, and the meter words itself with it | |
| `desktop/vault_routes.ts` | not ported: engine side; the card calls its routes | |

## Look

The window, the cards and their rows follow `desktop/renderer/styles.css` and the markup in `app.ts`. Sizes, old and
new pictures and what still differs: `docs/parity/visual/settings.md`. Shared row shapes are in `form.rs`; the parts
they are made of are in the kit (`lucid_ui_kit::parts::form`).

- Controls the original sets closer than 6 px (the categories, the compartments, a recent folder and its remove
  button) are reported with `lucid_ui_kit::clip::report_tight`, so the box audit asks for their own gap.
- Personalization opens by itself until a passphrase is set (`maybeOnboardPersonal`). It is asked once per run and
  stays shut when the status cannot be read.
- The three fields of "Change passphrase" share one width (ADR-0633); in the original the last one is shorter.

## How rows were assigned

SETTINGS and SECURITY hold 911 rows. A row is taken here when the first renderer file it cites is one of this module's files or only `app.ts`, or when it cites no renderer file and its location is in Settings. Rows whose first renderer file belongs to another plan.md module stay with that module: vault (126: `vault_*`, `secret_*`), providers (119: `provider_*`, `model_*`, `local_*`, `mcp_*`, `relogin`), jobs (40: `attention_*`, `incident_*`, `recovery_*`), fleet (3: `mini_*`) and five single rows of other modules. 246 rows describe only engine or Electron main-process code (`desktop/*.ts` outside `renderer/`, no Settings location): the engine stays TypeScript, so they are not ported here; the card that shows their result closes them with it.

Taken: 372. Through PR 6: done 121, partial 95, left 156 (each with its reason), planned in later PRs 0, moved between subs 0.

## Quirks kept from the original

- Search ranks a title that starts with the first word above one that merely contains every word, so "vault" lists "Vault destinations (Enterprise)" before "Credential vault" (`searchSettings`).
- Search matches substrings, so "key" also finds "keys" and "api key" finds the vault card through "keys".
- `parseSettingsLayout` and `parseSettingsCat` are case-sensitive: "PANEL" is the window, "Overview" is not a category.
- A deep link to the unlisted `asksageQuota` strip resolves to Models with that id as the card, though the strip has no header to scroll to.
- Esc clears the search only while the search box has focus and holds text (`app.ts:8220`); elsewhere Esc closes Settings even with text in the box.
- Choosing a category resets the body scroll only when the category changes; the original also resets it on a click of the category already shown.

## Gaps the area cannot close alone

- Focus trap and focus return (SETTINGS-169, SETTINGS-170), scrim click (SETTINGS-165) and other fly-outs closing Settings (SETTINGS-195) belong to the shell overlay.
- Command palette entries "Settings: <card>" (SETTINGS-197 to SETTINGS-228): the palette lives in the shell; `SettingsArea::open_to` is the deep link they call once the shell can reach the area.

## PR 1: Frame: navigation, search, layouts, card frame, deep links (68 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-199 | Settings card "Notifications" (sub "needs you · sound · per kind") in the Appearance category, searchable b... | done (search finds Notifications: settings_nav search goldens; card in settings_appear2) |
| SETTINGS-162 | Settings overlay with header "Settings" (sliders icon), opening over every panel without closing them (flee... | done (settings_frame, settings_nav) |
| SETTINGS-163 | Window layout (default): large centered modal window with categories on the left, dimmed scrim behind, aria... | done (settings_frame, settings_nav) |
| SETTINGS-164 | Side panel layout: full-height right panel over the other panels, no scrim, not modal | done: the shell docks it on the right (`shell/windows.rs`) |
| SETTINGS-165 | Clicking the scrim closes Settings (window layout) | left: scrim click belongs to the shell overlay |
| SETTINGS-167 | Header layout toggle button: sidebar icon "Side panel\ | done (layout_button_and_card_switch_the_layout) |
| SETTINGS-168 | Esc closes Settings; with text in the search box Esc clears the search first; an open child overlay or popo... | done (settings_frame, settings_nav) |
| SETTINGS-169 | Tab and Shift+Tab focus trap inside the window layout | left: focus trap belongs to the shell overlay |
| SETTINGS-170 | On close, focus returns to the control that opened Settings and the previously lit rail button lights again... | left: focus return and rail highlight belong to the shell |
| SETTINGS-171 | On open, keyboard focus lands on the active category in the nav | done (settings_frame, settings_nav) |
| SETTINGS-172 | Settings layout choice persisted in localStorage `lucid.settings.layout` | done (the_settings_layout_and_the_last_category_are_kept) |
| SETTINGS-173 | Last-viewed category remembered in localStorage `lucid.settings.category`; a deep link overrides it | done (the_settings_layout_and_the_last_category_are_kept) |
| SETTINGS-175 | Category "Overview" (gauge icon, blurb "What's connected") | done (settings_frame, settings_nav) |
| SETTINGS-176 | Category "Workspace & profile" (folder icon, "Folder, name, personalization") | done (settings_frame, settings_nav) |
| SETTINGS-177 | Category "Models & providers" (spark icon, "Providers, gateway, local models") | done (settings_frame, settings_nav) |
| SETTINGS-178 | Category "Connectors" (plugins icon, "MCP servers and remote agents") | done (settings_frame, settings_nav) |
| SETTINGS-179 | Category "Knowledge" (graph icon, "Semantic search") | done (settings_frame, settings_nav) |
| SETTINGS-180 | Category "Security & secrets" (shield icon, "Vault, .env import, whitelist") | done (settings_frame, settings_nav) |
| SETTINGS-181 | Category "Voice" (volume icon, "Read aloud and dictation") | done (settings_frame, settings_nav) |
| SETTINGS-182 | Category "Appearance" (eye icon, "Theme, background, layout") | done (settings_frame, settings_nav) |
| SETTINGS-183 | Category "Developer" (logs icon, "Logs and diagnostics") | done (settings_frame, settings_nav) |
| SETTINGS-184 | Selecting a category shows only that category's section (h2 heading = category label, its cards in fixed or... | done (settings_frame, settings_nav) |
| SETTINGS-185 | Search box "Search settings" (search icon) in the header; typing swaps the nav for matching cards | done (settings_frame, settings_nav) |
| SETTINGS-186 | Search results: each hit shows the card title plus its category label; every word must appear in the title,... | done (settings_frame, settings_nav) |
| SETTINGS-187 | Search empty state "No setting matches “<query>”." | done (settings_frame, settings_nav) |
| SETTINGS-188 | Enter in the search box clears it and opens the first hit | done (settings_frame, settings_nav) |
| SETTINGS-189 | Clicking a search hit clears the search and deep-links to that card | done (settings_frame, settings_nav) |
| SETTINGS-190 | Deep link: opens the card's category, expands the card, smooth-scrolls it to the top, flashes it (about 1.6... | done (settings_frame, settings_nav) |
| SETTINGS-191 | Collapsible cards: header button with title, sub and chevron; every card starts collapsed; open state kept... | done (settings_frame, settings_nav) |
| SETTINGS-192 | Loading skeleton (two shimmer bars) in each card until its data arrives | done: the shimmer bars of the kit (`fetch::ready`) |
| SETTINGS-193 | Progressive hydration: each card fetches independently and is swapped in place (the old content stays until... | done (each card owns its Fetch; reading continues per card; settings_reopen) |
| SETTINGS-195 | Opening another fly-out (e.g. Creator Studio) closes Settings | left: other fly-outs closing Settings is the shell overlay |
| SETTINGS-197 | Command palette entry "Settings: What's connected" (deep link) | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-198 | Command palette entry "Settings: Workspace" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-199 | Command palette entry "Settings: Profile" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-200 | Command palette entry "Settings: Personalization" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-201 | Command palette entry "Settings: Providers" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-202 | Command palette entry "Settings: AskSage gov gateway" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-203 | Command palette entry "Settings: Local Providers" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-204 | Command palette entry "Settings: More providers" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-205 | Command palette entry "Settings: Restricted-origin models" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-206 | Command palette entry "Settings: Subagents" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-207 | Command palette entry "Settings: Judgment" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-208 | Command palette entry "Settings: Token compression" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-209 | Command palette entry "Settings: Quick connect" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-210 | Command palette entry "Settings: MCP connectors" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-211 | Command palette entry "Settings: Remote agents" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-212 | Command palette entry "Settings: Chrome browser relay" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-213 | Command palette entry "Settings: Semantic search" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-214 | Command palette entry "Settings: Credential vault" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-215 | Command palette entry "Settings: Vault destinations (Enterprise)" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-216 | Command palette entry "Settings: Import from .env" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-217 | Command palette entry "Settings: Network Whitelist" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-218 | Command palette entry "Settings: Voice" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-219 | Command palette entry "Settings: Theme" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-220 | Command palette entry "Settings: Chat background" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-221 | Command palette entry "Settings: Chat scrolling" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-222 | Command palette entry "Settings: Working status" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-223 | Command palette entry "Settings: Notifications" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-224 | Command palette entry "Settings: Mini Lucid" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-225 | Command palette entry "Settings: Floating Agents" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-226 | Command palette entry "Settings: Trivia Wire" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-227 | Command palette entry "Settings: Settings window" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-228 | Command palette entry "Settings: Developer" | left: the command palette is the shell's; it calls SettingsArea::open_to |
| SETTINGS-433 | Settings search finds Local Providers by "local", "self-hosted", "ollama", "vllm", "lm studio", "offline",... | done (settings_frame, settings_nav) |
| SETTINGS-565 | Settings search finds the Credential vault card by keywords vault, credentials, secrets, keys, rotate, back... | done (settings_frame, settings_nav) |
| SETTINGS-621 | Settings search finds the destinations card by vault, destination, enterprise, hashicorp, azure key vault,... | done (settings_frame, settings_nav) |
| SETTINGS-662 | Settings search finds the .env card by .env, env, dotenv, import, secrets | done (settings_frame, settings_nav) |

## PR 2: Overview and Appearance cards, Developer (48 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-240 | Logs panel accordion "Security event export (SIEM)" (sub "OCSF-aligned · metadata only · file sink", badge... | left: Logs rail panel, not a Settings card |
| SECURITY-241 | SIEM accordion table of recent events (up to 60, newest first): when (US Eastern), source, decision, sev, t... | left: Logs rail panel, not a Settings card |
| SETTINGS-229 | Overview card "What's connected", sub "click a tile to open its card", not collapsible | partial: card fixed and tile grid ported; sub line "status at a glance" comes from shared nav.rs (lead diff: "click a tile to open its card"); tile icons left (kit has no icon renderer) (evidence_dark_wide) |
| SETTINGS-230 | Overview tile loading state: badge "Checking", detail "Reading the current state" until that card's fetch h... | partial: Checking badge shown and stays on failed auth or asksage; in-flight state not testable with synchronous FakeEngine (empty_and_failed_routes) |
| SETTINGS-231 | Overview tile "Workspace": "Open" + path / "No folder" "Pick a folder to work in" | done (tiles_read_each_route_like_the_original) |
| SETTINGS-232 | Overview tile "Providers": "<n> connected" + names / "Not connected" "Sign in or paste a key to start chatt... | done (providers_vault_and_embeddings_variants) |
| SETTINGS-233 | Overview tile "AskSage gateway": "Connected" (lockdown on/off detail) / "Not set up" "For Government and CU... | done (tiles_read_each_route_like_the_original) |
| SETTINGS-234 | Overview tile "Local providers": "<n> added" + names / "None" "Ollama, vLLM or another self-hosted endpoint" | done (empty_and_failed_routes) |
| SETTINGS-235 | Overview tile "MCP servers": "<on>/<total> on" + names / "None" "Quick connect lists official servers" | done (empty_and_failed_routes) |
| SETTINGS-236 | Overview tile "Remote agents": "<on>/<total> on" / "None" "Hermes or OpenClaw through the agent firewall" | done (tiles_read_each_route_like_the_original) |
| SETTINGS-237 | Overview tile "Voice": "Auto-speak on" or "Selected", detail "Read aloud: <engine>, dictation: <engine>" | done (tiles_read_each_route_like_the_original) |
| SETTINGS-238 | Overview tile "Credential vault": "Protected" (Keys encrypted by Windows DPAPI/macOS Keychain/Secret Servic... | done (providers_vault_and_embeddings_variants) |
| SETTINGS-239 | Overview tile "Semantic search": "On" + model / "Needs attention" "Saved, but needs a key or a relaunch" /... | done (providers_vault_and_embeddings_variants) |
| SETTINGS-240 | Clicking an Overview tile deep-links to its card (aria "<title>: <badge>. Open its settings") | done (clicking_a_tile_opens_its_card) |
| SETTINGS-241 | Overview repaints at most once per frame as other cards load, keeping keyboard focus on the focused tile | done (tiles_read_each_route_like_the_original) |
| SETTINGS-358 | Theme card: tile grid with "Match system" ("Follows your OS. Currently <scheme>.") plus Light and Dark grou... | done (theme_tiles_show_registry_and_pick_saves) |
| SETTINGS-359 | Picking a theme turns off an active special theme; toast "<label> theme turned off" | done (special_themes_status_pin_and_theme_pick_turns_off) |
| SETTINGS-360 | Special themes: "Change with U.S. holidays and events" checkbox and a "Today:" / "Next up:" status line | done (special_themes_read_engine_kept_prefs) |
| SETTINGS-361 | Special themes listbox dropdown (Follow the calendar/None, then each holiday/event with swatch, kind, dates... | done (special_themes_status_pin_and_theme_pick_turns_off) |
| SETTINGS-362 | "Backdrop" select (Match the theme, scenes, No backdrop) and "Show it" select (On the LUCID Agent stage / B... | done (special_themes_listbox_keys_and_backdrop_selects) |
| SETTINGS-363 | Live season preview tile animating the hovered, pinned or next season, with caption | left: the animated preview tile needs the shell's season backdrop renderer |
| SETTINGS-364 | Chat background card: thumbnail or "no image", "Choose image…"/"Replace image…" (png/jpeg/webp/gif under 9... | partial: Choose image is disabled (no file picker yet, so the 9 MB check is not ported) and the thumbnail shows "image set" (no image loader for data URLs) (chat_bg_remove_and_refused_save_toasts) |
| SETTINGS-365 | Chat background "Display" select: Off / Ambient - faint 25% wash / Flashlight - reveal on hover (black back... | done (chat_bg_mode_and_remove_post_patches) |
| SETTINGS-366 | Chat scrolling "Switching agents" select: Jump to the newest message / Return to where I left off | partial: kept over a restart; the conversation does not read it (chat_scroll_select_switches, chat_scrolling_and_working_status_are_kept) |
| SETTINGS-367 | Working status "While the agent works" select: One status line (Details opens more) / Full detail | partial: kept over a restart; the conversation does not read it (working_status_defaults_and_toggles, chat_scrolling_and_working_status_are_kept) |
| SETTINGS-368 | Working status "Show a time estimate (experimental)" checkbox | partial: kept over a restart; the conversation does not read it (working_status_defaults_and_toggles, chat_scrolling_and_working_status_are_kept) |
| SETTINGS-369 | Working status "Show a progress ring" checkbox | partial: kept over a restart; the conversation does not read it (working_status_defaults_and_toggles, chat_scrolling_and_working_status_are_kept) |
| SETTINGS-379 | Floating Agents "Show floating Agents" checkbox (live) | partial: kept over a restart; no floating Agents are drawn yet (floating_agents_default_on_and_flip, floating_agents_and_the_mascot_are_kept) |
| SETTINGS-380 | Floating Agents "Suggest ideas after each turn" checkbox (at most every 3 minutes per agent) | partial: kept over a restart; no floating Agents are drawn yet (floating_agents_default_on_and_flip, floating_agents_and_the_mascot_are_kept) |
| SETTINGS-381 | Trivia Wire "Show the Trivia Wire" toggle; toast "Trivia Wire on/off"; off-state note | done (trivia_toggle_toasts_and_shows_sources_and_role_pack, the_trivia_switch_sources_and_pack_are_kept) |
| SETTINGS-382 | Trivia sources checkboxes "Past sessions & chats", "Knowledge Graph", "Code graph" | done (trivia_toggle_toasts_and_shows_sources_and_role_pack, the_trivia_switch_sources_and_pack_are_kept) |
| SETTINGS-383 | "Recycle trivia" (disabled without a model, "Generating…"); toasts "Fresh trivia ready", "Re-seed blocked",... | done (trivia_recycle_keeps_the_pack_when_blocked_or_short) |
| SETTINGS-384 | Trivia pack status "Using a generated <role> pack (<n> questions)" + "Use built-in" (toast "Back to the bui... | partial: the ticker that plays the questions is not ported (trivia_recycle_adopts_a_valid_pack_and_use_built_in_clears_it, the_trivia_switch_sources_and_pack_are_kept, model_label_matches_the_typescript) |
| SETTINGS-385 | Settings window card radios "Window" (recommended) / "Side panel" | left: drawn by the lead's settings_layout.rs |
| SETTINGS-386 | Developer card "Developer mode" checkbox: respawns the agent, shows/hides the Logs rail panel, AskSage tool... | partial: Logs rail show/hide is the shell (developer_mode_posts_rereads_and_toasts) |
| SETTINGS-387 | Developer crash-dump note naming the dump folder and its caveat | done (developer_without_a_dump_dir_has_no_crash_note) |
| SETTINGS-388 | Logs > "Network diagnostics" accordion ("OAuth localhost callback · live capture"), auto-opens on a callbac... | left: Logs rail panel, not a Settings card |
| SETTINGS-389 | Netdiag summary: capture live/off, callback probe ":1455=open/closed/timeout" (1455, 54545, 8085), listener... | left: Logs rail panel, not a Settings card |
| SETTINGS-390 | Netdiag "Listening sockets" table, watched OAuth ports starred and pinned | left: Logs rail panel, not a Settings card |
| SETTINGS-391 | Netdiag "OAuth / port <ports> events" table (newest first, "callback?" flag) and empty state "no OAuth-rele... | left: Logs rail panel, not a Settings card |
| SETTINGS-392 | Netdiag "Other network activity" table | left: Logs rail panel, not a Settings card |
| SETTINGS-393 | Netdiag "DNS resolutions" pills (Windows, last 30); clicking opens a "Whitelist <host>" popover with kind,... | left: Logs rail panel, not a Settings card |
| SETTINGS-432 | Settings overview tile "Local providers": badge "N added" with the provider names, "None" with "Ollama, vLL... | done (empty_and_failed_routes) |
| SETTINGS-615 | Settings Overview tile "Credential vault" while loading: Checking | done (empty_and_failed_routes) |
| SETTINGS-616 | Overview tile "Credential vault" badge "Not reported" / "The engine did not report its key store" | done (providers_vault_and_embeddings_variants) |
| SETTINGS-617 | Overview tile "Credential vault" warn badge "Unavailable" / "{detail}" or "The {custody} store could not be... | done (providers_vault_and_embeddings_variants) |
| SETTINGS-618 | Overview tile "Credential vault" warn badge "Plain file" / "Keys are kept in a plain file on this machine" | done (providers_vault_and_embeddings_variants) |
| SETTINGS-619 | Overview tile "Credential vault" ok badge "Protected" / "Keys encrypted by {custody}". Clicking a tile open... | done (clicking_a_tile_opens_its_card) |

## PR 3: Workspace and profile, Personalization (26 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-255 | Gov dialog choice "Yes - set up CUI (gov) mode" ("Route through AskSage gov gateway (lockdown). We'll help... | left: first-run gov dialog (onboarding) |
| SECURITY-256 | Gov dialog choice "No - standard use"; toast "Standard mode" / "You can enable AskSage gov lockdown any tim... | left: first-run gov dialog (onboarding) |
| SETTINGS-196 | Workspace pill (folder/git icon, folder name, sliders icon, repo push line) opens Settings > Workspace card | left: the workspace pill is in the title bar (shell) |
| SETTINGS-242 | Workspace card, titled with the folder name: current folder name with git/folder icon and "git" badge, full... | done (workspace_shows_current_folder_and_opens_a_typed_path) |
| SETTINGS-243 | Workspace "Folder path" input with "Browse" (native dialog "Choose or create a workspace folder", confirm "... | done, but the native dialog keeps the platform's accept label (a_picked_folder_or_a_cancel_never_opens_the_browser, browse_from_home_into_a_subfolder_up_and_confirm) |
| SETTINGS-244 | Workspace "Clone a git repo" URL input + "Clone"; toasts "Cloning…", "Cloned & opened" "Agent now works in... | done (workspace_clone_sends_the_inline_token_and_never_shows_it) |
| SETTINGS-245 | Workspace "Git access token" password field + "Save" (to the OS vault as git_pat) + "Remove" when saved; no... | done (workspace_token_saves_to_the_vault_and_clones_with_it, workspace_token_save_failure_and_remove, workspace_remove_with_nothing_deleted_still_clears) |
| SETTINGS-246 | Recent workspaces chip row (tooltip = path), click opens, small X "Remove from recents" | done (workspace_recent_chip_opens_and_x_removes, workspace_recent_chip_tip_is_its_path) |
| SETTINGS-247 | Profile card: "Name" and "Email" fields with "Save"; invalid email toast "Check the email"; success toast "... | partial: relabeling existing chat turns belongs to the chat area (profile_save_greets_with_the_attribution) |
| SETTINGS-248 | Profile managed-policy note "Managed by <org> - a corporate email is required (@domains)" | done (profile_shows_managed_policy_and_attribution) |
| SETTINGS-249 | Profile attribution note "Code activity is attributed to <identity>" (workstation hint when no email) | done (profile_shows_managed_policy_and_attribution) |
| SETTINGS-250 | Profile Role chips "Developer", "Security engineer", "Manager", "Executive" plus hero "LUCID Agent" "immers... | partial: role saved and toasted; the immersive stage flip is the shell (profile_role_pick_saves_and_toasts) |
| SETTINGS-251 | Profile "Take the tour" link replays the first-run walkthrough | left: the tour is a shell overlay |
| SETTINGS-252 | Profile refresh from disk is skipped while the user is typing in Name/Email | partial: refill skipped while Name or Email has focus, but no per-open refresh exists yet and no dedicated test (profile_save_greets_with_the_attribution) |
| SETTINGS-253 | Personalization card toggle "Learn about me to tailor responses" (off by default); off-state note "Nothing... | done (personal_toggle_on_saves_and_toasts) |
| SETTINGS-254 | Personalization unavailable state "Personalization is unavailable - update the GUI server." | done (personal_unavailable_when_the_engine_has_no_status) |
| SETTINGS-256 | Personalization unlock row: "Passphrase" + "Unlock" (Enter submits), optional "Unlock with <Windows Hello/T... | partial: Hello or Touch ID unlock is main process kgDevice (personal_unlock_on_enter_clears_the_passphrase) |
| SETTINGS-257 | Compartment selector Personal Life / Work / Combined / CUI with tone notes; switching asks for confirmation... | partial: confirmation asked inline, the kit toast has no actions (personal_scope_switch_asks_first) |
| SETTINGS-258 | KG hero button (active KG name, "select · edit · upload") opens the knowledge-graph picker | partial: KG button opens the Knowledge area, the picker popover is not ported (personal_tiles_match_personal_stat_tiles) |
| SETTINGS-259 | Personalization stat tiles with per-KG page counts filled in a second pass | done (personal_tiles_match_personal_stat_tiles, personal_tiles_show_dashes_until_page_counts_land) |
| SETTINGS-260 | Toggle "Richer graph (uses the model)" (one extra model call per turn, off by default) | partial: wired like the toggle, no dedicated test (personal_toggle_on_saves_and_toasts) |
| SETTINGS-261 | "Change passphrase" collapsible (current/new/confirm + "Change") for the main and the CUI store; mismatch t... | done (personal_passphrase_change_sends_when_matching, personal_cui_passphrase_change_sends_cui, personal_transport_error_names_the_action_and_skips_refresh) |
| SETTINGS-262 | Device unlock block: enroll "Turn on <label>" with passphrase, "Also allow my Apple Watch", "Unlock with <l... | left: device unlock is main process kgDevice |
| SETTINGS-263 | "Lock" button wipes both in-memory keys; toast "Locked" | partial: wired, no dedicated test (personal_scope_switch_asks_first) |
| SETTINGS-264 | CUI store: create, unlock, lock, "Destroy CUI records" (confirmation toast, irreversible), "Move into the C... | partial: destroy confirmed inline; create, unlock, lock and migrate wired without their own tests (personal_cui_destroy_asks_then_destroys) |
| SETTINGS-265 | Personalization card auto-expands on open while unconfigured; "Set up personalization" prompt deep-links | left: auto-expand and the setup prompt belong to the nav and shell |

### Workspace switching (WORKSPACE-321 to 333, 371 to 389)

Differences from the Electron app, all deliberate:

- Browse uses the window's native dialog, as Electron does, and never calls `/api/fs/pickfolder`
  (that route serves the browser build). rfd reports a missing Linux dialog backend as a cancel, so
  `lucid-app` checks for zenity or a `FileChooser` portal and answers `Failed`, which opens the
  in-app browser.
- "switching…" is a spinner in the card; there is no workspace bar. Send is not held during the
  switch.
- A switch raises `ShellEvent::WorkspaceOpened`: chat starts over (typed and staged prompts stay),
  the session list reloads and the other Settings cards re-read. No titlebar repo chip is mounted.
- An Open of a folder that does not exist says "Folder not found" instead of "Workspace set".

## PR 4: Models and providers category (109 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-111 | Add folder toasts: "Folder added" / warn "Folder not added" with refusal reason; cancel of picker shows no... | left: workspace folder toasts, not a providers row |
| SECURITY-162 | Show-code device login for OpenAI Codex (openai-codex-device, stored as openai-codex) | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SECURITY-248 | Command palette entry "Open AI-authored code ledger" opens Memory with the section expanded | left: command palette and memory surface |
| SETTINGS-001 | AskSage gateway key card "AskSage · Gov gateway" (ASKSAGE_API_KEY password box, Save, Clear), shown inside... | done (asksage_key_row_saves_and_refuses, not_saved_toast_lasts_and_clear_empties_the_field, debug_redacts_the_typed_key) |
| SETTINGS-002 | Providers card listing the U.S. frontier providers as collapsible per-provider cards, subtitle "U.S. fronti... | done (providers_lists_majors_with_status_and_custody, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-003 | "OpenAI · ChatGPT" card: OPENAI_API_KEY box, "Connect via OAuth" (openai-codex) and "Connect with a device... | done (providers_device_code_connect_posts_device_id_and_shows_code_box, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-004 | "Google · Gemini" card, key only (GEMINI_API_KEY), no OAuth button | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-005 | "Google · Antigravity (AI Pro / Ultra)" card, OAuth only, no key box, button "Sign in with Antigravity CLI"... | done (providers_risk_gated_sign_in_uses_engine_copy, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-006 | "Google · AI Ultra plan (pilot)" card, OAuth only, button "Sign in with Google (AI Ultra)" (risk-gated, LUC... | done (providers_risk_gated_sign_in_uses_engine_copy, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-007 | "Anthropic · Claude" card: ANTHROPIC_API_KEY box plus "Connect via OAuth" | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-008 | "xAI · Grok" card: XAI_API_KEY box plus OAuth (xai-oauth, paste-the-device-code flow: "Paste device code he... | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-009 | "GitHub · Copilot" card, OAuth only: "GitHub Enterprise domain (blank for github.com)" input + "Start Copil... | partial: the GitHub Enterprise domain field is named but paints no placeholder text |
| SETTINGS-010 | "Azure · OpenAI" card, AZURE_OPENAI_API_KEY box | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-011 | Azure "Sign-in" select: "API key" (default) / "Microsoft Entra ID: managed identity (Azure VM)" / "Microsof... | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-012 | Azure "Managed identity client ID (optional)" field, placeholder "user-assigned identity; blank = the VM's... | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-013 | Azure "Resource name" field, placeholder "my-resource → my-resource.openai.azure.com" | partial: mounted in the Settings card, but the placeholder's U+2192 has no glyph in the current font |
| SETTINGS-014 | Azure "…or full base URL" field (AZURE_OPENAI_BASE_URL) | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-015 | Azure "API version" field, placeholder "v1 (default)" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-016 | Azure "Deployment map (optional)" field, placeholder "gpt-4o=my-deploy,o3=my-o3" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-017 | "Google Cloud · Gemini Enterprise" card, GOOGLE_CLOUD_API_KEY box | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-018 | Vertex "GCP project ID" field (GOOGLE_CLOUD_PROJECT) | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-019 | Vertex "Location" field, placeholder "us-central1 (or global)" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-020 | Vertex "Service-account JSON (blank = gcloud OAuth / ADC)" field (GOOGLE_APPLICATION_CREDENTIALS) | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-021 | Vertex "Private CA bundle (air-gapped / GDC zone CA)" field (NODE_EXTRA_CA_CERTS) | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-022 | "Perplexity · Sonar" card, key only (PERPLEXITY_API_KEY), OAuth button hidden | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-023 | "Amazon · Bedrock" card, AWS_BEARER_TOKEN_BEDROCK box; Bedrock models stay hidden in the picker until a key... | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-024 | Bedrock "Access key ID" field, secret (masked, last4 only), placeholder "AKIA…" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-025 | Bedrock "Secret access key" field, secret, placeholder "wJalr…" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-026 | Bedrock "Region (optional)" field, placeholder "us-east-1" | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-027 | "More providers" card listing the third-party providers, hidden behind "Type ACKNOWLEDGE to reveal" + "Reve... | done (more_providers_reveal_needs_the_exact_word, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-028 | "OpenRouter" card: OPENROUTER_API_KEY plus OAuth | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-029 | "DeepSeek" card, key only | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-030 | "Moonshot · Kimi" card, key only | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-031 | "Alibaba · Qwen" card: QWEN_PORTAL_API_KEY plus OAuth (qwen-portal) | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-032 | "Z.AI · GLM" card, key only | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-033 | "MiniMax" card, key only | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-034 | "Groq" card, key only | done (providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-036 | "TypeSafe · Jev judgment" key card in the Judgment card; whether its key is saved drives the judge chain (t... | done (judgment_select_reset_and_typesafe_key, judge_chain_follows_a_typesafe_key_save) |
| SETTINGS-037 | Per-provider status badges "OAuth active", "key ••<last4>", "configured" (only extra fields set), "not set" | done (providers_lists_majors_with_status_and_custody) |
| SETTINGS-038 | Saved fields pre-fill: non-secret values fill the input; secret fields show placeholder "saved ••<last4> -... | done (providers_card_badges_and_extra_fields_post_and_clear, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-039 | A connected card shows the OAuth identity (identity_key) or "connected" | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-040 | Key custody note from the auth snapshot: "Keys are encrypted by the OS vault (Windows DPAPI / macOS Keychai... | done (providers_lists_majors_with_status_and_custody) |
| SETTINGS-041 | Risk-gated sign-in box inside the card: "Reading the account-risk warning…", then copy title, warning text,... | done (providers_risk_gated_sign_in_uses_engine_copy, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-045 | When omp's warning text cannot be read, the fixed copy is shown with "LUCID could not read omp's own warnin... | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-046 | Continue stays disabled until the box is ticked; the engine refuses without acceptance: "This sign-in needs... | done (providers_risk_gated_sign_in_uses_engine_copy, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-047 | Gated paste step: "Finish in your browser, then paste the code here", copy.paste text, input "Paste the aut... | partial: the code field is named but paints no placeholder text |
| SETTINGS-048 | After the code is sent, the card shows copy.waiting ("Code sent. Waiting for Google… This card updates on i... | done (providers_risk_gated_sign_in_uses_engine_copy, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-052 | Gated cards have no "Add another account" button | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-053 | A Login click from the re-login notice or picker for a gated, device-code or Copilot provider opens the Pro... | left: Provider Hub modal belongs to the providers area |
| SETTINGS-054 | Card note "Sign-in failed: <reason> <next step>" on a not-connected card for 15 minutes after a failed attempt | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-055 | Persistent toast "<Provider>: sign-in failed" with reason plus hint and an OK button | left: sign-in poll toasts belong to the providers area sign-in flow |
| SETTINGS-061 | Sign-in poll (2 s, about 5 min, re-checks when the window becomes visible) ends with toast "Connected - mod... | left: sign-in poll toasts belong to the providers area sign-in flow |
| SETTINGS-063 | Always-visible "Sign out of all providers" button with tip "Delete EVERY saved OAuth login - all providers,... | done (sign_out_all_confirms_first) |
| SETTINGS-064 | Confirm toast "Sign out of all providers?" with "Sign out of all" / "Cancel"; then "Signed out of all provi... | partial: the confirmation is an inline box, not a toast |
| SETTINGS-066 | Per-provider account list: row with active dot, name plus dim " · <identity>" or "••<last4>", "parked" badg... | done (providers_accounts_block_switch_add_rename_remove, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-067 | Provider accordion summary pill "<N> account(s) · <active name>" | done (providers_golden_hub) |
| SETTINGS-068 | Switch account by clicking its dot (aria "Switch to this account" / "Active: omp is using this account"): O... | done (providers_accounts_block_switch_add_rename_remove, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-069 | Add a named API-key account: "Name, e.g. Work" + "Paste <ENV>…" + "Add account"; toasts "Name and key requi... | done (providers_accounts_block_switch_add_rename_remove, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-070 | Rename account prompt "Rename account", label "Name", placeholder "e.g. Work"; toasts "Account renamed" / "... | partial: mounted in the Settings card; the name is edited in the row, not in a "Rename account" prompt |
| SETTINGS-071 | Remove account confirm: OAuth "Disconnect this account from omp: remove "<name>"?", key "Remove "<name>" an... | partial: mounted in the Settings card; the confirmation is an inline row, not a confirm toast |
| SETTINGS-075 | Account hint note: "Add another account below signs in a second subscription account without signing out th... | done (providers_accounts_block_switch_add_rename_remove, every_provider_card_opens_in_settings_with_its_controls) |
| SETTINGS-079 | "Continue on" click: toast "A turn is still running" if busy; "The account did not switch" on failure; on s... | left: usage-limit card is in chat |
| SETTINGS-086 | Re-login re-check (throttled to 15 s) on boot, window focus and every config adopt | left: shell background re-check |
| SETTINGS-091 | After a re-login the displaced model comes back, toast "Back on <model>" / "You logged in to <provider> aga... | left: shell re-login restore toast |
| SETTINGS-093 | AskSage base URL input (placeholder "https://api.civ.asksage.ai/server") + "Save URL"; toast "AskSage base... | done (asksage_base_url_saves_with_toast, base_url_placeholder_when_blank) |
| SETTINGS-094 | "CUI lockdown" toggle ("Only AskSage (CUI-authorized) and local DGX enclave services. Direct providers are... | partial: toggle, refusal, ON/off toasts and org lock done; the chat model switch to an allowed model and the DoD banner belong to the chat area and the shell (lockdown_toggle_turns_on_with_an_enclave_and_off) |
| SETTINGS-096 | Gateway status note "Gov gateway active - AskSage models appear in the picker, with monthly-usage and scann... | done (asksage_status_note_and_quota_strip_follow_configured) |
| SETTINGS-097 | "AskSage Monthly Token Usage" bar above Providers: "<used> / <limit>", "<pct>% used · <n> left", green/ambe... | done (asksage_status_note_and_quota_strip_follow_configured, quota_strip_and_datasets_reload_after_the_key_lands, ramp_matches_quota_display) |
| SETTINGS-100 | Gov usage refreshes on the 5-minute budget poll | left: shell budget poll |
| SETTINGS-101 | "Gov datasets & persona" accordion: dataset chips toggle RAG grounding, "<n>/<m> selected", empty "No datas... | done (datasets_toggle_and_rag_persona, datasets_post_keeps_the_engine_order, datasets_empty_state) |
| SETTINGS-102 | "RAG persona" button and dropdown ("RAG persona native · /query", "No persona - plain grounded RAG"); toast... | done (datasets_toggle_and_rag_persona, rag_persona_cleared) |
| SETTINGS-103 | Titlebar datasets chip "Datasets" / "<n> dataset(s)": dropdown "RAG datasets ground the AskSage RAG model",... | left: titlebar datasets chip, drawn by the shell titlebar |
| SETTINGS-104 | Composer "Persona" chip and dropdown "Persona scanned before use" with "No persona - default behavior", per... | left: composer persona chip, drawn by the composer |
| SETTINGS-105 | Applying a persona scans it first (blocked if unscannable); toasts "Persona: <title>" / "Scanned clean - ad... | left: composer persona apply and scan, drawn by the composer |
| SETTINGS-161 | Left-rail Settings button (sliders icon, tooltip "Settings"): first click opens Settings, second click clos... | left: shell left rail |
| SETTINGS-194 | Models category footer note "Keys are stored on this machine and passed to omp as env vars - never sent any... | left: Models category footer is drawn by the Settings frame |
| SETTINGS-266 | Providers card mount (skeleton, then hydrated; "Open the Provider Hub", "Sign out of all providers") | partial: mount and hub button done; skeleton is the shared fetch spinner (providers_lists_majors_with_status_and_custody) |
| SETTINGS-267 | AskSage gov gateway card mount, plus the unlisted monthly-tokens strip shown only when configured | done (asksage_status_note_and_quota_strip_follow_configured) |
| SETTINGS-268 | Local Providers card mount (auto-collapsed, filled by hydrateLocalProviders) | done (local_providers_card_holds_the_whole_screen): the card draws the whole screen |
| SETTINGS-269 | "More providers" gate: danger note + "Type ACKNOWLEDGE to reveal" input, "Reveal" enabled only for exact te... | done (more_providers_relock) |
| SETTINGS-270 | "Restricted-origin models" card (only when China-origin models exist): "<n> hidden" + "Type ACKNOWLEDGE to... | partial: header subtitle stays static nav text, count shown in body (sovereignty_counts_and_unlocks) |
| SETTINGS-271 | Subagents card select "Subagents may pick their model": Off (default) / Only in eval agents / On; lockdown... | done (subagents_select_and_clamp, subagents_org_model_policy_note) |
| SETTINGS-272 | Judgment card select "Judgment backend": None / Auto / Jev (TypeSafe) / Your models; lockdown note; effecti... | done (judgment_select_reset_and_typesafe_key, judgment_locked_shows_the_clamp_and_disables_the_select) |
| SETTINGS-273 | Token compression card: "Compress context with headroom" toggle with "running · :<port>" badge when install... | done (compression_toggle_posts_and_toasts) |
| SETTINGS-409 | Model list re-loaded once the link stabilizes during boot (at most every 15 s); engine probe recovery hides... | left: shell boot model reload |
| SETTINGS-434 | Ask Lucid action open_view "local-models" opens Settings at Local Providers | left: Ask Lucid open_view handler, Ask Lucid area |
| SETTINGS-442 | Enclave toggle toasts: "Marked as a DGX enclave host", "Enclave attestation removed", or "Couldn't save the... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-444 | Reachability toasts: "Testing connection…", "Endpoint reachable" ("HTTP n · auth required (the key is sent... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-446 | Row Discover toasts: "Asking the endpoint…", "Not reachable", "The endpoint refused the key", "No models re... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-448 | Inline key field "Paste the key/token → OS-encrypted vault" plus "Save key" stores it in the vault; toasts... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-454 | Tool output window save toasts "Tool output window saved" ("It applies the next time LUCID starts.") or "Co... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-457 | Preset chip click appends its model id to Model ids (deduped), switches auth from none to Bearer token, nam... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-479 | Discover-models toasts: "Enter a base URL first", "Asking the endpoint…", "Not reachable", "This endpoint n... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-496 | Endpoint add result toasts: "Confirm the host first", "Already added", "Couldn't add the endpoint", "Local... | done: the Settings card draws the providers area screen (settings_mount_states) |
| SETTINGS-498 | Mailbox file rejections shown as reasons: credential-like field, unsupported version, bad id slug, baseUrl... | left: local providers UI, providers area module |
| SETTINGS-519 | Family header click collapses/expands the section; state persists in localStorage "lucid.model-fam-collapse... | left: model picker surface |
| SETTINGS-531 | "Restricted-origin models" Settings card: "N hidden" with danger note, input "Type ACKNOWLEDGE to unlock",... | partial: header subtitle stays static nav text, count shown in body (sovereignty_hidden_without_china_models) |
| SETTINGS-544 | Provider Hub modal "Connect a provider" ("Sign in with a subscription (OAuth) or paste an API key. Models a... | left: Provider Hub modal belongs to the providers area |
| SETTINGS-545 | Hub entry point: Settings Providers button "Open the Provider Hub" | done (providers_lists_majors_with_status_and_custody) |
| SETTINGS-547 | Hub entry point: command palette "Connect a provider…" (hint "providers") | left: command palette entry, providers area or palette |
| SETTINGS-549 | Hub onboarding block "New here? Open the guided setup ... or type /providers" with button "Guided setup: ch... | left: Provider Hub modal belongs to the providers area |
| SETTINGS-553 | "Re-lock" link on the unlocked open section; the acknowledgment stays in sync with Settings "More providers" | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-556 | Tile click expands an inline accordion with the accounts block and the provider's OAuth/key config (one ope... | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-557 | Hub tile config actions: save key (toasts "Nothing to save", "<ENV> saved", "<ENV> not saved"), clear key,... | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-558 | Empty hub section text "none available" | left: drawn by areas/providers provCard (port/ui-providers); Settings mounts it once that lands |
| SETTINGS-559 | Hub section "Local & self-hosted" ("your hardware · unified NGINX endpoint"): a tile per configured local p... | left: Provider Hub tile, providers area hub |
| SETTINGS-560 | Hub local preset tiles (one per preset, badge = params such as "~120B MoE") open Settings > Local Providers... | left: Provider Hub tile, providers area hub |
| SETTINGS-561 | Hub tile "Add a custom endpoint" (badge "manual") opens Settings > Local Providers | left: Provider Hub tile, providers area hub |
| SETTINGS-696 | Local Providers: models.yml is rewritten with vault-held keys and LUCID_LP_<ID>_KEY is set. A provider rebo... | left: engine-side vault env rewrite, no Settings surface |

### Provider cards in Settings (review of PR #1110)

- `HubUi::embed` draws one full-width row per provider (`provAccordion`), with the status words and the account
  pill on the row, and any number of rows open. The hub modal keeps its tile grid.
- `Card::background` lands replies and runs the sign-in poll while Settings is closed, and `reopen` keeps the
  Providers and More providers cards while `HubUi::pending` or their own call is. The poll asks for no frame of
  its own while not drawn: it rides the frames the shell already draws (the secret request poll, every 3 s).
- The key custody note and the frontier list come from the hub's own `/api/auth` status.
- The secret request dialog consumes Escape, and `Shell::main_rect` is `None` while it is open.
- Not ported: the subscription notice and the per-card plan guide link (APPA-557, APPA-568); the placeholder text
  of the Copilot domain field and of the pasted code field (SETTINGS-009, -047).

## PR 5: Connectors, Knowledge, Voice (32 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-022 | Managed `mcpCatalog`: org-authorized https MCP servers replace community catalog in Settings > Connectors "... | done (quick_connect_oauth_tile_posts_the_catalog_entry_and_marks_it_connected, org_catalog_matches_the_spec) |
| SETTINGS-035 | "ElevenLabs · Voice" key card, shown in the Voice card and never in the model-provider lists | partial: name, key badge, Save/Clear via /api/auth/key, hint and links; full provider card (accounts, quota) is the providers card port (elevenlabs_key_saves_through_the_engine) |
| SETTINGS-124 | Embeddings key reaches the engine as LUCID_EMBEDDINGS_KEY only when embeddings are enabled with bearer or a... | left: key reaches the engine as LUCID_EMBEDDINGS_KEY in the main process (cred_env.ts), not a Settings surface |
| SETTINGS-274 | Quick connect card "Quick connect", sub "official MCP servers", not collapsible | done (quick_connect_shows_the_community_catalog_and_filters_by_chip) |
| SETTINGS-277 | Quick connect empty filter state "Nothing in this category." | partial: empty filter text drawn but unreachable since chips come only from present categories, as in the original (quick_connect_shows_the_community_catalog_and_filters_by_chip) |
| SETTINGS-278 | Quick connect tile: name, vendor, category badge, auth badge ("OAuth sign-in" / "Token" / "No sign-in"), no... | done (quick_connect_oauth_tile_posts_the_catalog_entry_and_marks_it_connected) |
| SETTINGS-279 | Tile already configured: badge "Connected" or "Added, off", button "Manage" jumps to MCP connectors | done (quick_connect_configured_tile_shows_its_state_and_manage_jumps) |
| SETTINGS-281 | Token-auth tile: first Connect reveals an inline password field "<name> token" (Enter connects); empty toke... | done (quick_connect_token_tile_asks_for_the_token_then_connects_on_enter) |
| SETTINGS-283 | Quick connect footnote: connecting adds to MCP connectors below; tool output still scanned | done (quick_connect_shows_the_community_catalog_and_filters_by_chip) |
| SETTINGS-318 | MCP connectors card: per-server row with name, transport badge, "on"/"off" badge, "token ••<last4>", URL, "... | done (mcp_rows_show_badges_and_toggle_and_remove) |
| SETTINGS-319 | MCP connectors empty state "No MCP servers yet. Add one below - it's handed to the agent via omp's native M... | done (mcp_empty_state_and_add_form) |
| SETTINGS-320 | "Add an MCP server" form: Name, Server URL, Transport (HTTP/SSE), Bearer token (optional), "Connect"; toast... | done (mcp_empty_state_and_add_form) |
| SETTINGS-321 | MCP connectors note "Auth + config only - omp owns the MCP connection ... Authorization: Bearer header..." | done (mcp_rows_show_badges_and_toggle_and_remove) |
| SETTINGS-323 | Remote agents card: row with name, kind badge, on/off, "perm: <policy>", command line, Disable/Enable, Remo... | done (agent_rows_show_policy_and_command_and_toggle_and_remove) |
| SETTINGS-324 | Remote agents empty state "No remote agents yet. Add a hermes/openclaw connection below..." | done (agents_empty_state_and_add_form) |
| SETTINGS-325 | "Add a remote agent" form: Name, kind (hermes/openclaw/acp), Command, Args, permissions deny/allow, "Connec... | done (agents_empty_state_and_add_form) |
| SETTINGS-326 | Remote agents firewall note (scanned both ways, UNTRUSTED_CONTENT, default deny, prefer --token-file) | done (agent_rows_show_policy_and_command_and_toggle_and_remove) |
| SETTINGS-328 | Semantic search card: intro note with active/off/"needs a key / relaunch" pill; "Enable semantic search" to... | done (embeddings_pill_and_reindex_follow_the_engine) |
| SETTINGS-329 | Semantic search fields Base URL, Embedding model, Dims, Auth (No auth/Bearer key/API-key header), key field... | done (embeddings_cloud_key_is_vaulted_then_saved_with_its_ref, auth_select_sends_the_api_key_header_kind, second_save_keeps_the_vault_ref_from_the_save_reply) |
| SETTINGS-330 | Semantic search "Test": probes one vector, fills Dims; toasts "Endpoint reachable", "Couldn't reach the end... | done (embeddings_test_fills_dims_and_toasts) |
| SETTINGS-331 | Semantic search "Save": vaults a key, toasts "Semantic search saved/off" with "Relaunch"/"Later" when a clo... | partial: no Relaunch/Later toast actions in the kit (embeddings_cloud_key_is_vaulted_then_saved_with_its_ref) |
| SETTINGS-332 | Semantic search "Re-index knowledge graphs" (only when active); toasts "Semantic index rebuilt" (<n> passag... | done (embeddings_reindex_toasts_counts) |
| SETTINGS-347 | Voice card: ElevenLabs key row, STT note, "STT engine" select (Offline Whisper - air-gap / DoD; Whistle (in... | done (stt_engine_choice_is_posted_and_hides_the_whisper_url) |
| SETTINGS-348 | "Whisper URL" field (only for Offline Whisper), default http://localhost:9000 | done (url_fields_show_the_engine_defaults, url_edits_compare_to_the_last_saved_value) |
| SETTINGS-349 | Local Whisper block: hardware summary, model tier select (unrunnable tiers greyed with reason), "Install &... | partial: all drawn and wired; only Remove tested, Install and start, Stop and live progress untested (removing_a_whisper_model_posts_its_tier) |
| SETTINGS-350 | "TTS engine" select: ElevenLabs, ChatGPT / OpenAI, Kokoro - offline, dots.tts; engines that cannot speak ar... | done (unready_tts_engine_is_greyed) |
| SETTINGS-351 | "dots.tts URL" field (only for dots.tts), default http://127.0.0.1:8084 | done (url_fields_show_the_engine_defaults, activation_shows_the_endpoint_url) |
| SETTINGS-352 | Imported voice endpoints: "Endpoints" select (choosing one activates it, toast "Endpoint activated"), "Impo... | partial: import is a paste field, no OS file dialog in native crates (pasted_endpoint_imports_or_is_rejected) |
| SETTINGS-353 | "Voice" picker (Favorites optgroup first, then All voices; "loading voices…"; "no voices to list" with an e... | partial: favorites first, failed list note and favorite toggle tested; "loading voices" state untested because the fake engine answers synchronously (favorites_list_first_and_a_failed_list_says_so, favorite_toggles_the_selected_voice) |
| SETTINGS-354 | "Auto-speak" checkbox: read every reply aloud as it streams | done (turning_auto_speak_off_clears_conversation) |
| SETTINGS-355 | "Conversation" checkbox (hands-free turn-taking), disabled unless auto-speak | done (turning_auto_speak_off_clears_conversation) |
| SETTINGS-356 | "Spoken digest" checkbox, disabled unless auto-speak | done (spoken_digest_checkbox_posts_the_flag, read_aloud_matches_voice_flags_ts) |

## PR 6: Security: Network Whitelist and the security panels (sandbox, review, network, GPU, meters, CUI onboarding) (89 rows)

| Row | Function | Status |
|---|---|---|
| SECURITY-024 | Managed `browserRelay` mode `off` (refuse install) / `user` (default, install from Settings) / `auto` (regi... | left: managed browserRelay mode is main-process policy (desktop/managed_config.ts), not a renderer module |
| SECURITY-030 | Managed locks disable exec, egress, loop dial, models and collab controls in UI | partial: only the whitelist posture toggles lock in this card; other locked controls are on other surfaces (managed_policy_locks_toggles) |
| SECURITY-090 | "Runtime sandbox" accordion in Security panel (key sec.sandbox), subtitle "runtime-isolated" / "not isolate... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-091 | Runtime sandbox section before agent start: subtitle "N directory grant(s)" or "not started" | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-092 | Posture row "isolated" pill: "Exec runs runtime-isolated via <backend> (<tier>) - declared network/exec cap... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-093 | Posture row "exec blocked" pill: "Exec is fail-closed BLOCKED: <reason>" | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-094 | Posture row "off" pill: "Exec is not runtime-isolated: you turned the Windows sandbox off. The argv gate +... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-095 | Posture row "not isolated" with fallback headline per cause (e.g. "Not isolated yet: this PC needs a one-ti... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-096 | Posture row generic "not isolated": "Exec is not runtime-isolated on <platform> (disclosed passthrough)..." | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-097 | Egress row "mediated" pill: "Subprocess egress is routed through the loopback proxy..." | left: sandbox panel egress row, not a Settings surface |
| SECURITY-098 | Egress row "network-off" pill: "No egress proxy this session - subprocess network is denied (fail-closed)." | left: sandbox panel egress row, not a Settings surface |
| SECURITY-099 | "Subprocess reach-outs refused (this session)" list: channel pill (dns/connect), host, reason; ring of last 50 | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-100 | Empty state "No subprocess reach-outs have been refused this session." | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-101 | Windows sandbox switch text "The Windows sandbox is on when this host can run the agent inside it." with "T... | partial: logic and widget done, mount needs the Security rail (turn_off_posts_the_mode_and_toasts_the_reply) |
| SECURITY-102 | "You turned the sandbox off..." with "Turn on" button (first time asks for Windows admin approval to regist... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-103 | "Remove from Windows" button removes loopback registration via elevated helper (--unregister-loopback); ref... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-104 | Policy lock row "Your organization's policy keeps the sandbox on. It cannot be turned off here." (switch hi... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-105 | Toasts after mode change: "Sandbox off" / "Sandbox on" / "Registration removed", or warn "Sandbox unchanged... | partial: toasts done, mount needs the Security rail (turn_off_posts_the_mode_and_toasts_the_reply) |
| SECURITY-106 | MXC host prep card: "The Microsoft eXecution Container executor is staged (...) but this host still needs N... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-107 | "Prepare host (administrator)" button: one UAC prompt runs wxc-host-prep, loopback registration, NUL device... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-108 | MXC prepared row "MXC executor staged (...); the host is prepared." with boot-task note | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-109 | "Add folder (read-only)" button opens Windows folder picker, grants rx ACE | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-110 | "Add folder (read-write)" button, grants rw ACE | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-114 | Org-managed folders lock row "Your organization manages which folders the sandbox can reach. Ask your admin... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-115 | "Directory grants (standing, until revoked)" list: mode pill read-only/read-write, path with tooltip, reaso... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-116 | Grant "Revoke" button removes ACE then saved row; toast "Grant revoked" ("...Restart affected MXC agents...... | partial: logic and widget done, mount needs the Security rail (a_failed_revoke_warns_and_keeps_the_row) |
| SECURITY-117 | "not confirmed" pill on grants imported from old ~/.omp list, note "Found in an old grant list the agent co... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-119 | "Always allowed (LUCID's runtime and your organization's policy)" list: workspace rw, policy folders, agent... | partial: logic and widget done, mount needs the Security rail (sandbox_section_matches_the_typescript_text) |
| SECURITY-127 | Approve & retry one block: status approved, SIEM event block_approved | left: live block Approve row is the Security rail queue (app.ts), not a ported module |
| SECURITY-129 | "Dismiss all N" two-click armed button acknowledging every active block | left: Dismiss all armed button is the Security rail queue (app.ts), not a ported module |
| SECURITY-131 | CUI lockdown label "CUI lockdown" / "Only AskSage (CUI-authorized) and local DGX enclave services" | partial: LOCKDOWN_LABEL constant only, the toggle is on the AskSage card (Models sub) |
| SECURITY-213 | Startup recovery after an unclean exit: notice "<headline> Restoring your previous session…" while the prev... | partial: ported in `jobs/recovery/startup.rs`; the walker over the composer is FLEET-471 (security_213_214_an_unclean_exit_is_named_then_restored) |
| SECURITY-214 | Startup recovery outcome "<headline> Your previous session was restored." (incident settled as recovered) | done in `jobs/recovery/startup.rs` (security_213_214_an_unclean_exit_is_named_then_restored) |
| SECURITY-215 | Startup recovery outcome "Your previous session could not be recovered. A new session was started." (incide... | done in `jobs/recovery/startup.rs` (security_215_no_valid_yes_from_the_engine_is_a_failed_restore) |
| SECURITY-216 | Startup recovery skips the restore when there was no previous session (settled recovered) or a live turn wa... | done in `jobs/recovery/startup.rs` (security_216_the_restore_is_skipped) |
| SECURITY-217 | Other unseen incidents (up to 3) each get their own notice at launch and are marked seen | done in `jobs/recovery/startup.rs` (security_217_up_to_three_other_incidents_after_the_startup_one) |
| SECURITY-243 | Memory panel accordion "AI-authored code" with header "+N / −M lines" and badge = model count, always prese... | left: AI-authored code accordion is the Memory rail (app.ts, ailoc_*), not a ported module |
| SECURITY-244 | AI-authored code empty state: header "none yet" and "No AI-authored lines recorded yet - they'll appear her... | left: AI-authored code accordion is the Memory rail (app.ts, ailoc_*), not a ported module |
| SECURITY-245 | AI-authored code summary: added (+, green), removed (−, red), edits, "N models · M repos", attribution line... | left: AI-authored code accordion is the Memory rail (app.ts, ailoc_*), not a ported module |
| SECURITY-246 | AI-authored code per-model table (model, added, removed, edits), sorted by lines added | left: AI-authored code accordion is the Memory rail (app.ts, ailoc_*), not a ported module |
| SECURITY-247 | AI-authored code "by repo · identity" table (repo basename with full-path tooltip, model, who with "⌂" for... | left: AI-authored code accordion is the Memory rail (app.ts, ailoc_*), not a ported module |
| SECURITY-249 | Intel Wire: executive Trivia Wire interleaves "INTEL" headline lines (source, headline, age) from curated d... | left: Intel Wire is the Trivia Wire surface and desktop/intel_news.ts, not a ported module |
| SECURITY-254 | First-run dialog "Do you handle Government CUI?" with explanation text, asked once after the email/attribut... | partial: decision and question widget done, mount needs the first-run onboarding shell (warm_gov_and_budget_match_the_spec) |
| SECURITY-257 | Gov question skipped when already answered; auto-recorded as CUI without asking when enterprise policy forc... | partial: decision done, mount needs the first-run onboarding shell (warm_gov_and_budget_match_the_spec) |
| SECURITY-258 | CUI setup dialog "Set up CUI (gov) mode" with lockdown explanation; opening it saves the CIV endpoint https... | partial: dialog widget done, endpoint save and mount need the onboarding shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-259 | CUI setup "How to get your AskSage API token" numbered steps (sign in at asksage.ai, Settings > Account, "M... | partial: dialog widget done, mount needs the onboarding shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-260 | CUI setup field "AskSage API key" (masked, placeholder "Paste your AskSage API key", autofocused) | partial: dialog widget done, autofocus and mount need the onboarding shell; placeholder hint missing, kit secret_field lacks a hint param; key redacted in Debug (gov_setup_refuses_an_empty_key_then_saves, debug_output_never_shows_the_asksage_key) |
| SECURITY-261 | CUI setup field "Gov (CIV) routing endpoint" ("prefilled for you"), editable | partial: dialog widget done, mount needs the onboarding shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-262 | CUI setup note "This lives in Settings → AskSage gov gateway → "<lockdown label>". We'll take you there so... | partial: dialog widget done (">" stands in for the arrow, the kit font lacks it), mount needs the onboarding shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-263 | "Save & turn on Lockdown" saves the key, endpoint and lockdown, switches the model to a gov model, shows th... | partial: plan and toast done, model switch, DoD banner and saves need the shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-264 | Error "Paste your AskSage API key to turn on lockdown, or choose "I'll add it later"." when saving with an... | partial: dialog widget done, mount needs the onboarding shell (gov_setup_refuses_an_empty_key_then_saves) |
| SECURITY-265 | "I'll add it later" keeps the endpoint but does not enable lockdown; toast "Finish CUI setup in Settings" /... | partial: plan and toast done, saves and Settings jump need the shell (warm_gov_and_budget_match_the_spec) |
| SECURITY-267 | "Mark all N reviewed" bulk button when more than one active row; toast "N marked reviewed" / "Cleared from... | partial: split logic done, bulk button needs the Security rail queue (findings_and_reviewed_split_match_the_spec) |
| SECURITY-268 | Reviewed shelf: collapsed "N reviewed · still isolated · audit kept" details holding already-reviewed rows | partial: split logic done, shelf needs the Security rail queue (findings_and_reviewed_split_match_the_spec) |
| SECURITY-269 | Quarantine review / Approval queue empty states "Nothing awaiting review" / "No approvals waiting"; accordi... | partial: active count logic done, empty states need the Security rail queue (findings_and_reviewed_split_match_the_spec) |
| SECURITY-270 | Findings overview "Mark all seen" / "Mark N seen" button; chip switches to "new findings" counting only fin... | partial: fresh findings and badge done, button needs the Security rail (findings_and_reviewed_split_match_the_spec) |
| SETTINGS-095 | Managed note "Managed by <org> - gov-gateway-only routing is enforced." | left: managed note lives on the AskSage card (Models sub) and needs the managed policy feed |
| SETTINGS-099 | Status-bar "Gov <pct>%" chip (lock tag when lockdown on); click re-checks with toast "Gov usage refreshed"... | left: status-bar Gov chip needs the status bar and the AskSage usage route; not in the ported modules |
| SETTINGS-109 | Store-from-file native dialog "Choose an auth file (token / PEM / API key / config)" with filters "Keys & t... | left: native file dialog and credStoreFile live in the Electron main process, no engine route |
| SETTINGS-112 | Rotation badges "expired", "rotation due" (danger), "expires in Nd", "rotate in Nd" (warn), "rotated Nd ago... | left: rotation badges need credential metadata from main-process credList, no engine route |
| SETTINGS-333 | Credential vault, Vault destinations (Enterprise) and Import from .env card mounts | done: cards mounted (settings_mounts) |
| SETTINGS-334 | Network Whitelist toggle "Allow web search" (pre-checked) with shield info tooltip; toast "Web search on/off" | done (web_search_toggle_posts_and_toasts) |
| SETTINGS-335 | Network Whitelist toggle "Allow all websites + local LAN" (pre-checked); toast "Allow all on" / "Whitelist... | done (allow_all_toggle_posts_and_toasts) |
| SETTINGS-336 | Managed lock: both posture toggles disabled, note "Managed by your organization - the curated whitelist is... | done (managed_policy_locks_toggles) |
| SETTINGS-337 | With "Allow all" on, the entry list and form are dimmed (standby) | done (allow_all_dims_list_and_form) |
| SETTINGS-338 | Whitelist entry row: pattern, Domain/IP badge, zone badge, scope badge (Always/Project/This loop with toolt... | partial: pattern, kind, zone, scope, budget and auth kind with username drawn; last4, rotation badge and Rotate need main-process credList (entries_show_their_badges) |
| SETTINGS-339 | Whitelist empty state "No whitelisted sites yet. Add a domain or IP range below..." | done (empty_list_says_so) |
| SETTINGS-340 | "Add to whitelist" form: pattern, kind, zone, scope, calls/loop budget, "Add"; toasts "Pattern required", "... | partial: form without the auth disclosure, which needs main-process credStore (add_posts_the_entry_and_toasts) |
| SETTINGS-341 | "Requires an auth token? (optional)" disclosure: auth kind (JWT/OAuth/SAML/PEM/API key/User/Pass), label, u... | left: credStore and credStoreFile are main-process only, no engine route |
| SETTINGS-342 | Whitelist entry "Rotate" popover: paste a new secret or "From file"; toasts "Credential rotated", "Rotation... | left: credRotate and credRotateFile are main-process only, no engine route |
| SETTINGS-343 | Whitelist entry "Remove"; toast "Removed" | done (remove_posts_the_id_and_toasts) |
| SETTINGS-344 | Whitelist footnote: a match auto-allows under the managed ceiling, anything else asks per site | done (footnote_is_shown) |
| SETTINGS-395 | Status-bar network segment right of the context ring: dot plus "84 ms" / "Slow <lat>" / "Unstable <n>% loss... | partial: logic and widget done, mount needs the status bar (the_segment_shows_latency_and_opens_the_popover) |
| SETTINGS-396 | Boot standby text in the segment: "Connecting to the LUCID engine…", "Waiting for a stable network…", "Load... | partial: logic and widget done, mount needs the status bar (the_segment_shows_latency_and_opens_the_popover) |
| SETTINGS-398 | Network popover: tone title, detail, round-trip sparkline (failed bars red), rows Provider host, Last round... | partial: logic and widget done, mount needs the status bar popover host (net_summaries_labels_and_latency_match_the_spec) |
| SETTINGS-399 | Popover "Getting ready" checklist: LUCID engine, Stable network, Models, Settings | partial: logic and widget done, mount needs the status bar popover host (the_segment_shows_latency_and_opens_the_popover) |
| SETTINGS-400 | Popover "Check now" button probes immediately | partial: logic and widget done, mount needs the status bar popover host (the_segment_shows_latency_and_opens_the_popover) |
| SETTINGS-401 | Warning toasts during an outage are held (security notices never are); held count badge on the segment and... | partial: hold logic and held list done, mount needs the shell toast stack hook (net_summaries_labels_and_latency_match_the_spec) |
| SETTINGS-402 | Poll cadence: 3 s while unsettled, 20 s when stable, 60 s when hidden; reprobe on OS online/offline and win... | partial: cadence logic done (NetMonitor::poll_delay), timers and OS online events need the shell (net_summaries_labels_and_latency_match_the_spec) |
| SETTINGS-404 | Probe host by model family (Anthropic, Google, xAI, OpenRouter, OpenAI, AskSage base, else msftconnecttest)... | partial: probe host table and host_of (default ports stripped, IDN punycode not converted) ported; env override is applied by the engine (net_summaries_labels_and_latency_match_the_spec) |
| SETTINGS-405 | Network stand-by card replaces a failed reply: "Waiting for a stable connection" or "LUCID is still startin... | done (tests/chat_cards.rs::a_network_failure_resends_twice_then_offers_another_model) |
| SETTINGS-406 | Stand-by "Send now" and "Stop waiting" buttons; "Sent again."; auto-resend once stable, at most 2 times, th... | done (tests/chat_cards.rs::stop_waiting_keeps_the_prompt_and_sends_nothing) |
| SETTINGS-407 | Offline send hold: Send while offline keeps the prompt and attachments in a stand-by card ("You are offline... | done (tests/chat_cards.rs::an_offline_prompt_is_held_and_goes_out_once_when_the_link_is_back) |
| SETTINGS-408 | Failure classification: offline/unstable or socket/DNS/TLS errors mean network; acp handshake timeouts mean... | done (net_summaries_labels_and_latency_match_the_spec) |
| SETTINGS-410 | Model-picker cold-start warm poll: re-poll every 1.5 s up to 6 tries per cycle; deliberate loads re-arm; th... | partial: warm-step logic done, timer and picker need the model picker (warm_gov_and_budget_match_the_spec) |
| SETTINGS-411 | No provider connected: warm poll settles at once and the status bar stops showing "Loading models" | partial: empty settle logic done, status bar needs the shell (warm_gov_and_budget_match_the_spec) |
| SETTINGS-505 | Each enabled provider's host is added to the network whitelist as entry "lp_<id>" (domain or IP, zone inter... | left: registerLocalProviderEgress runs in the main process; its lp_ entries list like any entry |
| SETTINGS-514 | GPU class (from the WebGL renderer, Chromium feature status, GL string or PCI vendor id) drives the Auto pe... | partial: GPU classify and tier resolve done, adapter info needs the main process or wgpu host (gpu_classification_matches_the_spec) |
| SETTINGS-515 | Fleet Orbit picks Lite automatically on a software renderer or when WebGL is missing (shared probe) | partial: software verdict done, Fleet Orbit Lite gate needs the Fleet Orbit surface (gpu_classification_matches_the_spec) |

## Rows of these areas left to other modules

- vault (126): SETTINGS-132, SETTINGS-133, SETTINGS-134, SETTINGS-135, SETTINGS-136, SETTINGS-137, SETTINGS-138, SETTINGS-139, SETTINGS-140, SETTINGS-141, SETTINGS-142, SETTINGS-143, SETTINGS-146, SETTINGS-148, SETTINGS-149, SETTINGS-150, SETTINGS-151, SETTINGS-152, SETTINGS-153, SETTINGS-155, SETTINGS-157, SETTINGS-158, SETTINGS-563, SETTINGS-564, SETTINGS-566, SETTINGS-567, SETTINGS-569, SETTINGS-570, SETTINGS-571, SETTINGS-572, SETTINGS-573, SETTINGS-575, SETTINGS-576, SETTINGS-577, SETTINGS-578, SETTINGS-580, SETTINGS-581, SETTINGS-582, SETTINGS-583, SETTINGS-584, SETTINGS-586, SETTINGS-587, SETTINGS-588, SETTINGS-589, SETTINGS-590, SETTINGS-591, SETTINGS-592, SETTINGS-593, SETTINGS-594, SETTINGS-595, SETTINGS-596, SETTINGS-597, SETTINGS-598, SETTINGS-599, SETTINGS-600, SETTINGS-602, SETTINGS-603, SETTINGS-604, SETTINGS-605, SETTINGS-606, SETTINGS-607, SETTINGS-608, SETTINGS-609, SETTINGS-610, SETTINGS-611, SETTINGS-612, SETTINGS-620, SETTINGS-622, SETTINGS-623, SETTINGS-624, SETTINGS-625, SETTINGS-626, SETTINGS-627, SETTINGS-628, SETTINGS-631, SETTINGS-632, SETTINGS-633, SETTINGS-634, SETTINGS-635, SETTINGS-636, SETTINGS-638, SETTINGS-639, SETTINGS-640, SETTINGS-641, SETTINGS-642, SETTINGS-643, SETTINGS-645, SETTINGS-646, SETTINGS-647, SETTINGS-648, SETTINGS-649, SETTINGS-650, SETTINGS-651, SETTINGS-652, SETTINGS-653, SETTINGS-654, SETTINGS-655, SETTINGS-656, SETTINGS-657, SETTINGS-658, SETTINGS-661, SETTINGS-663, SETTINGS-664, SETTINGS-665, SETTINGS-666, SETTINGS-667, SETTINGS-668, SETTINGS-669, SETTINGS-670, SETTINGS-671, SETTINGS-672, SETTINGS-673, SETTINGS-674, SETTINGS-675, SETTINGS-676, SETTINGS-677, SETTINGS-678, SETTINGS-679, SETTINGS-680, SETTINGS-683, SETTINGS-684, SETTINGS-685, SETTINGS-686, SETTINGS-687, SETTINGS-690, SETTINGS-691
- providers (119): SETTINGS-082, SETTINGS-083, SETTINGS-084, SETTINGS-085, SETTINGS-087, SETTINGS-089, SETTINGS-090, SETTINGS-275, SETTINGS-276, SETTINGS-280, SETTINGS-282, SETTINGS-284, SETTINGS-285, SETTINGS-286, SETTINGS-287, SETTINGS-288, SETTINGS-289, SETTINGS-290, SETTINGS-291, SETTINGS-292, SETTINGS-293, SETTINGS-294, SETTINGS-295, SETTINGS-296, SETTINGS-297, SETTINGS-298, SETTINGS-299, SETTINGS-300, SETTINGS-301, SETTINGS-302, SETTINGS-303, SETTINGS-304, SETTINGS-305, SETTINGS-306, SETTINGS-307, SETTINGS-308, SETTINGS-309, SETTINGS-310, SETTINGS-311, SETTINGS-312, SETTINGS-313, SETTINGS-314, SETTINGS-315, SETTINGS-316, SETTINGS-317, SETTINGS-431, SETTINGS-435, SETTINGS-436, SETTINGS-437, SETTINGS-438, SETTINGS-439, SETTINGS-440, SETTINGS-441, SETTINGS-443, SETTINGS-445, SETTINGS-447, SETTINGS-449, SETTINGS-450, SETTINGS-451, SETTINGS-452, SETTINGS-453, SETTINGS-455, SETTINGS-456, SETTINGS-459, SETTINGS-460, SETTINGS-461, SETTINGS-462, SETTINGS-463, SETTINGS-464, SETTINGS-465, SETTINGS-466, SETTINGS-467, SETTINGS-468, SETTINGS-469, SETTINGS-470, SETTINGS-472, SETTINGS-473, SETTINGS-474, SETTINGS-475, SETTINGS-476, SETTINGS-477, SETTINGS-478, SETTINGS-481, SETTINGS-487, SETTINGS-489, SETTINGS-491, SETTINGS-492, SETTINGS-493, SETTINGS-494, SETTINGS-495, SETTINGS-497, SETTINGS-518, SETTINGS-520, SETTINGS-521, SETTINGS-522, SETTINGS-523, SETTINGS-524, SETTINGS-526, SETTINGS-527, SETTINGS-528, SETTINGS-529, SETTINGS-530, SETTINGS-532, SETTINGS-533, SETTINGS-534, SETTINGS-535, SETTINGS-536, SETTINGS-537, SETTINGS-538, SETTINGS-539, SETTINGS-541, SETTINGS-542, SETTINGS-548, SETTINGS-550, SETTINGS-551, SETTINGS-552, SETTINGS-554, SETTINGS-555, SETTINGS-562
- jobs (40): SETTINGS-370, SETTINGS-371, SETTINGS-372, SETTINGS-373, SECURITY-166, SECURITY-167, SECURITY-168, SECURITY-169, SECURITY-170, SECURITY-171, SECURITY-173, SECURITY-174, SECURITY-175, SECURITY-176, SECURITY-177, SECURITY-178, SECURITY-179, SECURITY-180, SECURITY-197, SECURITY-200, SECURITY-201, SECURITY-202, SECURITY-203, SECURITY-204, SECURITY-205, SECURITY-206, SECURITY-207, SECURITY-208, SECURITY-209, SECURITY-210, SECURITY-211, SECURITY-212, SECURITY-218, SECURITY-219, SECURITY-220, SECURITY-221, SECURITY-222, SECURITY-223, SECURITY-224, SECURITY-225
- fleet (3): SETTINGS-374, SETTINGS-375, SETTINGS-376
- other single rows: SETTINGS-255 (enter_submit), SETTINGS-377 (lucid_suggest), SETTINGS-378 (screen_shot), SETTINGS-412 (agent_builder)
- engine or main process only (246): SETTINGS-042, SETTINGS-043, SETTINGS-044, SETTINGS-049, SETTINGS-050, SETTINGS-051, SETTINGS-056, SETTINGS-057, SETTINGS-058, SETTINGS-059, SETTINGS-060, SETTINGS-062, SETTINGS-065, SETTINGS-072, SETTINGS-073, SETTINGS-074, SETTINGS-076, SETTINGS-077, SETTINGS-078, SETTINGS-080, SETTINGS-081, SETTINGS-088, SETTINGS-092, SETTINGS-098, SETTINGS-108, SETTINGS-110, SETTINGS-111, SETTINGS-113, SETTINGS-114, SETTINGS-115, SETTINGS-116, SETTINGS-117, SETTINGS-118, SETTINGS-119, SETTINGS-120, SETTINGS-121, SETTINGS-122, SETTINGS-123, SETTINGS-125, SETTINGS-126, SETTINGS-127, SETTINGS-144, SETTINGS-145, SETTINGS-147, SETTINGS-154, SETTINGS-159, SETTINGS-166, SETTINGS-174, SETTINGS-345, SETTINGS-346, SETTINGS-394, SETTINGS-397, SETTINGS-403, SETTINGS-413, SETTINGS-458, SETTINGS-471, SETTINGS-480, SETTINGS-482, SETTINGS-483, SETTINGS-484, SETTINGS-485, SETTINGS-486, SETTINGS-488, SETTINGS-490, SETTINGS-499, SETTINGS-500, SETTINGS-501, SETTINGS-502, SETTINGS-503, SETTINGS-504, SETTINGS-506, SETTINGS-507, SETTINGS-508, SETTINGS-509, SETTINGS-510, SETTINGS-511, SETTINGS-512, SETTINGS-513, SETTINGS-516, SETTINGS-517, SETTINGS-525, SETTINGS-540, SETTINGS-543, SETTINGS-546, SETTINGS-568, SETTINGS-574, SETTINGS-579, SETTINGS-585, SETTINGS-614, SETTINGS-629, SETTINGS-630, SETTINGS-637, SETTINGS-644, SETTINGS-659, SETTINGS-660, SETTINGS-693, SETTINGS-694, SETTINGS-695, SETTINGS-697, SETTINGS-705, SETTINGS-706, SETTINGS-707, SECURITY-001, SECURITY-002, SECURITY-003, SECURITY-004, SECURITY-005, SECURITY-006, SECURITY-007, SECURITY-008, SECURITY-009, SECURITY-010, SECURITY-011, SECURITY-012, SECURITY-013, SECURITY-014, SECURITY-015, SECURITY-016, SECURITY-017, SECURITY-018, SECURITY-019, SECURITY-020, SECURITY-021, SECURITY-023, SECURITY-025, SECURITY-026, SECURITY-027, SECURITY-028, SECURITY-029, SECURITY-031, SECURITY-032, SECURITY-033, SECURITY-034, SECURITY-035, SECURITY-036, SECURITY-037, SECURITY-038, SECURITY-039, SECURITY-040, SECURITY-041, SECURITY-042, SECURITY-043, SECURITY-044, SECURITY-045, SECURITY-046, SECURITY-047, SECURITY-048, SECURITY-049, SECURITY-050, SECURITY-051, SECURITY-052, SECURITY-053, SECURITY-054, SECURITY-055, SECURITY-056, SECURITY-057, SECURITY-058, SECURITY-059, SECURITY-060, SECURITY-061, SECURITY-062, SECURITY-063, SECURITY-066, SECURITY-067, SECURITY-068, SECURITY-069, SECURITY-070, SECURITY-071, SECURITY-072, SECURITY-073, SECURITY-074, SECURITY-075, SECURITY-112, SECURITY-113, SECURITY-118, SECURITY-120, SECURITY-121, SECURITY-122, SECURITY-123, SECURITY-124, SECURITY-130, SECURITY-132, SECURITY-133, SECURITY-134, SECURITY-135, SECURITY-136, SECURITY-137, SECURITY-138, SECURITY-139, SECURITY-140, SECURITY-141, SECURITY-142, SECURITY-143, SECURITY-144, SECURITY-145, SECURITY-146, SECURITY-147, SECURITY-148, SECURITY-149, SECURITY-150, SECURITY-151, SECURITY-152, SECURITY-153, SECURITY-154, SECURITY-155, SECURITY-156, SECURITY-157, SECURITY-158, SECURITY-159, SECURITY-160, SECURITY-161, SECURITY-163, SECURITY-164, SECURITY-165, SECURITY-172, SECURITY-181, SECURITY-182, SECURITY-183, SECURITY-184, SECURITY-185, SECURITY-186, SECURITY-187, SECURITY-188, SECURITY-189, SECURITY-190, SECURITY-191, SECURITY-192, SECURITY-193, SECURITY-194, SECURITY-195, SECURITY-196, SECURITY-198, SECURITY-226, SECURITY-227, SECURITY-228, SECURITY-229, SECURITY-230, SECURITY-231, SECURITY-232, SECURITY-233, SECURITY-234, SECURITY-235, SECURITY-236, SECURITY-242, SECURITY-266, SECURITY-271

## Chrome browser relay card (WORKSPACE-027..044, SETTINGS-327)

`cards/browser_relay.rs`, from `desktop/renderer/browser_relay_settings.ts`. Goldens: `native/fixtures/lucid-ui/settings/browser_relay/gen.ts`. Host behaviors (live endpoints, managed folder, launcher, manifests, auto register) stay in `desktop/browser_relay_host.ts`.

Intended differences:

- Copy has no "Couldn't copy" toast: egui cannot report a refused clipboard (WORKSPACE-033 partial).
- Status is re-read when Settings is opened again, not on every `hydrateSettings` event.
- The load error is the warning-colored line without the shield icon.

## Status-bar usage meter (CHAT-167 to 173, CHAT-270 to 274, APPD-646)

`security/usage_meter_seg.rs`, from `desktop/renderer/usage_meter_seg.ts`, drawn by the shell first after the network segment. It reads `GET /api/usage/limits` every 15 s, every 60 s while the window is minimized or covered, and at once when it comes back. Tests: `tests/usage_meter.rs`.

Intended differences:

- The reset time is "Tue 3:00 PM" in the system's zone, US order. The original follows the locale.
- The popover is redrawn with the window, so its countdown and "seen" age move between reads.
- "Refresh" drops a read that is still out and asks again.
- The original hides the cached budget pill once a provider reports; this status bar has no such pill.

## Policy and network list notices

`policyNotes` shows on Overview and Profile; the two start toasts and the skipped email gate are in
`onboarding/first_run.rs`. Deliberate differences: each card reads `/api/managed` itself, and an answer that is missing
or unreadable says "Whether a company policy applies could not be read." where the old app shows nothing. A whitelist
reply with no list says "Your saved network list could not be read." instead of the empty state.
