# Test mapping (TS test name to Rust test name)

31 TS tests across 4 files, all passing on base (`bun test`, 31 pass, 0 fail). One Rust test each, plus
characterization and differential tests. Rust totals: 31 ported, 23 characterization, 12 differential.

## desktop/fs_browse.test.ts -> tests/ts_fs_browse.rs (9)

| TS test | Rust test |
| --- | --- |
| null path lands on home and lists only sub-DIRECTORIES (no files, no dotfiles) | ts_fs_browse_null_path_lands_on_home_and_lists_only_sub_directories_no_files_no_dotfiles |
| can browse ABOVE home, up toward the filesystem root | ts_fs_browse_can_browse_above_home_up_toward_the_filesystem_root |
| parent of the filesystem root is null (top of the tree) | ts_fs_browse_parent_of_the_filesystem_root_is_null_top_of_the_tree |
| a non-existent / unreadable target falls back to home, never throws | ts_fs_browse_a_non_existent_unreadable_target_falls_back_to_home_never_throws |
| a target outside the allowed roots snaps back into the root | ts_fs_browse_a_target_outside_the_allowed_roots_snaps_back_into_the_root |
| never offers a parent above an allowed root | ts_fs_browse_never_offers_a_parent_above_an_allowed_root |
| navigation within an allowed root still works | ts_fs_browse_navigation_within_an_allowed_root_still_works |
| COMPUTER sentinel enumerates drives, with no parent | ts_fs_browse_computer_sentinel_enumerates_drives_with_no_parent |
| a drive root's parent is the COMPUTER level | ts_fs_browse_a_drive_roots_parent_is_the_computer_level_so_up_reaches_the_drive_list |

Real-temp-tree tests build their own tree under `std::env::temp_dir()` and remove it on drop.

## desktop/preview_activity.test.ts -> tests/ts_preview_activity.rs (6)

| TS test | Rust test |
| --- | --- |
| maps each preview tool title to a user-facing label | ts_preview_activity_maps_each_preview_tool_title_to_a_user_facing_label |
| also matches human-summarized titles omp may render | ts_preview_activity_also_matches_human_summarized_titles_omp_may_render |
| returns null for non-preview tools + isPreviewActivity mirrors it | ts_preview_activity_returns_null_for_non_preview_tools_is_preview_activity_mirrors_it |
| every kind has a non-empty label | ts_preview_activity_every_kind_has_a_non_empty_label |
| DRIFT GUARD | ts_preview_activity_drift_guard_the_by_kind_label_equals_what_the_title_path_produces_for_the_same_tool |
| an intent-shadowed title still yields nothing | ts_preview_activity_an_intent_shadowed_title_still_yields_nothing_which_is_why_the_by_kind_path_exists |

The TS key-set check (`Object.keys(PREVIEW_ACTIVITY)`) becomes "four kinds, four distinct labels" (the enum
replaces the record).

## desktop/preview_inspect_relay.test.ts -> tests/ts_preview_inspect_relay.rs (6)

| TS test | Rust test |
| --- | --- |
| enqueue, next, resolve round-trips the result | ts_preview_inspect_relay_enqueue_next_resolve_round_trips_the_result_to_the_tools_promise |
| FIFO across multiple commands; unique ids | ts_preview_inspect_relay_fifo_across_multiple_commands_unique_ids |
| commands are sanitized (string-only, length-capped) | ts_preview_inspect_relay_commands_are_sanitized_string_only_length_capped |
| carries structured action commands (P-PREVIEW.6c) | ts_preview_inspect_relay_carries_structured_action_commands_p_preview_6c_action_value_length_capped |
| abandon (timeout) drops a still-queued command | ts_preview_inspect_relay_abandon_timeout_drops_a_still_queued_command_and_resolves_its_waiter |
| resolve of an unknown/late id is a no-op (false) | ts_preview_inspect_relay_resolve_of_an_unknown_late_id_is_a_no_op_false |

TS asserts that non-string `what`/`action` are dropped; `Option<String>` fields cannot hold a non-string, so
the Rust tests assert unset fields stay `None`.

## desktop/viz_artifact_gate.test.ts -> tests/ts_viz_artifact_gate.rs (10)

| TS test | Rust test |
| --- | --- |
| a clean HTML game passes (every host sample) | ts_viz_artifact_gate_a_clean_html_game_passes_every_host_sample |
| P-WORLDS.GAMES3: every host sample is a whole document ... | ts_viz_artifact_gate_p_worlds_games3_every_host_sample_is_a_whole_document_under_the_cap_with_no_network_storage_eval_frame_or_external_url |
| a scanner block blocks, with its reason | ts_viz_artifact_gate_a_scanner_block_blocks_with_its_reason |
| a scan that throws, or answers nothing or malformed, blocks | ts_viz_artifact_gate_a_scan_that_throws_or_answers_nothing_or_malformed_blocks |
| shape problems block before any scan | ts_viz_artifact_gate_shape_problems_block_before_any_scan |
| ids are minted, expire after the TTL, and can be dropped | ts_viz_artifact_gate_ids_are_minted_expire_after_the_ttl_and_can_be_dropped |
| the oldest goes past the cap | ts_viz_artifact_gate_the_oldest_goes_past_the_cap |
| the default ids are unguessable UUIDs | ts_viz_artifact_gate_the_default_ids_are_unguessable_uuids |
| the ADR's CSP | ts_viz_artifact_gate_the_adrs_csp_nothing_but_inline_script_and_style_no_network |
| the artifact sits in a srcdoc child | ts_viz_artifact_gate_the_artifact_sits_in_a_srcdoc_child_sandboxed_to_scripts_only_attribute_escaped |

Adaptations: the host samples (`renderer/viz_sample_games.ts`) are not ported; `diff/gen.ts` writes them to
`fixtures/viz_samples.json` with `SAMPLE_MAX_BYTES`, and the TS regexes are hand-matched with ASCII word
boundaries. `validSample` (renderer) is not ported, so its `toBe(html)` assert is dropped. Malformed verdicts
(`{}`, `{block:"no"}`, `"pass"`) are unrepresentable in `Result<Option<ArtifactScanVerdict>, ()>`; only
`Ok(None)` and `Err(())` remain. Non-string shape inputs (`42`) collapse into `None`.

## Not in TS: tests/char_attach_kinds.rs (23) and tests/differential.rs (12)

attach_kinds has no TS tests; `char_attach_kinds_*` pin every public fn, both tables, the limits and the
edge cases. `diff_*` compare against `tests/fixtures/*.json` from `diff/gen.ts` (byte-stable, run twice).
Cases per public fn: attach_ext/kind/refusal 90 names, format_bytes 34 values, list_dir 53 trees (posix and
win32, managed roots), preview_activity 54 titles, relay 19 op scripts, gate 26 inputs, store 12 scripts,
frame doc 15 inputs.

Known divergences kept out of the fixtures, covered by their own `diff_*` test: lone-surrogate truncation
(cut before the pair) and a BOM-only artifact (JS `trim` strips U+FEFF, Rust does not).
