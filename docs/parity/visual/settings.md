# Settings, old and new

Both apps drawn over the same recorded engine answers, in LUCID dark and light, at 1440 x 900 and 940 x 600. In every picture the old app is on the left and the Rust app on the right.

| Pictures | Show |
| --- | --- |
| `sheets/settings-frame-providers-workspace-*.webp` | the window with the Overview, Providers, Workspace |
| `sheets/settings-cards-*.webp` | one card of every section: Overview, Workspace, Providers, Quick connect, Semantic search, Credential vault, Voice, Theme, Developer |
| `sheets/settings-states-*.webp` | an open provider with accounts, a saved and a new local provider, the token field of a server, Personalization without a store, unlocked, asked to switch, and with the CUI store |
| `sheets/settings-panel-*.webp` | the side panel with the Overview, Workspace and Theme |

## Measured

Pixels at 1440 x 900 with the app's default text zoom of 1.08, read from the edges in the pictures.

| Part | Old | Before | Now |
| --- | --- | --- | --- |
| Window, top edge | 61 | 65 | 62 |
| Window, left and right edge | 126, 1314 | 126, 1314 | 126, 1314 |
| Rule beside the categories | 377 | 395 | 377 |
| Category to category | 33.5 | 41 | 33.5 |
| Overview tile, height | 66 | 69 | 66 |
| Overview tile to tile, across | 290 | 287 | 290 |
| Overview tile to tile, down | 79 | 82 | 79 |
| Field to field in Workspace | 68 | | 68 |
| Closed card, height | 49 | | 49 |
| Card to card | 14 | | 14 |
| Provider row, height | 45 | | 45 |
| Provider row to row | 57 | | 57 |
| Open Workspace card, height | 379 | | 382 |
| Side panel, left edge | 835 | | 836 |

## What still differs

- The line in the accent color under an open card's header in the old pictures is the focus ring left by the click that opened it. It is not there at rest.
- Toasts in the old pictures come from the steps that led to the state.
- The old browser hides its scrollbars in a capture. The Rust app shows its own, so a card that scrolls is 8 px narrower in the picture.
- Mono text is Cascadia Mono; the old capture drew another font of the machine.
- Some lines break one word later, and a hyphenated word is not split.
- Labels never wrap. The old app folds "Subagents may pick their model" into three lines.
- The plan links use the app's link color. The old app shows them in the browser's blue.
- Questions such as "Switch to CUI?" and "Remove this secret?" stand in the card. The old app asks them in a toast.
- The credential vault is read when its card is opened, so a closed card does not show the number of secrets.

Not there yet: "Take the tour", the guide links in the provider cards, a provider's plan report, the preview of a season's backdrop, choosing a chat background, restarting from the card of the local providers, and unlocking with the device.
