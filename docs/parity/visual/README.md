# Old/new visual comparison

Draws one screen in the Electron app and in the Rust app, in the same state, size and theme, puts the two side by
side and lists the differences.

## Run your screen

From the repository root, after `bun install` (root and `desktop/`) and `cd desktop && bun run build-renderer`:

```sh
bun tools/visual_compare/cli.ts run --screen S12                 # all sizes and themes, into the temp folder
bun tools/visual_compare/cli.ts run --screen S12 --size 1440x900 --theme lucid-dark
bun tools/visual_compare/cli.ts run --screen S12 --publish       # sheets and tables into docs/parity/visual/sheets
bun tools/visual_compare/cli.ts run --screen S12 --reuse-old --out DIR   # only redraw the Rust side
```

Exit code 1 means differences or unreached states, 2 a tool error. `--report-only` exits 0. The first run downloads a
private headless Chromium and Inter into `~/.cache/lucid-visual-compare` (never the installed Chrome).

## What is compared

Per named element: box (x, y, width, height), corner radius, line height and text inset over 4 px; text size over
0.5 px; any font weight or family difference; background, text and border colour over a CIE76 distance of 2.3
(Euclidean in CIELAB, about one just noticeable difference); border and shadow present on one side only. An element
missing on either side, or on both, is a difference.

`LUCID_VISUAL_FONT=<file.ttf>` on a `capture` run draws the Rust side with that font, to separate font
differences from layout ones.

Fonts: the old side draws with Inter and Hack (egui's monospace; the repository ships no mono font). The Rust side
draws with whatever the app loads, today egui's Ubuntu Light. Each table says which fonts each side really used.

## Screen manifests

`screens/S01.json` to `S20.json`. `old` names a capture entry in `../captures/areas` (`upto` stops the walk early).
`new.steps` drives the Rust shell (`click`, `type` with `text`, `key`); it is shown the `/api` answers the old app
got, so both show the same data. `elements[].old` is a CSS selector (`text`, `nth` to narrow it); `elements[].new` is
`{"panel": id}` or an accesskit node by `role`, `label`, `contains`, `nth`,
optionally `within` a panel; `frame: k` takes the k-th painted box around that node (cards and dialogs have no node).
`LUCID_VISUAL_OUTLINE=1` on a `capture` run prints every node (role, label, value, box) to write locators from.

## Check the tool

```sh
bun test tools/visual_compare                  # the limits
bun tools/visual_compare/cli.ts selftest       # old dumper: a 6 px shift and a colour step, identical input
cd native && cargo test -p lucid-ui --test visual_compare   # Rust measurer, the same
```

## Gaps

- S10: no capture fixture gives three agents; it shows the one the fixture has.
- `sheets/` was drawn against `staging/rust-integration` without the visual shell. S06 (no model chip) and S20
  (no Unlock button) are not reached on the Rust side because the control is not there; S17 is reached on neither.
- A character the app's fonts lack (first seen: U+2192) is drawn as a box here; the run sets egui's tofu policy.
- A lane already working has no stream to replay, so Fleet lane output (S09) is not comparable yet.
- The Rust side draws at scale 1 unless `LUCID_VISUAL_SCALE` is set; the old app draws at 1.08.
- S20 is the vault unlock form. There is no fixture for the agent's secret request dialog.
