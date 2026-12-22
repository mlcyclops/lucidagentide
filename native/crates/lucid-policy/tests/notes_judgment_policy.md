# judgment_policy: test map and contract notes

TS tests: 12. Rust tests: 12 (tests/ts_judgment_policy.rs).

| TS test | Rust test |
| --- | --- |
| lock off: the stored choice passes through unclamped | ts_judgment_policy_lock_off_the_stored_choice_passes_through_unclamped |
| lock on: a judge-using choice is pinned to llm; ... | ts_judgment_policy_lock_on_a_judge_using_choice_is_pinned_to_llm_the_stored_choice_survives |
| lock on with llm already chosen is locked but not clamped ... | ts_judgment_policy_lock_on_with_llm_already_chosen_is_locked_but_not_clamped |
| none sends nothing anywhere, so lockdown keeps it (P-JEV.5) | ts_judgment_policy_none_sends_nothing_anywhere_so_lockdown_keeps_it |
| an unknown or absent stored value is the default, none ... | ts_judgment_policy_an_unknown_or_absent_stored_value_is_the_default_none |
| none is no judge model at all, whatever is configured | ts_judgment_policy_none_is_no_judge_model_at_all_whatever_is_configured |
| llm: local providers first, then the chat model, never Jev | ts_judgment_policy_llm_local_providers_first_then_the_chat_model_never_jev |
| typesafe: Jev first, then the same; auto: Jev only with a saved key | ts_judgment_policy_typesafe_jev_first_then_the_same_auto_jev_only_with_a_saved_key |
| a chat model that is itself a local provider model appears once; ... | ts_judgment_policy_a_chat_model_that_is_itself_a_local_provider_model_appears_once |
| writes the judge ROLE and its fallback chain, never the legacy ... key | ts_judgment_policy_writes_the_judge_role_and_its_fallback_chain_never_the_legacy_key |
| an empty chain pins the role to a selector nothing matches ... | ts_judgment_policy_an_empty_chain_pins_the_role_to_a_selector_nothing_matches |
| writeJudgmentOverlay replaces the file wholesale on every spawn | ts_judgment_policy_write_judgment_overlay_replaces_the_file_wholesale_on_every_spawn |

## API the tests assume

- `enum JudgmentProvider { None, Auto, Typesafe, Llm }`: Copy, PartialEq, Debug, `as_str()`, `FromStr`.
- `const JUDGMENT_PROVIDERS: [JudgmentProvider; 4]`, `DEFAULT_JUDGMENT_PROVIDER`, `JEV_SELECTOR: &str`, `NO_JUDGE_SELECTOR: &str`.
- `parse_judgment_provider(v: Option<&str>) -> JudgmentProvider`. TS takes `unknown`; a non-string (the `{ mode: "typesafe" }` case) maps to `None`. Exact, case-sensitive match.
- `resolve_judgment_provider(stored: Option<&str>, locked: bool) -> ResolvedJudgmentProvider`.
- `struct ResolvedJudgmentProvider { stored, effective: JudgmentProvider, clamped: bool, locked: bool }`: PartialEq, Debug.
- `jev_active(effective: JudgmentProvider, key_set: bool) -> bool`.
- `struct JudgeChainInput { effective: JudgmentProvider, key_set: bool, locals: Vec<String>, chat_model: String }`.
- `judge_chain(i: &JudgeChainInput) -> Vec<String>`.
- `judgment_overlay_yaml(chain: &[String]) -> String`. Strings are written with JSON.stringify semantics (`"`, `\\`, `\n`, `\t`, control chars as `\u00XX` lowercase hex; non-ASCII kept raw).
- `write_judgment_overlay(path: &Path, chain: &[String]) -> std::io::Result<()>` (TS throws; Rust returns the error). Tests call `.unwrap()`.

## Differential JSON shapes (diff/cases_judgment_policy.ts)

- parseJudgmentProvider: input `{ "v": string|null }`, output string (provider text).
- resolveJudgmentProvider: input `{ "stored": string|null, "locked": bool }`, output `{ "stored": str, "effective": str, "clamped": bool, "locked": bool }`.
- jevActive: input `{ "effective": str, "keySet": bool }`, output bool.
- judgeChain: input `{ "effective": str, "keySet": bool, "locals": [str], "chatModel": str }`, output `[str]`.
- judgmentOverlayYaml: input `{ "chain": [str] }`, output str.
- writeJudgmentOverlay: not differential (file I/O; body equals judgmentOverlayYaml, covered by the unit test).
