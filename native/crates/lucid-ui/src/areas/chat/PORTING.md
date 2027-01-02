# Porting notes: the `chat` area

Spec: `desktop/renderer/` files `composer_*`, `chat_*`, `answer_*`, `queue*`, `timeline*`, `steps*`,
`tool_*`, `toolfail*`, `turn_*`, `stall*`, `stop_guard`, `subagent_*`, `judgment*`, `result_*`,
`image_*`, `attach_ui`, the transcript and composer parts of `app.ts`, and their tests. Inventory:
`docs/parity/inventory.md` (PR #921), areas CHAT and APPA to APPD.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/attach_kinds.ts` | `cfd639ebe8e151ec4901f2168cd467c6b1d4fec8` | `313ce34358` |
| `desktop/renderer/answer_chips.ts` | `8b100a0e63d41a17e6c13d1d5412d81d8317e859` | `e4f5584dfe` |
| `desktop/renderer/answer_sections.ts` | `67d19a0db682db6f48c4262a78a7915192920f89` | `e4f5584dfe` |
| `desktop/renderer/attach_ui.ts` | `c747ecd8b15b37ddd4b97b59b27a41d08c5aa4eb` | `313ce34358` |
| `desktop/renderer/chat_events.ts` | `74d40ece242d8f1239057d022fd7f23f3ec28790` | `7ee1afc6b6` |
| `desktop/renderer/chat_images.ts` | `673dc02870220f910888db44870e690d912077dc` | `bab5d94e59` |
| `desktop/renderer/composer_attachments.ts` | `ff818da1bd06f3bb412236b1257794ff8f939423` | `bab5d94e59` |
| `desktop/renderer/image_data_url.ts` | `70596a6a5de5588bd89d110179a1ecc7c0b3bf21` | `bab5d94e59` |
| `desktop/renderer/judgment_trace_view.ts` | `da512557eaa543bc206e07b5c574d9522228745b` | `b4e598560c` |
| `desktop/renderer/result_window_view.ts` | `7bcdbc32e9c0e5c2308fb3ea4000faf5a2129ef9` | `bc747d6dad` |
| `desktop/renderer/stall_notice.ts` | `42f87a2ea969df02eb5ed103ec8ecceb1f99671c` | `bc747d6dad` |
| `desktop/renderer/steps_restore.ts` | `7f269b16f347aa5056d597a8c835949a07815643` | `bc747d6dad` |
| `desktop/renderer/stop_guard.ts` | `66502451d8675df456c1005fe50c81a168bf56f8` | `bab5d94e59` |
| `desktop/renderer/subagent_filter.ts` | `b110b9f3c9f32e2f9f5b5d79313b25d39c037f6b` | `e4f5584dfe` |
| `desktop/renderer/timeline_dock.ts` | `2a8295a27e977f614a169f49b5fd3abf9423176c` | `b948b0f574` |
| `desktop/renderer/tool_describe.ts` | `9e1932fdc395a3058ee9d8dd57ccae307b3e1a24` | `bc747d6dad` |
| `desktop/renderer/tool_fold.ts` | `1bd14a9325d7afdd21cf93b740781f3d9ed58eeb` | `bc747d6dad` |
| `desktop/renderer/toolfail_group.ts` | `731e7aa719e5ea32469b6f23d6121f1d8250292f` | `bc747d6dad` |
| `desktop/renderer/turn_restore.ts` | `2632ccc318a8e0d5c9a141c6d459ee456f9027c4` | `bc747d6dad` |
| `harness/judgment/trace.ts` | `e6d22b4e8fd2c1317aef9bb830bf9eb1891853eb` | `b4e598560c` |

## Rows this area takes

Rows another plan.md module clearly owns are left to it: dictation, read-aloud and Whisper
(CHAT-060 to CHAT-102, voice), TLDR and image edit (CHAT-053 to CHAT-056), chat background
(CHAT-163 to CHAT-165, settings), usage meter and budgets (CHAT-167 to CHAT-178, jobs/shell status
bar), judgment settings card (CHAT-183 to CHAT-185, settings), goal loop, Pre-Flight and reports
(CHAT-192 to CHAT-206, CHAT-264 to CHAT-269, CHAT-275 to CHAT-278, jobs), code graph (CHAT-207 to
CHAT-210, knowledge_flat), Fleet attach (CHAT-041 to CHAT-048, APPA-434 to APPA-456, fleet),
CHAT-049 (vault), CHAT-150 and CHAT-166 (engine behaviors). Markdown rendering itself (CHAT-103 to
CHAT-107) is lucid-ui-kit's; this area only calls it.

The chain, most used screens first. Each PR is under about 1,500 added lines of non-test code.

| PR | Branch | Rows | Modules |
|---|---|---|---|
| 1 | `port/ui-chat` | APPA-096, APPA-097, APPA-321 (text only), APPA-343, APPA-361, APPA-363 (live thinking text), APPA-402, APPA-405, CHAT-129 | `events`, `transcript`, `composer`, `mod` |
| 2 | `port/ui-chat-queue` | CHAT-112 to CHAT-127, CHAT-258 to CHAT-263, APPA-406, APPA-409 to APPA-430, APPA-391, APPA-392 | `queue`, `stop_guard` (models; the pill stack view lands in PR 6) |
| 3 | `port/ui-chat-steps` | CHAT-131 to CHAT-149, CHAT-255 to CHAT-257, APPA-229, APPA-247, APPA-365, APPA-385, APPA-398 | `steps`, `toolfail`, `stall` (models) |
| 4 | `port/ui-chat-answer` | CHAT-108 to CHAT-111, CHAT-187 to CHAT-191, APPA-209, APPA-267 to APPA-270, APPA-285, APPA-287, APPA-366, APPA-372 | `answer`, `subagent` (models) |
| 5 | `port/ui-chat-media` | CHAT-035 to CHAT-040, CHAT-179 to CHAT-182, CHAT-186, APPA-214, APPA-215, APPA-217, APPA-371 | `judgment`, `images`, `composer/attachments` (models) |
| 6 | `port/ui-chat-views` | none of its own; views for PR 2 to 5: staged pill stack, tool step window and fold, failed-tool badge, sections and chips, delegation card, judgment window, image strip | transcript and composer views |
| 7 | `port/ui-chat-attach` | CHAT-001 to CHAT-024, CHAT-033, CHAT-034, CHAT-211 to CHAT-230, APPA-098, APPA-213 | `+` menu, file tray (needs `/api/attachments`) |
| 8 | `port/ui-chat-timeline` | CHAT-151 to CHAT-161, CHAT-245 to CHAT-254 | timeline dock |
| 9 | `port/ui-chat-turn` | APPA-252, APPA-253, APPA-254, APPA-264 to APPA-266, APPA-289, APPA-296 to APPA-308, APPA-311, APPA-316 to APPA-319, APPA-322 to APPA-359, APPA-375, APPA-377, APPA-386, APPA-394 to APPA-397, APPA-401, APPA-403, APPA-404, CHAT-128, CHAT-130 | turn HUD, approvals, reconnect, slash commands |

## PR 1: transcript and composer

- JSON is `serde_json::Value` (its 128-level recursion limit makes deep nesting an error, not a
  crash). `transcript::prose` turns the link the kit's `markdown::show_links` returns into an egui
  `OpenUrl`, and `ChatArea::ui` hands each to `links.rs` (see "Links and the media player").
- `events.rs` turns a `lucid_api::ChatEvent`, or one NDJSON line, into the `ChatEvent` union
  (`chat_events.ts`) the area draws; an unknown `type` is `ChatEvent::Unknown`, never a panic.
- `transcript.rs` appends tokens to the live turn's `String`; settled turns keep their parsed
  markdown `Doc` and a generation counter, so a token re-lays only the live turn.
- `composer/` is the main prompt bar with a small API for the other bars: `Composer::new(ComposerOpts)`,
  `ui(&mut self, ui, running: bool) -> Option<ComposerAction>` (`Send(String)` or `Stop`),
  `text`, `set_text`. Enter sends, Shift+Enter is a newline, the field grows to 3 rows then scrolls.
- A turn goes out with `Engine::stream` (`StreamCall::Send`) and the area polls the `EngineStream`
  each frame, so tokens and approval asks show while the turn runs. `lucid_api` reads the NDJSON
  (`stream_ndjson`): it stops at the first terminal event (behind an `error` it still takes a `done`), re-attaches after a drop and says so with
  `connection` events.


## PRs 2 to 5: pure models

Ported with their `*.test.ts` cases; golden JSON from bun scripts under
`native/fixtures/lucid-ui/chat/gen_*.ts`, which import the real TS module. Quirks the TS has are
kept and marked `// Quirk kept:` at the line. The TS HTML builders become plain-text label models
(egui draws text, nothing to escape). JS `toFixed` rounding (ties up) and UTF-16 lengths are
emulated where the TS output depends on them: `to_fixed` is `lucid_base::number::to_fixed`.
`jsnum.rs` copies the private `js_round` from `lucid-ui-kit/src/widgets/format.rs`; kit
candidate: make it pub there and delete the copy.

## PR 6: views

- Staged pill stack above the composer: Enter during a turn stages the text, Update, Send now, the
  context menu and Steer (`POST /api/interject`). Stop holds the stack; the first held item sends
  when a turn ends on its own. The Stop guard reads press times on the egui clock.
- Settled turns draw sections and chips, the step window and fold, the failed-tool badge, the
  judgment window, tool images and the delegation card, which polls `GET /api/subagents` every
  2.5 s until its runs settle.
- A tool image is drawn at most 360 px on a side over its Download button (saved under the
  Downloads folder, never overwriting). It is decoded on a thread of its own, one at a time, into a
  texture of at most 720 px that is freed with the conversation. Broken data, a format other than
  PNG, JPEG, GIF or WebP, or more than 48 million pixels reads "image from a tool (cannot be shown)".
  A GIF shows its first frame only.
- "Send to preview" under a picture, or a press on the picture, posts it to `POST /api/preview/image`
  (the engine writes the page) and hands the path to Preview's user tab (`parts/preview.rs`). The
  picture itself takes no keyboard focus, as the old app's `<img>`. A build without web views shows
  Preview's "needs the web view" line for that page.

## PR 7: attachments

- The `+` menu, file tray, image strip, path field, drag and drop and Ctrl+U live in
  `composer/`; `Composer::ui_with` draws them for a bar built `ComposerOpts::with_attachments`.
- Add files, Add folder and Ctrl+U open the system dialog (`AreaCtx::file_dialog`). Add files
  takes several (`FileDialog::PickFiles`), as the old picker did. Where no dialog can open, a path
  field under the bar takes one typed path.
- The bar asks `GET /api/attachments/policy` once, and again on focus after a failed ask; with no
  policy the `+` is hidden and dropped files are refused.
- Files go out as `attachments` ids on `POST /api/chat` and settle from its reply: kept as sent,
  or back in the tray, ready, when the send fails.

Image files, folder walks and files over 1 MiB are read on threads of their own (TS reads with the
async `FileReader`); a send waits for them (the "Files are still being scanned" toast), and a folder
being read shows a line with Cancel. Each read stops one byte past the limit. Files of 1 MiB or less
and pasted images are still encoded on the UI thread; upgrade path: the same `off_thread` helper
(`composer/tray.rs`). Ask Lucid reads every dropped or picked file off the UI thread.

## PR 8: timeline

- The clock button in the composer tools row toggles the dock, an egui window. It reads
  `GET /api/timeline?limit=100&offset=N` (`&selfTest=1` when self-test rows show) and
  `GET /api/timeline/session` for a transcript.

Day labels need the local UTC offset now: `timeline.rs` reads it from the system zone with
`jiff` (the crate `lucid-jobs` uses), on every platform, without starting a process.

## PR 9: turn HUD, approvals, turn end

- `hud.rs`: the clock ticks from egui time (`ui.input(|i| i.time)`) with `request_repaint_after`, so
  kittest steps it. Phase lines are picked by the send sequence, not at random, so tests can name
  them. Output tokens use the `estimateTokens` count (UTF-16 units, like the JS regex).
- `approvals.rs`: answers go to `POST /api/chat/permission {id, optionId}`, fire and forget. Asks
  still open when a turn ends are denied with a null option. Website, local-file and command asks
  dock above the composer.
- `turn_end.rs`: reasoning block, the wording of the failure cards, health note chip, reconnect banner text.
- `cards.rs`: the cards of a failed or held turn (no response, usage-limit offer, network stand-by, offline hold).
- Re-attach after a drop is the stream's own work: `POST /api/chat/attach`, one try a second, 60 at
  most (`ndjson_stream.ts`). While the engine is marked down it sends nothing;
  it goes on once the new engine passed the nonce check. Only when the stream gave up does the banner show;
  Reconnect checks `GET /api/chat/status` first, then attaches (`StreamCall::Attach`).
- Stop ends the read at once and asks the engine (`EngineStream::cancel`, bridge.ts `cancelChat`).
  `StreamItem::Stopped` brings the answer: a confirmed Stop settles the turn, a refused one shows the
  banner, and Reconnect or another Stop can follow. With the engine down there is no turn left, so
  Stop settles it.
- The bundled font has no emoji or dingbats; the HUD mark is painted.

## Row status

259 rows taken: 192 done, 67 left. Done names the test that covers the row; "(model)"
means the logic is ported and tested but no view uses it yet. CHAT-025 to CHAT-032 are not in
`docs/parity/inventory.md`, so PR 7 does not count them.

### PR 1

- CHAT-129: done, tests/chat_area.rs::dropped_stream_shows_a_notice_not_answer_text
- APPA-096: done, chat/composer/mod.rs::placeholder_is_the_app_ts_text
- APPA-097: done, tests/chat_area.rs::enter_sends_and_answer_appears (an empty Send is ignored)
- APPA-321: done, tests/chat_area.rs::enter_sends_and_answer_appears, tests/chat_attach.rs::pick_stage_send_and_settle
- APPA-361: done, chat/transcript.rs::tokens_build_the_live_turn_and_done_settles (cursor and stick-to-bottom scroll are drawn, not asserted)
- APPA-363: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-402: done, tests/chat_area.rs::send_is_disabled_until_the_composer_has_text
- APPA-405: done, tests/chat_area.rs::stop_then_late_reply_adds_no_turn (lane turns are the fleet plan)

### PR 2

- CHAT-112: done, tests/chat_views.rs::staging_update_and_remove
- CHAT-113: done, tests/chat_views.rs::staging_update_and_remove
- CHAT-114: done, tests/chat_views.rs::turn_end_sends_the_first_staged_prompt
- CHAT-115: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- CHAT-116: done, tests/chat_views.rs::staging_update_and_remove
- CHAT-117: left, staging takes the composer text only; a pill shows an image count, no thumbnails to click
- CHAT-118: left, staging takes the composer text only, so no file count rides on a pill
- CHAT-119: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- CHAT-120: left, no Push now button: it spawns a fleet lane on its own worktree, which needs the fleet lane API
- CHAT-121: done, tests/chat_views.rs::staging_update_and_remove
- CHAT-122: done, tests/chat_views.rs::staging_update_and_remove
- CHAT-123: done, tests/chat_views.rs::context_menu_copy_and_steer
- CHAT-124: done, tests/chat_views.rs::context_menu_copy_and_steer
- CHAT-125: done, tests/chat_views.rs::context_menu_copy_and_steer
- CHAT-126: left, pending operator notes live in the desktop interject store; the Rust shell has no notes store to carry
- CHAT-127: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- CHAT-258: done, chat/queue.rs::routes, chat/queue.rs::steer_offer (model; no Push now button, CHAT-120)
- CHAT-259: done, chat/queue.rs::refusals (model; no Push now button, CHAT-120)
- CHAT-260: done, chat/queue.rs::lane_naming (model)
- CHAT-261: done, chat/queue.rs::main_checkout_paths (model)
- CHAT-262: done, chat/queue.rs::prompt_preamble (model)
- CHAT-263: done, chat/queue.rs::notices (model)
- APPA-391: left, the queued takeover belongs to the fleet takeover flow; no takeover queue in the Rust shell
- APPA-392: done, tests/chat_views.rs::turn_end_sends_the_first_staged_prompt, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- APPA-406: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- APPA-409: done, tests/chat_views.rs::staging_update_and_remove
- APPA-410: done, tests/chat_views.rs::staging_update_and_remove
- APPA-411: done, tests/chat_views.rs::staging_update_and_remove
- APPA-412: left, staging takes the composer text only; a pill shows an image count, no thumbnails to click
- APPA-413: left, staging takes the composer text only; a pill shows an image count, no thumbnails to click
- APPA-414: left, staging takes the composer text only, so no file count rides on a pill
- APPA-415: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- APPA-416: done, tests/chat_views.rs::stop_guard_stop_holds_and_send_now
- APPA-417: left, no Push now button: it spawns a fleet lane on its own worktree, which needs the fleet lane API
- APPA-418: left, no Push now button: it spawns a fleet lane on its own worktree, which needs the fleet lane API
- APPA-419: left, copy modelled (chat/queue.rs::notices); no Push now button to show it (CHAT-120)
- APPA-420: left, copy and fallback modelled (chat/queue.rs::refusals, chat/queue.rs::routes); no Push now button (CHAT-120)
- APPA-421: done, tests/chat_views.rs::staging_update_and_remove
- APPA-422: done, tests/chat_views.rs::staging_update_and_remove
- APPA-423: done, tests/chat_views.rs::staging_update_and_remove
- APPA-424: done, tests/chat_views.rs::context_menu_copy_and_steer
- APPA-425: done, tests/chat_views.rs::context_menu_copy_and_steer
- APPA-426: done, tests/chat_views.rs::context_menu_copy_and_steer
- APPA-427: done, tests/chat_views.rs::context_menu_copy_and_steer
- APPA-428: left, egui `copy_text` cannot report a refused clipboard, so there is no failure to toast
- APPA-429: done, tests/chat_views.rs::context_menu_copy_and_steer
- APPA-430: done, tests/chat_views.rs::context_menu_copy_and_steer

### PR 3

- CHAT-131: done, chat/steps.rs::adopt_turn (model; reopening a session mid-turn needs session restore)
- CHAT-132: done, chat/steps.rs::reprobe (model)
- CHAT-133: done, tests/chat_restored_steps.rs::each_turn_shows_its_activity_collapsed_under_its_prompt
- CHAT-134: done, tests/chat_restored_steps.rs::each_turn_shows_its_activity_collapsed_under_its_prompt
- CHAT-135: done, tests/chat_views.rs::step_window_folds_short_calls
- CHAT-136: done, tests/chat_views.rs::step_window_folds_short_calls
- CHAT-137: done, tests/chat_views.rs::step_window_folds_short_calls
- CHAT-138: done, tests/chat_views.rs::step_window_folds_short_calls
- CHAT-139: left, no drilldown under a step or chip yet; the chip shows its diffstat only
- CHAT-140: left, `StepTextJoiner` is not ported; narration chunks join as streamed
- CHAT-141: done, tests/chat_views.rs::settled_turn_views
- CHAT-142: done, tests/chat_views.rs::settled_turn_views
- CHAT-143: done, chat/toolfail.rs::row_shows_command_and_detail, tests/chat_views.rs::settled_turn_views
- CHAT-144: done, chat/steps.rs::golden_fixture (model)
- CHAT-145: left, a Settings card; the settings area owns it
- CHAT-146: left, written to the omp config at agent spawn, an engine behavior
- CHAT-147: left, turn ETA and progress ring are not ported (subagent ETA is: chat/subagent.rs::eta_overrun_unknown)
- CHAT-148: done, tests/chat_turn.rs::details_toggles_the_progress_strip (labels come from the engine progress event)
- CHAT-149: done, tests/chat_views.rs::slow_notice_and_one_toast
- CHAT-255: done, tests/chat_turn.rs::details_toggles_the_progress_strip (labels come from the engine progress event)
- CHAT-256: left, the liveness detail is parsed (`hud.rs`) but not shown as a tooltip yet
- CHAT-257: left, turn ETA and progress ring are not ported (subagent ETA is: chat/subagent.rs::eta_overrun_unknown)
- APPA-229: done, tests/chat_views.rs::settled_turn_views, chat/toolfail.rs::tooltip_counts_and_wording
- APPA-247: done, tests/chat_views.rs::step_window_folds_short_calls
- APPA-365: done, chat/hud.rs::intents_match_app_ts, chat/steps.rs::describe_intent_wins
- APPA-385: done, tests/chat_views.rs::slow_notice_and_one_toast
- APPA-398: done, tests/chat_views.rs::settled_turn_views, chat/toolfail.rs::tooltip_counts_and_wording

### PR 4

- CHAT-108: done, tests/chat_views.rs::settled_turn_views, tests/chat_views.rs::stack_lucid_dark_wide
- CHAT-109: done, tests/chat_views.rs::chips_between_prose_replace_the_window
- CHAT-110: done, chat/answer.rs::tool_chip_diffstat_and_detail, tests/chat_views.rs::settled_turn_views (click drilldown left, CHAT-111)
- CHAT-111: left, no drilldown under a step or chip yet; the chip shows its diffstat only
- CHAT-187: done, tests/chat_views.rs::settled_turn_views
- CHAT-188: done, tests/chat_views.rs::settled_turn_views
- CHAT-189: done, tests/chat_views.rs::settled_turn_views, chat/subagent.rs::settled_live_while_working
- CHAT-190: done, chat/subagent.rs::eta_with_history_or_estimating, chat/subagent.rs::eta_finished_and_silent (model; the experimental ETA setting is the settings area)
- CHAT-191: done, tests/chat_views.rs::settled_turn_views
- APPA-209: done, tests/chat_views.rs::chips_between_prose_replace_the_window
- APPA-267: done, tests/chat_views.rs::settled_turn_views
- APPA-268: done, tests/chat_views.rs::settled_turn_views
- APPA-269: done, tests/chat_views.rs::settled_turn_views
- APPA-270: done, tests/chat_views.rs::chips_between_prose_replace_the_window
- APPA-285: done, tests/chat_views.rs::settled_turn_views
- APPA-287: done, tests/chat_views.rs::settled_turn_views
- APPA-366: done, tests/chat_views.rs::chips_between_prose_replace_the_window
- APPA-372: done, tests/chat_views.rs::settled_turn_views

### PR 5

- CHAT-035: done, tests/chat_attach.rs::images_go_to_the_strip
- CHAT-036: done, tests/chat_attach.rs::images_go_to_the_strip
- CHAT-037: done, tests/chat_attach.rs::ask_lucid_menu_is_reduced, tests/chat_attach.rs::images_go_to_the_strip
- CHAT-038: done, tests/chat_tool_images.rs::a_picture_is_drawn_bounded_and_downloads_by_pointer_and_keys, chat/images.rs::extract_caps_count, chat/images/pictures.rs::a_picture_that_claims_too_many_pixels_is_not_decoded
- CHAT-039: done, tests/chat_tool_images.rs::a_picture_is_drawn_bounded_and_downloads_by_pointer_and_keys, tests/chat_views.rs::settled_turn_views
- CHAT-040: done, tests/chat_tool_images.rs::send_to_preview_and_a_press_on_the_picture_open_it_in_preview, tests/chat_tool_images.rs::a_picture_the_engine_does_not_take_says_so_and_opens_nothing (the engine builds the page)
- CHAT-179: done, tests/chat_views.rs::settled_turn_views
- CHAT-180: done, tests/chat_views.rs::settled_turn_views
- CHAT-181: done, tests/chat_views.rs::settled_turn_views
- CHAT-182: left, copy modelled (`JEV_IDLE_*` in `judgment.rs`); the area cannot read whether Jev is configured (settings)
- CHAT-186: left, persistence and export are engine side; the Rust area keeps thinking in memory only and writes nothing
- APPA-214: done, tests/chat_attach.rs::images_go_to_the_strip
- APPA-215: done, tests/chat_attach.rs::images_go_to_the_strip
- APPA-217: done, tests/chat_attach.rs::images_go_to_the_strip
- APPA-371: left, copy modelled (`JEV_IDLE_*` in `judgment.rs`); the area cannot read whether Jev is configured (settings)

### PR 6

No rows of its own; its views carry rows of PRs 2 to 5.

### PR 7

- CHAT-001: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-002: done, tests/chat_attach.rs::pick_stage_send_and_settle, tests/chat_attach.rs::policy_unreachable_reads_off_then_asks_again_on_focus
- CHAT-003: done, tests/chat_attach.rs::several_picked_files_stage_and_a_bad_one_is_blocked, tests/chat_attach.rs::picked_files_over_the_limit_say_so, tests/chat_attach.rs::plus_menu_rows_and_toggle, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x, tests/chat_attach.rs::add_files_and_folder_use_the_system_dialog_at_every_size
- CHAT-004: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u, tests/chat_attach.rs::add_files_and_folder_use_the_system_dialog_at_every_size
- CHAT-005: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-006: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-007: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-008: done, tests/chat_attach.rs::plus_menu_keyboard
- CHAT-009: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u, tests/chat_attach.rs::add_files_and_folder_use_the_system_dialog_at_every_size
- CHAT-010: left, egui hands the app no clipboard files, so there is no file paste (the "Pasted file" name is in `tray.rs`, untested)
- CHAT-011: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u
- CHAT-012: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u
- CHAT-013: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u
- CHAT-014: done, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x
- CHAT-015: left, `tray.rs` draws one glyph per kind; no test pins the per-type icons
- CHAT-016: done, chat/composer/tray.rs::golden_tips_and_notes
- CHAT-017: done, tests/chat_attach.rs::blocked_reasons
- CHAT-018: done, tests/chat_attach.rs::policy_unreachable_reads_off_then_asks_again_on_focus
- CHAT-019: done, tests/chat_attach.rs::blocked_reasons
- CHAT-020: done, tests/chat_attach.rs::blocked_reasons
- CHAT-021: done, tests/chat_attach.rs::folder_add_cuts_to_the_limit_with_a_note
- CHAT-022: done, tests/chat_attach.rs::blocked_reasons
- CHAT-023: done, chat/composer/kinds.rs::golden_fixture
- CHAT-024: done, chat/composer/kinds.rs::golden_fixture
- CHAT-033: left, the user turn shows its text only; no sent file chips under it yet
- CHAT-034: done, tests/chat_attach.rs::queued_files_come_back
- CHAT-211: done, tests/chat_attach.rs::blocked_reasons
- CHAT-212: done, tests/chat_attach.rs::blocked_reasons
- CHAT-213: done, chat/composer/tray.rs::golden_tips_and_notes
- CHAT-214: done, chat/composer/tray.rs::golden_tips_and_notes
- CHAT-215: done, chat/composer/tray.rs::golden_tips_and_notes
- CHAT-216: done, tests/chat_attach.rs::blocked_reasons
- CHAT-217: left, egui hands the app no clipboard files, so there is no file paste (the "Pasted file" name is in `tray.rs`, untested)
- CHAT-218: done, tests/chat_attach.rs::blocked_reasons
- CHAT-219: done, tests/chat_attach.rs::scanning_chip_can_be_removed_and_late_copy_is_dropped, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x
- CHAT-220: done, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x
- CHAT-221: done, tests/chat_attach.rs::blocked_reasons
- CHAT-222: done, tests/chat_attach.rs::ask_lucid_menu_is_reduced
- CHAT-223: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-224: done, tests/chat_attach.rs::plus_menu_keyboard
- CHAT-225: done, tests/chat_attach.rs::plus_menu_rows_and_toggle
- CHAT-226: done, tests/chat_attach.rs::dropped_folder_note_and_ctrl_u
- CHAT-227: done, tests/chat_attach.rs::queued_files_come_back
- CHAT-228: done, tests/chat_attach.rs::queued_files_come_back
- CHAT-229: done, chat/composer/tray.rs::golden_tips_and_notes
- CHAT-230: done, chat/composer/tray.rs::sent_meta_tip_has_no_source
- APPA-098: done, tests/chat_attach.rs::chat_014_lucid_dark_wide
- APPA-213: done, tests/chat_attach.rs::queued_files_come_back, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x

### PR 8

- CHAT-151: done, tests/chat_timeline.rs::toggle_opens_reads_and_closes
- CHAT-152: done, tests/chat_timeline.rs::timeline_lucid_dark_narrow, tests/chat_timeline.rs::timeline_lucid_light_narrow, tests/chat_timeline.rs::timeline_lucid_light_wide
- CHAT-153: done, tests/chat_timeline.rs::two_pane_when_wide_stacked_when_narrow (an egui window, movable and resizable; egui memory keeps its place)
- CHAT-154: done, tests/chat_timeline.rs::refresh_rescans
- CHAT-155: done, tests/chat_timeline.rs::filter_narrows_and_esc_clears_then_closes
- CHAT-156: done, tests/chat_timeline.rs::self_test_chip_flips_and_marks_rows
- CHAT-157: done, tests/chat_timeline.rs::row_opens_transcript_and_second_click_clears
- CHAT-158: done, tests/chat_timeline.rs::honest_states
- CHAT-159: done, tests/chat_timeline.rs::paging_note
- CHAT-160: done, tests/chat_timeline.rs::arrows_walk_rows_and_enter_space_open, tests/chat_timeline.rs::filter_narrows_and_esc_clears_then_closes
- CHAT-161: left, the lane ledger is written by the desktop main process when a lane runs; the fleet plan owns it
- CHAT-245: done, tests/chat_timeline.rs::day_headers_group_and_count, chat/timeline_model.rs::filter_groups_and_mix
- CHAT-246: done, chat/timeline_model.rs::labels, tests/chat_timeline.rs::timeline_lucid_dark_wide
- CHAT-247: done, chat/timeline_model.rs::labels, tests/chat_timeline.rs::timeline_lucid_dark_wide
- CHAT-248: done, tests/chat_timeline.rs::self_test_chip_flips_and_marks_rows
- CHAT-249: done, tests/chat_timeline.rs::self_test_chip_flips_and_marks_rows
- CHAT-250: done, tests/chat_timeline.rs::two_pane_when_wide_stacked_when_narrow
- CHAT-251: done, tests/chat_timeline.rs::row_opens_transcript_and_second_click_clears, chat/timeline_model.rs::labels
- CHAT-252: done, tests/chat_timeline.rs::row_opens_transcript_and_second_click_clears
- CHAT-253: done, tests/chat_timeline.rs::row_opens_transcript_and_second_click_clears, chat/timeline_model.rs::labels
- CHAT-254: done, tests/chat_timeline.rs::row_opens_transcript_and_second_click_clears

### PR 9

- CHAT-128: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- CHAT-130: done, lucid-api/tests/api.rs::a_stalled_reader_is_reattached_with_the_latest_turn_body, lucid-api/tests/api.rs::pings_keep_a_long_healthy_tool_alive_past_the_idle_deadline (the pings are the engine's)
- APPA-252: done, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-253: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-254: done, tests/chat_stream.rs::an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish, tests/chat_turn.rs::no_response_card_and_health_note_with_dismiss, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end
- APPA-264: done, tests/chat_stream.rs::an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end, tests/chat_turn.rs::website_radar_opens_through_open_external
- APPA-265: done, tests/chat_stream.rs::an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end
- APPA-266: done, tests/chat_stream.rs::an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end
- APPA-289: done, tests/chat_turn.rs::refused_send_pauses_then_gives_the_prompt_back
- APPA-296: done, tests/chat_cards.rs::a_usage_limit_after_output_adds_its_own_card
- APPA-297: done, tests/chat_cards.rs::a_usage_limit_offers_the_other_account_and_sends_the_prompt_exactly_once
- APPA-298: done, tests/chat_cards.rs::an_account_is_not_switched_under_a_running_turn
- APPA-299: done, tests/chat_cards.rs::a_failed_account_switch_sends_nothing_and_can_be_pressed_again
- APPA-300: done, tests/chat_cards.rs::a_network_failure_resends_twice_then_offers_another_model
- APPA-301: done, tests/chat_cards.rs::a_network_failure_resends_twice_then_offers_another_model
- APPA-302: done, tests/chat_cards.rs::a_network_failure_resends_twice_then_offers_another_model
- APPA-303: done, tests/chat_cards.rs::an_offline_prompt_is_held_and_goes_out_once_when_the_link_is_back
- APPA-304: left, no restart-agent or stop-command call on `Engine` yet
- APPA-305: left, no restart-agent or stop-command call on `Engine` yet
- APPA-306: left, no restart-agent or stop-command call on `Engine` yet
- APPA-307: done, tests/chat_turn.rs::refused_send_pauses_then_gives_the_prompt_back
- APPA-308: done, tests/chat_turn.rs::refused_send_pauses_then_gives_the_prompt_back (Send is disabled with the "Checking connection" tip; no 20 s fallback timer)
- APPA-311: left, the quiet reconnect needs a status probe at boot with no turn; Reconnect exists only in a turn (APPA-394)
- APPA-316: left, model tier changes belong to the providers area
- APPA-317: left, skill overrides belong to the skills area
- APPA-318: done, tests/chat_attach.rs::scanning_chip_can_be_removed_and_late_copy_is_dropped (`composer/mod.rs` `ui_with` holds the send)
- APPA-319: done, tests/chat_turn.rs::refused_send_pauses_then_gives_the_prompt_back (Send is disabled with the "Checking connection" tip; no 20 s fallback timer)
- APPA-322: left, slash commands are not ported: no command or skill registry in the Rust shell
- APPA-323: left, slash commands are not ported: no command or skill registry in the Rust shell
- APPA-324: left, slash commands are not ported: no command or skill registry in the Rust shell
- APPA-325: left, slash commands are not ported: no command or skill registry in the Rust shell
- APPA-326: left, slash commands are not ported: no command or skill registry in the Rust shell
- APPA-327: left, no queue chooser; Enter mid-turn stages (tests/chat_area.rs::enter_while_running_stages_the_prompt) and Steer is in the pill menu
- APPA-328: left, the sessions sidebar is the shell's
- APPA-329: done, tests/chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x, tests/chat_attach.rs::pick_stage_send_and_settle
- APPA-330: left, the transcript sticks to the bottom; no test reads the scroll offset
- APPA-331: left, lane turns: fleet lane attach belongs to the fleet plan
- APPA-332: left, P2P share belongs to the collab plan
- APPA-333: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-334: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-335: done, tests/chat_turn.rs::details_toggles_the_progress_strip
- APPA-336: left, turn ETA and progress ring are not ported (subagent ETA is: chat/subagent.rs::eta_overrun_unknown)
- APPA-337: left, turn ETA and progress ring are not ported (subagent ETA is: chat/subagent.rs::eta_overrun_unknown)
- APPA-338: done, tests/chat_turn.rs::details_toggles_the_progress_strip
- APPA-339: left, no restart-agent or stop-command call on `Engine` yet
- APPA-340: left, no restart-agent or stop-command call on `Engine` yet
- APPA-341: left, no restart-agent or stop-command call on `Engine` yet
- APPA-342: left, no restart-agent or stop-command call on `Engine` yet
- APPA-343: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-344: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-345: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-346: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-347: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-348: done, tests/chat_turn.rs::details_toggles_the_progress_strip
- APPA-349: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-350: done, tests/chat_turn.rs::details_toggles_the_progress_strip
- APPA-351: done, tests/chat_stream.rs::an_ask_shows_mid_turn_and_its_answer_lets_the_turn_finish, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end, tests/chat_turn.rs::website_radar_opens_through_open_external
- APPA-352: done, tests/chat_views.rs::a_plain_answer_offers_no_report
- APPA-353: left, read-aloud and voice cues belong to the voice module
- APPA-354: left, read-aloud and voice cues belong to the voice module
- APPA-355: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-356: left, lane turns: fleet lane attach belongs to the fleet plan
- APPA-357: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-358: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-359: done, tests/chat_turn.rs::reasoning_streams_live_then_collapses_after_reattach
- APPA-375: done, tests/chat_turn.rs::permission_cards_answer_dock_and_deny_at_turn_end
- APPA-377: left, no cross-surface bus in the Rust shell yet; replays of a known ask id are ignored
- APPA-386: done, tests/chat_turn.rs::refused_send_pauses_then_gives_the_prompt_back
- APPA-394: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-395: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-396: left, lane turns: fleet lane attach belongs to the fleet plan
- APPA-397: done, tests/chat_turn.rs::checkin_card_opens_closes_and_asks
- APPA-401: left, the composer row does not grow in kittest (Send stays put at 1 to 6 lines), so the 3-row cap is unverified
- APPA-403: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not
- APPA-404: done, tests/chat_turn.rs::reconnect_banner_rejoins_or_says_why_not

## Opened sessions (port/ws06-open-session)

- `session.rs` answers `ShellEvent::SessionSwitching` (Send pauses), `SessionOpened` (loads `GET /api/session?id=&limit=400`), `SessionReset` (empty thread) and `SessionKept`.
- Leaving a turn's view drops its stream and cancels nothing (`leaveTurnView`). Staged prompts stay with the composer.
- When `/api/chat/status` names the opened session as running, the area attaches to that turn.

## The goal loop (port/ui-goal)

Stricter than `app.ts`, or different from it:

- A choice of "Run with" that the engine's answer does not confirm starts no loop (`applyRunWith` goes on).
- `/goal` with words after it sends nothing and points at the form (app.ts sends the text).
- A skill of the user's own that is on stays a choice of the form (app.ts shows none and clears it).
- While a loop's stream is read without its turn in the thread, nothing staged or typed is sent and Stop
  stays.

The dial stands at `goal_dial.ts`'s defaults and says allowed or blocked for every row but Shell; in full
auto every row is at T4 and locked. A schedule has its own full auto (a box on save, a button on each saved
goal), behind the same risk note.

## The look of the conversation (port/visual-chat)

Side by side pictures and measured sizes: `docs/parity/visual/chat.md`.

| CSS | Rust |
| --- | --- |
| `.msg`, `.who`, `.av` | `parts::thread::message`, `Speaker` |
| `.md` in an answer | `markdown::prose`, spacing in `PROSE` |
| `.tinline`, `.tool` | `parts::thread::tool_chip`, panel in `views/answer.rs` |
| `.reasoning`, `.toolwin`, `.subtask` and other boxes that fold | `parts::thread::Fold` |
| `.hud`, `.hud-progress`, check-in | `hud.rs` |
| `.runfoot`, `.runreport` | `report.rs` |
| `.askq`, `.perm-*` | `approvals.rs` |
| `.toolfail` | `views/toolfail.rs` |
| `.steer-chip` stack | `views/queue.rs` |
| `.noresp`, note chips | `turn_end.rs` |

- The delegation card, the steps and the approvals of a turn stand inside its message, in the order of the old app.
- `views/stall.rs` is gone. The old app shows the wait in the phase of the run line and once as a toast.
- A turn with tool calls ends with "N steps, M files" and "Generate engineering report" (`POST /api/eval/report`).
  The saved report opens in the editor; the old app opens its Reports view, which has no Rust version yet.
- `ShellEvent::FirstRoleChosen` turns the right column to the Agents once, for a profile that never chose a side.
  The first run step that raises it is not ported yet.
- When the run line has no room for its phase, its buttons take a second line. The old app cuts them off.

## Failure cards: deliberate differences from app.ts

- A retry never overwrites or sends along a draft in the composer; "<model> & retry" sends only once the engine confirmed the switch, and only when no other turn ran meanwhile. app.ts sends even after a refused switch.
- Each switch button works once per card; a double click sends one switch and one prompt.
- A held prompt stands after the thread with its card, not inside it, and leaves when it is sent. Its pictures and files leave the message box with it, show under its words and go out with it only. "Stop waiting" leaves plain words in the thread; a prompt with pictures or files returns whole to the message box, or to the staged prompts behind a newer draft, where only Send now runs it.
- A new or other session gives a held prompt back to the composer; app.ts drops it. A prompt the engine did not take also returns with its pictures and files, behind a newer draft too.
- When a share ends, no guest's prompt goes out by itself any more: a wait for the link ends, a pressed model or account switch still happens but sends nothing after it, and a guest's staged prompt waits for Send now. While the share is being stopped they rest. The user can still send one by a press.
- The computer's own online/offline report is not read (egui has none); the engine's probe decides.
- A prompt sent again keeps who wrote it. app.ts keeps `guestPrompts` for the same, and here a guest's text also never expands "/" commands.
- A turn that carried pictures or files is not sent again without them: the prompt returns to the composer with a note. app.ts resends the text alone.
- A waiting stand-by card stops when its prompt goes out another way. app.ts can send it twice.
- "Refresh providers" on a card waits for a running turn (the restart would end it) and says when it failed. app.ts does neither.

## The pill of the agent's browser (`agent_browser.rs`)

`ensureBrowserPill` and `browserPillTick` of `app.ts`, `.browser-pill` of `styles.css`.

- It has a row of its own at the top of the conversation (ADR-R016). The old one floats there and covers the first message's
  buttons in a small window.
- No poll of `/api/browser/status`: the app knows its own window and says what the pill shows (`set_agent_browser`).
- It names what the page wanted to open and did not. A failed "Close tab" says so; the old app is silent.
- Both buttons also tell the app itself (`ask_to_close`), which closes the window whatever the engine is busy with.
- It breathes while a turn runs and is still otherwise. The row comes and goes without moving what the reader looks at.
- Sending the pictures on to the guests of a shared session (`browserAutoSendShot`) is not ported.

## Links and the media player (P-CHATLINK.1, ADR-0869)

`links.rs` is `openAppLink` and `openChatFile`: a link with no scheme goes to `POST /api/chat/file-link`
and only the engine's answer opens something (Preview's user tab, the Editor, the player, a question before
the system's own app opens a document, or "Couldn't open the file" with the engine's reason). A link to the engine's own origin does nothing, as in
the old app; every other link with a scheme goes to `open_external`.
`media_player.rs` is `playChatMedia`, and the question is `documentPrompt` and `offerDocument` of
`chat_document.ts`. The links in the cards of the Fleet agents go the same way, each in the folder of its own
agent (`laneId`). Tests: `tests/chat_links.rs`, `tests/fleet_lane.rs`.

Differences from the old app:

- The player is a page of the app's own in the system web view, with a `<video>` or `<audio>` on the
  engine's `/api/chat/media` (token as `?t=`), the old element's attributes included. The page may load
  media from this machine and nothing else. A frame on the address alone never played in WebKit. Played in
  the built app on Linux (`--cfg lucid_webkitgtk`, WebKitGTK 2.54); not yet on Windows or macOS.
- Known fault of the `lucid_webkitgtk` build on X11: after a few opens of the player the app can exit with
  `BadWindow` while the web view is taken down. That build is not the default one, and CI has no WebKitGTK.
- The old `<video>` reports `error`; a page without scripts reports nothing. A file the web view cannot
  decode, or one the engine refuses, shows as the web view draws it, with "Open in system player" under
  it. A file outside the workspace that is not on disk closes the dialog with "Couldn't play the file".
- "Open in system player" stands under the page, and alone in a window without web views (a Linux build
  without WebKitGTK, or a view that did not start). Before it opens, the path must still be exactly the
  file the engine named, the rule `/api/chat/media` applies to files outside the workspace. The check and
  the system's opener run on a thread of their own. On Windows the opener is `ShellExecuteW` (not run on
  Windows yet).
- Esc closes the dialog, from the window or from the page around the media. After a press inside the
  media itself the keyboard is in the media's frame, which says nothing to the app: Esc does not close
  then, Close does.
- The web view shows no right-press menu of its own, in this and every other view.
- A document is always offered with "Open once". The old app's "Copy path" is for a browser that cannot open
  files, and there is none here. The question takes no answer in its first half second, as the app's other
  questions.
- The question for an agent's document goes away when that agent does; the old app compares the message too.
- A new session or workspace drops a pending link, question (its toast too) and player (app.ts drops them
  on a change of folder or prompt target).
- No "Save or discard your editor changes first.": the Editor asks before it replaces unsaved text and
  Preview does not discard it.
- A refused `mailto:` or other non-http link says "Link not opened"; the old app says nothing.

## Right-click menus (P-SECACK.1, P-COPY.1, `ctxmenu.ts`)

The message box and the Timeline filter take the kit's field menu (`clipboard_menu`): Cut, Copy, Paste,
Select all. The thread has the Copy menu (`copy_menu.rs`): Copy, Copy code block, Copy answer. Tests:
`tests/chat_ctxmenu.rs`.

Differences from the old app:

- "Copy answer" is on the chat's finished answers. The old app has it on Ask Lucid answers only.
- egui drops a selection on any press: while text is selected, a right press on the thread is kept from egui,
  so a right click anywhere on the thread keeps the selection (Chromium may drop it outside the selection).
  A pick or Esc then drops the highlight.
- Code in tool views has no "Copy code block".
- No "Clipboard blocked" toast: egui reports no refused clipboard.
- The goal form's and the Ask Lucid input's fields have no menu yet.

