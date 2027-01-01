# lucid-session porting notes

Base: `desktop/*.ts` at repo HEAD 83896e85. Dependencies: `serde_json` (preserve_order) for JSON parsing and printing (no std equivalent); `lucid-base` for `HEALTH_PROBE_NOTE` (interject_store). No async runtime: nothing here is inherently async I/O.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/ailoc_log.ts` | `b11cb1ad62c2cdc53bcc9372d196fa08728f54a2` | `4eebb16fc6` |
| `desktop/ailoc_read.ts` | `d753c0fd68012040583462f3810c88765089cf12` | `4eebb16fc6` |
| `desktop/chat_bg.ts` | `3317c9d23c48cf9245fb0d50496ba176b75886cb` | `4eebb16fc6` |
| `desktop/chat_gate.ts` | `16e2560a61afd4d59d9cde07b52cf3a49255f293` | `4eebb16fc6` |
| `desktop/chat_stream.ts` | `06ee6be22598113b9c86b70c0c59c024626614dd` | `4eebb16fc6` |
| `desktop/preamble.ts` | `f79a2e0c3592753261978371dc34a9d939130e5f` | `4eebb16fc6` |
| `desktop/session_owner.ts` | `a8463b08b85822f27e6b4e71fed791448187e963` | `4eebb16fc6` |
| `desktop/session_steps.ts` | `d1ce14b18dae31237268561b9a6064433b889d2b` | `4eebb16fc6` |
| `desktop/subagent_activity.ts` | `06fe0de8c6088ac5eb987e6fd6dce89327c74f79` | `4eebb16fc6` |
| `desktop/tool_code.ts` | `0ed45a58811afa0c758bdbcfca6a568894e6245d` | `4eebb16fc6` |
| `desktop/tool_failure.ts` | `0e3497f7346b904718c00cebf831c5b39f24e940` | `4eebb16fc6` |
| `desktop/tool_input.ts` | `9f84ce8f70411e2f67cad4b7cb5506a0e6c7b5a9` | `4eebb16fc6` |
| `desktop/turn_pending.ts` | `31120f5d150d6c8eb17d1dd9ddab745995565bb1` | `4eebb16fc6` |
| `desktop/turn_recovery.ts` | `6fa7486e5c778f5bd0aa66c22f60716aefc5d4e6` | `4eebb16fc6` |

## Modules (TS source, sha1 prefix)

| Module | TS | sha1 |
|---|---|---|
| ailoc_read | desktop/ailoc_read.ts | 4b28c9b1c7d6 |
| chat_bg | desktop/chat_bg.ts | 06e6cdaef9bc |
| chat_gate | desktop/chat_gate.ts | 07814cbbbcab |
| chat_stream | desktop/chat_stream.ts | e536e30f01f7 |
| preamble | desktop/preamble.ts | 4cff166a42fc |
| session_owner | desktop/session_owner.ts | 78db45df9862 |
| session_steps | desktop/session_steps.ts | bae2c7290780 |
| subagent_activity | desktop/subagent_activity.ts | 90f2d954a0a2 |
| tool_code | desktop/tool_code.ts | 5fdf5e5b0537 |
| tool_failure | desktop/tool_failure.ts | 2969f81dff97 |
| tool_input | desktop/tool_input.ts | 058f8239e101 |
| turn_pending | desktop/turn_pending.ts | 7a57563fd3a3 |
| turn_recovery | desktop/turn_recovery.ts | 3c96082dba46 |
| ailoc_log | desktop/ailoc_log.ts | aec58feb51fc |
| interject_store | desktop/interject_store.ts | 04722612877e |

Test mapping: each `desktop/<m>.test.ts` maps to `tests/ts_<m>.rs` (Test's table lives with the tests).

`src/util.rs` holds JS-compatible helpers (UTF-16 caps, `\s` trim, `Number()`/`String()` of JSON values).

## Behavior notes

- Caps count UTF-16 units like JS `slice`. A cap landing inside a surrogate pair drops the whole pair (JS leaves a lone surrogate). Counters still count the dropped unit.
- Numbers: JS `number` is `f64`. `util::js_string` formats numbers like JS (`1.0` -> `1`, `1e21` -> `1e+21`) via `util::js_num`; session_steps writes its JSON by hand for the same reason. ailoc_log builds its line from a `serde_json` map (not hand-written). chat_bg writes its file by hand so opacity `1` stays `1`, not `1.0`.
- Home dir: `ailoc_log_path`, `chat_bg_dir` and the session_steps dir return `None` when `HOME` (then `USERPROFILE`) is unset or empty, where TS `os.homedir()` falls back to the passwd entry. Readers return empty/default, writers skip (chat_bg returns `ok: false`); nothing writes to a relative path.
- ailoc_read and chat_bg decode the file lossily (U+FFFD), like Node `readFileSync(utf8)`, so a torn multibyte last line costs one line, not the ledger.
- Time types: `turn_recovery` keeps `u64` and `turn_pending` keeps `f64` for `Date.now()` values; not unified (would touch the public types the unedited tests build against).
- tool_code: `op` is compared strictly (`=== "create"`), so a non-string `op` never matches. The TS default `cap` arguments (`pendingSnapshot`, `toolInput`, `toolCode`) are dropped: callers pass the cap.
- tool_input: fallback key order follows `serde_json` insertion order, where `JSON.stringify` puts integer-like keys first. `CODE_KEYS` is a plain object in TS, so prototype names (`constructor`, `__proto__`) are stripped there; Rust keeps them. `js_number([null])` is NaN here, `0` in JS.
- subagent transcripts and results are read whole, then tail-cut (as TS `readFileSync`); no seek-based tail read.
- chat_gate: `when_idle` blocks a thread (Condvar) instead of returning a Promise.
- chat_stream: only framing, heartbeat rule and failure path. Bun `Response`, `AbortSignal` and timers are not ported; the caller drives `tick` every `HEARTBEAT_CHECK_MS`.
- turn_recovery: no `AbortSignal`, no `ended` promise; `detach` is the abort path. `attach` adds the observer after replaying (a closure cannot re-enter the turn). `snowflake_next` is a process-local time-ordered 16-digit hex id, not omp's Snowflake format (`@oh-my-pi/pi-utils` has no Rust equivalent).
- turn_pending: `pending_snapshot` uses a stable insertion sort (NaN-safe). Non-object `u` reads as `{}`.
- subagent_activity: `Date.parse` handles ISO forms only (date-time without offset, lowercase `t`/`z` and non-ISO formats give 0). Runs sort byte-wise, not `localeCompare`. `parse_subagent_transcript` (API.md) is for the tests; the library itself calls only `try_parse_subagent_transcript`, so `list_subagent_runs` skips a run it cannot read. Paths join with `/`, no `..` normalization.
- session_steps: process-global state in a Mutex; `HOME` then `USERPROFILE` for the home dir.
- tool_input: BigInt and cyclic input cannot exist in `serde_json::Value`; those TS cases are not portable. Integer-valued floats (`1.0`) print as the input text, not as JS would.
- interject_store: the module-global queues are an owned `InterjectStore` (thread-safe; the HTTP layer holds one), so `__resetInterjects` is a new store. `awaitPeerReply(t, from, ms)` is `await_peer_reply(t, from).wait(timeout)`: registration is immediate, the wait blocks a thread (no async runtime here), and dropping the `PeerReply` cancels it; a note it holds and never handed out goes back to the peer queue in send order, past the cap if need be (the TS has no cancel). `{ok, code, reason}` is `Result<(), InterjectRefusal>` (`code()`, `Display`) and `Result<(), PeerRefusal>`. `PeerNote`, `InterjectStore` and `PeerReply` never print note text in `Debug`. A lone surrogate cannot exist in `&str`. `HEALTH_PROBE_NOTE` comes from `lucid_base::health_watch`.
- serde_json rejects a few things `JSON.parse` accepts (lone-surrogate escapes, numbers beyond f64, nesting over 128): such lines count as corrupt.

## Kept on purpose

- Every quirk of the TS, including `chat_bg` treating a JSON `null` file as default and ailoc `Number()` coercions (exceptions: see Behavior notes).

## Not ported

- chat_stream: `Response`/`ReadableStream`/`AbortController` plumbing (Bun runtime).
- turn_recovery: `AbortSignal` wiring, `ended` promise.

## Test mapping (TS test name to Rust test name)

TS runs: `bun test desktop/<file>.test.ts` on the base passes (108 tests, 11 files). Rust names are `ts_<file>_<title>`, in `tests/ts_<file>.rs` (`tests/ts_ailoc.rs` for ailoc_log and the ailoc_read characterization). Tests with no `ts_` prefix are extra characterization or edge cases. `ailoc_read` and `chat_bg` have no TS tests: `tests/ts_ailoc.rs` (read cases), `tests/char_chat_bg.rs`, `tests/char_round2.rs`. `tool_code` is exercised by `desktop/ailoc_capture.test.ts:49-60` and `tests/char_tool_code.rs`.

### chat_gate

| TS test | Rust test |
|---|---|
| idle gate: whenIdle() resolves immediately | `ts_chat_gate_idle_gate_when_idle_resolves_immediately` |
| active gate: whenIdle() pends until the chat turn ends | `ts_chat_gate_active_gate_when_idle_pends_until_the_chat_turn_ends` |
| end() releases ALL queued waiters (several pending extractions) | `ts_chat_gate_end_releases_all_queued_waiters` |
| end() when already idle is a harmless no-op | `ts_chat_gate_end_when_already_idle_is_a_harmless_no_op` |
| chat preempts a back-to-back extraction loop | `ts_chat_gate_chat_preempts_a_back_to_back_extraction_loop` |

### chat_stream

| TS test | Rust test |
|---|---|
| installs the observer synchronously and preserves two-argument callers | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |
| %s detaches immediately while execution still awaits work | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |
| disconnecting one of two viewers leaves the other attached to the authoritative answer | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |
| an already-aborted request still starts execution with a detached observer | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |
| callback %s emits an explicit error and done before clean EOF | `ts_chat_stream_callback_failure_emits_an_explicit_error_and_done` |
| callback rejection after cancellation is handled without reopening the stream | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |
| normal completion closes the connection signal and removes its request listener | `ts_chat_stream_normal_completion_closes_and_later_emits_are_dropped` |
| a quiet live connection sends a real heartbeat and can still be canceled | `ts_chat_stream_a_quiet_live_connection_sends_a_heartbeat` |
| real HTTP %s disconnects only the subscriber | not ported (Bun Response/AbortSignal/Bun.serve; see Not ported) |

### preamble

| TS test | Rust test |
|---|---|
| empty state -> empty preamble | `ts_preamble_empty_state_empty_preamble` |
| persona + skill + profile are all included on a turn | `ts_preamble_persona_skill_profile_are_all_included_on_a_turn` |
| persona/skill/profile PERSIST across turns (re-delivered every turn) - issue #54 | `ts_preamble_persona_skill_profile_persist_across_turns_issue_54` |
| cross-session memory recall is delivered exactly once and flips the flag | `ts_preamble_cross_session_memory_recall_is_delivered_exactly_once_and_flips_the_flag` |
| the live profile reflects the latest value each turn (re-read, not cached) | `ts_preamble_the_live_profile_reflects_the_latest_value_each_turn` |
| P-VOICE.5: the spoken-reply block is STANDING while conversation mode is on, and vanishes with it | `ts_preamble_p_voice_5_the_spoken_reply_block_is_standing_and_vanishes_with_the_mode` |
| P-DESIGN.1: DESIGN.md invariants are STANDING guidance, re-delivered every turn | `ts_preamble_p_design_1_design_md_invariants_are_standing_guidance` |

### session_owner

| TS test | Rust test |
|---|---|
| a live spoke outranks Main for the same id | `ts_session_owner_a_live_spoke_outranks_main_for_the_same_id` |
| a stopped or crashed spoke no longer holds its session; Main or nobody does | `ts_session_owner_a_stopped_or_crashed_spoke_no_longer_holds_its_session` |
| a lane with no session yet holds nothing | `ts_session_owner_a_lane_with_no_session_yet_holds_nothing` |
| stamps only live rows and keeps the rest byte-identical | `ts_session_owner_with_live_state_stamps_only_live_rows` |

### session_steps

| TS test | Rust test |
|---|---|
| empty / blank / corrupt lines → no groups, never a throw | `ts_session_steps_fold_empty_blank_corrupt_lines_no_groups_never_a_throw` |
| groups by turn, sorted ascending, empty turns dropped | `ts_session_steps_fold_groups_by_turn_sorted_ascending_empty_turns_dropped` |
| invalid turns (0 / negative / NaN / missing) are skipped, never misattached | `ts_session_steps_fold_invalid_turns_are_skipped_never_misattached` |
| thinking caps per turn and flags truncation | `ts_session_steps_fold_thinking_caps_per_turn_and_flags_truncation` |
| tool+fail records cap per turn at STEP_CAP | `ts_session_steps_fold_tool_and_fail_records_cap_per_turn_at_step_cap` |
| fail rows keep command/detail; blank ones become undefined | `ts_session_steps_fold_fail_rows_keep_command_detail_blank_ones_become_none` |
| record → endTurn → read: thinking + tools + failure land under the right turn | `ts_session_steps_record_end_turn_read_thinking_tools_failure_land_under_the_right_turn` |
| a REAL quarantine (quarantined !== false) is NOT recorded here - it lives in the security ledger | `ts_session_steps_a_real_quarantine_is_not_recorded_here` |
| token and other events are ignored (hot-path early return) | `ts_session_steps_token_and_other_events_are_ignored` |
| turn ordinals survive a GUI restart (reseeded from the sidecar itself) | `ts_session_steps_turn_ordinals_survive_a_gui_restart` |
| syncStepTurns only ever raises - turns run outside the GUI shift the NEXT anchor forward | `ts_session_steps_sync_step_turns_only_ever_raises` |
| events before any known turn are dropped, never misattached | `ts_session_steps_events_before_any_known_turn_are_dropped` |
| blank / hostile session ids can't write outside the steps dir | `ts_session_steps_blank_or_hostile_session_ids_cannot_write_outside_the_steps_dir` |
| deleteSteps removes the sidecar with its session | `ts_session_steps_delete_steps_removes_the_sidecar_with_its_session` |

### subagent_activity

| TS test | Rust test |
|---|---|
| mirrors omp's rule and rejects non-jsonl | `ts_subagent_activity_artifacts_dir_mirrors_omps_rule_and_rejects_non_jsonl` |
| assignment stripped of the executor preamble; model, steps and tool count extracted | `ts_subagent_activity_parse_assignment_model_steps_and_tool_count` |
| keeps only the LAST maxSteps steps but counts every tool | `ts_subagent_activity_keeps_only_the_last_max_steps_but_counts_every_tool` |
| corrupt lines contribute nothing and never throw | `ts_subagent_activity_corrupt_lines_contribute_nothing_and_never_throw` |
| a tool step reads the agent's intent (omp's current `i`, and the older `_i`) before its path | `ts_subagent_activity_a_tool_step_reads_the_agents_intent_before_its_path` |
| a scout's structured yield ({ data: {...} }) is still the run's last step | `ts_subagent_activity_a_structured_yield_is_still_the_runs_last_step` |
| degenerate model output is named, not quoted (the AosGapMap '!!!!' row) | `ts_subagent_activity_degenerate_model_output_is_named_not_quoted` |
| empty transcript → empty view | `ts_subagent_activity_empty_transcript_empty_view` |
| lists runs with done-detection via the sibling .md | `ts_subagent_activity_lists_runs_with_done_detection_via_the_sibling_md` |
| no artifacts dir → [] (a session that never delegated is not an error) | `ts_subagent_activity_no_artifacts_dir_is_empty` |
| an unreadable transcript skips that run, never the list | `ts_subagent_activity_an_unreadable_transcript_skips_that_run_never_the_list` |
| big transcripts are tail-read (assignment may be lost, steps survive) | `ts_subagent_activity_big_transcripts_are_tail_read` |
| P-PROGRESS.2: a run starts at its session header, even when the tail cut drops the head; it ends at its .md | `ts_subagent_activity_p_progress_2_a_run_starts_at_its_session_header_and_ends_at_its_md` |

### tool_failure

| TS test | Rust test |
|---|---|
| "failed" status reports the tool RAN and errored | `ts_tool_failure_failed_status_reports_the_tool_ran_and_errored` |
| "rejected" status reports the tool DID NOT run (no "rejected"/"denied" wording) | `ts_tool_failure_rejected_status_reports_the_tool_did_not_run` |
| an unknown/absent status is treated as did-not-run (fail-safe wording) | `ts_tool_failure_an_unknown_or_absent_status_is_treated_as_did_not_run` |
| content[] with direct text | `ts_tool_failure_message_content_with_direct_text` |
| content[] with nested content.text (ACP ToolCallContent) | `ts_tool_failure_message_content_with_nested_content_text` |
| rawOutput string and rawOutput.error | `ts_tool_failure_message_raw_output_string_and_raw_output_error` |
| top-level message/error fields | `ts_tool_failure_message_top_level_message_and_error_fields` |
| whitespace is collapsed and the message is length-capped at 160 | `ts_tool_failure_message_whitespace_is_collapsed_and_capped_at_160` |
| nothing to show → empty string (caller falls back to the bare label) | `ts_tool_failure_message_nothing_to_show_is_empty` |
| rawInput.command wins over the title | `ts_tool_failure_command_raw_input_command_wins_over_the_title` |
| falls back through the exec key set (cmd/script/code/source/input) | `ts_tool_failure_command_falls_back_through_the_exec_key_set` |
| omp\ | `ts_tool_failure_command_omp_dollar_title_is_used_bare` |
| a non-exec title or nothing command-like → empty string | `ts_tool_failure_command_a_non_exec_title_or_nothing_is_empty` |
| length-capped at 400 | `ts_tool_failure_command_length_capped_at_400` |
| preserves line structure (CRLF normalized, trailing space trimmed) | `ts_tool_failure_detail_preserves_line_structure` |
| joins multiple sources on newlines instead of flattening | `ts_tool_failure_detail_joins_multiple_sources_on_newlines` |
| caps at 2000 and returns empty when nothing was attached | `ts_tool_failure_detail_caps_at_2000_and_returns_empty_when_nothing_attached` |
| a failed tool with a message | `ts_tool_failure_reason_a_failed_tool_with_a_message` |
| a did-not-run tool with an omp message (e.g. unavailable) | `ts_tool_failure_reason_a_did_not_run_tool_with_an_omp_message` |

### tool_input

| TS test | Rust test |
|---|---|
| a shell line reads as itself, a search carries its scope | `ts_tool_input_a_shell_line_reads_as_itself_a_search_carries_its_scope` |
| code-bearing keys are stripped and an all-code call shows nothing | `ts_tool_input_code_bearing_keys_are_stripped_and_an_all_code_call_shows_nothing` |
| a string input is trimmed and capped; a bigint serializes; a cycle is silently not shown | `ts_tool_input_a_string_input_is_trimmed_and_capped` (trim, cap), `ts_tool_input_a_large_integer_serializes_as_a_number` (numeric stand-in for bigint); the cycle case is not portable |
| toolIntent: is the agent's `i` phrase, trimmed and bounded, or nothing | `ts_tool_input_tool_intent_is_the_agents_i_phrase_trimmed_and_bounded_or_nothing` |

### turn_pending

| TS test | Rust test |
|---|---|
| a task tool_call is labeled as a subagent, with its agents and the batch size | `ts_turn_pending_pending_label_a_task_tool_call_is_labeled_as_a_subagent` |
| a plain tool uses kind + title, deduped and capped | `ts_turn_pending_pending_label_a_plain_tool_uses_kind_and_title_deduped_and_capped` |
| a batch reads each item's own agent (default task), name and task | `ts_turn_pending_parse_task_call_a_batch_reads_each_items_own_agent_name_and_task` |
| the single form is a task call with or without its agent, but a todo op never is | `ts_turn_pending_parse_task_call_the_single_form_and_the_todo_op` |
| open on tool_call, still open on progress, closed on terminal - and only that call | `ts_turn_pending_track_settle_lifecycle` |
| no id, or born-terminal, is never tracked; unknown-id settle is a no-op | `ts_turn_pending_no_id_or_born_terminal_is_never_tracked` |
| longest-running first, elapsed computed, capped | `ts_turn_pending_pending_snapshot_longest_running_first_elapsed_computed_capped` |

### turn_recovery

| TS test | Rust test |
|---|---|
| pre-ack request identity cannot attach to the previous or next execution | `ts_turn_recovery_pre_ack_request_identity_cannot_attach_to_the_previous_or_next_execution` |
| canonical turn identity takes precedence over request correlation | `ts_turn_recovery_canonical_turn_identity_takes_precedence_over_request_correlation` |
| completed turns retain their identity while new executions reject the old expected id | `ts_turn_recovery_completed_turns_retain_their_identity_while_new_executions_reject_the_old_id` |
| reattachment replaces partial delivery with the current full-text snapshot | `ts_turn_recovery_reattachment_replaces_partial_delivery_with_the_current_full_text_snapshot` |
| the Snowflake turn identity remains stable across snapshots and differs for new executions | `ts_turn_recovery_the_turn_identity_remains_stable_and_differs_for_new_executions` |
| reattachment replays only unresolved permissions and keeps the latest update per id | `ts_turn_recovery_reattachment_replays_only_unresolved_permissions_and_keeps_the_latest_per_id` |
| pending tool snapshots consult the live provider only until finish | `ts_turn_recovery_pending_tool_snapshots_consult_the_live_provider_only_until_finish` |
| late attachment receives a terminal snapshot and full answer with no surviving subscription | `ts_turn_recovery_late_attachment_receives_a_terminal_snapshot_and_full_answer` |
| an observer throwing during %s is removed without disrupting another viewer | `ts_turn_recovery_an_observer_throwing_is_removed_without_disrupting_another_viewer` |
| finish settles every attachment once and removes every request abort listener | `ts_turn_recovery_finish_settles_every_attachment_once` |

### ailoc_log

| TS test | Rust test |
|---|---|
| persists explicit successful mutation counts; zero counts append nothing | `ts_ailoc_log_persists_explicit_successful_mutation_counts_zero_counts_append_nothing` |
| an xd:// device call records ZERO lines; a real edit still counts (#483) | `ts_ailoc_log_an_xd_device_call_records_zero_lines_a_real_edit_still_counts` |
| empty logs and blank attribution remain honest | `ts_ailoc_log_empty_logs_and_blank_attribution_remain_honest` |
| invalid counts cannot corrupt dashboard totals | `ts_ailoc_log_invalid_counts_cannot_corrupt_dashboard_totals` |
| roll-up sums counts by model, repo, and identity | `ts_ailoc_log_roll_up_sums_counts_by_model_repo_and_identity` |

### interject_store

`tests/ts_interject_store.rs`; `char_` tests there cover the refusal strings, the `unknown-target` and `idle` states, the UTF-16 cap, `carry_pending_notes`, waiter cancellation and order, and `Debug` redaction. Differential: `interject_store` in `diff/gen.ts`.

| TS test | Rust test |
|---|---|
| peer notes: queue and drain FIFO, separately from operator notes | `ts_interject_store_peer_queue_and_drain_fifo_separately_from_operator_notes` |
| refuses self, empty, over-long, and the ninth note | `ts_interject_store_peer_refuses_self_empty_over_long_and_the_ninth_note` |
| a queued matching note answers a waiter at once and leaves the queue | `ts_interject_store_peer_a_queued_matching_note_answers_a_waiter_at_once` |
| a note arriving while someone waits resolves the wait and is never drained again | `ts_interject_store_peer_a_note_arriving_while_someone_waits_resolves_the_wait` |
| a wait with no note times out to null; a zero timeout on an empty queue is null | `ts_interject_store_peer_a_wait_with_no_note_times_out_to_none` |
| accepts a note and reports it pending | `ts_interject_store_add_accepts_a_note_and_reports_it_pending` |
| trims the note before storing | `ts_interject_store_add_trims_the_note_before_storing` |
| refuses empty and whitespace-only notes | `ts_interject_store_add_refuses_empty_and_whitespace_only_notes` |
| refuses a missing target | `ts_interject_store_add_refuses_a_missing_target` |
| accepts exactly 4000 chars, refuses 4001 (measured after trim) | `ts_interject_store_add_accepts_exactly_4000_refuses_4001_measured_after_trim` |
| caps pending notes at 8 per target and refuses the 9th with a reason | `ts_interject_store_add_caps_pending_notes_at_8_per_target` |
| returns notes FIFO and clears the queue | `ts_interject_store_drain_returns_notes_fifo_and_clears_the_queue` |
| draining frees capacity for new notes | `ts_interject_store_drain_frees_capacity_for_new_notes` |
| per-target isolation: draining one target leaves the others untouched | `ts_interject_store_drain_per_target_isolation` |
| unknown target drains to an empty list | `ts_interject_store_drain_unknown_target_is_empty` |

Not differentially checkable: `chat_gate` (thread blocking), `chat_stream` `Response`/`AbortSignal`, wall-clock `at` stamps and Snowflake ids (compared structurally instead).

## agent_turn (desktop/acp_backend.ts f44679ab67a1b8704c15d43aae2d8a67b910d8e9: parts of `prompt`, the update and request handlers, `askUser`, `askExec`, `resolvePermission`, `cancel`)

Rust: `src/agent_turn/` (`mod.rs` the turn and its clocks, `asked.rs` what omp asks and is told, `question.rs` and `text.rs` what a person sees, `rule.rs` the rule of the chat, `places.rs` the addresses a call names, `browser.rs` what a call of omp's browser does (desktop/browser_permission.ts 23f0092c94ab797d86a9a86ae60e77b0dc15afa5), `own_settings.rs` which calls change LUCID's own settings (harness/omp/own_settings.ts f5facdf7fddaf302b85ec00d28eeb2e15fc044c8, same cases), `inbox.rs`, `event.rs`), `tests/agent_turn.rs`, `tests/tool_rule.rs`, `tests/rules_in_force.rs`. One turn on an omp that already runs and has a session. Nothing calls it yet.

The cases are a table, `diff/agent_turn_cases.json`, which both versions run against the same scripted omp (`harness/mcp/testing/fake_acp_steps.ts`). `bun native/crates/lucid-session/diff/agent_turn.ts` runs the original and records events, messages, answers taken and counts; the Rust test runs the table natively, compares, and fails when a case changed since it was recorded. It needs `bun` on PATH, and unix.

| TS | Rust |
| --- | --- |
| `backend.prompt(text, onEvent)` | blocking `Turns::run(&omp, Prompt, observer) -> TurnEnd`, with the `Omp` of `lucid_models::omp_start`; events on the calling thread, in wire order |
| `ChatEvent` | `TurnEvent`; `to_json` gives the same fields. A question has its parts in `asks` too; its `detail` is `argumentText` of desktop/tool_approval.ts (8eef24d6e94f0228daa468071ce69ce8419af359), except that an argument stands alone only when it is the command or code of a shell, or the call's only one. A call that takes something to a site has the card of a tool, with all of it. Otherwise every argument has its name, on lines of their own. The folder and the variables a call sets follow; a text of several lines is then marked with bars |
| `resolvePermission(id, option)` | `Turns::answer(id, option) -> bool` |
| `cancel()` | `Turns::stop()` |
| `approveCall`, `askEgress` for a page read without the browser | `Turns::decide`, `Turns::ask_site`, `Turns::take_back`: a call omp does not ask about itself |
| `webReadRule` (desktop/web_read_policy.ts 8c0968913f8ef9229a8ee4376aca4cfe18b0be36) | `Rules::web_read` |
| `exec_policy`, `egress_policy`, Ask or Agent mode, the security log | the `Judge` trait: `judge` gets a `Request`, `remember`, `record`. `Rules` is the `Judge` of the chat. Its `Policy` reads the policy in force and the user's files through `lucid-policy`; the app says who is there, which mode and project a session has, and keeps the log |

What holds:

- A tool runs when a person chose an option that allows it, or the `Judge` allowed it, while its turn runs. No answer in time, Stop, the end of the turn, a dead omp, and a question omp takes back refuse.
- An answer counts once, for its own question, before its time is over, and only if it was offered. The id of a question is not used again, also not by the next engine.
- State and reply change under one lock: after Stop no approval is sent, and a later question is refused without being shown.
- omp asks through `session/request_permission` or through a form (`elicitation/create`). Both become the same `Question` and the same `Request` for the `Judge`. A form without an approving option is declined. The form that asks whether a plan may start is a person's.
- A question has parts: the exact name of the tool from the announced call, every argument, the folder and the variables a call sets, omp's description, and, marked as such, the words of the agent. A form is matched to the open call it describes. When omp gives no arguments, the question says so.
- A command is shown whole up to 64 KiB. A longer one can only be refused. Any other text longer than 8192 characters is shown in part, with its length and the name of the part. `Turns::waiting` and `Question::text` give the whole. Control characters, direction marks and other characters that show nothing are named, as in `⟨U+202E⟩`.
- A request is refused without a question when it shows nothing, when omp left out a part that nothing else holds, when an option has no known kind, when two options or two open requests have one id, or when omp offers no way to allow this call only.
- A button says what its kind does. omp is answered for one call at a time. An option that omp would keep for later calls is neither offered nor sent, so every call comes back to the rule.
- Allowing a command tells omp to allow this one call. The command shown is the one in the request.
- "For the rest of this turn" covers the commands that start only programs of the allowed one and reach no further than it did (the rating's tier). When the programs of a command cannot be told it covers that very call again, and for a command that always asks it covers that call. It holds for the same folder and the same variables only. In TypeScript an answer for a compound command covers every command of that folder (ADR-0873).
- The `Judge` hears only of requests of the running turn. What it allows or refuses carries a reason for the log; without a reason a person is asked.
- An answer that counts for longer than the turn is saved before omp hears of it, while the turn can end or be stopped. When it cannot be saved the call is refused and the window gets a `note`.
- `answer` is true when omp was told, or the site of a call was allowed and the call itself is asked about next. The log says allowed only then.
- Pieces and questions of another session are not part of the turn. A turn whose window broke off lasts until omp's reply, and no other begins before it.
- omp has 30 seconds to end a turn after Stop. Then its process is ended and `TurnEnd::error` is `AcpError::Dead`. This clock and the one of the questions run on their own thread and do not wait for the window. The thread waits for the reply (`Pending::wait_looking`) until the next question or Stop is due, and at most for the shorter of the two limits. A window that does not keep up gets several pieces of text as one.
- An emoji cut between two pieces is held back until it is whole.
- `TurnEvent::QuestionGone` is new: a question ended without an answer, and the window has to close it. The table leaves it out, and compares the parts of a question with the one text of the original.

The rule of the chat (`Rules`, `tests/tool_rule.rs`, and in front of the scripted omp in `tests/agent_turn.rs`):

- One decision for every question, whichever way omp asks. The exact name of the tool decides, omp's kind only where it names none, a title never.
- A call without a tool name is never allowed by a rule: a person decides, and a command in it asks every time.
- A command or code is rated by `lucid_policy::exec_policy`. What only reads runs; what the user allowed by name runs; everything else asks, with the organization's lists and limit above the user's answers. A call of a command tool that shows no command asks every time.
- A tool that opens an address goes by `lucid_policy::egress_policy` and the organization's host lists; a web search by its switch. A tool for files that is pointed at an address is judged as that address: which arguments name a place is a table per tool, a list written as text counts by its entries, `pr://`, `issue://` and `mr://` count as the host they name, and a name that stands for a secret value asks.
- The rules are read at every question from the policy in force (`managed_config`), `lucid-exec.json`, `lucid-egress.json` and `lucid-whitelist.json` (`tests/rules_in_force.rs`). What a person keeps for good goes into the user's file, without the limits of the organization. While the policy cannot be read, every command and every site asks; while a file about sites cannot be read, every site and the web search ask.
- A command is rated once, and that rating goes with the question to the grants of the turn and to what is kept.
- An entry for a site that has a limit of calls allows nothing by itself while a loop runs.
- A session that must reach no public site gets no web search and no public address, and its tools for files open no address at all.
- The mode decides about a tool that no rule covers, as `permitByMode` does: it runs, unless the session asks about everything. When omp asks because of a folder the user set to ask every time, a person decides; TypeScript lets the call through. A standing folder grant is always a person's, and is refused where a folder cannot be granted.
- Leave to visit a site covers the visit. A browser call that also starts a program, takes over a tab or runs a script is asked about after the site; one that acts in a page is always a person's.
- In full auto nothing asks but what the organization closes and what the browser does in a page.
- A call that changes the settings of LUCID or of omp asks in every mode, a sub-agent's too; full auto and a turn with nobody there refuse it. A command is judged by the names in its text: one that puts such a name together at run time is not recognized.
- With nobody there, whatever would ask is refused. The log names it for what it is, a site or a command.
- In a goal its dial comes before the mode (`src/agent_turn/dial.rs`, desktop/goal_dial.ts eba7b920bd8a1ded19053e7f6e0a4c36f9e40238 and `loopVerdict` of desktop/exec_policy.ts 3ebcc712a01fab3c002bde01a438932c513842ea): what it stops is answered `cancelled`, without a card, and told to the goal. What a person has to decide still asks, when somebody is there.
- A test reads the tool names out of `harness/omp/*_extension.ts` and fails when one has no rule.

In `turn_life` below: opening the session, notes sent into a running turn, the watchdog and resuming. Left out: the model rule, the text put before the prompt, the loop of a goal (it stays in TypeScript), line counts, ownership, and what is kept after a turn. What the app makes of a call (previews, design documents, drafts of agents and slash commands) and the picture of how far a turn is go through the `App` trait of `turn_life`.

## turn_life (desktop/acp_backend.ts f44679ab67a1b8704c15d43aae2d8a67b910d8e9: what is around `session/prompt`; turns_log.ts, chat_gate.ts, health_watch.ts, turn_recovery.ts; the operator notes of interject_store.ts; the last-session file of engine_recovery.ts)

Rust: `src/turn_life/`: `mod.rs` the chat, its omp and its session; `run.rs` one turn and the watch over it; `window.rs` who looks on; `open_turn.rs` the running turn on disk; `turns_log.rs`, `notes.rs`, `last_session.rs`, `event.rs`. `lucid-engine` calls it (`src/chat/`). omp is started by `lucid_models::omp_start` only: `App::launch` gives the `Ready`.

| TS | Rust |
| --- | --- |
| `backend.prompt`, and `POST /api/chat` into a running turn | `Chat::send(Ask) -> Sent`: a turn began, or its text is a note for the one that runs, or it was not taken |
| `turnStatus`, `attachTurn` | `Chat::status`, `Chat::attach`; a `Window` is read with `next` |
| `cancel`, `resolvePermission` | `Chat::stop`, `Chat::answer` |
| `loadSession` and `resumeSession`, `newSession`, `recoverMaster` | `Chat::load`, `Chat::new_session`, `Chat::recover` |
| `healthTick` every 30 seconds | the turn's own silence clock (`Limits::slow`), so nothing ticks while no turn runs |
| `addInterject`, `drainInterjects`, `carryPendingNotes` | `Chat::note`, `Chat::notes` |
| `recordTurns`, `recentTurns` | done at the end of a turn, `Chat::recent_turns` |
| preamble, model rule, latency, learning, incidents | the `App` trait: `prepare`, `ended`, `recovered` |
| `progress`, the timer of 5 seconds, previews, handoffs, reports of the agent's tools | the `App` trait: `progress`, `beside`, `tool_ended`, `wrote`; `Say` from `began` for what comes from outside |

Tests: `tests/turn_life.rs` against the scripted omp; `tests/ts_turn_life.rs` and `src/turn_life/tests.rs` have the TypeScript cases; `tests/turn_life_real.rs` ends omp, the engine or the window at a random moment of a turn with a real omp and an offline model (ignored without `LUCID_TEST_OMP`).

`bun diff/turn_life.ts record <cli.js>...` records 50 turns of real omps, half of them of each supported version; without arguments it plays the recording to the original and keeps the events. `fifty_recorded_turns_tell_a_window_what_the_original_tells_it` plays it to the Rust code. In every tenth turn the person presses Stop, and in others the window goes and comes back.

What holds:

- A window gets the whole state first, then each event once. It reads from its own mailbox, so one that hangs holds up nothing. One that is 4096 events behind is let go and attaches again.
- A turn does not end with its window, and a window sends nothing to omp.
- A turn whose omp died ends and says so. Nothing is sent again by itself. The next prompt starts omp, opens the same session and tells the agent what was cut off: the request, the end of the answer, and the last twenty calls with "finished", "failed" or "result unknown". The quotes are fenced as untrusted data.
- An omp that dies while it opens the session gets one successor; then the chat goes on in a new session and says so.
- LUCID interrupts a turn by itself only when nothing moved for seven minutes, no tool runs, no question is open and no summary is being written. The turn then goes on in a new omp, twice at most. The note for the agent has the end of its answer, and its calls. The answer goes on in a new paragraph.
- Stop wins against every new start. No prompt leaves after it, also when omp was still starting.
- The replay of `session/load` comes before its reply, while no turn runs, and reaches no window.
- No omp starts beside one whose end is not confirmed, nor beside the omp of an engine that crashed: that one gets two seconds to end by itself and is then ended, when its process number and the time it began are the ones the engine wrote down. Another session is closed before one is opened.
- While a turn runs it is in one file, for this user only: a call before omp may start it, a text before a window gets it. After a crash the next engine shows the turn under its old ids as far as it came, writes it to the log once, and tells the agent with the next prompt. A torn line in this file or in the log spoils only itself.
- A guest speaks from the moment omp gets the words: with the prompt, with a note that a prompt carries, or with a note that omp fetches. The guest rule then holds to the end of that turn.
- A session without a message is not on omp's disk. The next omp opens a new one in its place, with the mode, model and thinking the person chose (`Opened::InPlace`).
- A text sent into a running turn that eight waiting notes leave no room for comes back as `Sent::NotAdded`. A note in a prompt that died before any answer waits for the next one.
- A record in the log has `turnId` in addition.

Left out: `progress` events and estimates (`lucid_features::turn_progress` needs this crate), the notes between sessions that share a checkout, write claims, the reports on disk (`App::recovered` has what they need).
