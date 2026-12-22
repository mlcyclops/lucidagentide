# IDE editor spike: porting notes

Source: `desktop/renderer/ide_panel.ts` (Monaco). Spike only: see the PR for ADR-R003 text.

Kept quirks (flagged, not fixed):

- `guessLanguage` returns any unknown bare token as-is (`diff`, `nonsense`), and maps `toml` to `ini`.
- `suggestedFilename` turns a path ending in a separator into `untitled.txt`.

Deliberate differences:

- `diff`: Monaco has no `diff` language, so a patch opened with `language: "diff"` (app.ts:1584) shows
  uncolored in Electron. syntect has a Diff grammar, so it is colored here.
- Column in `Ln, Col` counts chars; Monaco counts UTF-16 units (differs after an emoji).
- Token colors: Monaco `vs-dark` / `vs` palette mapped onto Sublime-syntax scopes (theme.rs). Grammars
  differ from Monarch's, so a few tokens get a different color (for example TS type names are teal here).

- CRLF: lines keep their `\r`, which egui draws as a glyph; Monaco normalizes line endings. A real
  port normalizes on open and restores on save.
- A grammar regex error leaves the line plain and may leave later lines' scopes off until the next
  state reset. Cosmetic only.

Not ported (chrome, not part of the Monaco question): Save through the gate, conflict and blocked
banners, Send to chat, pop-out, resize, Esc to close.
