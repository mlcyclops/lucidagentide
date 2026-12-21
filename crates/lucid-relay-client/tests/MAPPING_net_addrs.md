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
