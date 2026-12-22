# Porting notes: `ask_lucid`

Source: `desktop/renderer/ask_lucid_panel.ts`, `ask_image_card.ts`, `dock.ts`, `dock_genie.ts`, `screen_digest.ts`,
`screen_shot.ts`, `capture_driver.ts`, and the Ask Lucid wiring in `app.ts`. Rows from the parity inventory
(`origin/parity/inventory`, area ASK, 250 rows).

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
2. **PR 2, dock window and shortcuts**: ASK-002 to ASK-005, ASK-007 (live), ASK-008, ASK-011, ASK-013. Needs a
   shell seam for a panel drawn over every area (title bar chip, global shortcut): an `Area` contract change the
   integration lead owns.
3. **PR 3, suggestions**: ASK-019 to ASK-035 (rec chips, follow-up chips, learning, follow modes).
4. **PR 4, attachments and dictation** (branch `port/ui-ask_lucid-attach`): ASK-039, ASK-041, ASK-045 to
   ASK-053, ASK-062, ASK-071 to ASK-074 done; ASK-040, ASK-042 to ASK-044, ASK-069, ASK-070, ASK-075 left (see
   "Attachments" below).
5. **PR 5, action cards**: ASK-079 to ASK-095 (cards, risk labels, image edit card, Preview tab hand-off).

## Notes

- The engine reply is one body string through `Engine::call`; the NDJSON phase stream is parsed after it lands,
  so live phase text appears only once an `Engine` that streams exists (lucid-api, PR #929).
- Quirks of the original kept as they are are marked `// quirk:` in the code.

## Panel (`panel.rs`, `wire.rs`)

- Golden: `native/fixtures/lucid-ui/ask_lucid/panel_gen.ts` runs the real `answerAskLucid` with stub deps inside
  the real `ndjsonStream` (the route's `stream: true` path), the renderer's own `seenLine`, `phaseLine`,
  `waitClock`, `historyToSend`, and the bridge's `JSON.stringify` of the body. Output: `panel_golden.json`.
- JSON is read with `serde_json`. The request body is written by hand so its keys keep the bridge's order
  (`text`, `history`, `brief`, `stream`); `serde_json` without `preserve_order` would sort them.
- The `requests` golden restates the body shape of `desktop/renderer/bridge.ts:2044` (`{...body, stream: true}`) by
  hand in `panel_gen.ts`; it is not captured from the bridge itself.
- The refusal path (`blank_question`) assumes `Engine::call` hands a non-streamed JSON answer back as `Ok(body)`,
  as dev.ts:7530 answers a refused question with a plain `json(...)` body, not an HTTP error.
- Links in an answer go through `AreaCtx::open_external`: the kit's markdown opens links with egui's
  `hyperlink_to`, so the panel takes those `OpenUrl` commands back out of the frame and reroutes them.
- Dock state from localStorage: `JSON.parse` reads `1e400` as Infinity; serde_json rejects the whole text. The
  dock retries with overflowing literals as `null` (`null_overflows`), which reads the same because every field
  drops non-finite numbers. The golden keeps the TS behavior (`{"w":-1E1,"hb":1e400}`).
- serde_json also rejects a lone UTF-16 surrogate escape (`"\ud800"`) that `JSON.parse` keeps, so such a blob falls
  back to the defaults. `serializeDockState` never writes one.
- PR 2 (dock window) must wire `AskLucid::take_close_request`, `is_unread` and `is_open` into the shell.
- Request body omits what the Rust side cannot produce yet: `screen`, `shot`, `settings`, `unusedFeatures`,
  `images`, `attachments`.
- Every `EngineError` shows "Lucid could not be reached...", as the bridge's `catch` returns null.
- Model names: the app maps ids through the model picker (`modelName`); there is no picker yet, so the meta
  line shows the id the reply carries and phases strip the provider prefix (the TS fallback).
- Differences: no "Copy blocked" (egui's clipboard cannot report a refusal); the Copy button's accessible name is
  its visible label, not `aria-label="Copy this answer"` (that text is its tooltip); the 1.6 s flash is measured
  from each answer, where the TS timer of an earlier answer could cut a later "Answered" short; no right-click
  copy menu on the input or the answer yet.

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
- File bytes are read on the UI thread when dropped.
