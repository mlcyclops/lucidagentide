# Porting notes: `ask_lucid`

Source: `desktop/renderer/ask_lucid_panel.ts`, `ask_image_card.ts`, `dock.ts`, `dock_genie.ts`, `screen_digest.ts`,
`screen_shot.ts`, `capture_driver.ts`, and the Ask Lucid wiring in `app.ts`. Rows from the parity inventory
(`origin/parity/inventory`, area ASK, 250 rows).

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/ask_lucid_actions.ts` | `3a76b35d1edd9ef5d88647d36b0b1069ef2b8a59` | `f375fb0025` |
| `desktop/ask_lucid_shot.ts` | `b88007db7a0de6e89aa406583a6c1f7e5a88a611` | `80d36e9202` |
| `desktop/renderer/ask_image_card.ts` | `4d2a363cbacc6e019a1c70cc9cf732d5e6a9ed00` | `f375fb0025` |
| `desktop/renderer/ask_lucid_panel.ts` | `25401e78886f5c6d0bf04c54bd5a7d9576e1b350` | `951503efe6` |
| `desktop/renderer/dock.ts` | `a7d5cd7c06958f534e2b9c80448ef174d3abf70a` | `e4f9c170df` |
| `desktop/renderer/dock_genie.ts` | `23ab2fe1e87d1137512d8c0a3c30456f1d28cb55` | `e4f9c170df` |
| `desktop/renderer/lucid_recs.ts` | `1054d82e23d5808db9618a7e45badab8f07ad0c6` | `669a030b00` |
| `desktop/renderer/screen_digest.ts` | `20262b37d9b41ba0c3fc1cc57aaefd16bdc6fb21` | `80d36e9202` |
| `desktop/renderer/screen_shot.ts` | `d1f1217f85385c33d6b81f6fc103103ef54ee1fe` | `80d36e9202` |

## Rows taken (95)

ASK-001 to ASK-058, ASK-060, ASK-061, ASK-062 (the refusal as shown), ASK-069 to ASK-076 (what the UI shows of
them: notes, meta line, history window; the work itself is engine), ASK-079 to ASK-095. ASK-063 (the route) is
the engine's; the area is its client.

## Rows not taken (155)

| Rows | Owner area (plan.md) | Why |
| --- | --- | --- |
| ASK-065, ASK-067 | engine | context assembly in `desktop/dev.ts`, no UI |
| ASK-096, ASK-097 | onboarding | features catalog and ledger |
| ASK-098 to ASK-102 | onboarding | season and what's new suggestion toasts and their setting |
| ASK-103 to ASK-152, ASK-221, ASK-222, ASK-236, ASK-238 to ASK-245 | mascot | mini Lucid, prompt-bar ninja, costumes, mascot stage |
| ASK-153 to ASK-178, ASK-223 to ASK-235, ASK-237 | mascot | arcade mini games |
| ASK-179 to ASK-220, ASK-246 to ASK-256 | onboarding | seasonal backdrop scenes |

## Chain

1. **PR 1, panel and dock geometry** (this PR): ASK-001 (panel body), ASK-007 (pure placement, persisted state
   shape), ASK-009, ASK-010 (flags), ASK-012, ASK-014 to ASK-018, ASK-036 to ASK-038, ASK-054 to ASK-058, ASK-060,
   ASK-061, ASK-076. Pure dock geometry from `dock.ts` and `dock_genie.ts` with golden fixtures.
2. **PR 2, dock window and shortcuts** (`window.rs`): ASK-001 (window), ASK-003, ASK-004, ASK-007 (live),
   ASK-009, ASK-010, ASK-011, ASK-013 done inside the area; ASK-002, ASK-005, ASK-008 and the "from anywhere" half
   of ASK-003 left for a shell seam (see "Dock window" below).
3. **PR 3, suggestions** (`recs.rs`): ASK-020 to ASK-035 (rec chips, follow-up chips, learning, follow modes);
   ASK-019 is the engine's.
4. **PR 4, attachments and dictation** (branch `port/ui-ask_lucid-attach`): ASK-039, ASK-041, ASK-045 to
   ASK-053, ASK-062, ASK-071 to ASK-074 done; ASK-040, ASK-042 to ASK-044, ASK-069, ASK-070, ASK-075 left (see
   "Attachments" below).
5. **PR 5, action cards** (`cards.rs`): ASK-079 to ASK-091, ASK-094, ASK-095 done; ASK-092, ASK-093 left (see "Action cards").

## Notes

- A question goes out with `Engine::stream` (`StreamCall::Lines`): each NDJSON line lands on the frame it arrives,
  so the phase shows while Lucid works. The engine sends the answer as one `reply` line (no token events), as in
  Electron.
- Stop (in the waiting line) is a difference: the Electron panel has none. It drops the question's own stream, so
  only that read ends; `/api/chat/cancel` is never called and the chat turn keeps running. The engine finishes
  the side completion it started and its reply is discarded.
- Quirks of the original kept as they are are marked `// quirk:` in the code.

## Panel (`panel.rs`, `wire.rs`)

- Golden: `native/fixtures/lucid-ui/ask_lucid/panel_gen.ts` runs the real `answerAskLucid` with stub deps inside
  the real `ndjsonStream` (the route's `stream: true` path), the renderer's own `seenLine`, `phaseLine`,
  `waitClock`, `historyToSend`, and the bridge's `JSON.stringify` of the body. Output: `panel_golden.json`.
- JSON is read with `serde_json`. The request body is written by hand so its keys keep the bridge's order
  (`text`, `history`, `brief`, `stream`); `serde_json` without `preserve_order` would sort them.
- The `requests` golden restates the body shape of `desktop/renderer/bridge.ts:2044` (`{...body, stream: true}`) by
  hand in `panel_gen.ts`; it is not captured from the bridge itself.
- The refusal path (`blank_question`) assumes the stream delivers a non-streamed JSON answer as a line,
  as dev.ts:7530 answers a refused question with a plain `json(...)` body. A streamed read hands every body's lines on, whatever
  the status, as `askLucidStream` does.
- Links in an answer go through `AreaCtx::open_external`: the kit's `markdown::show_links` hands back
  the clicked URL and opens nothing itself.
- Dock state from localStorage: `JSON.parse` reads `1e400` as Infinity; serde_json rejects the whole text. The
  dock retries with overflowing literals as `null` (`null_overflows`), which reads the same because every field
  drops non-finite numbers. The golden keeps the TS behavior (`{"w":-1E1,"hb":1e400}`).
- serde_json also rejects a lone UTF-16 surrogate escape (`"\ud800"`) that `JSON.parse` keeps, so such a blob falls
  back to the defaults. `serializeDockState` never writes one.
- PR 2 (dock window) must wire `AskLucid::take_close_request`, `is_unread` and `is_open` into the shell.
- Request body omits what the Rust side cannot produce yet: `settings`, `unusedFeatures`.
- Every `EngineError` shows "Lucid could not be reached...", as the bridge's `catch` returns null.
- Model names: the app maps ids through the model picker (`modelName`); there is no picker yet, so the meta
  line shows the id the reply carries and phases strip the provider prefix (the TS fallback).
- Differences: no "Copy blocked" (egui's clipboard cannot report a refusal); the Copy button's accessible name is
  its visible label, not `aria-label="Copy this answer"` (that text is its tooltip); the 1.6 s flash is measured
  from each answer, where the TS timer of an earlier answer could cut a later "Answered" short; no right-click
  copy menu on the input or the answer yet.

| Row | State | Test or reason |
| --- | --- | --- |
| ASK-006 | left: needs shell seam | the agent buddy is drawn by another area; it would call `AskLucid::open_dock` and set the input |
| ASK-012 | done | `empty_state_shows_welcome_and_idle_line`; the figure is ASK-013 (window) |
| ASK-014 | done | `empty_state_shows_welcome_and_idle_line` |
| ASK-015 | done | `enter_sends_and_answer_lands_with_meta`, `route_errors_show_their_own_text` |
| ASK-016 | done | `empty_state_shows_welcome_and_idle_line`, evidence ASK-016 |
| ASK-017 | done | `chips_send_their_question` (fixed questions; contextual first is ASK-020) |
| ASK-018 | done | `chips_send_their_question` (Brief me sends `brief: true`) |
| ASK-036 | done | `shift_enter_is_a_newline_and_blank_input_sends_nothing` (placeholder, 38 px minimum) |
| ASK-037 | done | `shift_enter_is_a_newline_and_blank_input_sends_nothing`, `text_and_enter_in_one_frame_send_that_text` |
| ASK-038 | done | `enter_sends_and_answer_lands_with_meta` (disabled while busy) |
| ASK-054 | partial | `each_phase_line_shows_before_the_reply_ends`; left: the dots do not move, the first line omits the screen |
| ASK-055 | done | `enter_sends_and_answer_lands_with_meta`, `answer_links_open_through_open_external`, evidence ASK-055 |
| ASK-056 | partial | `copy_reads_copied`; left: "Copy blocked" and right-click copy (see Differences) |
| ASK-057 | done | `enter_sends_and_answer_lands_with_meta` (golden `seenLine`) |
| ASK-058 | done | `no_engine_could_not_be_reached`, `route_errors_show_their_own_text`, evidence ASK-058 |
| ASK-060 | done | `route_errors_show_their_own_text` |
| ASK-061 | done | `route_errors_show_their_own_text` (provider HTTP mapping) |
| ASK-063 | engine | the route; the area is its client (`enter_sends_and_answer_lands_with_meta`) |
| ASK-067 | engine | context assembly in dev.ts |
| ASK-076 | done | `second_question_sends_the_earlier_turns` (last 12 turns) |

## Suggestions (`recs.rs`, PR 3)

- Golden: `native/fixtures/lucid-ui/ask_lucid/recs_gen.ts` runs the real `desktop/renderer/lucid_recs.ts`
  (`candidates`, `rank`, `noteUsed`, `noteMiss`, `noteOwnQuestion`, `followMode`, `parseMemory`, `pushTrail`,
  `trailRec`, `followupRecs`) on five contexts, four memories and four option sets. Output: `recs_golden.json`.
  Tests: `tests/ask_lucid_recs.rs`.
- The app's `RecSignals` is `RecContext`. What the engine can give is read from five GET routes
  (`/api/fleet/status`, `/api/fleet/goal`, `/api/kb/list`, `/api/sessions`, `/api/session/busy`), the same reads
  as `recSignalsForLucid` in `app.ts`. Surfaces, the Preview page, the trail and the feature fallback are the
  screen's and the onboarding catalog's: `Recs` has public fields for them (`AskLucid::recs_mut`) that stay empty
  until the shell's screen digest (PR 4) and the features catalog (onboarding) fill them.
- Learning is kept in egui persisted memory under `lucid.asklucid.recs.v1`, the text `parseMemory` reads. It
  survives a restart once the app's egui is built with `persistence`; lucid-ui does not enable it (no Cargo edits).
- serde_json reads a float literal to within one ulp (no `float_roundtrip`), so a stored `0.9500000000000001`
  may read back as `0.95`. The golden tests compare weights to 1e-12.
- `parseMemory` on a text with `1e400` drops that number and keeps the rest (dock's `null_overflows`).
- The memory is read from storage once, on the panel's first frame; the TS re-reads it on every show
  (`ask_lucid_panel.ts:519`), which matters only when another window writes the same key. Changes are written
  the frame they happen (`Recs::flush`, also called by the window while the panel is hidden), as `saveMemory`
  writes at once.
- Chip labels and questions put engine strings (lane names, goal and session titles, follow-ups) in verbatim, as
  the TS does. They are plain text to the user and to the model; scanning or cleaning them belongs in the engine.
  The welcome folds their whitespace to one line, as HTML does in a button.
- A `lanes` that is not an array (or holds `null`) makes the TS reading throw and the panel show no suggestions;
  `context_from_bodies` returns None for it and the row is empty (`// quirk:` in `lanes_from_fleet`).
- Follow-ups: the renderer takes the reply's list as sent; the engine's `splitFollowups` caps it at three and
  drops lines with control characters. The area does the same as the renderer (`// quirk:` in `wire.rs`).
- `streaming` comes from the engine's switch blocker (`/api/session/busy`); the app reads its own chat flag.
  `otherSessions` counts the listed sessions less the open one; the app counts the sidebar's rows.

| Row | State |
| --- | --- |
| ASK-019 | left: engine. The order rules are the brief's text (`ASK_BRIEFING_RULES`, `desktop/ask_lucid.ts`); nothing to draw |
| ASK-020 | done: `chips_follow_the_context_and_ask_their_question`, `candidates_match_ts`, `rank_matches_ts`, evidence ASK-020 |
| ASK-021 | done: `candidates_match_ts`, `context_reads_the_engine_routes` (pendingApproval) |
| ASK-022 | done: `candidates_match_ts` (dupLanes: dead, stuck, fail) |
| ASK-023 | pure done (`candidates_match_ts`, close mode); live: left, needs the screen digest (PR 4) to fill `Recs::surfaces` |
| ASK-024 | pure done (`candidates_match_ts`); live: left, needs the Preview area to fill `Recs::preview_title` |
| ASK-025 | done: `candidates_match_ts`, `context_reads_the_engine_routes` (blockedReason) |
| ASK-026 | done: `candidates_match_ts` |
| ASK-027 | done: `candidates_match_ts`, `context_reads_the_engine_routes` (title of the busy route's session) |
| ASK-028 | done: `candidates_match_ts`, `context_reads_the_engine_routes` |
| ASK-029 | done: `candidates_match_ts`, `context_reads_the_engine_routes` |
| ASK-030 | pure done (`trail_and_followups_match_ts`, `rank_matches_ts` trail); live sampling every 20 s: left, needs the screen digest (PR 4) to push into `Recs::trail` |
| ASK-031 | ranking done (`rank_matches_ts` fallback and lost); live: left, needs the features catalog (onboarding ASK-096) to fill `Recs::fallback` |
| ASK-032 | done: `chips_follow_the_context_and_ask_their_question`, evidence ASK-032 (the engine scans; the area reads `followups`) |
| ASK-033 | done: `something_else_is_a_miss_and_follows_closer`, `something_else_explains_itself` |
| ASK-034 | done: `learning_steps_match_ts`, `parse_memory_matches_ts`, `hiding_an_untouched_set_after_4_s_is_a_miss`, `memory_is_read_back_from_storage` |
| ASK-035 | done: `learning_steps_match_ts` (follow per step); the trail is cleared on Normal, sampling as ASK-030 |
## Dock window (`window.rs`, PR 2)

The area's `ui` draws the dock over its own rect, which stands in for the window viewport; a 40 px strip at its
top stands in for the title bar and holds the "Ask Lucid" chip. Tests: `tests/ask_lucid_window.rs`; evidence
`docs/parity/evidence/ASK-00{1,7,9}-after-*` and `ASK-010-after-*`.

| Row | State | Test or reason |
| --- | --- | --- |
| ASK-001 | done (window) | `showing_the_area_opens_the_dock_and_warms_once`, `title_strip_leaves_the_dock_below_it`, `close_button_closes` |
| ASK-002 | left: needs shell seam | the chip in the area's strip toggles (`chip_toggles_the_dock`); a real title bar chip needs the shell |
| ASK-003 | done inside the area; left from anywhere: needs shell seam | `ctrl_shift_l_toggles_and_warms_on_open` |
| ASK-004 | done | `escape_in_the_panel_closes_it` (there is no "+" menu yet, so no popover to close first) |
| ASK-005 | left: needs shell seam | no Fleet grid or Orbit button can reach the area; they would call `AskLucid::open_dock` |
| ASK-007 | done (live) | `mode_buttons_persist_and_a_relaunch_restores`, `stored_text_reads_through_parse_dock_state`, `alt_arrows_move_and_resize`, `edge_drag_resizes_a_right_dock`, `header_drag_undocks_then_snaps_back_right`, `double_click_header_floats` |
| ASK-008 | left: needs shell seam | nothing else is drawn in the area to shrink |
| ASK-009 | done | `pill_shows_working_then_unread_and_open_clears_it` |
| ASK-010 | done | same test (working while minimized) |
| ASK-011 | done | `POST /api/ask-lucid/warm` with body `{}` (`bridge.ts:2273`) on every open; reply ignored |
| ASK-013 | done | `figure_states_follow_the_question`, `flash_reverts_to_idle_after_1_6_s`; a drawn mark, no art port |

Shell seam the left rows need (the integration lead's `Area` contract change):

- `AskLucid::toggle_dock(&mut self, ctx: &AreaCtx<'_>)` for the title bar chip (ASK-002) and for Ctrl/Cmd+Shift+L
  read by the shell before any area or popup (ASK-003); `AskLucid::open_dock(&mut self, ctx: &AreaCtx<'_>)` for
  every `data-ask-lucid` button, reached through a new `AreaCtx::open_ask_lucid()` request the shell drains
  (ASK-005). Both exist now.
- A shell pass that draws Ask Lucid after the main area and any overlay, on its own `egui::Area` layer
  (`Order::Foreground`) over the whole window below the title bar: `window::show` takes that `Ui` as is.
- For ASK-008: the shell shrinks the main area's `CentralPanel` by `dock::reserves_space(mode, shown, vp)` and the
  state's `w` / `hb` while Orbit, Visualize, Knowledge World or Settings covers the rail. `AskLucid::dock_state`
  gives the state; a `pub fn reserve(&self) -> Option<(dock::Reserve, f32, f32)>` is the one accessor to add.

Notes:

- Persistence: the exact `serializeDockState` text goes to the window's `UiPrefs` store under `STORAGE_KEY`
  (`lucid-app` keeps it in `lucid-native-ui-prefs.json`) and comes back through `parse_dock_state` on the
  next launch. A drag is written once, on release.
- The figure, title and status line share the panel header with the dock tools only inside the dock; `panel.show`
  on its own draws the header as before.
- Differences: no slide-in or genie animation; no `fitHeight` (an unplaced float has no composer or rail to
  clear, so it takes `default_float` of the area under the strip); the eight floating handles have no
  accessible names (they are `aria-hidden` in the TS too); the pill's working state is a breathing border and
  its accessible description ("Working", "Unread answer").
- Quirks kept: restoring from the pill does not clear the unread dot; the shortcut closes a minimized dock
  (`isOpen` counts the pill).

## Attachments (`attach.rs`, `image_card.rs`, PR 4)

Golden: `native/fixtures/lucid-ui/ask_lucid/attach_gen.ts` runs the real `attach_kinds.ts`, `attach_ui.ts`
(`effectivePolicy`, `isRoutedImage`, `folderDropNote`, `plusMenuItems`), `acceptAttachment`, `shotSkipLine`,
`attachedLine`, `ask_image_card.ts`, a real `stageAttachment` into a temp folder wrapped as dev.ts answers
`POST /api/attachments`, and the real `answerAskLucid` with a lockdown `pinModel`. Output: `attach_golden.json`.
Tests: `native/crates/lucid-ui/tests/ask_lucid_attach.rs`.

| Row | State | Test or reason |
| --- | --- | --- |
| ASK-039 | done | `plus_shows_only_when_the_policy_allows_and_its_menu_opens_knowledge` (policy from `GET /api/attachments/policy`, an unanswered read is off and asked again on input focus) |
| ASK-040 | left: needs a file dialog dependency (rfd) | the menu item stays and says to drop or paste instead |
| ASK-041 | done, differs | same test; opens the Knowledge area, as the Rust app has no knowledge menu to anchor at the "+" |
| ASK-042 | left: needs the file picker (ASK-040) | |
| ASK-043, ASK-044 | left: `lucid-audio` has no capture yet (its lib.rs is empty until its port unit lands) | |
| ASK-045 | done, images only | `a_pasted_image_into_the_input_is_a_chip`: egui's `Event::PasteImage` gives pixels; a pasted file (not an image) has no egui event |
| ASK-046 | done | `a_dropped_folder_is_not_added_and_says_so`, evidence `ASK-046-*` (hint) |
| ASK-047 | done | `a_dropped_image_is_a_chip_and_goes_with_the_next_question_only`, `an_image_chip_is_removed_with_its_button`, evidence `ASK-047-*` |
| ASK-048 | done | `an_oversize_image_is_refused_with_the_ts_line`, `image_checks_match_accept_attachment` |
| ASK-049 | done, pure only | `routing_notes_and_reply_lines_match_the_ts` (`non_image_note`); the Rust panel always has the tray (the engine seam always exists), so the plain path never shows it |
| ASK-050 | done | `a_document_is_staged_sent_by_id_and_leaves_the_bar_once_answered`, `an_unanswered_question_gives_files_and_images_back`, `refused_and_disallowed_files_become_blocked_chips`, `removing_a_ready_file_drops_the_engine_copy`, `stage_request_and_results_match_the_bridge_and_route` |
| ASK-051 | done | `a_document_is_staged_sent_by_id_and_leaves_the_bar_once_answered` |
| ASK-052 | done | `empty_questions_name_what_is_attached`, `a_dropped_image_is_a_chip_and_goes_with_the_next_question_only` |
| ASK-053 | done | evidence `ASK-053-*` (thumbnail tile, text, sent file chip) |
| ASK-062 | done (UI) | `a_lockdown_refusal_is_shown_as_the_engine_wrote_it`; the audit is the engine's |
| ASK-069 | left: needs a screen digest seam in the shell (the TS reads the DOM of every open surface) | |
| ASK-070 | left: needs a window capture seam in the shell | |
| ASK-071, ASK-072 | done | `notes_under_a_reply_show_what_the_engine_decided`, `routing_notes_and_reply_lines_match_the_ts`, evidence `ASK-072-*` |
| ASK-073, ASK-074 | done (UI) | engine work; the panel shows its result (the ASK-072 note, withheld views in the meta line) |
| ASK-075 | left: the budgets bound the screen digest, extras and picture, none of which the Rust side sends yet | |

`image_card.rs` ports the pure rules of `ask_image_card.ts` (`image_card_rules_match_the_ts`); the card itself
is PR 5.

Notes:

- Request body: `images` and `attachments` go in before `stream`, as the bridge spreads them
  (`Sent::add_to_body`).
- Dropped images are not decoded (no image decoder in lucid-ui): the chip and the bubble show a tile with the
  type (`PNG`). Pasted images show their pixels. Upgrade: egui_extras image loaders.
- A pasted image is encoded as a stored (uncompressed) PNG, so a large paste reaches the 12 MB limit sooner than
  the browser's PNG would.
- A drop with no known pointer position counts as the panel's (winit reports none while an OS drag is over the
  window).
- The "+" tooltip says `Ctrl+U` on every platform (the TS uses `modCombo`).
- File bytes are read on the UI thread, and only for a file whose name, size and the policy let it through
  (the size comes from the file system).
- An image is attached with the managed policy off, as `attach_ui.ts` routes images past the `enabled` check;
  only the engine can enforce the policy on images.
- A send while files wait on the policy read says "Ask again in a moment" (the TS would send without them).

## Action cards (`cards.rs`, PR 5)

Golden: `native/fixtures/lucid-ui/ask_lucid/cards_gen.ts` runs the real `answerAskLucid` in `ndjsonStream` with
`lucid-actions` blocks (with actions, actions only, edit image with an attached PNG, one scanned out), plus
`actionDetails`, `ASK_KIND_LABEL`, `ASK_RISK_LABEL`, `droppedLine`, `imageCardState` and `imageForAction`. Output:
`cards_golden.json`. Tests: `native/crates/lucid-ui/tests/ask_lucid_cards.rs`.

| Row | State | Test or reason |
| --- | --- | --- |
| ASK-079 | done | `cards_show_and_nothing_runs_until_confirm`, `labels_details_and_notes_match_ts` |
| ASK-080 | done | `labels_details_and_notes_match_ts` (all five risk labels against the TS map) |
| ASK-081 | done | `spawn_confirm_stages_the_first_prompt_and_opens_fleet` (Working, result, buttons gone, green/red border), `dismiss_removes_the_card` |
| ASK-082 | done | `spawn_confirm_stages_the_first_prompt_and_opens_fleet`, `spawn_without_workspace_and_task_without_engine_fail` (GET /api/workspace, POST /api/fleet/spawn, POST /api/fleet/queue, opens Fleet) |
| ASK-083 | done | `actions_only_reply_prompt_and_settings` (POST /api/fleet/queue) |
| ASK-084 | done | `spawn_without_workspace_and_task_without_engine_fail` (POST /api/fleet/goal/task with the params as sent) |
| ASK-085 | done | `open_view_opens_the_area`; views map to `AreaId` (local-models to Providers, voice to Settings). The features-found ledger (`markFeaturesSeen`) is ASK-097, onboarding's |
| ASK-086 | partial | `sessions.autoArchive`, `toolOutput.window` call their routes; season.follow, season.theme, suggest.enabled POST `/api/ui/prefs` (engine-kept prefs) (`actions_only_reply_prompt_and_settings`, `ui_pref_settings_post_engine_prefs`). left: theme and mini.presence live in the renderer's localStorage; AreaCtx has no prefs store, so the card says it cannot change them yet |
| ASK-087 | done | `edit_card_picks_a_model_and_shows_the_saved_file` (POST /api/image/edit, opens Preview). Each card keeps the data URLs of the images sent with its question (PR 4) |
| ASK-088 | done | `edit_card_picks_a_model_and_shows_the_saved_file`, `edit_card_remembers_the_pick`, `image_card_rules_match_the_ts` (ask_lucid_attach). The pick is remembered in egui memory for the run of the app, not across launches (needs a prefs store) |
| ASK-089 | done | `edit_card_without_models_points_to_settings` ("Open Settings" opens `AreaId::Settings`; the TS opens Settings at its Providers card, which is `AreaId::Providers` here: switch when Settings sections are addressable). Lockdown and unread lines come from the route and `image_card_rules_match_the_ts` (ask_lucid_attach) |
| ASK-090 | done | `edit_card_picks_a_model_and_shows_the_saved_file` (path, Copy path, note in the conversation). The path opens the Preview area without the path (it takes none yet). No "Show in folder": it is the Electron shell's (`shell.showInFolder`), no engine route, and the TS card hides it where the shell cannot |
| ASK-091 | done | engine (dev.ts scans and checks egress); the card shows the route's refusal text as the failed result |
| ASK-092 | left | Preview area: its "Ask Lucid" tab and context menu |
| ASK-093 | left | Preview area, and needs an OS save dialog dep (rfd) |
| ASK-094 | done | `cards_show_and_nothing_runs_until_confirm`, `labels_details_and_notes_match_ts` |
| ASK-095 | done | `actions_only_reply_prompt_and_settings` (the engine writes the text; shown as the answer) |

- `add_orbit_task` posts the action's params whole to `/api/fleet/goal/task`, as `bridge.fleetTaskAdd(a.params)` does
  (app.ts:5938); the engine re-validates them.
- The image card's pure rules (model state, remembered id shape, data URL parsing) are `image_card.rs`'s; `cards.rs`
  only draws them.
- quirk: a task that failed with no `error` reads "the engine did not answer", as `t && !t.ok ? t.error : undefined` does.
- Queue calls are single attempts; the bridge retries `/api/fleet/queue` with growing timeouts (`STAGE_ATTEMPT_MS`)
  under one stage id. The Engine trait has no timeout yet.
- Evidence: ASK-079 (cards), ASK-089 (no image model), ASK-090 (result row), both themes, wide and narrow.

## Screen context (`screen.rs`, WORKSPACE-228 to 231)

Tests: `native/crates/lucid-ui/tests/ask_lucid_screen.rs`. The text view is bounded and redacted by
`lucid_features::ask_lucid_screen::normalize_screen`, the engine scans it and decides about the picture.

Intended differences from `screen_digest.ts` and `screen_shot.ts`:

- egui has no DOM: the text is the frame's paint list (rows inside their clip, without those an opaque fill
  painted later covers), the field rects are the AccessKit tree's input roles, turned on for the question.
- Surfaces: the shell publishes its regions (`screen::publish`); other layers read as "Dialog" with no title;
  toasts and tooltips are skipped. Titles are the area's name, not a heading in it.
- No role or "main session is working" fact, and no Preview page: its web view is not in egui's paint list or
  screenshot, and has no inspect bridge in the Rust app yet.
- The picture is a PNG (`png`, already in the tree), not a JPEG; over 3,000,000 base64 characters it is scaled
  down further. Masks of every frame from the question until the picture arrives are painted.
- The question waits for the frame's text and the screenshot, at most 2 s (`PREP_SHOT_MS`).
- Ask Lucid is still the main area or a dock inside it (no floating seam, ASK-002/003), so while it covers the
  main area the screen is the window's chrome, the inspector and whatever dialog or float is over it.
- Surface sampling feeds the suggestions (every 20 s while following closely). The once-a-minute
  "feature seen" note is left: its catalog and ledger are onboarding's (ASK-096, ASK-097).
