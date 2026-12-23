# Porting notes: lucid-attach

Rust port of pure TypeScript modules from `desktop/`. Library only; std plus `getrandom` (viz store ids) and
`flate2` (Office files), dev-dependency `serde_json` (fixtures). TS originals are unchanged and read-only.

## Modules

| Rust | TS source | `git rev-parse HEAD:<path>` |
| --- | --- | --- |
| `src/attach_kinds.rs` | `desktop/attach_kinds.ts` | cfd639ebe8e151ec4901f2168cd467c6b1d4fec8 |
| `src/fs_browse.rs` | `desktop/fs_browse.ts` | 1a10df7db6a2c374898191493fffd996abfe06b3 |
| `src/ooxml_text.rs` | `desktop/ooxml_text.ts` | 1025490c03d8d5a379f0e169983ddf594dfc10e5 |
| `src/preview_activity.rs` | `desktop/preview_activity.ts` | 187fed9d1754f3f0f2073752842901c2d84167f5 |
| `src/preview_inspect_relay.rs` | `desktop/preview_inspect_relay.ts` | 2c72bff7c4765304a857b9da8b93a581b2b80255 |
| `src/viz_artifact_gate.rs` | `desktop/viz_artifact_gate.ts` | 2a5222599df404c136f7f7d6e70bd377777ea5fb |

## Dependencies

- `getrandom`: the UUID v4 ids of `VizArtifactStore::with_system_clock` (`crypto.randomUUID` in TS). No uuid crate for 16 bytes.
- `serde_json` (dev only): reads the differential fixtures.
- `flate2` (already in the lock file, pure Rust `miniz_oxide` backend): raw DEFLATE; std has none. Tests use its encoder and CRC to build packages.
- No regex crate (the patterns are short, hand-matched), no path crate (Node `path.posix`/`path.win32` semantics must run on any host, so a minimal copy lives in `fs_browse.rs`), no async runtime (the relay promise is an `mpsc` channel).

## Ported

All exported functions, classes and constants of these modules, with the frozen signatures. Promise becomes
`mpsc::Receiver`; `FsDeps` closures become `&dyn Fn`; async `gateVizArtifact` becomes a sync `FnOnce` scan.

## Not ported

- `StagedAttachment`, `StageResult`, `AttachPolicyView` (TS interfaces belonging to `attachments.ts`, out of scope).
- `ATTACH_EXT` / `ATTACH_REFUSED_EXT` as keyed records: they are ordered slices (`ext_table`, `refused_table`).
- Malformed scan verdicts (`{}`, `{block: "no"}`): unrepresentable in the typed verdict.
- The renderer host samples are used only as test fixtures.

## Kept quirks and deliberate differences

- `format_bytes`: JS `toFixed` rounds exact ties up (1280 B is "1.3 KB", 10752 B is "11 KB"); Rust `{:.1}` is half-even. Reproduced by nudging an exact tie one ulp up (valid since the value is at least 1). Non-integer `n < 1024` prints like JS (`1.5 B`, exponent form below 1e-6, `-0` as `0`).
- `attach_ext`: leading-dot files (".bashrc") and trailing dots have no extension; only the last `/` or `\` segment counts, on every host.
- `fs_browse` `within`: tests `root + sep` as a prefix, so a drive or filesystem root (`C:\`, `/`) never contains its children (`C:\\` and `//` prefixes). Kept; managed roots at a drive root behave this way in TS too.
- `fs_browse` sort: `localeCompare` (ICU) is not reproducible. Rust sorts case-insensitively (Unicode lowercase), then lowercase before uppercase. Differs from ICU for punctuation, digits vs letters, accents and some scripts. Fixtures use names where both agree.
- `fs_browse` win32 path ops are a minimal hand copy of Node: drive, UNC and rooted forms, `.`/`..` collapse, trailing-separator keep in `join`. Drive-relative `C:foo` resolves to `C:\foo` (Node consults a per-drive cwd). Relative paths use `std::env::current_dir`.
- `fs_browse` default `readdir` returns empty on error (TS try/catch yields an empty listing); non-UTF-8 names are lossy.
- Relay truncation counts UTF-16 units like JS `slice`; a cut inside a surrogate pair drops the whole pair (JS would leave a lone surrogate, which a Rust `String` cannot hold).
- `artifact_shape_problem`: length in UTF-16 units; `trim` is Rust's, so a BOM-only artifact is non-empty here but empty in JS (`trim` strips U+FEFF).
- Store: TTL sweep is strict (`at < now - ttl`) in `i128`, so a clock below the TTL cannot underflow; insertion order kept in a `VecDeque`; a minted id that repeats keeps its original slot like a JS `Map`.
- `\b` in the TS regexes is ASCII word boundary (`[A-Za-z0-9_]`); the hand matchers do the same.

## Test mapping (TS test name to Rust test name)

31 TS tests across 4 files, all passing on base (`bun test`, 31 pass, 0 fail). One Rust test each, plus
characterization and differential tests. Rust totals: 31 ported, 23 characterization, 12 differential.

### desktop/fs_browse.test.ts -> tests/ts_fs_browse.rs (9)

| TS test | Rust test |
| --- | --- |
| null path lands on home and lists only sub-DIRECTORIES (no files, no dotfiles) | ts_fs_browse_null_path_lands_on_home_and_lists_only_sub_directories_no_files_no_dotfiles |
| can browse ABOVE home, up toward the filesystem root | ts_fs_browse_can_browse_above_home_up_toward_the_filesystem_root |
| parent of the filesystem root is null (top of the tree) | ts_fs_browse_parent_of_the_filesystem_root_is_null_top_of_the_tree |
| a non-existent / unreadable target falls back to home, never throws | ts_fs_browse_a_non_existent_unreadable_target_falls_back_to_home_never_throws |
| a target outside the allowed roots snaps back into the root | ts_fs_browse_a_target_outside_the_allowed_roots_snaps_back_into_the_root |
| never offers a parent above an allowed root | ts_fs_browse_never_offers_a_parent_above_an_allowed_root |
| navigation within an allowed root still works | ts_fs_browse_navigation_within_an_allowed_root_still_works |
| COMPUTER sentinel enumerates drives, with no parent | ts_fs_browse_computer_sentinel_enumerates_drives_with_no_parent |
| a drive root's parent is the COMPUTER level | ts_fs_browse_a_drive_roots_parent_is_the_computer_level_so_up_reaches_the_drive_list |

Real-temp-tree tests build their own tree under `std::env::temp_dir()` and remove it on drop.

### desktop/preview_activity.test.ts -> tests/ts_preview_activity.rs (6)

| TS test | Rust test |
| --- | --- |
| maps each preview tool title to a user-facing label | ts_preview_activity_maps_each_preview_tool_title_to_a_user_facing_label |
| also matches human-summarized titles omp may render | ts_preview_activity_also_matches_human_summarized_titles_omp_may_render |
| returns null for non-preview tools + isPreviewActivity mirrors it | ts_preview_activity_returns_null_for_non_preview_tools_is_preview_activity_mirrors_it |
| every kind has a non-empty label | ts_preview_activity_every_kind_has_a_non_empty_label |
| DRIFT GUARD | ts_preview_activity_drift_guard_the_by_kind_label_equals_what_the_title_path_produces_for_the_same_tool |
| an intent-shadowed title still yields nothing | ts_preview_activity_an_intent_shadowed_title_still_yields_nothing_which_is_why_the_by_kind_path_exists |

The TS key-set check (`Object.keys(PREVIEW_ACTIVITY)`) becomes "four kinds, four distinct labels" (the enum
replaces the record).

### desktop/preview_inspect_relay.test.ts -> tests/ts_preview_inspect_relay.rs (6)

| TS test | Rust test |
| --- | --- |
| enqueue, next, resolve round-trips the result | ts_preview_inspect_relay_enqueue_next_resolve_round_trips_the_result_to_the_tools_promise |
| FIFO across multiple commands; unique ids | ts_preview_inspect_relay_fifo_across_multiple_commands_unique_ids |
| commands are sanitized (string-only, length-capped) | ts_preview_inspect_relay_commands_are_sanitized_string_only_length_capped |
| carries structured action commands (P-PREVIEW.6c) | ts_preview_inspect_relay_carries_structured_action_commands_p_preview_6c_action_value_length_capped |
| abandon (timeout) drops a still-queued command | ts_preview_inspect_relay_abandon_timeout_drops_a_still_queued_command_and_resolves_its_waiter |
| resolve of an unknown/late id is a no-op (false) | ts_preview_inspect_relay_resolve_of_an_unknown_late_id_is_a_no_op_false |

TS asserts that non-string `what`/`action` are dropped; `Option<String>` fields cannot hold a non-string, so
the Rust tests assert unset fields stay `None`.

### desktop/viz_artifact_gate.test.ts -> tests/ts_viz_artifact_gate.rs (10)

| TS test | Rust test |
| --- | --- |
| a clean HTML game passes (every host sample) | ts_viz_artifact_gate_a_clean_html_game_passes_every_host_sample |
| P-WORLDS.GAMES3: every host sample is a whole document ... | ts_viz_artifact_gate_p_worlds_games3_every_host_sample_is_a_whole_document_under_the_cap_with_no_network_storage_eval_frame_or_external_url |
| a scanner block blocks, with its reason | ts_viz_artifact_gate_a_scanner_block_blocks_with_its_reason |
| a scan that throws, or answers nothing or malformed, blocks | ts_viz_artifact_gate_a_scan_that_throws_or_answers_nothing_or_malformed_blocks |
| shape problems block before any scan | ts_viz_artifact_gate_shape_problems_block_before_any_scan |
| ids are minted, expire after the TTL, and can be dropped | ts_viz_artifact_gate_ids_are_minted_expire_after_the_ttl_and_can_be_dropped |
| the oldest goes past the cap | ts_viz_artifact_gate_the_oldest_goes_past_the_cap |
| the default ids are unguessable UUIDs | ts_viz_artifact_gate_the_default_ids_are_unguessable_uuids |
| the ADR's CSP | ts_viz_artifact_gate_the_adrs_csp_nothing_but_inline_script_and_style_no_network |
| the artifact sits in a srcdoc child | ts_viz_artifact_gate_the_artifact_sits_in_a_srcdoc_child_sandboxed_to_scripts_only_attribute_escaped |

Adaptations: the host samples (`renderer/viz_sample_games.ts`) are not ported; `diff/gen.ts` writes them to
`fixtures/viz_samples.json` with `SAMPLE_MAX_BYTES`, and the TS regexes are hand-matched with ASCII word
boundaries. `validSample` (renderer) is not ported, so its `toBe(html)` assert is dropped. Malformed verdicts
(`{}`, `{block:"no"}`, `"pass"`) are unrepresentable in `Result<Option<ArtifactScanVerdict>, ()>`; only
`Ok(None)` and `Err(())` remain. Non-string shape inputs (`42`) collapse into `None`.

### Not in TS: tests/char_attach_kinds.rs (23) and tests/differential.rs (12)

attach_kinds has no TS tests; `char_attach_kinds_*` pin every public fn, both tables, the limits and the
edge cases. `diff_*` compare against `tests/fixtures/*.json` from `diff/gen.ts` (byte-stable, run twice).
Cases per public fn: attach_ext/kind/refusal 90 names, format_bytes 34 values, list_dir 53 trees (posix and
win32, managed roots), preview_activity 54 titles, relay 19 op scripts, gate 26 inputs, store 12 scripts,
frame doc 15 inputs.

Known divergences kept out of the fixtures, covered by their own `diff_*` test: lone-surrogate truncation
(cut before the pair) and a BOM-only artifact (JS `trim` strips U+FEFF, Rust does not).

## ooxml_text: differences

- `inflateRawSync(maxOutputLength)` is one `Decompress` call into a buffer of the declared size; the stream must reach its end inside it. The words after `could not be inflated:` are flate2's, not zlib's.
- `BoundedZip::read` borrows a stored entry instead of copying it; `names()` is an iterator.
- A row is built as cells arrive: tabs only ahead of a value (same text as `join` plus the trailing-tab trim, and empty cells cost nothing), and the row is refused as soon as its values pass `max_chars`. The TS builds the whole row first, so one huge shared string repeated across a row dies with `Invalid string length` there; here it is the ordinary character-budget error, also for a row that is never closed.
- Like the TS: CRCs are not checked, and a `<c t="s">` without a value names shared string 0 (`Number("") === 0`).
- Callers today: nothing yet (`attachments.ts` and `kgw_groom_job.ts` are not ported).

## Review notes (round 1, no blocking findings)

- win32 `resolve` of a rooted path without a drive (`\Users`) stays `\Users`; Node on a real Windows host prefixes the cwd drive. Only matters when the crate runs natively on Windows with such input; with `allowed_roots` it fails safe (snaps back to the first root).
- Host home: when neither HOME nor USERPROFILE is set, home is empty and resolves to the cwd; Node `os.homedir()` falls back to the passwd entry.
- Differential fixtures are split per module under `tests/fixtures/*.json` (plus `viz_samples.json`) instead of one `differential.json`; `tests/differential.rs` reads all of them.
- `VizArtifactStore::new` accepts an injected id minter (tests); production callers use `with_system_clock`, which draws a UUID v4 from the OS CSPRNG.
- A panic inside the scan closure of `gate_viz_artifact` propagates; the TS catches a throw. Callers must map a panic to `Err(())` to keep the gate fail-closed.
- Lexical root containment only (no realpath), identical to the TS: a symlink inside an allowed root can escape it, and root `/` or `C:\` never "contains" children because of the `root + sep` prefix test. Both kept on purpose.
