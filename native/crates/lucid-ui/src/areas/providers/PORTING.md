# Porting notes: providers area

Source: `desktop/renderer/` files `provider_*`, `model_*`, `local_*`, `role_*`, `relogin*`, `mcp_*`, and the parts of
`desktop/renderer/app.ts` that drive the Provider Hub (`#provHub`), the model picker, the Local Providers card and MCP
quick connect. Rows: `docs/parity/inventory.md` on `origin/parity/inventory` (PR #921).

Rows taken: 188 (127 whose Electron location is one of the files above, 61 more from SETTINGS and RUNTIME whose
function is provider, model, OAuth sign-in, local LLM or MCP UI). Triage of the candidates left to other areas
(vault, shell, settings, command palette, engine-side behavior) is in the PR1 body.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/local_providers.ts` | `1271580cd255df187969cc05b1ab5485d4a72dfc` | `358d7fa623` |
| `desktop/renderer/local_presets.ts` | `b58c5737bb689b118acfbb9aef48bf1a1b0fdac2` | `358d7fa623` |
| `desktop/renderer/local_providers_ui.ts` | `866e70cee8bc02145a8e89feb8f585dc1b3fafb2` | `358d7fa623` |
| `desktop/renderer/mcp_catalog.ts` | `e98fa605197dcda31130285ea27ad2120d03ecf8` | `2fde8987a5` |
| `desktop/renderer/model_families.ts` | `27c8636e7422e760827695b6a43ddddb8047337d` | `9c870e03ea` |
| `desktop/renderer/model_favorites.ts` | `178a3ab9711f592850c8cdcfeb027226125d3ec2` | `9c870e03ea` |
| `desktop/renderer/provider_hub.ts` | `a8bc7dfa4dce26232fb894484b680d8c5b2f7a60` | `77cce0ea60` |
| `desktop/renderer/relogin.ts` | `74b85b909d3bd14b336c3d5bc17aa7f214ca197f` | `77cce0ea60` |
| `desktop/renderer/role_icons.ts` | `b32111cbe9c605ab7643353598c98829ebd89a61` | `55ab9410b3` |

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
  credential. A typed key is posted; its field is cleared once the engine has stored it, and a refused key stays in it.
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
| SETTINGS-053 | done | providers_picker_copilot_login_opens_its_hub_card (picker and notice share `ProvidersArea::log_in`) |
| SETTINGS-055 | done | providers_sign_in_poll_toasts_connected_then_failure (persistent toast, no OK button) |
| SETTINGS-060 | done | engine-side activation; the hub takes the snapshot on landing (same poll test) |
| SETTINGS-061 | done | providers_sign_in_poll_toasts_connected_then_failure, providers_relogin_sign_in_gives_up_after_150_checks (window focus checks at once; no toast on giving up, the finish toast goes, as app.ts) |
| SETTINGS-063 | done | providers_sign_out_all_confirms_then_posts |
| SETTINGS-064 | done | providers_sign_out_all_confirms_then_posts, providers_sign_out_all_evidence |
| SETTINGS-066 | done | providers_accounts_block_switch_add_rename_remove, providers_accounts_evidence |
| SETTINGS-067 | logic | account_pill unit test; the pill is drawn on the Settings Providers accordion (Settings area) |
| SETTINGS-080 | done | engine-side memory; the hub reads `relogin` (providers_golden_relogin) |
| SETTINGS-081 | done | engine-side detection; providers_golden_relogin |
| SETTINGS-082 | done | providers_relogin_notice_shows_and_not_now_hides_it_while_the_dot_stays |
| SETTINGS-083 | done | relogin_copy golden; providers_relogin_notice_shows_and_not_now_hides_it_while_the_dot_stays |
| SETTINGS-084 | partial | providers_relogin_notice_shows_and_not_now_hides_it_while_the_dot_stays, providers_relogin_notice_takes_escape_only_with_the_keyboard_in_it, providers_relogin_log_in_posts_once_on_a_double_click; focus does not return to the model pill (no seam) |
| SETTINGS-085 | done | providers_relogin_notice_shows_and_not_now_hides_it_while_the_dot_stays (amber pixels in the chip) |
| SETTINGS-087 | logic | login_choices golden; the picker Login row is PR2 |
| SETTINGS-088 | done | picker (PR2) and notice buttons carry LOGIN_TIP |
| SETTINGS-089 | done | providers_golden_relogin (provider_short_name) |
| SETTINGS-090 | done | providers_golden_relogin (human_model_id) |
| SETTINGS-091 | done | providers_relogin_landed_sign_in_rereads_the_models_and_puts_the_model_back, providers_relogin_keeps_the_outage_pick_when_the_model_is_not_offered, providers_relogin_leaves_the_model_alone_for_the_lucid_agent_role |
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

- The "Signed out of all providers" toast is kept as in the original.
- The add-account key field and the card key field share the env var as accessible name, as their aria-labels do in app.ts.
- Copilot posts `promptAnswer: ""` for a blank domain (github.com), as app.ts does.
- `Math.round` halves round up; ported as `(x + 0.5).floor()`.

### Provider Hub and re-login: deliberate differences

- The kit toast has no buttons, so confirms are inline: Sign out of all (Sign out of all / Cancel) and account removal (OK / Cancel, for `confirm()`).
- Rename is an inline Name field, not the promptText dialog.
- "Guided setup: choose a provider" opens AreaId::Onboarding, not the openGuide preview.
- The AskSage note and usage bar show in the hub AskSage card; in Electron they sit on the Settings gateway card.
- A card's poll judges against the hub's last snapshot instead of a fresh baseline fetch (ponytail shortcut; upgrade
  path: `HubUi::sign_in`, which the notice and the picker use, fetches /api/auth and /api/accounts first).
- Esc closes, in order: an open rename or remove question, an open sign-in box, the sign-out confirm, then the tile.
- Rename and Remove are labelled text buttons (the kit has no pen or trash glyph); accessible names match app.ts.
- Card status badges are plain uppercase text, no check icon (the font has no U+2714).
- Extra fields are named by their env var for screen readers (app.ts: a `<label for>` with the human label plus an env tooltip); the visible label is the human one.

### Re-login notice, sign-in poll and restore (`relogin_notice.rs`, `restore.rs`): deliberate differences

- The notice reads `/api/auth` again after a key or sign-in change regardless of the 15 s throttle (app.ts takes the
  poll's own snapshot). "Config change" is `ModelsRefreshed`. A failed first read is tried again every 15 s.
- The first restart for a first sign-in waits for a running turn and happens after it, as the Rust picker already
  did; app.ts skips it then.
- The "Finish signing in" toast has no "Open sign-in page" or "Copy URL" buttons (unchanged hub toast).
- The "Connected" and "Account added" toasts have no OK button; "Back on <model>" has "OK" and "Keep <model>".
- A second sign-in of the same provider replaces the first poll; app.ts runs both.
- Stars are read from the preferences once per screen, so a store that cannot write keeps them until quit.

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
| SETTINGS-526 | done | providers_picker_golden_favorites, providers_picker_stars_survive_a_new_picker_and_a_damaged_store, providers_picker_keeps_a_star_the_store_could_not_write |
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
- The picker filters for lockdown; the backend clamps per turn.
- Usage order runs after gov-first sort, so a used direct model can sit above a gov one in its family.

### Model picker: deviations

- localeCompare approximated by ASCII collation (punct < digits < letters, lowercase first); matches golden sorts.
- A press on Login leaves the picker on screen (app.ts closes its popover); a double click still starts one sign-in.
- Context-window and IQ columns not drawn. Colliding-name provider tag ported (providers_picker_colliding_names_get_a_provider_tag).
- Star painted (no star glyph in bundled fonts).
- Pending-row "Restart now" relaunch not ported (no relaunch route); copy says to restart LUCID instead.
- Login toggle accessible name is "Login menu" (rows already use "Login"); expanded state set via accesskit.

## PR3 Local Providers: row status

| ID | Status | Test or reason |
|---|---|---|
| CHAT-145 | done | providers_local_golden_rows_window_endpoints, providers_local_window_select_posts_setting |
| RUNTIME-333 | done | providers_local_no_engine_state, providers_local_error_state (a failed list is never shown as empty) |
| SETTINGS-268 | partial | LocalScreen exists and is tested; mounting it in Settings is lead integration (mod.rs, not my files) |
| SETTINGS-431 | done | providers_local_lucid_{dark,light}_{wide,narrow} (evidence SETTINGS-431-local-*) |
| SETTINGS-435 | done | providers_local_lucid_* snapshots |
| SETTINGS-436 | done | providers_local_add_form_validates_before_any_post |
| SETTINGS-437 | done | providers_local_golden_rows_window_endpoints, providers_local_rows_show_pills_and_toggles_post |
| SETTINGS-438 | done | providers_local_golden_rows_window_endpoints |
| SETTINGS-439 | done | providers_local_golden_rows_window_endpoints |
| SETTINGS-440 | done | providers_local_rows_show_pills_and_toggles_post |
| SETTINGS-441 | done | providers_local_rows_show_pills_and_toggles_post |
| SETTINGS-443 | done | providers_local_rows_show_pills_and_toggles_post |
| SETTINGS-445 | done | providers_local_golden_rows_window_endpoints (merge golden); row button posts {id} (no dedicated UI test) |
| SETTINGS-447 | done | providers_local_key_posts_to_vault_clears_and_esc_closes |
| SETTINGS-449 | done | providers_local_rows_show_pills_and_toggles_post |
| SETTINGS-450 | left | relaunch: AreaCtx has no relaunch seam; card shows only the honest note "New or changed providers apply after a restart: quit and reopen LUCID." (providers_local_rows_show_pills_and_toggles_post) |
| SETTINGS-451 | left | browser-mode note; the native app is always the desktop app |
| SETTINGS-452 | done | providers_local_golden_rows_window_endpoints, providers_local_window_select_posts_setting |
| SETTINGS-453 | done | providers_local_golden_rows_window_endpoints, providers_local_window_select_posts_setting |
| SETTINGS-455 | done | providers_local_add_lucid_* (evidence SETTINGS-455-local-add-*) |
| SETTINGS-456 | done | providers_local_add_lucid_* snapshots, providers_local_golden_presets |
| SETTINGS-457 | done | providers_local_preset_chip_then_add_stores_key_then_saves |
| SETTINGS-458 | done | providers_local_golden_presets (chip tips) |
| SETTINGS-459 | done | providers_local_golden_presets |
| SETTINGS-460 | done | providers_local_golden_presets |
| SETTINGS-461 | done | providers_local_golden_presets |
| SETTINGS-462 | done | providers_local_golden_presets |
| SETTINGS-463 | done | providers_local_golden_presets, providers_local_preset_chip_then_add_stores_key_then_saves |
| SETTINGS-464 | done | providers_local_golden_presets |
| SETTINGS-465 | done | providers_local_golden_presets |
| SETTINGS-466 | done | providers_local_golden_presets |
| SETTINGS-467 | done | providers_local_golden_presets |
| SETTINGS-468 | done | providers_local_add_form_validates_before_any_post |
| SETTINGS-469 | done | providers_local_add_form_validates_before_any_post |
| SETTINGS-470 | done | providers_local_golden_form, providers_local_preset_chip_then_add_stores_key_then_saves |
| SETTINGS-471 | done | providers_local_golden_form, providers_local_form_test_and_discover_post_and_toast |
| SETTINGS-472 | done | providers_local_golden_form, providers_local_add_form_validates_before_any_post |
| SETTINGS-473 | done | providers_local_add_toasts_for_vault_and_save_failures (select Bearer), providers_local_preset_chip_then_add_stores_key_then_saves |
| SETTINGS-474 | done | providers_local_preset_chip_then_add_stores_key_then_saves |
| SETTINGS-475 | done | providers_local_golden_form (external zone); field drawn in add snapshots |
| SETTINGS-476 | done | providers_local_golden_form (enclave, enclave+external refused); field drawn in add snapshots |
| SETTINGS-477 | done | providers_local_form_test_and_discover_post_and_toast |
| SETTINGS-478 | done | providers_local_form_test_and_discover_post_and_toast |
| SETTINGS-479 | done | providers_local_form_test_and_discover_post_and_toast |
| SETTINGS-481 | done | providers_local_add_toasts_for_vault_and_save_failures, providers_local_preset_chip_then_add_stores_key_then_saves ("Vault is desktop-only" unreachable natively) |
| SETTINGS-482 | done | providers_local_golden_form, providers_local_add_form_validates_before_any_post, providers_local_pasted_secret_refused_before_vault, providers_local_inline_secret_shapes |
| SETTINGS-487 | done | providers_local_golden_presets, providers_local_golden_form |
| SETTINGS-488 | done | engine refusal is the save toast: providers_local_add_toasts_for_vault_and_save_failures (same path) |
| SETTINGS-489 | done | providers_local_lucid_* snapshots, golden MAILBOX_NOTE text |
| SETTINGS-490 | done | providers_local_golden_rows_window_endpoints (host tips) |
| SETTINGS-491 | done | providers_local_golden_rows_window_endpoints (sublines) |
| SETTINGS-492 | done | providers_local_endpoint_confirm_names_host_then_posts |
| SETTINGS-493 | done | providers_local_endpoint_confirm_names_host_then_posts (Update shown) |
| SETTINGS-494 | done | providers_local_endpoint_confirm_names_host_then_posts ("added" pill) |
| SETTINGS-495 | done | providers_local_endpoint_confirm_names_host_then_posts, golden confirm text |
| SETTINGS-496 | done | providers_local_endpoint_confirm_names_host_then_posts ("Local provider added" with vault note); other toasts coded, not each tested |
| SETTINGS-497 | done | providers_local_golden_rows_window_endpoints (skipped and overflow text) |
| SETTINGS-499 | done | engine decides; UI posts only id plus confirmOrigin/confirmVaultRef: providers_local_endpoint_confirm_names_host_then_posts |
| SETTINGS-559 | left | tiles built and tested (providers_local_hub_tiles); drawing in hub_ui.rs is outside my files |
| SETTINGS-560 | left | tiles plus LocalScreen::apply_preset tested (providers_local_hub_tiles, providers_local_apply_preset_from_hub_opens_form); hub wiring is lead's |
| SETTINGS-561 | left | tile tested (providers_local_hub_tiles); hub wiring is lead's |

### Local Providers: quirks kept

- Every reload resets the add form, key fields and confirms (app.ts redraws the whole card).
- Endpoint with 0 models: "0 models ·  · context window not declared".
- Missing status shows "HTTP undefined".
- Enable toggle reply ignored.
- A hand-stored KB size is added to the select's options.

### Local Providers: deliberate differences

- is_http_base_url approximates WHATWG URL parsing (matches fixture cases).
- A failed list shows error / engine-down, not "No local providers yet" (app.ts catches to []).
- Vault through engine GET /api/vault/list (data.entries[].ref) and POST /api/vault/put {ref,value,kind,label}; a key field is cleared once its key is stored, a refused key stays in it; a row's key field is off while its key is on the way. A row's key is written, and bound, only while the provider has the address the row showed at the press.
- "→" in the key placeholder is "->", the remove icon is "x" (font lacks the glyphs).
- Esc closes the key field, host confirms and add form.
- No Restart button: the app cannot relaunch itself; a note says to quit and reopen.
- A failed refresh while loaded keeps the list and toasts "Couldn't refresh local providers"; an enclave reply refreshes the card in both arms.

## PR4 MCP quick connect and connectors: row status

| ID | Status | Test or reason |
|---|---|---|
| SETTINGS-274 | done | providers_mcp_lucid_dark_wide |
| SETTINGS-275 | done | providers_mcp_lucid_dark_wide |
| SETTINGS-283 | done | providers_mcp_lucid_dark_wide |
| SETTINGS-276 | done | providers_mcp_chips_filter_tiles |
| SETTINGS-277 | done | code only, unreachable: chips list only categories that have entries (same in TS) |
| SETTINGS-278 | done | providers_mcp_lucid_dark_wide |
| SETTINGS-279 | done | providers_mcp_connectors_rows_toggle_remove |
| SETTINGS-280 | done | providers_mcp_org_list_replaces_catalog_and_gates_offsite, providers_mcp_not_offered_{dark,light}_{wide,narrow} |
| SETTINGS-282 | done | providers_mcp_oauth_connect_toast_and_failure |
| SETTINGS-284 | done | providers_mcp_golden_catalog |
| SETTINGS-285 | done | providers_mcp_golden_catalog |
| SETTINGS-286 | done | providers_mcp_golden_catalog |
| SETTINGS-287 | done | providers_mcp_golden_catalog |
| SETTINGS-288 | done | providers_mcp_golden_catalog |
| SETTINGS-289 | done | providers_mcp_golden_catalog |
| SETTINGS-290 | done | providers_mcp_golden_catalog |
| SETTINGS-291 | done | providers_mcp_golden_catalog |
| SETTINGS-292 | done | providers_mcp_golden_catalog |
| SETTINGS-293 | done | providers_mcp_golden_catalog |
| SETTINGS-294 | done | providers_mcp_golden_catalog |
| SETTINGS-295 | done | providers_mcp_golden_catalog |
| SETTINGS-296 | done | providers_mcp_golden_catalog |
| SETTINGS-297 | done | providers_mcp_golden_catalog |
| SETTINGS-298 | done | providers_mcp_golden_catalog |
| SETTINGS-299 | done | providers_mcp_golden_catalog |
| SETTINGS-300 | done | providers_mcp_golden_catalog |
| SETTINGS-301 | done | providers_mcp_golden_catalog |
| SETTINGS-302 | done | providers_mcp_golden_catalog |
| SETTINGS-303 | done | providers_mcp_golden_catalog |
| SETTINGS-304 | done | providers_mcp_golden_catalog |
| SETTINGS-305 | done | providers_mcp_golden_catalog |
| SETTINGS-306 | done | providers_mcp_golden_catalog |
| SETTINGS-307 | done | providers_mcp_golden_catalog |
| SETTINGS-308 | done | providers_mcp_golden_catalog |
| SETTINGS-309 | done | providers_mcp_golden_catalog |
| SETTINGS-310 | done | providers_mcp_golden_catalog |
| SETTINGS-311 | done | providers_mcp_golden_catalog |
| SETTINGS-312 | done | providers_mcp_golden_catalog |
| SETTINGS-313 | done | providers_mcp_golden_catalog |
| SETTINGS-314 | done | providers_mcp_golden_catalog |
| SETTINGS-315 | done | providers_mcp_golden_catalog |
| SETTINGS-316 | done | providers_mcp_golden_catalog |
| SETTINGS-317 | done | providers_mcp_golden_catalog |
| SETTINGS-318 | done | providers_mcp_connectors_rows_toggle_remove, providers_mcp_connectors_{dark,light}_{wide,narrow} |
| SETTINGS-319 | done | providers_mcp_add_form_and_empty_state, providers_mcp_no_engine_*, providers_mcp_error_* (4 combos each) |
| SETTINGS-320 | done | providers_mcp_add_form_and_empty_state |
| SETTINGS-321 | done | providers_mcp_lucid_dark_wide |
| SETTINGS-412 | left | Agent Builder Tools flyout (agent_builder.ts), not this screen |
| SETTINGS-413 | left | engine-side discovery cache (mcp_probe.ts), no UI |

### MCP quick connect and connectors: quirks kept

- Remove and Add toasts are kept as in the original.
- Add posts name "MCP server" when Name is empty; its toast says "Server".
- slug cut at 64 can keep a trailing dash; capped counts UTF-16 units.

## PR5 Role glyphs: row status

| ID | Status | Test or reason |
|---|---|---|
| FLEET-703 | done | providers_role_lucid_{dark,light}_{wide,narrow}, providers_role_animates_unless_reduced, providers_role_glyphs_distinct |

### Role glyphs: quirks kept

- Check dasharray 16 vs check length ~11.2: fully drawn at ~70% of its 0..28% ramp.
- Manager bars stroke 2.6 vs 1.8 elsewhere.
- Trend dasharray 30 vs path lengths ~19.4 and ~7: both fully drawn well before the 40% stop.
- CSS ease-in-out approximated with smoothstep.
- Reduced motion: rain stays at 0.8 opacity.
- TS fallback to Developer for unknown role: unrepresentable in the Rust enum.

## Sign-in results: deliberate differences from app.ts

- "Back on" is said, and the engine told to forget the displaced model, only once the agent runs it; app.ts takes an accepted call for a switch.
- A sign-in does not start when the first read of accounts fails; app.ts counts the failed read as "not signed in before".

## Full auto (P-AUTO.FULL2, ADR-0865)

`mode.rs` and `full_auto.rs`. The engine decides; the window shows its answer, and no answer, an unreadable
one or an engine that is down reads as off. Read again on engine start or replacement, session open or new,
folder change, turn end and picker open; a failed read is retried 3 times.

Differences from the Electron app:

- Agent opens its two kinds on click and keyboard, not on hover.
- Share shows the guest switch before a share only with "Let a guest drive this session" ticked, above Start.
  Such a share starts only once the engine has said how the switch stands and its warning shows. A read or a
  change without an answer in 10 s says that the setting could not be read, with "Retry". A view-only share
  does not wait. The Electron app draws the box from what it last knew and starts at once.
- "Off, each risky step in this chat waits for you": the Electron app leaves out "in this chat", but an edit
  link steers Fleet's cards too, and those follow Fleet's own setting.

While a goal loop or schedule drives the chat (`switchBlocker`), a mode answer counts only if it equals
the last confirmed one; else the badge, picker and goal form say it could not be read until the run ends.
"Run loop" reads the mode again first. The Electron app does neither.
