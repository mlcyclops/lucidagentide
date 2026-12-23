# lucid-design `geom` porting notes

Rust port of the geometry modules of `harness/creator/design/`. The crate notes are in `../../PORTING.md`.

| Rust module | TS source |
| --- | --- |
| `geom::path` | `path.ts` |
| `geom::fit` | `fit.ts` |
| `geom::freehand` | `freehand.ts` |
| `geom::mask` | `mask.ts` |
| `geom::trace` | `trace.ts` |

## Differences

All modules: a thrown `Error` is an `Err`, with the TypeScript's text. Inputs the types rule out (a
non-array, an unknown path command, a string that is not a mode) have no branch.

- `path`: `serialize_path` and `format_path_number` take `usize` precision (TypeScript floors and clamps
  a float to 0..20; the clamp stays). `PathError::At` offsets are bytes, which equal the TypeScript's
  UTF-16 offsets because scanning stops at the first non-ASCII character.
- `fit`: points are `[f64; 2]` only.
- `freehand`: `InputPoint` replaces the `[x, y, p?]` / `{x, y, pressure?}` union; the object form's
  default is `pressure: Some(0.5)`. Outlines are `[f64; 2]`. Easings are `fn` pointers, not closures.
  `taper` is the `Taper` enum.
- `mask`: a segment whose length overflows `f64` is skipped; the TypeScript loops forever on it
  (`rasterizeStroke`, coordinates near 1e308). Thresholds are `u8`, `apply_mask` offsets `i64`,
  contour and simplify points `[f64; 2]`, `strokes_to_prompts` takes `max: usize`. Hint ids come
  from std's `RandomState` in place of `crypto.getRandomValues`: unique, not secret. `feather_mask`
  calls `export::box_blur3`.
- `trace`: a raster side of 0 or a `width * height * 4` past the buffer is refused as before; sides are
  `u32`, so fractional and negative sizes cannot be written.

## Numbers

On Linux x86_64, `Math.hypot`, `sin`, `cos`, `tan`, `atan2` and `pow` of Bun 1.4.4 are bit-equal to
Rust's on 200,000 random inputs, and every differential case agrees within 1e-9. Windows and macOS libm
are not checked.

`serde_json` without `float_roundtrip` can read a number with more than 15 significant digits one ulp
off, so the differential inputs are rounded to 3 decimals.

## Test map

| TypeScript | Rust |
| --- | --- |
| `path.test.ts` (21) | `tests/ts_path.rs` (21, plus `toFixed` ties and the length cap), `tests/diff_geom_path.rs` |
| `fit.test.ts` (6) | `tests/ts_fit.rs` (6, plus the bad-tolerance branch), `tests/diff_geom_fit.rs` |
| `freehand.test.ts` (7) | `tests/ts_freehand.rs` (7, plus pressure defaults), `tests/diff_geom_freehand.rs` |
| `mask.test.ts` (20) | `tests/ts_mask.rs` (20, plus the overflowing segment and the hint caps), `tests/diff_geom_mask.rs` |
| `trace.test.ts` (7) | `tests/ts_trace.rs` (7, plus settings clamps), `tests/diff_geom_trace.rs` |
