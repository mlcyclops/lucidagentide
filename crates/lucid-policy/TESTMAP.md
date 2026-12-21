# Test map (TS test to Rust test)

Contract decisions: json::Value (std-only JSON enum) for unknown-typed inputs; incident_store takes explicit dir/home/now (i64). Per-module API choices and differential JSON shapes: tests/notes_<module>.md.

## account_policy

| TS test | Rust test |
| one account per OAuth identity; an active row beats a parked sibling of the same identity | ts_account_policy_one_account_per_oauth_identity_an_active_row_beats_a_parked_sibling_of_the_same_identity |
| stored oauth record contributes ONLY a rename; identities default to a humanized label | ts_account_policy_stored_oauth_record_contributes_only_a_rename_identities_default_to_a_humanized_label |
| legacy env key appears as its own account ONLY until a stored account holds the same value | ts_account_policy_legacy_env_key_appears_as_its_own_account_only_until_a_stored_account_holds_the_same_value |
| persisted activeId wins; a stale activeId falls back to omp precedence (unparked oauth first) | ts_account_policy_persisted_activeid_wins_a_stale_activeid_falls_back_to_omp_precedence_unparked_oauth_first |
| keys are last4-masked, never the value | ts_account_policy_keys_are_last4_masked_never_the_value |
| validAccountName trims, collapses whitespace, and refuses markup or novels | ts_account_policy_validaccountname_trims_collapses_whitespace_and_refuses_markup_or_novels |
| activate parks the others, unparks the target, and NEVER touches omp-disabled rows or other providers | ts_account_policy_activate_parks_the_others_unparks_the_target_and_never_touches_omp_disabled_rows_or_other_providers (ignored) |
| parkAllOauth silences every active row so an env key wins omp's precedence; disconnect removes ONE identity | ts_account_policy_parkalloauth_silences_every_active_row_so_an_env_key_wins_omp_s_precedence_disconnect_removes_one_identity (ignored) |
| missing vault fails closed: empty lists, zero-change results, never a throw | ts_account_policy_missing_vault_fails_closed_empty_lists_zero_change_results_never_a_throw (ignored) |
| offers the OTHER subscription account before a key account, and names the one that hit the limit | ts_account_policy_offers_the_other_subscription_account_before_a_key_account_and_names_the_one_that_hit_the_limit |
| falls back to a key account (metered) when no other subscription account exists | ts_account_policy_falls_back_to_a_key_account_metered_when_no_other_subscription_account_exists |
| offers nothing when the provider holds only the account that hit the limit | ts_account_policy_offers_nothing_when_the_provider_holds_only_the_account_that_hit_the_limit |
| the account on record as active wins, even when it is the older login | ts_account_policy_the_account_on_record_as_active_wins_even_when_it_is_the_older_login |
| no account on record, a key account on record, or one that is gone: the newest login wins | ts_account_policy_no_account_on_record_a_key_account_on_record_or_one_that_is_gone_the_newest_login_wins |
| the legacy no-identity row is an identity of its own | ts_account_policy_the_legacy_no_identity_row_is_an_identity_of_its_own |
| one active identity (even over several rows) or none needs nothing | ts_account_policy_one_active_identity_even_over_several_rows_or_none_needs_nothing |
| TS test | Rust test |
| an explicit deny optionId -> 'denied by you' (your decision) | ts_gate_audit_an_explicit_deny_optionid_denied_by_you_your_decision |
| no optionId (turn ended / disconnected while pending) -> fail-closed, NOT you | ts_gate_audit_no_optionid_turn_ended_disconnected_while_pending_fail_closed_not_you |
| a timeout -> fail-closed (no response), NOT you, even if an optionId were present | ts_gate_audit_a_timeout_fail_closed_no_response_not_you_even_if_an_optionid_were_present |

## gate_audit

| TS test | Rust test |
| one account per OAuth identity; an active row beats a parked sibling of the same identity | ts_account_policy_one_account_per_oauth_identity_an_active_row_beats_a_parked_sibling_of_the_same_identity |
| stored oauth record contributes ONLY a rename; identities default to a humanized label | ts_account_policy_stored_oauth_record_contributes_only_a_rename_identities_default_to_a_humanized_label |
| legacy env key appears as its own account ONLY until a stored account holds the same value | ts_account_policy_legacy_env_key_appears_as_its_own_account_only_until_a_stored_account_holds_the_same_value |
| persisted activeId wins; a stale activeId falls back to omp precedence (unparked oauth first) | ts_account_policy_persisted_activeid_wins_a_stale_activeid_falls_back_to_omp_precedence_unparked_oauth_first |
| keys are last4-masked, never the value | ts_account_policy_keys_are_last4_masked_never_the_value |
| validAccountName trims, collapses whitespace, and refuses markup or novels | ts_account_policy_validaccountname_trims_collapses_whitespace_and_refuses_markup_or_novels |
| activate parks the others, unparks the target, and NEVER touches omp-disabled rows or other providers | ts_account_policy_activate_parks_the_others_unparks_the_target_and_never_touches_omp_disabled_rows_or_other_providers (ignored) |
| parkAllOauth silences every active row so an env key wins omp's precedence; disconnect removes ONE identity | ts_account_policy_parkalloauth_silences_every_active_row_so_an_env_key_wins_omp_s_precedence_disconnect_removes_one_identity (ignored) |
| missing vault fails closed: empty lists, zero-change results, never a throw | ts_account_policy_missing_vault_fails_closed_empty_lists_zero_change_results_never_a_throw (ignored) |
| offers the OTHER subscription account before a key account, and names the one that hit the limit | ts_account_policy_offers_the_other_subscription_account_before_a_key_account_and_names_the_one_that_hit_the_limit |
| falls back to a key account (metered) when no other subscription account exists | ts_account_policy_falls_back_to_a_key_account_metered_when_no_other_subscription_account_exists |
| offers nothing when the provider holds only the account that hit the limit | ts_account_policy_offers_nothing_when_the_provider_holds_only_the_account_that_hit_the_limit |
| the account on record as active wins, even when it is the older login | ts_account_policy_the_account_on_record_as_active_wins_even_when_it_is_the_older_login |
| no account on record, a key account on record, or one that is gone: the newest login wins | ts_account_policy_no_account_on_record_a_key_account_on_record_or_one_that_is_gone_the_newest_login_wins |
| the legacy no-identity row is an identity of its own | ts_account_policy_the_legacy_no_identity_row_is_an_identity_of_its_own |
| one active identity (even over several rows) or none needs nothing | ts_account_policy_one_active_identity_even_over_several_rows_or_none_needs_nothing |
| TS test | Rust test |
| an explicit deny optionId -> 'denied by you' (your decision) | ts_gate_audit_an_explicit_deny_optionid_denied_by_you_your_decision |
| no optionId (turn ended / disconnected while pending) -> fail-closed, NOT you | ts_gate_audit_no_optionid_turn_ended_disconnected_while_pending_fail_closed_not_you |
| a timeout -> fail-closed (no response), NOT you, even if an optionId were present | ts_gate_audit_a_timeout_fail_closed_no_response_not_you_even_if_an_optionid_were_present |

## incident_report

| TS test | Rust test |
| redact burns credentials, e-mail, long hex and the home folder, in every path spelling | ts_incident_report_redact_burns_credentials_e_mail_long_hex_and_the_home_folder_in_every_path_spelling |
| the public issue body carries the summary but never log text; the local report carries both | ts_incident_report_the_public_issue_body_carries_the_summary_but_never_log_text_the_local_report_carries_both |
| log tails are clipped to the newest text | ts_incident_report_log_tails_are_clipped_to_the_newest_text |
| an incident is written redacted, listed unseen, then settled under the same id | ts_incident_report_an_incident_is_written_redacted_listed_unseen_then_settled_under_the_same_id |
| the home folder is used for redaction and never written to disk | ts_incident_report_the_home_folder_is_used_for_redaction_and_never_written_to_disk |
| AskSage developer diagnostics never reach a report or the disk, whole or split | ts_incident_report_asksage_developer_diagnostics_never_reach_a_report_or_the_disk_whole_or_split |
| a record edited on disk cannot change the public issue, the report, or the report path | ts_incident_report_a_record_edited_on_disk_cannot_change_the_public_issue_the_report_or_the_report_path |
| incidents are kept only under a data root outside the agent-writable ~/.omp | ts_incident_report_incidents_are_kept_only_under_a_data_root_outside_the_agent_writable_omp |
| ids from the window cannot address files outside the incident folder | ts_incident_report_ids_from_the_window_cannot_address_files_outside_the_incident_folder |
| only the newest incidents are kept | ts_incident_report_only_the_newest_incidents_are_kept |

## judgment_policy

| TS test | Rust test |
| lock off: the stored choice passes through unclamped | ts_judgment_policy_lock_off_the_stored_choice_passes_through_unclamped |
| lock on: a judge-using choice is pinned to llm; ... | ts_judgment_policy_lock_on_a_judge_using_choice_is_pinned_to_llm_the_stored_choice_survives |
| lock on with llm already chosen is locked but not clamped ... | ts_judgment_policy_lock_on_with_llm_already_chosen_is_locked_but_not_clamped |
| none sends nothing anywhere, so lockdown keeps it (P-JEV.5) | ts_judgment_policy_none_sends_nothing_anywhere_so_lockdown_keeps_it |
| an unknown or absent stored value is the default, none ... | ts_judgment_policy_an_unknown_or_absent_stored_value_is_the_default_none |
| none is no judge model at all, whatever is configured | ts_judgment_policy_none_is_no_judge_model_at_all_whatever_is_configured |
| llm: local providers first, then the chat model, never Jev | ts_judgment_policy_llm_local_providers_first_then_the_chat_model_never_jev |
| typesafe: Jev first, then the same; auto: Jev only with a saved key | ts_judgment_policy_typesafe_jev_first_then_the_same_auto_jev_only_with_a_saved_key |
| a chat model that is itself a local provider model appears once; ... | ts_judgment_policy_a_chat_model_that_is_itself_a_local_provider_model_appears_once |
| writes the judge ROLE and its fallback chain, never the legacy ... key | ts_judgment_policy_writes_the_judge_role_and_its_fallback_chain_never_the_legacy_key |
| an empty chain pins the role to a selector nothing matches ... | ts_judgment_policy_an_empty_chain_pins_the_role_to_a_selector_nothing_matches |
| writeJudgmentOverlay replaces the file wholesale on every spawn | ts_judgment_policy_write_judgment_overlay_replaces_the_file_wholesale_on_every_spawn |

## lockdown_route

| TS test | Rust test |
| only_enabled_and_enclave_attested_providers_count_a_garbled_attestation_never_does (see desktop/lockdown_route.test.ts) | ts_lockdown_route_only_enabled_and_enclave_attested_providers_count_a_garbled_attestation_never_does |
| under_the_org_managed_lock_a_user_attestation_never_widens_it_no_enclave_providers_no_enclave_hosts (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_a_user_attestation_never_widens_it_no_enclave_providers_no_enclave_hosts |
| asksage_gov_route_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_asksage_gov_route_allowed |
| asksage_rag_route_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_asksage_rag_route_allowed |
| enabled_enclave_local_provider_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_enabled_enclave_local_provider_allowed |
| non_enclave_local_provider_loopback_ollama_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_non_enclave_local_provider_loopback_ollama_refused |
| disabled_enclave_provider_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_disabled_enclave_provider_refused |
| direct_cloud_anthropic_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_direct_cloud_anthropic_refused |
| direct_cloud_openai_codex_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_direct_cloud_openai_codex_refused |
| local_id_that_merely_contains_asksage_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_local_id_that_merely_contains_asksage_refused |
| bare_id_with_no_provider_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_bare_id_with_no_provider_refused |
| empty_refused (see desktop/lockdown_route.test.ts) | ts_lockdown_route_empty_refused |
| with_no_enclave_providers_declared_only_asksage_passes (see desktop/lockdown_route.test.ts) | ts_lockdown_route_with_no_enclave_providers_declared_only_asksage_passes |
| turning_lockdown_off_is_always_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_turning_lockdown_off_is_always_allowed |
| on_with_asksage_configured_is_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_asksage_configured_is_allowed |
| on_with_no_asksage_but_an_enabled_enclave_provider_is_allowed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_no_asksage_but_an_enabled_enclave_provider_is_allowed |
| on_with_neither_only_a_plain_local_box_or_a_disabled_enclave_box_is_refused_naming_both_options (see desktop/lockdown_route.test.ts) | ts_lockdown_route_on_with_neither_only_a_plain_local_box_or_a_disabled_enclave_box_is_refused_naming_both_options |
| under_the_org_managed_lock_an_enclave_provider_does_not_satisfy_the_guard_only_asksage_does (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_an_enclave_provider_does_not_satisfy_the_guard_only_asksage_does |
| lock_off_every_engine_passes_cloud_included (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_off_every_engine_passes_cloud_included |
| lock_on_elevenlabs_tts_openai_tts_and_elevenlabs_stt_are_refused_with_a_specific_reason (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_elevenlabs_tts_openai_tts_and_elevenlabs_stt_are_refused_with_a_specific_reason |
| lock_on_elevenlabs_music_is_refused_and_names_the_prompt_lock_off_it_passes_kg7 (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_elevenlabs_music_is_refused_and_names_the_prompt_lock_off_it_passes_kg7 |
| lock_on_loopback_whisper_kokoro_and_an_enclave_host_dots_tts_still_work (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_loopback_whisper_kokoro_and_an_enclave_host_dots_tts_still_work |
| lock_on_whistle_runs_in_process_with_no_url_at_all_so_it_is_allowed_by_construction_adr_0432 (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_whistle_runs_in_process_with_no_url_at_all_so_it_is_allowed_by_construction_adr_0432 |
| lock_on_a_local_engine_pointed_at_a_public_host_or_an_unknown_engine_is_refused_fail_closed (see desktop/lockdown_route.test.ts) | ts_lockdown_route_lock_on_a_local_engine_pointed_at_a_public_host_or_an_unknown_engine_is_refused_fail_closed |
| under_the_org_managed_lock_only_loopback_is_exempt_the_enclave_host_is_not (see desktop/lockdown_route.test.ts) | ts_lockdown_route_under_the_org_managed_lock_only_loopback_is_exempt_the_enclave_host_is_not |
| loopback_and_enabled_enclave_hosts_are_not_public_egress (see desktop/lockdown_route.test.ts) | ts_lockdown_route_loopback_and_enabled_enclave_hosts_are_not_public_egress |
| public_hosts_a_disabled_enclave_host_a_non_enclave_lan_host_and_non_url_targets_stay_blocked (see desktop/lockdown_route.test.ts) | ts_lockdown_route_public_hosts_a_disabled_enclave_host_a_non_enclave_lan_host_and_non_url_targets_stay_blocked |
| google_ai_ultra_models_are_neither_asksage_routed_nor_enclave_served (see desktop/lockdown_route.test.ts) | ts_lockdown_route_google_ai_ultra_models_are_neither_asksage_routed_nor_enclave_served |

## network_whitelist

| TS test | Rust test |
| missing / partial / non-bool posture defaults to both ON (pre-checked) | ts_network_whitelist_missing_partial_non_bool_posture_defaults_to_both_on_pre_checked |
| a posture-less store loads with the permissive default (upgrade path) | ts_network_whitelist_a_posture_less_store_loads_with_the_permissive_default_upgrade_path |
| setPosture patches + preserves entries | ts_network_whitelist_setposture_patches_preserves_entries |
| pulls the host from a URL, a bare host, and a scheme-less URL; strips port + case | ts_network_whitelist_pulls_the_host_from_a_url_a_bare_host_and_a_scheme_less_url_strips_port_case |
| empty / junk -> null | ts_network_whitelist_empty_junk_null |
| exact match only itself | ts_network_whitelist_exact_match_only_itself |
| wildcard matches the base and any subdomain | ts_network_whitelist_wildcard_matches_the_base_and_any_subdomain |
| TLD-level wildcard (*.com) matches any .com host but not a look-alike | ts_network_whitelist_tld_level_wildcard_com_matches_any_com_host_but_not_a_look_alike |
| case-insensitive; leading dot tolerated; empty guards | ts_network_whitelist_case_insensitive_leading_dot_tolerated_empty_guards |
| valid + invalid dotted quads | ts_network_whitelist_valid_invalid_dotted_quads |
| single-IP match | ts_network_whitelist_single_ip_match |
| CIDR membership | ts_network_whitelist_cidr_membership |
| malformed CIDR / non-ip host -> false (fail-closed) | ts_network_whitelist_malformed_cidr_non_ip_host_false_fail_closed |
| an always-scoped domain wildcard grants an otherwise-unknown host, in any context | ts_network_whitelist_an_always_scoped_domain_wildcard_grants_an_otherwise_unknown_host_in_any_context |
| an always-scoped IP CIDR grants a literal-IP host | ts_network_whitelist_an_always_scoped_ip_cidr_grants_a_literal_ip_host |
| a project-scoped entry grants ONLY within its own workspace (path normalized) | ts_network_whitelist_a_project_scoped_entry_grants_only_within_its_own_workspace_path_normalized |
| a loop-scoped entry grants ONLY inside a goal loop | ts_network_whitelist_a_loop_scoped_entry_grants_only_inside_a_goal_loop |
| no match / empty store / null store -> none (fail-closed) | ts_network_whitelist_no_match_empty_store_null_store_none_fail_closed |
| a malformed entry is skipped, never granted | ts_network_whitelist_a_malformed_entry_is_skipped_never_granted |
| null/undefined budget is unlimited; otherwise used < budget | ts_network_whitelist_null_undefined_budget_is_unlimited_otherwise_used_budget |
| normProject trims trailing separators + lowercases | ts_network_whitelist_normproject_trims_trailing_separators_lowercases |
| sanitize drops entries missing id or pattern and normalizes enums | ts_network_whitelist_sanitize_drops_entries_missing_id_or_pattern_and_normalizes_enums |
| sanitize keeps a valid auth ref but drops a secret-less / bad-kind one | ts_network_whitelist_sanitize_keeps_a_valid_auth_ref_but_drops_a_secret_less_bad_kind_one |
| sanitize NEVER stores a raw secret field even if present in input | ts_network_whitelist_sanitize_never_stores_a_raw_secret_field_even_if_present_in_input |
| upsert replaces by id; remove deletes by id (both pure) | ts_network_whitelist_upsert_replaces_by_id_remove_deletes_by_id_both_pure |

## sandbox_control

| TS test | Rust test |
| the_switch_exists_only_on_windows_with_the_helper_bundled | ts_sandbox_control_the_switch_exists_only_on_windows_with_the_helper_bundled |
| managed_require_isolation_wins_over_the_user_s_off_in_the_view_and_at_spawn | ts_sandbox_control_managed_require_isolation_wins_over_the_user_s_off_in_the_view_and_at_spawn |
| off_never_needs_admin_policy_refuses_it_with_a_sentence_the_panel_can_show | ts_sandbox_control_off_never_needs_admin_policy_refuses_it_with_a_sentence_the_panel_can_show |
| on_registers_the_loopback_exemption_first_only_when_it_is_missing | ts_sandbox_control_on_registers_the_loopback_exemption_first_only_when_it_is_missing |
| remove_from_windows_only_once_the_user_turned_it_off_never_against_policy | ts_sandbox_control_remove_from_windows_only_once_the_user_turned_it_off_never_against_policy |
| refusegrantpath_allows_a_normal_folder_and_refuses_the_too_broad_or_pointless_picks | ts_sandbox_control_refusegrantpath_allows_a_normal_folder_and_refuses_the_too_broad_or_pointless_picks |
| refusegrantpath_refuses_the_data_root_a_folder_holding_it_and_a_folder_inside_it_a_sibling_is_fine | ts_sandbox_control_refusegrantpath_refuses_the_data_root_a_folder_holding_it_and_a_folder_inside_it_a_sibling_is_fine |
| a_contained_start_is_refused_when_its_workspace_or_another_granted_folder_would_reach_the_data_root | ts_sandbox_control_a_contained_start_is_refused_when_its_workspace_or_another_granted_folder_would_reach_the_data_root |
| runtimefolderview_lists_the_workspace_the_agent_s_state_and_the_runtime_without_the_temp_dir | ts_sandbox_control_runtimefolderview_lists_the_workspace_the_agent_s_state_and_the_runtime_without_the_temp_dir |
| allowuseroff_false_locks_the_switch_like_require_isolation_off_is_refused_and_not_honored | ts_sandbox_control_allowuseroff_false_locks_the_switch_like_require_isolation_off_is_refused_and_not_honored |
| lockuserfolders_refuses_user_folder_adds_unlocked_and_available_allows_them | ts_sandbox_control_lockuserfolders_refuses_user_folder_adds_unlocked_and_available_allows_them |
| expandpolicypath_expands_var_case_insensitively_and_and_refuses_an_unset_variable | ts_sandbox_control_expandpolicypath_expands_var_case_insensitively_and_and_refuses_an_unset_variable |
| policyfolderplan_bounded_like_user_picks_missing_folders_skipped_rw_wins_over_rx_every_skip_explained | ts_sandbox_control_policyfolderplan_bounded_like_user_picks_missing_folders_skipped_rw_wins_over_rx_every_skip_explained |
| runtimefolderview_labels_the_policy_folders_as_your_organization_s | ts_sandbox_control_runtimefolderview_labels_the_policy_folders_as_your_organization_s |

## incident_store

No TS tests. 16 characterization tests: tests/char_incident_store.rs (char_incident_store_*).
