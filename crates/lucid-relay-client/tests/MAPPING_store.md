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
- TS keeps unknown extra pairing fields from the file and writes them back on the next save; Rust drops them.
- TS keeps an explicit `"readOnly": false` from the file; Rust writes `readOnly` only when true.
- TS `pair` accepts a non-integer `maxLanes` and rejects it with the range message; Rust `i64` cannot express it.
- TS `pair` that fails to save throws after pushing the pairing into memory; Rust returns Err (state not pinned).
- Key order in the file follows insertion in TS; compared as parsed JSON, not bytes.
