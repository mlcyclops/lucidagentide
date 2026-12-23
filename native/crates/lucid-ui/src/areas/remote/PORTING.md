# remote porting notes

The slice cut for the whole area is `docs/parity/slices/collab.md`.

## Session Share, host (CO-01)

| TypeScript | Rust |
|---|---|
| `app.ts` `shareBodyHtml`, `relaySourceTag` | `view.rs` |
| `app.ts` `openSharePanel` (draw, start, stop, relay save, roster poll) | `share.rs` |
| `share_dock.ts` `classifyInviteLink` | `links.rs` |
| `manager.ts`, `dev.ts` `/api/collab/*` | the engine, unchanged |

Differences from the Electron app:

- A screen in the Remote agents area, not a floating dock (CO-05).
- View-only: `allowEdit` is always false until the guest inbox is ported (CO-03).
- Stop shows the share as stopped only after the engine confirmed it. The Electron app paints idle first and can
  show "not sharing" for a room that is still open.
- A gated relay offers no Start: signing in is not ported (CO-10). The LUCID relay button is left out with it.
- The invite cautions leave out the "sign in above" sentences.
- "Change relay" has a "Keep current relay" button; the Electron dock was closed instead.
- While live, the status is read every 2.5 s only while the screen is shown.
