# remote porting notes

The slice cut for the whole area is `docs/parity/slices/collab.md`.

## Session Share, host (CO-01, CO-03, CO-04, CO-05)

| TypeScript | Rust |
|---|---|
| `share_dock.ts` geometry and state, `app.ts` `wireDockDrag`, `wireDockResize`, pill | `dock.rs`, over `shell/places.rs` |
| `app.ts` `shareBodyHtml`, `relaySourceTag`, `renderPeople` | `view.rs` |
| `app.ts` `openSharePanel` (draw, start, stop, relay save, roster poll) | `share.rs`, `mod.rs` |
| `swr_cache.ts` `cachedShareSnapshot`, `share_dock.ts` `redactShareSnapshot` | `share.rs` `show_cached`, `keep_snapshot` |
| `share_dock.ts` `classifyInviteLink` | `links.rs` |
| `app.ts` `startCollabHostPoll`, `runGuestModelLocally`, `runGuestWorkspaceLocally` | `inbox.rs` |
| `app.ts` `runGuestPromptLocally` | `../chat/parts/guest.rs` |
| `app.ts` `refreshShareDot` | `shell/rail.rs` `live_dot`, over `is_live` |
| `manager.ts`, `dev.ts` `/api/collab/*` | the engine, unchanged |

Differences from the Electron app:

- Whether guests may drive is what the engine says of the live share, not what was ticked.
- Stop shows the share as stopped only after the engine confirmed it, and stays in view under the links.
- What was read from the guest inbox before a stop is dropped, and so are guest prompts that still wait when the share ends.
- A guest's prompt leaves the message box, its files and the staged prompts alone. One that comes while a turn runs waits in a row over the message box, with "Drop".
- "Priya switched the model" and "... the folder" come after the engine confirmed it.
- The first paint keeps only the relay's name, and offers no Start before the engine answered. For a guest who may
  drive it also waits for the full auto setting (`../providers/PORTING.md`, "Full auto").
- With the dock closed nothing is asked, unless guests may drive. An idle dock reads once, and again when the window comes to the front.
- An action without an answer says so after 30 s; a late answer still counts.
- Esc closes Session Share only while it was the last thing pressed. An open participants list closes first.
- The live dots stand still, so a still window is not redrawn.
- A gated relay offers no Start: signing in is not ported (CO-10). The LUCID relay button is left out with it.
- "Prefer a direct connection" and its servers are left out until there is a direct connection (CO-18), and so is "Reconnect (Google Drive)" (CO-11).
- "Change relay" has a "Keep current relay" button.

## Relay on this device and QR code (CO-02)

| TypeScript | Rust |
|---|---|
| `app.ts` `shareRelayServeHtml`, the `#shareServeToggle` change handler | `host.rs` |
| `share_dock.ts` `orderBindAddresses` | `host.rs` `ordered` |
| `collab/qr.ts` `qrSvg` | `view.rs` `qr`, over `lucid_relay_client::qr::encode_qr` |

A port outside 1 to 65535 is refused with a message.

## Joining a session (CO-06, CO-07)

| TypeScript | Rust |
|---|---|
| `app.ts` `openJoinPanel`: frames, prompt, leave | `join.rs` |
| `connectHtml`, `liveHtml` | `join_view.rs` |
| `collab/guest.ts`, `/api/collab/join`, `/leave`, `/guest-prompt`, `/guest-abort` | the engine, unchanged |

Differences from the Electron app:

- After a reconnect the missed turns are added to the transcript instead of replacing it.
- A note about trouble goes when the session comes back, and does not hide Leave.
- An edit guest has a Stop button while the host's agent works.
- The footer names the context fill the host reports.
- A guest cannot pick a model or folder of the host here: the engine does not hand the offered lists to the desktop.
- Prompts typed on the host's side while you watch are not shown: the engine does not hand them to the desktop either.

## To phone (CO-09)

| TypeScript | Rust |
|---|---|
| `app.ts` `sendPreviewToPhone`, `captureWithoutOverlays`, `downscaleDataUrl` | `phone.rs` |
| `collab/preview_snapshot.ts` | `lucid_relay_client::preview_snapshot` |

The picture is cut out of the window's own, with toasts and docks left out. Pages in a system web view are not in that
picture; the Preview offers `phone::showing` only for what it draws itself. Sending on its own when an agent opens a
page (`phoneAutoSend`) waits for the agent's preview lane.
- A port outside 1 to 65535 is refused with a message.
- The QR code sits under the phone link, not at the foot of the invite.
- A relay refused by hosting policy shows the reason and "Enter a relay your organization approves.". The old app may
  instead say "Pick an approved relay" beside "Use the LUCID relay"; this app offers no hosted relay (no sign-in), so
  it does not ask `/api/collab/authorize-host`.
