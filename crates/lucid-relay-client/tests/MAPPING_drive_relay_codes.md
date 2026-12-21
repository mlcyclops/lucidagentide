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
