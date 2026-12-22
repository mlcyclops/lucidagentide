# Porting notes: the `chat` area

Spec: `desktop/renderer/` files `composer_*`, `chat_*`, `answer_*`, `queue*`, `timeline*`, `steps*`,
`tool_*`, `toolfail*`, `turn_*`, `stall*`, `stop_guard`, `subagent_*`, `judgment*`, `result_*`,
`image_*`, `attach_ui`, the transcript and composer parts of `app.ts`, and their tests. Inventory:
`docs/parity/inventory.md` (PR #921), areas CHAT and APPA to APPD.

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
| 6 | `port/ui-chat-views` | views for PR 2 to 5: staged pill stack, tool step window and fold, failed-tool badge, sections and chips, delegation card, judgment window, image strip | transcript and composer views |
| 7 | `port/ui-chat-attach` | CHAT-001 to CHAT-034, CHAT-211 to CHAT-230, APPA-098, APPA-213 | `+` menu, file tray (needs `/api/attachments`) |
| 8 | `port/ui-chat-timeline` | CHAT-151 to CHAT-161, CHAT-245 to CHAT-254 | timeline dock |
| 9 | `port/ui-chat-turn` | APPA-252, APPA-253, APPA-254, APPA-264 to APPA-266, APPA-289, APPA-296 to APPA-308, APPA-311, APPA-316 to APPA-319, APPA-322 to APPA-359, APPA-375, APPA-377, APPA-386, APPA-394 to APPA-397, APPA-401, APPA-403, APPA-404, CHAT-128, CHAT-130 | turn HUD, approvals, reconnect, slash commands |

## PR 1: transcript and composer

- JSON is `serde_json::Value` (its 128-level recursion limit makes deep nesting an error, not a
  crash). Kit candidate: `markdown::show` should return the clicked link instead of opening it;
  until then `ChatArea::ui` takes the transcript draw's egui `OpenUrl` commands back out and routes
  each through `AreaCtx::open_external` (refused: toast "Link not opened").
- `events.rs` parses one NDJSON line of the `ChatEvent` union (`chat_events.ts`); an unknown
  `type` is `ChatEvent::Unknown`, never a panic. `NdjsonSplitter` takes byte chunks and yields
  whole lines. `STREAM_DROPPED_NOTICE` is `stream_end.ts` byte for byte; a body that ends without
  a terminal event (`done`, `error`, `lane-error`, as `TERMINAL_EVENT_TYPES`) appends it.
- `transcript.rs` appends tokens to the live turn's `String`; settled turns keep their parsed
  markdown `Doc` and a generation counter, so a token re-lays only the live turn.
- `composer/` is the main prompt bar with a small API for the other bars: `Composer::new(ComposerOpts)`,
  `ui(&mut self, ui, running: bool) -> Option<ComposerAction>` (`Send(String)` or `Stop`),
  `text`, `set_text`. Enter sends, Shift+Enter is a newline, the field grows to 3 rows then scrolls.
- The `Engine` trait has no stream: `call` gives one reply with the whole body. The area feeds the
  body through `NdjsonSplitter`, so a streaming engine can push chunks into the same path later.
  Contract gap for the integration lead: a streaming call on `Engine`.

### Does not port yet

- Re-attach after a dropped stream (`ndjson_stream.ts` "re-attaching to the running turn" text,
  CHAT-128): no re-attach call on the engine yet. PR 9.
- Images, files, slash commands and the queue chooser on Send: PRs 2, 5, 7 and 9.

## PRs 2 to 5: pure models

Ported with their `*.test.ts` cases; golden JSON from bun scripts under
`native/fixtures/lucid-ui/chat/gen_*.ts`, which import the real TS module. Quirks the TS has are
kept and marked `// Quirk kept:` at the line. The TS HTML builders become plain-text label models
(egui draws text, nothing to escape). JS `toFixed` rounding (ties up) and UTF-16 lengths are
emulated where the TS output depends on them. `jsnum.rs` copies the private exact `to_fixed`
and `js_round` from `lucid-ui-kit/src/widgets/format.rs`; kit candidate: make those pub there
and delete the copy.

## PR 9: turn HUD, approvals, turn end

- `hud.rs`: the clock ticks from egui time (`ui.input(|i| i.time)`) with `request_repaint_after`, so
  kittest steps it. Phase lines are picked by the send sequence, not at random, so tests can name
  them. Output tokens use the `estimateTokens` count (UTF-16 units, like the JS regex).
- `approvals.rs`: answers go to `POST /api/chat/permission {id, optionId}`, fire and forget. Asks
  still open when a turn ends are denied with a null option. Website, local-file and command asks
  dock above the composer.
- `turn_end.rs`: reasoning block, no-response card, health note chip, reconnect banner text.
- Reconnect: a body with no terminal event re-attaches through `POST /api/chat/attach`, one try a
  second, 60 at most (`ndjson_stream.ts`). Reconnect checks `GET /api/chat/status` first.
- The bundled font has no emoji or dingbats; the HUD mark is painted.

### Left, with reason

- CHAT-130 (heartbeat, 45 s idle deadline): needs a streaming `Engine` call.
- APPA-296 (usage-limit card): needs the provider of the model (`providerForModel` over auth
  state) for `/api/accounts/after-limit`, and the account switch.
- APPA-377 (answer once, dismissed everywhere): no cross-surface bus in the Rust shell yet; replays
  of a known ask id are ignored.
- APPA-356, APPA-396 (lane turns): fleet lane attach belongs to the fleet plan.
- APPA-364 (tool step window): PR 6 views.
- APPA-350 Full detail: `Hud::set_detail(Detail::Full)` works; the area cannot read the setting.
- APPA-401: the composer row does not grow in kittest (Send's centre stays put at 1 to 6 lines),
  so the 3-row cap is unverified; the field's `max_height` uses `text_style_height`, which is
  taller than the laid-out line step (about 14.7 px).
- Not ported: no-response model-switch buttons, exec TLDR, Stop command and Restart agent rows,
  ETA and progress ring.
