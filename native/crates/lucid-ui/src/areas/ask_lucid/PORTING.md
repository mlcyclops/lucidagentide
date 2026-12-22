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
2. **PR 2, dock window and shortcuts** (`window.rs`): ASK-001 (window), ASK-003, ASK-004, ASK-007 (live),
   ASK-009, ASK-010, ASK-011, ASK-013 done inside the area; ASK-002, ASK-005, ASK-008 and the "from anywhere" half
   of ASK-003 left for a shell seam (see "Dock window" below).
3. **PR 3, suggestions**: ASK-019 to ASK-035 (rec chips, follow-up chips, learning, follow modes).
4. **PR 4, attachments and dictation**: ASK-039 to ASK-053 on the shared attachment pipeline (prompt bar
   `ask-lucid`), ASK-062, ASK-069 to ASK-075 (screen digest, picture, no-picture notes).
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

- Persistence: the state goes to `ctx.data_mut(|d| d.insert_persisted(Id::unique(STORAGE_KEY), text))` as the
  exact `serializeDockState` text and comes back through `parse_dock_state`. The workspace builds egui without
  its `persistence` feature, so it lasts for the process; across launches it needs the shell to turn that on
  (a Cargo.toml change, not in this PR).
- The figure, title and status line share the panel header with the dock tools only inside the dock; `panel.show`
  on its own draws the header as before.
- Differences: no slide-in or genie animation; no `fitHeight` (an unplaced float has no composer or rail to
  clear, so it takes `default_float` of the area under the strip); the eight floating handles have no
  accessible names (they are `aria-hidden` in the TS too); the pill's working state is a breathing border and
  its accessible description ("Working", "Unread answer").
- Quirks kept: restoring from the pill does not clear the unread dot; the shortcut closes a minimized dock
  (`isOpen` counts the pill).
