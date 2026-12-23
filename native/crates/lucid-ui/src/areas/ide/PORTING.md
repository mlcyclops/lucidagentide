# Editor panel: porting notes

Source: `desktop/renderer/ide_panel.ts` (Monaco). This port is the read-only viewer (WS-21),
highlighted with syntect (ADR-R003). Editing, Save, Save As, conflict and blocked banners and the
unsaved-changes guard stay in Monaco (WS-29).

Kept quirks:

- `guessLanguage` returns any unknown bare token as-is (`diff`, `nonsense`), and maps `toml` to `ini`.
- Send to chat writes the guessed language id into the fence (` ```typescript `), not the block's tag.

Deliberate differences:

- An unlabelled block is plain text. Electron guesses from the title "Snippet", gets the language
  "snippet", shows it in the header and fences with it.
- The chat's "View in IDE" button is always shown in the block's top right, not only on hover, so
  keyboard and touch reach it.
- The rail has an Editor entry (empty state, and "Show snippet" after closing); Electron has none.
- Pop out is a native second window in the app theme; Electron opens a dark browser window.
- Token colors: Monaco `vs-dark` / `vs` palette mapped onto Sublime-syntax scopes (theme.rs).
  Grammars differ from Monarch's, so a few tokens get a different color.
- `diff` snippets are colored; Monaco has no `diff` language.

Not ported, because the screen they start from is not ported: code-graph file opens
(`POST /api/editor/file`, WORKSPACE-438) and tool-step drilldown highlighting (WORKSPACE-464).
