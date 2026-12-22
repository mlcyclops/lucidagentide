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
4. **PR 4, attachments and dictation**: ASK-039 to ASK-053 on the shared attachment pipeline (prompt bar
   `ask-lucid`), ASK-062, ASK-069 to ASK-075 (screen digest, picture, no-picture notes).
5. **PR 5, action cards** (`cards.rs`): ASK-079 to ASK-091, ASK-094, ASK-095 done; ASK-092, ASK-093 left (see "Action cards").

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
| ASK-087 | done | `edit_card_picks_a_model_and_shows_the_saved_file` (POST /api/image/edit, opens Preview). The panel passes no images until attachments land (PR 4), so the engine proposes no edit_image there yet |
| ASK-088 | done | `edit_card_picks_a_model_and_shows_the_saved_file`, `edit_card_remembers_the_pick`, `image_card_states_match_ts`. The pick is remembered in egui memory for the run of the app, not across launches (needs a prefs store) |
| ASK-089 | done | `edit_card_without_models_points_to_settings` ("Open Settings" opens `AreaId::Settings`; the TS opens Settings at its Providers card, which is `AreaId::Providers` here: switch when Settings sections are addressable). Lockdown and unread lines come from the route and `image_card_states_match_ts` |
| ASK-090 | done | `edit_card_picks_a_model_and_shows_the_saved_file` (path, Copy path, note in the conversation). The path opens the Preview area without the path (it takes none yet). No "Show in folder": it is the Electron shell's (`shell.showInFolder`), no engine route, and the TS card hides it where the shell cannot |
| ASK-091 | done | engine (dev.ts scans and checks egress); the card shows the route's refusal text as the failed result |
| ASK-092 | left | Preview area: its "Ask Lucid" tab and context menu |
| ASK-093 | left | Preview area, and needs an OS save dialog dep (rfd) |
| ASK-094 | done | `cards_show_and_nothing_runs_until_confirm`, `labels_details_and_notes_match_ts` |
| ASK-095 | done | `actions_only_reply_prompt_and_settings` (the engine writes the text; shown as the answer) |

- quirk: a task that failed with no `error` reads "the engine did not answer", as `t && !t.ok ? t.error : undefined` does.
- Queue calls are single attempts; the bridge retries `/api/fleet/queue` with growing timeouts (`STAGE_ATTEMPT_MS`)
  under one stage id. The Engine trait has no timeout yet.
- Evidence: ASK-079 (cards), ASK-089 (no image model), ASK-090 (result row), both themes, wide and narrow.
