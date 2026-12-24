# Fleet, old and new

Both apps drawn over the same recorded engine answers at 1440 x 900. In every picture the old app is on the left, the Rust app before this work in the middle and the Rust app now on the right.

| Picture | Shows |
| --- | --- |
| `sheets/fleet-three-lanes-dark-1440.webp`, `-light-` | three agents: one finished, one that waits for an answer, one at work |
| `sheets/fleet-open-lane-dark-1440.webp` | one agent with its conversation |
| `sheets/fleet-approval-light-1440.webp` | the question of an agent, with Allow, Session and Deny |
| `sheets/fleet-staged-dark-1440.webp` | prompts staged behind a running turn |
| `sheets/fleet-new-agent-dark-1440.webp` | the New agent form with "Clone from a URL" open |

## Measured

CSS pixels in LUCID dark, width x height.

| Part | Old | Before | Now |
| --- | --- | --- | --- |
| Model select in a card | 123 x 26 | 204 x 20 | 125 x 26 |
| Boards button in a card | 26 x 26 | 53 x 22 | 26 x 26 |
| Stop and Send in a card | 26 x 26 | 28 x 28 | 26 x 26 |
| Allow | 65 x 24 | 49 x 22 | 65 x 24 |
| Deny | 63 x 24 | 60 x 22 | 63 x 24 |
| "Next that needs you" | 146 x 24 | 158 x 24 | 146 x 24 |
| More | 61 x 24 | 28 x 28 | 61 x 24 |
| Spawn | 73 x 24 | 57 x 24 | 74 x 24 |
| Folder field of the form | 636 x 30 | 340 x 34 | 624 x 30 |
| Model select of the form | 718 x 28 | 340 x 20 | 707 x 28 |

The buttons of the head stand within 2 px of their old places. Those of a card are up to 33 px further left or right where the old card also has the arrow button that the Rust app does not have.

## What still differs

- The two fields of the form are 11 px narrower because the Rust app shows its scrollbar. The old browser hides its own in a capture.
- The old form is scrolled down in the picture, by the steps that filled it in.
- The recorded answers hold no transcript for a turn that had not ended, so those cards say "Working on a turn" on the right. `docs/parity/evidence/FLEET-711-after-*.png` show a running turn.
- Mono text is Cascadia Mono; the old capture drew another font of the machine.
- The cursor behind running text does not blink.
- The head of a collapsed card shows its status only as the color of its light; the word is its accessible name.

## Not there yet

| What | In the old code |
| --- | --- |
| the arrow that moves a card into the conversation | `desktop/renderer/fleet_grid.ts` `data-fleet-promote` |
| "+" and the microphone in a card's prompt bar | `desktop/renderer/fleet_grid.ts` `.fleet-plus`, `.fleet-mic` |
| the Agent's figure on the message box | `desktop/renderer/styles.css` `.abd` |
| the strip that names the repo under a card's head | `desktop/renderer/styles.css` `.fleet-repo-strip` |

The Agents popouts, the schedule form, the Agent Builder, the preview strip and the figure over a starting agent still have their earlier look.
