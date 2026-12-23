# lucid-features porting notes

Feature areas of the engine that do not touch omp (ADR-R001). Each TypeScript module is `src/<name>.rs`, its ported tests are `tests/ts_<name>.rs`, and `tests/differential.rs` replays outputs recorded from the real TypeScript. Regenerate the fixtures from the repo root with `bun native/crates/lucid-features/diff/gen.ts`.

`ask_lucid_screen` and `ask_lucid_briefing` were ported first and keep their tests inside the source file.

## Shared

- `src/js.rs` `parse_json`: `JSON.parse` for untrusted text. `serde_json` rejects an unpaired surrogate escape that JavaScript keeps, so a failed parse is retried with each one read as U+FFFD. `lucid-api/src/json.rs` and `lucid-jobs/src/goal_verdict.rs` hold private copies of the same fix-up; a public one in `lucid-base` would replace all three.
- `serde_json` still differs from `JSON.parse` on numbers beyond f64 (JS reads `Infinity`) and nesting deeper than 128: the whole document fails here.
- Lengths count UTF-16 units as in TS.

## ask_lucid_actions (`desktop/ask_lucid_actions.ts`)

- An `AskAction` is an enum of parameters plus `id`, `label`, `why` and `risk`. It serializes to the TS shape and has no `Deserialize`, so `validate_action` is the only way the engine builds one.
- The `lucid-actions` fence regex needs a back-reference, so `split_fenced` scans lines. `ask_lucid_followups` shares it. It is linear where the regex is quadratic on many unclosed openers.
- `KnownIds::images` is a count (TS `images?: number`, absent is 0).
- A lone surrogate inside a proposed text becomes U+FFFD (TS keeps it).
- `Debug` of actions and replies prints ids and lengths, not the texts.
- `lucid-ui/src/areas/ask_lucid/cards.rs` already carries the card side of the same labels (`Kind::label`, `Risk::label`, `setting_label`, detail rows). The UI crate does not depend on this one, so both exist.

Tests: 26 of the 38 in `ask_lucid_actions.test.ts` are ported (one more, "the brief teaches the block", in part: its `ASK_LUCID_SYSTEM` sentences). Not ported, because they test code that stays in TypeScript: the 7 other `answerAskLucid` service tests (`ask_lucid_service.ts` is a gate decision) and the 4 that read the sources of `dev.ts`, the renderer and the validator itself.

## ask_lucid_followups (`desktop/ask_lucid_followups.ts`)

- The module has no test file. The 6 "follow-up questions" tests of `desktop/renderer/lucid_recs.test.ts` are ported (the brief test against `ASK_FOLLOWUPS_BRIEF` alone; `followupRecs` is the UI's).
- Duplicate questions are compared with Rust `to_lowercase`, as TS `toLowerCase`.

## ask_lucid_features (`desktop/ask_lucid_features.ts`)

- TS `view?` and `setting?` are one `FeatureOffer`, so every entry has exactly one way in by type; the TS "explain it" row, which no entry reaches, is gone.
- `FeatureSignals.lanes` is a count.

Tests: 15 of the 24 in `ask_lucid_features.test.ts` are ported (one more, "the brief names the new kind", in part: without `ASK_LUCID_SYSTEM`). Not ported: 1 catalog test that reads `renderer/app.ts`, the 2 `rank` tests of `renderer/lucid_recs.ts` (only the question text is checked here), the 2 `answerAskLucid` service tests, and the 4 "confirm handler" source tests.
