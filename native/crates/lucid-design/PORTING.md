# lucid-design porting notes

Rust port of `harness/creator/design/*.ts`, the pure engine of the Design editor. Library only, no egui,
no async, no I/O. `docs/parity/creator-design.md` sets the crate boundary.

| Rust module | TS source |
| --- | --- |
| `types` | `types.ts` (and `isEase` of `anim.ts` as `Ease::from_json`) |
| `limits` | `limits.ts` |
| `util` | `util.ts` |
| `color` | `color.ts` |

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

## Test map

| TypeScript | Rust |
| --- | --- |
| `color.test.ts` (4) | `tests/ts_color.rs` (4, same names, plus JS trim) |
| none for `util.ts` | `tests/util.rs`, one per branch |
