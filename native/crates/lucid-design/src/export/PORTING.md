# lucid-design export porting notes

Encoders, importers and pixel resizing of `harness/creator/design/*.ts`. Byte primitives come from
`harness/creator/imaging_core.ts`. Kept apart from the crate's `PORTING.md`.

| Rust module | TS source | Tests |
| --- | --- | --- |
| `export::resample` | `resample.ts` | `tests/ts_resample.rs` (the 10 of `resample.test.ts`, plus `box_blur3` edges), `differential_export.rs` |
| `export::png_stream` | `png_stream.ts` | `tests/ts_png_stream.rs` (the 6 of `png_stream.test.ts`), `differential_export.rs` |
| `export::apng` | `apng.ts` | `tests/ts_apng.rs` (the 4 of `apng.test.ts`), `differential_export.rs` |
| `export::gif` | `gif.ts` | `tests/ts_gif.rs` (the 12 of `gif.test.ts`), `differential_export.rs` (bytes equal) |
| `export::psd` | `psd.ts` | `tests/ts_psd.rs` (the 7 of `psd.test.ts`, plus layer refusals and a group cycle), `differential_export.rs` (bytes equal) |
| `export::svg_export` | `svg_export.ts` | `tests/ts_svg_export.rs` (the 5 of `svg_export.test.ts`, plus the size cap), `differential_export.rs` (text equal) |
| `export::imaging` | `imaging_core.ts` (frame check, chunk framing, LZW) | through the encoders |

Differential cases: `diff/cases_*.ts`, regenerated with `bun native/crates/lucid-design/diff/gen_export.ts`.

## Differences

- Raster sides are `u32`, so a fractional size cannot be asked of `resample_lanczos3`, and `plan_resize`
  has no "source size must be positive integers" case beyond zero.
- `unsharp` and `resample_lanczos3` return `ExportError::Invalid` with the TypeScript message instead of
  throwing.
- `box_blur3` also leaves a plane shorter than `w * h` unchanged; TypeScript would write `NaN`.
- Deflate is `flate2`'s, not the browser's `CompressionStream`: the compressed bytes of PNG and APNG differ,
  the filtered rows and every other chunk are equal. `flate2` was already in the lock file through `image`.
- `read_rows` returns anything `AsRef<[u8]>`, so a raster hands out slices without a copy. Its "reused
  buffer" test became an owned-strip test: a Rust callback cannot lend its own scratch buffer.
- `AbortSignal` is an `AtomicBool`; the abort is `ExportError::Aborted`.
- `encodePngAsync` is `encode_png`; `encodeApng` and `encodeAnimatedGif` are not async. `filterRows` and
  `deflateBytes` are not public: nothing outside the encoders calls them.
- `number | number[]` delays are `Delays::All` / `Delays::PerFrame`. An unknown dither or palette mode is
  unrepresentable.
- `encode_apng` refuses a frame whose compressed data would pass the PNG chunk limit (2^31 - 1 bytes);
  TypeScript would write a truncated length.
- `write_psd` takes any `Borrow<RasterData>` from `get_raster`; `opts.composite` and `psb` are `PsdOptions`.
  An unknown blend mode is unrepresentable. A negative or zero document side cannot be written beyond 0.
- `export_svg` takes `raster_href` and `SvgOptions`; `precision` is `u32`, so a negative one cannot be asked.
  Line caps, joins and blend modes are enums, so the TypeScript's re-checks of them have no counterpart.
