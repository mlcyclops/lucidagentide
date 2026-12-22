# Fleet area port plan

## Purpose

Port the Electron Fleet area (grid dock of agent lanes, boards, lane transcript, review panel, agents rail) to egui under `areas/fleet/`. TypeScript under `desktop/` is the read-only spec. Quirks are kept and marked `// PORT-QUIRK:`.

## Source files read

- `docs/parity/inventory.md` (origin/parity/inventory), section FLEET (798 rows); APPA..APPD rows citing fleet files: APPB-146, APPB-149, APPD-322, APPD-325, APPD-341 (cross-checked, owned by their sections).
- `docs/parity/plan.md` (origin/docs/rust-port-plan), area table: fleet owns `fleet_*` (not `fleet_orbit`), `lane_*`, `agents_*`, `agent_*`, `review_*`, `mini_*`.
- `desktop/renderer/fleet_grid.ts`, `fleet_boards_view.ts`, `fleet_dock_model.ts`, `lane_groups.ts`, `lane_view_model.ts`, `lane_view.ts`, `lane_layout.ts`, `lane_review_panel.ts`, `agents_rail.ts`, `bridge.ts`; `desktop/dev.ts` (fleet routes).

## PR chain

Each PR stays under about 1,500 added Rust lines (plan density: about 10,700 TS lines over 562 taken rows, so roughly 80 rows per PR); most used screens first. Rows are assigned by the first fleet-family file they cite, then by what the row does.

### PR1 (this stack: models PR and grid read-side PR)

12 rows: FLEET-001, FLEET-017..FLEET-020, FLEET-036..FLEET-037, FLEET-044, FLEET-060, FLEET-676, FLEET-681, FLEET-683

### PR2: lane transcript, streaming and liveness (lane_view, lane_transcript, lane_thread, lane_runtime, lane_holder, progress strip)

64 rows: FLEET-069..FLEET-071, FLEET-080, FLEET-083, FLEET-085..FLEET-087, FLEET-103, FLEET-112, FLEET-651..FLEET-655, FLEET-677..FLEET-679, FLEET-709..FLEET-737, FLEET-740, FLEET-742..FLEET-752, FLEET-754, FLEET-874, FLEET-877, FLEET-883..FLEET-884

### PR3: card actions and header menu (approve/deny, auto, stop, retry, respawn, model select, queue strip, staging/push, attachments, card chips, remote cards, prompt bar per tools/prompt_bars.json fleet-lane)

66 rows: FLEET-015..FLEET-016, FLEET-021..FLEET-022, FLEET-024..FLEET-027, FLEET-033, FLEET-046, FLEET-053, FLEET-057..FLEET-059, FLEET-061..FLEET-067, FLEET-072..FLEET-079, FLEET-081..FLEET-082, FLEET-084, FLEET-088..FLEET-102, FLEET-104, FLEET-110, FLEET-163, FLEET-682, FLEET-686, FLEET-738, FLEET-741, FLEET-753, FLEET-862, FLEET-865..FLEET-873, FLEET-876

### PR4: spawn form (new agent form, clone URL, token, own worktree, headroom refusal)

22 rows: FLEET-002, FLEET-023, FLEET-105..FLEET-109, FLEET-111, FLEET-345, FLEET-656..FLEET-664, FLEET-879..FLEET-882

### PR5: dock chrome, boards writes, groups UI, layout geometry (minimize/pill/genie/Esc, boards handle, prune, lane_layout, fleet_boards, fleet_goal)

84 rows: FLEET-003..FLEET-014, FLEET-028..FLEET-032, FLEET-034..FLEET-035, FLEET-038..FLEET-043, FLEET-045, FLEET-047..FLEET-052, FLEET-054..FLEET-056, FLEET-403..FLEET-421, FLEET-680, FLEET-684..FLEET-685, FLEET-755..FLEET-772, FLEET-856..FLEET-861, FLEET-864, FLEET-875, FLEET-878

### PR6: lane review panel (lane_review_panel, lane_review_model, lane_review)

36 rows: FLEET-068, FLEET-665, FLEET-668..FLEET-672, FLEET-773..FLEET-800, FLEET-863

### PR7: agents rail and store (agents_rail, agents_store)

65 rows: FLEET-293..FLEET-341, FLEET-502, FLEET-506, FLEET-509, FLEET-512..FLEET-513, FLEET-570..FLEET-580

### PR8: agent activate, spinup, takeover, folder

52 rows: FLEET-471..FLEET-500, FLEET-631..FLEET-639, FLEET-739, FLEET-912..FLEET-923

### PR9: agent builder, buddy, schedule, flow

98 rows: FLEET-422..FLEET-459, FLEET-461, FLEET-469, FLEET-501, FLEET-503..FLEET-505, FLEET-507..FLEET-508, FLEET-510..FLEET-511, FLEET-514..FLEET-515, FLEET-517..FLEET-520, FLEET-525..FLEET-539, FLEET-541..FLEET-569

### PR10: scheduled jobs that fire lanes (job_scheduler, scheduled_jobs, job_wake, job_os_task, job_arm_key, cron)

50 rows: FLEET-581..FLEET-612, FLEET-937..FLEET-939, FLEET-941..FLEET-955

### PR11: shots, preview chip, automations on the Goal panel, remaining

13 rows: FLEET-540, FLEET-613..FLEET-617, FLEET-619..FLEET-620, FLEET-801..FLEET-804, FLEET-940

## Not taken (owner area)

- Orbit (rows citing fleet_orbit, orbit_*, spoke_*, orbit_remote, remote_spokes_view), 211 rows: FLEET-113..FLEET-162, FLEET-164..FLEET-292, FLEET-704..FLEET-708, FLEET-885..FLEET-911
- Jobs (jobs_view only; plan gives jobs `jobs_*`), 16 rows: FLEET-687..FLEET-702
- Settings (settings cards in app.ts), 3 rows: FLEET-460, FLEET-462..FLEET-463
- Shell (setup card and readiness in app.ts), 4 rows: FLEET-521..FLEET-524
- Chat (composer in app.ts), 1 rows: FLEET-516
- Providers (role_icons), 1 rows: FLEET-703

## Counts

- Total FLEET rows: 798
- Taken: 562
- In PR1: 12
- Left for PR2..PR11: 550
- Not taken (other owners): 236

## Port notes

- Wire shapes: read `/api/fleet/status` and `/api/fleet/boards` from `desktop/dev.ts` route handlers and the `bridge.ts` fleet calls before changing the parsing in `areas/fleet/wire.rs` (serde_json `Value`); keep field names verbatim.
- `GET /api/fleet/status` returns `{ ok: true, data: { ...fleet.status(), restoring?: true } }` (`desktop/dev.ts:7427`); `restoring` is set until lanes are back; lanes carry `LaneView.repo` (`desktop/dev.ts:5975`).
- `GET /api/fleet/boards` returns `{ ok: true, data: fleetBoards.read() }` (`desktop/dev.ts:7656`); writes are POST `/api/fleet/boards/create|rename|remove|move` (`desktop/dev.ts:7657-7669`, PR4).
- Status poll: header shows "fleet offline" when the status read fails (FLEET-017); boards reload at most every 10 s (FLEET-044), gone agents pruned at most once a minute (FLEET-045).
- Headroom: refuse a new agent only after CPU or memory held at 90%+ for 30 s (FLEET-345); header HUD shows the held-time chip (FLEET-018).
- Board name rules: empty refused, 40 chars max, new board takes lowest free "Board N" (FLEET-684, FLEET-685). "Everything" is a virtual board (FLEET-681).
- Quirks to keep: any TS behavior that looks wrong (stale optimistic staged chip until next poll FLEET-741, busy decided from the lane's own status word FLEET-739) is ported as is with `// PORT-QUIRK:`.
- Take over, "Move it now" (`stopMainTurn`): POST `/api/chat/cancel` (it ends a goal loop too), then GET `/api/session/busy` until Main is idle (40 reads, 250 ms apart), then POST `/api/workspace`. A failed cancel or a Main that stays busy moves nothing and shows FLEET-492. Handing Main's session to a lane is not ported yet.
- Change folder: a form whose change still runs is kept until the answer landed, also when another form opens, its tile goes away or the rail shows metrics. A result that lands off screen updates the Agent and shows as a toast.
- localStorage keys `lucid.fleetDock.v1` and `lucid.fleetLayout.v1` (FLEET-003) map to the shell's persisted UI state.

## PR1 as built (grid read side)

Code: `areas/fleet/{mod,view,wire,headroom,status}.rs`.

PORT-QUIRKs kept:

- `headroom.rs`: `sustainMs` 0 paints every known meter red (over means held >= `sustainMs`).
- `view.rs`: a first poll that fails shows only "fleet offline" in the header, with no cards and no empty text (`refresh()` returns before `paintEmpty`). A later failed poll keeps the last cards, as in TS.

Deliberate differences:

- `wire.rs` parses with serde_json, which rejects a lone surrogate escape (JSON.parse keeps it), so such a reply reads as offline.
- One status poll in flight at a time (TS overlaps polls and orders them by ask time, P-FLEET.DRAIN1).
- Board tab row always open with no handle; board options and "+ Board" omitted; a tab click filters locally only (no storage).
- Displayed status shown as a label under the lane name; TS shows it only through LED, border and tooltip.
- Approval text and Allow/Session/Deny on two lines; buttons disabled with tooltip "Arrives in the next fleet PR". "Next that needs you (N)" disabled.
- Prompt slot: disabled single-line field and disabled send (glyph », the test font lacks U+27A4); the chat unit's composer replaces it later.
- Not drawn yet: recovery bar, progress strip and ring, model select, header card buttons, usage/health/quiet chips, remote lanes, group chips, pill.

Snapshots: FLEET-001 populated, FLEET-017 offline, FLEET-019 empty (dark and light, wide 1320x860 and narrow 940x600), FLEET-020 board empty (dark, wide).
