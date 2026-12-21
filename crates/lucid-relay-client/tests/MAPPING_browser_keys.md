# browser_keys mapping

Source: desktop/browser_keys.test.ts (14 tests) -> tests/ts_browser_keys.rs (14 tests), one `ts_browser_keys_*` per TS test.
`{ error }` results map to `Err(String)`; messages are compared byte for byte in the differential.

Differential (diff/browser_keys.ts): supportedKeyNames 1, parseKeyCombo 85 (empty, whitespace, unicode, astral
chars over the 60 UTF-16 unit limit, BOM, NBSP, literal plus forms, F-key edges, every alias).

TS oddities:
- Prototype keys: `MODIFIER_ALIASES["constructor"]` and `NAMED_KEYS["toString"]` resolve to inherited functions, so
  "constructor+a" parses as `a` with no modifiers and "toString" yields a function as keyCode. Excluded from the
  differential; the port should refuse both (not a bug worth keeping).
- `raw.length > 60` counts UTF-16 units, not chars (31 emoji are "too long"). Covered by the differential.
- `trim()` strips U+FEFF; Rust `str::trim` does not. "\uFEFFa" must parse as `a` (differential case 77).
