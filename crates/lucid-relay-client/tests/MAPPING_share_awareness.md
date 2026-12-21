# share_awareness mapping

Source: desktop/collab/share_awareness.test.ts (6 tests) -> tests/ts_share_awareness.rs (6 tests).
`accessCounts([{access}...])` -> `access_counts(&[Option<&str>])` (a participant without `access` is `None`).

Gaps:
- The hostile-name test cannot pass a name (the Rust input carries access levels only); it asserts the counts.
- `{ view: 1.9 }` is not expressible (`ShareCounts` is i64); the test passes the floored value 1.

Differential (diff/share_awareness.ts): accessCounts 10 (case variants, empty, unicode, 1500 entries),
buildShareAwareness 13 (null, zeros, singular/plural, negatives, clamp at 999, 1e12 vs -1e12).
