# Porting notes: lucid-vault

Rust port of six `desktop/*.ts` modules: `device_code`, `market_token`, `oauth_failure`, `oscrypt_seed`, `secret_intake_view`, `vault_hint`. The TS originals are untouched.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/device_code.ts` | `ae8fab04faede01ab9cc621f13747fc0508e68b3` | `203da84289` |
| `desktop/market_token.ts` | `693eb973ad82d84e4b2935bdd4654c620a9e06ad` | `203da84289` |
| `desktop/oauth_failure.ts` | `8a160f6cade1b78f7b963a2308a2886fcefba293` | `203da84289` |
| `desktop/oscrypt_seed.ts` | `0aff6fbaeea089b1411f150a5e9c7d7a3118f46e` | `203da84289` |
| `desktop/secret_intake_view.ts` | `859536f417adf009381a1859ab78de99ae06322e` | `c69437800a` |
| `desktop/vault_hint.ts` | `a37dbee43dc72d69dbdb420a98f174caa739de35` | `203da84289` |

## Dependencies

| Crate | Why |
| --- | --- |
| `regex` | `device_code`, `oauth_failure`: the JS regexes are ported verbatim. JS `\b`, `\w`, `\d` and the `i` flag are ASCII-only without the `u` flag, so those parts use `(?i-u:...)` and explicit classes. JS `\s` is spelled out as an explicit set (includes U+FEFF, excludes U+0085). |
| `serde_json` (`preserve_order`) | `market_token`, `oscrypt_seed`, `secret_intake_view`: key order and compact output are observable (`JSON.stringify`). |
| `serde` (derive) | camelCase wire names on `secret_intake_view` structs and manager kinds. |

No `url` crate: `device_url_allowed` uses a 20-line WHATWG-style parse (trim C0/space, drop tab/CR/LF, case-fold scheme and host, skip userinfo, validate port). Only the fixture-relevant `new URL` behaviour is matched.

## API deltas from TS

- `DEVICE_LOGIN_ALIASES` is `device_login_alias(id)`. `DeviceCodeScanner::code()` returns `Option<String>`.
- The `oauth_failure` module-level `Map` is the caller-owned `OauthFailures`; `Date.now()` is the injected `now_ms`.
- `renew_record` is synchronous with an injected `FnMut(&FetchRequest) -> Result<FetchResponse, FetchError>`. The TS `AbortSignal.timeout(8000)` is the transport's job (`RENEW_TIMEOUT_MS`). `ok` is status 200..=299. Headers (`content-type: application/x-www-form-urlencoded`, POST) are the transport's contract.
- `SecretIntakeResult` and `SecretCallResult` are enums (no serde): the TS `stored`/`ok` boolean discriminants are not modeled. `SecretStoredView` has no `stored` field, as in TS; `is_secret_stored_view` checks the wire `stored === true` on a `serde_json::Value`.
- Secret-bearing structs (`TokenRecord`, `AuthView`) have hand-written `Debug` that omits tokens.

## Quirks kept (not fixed)

- `DeviceCodeScanner::new(0)` keeps everything (JS `slice(-0)` is `slice(0)`).
- `extract_oauth_failure(.., cap = 0)` drops the last char then appends an ellipsis (U+2026) (JS `slice(0, -1)`).
- `is_secret_stored_view` ignores whether the object is an array (arrays fail on missing keys).
- `view_of` copies `drive_expires_at` only when a non-empty drive token exists.
- `oscrypt_seed`: output matches `JSON.stringify` for integer-like object keys (JS orders them first, ascending) and integer-valued floats (`1.0` prints `1`); implemented in `js_shape`.

## Known divergences (documented, not fixed)

- `is_show_code_login` uses own-key semantics. TS `oauthId in DEVICE_LOGIN_ALIASES` also answers true for inherited names (`toString`, `constructor`, `__proto__`); that quirk is deliberately not copied.
- `Number(expires_in)`: arrays (`[5]` gives 5 in JS), hex/octal/binary strings (`"0x10"` gives 16) are NaN here, so the default 3600 s applies.
- `seed_instance_from_canonical`: an integer above 2^53 in the instance text keeps exact digits here; TS prints the rounded double (`12345678901234567000`).
- `renew_record` takes `&TokenRecord` (TS took and returned records by value).
- `device_url_allowed` percent-decodes the host like WHATWG (`auth%2eopenai.com` is allowed); IDNA mapping is still absent.
- `vault_hint` counts use a port of JS `Number::toString` (`1e+21`, `1e-7`).
- `DeviceCodeScanner` `keep` and `extract_oauth_failure` `cap` count `char`s, not UTF-16 units. `market_token` string limits (`MAX_TOKEN`, 320) do count UTF-16 units, as TS does.
- `market_token` times are `i64`; JS floats are truncated (fractional ms lost). `Number(expires_in)` handles JSON numbers, numeric strings and `Infinity`; hex/octal strings give NaN.
- `device_url_allowed`: no IDNA, so IDNA spellings that WHATWG folds to `auth.openai.com` are rejected here (fail closed).
- `serde_json` has a recursion limit of 128 nesting levels; `JSON.parse` has none. Integers above 2^53 keep exact digits where JS rounds.
- The U+2014 in the hint text is kept byte-identical via a `\u{2014}` escape.

## Test mapping (TS test to Rust test)

Rust tests live in `tests/<module>.rs` and call only the public API. Name rule: `ts_<file>_<describe>_<test>` in snake_case,
`char_<module>_<behavior>` for modules with no TS tests, `diff_<function>` for the differential replay.

| TS file | TS tests | Rust file | Rust tests |
| --- | --- | --- | --- |
| device_code.test.ts | 9 | tests/device_code.rs | 9 `ts_device_code_*` |
| oauth_failure.test.ts | 11 | tests/oauth_failure.rs | 11 `ts_oauth_failure_*` (card names from `MAJORS` pinned as constants: auth_status.ts is outside the crate) |
| oscrypt_seed.test.ts | 11 | tests/oscrypt_seed.rs | 11 `ts_oscrypt_seed_*` |
| vault_hint.test.ts | 10 | tests/vault_hint.rs | 10 `ts_vault_hint_*` |
| (none) market_token.ts | 0 | tests/market_token.rs | 19 `char_market_token_*` |
| (none) secret_intake_view.ts | 0 | tests/secret_intake_view.rs | 9 `char_secret_intake_view_*` |
| gen.ts fixtures | n/a | tests/differential.rs | 18 `diff_*`, one per public function, >= 10 cases each |

Not differentially checkable (covered by the ported tests): `OauthFailures::record/clear/get` (Date.now and module-level Map; the scanner is checked as chunk sequences),
`RENEW_TIMEOUT_MS` (AbortSignal.timeout, the transport's job), `secret_intake_view` serde wire shapes and `SecretManagerOutcome`
(pure types; covered by `char_secret_intake_view_*`).

Known deliberate divergences the fixtures avoid: `DeviceCodeScanner` keep and `extract_oauth_failure` cap count chars, TS counts UTF-16
units (fixtures use BMP text only); `parse_token_record` times are i64 (fractional or > i64 JS numbers are not in the fixtures).
Fixtures that pin JS-specific behavior the Rust port must reproduce: JS `\s`, `\b`, `.` and case-folding in the regexes (NBSP, FEFF, NEL, U+2028,
U+017F, Kelvin sign), `new URL` host normalisation, `JSON.stringify` number formatting (`1.0`, `1e3`, 20-digit ints), JS number to string in
`locked_vault_hint` (`1e21`, `1e-7`), `Number(expires_in)` coercion (strings, booleans, arrays), `in` on a plain object not being used for aliases.

Accepted divergences (owner decision, round 2), no fixtures for them:
- oscrypt_seed: JSON integers above 2^53 (e.g. 12345678901234567890) in Local State. TS JSON.parse/stringify rounds them (prints 12345678901234567000); the Rust port keeps the digits. Local State holds no such numbers in practice.
- `isShowCodeLogin` in TS uses `in`, so inherited names ("constructor", "__proto__") read true; Rust answers false. Those ids are excluded from the is_show_code_login fixtures.
- `Number(expires_in)` coercion of arrays and hex strings in renew_record; Google sends a decimal string or number.

`secret_manager_label` has only 6 possible inputs, so its differential test covers all 6 instead of the >= 10 cases rule.

## Gitignore trap

The repo root `.gitignore` has `*secret*`, which silently untracks `secret_intake_view.rs` (src and tests) while local `cargo test` stays green. `native/crates/lucid-vault/.gitignore` re-includes them with `!secret_intake_view.rs`. Verify a port with `git ls-files` or a clean-clone build, not only a local test run.
