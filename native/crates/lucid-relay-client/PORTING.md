# lucid-relay-client porting notes

Rust port of the relay client modules of `desktop/`. Library only, no async runtime. Source shas are
`git rev-parse HEAD:<path>` at the base commit this branch was cut from.

## Modules

| TS source | blob sha | Rust module |
|---|---|---|
| `desktop/browser_keys.ts` | `2c0c14a90548e47f3024472b48e41bdfa3d2fb3a` | `src/browser_keys.rs` |
| `desktop/cli_forwarder.ts` | `d61ac433b030ea53a53fa5c011a7614930cfb794` | `src/cli_forwarder.rs` |
| `desktop/collab/device_stt_policy.ts` | `21b5bae8b78b08a0df2d609fe01e5d0dd4a00262` | `src/device_stt_policy.rs` |
| `desktop/collab/drive_file.ts` | `055d26d31f1fbc4d7cfed9c5ffaa7fd9e7cb078b` | `src/drive_file.rs` |
| `desktop/collab/drive_relay_codes.ts` | `f13b7b8e05895c4e18035bad9cf275922ac44746` | `src/drive_relay_codes.rs` |
| `desktop/collab/fleet_status.ts` | `4c2d82a542636cf4ff3d770d25fc066282b6fd75` | `src/fleet_status.rs` |
| `desktop/collab/link.ts` | `c32cd881b7ef8b52dbe15d82571955e219726fdb` | `src/link.rs` |
| `desktop/collab/net_addrs.ts` | `dce507aed4cfaa0c0b754b80e529090f1b7b407e` | `src/net_addrs.rs` |
| `desktop/collab/preview_snapshot.ts` | `4fb5cef9261db8818fae43fec2d7b3b517c9a5c6` | `src/preview_snapshot.rs` |
| `desktop/collab/qr.ts` | `663b269a095af483af74fc2a8f237cb9afa162cf` | `src/qr.rs` |
| `desktop/collab/relay_auth.ts` | `832031acbd6883fc586f97bb4bac40472bb3ce55` | `src/relay_auth.rs` |
| `desktop/collab/relay_presence.ts` | `3c74235b54e2a2cec869a2707b928ca617776ef4` | `src/relay_presence.rs` |
| `desktop/collab/relay_token_cache.ts` | `33aee60ecbaedc4284bbdca8a4dde77e4e9b73bf` | `src/relay_token_cache.rs` |
| `desktop/collab/share_awareness.ts` | `afdda37ac34dc78432673626ce902d2ca0d617a7` | `src/share_awareness.rs` |
| `desktop/collab/signaling.ts` | `3fb2255c8c336a72d61d24224d8544ad4124ca89` | `src/signaling.rs` |
| `desktop/controller/store.ts` | `103d2463c5f823d82c1b44ed873b5a4a8d05d0e8` | `src/store.rs` |
| `desktop/headed_browser_reveal.ts` | `b58294ac0548750b413b1ff7fbc820c4cbae87bc` | `src/headed_browser_reveal.rs` |
| `desktop/renderer/linediff.ts` | `65f9ddda4eb3916ca209dc88524de462fb46291e` | `src/linediff.rs` |
| `desktop/renderer/answer_chips.ts` | `8b100a0e63d41a17e6c13d1d5412d81d8317e859` | `src/answer_chips.rs` |
| `desktop/renderer/tool_describe.ts` | `9e1932fdc395a3058ee9d8dd57ccae307b3e1a24` | `src/tool_describe.rs` |
| `desktop/renderer/lane_transcript.ts` | `eafe6d6a85a0058c9dcb95a495acc7e42e765729` | `src/lane_transcript.rs` |
| `desktop/netdiag.ts` | `b4594feb41edf9f7461148565ce43f50d7d5c28d` | `src/netdiag.rs` |
| `desktop/collab/sync_state.ts` | `301de0113ce1a81fb3d1636568eab41d660af271` | `src/sync_state.rs` |
| `desktop/collab/turn_journal.ts` | `2345cf26fd73d4464020071df9c7c9d02608d10d` | `src/turn_journal.rs` |
| `desktop/collab/pwa_history.ts` | `d692c99a46acd19a5d39d8506cc20b7a7a03c487` | `src/pwa_history.rs` |
| `desktop/collab/remote_entitlement.ts` | `39bfbc142fec0635d8f9acb7f590a1d898c06520` | `src/remote_entitlement.rs` |
| `desktop/collab/fanout_host.ts` | `fec852b5d18e8ad7793df433467f28e42cb71888` | `src/fanout_host.rs` |
| `desktop/collab/frames.ts` | `299b5cb93a7163d64f1ce0d51ff81f9ad49105d6` | `src/frames.rs` |
| `desktop/collab/crypto.ts` | `6b03969e7152c5e3698d3aca462aff6dcc6e06d6` | `src/crypto.rs` |
| `desktop/collab/prefer_p2p.ts` | `25169fad3261d25ede9522bbedc4c54952d49e4d` | `src/prefer_p2p.rs` |
| `desktop/collab/relay_client.ts` | `1ce4ade4de67ac73bee517c342f447d1029ce2f4` | `src/relay_client.rs` |
| `desktop/collab/host.ts` | `aa1cb1592170d17e5468571e1122316aef86cfb9` | `src/host.rs` |
| `desktop/collab/guest.ts` | `ef759f392e6326d983811fc0212a3808eb685d99` | `src/guest.rs` |
| `desktop/collab/webrtc_coordinator.ts` | `664b6c36470488ecd1961f91e5eabdb960d8adf7` | `src/webrtc_coordinator.rs` |
| `desktop/managed_config.ts` (`authorizeRelayConnect`, `authorizeRelayBind`) | `3e98a3412a004fa0be8e363a017eafd86246c579` | `src/relay_policy.rs` |
| `desktop/collab/manager.ts` at `f119a30ef` | `8d13b67f9aefc2def4784397dc1cf4866524688c` | `src/manager.rs`, the hosting check in `src/relay_policy.rs` |
| `desktop/renderer/collab_p2p.ts` at `f119a30ef` (host half) | `14a306c9d446853c9af488188d5e4c0577e61014` | `src/direct_share.rs` |

`src/support.rs` has no TS original: the `Clock`, `Fetch`, `HttpRequest` and `HttpResponse` seams that stand in
for the global `fetch` and `Date.now`, plus small JS-compatible helpers (`atob`, `encodeURIComponent`, `trim`,
`Number(string)`, `toISOString`). `src/intake.rs` has none either: where a share's sealed messages come in.

## Dependencies

| Crate | Why |
|---|---|
| `serde_json` (`preserve_order`) | JSON bodies and file shapes; key order must match `JSON.stringify` output the TS sends. |
| `sha2` | `hash_relay_room_id` (SHA-256) and the RS256 digest. |
| `ring` | RS256 signature verification of Firebase ID tokens (WebCrypto `RSASSA-PKCS1-v1_5` in the TS). Replaces `rsa` (RUSTSEC-2023-0071). |
| `aes-gcm`, `pbkdf2`, `hmac` | The PIN-encrypted Drive envelope: PBKDF2-HMAC-SHA256 (210000 iterations) then AES-256-GCM. AES-256-GCM also seals collab frames. |
| `url` (workspace dependency, already built through `lucid-base`) | The managed relay allowlist reads a host and port as `new URL` does (WHATWG). |
| `base64` | Standard and URL-safe base64 for the envelope and share links. |
| `argon2` | Pairing token hashes; PHC strings interoperate with `Bun.password` (Argon2id, m=65536, t=2, p=1). |
| `lucid-base` | `exe_path`: the absolute paths `netdiag` starts tools by (ADR-0833). |
| `lucid-policy` | `json::Value`, the `JSON.parse` reader, for tool arguments (half emoji and huge numbers parse as in JS). |
| `getrandom` | OS randomness for room ids, salts, ivs, tokens. |

## Behavior notes

- Async TS (`fetch`, WebCrypto, microtasks) is synchronous here. `Fetch` returns `Err` for a transport failure, which the TS
  sees as a rejected fetch. `LoopbackSignaling::pump` stands in for the microtask queue, and delivers to the callback that was
  registered when the message was sent (as the TS closure does).
- `relay_presence`: hooks enqueue, `flush` drains (the TS drains on a microtask after each hook). The queue still
  coalesces per room, drops the oldest at `max_pending_rooms` and counts it. Write failures never reach the hook caller.
- `drive_relay_codes` numbers are `f64`; integral values serialize without a fraction like `JSON.stringify`. An
  encrypted body is never written in clear: if the OS RNG fails, `build_file_content` returns an empty string.
- `link::generate_room_id` panics if the OS RNG is unavailable rather than return a predictable id.
- `net_addrs`: `localeCompare` is approximated (`:` < `.` < digits < letters, lowercase before uppercase). Exact for
  the IPv4 and plain IPv6 addresses the module sees; ICU collation of exotic strings is not reproduced.
- `relay_auth`: a JWT header or payload that is a JSON array is treated as an empty object (JS arrays pass `typeof ===
  "object"` and none of the claims read exist on them). JWK import follows WebCrypto: `kty` RSA, `alg` RS256 if present,
  `use` sig if present, `key_ops` must allow verify. `Number()` env parsing handles empty, `0x`/`0o`/`0b`, `Infinity`.
- `store`: a path under a regular file is "unreadable" on every OS. Windows reports it as not found, which
  `store.ts` there takes for "no pairings yet"; the port fails closed.
- `store`: files are rewritten in the canonical key order. Save drops unknown top-level fields, which matches the
  TS (it writes only `{pairings}`). Unknown fields on a pairing, on `remote` and on `remote.crl` round-trip (the `extra` maps), written with the known
  fields; the TS keeps its original key order instead. Every mutator (`pair`, `unpair`, `add_lane`, `remove_lane`, `retain_lanes`, `advance_crl`) returns
  `Err(<io message>)` where the TS `#save` throws; none swallows a failed save. I/O error texts are Rust's, not Node's.
- `cli_forwarder`: file contents are read as lossy UTF-8, like `readFileSync(..., "utf8")`.

- `relay_auth` (deviation): `ring` verifies RS256 only for 2048 to 8192 bit keys; the TS (`importKey`/`verify`, `relay_auth.ts` ~165-180, no size check) also accepts smaller keys, so a 1024-bit JWK is accepted by TS and refused by Rust ("bad signature", fail-closed). Firebase signing keys are 2048-bit. The old `rsa` crate capped the modulus at 4096 bits, so 4097 to 8192 bit keys were refused before and are verified now (closer to TS). `ring` also requires an odd exponent of at most 33 bits (at least 3); other exponents are refused as "bad signature", where WebCrypto accepts them. Characterized in `tests/char_rsa_1024.rs`. A malformed key (for example an even modulus) is now also reported as "bad signature" rather than a JWK import error; both refuse.

## Kept bugs and ambiguities

- `parse_key_combo("constructor+a")` and `"toString"` resolve inherited `Object.prototype` members in the TS
  (`MODIFIER_ALIASES[...]`, `NAMED_KEYS[...]`). Not reproduced: both are refused as unknown. Decision for the owner.
- `link::parse_share_link` accepts both base64 alphabets in the secret (the TS only maps `-`/`_` then calls `atob`).
- `relay_auth`: `iat` missing is "issued in the future"; kept.
- `browser_keys`: `trim` follows JS whitespace (U+FEFF stripped, U+0085 not).

## Not ported

- `net_addrs.localBindAddresses`: reads `os.networkInterfaces()`; std has no interface enumeration. The pure tail is
  `with_loopback_fallback`.
- `headed_browser_reveal`: `HeadedBrowserRevealer`, the user32, kernel32 and ntdll bindings (`bun:ffi`, Windows only, timers).
  `is_headed_omp_browser`, `windows_to_reveal` and the constants are ported.
- `@oh-my-pi/pi-wire`: the key, token and envelope header sizes (32, 16, 4) are mirrored, and
  `RelayControlMessage`.
- A network socket: `relay_client::WebSocket` is a trait; only test doubles and `tests/memory_relay` implement it.
- `collab/webrtc_transport.ts` and `webrtc_session.ts`: the browser `RTCPeerConnection`. The coordinator takes a
  `WebRtcPeer` in its place; only a test double implements it.
- `renderer/collab_p2p.ts`: the guest half (`webrtc_coordinator` has the guest coordinator) and `hostedAnswerToKeep`,
  which belongs to the Share dock.
- `collab/collab_audit.ts`: the audit trail. `ShareEndReason` has the two reasons it takes.
- The relay routes of `dev.ts` (`effectiveRelay`, `/api/collab/*`): the app implements `ShareApp` and `RelayCheck`.
- `relay_auth_gate.test.ts`: its 13 tests drive `relay_server` and `CollabSocket` (other crate).
- Not differentially checkable: see the per-module mapping below (random output, clocks, the WebSocket gate).

## Test mapping


# browser_keys mapping

Source: desktop/browser_keys.test.ts (14 tests) -> tests/ts_browser_keys.rs (14 tests), one `ts_browser_keys_*` per TS test.
`{ error }` results map to `Err(String)`; messages are compared byte for byte in the differential.

Differential (diff/browser_keys.ts): supportedKeyNames 1, parseKeyCombo 85 (empty, whitespace, unicode, astral
chars over the 60 UTF-16 unit limit, BOM, NBSP, literal plus forms, F-key edges, every alias).

TS oddities:
- Prototype keys: `MODIFIER_ALIASES["constructor"]` and `NAMED_KEYS["toString"]` resolve to inherited functions, so
  "constructor+a" parses as `a` with no modifiers and "toString" yields a function as keyCode. Excluded from the
  differential; the port should refuse both (not a bug worth keeping).
- `raw.length > 60` counts UTF-16 units, not chars (31 emoji are "too long"). Covered by the differential.
- `trim()` strips U+FEFF; Rust `str::trim` does not. "\uFEFFa" must parse as `a` (differential case 77).

# cli_forwarder mapping

Source: desktop/cli_forwarder.test.ts (4 tests) -> tests/ts_cli_forwarder.rs (4 tests). `mkdtempSync` is a unique
dir under `std::env::temp_dir()`.

Differential (diff/cli_forwarder.ts): FORWARDER_MARKER 1, forwarderScript 10, forwarderAction 16,
installCliForwarder 11. Install cases are scenarios (exe present, existing file, `Microsoft` as a file, `lucid.cmd`
as a dir) replayed in a fresh temp dir on both sides; the root path is written as `<ROOT>` in the fixture.
The two failure scenarios assume a non-root user (root ignores nothing here, but a dir-as-file still fails).

# device_stt_policy mapping

Source: desktop/collab/device_stt_policy.test.ts (27 tests) -> tests/ts_device_stt_policy.rs (27 tests).
`message(d)` reads the one string field of each `SttDecision` variant.

Differential (diff/device_stt_policy.ts): isStrict 4 (the whole domain), decideSttMode 640 (every posture x
supported x provable x status, plus 14 reasons for the unsupported branch: none, empty, blanks, known tokens,
prose, padded prose, tab, unicode, wrong case).

TS oddity: `UNSUPPORTED_COPY[cap.reason]` with reason "toString"/"constructor" returns an inherited function, so
`reason` becomes a function, not a sentence. Excluded from the differential; the port should use the generic copy.

# drive_file mapping

Source: desktop/collab/drive_file.test.ts (10 tests) -> tests/ts_drive_file.rs (10 tests).
The TS mock `FetchLike` is a `support::Fetch` that records each `HttpRequest`. `rejects.toThrow(/403/)` ->
`unwrap_err().to_string().contains("403")`.

Gap: `shareRelayFile` defaults `role` to "writer"; Rust has no default argument, so the test passes
`ShareRole::Writer` explicitly.

Differential (diff/drive_file.ts): scripted replies (status/body or a fetch rejection) replayed through `Fetch`;
both the result (value or error message) and every recorded request (method, url, sorted headers, body) are
compared. The random multipart boundary is scrubbed to `<BOUNDARY>` on both sides. A GET without a TS `method`
is recorded as "GET". Cases: findRelayFile 15, createRelayFile 11, readRelayFile 10, updateRelayFile 10,
shareRelayFile 10, ensureRelayFile 11.

# drive_relay_codes mapping

Source: desktop/collab/drive_relay_codes.test.ts (19 tests) -> tests/ts_drive_relay_codes.rs (19 tests plus
`envelope_fixture_from_ts_decrypts_in_rust`, which decrypts tests/fixtures/drive_envelope.json made by the TS).
TS optional `ttlMs` and `cap` defaults are passed explicitly (`DEFAULT_CODE_TTL_MS`, 20).

Differential (diff/drive_relay_codes.ts): while cases() runs, `crypto.getRandomValues` is swapped for a seeded
LCG so the TS PIN envelopes (and drive_envelope.json, written by the same file) are commit-stable. Rust must
decrypt every TS envelope (readFileContent, resolveReconnect cases). Rust `buildFileContent` with a PIN is checked
by round trip, wrong-PIN refusal and envelope shape, since its salt/iv are random; without a PIN (or with "")
the bytes must equal the TS output, including JS number formatting (`1700000000000`, not `1700000000000.0`).
Cases: chooseReconnectLink 12, buildCode 10, appendCode 10, latestValidCode 11, parseCodes 11,
buildFileContent 10, readFileContent 24, fileIsEncrypted 11, resolveReconnect 12.

Note: chooseReconnectLink cases include `fullLink: ""` / `viewLink: ""`; the TS treats "" as absent (falsy), so
`Some("")` must too. API.md states this only for `pin`.
Cost: PBKDF2 210000 iterations in a debug build makes the PIN cases slow (about 50 s for the differential).

# fleet_status mapping

Source: desktop/collab/fleet_status.test.ts (11 tests) -> tests/ts_fleet_status.rs (11 tests).
`LANE_STATUS_WORDS[s]` -> `lane_status_word(s)`; `progress.liveness.state` -> `liveness_state`; the TS `live()`
lanes are `StuckLane`. `newlyStuck(...).now` is a `BTreeSet`, fed back as a `HashSet`.

Differential (diff/fleet_status.ts): LANE_STATUS_ORDER 1, laneStatusWord 14, laneIsAttention 14, displayStatus 105,
newlyStuck 11 (`now` sorted), laneRollup 19.

TS oddity: record lookups on prototype keys (`LANE_STATUS_WORDS["constructor"]`, `"__proto__"`, `"toString"`) return
inherited values, so a lane with status "constructor" prints "1 function Object() { [native code] }". Excluded
from the differential; the port should print the raw status.

# headed_browser_reveal mapping

Source: desktop/headed_browser_reveal.test.ts (3 tests) -> tests/ts_headed_browser_reveal.rs (3 tests). The third
test records `is_headed` calls through a `RefCell` closure.

Differential (diff/headed_browser_reveal.ts): constants 1, isHeadedOmpBrowser 16 (tab/newline/NBSP before
`--type=`, case, unicode), windowsToReveal 11 (output plus the pids asked, in order; u32-max-ish pid, hwnd > 2^32).
Not ported: HeadedBrowserRevealer (Windows FFI, timers).
Note: JS `\s` matches NBSP, Rust `char::is_whitespace` also does; the differential pins it.

# link: TS test mapping

Source: `desktop/collab/link.test.ts` (13 tests) -> `tests/ts_link.rs` (13 tests), names `ts_link_<test name>`.

- `generateRoomKey` / `generateWriteToken` (collab/crypto.ts) are not part of this crate; the Rust tests use fixed,
  distinct 32-byte and 16-byte patterns. Every assertion is otherwise the same.
- Differential (`diff/link.ts`, `tests/differential/link.rs`), 115 cases: generateRoomId 10 (shape only: 22 chars
  base64url), formatShareLink 13, formatBrowserLink 10, formatRelayLink 10, formatPwaLink 10, mintRoomLinks 27,
  parseShareLink 35. Error messages are compared except where atob throws (DOMException, recorded as `{error:true}`).

TS oddities kept (atob semantics): `parseShareLink` accepts standard base64 `+` and `/` in the secret, `=` padding, and
ASCII whitespace inside the secret (atob strips it); a `#` later in the fragment ends up inside the room id
(`https://r/#a#room.x` gives room id `a#room`); `ftp://x/#...` keeps `ftp://x` as the relay.

# net_addrs: TS test mapping

Source: `desktop/collab/net_addrs.test.ts` (5 tests) -> `tests/ts_net_addrs.rs` (5 tests).

- `RawIface.family` is a string in Rust; the TS numeric `family: 4` case passes `"4"`. A TS `undefined` interface list
  is an empty Vec.
- Differential, 30 cases: classifyBindAddresses 15, withLoopbackFallback 15. The fallback cases run the real
  `localBindAddresses` body with its `node:os` import swapped for a stub (Bun's mock.module does not intercept builtins
  outside `bun test`), so no host address reaches the fixture.
- Inputs are recorded in `Object.entries` order (integer-like interface names first, ascending), matching the Rust slice.
- Ordering uses ICU `localeCompare`, not byte order: `fe80::1 < fe80::a < FE80::A < fe80::b < fe80:0::2` and
  `2001:db8::1 < 2001:DB8::2 < 2001:db8:0:1::1` (punctuation before digits, case folded, lowercase first on ties).
  Cases pin this.

TS oddities kept: family `"inet6"`/`"IP6"` count as IPv6 (any `6`), an empty family is IPv4; an address on a tunnel
interface named like `tail/scale` is not a tunnel (the regex needs `tailscale`).

# preview_snapshot mapping

Source: desktop/collab/preview_snapshot.test.ts (9 tests) -> tests/ts_preview_snapshot.rs (9 tests).
Gap: "defaults to MAX_SNAPSHOT_EDGE" has no default argument in Rust; it asserts
`fit_within(4000, 2000, MAX_SNAPSHOT_EDGE) == {1280, 640}` instead of comparing with the defaulted call.

Differential (diff/preview_snapshot.ts): MAX_SNAPSHOT_EDGE 1, fitWithin 22, toNormPoint 12, penWidthFor 13.
Non-JSON numbers are tagged `{"$num": "NaN"|"Infinity"|"-Infinity"|"-0"}`; equality is bitwise except NaN.

TS oddities kept as behavior: `Math.max`/`Math.min` propagate NaN, unlike Rust `f64::max`/`min`:
`fitWithin(Infinity, 100)` is `{ w: NaN, h: 1 }`, `toNormPoint(NaN, ...)` gives `x: NaN`, `penWidthFor(NaN)` is NaN
and `penWidthFor(Infinity)` is Infinity.

# qr: TS test mapping

Source: `desktop/collab/qr.test.ts` (12 tests) -> `tests/ts_qr.rs` (12 tests).

- The fingerprint test uses `u32` wrapping math, equal to the TS `(fp * 31 + x) >>> 0`.
- `qrSvg(text, opts)`: Rust takes a full `QrSvgOptions`; TS `{}` maps to `QrSvgOptions::default()`.
- Differential, 305 cases: FORMAT_M 1, gfMultiply 169 (13x13 grid incl. 0 and 255), rsGenerator 31 (degree 0..30),
  rsEncode 56 (8 blocks incl. empty x ecLen 0..30), encodeQr 36 (empty, unicode 2/3/4-byte, NUL, every version capacity
  and capacity+1, the over-capacity error message), qrSvg 12 (margins 0/1/2/4/10, light null and "", custom colors,
  over capacity). Matrices are compared row by row as "0"/"1" strings.

# relay_auth: TS test to Rust test mapping

Source: `desktop/collab/relay_auth.ts`, tests `desktop/collab/relay_auth.test.ts` (22 `it`) and
`desktop/collab/relay_auth_gate.test.ts` (13 `it`, not portable). Rust: `tests/ts_relay_auth.rs` (22 `#[test]`),
`tests/differential/relay_auth.rs`, generator `diff/relay_auth.ts`.

## Token fixtures

The TS test signs with a fresh random 2048-bit RSA key per run. The port signs once, deterministically
(RSASSA-PKCS1-v1_5), with committed test-only keys: `diff/test_rsa_private.pem` (the JWKS key, kid `test-kid`)
and `diff/test_rsa_rogue.pem` (the "wrong key"). `diff/relay_auth.ts` writes `tests/fixtures/relay_auth_tokens.json`
(`tokens` name to JWT, `jwks`, `nowMs`, `project`), which `ts_relay_auth.rs` loads. Token names follow the TS
`mint()` calls: `premium`, `admin`, `plain`, `expired`, `future`, `wrong_aud`, `wrong_iss`, `unverified`,
`password_provider`, `rogue_premium`, `forged_swap`, `hs256`, `unknown_kid`, `premium_uid2`.

## relay_auth.test.ts (22 of 22 ported)

| TS test | Rust test |
| --- | --- |
| admits a premium-claim token | `ts_relay_auth_admits_a_premium_claim_token` |
| admits an admin-claim token (admin implies premium ...) | `ts_relay_auth_admits_an_admin_claim_token_admin_implies_premium_the_host_rides_free` |
| admits an allowlisted email without any claim (self-host mode) | `ts_relay_auth_admits_an_allowlisted_email_without_any_claim_self_host_mode` |
| refuses a verified sign-in with no claim and no allowlist entry, 4403 not 4401 | `ts_relay_auth_refuses_a_verified_sign_in_with_no_claim_and_no_allowlist_entry_4403_not_440` |
| refuses an expired token | `ts_relay_auth_refuses_an_expired_token` |
| refuses a future-issued token | `ts_relay_auth_refuses_a_future_issued_token` |
| refuses a wrong audience | `ts_relay_auth_refuses_a_wrong_audience` |
| refuses a wrong issuer | `ts_relay_auth_refuses_a_wrong_issuer` |
| refuses an unverified email | `ts_relay_auth_refuses_an_unverified_email` |
| refuses a non-Google sign-in provider (ADR-0227) | `ts_relay_auth_refuses_a_non_google_sign_in_provider_the_google_oauth_only_rule_adr_0227` |
| refuses a signature from the wrong key | `ts_relay_auth_refuses_a_signature_from_the_wrong_key` |
| refuses a token whose payload was swapped after signing | `ts_relay_auth_refuses_a_token_whose_payload_was_swapped_after_signing` |
| refuses non-RS256 algorithms outright (alg-confusion) | `ts_relay_auth_refuses_non_rs256_algorithms_outright_alg_confusion` |
| refuses an unknown signing kid | `ts_relay_auth_refuses_an_unknown_signing_kid` |
| refuses garbage tokens | `ts_relay_auth_refuses_garbage_tokens` |
| FAILS CLOSED when the JWKS endpoint is unreachable (invariant #3) | `ts_relay_auth_fails_closed_when_the_jwks_endpoint_is_unreachable_never_a_pass_invariant_3` |
| caches the JWKS across verifications (Cache-Control max-age honored) | `ts_relay_auth_caches_the_jwks_across_verifications_cache_control_max_age_honored` |
| no subject 4401; claims and allowlist admit; otherwise 4403 | `ts_relay_auth_no_subject_4401_claims_and_allowlist_admit_otherwise_4403` |
| defaults to anonymous mode | `ts_relay_auth_defaults_to_anonymous_mode` |
| fails LOUD on firebase mode without a project id | `ts_relay_auth_fails_loud_on_firebase_mode_without_a_project_id_never_an_open_relay` |
| rejects unknown modes | `ts_relay_auth_rejects_unknown_modes` |
| builds the gate with allowlist + deadline from env | `ts_relay_auth_builds_the_gate_with_allowlist_deadline_from_env` |

Adaptations:

- "builds the gate": the TS checks `typeof auth.verify === "function"`. In Rust the verifier is a typed field, so
  the test instead calls `auth.verifier.verify("not-a-jwt")` and expects `Refused { 4401, "malformed token" }`
  (no fetch happens), which proves the built verifier is live and fail-closed.
- "rejects unknown modes": `toThrow(/firebase.*off/)` becomes "message contains `firebase`, followed later by `off`".

## relay_auth_gate.test.ts (0 of 13 ported)

Every test drives `startRelayServer` (relay_server.ts) over real WebSockets, several also `CollabSocket`; neither is
in this crate (API.md: "The WebSocket gate tests ... not ported"). Not portable:

1. full flow: first-frame auth, auth-ok, rooms + opaque E2E forwarding work as before
2. refuses BINARY before auth (4401), ciphertext is not a credential
3. refuses a non-auth string frame (4401)
4. reaps a silent socket at the deadline (4401) and never admits it
5. maps verdicts to close codes: invalid 4401, unentitled 4403, THROWING verifier 4401 (fail-closed)
6. bounds rooms per uid (4429)
7. bounds successful auths per uid per minute (4429)
8. ANONYMOUS mode is unchanged, and a rejected duplicate host no longer nukes the room (regression)
9. the SAME uid replaces its own lingering host connection; guests never notice
10. a DIFFERENT uid still gets 4009 and the room survives
11. a dropped host room is HELD in grace for its guests, and the owner resumes it
12. grace EXPIRES: the guest is kicked (4001) when the owner never returns
13. end to end: a real CollabSocket host survives a drop via authToken + re-claim

The parts of the gate that live in this module (the `RelayAuthGate` quota fields parsed from env) are covered by
the `authFromEnv` differential cases.

## Differential (`tests/fixtures/differential.json`, key `relay_auth`): 179 cases

| fn | cases | what is compared |
| --- | --- | --- |
| `decodeJwt` | 20 | `None` vs TS `null`; else header and payload objects, signed input text, signature bytes (hex) |
| `admissionDecision` | 16 | full verdict |
| `verify` | 112 | every verdict, fetch count after each step, fetched URLs, method GET |
| `authFromEnv` | 31 | error message, or summary + the four gate quotas; for 8 cases also a `verify` through the env-built verifier and its fetched URLs |

`verify` cases replay a scripted JWKS transport (reply i for fetch i, the last one repeating) and an injected
clock. They cover every TS test token, header shapes (alg missing/null/number/float/bool/none/lowercase/array/
object, kid missing/empty/number, header or payload JSON array, null, number, string, non-JSON), exp/iat/skew
boundaries, aud/iss/email_verified/firebase/sub/email edge values, Unicode emails (including final sigma),
duplicate JSON keys, invalid UTF-8, non-canonical base64url (padding, junk characters, standard alphabet),
JWKS transport failures, HTTP errors, malformed bodies (`null`, `{}`, `keys` as string/object/null entry,
numeric kid), JWK import refusals (alg RS512, use enc, kty EC, missing e, key_ops sign), duplicate kids
(later wins), and cache semantics (max-age, max-age=0, uppercase `Max-Age` ignored, `s-maxage` vs `max-age`,
non-numeric max-age, ttl fallback, the 60 s refetch floor for unknown kids, failures never cached).

A TS reason `verification unavailable: <msg>` is compared by prefix only, because `<msg>` is runtime error text
(JSON.parse, TypeError, WebCrypto); `verification unavailable: jwks fetch failed: <status>` is compared in full.
`authFromEnv` verify cases run on the system clock (the Rust API takes no clock there), so those tokens use
iat 1_600_000_000 and exp 4_000_000_000.

## Gaps and disagreements with API.md

- `max_rooms_per_user` / `max_connects_per_minute` are `Option<u32>`; the TS accepts any positive safe integer
  (for example `"99999999999"`). No differential case exceeds `u32::MAX`.
- `Jwt.header` / `Jwt.payload` are `serde_json::Map`, but the TS `decodeJwt` also accepts a JSON array there
  (`typeof [] === "object"`). Array cases are left out of the `decodeJwt` differential; the `verify` differential
  keeps them (TS reasons `alg must be RS256, got undefined` and `token expired`), so the Rust `verify` must treat a
  JSON array like an object without named keys rather than as a malformed token.
- The differential pins JS runtime behavior the port must reproduce: Bun's lenient `Buffer.from(s, "base64url")`
  (skips invalid characters, stops at `=`, accepts `+` and `/`), `String(alg)` in the refusal text
  (`[object Object]`, `RS256` for `["RS256"]`, `1.5`), `for (k of "abc")` iterating a string `keys` value to an
  empty key set, and the WebCrypto JWK import checks listed above.

## TS oddities (candidates for PORTING.md "kept bugs")

- A token without `iat` is refused as `token issued in the future` (missing iat defaults to +Infinity).
- `alg: ["RS256"]` is refused with the confusing reason `alg must be RS256, got RS256`.
- Non-canonical encodings of a valid signature (`=` padding, junk characters, standard base64 alphabet) are
  admitted, so one signed token has many accepted spellings.
- `{"keys":"abc"}` from the JWKS endpoint is silently an empty key set (`unknown signing key`), not an error.
- `admissionDecision` does not normalize its `allowedEmails` argument; only `createFirebaseVerifier` does.
- `Cache-Control` `max-age` is matched case-sensitively (`Max-Age=` is ignored and the ttl fallback applies).
- `authFromEnv` parses numbers with JS `Number()`: `"0x10"`, `"0b11"`, `"0o7"`, `" 7 "`, `"1e2"`, `".5"`, `"5."` are
  accepted; `"1_000"` is not.

# relay_presence: TS test to Rust test mapping

Source: `desktop/collab/relay_presence.ts`, tests `desktop/collab/relay_presence.test.ts` (4 `it`).
Rust: `tests/ts_relay_presence.rs` (4 `#[test]`), `tests/differential/relay_presence.rs`, generator
`diff/relay_presence.ts`.

## relay_presence.test.ts (4 of 4 ported, 1 partly)

| TS test | Rust test |
| --- | --- |
| hashes a room id to the stable prefixed SHA-256 document id | `ts_relay_presence_hashes_a_room_id_to_the_stable_prefixed_sha_256_document_id` |
| serializes only the exact schema and records lifecycle transitions with throttled activity | `ts_relay_presence_serializes_only_the_exact_schema_and_records_lifecycle_transitions_with` |
| keeps telemetry off by default | `ts_relay_presence_keeps_telemetry_off_by_default` |
| swallows Firestore/ADC failures so authenticated admission and the socket stay open | `ts_relay_presence_swallows_firestore_adc_failures_so_authenticated_admission_and_the_socke` (partial) |

Adaptations:

- Every TS test awaits `flush()` after each hook; the Rust port drains inside `flush()` (API.md), so the hook
  sequence and every assertion carry over unchanged. `Headers.get` becomes a case-insensitive lookup over
  `HttpRequest.headers`; `Date.parse` and `decodeURIComponent` are small local helpers.
- The fourth test: ported is the presence half (a dead transport, `host_started` with the principal relay_server
  builds on auth-ok, `flush()`, exactly one `on_log` aggregate `{failedWrites: 1, droppedWrites: 0}`, the hook never
  surfaces the failure, then the `host_closed` the socket close would cause). Not portable: `startRelayServer`, the
  WebSocket handshake, the `{"t":"auth-ok"}` frame and `socket.readyState === OPEN`; relay_server.ts and its
  sockets are not in this crate.

## Differential (`tests/fixtures/differential.json`, key `relay_presence`): 90 cases

| fn | cases | what is compared |
| --- | --- | --- |
| `hashRelayRoomId` | 12 | exact string (empty, ASCII, Unicode, NUL, 10 000 chars, U+10FFFF) |
| `relayPresenceFromEnv` | 25 | error message, or `presence` present + summary; for 10 cases also the request sequence of one `hostStarted` + `flush` and the `on_log` calls |
| `presenceScript` | 53 | constructor error message, or the full request sequence and every `on_log` call |

`presenceScript` runs a hook script on an injected clock against a recording transport with scripted replies
(GET = metadata token, PATCH = Firestore; defaults when a list runs out). Every hook is followed by `flush()` in
both TS and Rust. Each request is compared on url, method, lowercase headers (sorted), body as parsed JSON (key
order is not part of the contract) and `timeout_ms` (TS `requestTimeoutMs`). Covered: the TS lifecycle, token
caching and refresh (`expires_in` missing, string, short, fractional), metadata failures (HTTP 500, empty or
non-string token, non-JSON, transport error), Firestore failures (500, 403, 304, transport error), no-op hooks on
unknown or closed rooms, restart after close, guest re-join keeping Map insertion order, peak/join/heartbeat
counters, per-key activity throttling and its reset on close, throttle 0, two interleaved rooms, Unicode/NUL/empty
room ids, URL encoding of project and database ids, trailing-slash trimming of `firestore_url`, blank optional
strings, retention 0.5/1.5/3 000 000 days (expanded ISO year `+010240-...`), retention past the JS Date range
(serialization throws, counted as a failed write and logged), leap-day, epoch and pre-epoch clocks, and every
constructor validation message (NaN/Infinity encoded as `{"$num": "NaN"}`).

`relayPresenceFromEnv` takes no clock in the Rust API, so those requests run on the system clock: timestamp
values are masked to `<ts>` and only `expireAt - lastSeenAt` (the retention) is compared. The TS side swaps
`globalThis.fetch` for the recording transport while the env-built writer runs.

## Gaps and disagreements with API.md

- Not differentially checkable: hook sequences without a `flush()` in between. The TS starts a drain on the first
  enqueue and takes the head entry before its first `await`, so later hooks queue behind it; the Rust port queues
  until `flush()`. With no flush between hooks the TS writes more (less coalescing) and drops fewer rooms at
  `maxPendingRooms`. So the `max_pending_rooms` drop path (`droppedWrites > 0`) has no differential case; the
  `max pending rooms 1 with flushes` case only checks that a cap of 1 with flushes writes everything.
- `max_pending_rooms` is `Option<usize>`, so the TS error for a non-integer or negative value
  (`maxPendingRooms must be a positive integer` for 1.5 or -1) is only checked for 0.

## TS oddities (candidates for PORTING.md "kept bugs")

- `relayPresenceFromEnv` uses `??` for the project: `RELAY_FIRESTORE_PROJECT=""` shadows `RELAY_FIREBASE_PROJECT`
  and fails with `Firestore relay presence requires a project id`.
- Retention is parsed with JS `Number()`: `"0x10"` is 16 days, `" 7 "` is 7, `"1e1"` is 10.
- A metadata token with `expires_in` under 61 s is refreshed after 1 s; a non-number `expires_in` means 300 s.
- A retention that pushes `expireAt` past the JS Date range makes every hook fail serialization (logged as a failed
  write); in `hostClosed` the throw happens before the session is deleted, so the closed session stays in memory.
- A guest re-joining with the same peer id keeps its original position in the participants array (JS Map
  insertion order), with the new principal.

# relay_token_cache mapping

Source: desktop/collab/relay_token_cache.test.ts (5 tests) -> tests/ts_relay_token_cache.rs (5 tests).
Injected clock is an `Arc<AtomicI64>` read by the `Clock` closure; `present` getter -> `present()`.

Gap: the TS test also calls `set("tok", NaN)`; `expires_at` is `i64`, so a non-finite expiry is not expressible
and that assertion is dropped (the type makes the state impossible).

Differential (diff/relay_token_cache.ts): 13 op scripts (clock moves, set, clear, get, present) covering skew
edges (exactly at skew, skew 0, negative skew), empty token over a live one, past expiry over a live one, clear
twice, and the clock moving back (a token reads null past expiry, then is served again: `get` never drops it).

# share_awareness mapping

Source: desktop/collab/share_awareness.test.ts (6 tests) -> tests/ts_share_awareness.rs (6 tests).
`accessCounts([{access}...])` -> `access_counts(&[Option<&str>])` (a participant without `access` is `None`).

Gaps:
- The hostile-name test cannot pass a name (the Rust input carries access levels only); it asserts the counts.
- `{ view: 1.9 }` is not expressible (`ShareCounts` is i64); the test passes the floored value 1.

Differential (diff/share_awareness.ts): accessCounts 10 (case variants, empty, unicode, 1500 entries),
buildShareAwareness 13 (null, zeros, singular/plural, negatives, clamp at 999, 1e12 vs -1e12).

# signaling mapping

Source: desktop/collab/signaling.test.ts (6 tests) -> tests/ts_signaling.rs (6 tests).
`await tick()` -> `hub.pump()`. The relay routing test keeps each `RelaySignaling` in an `Rc<RefCell<Option<_>>>`
and takes the sender out while it sends, so the router can borrow the other side.

The "SignalFrame narrowing" test reads its frames through `frames::Frame::from_json`: the predicate is the
variant of `Frame`.

Differential (diff/signaling.ts): isSdp 10, isIce 10 (plus a JSON round trip of each message), loopback 10 op
scripts, relay 10 op scripts. ICE optional fields are absent or non-null only (Rust `Option` has no separate null).
Loopback script 4 (case index 24) re-registers b's callback between two sends: the TS delivers the first message
to the callback registered at send time (B1).

# store (controller/store.ts): characterization mapping

No TS tests exist. `tests/char_store.rs` pins the TS behavior read from source (31 `char_*` tests): predicates,
every pair validation message and its order, broken-store messages and refusals, optional fields omitted when
absent, file format (2-space JSON, trailing newline, 0600 file, 0700 dirs, no temp file left), save failure as Err,
verify edge cases, lane bookkeeping and save-only-on-change, CRL forward-only and the nextUpdate rule, and the
argon2 interop fixture.

Argon2 interop: `tests/fixtures/store_argon2.json` (token, a wrong token, and the full store file) was written by the
TS `PairingStore` with `Bun.password.hash`; `diff/store.ts` reuses it when present so regeneration is commit-stable.
Delete it to re-mint. The reverse direction (a Rust-made hash verified by Bun) is not checked: the TS generator cannot
run Rust deterministically. Skipped.

Differential, 124 cases: isSpokeNode 10, isPairingName 17, isLaneCount 8, pair 31 (masked id/hash/createdAt/token,
shape checks, validation messages, file contents, Rust `is_remote_policy` agreement, verify of the fresh token in 2
cases), load 35 (broken message: exact for malformed, prefix for unreadable; byId of every id), ops 23 (sequences of
addLane/removeLane/retainLanes/unpair/byId/pairingForLane/advanceCrl/verify on fixed files incl. the Bun-made one,
plus the rewritten file or proof it was untouched).

Gaps against the typed API (normalized out of the TS side in the differential, listed for PORTING.md):
- TS keeps an explicit `"readOnly": false` from the file; Rust writes `readOnly` only when true.
- TS `pair` accepts a non-integer `maxLanes` and rejects it with the range message; Rust `i64` cannot express it.
- TS `pair` that fails to save throws after pushing the pairing into memory; Rust returns Err (state not pinned).
- Key order in the file follows insertion in TS; compared as parsed JSON, not bytes.


# linediff mapping

Source: desktop/renderer/linediff.test.ts (9 tests) -> tests/ts_linediff.rs (9 tests plus the size guard).
`DiffRow::text` is a `Cow` that borrows the input. `(text ?? "")` has no Rust twin: the caller passes "".

Differential (diff/linediff.ts): lineDiff 155 (seeded random pairs over a 9-line alphabet, trailing newlines,
`\r`, astral chars), patchLineType 23, patchStat 5.

Duplicate: `lucid-ui-kit/src/widgets/linediff.rs` is an older port of the same file with the same algorithm,
cell limit and patch rules. This crate cannot depend on `lucid-ui-kit` (egui). See "Duplicate copies" below.

# answer_chips mapping

Source: desktop/renderer/answer_chips.test.ts (10 tests) -> tests/ts_answer_chips.rs (10 tests plus UTF-16
counting and `Debug` redaction).

- `ToolMark.offset` is a `usize` of UTF-16 units. `interleave_chips` compares it with offsets into the answer after
  `\r\n` became `\n`. The TS caller (`renderer/app.ts`) passes the raw buffer length, so in an answer with CRLF its
  anchor lies one unit further on per earlier CRLF; a Rust caller chooses which of the two it sends. The TS also
  clamps negative and NaN offsets; the type cannot express them.
- `interleave_chips` takes the marks by value, so payloads move instead of being copied.
- A detail cut inside a surrogate pair shows U+FFFD where JS keeps a lone surrogate.

Differential (diff/answer_chips.ts): classifyTool 32, toolChip 22, interleaveChips 120 (seeded markdown with
fences, CRLF, NBSP, BOM and astral chars; also shouldInterleave and chipsInterleave on each result).

Duplicates (this crate cannot depend on `lucid-ui`): `lucid-ui/src/areas/chat/answer.rs` (chip half from line
~143) and `lucid-ui/src/areas/fleet/lane/transcript.rs`. `chat/answer.rs` differs from the TS: offsets are bytes,
the detail cut counts chars, and `str::split_whitespace` / `trim` are not the JS whitespace set.

# tool_describe mapping

Source: desktop/renderer/tool_describe.test.ts (4 tests) -> tests/ts_tool_describe.rs (4 tests plus argument
parsing and `Debug` redaction).

- Arguments are read with `lucid_policy::json::Value`. It stops at 512 levels of nesting where `JSON.parse` does
  not: such an object reads as clipped (no subject).
- A cut inside a surrogate pair shows U+FFFD.

Differential (diff/tool_describe.ts): describeTool 84 (kinds, bare and prose titles, JS whitespace, path
precedence, every subject key, broken and odd JSON, UTF-16 cuts).

Duplicates (this crate cannot depend on `lucid-ui`): `lucid-ui/src/areas/chat/steps.rs` (from line ~14) and
`lucid-ui/src/areas/fleet/lane/transcript.rs`. `chat/steps.rs` differs from the TS: Rust `trim` and
`char::is_whitespace`, and `serde_json`, which refuses a half emoji anywhere in the arguments.

# lane_transcript mapping

Source: desktop/renderer/lane_transcript.test.ts (30 `it`/`test`) -> tests/ts_lane_transcript.rs (30 tests
plus the UTF-16 input cap and `Debug` redaction). The twelve-row `hasBody` table is one Rust test. "Keeps
prefixes separate" and the other `mintId` assertions are unchanged.

- `laneChip` returns `LaneChip { chip, has_body }` instead of a spread object.
- `images` is a `Vec` (empty for TS `undefined`); `settle_tool_row` takes `ToolOutcome` for "done" / "failed".
- A diff body borrows its rows from the tool row; only the truncation marker is allocated.
- A cap inside a surrogate pair shows U+FFFD.
- `mint_id` writes every digit of a huge sequence number; JS switches to exponent form from 1e21 (`t1e+21`).
- `Debug` redacts `LaneToolCode::path`, as `ToolCall` does.

Differential (diff/lane_transcript.ts): mintId 6, row (chip, body, doing line, copy text) 80, transcript (all
turns, each turn, each reply) 40, settle 6.

Duplicate (this crate cannot depend on `lucid-ui`): `lucid-ui/src/areas/fleet/lane/transcript.rs`, the lane
card's model, is an older port of this file together with `answer_chips.ts` and `tool_describe.ts`.

# Duplicate copies: the plan

`linediff`, `answer_chips`, `tool_describe` and `lane_transcript` also exist in older copies in the UI crates.
`lucid-ui` must not depend on this crate: ADR-R001 item 7 lists what it may depend on, its `Cargo.toml` keeps
engine crates out of the app build, and this crate would bring `ring`, `argon2` and `aes-gcm` with it. The engine
needs all four (`docs/parity/modules.md`: `fleet_lanes`, `turn_journal`, `pwa_view` import them), so none is
dropped here. A pull request of its own moves this crate's versions to `lucid-base`, which `lucid-ui-kit` and
`lucid-ui` already use, then deletes the older copies. `docs/parity/modules.md` already maps pure renderer files
the engine imports to `lucid-base`. The alternative is an amendment to ADR-R001 item 7.

| Module | Moving it also needs |
| --- | --- |
| `linediff` | Delete the `lucid-ui-kit` copy. This version's `Debug` is redacted; the logic is the same. |
| `answer_chips` | `lucid-ui` switches its anchors from bytes to UTF-16 units (`chat/transcript.rs`, `step.offset = turn.text.len()`). Section splitting and `phase_icon` stay in `chat/answer.rs`. |
| `tool_describe` | `lucid_policy::json` (std only) moves down to `lucid-base` too. |
| `lane_transcript` | `lucid-ui` keeps its own parts (seeding, cached glance and body, `human_ms`) around `LaneToolRow`. |

The older copies differ from the TS only off ordinary ASCII input: `trim` and `split_whitespace` keep U+FEFF and
strip U+0085 (so `interleaveChips` can miss a fence and move a chip), lengths count chars instead of UTF-16 units,
`serde_json` refuses a half emoji, `1e400` and nesting over 128 (the subject is lost), and the lane copy shows
`tool` for a blank tool name where the TS shows an empty word.

# netdiag mapping

Source: desktop/netdiag.test.ts (13 tests) -> tests/ts_netdiag.rs (13 tests plus the tick, cap, view, probe,
public candidate, `Debug` redaction and watcher start/stop branches). Unit tests in `netdiag.rs` cover the bounded
tool run, the `lsof` sampler against a stand-in (`tests/fixtures/netdiag_bin`), the view's event cap, and the
sampling loop's record, stop and restart.

The module state of the TS is `NetDiagWatcher` (start, stop, ensure, view) over `WatchLog`. Differences:

- Stricter than the original: `lsof` is started by its absolute path from PATH's absolute entries (ADR-0833).
- Stricter than the original: each tool run is bounded to 15 s and 4 MiB. A run that reaches either bound is no capture:
  the last socket snapshot stays instead of reading as "every socket closed".
- `Debug` of `WatchLog` and `NetDiagView` prints the number of DNS names, not the names.
- Ticks run one after another, 2 s apart. The TS fires every 2 s and skips a tick while one runs.
- A port-less socket (`NaN` in the TS, `null` in JSON) sorts last among listeners.
- `parse_int` saturates at `i64` where JS keeps a float.

Windows: the `netstat`, `tasklist` and `Get-DnsClientCache` sampler is behind `cfg(windows)`. Clippy passes for
`x86_64-pc-windows-gnu` on Linux with a stand-in C compiler, so it is type-checked, not linked or run. Only its
parsers are tested.
The macOS path shares the Linux code and was not run on macOS.

Differential (diff/netdiag.ts): addr 17, netstat 12, lsof 11, tasklist 9, socket 15, diff 4. The watcher is not replayed.

# sync_state mapping

Source: desktop/collab/sync_state.test.ts (28 `it`) -> tests/ts_sync_state.rs (28 tests plus flooring, a
non-finite window and label order).

- Lengths come in as `f64` (the TS treats a non-finite one as read in full); counts and positions are `u64`.
- `auto_window_ms` has no default argument: pass `SYNC_AUTO_WINDOW_MS`.
- Equal counts sort by an approximation of `localeCompare`: punctuation and space, digits, letters ignoring
  case, lowercase first, then code points. No ICU: accented letters sort after `z`, and punctuation and symbols
  (emoji included) order among themselves by code point. So these pairs sort the other way round than in the TS:
  `_` and `-`, `$x` and `+x`, `agent #2` and `agent (2)`, `a/b` and `a:b`, `a'b` and `a-b`, `$x` and an emoji
  label. Only labels with equal counts are affected, and their order stays stable.

Differential (diff/sync_state.ts): planSync 200 seeded cases (non-finite, negative and fractional lengths, every
away and window edge, ties broken by plain ASCII labels).

# turn_journal mapping

Source: desktop/collab/turn_journal.test.ts (12 `it`) -> tests/ts_turn_journal.rs (12 tests plus UTF-16 clipping
and `Debug` redaction).

- The `ChatEvent` union is read through `JournalEvent`, the cases `fold` switches on. The caller maps its event
  type to it (`lucid-api/src/event.rs` has a `ChatEvent`, which this crate may not depend on).
- `CollabTranscriptTurn` and `CollabToolRecord` (`collab/frames.ts`) are `TranscriptTurn` and
  `ToolRecord` here; `to_json` writes the TS key order. The code object is `lane_transcript::LaneToolCode`.
  `copyTool` and `copyTurn` are `Clone`.
- `since` takes `Option<u64>`: `host.ts` already passes only a non-negative integer or `undefined`.
- A clip inside a surrogate pair shows U+FFFD, so `bound_transcript` counts its 3 bytes where JS keeps an
  escaped lone surrogate.
- `bound_transcript` measures a shed code body by its own JSON instead of re-serializing the turn; same sizes.

Kept as in the original: `no-response` settles an empty answer even after streamed text.

Stricter than the original: at most `MAX_BLOCKS_PER_TURN` gate blocks per turn; block texts, tool names,
intents, paths and author names are clipped to 1024 units and a longer tool call id is dropped; an in-flight
answer holds no more than its clip needs; `bound_transcript` counts its budget in UTF-8 bytes. Tests
`stricter_than_the_original_*` in tests/ts_turn_journal.rs, the in-flight one in `turn_journal.rs`.

Differential (diff/turn_journal.ts): clip 7, 30 op scripts (user, fold, since, live, bound at and around the
exact size; the original counts bytes there). Long strings are written as repeats and long outputs compared by
SHA-256.

# pwa_history mapping

Source: desktop/collab/pwa_history.test.ts (7 `it`) -> tests/ts_pwa_history.rs (7 tests plus a lone surrogate and
`Debug` redaction).

- `ViewItem` (`collab/pwa_view.ts`, not ported) is its JSON object. `posture` is the raw JSON too, so anything
  but `cui: false` refuses.
- `Date.now()` is a `saved_at_ms` argument.
- The envelope is assembled from each item's JSON once; the TS re-serializes everything after every shed or
  drop. Same bytes.
- `parse_history` reads with `lucid_policy::json` (`JSON.parse` rules), which stops at 512 levels of nesting. A
  lone surrogate becomes U+FFFD and a non-finite number inside a kept item becomes `null`.
- A `null` in the list given to `serialize_history` is skipped; the TS throws.
- Stricter than the original: `parse_history` does not parse an envelope over `HISTORY_MAX_BYTES`.

Differential (diff/pwa_history.ts): serialize 43 (every posture, the byte cap minus one, at and plus one,
shedding and dropping), parse 28.

# remote_entitlement mapping

Source: desktop/collab/remote_entitlement.test.ts (21 `it`) -> tests/ts_remote_entitlement.rs (21 tests plus
`Debug` redaction). No network: `Fetch` is a script.

- `RELAY_NOT_ENTITLED_REASON` is `relay_client`'s, as in the TS; the differential pins it to the TS export.
- `remoteGate(bool, bool)` takes `Account` and `Admission`.
- Stricter than the original: checkout sends only a token of printable ASCII; it needs an `https://` base URL
  and returns only an `https://` URL, each with a host; any `error` member refuses; a reply over 64 KiB is
  refused; the request has a 30 s timeout. Tests `stricter_than_the_original_*` in
  tests/ts_remote_entitlement.rs.
- The request carries `max_body_bytes` (64 KiB) for the `Fetch` implementation to stop reading at.
- A claims payload or reply nested over 512 levels reads as malformed: no claims, no URL.

Differential (diff/remote_entitlement.ts): the reason 1, decodeClaims (with entitlementActive) 69, denied 20, gate 4,
checkout 40 with every recorded request.

# fanout_host mapping

Source: desktop/collab/fanout_host.test.ts (5 `it`) -> tests/ts_fanout_host.rs (5 tests plus a re-entrant
handler, a broadcast cut short, `reconcile` and a torn-down pipe).

- The frame type is a parameter: the fan-out never reads a frame.
- `GuestLink` is one trait (transport and the two relay feeds); the callbacks are `set_on_*`. `onOpen`, which the
  TS never calls here, is left out.
- Methods take `&self` and release every borrow before calling out, so a handler may send or close.
  A broadcast goes to the pipes that existed when it started and are still up.
- `RelayControlMessage` (`pi-wire`) is defined here: join, leave, room closed.

- Stricter than the original: a torn-down pipe delivers nothing, and `reconcile(live)` sets the pipes to the live
  guests after a relay reconnect. The coordinator calls it with none.
- Kept as in the original: a unicast to a peer without a pipe builds one.

Differential (diff/fanout_host.ts): 30 op scripts; the log of pipe calls and callbacks is compared.

# frames mapping

No TS test file of its own; `validPromptAudio` is tested by `prompt_audio.test.ts` (under guest) and the
predicates by `signaling.test.ts`.

- `Frame::from_json` is the boundary where a peer's object is checked.
- Stricter than the original: a field of the wrong type is read as absent; a `hello` whose name is not a string is
  ignored; a frame of over 200000 values is dropped unread; a signal's SDP is at most 64 KiB and its ICE line
  4 KiB.
- The text is read with `lucid_base::json`: a lone surrogate reads as U+FFFD, and JSON nested past 127 levels or
  holding a number past a double (both of which `JSON.parse` takes) drops the frame.
- `Debug` of anything with text, a name or a token prints the type only.

# crypto mapping

Source: desktop/collab/crypto.test.ts (8 `test`) -> tests/ts_crypto.rs (8 tests).
`open` returns the authenticated bytes; `frames::read_frame` is the `JSON.parse` half. A host takes a `ShareKey`: made
fresh for one share, neither copied nor made from bytes. A guest takes the `RoomKey` from the link.

Differential (diff/crypto.ts, frames too): envelope 8, seal 22 (every frame type, sealed by the TS with a seeded
IV, opened and re-encoded in Rust), validPromptAudio 98, validSttSource 6.

# prefer_p2p mapping

Source: desktop/collab/prefer_p2p.test.ts (5 `it`) -> tests/ts_prefer_p2p.rs (5 tests).

- `queueMicrotask(onOpen)` is `pump()`.
- `replace_channel` has no TS counterpart: a new channel after the relay gave this side a new identity. Callbacks
  of the replaced channel are ignored.

Differential (diff/prefer_p2p.ts): 30 op scripts, the log of every call and callback.

# relay_client mapping

Source: desktop/collab/relay_client.test.ts (18 `it`) and relay_client_auth.test.ts (6 `it`) ->
tests/ts_relay_client.rs (24 tests plus close, backoff, buffer and pump bounds, draining, dropped input, `Debug`, pre-admission
control messages and held unicasts). The TS sleeps on real timers; the port has a manual clock.

- Nothing runs by itself: `pump()` delivers socket events and fires timers. `seal` is synchronous, so there are no
  send or receive promise chains; wire order is call order.
- The socket factory cannot fail: a failed dial is a close event. The token provider is synchronous.
- A control message that arrives before `auth-ok` is kept and delivered after `on_open`: both relays list the room's
  guests there.
- Before a replacement takes over, `pump` drains the old socket: until it has nothing more, or for the rest of the
  call and one whole further call.
- Stricter than the original: a host carries nothing held to a new relay connection; an inbound message over 8 MiB
  or a control message over 64 KiB is dropped; at most 128 control messages are kept before `auth-ok`; held
  envelopes are capped at 16 MiB as well as 256; one `pump` reads 8 MiB or 256 events; a relay's close reason is cut
  to 200 units.
- A guest that has met the host dials again when the room is closed or gone without the host's goodbye, for ten
  minutes. Any other guest stops, as in the original.
- A message over 8 MiB is not sent.
- Every binary message goes through `intake` (below). A guest stops at one that does not decrypt, kept as in the
  original; a host drops it.
- The default clock is monotonic for timers and wall time for liveness.

Differential (diff/relay_client.ts): 28 close cases (14 codes, with and without a reason).

# relay_policy mapping

Source: desktop/managed_config.test.ts, the one `authorizeRelayConnect` test (of 57 in the file; the rest is not
this crate's) -> tests/ts_relay_policy.rs (1 test plus refusals, entry forms and `RelayUrl`).

- A guest's `CollabSocket` takes only a `RelayUrl`, made by the check for joining. A host's takes only a `HostUrl`,
  made by the check for hosting (next section).
- `RelayPolicy::from_config` reads the parsed managed configuration. Stricter than the original: what cannot be read
  is `RelayPolicy::Unreadable` and refuses every relay.
- A `RelayUrl` is always a parsed ws(s) address without a user name, password, query or fragment, and that is what is
  dialed.
- `split_host_port` and the entry match are also in `native/lucid-relay/src/collab_policy.rs` (the bind half);
  that crate is outside this workspace. `lucid-policy` gets both halves with its `managed_config` module, which is
  not on this branch; once it is, the rules here move there.

Differential (diff/relay_policy.ts): 136 (4 policies x 34 endpoints).

# Hosting relay check mapping (ADR-0847)

Source at commit `f119a30ef`: desktop/collab/hosting_relay_cases.json (11 cases),
desktop/fixtures/policy_cases/hosting_relay.json (17 cases) and the address tests of hosting_relay_lifecycle.test.ts ->
tests/ts_hosting_relay_policy.rs. The case files are unchanged copies in tests/fixtures/hosting_relay/.

- `authorize_relay_host` is `hostingAuthz`. This device's own relay is told by the address it serves at the moment
  of the check; the `source` label is for display and no check reads it.
- `HostingPolicy::from_config` reads the parsed managed configuration. One that is not an object, or a `collab` setting
  of the wrong type, approves nothing, and the refusal names the setting.
- `HostUrl` carries the check: the socket asks it before the first dial, each retry and each rotation, and once more
  before it presents the sign-in token. A refusal closes the socket for good. `HostingFacts` is what the check reads,
  anew each time; it cannot be left out.
- An `ApprovedRelay` holds the parsed address, and rooms are made from that. Stricter than the original: an address
  that is not ws or wss is refused at the start.
- The token rule is applied again where the socket is made (`ApprovedRelay::sends_token`).

Differential (diff/hosting_relay.ts, its own fixture, run with a checkout of that commit): 795 answers (15 policies x
53 addresses) and 70 addresses for the hosted relay, token and ws(s) rules.

# manager mapping

Source at commit `f119a30ef`: desktop/collab/manager.test.ts (7 tests), and the `CollabManager` tests of
hosting_relay_policy.test.ts (6), hosting_relay_lifecycle.test.ts (6) and hosting_relay_dial.test.ts (2; its 2 socket
tests are in tests/ts_relay_client.rs) -> tests/ts_manager.rs, plus an unreadable policy, late events, a refused restart and the real relay client. The two `dev.ts` wiring tests and the two audit
tests have no counterpart here.

- The callbacks are one trait, `ShareApp`; it hands over the relay, the policy and the served address, and the
  manager runs the check. `status` is `None` when idle.
- `start` is synchronous. A callback may start or stop a share while it runs; the older start then returns
  `StartError::Superseded` and closes what it made. A refused first dial is the start's error.
- A close, an open after one, and every dial check the relay; a refusal ends the share.

# direct_share mapping

Source at commit `f119a30ef`: desktop/renderer/collab_p2p_relay_check.test.ts, 10 of 11 tests (`hostedAnswerToKeep` is
the dock's; the one on a failed first dial is here the check before the retry) -> tests/ts_direct_share.rs, plus
overlapping checks, a stopped share, and dials that wait for their answer.

- The owner holds the one `DirectShare` where the original has a module variable. `pump` runs the check, so an
  answer is polled (`RelayQuestion`).
- Stricter than the original: `start` asks as well, and no dial goes out before its answer.
- `RelayCheck::ask` names the relay of the share.
- `RelayCheck::managed` is also true when it is not known whether the device is managed.
- `WebRtcHostCoordinator::reconnects` counts what the check reacts to.

# host mapping

Source: desktop/collab/host.test.ts (20 `it`) plus the `CollabHost` tests of user_turn.test.ts (4),
model_folder_select.test.ts (4) and fleet_remote.test.ts (3) -> tests/ts_host.rs (31 tests plus lane watch,
posture and cloud speech, size bounds, roster bound and reopen; the rate limits are under intake).

- The callbacks are one trait, `HostHooks`. `posture` returning `None` stands for a missing or throwing callback.
- Stricter than the original: every time the transport (re)opens the host forgets its guests and broadcasts
  `{"t":"rejoin"}`; a write of a number that has not joined is answered with a refusal and a `rejoin`; a hello without
  the token does not lower what its number has; at most 64 guests; a prompt or note is cut to 20000 units, at most 6
  images pass, a lane id over 256 units is ignored, and an echoed protocol string is cut to 32 units.
- Kept as in the original: `transcriptLimit` 0 replays everything retained.

Differential (diff/host.ts): 24 op scripts (prompts, events, every guest frame, leaves, options, posture, stop);
every frame sent and callback made is compared per op.

# guest mapping

Source: desktop/collab/guest.test.ts (17 `it`) plus the `CollabGuest` tests of user_turn.test.ts (1),
model_folder_select.test.ts (3), fleet_remote.test.ts (2) and prompt_audio.test.ts (6) -> tests/ts_guest.rs
(29 tests plus posture, a missing read-only flag, lane traffic, the retry note and `Debug`). The 3
`renderControls` tests of model_folder_select.test.ts belong to `pwa_view`, which is not ported.

- The callbacks are one trait, `GuestHooks`; `view_changed` carries no view, `view()` copies it when asked.
- Stricter than the original: only `readOnly: false` in a welcome gives edit access.
- `rejoin` is answered with the normal hello (name, token, `since`), and the lane being watched.
- Added to the original: each write carries a `wid`, and a prompt, stop or lane stop whose refusal names it is sent
  once more after the next welcome; a hello without a welcome is repeated after 2, 4 and 8 s.
- A prompt too large for one message is not sent, and `send_prompt` says so.

Differential (diff/guest.ts): 20 op scripts; sent frames, return value, view, cursor and posture per op.

# webrtc_coordinator mapping

No TS test file. tests/ts_webrtc_coordinator.rs (10 tests): a session over the relay and over a signaled data
channel double, the raw socket pair, a refused second host, demux bounds, reconnect of either side, and drop of
the handles.

- `WebRtcPeer` stands for `WebRtcTransport`. STUN and TURN settings belong to the factory.
- On every (re)open of the host's socket the fan-out drops all pipes (`reconcile(&[])`) and `rejoin` goes to the
  whole room over the relay.
- A guest whose socket is replaced, or that is asked to rejoin, gets a new channel and says hello again. It also
  says hello when its channel drops.
- A channel gets a `PeerSeal` in place of the room key, so its messages pass the same `intake` as the relay's. One
  that was made on an earlier relay connection reads nothing more.
- The demux takes 64 peers at once.
- Kept as in the original: a transient relay close is not reported to the guest.

# intake

No TS original. `diff/share_cases.json` is the contract with the TypeScript end: `rules` in words, `bounds`, and cases
as data. tests/share_cases.rs runs the cases over the bare relay socket and over the coordinators, and compares every
bound with the code; tests/share_load.rs has a share under load and over many reconnects. Stricter than the original:
each message that can change something is taken once, over both paths and across reconnects; frames and bytes are
counted for each number before decryption; a host drops what does not decrypt, and frames, joins and leaves of number
0.

# Both ends against the original

tests/interop_ts.rs runs a Rust host with a TypeScript guest and a TypeScript host with a Rust guest, also after a
reconnect (`bun diff/interop_peer.ts`, stdio in place of the socket, `tests/memory_relay` as the relay). It needs
`bun` on PATH.
