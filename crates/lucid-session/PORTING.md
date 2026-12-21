# lucid-session porting notes

Base: `desktop/*.ts` at repo HEAD 83896e85. Dependency: `serde_json` (preserve_order) for JSON parsing and printing; no std equivalent. No async runtime: nothing here is inherently async I/O.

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

Test mapping: each `desktop/<m>.test.ts` maps to `tests/ts_<m>.rs` (Test's table lives with the tests).

`src/util.rs` holds JS-compatible helpers (UTF-16 caps, `\s` trim, `Number()`/`String()` of JSON values).

## Behavior notes

- Caps count UTF-16 units like JS `slice`. A cap landing inside a surrogate pair drops the whole pair (JS leaves a lone surrogate). Counters still count the dropped unit.
- Numbers: JS `number` is `f64`; JSON written by hand where `serde_json` would print `1.0` (session_steps, ailoc_log).
- chat_gate: `when_idle` blocks a thread (Condvar) instead of returning a Promise.
- chat_stream: only framing, heartbeat rule and failure path. Bun `Response`, `AbortSignal` and timers are not ported; the caller drives `tick` every `HEARTBEAT_CHECK_MS`.
- turn_recovery: no `AbortSignal`, no `ended` promise; `detach` is the abort path. `attach` adds the observer after replaying (a closure cannot re-enter the turn). `snowflake_next` is a process-local time-ordered 16-digit hex id, not omp's Snowflake format (`@oh-my-pi/pi-utils` has no Rust equivalent).
- turn_pending: `pending_snapshot` uses a stable insertion sort (NaN-safe). Non-object `u` reads as `{}` where TS would throw on null.
- subagent_activity: `Date.parse` handles ISO forms only (date-time without offset, lowercase `t`/`z` and non-ISO formats give 0). Runs sort byte-wise, not `localeCompare`. `try_parse_subagent_transcript` returns `None` where the TS parser throws (`null` JSON line, non-string truthy text); `list_subagent_runs` skips such runs like the TS catch. Paths join with `/`, no `..` normalization.
- session_steps: process-global state in a Mutex; `HOME` then `USERPROFILE` for the home dir.
- tool_input: BigInt and cyclic input cannot exist in `serde_json::Value`; those TS cases are not portable. Integer-valued floats (`1.0`) print as the input text, not as JS would.
- serde_json rejects a few things `JSON.parse` accepts (lone-surrogate escapes, numbers beyond f64, nesting over 128): such lines count as corrupt.

## Kept on purpose

- Every quirk of the TS, including `chat_bg` treating a JSON `null` file as default and ailoc `Number()` coercions.

## Not ported

- chat_stream: `Response`/`ReadableStream`/`AbortController` plumbing (Bun runtime).
- turn_recovery: `AbortSignal` wiring, `ended` promise.

## Test issue for the lead

`tests/ts_subagent_activity.rs::step_labels_clip_with_an_ellipsis_and_collapse_whitespace` builds text ending in 400 `z`. The TS `DEGENERATE_RUN` (`/(\S)\1{63,}/u`) matches it, so the label is the 49-char "model output degenerated (...)" line, not a 180-char clip. The test input is wrong, the port is right; use a varied tail (e.g. repeating "ab ").
