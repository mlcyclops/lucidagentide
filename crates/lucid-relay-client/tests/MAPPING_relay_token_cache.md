# relay_token_cache mapping

Source: desktop/collab/relay_token_cache.test.ts (5 tests) -> tests/ts_relay_token_cache.rs (5 tests).
Injected clock is an `Arc<AtomicI64>` read by the `Clock` closure; `present` getter -> `present()`.

Gap: the TS test also calls `set("tok", NaN)`; `expires_at` is `i64`, so a non-finite expiry is not expressible
and that assertion is dropped (the type makes the state impossible).

Differential (diff/relay_token_cache.ts): 13 op scripts (clock moves, set, clear, get, present) covering skew
edges (exactly at skew, skew 0, negative skew), empty token over a live one, past expiry over a live one, clear
twice, and the clock moving back (a token reads null past expiry, then is served again: `get` never drops it).
