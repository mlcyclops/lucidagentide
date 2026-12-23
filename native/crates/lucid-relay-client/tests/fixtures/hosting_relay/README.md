# Hosting relay fixtures

Unchanged copies at commit `f119a30efbc2f696e5127a41abd3ade2d21b8027` (PR #1149, ADR-0847):

- `hosting_relay_cases.json` of `desktop/collab/hosting_relay_cases.json`
- `policy_shape_cases.json` of `desktop/fixtures/policy_cases/hosting_relay.json`

They live here until the originals reach `staging/rust-integration`; then `tests/ts_hosting_relay_policy.rs` reads those
and the copies go. `hosting_differential.json` is written by `diff/hosting_relay.ts` from the TypeScript at the same
commit.
