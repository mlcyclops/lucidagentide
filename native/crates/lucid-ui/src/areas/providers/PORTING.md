# Porting notes: providers area

Source: `desktop/renderer/` files `provider_*`, `model_*`, `local_*`, `role_*`, `relogin*`, `mcp_*`, and the parts of
`desktop/renderer/app.ts` that drive the Provider Hub (`#provHub`), the model picker, the Local Providers card and MCP
quick connect. Rows: `docs/parity/inventory.md` on `origin/parity/inventory` (PR #921).

Rows taken: 188 (127 whose Electron location is one of the files above, 61 more from SETTINGS and RUNTIME whose
function is provider, model, OAuth sign-in, local LLM or MCP UI). Triage of the candidates left to other areas
(vault, shell, settings, command palette, engine-side behavior) is in the PR1 body.

## Chain

### PR1 `port/ui-providers`: Provider Hub and re-login

46 rows: RUNTIME-286, SETTINGS-001, SETTINGS-002, SETTINGS-009, SETTINGS-023, SETTINGS-027, SETTINGS-037, SETTINGS-060, SETTINGS-063, SETTINGS-064, SETTINGS-066, SETTINGS-067, SETTINGS-096, SETTINGS-097, SETTINGS-266, SETTINGS-269, SETTINGS-540, SETTINGS-544, SETTINGS-545, SETTINGS-548, SETTINGS-549, SETTINGS-550, SETTINGS-551, SETTINGS-552, SETTINGS-553, SETTINGS-554, SETTINGS-555, SETTINGS-556, SETTINGS-557, SETTINGS-558, SETTINGS-562, SETTINGS-053, SETTINGS-055, SETTINGS-061, SETTINGS-080, SETTINGS-081, SETTINGS-082, SETTINGS-083, SETTINGS-084, SETTINGS-085, SETTINGS-087, SETTINGS-088, SETTINGS-089, SETTINGS-090, SETTINGS-091, SETTINGS-092.

### PR2 `port/ui-providers-picker`: model picker, families, favorites

31 rows: RUNTIME-283, RUNTIME-308, RUNTIME-393, RUNTIME-395, RUNTIME-396, SETTINGS-094, SETTINGS-410, SETTINGS-411, SETTINGS-518, SETTINGS-520, SETTINGS-521, SETTINGS-522, SETTINGS-523, SETTINGS-524, SETTINGS-525, SETTINGS-526, SETTINGS-527, SETTINGS-528, SETTINGS-529, SETTINGS-530, SETTINGS-532, SETTINGS-533, SETTINGS-534, SETTINGS-535, SETTINGS-536, SETTINGS-537, SETTINGS-538, SETTINGS-539, SETTINGS-541, SETTINGS-542, SETTINGS-546.

### PR3 `port/ui-providers-local`: Local Providers card, presets, endpoint mailbox

61 rows: CHAT-145, RUNTIME-333, SETTINGS-268, SETTINGS-431, SETTINGS-435, SETTINGS-436, SETTINGS-437, SETTINGS-438, SETTINGS-439, SETTINGS-440, SETTINGS-441, SETTINGS-443, SETTINGS-445, SETTINGS-447, SETTINGS-449, SETTINGS-450, SETTINGS-451, SETTINGS-452, SETTINGS-453, SETTINGS-455, SETTINGS-456, SETTINGS-457, SETTINGS-458, SETTINGS-459, SETTINGS-460, SETTINGS-461, SETTINGS-462, SETTINGS-463, SETTINGS-464, SETTINGS-465, SETTINGS-466, SETTINGS-467, SETTINGS-468, SETTINGS-469, SETTINGS-470, SETTINGS-471, SETTINGS-472, SETTINGS-473, SETTINGS-474, SETTINGS-475, SETTINGS-476, SETTINGS-477, SETTINGS-478, SETTINGS-479, SETTINGS-481, SETTINGS-482, SETTINGS-487, SETTINGS-488, SETTINGS-489, SETTINGS-490, SETTINGS-491, SETTINGS-492, SETTINGS-493, SETTINGS-494, SETTINGS-495, SETTINGS-496, SETTINGS-497, SETTINGS-499, SETTINGS-559, SETTINGS-560, SETTINGS-561.

### PR4 `port/ui-providers-mcp`: MCP quick connect catalog and connectors

49 rows: SETTINGS-274, SETTINGS-275, SETTINGS-276, SETTINGS-277, SETTINGS-278, SETTINGS-279, SETTINGS-280, SETTINGS-282, SETTINGS-283, SETTINGS-284, SETTINGS-285, SETTINGS-286, SETTINGS-287, SETTINGS-288, SETTINGS-289, SETTINGS-290, SETTINGS-291, SETTINGS-292, SETTINGS-293, SETTINGS-294, SETTINGS-295, SETTINGS-296, SETTINGS-297, SETTINGS-298, SETTINGS-299, SETTINGS-300, SETTINGS-301, SETTINGS-302, SETTINGS-303, SETTINGS-304, SETTINGS-305, SETTINGS-306, SETTINGS-307, SETTINGS-308, SETTINGS-309, SETTINGS-310, SETTINGS-311, SETTINGS-312, SETTINGS-313, SETTINGS-314, SETTINGS-315, SETTINGS-316, SETTINGS-317, SETTINGS-318, SETTINGS-319, SETTINGS-320, SETTINGS-321, SETTINGS-412, SETTINGS-413.

### PR5 `port/ui-providers-roles`: role glyphs

1 rows: FLEET-703.

## Notes

- Engine replies and request bodies use `serde_json`. Links leave the app only through `AreaCtx::open_external`,
  which refuses anything but http(s) with a host (the `navigation_policy.ts` rule).
- The area shows what the engine decided (sign-in state, gating, `signInCopy`, lockdown routing); it never stores a
  credential. A typed key is posted and its field cleared at once.
- The hub shows the subscription notice (`providerQuotaNotice`, providers_hub_shows_the_subscription_notice) and
  each card's `PROV_HINTS` text as plain text (links become their host names). Left: the per-card "Subscription plan:
  unknown" block with cached budget rows (`providerQuotaBody`); it reads the memory snapshot's budgets, which no route
  gives this area yet.
- Status words below: done (a Rust test covers it, named), logic (the pure function is ported and golden-tested; the
  drawing belongs to the area named), partial, left (with the reason).

## PR1 Provider Hub and re-login: row status

| ID | Status | Test or reason |
|---|---|---|
| RUNTIME-286 | done | providers_accounts_block_switch_add_rename_remove |
| SETTINGS-001 | done | providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, providers_asksage_note_and_usage |
| SETTINGS-002 | done | providers_hub_lucid_*, providers_golden_hub |
| SETTINGS-009 | done | providers_copilot_domain_box_posts_prompt_answer |
| SETTINGS-023 | done | providers_card_badges_and_extra_fields_post_and_clear, providers_fields_evidence |
| SETTINGS-027 | done | providers_ack_gate_reveals_only_on_exact_word |
| SETTINGS-037 | done | providers_card_badges_and_extra_fields_post_and_clear; status_badges unit test (snapshot_reads_and_words_match_app_ts) |
| SETTINGS-053 | left | Login from the titlebar notice or picker opening the hub at one card (focusId) is a shell/picker entry point |
| SETTINGS-055 | done | providers_sign_in_poll_toasts_connected_then_failure (persistent toast, no OK button) |
| SETTINGS-060 | done | engine-side activation; the hub takes the snapshot on landing (same poll test) |
| SETTINGS-061 | done | providers_sign_in_poll_toasts_connected_then_failure (window-visible re-check not ported) |
| SETTINGS-063 | done | providers_sign_out_all_confirms_then_posts |
| SETTINGS-064 | done | providers_sign_out_all_confirms_then_posts, providers_sign_out_all_evidence |
| SETTINGS-066 | done | providers_accounts_block_switch_add_rename_remove, providers_accounts_evidence |
| SETTINGS-067 | logic | account_pill unit test; the pill is drawn on the Settings Providers accordion (Settings area) |
| SETTINGS-080 | done | engine-side memory; the hub reads `relogin` (providers_golden_relogin) |
| SETTINGS-081 | done | engine-side detection; providers_golden_relogin |
| SETTINGS-082 | logic | relogin_copy golden (providers_golden_relogin); the callout is drawn by the shell |
| SETTINGS-083 | logic | relogin_copy golden; the callout is drawn by the shell |
| SETTINGS-084 | left | callout buttons, Esc and focus return belong to the shell titlebar |
| SETTINGS-085 | left | model pill dot belongs to the shell titlebar |
| SETTINGS-087 | logic | login_choices golden; the picker Login row is PR2 |
| SETTINGS-088 | left | Login tooltip lives in the picker (PR2) |
| SETTINGS-089 | done | providers_golden_relogin (provider_short_name) |
| SETTINGS-090 | done | providers_golden_relogin (human_model_id) |
| SETTINGS-091 | left | putting the displaced model back needs chosen-model routes and toast actions; not ported in the poll |
| SETTINGS-092 | done | engine-side forgetting; the hub posts logout, logout-all and account remove (tests above) |
| SETTINGS-096 | done | providers_asksage_note_and_usage |
| SETTINGS-097 | done | providers_asksage_note_and_usage, providers_asksage_evidence |
| SETTINGS-266 | left | Providers card mount in Settings (Settings area) |
| SETTINGS-269 | done | providers_ack_gate_reveals_only_on_exact_word (the Settings toasts belong to Settings) |
| SETTINGS-540 | left | the "No response from..." card is drawn in chat |
| SETTINGS-544 | done | providers_hub_lucid_* (an area here, not a modal) |
| SETTINGS-545 | left | the entry button is on the Settings Providers card |
| SETTINGS-548 | left | first-run modal is shell |
| SETTINGS-549 | done | providers_onboarding_opens_guided_setup |
| SETTINGS-550 | done | providers_hub_lucid_* |
| SETTINGS-551 | done | providers_hub_lucid_* |
| SETTINGS-552 | done | providers_ack_gate_reveals_only_on_exact_word, providers_ack_post_failure_stays_locked |
| SETTINGS-553 | done | providers_ack_gate_reveals_only_on_exact_word |
| SETTINGS-554 | done | providers_ack_gate_reveals_only_on_exact_word, providers_golden_hub |
| SETTINGS-555 | done | providers_golden_hub (tile_badge gets the real account count) |
| SETTINGS-556 | done | providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes, providers_risk_gated_sign_in_uses_engine_copy, providers_device_code_connect_posts_device_id_and_shows_code_box, providers_risk_gated_evidence |
| SETTINGS-557 | done | accordion, accounts, connect, risk-gated, device-code, Copilot and fields tests |
| SETTINGS-558 | done | providers_empty_open_section_says_none_available |
| SETTINGS-562 | logic | configured_provider_count golden (providers_golden_hub); the picker row is PR2 |

### Provider Hub and re-login: quirks kept

- "Signed out of all providers" toasts even when the POST failed (bridge `post()` swallows the failure).
- The add-account key field and the card key field share the env var as accessible name, as their aria-labels do in app.ts.
- Copilot posts `promptAnswer: ""` for a blank domain (github.com), as app.ts does.
- `Math.round` halves round up; ported as `(x + 0.5).floor()`.

### Provider Hub and re-login: deliberate differences

- The kit toast has no buttons, so confirms are inline: Sign out of all (Sign out of all / Cancel) and account removal (OK / Cancel, for `confirm()`).
- Rename is an inline Name field, not the promptText dialog.
- "Guided setup: choose a provider" opens AreaId::Onboarding, not the openGuide preview.
- The AskSage note and usage bar show in the hub AskSage card; in Electron they sit on the Settings gateway card.
- The poll judges against the hub's last snapshot instead of a fresh baseline fetch (ponytail shortcut; upgrade path: fetch /api/auth and /api/accounts before posting /api/auth/oauth). No window-visible re-check, no config refresh, no displaced-model restore.
- Esc closes, in order: an open rename or remove question, an open sign-in box, the sign-out confirm, then the tile.
- Rename and Remove are labelled text buttons (the kit has no pen or trash glyph); accessible names match app.ts.
- Card status badges are plain uppercase text, no check icon (the font has no U+2714).
- Extra fields are named by their env var for screen readers (app.ts: a `<label for>` with the human label plus an env tooltip); the visible label is the human one.

## PR2 Model picker: row status

| ID | Status | Test or reason |
|---|---|---|
| RUNTIME-283 | done | providers_picker_error_and_empty_states |
| RUNTIME-308 | done | providers_picker_engine_down_shows_offline_list (model list only; Mode and Thinking pickers are outside the picker screen) |
| RUNTIME-393 | left | backend logic (checker_model.ts withSeenModels), not renderer |
| RUNTIME-395 | left | backend lockdown clamp (checker_model.ts), needs lockdown_route port |
| RUNTIME-396 | left | backend managed model policy per turn |
| SETTINGS-094 | left | the toggle lives in Settings > AskSage. Picker side done: providers_picker_golden_lockdown_and_labels, providers_picker_lockdown_keeps_only_routable_rows |
| SETTINGS-410 | left | warm-poll timer belongs to the shell; picker shows only the updating spinner while loading |
| SETTINGS-411 | left | same as 410 |
| SETTINGS-518 | done | providers_picker_golden_groups_and_local, providers_picker_sections_order_and_hidden_rows, providers_picker_lucid_{dark,light}_{wide,narrow} |
| SETTINGS-520 | done | providers_picker_search_filters_and_empty_state |
| SETTINGS-521 | done | providers_picker_sections_order_and_hidden_rows |
| SETTINGS-522 | done | providers_picker_sections_order_and_hidden_rows, providers_picker_golden_groups_and_local (collapse in screen state, not persisted) |
| SETTINGS-523 | done | providers_picker_footer_opens_hub_and_pending_is_honest (pending rows read "<id> loads after a restart. Restart LUCID to load it."; Restart now relaunch left: the Rust app has no relaunch route) |
| SETTINGS-524 | done | providers_picker_star_pins_and_never_selects |
| SETTINGS-525 | done | providers_picker_star_pins_and_never_selects |
| SETTINGS-526 | done | providers_picker_golden_favorites (cap and parse ported; persistence left: no store, favorites live in screen state) |
| SETTINGS-527 | done | providers_picker_golden_favorites (pure offered_models; Session Share caller not here) |
| SETTINGS-528 | done | providers_picker_golden_per_id, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-529 | done | providers_picker_golden_per_id, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-530 | done | providers_picker_golden_per_id, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-532 | done | providers_picker_sections_order_and_hidden_rows, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-533 | done | providers_picker_golden_per_id, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-534 | done | providers_picker_golden_per_id, providers_picker_curation_hides_and_keeps_current |
| SETTINGS-535 | done | providers_picker_golden_ranking, providers_picker_session_usage_orders_family (usage from GET /api/sessions) |
| SETTINGS-536 | left | capability_tier ported (providers_picker_golden_per_id); hover card not ported |
| SETTINGS-537 | done | providers_picker_golden_ranking incl. accept predicate (pure preferred_default_model/top_model; boot-time selection is the shell's) |
| SETTINGS-538 | left | is_local_model ported (providers_picker_golden_per_id); "Choose a model" composer behavior lives in chat/shell |
| SETTINGS-539 | done | providers_picker_unavailable_api_only_without_claude |
| SETTINGS-541 | left | no_response_restart_hint ported (providers_picker_golden_per_id); the no-response card is in chat |
| SETTINGS-542 | left | group_by_family ported (providers_picker_golden_groups_and_local); /goal modal and lockdown not here |
| SETTINGS-546 | done | providers_picker_footer_opens_hub_and_pending_is_honest |

### Model picker: quirks kept

- Stale favorites never pruned (stars of hidden models survive).
- Current model always shown even when deprecated or otherwise hidden.
- Family collapse ignored while searching.
- Starred models listed in both Favorites and their family.
- Picker lockdown filter keys on the user's asksage.only only, as app.ts does; the org-managed lock alone does not filter the picker (it only empties the enclave set). The backend clamps per turn.
- Usage order runs after gov-first sort, so a used direct model can sit above a gov one in its family.

### Model picker: deviations

- localeCompare approximated by ASCII collation (punct < digits < letters, lowercase first); matches golden sorts.
- Context-window and IQ columns not drawn. Colliding-name provider tag ported (providers_picker_colliding_names_get_a_provider_tag).
- Star painted (no star glyph in bundled fonts).
- Pending-row "Restart now" relaunch not ported (no relaunch route); copy says to restart LUCID instead.
- Login toggle accessible name is "Login menu" (rows already use "Login"); expanded state set via accesskit.
