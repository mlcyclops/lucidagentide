# lucid-design porting notes

Rust port of `harness/creator/design/*.ts`, the pure engine of the Design editor. Library only, no egui,
no async, no I/O. `docs/parity/creator-design.md` sets the crate boundary.

| Rust module | TS source |
| --- | --- |
| `types` | `types.ts` (and `isEase` of `anim.ts` as `Ease::from_json`) |
| `limits` | `limits.ts` |
| `util` | `util.ts` |
| `color` | `color.ts` |
| `doc` | `doc.ts` |
| `tiles` | `tiles.ts` |
| `blend` | `blend.ts` |

## Naming

`DesignDoc` is `Doc`. String unions are enums with `ALL` and `as_str`. `Timeline.loop` is `looping`.
`DESIGN_LIMITS.maxX` is `limits::MAX_X`; `DESIGN_X` is `limits::X`.

## Differences

- `Doc` and `DesignOp` have no `Deserialize`: `validate_doc` / `validate_ops` are the only way in.
- Object keys of `layers`, `masks` and `params` are written sorted (`BTreeMap`); TypeScript keeps
  insertion order. The JSON value is the same.
- Integral numbers are written without `.0`, as `JSON.stringify` writes them. Numbers past 2^53 and
  exponent spellings (`1e+21`) follow `serde_json`.
- The crate takes `serde_json::Value`, so callers parse. `lucid_api::json::parse_json` already turns lone
  surrogate escapes into U+FFFD; a Rust string cannot hold one, so `clean_text` has no lone-surrogate branch.
- `ByteWriter` methods take the Rust type of their width, so there is no masking or wrapping. `clamp`,
  `isFiniteNumber`, `nullRecord` and `concatBytes` are `f64::clamp`, `Value::as_f64`, `BTreeMap` and
  `[T]::concat`.
- `normalizeColor` of a non-string cannot be written. `to_hex` of NaN gives `00` (TypeScript: `NaN`).

- `doc`: errors are `Refusal`, the same `<path>: <reason>` text. `apply_ops` takes `&[Value]` (the wire
  form), so the "ops: must be an array" case cannot be written; it clones the doc once and every op checks
  everything before it writes, instead of a scratch copy per op. `Applied.requests` holds `Request`s.
  `new_id` is seeded by `std`'s `RandomState`. `create_doc` takes integer sides.
- `tiles`: `TileStore` methods replace `writeRaster`, `readRect`, `writeMask`, `readMaskRect`. Coordinates
  are unsigned, rects are integer `PixelRect`s, so fractions and negative sizes are type errors. `keys` is
  sorted (TypeScript: first insertion). The eviction handler is owned and `Send`.
- `blend`: `compositeInto` is `composite_into`; `blend_channel` and `blend_non_separable` return `None`
  instead of throwing for the other family.

Kept quirk: a tile with the wrong channel count under a key stops `write_raster` after the tiles before it
were written.

## Test map

| TypeScript | Rust |
| --- | --- |
| `color.test.ts` (4) | `tests/ts_color.rs` (4, same names, plus JS trim) |
| `doc.test.ts` (20) | `tests/ts_doc.rs` (20, plus the layer, depth and key caps) |
| `tiles.test.ts` (14) | `tests/ts_tiles.rs` (14, plus mismatched buffers) |
| `blend.test.ts` (18) | `tests/ts_blend.rs` (18, plus malformed buffers) |
| none for `util.ts` | `tests/util.rs`, one per branch |

`tests/differential.rs` compares against `tests/fixtures/differential.json`, written from the TypeScript by
`bun native/crates/lucid-design/diff/gen.ts`: document JSON byte for byte, every field of a full document
mutated and removed (refusal text included), op batches, `apply_ops`, color parsing and the composite bytes
of all 16 modes.
