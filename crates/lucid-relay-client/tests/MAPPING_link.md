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
