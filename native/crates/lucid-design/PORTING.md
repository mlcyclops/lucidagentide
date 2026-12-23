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
| `sniff` | `sniff.ts` |
| `svg_check` | `svg_check.ts` |
| `anim` | `anim.ts` |
| `agent_view` | `agent_view.ts` |

The geometry modules (`geom`) and the resize, encode and import modules (`export`) have their own notes:
[`src/geom/PORTING.md`](src/geom/PORTING.md) and [`src/export/PORTING.md`](src/export/PORTING.md).

## Naming

`DesignDoc` is `Doc`. String unions are enums with `ALL` and `as_str`. `Timeline.loop` is `looping`.
`DESIGN_LIMITS.maxX` is `limits::MAX_X`; `DESIGN_X` is `limits::X`.

## Differences

- `Doc` and `DesignOp` have no `Deserialize`: `validate_doc` / `validate_ops` are the only way in.
- Object keys of `layers`, `masks` and `params` are written sorted (`BTreeMap`); TypeScript keeps
  insertion order. The JSON value is the same.
- Integral numbers are written without `.0`, as `JSON.stringify` writes them. Numbers past 2^53 and
  exponent spellings (`1e+21`) follow `serde_json`.
- The crate turns on `serde_json`'s `float_roundtrip`, so text parsed by any caller in the same build reads
  to the doubles `JSON.parse` reads. Without it about one long number in ten is one ulp off.
- A document broken in two places is refused by both, but may name the other place: the tree check walks
  `layers` sorted by id, TypeScript in insertion order.
- An image buffer sized by the request (`read_rect`, `read_mask_rect`, `resample_lanczos3`) that does not
  fit in memory is `TileError::Memory` / `ExportError::Memory`, where TypeScript throws a `RangeError`.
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
- `sniff`: `SniffResult` is `Sniff`; `checkDecodeBudget` returns `Result` with the reason as the error. A
  pixel total past 2^53 prints exactly (JavaScript rounds it).
- `svg_check`: `svgSafetyCheck` returns `Result<(), Unsafe>` with the same reasons. Input is `&str`, so the
  caller decodes strictly and refuses invalid UTF-8, as the engine does with a fatal `TextDecoder`. A
  reason that quotes a name never ends in half a surrogate pair.
- `anim`: `isEase` is `Ease::from_json`; `easeFn` takes a typed `Ease`. `layer_matrix` takes the whole
  `Layer`. `cos`/`sin` are `pxfm`'s (see `src/geom/PORTING.md`, Numbers); the differential allows 1e-9.
- `agent_view`: `buildAgentManifest` is `build_agent_manifest`, types `Manifest*`. It takes
  `geom::path::path_bbox` from the geometry unit (`src/geom`, see its notes).

Kept quirk: a tile with the wrong channel count under a key stops `write_raster` after the tiles before it
were written.

## Test map

| TypeScript | Rust |
| --- | --- |
| `color.test.ts` (4) | `tests/ts_color.rs` (4, same names, plus JS trim) |
| `doc.test.ts` (20) | `tests/ts_doc.rs` (20, plus the layer, depth and key caps) |
| `tiles.test.ts` (14) | `tests/ts_tiles.rs` (14, plus mismatched buffers) |
| `blend.test.ts` (19) | `tests/ts_blend.rs` (19, malformed buffers included) |
| `sniff.test.ts` (10) | `tests/ts_sniff.rs` (10, plus the largest frame count) |
| `svg_check.test.ts` (3) | `tests/ts_svg_check.rs` (3) |
| `anim.test.ts` (10) | `tests/ts_anim.rs` (10) |
| `agent_view.test.ts` (3) | `tests/ts_agent_view.rs` (3, plus truncation notes) |
| none for `util.ts` | `tests/util.rs`, one per branch |
| none | `tests/out_of_memory.rs` (Linux: each refusal under `ulimit -v`) |

`tests/differential.rs` compares against `tests/fixtures/differential.json`, written from the TypeScript by
`bun native/crates/lucid-design/diff/gen.ts`: document JSON byte for byte, every field of a full document
mutated and removed (refusal text included), op batches, `apply_ops`, color parsing, the composite bytes
of all 16 modes, damaged image headers, and about a thousand SVG fragments with their verdict and reason.
