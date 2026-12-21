# preview_snapshot mapping

Source: desktop/collab/preview_snapshot.test.ts (9 tests) -> tests/ts_preview_snapshot.rs (9 tests).
Gap: "defaults to MAX_SNAPSHOT_EDGE" has no default argument in Rust; it asserts
`fit_within(4000, 2000, MAX_SNAPSHOT_EDGE) == {1280, 640}` instead of comparing with the defaulted call.

Differential (diff/preview_snapshot.ts): MAX_SNAPSHOT_EDGE 1, fitWithin 22, toNormPoint 12, penWidthFor 13.
Non-JSON numbers are tagged `{"$num": "NaN"|"Infinity"|"-Infinity"|"-0"}`; equality is bitwise except NaN.

TS oddities kept as behavior: `Math.max`/`Math.min` propagate NaN, unlike Rust `f64::max`/`min`:
`fitWithin(Infinity, 100)` is `{ w: NaN, h: 1 }`, `toNormPoint(NaN, ...)` gives `x: NaN`, `penWidthFor(NaN)` is NaN
and `penWidthFor(Infinity)` is Infinity.
