# Fleet area port plan

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/agent_folder.ts` | not ported: engine side; the form shows its sentences | |
| `desktop/automations.ts` | not ported: engine side; the cadence is not computed here | |
| `desktop/collab/fleet_status.ts` | `4c2d82a542636cf4ff3d770d25fc066282b6fd75` | `0559bec2b8` |
| `desktop/cron.ts` | `e91c7308a052da22f0b7978a08460f23e778e335` | `439ce52ef7` |
| `desktop/fleet_boards.ts` | `5805d71df2fd2b7b97c3f5b18b6d5d35c2a10a12` | `0559bec2b8` |
| `desktop/git_ai.ts` | not ported: engine side; the panel calls its routes | |
| `desktop/git_url.ts` | `8d1800b1c4a343e92240e90a1a92acce2fc3227e` | `afb3d02b61` |
| `desktop/lane_review_model.ts` | `ede07831f0dd6625ed2c2ae408b536fc1360064f` | `12fc4c77ef` |
| `desktop/lockdown_route.ts` | `81751c9cef35ca0d374413be096f840a65d361ea` | `e18704a485` |
| `desktop/renderer/agent_activate.ts` | `aa258a0e4ece772071fdbd9eae8b9f9d61f36b1e` | `c495221daa` |
| `desktop/renderer/agent_builder.ts` | `92eda8222eb53dd44c3b9b51c0875f3e0141f863` | `f20223bd15` |
| `desktop/renderer/agent_flow.ts` | `7826cca21f46caaa06936e49a229677a2f209227` | `f20223bd15` |
| `desktop/renderer/agent_schedule.ts` | `2af10d68352131cd470b742b8f409ede7b810ff9` | `f20223bd15` |
| `desktop/renderer/agent_spinup.ts` | `3aedb30801dab9c348bc63cce58b36147a2976cd` | `c495221daa` |
| `desktop/renderer/agents_rail.ts` | `da3bcdbf5bbf127d401c74c6bc2a365bc66f2766` | `c495221daa` |
| `desktop/renderer/agents_rail_art.ts` | `61fcb0eee16eaf64fec0382fbff8d91e1dda9151` | `479b4e5e71` |
| `desktop/renderer/agents_store.ts` | `73eaac44394e15c3173ecfdbdfb925c35aeb4728` | `479b4e5e71` |
| `desktop/renderer/bridge.ts` | `8e6b31c972fd685f833cd2a71691789c192bc470` | `77cce0ea60` |
| `desktop/renderer/fleet_boards_view.ts` | `985cd6ba9e87e31586964d15cf337bf49ca1661d` | `2c183c420a` |
| `desktop/renderer/fleet_dock_model.ts` | `f5eb20e471210cf6e4e0b58a060655a32310ec2a` | `2c183c420a` |
| `desktop/renderer/fleet_grid.ts` | `25d5397668b3372e05aabd57cad9307f122f9063` | `951503efe6` |
| `desktop/renderer/git_ai_panel.ts` | `eddbe060dd7d1c49266b50f3746ab9880e8f4632` | `6e2117c6d0` |
| `desktop/renderer/jobs_view.ts` | `511ae71c74402f3b76def866e0e901d4555cb8b1` | `951503efe6` |
| `desktop/renderer/lane_groups.ts` | `7154fd9196cfd7b044048570a311d45cc212e769` | `2c183c420a` |
| `desktop/renderer/lane_layout.ts` | `63a7cf50bdfd8a9b516d66beb7481030edc1e71d` | `baa8decddd` |
| `desktop/renderer/lane_review_panel.ts` | `805bf3457da369222032fe320bc522262510bdfb` | `12fc4c77ef` |
| `desktop/renderer/lane_shots.ts` | `1cc12b96434588eac5d9bd9badb11eda42579a68` | `3db315f356` |
| `desktop/renderer/lane_transcript.ts` | `eafe6d6a85a0058c9dcb95a495acc7e42e765729` | `c81e030425` |
| `desktop/renderer/lane_view.ts` | `89ac7b22abbc91dc3ab3f0736b47c8d2ec091c49` | `c81e030425` |
| `desktop/renderer/lane_view_model.ts` | `6b9f7c5796bd3b980d8cc7d58e55fbd35d7b5130` | `2c183c420a` |
| `desktop/renderer/preview_chip.ts` | `7f9f4468274f52b60e8ecc3f0675a3fcefe2da00` | `3db315f356` |
| `desktop/renderer/queue_model.ts` | `cf46a3c78272cc3ab3dfb8cd9ddb4d47d5fd8b37` | `bab5d94e59` |
| `desktop/renderer/review_notes_store.ts` | `5cdb63d05ef519a550671cb27268b01ef2ff8dc0` | `12fc4c77ef` |
| `desktop/renderer/spoke_prefs.ts` | `908baf304f610ef395a95a7112fe4246551585e0` | `afb3d02b61` |
| `desktop/renderer/status_prefs.ts` | `ad52fe8a5800c874a3ee8a58db6c6a49391c5450` | `2fde8987a5` |
| `desktop/renderer/styles.css` | `5c99d052af38c15fb979a0ba103a63778f6cf1a9` | `0559bec2b8` |
| `desktop/renderer/ui.ts` | not ported: fleet/dock/ui.rs only shares the file name | |
| `desktop/turn_progress.ts` | `907595d52246edfc720c1f2f59315449d47466f0` | `c81e030425` |
| `harness/agent/spec.ts` | `41333b9dcb7200bc80841fa03db41b63848789c6` | `f20223bd15` |

## Purpose

Port the Electron Fleet area (grid dock of agent lanes, boards, lane transcript, review panel, agents rail) to egui under `areas/fleet/`. TypeScript under `desktop/` is the read-only spec. Quirks are kept and marked `// PORT-QUIRK:`.

## Source files read

- `docs/parity/inventory.md` (origin/parity/inventory), section FLEET (798 rows); APPA..APPD rows citing fleet files: APPB-146, APPB-149, APPD-322, APPD-325, APPD-341 (cross-checked, owned by their sections).
- `docs/parity/plan.md` (origin/docs/rust-port-plan), area table: fleet owns `fleet_*` (not `fleet_orbit`), `lane_*`, `agents_*`, `agent_*`, `review_*`, `mini_*`.
- `desktop/renderer/fleet_grid.ts`, `fleet_boards_view.ts`, `fleet_dock_model.ts`, `lane_groups.ts`, `lane_view_model.ts`, `lane_view.ts`, `lane_layout.ts`, `lane_review_panel.ts`, `agents_rail.ts`, `bridge.ts`; `desktop/dev.ts` (fleet routes).

## PR chain (as built)

Each row is `done (test)` or `left: reason`. A row marked done with a `left:` tail is ported except for the named part. Test names are in `native/crates/lucid-ui/tests/fleet_*.rs` or unit tests under `areas/fleet/`; `*` stands for the theme and size variants.

### PR1: models and grid read side (#952, #960)

12 rows, 12 done, 0 left.

- FLEET-001: done (`fleet_populated_lucid_{dark,light}_{wide,narrow}`)
- FLEET-017: done (`fleet_offline_*`, `fleet_offline_keeps_header_only`, `fleet_comes_back_online_after_offline`)
- FLEET-018: done (`burst_is_amber_with_held_time`, `sustained_is_red_and_unknown_is_blank`, `zero_sustain_quirk_paints_red`)
- FLEET-019: done (`fleet_empty_*`)
- FLEET-020: done (`fleet_board_tab_filters_and_says_when_empty`)
- FLEET-036: done (`fleet_board_tab_filters_and_says_when_empty`)
- FLEET-037: done (`fleet_cards_and_needs_count`)
- FLEET-044: done (`fleet_gone_board_falls_back_to_everything`, `fleet_polls_both_routes_once_per_interval`)
- FLEET-060: done (`fleet_populated_*`)
- FLEET-676: done (`fleet_populated_*`); the area opens from the shell nav, no composer #ctFleet button
- FLEET-681: done (`fleet_board_tab_filters_and_says_when_empty`)
- FLEET-683: done (`fleet_dock_next_that_needs_you_switches_board`)

### Lane: transcript, streaming and liveness (#999, `port/ui-fleet-lane`)

45 rows, 30 done, 15 left.

- FLEET-069: done (`lane_copy_buttons_copy_plain_text`, `copy_texts_like_ts`)
- FLEET-070: done (`lane_copy_buttons_copy_plain_text`, `copy_texts_like_ts`)
- FLEET-071: done (`lane_chip_open_survives_polls_and_nothing_paints_twice`)
- FLEET-080: done (`lane_states_show_as_the_engine_reports_them`); left: "Full detail" setting not ported
- FLEET-083: done (`lane_states_show_as_the_engine_reports_them`)
- FLEET-085: done (`lane_follows_at_most_two_busy_lanes_per_poll`)
- FLEET-103: left: preview chip (shots PR #1010)
- FLEET-112: left: agents rail (agents PR #1005)
- FLEET-651: left: engine-side lane_runtime, no UI
- FLEET-652: left: engine-side lane_runtime, no UI
- FLEET-653: left: engine-side lane_runtime, no UI
- FLEET-654: left: engine-side lane_runtime, no UI
- FLEET-655: left: engine-side lane_runtime, no UI
- FLEET-677: done (`seed_appends_only_new_records`)
- FLEET-678: done (`lane_follows_at_most_two_busy_lanes_per_poll`)
- FLEET-679: done (`seed_appends_only_new_records`)
- FLEET-709: done (`lane_transcript_lucid_{dark,light}_{wide,narrow}`)
- FLEET-710: done (`lane_states_show_as_the_engine_reports_them`)
- FLEET-711: done (`lane_shows_the_running_turn_as_it_streams_and_settles_it_from_the_record`, `lane_live_turn_*`); left: the cursor does not blink
- FLEET-712: done (`lane_keeps_following_within_28_px_of_the_end`)
- FLEET-716: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-717: done (`chip_kinds_and_diffstat`, `lane_live_turn_*`)
- FLEET-718: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-719: done (`lane_chip_open_survives_polls_and_nothing_paints_twice`)
- FLEET-720: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-721: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-722: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-723: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-724: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-725: left: engine is request/reply, no token stream
- FLEET-726: done (`chip_kinds_and_diffstat`, `body_kinds`, `caps_are_visible`, `doing_line`)
- FLEET-727: done (prompt text, snapshot `lane_transcript_*`); left: thumbnails, records carry no images
- FLEET-728: left: sent-file chips come from card sends (actions PR #1001 composer)
- FLEET-729: done (`body_kinds`)
- FLEET-730: done (`lane_states_show_as_the_engine_reports_them`)
- FLEET-731: done, drawn only (900 ms check not tested)
- FLEET-732: done (`lane_copy_buttons_copy_plain_text`, `copy_texts_like_ts`)
- FLEET-733: done, drawn only (900 ms check not tested)
- FLEET-734: done (`seed_appends_only_new_records`)
- FLEET-735: left: promoted thread in main composer (chat area)
- FLEET-736: left: promoted thread in main composer (chat area)
- FLEET-737: left: promoted thread in main composer (chat area)
- FLEET-877: done (`lane_states_show_as_the_engine_reports_them`)
- FLEET-883: left: spawn form folder field (spawn PR #1002)
- FLEET-884: left: engine is request/reply, no token stream

### Queue: staged prompts, catch-up, card note (#1000, `port/ui-fleet-queue`)

19 rows, 15 done, 4 left.

- FLEET-086: done (`lane_catch_up_buttons_show_only_when_scrolled_up`)
- FLEET-087: done (`lane_update_loads_the_composer_and_never_overwrites_a_draft`)
- FLEET-713: done (`lane_catch_up_buttons_show_only_when_scrolled_up`)
- FLEET-714: done (`lane_catch_up_buttons_show_only_when_scrolled_up`)
- FLEET-715: done (`lane_catch_up_buttons_show_only_when_scrolled_up`)
- FLEET-740: done (`lane_transcript_*` snapshots, queue tests)
- FLEET-742: done (`lane_update_loads_the_composer_and_never_overwrites_a_draft`)
- FLEET-743: left: written, untested (fake engine answers same frame)
- FLEET-744: done (`lane_push_now_spawns_prompts_then_unstages`)
- FLEET-745: left: Steer button lives on Agent Worlds node panel
- FLEET-746: done (`lane_queue_remove_and_reorder_post_and_update_optimistically`)
- FLEET-747: done (`lane_queue_remove_and_reorder_post_and_update_optimistically`)
- FLEET-748: done (`lane_staged_menu_copies_and_steers`)
- FLEET-749: done (`lane_staged_menu_copies_and_steers`)
- FLEET-750: left: written, untested
- FLEET-751: done (`lane_staged_menu_copies_and_steers`)
- FLEET-752: done (update images as chips); left: image paste, egui sends no image-paste event
- FLEET-754: left: written, untested; Send stays disabled
- FLEET-874: done (`lane_push_now_spawns_prompts_then_unstages`); left: joining the shown board

### Actions: card actions and header menu (#1001, `port/ui-fleet-actions`)

66 rows, 41 done, 25 left.

- FLEET-015: done (inherent: area polls only while drawn)
- FLEET-016: done (`fleet_polls_both_routes_once_per_interval`)
- FLEET-021: done (`actions_more_menu_and_next`); left: group expand
- FLEET-022: done (`actions_cards_*`); left: Ctrl+Shift+L shortcut (shell)
- FLEET-024: done (`actions_more_menu_and_next`)
- FLEET-025: done (`actions_more_menu_and_next`)
- FLEET-026: done (`actions_more_menu_and_next`)
- FLEET-027: done (`actions_more_menu_and_next`); left: autofit tiling
- FLEET-033: left: no `fleetHome` setting store (shell/settings)
- FLEET-046: done (`actions_boards_*`)
- FLEET-053: left: autofit geometry (dock PR #1003)
- FLEET-057: left: remote spoke cards belong to the orbit/remote owner
- FLEET-058: done (`actions_cards_*`)
- FLEET-059: done (`actions_cards_*`)
- FLEET-061: left: repo details card needs RepoContext parse and popover
- FLEET-062: done (`actions_card_chips_and_bars`, `usage_tones`)
- FLEET-063: done (`actions_card_chips_and_bars`)
- FLEET-064: done (`actions_card_chips_and_bars`, `quiet_after_ninety_seconds`)
- FLEET-065: left: progress ring not drawn on the card yet
- FLEET-066: done (`model_keeps_current`); left: curated model list
- FLEET-067: left: promote/demote attaches the main composer (chat area)
- FLEET-072: done (`actions_auto_goes_through_the_risk_modal`)
- FLEET-073: done (`actions_risk_*`)
- FLEET-074: done, no direct test (check-in POST `/api/interject`)
- FLEET-075: done, no direct test
- FLEET-076: done, no direct test
- FLEET-077: done (`actions_stop_then_dismiss`)
- FLEET-078: done (`actions_allow_session_deny_post_answers`, `an_answer_names_the_request_on_the_card`,
  `a_refused_answer_shows_the_new_request_and_says_so`)
- FLEET-079: done (`actions_recovery_and_drain`)
- FLEET-081: done (`actions_card_chips_and_bars`)
- FLEET-082: done (`actions_card_chips_and_bars`)
- FLEET-084: left: transcript and idle texts (lane PR)
- FLEET-088: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-089: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-090: done, no direct test
- FLEET-091: done, no direct test
- FLEET-092: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-093: done (`actions_queue_strip_and_copy`); left: Steer
- FLEET-094: done (`actions_recovery_and_drain`)
- FLEET-095: left: Push now on the card chip needs pushToNewLane (done on lane queue strip, FLEET-744)
- FLEET-096: left: attachments need base64 bytes, attach tray model, OS picker/paste seam
- FLEET-097: left: Knowledge/Skills/Connectors belong to other areas
- FLEET-098: left: attachments (as FLEET-096)
- FLEET-099: left: drop-to-attach not built (sign-off pending)
- FLEET-100: left: no OS file picker
- FLEET-101: left: dictation needs lucid-audio STT (chat/voice)
- FLEET-102: left: dictation (as FLEET-101)
- FLEET-104: left: preview auto-open needs stream events
- FLEET-110: left: spawn form (spawn PR #1002)
- FLEET-163: done for Orbit item (`actions_more_menu_and_next`); left: grid-first pin, no `fleetHome` store
- FLEET-682: done (grid tab dot, `fleet_grid` snapshots)
- FLEET-686: left: remote spoke pruning belongs to the orbit/remote owner
- FLEET-738: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-741: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-753: left: egui sends no image-paste event
- FLEET-862: left: dictation (as FLEET-101)
- FLEET-865: done, no direct test
- FLEET-866: done (input disabled when stopped); left: mic part with dictation
- FLEET-867: done (`model_keeps_current`)
- FLEET-868: done (`actions_send_on_idle_stages_on_busy`)
- FLEET-869: left: no attachments here
- FLEET-870: left: with Push now
- FLEET-871: left: with Push now
- FLEET-872: left: with Push now
- FLEET-873: left: with Push now
- FLEET-876: done (`drained_counts`)

### Spawn: new agent form (#1002, `port/ui-fleet-spawn`)

22 rows, 15 done, 7 left.

Opening the form also posts `/api/fleet/runtime/prepare` (`send_loads`, #1177): the engine starts the agents' runtime copy then. The form does not wait for the answer and shows nothing of it (`spawn_form_starts_the_runtime_copy_when_it_opens_and_shows_nothing_of_it`). Not in the TypeScript form.

- FLEET-002: left: Ask Lucid actions live in the Ask Lucid area
- FLEET-023: done (`spawn_esc_closes_and_x_closes`, `spawn_success_closes_the_form_and_refreshes`)
- FLEET-105: done (`spawn_prefills_folder_and_model_from_the_engine`); left: OS Browse dialog (shell)
- FLEET-106: left: Find repos picker not ported
- FLEET-107: done (`spawn_checks_before_posting`, `spawn_ssh_remote_hides_the_token_row`)
- FLEET-108: done (`spawn_posts_the_bridge_body_and_clears_the_token`)
- FLEET-109: done (`spawn_posts_the_bridge_body_and_clears_the_token`)
- FLEET-111: done (`spawn_shows_its_phases`)
- FLEET-345: done (`spawn_reply_reason_is_verbatim`)
- FLEET-656: done (`spawn_posts_the_bridge_body_and_clears_the_token`)
- FLEET-657: done, no per-message test (engine reason shown verbatim)
- FLEET-658: done, no per-message test
- FLEET-659: done, no per-message test
- FLEET-660: left: engine background behavior, no UI
- FLEET-661: left: engine background behavior, no UI
- FLEET-662: left: engine background behavior, no UI
- FLEET-663: left: close-lane refusal not wired in card actions
- FLEET-664: left: close-lane refusal not wired in card actions
- FLEET-879: done (`spawn_checks_before_posting`)
- FLEET-880: done (`spawn_checks_before_posting`)
- FLEET-881: done (`spawn_token_not_saved_leads_the_refusal`)
- FLEET-882: done (`spawn_posts_the_bridge_body_and_clears_the_token`)

### Dock: dock chrome, boards writes, groups, layout (#1003, `port/ui-fleet-dock`)

84 rows, 67 done, 17 left.

- FLEET-003: done (card order, sizes and shares: `fleet_memory_card_order_is_restored_and_a_drag_is_kept`, `fleet_memory_free_card_size_is_restored_and_a_drag_is_kept`, `fleet_memory_side_by_side_share_is_restored_and_a_drag_is_kept`); left: dock position, size and side snap (shell)
- FLEET-004: left: window drag/resize is the shell's
- FLEET-005: left: window drag/resize is the shell's
- FLEET-006: left: window drag/resize is the shell's
- FLEET-007: done (`fleet_dock_minimize_esc_and_restore`)
- FLEET-008: done (`fleet_dock_esc_closes_a_menu_before_the_dock`)
- FLEET-009: left: no genie animation in shell or egui
- FLEET-010: done (`pill::*`); left: remote pip, no remote data
- FLEET-011: done, no test (pill tooltip)
- FLEET-012: done (`fleet_dock_minimize_esc_and_restore`)
- FLEET-013: done-equivalent: immediate mode has no repaint flicker
- FLEET-014: left: promote and takeover not wired to the dock
- FLEET-028: done (`grid_four::*`)
- FLEET-029: done (`focus_one::*`)
- FLEET-030: done (`free::*`)
- FLEET-031: done (`fleet_memory_group_by_repo_survives_a_restart`, `by_repo::*`); left: colored repo headings (no repo hue)
- FLEET-032: done (`fleet_dock_new_board_then_rename_and_refuse_a_duplicate`)
- FLEET-034: done (`fleet_dock_board_limit_disables_add`, `fleet_memory_board_group_and_fold_survive_a_restart`)
- FLEET-035: done (handle in tab row; `fleet_memory_tab_row_starts_shut_and_remembers_opening`, `fleet_memory_shut_handle_names_the_board_and_flags_another`)
- FLEET-038: done (`fleet_dock_rename_by_double_click_posts`)
- FLEET-039: done (`board_menu::*`)
- FLEET-040: done (same rename field as FLEET-038, `fleet_dock_rename_by_double_click_posts`)
- FLEET-041: done (`fleet_dock_move_and_delete_with_confirm`)
- FLEET-042: done (`delete_confirm::*`)
- FLEET-043: done (`fleet_dock_refused_change_toasts`)
- FLEET-045: done (`fleet_dock_prunes_gone_agents_once`)
- FLEET-047: left: + Agent spawn does not join the shown board
- FLEET-048: done (`fleet_dock_focus_strip_click_brings_an_agent_up`)
- FLEET-049: done (`fleet_memory_side_by_side_share_is_restored_and_a_drag_is_kept`, width edge only)
- FLEET-050: done, no UI test (double-click reset)
- FLEET-051: done (`fleet_memory_free_card_size_is_restored_and_a_drag_is_kept`, width edge only)
- FLEET-052: done (`fleet_dock_focus_grip_drag_never_reorders_later`); left: drop placeholder
- FLEET-054: done (`group_divider::*`)
- FLEET-055: done (`fleet_dock_groups_collapse_and_disband`)
- FLEET-056: done (`group_divider::*`)
- FLEET-403: done (`fleet_dock_new_board_then_rename_and_refuse_a_duplicate`)
- FLEET-404: done (`fleet_dock_board_limit_disables_add`)
- FLEET-405: done (`fleet_dock_new_board_then_rename_and_refuse_a_duplicate`)
- FLEET-406: done (`fleet_dock_rename_by_double_click_posts`)
- FLEET-407: done (`fleet_dock_move_and_delete_with_confirm`)
- FLEET-408: done (`fleet_dock_move_and_delete_with_confirm`)
- FLEET-409: done (`fleet_dock_card_boards_menu_adds_an_agent`)
- FLEET-410: done (`fleet_dock_layout_preset_posts_like_the_bridge`)
- FLEET-411: done (`fleet_dock_prunes_gone_agents_once`)
- FLEET-412: done-equivalent: engine owns the file (`fleet_dock_refused_change_toasts`)
- FLEET-413: done-equivalent: engine owns the file (`fleet_dock_refused_change_toasts`)
- FLEET-414: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-415: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-416: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-417: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-418: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-419: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-420: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-421: left: fleet_goal UI lives in the Orbit Goal panel
- FLEET-680: done (`more_menu::*`)
- FLEET-684: done (`fleet_dock_new_board_then_rename_and_refuse_a_duplicate`)
- FLEET-685: done (`fleet_dock_new_board_then_rename_and_refuse_a_duplicate`)
- FLEET-755: done (`width_from_drag_tracks_1_to_1_and_clamps`)
- FLEET-756: done (`height_from_drag_grows_down_and_clamps`)
- FLEET-757: done (`max_and_default_card_w`)
- FLEET-758: done (`snap_slot_rows_then_columns`)
- FLEET-759: done (`save_load_round_trip_and_canonical`, `layout_fit_persistence`, the three `fleet_memory_*` tests under FLEET-003)
- FLEET-760: done (`reconcile_appends_drops_and_keeps_order`)
- FLEET-761: done (`load_layout_clamps_drops_and_migrates`)
- FLEET-762: left: floating dock edges are the shell's
- FLEET-763: done (`autofit_grid_shapes`, `autofit_plan_fills`)
- FLEET-764: done (`share_resize_and_shares_of`)
- FLEET-765: done (`grid_four_plan_two_by_two`)
- FLEET-766: done (`focus_plan_large_and_strip`)
- FLEET-767: done (`group_divider::*`, `fleet_dock_groups_collapse_and_disband`)
- FLEET-768: done (`group_divider::*`, `fleet_dock_groups_collapse_and_disband`)
- FLEET-769: done (`group_divider::*`, `fleet_dock_groups_collapse_and_disband`)
- FLEET-770: done (`group_divider::*`, `fleet_dock_groups_collapse_and_disband`)
- FLEET-771: done (`group_divider::*`, `fleet_dock_groups_collapse_and_disband`)
- FLEET-772: done (`fleet_memory_a_group_change_prunes_gone_lanes_and_keeps_empty_groups`, `fleet_memory_board_group_and_fold_survive_a_restart`)
- FLEET-856: left: dock placement is the shell's
- FLEET-857: done-equivalent, no test (one in-memory layout keeps shares and Free sizes)
- FLEET-858: done (layout per board through the engine, `fleet_dock_layout_preset_posts_like_the_bridge`)
- FLEET-859: done (`focus_one::lucid_*_narrow`)
- FLEET-860: done (`more_menu::*`)
- FLEET-861: done (card re-clamp through `clamp_size`); left: dock resize (shell)
- FLEET-864: done-equivalent, no test (egui drag threshold)
- FLEET-875: left: push flow from a staged chip not wired
- FLEET-878: done (`group_divider::*`)

### Review: lane review panel (#1004, `port/ui-fleet-review`)

36 rows, 35 done, 1 left.

- FLEET-068: done (`review_opens_from_the_card_and_reads_the_lane`)
- FLEET-665: done (`review_opens_from_the_card_and_reads_the_lane`)
- FLEET-668: done for display (`review_populated_*` snapshots); left: note building is engine code
- FLEET-669: done for display; left: cut-off limits are engine code
- FLEET-670: done (`select_in_hunk_like_ts`)
- FLEET-671: done (`labels_like_ts`)
- FLEET-672: done (`find_rows_like_ts`, `rematch_removes_only_restored_notes_whose_lines_are_gone`)
- FLEET-773: done (`review_populated_*` snapshots)
- FLEET-774: done, no snapshot (loading line is momentary)
- FLEET-775: done (`review_reports_no_answer_and_engine_reasons`)
- FLEET-776: done, no test (truncation line)
- FLEET-777: done (`review_empty_*` snapshots)
- FLEET-778: done (`review_opens_from_the_card_and_reads_the_lane`)
- FLEET-779: done (`review_reload_reads_again_and_keeps_notes`)
- FLEET-780: done (`review_esc_closes_and_focus_returns_to_the_opener`, `review_close_button_closes`)
- FLEET-781: done (`review_plus_writes_a_note_enter_saves_and_it_is_stored`)
- FLEET-782: done, no test (kittest has no pointer drag)
- FLEET-783: done, no test (kittest has no pointer drag)
- FLEET-784: done (`review_esc_cancels_the_box_then_clears_the_selection_then_closes`)
- FLEET-785: done (`review_esc_cancels_the_box_then_clears_the_selection_then_closes`)
- FLEET-786: done (`review_arrow_keys_walk_the_gutter_and_enter_notes_that_line`)
- FLEET-787: done (`review_tab_stays_inside_the_dialog`)
- FLEET-788: done (`review_plus_writes_a_note_enter_saves_and_it_is_stored`)
- FLEET-789: done, no test (field grows in a 220 px scroll area)
- FLEET-790: done (`review_populated_*` snapshots)
- FLEET-791: done (`review_empty_*` snapshots)
- FLEET-792: done, no test (`Act::Goto`)
- FLEET-793: done (`review_edit_and_delete_a_note`)
- FLEET-794: done (`review_edit_and_delete_a_note`)
- FLEET-795: done, no test (`note_item`)
- FLEET-796: done (`review_send_failure_keeps_notes_and_retries_with_the_same_stage`)
- FLEET-797: done (`review_send_success_closes_toasts_and_forgets_the_notes`); left: revealing the lane card
- FLEET-798: done (`fleet_commit.rs`)

### Review: commit panel (WORKSPACE-233..271, `port/ws08-commit-panel`)

`review/commit.rs` ports `desktop/renderer/git_ai_panel.ts`; the engine (`desktop/git_ai.ts`) answers `POST /api/git-ai/{status,draft,commit}` and keeps the last hook failure per agent. Tests: `tests/fleet_commit.rs`.

Differences from the TS:

- Draft with AI and Commit are text buttons, without the sparkle and check icons (WORKSPACE-253, 263).
- The message box has no spellcheck (WORKSPACE-252).
- While the panel is open the dialog handles no key of its own. The TS still handles non-Escape keys whose target is inside the dialog.
- A press on the dialog's backdrop closes the panel and the dialog, as in the TS.
- FLEET-799: done (`review_opens_from_the_card_and_reads_the_lane`)
- FLEET-800: done (`review_notes_of_gone_lanes_are_pruned_once_read`); left: `forgetLaneNotes` on lane remove
- FLEET-863: done (prune skipped while `restoring`), no direct test

### Agents: rail and store (#1005, `port/ui-fleet-agents`)

65 rows, 60 done, 5 left.

- FLEET-293: done (`agents_list_merges_sources_and_remembers_the_view`); left: view not kept across app restarts
- FLEET-294: left: no first-run signal reaches an area
- FLEET-295: done (`agents_list_*` snapshots)
- FLEET-296: done (`agents_list_merges_sources_and_remembers_the_view`, `merge_first_list_and_worktrees`)
- FLEET-297: done (`agents_module_says_who_is_typing`); static pose, not animated
- FLEET-298: done (`agents_module_says_who_is_typing`)
- FLEET-299: done (`working_and_turn_ends`)
- FLEET-300: left: glance is decoration only, nothing moves
- FLEET-301: done-equivalent: no stepped animation
- FLEET-302: done (`arrow_steps`), no UI test of the arrows
- FLEET-303: done (`slots_and_view`); left: slide animation, autoscroll
- FLEET-304: done (`agents_alt_arrow_reorders_and_rename_saves`)
- FLEET-305: done, no test (ArrowUp/Down focus)
- FLEET-306: done (`agents_add_*` snapshots)
- FLEET-307: done (`agents_add_*` snapshots)
- FLEET-308: done (`agents_add_flow_puts_a_named_agent_on_the_rail`)
- FLEET-309: done (`agents_add_flow_puts_a_named_agent_on_the_rail`)
- FLEET-310: done, no test (Esc, outside click, Enter)
- FLEET-311: done (`agents_module_*` snapshots)
- FLEET-312: done (`agents_module_says_who_is_typing`)
- FLEET-313: done (`rename_recolor_move`, `palettes_from_themes_or_clamped_hue`)
- FLEET-314: done (`rename_recolor_move`, `palettes_from_themes_or_clamped_hue`)
- FLEET-315: done (`agents_alt_arrow_reorders_and_rename_saves`)
- FLEET-316: done (`agents_activate_refusal_reopens_the_module_with_the_reason`)
- FLEET-317: done (`agents_activate_refusal_reopens_the_module_with_the_reason`)
- FLEET-318: done (`agents_activate_refusal_reopens_the_module_with_the_reason`)
- FLEET-319: done (`agents_activate_refusal_reopens_the_module_with_the_reason`); left: opening Agent Worlds from an area
- FLEET-320: done (`agents_activate_refusal_reopens_the_module_with_the_reason`)
- FLEET-321: left: the Agents rail entry `row_later("Schedule this Agent")` is still disabled (agents/view.rs); the form opens only from the Builder flyout
- FLEET-322: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-323: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-324: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-325: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-326: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-327: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-328: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-329: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-330: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-331: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-332: done (`agents_change_folder_opens_the_folder_form`, `folder_form_posts_and_shows_engine_words`)
- FLEET-333: done (`folder_enter_in_field_presses_go`); left: OS folder picker (shell)
- FLEET-334: done (`folder_form_posts_and_shows_engine_words`)
- FLEET-335: done (`folder_edited_path_needs_a_new_confirm`, `agents_folder_move_relocates_the_agent`)
- FLEET-336: done (`progress_matches_golden`, `folder_form_running_lucid_dark_wide`)
- FLEET-337: done (`folder_stop_posts_cancel_while_cancellable`)
- FLEET-338: done (`done_text_counts`, `agents_folder_move_relocates_the_agent`)
- FLEET-339: done, no direct test (Back)
- FLEET-340: done (`agents_remove_hides_and_undo_restores`)
- FLEET-341: done (`agents_remove_hides_and_undo_restores`)
- FLEET-502: left: the Agents rail entry `row_later("Schedule this Agent")` is still disabled (agents/view.rs); the form opens only from the Builder flyout
- FLEET-506: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-509: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-512: done in the Builder Schedule flyout (`schedule_agent_*`, `schedule_this_agent_posts_one_armed_job`); left: opening it from the Agents rail menu
- FLEET-513: left: the Agents rail entry `row_later("Schedule this Agent")` is still disabled (agents/view.rs); the form opens only from the Builder flyout
- FLEET-570: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-571: done (`load_doc`/`save_doc` tests); left: nothing survives an app restart (no store)
- FLEET-572: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-573: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-574: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-575: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-576: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-577: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-578: done (`store::*` tests ported from `agents_store.test.ts`)
- FLEET-579: done (`relocate_modes`)
- FLEET-580: done (`store::*` tests ported from `agents_store.test.ts`)

### Activate: spinup, takeover, folder (#1007, `port/ui-fleet-activate`)

52 rows, 36 done, 16 left.

- FLEET-471: left: main composer belongs to chat/shell
- FLEET-472: done (`spinup_lucid_*_{wide,narrow}`)
- FLEET-473: left: Agent Worlds belongs to viz
- FLEET-474: done (`lines_match_golden`, `picks_match_golden`)
- FLEET-475: done (`picks_match_golden`)
- FLEET-476: done (`text_helpers_like_ts`)
- FLEET-477: done (`walker_lifecycle_like_sync_lanes`)
- FLEET-478: done (`walker_lifecycle_like_sync_lanes`)
- FLEET-479: done (`spinup_*` snapshots); left: Agent palette, walk animation off at time 0
- FLEET-480: done, no test of the live flag (accesskit Status node)
- FLEET-481: done for the decision (`plan_like_ts`, `agents_take_over_while_main_is_busy_asks_first`); left: moving the main composer (chat area)
- FLEET-482: done for the decision (`plan_like_ts`); left: focusing the main composer (chat area)
- FLEET-483: left: toast flow needs the main composer
- FLEET-484: done (`takeover_sheet_*`, `agents_take_over_while_main_is_busy_asks_first`)
- FLEET-485: done (`takeover_sheet_keys`)
- FLEET-486: done (`takeover_sheet_keys`)
- FLEET-487: done (`takeover_sheet_keys`)
- FLEET-488: left: toast flow; wording ported (`pending_copy`)
- FLEET-489: done (`queue_hands_over_once_when_idle`); left: 3 s backstop (main turn state)
- FLEET-490: left: flow; wording only (`HANDOFF_DID_NOT_FINISH`)
- FLEET-491: left: flow; wording done (`wording_like_ts`)
- FLEET-492: left: flow; wording only (`STOP_FAILED`)
- FLEET-493: left: flow; wording done (`wording_like_ts`)
- FLEET-494: left: flow; wording done (`wording_like_ts`)
- FLEET-495: left: flow; wording only (`ALREADY_MOVING`)
- FLEET-496: left: needs the composer and dock state
- FLEET-497: left: needs rail start-lane write side
- FLEET-498: left: needs rail start-lane write side and Agent Worlds
- FLEET-499: left: flow; wording done (`wording_like_ts`)
- FLEET-500: left: flow; wording only (`world_missing`)
- FLEET-631: done (`folder_form_posts_and_shows_engine_words`)
- FLEET-632: done (`folder_form_posts_and_shows_engine_words`)
- FLEET-633: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-634: done (`progress_matches_golden`)
- FLEET-635: done (`folder_stop_posts_cancel_while_cancellable`)
- FLEET-636: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-637: done (`done_text_counts`)
- FLEET-638: done (`done_text_counts`)
- FLEET-639: left: journal and crash recovery are engine-side
- FLEET-739: done (`viz_lane_busy` test in model/lane_view_model.rs)
- FLEET-912: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-913: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-914: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-915: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-916: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-917: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-918: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-919: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-920: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-921: done (engine text shown verbatim, `folder_form_posts_and_shows_engine_words`)
- FLEET-922: done (`done_text`)
- FLEET-923: done (`done_text_counts`)

### Builder: Agent Builder, Schedule this Agent, flow, buddy (#1008, `port/ui-fleet-builder`)

98 rows, 52 done, 46 left.

- FLEET-422: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-423: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-424: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-425: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-426: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-427: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-428: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-429: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-430: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-431: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-432: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-433: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-434: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-435: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-436: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-437: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-438: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-439: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-440: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-441: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-442: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-443: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-444: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-445: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-446: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-447: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-448: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-449: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-450: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-451: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-452: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-453: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-454: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-455: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-456: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-457: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-458: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-459: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-461: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-469: left: buddies sit on the main composer, lane cards and Agent Worlds; not started
- FLEET-501: done (`schedule_agent_*`); left: summary line on the Agents rail item
- FLEET-503: done (`schedule_cron_builds_each_repeat`)
- FLEET-504: done (`schedule_cron_builds_each_repeat`); typed date, no picker
- FLEET-505: done (`schedule_cron_builds_each_repeat`)
- FLEET-507: done (`defaults`)
- FLEET-508: done (`schedule_agent_*`)
- FLEET-510: done (`schedule_cron_refuses_and_says_why`)
- FLEET-511: done (`schedule_this_agent_posts_one_armed_job`, `job_name_is_one_line`)
- FLEET-514: done (`agent_jobs_match_folder_newest_first`, `summary_counts_or_invites`)
- FLEET-515: done for the logic (`resolve_agent_tier_model`); left: switching the role in and out (composer owns mode and model)
- FLEET-517: done for the checklist logic (`one_gap_at_a_time`); left: setup card signals not available in this area
- FLEET-518: done for the checklist logic (`one_gap_at_a_time`); left: setup card signals not available in this area
- FLEET-519: done for the checklist logic (`one_gap_at_a_time`); left: setup card signals not available in this area
- FLEET-520: done for the checklist logic (`one_gap_at_a_time`); left: setup card signals not available in this area
- FLEET-525: done for the logic (`restore_prior_model`); left: switching the role in and out (composer)
- FLEET-526: done (`the_rail_button_opens_it_beside_the_chat_and_closes_it`)
- FLEET-527: left: panel not resizable
- FLEET-528: done (`resumes_the_latest_agent_and_save_posts_it`)
- FLEET-529: done (`builder_canvas_*`); list of step cards, not pan/zoom graph
- FLEET-530: done, no snapshot
- FLEET-531: done (`connect_adds_an_edge_and_delete_node_drops_its_edges`)
- FLEET-532: done (workflow half of validateSpec), no direct test
- FLEET-533: done (`resumes_the_latest_agent_and_save_posts_it`)
- FLEET-534: done (`tool_steps_need_allow_listed_tools_and_branches_two_paths`)
- FLEET-535: done (`tool_steps_need_allow_listed_tools_and_branches_two_paths`)
- FLEET-536: done (`tool_steps_need_allow_listed_tools_and_branches_two_paths`)
- FLEET-537: done for omp tools; left: MCP tools from `/api/agent/tools`
- FLEET-538: done (`builder_runs_*`)
- FLEET-539: done, no snapshot
- FLEET-541: done, no snapshot
- FLEET-542: done, no snapshot
- FLEET-543: done, no snapshot
- FLEET-544: done, no snapshot
- FLEET-545: done (`builder_secrets_*`)
- FLEET-546: done (POST `/api/whitelist`); left: approved state, whitelist not read
- FLEET-547: done for name/kind/purpose; left: "in vault" status (`credList` is shell IPC)
- FLEET-548: left: replaced by a button opening the Vault area (`credStore` is shell IPC)
- FLEET-549: left: sends a chat message (composer)
- FLEET-550: done (`builder_secrets_*`)
- FLEET-551: left: no browser build
- FLEET-552: done, no snapshot
- FLEET-553: done, no snapshot
- FLEET-554: done, no test
- FLEET-555: done for the engine POST and toast; left: saving to a file (no save dialog)
- FLEET-556: left: Import needs a file picker
- FLEET-557: done for the engine POST and toast; left: saving to a file (no save dialog)
- FLEET-558: done, no test
- FLEET-559: done (`overflow_matches_ts_cases`)
- FLEET-560: done (`builder_canvas_*`)
- FLEET-561: done (`builder_canvas_*`)
- FLEET-562: done, no snapshot
- FLEET-563: done (`builder_canvas_*`)
- FLEET-564: done, no snapshot
- FLEET-565: done, no snapshot
- FLEET-566: done (`builder_canvas_*`)
- FLEET-567: done (`connect_adds_an_edge_and_delete_node_drops_its_edges`)
- FLEET-568: done (`interview_prompt_mentions_the_idea`); left: `/agent` command (chat area)
- FLEET-569: left: chat tool handoff (chat area)

### Sched: scheduled jobs sheet (#1009, `port/ui-fleet-sched`)

50 rows, 21 done, 29 left.

- FLEET-581: left: engine (no UI)
- FLEET-582: done (`sched_new_job_validates_then_posts_disarmed_spec`)
- FLEET-583: done (`sched_new_job_validates_then_posts_disarmed_spec`), PORT-QUIRK: engine reason dropped
- FLEET-584: done (`cron_matches_the_ts_goldens_in_utc`)
- FLEET-585: left: the sheet has no one-time option (engine or Schedule this Agent only)
- FLEET-586: done (`row_labels_follow_jobs_view`)
- FLEET-587: done (`sched_history_edit_*`, `sched_list_*` snapshots); skip itself is engine-side
- FLEET-588: done (auto-mode checkbox and row text, `sched_list_*`); restore is engine-side
- FLEET-589: done (`cron_matches_the_ts_goldens_in_utc`, `row_labels_follow_jobs_view`)
- FLEET-590: done (`cron_matches_the_ts_goldens_across_new_york_dst_nights`, `cron_parse_sets_and_dst_counts`)
- FLEET-591: done (`sched_history_edit_*` snapshots)
- FLEET-592: left: engine (no UI)
- FLEET-593: done (`row_labels_follow_jobs_view`)
- FLEET-594: done (`row_labels_follow_jobs_view`)
- FLEET-595: done (`sched_history_edit_*`)
- FLEET-596: done (`sched_writes_are_the_bridge_posts`)
- FLEET-597: done (`sched_list_*`, `sched_writes_are_the_bridge_posts`, `cadence_builder_and_edit_patch`)
- FLEET-598: done (`sched_empty_*`, `sched_history_edit_*` snapshots)
- FLEET-599: left: engine (no UI)
- FLEET-600: left: engine (no UI)
- FLEET-601: done (`row_labels_follow_jobs_view`, `sched_close_rereads_the_list_for_the_header_tile`)
- FLEET-602: left: engine (no UI)
- FLEET-603: done (`sched_empty_*`, `external_wake_notes`, `sched_writes_are_the_bridge_posts`)
- FLEET-604: left: engine (no UI)
- FLEET-605: done (`row_labels_follow_jobs_view`)
- FLEET-606: done (`external_wake_notes`)
- FLEET-607: left: engine (no UI)
- FLEET-608: left: engine (no UI)
- FLEET-609: left: CLI or engine, no UI
- FLEET-610: left: CLI or engine, no UI
- FLEET-611: left: CLI or engine, no UI
- FLEET-612: left: engine (no UI)
- FLEET-937: done (`external_wake_notes`)
- FLEET-938: left: engine (no UI)
- FLEET-939: done (`row_labels_follow_jobs_view`)
- FLEET-941: left: engine (no UI)
- FLEET-942: left: engine (no UI)
- FLEET-943: left: engine (no UI)
- FLEET-944: left: engine (no UI)
- FLEET-945: left: engine (no UI)
- FLEET-946: left: engine (no UI)
- FLEET-947: left: engine (no UI)
- FLEET-948: left: engine (no UI)
- FLEET-949: left: engine (no UI)
- FLEET-950: left: engine (no UI)
- FLEET-951: left: cloud wake template is engine-side (`os_schedule.ts`)
- FLEET-952: left: engine (no UI)
- FLEET-953: left: engine (no UI)
- FLEET-954: left: engine (no UI)
- FLEET-955: left: engine (no UI)

### Shots: lane shots strip, automations (#1010, `port/ui-fleet-shots`)

13 rows, 11 done, 2 left.

- FLEET-540: left: "Trace unavailable" toast belongs to the Builder runs panel
- FLEET-613: done (`automation_rows_show_cadence_kind_and_last_result`, `save_creates_disabled_automation_or_warns`, `automations_lucid_*`)
- FLEET-614: done (`normalize_accepts_valid_rejects_malformed`, `read_cadence_matches_the_form`)
- FLEET-615: done (`labels`)
- FLEET-616: done (`toggle_and_delete_post_as_the_bridge_and_reload`)
- FLEET-617: done (`toggle_and_delete_post_as_the_bridge_and_reload`)
- FLEET-619: left: due-automation timer lives in the engine (`acp_backend.ts`)
- FLEET-620: done for the messages (`automation_rows_show_cadence_kind_and_last_result`); left: the gate is engine-side
- FLEET-801: done (`lane_shots::tests::*`); left: nothing records into it until Preview calls `record_lane_shot`
- FLEET-802: done for size math (`hash_and_sizes`); left: scaling and WebP encoding, no image dependency
- FLEET-803: done (`strip_is_newest_first_from_the_agent_and_opens_the_preview`, `strip_lucid_*`); left: image rendering (kit candidate)
- FLEET-804: done (`strip_is_newest_first_from_the_agent_and_opens_the_preview`)
- FLEET-940: done (`parse_list_skips_bad_records`)

## Not taken (owner area)

- Orbit (rows citing fleet_orbit, orbit_*, spoke_*, orbit_remote, remote_spokes_view), 211 rows: FLEET-113..FLEET-162, FLEET-164..FLEET-292, FLEET-704..FLEET-708, FLEET-885..FLEET-911
- Jobs (jobs_view only; plan gives jobs `jobs_*`), 16 rows: FLEET-687..FLEET-702
- Settings (settings cards in app.ts), 3 rows: FLEET-460, FLEET-462..FLEET-463
- Shell (setup card and readiness in app.ts), 4 rows: FLEET-521..FLEET-524
- Chat (composer in app.ts), 1 rows: FLEET-516
- Providers (role_icons), 1 rows: FLEET-703

## Counts

- Total FLEET rows: 798
- Taken: 562
- Done: 395
- Left: 167
- Not taken (other owners): 236

## Port notes

- Wire shapes: read `/api/fleet/status` and `/api/fleet/boards` from `desktop/dev.ts` route handlers and the `bridge.ts` fleet calls before changing the parsing in `areas/fleet/wire.rs` (serde_json `Value`); keep field names verbatim.
- `GET /api/fleet/status` returns `{ ok: true, data: { ...fleet.status(), restoring?: true } }` (`desktop/dev.ts:7427`); `restoring` is set until lanes are back; lanes carry `LaneView.repo` (`desktop/dev.ts:5975`).
- `GET /api/fleet/boards` returns `{ ok: true, data: fleetBoards.read() }` (`desktop/dev.ts:7656`); writes are POST `/api/fleet/boards/create|rename|remove|move` (`desktop/dev.ts:7657-7669`, dock PR #1003).
- Status poll: header shows "fleet offline" when the status read fails (FLEET-017); boards reload at most every 10 s (FLEET-044), gone agents pruned at most once a minute (FLEET-045).
- Headroom: refuse a new agent only after CPU or memory held at 90%+ for 30 s (FLEET-345); header HUD shows the held-time chip (FLEET-018).
- Board name rules: empty refused, 40 chars max, new board takes lowest free "Board N" (FLEET-684, FLEET-685). "Everything" is a virtual board (FLEET-681).
- Quirks to keep: any TS behavior that looks wrong (stale optimistic staged chip until next poll FLEET-741, busy decided from the lane's own status word FLEET-739) is ported as is with `// PORT-QUIRK:`.
- Take over, "Move it now" (`stopMainTurn`): POST `/api/chat/cancel` (it ends a goal loop too), then GET `/api/session/busy` until Main is idle (40 reads, 250 ms apart), then POST `/api/workspace`. A failed cancel or a Main that stays busy moves nothing and shows FLEET-492. Handing Main's session to a lane is not ported yet.
- Change folder: a form whose change still runs is kept until the answer landed, also when another form opens, its tile goes away or the rail shows metrics. A result that lands off screen updates the Agent and shows as a toast.
- localStorage keys `lucid.fleetDock.v1` and `lucid.fleetLayout.v1` (FLEET-003) map to the shell's persisted UI state.

## Models offered by the New agent form and the lane cards

Code: `allowed.rs` (the pure filter), `policy.rs` (its settings), `spawn/`, `view.rs`.

- Both offer only models that CUI lockdown allows (the user's or the org's lock) and that are available, as `modelOptions` in `app.ts` does. A card still shows its lane's current model, as `fillModelSelect` does.
- The form checks Main's model and the remembered model too. With no allowed model, Spawn stays off.
- Until `/api/asksage`, `/api/managed`, `/api/local-providers` and `/api/auth` answered, no model is offered and Spawn stays off. A failed lockdown read counts as unknown and is read again every 10 s. The settings are also read again when the form opens and when the user returns to the area.
- `allowed.rs` mirrors the model picker's filter (`providers::picker::curated_models`) and is meant to be replaced by it once both are on one branch.
- Not ported here: the rest of `curatedModels` (deprecated, data sovereignty and other hidden kinds, order, duplicate rows). A card lists the models the fleet's lanes run, not the whole catalog.

## A running turn

Code: `lane/live.rs`, `lane/view.rs` (`live_block`).

- A busy card holds one `POST /api/fleet/watch` open (`StreamCall::Lines`) and draws what arrives: thinking, tool calls, text. At most `FOLLOW_MAX` (2) cards are watched at a time.
- When the turn ends the card reads the lane's transcript, and the record takes the place of what streamed.
- A prompt shows in its card as soon as it is sent. The record is not read while its turn streams, or the prompt would show twice.
- `bun tools/fleet_engine_check.ts` works the Fleet against the real engine and omp with a scripted model: start, watch, allow, deny, cancel, review, stop, respawn, remove.

## Place in the window

- Minimized, the Fleet is a pill at the right end of the status bar (`shell/windows.rs`, `dock_pill_ui`).
- Automations and Jobs are in the head's More menu.
- The Agent Builder is a side panel beside the chat (`AreaId::AgentBuilder`), opened from the rail, search and the head's More menu.

## PR1 as built (grid read side)

Code: `areas/fleet/{mod,view,wire,headroom,status}.rs`.

PORT-QUIRKs kept:

- `headroom.rs`: `sustainMs` 0 paints every known meter red (over means held >= `sustainMs`).
- `view.rs`: a first poll that fails shows only "fleet offline" in the header, with no cards and no empty text (`refresh()` returns before `paintEmpty`). A later failed poll keeps the last cards, as in TS.

Deliberate differences:

- `wire.rs` parses with serde_json, which rejects a lone surrogate escape (JSON.parse keeps it), so such a reply reads as offline.
- One status poll in flight at a time (TS overlaps polls and orders them by ask time, P-FLEET.DRAIN1).
- Board tab row always open with no handle; board options and "+ Board" omitted; a tab click filters locally only (no storage).
- Not drawn yet: remote lanes.

Snapshots: FLEET-001 populated, FLEET-017 offline, FLEET-019 empty (dark and light, wide 1320x860 and narrow 940x600), FLEET-020 board empty (dark, wide).
