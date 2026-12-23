# Test mapping (TS test name to Rust test name)

71 TS tests across 6 files, all passing on base (`bun test`). One Rust test each, plus characterization and
differential tests. Rust totals: 71 ported, 49 characterization, 18 differential.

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

## desktop/ooxml_text.test.ts -> tests/ts_ooxml_text.rs (16)

| TS test | Rust test |
| --- | --- |
| paragraphs, runs, tabs, breaks and entities | ts_ooxml_text_docx_paragraphs_runs_tabs_breaks_and_entities_tab_stops_are_not_characters |
| a package without word/document.xml throws | ts_ooxml_text_docx_a_package_without_word_document_xml_throws |
| broken XML and unknown entities throw | ts_ooxml_text_docx_broken_xml_and_unknown_entities_throw |
| a DOCTYPE (entity definitions) is refused | ts_ooxml_text_docx_a_doctype_is_refused_a_gt_inside_an_attribute_value_is_not_the_end_of_the_tag |
| not a ZIP throws | ts_ooxml_text_docx_not_a_zip_throws |
| sheets in workbook order | ts_ooxml_text_xlsx_sheets_in_workbook_order_shared_and_inline_strings_numbers_booleans_and_gaps |
| without a workbook the sheets are read in numeric order | ts_ooxml_text_xlsx_without_a_workbook_the_sheets_are_read_in_numeric_order |
| a cell that names a missing shared string throws | ts_ooxml_text_xlsx_a_cell_that_names_a_missing_shared_string_throws |
| slides in presentation order | ts_ooxml_text_pptx_slides_in_presentation_order_one_line_per_paragraph |
| a ZIP bomb throws before it is inflated | ts_ooxml_text_guards_a_zip_bomb_throws_before_it_is_inflated |
| entry count, per-entry size, total size and character budgets | ts_ooxml_text_guards_entry_count_per_entry_size_total_size_and_character_budgets |
| a part whose declared size lies is refused | ts_ooxml_text_guards_a_part_whose_declared_size_lies_is_refused |
| encrypted entries are refused | ts_ooxml_text_guards_encrypted_entries_are_refused |
| decodeXmlEntities | ts_ooxml_text_helpers_decode_xml_entities |
| columnIndex | ts_ooxml_text_helpers_column_index |
| resolvePartPath stays inside the package | ts_ooxml_text_helpers_resolve_part_path_stays_inside_the_package |

`tests/char_ooxml_text.rs` (19) covers the hostile cases the TS tests do not: every truncation of an archive,
a cut deflate stream, lying sizes and offsets, ZIP64 and split archives, duplicate names, the total budget, BOM
and non-UTF-8 parts, unterminated markup, a shared string repeated across a row or dropped rows, the row budget
after collapsing, compressed bytes in the total budget, and error lengths. `tests/alloc_ooxml_text.rs` (1) measures
the peak allocation for a long part name listed many times; a unit test in `src/ooxml_text.rs` (1) pins that
shared strings are collapsed when loaded. `tests/differential_ooxml_text.rs`
(3) replays `diff/cases_ooxml_text.ts`: 400 fuzzed documents, 900 damaged archives and the helper inputs.

## desktop/preview_pick.test.ts -> tests/ts_preview_pick.rs (24)

The in-frame tests run the embedded JavaScript with `bun` on `tests/support/pick_dom.js`.

| TS test | Rust test |
| --- | --- |
| every element of "pricing" gets a selector that matches it and nothing else | ts_preview_pick_selector_every_element_of_pricing_gets_a_selector_that_matches_it_and_nothing_else |
| every element of "duplicate ids and repeated cards" ... | ts_preview_pick_selector_every_element_of_duplicate_ids_and_repeated_cards_is_unique |
| every element of "a table of identical rows" ... | ts_preview_pick_selector_every_element_of_a_table_of_identical_rows_is_unique |
| every element of "awkward ids, test ids and generated classes" ... | ts_preview_pick_selector_every_element_of_awkward_ids_test_ids_and_generated_classes_is_unique |
| prefers a unique id, then a test id, ... | ts_preview_pick_selector_prefers_a_unique_id_then_a_test_id_then_a_unique_class_then_the_shortest_path |
| a duplicated id is never used bare | ts_preview_pick_selector_a_duplicated_id_is_never_used_bare_and_an_ancestors_unique_id_anchors |
| generated class names are not used as anchors | ts_preview_pick_selector_generated_class_names_are_not_used_as_anchors |
| identifiers are CSS-escaped | ts_preview_pick_selector_identifiers_are_css_escaped |
| the hover label is tag, id and two classes, clipped | ts_preview_pick_selector_the_hover_label_is_tag_id_and_two_classes_clipped |
| short HTML passes through untouched | ts_preview_pick_html_cap_short_html_passes_through_untouched |
| long HTML is cut at the cap, never inside a tag | ts_preview_pick_html_cap_long_html_is_cut_at_the_cap_never_inside_a_tag |
| a surrogate pair at the cut is not split | ts_preview_pick_html_cap_a_surrogate_pair_at_the_cut_is_not_split |
| keeps layout, box model, typography and colors | ts_preview_pick_styles_keeps_layout_box_typography_and_colors_drops_defaults_collapses_sides |
| a visible border reports its color | ts_preview_pick_styles_a_visible_border_reports_its_color_long_values_clip_empty_groups_are_left_out |
| off by default | ts_preview_pick_mode_off_by_default_the_pages_own_clicks_and_hovers_pass_untouched |
| armed: hover reports box and label ... | ts_preview_pick_mode_armed_hover_reports_a_click_is_swallowed_and_picked_esc_reports_exit |
| keyboard: arrows move the highlight ... | ts_preview_pick_mode_keyboard_arrows_move_the_highlight_enter_picks_move_and_choose_do_the_same |
| the bridge carries pick mode, routes it first, and still parses | ts_preview_pick_mode_the_frame_script_parses_as_one_script_and_is_read_only |
| parsePickResult narrows what the frame sends | ts_preview_pick_renderer_parse_pick_result_narrows_what_the_frame_sends |
| the context document carries every part | ts_preview_pick_renderer_the_context_document_carries_every_part_with_a_fence_html_cannot_close |
| file names are LUCID's own words | ts_preview_pick_renderer_file_names_are_lucids_own_words_never_page_text |
| frame rects map through the preview's scale and border | ts_preview_pick_renderer_frame_rects_map_through_scale_and_border_and_clip_to_what_is_visible |
| window rects convert into a CSS-zoomed overlay layer | ts_preview_pick_renderer_window_rects_convert_into_a_css_zoomed_overlay_layers_own_px |
| Ctrl+Shift+C or Cmd+Shift+C toggles Pick | ts_preview_pick_renderer_ctrl_or_cmd_shift_c_toggles_pick_plain_ctrl_c_does_not |

`tests/char_preview_pick.rs` (5) covers lone surrogates through the real frame script, a page that breaks
`JSON` and `toJSON`, line breaks in one-line fields, UTF-16 caps and `Debug`.
`tests/differential_preview_pick.rs` (3) replays `diff/cases_preview_pick.ts`: 300 frame messages with their
context documents, the geometry and key helpers, and the in-frame strings.

## Not in TS: tests/char_attach_kinds.rs (23) and tests/differential.rs (12)

attach_kinds has no TS tests; `char_attach_kinds_*` pin every public fn, both tables, the limits and the
edge cases. `diff_*` compare against `tests/fixtures/*.json` from `diff/gen.ts` (byte-stable, run twice).
Cases per public fn: attach_ext/kind/refusal 90 names, format_bytes 34 values, list_dir 53 trees (posix and
win32, managed roots), preview_activity 54 titles, relay 19 op scripts, gate 26 inputs, store 12 scripts,
frame doc 15 inputs.

Known divergences kept out of the fixtures, covered by their own `diff_*` test: lone-surrogate truncation
(cut before the pair).
