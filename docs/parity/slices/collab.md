# COLLAB slices

The cut of the `missing` COLLAB rows of `docs/parity/inventory.md` into end-to-end slices, one PR each, in port order.
Rows are COLLAB numbers unless prefixed. `APPD`, `APPA`, `APPC` and `WORKSPACE` rows named here describe the same
behavior from another file and are closed by the same slice. TypeScript paths are under `desktop/`, Rust paths under
`native/crates/`.

The engine (`desktop/dev.ts` and `desktop/collab/*`) already hosts and joins rooms, so most slices are a UI over an
existing route. Sizes: S under a day of an agent, M one PR with a few screens, L one PR with a new screen and a stream.

Every slice: fail closed (an unanswered or refused engine call never reads as success), a redacting `Debug` on
anything that holds a link, key or token, after stills in `lucid-dark` and `lucid-light`, narrow and wide.

## Order

| Slice | Title | Size | Depends on |
| --- | --- | --- | --- |
| CO-01 | Host a view-only Session Share over a relay | M | none |
| CO-02 | Share with a phone on your network: QR code, relay on this device | M | CO-01 |
| CO-03 | Let a guest drive the session | M | CO-01, the area split of `areas/chat` |
| CO-04 | Guest model and folder picks | S | CO-03 |
| CO-05 | Share dock: floating, pill, persisted shape | M | CO-01 |
| CO-06 | Join a shared session and watch it | L | CO-01 |
| CO-07 | Drive a joined session | S | CO-03, CO-06 |
| CO-08 | Guest features the engine already provides: prove them from the Rust host | M | CO-01 |
| CO-09 | Send a preview to the phone | M | CO-01 |
| CO-10 | Sign in for the gated LUCID relay | M | CO-01, a sign-in seam |
| CO-11 | Reconnect codes in Google Drive | M | CO-10 |
| CO-12 | Meetings panel: read | M | none |
| CO-13 | Meetings: pair and mark action items done | S | CO-12 |
| CO-14 | Remote agents: the hub list | M | none |
| CO-15 | Remote agents: tasks, approvals and the session screen | L | CO-14 |
| CO-16 | Remote Spokes admin panel | S | CO-14 |
| CO-17 | Stuck tool call: notice, Stop command, Restart agent | M | the area split of `areas/chat` |
| CO-18 | Direct peer-to-peer share (host) | L | CO-01, an ADR for a WebRTC crate |
| CO-19 | Direct peer-to-peer join | L | CO-06, CO-18 |

## Slices

### CO-01 Host a view-only Session Share over a relay

- User sees: the Remote agents rail entry opens Session Share: set a self-hosted or public relay, Start sharing, copy
  the phone and desktop links, watch the roster, Stop sharing.
- Rows: 072, 073, 075, 076, 077, 052, 053, 054, 055, 078 (view link only); APPD-098, 101, 111, 112, 117, 118, 120.
- TS: `renderer/app.ts:18013-18200` (`shareBodyHtml`), `:18386-18760` (`openSharePanel`),
  `renderer/share_dock.ts:136-235` (link classes), `collab/manager.ts:105-200`.
- Routes: `GET /api/collab/status`, `POST /api/collab/start`, `/stop`, `/relay` (`dev.ts:8180-8263`).
- Rust: `lucid-ui/src/areas/remote/{mod,share,view,links}.rs`, `lucid-api/src/remote.rs` (redacting `Debug`).
- Acceptance: `lucid-ui/tests/remote_share.rs`; on a real engine `lucid-app` `boot.rs`
  `real_engine_hosts_a_share_a_guest_joins` (start, a guest joins, the roster shows it, stop says goodbye to it).

### CO-02 Share with a phone on your network: QR code, relay on this device

- User sees: "Host the relay on this device" with a bind address picker (LAN and VPN first, loopback last), and a QR
  code of the phone link that a camera can scan.
- Rows: 031, 050, 117; APPD-096, 097, 099.
- TS: `renderer/app.ts:18090-18144` (`shareRelayServeHtml`), `:18490-18506`, `renderer/share_dock.ts:117-134`,
  `collab/qr.ts`, `collab/net_addrs.ts`.
- Routes: `GET /api/collab/relay/status`, `POST /api/collab/relay/serve` (`dev.ts:8302-8310`).
- Rust: `areas/remote/`, `lucid-relay-client/src/qr.rs` (already ported; add the dependency and paint the matrix).
- Acceptance: with a fake engine the toggle posts `{enabled, host, port}`, a managed refusal shows the org line, the
  QR modules equal `encode_qr(phone link)`, and a `wss` link is never drawn as a QR.

### CO-03 Let a guest drive the session

- User sees: a "Let a guest drive this session" checkbox, an edit link and a view link, and a guest's prompt running in
  the host's own conversation under the host's approvals, named in a toast; the guest can stop the turn.
- Rows: 078, 093, 095; APPD-094, 115.
- TS: `renderer/app.ts:18145-18211` (inbox poll, `runGuestPromptLocally`), `collab/host.ts:262-300`.
- Routes: `POST /api/collab/start` with `allowEdit`, `GET /api/collab/guest-inbox`, the chat send route.
- Rust: `areas/remote/inbox.rs`, a `ShellEvent` for a guest prompt, `areas/chat/` to send it.
- Acceptance: a queued inbox prompt is sent once through the composer's send path with its author; with no live edit
  share nothing is read; a guest image that fails the attachment check is dropped.

### CO-04 Guest model and folder picks

- User sees: an edit guest switching the model or folder changes the host's, with a toast naming the guest.
- Rows: 096, 097, 098; SETTINGS-527.
- TS: `renderer/app.ts:18212-18251` (`runGuestModelLocally`, `runGuestWorkspaceLocally`), `dev.ts:8244-8254`.
- Routes: `guest-inbox`, `/api/setConfig`, the workspace route.
- Rust: `areas/remote/inbox.rs`.
- Acceptance: an inbox model or folder pick drives the host's own switch path once; an unknown folder id does nothing.

### CO-05 Share dock: floating, pill, persisted shape

- User sees: a rail Share button with a live dot; Session Share as a movable, resizable dock that minimizes to a status
  bar pill and remembers its shape and collapsed sections.
- Rows: 043, 044, 045, 047, 048, 049, 051, 056, 057, 058; APPA-051; APPD-048, 090, 091, 092, 100, 102, 103, 104, 121.
- TS: `renderer/share_dock.ts:1-103`, `renderer/share_dock_dom.ts`, `renderer/app.ts:18386-18500`.
- Routes: as CO-01.
- Rust: `areas/remote/dock.rs`; the shell needs a second floating slot (Ask Lucid holds the only one).
- Acceptance: kittest drags, resizes, minimizes and restores; the shape survives a new area with the same prefs; Escape
  closes only the focused dock.

### CO-06 Join a shared session and watch it

- User sees: "Join someone else's session", paste an invite, watch the transcript stream with thinking and tool chips,
  leave; the host ending it says so.
- Rows: 046, 109, 110, 111, 112, 272, 279; APPD-105, 122 to 127, 130 to 134, 136.
- TS: `renderer/app.ts:18763-18955` (`openJoinPanel`), `renderer/bridge.ts:2140-2180`, `collab/guest.ts`,
  `dev.ts:8314-8380`.
- Routes: `POST /api/collab/join` (NDJSON, `StreamCall::Lines`), `POST /api/collab/leave`.
- Rust: `areas/remote/join.rs`, `lucid-api` `CollabGuestFrame` (already typed).
- Acceptance: a fake stream renders each frame kind; bye, error and a dropped stream each end with their own line;
  dropping the panel posts leave.

### CO-07 Drive a joined session

- User sees: an edit guest typing a prompt, stopping the turn and picking a model or folder of the host.
- Rows: APPD-128, 129, 135 (the relay path of COLLAB-128, 129, 130).
- TS: `renderer/app.ts:18871-18955`.
- Routes: `guest-prompt`, `guest-abort`, `guest-model`, `guest-workspace`.
- Rust: `areas/remote/join.rs`.
- Acceptance: a refusal shows "You're watching read-only."; each action posts its body once.

### CO-08 Guest features the engine already provides

No UI to build: the engine does these as soon as a room is up. The slice adds a scripted guest test against a real
engine hosted by the Rust app and cites it.

- Rows: 034, 074, 091, 092, 099, 100, 101, 102, 103, 104, 107, 108, 274, 275, 276, 277, 278, 206, 208, 209.
- TS: `collab/host.ts`, `collab/turn_journal.ts`, `collab/lane_event_adapter.ts`, `dev.ts:980-1030, 2340-2346`.
- Rust: an ignored real-engine test beside CO-01's.
- Acceptance: a guest sees the host's turn live, replays it after a reconnect, and drives a lane only on an edit share.
  Lane fan-out rows need CO-03's edit share.

### CO-09 Send a preview to the phone

- User sees: "Send to phone" on the Preview toolbar and automatic snapshots while a share is live.
- Rows: 032, 041, 042; APPC-106, 108, 113; WORKSPACE-139.
- TS: `renderer/app.ts:13090-13194`, `collab/preview_snapshot.ts`.
- Routes: `POST /api/collab/preview`.
- Rust: `areas/preview/`, `lucid-relay-client/src/preview_snapshot.rs` (ported).
- Acceptance: each refusal toast of APPC-108; the image is at most 1280 px on its long edge; the caption is the base name.

### CO-10 Sign in for the gated LUCID relay

- User sees: "Use the LUCID relay", sign in with Google, then start; sign out.
- Rows: 175, 176; APPD-109, 110, 119.
- TS: `renderer/app.ts:18015-18021, 18172-18192, 18615-18639`, `collab/relay_token_cache.ts`.
- Routes: `POST /api/collab/token`, `/relay`.
- Rust: `areas/remote/`, a sign-in seam in the shell (the store sign-in is not ported).
- Acceptance: signed out there is no Start; the token is cleared when sharing ends; an engine refusal blocks.

### CO-11 Reconnect codes in Google Drive

- Rows: 181, 182, 183, 184, 185, 186, 187, 188, 189, 190; APPD-093, 106, 107, 108, 116.
- TS: `renderer/app.ts:18343-18385, 18581-18614`, `collab/drive_file.ts`, `collab/drive_relay_codes.ts`.
- Rust: `areas/remote/reconnect.rs`, `lucid-relay-client` `drive_file.rs`, `drive_relay_codes.rs` (ported).
- Acceptance: save, share and read a codes file against a fake Drive; the PIN and codes never reach a log or `Debug`.

### CO-12 Meetings panel: read

- User sees: a Meetings rail button, the list with search, and a meeting's summary, decisions and action items.
- Rows: 221, 222, 223, 224, 225, 226, 228, 230, 231, 232, 233, 234, 235, 236, 238, 239, 240, 241, 242, 284.
- TS: `renderer/app.ts:10741` (`openMeetings`), `renderer/meetings_panel.ts`, `meetings_hub.ts`.
- Routes: `GET /api/meetings`, `/api/meetings/detail` (`dev.ts:6143-6151`).
- Rust: `lucid-ui/src/meetings.rs` (the pure half, ported), `areas/remote/meetings.rs` (mount it).
- Acceptance: each honest state of `meetings.rs` renders; meeting text is painted as plain text.

### CO-13 Meetings: pair and mark action items done

- Rows: 227, 229, 237, 243, 244, 285; APPD-154, 156.
- Routes: `POST /api/meetings/pair`, `/api/meetings/todo` (`dev.ts:6152-6170`).
- Rust: `areas/remote/meetings.rs`.
- Acceptance: six digits pair once; a refused code shows the reason; the token stays with the engine.

### CO-14 Remote agents: the hub list

- User sees: a Remote agents button with a badge, the grouped spoke list, alerts and refresh.
- Rows: 245, 246, 247, 250, 251, 252, 253, 254, 255, 256, 257, 258, 259, 260, 287, 288, 289, 290, 294, 295.
- TS: `renderer/remote_spokes_view.ts`, `renderer/remote_spokes_model.ts`, `remote_spokes.ts`.
- Routes: `/api/remote-spokes*` (`dev.ts:3125`).
- Rust: `areas/remote/spokes.rs`.
- Acceptance: fixtures of each hub state give the same words as `remote_spokes_model.test.ts`.

### CO-15 Remote agents: tasks, approvals and the session screen

- Rows: 062, 063, 064, 065, 066, 067, 068, 069, 070, 071, 261, 262, 264, 265, 267, 291, 292, 293, 296.
- TS: `renderer/remote_spokes_view.ts`, `remote_spokes.ts`, `renderer/spoke_prefs.ts`, `renderer/spoke_repo.ts`.
- Rust: `areas/remote/spoke_detail.rs`.
- Acceptance: a parked action is approved only with the digest the list showed; destructive buttons arm, then confirm;
  quarantined journal entries are not drawn.

### CO-16 Remote Spokes admin panel

- Rows: 059, 060, 061, 248, 249.
- TS: `renderer/remote_spokes_view.ts:83-140`, `remote_spokes.ts:108`.
- Rust: `areas/remote/spokes.rs`, `AreaCtx::open_external`.
- Acceptance: the launcher opens the hub's admin URL; each failure has its toast; the bootstrap secret is never logged.

### CO-17 Stuck tool call: notice, Stop command, Restart agent

- Rows: 036, 037, 215, 216, 217, 218, 219, 220.
- TS: `renderer/app.ts:2840-2950`, the engine's liveness sampler.
- Rust: `areas/chat/`, `areas/fleet/`. The fleet and chat owners should take this one.
- Acceptance: a `likely stuck` progress view shows the row and its two buttons; neither stops a call by itself.

### CO-18 Direct peer-to-peer share (host)

- Rows: 118, 119, 120, 121, 122, 123, 124, 131, 133, 134; APPD-095, 113.
- TS: `renderer/collab_p2p.ts`, `collab/webrtc_transport.ts`, `collab/webrtc_session.ts`, `collab/webrtc_coordinator.ts`.
- Rust: needs a WebRTC stack. The TURN credential field is a secret.
- Acceptance: relay first, upgrade to a data channel, fall back on drop, against the TypeScript guest.

### CO-19 Direct peer-to-peer join

- Rows: 125, 126, 127, 128, 129, 130.
- TS: `renderer/collab_p2p.ts:150-208`, `dev.ts:8284-8290` (`authorize-connect`).
- Acceptance: a managed refusal of the invite's relay blocks before any connection.

## Rows that are not a native slice

These need an owner decision; no status was changed.

- Phone web app, `tools/remote-pwa/` with `collab/pwa_view.ts`: a web page a phone opens from the invite link. The
  Electron app does not draw it and the Rust app does not replace it. Rows 001 to 030, 033, 038, 039, 040, 114,
  177, 178, 179, 180, 280, 281, 282, 283.
- Browser self-test hooks (`window.__lucid*SelfTest`), diagnostics of the renderer's WebRTC: 135, 136, 137.
  Proposal: retire them with an ADR.
- Store and entitlement calls, better ported with the store (`areas/skills_plugins`): 268, 269, 270.
- Relay server rows (139 onward, `partial`): `lucid-relay` already serves them; what they lack is evidence, not UI.
