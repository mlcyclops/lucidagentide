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

macOS, Windows and Linux libm differ in the last bit, and on a drawing on a regular grid that bit picks
between two mirror-image split points in `fit`. No platform transcendental is called (`../../clippy.toml`
refuses them). `jsnum::hypot` has the bits of `Math.hypot` of Bun 1.4.4 on Linux (0 of 2,000,000 differ).
`sin`, `cos`, `tan`, `atan2` and `cbrt` are `pxfm`'s, correctly rounded: equal to Bun on Linux for every
rotation angle of `freehand` and every palette size of the GIF dither, elsewhere at most one last bit off
in about 0.1% of inputs, which no `path` branch turns on.

## Test map

| TypeScript | Rust |
| --- | --- |
| `path.test.ts` (21) | `tests/ts_path.rs` (21, plus `toFixed` ties and the length cap), `tests/diff_geom_path.rs` |
| `fit.test.ts` (6) | `tests/ts_fit.rs` (6, plus the bad-tolerance branch), `tests/diff_geom_fit.rs` |
| `freehand.test.ts` (7) | `tests/ts_freehand.rs` (7, plus pressure defaults), `tests/diff_geom_freehand.rs` |
| `mask.test.ts` (20) | `tests/ts_mask.rs` (20, plus the overflowing segment and the hint caps), `tests/diff_geom_mask.rs` |
| `trace.test.ts` (7) | `tests/ts_trace.rs` (7, plus settings clamps), `tests/diff_geom_trace.rs` |
