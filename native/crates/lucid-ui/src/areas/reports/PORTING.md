# Engineering Reports

`openReportsPanel`, `openReportEntry`, `pushReportToKg` and `enhanceReportBody` of `desktop/renderer/app.ts`.
The engine routes are unchanged.

| Old | Here |
| --- | --- |
| `.reports-modal` | `panel.rs` (generator), `list.rs` (saved reports) |
| `.aar-viewer` | `viewer.rs`, floated as the area's dialog, so the chat footer opens it without the panel |
| report body changes | `body.rs`, parsed once per report |
| reply shapes | `wire.rs` |

UI preference: `lucid.reportRepoSort`.

## Not drawn

- Audio provider, voice picker, cost note, the player and MP3 download after Generate, "Listen" and
  Ctrl/Cmd+Space: the Rust app has no audio playback yet (`lucid-audio` is empty).
- "Print": there is no print surface in egui.

## Differs

- Change graph and schema map: the Mermaid source with "Copy Mermaid (draw.io)", not the drawn SVG.
- "Push to which graph?" is a row in place, not a popover.
- The NotebookLM link stands after the sentence, not inside it.
- A failed load says so and offers a retry; the list never reads as empty then.
- Archive, restore and delete report what the engine answered.
- Stricter than the original in how repository links are shown (`wire.rs`, `tests/reports.rs`).
- The preview of the last generated brief stays when the panel is closed and opened again.
