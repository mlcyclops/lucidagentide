# Porting notes: lucid-attach

Rust port of pure TypeScript modules from `desktop/`. Library only; std plus `getrandom` (viz store ids),
`flate2` (Office files) and `serde_json` (pick messages). TS originals are unchanged and read-only.

## Modules

| Rust | TS source | `git rev-parse HEAD:<path>` |
| --- | --- | --- |
| `src/attach_kinds.rs` | `desktop/attach_kinds.ts` | cfd639ebe8e151ec4901f2168cd467c6b1d4fec8 |
| `src/fs_browse.rs` | `desktop/fs_browse.ts` | 1a10df7db6a2c374898191493fffd996abfe06b3 |
| `src/ooxml_text.rs` | `desktop/ooxml_text.ts` | 1025490c03d8d5a379f0e169983ddf594dfc10e5 |
| `src/preview_activity.rs` | `desktop/preview_activity.ts` | 187fed9d1754f3f0f2073752842901c2d84167f5 |
| `src/preview_inspect_relay.rs` | `desktop/preview_inspect_relay.ts` | 2c72bff7c4765304a857b9da8b93a581b2b80255 |
| `src/preview_pick.rs`, `src/preview_pick/*.js` | `desktop/preview_pick.ts` | a584985c3e4f13663972e516dc9a1df463e748d7 |
| `src/viz_artifact_gate.rs` | `desktop/viz_artifact_gate.ts` | 2a5222599df404c136f7f7d6e70bd377777ea5fb |

## Dependencies

- `getrandom`: the UUID v4 ids of `VizArtifactStore::with_system_clock` (`crypto.randomUUID` in TS). No uuid crate for 16 bytes.
- `serde_json` (workspace, keeps object order): the frame's messages arrive as untyped JSON, and computed-style order is printed. Tests also read the differential fixtures with it.
- `bun` on `PATH` for `cargo test` (not a crate): the in-frame half of Pick is JavaScript and its tests run it, as `lucid-base`'s addon seam tests do.
- `flate2` (already in the lock file, pure Rust `miniz_oxide` backend): raw DEFLATE; std has none. Tests use its encoder and CRC to build packages.
- No regex crate (the patterns are short, hand-matched), no path crate (Node `path.posix`/`path.win32` semantics must run on any host, so a minimal copy lives in `fs_browse.rs`), no async runtime (the relay promise is an `mpsc` channel).

## Ported

All exported functions, classes and constants of these modules, with the frozen signatures. Promise becomes
`mpsc::Receiver`; `FsDeps` closures become `&dyn Fn`; async `gateVizArtifact` becomes a sync `FnOnce` scan.

## Not ported

- `StagedAttachment`, `StageResult`, `AttachPolicyView` (TS interfaces belonging to `attachments.ts`, out of scope).
- `ATTACH_EXT` / `ATTACH_REFUSED_EXT` as keyed records: they are ordered slices (`ext_table`, `refused_table`).
- Malformed scan verdicts (`{}`, `{block: "no"}`): unrepresentable in the typed verdict.
- The renderer host samples are used only as test fixtures.

## Kept quirks and deliberate differences

- `format_bytes`: JS `toFixed` rounds exact ties up (1280 B is "1.3 KB", 10752 B is "11 KB"); Rust `{:.1}` is half-even. Reproduced by nudging an exact tie one ulp up (valid since the value is at least 1). Non-integer `n < 1024` prints like JS (`1.5 B`, exponent form below 1e-6, `-0` as `0`).
- `attach_ext`: leading-dot files (".bashrc") and trailing dots have no extension; only the last `/` or `\` segment counts, on every host.
- `fs_browse` `within`: tests `root + sep` as a prefix, so a drive or filesystem root (`C:\`, `/`) never contains its children (`C:\\` and `//` prefixes). Kept; managed roots at a drive root behave this way in TS too.
- `fs_browse` sort: `localeCompare` (ICU) is not reproducible. Rust sorts case-insensitively (Unicode lowercase), then lowercase before uppercase. Differs from ICU for punctuation, digits vs letters, accents and some scripts. Fixtures use names where both agree.
- `fs_browse` win32 path ops are a minimal hand copy of Node: drive, UNC and rooted forms, `.`/`..` collapse, trailing-separator keep in `join`. Drive-relative `C:foo` resolves to `C:\foo` (Node consults a per-drive cwd). Relative paths use `std::env::current_dir`.
- `fs_browse` default `readdir` returns empty on error (TS try/catch yields an empty listing); non-UTF-8 names are lossy.
- Relay truncation counts UTF-16 units like JS `slice`; a cut inside a surrogate pair drops the whole pair (JS would leave a lone surrogate, which a Rust `String` cannot hold).
- `artifact_shape_problem`: length in UTF-16 units; `trim` is JS `trim`, so a BOM-only artifact is empty, as in TS.
- Store: TTL sweep is strict (`at < now - ttl`) in `i128`, so a clock below the TTL cannot underflow; insertion order kept in a `VecDeque`; a minted id that repeats keeps its original slot like a JS `Map`.
- `\b` in the TS regexes is ASCII word boundary (`[A-Za-z0-9_]`); the hand matchers do the same.

## Test mapping

TS test name to Rust test name, per file, with the counts: `tests/MAPPING.md`.

## ooxml_text: differences

- `inflateRawSync(maxOutputLength)` is one `Decompress` call into a buffer of the declared size; the stream must reach its end inside it. The words after `could not be inflated:` are flate2's, not zlib's.
- `BoundedZip::read` borrows a stored entry instead of copying it; `names()` is an iterator.
- A row is built as cells arrive: tabs only ahead of a value (same text as `join` plus the trailing-tab trim, and empty cells cost nothing). The TS builds the whole row first, so one huge shared string repeated across a row dies with `Invalid string length` there; here it is the ordinary character-budget error.
- Runs of tabs and line breaks become one space once, when a shared string is loaded (a value written in the cell, when the cell closes), so a row costs what it is charged. The text is the TS text and, as there, the budget counts it collapsed.
- Values copied into rows are budgeted across the whole file, `max_chars` UTF-16 units. For closed rows the text budget is always the tighter one. A row that is never closed prints nothing and the TS does not count it, so a file that drops more than that many characters in such rows is refused here and read there.
- The total inflation budget charges each read the larger of its inflated and compressed sizes (TS: inflated only), so a part of empty DEFLATE blocks listed again and again runs out of budget.
- A sheet or slide is held as its entry index, not a copy of its name.
- Errors are cut to 400 UTF-16 units (the cut `attachments.ts` makes), and the cell text in a shared-string or cell-reference error to 40. The TS messages carry any length.
- Like the TS: CRCs are not checked, and a `<c t="s">` without a value names shared string 0 (`Number("") === 0`).
- Callers today: nothing yet (`attachments.ts` and `kgw_groom_job.ts` are not ported).

## preview_pick: differences

- The in-frame code stays JavaScript: `src/preview_pick/pick_core.js` and `pick_mode.js`, the TS strings under an SPDX comment.
- Two edits to them: `pickWell` replaces lone surrogates with U+FFFD in every posted string (`pickClean` walks the message in place, with no use of the page's `JSON` or `toJSON`) and in `pickLabel`. A page can hold them and the in-frame cuts can split a pair; `JSON.stringify` then writes `\udxxx` and a Rust JSON parser rejects the whole message. A selector built from such an id stops matching while `unique` stays true. `diff_preview_pick_in_frame_strings_are_the_ts_ones_plus_the_surrogate_guard` fails when the TS strings change.
- `parse_pick_result` turns each run of line breaks (LF, VT, FF, CR, NEL, U+2028, U+2029) into one space in `selector`, `tag`, `label`, `text`, `hash` and the style values, so page text cannot write lines of the context document such as a fake user note. The TS keeps them. `html` stays as sent, inside its fence.
- Renderer half: caps count UTF-16 units and drop a split pair (JS keeps the lone half); numbers are `f64`, and at 1e21 and above print in full where JS uses exponent form; `intersect_rect` ignores a NaN that `Math.max` would propagate (DOM geometry is finite).
- The TS test's claim that the bridge embeds and routes pick mode belongs to `preview_bridge.ts`, which is not ported here; the parse and read-only checks on the frame script are.
- Callers today: nothing yet (`preview_bridge.ts` and `renderer/preview_pick_ui.ts` are not ported).

## Review notes (round 1, no blocking findings)

- win32 `resolve` of a rooted path without a drive (`\Users`) stays `\Users`; Node on a real Windows host prefixes the cwd drive. Only matters when the crate runs natively on Windows with such input; with `allowed_roots` it fails safe (snaps back to the first root).
- Host home: when neither HOME nor USERPROFILE is set, home is empty and resolves to the cwd; Node `os.homedir()` falls back to the passwd entry.
- Differential fixtures are split per module under `tests/fixtures/*.json` (plus `viz_samples.json`) instead of one `differential.json`; `tests/differential.rs` reads all of them.
- `VizArtifactStore::new` accepts an injected id minter (tests); production callers use `with_system_clock`, which draws a UUID v4 from the OS CSPRNG.
- A panic inside the scan closure of `gate_viz_artifact` propagates; the TS catches a throw. Callers must map a panic to `Err(())` to keep the gate fail-closed.
- Lexical root containment only (no realpath), identical to the TS: a symlink inside an allowed root can escape it, and root `/` or `C:\` never "contains" children because of the `root + sep` prefix test. Both kept on purpose.
