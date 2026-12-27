# The conversation, old and new

Five scenes played from the same recorded engine answers in both apps, in LUCID dark and light, at 1440 x 900 and 940 x 600. Numbers are CSS px at 1440 x 900 in the dark theme, before the app's default text zoom of 1.08.

| Scene | Shows | Pictures |
| --- | --- | --- |
| C01 | tool chips, answer, delegation, run line, footer | `sheets/C01-*.webp` |
| C02 | a running turn with its step window | `sheets/C02-*.webp` |
| C03 | headings, code, table, lists, quote | `sheets/C03-*.webp` |
| C04 | a failed call | `sheets/C04-*.webp` |
| C05 | an approval over the message box | `sheets/C05-*.webp` |

## Measured

| Part | Old | New |
| --- | --- | --- |
| Text column, left edge | 210.0 | 210.0 |
| Answer line height | 26.9 | 26.9 |
| Tool chip height | 19.7 | 20.0 |
| Tool chip to tool chip | 43.7 | 43.9 |
| Tool chip width, longest | 503.5 | 521.2 |
| Delegation card | 335.2 x 107.1 | 337.0 x 107.6 |
| Run line text | 11.0 high, x 279.3 | 11.1 high, x 279.0 |
| Footer text | 10.5 size | 10.5 size |
| Report button | 191.6 x 27.2 | 196.7 x 27.5 |
| Failure badge | 57.3 x 26.8 | 57.2 x 27.0 |
| Failure list | 321.6 x 69.4 | 322.1 x 70.0 |

Every text colour measured in both apps is the same.

## What still differs

- Mono text is Cascadia Mono; the old capture drew the machine's Hack, 7.00 px a letter. Boxes sized by mono text are 1 to 4% wider.
- Some lines break one word later, since egui does not round letter widths to whole pixels.
- The old app keeps 68 px free above the message box, where the figure of the Agent stands. The figure is not ported, so the thread ends 68 px lower.
- "Copy" on an approval is there; "TLDR" is not ported.
- Clock and "stopped reporting" values come from replaying a recording at another time of day. They are not differences.
