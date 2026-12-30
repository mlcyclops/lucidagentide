<!-- Copyright (c) 2026 TechLead 187 LLC -->
<!-- SPDX-License-Identifier: BUSL-1.1 -->

# Kept areas: the engine routes their pages call

ADR-R010 keeps these areas with today's code. A route without a Rust owner is served by the old engine, so every
route below is one that, while its owner is `typescript`, needs that engine running when the page calls it.

Group, step and owner are those of [`engine-owners.json`](engine-owners.json). The routes were read from
`desktop/renderer/` (`bridge.ts` calls, `fetch` and URL strings of the area's modules, `trainer.html` and the parts
of `app.ts` that wire each view). None of these views opens a WebSocket or an `EventSource`.

"Only these pages" are routes no other part of the renderer calls. "Also called elsewhere" are routes other views
call too, which are ported with those views.

| Area | Group, step | Owner | Only these pages | Also called elsewhere |
| --- | --- | --- | --- | --- |
| Agent Worlds and Visualize | `voice`, 1 | rust | none | `/api/transcribe`, `/api/tts/speak`, `/api/voices` |
| Agent Worlds and Visualize | `center`, 4 | typescript | `/api/agent-talk`, `/api/viz/artifact`, `/api/viz/artifact/discard`, `/api/viz/artifact/frame`, `/api/worlds` | `/api/chat/permission`, `/api/fleet/answer`, `/api/fleet/auto`, `/api/fleet/cancel`, `/api/fleet/drain`, `/api/fleet/prompt`, `/api/fleet/queue`, `/api/fleet/queue/move`, `/api/fleet/queue/peek`, `/api/fleet/queue/remove`, `/api/fleet/queue/take`, `/api/fleet/status`, `/api/fleet/stop`, `/api/fleet/transcript`, `/api/fleet/watch`, `/api/interject`, `/api/subagents`, `/api/workspace`, `/api/worlds/export`, `/api/worlds/import` |
| Knowledge World | `voice`, 1 | rust | none | `/api/tts/speak`, `/api/voices` |
| Knowledge World | `assist`, 2 | typescript | none | `/api/explain` |
| Knowledge World | `knowledge`, 2 | typescript | `/api/kgw/asset`, `/api/kgw/assets`, `/api/kgw/chat-file`, `/api/kgw/draft`, `/api/kgw/draft/commit`, `/api/kgw/draft/refine`, `/api/kgw/groom`, `/api/kgw/groom/active`, `/api/kgw/groom/cancel`, `/api/kgw/groom/commit`, `/api/kgw/groom/result`, `/api/kgw/groom/status`, `/api/kgw/music`, `/api/kgw/system`, `/api/kgw/targets` | `/api/kb/create`, `/api/kb/graph`, `/api/kb/ingest-batch`, `/api/kb/ingest-batch/cancel`, `/api/kb/ingest-batch/status`, `/api/kb/list` |
| Knowledge World | `center`, 4 | typescript | `/api/worlds` | `/api/attachments`, `/api/chat/permission`, `/api/fleet/answer`, `/api/fleet/prompt`, `/api/fleet/spawn`, `/api/fleet/status`, `/api/fleet/stop`, `/api/fs/list`, `/api/workspace` |
| Games (arcade, Trivia Wire) | `personal`, 2 | typescript | none | `/api/personal` |
| Games (arcade, Trivia Wire) | `extras`, 5 | typescript | `/api/arcade/games`, `/api/intel-news`, `/api/trivia/reseed` | none |
| Trainer | `extras`, 5 | typescript | `/api/trainer`, `/api/trainer/answer`, `/api/trainer/games`, `/api/trainer/role` | none |
| Creator Studio and Design | `voice`, 1 | rust | none | `/api/voices` |
| Creator Studio and Design | `creator`, 2 | typescript | `/api/creator/align`, `/api/creator/artifact`, `/api/creator/artifacts`, `/api/creator/avatar/job`, `/api/creator/avatar/render`, `/api/creator/avatar/templates`, `/api/creator/cad/artifact`, `/api/creator/cad/inspect`, `/api/creator/cad/model`, `/api/creator/design/export`, `/api/creator/design/ops`, `/api/creator/design/ops/ack`, `/api/creator/design/state`, `/api/creator/drift/call`, `/api/creator/drift/library`, `/api/creator/drift/status`, `/api/creator/editor/open`, `/api/creator/editor/save`, `/api/creator/endpoint`, `/api/creator/endpoint/import-mailbox`, `/api/creator/gif`, `/api/creator/hyperframes/render`, `/api/creator/image`, `/api/creator/jobs`, `/api/creator/library`, `/api/creator/mixer/render`, `/api/creator/mixer/tracks`, `/api/creator/models`, `/api/creator/openfilm/job`, `/api/creator/openfilm/look`, `/api/creator/openfilm/render`, `/api/creator/probe`, `/api/creator/registry`, `/api/creator/render`, `/api/creator/resources`, `/api/creator/sheet`, `/api/creator/track`, `/api/creator/vision/*`, `/api/creator/vision/job` | none |
| Creator Studio and Design | `center`, 4 | typescript | none | `/api/preview/image` |
| Provider guides | `bundled`, 0 | rust | `/api/guides` | none |

## Not in the table

- The files a page is made of (`/`, `/**`, `/app.js`, `/chunk-*.js`, `/design_worker.js`, group `page`) come from the
  old engine too.
- The `voice` routes in the table above are lent: the group is Rust's and the old engine still answers them, so a page
  that calls one needs that engine running.
- Visualize and the Knowledge World also act through the main window: a message to Main goes through the composer,
  and a preview, the Fleet grid, the store or Settings opens there. A page in a web view needs the Rust app to do these.
- A guide or an arcade game is shown in the preview panel of the main window.
- The `creator` group also holds routes no page calls: the agent tools' routes, `/api/design` and
  `/api/figma/import`. The last two serve rows that stay `missing`.
- `/api/kb/*` and `/api/kgw/*` share the group `knowledge`; `/api/worlds*`, `/api/viz/artifact*` and `/api/agent-talk`
  sit in `center`. Routes only these pages call need a group of their own before either group changes owner.

## What still has to be shown

No row of these areas has been opened from the Rust app yet. A trial per system measures whether the old engine can
start on demand and stop after the last page closes, whether closing a page gives the memory back, and whether each
page is fast enough (ADR-R010 conditions a, b and d).
