# Porting notes: lucid-vault

Rust port of six `desktop/*.ts` modules: `device_code`, `market_token`, `oauth_failure`, `oscrypt_seed`, `secret_intake_view`, `vault_hint`. The TS originals are untouched.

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

- Lengths and caps count `char`s, not UTF-16 units (`keep`, `cap`, `MAX_TOKEN`, `max=320` use UTF-16 count in `market_token`; `cap` and `keep` use chars).
- `market_token` times are `i64`; JS floats are truncated (fractional ms lost). `Number(expires_in)` handles JSON numbers, numeric strings and `Infinity`; hex/octal strings give NaN.
- `device_url_allowed`: no IDNA, no percent-decoding of the host, so exotic spellings that WHATWG folds to `auth.openai.com` are rejected here (fail closed).
- `serde_json` has a recursion limit of 128 nesting levels; `JSON.parse` has none. Integers above 2^53 keep exact digits where JS rounds.
- `vault_hint` prints counts with Rust `f64` Display (`Infinity` special-cased); JS switches to exponent form at 1e21.
- The U+2014 in the hint text is kept byte-identical via a `\u{2014}` escape.

## Not differentially checkable

`OauthFailures::{record,clear,get}` (stateful; covered by ported tests with an injected clock) and `DeviceCodeScanner` timing-free behaviour is checked as chunk sequences.

## Test mapping

See `tests/` (`ts_<file>_<test>` for ported tests, `char_<module>_<behavior>` for characterization, `tests/differential.rs` against `tests/fixtures/differential.json`). The Test agent's mapping table was not yet available at handoff.
