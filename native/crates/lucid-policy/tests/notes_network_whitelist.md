# network_whitelist and incident_store test notes

## Mapping (network_whitelist: 25 TS tests, 25 Rust tests)

| TS test | Rust test |
| --- | --- |
| missing / partial / non-bool posture defaults to both ON (pre-checked) | ts_network_whitelist_missing_partial_non_bool_posture_defaults_to_both_on_pre_checked |
| a posture-less store loads with the permissive default (upgrade path) | ts_network_whitelist_a_posture_less_store_loads_with_the_permissive_default_upgrade_path |
| setPosture patches + preserves entries | ts_network_whitelist_setposture_patches_preserves_entries |
| pulls the host from a URL, a bare host, and a scheme-less URL; strips port + case | ts_network_whitelist_pulls_the_host_from_a_url_a_bare_host_and_a_scheme_less_url_strips_port_case |
| empty / junk -> null | ts_network_whitelist_empty_junk_null |
| exact match only itself | ts_network_whitelist_exact_match_only_itself |
| wildcard matches the base and any subdomain | ts_network_whitelist_wildcard_matches_the_base_and_any_subdomain |
| TLD-level wildcard (*.com) matches any .com host but not a look-alike | ts_network_whitelist_tld_level_wildcard_com_matches_any_com_host_but_not_a_look_alike |
| case-insensitive; leading dot tolerated; empty guards | ts_network_whitelist_case_insensitive_leading_dot_tolerated_empty_guards |
| valid + invalid dotted quads | ts_network_whitelist_valid_invalid_dotted_quads |
| single-IP match | ts_network_whitelist_single_ip_match |
| CIDR membership | ts_network_whitelist_cidr_membership |
| malformed CIDR / non-ip host -> false (fail-closed) | ts_network_whitelist_malformed_cidr_non_ip_host_false_fail_closed |
| an always-scoped domain wildcard grants an otherwise-unknown host, in any context | ts_network_whitelist_an_always_scoped_domain_wildcard_grants_an_otherwise_unknown_host_in_any_context |
| an always-scoped IP CIDR grants a literal-IP host | ts_network_whitelist_an_always_scoped_ip_cidr_grants_a_literal_ip_host |
| a project-scoped entry grants ONLY within its own workspace (path normalized) | ts_network_whitelist_a_project_scoped_entry_grants_only_within_its_own_workspace_path_normalized |
| a loop-scoped entry grants ONLY inside a goal loop | ts_network_whitelist_a_loop_scoped_entry_grants_only_inside_a_goal_loop |
| no match / empty store / null store -> none (fail-closed) | ts_network_whitelist_no_match_empty_store_null_store_none_fail_closed |
| a malformed entry is skipped, never granted | ts_network_whitelist_a_malformed_entry_is_skipped_never_granted |
| null/undefined budget is unlimited; otherwise used < budget | ts_network_whitelist_null_undefined_budget_is_unlimited_otherwise_used_budget |
| normProject trims trailing separators + lowercases | ts_network_whitelist_normproject_trims_trailing_separators_lowercases |
| sanitize drops entries missing id or pattern and normalizes enums | ts_network_whitelist_sanitize_drops_entries_missing_id_or_pattern_and_normalizes_enums |
| sanitize keeps a valid auth ref but drops a secret-less / bad-kind one | ts_network_whitelist_sanitize_keeps_a_valid_auth_ref_but_drops_a_secret_less_bad_kind_one |
| sanitize NEVER stores a raw secret field even if present in input | ts_network_whitelist_sanitize_never_stores_a_raw_secret_field_even_if_present_in_input |
| upsert replaces by id; remove deletes by id (both pure) | ts_network_whitelist_upsert_replaces_by_id_remove_deletes_by_id_both_pure |

## Rust API assumed (approved by Main)

- `lucid_policy::json::Value` { Null, Bool(bool), Number(f64), String(String), Array(Vec<Value>), Object(Vec<(String, Value)>) }, `Value::parse(&str) -> Result<Value, _>`. `sanitize_store(&Value)`, `sanitize_posture(&Value)`.
- `WhitelistEntry { id, kind: EntryKind, pattern: String, zone: NetZone, scope: TrustScope, project: Option<String>, call_budget: Option<f64>, auth: Option<AuthRef>, added_at: Option<f64> }`, derives Clone, Debug, PartialEq.
- `AuthRef { kind: AuthKind, vault_ref, username, header, note: Option<String> }`.
- `WhitelistStore { version: u32 (or any int compared to 1), entries: Vec<WhitelistEntry>, posture: EgressPosture, unreadable: bool }`, Debug.
- `EgressPosture { allow_all: bool, allow_web_search: bool }` Copy + PartialEq + Debug; `pub const DEFAULT_POSTURE: EgressPosture`.
- `PartialEgressPosture { allow_all: Option<bool>, allow_web_search: Option<bool> }` for `set_posture(&WhitelistStore, &PartialEgressPosture)`.
- `WhitelistContext { project: Option<String>, r#loop: Option<bool> }` (field `loop` is a keyword, so `r#loop`).
- `whitelist_match(Option<&WhitelistStore>, &str, &WhitelistContext) -> Option<&WhitelistEntry>`; `whitelist_verdict(...) -> WhitelistVerdict { Allow, None }` (as_str "allow"/"none").
- `normalize_host(&str) -> Option<String>`, `ipv4_to_int(&str) -> Option<u32>` (compared to integer literals), `is_ipv4`, `match_ip`, `match_domain`, `norm_project(&str) -> String`, `within_call_budget(used: f64, budget: Option<f64>)`, `upsert_entry(&WhitelistStore, &WhitelistEntry)`, `remove_entry(&WhitelistStore, &str)`, `empty_store()`.

Ambiguity choices:
- TS null vs undefined store both map to `None`; the `undefined` assertion is folded into the `None` one.
- TS "malformed entry with no pattern" becomes an entry with `pattern: ""` (a Rust struct cannot omit the field). TS skips it via `typeof pattern !== "string"`; with "" `match_domain` returns false, so the verdict is the same.
- "never stores a raw secret" asserts on `format!("{:?}")` instead of JSON.stringify.
- load_whitelist / save_whitelist take the path; covered by `network_store.rs`, `network_cases.rs` and `files.rs` in temp dirs, not diffed.

## Differential cases JSON shape (diff/cases_network_whitelist.ts)

Every case `input` is the argument list as a JSON array for multi-arg fns, or the single argument for one-arg fns. `output` is the TS result, undefined -> null.

- normalizeHost: input string, output string|null
- isIpv4: input string, output bool
- ipv4ToInt: input string, output number|null
- matchDomain: input [pattern, host], output bool
- matchIp: input [pattern, host], output bool
- normProject: input string, output string
- whitelistMatch: input [store|null, target, ctx {project?, loop?}], output entry object|null (entry keys: id, kind, pattern, zone, scope, project?, callBudget?, auth?, addedAt?)
- whitelistVerdict: same input, output "allow"|"none"
- withinCallBudget: input [used, budget|null], output bool
- sanitizeStore: input any JSON, output {version, entries:[entry], posture:{allowAll, allowWebSearch}}; optional entry/auth keys absent when unset (auth: kind, vaultRef, username?, header?, note?)
- sanitizePosture: input any JSON, output {allowAll, allowWebSearch}
- setPosture: input [store, {allowAll?, allowWebSearch?}], output store
- upsertEntry: input [store, entry], output store
- removeEntry: input [store, id], output store
- emptyStore: input [], output store

Notes for the harness: `normalizeHost` uses WHATWG URL (punycode: "https://bücher.de/x" -> "xn--bcher-kva.de"; "http://[::1]:80/" -> "::1"; "http://" -> "http" via the regex fallback; "C:\\Users\\x", "host:22", "mailto:a@b.com" -> null). Numbers: callBudget floors (3.7 -> 3), addedAt kept as given (12.5).

## incident_store (no TS tests): tests/char_incident_store.rs, 16 characterization tests

Assumed API (approved): `engine_data_root(Option<&str>, home: &str) -> Option<PathBuf>`, `incident_dir(Option<&str>, &str) -> Option<PathBuf>`, `record_incident(&IncidentInput, Option<&Path>, now: i64) -> Option<IncidentMeta>`, `list_incidents(Option<&Path>) -> Vec<IncidentMeta>`, `read_incident(&str, Option<&Path>)`, `incident_report(&str, Option<&Path>) -> Option<String>`, `mark_incident_seen(&str, Option<&Path>) -> bool`, `update_incident(&str, &IncidentPatch, Option<&Path>, home: &str)`, `IncidentPatch { outcome, events: Option<Vec<IncidentEvent>>, summary: Option<String> }`, `INCIDENT_KEEP`.
`IncidentMeta { id, created_at: i64, kind, outcome, issue_title, issue_body, report_path: PathBuf, seen, input: StoredInput }`; `StoredInput` has the IncidentInput fields minus home. Times are i64 and pid i64, matching tests/ts_incident_report.rs (`T0: i64`, `IncidentLog`).
Tests: keep const, engine_data_root (unix paths), incident_dir, record without dir, record writes + redacts, logs diagnostics stripped, unwritable dir, list missing dir, list newest first + skips foreign/malformed, prune to 20, read round trip + bad ids, field validation (v, id mismatch, kind, outcome, text bound 2000, events required, event at type, processes action and pid, logs max 4, non-object, seen type), report rebuilt not read from .md, mark seen, update settle + append + redact, update error paths. Not diffed: every fn touches the filesystem except engine_data_root/incident_dir (which read process env defaults; Rust takes them explicitly).
