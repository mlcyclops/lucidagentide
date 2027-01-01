# Bundled fonts

| File | What | License |
| --- | --- | --- |
| `InterVariable.ttf` | Inter 4.1, axes `wght` and `opsz`, unmodified | `Inter-LICENSE.txt` (OFL 1.1) |
| `CascadiaMono.ttf` | Cascadia Mono 2407.24, axis `wght`, unmodified | `Cascadia-LICENSE.txt` (OFL 1.1) |
| `LucidTabularFigures.ttf` | Inter's `tnum` figures only, renamed | `Inter-LICENSE.txt` |
| `LucidMonoZero.ttf` | Cascadia Mono's `zero` glyph only, renamed | `Cascadia-LICENSE.txt` |

`--mono` in `styles.css` is `ui-monospace, Cascadia Code, SF Mono, Menlo, Consolas`. Cascadia is the first of these
with a license that lets the app ship it. Cascadia Mono is the same design without ligatures, which the CSS turns
off with `"calt" 0`.

egui cannot switch an OpenType feature on. The CSS asks for two (`tabular-nums` and `slashed-zero`), so the two
small files hold only those glyphs and stand first in their family. They were built with
fonttools 4.69.1, in these steps:

1. Read the feature's single substitutions from `GSUB`.
2. Point the characters (`0-9 . , : + - ( )` and space for `tnum`, `0` for `zero`) at the substituted glyphs in `cmap`.
3. Drop `GSUB`, `GPOS` and `GDEF`, subset to those characters, keep the variation axes and vertical metrics.
4. Rename the family, as the licenses require of a modified version.
