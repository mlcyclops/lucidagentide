# lucid-design export porting notes

Encoders, importers and pixel resizing of `harness/creator/design/*.ts`. Byte primitives come from
`harness/creator/imaging_core.ts`. Kept apart from the crate's `PORTING.md`.

| Rust module | TS source | Tests |
| --- | --- | --- |
| `export::resample` | `resample.ts` | `tests/ts_resample.rs` (the 10 of `resample.test.ts`, plus `box_blur3` edges), `differential_export.rs` |

Differential cases: `diff/cases_*.ts`, regenerated with `bun native/crates/lucid-design/diff/gen_export.ts`.

## Differences

- Raster sides are `u32`, so a fractional size cannot be asked of `resample_lanczos3`, and `plan_resize`
  has no "source size must be positive integers" case beyond zero.
- `unsharp` and `resample_lanczos3` return `ExportError::Invalid` with the TypeScript message instead of
  throwing.
- `box_blur3` also leaves a plane shorter than `w * h` unchanged; TypeScript would write `NaN`.
