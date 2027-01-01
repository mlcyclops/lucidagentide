# Porting notes: lucid-vault

Rust port of `harness/crypto/fips_crypto.ts` and of the `desktop/*.ts` modules `auth_vault`, `cred_env`, `cred_vault`, `device_code`, `engine_vault`, `env_file`, `env_name_policy`, `market_auth_store`, `market_token`, `meetings_hub`, `oauth_failure`, `oauth_relogin`, `oscrypt_seed`, `secret_fallback`, `secret_intake_view`, `vault_backup`, `vault_hint`, `vault_store`. The TS originals are untouched.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/device_code.ts` | `ae8fab04faede01ab9cc621f13747fc0508e68b3` | `203da84289` |
| `desktop/market_token.ts` | `693eb973ad82d84e4b2935bdd4654c620a9e06ad` | `203da84289` |
| `desktop/oauth_failure.ts` | `8a160f6cade1b78f7b963a2308a2886fcefba293` | `203da84289` |
| `desktop/oscrypt_seed.ts` | `0aff6fbaeea089b1411f150a5e9c7d7a3118f46e` | `203da84289` |
| `desktop/personal.ts` | `4339946e922951d854e57565595894f48adb2f95` | `8f636e19ea` |
| `desktop/secret_intake_view.ts` | `859536f417adf009381a1859ab78de99ae06322e` | `c69437800a` |
| `desktop/vault_hint.ts` | `a37dbee43dc72d69dbdb420a98f174caa739de35` | `203da84289` |
| `harness/export/safe_export.ts` | `ecb9398635543e409e23bacf717831e33f5b33c5` | `205fee12fc` |
| `harness/export/vault_export.ts` | `0fade9bfbbb058165a05386bc8ac880f36353da5` | `205fee12fc` |
| `harness/personal/agent_kg.ts` | `4525f402f67d49a281547618b537337d714a3800` | `205fee12fc` |
| `harness/personal/crypto.ts` | `e2c8d820caf5ae930badc35bf1942fbcedacf547` | `205fee12fc` |
| `harness/personal/distiller.ts` | `1b5db002947febafb9ccaa36c6e9836435f7cf52` | `205fee12fc` |
| `harness/personal/import_adapters.ts` | `f0cc4f107f437d3a80c0a09e4ab40f49696aa4c8` | `205fee12fc` |
| `harness/personal/importer.ts` | `0865a8079a1b415cd8edde6d32e5147e29311450` | `205fee12fc` |
| `harness/personal/lock.ts` | `79e81ec358001af45abe67cc07e778fb59bb5d84` | `f9ae65931f` |
| `harness/personal/protectors.ts` | `5e8b3fb4ecaaf5e12ef9da118b7a7031e9a74261` | `205fee12fc` |
| `harness/personal/recall.ts` | `52f4bdb52b37d850d4b1de29598d7c87c9b97625` | `205fee12fc` |
| `harness/personal/store.ts` | `b4a94add4df69cc1e60a77c902f5ccb742a84561` | `b3ca8f3390` |
| `harness/personal/unzip.ts` | `280f3133c58462a1ab8912c60bf99c9e94c7cea6` | `205fee12fc` |

## Dependencies

| Crate | Why |
| --- | --- |
| `lucid-policy` | `cred_vault`: `AuthKind` from the `network_whitelist` port. `auth_vault`: `account_policy` (`one_active_keep`, `OauthRowLite`, the LUCID cause). |
| `aes-gcm`, `pbkdf2` | `fips_crypto`: the module compiled in for machines without a native one (std has neither; `lucid-relay-client` already uses both). |
| `libc` (unix) | `files`: the flags for opening a file without following a link and without waiting. |
| `libloading` (Linux, macOS) | `fips_crypto`: OpenSSL 3 and `CommonCrypto` are looked up at run time, since a machine may lack them. |
| `windows-sys` (Windows) | `fips_crypto`: CNG and the registry. `engine_vault`: DPAPI, the start of a process and the number of a file. |
| `rusqlite` (`bundled`) | `auth_vault::sqlite` (owner approved). SQLite 3.55.0 is compiled in: omp writes `agent.db` too, a system library can carry the WAL-reset bug (3.7.0 to 3.51.2), and Windows has no standard one. SQLite updates are ours to follow. |
| `getrandom` | `cred_vault`: the random part of a minted ref. `secret_fallback`: the temp directory suffix (`mkdtemp`). |
| `lucid-base` | `secret_fallback`: `synced_path` and `exe_path` ports. `cred_env`: `git_url`. |
| `url` | `meetings_hub`: `new URL` for the operator's Hub URL, and `URLSearchParams` encoding. |
| `hmac`, `sha2` | `meetings_hub`: the `/ext/hello` proof (std has no SHA-256; `lucid-relay-client` already uses both). |
| `base64` | `meetings_hub`: the base64url nonce. |
| `regex` | `device_code`, `oauth_failure`: the JS regexes are ported verbatim. JS `\b`, `\w`, `\d` and the `i` flag are ASCII-only without the `u` flag, so those parts use `(?i-u:...)` and explicit classes. JS `\s` is spelled out as an explicit set (includes U+FEFF, excludes U+0085). |
| `serde_json` (`preserve_order`, `float_roundtrip`) | `float_roundtrip` so numbers read exactly as `JSON.parse` reads them. `market_token`, `oscrypt_seed`, `secret_intake_view`: key order and compact output are observable (`JSON.stringify`). |
| `serde` (derive) | camelCase wire names on `secret_intake_view` structs and manager kinds. |

`device_code` does not use the `url` crate: `device_url_allowed` uses a 20-line WHATWG-style parse (trim C0/space, drop tab/CR/LF, case-fold scheme and host, skip userinfo, validate port). Only the fixture-relevant `new URL` behaviour is matched.

## The personal store (`personal`)

Port of the store core of `harness/personal/{store,protectors,crypto}.ts`: same files, same key derivation, checked both ways in `tests/personal_bun.rs`. Both sides write under the group lock `personal-store` of the folder, read the file again under it and replace it.

- `Store` holds no key: the caller keeps the `VaultKey` of `unlock` and passes it. Graph text is WTF-8 (`Text`), because a stored statement can hold half a surrogate pair; entries are the JSON objects of the file with accessors, so unknown members survive.
- No `createWithKey` and no device-key enrolment: nothing on this side needs them.
- A new store written here has `"exports":[]`; TypeScript writes that member from the first save after an open.
- The protector check token is Fernet (AES-128-CBC and HMAC-SHA-256); its one block uses `aes_gcm::aes`, so there is no new crate.

## The personal import and export (`personal::{unzip,adapters,importer,export}`)

Port of `harness/personal/{unzip,import_adapters,importer}.ts`, `harness/export/vault_export.ts`, the CUI archive and audit line of `desktop/personal.ts` and its import estimate: bytes or a graph in, a result out. Cases in `tests/personal_port.rs`, the same input through the TypeScript in `tests/personal_port_bun.rs`.

- An import is two calls, `gather` (scanner and model, no lock) and `ImportRun::remember` (graph). The caller runs `ops::check_scope` before `gather`.
- The routes keep what touches the user's folders: confinement to the home folder, writing the files, appending the audit line.
- `localeCompare` is `export::locale_compare`, a hand port of ICU's root order (no collator crate in the lock). It orders the files inside the payload hash and the manifest inventory.
- `Date.parse` is ISO 8601 only, other formats are 0, and a date-time without an offset is UTC (TS: local time). It only orders Grok messages.
- The texts of zip errors differ from Node's.
- `vault_export.ts` joins the files for the payload hash with a NUL written as a raw byte in the source; the port does the same.

## API deltas from TS

- `DEVICE_LOGIN_ALIASES` is `device_login_alias(id)`. `DeviceCodeScanner::code()` returns `Option<String>`.
- The `oauth_failure` module-level `Map` is the caller-owned `OauthFailures`; `Date.now()` is the injected `now_ms`.
- `renew_record` is synchronous with an injected `FnMut(&FetchRequest) -> Result<FetchResponse, FetchError>`. The TS `AbortSignal.timeout(8000)` is the transport's job (`RENEW_TIMEOUT_MS`). `ok` is status 200..=299. Headers (`content-type: application/x-www-form-urlencoded`, POST) are the transport's contract.
- `SecretIntakeResult` and `SecretCallResult` are enums (no serde): the TS `stored`/`ok` boolean discriminants are not modeled. `SecretStoredView` has no `stored` field; `is_secret_stored_view` checks the wire `stored === true` on a `serde_json::Value`.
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
- `device_url_allowed` percent-decodes the host like WHATWG (`auth%2eopenai.com` is allowed).
- `vault_hint` counts use a port of JS `Number::toString` (`1e+21`, `1e-7`).
- `DeviceCodeScanner` `keep` and `extract_oauth_failure` `cap` count `char`s, not UTF-16 units. `market_token` string limits (`MAX_TOKEN`, 320) do count UTF-16 units.
- `market_token` times are `i64`; JS floats are truncated (fractional ms lost). `Number(expires_in)` handles JSON numbers, numeric strings and `Infinity`; hex/octal strings give NaN.
- `device_url_allowed`: no IDNA, so IDNA spellings that WHATWG folds to `auth.openai.com` are rejected here (fail closed).
- `serde_json` has a recursion limit of 128 nesting levels; `JSON.parse` has none. Integers above 2^53 keep exact digits where JS rounds.
- The U+2014 in the hint text is kept byte-identical via a `\u{2014}` escape.

## Test mapping (TS test to Rust test)

Rust tests live in `tests/<module>.rs` (`tests/ts_<module>.rs` for the second wave) and call only the public API. Name rule: `ts_<file>_<describe>_<test>` in snake_case,
`char_<module>_<behavior>` for modules with no TS tests, `diff_<function>` for the differential replay.

| TS file | TS tests | Rust file | Rust tests |
| --- | --- | --- | --- |
| device_code.test.ts | 9 | tests/device_code.rs | 9 `ts_device_code_*` |
| oauth_failure.test.ts | 11 | tests/oauth_failure.rs | 11 `ts_oauth_failure_*` (card names from `MAJORS` pinned as constants: auth_status.ts is outside the crate) |
| oscrypt_seed.test.ts | 11 | tests/oscrypt_seed.rs | 11 `ts_oscrypt_seed_*` |
| vault_hint.test.ts | 10 | tests/vault_hint.rs | 10 `ts_vault_hint_*` |
| cred_vault.test.ts | 16 | tests/ts_cred_vault.rs | 16 `ts_cred_vault_*`, 4 `char_cred_vault_*` |
| secret_fallback.test.ts | 18 | tests/ts_secret_fallback.rs | 18 `ts_secret_fallback_*` (1 Windows-only, ignored elsewhere), 17 `char_secret_fallback_*`, plus one unit test in `src/secret_fallback.rs` (the swap between the sweep's check and its open). No differential cases: the module is file system, process and timer work; its pure helpers are the ported tests. |
| meetings_hub.test.ts | 33 | tests/ts_meetings_hub.rs | 33 `ts_meetings_hub_*` (the fake Hub answers through `HubTransport`, not a socket), 16 `char_meetings_hub_*` |
| (none) cred_env.ts | 0 | tests/ts_cred_env.rs | 7 `char_cred_env_*` |
| auth_vault.test.ts | 34 | tests/ts_auth_vault.rs | 34 `ts_auth_vault_*` and 25 `char_auth_vault_*` over real temporary database files; `tests/auth_vault_bun.rs` shares one WAL database with Bun (needs `bun` on PATH) |
| env_file.test.ts | 13 | tests/ts_env_file.rs | 13 `ts_env_file_*`, 6 `char_env_file_*` |
| oauth_relogin.test.ts | 10 | tests/ts_oauth_relogin.rs | 10 `ts_oauth_relogin_*`, 6 `char_oauth_relogin_*` |
| (none) env_name_policy.ts | 0 | tests/ts_env_name_policy.rs | 8 `char_env_name_policy_*` |
| market_auth_routes.test.ts (store half) | 5 of 7 | tests/ts_market_auth_store.rs | 5 `ts_market_auth_routes_*`, 17 `char_market_auth_store_*`, plus one unit test in `src/market_auth_store.rs` (concurrent callers share one renewal). The other 2 (UI token and methods, `dev.ts` wiring) belong to the routes port. |
| (none) market_token.ts | 0 | tests/market_token.rs | 19 `char_market_token_*` |
| (none) secret_intake_view.ts | 0 | tests/secret_intake_view.rs | 9 `char_secret_intake_view_*` |
| engine_vault.test.ts | 17 | tests/ts_engine_vault.rs, tests/engine_vault_bun.rs, tests/crash_engine_vault.rs | 17 `ts_engine_vault_*` (2 are compiled on Windows only), 35 `char_engine_vault_*`, 14 unit tests in `src/engine_vault*`. No recorded cases: 7 `diff_engine_vault_*` run the real TypeScript under Bun on the same directory (needs `bun` on PATH). `crash_engine_vault.rs` (Linux, needs `cc`) kills a write before each of its file calls. `vault_write_rules.rs` has one test per rule of the lock and the write. `two_engines_crash.rs` (Linux, needs `cc` and `bun`) lets both engines write one vault while writers are killed; `LUCID_VAULT_ROUNDS` is the number of rounds. |
| vault_v2.test.ts | 7 of 10 | tests/ts_vault_store.rs | 7 `ts_vault_v2_*`, 9 `char_vault_store_*`, and 1 `diff_*` in `tests/vault_store_bun.rs` that makes the same 31 calls to the TS under Bun. The other 3 (HTTP routes, `dev.ts` wiring) belong to the port of `vault_routes.ts`, and so do the reply checks of the "no backend" and "unreadable" tests; the `settings_store` load in two tests belongs to that module. |
| vault_backup.test.ts | 5 of 9 | tests/ts_vault_backup.rs | 5 `ts_vault_backup_*`, 3 `char_vault_backup_*`, and 1 `diff_*` in `tests/vault_store_bun.rs` (each side opens the other's file). The other 4 belong to the port of `vault_backup_routes.ts`. |
| harness/crypto/fips_crypto.test.ts | 21 | tests/ts_fips_crypto.rs | 21 `ts_fips_crypto_*` (2 Windows-only, ignored elsewhere), 5 `char_fips_crypto_*` (1 macOS-only), and 3 unit tests in `src/fips_crypto*`. The comparison with `node:crypto` runs over recorded outputs (8 `diff_*`). |
| gen.ts fixtures (+ diff/cases_*.ts) | n/a | tests/differential.rs | 76 `diff_*`, one per public function, >= 10 cases each |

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

## cred_vault

- `SafeStorage` and `VaultIo` are traits, as in TS (main.ts wires Electron and `node:fs`); no real implementation here. `SafeStorage` errors carry no detail. `VaultIo` methods return `io::Result`; `exists` is gone: a missing file is `NotFound` from `read_file` or `remove`, so nothing is checked by name before it is opened.
- `derive_last4` counts UTF-16 units like `slice(-4)`, but drops a surrogate half the cut would leave (JS keeps a lone surrogate).
- `CredMeta.kind` is `Option<AuthKind>`: a metadata file naming no known kind lists with `None` (TS passes the string through). Other fields of the wrong JSON type read as absent.
- `rotate_credential` returns `Ok(None)` for metadata that parses but is not an object.
- A lone surrogate escape in stored metadata reads as U+FFFD and is rewritten as that character.
- A ref minted from a fractional `created_at` truncates it. `created_at` is `Date.now()` in every caller.
- `CredMeta`'s `Debug` omits `last4`.

## secret_fallback

- `process.env`, `os.homedir()` and `process.platform` are the `HostEnv` value. `os.tmpdir()` is reimplemented over it (TMPDIR, TMP, TEMP on POSIX; TEMP, TMP, SystemRoot on Windows), because `std::env::temp_dir` reads only TMPDIR.
- The TS promise and `setInterval` are a `FallbackSession` with a timer thread: `wait` / `try_wait` hand the value out once, `poll` is one tick, `Ticker::Manual` is the TS `ticker` seam, and dropping the session disposes it. `timeoutMs` is `timeout`.
- The default editor is spawned and reaped on a thread. No shell.
- What the Rust code does:
  - A directory owned by another user is never entered by the sweep (counted `kept`).
  - A file in an orphan directory is wiped only if the opened handle is the same file (`dev`, `ino`) the `lstat` saw.
  - The workspace check compares path components.
  - Files are opened `O_NONBLOCK` (Linux, macOS, FreeBSD).
  - `Debug` of the session and of `UserOnlyFile` prints no path, since the path never reaches the agent.
- When a file or folder cannot be removed as the session ends, the outcome is still delivered and `FallbackSession::left_behind` answers true, so the dialog can tell the user to delete the file. `dispose` and drop try again.
- `create_user_only_dir` and `create_user_only_file` ignore a failure to remove what they created before refusing: the files are still empty.
- A session end zeroes the named file and deletes the rest of its folder; the orphan sweep zeroes every regular file.
- `HostEnv::current` reads text that is not UTF-8 lossily, as JS does, and never includes `LUCID_MEETING_HUB_TOKEN`.
- Not tested: the sweep's refusal of another user's directory needs a second uid.
- UTF-16 lone surrogates in a saved file read as U+FFFD (JS keeps them).
- A base folder whose name is not UTF-8 is skipped (the synced-folder check is on text).
- The home folder comes from `std::env::home_dir`, which reads `USERPROFILE` and never `HOME` on Windows.
- Windows-only code (`whoami`, `icacls`, `OpenProcess`) is behind `cfg(windows)`. `whoami` and `icacls` get a 10 s and 256 KiB limit. A trustee removal order is sorted, not listing order.

## meetings_hub

- The HTTP client is the `HubTransport` trait, like `renew_record`'s transport. **No real transport exists in this crate.** A real one must never follow a redirect (return the 3xx), never use a proxy, honor `timeout` and `max_body`, and log no header or body. The client treats a 3xx as unreachable except for the dormancy probe, where the 3xx itself proves the Hub is there.
- Module state becomes `MeetingHub` (transport, `HostEnv` snapshot, held bearer). The URL, endpoint path and shared-host variables are read from that snapshot (in any letter case on Windows, as Node reads `process.env`); the endpoint file is read per call.
- TS takes `LUCID_MEETING_HUB_TOKEN` out of `process.env` when the module loads. Here the process that receives the credential env (the future Rust engine) must call `unsafe take_env_token()` as the first statement of a synchronous `main`: before `HostEnv::current()`, logging setup, any thread and any child, and not inside `#[tokio::main]`, whose workers already run. Nothing calls it yet.
- A reply body over 4 MiB (`MAX_HUB_BODY`) is unreachable. The endpoint file is read once, bounded to 64 KiB, regular files only.
- `meeting_detail` also refuses the ids `.` and `..`.
- A lone surrogate escape in a reply or the endpoint file reads as U+FFFD; a `q` cut through a surrogate pair drops the pair.
- A 200 open-items reply that does not parse gives `open_todos: None` (unknown). `serde_json` also rejects numbers out of range (`1e999`) that `JSON.parse` accepts: such a listing reads as an empty page, such an open-items reply as unknown.
- A panic in any of the three view calls, or a thread the OS refuses, reads as no answer. `MeetingsQuery`'s `Debug` omits the search text.
- `Debug` omits titles, notes, action items, event subjects, tokens, headers, bodies and keys.
- Wire types: `lucid-api/src/voice.rs` has client-side `Deserialize` twins (`MeetingRow`, `UpcomingEvent`, `MeetingTodoView`, `MeetingDetailView`, `MeetingsView`). This crate may not depend on `lucid-api`, so the engine-side `Serialize` shapes are its own.

## cred_env

- `CredSource::git_host` answers with the host and the label of a git token; the plan has the host beside the token, see `vault_env` in `lucid-features`.
- `CredSource` methods return `Result`; an error stands for a TS throw, and both it and `None` read as absent.
- The plan is a `CredEnv` (a sorted map whose `Debug` prints names only) rather than a plain record.
- `LUCID_GIT_HOST_<SLUG>` stands beside the token of that slug. Whoever hands a token to git compares the host and the port of the address with it, and gives nothing when they differ or when it is missing.
- When two stored refs map to the same host variable, the later one in `refs()` order wins.
- The plan holds the Meeting Hub bearer. Only the engine process may be started with the whole map; `take_meeting_hub` removes it for a plan the engine applies to itself or hands on.

## auth_vault

Every decision the TS makes is over the `AuthStore` trait: `rows`, `active_oauth` and `prints` (reads), `update` and `update_active` (under one write lock), `delete_oauth`. `auth_vault::sqlite::SqliteAuthStore` implements it over `agent.db`. The group `sign-in` of `lucid-engine` calls it for `/api/accounts` and `/api/auth/logout-all`; the other calls are the TS engine's.

The adapter:

- Opens one connection per call with `SQLITE_OPEN_NO_MUTEX`: `rows`, `active_oauth` and `prints` read-only (closing then never checkpoints a WAL into `agent.db`), the writes read-write. Neither creates a missing file. A call waits 2000 ms for a lock on each, measured on the clock by a busy handler of its own: SQLite's `busy_timeout` adds up the pauses it asked for, and waited 6 s where every pause took three times as long.
- The bundled SQLite is built with `SQLITE_USE_URI`, so a path starting with `file:` is read as a URI. `vault_path` gives an absolute path.
- `update` and `update_active` read, plan and write inside `BEGIN IMMEDIATE`; any failure rolls back. `delete_oauth` is one `delete` statement with `secure_delete` on.
- Every function blocks (up to 2 s per lock wait, and two opens in `clear_disabled_credential` and `enforce_one_active_oauth`): a caller runs it off the UI thread. Check this when it is wired in.
- Errors are fixed texts: `vault not found` (nothing is at the path), `vault could not be opened` (something is, asked only after the open failed), `database is locked`, `file is not a database`, `vault could not be read or written`. SQLite's message can hold the path.
- The token blob is read by `prints` only and hashed from SQLite's buffer.
- A column holding an unexpected type does not fail the statement: text columns read lossily, a NULL or non-numeric `updated_at` reads as 0.
- `AuthRow`'s `Debug` prints neither the identity nor `disabled_cause` (omp stores a sign-in server's response there), only active, parked by LUCID or disabled by omp.

Differences from TS:

- Error texts other than `vault not found` differ from TS, which passes SQLite's message through.
- A disconnect that matches nothing answers the reason `no matching sign-in` (TS: `removed: 0` alone). A real case: omp fills in a missing `identity_key` later, so a row listed without identity no longer matches `None`. Re-read after a disconnect.
- Every read is read-only; TS opens the reads of `clear_disabled_credential` and `enforce_one_active_oauth` read-write. A crashed writer's pending rollback journal (not WAL, which omp uses) then fails the read instead of being recovered.
- `secure_delete` is on for deletes.
- Foreign keys are on in the bundled SQLite (`SQLITE_DEFAULT_FOREIGN_KEYS=1`) and off in Bun's. omp declares none today; a future one would make the two delete differently.
- `rows` returns `id`, `credential_type`, `identity_key`, `disabled_cause` of one provider; the rest of each TS `WHERE` clause is a Rust predicate. Only `active_oauth` and `prints` name `updated_at`, so a vault without it still disconnects, lists and parks.
- `dataHash` is std's `DefaultHasher` (TS `Bun.hash`); it is only compared between two snapshots of one process.
- `exitedOk: boolean` is `BrokerExit`.
- `clear_disabled_credential` judges the provider's first row (lowest `id`), then clears every disabled row of that provider. After a login, `activate_landed_identity` is the scoped one. TS takes the first row SQLite returns, without an `order by`.
- `vault_path` takes the home directory from the caller.

`diff/cases_auth_vault.ts` runs the TS against real SQLite files and `tests/differential.rs` runs the adapter against files seeded the same way, comparing results and every row's final `disabled_cause` (10 `diff_*` tests).

## env_name_policy

- `is_env_name` and `VaultKind` live in `vault_types`, which `engine_vault` re-exports.
- More names are reserved (the `EXTRA_*` lists in `env_name_policy.rs`, and every `CARGO_` name except `CARGO_REGISTRY_TOKEN` and `CARGO_REGISTRIES_*_TOKEN`), tested by `char_env_name_policy_extra_reserved_names`. The differential cases leave those names out.
- Upgrade effect: a `.env` import blanks the file, so a value already stored under a name only this port reserves is left in the vault alone and would stop reaching sessions. The port of `workspaceSecretEnv` should report such entries.
- The provider env names are a copy of the static `GATEWAY`, `MAJORS` and `OTHERS` tables of `auth_status.ts` (not ported yet; when it is, this copy goes and the tables are used from there). `diff_provider_envs` compares the copy with the TS sets, but only against the committed fixture: a provider added in `auth_status.ts` fails the test once `gen.ts` is run again, not before.
- Nothing calls it yet.

## env_file

- `DotEnvParse::entries()` borrows from `assignments` instead of copying each value a second time.
- `blankDotEnv`'s optional name set or predicate is one predicate; "blank all" is `|_| true`.
- An unclosed quote is searched one line at a time. Same result.
- `map_env_name` treats `constructor` and the other `Object.prototype` names as ordinary names (`char_env_file_object_member_names_are_ordinary`).
- `git_cred_ref` and `git_token_env_name` come from `lucid-base`.
- Nothing calls it yet.

## oauth_relogin

- `ProviderSignIn` holds the five fields of `ProviderAuth` (`auth_status.ts`, not ported yet) this module reads and writes. TS takes the whole snapshot and walks `gateway`, `majors`, `others`; here the caller passes one slice of cards in that order.
- "Returns the same object when nothing changed" is `None` from `observe_oauth`, `forget_oauth` and `clear_displaced`.
- `OauthMemory.displaced` is a sorted map; TS keeps insertion order in the settings file.
- A `detail` cut through a surrogate pair drops the pair (JS keeps the lone half).
- `Debug` of `VaultRowLite` and `ReloginNeed` omits the cause text, which holds a sign-in server's response.
- Nothing calls it yet.

## market_auth_store

- The vault is the `MarketVault` trait (`get`, `put`, `put_readable`, `delete`). `Arc<VaultStore>` implements it.
- `put` may start a new vault over one that does not open and returns where the old one was kept; `set_market_auth` hands that to its caller, who tells the user.
- A renewal and a receipt merge store through `put_readable`, into a vault that opens, and never set one aside.
- Methods block. A write lock covers every read-then-write (renewal commit, set, clear, receipt merge), which TS gets from its one thread. A renewal that found no record reads again under the lock, so a sign-in that landed in between is reported. Concurrent `renew_market_auth` callers block and share one reply; a panic in the renewing caller leaves the next one to renew.
- The renewal transport is the caller's, as in `market_token`; it must honor `RENEW_TIMEOUT_MS`.
- `MarketVault::get` returns `io::Result<Option<String>>`. TS `vaultGet` answers the same for absent and unreadable; here an unreadable vault gives a renewal `Unavailable` with no view, and makes `write_receipts` fail without writing.
- The caller sets `RenewOptions::now`.
- `read_receipts` returns `(id, at)` pairs. `JSON.stringify` writes integer-like ids (`"7"`) first; here the stored order is by stamp only, which also decides which of equal stamps fall past 500.
- `constructor` is an ordinary receipt id.
- A lone surrogate escape in a stored value reads as U+FFFD. A number outside the f64 range (`1e999`) makes the whole receipts value read as empty.
- Nothing calls it yet.

## fips_crypto

- Module state becomes a `FipsCrypto` value (module, policy). `FipsCrypto::system()` is the one of this process; tests build their own with named policy sources, so no test depends on the machine's policy.
- The module compiled in is RustCrypto and reports `rust-crypto` (TS: `bun-boringssl`). Its output is the same, byte for byte.
- OpenSSL is called through `EVP_Cipher*` with a direction instead of the `EVP_Encrypt*` and `EVP_Decrypt*` pairs. Windows values are read with `RegGetValueW`, not by starting `reg.exe`.
- `policy.rs` holds the part of `managed_config.ts` that decides whether FIPS is required (`managedRequireFipsBy`). The rest of that file belongs to `lucid-policy`; when it is ported, this part should be used from there or stay the only copy.
- A policy source that is there but cannot be read or parsed requires FIPS (`char_fips_crypto_a_source_that_cannot_be_understood_requires`). `LUCID_FIPS_REQUIRED` requires it for any value but an empty one, `0`, `false`, `no` and `off`. Policy files are read before each operation (`char_fips_crypto_a_policy_file_change_applies_at_once`).
- `LUCID_FIPS_REQUIRED` and `LUCID_MANAGED_CONFIG` are read once, by `FipsPolicy::current`.
- `ts_fips_crypto_only_a_literal_true_or_a_set_dword_requires` pins which policy values require FIPS.
- The OpenSSL binding is tested over the default provider; the CNG tests run on Windows.
- Nothing in the app calls it yet.

## engine_vault

The file format, who holds which key, the locks and what a crash leaves at each step are in the module's own documentation (`src/engine_vault.rs`).

- The per-directory maps of the TS module become one `EngineVault` value per directory. `EngineVault::system` uses this machine's key store, `with_store` a given one (`_setVaultBackendForTest`).
- Key stores are the `OsKeyStore` trait. All three of the TS have an implementation: DPAPI through `windows-sys`, the Keychain through `/usr/bin/security`, the Secret Service through `secret-tool`. The last two run the same commands as the TS and are tested over a stand-in script.
- `secret-tool` is started by its absolute path, looked up on `PATH` at each call. Each command has a 15 s limit, its output 64 KiB.
- `readVault().secrets` is gone: `entries` holds the values. The set-aside message the TS prints is `VaultWritten::set_aside`, or `VaultError::AfterSetAside` when a later step of the write failed (`stored` says whether the new secrets are in the vault); the caller must show it.
- `status()` names every file that was set aside (`VaultStatus::set_aside_files`), so it is also heard of after a write that never returned.
- A dead owner's lock is taken over after 30 s, and a writer waits up to 45 s for a lock.
- The lock's body has a fourth field, `start`: when its holder started, in a form each engine writes alike (`src/engine_vault/start_mark.rs`). The owner is the live process with that pid and that start. A live pid loses a lock only when both starts can be read and show two processes: a start that cannot be read now, or that is within a second (macOS) or a millisecond (Windows) of the lock's, is the owner's. A lock without a `start`, or with a text that is no start of the form read now, is judged by its age. On Linux a process that ended and whose parent has not waited for it yet owns none; whoever starts an engine waits for it.
- One vault folder is used from one machine and one process namespace: a pid in a lock is a pid of that view.
- A write removes temporary files of the vault that are older than 30 s.
- An entry has the field `host`: the host, with its port, that a git token was saved for. Every write of the same token, a rotation and a restore keep it. `VaultPut::host` sets it.
- A `kind`, `source` or `scope` that another build stored with a value this one does not know is in `VaultEntry::other` under its name and is written back as it was while the entry's value stays; `meta` has this build's default for it. A write that sets the field drops the stored value. A backup has the entry as this build reads it. `desktop/engine_vault.ts` does the same (`unknownFields`, `asRead`).
- `status()` says the vault's folder (`VaultStatus::vault_dir`).
- `VaultMetaPatch` is typed. A stored field of the wrong type reads as present, not valid.
- Not `unavailable` outside Bun: there is no Electron-main case here.
- Entries are kept sorted by ref; the TS keeps insertion order. The order is only visible inside the ciphertext.

Writes and reads:

- A new file is opened and compared before it takes the name, and the directory is synced after the rename.
- A file that does not open is set aside only when the new file is ready, directly before that takes its name, and keeps its name if that fails. A change that stores nothing leaves it where it is.
- A record whose `v` or `alg` no known build writes, a field that is not base64, and authentic content that is not understood are never set aside: the write is refused.
- A failure the cryptography reports as something other than a wrong tag never sets a file aside.
- A lock whose body could not be written is removed again.
- Files over 64 MiB are neither read nor written.

Other differences:

- Metadata that would not read back as given takes the default at once: an `envName` that is no variable name, a label whose first 200 units are blank.
- A secret value with a lone surrogate escape makes the vault unreadable (it is left alone); in a label the escape reads as U+FFFD.
- v1 entries are stamped with the file time in whole milliseconds (TS: with fractions). The stamp is replaced on the first write.

On writes and locks:

- A write sets a file that does not open with this account's key aside under a new name and starts an empty vault. Reading never does.

Every method blocks, up to 45 s for a lock and for as long as a key store asks the user (15 s per command): a caller runs it off the UI thread. Nothing calls it yet; `settings_store.ts`, which owns the settings keys in this vault, is not ported.

## vault_store

- The TS functions are methods of `VaultStore`, made over one `EngineVault`. Which directory that is, the caller says (`engine_vault_dir`): the TS asks `settings_store.ts` on each call.
- `put`, `put_many` and `import_entries` return `Stored`, whose `set_aside` names a file that did not open and was kept: the caller tells the user. `status` names every such file (`StoreStatus::set_aside_files`).
- `onVaultWrite` is `on_write` and `remove_listener`. A listener runs on the writing thread, after the lock is released; a panic in it is contained.
- `localeCompare` is `compare_refs`: ICU's root order for ASCII. Refs with other characters (none pass `is_vault_ref`) sort last, by code point.
- `importLegacyCredential` takes the metadata file as a JSON object. `CredView` is its own type: `cred_engine_client.ts` is not ported.
- `rotate`, `delete`, `import_legacy_credential` and `MarketVault::put_readable` never set a file aside, also when it becomes unreadable between their check and the lock (`EngineVault::mutate_readable`).
- `VaultStore` implements `MarketVault`. It does not implement `CredSource` yet: which refs that lists is decided in `vault_env.ts`.
- Nothing calls it yet.

## vault_backup

- The envelope is a type that only holds accepted headers; `parseVaultBackup` is `VaultBackupEnvelope::parse` and `from_json`.
- An entry whose value has a lone surrogate escape makes the backup `malformed`.
- A cryptography failure that is not a wrong tag is `VaultBackupError::Crypto`, never `auth`.
- `backup_file_name` takes the local time from the caller; the crate has no time zone data.
- A backup takes 600,000 rounds of PBKDF2, about 4 s in an unoptimized build. The tests of changed files use the 100,000 a file may have at least.
- Nothing calls it yet.

## Gitignore trap

The repo root `.gitignore` has `*secret*`, which silently untracks `secret_intake_view.rs` (src and tests) while local `cargo test` stays green. `native/crates/lucid-vault/.gitignore` re-includes them with `!secret_intake_view.rs` (and `secret_fallback.rs`, `ts_secret_fallback.rs`). Verify a port with `git ls-files` or a clean-clone build, not only a local test run.
