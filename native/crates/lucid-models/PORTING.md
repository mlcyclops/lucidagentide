# lucid-models porting notes

Rust port of `desktop/*.ts` modules: acp, acp_client_caps, claude_releases, engine_discovery, engine_launch,
lane_review_model, local_providers, local_providers_runtime, market_config, model_pricing, model_roles, omp_bin,
result_window (with result_window_overlay), usage_meter. Library only, no async. Regenerate the differential fixture
from the repo root with `bun native/crates/lucid-models/diff/gen.ts` (deterministic; on Linux or macOS, because
engine_launch records POSIX paths). Checks: `from native/: cargo fmt -p lucid-models --check && cargo clippy -p lucid-models --all-targets -- -D warnings && cargo test -p lucid-models`, then regenerate and `git diff --exit-code tests/fixtures`.

On a branch without P-MODEL.13 (`desktop/claude_releases.ts`, commit d56159d3, not yet in staging) the generator
cannot run as is: take `claude_releases.ts` and `model_pricing.ts` from d56159d3 for the run, then restore them.

## Source modules

| module | TS path | git hash-object |
| --- | --- | --- |
| acp_client_caps | desktop/acp_client_caps.ts | a60a041918731bb77622e484ddc8b0f6f1725900 |
| claude_releases | desktop/claude_releases.ts | c2aa64c60769515a59244ed67336529073de8376 |
| engine_launch | desktop/engine_launch.ts | 3a1b80b4a90c66b7b2c8ed0ccf782ab7fd2a56b5 |
| lane_review_model | desktop/lane_review_model.ts | ede07831f0dd6625ed2c2ae408b536fc1360064f |
| local_providers | desktop/local_providers.ts | 1271580cd255df187969cc05b1ab5485d4a72dfc |
| market_config | desktop/market_config.ts | 457fb82ae3f7b080039805259279da5b2135450e |
| model_pricing | desktop/model_pricing.ts | 501365dd552a9a11d0a6ed6d554956c353da8504 |
| model_roles | desktop/model_roles.ts | 120ca9607ba63b77e48d41ce25142f908ba669ff |
| acp | desktop/acp.ts | 4289e6ee1ec6b2fc6332e674e16313a93cd63899 |
| engine_discovery | desktop/engine_discovery.ts | 078a85a3c49707a8a3fbfe751f9a943d0a6d9b71 |
| local_providers_runtime | desktop/local_providers_runtime.ts | edf2e9e1bb270482c2698330348e7a2edc61bc1e |
| omp_bin | desktop/omp_bin.ts | 0fff62d17072b1a49e4463de05d98d67b0b1c456 |
| result_window | desktop/result_window.ts | c166aeef3482c421fde6dd8e1b4aab0544055153 |
| result_window_overlay | desktop/result_window_overlay.ts | e33970d78339a8475929ca93605e4d955fe860e0 |
| usage_meter | desktop/usage_meter.ts | c56e856d27a4003ef7a842a818a2a372a499ff7d |
| omp_start | desktop/acp_backend.ts (in part), desktop/start_folder.ts and desktop/omp_bin.ts of #1173 | f44679ab67a1b8704c15d43aae2d8a67b910d8e9 |
| short_answers | desktop/acp_backend.ts (in part) | f44679ab67a1b8704c15d43aae2d8a67b910d8e9 |

## Dependencies

- `serde_json` (feature `float_roundtrip`): acp_client_caps takes an untrusted wire object (TS `unknown`), local_providers parses an untrusted `/models` body, model_roles quotes ids with JSON.stringify rules. `float_roundtrip` keeps parsed numbers bit-exact, as JS parses them.
- `url`: WHATWG URL parsing for hostFromBaseUrl, baseUrlOrigin, providerModelsUrl and egressProposal (IDNA, IPv4 shorthand and hex forms, default-port elision). Hand parsing would diverge from `new URL`.
- `regex`: the model_pricing table, the inline-secret shapes, the hunk header and `\p{C}`. JS `\b` is ASCII, so patterns use `(?-u:\b)`; JS `\d` is written `[0-9]`; JS `\s` in the bearer pattern is spelled out.

- `jiff`: RFC 3339 reset times (usage_meter) and the ACP log's timestamps. Already in the workspace lock.
- `lucid-vault`: which names a provider key or a workspace secret may have, and the reader of `.env` files (omp_start).
- `serde_json` also enables `preserve_order` (local_providers_runtime rewrites the user's file).

## src/js.rs (private)

JS string semantics the TS relies on: `trim` (strips U+FEFF, not U+0085, unlike `str::trim`), `len16` (UTF-16 length) and `head16` (`slice(0, n)` by UTF-16 units). Used by market_config, local_providers and lane_review_model.

## Behavior notes

- local_providers: a provider with `ompProvider == "constructor"` is always skipped as "duplicate provider id" by toOmpConfigOverlay and toOmpRuntimeOverlay (TS tests `providers[id]` on a plain object, which hits Object.prototype). Rust: `is_taken`.
- lane_review_model unquoteGitPath works on UTF-16 units: after `\` plus an octal digit it skips up to three units even if fewer are octal digits; a trailing `\` yields a NUL byte; a leading BOM is stripped as TextDecoder does.
- lane_review_model selectInHunk: NaN maxRows means no cap (Math.max(1, NaN) is NaN).
- firstLine sorts by `new ?? old` per row, so a removed row's base number can win over a larger worktree number the label shows.
- providerModelsUrl uses the raw trimmed string, not the parsed URL (case and query kept).
- discoveryHeaders sends `authorization: Bearer` for `basic` auth too.
- model_roles: an empty-string heavy model behaves like none.
- More per-module detail in the sections below.

## Not exact (known divergences)

- Lone UTF-16 surrogates cannot be represented in a Rust `String`. quoteRow's 400-unit clip that cuts a surrogate pair yields U+FFFD instead of a lone surrogate. None are in the fixtures.
- `\p{C}` in parseDiscoveredModels: the unassigned (Cn) set depends on the Unicode version of regex-syntax versus Bun's ICU.
- newLocalProviderId: `to_base36` is exact below 2^53; larger values are best effort (the fixture pins 1e21 against JS output only where it matches).
- Hunk line numbers beyond u64 saturate; JS loses precision above 2^53 anyway.
- engine_launch joins with `std::path`, so separators follow the host OS as node:path does; platform "win32" only changes the `.exe` suffix. A joined result never keeps a trailing slash (no caller produces one). The differential and the recorded POSIX tests run off Windows only.
- Dropped unrepresentable TS branches in validateLocalProvider: non-boolean `enclave`, api/authKind/zone values outside the enums, and a non-boolean `supportsReasoningEffort`.
- JS toLowerCase/toUpperCase vs Rust to_lowercase/to_uppercase are assumed equal for the inputs covered (Kelvin sign, dotless and dotted i, sharp s are in the fixtures).
- Objects: TS `Record` insertion order is not kept; Rust uses BTreeMap (sorted keys). Differential compares parsed JSON.

## Not ported

- local_providers.test.ts "settings persistence" (5 tests): they go through settings_store.ts.
- acp_client_caps tests that read acp_backend.ts and fleet_lanes.ts source text (5 cases).
- model_roles tests needing omp `Settings.loadReadOnly` and `resolveRoleChain` (3 tests); the overlay YAML is pinned by characterization tests instead.
- lane_review_model: nothing skipped.
- claude_releases: cmpClaudeVersion, newestAtOrBelow and claudeVersionLabel. Outside the module only the picker's hover card uses them, and it is not ported yet. claude_releases.test.ts is covered by the differential cases; its two ctxWindow tests belong to tools/session_metrics.ts.

## Differential coverage

Fixture: `tests/fixtures/differential.json`, cases in `diff/cases_<module>.ts` keyed by Rust fn name, runners in `tests/differential/<module>.rs`. Numbers compare as f64 within 4 EPSILON relative.

| module | fn: cases |
| --- | --- |
| acp_client_caps | acp_interactive_client_caps 1, advertises_elicitation_form 39 |
| claude_releases | parse_claude_version 52, claude_release_for 52 |
| engine_launch | engine_exe_name 11, engine_desktop_dir 16, resolve_engine_spawn 14 |
| lane_review_model | unquote_git_path 25, parse_unified_diff 33, added_file_diff 12, select_in_hunk 29, range_label 13, note_location 13, first_line 13, find_rows 17, quote_row 18 |
| local_providers | sanitizeModelCompat 13, slugify 15, newLocalProviderId 14, providerModelsUrl 54, parseDiscoveredModels 17, hostFromBaseUrl 54, scanForInlineSecret 20, validateLocalProvider 27, baseUrlOrigin 54, localProviderOwnVaultRef 10, vaultBindingReasons 17, HostConfirmRequired 10, providerRunnable 12, toOmpProviderEntry 13, toOmpConfigOverlay 23, providerEnvVar 11, discoveryHeaders 12, toOmpRuntimeOverlay 20, egressProposal 12 |
| market_config | market_boot_config 33 |
| model_pricing | list_price 186, price_for 20, assumed_cache_rate 13 |
| model_roles | heavy_role_model 23, model_roles_overlay_yaml 14 |
| acp | rpc_error 715 |
| engine_discovery | parse_discovery 350, parse_nonce_record 350, resolve_nonce_group 19, dirs 7, data_dir_key 33, through_a_link 1, written 2 |
| local_providers_runtime | merge_models_yaml 192, materialize 24, egress_entry 8 |
| omp_bin | omp_candidates 7, resolve_omp_bin 49, probe_verdict 16, is_omp_spawn_failure 18, omp_unavailable_report 8 |
| result_window | threshold_kb_for_context 19, window_for_threshold 18, resolve_result_window 120, parse_result_window_setting 16, human_bytes 23, chat_model_context_window 12, spill_from_raw_output 55 |
| usage_meter | parse_usage_headers 26, parse_duration 18, used_percent 14, usage_level 102, reset_in 13, seen_ago 9, provider_name 5, record 9, view 5 |

Not differentially checkable: `write_model_roles_overlay` (file write, covered by temp-dir tests), the constants and the `HostConfirmRequired` Display only via its fixture entry, `acp_interactive_client_caps` (nullary, one case), and anything with lone surrogates (JSON cannot carry them).

# Per-module test mapping and behavior notes

Fixture regen: `bun native/crates/lucid-models/diff/gen.ts` from the repo root (deterministic).

Differential cases live in `diff/cases_<module>.ts`, keyed by the RUST fn name (snake_case). Runners: `tests/differential/<module>.rs`.
Case counts: acp_interactive_client_caps 1 (nullary constant, one case is all there is), advertises_elicitation_form 39,
engine_exe_name 11, engine_desktop_dir 16, resolve_engine_spawn 14, market_boot_config 33, heavy_role_model 23,
model_roles_overlay_yaml 14, list_price 186, price_for 20, assumed_cache_rate 13. Generation is deterministic (two runs, byte-identical).

## acp_client_caps (desktop/acp_client_caps.ts a60a041918731bb77622e484ddc8b0f6f1725900)

| TS test | Rust test | note |
| --- | --- | --- |
| advertises the form elicitation, which is what makes omp's inner gate reachable | ts_acp_client_caps_advertises_the_form_elicitation_which_is_what_makes_omp_s | |
| keeps client-side file I/O OFF, so no unscanned path opens around the security gate | ts_acp_client_caps_keeps_client_side_file_i_o_off_so_no_unscanned_path_opens | |
| THE BUG: the capabilities fleet lanes used to send are correctly reported as unreachable | ts_acp_client_caps_the_bug_the_capabilities_fleet_lanes_used_to_send_are | |
| an empty form object is enough, because the key is the signal | ts_acp_client_caps_an_empty_form_object_is_enough_because_the_key_is_the_signal | |
| a half-declared elicitation does not count as reachable | ts_acp_client_caps_a_half_declared_elicitation_does_not_count_as_reachable | |
| garbage refuses rather than throwing, since this inspects a wire object | ts_acp_client_caps_garbage_refuses_rather_than_throwing_since_this_inspects_a | `undefined` folds into Value::Null |
| test.each(CLIENTS) "%s" (acp_backend.ts, fleet_lanes.ts) | skipped (2 cases) | reads other TS files' source text |
| test.each(CLIENTS) "%s does not hand-roll the options path" | skipped (2 cases) | same |
| both clients really do answer elicitation/create, so the check above is not vacuous | skipped | same |

Characterization: caps_constant_is_exactly_the_ts_literal, form_key_presence_counts_whatever_its_value,
non_object_elicitation_values_are_refused, keys_are_exact_and_case_sensitive.

## engine_launch (desktop/engine_launch.ts 3a1b80b4a90c66b7b2c8ed0ccf782ab7fd2a56b5)

| TS test | Rust test | note |
| --- | --- | --- |
| dev run: import.meta.dir IS the desktop dir (renderer/ exists there) | ts_engine_launch_dev_run_import_meta_dir_is_the_desktop_dir_renderer_exists | join() results hardcoded as POSIX node:path produced them |
| compiled: import.meta.dir is a virtual bunfs path -> derive desktop ... | ts_engine_launch_compiled_import_meta_dir_is_a_virtual_bunfs_path_derive | same |
| appends .exe only on win32 | ts_engine_launch_appends_exe_only_on_win32 | |
| packaged + the compiled binary present -> spawn the binary, no args | ts_engine_launch_packaged_the_compiled_binary_present_spawn_the_binary_no | |
| packaged but the binary is MISSING -> fall back ... | ts_engine_launch_packaged_but_the_binary_is_missing_fall_back_to_bun_run | |
| dev run (not packaged) -> always `bun run desktop/dev.ts` ... | ts_engine_launch_dev_run_not_packaged_always_bun_run_desktop_dev_ts_even_if | |
| posix packaged: binary name carries no .exe | ts_engine_launch_posix_packaged_binary_name_carries_no_exe | |

Characterization: exe_name_matches_win32_exactly, desktop_dir_probes_once_and_returns_import_meta_dir_verbatim,
desktop_dir_normalizes_like_node_posix_join, desktop_dir_empty_import_meta_dir_probes_bare_renderer,
spawn_probe_path_is_normalized_join, spawn_unpackaged_never_probes. Differential outs also record the exact probe paths.

## market_config (desktop/market_config.ts 457fb82ae3f7b080039805259279da5b2135450e)

| TS test | Rust test | note |
| --- | --- | --- |
| default -> firebase mode at the official lucid-agent endpoints | ts_market_config_default_firebase_mode_at_the_official_lucid_agent_endpoints | regex /^AIza[0-9A-Za-z_-]{35}$/ checked by hand |
| LUCID_MARKET_MODE=off -> disabled (storefront-hint fallback) | ts_market_config_lucid_market_mode_off_disabled_storefront_hint_fallback | |
| LUCID_MARKET_MODE=stub -> the local dev stub | ts_market_config_lucid_market_mode_stub_the_local_dev_stub | |
| URL overrides win, with a trailing slash trimmed off the functions base | ts_market_config_url_overrides_win_with_a_trailing_slash_trimmed_off_the | |

Characterization: default_config_is_exact, mode_is_trimmed_with_js_trim_semantics, off_and_stub_ignore_url_overrides,
functions_url_strips_every_trailing_slash_and_nothing_else, empty_overrides_fall_back_but_whitespace_is_kept, env_keys_are_case_sensitive.

## model_roles (desktop/model_roles.ts 120ca9607ba63b77e48d41ce25142f908ba669ff)

| TS test | Rust test | note |
| --- | --- | --- |
| a direct Gemini session hands the heavy roles to Argon | ts_model_roles_a_direct_gemini_session_hands_the_heavy_roles_to_argon | |
| no heavy roles for a non-Gemini session, an OAuth Gemini route, or before omp named a model | ts_model_roles_no_heavy_roles_for_a_non_gemini_session_an_oauth_gemini | |
| lockdown and an org policy that denies Argon both keep omp's defaults | ts_model_roles_lockdown_and_an_org_policy_that_denies_argon_both_keep_omp | |
| every heavy role resolves to Argon first, then the session's Flash | skipped | needs omp Settings.loadReadOnly + resolveRoleChain |
| a key without Argon access degrades to Flash instead of resolving nothing | skipped | same |
| the empty overlay leaves the roles unset, so nothing resolves to Argon | skipped | same; exact YAML pinned by characterization_overlay_* instead |

Characterization: constants_match_ts, gemini_prefix_is_ascii_case_insensitive_and_start_anchored,
allow_list_is_asked_only_about_argon_and_only_after_the_other_checks, overlay_without_heavy_model_is_an_empty_map,
overlay_with_argon_is_exact, overlay_quotes_with_json_stringify_escapes, write_overlay_writes_the_yaml_and_truncates_an_older_file
(temp dir), write_overlay_into_a_missing_dir_errors (temp dir). write_model_roles_overlay is not in the differential (file write).

## model_pricing (desktop/model_pricing.ts 501365dd552a9a11d0a6ed6d554956c353da8504)

| TS test | Rust test | note |
| --- | --- | --- |
| matches the cheapest/most-specific marker first | ts_model_pricing_matches_the_cheapest_most_specific_marker_first | |
| flagships and family fallbacks | ts_model_pricing_flagships_and_family_fallbacks | |
| Gemini 4 Argon (P-MODEL.8) is estimated at the $4/$20 standard rate ... | ts_model_pricing_gemini_4_argon_p_model_8_is_estimated_at_the_4_20_standard | |
| Gemini 4 Neon and Hydrogen (omp 19.4.1) carry their cataloged rates ... | ts_model_pricing_gemini_4_neon_and_hydrogen_omp_19_4_1_carry_their_cataloged | |
| Gemini 4 Carbon is priced at its $4/$20 list rate ... | ts_model_pricing_gemini_4_carbon_is_priced_at_its_4_20_list_rate_the_2_10 | |
| an OpenRouter :batch variant lists at half the standard rate | ts_model_pricing_an_openrouter_batch_variant_lists_at_half_the_standard_rate | |
| Amazon Ergo 1.0 carries its $1/$3 rate ... | ts_model_pricing_amazon_ergo_1_0_carries_its_1_3_rate_on_the_openrouter_and | |
| Opus 5 is priced at its own halved rate, NOT the generic Opus row | ts_model_pricing_opus_5_is_priced_at_its_own_halved_rate_not_the_generic | |
| Opus 5.5 is priced at its own $4/$20 rate ... | ts_model_pricing_opus_5_5_is_priced_at_its_own_4_20_rate_not_the_opus_5_row | |
| Haiku 5.5 (P-MODEL.7) carries its cataloged $0.10/$0.50 ... | ts_model_pricing_haiku_5_5_p_model_7_carries_its_cataloged_0_10_0_50_on_both | |
| GPT-6.3 and 6.2 Astra (P-MODEL.12) carry their cataloged $8/$40 ... | ts_model_pricing_gpt_6_3_and_6_2_astra_p_model_12_carry_their_cataloged_8_40 | |
| Sonnet 5.5 (P-MODEL.6) carries its cataloged $2/$10 ... | ts_model_pricing_sonnet_5_5_p_model_6_carries_its_cataloged_2_10_on_every | |
| Opus 5.6 and Sonnet 5.6 (P-MODEL.13) keep the 5.5 rates ... | ts_model_pricing_opus_5_6_and_sonnet_5_6_p_model_13_keep_the_5_5_rates_on | |
| a Claude release newer than the table is estimated at its own line's newest row ... | ts_model_pricing_a_claude_release_newer_than_the_table_is_estimated_at_its | |
| omp's on-device apple provider has no API bill ... | ts_model_pricing_omp_s_on_device_apple_provider_has_no_api_bill_so_it_lists | |
| Fable / Mythos are priced at the frontier rate ... | ts_model_pricing_fable_mythos_are_priced_at_the_frontier_rate_not_the_sonnet | |
| Fable / Mythos 5.2 (P-MODEL.10) carry their cataloged $8/$40 ... | ts_model_pricing_fable_mythos_5_2_p_model_10_carry_their_cataloged_8_40_on | |
| the GPT-6 tiers carry their cataloged rates: Astra, Sol, Luna ... | ts_model_pricing_the_gpt_6_tiers_carry_their_cataloged_rates_astra_sol_luna | |
| an unpriced GPT generation still falls into the GPT family estimate ... | ts_model_pricing_an_unpriced_gpt_generation_still_falls_into_the_gpt_family | |
| unknown -> a sane default | ts_model_pricing_unknown_a_sane_default | |
| derives the ACTUAL per-million price from the user's usage when metered | ts_model_pricing_derives_the_actual_per_million_price_from_the_user_s_usage | toBeCloseTo(x,5) = abs diff < 0.5e-5 |
| falls back to LIST price for a model not in the ledger ... | ts_model_pricing_falls_back_to_list_price_for_a_model_not_in_the_ledger_or | |
| prefers the ledger's observed rate, else a modest default | ts_model_pricing_prefers_the_ledger_s_observed_rate_else_a_modest_default | |
| price at the cataloged $2/$6 per Mtok, with or without a provider prefix | ts_model_pricing_price_at_the_cataloged_2_6_per_mtok_with_or_without_a | |
| older Grok ids the catalog prices differently are not swept into the 4.6/4.7 row | ts_model_pricing_older_grok_ids_the_catalog_prices_differently_are_not_swept | |

Characterization: model_id_is_lowercased_before_matching, word_boundaries_are_ascii_only, digits_are_ascii_only,
first_matching_row_wins_and_markers_are_unanchored, version_tails, batch_suffix_halves_recursively_after_lowercasing,
empty_and_odd_ids_get_the_default, price_for_matches_the_ledger_id_exactly_and_takes_the_first_entry,
price_for_needs_all_four_counts_strictly_positive, price_for_actual_is_cost_over_tokens_times_a_million,
assumed_cache_rate_bounds_are_inclusive. Differential list_price covers every TABLE row plus default.

## Cross-module gotchas for the smaller modules (all verified by running the TS)

- node:path follows the host OS. Under Bun on Linux, `join("C:\\repo\\desktop", "renderer")` is `C:\repo\desktop/renderer`. join normalizes
  (`//a//b/./c/..` -> `/a/b`, `""` + `renderer` -> `renderer`, `a/b/../../..` + `bin` -> `../bin`), dirname("/a/b/") is
  "/a", dirname("lucid-engine") and dirname("") are ".". engine_desktop_dir returns import_meta_dir VERBATIM (not normalized)
  when the probe hits; only the probe path is normalized.
- engine_exe_name: only the exact string "win32" gets ".exe" (no trim, no case fold).
- resolve_engine_spawn: `exists` is never called when not packaged; when packaged it is called exactly once.
- market_config: JS `trim()` strips U+FEFF, NBSP, U+3000, U+2028/2029 but NOT U+0085 or U+200B. Rust `str::trim` strips
  U+0085 and not U+FEFF: both differ (`"\u{feff}off"` -> off, `"\u{85}off"` -> firebase). toLowerCase is full Unicode but
  only "off"/"stub" matter (fullwidth "ＯＦＦ" is not off).
- market_config: `||` means an EMPTY override falls back to the default, a whitespace-only one is kept. `/\/+$/` strips
  every trailing "/" so "/" and "///" become Some(""). Off/stub carry no other field. Env keys are case-sensitive.
- model_roles: `/^google\/gemini-/i` without the u flag folds ASCII only (U+0131 dotless i does not match "i"); `^` anchors
  only at string start, so a trailing "\n" still matches; leading whitespace does not. `allowed` is consulted only after
  the lock and prefix checks pass, with GEMINI_HEAVY_MODEL.
- model_roles_overlay_yaml: `!heavy` makes Some("") behave like None (empty map). Model ids go through JSON.stringify:
  short escapes for \b \f \n \r \t \" \\, `\u00xx` lowercase for other C0 controls, DEL (0x7f), U+2028/2029 and
  non-ASCII raw (serde_json::to_string matches).
- write_model_roles_overlay: opens with "w" (truncate); a missing parent dir is an error and creates nothing.
- list_price: lowercase first (full Unicode: U+212A KELVIN -> "k" so "HAI\u{212a}U" is Haiku; U+0130 -> "i\u{307}"),
  then strip ":batch" recursively (":batch:batch" quarters, ":batch" alone is default/2, trailing space defeats it).
- parse_claude_version: `(?!\d)` is not in the regex crate, so digit runs are captured whole and one over two digits is no
  version ("claude-opus-5-20260101" is Opus 5, "claude-opus-555" is nothing). What follows the digits does not matter.
- list_price regex semantics: `\b` and `\d` are ASCII-only (é is a non-word char, so "grok-4.7é" is Grok 4.7;
  Arabic-Indic digits never match \d). Markers are unanchored substrings (`boss` -> oss, `foo3`/`photo4k` -> o3/o4 row,
  `gemini-4-argonaut` -> Argon). First match wins: `\bpro\b` precedes the GPT/Gemini rows, so "gemini-4-argon-pro",
  "gpt-6.2-astra-pro", "ergo-1.0-pro", "o3-pro" all price at 1.25/10; `apple/` beats `nano`.
- price_for: ledger lookup is by the ORIGINAL id (case-sensitive, not batch-aware), FIRST entry with that id even if it is
  unmetered; all four counts must be > 0; price = (cost / tokens) * 1e6 in that operation order (float results pinned).
- assumed_cache_rate: inclusive [0, 1]; NaN -> 0.35; 5e-324 kept.
- Differential number compare is f64 within 4 EPSILON relative (serde_json without float_roundtrip can be 1 ULP off).

## lane_review_model (desktop/lane_review_model.ts ede07831f0dd6625ed2c2ae408b536fc1360064f)

TS: desktop/lane_review_model.ts, desktop/lane_review_model.test.ts (14 tests). Rust: native/crates/lucid-models/tests/lane_review_model.rs (14 ported + 26 characterization = 40). Differential: diff/cases_lane_review_model.ts + tests/differential/lane_review_model.rs (178 cases).

| TS test | Rust test | note |
| --- | --- | --- |
| parseUnifiedDiff > every file, its status and its path (a path with a space too) | ts_lane_review_model_every_file_its_status_and_its_path_a_path_with_a_space_too | |
| parseUnifiedDiff > each row carries its base and worktree line numbers by kind | ts_lane_review_model_each_row_carries_its_base_and_worktree_line_numbers_by_kind | |
| parseUnifiedDiff > an added line that looks like a --- header stays a row | ts_lane_review_model_an_added_line_that_looks_like_a_header_stays_a_row | |
| parseUnifiedDiff > a file past the row cap stops there and says so | ts_lane_review_model_a_file_past_the_row_cap_stops_there_and_says_so | |
| parseUnifiedDiff > git's quoted paths are unquoted (octal UTF-8 and escapes) | ts_lane_review_model_git_s_quoted_paths_are_unquoted_octal_utf8_and_escapes | |
| addedFileDiff > an untracked file is one all-added hunk numbered from 1, CRLF folded | ts_lane_review_model_an_untracked_file_is_one_all_added_hunk_numbered_from_1_crlf_folded | |
| selectInHunk > a drag selects anchor to focus in either direction | ts_lane_review_model_a_drag_selects_anchor_to_focus_in_either_direction | default args passed explicitly (beyond 0, NOTE_MAX_ROWS) |
| selectInHunk > a focus past the hunk's end or before its start pins to that edge | ts_lane_review_model_a_focus_past_the_hunk_s_end_or_before_its_start_pins_to_that_edge | |
| selectInHunk > out-of-range and junk indices are clamped into the hunk | ts_lane_review_model_out_of_range_and_junk_indices_are_clamped_into_the_hunk | |
| selectInHunk > the range is capped at NOTE_MAX_ROWS, keeping the anchor and giving up the far end | ts_lane_review_model_the_range_is_capped_at_note_max_rows_keeping_the_anchor_and_giving | title truncated |
| how a note names its lines > the worktree side when any row is still in the file; base numbers only for removed-only ranges | ts_lane_review_model_the_worktree_side_when_any_row_is_still_in_the_file_base_numbers | title truncated; first_line returns f64 |
| how a note names its lines > a quoted row is marker, line number, text; a long line is clipped and says so | ts_lane_review_model_a_quoted_row_is_marker_line_number_text_a_long_line_is_clipped | title truncated |
| findRows > the same rows in the same file are found where they now sit | ts_lane_review_model_the_same_rows_in_the_same_file_are_found_where_they_now_sit | |
| findRows > changed text, another file or no rows finds nothing | ts_lane_review_model_changed_text_another_file_or_no_rows_finds_nothing | |

Skipped TS tests: none.

Characterization tests (values from running the TS under bun): characterization_unquote_needs_both_quotes_and_two_chars, _c_escapes_and_unknown_escapes, _octal_always_consumes_up_to_three_chars, _trailing_backslash_is_a_nul_byte, _invalid_utf8_decodes_lossy, _escaped_non_ascii_takes_one_utf16_unit_mod_256, _leading_bom_is_dropped_by_textdecoder; characterization_parse_empty_text_and_preamble, _header_path_length_counts_utf16_units, _header_path_fallbacks, _crlf_keeps_tab_suffix_and_header_cr, _strips_only_one_trailing_cr, _empty_plus_path_is_ignored, _dev_null_sides_set_status_without_mode_lines, _cap_reached_at_a_hunk_boundary_sets_no_note, _malformed_hunk_header_rows_join_the_previous_hunk, _header_lines_after_first_hunk_are_content_or_skipped, _drops_hunks_left_empty; characterization_added_file_edges; characterization_select_non_finite_and_fractional_inputs, _max_rows_edge_values; characterization_labels_with_no_numbers_and_mixed_rows; characterization_first_line_prefers_new_per_row_and_is_infinity_when_empty; characterization_find_rows_first_match_wins_across_duplicate_paths; characterization_quote_row_missing_numbers_and_exact_limit, _length_and_clip_count_utf16_units.

### lane_review_model differential encoding

- ReviewFile absent `note` is null. Every maxRows is passed explicitly.
- selectInHunk numbers JSON cannot hold are strings "NaN", "Infinity", "-Infinity".
- firstLine Infinity is null; findRows no-match is null.
- No lone surrogates anywhere (serde_json rejects them; Rust String cannot hold them).

### lane_review_model behavior gotchas

1. unquoteGitPath walks UTF-16 code units. `\` + non-octal char: pushes `charCodeAt(0)` truncated to a byte by the Uint8Array (mod 256). So `\é` is byte 0xE9 (invalid, U+FFFD) and `\😀` is 0x3D "=" followed by the lone low surrogate, which TextEncoder writes as U+FFFD.
2. A trailing `\` reads `undefined`, `"".charCodeAt(0)` is NaN, NaN in a Uint8Array is 0: output ends in NUL.
3. Octal escape takes `body.slice(i, i+3)`, parses with parseInt (stops at first non-octal), but ALWAYS skips the whole 3-unit slice: `\1x end` gives `\u{1}end` (the x is eaten). `\777` = 511 & 0xff = 0xFF.
4. TextDecoder default: invalid UTF-8 replaced per maximal subpart (same as Rust from_utf8_lossy), AND a leading BOM (EF BB BF) is stripped; a mid-string BOM stays.
5. Quoting requires length >= 2 and both ends `"`: `"\""` alone is returned as is.
6. sidePath: `raw.replace(/\t.*$/, "")` then JS `trim()`. JS `.` does not match `\r` (nor \n, U+2028, U+2029), so on a CRLF line `a/c.txt\tstamp\r` the regex fails and the tab suffix survives; trim() then removes the `\r`. JS trim also strips U+FEFF, which Rust `str::trim` does not.
7. headerPath unquoted: `(rest.length - 5) / 2` counts UTF-16 units and slices UTF-16 units. "a/😀 b/xy" gives "😀" (bytes would give 3 and split a char). Non-integer or 0 falls back to stripping a leading `a/`. A slice that ends mid surrogate pair is unrepresentable in Rust (not in fixtures; such a header normally gets its path replaced by `+++`).
8. Quoted header: `indexOf("\" ", 1)`; if not found, the whole rest goes to sidePath; sidePath null (quoted /dev/null) falls back to the raw rest.
9. settlePaths uses truthiness: an empty `+++ b/` path ("") changes nothing. minus undefined (no `---`) + plus set: path only.
10. `--- `, `+++ `, mode lines and `Binary files ` are headers only before the file's first `@@`; after it they are rows (`--- x` is a del row with text `-- x`) or skipped (no-mark lines).
11. HUNK_RE needs digits after a comma: `@@ -1, +1 @@` is not a header, so its following rows join the previous hunk. Leading zeros parse (`+0010` = 10). `@@@` after the match is fine. Numbers are JS Number: above 2^53 they lose precision (not in fixtures; u64 in Rust).
12. Row cap: when rows >= maxRows at a new `@@`, the hunk is dropped WITHOUT a note; the note is set only when a row arrives after the cap. maxRows 0 drops everything with no note. The cap is per file.
13. Only ONE trailing `\r` is stripped from a row body; the hunk header keeps its `\r`.
14. Hunks with zero rows are removed at the end.
15. addedFileDiff: only `\r\n` is folded; lone `\r` stays. maxRows 0 with content: no hunk, note "Only the first 0 lines of this file are shown." (overrides "Empty file.").
16. selectInHunk: non-finite anchor/focus become 0 (Infinity is NOT the last row). Math.trunc toward zero (-0.5 -> 0). cap = max(1, trunc(maxRows)): NaN maxRows yields NaN cap, every comparison false, so NO cap; +Infinity also no cap; -Infinity, 0, 0.5, negatives cap at 1.
17. rangeLabel/noteLocation: if any row has `new`, only `new` numbers count (old ignored even on del rows). firstLine is per row `new ?? old`, so a del row's old number can be the min (rows [{old:3},{new:100}] gives 3 while the label says 100).
18. findRows: first file with the path wins, scanning files, hunks, offsets in order; rows never span hunks; equality is kind, old, new, text.
19. quoteRow: `text.length > 400` and `slice(0, 400)` count UTF-16 units: 200 emoji are not clipped, 201 are clipped to 200; "😀"+400 x keeps 398 x. If the cut lands inside a surrogate pair JS emits a lone high surrogate; Rust cannot, so that case is not in the fixtures and the Rust choice there (drop the half, most likely) diverges by design. Number formatting: `n ?? "?"` (missing number is "?").

## local_providers (desktop/local_providers.ts 1271580cd255df187969cc05b1ab5485d4a72dfc)

TS: desktop/local_providers.ts, tests desktop/local_providers.test.ts (+ local_providers_runtime.test.ts).
Rust: native/crates/lucid-models/tests/local_providers.rs (41 ts_ + 10 characterization_), differential tests/differential/local_providers.rs, cases diff/cases_local_providers.ts (387 cases over 19 fns).

### local_providers test mapping

Every Rust name is `ts_local_providers_` + the snake-cased TS title.

| TS test | Rust test | note |
|---|---|---|
| a well-formed provider validates clean | ..._a_well_formed_provider_validates_clean | |
| rejects a non-http(s) base URL, a bad slug, and no models | ..._rejects_a_non_http_s_base_url_a_bad_slug_and_no_models | |
| refuses a provider id that would SHADOW a built-in vendor | ..._refuses_a_provider_id_that_would_shadow_a_built_in_vendor | |
| refuses any asksage* provider id | ..._refuses_any_asksage_provider_id_cui_lockdown_treats_that | |
| an enclave host cannot be on the public internet | ..._an_enclave_host_cannot_be_on_the_public_internet | |
| duplicate model ids and non-positive context windows are caught | ..._duplicate_model_ids_and_non_positive_context_windows_are_caught | |
| a pasted secret in a text field is rejected (guardrail) | ..._a_pasted_secret_in_a_text_field_is_rejected_guardrail | |
| bearer/apikey providers need a secret; open providers don't | ..._bearer_apikey_providers_need_a_secret_open_providers_don_t | |
| a disabled provider is never runnable | ..._a_disabled_provider_is_never_runnable | |
| emits the exact provider+model shape omp loads | ..._emits_the_exact_provider_model_shape_omp_loads_with_the | |
| a custom apikey header goes to headers, not apiKey | ..._a_custom_apikey_header_goes_to_headers_not_apikey | |
| open (no-auth) provider emits auth:none | ..._open_no_auth_provider_emits_auth_none_omp_requires_it | |
| fail-closed: secret-requiring provider with NO secret is SKIPPED | ..._fail_closed_a_secret_requiring_provider_with_no_secret_is | |
| disabled providers are excluded from the overlay | ..._disabled_providers_are_excluded_from_the_overlay | |
| authed provider references its secret by ENV VAR NAME | ..._authed_provider_references_its_secret_by_env_var_name_never | |
| open provider needs no env; custom apikey header references env var | ..._open_provider_needs_no_env_a_custom_apikey_header_references | |
| fail-closed: authed provider whose vault ref is NOT available | ..._fail_closed_an_authed_provider_whose_vault_ref_is_not_available | |
| unsupported 'basic' auth is skipped | ..._unsupported_basic_auth_is_skipped_never_mis_emitted_as_a | |
| appends /models to the base | ..._appends_models_to_the_base_trimming_trailing_slashes_null | |
| an internal IP endpoint proposes an ip whitelist entry | ..._an_internal_ip_endpoint_proposes_an_ip_whitelist_entry_carrying | |
| a hostname endpoint proposes a domain entry | ..._a_hostname_endpoint_proposes_a_domain_entry_localhost_ollama_with | |
| hostFromBaseUrl rejects non-http(s) and detects IPs | ..._hostfrombaseurl_rejects_non_http_s_and_detects_ips | |
| slugify + newLocalProviderId are deterministic given now | ..._slugify_newlocalproviderid_are_deterministic_given_now | regex check hand-rolled |
| no ref, own lpkey_ ref, or unchanged binding need nothing | ..._no_ref_the_provider_s_own_lpkey_ref_or_an_unchanged | |
| a held, unreadable or elsewhere-bound name needs a confirm | ..._a_held_unreadable_or_elsewhere_bound_name_needs_a_confirm | |
| keeps the values omp's OpenAICompatSchema accepts | ..._keeps_the_values_omp_s_openaicompatschema_accepts | |
| drops a value outside the schema's enum | ..._drops_a_value_outside_the_schema_s_enum_rather_than_letting | `supportsReasoningEffort: "yes"` unrepresentable, passed as None |
| collapses to undefined when nothing survives | ..._collapses_to_undefined_when_nothing_survives_so_no_empty_compat | |
| the overlay omits compat on models that have none | ..._the_overlay_omits_compat_on_models_that_have_none_and | JSON round-trip assertion dropped (it is a JS JSON property) |
| reads a real vLLM payload | ..._reads_a_real_vllm_payload_taking_the_window_from_max | |
| falls back to context_length | ..._falls_back_to_context_length_and_leaves_the_window_unset | |
| drops ids that would corrupt the form field or the config | ..._drops_ids_that_would_corrupt_the_form_field_or_the | |
| trims ids and preserves the server's order | ..._trims_ids_and_preserves_the_server_s_order | |
| caps a runaway list | ..._caps_a_runaway_list_rather_than_filling_the_form_with | |
| a body that is not an OpenAI model list yields nothing | ..._a_body_that_is_not_an_openai_model_list_yields_nothing | `undefined` folded into null |
| the byte cap is a real bound | ..._the_byte_cap_is_a_real_bound_the_route_can_enforce | also calls parse_discovered_models so it failed under todo!() |
| authenticates the way omp will | ..._authenticates_the_way_omp_will_so_a_200_here_predicts | |
| sends nothing when no secret or open | ..._sends_nothing_when_there_is_no_secret_or_the_endpoint | |
| Ergo: validates clean and emits under its own id | ..._validates_clean_and_emits_an_overlay_entry_under_its_own | enrichModelFromCatalog output inlined (ran bun) |
| Ergo: runtime overlay references the key by env-var name | ..._the_runtime_overlay_references_the_key_by_env_var_name | same |
| Ergo: same endpoint under `openrouter` is refused | ..._the_same_endpoint_filed_under_the_built_in_openrouter_id | same |

### local_providers skipped TS tests

local_providers.test.ts, describe "settings persistence (secret never on disk)": all 5 go through settings_store.ts (file IO, env var LUCID_GUI_SETTINGS_FILE, upsert/confirm logic):
- upsert round-trips the declaration; the file holds vaultRef but no secret
- compat survives the clean copy, and a bad value is stripped on the way to disk
- the DGX enclave attestation survives the clean copy; false is dropped; a non-boolean is refused
- binding a vault name already sent elsewhere needs a confirm naming the new origin and the vault entry
- rebinding a keyed provider (new origin or new vault entry) needs a confirm naming both
vaultBindingReasons/HostConfirmRequired behavior they exercise is covered by the pure tests and the differential.

local_providers_runtime.test.ts is ported with that module (section local_providers_runtime).

### local_providers differential

Fixture key `local_providers`, one entry per exported fn plus `HostConfirmRequired` (message/origin/vaultRef/reasons). Inputs: def JSON in TS camelCase; undefined keys absent; `secretFor`/`vaultHas` via lookup tables (`secrets`, `vault`; missing ref = undefined / false, null = unreadable); runtime `refs` array; newLocalProviderId `now` may be "NaN"/"Infinity"/"-Infinity". Integral f64 outputs are compared as JSON integers. Verified: Impl as of this pass passes every case (run against a scratch copy of the crate; tests/fixtures untouched).

### local_providers gotchas

- WHATWG URL (new URL) is required for hostFromBaseUrl/baseUrlOrigin/providerModelsUrl/egressProposal; hand-roll or use a WHATWG-compliant parser. Cases recorded: userinfo dropped; default ports become "" (http:80, https:443; http:443 kept); port 0 ok, 65536 invalid; "host:" empty port ok; IPv6 hostname keeps brackets and is compressed+lowercased ("[::ffff:1.2.3.4]" -> "[::ffff:102:304]"); IPv4 shorthand/hex/octal/decimal normalized ("0x7f.1", "2130706433" -> 127.0.0.1, "1.2.3" -> 1.2.0.3, "01.02.03.04" -> 1.2.3.4); 999.1.1.1, 256.0.0.1, 1.2.3.4.5 invalid (ends-in-number rule); IDNA to punycode (münchen.de, 例え.テスト) and fullwidth NFKC fold; percent-decoded host ("exa%41mple" -> "exaample.com"); tab/newline stripped anywhere; backslashes act as slashes for special schemes; "http:example.com" and "https:///x" parse with host; trailing dot kept ("host.com."); space in host invalid; non-http(s) schemes (ws, ftp, file, javascript, mailto) give null; relative ("//x", "/v1") null.
- providerModelsUrl uses the raw trimmed string, not the parsed URL: case preserved, query kept ("http://x.com?q=1/models").
- JS `trim()` strips U+FEFF and all Unicode Zs/line terminators; Rust `str::trim` does NOT strip U+FEFF. Hits: model ids in parseDiscoveredModels ("\ufeffbom" -> "bom"), name/model id in validate, header/name trims.
- Regex `\b` in INLINE_SECRET_RES is ASCII (no u flag): "ésk-..." hits, "xsk-..." does not, "sk-...é" hits. `\s` in the bearer regex is JS Unicode whitespace (NBSP hits); `/i` only on the bearer regex.
- `\p{C}` with u flag: control, format (soft hyphen, ZWSP, bidi, BOM), unassigned (U+0378), private use (U+E000), surrogates. Unicode-version dependent for Cn.
- MAX_MODEL_ID_LEN 200 counts UTF-16 units (100 emoji ok, 101 dropped); é counts 1.
- positiveInt: JS number, integer, 1..=1e8; strings/bools/null rejected; falls through to context_length.
- slugify/providerEnvVar use JS toLowerCase/toUpperCase full mappings: Kelvin sign -> "k", "İ" -> "i\u0307" -> "i_stanbul", "ß" -> "SS", "ﬁ" upper -> "FI" (lower stays ﬁ -> stripped), "ı" -> "I".
- newLocalProviderId: Math.floor then Number#toString(36): -0 -> "0", -0.5 -> "-1", NaN -> "NaN", ±Infinity, 2^53 exact, 1e21 -> "5v1j4f4ds79m9s" (JS radix algorithm for large values).
- validate: duplicate check uses the untrimmed id; slug check before reserved, reserved before asksage prefix; error order fixed (name, slug, url, enclave, api, auth, zone, models, per-model, leak); leak message "a <label> looks pasted..." (article "a" even for AWS).
- Overlay label `ompProvider || id`; duplicate check keyed on ompProvider; config overlay checks basic BEFORE runnable, runtime overlay checks enabled, validate, then basic. Empty-string secret counts as no secret. headerName " authorization " (trimmed, case-insensitive) goes to apiKey.
- HostConfirmRequired message: vaultRef "" renders "(none)"; empty reasons leaves a trailing ": ".

## omp_bin (desktop/omp_bin.ts 0fff62d17072b1a49e4463de05d98d67b0b1c456)

Rust: `src/omp_bin.rs`, `tests/ts_omp_bin.rs` (31 ported, 1 characterization), differential `diff/cases_omp_bin.ts` (verdict table, candidate order, resolution, message matcher, report; off Windows only).

| TS | Rust |
| --- | --- |
| `OmpCandidateInput.pathBin` string / null / undefined | `PathOmp::At` / `Missing` / `Lookup` |
| injected `join` | `std::path` join (node:path follows the host the same way) |
| `OmpRunProbe` returning `boolean \| "timeout"`, or throwing | `FnMut(&str) -> ProbeVerdict`; a probe cannot throw |
| `proven` + `indeterminate` | `OmpProof` |
| `bunProbeVerdict`, `nodeProbeVerdict` | `probe_verdict(ProbeOutcome)` |
| `resolveOmpBinAsync` | none: it exists for the JS event loop and decides identically |

Not ported (15 of the 46 TS cases): the 8 `resolveOmpBinAsync` parity cases (no async twin), the "truthy non-boolean probe" case (unrepresentable), and the 6 `runtime.ts cannot go back to existence` cases, which read `desktop/runtime.ts` source. The actual `--version` spawn lives in the TS callers (acp_backend.ts, agent_run.ts, dev.ts) and is not part of this module.

Paths: a caller must pass the real home folder (on Windows: USERPROFILE), never an empty default. `env_bin` and `installed` are used as given.

## engine_discovery (desktop/engine_discovery.ts 078a85a3c49707a8a3fbfe751f9a943d0a6d9b71)

Rust: `src/engine_discovery.rs`, `tests/ts_engine_discovery.rs` (the TS cases of the files and their folders, plus characterization), one unit test for the process-check verdicts, differential `diff/cases_engine_discovery.ts` (both parsers 350 raws each, group lookup 19, paths 7, data folder keys 33 for all three platforms, one data folder through a link, written file bytes 2; off Windows only).

The token files of every engine lie in `~/.lucid-engine/<key>/` (ADR-R014). The differential holds TypeScript and Rust to the same keys. Not ported: `takeOwnPort` and `removeOwnDiscovery`, which are the engine's side (`dev.ts`).

Duplicate: `native/crates/lucid-shell/src/engine/discovery.rs` ports the reading half (parse, list, verify, prune, group lookup; no writers). This crate cannot reuse it (`lucid-shell` is the shell app's crate). One of the two should go when a caller lands.

| TS | Rust |
| --- | --- |
| `EngineDiscovery extends EngineNonceRecord` | `EngineDiscovery { record, token }` |
| `env` object, `homedir()` | explicit `Option<&str>` values and `home: &Path` (the caller passes the real home; on Windows USERPROFILE) |
| `engineDataDir`, `engineFilesDir`, `makeEngineFilesDir` | `data_dir`, `engine_files_dir`, `make_engine_files_dir` (`Ok(None)` for `null`) |
| `dataDirKey(realDir, platform)`, `discoveryDir(env, home)` | `data_dir_key`, `discovery_dir` (Windows: the `\\?\` prefix of `canonicalize` goes before the key is made) |
| `dev.ts` making the folders before it publishes | `prepare_discovery_dir`, which also proves that a file can be made in the key folder |
| `writeNonceRecord(path, anyShape, gid)` dropping extra keys | takes `&EngineNonceRecord`, which has no token |
| `verifyDiscovery(d, fetchImpl)` | `verify_discovery(record)`, `verify_discovery_with(nonce, fetch)` |

What the Rust code does:

- A process check is `lucid_base::processes::pid_alive`: dead only when the system says there is no such process.
- Files are read through one handle: opened non-blocking, `fstat` checked (regular file, owner and mode for token files), capped at 64 KiB (group file 4 MiB).
- The nonce temp file is created exclusively and given to the group through its handle.
- The handshake is HTTP/1.0 over std with one 2 s deadline and a 64 KiB cap. Redirects are not followed.
- The reply is read by `parse_http_reply`, which `lucid-cli` uses too. It takes nothing Bun's `fetch` refuses and less
  than it takes: HTTP/1.0 or 1.1 with a status from 200, CR LF lines, at most 100 headers in 16 KiB, no
  `Transfer-Encoding`, no `Content-Encoding` but `identity`, one `Content-Length`; 204, 205 and 304 have no body.
- `pid` must fit u32.
- Entries with equal `startedAt` list in name order; `localeCompare` is replaced by byte order (same for ISO 8601).

Not testable here: macOS `/usr/bin/id`.

## local_providers_runtime (desktop/local_providers_runtime.ts edf2e9e1bb270482c2698330348e7a2edc61bc1e)

Rust: `src/local_providers_runtime.rs`, `tests/ts_local_providers_runtime.rs` (all 10 TS cases, plus 5 characterization), differential `diff/cases_local_providers_runtime.ts` (merge 192, materialize 24, egress entry 8). Two TS cases build their defs with `draftFromForm` (renderer) and `planModelEndpointAdd` (model_endpoints.ts), neither ported; the Rust tests inline the defs, and the "Add never attests an enclave" assertion stays in TS.

`process.env.LUCID_OMP_MODELS_YAML`, `homedir()` and the whitelist path are parameters. `OmpProviderEntry::to_json` (local_providers) is the one serializer; the manifest enables serde_json `preserve_order` so the user's keys stay where they were.

Deliberate differences:

- A `models.yml` that exists but cannot be read (permissions, a folder, not UTF-8, over 16 MiB) is left alone.
- A `providers` value that is a string or array is refused.
- A half-emoji escape anywhere in the file refuses the merge (serde_json cannot keep it). A number out of f64 range does too.
- Two launches at once in one process take turns over the read, the merge and both writes.
- Both files are replaced by temp file and rename, mode 0600. A symlinked file is written at its target. A dangling link is replaced by a file.

`register_local_provider_egress` goes through `lucid_policy::network_whitelist::update_whitelist`, which holds the lock of the file over the load, the change and the save. It follows e41333d41 (ADR-0857): it looks each endpoint up with the resolver handed to it (`provider_addresses`) and marks the entry when the address is on the local network or this machine (`local_providers_runtime_a_server_typed_by_name_gets_the_marks_of_where_it_is_now`).

Differences in order only: LUCID's own providers and the id list are sorted by id (`OmpConfigOverlay` is a BTreeMap); TS keeps definition order. JS also moves integer-like keys first.

## result_window (desktop/result_window.ts c166aeef3482c421fde6dd8e1b4aab0544055153, desktop/result_window_overlay.ts e33970d78339a8475929ca93605e4d955fe860e0)

Rust: `src/result_window.rs` (policy and the overlay writer in one module: the TS split only keeps Node imports out of the renderer bundle), `tests/ts_result_window.rs` (19 TS cases in 18 tests), differential `diff/cases_result_window.ts`.

`chatModelContextWindow` takes `&[LocalProviderDef]` in place of the structural `WindowProvider`. `writeResultWindowOverlay` writes through a temp file and a rename, mode 0600.

Not ported (10 of the 29 TS cases), each needing a module or runtime this crate does not have: the two `Settings.isolated` cases (omp), the chip line, summary and control cases and the two card cases (`renderer/local_providers_ui.ts`, `renderer/result_window_view.ts`), and the two `renderer/app.ts` source cases. `Bun.YAML.parse` assertions compare the exact text instead; the differential pins the bytes against the TS.

Duplicates: `lucid-api/src/providers.rs` has wire types `ResultWindowSetting` and `ResultWindow`; `lucid-ui/src/areas/chat/steps.rs` has `human_bytes`, `ResultSpill` and `result_window_line`; `lucid-ui/src/areas/providers/local_model.rs` has `RwSetting` (whole KB only, so a stored 2.5 reads as Auto there).

## usage_meter (desktop/usage_meter.ts c56e856d27a4003ef7a842a818a2a372a499ff7d)

Rust: `src/usage_meter.rs`, `tests/ts_usage_meter.rs` (all 20 TS cases, plus 1 characterization), differential `diff/cases_usage_meter.ts`. `tests/fixtures/usage_headers.json` is a copy of `desktop/scripts/fixtures/usage_headers.json`.

`now` is always a parameter. `UsageReading extends ParsedUsage` is `UsageReading { usage, .. }`. `worstLevel` is `Ord::max` on `UsageLevel`. `record` takes the posted report as JSON. New dependency edge: `jiff` (RFC 3339 reset times), already in the workspace lock through lucid-jobs and lucid-ui.

Differences, exotic input only: header numbers do not accept JS's `0x`/`0o`/`0b` forms; a reset time without a UTC offset is "not reported" (`Date.parse` reads it as local time); `providerName("constructor")` returns the id (TS returns `Object.prototype.constructor`).

Duplicate: `lucid-api/src/providers.rs` has the client's `UsageMeterView`, `UsageProviderView` and `UsageWindowView` wire types.

## acp (desktop/acp.ts 4289e6ee1ec6b2fc6332e674e16313a93cd63899)

Rust: `src/acp/` (`mod.rs` client and dispatch, `process.rs` child, `held.rs` holder, `pipe.rs` bounded IO, `log.rs`, `error.rs`), `src/acp/tests/ts_acp.rs`, `src/acp/tests/races.rs` (what one thread cannot do wrong: calls at the same moment, panicking handlers), differential `diff/cases_acp.ts` (`rpcError`). Tests of the process half run on unix and use `/bin/sh` where TS used `bun -e`.

| TS | Rust |
| --- | --- |
| `new ACPClient(cmd, args, cwd, env, {windowsHide})` + callback fields | `AcpClient::new(AcpSpawn, Handlers, log)`, a cloneable handle |
| `request()` promise, `{timeoutMs, signal}` | `request() -> Pending`, `Pending::wait`; `RequestOpts { timeout, signal: AbortSignal }` |
| `onRequest` async result or throw | `on_request(method, params, Responder)`; answer now or later |
| `stop()` promise | blocking `stop() -> bool`; a concurrent caller waits for the one that runs, then asks for what is left |
| `HeldIO` callbacks + `resume()` | `HeldIo` trait, `resume(HeldSink)` |
| `HeldIO.write()`, `trim()`, `keepFor()` (dropped on a closed link) | the same, returning false when the link is closed or let go of; what was refused waits for the next link |
| `attachHeld(link)` | `attach_held(link) -> bool`: whether the client speaks through it |
| `HeldIO.kill()` (sends at once, resolves when confirmed) | `HeldIo::send_kill()`, then `confirm_kill()` |
| `holdFor(ms, trim)` | `hold_for(Duration, Trim)` |
| `setDefaultWindowsHide` | `AcpSpawn::windows_hide` (no global: console_host is not ported) |

TS tests: all 9 of `acp.test.ts` and the 2 "a held connection the holder drops" cases of `lane_holder.test.ts`. The other suites modules.md lists for this module are elsewhere: `acp_client_caps.test.ts` (section acp_client_caps) and `acp_backend_recovery.test.ts`, which drives `acp_backend.ts` (not ported) except one Windows-only `stop()` tree case that needs a Windows host.

Threads, not an event loop: handlers run on the reading thread in wire order and must not wait for a reply from the same client. Per child: a reader for stdout and one for stderr, a writer, and an exit watcher. On unix the pipe ends are non-blocking, and a reader sleeps until something comes or the client ends, so every thread ends with the client even when a process the agent started keeps a pipe open, and none looks while nothing happens. The exit watcher sleeps in `waitid` there; on Windows it looks every 50 ms, and a reader or writer blocked on such a pipe lives until it closes.

What TS does in one synchronous step is one step here too:

- The end of a client is marked under the state lock (`State::end`), then the kill is sent, then `on_exit` and the waiting requests are told (`Inner::tell`). Starting, attaching, reconnecting and sending check the mark under the lock they act under. So `stop()` finds the child or link, or prevents it, and a replacement started from `on_exit` comes after the kill, as in TS.
- A link that closes and `onClose` are one step in TS. Here the client learns of the close later, so the link itself refuses a send (`false`) and the client keeps it, in order, for the next link.
- A link speaks for the agent until it closed or was replaced; what it still delivers is dropped, because the next link replays it. A close during a handler is acted on when the handler returned, so no line is handled twice.
- Which thread may call what, and which lock guards what: the module doc of `src/acp/held.rs`. No handler runs under a lock.
- A handler that panics during `stop()` leaves the next `stop()` able to try again. One that panics on output, of a child or a held agent, ends the client, so no request waits for ever.

Deliberate differences:

- A message over 64 MiB, or more than 64 MiB queued for an agent that stopped reading, ends the agent. Lines are decoded whole.
- Unanswered is refused. The default `on_request` replies with an error, and so does a dropped `Responder`.
- `serde_json` reads JSON up to 128 levels deep; `JSON.parse` has no such limit. A `{` line nested deeper ends the client with a reason (and the agent, when it is a child), because it may be the reply a request waits for. Any other line that does not parse is skipped, as in TS.
- A client gets one agent. `start()` and `start_held()` do nothing after the client ended or once it has its agent; a launch that failed leaves it free. `attach_held()` on a client that has its agent, or that was lost, lets go of the link and answers false; on a stopped one it asks for the agent's end.
- `stop()` answers for every agent the client was handed, also a refused one, and asks again for each end not yet confirmed. It answers false while `start_held` is launching, so a caller asks once more after that returned.
- On Windows: when the tree kill was not seen to work and the shim is gone, every later `stop()` answers false, also when `on_exit` panicked in between or the client gave the agent up itself.
- `release_after_start()` on an ended client runs the closure at once.
- An answer to an agent request on a dead or detached client sends nothing and does not call `on_answered`, so the next engine still answers.
- `consumed_offset()` does not count the line a handler is still working on, unless it is a reply already handed over. `hold_for(.., Trim::Handled)` from inside a handler therefore keeps that line.
- A detached client fails its waiting requests with "detached".
- No `NODE_ENV=test` log redirect: `new` takes the log path, and no path means no log.
- The thread that starts the child stays until the child ended: on Linux `PR_SET_PDEATHSIG` counts the starting thread as the parent, so a wrapped agent (`bwrap --die-with-parent`) would otherwise end with whichever thread happened to ask first.

An answer queued while the holder connection is made again is reported by `on_answered` at once, and lost if the client is detached before the new connection; what goes into the log from stderr and into the exit message; on POSIX `stop()` ends the agent process only.

Not testable here: the Windows `taskkill /T` stop, `CREATE_NO_WINDOW`, the holder link itself (`lane_holder.ts` is not ported; a double stands in).

## omp_start (desktop/omp_bin.ts, desktop/start_folder.ts of #1173, desktop/acp_backend.ts f44679ab67a1b8704c15d43aae2d8a67b910d8e9: the start arguments of the chat and of `startUtil`, `ompConfigArgs`, `applyAttributionEnv`)

Rust: `src/omp_start/` (`mod.rs` the start and what it refuses, `program.rs` Bun, its flags and omp's script, `folder.rs`, `environment.rs`, `models.rs` the models of a managed session, `parts.rs`, `bash_rules.rs`, `sandbox.rs`), `tests/omp_start.rs`, `tests/omp_real.rs`. The one way the engine starts omp: `short_answers` uses it, `lucid-session`'s `agent_turn` takes the `Omp` it gives, lanes come through `Ready::connect_held`, and goal loops through it later. `AcpClient::new` is private, so there is no other way to an omp.

`Launch::check` gives a complete start or the reason there is none, `Checked::contain` takes the sandbox, `Ready::connect` gives the `Omp`. What omp loads for it is in `harness/omp`: `native_session.ts` (the one extension omp gets; it loads LUCID's own by name), `refuse_tools_extension.ts`, `native_session.yml`, `native_short_answer.yml`, `native_managed_models.yml`, `managed_models.ts`, `env_names.json`. `start_preload.ts`, `omp_bun`, the two empty settings files and `desktop/start_folder.ts` are those of #1173, unchanged; `desktop/omp_bin.ts` is that of #1173 with `ompScript` of #1219; `dotenv_read.ts` is that of #1173 and also reads the user's own files by `env_names.json`.

At every start:

- omp starts in a new folder of LUCID's own (mode 0700) with an empty `bunfig.toml` and a `tsconfig.json` with `{}`, and goes to the workspace by `--cwd`. Bun gets both files by its flags, no dotenv files, and `start_preload.ts`. A session with a shell also has its rules for commands in that folder. The folder is removed with its omp, and what an ended engine left is removed by the next start.
- omp is the `dist/cli.js` of omp's package in a version of `TESTED_OMP`. Bun is a version of `TESTED_BUN`, asked once per file. Anything else starts nothing. `find_omp` decides by what is on disk and runs no omp.
- The variables are those the user started LUCID with, the vault's keys and the workspace's secrets by the name rules of `lucid-vault`, and LUCID's own. The names in `harness/omp/env_names.json` and the `LUCID_` names of the user's environment are not handed on, also not from the user's `.env` files; that file also says which names count only from the environment LUCID was started with and which count from `~/.env` but not from omp's own two files. `Omp::names_left_out` names what was left out of which file, for the host to tell the user once. `NODE_PATH` and `BUN_RUNTIME_TRANSPILER_CACHE_PATH` are handed on with absolute paths outside the workspace. `Environment::only` is the setting "Give the agent only these variables". `PI_CONFIG_DIR`, `PI_CODING_AGENT_DIR`, `OMP_PROFILE`, `LUCID_SCANNER_DIR` and `SCANNER_PYTHON` are always set, from the user's shell or his own `.env` files, and `NO_PROXY` and `no_proxy` always name this machine. A name that may not be handed over refuses the start by that name.
- The names to hide from tool results always include the keys and secrets this start hands over, and the user's variables whose names have the shape of a credential's.
- The scanner's Python starts with `-E -s -B` and its own few variables, as in #1166.
- omp loads LUCID's extensions and no others, by absolute path. A part the session needs refuses it by name when it is not on disk, does not load, does not register or does not finish; in a sub-agent it refuses every tool call. A part it can do without has 6 s; one that throws or is late is left out with everything it registered, and `Omp::left_out` names it for each session. Program files in omp's command folders are not loaded; text commands are.
- The chat starts with `--approval-mode always-ask`, as the original does; the default of omp runs every tool unasked. LUCID's settings files are the last. LUCID's list of rules for commands is empty, which replaces the list of the user and the project, so omp asks about every command; what their rules deny, LUCID's gate refuses inside omp. The allowing of a tool is taken away (`bash_rules.rs`, `desktop/bash_rules.ts` d024193b71de065ab26139bf4f9a6301c0fda377). LUCID adds no rule of its own for every command, because omp refuses a sub-agent what it would have to ask. With the real omp: `lucid-engine/tests/real_omp_approvals.ts`.
- `Models::Managed` names the permitted models. Each of omp's roles gets one of them, and omp's model registry offers and serves only these, each at an address of omp's catalog, of an extension of LUCID or of `Permitted::addresses`. An address below the one in `Permitted::addresses` is taken when it reads the same after parsing and has no percent sign there. Addresses of providers and the `OTEL_` names in the user's variables are not handed on. omp's web search is a model of its own kind: it runs when the host permits one (`web/exa` in `Permitted::models` and for the role `web`) or when the chat's model has a search of its own, else the tool answers "No web search model configured." `tests/omp_real.rs` compares the roles with omp's own list and runs a sub-agent for each agent omp lists.
- A short answer has no tools, and a hook refuses every call of one.
- LUCID's files, settings and folder, Bun, omp and the scanner do not lie in omp's own folder, also not through a link, and the start folder does not lie in the workspace.

The arguments and variables of a start differ from the original by design, so the table of `short_answers` does not compare them. `tests/omp_real.rs` starts the real omp of the repository (after `bun install`), and the one named by `LUCID_TEST_OMP`, with a model on this machine and a workspace full of settings, program files and variables; without an omp it says "skipped". `omp-gate-probe.yml` runs it with the Bun LUCID ships and every omp of `TESTED_OMP`. Unix only; on Windows the code is type checked.

## short_answers (desktop/acp_backend.ts f44679ab67a1b8704c15d43aae2d8a67b910d8e9: `complete`, `completeOn`, `warmSpare`, `startUtil`, and the start arguments in `ompConfigArgs`)

Rust: `src/short_answers/` (`mod.rs` questions and process, `models.rs` which model, `queue.rs`), `tests/short_answers.rs`; the start is `omp_start`. Here and not in `lucid-features`: it needs only the ACP client, `omp_start` and the lockdown predicate. Nothing calls it yet.

The cases are a table, `diff/short_answers_cases.json`, which both versions run against the same scripted omp (`harness/mcp/testing/fake_acp_steps.ts`). `bun native/crates/lucid-models/diff/short_answers.ts` runs the original and records arguments, variables, messages, answers and progress; the Rust test runs the table natively, compares messages, answers and progress, and fails when a case changed since it was recorded. It needs `bun` on PATH, and unix.

| TS | Rust |
| --- | --- |
| `complete(system, user, opts)` | blocking `ShortAnswers::ask(&Question, progress) -> Answer { text, end }` |
| `onPhase`, `onModel` | `Progress`, called on the asking thread |
| `warmSpare(model)` | blocking `warm(model)` |
| `restart()` for this process | `restart()`; `close()` for good, also when dropped |
| `holdForFolderChange(work)` for this process | `without_process(work)` |
| `completionModel(model)` | `ModelRule::choose` |
| settings, lock, workspace | the `Host` trait, asked each time |
| `enforceOneActiveAccounts()` | the host's part, named at `Host::launch` |

What the host has to state, without a default:

- In which sandbox the process runs (`Host::sandbox`): a wrapped start, or the reason there is none. A wrapped start names its wrapper by absolute path and carries the program and its arguments unchanged. No answer, a required sandbox that is missing, or a start that does not fit: nothing starts.
- Which variables are hidden from tool results (`omp_start::Redact`): names, each one the redaction extension takes, or that there are none and how that is known.
- Which models may answer. A `ModelRule` is only made from a `ManagedConfig` (or the statement that there is none), the user's lock and the offered models. `ManagedConfig::read` takes the policy object. An unknown key is left alone. A known key written in another case, `model`, a `config` or `path` wrapper, any unknown key under `models` and a value it cannot understand give no rule. Without a rule nothing is asked; `Host::models` hands on the reason, which names the key and what to do, and it is the refusal the user reads.

The life of the process:

- A start runs on a thread of its own, one at a time, after the end of the process before is confirmed. A question waits for it within its own limits: a cancel or the total limit ends the question, and the start goes on for the next one.
- Every restart begins a new round. A start of an earlier round never runs, and a question that waited for it ends.
- While `without_process` moves the workspace nothing starts, and a question ends with `End::NotStarted`; the original waits for the move.
- A question belongs to the round in which its model rule was read, so a rule of before a restart is never used after it.
- A process that does not answer `session/new` or `session/set_config_option` in time is ended, and the next question gets a new one. When it was `warm` that ran out of time, the process is left to the question that may be on it, and the next question's start ends it.
- A start thread that is still in the host when its start is given up (a restart, a move, `close`, the drop of `ShortAnswers`) finishes that call and starts no process; one still in `Host::launch` also makes no start folder and asks for no sandbox. A call that is already running is not waited for, also by `without_process`.

What the start and the answer do:

- Under a lock or managed lists the model is always named. It is chosen once the process is up and looked at again right before the question leaves; a rule that changed meanwhile refuses the question. When omp takes neither the model nor the fallback there is no answer. Only an error omp answers with is a refusal: a cancel, a time-out or the end of the process ends the question as what it is.
- An answer takes the pieces of its own session. A session has no MCP servers. A request from omp is answered with an error.
- The text of a question is text: a name after an `@` in it adds no file, and a `/` at its beginning is no command.
- An answer over 16 MiB ends the question.
- There is no fallback to the chat's process: the answer is none, with `End::NotStarted`.
- Thinking starts the stall clock again. The total limit ends an answer that only thinks; nothing moves it.
- A character cut between two reads, or an emoji cut between two pieces (`Handlers::on_halves`), stays whole.
- A question canceled while it waits for its turn ends at once.
- A prepared session of another workspace is replaced by the next `warm`.
- Whatever came before the end is the answer, and a stalled turn is closed, not canceled, both as in the original.

The host brings the settings files, the per-call-model and the skills file among them, and the sandbox around the start. The shared-connection path has no port.
