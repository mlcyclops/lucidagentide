# lucid-jobs porting notes

## Sources (blob shas at the port base, `git rev-parse HEAD:<path>`)

| Rust | TS source | blob |
| --- | --- | --- |
| src/cron.rs | desktop/cron.ts | e91c7308a052da22f0b7978a08460f23e778e335 |
| src/goal_verdict.rs | desktop/goal_verdict.ts | b70f0b0039764371856de965c639e1a93aea8b65 |
| src/loop_budget.rs | desktop/loop_budget.ts | 5c0f514ecf4b78f7dd4edefb5156d1fed823331a |
| src/loop_estimate.rs | desktop/loop_estimate.ts | 371381322326fa576a1800d2812cf413ce740375 |
| src/report_store.rs | desktop/report_store.ts | 830a6075fea04eecb896c5651bb5dae4add3eb10 |
| src/loop_preflight.rs | desktop/loop_preflight.ts | 385e9315fcb714e21c0092dc0e0a0c53bcb2a3ec |
| src/goal_memory.rs, src/plain_dir.rs | desktop/goal_memory.ts at commit 8a556f345 | 92b7ccc5ec13f6056e9788f426310788c5510eba |
| src/loop_runlog.rs | desktop/loop_runlog.ts | 45245b3ff543f5766bf02b3e540f4c32680ed549 |
| src/loop_report.rs | desktop/loop_report.ts | 513df90415a48a8a66fb71b4b4af4d02bc988496 |

## Test mapping

Process note: the tests were not shown failing first. Impl committed the src (148511b6) before the Test commit (ccf7980f) landed, a lane race, so there is no red run against a skeleton.
`ts_<file>_<test name>` ports one TS test. `char_` tests pin behavior the TS tests do not cover. Differential
cases come from `diff/gen.ts` (>= 10 per public function, see counts below).

### desktop/cron.test.ts -> tests/cron.rs

| TS test | Rust test |
| --- | --- |
| parseCron: accepts lists, ranges, steps and macros; Sunday is 0 or 7 | `ts_cron_parse_cron_accepts_lists_ranges_steps_and_macros_sunday_is_0_or_7` |
| parseCron: refuses malformed input | `ts_cron_parse_cron_refuses_malformed_input` |
| nextFire: weekdays at 02:00 | `ts_cron_next_fire_weekdays_at_0200_friday_then_monday_and_no_refire_at_the_minute` |
| nextFire: */15 inside 9-17 | `ts_cron_next_fire_quarter_hours_inside_9_to_17_roll_to_next_day` |
| nextFire: month ends, Feb 29, Feb 30 | `ts_cron_next_fire_month_ends_leap_year_and_impossible_feb_30` |
| nextFire: dom OR dow | `ts_cron_next_fire_dom_or_dow_when_both_restricted` |
| DST: spring forward | `ts_cron_dst_nights_spring_forward_0230_job_fires_once_at_next_existing_minute` |
| DST: fall back | `ts_cron_dst_nights_fall_back_0130_job_fires_once_and_next_is_a_day_later` |
| DST: hourly across both nights | `ts_cron_dst_nights_hourly_across_both_nights` |
| describeCron | `ts_cron_describe_cron_names_builder_shapes_and_falls_back_to_expression` |

The TS DST tests guard on `tzHonored`; Rust uses the jiff bundled tzdb so the guarded asserts always run.

### desktop/goal_verdict.test.ts -> tests/goal_verdict.rs

| TS test | Rust test |
| --- | --- |
| strict JSON done=true | `ts_goal_verdict_strict_json_done_true` |
| strict JSON done=false (embedded in prose) | `ts_goal_verdict_strict_json_done_false_embedded_in_prose` |
| only literal true counts as done | `ts_goal_verdict_only_literal_true_counts_as_done` |
| empty reply | `ts_goal_verdict_empty_reply_not_done` |
| whitespace reply | `ts_goal_verdict_whitespace_reply_not_done` |
| malformed JSON never throws | `ts_goal_verdict_malformed_json_never_throws_not_done` |
| rambling with no verdict | `ts_goal_verdict_rambling_with_no_verdict_not_done` |
| clear pass language | `ts_goal_verdict_clear_pass_language_done` |
| pass AND fail mentioned | `ts_goal_verdict_pass_and_fail_mentioned_not_done` |
| non-zero exit | `ts_goal_verdict_non_zero_exit_not_done` |


### desktop/loop_budget.test.ts -> tests/loop_budget.rs

| TS test | Rust test |
| --- | --- |
| addTurnSpend: sums cost and counts turns | `ts_loop_budget_add_turn_spend_sums_per_turn_peak_cost_and_counts_turns` |
| addTurnSpend: context is a peak | `ts_loop_budget_add_turn_spend_context_tokens_are_a_peak_never_summed` |
| addTurnSpend: non-finite / negative as zero | `ts_loop_budget_add_turn_spend_non_finite_or_negative_usage_folds_in_as_zero` |
| addTurnSpend: pure | `ts_loop_budget_add_turn_spend_is_pure` |
| overBudget: trips at or above cap | `ts_loop_budget_over_budget_trips_at_or_above_a_positive_cap` |
| overBudget: non-positive cap | `ts_loop_budget_over_budget_non_positive_cap_never_trips` |
| normalizeBudget: positive, rounds to cents | `ts_loop_budget_normalize_budget_accepts_positive_amount_rounds_to_cents` |
| normalizeBudget: zero / negative / junk | `ts_loop_budget_normalize_budget_zero_negative_junk_is_zero` (`undefined` becomes NaN) |

### desktop/loop_estimate.test.ts -> tests/loop_estimate.rs

| TS test | Rust test |
| --- | --- |
| estimateGoalTokens: scales linearly | `ts_loop_estimate_estimate_goal_tokens_scales_linearly` |
| estimateGoalTokens: clamps 1..20 | `ts_loop_estimate_estimate_goal_tokens_clamps_to_1_through_20` |
| formatTokens: compact form | `ts_loop_estimate_format_tokens_compact_human_form` |
| estimateGoalCost: no cache | `ts_loop_estimate_estimate_goal_cost_no_cache_net_equals_full` |
| estimateGoalCost: cache discounts input | `ts_loop_estimate_estimate_goal_cost_cache_discounts_input_only` |
| estimateGoalCost: scales and clamps | `ts_loop_estimate_estimate_goal_cost_scales_with_iterations_and_clamps` |
| formatUSD: whole cents | `ts_loop_estimate_format_usd_rounds_to_whole_cents` |

### desktop/loop_report.test.ts -> tests/ts_loop_report.rs

All 25 TS tests, `ts_loop_report_<describe>_<name>`. `char_` tests: redacting `Debug`, the spend row and cap, the
"more" rows past 50, a UTF-16 cut through a surrogate pair. Differential cases: `diff/cases_loop_report.ts`
(`report_*` sections: fixed edge inputs plus seeded random text for the URL, stall and tool-name scanners).

### desktop/loop_runlog.test.ts -> tests/ts_loop_runlog.rs

All 13 TS tests, `ts_loop_runlog_<describe>_<name>`. `char_` tests: a lone surrogate escape, redacting `Debug`.
Differential cases: `diff/cases_loop_runlog.ts` (`runlog_parse`: coerced and malformed lines; `runlog_record`).

### desktop/goal_memory.test.ts, goal_memory_files.test.ts -> tests/ts_goal_memory.rs, tests/ts_goal_memory_files.rs

At commit 8a556f345 (ADR-0845): 13 + 19 tests of `goal_memory.test.ts` and 8 of `goal_memory_files.test.ts`,
`ts_goal_memory_<area>_<name>`; tests that differ only in the file they use are joined. The 13 are in
`ts_goal_memory.rs`, the FIFO test there is `char_goal_memory_a_fifo_never_blocks_a_read_or_an_append`. The three
moves without hard links are unit tests in `src/plain_dir.rs`, where the rename and write calls can be replaced.
`char_` tests: the delete guard, traversal, the 1200-unit summary cut, listing order and limit, the run log (order,
size cap), a relative workspace, a linked home `.omp`, names, and each folder on the way swapped for a link while every
call runs. Differential cases: `diff/cases_goal_memory.ts` (`goal_parse`, `goal_summary` on any platform; `goal_files`,
`goal_ops` unix only). `tests/goal_memory_races.rs` moves one report
20,000 times while two threads list it, and while a second process moves it as this store does, with link and unlink, or
with rename. On macOS, link and unlink beside a lookup can leave the removed name resolving though no folder lists it;
the test renames such a file away and back. On Windows, junctions and linked files stand in for the links, and a held folder is turned into a junction.
Until the original reaches this branch, generate the cases with
`GOAL_MEMORY_TS=<checkout of 8a556f345>/desktop/goal_memory.ts bun native/crates/lucid-jobs/diff/gen.ts`.

### desktop/loop_preflight.test.ts -> tests/ts_loop_preflight.rs

All 21 TS tests, `ts_loop_preflight_<area>_<name>`. `char_` tests: redacting `Debug`, a model reply with a lone
surrogate. Differential cases: `diff/cases_loop_preflight.ts` (`preflight_spec`, `preflight_system`,
`preflight_history`, `preflight_reply`).

### Differential (tests/differential.rs, tests/fixtures/differential.json)

Regenerate from the repo root: `bun native/crates/lucid-jobs/diff/gen.ts`. f64 results compare bit for bit.

| Rust public function | Test | Fixture section | Cases |
| --- | --- | --- | --- |
| `parse_cron` | `diff_cron_parse` | `cron_parse` | 63 |
| `next_fire`, `next_fire_from` | `diff_cron_next_fire`, `diff_cron_next_fire_from` | `cron_next` | 77 (UTC, New York, London, Kolkata, Lord Howe incl. DST gaps and repeats) |
| `fires_between` | `diff_cron_fires_between` | `cron_fires` | 30 |
| `describe_cron` | `diff_cron_describe` | `cron_describe` | 33 |
| `parse_goal_verdict` | `diff_goal_verdict` | `goal_verdict` | 72 |
| `add_turn_spend` | `diff_add_turn_spend` | `budget_add_turn` | 39 |
| `over_budget` | `diff_over_budget` | `budget_over` | 16 |
| `normalize_budget` | `diff_normalize_budget` | `budget_normalize` | 22 |
| `normalize_budget_str` | `diff_normalize_budget_str` | `budget_normalize_str` | 33 |
| `estimate_goal_tokens` | `diff_estimate_goal_tokens` | `estimate_tokens` | 17 |
| `estimate_goal_cost` | `diff_estimate_goal_cost` | `estimate_cost` | 19 |
| `format_usd` | `diff_format_usd` | `format_usd` | 24 |
| `format_tokens` | `diff_format_tokens` | `format_tokens` | 35 |

`new_loop_spend` and the `*_PER_ITER` consts are covered by `char_loop_budget_new_loop_spend_is_zeroed` and
`char_loop_estimate_constants`. Known exotic cases deliberately in the fixture so Impl must decide: `\b` is ASCII only
in JS (`"\u00e9passed"`), `-0` printing in `format_tokens`, `Math.max/min` NaN propagation in the cache rate,
`String()` of array, object and big-number reasons, `Number(" 2.5 ")` text coercion, nbsp in cron whitespace.
Fixture cases using `\ufeff`, `\u0130`, `\u01c4`, `\u212a` in `goal_verdict` pin JS `toLowerCase` and `trim` behavior.

### desktop/report_store.ts -> tests/report_store.rs

The TS module has no tests. The `char_` tests cover the slug, the listing (title and file-name patterns, order, limit), traversal rejection, the size cap, a FIFO, and archive / restore / delete. Differential: `brief_save` (16), `brief_list` (24), `brief_ops` (15), unix only, over `diff_brief_save`, `diff_brief_list`, `diff_brief_ops`.

## Behavior notes

- cron: time functions take `&jiff::Zoned`; its time zone stands in for JS local time. `new Date(y,m,d,h,min)` is emulated by `at` (jiff `compatible` disambiguation): a repeated wall time takes the first occurrence, a time in a spring-forward gap shifts forward by the gap (offset before the gap). The 5 x 366 day horizon, the epoch-minute scan, the DST-gap hour jump and the repeated-hour skip are kept as in TS.
- Parsing quirks kept: `part.split("/")` uses only the first two pieces (`1/2/3` is `1/2`); `5/15` runs 5..hi; `*/5/2` parses as `*/5`; `1-5/0` and `*/0` are rejected; numbers are f64 like JS `Number` (huge digit strings fail the range check, no overflow); JS `\s`/`trim` whitespace set (includes U+FEFF, excludes U+0085) via `js::is_ws`; `*/1` counts as unrestricted, `*/2` does not; `7` becomes `0`.
- goal_verdict: the regex `\{[^{}]*"done"[\s\S]*?\}` is a hand-written equivalent (`find_json`, first `{` whose brace-free run holds `"done"`, ending at the first `}` after that run). `\b` is ASCII-word based like JS. `String(reason)` is emulated for null/missing (empty), bool, number (JS `Number#toString`), string, array (`join(",")`, null as empty), object (`[object Object]`).
- loop_budget: `normalize_budget_str` accepts 0x/0o/0b integers like JS `Number()`. `normalize_budget` takes `f64`; the TS `unknown` coercion is a caller concern except strings, via `normalize_budget_str` (trim, empty is 0, decimal/exponent, 0x/0o/0b).
- loop_estimate: `estimate_goal_tokens(max_iters: f64)` and `estimate_goal_cost` flatten the TS option objects into arguments. NaN `cache_rate` propagates like `Math.min/max`. `format_usd`/`format_tokens` use `to_fixed` (ties away from zero, as JS `toFixed`, not Rust's ties-to-even) and `js::round` (`Math.round`).

- report_store: `BriefStore::under_home(home)` replaces the module constant built from `homedir()`; the caller resolves the home folder (`USERPROFILE` only on Windows). The `archived` boolean is the `Shelf` enum. Writes, moves and deletes return `io::Result` where the TS returns `null` / `false`.
- report_store, stricter than TS: `save` writes a temp file and moves it to its name with a rename that replaces nothing (the file is 0600; whatever is at the name is `AlreadyExists` and stays, where the TS writes over a brief), so the caller takes another id. `list` and `read` take regular files of at most `MAX_BRIEF_BYTES` (8 MiB) only, opened `O_NONBLOCK` on Linux and macOS so a FIFO cannot block them; Windows relies on the type check. Equal modification times list by name (TS: filesystem order). A non-UTF-8 file name is skipped (TS skips it too: the decoded name does not open).
- report_store, stricter than TS: stores refuse links. The home folder and `~/.omp` may be links (dotfiles setups); `lucid-briefs`, `archived` and any folder below them must not be, and files are not opened through one (`O_NOFOLLOW` on Linux and macOS, a look before the open elsewhere). Archive and restore never replace a file: a taken name is `AlreadyExists`. On Linux and macOS it is one rename; elsewhere, and where the filesystem has no such rename, hard link then unlink (TS), or a claimed name then rename where it has no hard links. Link then unlink beside a listing can leave macOS resolving the removed name, which then blocks the move back. `BriefRecord` `Debug` leaves out the title.
- report_store: root containment is kept as in the original; links are refused separately. A title cut that splits a surrogate pair drops the character. `BriefStore` with a non-UTF-8 home path refuses every file operation and lists nothing.

- loop_report: the regexes are written out by hand (`.?` in `web.?search` takes one UTF-16 unit, `\b` after `rm` is ASCII). `render_blocks`, `bar` and the Mermaid helpers take typed values; TS default arguments (`cap` 50, `width` 20, `yTitle` "Count") are passed by the caller. Counts are `u32` (saturating in `parse_numstat`, where JS adds doubles). Tool tallies are a `Vec<(String, u32)>` in first-seen order; JS would list an integer-like tool name ("7") first among equal counts. `LoopBlock`, `LoopError`, `IterStat` and `LoopMetrics` have hand-written `Debug` that leaves out free text. Report text is handled as in the original.

- loop_runlog: lines are read with `lucid_policy::json::Value` (a lone surrogate becomes U+FFFD; `serde_json` would drop the line). `run_record_line` writes what `JSON.stringify` writes, except that JS lists integer-like `toolsByType` keys first. A parsed record holds `toolsByType` values already coerced with `Number(v) || 0` (the TS keeps them raw and coerces in `aggregateRuns`), so it merges in first-seen order where JS moves index keys (an array `toolsByType`) first. An object with its own `toString` key as `outcomeReason` skips the line in JS; here it prints `[object Object]`. `normalize_budget_str` now shares the `Number()` emulation (`js::string_to_number`).

- goal_memory: `GoalStore::new(workspace)` replaces the `workspace` argument (a relative path is made absolute once), and `with_home` the call to `homedir()`: the caller resolves the home folder. Where the TS returns `null` / `false` the store returns `io::Result`; the two memory appends stay best effort and take a `GoalVerdict`. `archived` is the `Shelf` enum.
- goal_memory: which files count and how they are read and written is as in the original (ADR-0845). `plain_dir` holds the folder open and every call is relative to it: the `openat` family on Unix, `NtCreateFile` and `NtSetInformationFile` with a root directory on Windows, where no link on the way is followed either. Stricter than the original: an id has to be part of one file name, new files are private to the user (0600) and synced, and a name that cannot be looked at is not written.
- goal_memory, moves: archive and restore never replace a file and never leave a report without a name. On Unix they are one rename (`renameat2` / `renameatx_np` without replacing). On Windows, where a rename joins two names of one file, a synced copy (bytes, mode, times) takes the new name in one step and the old file is then removed; both are held so that no other process moves or removes them meanwhile, and for that moment both shelves list the report. On a Unix file system without such a rename the file is copied too, and the old name removed if it is still the file that was copied; two different files stay as they are. Changes of reports take one lock, in the process and, on Unix, on the loops folder.
- goal_memory, a report with a name on both shelves (a store that moves with link and unlink has both for a moment): the list shows it in the archive only. Stricter than the original: listing changes no file. The next archive, restore or delete of that report removes the active name once the file has been left alone for a minute, and is refused before that.
- goal_memory: the lists hold one file's text at a time and list equal times by name. `GoalMemory` `Debug` leaves out both paths, which hold the goal; on Windows `path` is the canonical (`\\?\`) form. A run log window that starts on a line keeps that line. A report's id is the file name up to its first `-`.
- goal_memory dependencies: `rustix` (Unix) and `windows-sys` (Windows) for calls relative to a folder, `winapi-util` (Windows) for the link count and file identity. All were already in the lock file.

- loop_preflight: `scopeOk` is "scope is not blank" (both branches of the TS conditional say that). `relevant_prior_runs` returns borrowed records; the TS default limit (3) is the caller's. `parse_preflight_json` uses `lucid_policy::json::Value` (lone surrogates become U+FFFD; nesting past 512 is refused). `PreflightSpec` and `MaturedFields` have hand-written `Debug` without any text. The suggested command is model output; nothing here runs it.

## Preserved quirks

- `describeCron` on valid-but-odd input returns the trimmed raw expression.
- An empty `fields.minute` (only reachable by building `CronFields` by hand) returns `None` where JS would yield an Invalid Date.

## Not ported / known gaps

- goal_verdict reads the reply with `lucid_base::json::parse`: a lone surrogate escape reads as U+FFFD, like `JSON.parse`. A number past a double (`1e999`) or nesting past 127 cannot be held, and the reply is "not done" without the keyword guess (JS would read it, and could say done). Exact JS `Number` text for integers above 2^53 follows the f64 value.
- `.slice(0,240)` counts UTF-16 units; when the cut splits a surrogate pair JS keeps a lone surrogate, Rust drops the whole character.
- `number_to_string` uses exponent form from 1e21 like JS; Rust `{:e}` shortest digits are assumed to match V8's shortest round-trip digits. `to_fixed` is `lucid_base::number::to_fixed`.
- JS `toLowerCase` vs Rust `to_lowercase` are assumed equal for the keyword scan (both apply final-sigma rules).
- `Number("0x...")` above 2^53 in `normalize_budget_str` rounds once per digit step, which may differ from JS rounding.
- JS `new Date(y,...)` maps years 0..99 to 1900+y; not ported.
- Non-finite `format_usd` input prints `$NaN`/`$Infinity` as JS does.

## Dependencies

- `jiff` (std, bundled tzdb; no default features): `Zoned` and `TimeZone` for the DST emulation and named zones in tests. Replaces chrono and chrono-tz (RUSTSEC-2026-0543, RUSTSEC-2026-0555, both unmaintained). MIT OR Unlicense.
- `serde_json` (feature `float_roundtrip`): a normal dependency (the spec listed it dev-only), because `parse_goal_verdict` needs `JSON.parse`; the feature makes number parsing correctly rounded like JS `Number`.

## Goal loops and scheduled runs (`src/run/`)

Not line-for-line ports: the loop of `runGoal` and `checkGoal` (`desktop/acp_backend.ts`), the list of `desktop/automations.ts`, and a timer in place of the 30 second tick. Nothing calls them yet; the engine routes come with the Rust engine. The design (who owns a run when the window closes, omp ends, the engine ends, the machine sleeps, two engines share a folder) is the module text of `src/run/mod.rs`.

| Rust | TS source | Tests |
| --- | --- | --- |
| `run/goal.rs` | `runGoal`, `checkGoal`, `cancelGoal` | `tests/run_goal.rs` (14) |
| `run/proof.rs` | none | `tests/run_proof.rs` (13) |
| `run/owner.rs` | none | `tests/run_goal.rs` (`one_workspace_has_one_run`, `a_run_that_ended_by_itself_is_not_found_as_cut_off`) |
| `run/automations.rs` | `automations.ts` (store, `isDue`, `nextDueAutomation`) | `tests/run_schedule.rs`, `ts_automations_*` port `automations.test.ts` |
| `run/timer.rs` | `startAutomationScheduler`, `tickAutomations` | `tests/run_schedule.rs`, `the_timer_*` |
| `run/omp.rs` | none: the loop on `omp_start`, `agent_turn` and `short_answers` | not run yet, see below |

Intended differences, all stricter than the original or kept as in the original where not listed:

- A run needs a budget of at least a cent; `Refused::NoBudget` otherwise (`a_run_without_a_budget_is_refused_and_nothing_starts`). The agent of a run is an omp started for the run with the budget as `--max-cost` (`Launch::max_cost_cents` in `lucid-models/src/omp_start`), so omp itself sends no model request once it is spent.
- Spend is the cost omp reports for the session, counted once (`what_omp_reports_as_the_sessions_cost_is_counted_once`).
- A verification command counts by the tool calls omp reports (`run/proof.rs`), and the checker, which has no tools, has to agree (`a_command_counts_only_by_the_run_omp_reported`).
- A loop asks nobody: what the judge of the chat would ask a person is refused. There is no permission mode of its own for a loop.
- One run per workspace, by an operating system lock in the engine's data folder; a run whose engine ended is found by the next claim (`one_workspace_has_one_run`).
- A schedule needs a budget to be switched on, and runs only as it was when it was switched on in this app (`only_a_schedule_switched_on_here_and_unchanged_since_is_due`). The list is written whole (temporary file and rename).
- The list is in the workspace, where the agent can write. So when a schedule ran last is kept in the engine's data folder too, and the time in the list can only put a run off (`the_list_cannot_say_that_a_schedule_has_not_run`). An id that is in the list twice does not run (`an_id_that_is_in_the_list_twice_does_not_run`), and a deleted schedule that is written back is switched off (`a_deleted_schedule_that_is_written_back_is_switched_off`).
- A change of the list takes a lock in the data folder, so two engines do not overwrite each other (`changes_at_the_same_time_are_all_kept`).
- The two prompt sentences that had a long dash have a colon.
- When omp ends during a run the run ends with `loop error` and its report.

Not ported, open:

- `omp.rs` compiles and is not run by a test: no run with the real omp or the scripted one yet, so no comparison of events with recorded runs of the original.
- Schedules of built agents (`kind: "agent"`) are listed and never due. `job_scheduler.ts` (lane jobs) and `checker_model.ts` (which model checks) are not ported; a lane job source would implement `timer::Source`.
- The lines-changed figure of the report needs the host's git (`Host::lines_changed`); without it the report says none.
- The dial is handed to the host (`AgentAsk::dial`) and blocked calls come back through `Agent::blocks`; the judge that uses them is `port/turn-judge`.

## Scheduled jobs (`src/scheduled/`)

The group `jobs`: the store, claim and scheduler of `desktop/scheduled_jobs.ts` and `job_scheduler.ts`, the arm signature of `job_wake.ts`, the OS tasks of `os_schedule.ts` and `job_os_task.ts`, and the report of `job_report.ts`. It changes owner together with `fleet` and `fleet-goal`.

| Rust | Compared with TypeScript in |
| --- | --- |
| `scheduled/store.rs`, `scheduled/scheduler.rs` | `tests/ts_once_per_due.rs` |
| `scheduled/arm.rs` | `tests/ts_job_arm.rs` |
| `scheduled/os_schedule.rs`, `scheduled/os_task.rs` | `tests/ts_os_tasks.rs` |
| `scheduled/report.rs` | `tests/ts_job_report.rs` |
| the routes (`lucid-engine`, `src/jobs/`) | `lucid-engine/tests/real_jobs.ts` |

Stricter than TypeScript: a list that exists and cannot be read is never written over (TypeScript replaces it). A lone surrogate in a signed text makes that job read as edited.

Not in the group: automations (a run is a goal loop on the main chat or an agent run, and neither is in Rust) and `/api/engine/shutdown`.
