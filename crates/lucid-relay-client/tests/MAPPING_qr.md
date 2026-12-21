# qr: TS test mapping

Source: `desktop/collab/qr.test.ts` (12 tests) -> `tests/ts_qr.rs` (12 tests).

- The fingerprint test uses `u32` wrapping math, equal to the TS `(fp * 31 + x) >>> 0`.
- `qrSvg(text, opts)`: Rust takes a full `QrSvgOptions`; TS `{}` maps to `QrSvgOptions::default()`.
- Differential, 305 cases: FORMAT_M 1, gfMultiply 169 (13x13 grid incl. 0 and 255), rsGenerator 31 (degree 0..30),
  rsEncode 56 (8 blocks incl. empty x ecLen 0..30), encodeQr 36 (empty, unicode 2/3/4-byte, NUL, every version capacity
  and capacity+1, the over-capacity error message), qrSvg 12 (margins 0/1/2/4/10, light null and "", custom colors,
  over capacity). Matrices are compared row by row as "0"/"1" strings.
