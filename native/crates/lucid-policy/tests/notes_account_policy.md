# Test notes: account_policy and gate_audit

## account_policy (16 TS tests, 16 Rust tests; 3 ignored)

| TS test | Rust test |
| --- | --- |
| one account per OAuth identity; an active row beats a parked sibling of the same identity | ts_account_policy_one_account_per_oauth_identity_an_active_row_beats_a_parked_sibling_of_the_same_identity |
| stored oauth record contributes ONLY a rename; identities default to a humanized label | ts_account_policy_stored_oauth_record_contributes_only_a_rename_identities_default_to_a_humanized_label |
| legacy env key appears as its own account ONLY until a stored account holds the same value | ts_account_policy_legacy_env_key_appears_as_its_own_account_only_until_a_stored_account_holds_the_same_value |
| persisted activeId wins; a stale activeId falls back to omp precedence (unparked oauth first) | ts_account_policy_persisted_activeid_wins_a_stale_activeid_falls_back_to_omp_precedence_unparked_oauth_first |
| keys are last4-masked, never the value | ts_account_policy_keys_are_last4_masked_never_the_value |
| validAccountName trims, collapses whitespace, and refuses markup or novels | ts_account_policy_validaccountname_trims_collapses_whitespace_and_refuses_markup_or_novels |
| activate parks the others, unparks the target, and NEVER touches omp-disabled rows or other providers | ts_account_policy_activate_parks_the_others_unparks_the_target_and_never_touches_omp_disabled_rows_or_other_providers (ignored) |
| parkAllOauth silences every active row so an env key wins omp's precedence; disconnect removes ONE identity | ts_account_policy_parkalloauth_silences_every_active_row_so_an_env_key_wins_omp_s_precedence_disconnect_removes_one_identity (ignored) |
| missing vault fails closed: empty lists, zero-change results, never a throw | ts_account_policy_missing_vault_fails_closed_empty_lists_zero_change_results_never_a_throw (ignored) |
| offers the OTHER subscription account before a key account, and names the one that hit the limit | ts_account_policy_offers_the_other_subscription_account_before_a_key_account_and_names_the_one_that_hit_the_limit |
| falls back to a key account (metered) when no other subscription account exists | ts_account_policy_falls_back_to_a_key_account_metered_when_no_other_subscription_account_exists |
| offers nothing when the provider holds only the account that hit the limit | ts_account_policy_offers_nothing_when_the_provider_holds_only_the_account_that_hit_the_limit |
| the account on record as active wins, even when it is the older login | ts_account_policy_the_account_on_record_as_active_wins_even_when_it_is_the_older_login |
| no account on record, a key account on record, or one that is gone: the newest login wins | ts_account_policy_no_account_on_record_a_key_account_on_record_or_one_that_is_gone_the_newest_login_wins |
| the legacy no-identity row is an identity of its own | ts_account_policy_the_legacy_no_identity_row_is_an_identity_of_its_own |
| one active identity (even over several rows) or none needs nothing | ts_account_policy_one_active_identity_even_over_several_rows_or_none_needs_nothing |

The 3 vault-applier tests exercise `desktop/auth_vault.ts` (bun:sqlite), not account_policy, and auth_vault is not in the port list. They are present as `#[ignore]` empty tests so the count matches; not stubs of ported behavior.

### Rust API assumed (contract choices)

- Inline TS union `"key" | "oauth"` -> `pub enum AccountKind { Key, Oauth }` (as_str/FromStr "key"/"oauth"), PartialEq + Debug.
- `StoredAccount { id: String, name: String, kind: AccountKind, key: Option<String>, identity_key: Option<String>, created_at: <number> }`. Tests write `1 as _`, so i64 or f64 both compile.
- `AccountView { id, name, kind, active: bool, identity: Option<String>, key_last4: Option<String>, parked: Option<bool>, removable: bool }`, Debug. OAuth views carry `parked: Some(..)`, key views `None` (TS leaves it undefined).
- `OauthRowLite { identity_key: Option<String>, disabled_cause: Option<String> }`.
- `DeriveArgs { oauth_rows: Vec<OauthRowLite>, stored: Vec<StoredAccount>, legacy_key: Option<String>, active_id: Option<String> }`; `derive_accounts(&DeriveArgs) -> Vec<AccountView>`.
- `oauth_account_id(Option<&str>) -> String`, `identity_label(Option<&str>) -> String`.
- `pub const LUCID_INACTIVE_CAUSE: &str`, `pub const LEGACY_KEY_ACCOUNT_ID: &str`.
- `switch_offer(&str, &[AccountView]) -> Option<SwitchOffer>`; `SwitchOffer { provider_id: String, from: Option<String>, to: SwitchTarget }`; `SwitchTarget { id: String, name: String, kind: AccountKind }` (TS anonymous `to` type named `SwitchTarget`). Both PartialEq + Debug.
- `one_active_keep(&[ActiveRow], Option<&str>) -> Option<KeepIdentity>` with `KeepIdentity { identity_key: Option<String> }` (adopted from Impl; tests flatten via a local `keep` helper); `ActiveRow { identity_key: Option<String>, updated_at: <number> }` (TS anonymous row type named `ActiveRow`).
- `valid_account_name(&str) -> Option<String>`. TS takes `unknown`; non-string inputs (always null) are covered in diff cases only, the harness maps a non-string JSON input to expected null without calling Rust.
- "JSON.stringify(v) does not contain the key" -> `format!("{v:?}")` does not contain it.
- Falsy checks: TS `!identityKey`, `!optionId`, `args.legacyKey &&`, `args.activeId &&` treat "" like null. Diff cases include "" for each.
- `t.length <= 48` counts UTF-16 code units; diff case "ünïcödé 名前" is all BMP so chars == units there.

## gate_audit (3 TS tests, 3 Rust tests)

| TS test | Rust test |
| --- | --- |
| an explicit deny optionId -> 'denied by you' (your decision) | ts_gate_audit_an_explicit_deny_optionid_denied_by_you_your_decision |
| no optionId (turn ended / disconnected while pending) -> fail-closed, NOT you | ts_gate_audit_no_optionid_turn_ended_disconnected_while_pending_fail_closed_not_you |
| a timeout -> fail-closed (no response), NOT you, even if an optionId were present | ts_gate_audit_a_timeout_fail_closed_no_response_not_you_even_if_an_optionid_were_present |

- `gate_deny_reason(Option<&str>, timed_out: bool) -> &'static str` (or String; tests compare with `assert_eq!` against &str, both work). TS default `timedOut = false` -> explicit `false`. TS null and undefined both -> None; `Some("")` is falsy -> "fail-closed (turn ended)".

## Differential case JSON shapes

`diff/cases_account_policy.ts` (undefined -> null everywhere):

- `oauthAccountId` (11): input `string | null`; output `string`.
- `identityLabel` (11): input `string | null`; output `string`.
- `deriveAccounts` (12): input `{oauthRows: [{identityKey: string|null, disabledCause: string|null}], stored: [{id, name, kind: "key"|"oauth", key?: string, identityKey?: string, createdAt: number}], legacyKey?: string, activeId?: string}` (absent fields simply missing); output array of `{id, kind, active, parked?, removable, identity?, name}` for oauth and `{id, name, kind, active, keyLast4: string|null, removable}` for key (JSON key order differs by kind; compare as objects, absent == null).
- `switchOffer` (14): input `{providerId: string, accounts: AccountView[]}`; output `null | {providerId, from: string|null, to: {id, name, kind}}`.
- `oneActiveKeep` (12): input `{active: [{identityKey: string|null, updatedAt: number}], activeId: string|null}` (null = TS undefined); output `null | {identityKey: string|null}`.
- `validAccountName` (13): input any JSON (`string`, number `42`, `null`); output `string | null`. Non-string input -> null.

`diff/cases_gate_audit.ts`:

- `gateDenyReason` (11): input `{optionId: string|null, timedOut: boolean}`; output `string`.

No side-effect functions in either module.
