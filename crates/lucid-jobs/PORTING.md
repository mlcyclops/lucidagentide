# lucid-jobs porting notes

## Sources (blob shas at the port base, `git rev-parse HEAD:<path>`)

| Rust | TS source | blob |
| --- | --- | --- |
| src/cron.rs | desktop/cron.ts | e91c7308a052da22f0b7978a08460f23e778e335 |
| src/goal_verdict.rs | desktop/goal_verdict.ts | b70f0b0039764371856de965c639e1a93aea8b65 |
| src/loop_budget.rs | desktop/loop_budget.ts | 5c0f514ecf4b78f7dd4edefb5156d1fed823331a |
| src/loop_estimate.rs | desktop/loop_estimate.ts | 371381322326fa576a1800d2812cf413ce740375 |

## Test mapping

The Test lane's `tests/MAPPING.md` was not on the branch when this was written; the lead folds it in here.

## Behavior notes

- cron: time functions are generic over `chrono::TimeZone`; the tz stands in for JS local time. `new Date(y,m,d,h,min)` is emulated by `resolve`: a repeated wall time takes the first occurrence, a time in a spring-forward gap shifts forward by the gap (offset before the gap). The 5 x 366 day horizon, the epoch-minute scan, the DST-gap hour jump and the repeated-hour skip are kept as in TS.
- Parsing quirks kept: `part.split("/")` uses only the first two pieces (`1/2/3` is `1/2`); `5/15` runs 5..hi; `1-5/0` and `*/0` are rejected; numbers are f64 like JS `Number` (huge digit strings fail the range check, no overflow); JS `\s`/`trim` whitespace set (includes U+FEFF, excludes U+0085) via `js::is_ws`; `*/1` counts as unrestricted, `*/2` does not; `7` becomes `0`.
- goal_verdict: the regex `\{[^{}]*"done"[\s\S]*?\}` is a hand-written equivalent (`find_json`, first `{` whose brace-free run holds `"done"`, ending at the first `}` after that run). `\b` is ASCII-word based like JS. `String(reason)` is emulated for null/missing (empty), bool, number (JS `Number#toString`), string, array (`join(",")`, null as empty), object (`[object Object]`).
- loop_budget: `normalize_budget` takes `f64`; the TS `unknown` coercion is a caller concern except strings, via `normalize_budget_str` (trim, empty is 0, decimal/exponent, 0x/0o/0b).
- loop_estimate: `estimate_goal_tokens(max_iters: f64)` and `estimate_goal_cost` flatten the TS option objects into arguments. NaN `cache_rate` propagates like `Math.min/max`. `format_usd`/`format_tokens` use `js::to_fixed` (ties away from zero, as JS `toFixed`, not Rust's ties-to-even) and `js::round` (`Math.round`).

## Preserved quirks

- `describeCron` on valid-but-odd input returns the trimmed raw expression.
- An empty `fields.minute` (only reachable by building `CronFields` by hand) returns `None` where JS would yield an Invalid Date.

## Not ported / known gaps

- `parseCron("constructor")` (any `Object.prototype` key) throws TypeError in JS (macro table lookup); Rust returns `None`.
- JSON differences (serde_json vs JSON.parse) in goal_verdict: serde_json rejects lone-surrogate `\uD800` escapes, numbers overflowing f64 (`1e999`) and nesting deeper than 128 where JS accepts them; these fall to the keyword heuristic. Exact JS `Number` text for integers above 2^53 follows the f64 value.
- `.slice(0,240)` counts UTF-16 units; when the cut splits a surrogate pair JS keeps a lone surrogate, Rust drops the whole character.
- `to_fixed`/`number_to_string` use exponent form from 1e21 like JS; Rust `{:e}` shortest digits are assumed to match V8's shortest round-trip digits.
- JS `toLowerCase` vs Rust `to_lowercase` are assumed equal for the keyword scan (both apply final-sigma rules).
- Non-finite `format_usd` input prints `$NaN`/`$Infinity` as JS does.

## Dependencies

- `chrono` (std, clock; no default features): local wall-clock arithmetic and `TimeZone` for the DST emulation.
- `serde_json`: a normal dependency (the spec listed it dev-only), because `parse_goal_verdict` needs `JSON.parse`.
- `chrono-tz` (dev only): named zones in DST tests.
