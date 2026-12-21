# signaling mapping

Source: desktop/collab/signaling.test.ts (6 tests) -> tests/ts_signaling.rs (6 tests).
`await tick()` -> `hub.pump()`. The relay routing test keeps each `RelaySignaling` in an `Rc<RefCell<Option<_>>>`
and takes the sender out while it sends, so the router can borrow the other side.

Not portable: the "SignalFrame narrowing" test asserts `isSignalFrame`, `isHostFrame`, `isGuestFrame` from
desktop/collab/frames.ts (not in this crate). The Rust test keeps only the signal payload check
(`is_sdp`/`is_ice` on the wrapped offer); the five frame assertions are not ported.

Differential (diff/signaling.ts): isSdp 10, isIce 10 (plus a JSON round trip of each message), loopback 10 op
scripts, relay 10 op scripts. ICE optional fields are absent or non-null only (Rust `Option` has no separate null).
Loopback script 4 (case index 24) re-registers b's callback between two sends: the TS delivers the first message
to the callback registered at send time (B1).
