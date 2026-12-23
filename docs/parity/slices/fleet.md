# FLEET slices

Cut of the 711 FLEET rows that read `missing` on staging at d19c26192. Each slice is one PR a user can see working.

## Read this first

Of the 711, `areas/fleet/PORTING.md` already lists 330 as done (295 fully, 35 with a named part left); their inventory rows were never filled in. A listing there is not proof. At least 37 of the 330 are marked by `PORTING.md` itself as having no test, no direct test, no snapshot or "inherent", and a sample of 20 found 13 with a fitting test, 4 citing a test that does not cover the row and 3 with none. So FL-R1 to FL-R5 include writing the missing tests and checking each citation, not only adding stills; they can run beside the port slices. Another 146 are listed there as left, and 235 are not listed (mostly Orbit).

## Port slices, in order

Rust paths are under `native/crates/lucid-ui/src/areas/`. TS paths are under `desktop/`; each row in `inventory.md` cites its own line range, and the ranges here are the main ones. Size: S under half a day, M one PR, L at the limit of one PR.

| Id | Title and rows | TS sources | Engine routes | Rust files | Needs | Acceptance test | Size |
| --- | --- | --- | --- | --- | --- | --- | --- |
| FL-01 | Fleet remembers how you left it: 003 (part), 031 (part), 034, 035, 036, 759, 772 | `renderer/fleet_grid.ts:144-355,1217-1275`, `renderer/lane_groups.ts:23-94` | none (UI prefs) | `fleet/dock/persist.rs` | none | restart keeps board, tab row, order, groups | S |
| FL-02 | A new or pushed agent joins the shown board; Push now from the card chip: 047, 095, 870-873, 875 | `renderer/fleet_grid.ts:1439-1443,2239-2334` | `/api/fleet/spawn`, `/api/fleet/prompt`, `/api/fleet/boards/agents` | `fleet/actions/`, `fleet/spawn/`, `fleet/lane/push.rs` | none | with a board shown, spawn and push both post the board add; a refused push shows the card note | M |
| FL-03 | Card detail: progress ring, repo details popover, Full detail, close refusals: 061, 065, 080, 663, 664 | `renderer/fleet_grid.ts:1660`, `lane_worktree.ts:143-168` | `/api/fleet/status`, `/api/fleet/remove` | `fleet/view.rs`, `fleet/actions/draw.rs` | VisualKit popover | chip opens the popover; a refused close shows the engine's reason | M |
| FL-04 | Lane attachments and "+" menu: 096-100, 728, 753, 869 (prompt-bar rule 13) | `renderer/fleet_grid.ts:1689-1695,2129-2145,2506-2510,3077-3085` | `/api/attachments`, `/api/attachments/policy`, `/api/attachments/remove` | new `fleet/lane/attach.rs` | the shared attach tray from chat; OS file picker seam | attach, send, and see the file chips on the turn | L |
| FL-05 | Dictation in a lane: 101, 102, 862 | `renderer/fleet_grid.ts:1550-1556,1693,3086-3093` | voice routes used by the composer | new `fleet/lane/dictate.rs` | chat dictation on `lucid-audio` | Ctrl+D puts text in that lane only | M |
| FL-06 | Lane preview chip and auto-open: 103, 104 | `renderer/fleet_grid.ts:1779-1792,2048-2051` | lane follow stream | `fleet/shots/`, Preview area | Preview tabs per lane | writing an html file shows the chip; click opens that lane's tab | M |
| FL-07 | Ask Lucid and the composer open the Fleet: 001 (part), 002 | `renderer/app.ts:3915-3921,5891-5921,20145-20150` | `/api/fleet/spawn`, `/api/fleet/prompt` | `ask_lucid/`, one `ShellEvent` arm | Decouple | "open the fleet" and "start an agent" work from Ask Lucid | M |
| FL-08 | Promote a lane to the main composer: 014, 067, 496, 735-737 | `renderer/lane_thread.ts:29-80`, `renderer/app.ts:3963-4198` | `/api/fleet/promote` routes in `dev.ts` | `fleet/actions/`, chat area | Decouple (touches `areas/chat`) | promoted lane's thread shows in chat and returns | L |
| FL-09 | Live turn streaming: 711, 725, 884 | `renderer/lane_view.ts:212-237,372-375`, `renderer/fleet_grid.ts:2431-2438` | lane stream (engine is request/reply in the port today) | `fleet/lane/` | a streaming seam on `Engine` | text appears before the turn ends | L |
| FL-10 | Agent Builder leftovers: resize, credential help, Import, save to file, MCP tools, `/agent`: 527, 537, 547-549, 555-557, 568, 569 | `renderer/agent_builder.ts:112-206`, `renderer/app.ts:12829-12850` | `/api/agent/import`, `/api/agent/export`, `/api/agent/tools` | `fleet/builder/` | file dialog seam | export writes a file; import of it is held for review | M |
| FL-11 | Floating agent buddies and their ideas: 422-459, 461, 469, 471 | `renderer/agent_buddy.ts`, `agent_buddy_service.ts` | `/api/fleet/status`, buddy idea routes in `dev.ts` | new `fleet/buddy/` | VisualKit; owner to confirm it is not "visualization" | buddy shows over a card; click lists ideas | L |

## Evidence slices (code exists; tests partly)

| Id | Rows (from `PORTING.md`) | Proof: check each citation, write the missing tests, add stills; start from |
| --- | --- | --- |
| FL-R1 | Grid read side and lane transcript (PR1, lane) | `fleet_grid`, `fleet_lane` |
| FL-R2 | Queue and card actions | `fleet_actions`, `fleet_lane` |
| FL-R3 | Spawn form and dock | `fleet_spawn`, `fleet_dock` |
| FL-R4 | Review, commit, shots | `fleet_review`, `fleet_commit`, `fleet_shots` |
| FL-R5 | Builder, schedules, jobs sheet (585, 687-702), agents rail and activate | `fleet_builder`, `fleet_sched`, `fleet_agents`, `fleet_activate` |

Run these after the fonts are switched on, so stills are made once.

## Not in these slices

- Spawn form repo picker (106): WORKSPACE WS-10.
- Orbit and its goal panel, spoke spawn form, takeover banner and remote spokes (057, 113-292, 414-419, 686, 704-708, 885-911): visualization, deferred.
- Dock window chrome (004-006, 009, 762, 856, 861): the window shell's (VisualShell).
- Engine behaviour with no UI (420, 421, 581, 592, 599-612, 639, 651-655, 660-662, 938, 941-955): the engine moves to Rust too, so these stay open work; each needs a test, not a picture. They are not in a slice here.
- Owned by other areas: 033 (needs the orbit's home setting), 460-463 (Settings), 516 (Chat), 521-524 (Shell), 703 (Providers).
