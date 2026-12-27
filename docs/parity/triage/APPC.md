# APPC triage

**Rule for applying this table:** a `DUP` of a `parity` row is closed only after a named check; a target row that is narrower gets a "carry" note. Carry notes here cover the rows the PR #1092 review compared; the other `DUP` rows were not compared for this.

One verdict for every `missing` or `partial` APPC row in [`../inventory.md`](../inventory.md), read at `origin/staging/rust-integration` d19c2619. The 15 deferred rows are not listed. No status was changed.

- `DUP <ROW>`: another area's row covers the same feature; close both together. The evidence gives this row's source, then the other row's source and its current status.
- `IN-RUST`: in the Rust app, with the proposed status.
- `MISSING`: no row outside the APP areas covers it and it is not in the Rust app. The slice id is in the second table. APPA and APPD rows that only wire the same control are not used as `DUP` targets, so two APP triages cannot point at each other. The one exception is APPC-193, which points at APPA-311 and APPA-309 (both `MISSING` there, so no cycle).

Paths under `lucid-*` are below `native/crates/`. Where a `DUP` note says the Rust app has a string, only its presence was seen: the other area's row still needs its own check.

## Counts

| Verdict | Rows |
| --- | --- |
| DUP | 259 |
| IN-RUST | 5 |
| MISSING | 146 |
| Total | 410 |

`DUP` targets by their current status: 221 missing, 21 parity, 17 partial. `IN-RUST` proposals: 0 parity, 5 partial. A `DUP` naming several rows (`A + B`) closes only when all of them are done and counts under the least done.

Agent Builder rows (054-094) point at FLEET rows. The builder is already ported in `lucid-ui/src/areas/fleet/builder/`, although many of those FLEET rows still read `missing`.

## Rows

| Row | Verdict | Evidence |
| --- | --- | --- |
| APPC-001 | MISSING (APPC-S01) | `app.ts:11703-11724` |
| APPC-002 | MISSING (APPC-S01) | `app.ts:11712` |
| APPC-003 | MISSING (APPC-S01) | `app.ts:11713` |
| APPC-004 | MISSING (APPC-S01) | `app.ts:11722` |
| APPC-005 | DUP WORKSPACE-208 | here `app.ts:11750-11769`; WORKSPACE-208 `preview_zoom.ts:41-55`, `app.ts:11673` (partial). auto-fit unless a manual zoom; Rust has `ZoomMode::Fit` |
| APPC-006 | MISSING (APPC-S02) | `app.ts:11770-11786` |
| APPC-007 | MISSING (APPC-S02) | `app.ts:11788-11804` |
| APPC-008 | MISSING (APPC-S02) | `app.ts:11729` |
| APPC-009 | MISSING (APPC-S02) | `app.ts:11730` |
| APPC-010 | MISSING (APPC-S02) | `app.ts:11731` |
| APPC-011 | MISSING (APPC-S02) | `app.ts:11732` |
| APPC-012 | MISSING (APPC-S02) | `app.ts:11776-11780`, `app.ts:11937` |
| APPC-013 | DUP WORKSPACE-077 | here `app.ts:11734`, `app.ts:11745-11748`, `app.ts:12235`; WORKSPACE-077 `app.ts:12227-12236` (missing) |
| APPC-014 | DUP WORKSPACE-086 | here `app.ts:11805-11850`; WORKSPACE-086 `dev.ts:4843-4912`, `preview_resolve.ts:48-59`, `app.ts:11835-11855` (missing). Rust opens local files through `/api/preview/file` instead of a served frame (`areas/preview/PORTING.md`) |
| APPC-015 | DUP WORKSPACE-135 | here `app.ts:11824-11826`; WORKSPACE-135 `preview_resolve.ts:244-251`, `app.ts:11824-11826` (parity) |
| APPC-016 | DUP WORKSPACE-130 | here `app.ts:11851-11860`; WORKSPACE-130 `app.ts:11860-11863` (missing). Rust has "Checking whether" at `lucid-ui/src/areas/fleet/spawn/mod.rs:84` |
| APPC-017 | DUP WORKSPACE-131 | here `app.ts:11861-11867`; WORKSPACE-131 `app.ts:11868-11871` (missing) |
| APPC-018 | DUP WORKSPACE-132 | here `app.ts:11868`; WORKSPACE-132 `app.ts:11872` (missing) |
| APPC-019 | DUP WORKSPACE-133 | here `app.ts:11869-11872`; WORKSPACE-133 `app.ts:11873-11876`, `preview_resolve.ts:244-257` (parity). Rust `areas/preview/doc.rs:22`; test `tests/preview_native.rs`; close together with the twin |
| APPC-020 | MISSING (APPC-S01) | `app.ts:11874` |
| APPC-021 | MISSING (APPC-S01) | `app.ts:11920` |
| APPC-022 | MISSING (APPC-S01) | `app.ts:11921` |
| APPC-023 | DUP WORKSPACE-199 + WORKSPACE-204 | here `app.ts:11904-11917`; WORKSPACE-199 `preview_tabs.ts:33-47` (lane name on the tab, missing); WORKSPACE-204 `preview_tabs.ts:115-136`, `app.ts:11890-11920` (icon and tooltip, missing). carry: the label stays on one line and ellipsizes |
| APPC-024 | DUP WORKSPACE-205 | here `app.ts:11914`, `app.ts:11959-11969`; WORKSPACE-205 `preview_tabs.ts:74-77`, `app.ts:11916`, `app.ts:11959` (missing) |
| APPC-025 | DUP WORKSPACE-202 | here `app.ts:11905-11914`, `app.ts:11960-11963`; WORKSPACE-202 `preview_tabs.ts:54-59`, `app.ts:11908-11916` (missing) |
| APPC-026 | DUP ASK-092 | here `app.ts:11896-11902`; ASK-092 `app.ts:11899-11901`, `app.ts:12027-12040` (missing) |
| APPC-027 | MISSING (APPC-S01) | `app.ts:11900`, `app.ts:11964` |
| APPC-028 | DUP WORKSPACE-199 | here `app.ts:11975-11992`; WORKSPACE-199 `preview_tabs.ts:33-47`, `app.ts:11975-11994` (missing) |
| APPC-029 | DUP WORKSPACE-200 | here `app.ts:11984`; WORKSPACE-200 `preview_tabs.ts:25`, `preview_tabs.ts:40-46` (missing) |
| APPC-030 | DUP WORKSPACE-203 | here `app.ts:11996-12005`; WORKSPACE-203 `preview_tabs.ts:67-71`, `app.ts:11996-12000` (missing) |
| APPC-031 | DUP WORKSPACE-172 | here `app.ts:12028-12041`; WORKSPACE-172 `dev.ts:4857-4862`, `app.ts:12026-12041` (missing) |
| APPC-032 | DUP WORKSPACE-173 | here `app.ts:12008-12015`, `app.ts:12036`; WORKSPACE-173 `app.ts:12036` (missing). also ASK-093 |
| APPC-033 | DUP WORKSPACE-174 | here `app.ts:12016-12021`, `app.ts:12037`; WORKSPACE-174 `app.ts:12037`, `app.ts:12016-12021` (missing) |
| APPC-034 | DUP WORKSPACE-175 | here `app.ts:12022-12025`, `app.ts:12038`; WORKSPACE-175 `app.ts:12038`, `app.ts:12022-12025` (missing) |
| APPC-035 | DUP WORKSPACE-063 | here `app.ts:11841-11847`, `app.ts:12052-12077`; WORKSPACE-063 `app.ts:11850-11855`, `app.ts:12052-12075`, `dev.ts:4533-4537` (missing) |
| APPC-038 | DUP WORKSPACE-064 | here `app.ts:12125-12137`; WORKSPACE-064 `app.ts:12124-12136`, `app.ts:10908` (missing) |
| APPC-039 | DUP WORKSPACE-079 | here `app.ts:12143-12151`, `app.ts:12227-12258`; WORKSPACE-079 `app.ts:12142-12151`, `app.ts:12227-12255`, `app.ts:10909` (missing) |
| APPC-040 | DUP WORKSPACE-113 | here `app.ts:12160-12176`; WORKSPACE-113 `preview_bridge.ts:45-71`, `app.ts:12160-12176` (missing). `lucid-ui/src/guides/external.rs:24` `link_request` builds this confirm but nothing outside its own tests calls it, so it is not mounted |
| APPC-041 | IN-RUST, propose `partial` | Chat reply links leave through `lucid-ui/src/areas/chat/transcript.rs:624` and `AreaCtx::open_external`, drained at `lucid-ui/src/shell/mod.rs:400`; test `lucid-ui/tests/chat_area.rs` `transcript_links_go_through_open_external`. Gap: middle click not handled or tested, no after still |
| APPC-042 | DUP WORKSPACE-118 | here `app.ts:12198-12212`; WORKSPACE-118 `app.ts:823`, `app.ts:12198-12213`, `dev.ts:4820-4824` (missing) |
| APPC-043 | DUP WORKSPACE-119 | here `app.ts:12206`, `app.ts:12213-12217`; WORKSPACE-119 `app.ts:12207-12218`, `dev.ts:4828-4842` (missing). also WORKSPACE-121, -122 |
| APPC-044 | DUP WORKSPACE-120 | here `app.ts:12207`; WORKSPACE-120 `app.ts:12209`, `preview_electron.ts:89-94` (missing) |
| APPC-045 | DUP WORKSPACE-123 | here `app.ts:12218-12222`; WORKSPACE-123 `app.ts:12219-12223` (missing) |
| APPC-046 | DUP WORKSPACE-124 | here `app.ts:12204`, `app.ts:12224`; WORKSPACE-124 `app.ts:12205`, `app.ts:12224` (missing) |
| APPC-047 | DUP WORKSPACE-223 | here `app.ts:12306-12370`; WORKSPACE-223 `capture_driver.ts:221-327`, `app.ts:787`, `app.ts:12306-12360` (missing). also WORKSPACE-141 |
| APPC-048 | DUP WORKSPACE-144 | here `app.ts:12309-12312`; WORKSPACE-144 `app.ts:12306-12363` (missing) |
| APPC-049 | DUP WORKSPACE-227 | here `app.ts:12296-12304`, `app.ts:12320-12323`; WORKSPACE-227 `app.ts:12296-12320` (missing) |
| APPC-050 | DUP WORKSPACE-146 | here `app.ts:12334-12337`; WORKSPACE-146 `app.ts:12313-12336`, `app.ts:12364-12366` (missing) |
| APPC-051 | DUP WORKSPACE-224 | here `app.ts:12338-12341`; WORKSPACE-224 `capture_driver.ts:300-302`, `app.ts:12338-12341` (missing). also WORKSPACE-144 |
| APPC-052 | DUP WORKSPACE-144 | here `app.ts:12344-12353`; WORKSPACE-144 `app.ts:12306-12363` (missing) |
| APPC-053 | DUP WORKSPACE-226 | here `app.ts:12356-12366`; WORKSPACE-226 `capture_driver.ts:164-213`, `capture_driver.ts:279-296`, `app.ts:12342-12360` (missing). also WORKSPACE-144 |
| APPC-054 | DUP FLEET-526 | here `app.ts:12391-12404`; FLEET-526 `app.ts:549`, `app.ts:12391-12414`, `app.ts:19184-19197` (partial) |
| APPC-055 | DUP FLEET-526 | here `app.ts:12405-12414`; FLEET-526 `app.ts:549`, `app.ts:12391-12414`, `app.ts:19184-19197` (partial) |
| APPC-056 | DUP FLEET-528 | here `app.ts:12416-12437`; FLEET-528 `agent_builder.ts:95-97`, `app.ts:12419-12428` (missing) |
| APPC-057 | DUP SETTINGS-412 | here `app.ts:12383-12390`, `app.ts:12393`; SETTINGS-412 `agent_builder.ts:262-296`, `mcp_probe.ts:34-39`, `mcp_probe.ts:88-120` (missing) |
| APPC-058 | DUP FLEET-529 | here `app.ts:12429-12432`, `app.ts:12444-12450`; FLEET-529 `agent_builder.ts:68-85`, `agent_builder.ts:140`, `app.ts:12429-12433` (partial). node editor panel is FLEET-561 |
| APPC-059 | DUP FLEET-561 | here `app.ts:12451`; FLEET-561 `agent_builder.ts:141`, `agent_builder.ts:419-421`, `agent_builder.ts:466-472` (missing) |
| APPC-060 | DUP FLEET-562 | here `app.ts:12452`; FLEET-562 `agent_builder.ts:423-425` (missing) |
| APPC-061 | DUP FLEET-565 | here `app.ts:12454-12465`; FLEET-565 `agent_builder.ts:447-456` (missing) |
| APPC-062 | DUP FLEET-566 | here `app.ts:12467-12473`; FLEET-566 `agent_builder.ts:459-465` (missing) |
| APPC-063 | DUP FLEET-566 | here `app.ts:12474-12481`; FLEET-566 `agent_builder.ts:459-465` (missing) |
| APPC-064 | DUP FLEET-563 | here `app.ts:12482-12491`; FLEET-563 `agent_builder.ts:426-443` (missing). Rust has "(choose a tool)" at `lucid-ui/src/areas/fleet/builder/mod.rs:1716` |
| APPC-065 | DUP FLEET-564 | here `app.ts:12492`; FLEET-564 `agent_builder.ts:444-446` (missing) |
| APPC-066 | DUP FLEET-567 | here `app.ts:12493`, `app.ts:12514-12523`; FLEET-567 `agent_builder.ts:471`, `app.ts:12493`, `app.ts:12514-12523` (missing) |
| APPC-067 | DUP FLEET-530 | here `app.ts:12496-12505`; FLEET-530 `agent_builder.ts:51-64`, `agent_builder.ts:100-104`, `app.ts:12496-12505` (missing) |
| APPC-068 | DUP FLEET-531 | here `app.ts:12506-12513`, `app.ts:12524-12528`; FLEET-531 `agent_builder.ts:117`, `app.ts:12506-12513`, `app.ts:12524-12528` (partial) |
| APPC-069 | DUP FLEET-560 | here `app.ts:12531-12539`; FLEET-560 `agent_builder.ts:137`, `agent_builder.ts:407-414`, `app.ts:12531-12549` (missing) |
| APPC-070 | DUP FLEET-560 | here `app.ts:12538-12550`; FLEET-560 `agent_builder.ts:137`, `agent_builder.ts:407-414`, `app.ts:12531-12549` (missing). Rust has "Approve after review" at `lucid-ui/src/areas/fleet/builder/mod.rs:713` |
| APPC-071 | DUP FLEET-532 | here `app.ts:12551-12558`; FLEET-532 `agent_builder.ts:89-92`, `agent_builder.ts:123`, `agent_builder.ts:138` (missing) |
| APPC-072 | DUP FLEET-533 | here `app.ts:12559-12566`; FLEET-533 `agent_builder.ts:124`, `app.ts:12559-12566` (missing) |
| APPC-073 | DUP FLEET-554 | here `app.ts:12567-12574`; FLEET-554 `agent_builder.ts:127`, `app.ts:12567-12574` (missing). Rust has "Can't export yet" at `lucid-ui/src/areas/fleet/builder/mod.rs:592` |
| APPC-074 | DUP FLEET-535 | here `app.ts:12578-12599`; FLEET-535 `agent_builder.ts:268-276`, `app.ts:12584` (missing). also FLEET-534 |
| APPC-075 | DUP FLEET-537 | here `app.ts:12600-12607`; FLEET-537 `agent_builder.ts:235-253`, `agent_builder.ts:279-289`, `app.ts:12600` (partial) |
| APPC-076 | DUP FLEET-555 | here `app.ts:12611-12626`; FLEET-555 `agent_builder.ts:128`, `app.ts:12611-12626` (partial) |
| APPC-077 | DUP FLEET-557 | here `app.ts:12629-12650`; FLEET-557 `agent_builder.ts:130`, `app.ts:12629-12651` (partial) |
| APPC-078 | DUP FLEET-558 | here `app.ts:12653-12660`; FLEET-558 `agent_builder.ts:131`, `app.ts:12653-12660` (missing) |
| APPC-079 | DUP FLEET-556 | here `app.ts:12664-12681`; FLEET-556 `agent_builder.ts:129`, `agent_builder.ts:133`, `app.ts:12664-12680` (missing) |
| APPC-080 | DUP FLEET-538 | here `app.ts:12683-12693`; FLEET-538 `agent_builder.ts:119`, `agent_builder.ts:358-372`, `app.ts:12683` (missing) |
| APPC-081 | DUP FLEET-539 | here `app.ts:12694-12703`; FLEET-539 `agent_builder.ts:376-390`, `app.ts:12694-12702` (missing). also FLEET-540 |
| APPC-082 | DUP FLEET-542 | here `app.ts:12706-12718`; FLEET-542 `agent_builder.ts:336-341` (missing) |
| APPC-083 | DUP FLEET-541 | here `app.ts:12719-12736`; FLEET-541 `agent_builder.ts:120`, `agent_builder.ts:335-355`, `app.ts:12706-12737` (missing). Rust has "Schedule created (disarmed)" at `lucid-ui/src/areas/fleet/builder/mod.rs:443` |
| APPC-084 | DUP FLEET-543 | here `app.ts:12739-12760`; FLEET-543 `agent_builder.ts:121`, `agent_builder.ts:299-312`, `app.ts:12739-12758` (missing). Rust has "Revision restored" at `lucid-ui/src/areas/fleet/builder/mod.rs:327` |
| APPC-085 | DUP FLEET-544 | here `app.ts:12763-12782`; FLEET-544 `agent_builder.ts:122`, `agent_builder.ts:316-330`, `app.ts:12763-12780` (missing) |
| APPC-086 | DUP FLEET-552 | here `app.ts:12784-12804`; FLEET-552 `agent_builder.ts:126`, `agent_builder.ts:219-227`, `app.ts:12784-12820` (missing). Rust has "Running the agent" at `lucid-ui/src/areas/fleet/builder/mod.rs:1446` |
| APPC-087 | DUP FLEET-552 | here `app.ts:12806-12820`; FLEET-552 `agent_builder.ts:126`, `agent_builder.ts:219-227`, `app.ts:12784-12820` (missing). Rust has "(the agent produced no output)" at `lucid-ui/src/areas/fleet/builder/mod.rs:858` |
| APPC-088 | DUP FLEET-553 | here `app.ts:12811-12826`; FLEET-553 `agent_builder.ts:394-403`, `app.ts:12813-12814`, `app.ts:12821` (missing) |
| APPC-089 | DUP FLEET-569 | here `app.ts:12829-12851`; FLEET-569 `app.ts:12829-12850` (missing) |
| APPC-090 | DUP FLEET-569 | here `app.ts:12836-12846`; FLEET-569 `app.ts:12829-12850` (missing) |
| APPC-091 | DUP FLEET-545 | here `app.ts:12854-12868`; FLEET-545 `agent_builder.ts:125`, `agent_builder.ts:150-215`, `app.ts:12854-12866` (missing) |
| APPC-092 | DUP FLEET-546 | here `app.ts:12870-12876`; FLEET-546 `agent_builder.ts:153-163`, `app.ts:12870-12876` (partial) |
| APPC-093 | DUP FLEET-549 | here `app.ts:12879-12888`; FLEET-549 `agent_builder.ts:171-173`, `app.ts:12879` (missing) |
| APPC-094 | DUP FLEET-548 | here `app.ts:12889-12910`; FLEET-548 `agent_builder.ts:174-179`, `app.ts:12889-12908` (partial) |
| APPC-095 | MISSING (APPC-S03) | `app.ts:12934-12940` |
| APPC-096 | MISSING (APPC-S03) | `app.ts:12987-13011` |
| APPC-097 | MISSING (APPC-S03) | `app.ts:12990`, `app.ts:12942-12966` |
| APPC-098 | MISSING (APPC-S03) | `app.ts:12990`, `app.ts:12942-12966` |
| APPC-099 | MISSING (APPC-S03) | `app.ts:12990`, `app.ts:12968-12985` |
| APPC-100 | MISSING (APPC-S03) | `app.ts:12991`, `app.ts:13008` |
| APPC-101 | MISSING (APPC-S03) | `app.ts:12992` |
| APPC-102 | MISSING (APPC-S03) | `app.ts:12992`, `app.ts:13009` |
| APPC-103 | MISSING (APPC-S03) | `app.ts:12923-12933`, `app.ts:11829` |
| APPC-104 | MISSING (APPC-S04) | `app.ts:13013-13019` |
| APPC-105 | DUP WORKSPACE-066 | here `app.ts:13022-13042`; WORKSPACE-066 `app.ts:779`, `app.ts:13022-13040`, `app.ts:19305` (missing). also WORKSPACE-067..071 |
| APPC-106 | DUP COLLAB-041 | here `app.ts:13090-13117`; COLLAB-041 `phone_snapshot.ts:52` (missing) |
| APPC-107 | MISSING (APPC-S05) | `app.ts:13079-13089` |
| APPC-108 | MISSING (APPC-S05) | `app.ts:13120-13143` |
| APPC-109 | DUP WORKSPACE-022 | here `app.ts:13156-13177`, `app.ts:13196-13209`; WORKSPACE-022 `app.ts:13154-13181`, `app.ts:13196-13224` (missing) |
| APPC-110 | DUP WORKSPACE-024 | here `app.ts:13169`, `app.ts:13171`; WORKSPACE-024 `app.ts:13170-13173` (missing) |
| APPC-111 | DUP WORKSPACE-025 | here `app.ts:13170`, `app.ts:13174`; WORKSPACE-025 `app.ts:13171-13176` (missing) |
| APPC-112 | DUP WORKSPACE-023 | here `app.ts:13196-13221`; WORKSPACE-023 `app.ts:13212-13219` (missing) |
| APPC-113 | DUP WORKSPACE-026 | here `app.ts:13181-13194`; WORKSPACE-026 `app.ts:13183-13195`, `dev.ts:4775-4778` (missing) |
| APPC-114 | DUP WORKSPACE-022 | here `app.ts:13156-13220`; WORKSPACE-022 `app.ts:13154-13181`, `app.ts:13196-13224` (missing) |
| APPC-115 | DUP WORKSPACE-024 | here `app.ts:13169-13171`; WORKSPACE-024 `app.ts:13170-13173` (missing) |
| APPC-116 | DUP WORKSPACE-025 | here `app.ts:13170-13174`; WORKSPACE-025 `app.ts:13171-13176` (missing) |
| APPC-117 | DUP WORKSPACE-023 | here `app.ts:13196-13221`; WORKSPACE-023 `app.ts:13212-13219` (missing). also WORKSPACE-022 |
| APPC-118 | DUP WORKSPACE-026 | here `app.ts:13181-13194`; WORKSPACE-026 `app.ts:13183-13195`, `dev.ts:4775-4778` (missing) |
| APPC-119 | DUP CHAT-038 | here `app.ts:13245-13274`; CHAT-038 `chat_images.ts:20-80` (partial) |
| APPC-120 | DUP CHAT-040 | here `app.ts:13260-13261`; CHAT-040 `chat_images.ts:93-105`, `dev.ts:6356` (missing) |
| APPC-121 | DUP CHAT-039 | here `app.ts:13265-13266`; CHAT-039 `chat_images.ts:82-91`, `app.ts:13266` (missing) |
| APPC-122 | DUP CHAT-040 | here `app.ts:13267-13268`; CHAT-040 `chat_images.ts:93-105`, `dev.ts:6356` (missing). same open-in-Preview action; 123 and 124 are its two toasts |
| APPC-123 | DUP CHAT-040 | here `app.ts:13237`; CHAT-040 `chat_images.ts:93-105`, `dev.ts:6356` (missing). same open-in-Preview action; 123 and 124 are its two toasts |
| APPC-124 | DUP CHAT-040 | here `app.ts:13239`; CHAT-040 `chat_images.ts:93-105`, `dev.ts:6356` (missing). same open-in-Preview action; 123 and 124 are its two toasts |
| APPC-125 | DUP KNOWLEDGE-019 | here `app.ts:13278-13288`; KNOWLEDGE-019 `app.ts:13278-13288` (missing) |
| APPC-126 | DUP KNOWLEDGE-019 | here `app.ts:13285-13287`; KNOWLEDGE-019 `app.ts:13278-13288` (missing) |
| APPC-127 | DUP SHELL-369 | here `app.ts:13289-13294`; SHELL-369 `app.ts:19418-19433`, `app.ts:13289-13294`, `perf_tier.ts:238` (missing). also KNOWLEDGE-017 |
| APPC-128 | DUP KNOWLEDGE-020 | here `app.ts:13298-13305`; KNOWLEDGE-020 `app.ts:13298-13331` (parity). also RUNTIME-478 |
| APPC-129 | DUP RUNTIME-481 | here `app.ts:13303`; RUNTIME-481 `system_guard.ts:73`, `app.ts:13303` (missing). also KNOWLEDGE-020 |
| APPC-130 | DUP RUNTIME-482 | here `app.ts:13304`; RUNTIME-482 `system_guard.ts:74`, `app.ts:13304` (missing). also KNOWLEDGE-020 |
| APPC-131 | DUP RUNTIME-483 | here `app.ts:13307-13325`; RUNTIME-483 `system_guard.ts:103-111`, `app.ts:13307-13324` (missing) |
| APPC-132 | DUP RUNTIME-483 | here `app.ts:13314-13319`; RUNTIME-483 `system_guard.ts:103-111`, `app.ts:13307-13324` (missing) |
| APPC-133 | DUP RUNTIME-484 | here `app.ts:13310-13321`; RUNTIME-484 `app.ts:13311` (missing) |
| APPC-134 | DUP RUNTIME-488 | here `app.ts:13327-13331`; RUNTIME-488 `app.ts:13327-13330`, `app.ts:21479` (missing) |
| APPC-135 | DUP KNOWLEDGE-044 | here `app.ts:13375`; KNOWLEDGE-044 `app.ts:13375` (missing). Rust has "Decrypting your graph" at `lucid-ui/src/areas/knowledge_flat/mod.rs:662` |
| APPC-136 | DUP KNOWLEDGE-046 | here `app.ts:13379`; KNOWLEDGE-046 `app.ts:13379`, `app.ts:13413` (missing) |
| APPC-137 | DUP KNOWLEDGE-003 | here `app.ts:13382`; KNOWLEDGE-003 `app.ts:707-710`, `app.ts:13382` (missing) |
| APPC-138 | DUP KNOWLEDGE-034 | here `app.ts:13386-13390`; KNOWLEDGE-034 `app.ts:13386-13390`, `app.ts:13335-13344` (missing). Rust has "Personalization is off. Your knowledge graph is built from it" at `lucid-ui/src/areas/knowledge_flat/mod.rs:665` |
| APPC-139 | DUP KNOWLEDGE-034 | here `app.ts:13337-13344`; KNOWLEDGE-034 `app.ts:13386-13390`, `app.ts:13335-13344` (missing). Rust has "Personalization on" at `lucid-ui/src/areas/settings/cards/personal.rs:282` |
| APPC-140 | DUP KNOWLEDGE-034 | here `app.ts:13336`; KNOWLEDGE-034 `app.ts:13386-13390`, `app.ts:13335-13344` (missing) |
| APPC-141 | DUP KNOWLEDGE-035 | here `app.ts:13345-13361`, `app.ts:13399-13402`; KNOWLEDGE-035 `app.ts:13399-13402`, `app.ts:13345-13361` (missing). Rust has "New passphrase (min 8 chars)" at `lucid-ui/src/areas/settings/cards/personal.rs:537` |
| APPC-142 | DUP KNOWLEDGE-036 | here `app.ts:13352`, `app.ts:13358`; KNOWLEDGE-036 `app.ts:13340-13358` (missing). Rust has "Couldn't create store" at `lucid-ui/src/areas/settings/cards/personal.rs:309` |
| APPC-143 | DUP KNOWLEDGE-046 | here `app.ts:13413`; KNOWLEDGE-046 `app.ts:13379`, `app.ts:13413` (missing) |
| APPC-144 | DUP KNOWLEDGE-045 | here `app.ts:13416`; KNOWLEDGE-045 `app.ts:13416` (missing). Rust has "Nothing learned yet" at `lucid-ui/src/areas/knowledge_flat/mod.rs:429` |
| APPC-145 | DUP KNOWLEDGE-047 | here `app.ts:13420-13429`; KNOWLEDGE-047 `app.ts:13421-13423` (parity) |
| APPC-146 | DUP KNOWLEDGE-015 | here `app.ts:13425-13428`; KNOWLEDGE-015 `app.ts:19415`, `app.ts:13570-13571` (missing) |
| APPC-147 | DUP KNOWLEDGE-032 | here `app.ts:13434`; KNOWLEDGE-032 `app.ts:737`, `app.ts:13434` (missing) |
| APPC-148 | DUP KNOWLEDGE-033 | here `app.ts:13435-13440`; KNOWLEDGE-033 `app.ts:738`, `app.ts:13435-13440` (missing) |
| APPC-149 | DUP KNOWLEDGE-071 | here `app.ts:13470-13502`; KNOWLEDGE-071 `app.ts:13470-13502`, `kb_graph_data.ts:10-18` (missing). also KNOWLEDGE-073 |
| APPC-150 | DUP KNOWLEDGE-072 | here `app.ts:13490-13493`; KNOWLEDGE-072 `app.ts:13490-13493` (missing) |
| APPC-151 | DUP KNOWLEDGE-073 | here `app.ts:13494`; KNOWLEDGE-073 `app.ts:13481`, `app.ts:13494-13495` (missing) |
| APPC-152 | DUP KNOWLEDGE-073 | here `app.ts:13495`; KNOWLEDGE-073 `app.ts:13481`, `app.ts:13494-13495` (missing) |
| APPC-153 | DUP KNOWLEDGE-074 | here `app.ts:13452-13468`; KNOWLEDGE-074 `app.ts:13452-13468` (missing) |
| APPC-154 | DUP KNOWLEDGE-075 | here `app.ts:13457`, `app.ts:13461`; KNOWLEDGE-075 `app.ts:13457`, `app.ts:13461` (missing) |
| APPC-155 | DUP KNOWLEDGE-021 | here `app.ts:13447-13450`, `app.ts:13507-13515`; KNOWLEDGE-021 `app.ts:721`, `app.ts:10294-10298`, `kg_header.ts:21-28` (parity) |
| APPC-156 | DUP KNOWLEDGE-068 | here `app.ts:13510-13511`; KNOWLEDGE-068 `app.ts:722` (missing) |
| APPC-157 | DUP KNOWLEDGE-067 | here `app.ts:13512-13514`; KNOWLEDGE-067 `app.ts:13507-13515` (missing) |
| APPC-158 | DUP KNOWLEDGE-066 | here `app.ts:13528-13529`; KNOWLEDGE-066 `app.ts:13528-13529`, `app.ts:13549-13552` (missing) |
| APPC-159 | DUP WORKSPACE-476 | here `app.ts:13542-13548`; WORKSPACE-476 `symbol_graph.ts:34`, `symbol_graph.ts:187-195`, `app.ts:13542-13548` (missing) |
| APPC-160 | DUP KNOWLEDGE-066 | here `app.ts:13549-13552`; KNOWLEDGE-066 `app.ts:13528-13529`, `app.ts:13549-13552` (missing). also CHAT-209, WORKSPACE-472 |
| APPC-161 | DUP KNOWLEDGE-065 | here `app.ts:13555-13575`; KNOWLEDGE-065 `app.ts:13518-13576` (missing) |
| APPC-162 | DUP KNOWLEDGE-070 | here `app.ts:13578-13581`; KNOWLEDGE-070 `app.ts:13578-13581` (missing) |
| APPC-163 | DUP KNOWLEDGE-063 | here `app.ts:13584-13606`; KNOWLEDGE-063 `app.ts:13584-13612` (missing) |
| APPC-164 | DUP KNOWLEDGE-063 | here `app.ts:13591-13594`; KNOWLEDGE-063 `app.ts:13584-13612` (missing) |
| APPC-165 | DUP KNOWLEDGE-063 | here `app.ts:13595-13598`; KNOWLEDGE-063 `app.ts:13584-13612` (missing) |
| APPC-166 | DUP KNOWLEDGE-064 | here `app.ts:13600-13618`; KNOWLEDGE-064 `app.ts:13600-13607`, `app.ts:13614-13618` (missing). Rust has "Couldn't update" at `lucid-ui/src/areas/settings/cards/appearance.rs:66` |
| APPC-167 | DUP KNOWLEDGE-069 | here `app.ts:13620-13648`; KNOWLEDGE-069 `app.ts:13620-13648`, `app.ts:13650-13658` (missing) |
| APPC-168 | DUP WORKSPACE-438 | here `app.ts:13637`, `app.ts:13650-13658`; WORKSPACE-438 `app.ts:13637`, `app.ts:13650-13658` (missing) |
| APPC-169 | DUP KNOWLEDGE-037 | here `app.ts:13661-13678`; KNOWLEDGE-037 `app.ts:13661-13678` (missing). Rust has "Your store is locked" at `lucid-ui/src/areas/knowledge_flat/mod.rs:668` |
| APPC-170 | DUP KNOWLEDGE-039 | here `app.ts:13671`, `app.ts:13688-13694`; KNOWLEDGE-039 `app.ts:13671`, `app.ts:13688-13694` (missing) |
| APPC-171 | DUP KNOWLEDGE-038 | here `app.ts:13675`, `app.ts:13684-13686`; KNOWLEDGE-038 `app.ts:13675`, `app.ts:13684-13686` (missing) |
| APPC-172 | DUP KNOWLEDGE-041 | here `app.ts:13695-13717`; KNOWLEDGE-041 `app.ts:13695-13717` (missing). also KNOWLEDGE-040 |
| APPC-173 | DUP KNOWLEDGE-043 | here `app.ts:13668`, `app.ts:13718-13725`; KNOWLEDGE-043 `app.ts:13668`, `app.ts:13718-13725` (missing) |
| APPC-174 | DUP KNOWLEDGE-042 | here `app.ts:13674`, `app.ts:13703-13707`; KNOWLEDGE-042 `app.ts:13674`, `app.ts:13703-13708` (missing) |
| APPC-175 | DUP KNOWLEDGE-049 | here `app.ts:13728-13756`; KNOWLEDGE-049 `app.ts:13728-13756` (missing). Rust has "No active facts" at `lucid-ui/src/areas/knowledge_flat/mod.rs:762` |
| APPC-176 | DUP KNOWLEDGE-051 | here `app.ts:13741`; KNOWLEDGE-051 `app.ts:13741`, `app.ts:19466-19470`, `personal.ts:279-284` (parity) |
| APPC-177 | DUP KNOWLEDGE-052 | here `app.ts:13743-13753`; KNOWLEDGE-052 `app.ts:13744-13753`, `app.ts:19449-19464`, `personal.ts:323-334` (missing) |
| APPC-178 | DUP KNOWLEDGE-117 | here `app.ts:13765-13776`; KNOWLEDGE-117 `app.ts:10435`, `app.ts:13765-13776`, `kg_export.ts:20-23` (missing) |
| APPC-179 | DUP SETTINGS-242 | here `app.ts:13779-13785`; SETTINGS-242 `app.ts:13779-13785` (partial) |
| APPC-180 | DUP SETTINGS-243 | here `app.ts:13787-13791`; SETTINGS-243 `app.ts:13787-13791`, `app.ts:20546-20554` (missing) |
| APPC-181 | DUP SETTINGS-244 | here `app.ts:13792-13795`; SETTINGS-244 `app.ts:13792-13795`, `app.ts:20560-20571` (missing). Rust has "Clone a git repo" at `lucid-ui/src/areas/settings/cards/workspace.rs:392` |
| APPC-182 | DUP WORKSPACE-386 | here `app.ts:13796-13823`; WORKSPACE-386 `app.ts:13796-13800`, `app.ts:13808-13823` (parity) |
| APPC-183 | DUP WORKSPACE-387 | here `app.ts:13799-13804`, `app.ts:13824-13835`; WORKSPACE-387 `app.ts:13799`, `app.ts:13824-13836` (parity) |
| APPC-184 | DUP WORKSPACE-376 | here `app.ts:13805`; WORKSPACE-376 `app.ts:13805`, `app.ts:20574-20575`, `workspace.ts:42-45` (parity) |
| APPC-185 | DUP WORKSPACE-377 | here `app.ts:13805`, `app.ts:14283-14289`; WORKSPACE-377 `app.ts:13805`, `app.ts:14281-14290`, `dev.ts:6012-6017` (parity) |
| APPC-186 | DUP WORKSPACE-367 | here `app.ts:13840-13860`; WORKSPACE-367 `app.ts:13848-13858` (parity) |
| APPC-187 | DUP WORKSPACE-368 | here `app.ts:13861-13879`; WORKSPACE-368 `app.ts:13861-13879` (parity). also WORKSPACE-369 |
| APPC-188 | DUP SETTINGS-690 | here `app.ts:13849`; SETTINGS-690 `vault_env_panel.ts:86-120`, `app.ts:13849` (missing) |
| APPC-189 | DUP WORKSPACE-593 | here `app.ts:13882-13918`; WORKSPACE-593 `app.ts:13894-13918`, `dev.ts:5897-5904` (missing) |
| APPC-190 | IN-RUST, propose `partial` | `lucid-ui/src/areas/chat/transcript.rs:588` `stick_to_bottom(true)` on the thread. Gap: no test opens a session and asserts the newest message is in view, no after still |
| APPC-191 | MISSING (APPC-S06) | `app.ts:13978-13981` |
| APPC-192 | DUP CHAT-131 | here `app.ts:13923-13929`, `app.ts:13992`; CHAT-131 `turn_recovery.ts:35-118`, `turn_restore.ts:6-23` (missing) |
| APPC-193 | DUP APPA-311 + APPA-309 | here `app.ts:13998-14007`; APPA-311 `app.ts:2566-2582` (quiet composer button, MISSING in APPA-S17); APPA-309 `app.ts:2535-2542` (quiet retry during the grace, MISSING in APPA-S17) |
| APPC-194 | MISSING (APPC-S06) | `app.ts:14009-14011` |
| APPC-195 | MISSING (APPC-S06) | `app.ts:13940-13967` |
| APPC-196 | DUP SECURITY-213 | here `app.ts:14019-14070`; SECURITY-213 `app.ts:14019-14031` (missing). also SECURITY-214..216 |
| APPC-197 | DUP SECURITY-217 | here `app.ts:14026-14029`; SECURITY-217 `app.ts:14026-14029` (missing) |
| APPC-198 | DUP WORKSPACE-570 | here `app.ts:14096-14105`; WORKSPACE-570 `app.ts:14095-14105` (partial) |
| APPC-199 | DUP WORKSPACE-569 | here `app.ts:14106-14111`; WORKSPACE-569 `app.ts:13919-13921`, `app.ts:14106-14111`, `sessions.ts:810-861` (parity) |
| APPC-200 | DUP WORKSPACE-580 | here `app.ts:14126-14128`; WORKSPACE-580 `session_switch.ts:70-100`, `app.ts:14115-14139`, `dev.ts:2528-2536` (parity) |
| APPC-201 | DUP WORKSPACE-574 | here `app.ts:14168`; WORKSPACE-574 `app.ts:14168`, `composer_target.ts:92-112` (parity) |
| APPC-202 | DUP WORKSPACE-575 | here `app.ts:14188-14226`; WORKSPACE-575 `app.ts:14173-14226`, `session_switch.ts:118-133` (parity) |
| APPC-203 | DUP WORKSPACE-576 | here `app.ts:14199`, `app.ts:14231-14253`; WORKSPACE-576 `app.ts:14220`, `app.ts:14228-14253`, `session_switch.ts:128-129` (partial) |
| APPC-204 | DUP WORKSPACE-578 | here `app.ts:14200`, `app.ts:14215-14218`; WORKSPACE-578 `app.ts:14215-14218`, `dev.ts:5915-5916` (parity) |
| APPC-205 | DUP WORKSPACE-579 | here `app.ts:14179-14183`, `app.ts:14214`; WORKSPACE-579 `app.ts:14179-14183`, `app.ts:14214`, `app.ts:14225` (parity) |
| APPC-206 | DUP WORKSPACE-577 | here `app.ts:14245-14249`; WORKSPACE-577 `app.ts:14245-14249` (parity) |
| APPC-207 | DUP WORKSPACE-563 | here `app.ts:14258-14279`; WORKSPACE-563 `app.ts:14255-14279` (parity). also WORKSPACE-562 |
| APPC-208 | DUP WORKSPACE-566 | here `app.ts:14270-14273`; WORKSPACE-566 `sessions.ts:863-882`, `app.ts:14269-14273` (parity) |
| APPC-209 | DUP WORKSPACE-393 | here `app.ts:14328-14342`; WORKSPACE-393 `app.ts:14328-14342` (missing) |
| APPC-210 | DUP WORKSPACE-394 | here `app.ts:14346-14368`; WORKSPACE-394 `app.ts:14346-14369` (missing). also WORKSPACE-395..398 |
| APPC-211 | DUP WORKSPACE-399 | here `app.ts:14312-14325`; WORKSPACE-399 `app.ts:14309-14325` (missing) |
| APPC-212 | DUP WORKSPACE-401 | here `app.ts:14301-14303`; WORKSPACE-401 `app.ts:14299-14303`, `dev.ts:645-655`, `dev.ts:6043-6046` (missing) |
| APPC-213 | DUP WORKSPACE-402 | here `app.ts:14307-14308`; WORKSPACE-402 `app.ts:14304-14308`, `dev.ts:6034-6042` (missing) |
| APPC-214 | DUP WORKSPACE-374 | here `app.ts:14374-14389`; WORKSPACE-374 `app.ts:14374-14389`, `dev.ts:5970-5973`, `workspace.ts:52-60` (partial) |
| APPC-215 | DUP WORKSPACE-375 | here `app.ts:14392-14400`; WORKSPACE-375 `app.ts:14392-14401` (partial) |
| APPC-216 | MISSING (APPC-S07) | `app.ts:14406-14412` |
| APPC-217 | MISSING (APPC-S07) | `app.ts:14431-14438` |
| APPC-218 | DUP SECURITY-090 | here `app.ts:14442`; SECURITY-090 `sandbox_panel.ts:165-200`, `app.ts:14442` (missing) |
| APPC-219 | DUP SECURITY-127 | here `app.ts:14445-14450`, `app.ts:14471`; SECURITY-127 `security_log.ts:112-120`, `dev.ts:3372`, `app.ts:21083` (missing) |
| APPC-220 | MISSING (APPC-S07) | `app.ts:14451` |
| APPC-221 | DUP SECURITY-129 | here `app.ts:14457-14459`; SECURITY-129 `security_log.ts:147-156`, `app.ts:14458`, `app.ts:21127` (missing) |
| APPC-222 | MISSING (APPC-S07) | `app.ts:14460-14470` |
| APPC-223 | MISSING (APPC-S07) | `app.ts:14473` |
| APPC-224 | DUP SECURITY-266 | here `app.ts:14478-14488`; SECURITY-266 `app.ts:14469-14470`, `sec_review.ts:12-23` (missing). also SECURITY-267, -268 |
| APPC-225 | DUP SECURITY-266 | here `app.ts:14489-14492`; SECURITY-266 `app.ts:14469-14470`, `sec_review.ts:12-23` (missing). also SECURITY-269 |
| APPC-226 | DUP SECURITY-270 | here `app.ts:14493-14496`; SECURITY-270 `app.ts:14427`, `sec_review.ts:28-32` (missing) |
| APPC-227 | MISSING (APPC-S07) | `app.ts:14497-14499` |
| APPC-228 | MISSING (APPC-S07) | `app.ts:14500-14502` |
| APPC-229 | MISSING (APPC-S07) | `app.ts:14503-14505` |
| APPC-230 | MISSING (APPC-S08) | `app.ts:14519-14522` |
| APPC-231 | MISSING (APPC-S08) | `app.ts:14528-14537` |
| APPC-232 | MISSING (APPC-S08) | `app.ts:14540-14553` |
| APPC-233 | MISSING (APPC-S08) | `app.ts:14556-14568` |
| APPC-234 | MISSING (APPC-S08) | `app.ts:14569-14571` |
| APPC-235 | MISSING (APPC-S08) | `app.ts:14573-14576` |
| APPC-236 | MISSING (APPC-S08) | `app.ts:14577-14579` |
| APPC-237 | MISSING (APPC-S08) | `app.ts:14580-14582` |
| APPC-238 | MISSING (APPC-S08) | `app.ts:14583-14585` |
| APPC-239 | DUP SECURITY-240 | here `app.ts:14587-14598`; SECURITY-240 `app.ts:14586-14598`, `dev.ts:3472` (missing). also SECURITY-241 |
| APPC-240 | DUP SETTINGS-388 | here `app.ts:14604-14647`; SETTINGS-388 `app.ts:14604-14647`, `netdiag.ts:213-222` (missing) |
| APPC-241 | DUP SETTINGS-388 | here `app.ts:14604-14646`; SETTINGS-388 `app.ts:14604-14647`, `netdiag.ts:213-222` (missing) |
| APPC-242 | DUP SETTINGS-389 | here `app.ts:14632-14635`; SETTINGS-389 `app.ts:14632-14636`, `netdiag.ts:46`, `netdiag.ts:161-207` (missing) |
| APPC-243 | MISSING (APPC-S08) | `app.ts:14636` |
| APPC-244 | DUP SETTINGS-390 | here `app.ts:14608-14638`; SETTINGS-390 `app.ts:14608-14617`, `app.ts:14637-14638` (missing) |
| APPC-245 | DUP SETTINGS-391 | here `app.ts:14618-14641`; SETTINGS-391 `app.ts:14618-14641` (missing) |
| APPC-246 | DUP SETTINGS-391 | here `app.ts:14641`; SETTINGS-391 `app.ts:14618-14641` (missing) |
| APPC-247 | DUP SETTINGS-392 | here `app.ts:14643`; SETTINGS-392 `app.ts:14643` (missing) |
| APPC-248 | DUP SETTINGS-393 | here `app.ts:14645`; SETTINGS-393 `app.ts:14645`, `app.ts:6912-6941`, `app.ts:21020-21021` (missing) |
| APPC-249 | DUP SETTINGS-386 | here `app.ts:14650-14655`; SETTINGS-386 `app.ts:6489-6495`, `app.ts:20683-20689`, `settings_store.ts:357-359` (partial). the Rust Developer card exists; the rail Logs button itself arrives with slice S08 |
| APPC-250 | MISSING (APPC-S09) | `app.ts:14662-14668`, `app.ts:14766-14798` |
| APPC-251 | MISSING (APPC-S09) | `app.ts:14775-14776` |
| APPC-252 | MISSING (APPC-S09) | `app.ts:14756-14762` |
| APPC-253 | MISSING (APPC-S09) | `app.ts:14778-14797`, `app.ts:14667` |
| APPC-254 | DUP SECURITY-243 | here `app.ts:14675-14676`; SECURITY-243 `app.ts:14669-14677`, `ailoc_view.ts:17-19`, `tools/memory_data.ts:597` (missing). Rust has "AI-authored code" at `lucid-ui/src/areas/skills_plugins/view.rs:508` |
| APPC-255 | DUP SECURITY-244 | here `app.ts:14677-14678`; SECURITY-244 `app.ts:14678` (missing) |
| APPC-256 | DUP SECURITY-245 | here `app.ts:14721-14733`; SECURITY-245 `app.ts:14721-14731`, `ailoc_read.ts:60-82` (missing) |
| APPC-257 | DUP SECURITY-246 | here `app.ts:14734-14737`; SECURITY-246 `app.ts:14732-14735` (missing) |
| APPC-258 | DUP SECURITY-247 | here `app.ts:14738-14745`; SECURITY-247 `app.ts:14736-14743` (missing) |
| APPC-259 | MISSING (APPC-S09) | `app.ts:14681` |
| APPC-260 | MISSING (APPC-S09) | `app.ts:14684-14688` |
| APPC-261 | MISSING (APPC-S09) | `app.ts:14689-14692` |
| APPC-262 | MISSING (APPC-S09) | `app.ts:14693-14695` |
| APPC-263 | MISSING (APPC-S09) | `app.ts:14696-14700` |
| APPC-264 | DUP CHAT-175 | here `app.ts:14701-14705`, `app.ts:14804-14812`; CHAT-175 `app.ts:5027-5036`, `app.ts:14804-14811`, `budget_gate.ts:58-83` (missing) |
| APPC-265 | MISSING (APPC-S09) | `app.ts:14820-14821` |
| APPC-266 | MISSING (APPC-S09) | `app.ts:14822` |
| APPC-267 | DUP RUNTIME-476 | here `app.ts:14813-14816`; RUNTIME-476 `ratelimit_probe.ts:16-44`, `app.ts:14814-14816` (missing) |
| APPC-268 | DUP RUNTIME-475 | here `app.ts:14817-14818`; RUNTIME-475 `ratelimit_probe.ts:74-86`, `app.ts:14817-14818`, `app.ts:21010-21017` (missing) |
| APPC-269 | MISSING (APPC-S09) | `app.ts:14706-14713` |
| APPC-270 | MISSING (APPC-S09) | `app.ts:14714-14715` |
| APPC-271 | MISSING (APPC-S09) | `app.ts:14825-14827` |
| APPC-272 | DUP SETTINGS-099 | here `app.ts:14830-14836`; SETTINGS-099 `asksage.ts:59`, `app.ts:14830-14836`, `app.ts:15296-15305` (missing) |
| APPC-273 | DUP SETTINGS-099 | here `app.ts:15296-15305`; SETTINGS-099 `asksage.ts:59`, `app.ts:14830-14836`, `app.ts:15296-15305` (missing) |
| APPC-274 | MISSING (APPC-S10) | `app.ts:14839-14864` |
| APPC-275 | DUP CHAT-174 | here `app.ts:14866`; CHAT-174 `app.ts:14866`, `budget_gate.ts:20-56`, `app.ts:21008` (missing) |
| APPC-276 | MISSING (APPC-S10) | `app.ts:14870-14875` |
| APPC-290 | MISSING (APPC-S10) | `app.ts:15193-15224` |
| APPC-291 | DUP SECURITY-271 | here `app.ts:15207-15220`; SECURITY-271 `app.ts:15204-15218` (missing) |
| APPC-292 | MISSING (APPC-S10) | `app.ts:15232-15246` |
| APPC-293 | DUP SETTINGS-100 | here `app.ts:15251-15279`; SETTINGS-100 `app.ts:15261` (missing) |
| APPC-294 | MISSING (APPC-S10) | `app.ts:15269-15274` |
| APPC-295 | MISSING (APPC-S11) | `app.ts:15310-15332` |
| APPC-296 | MISSING (APPC-S11) | `app.ts:15341-15358` |
| APPC-297 | MISSING (APPC-S11) | `app.ts:15349-15350` |
| APPC-298 | MISSING (APPC-S11) | `app.ts:15360-15385` |
| APPC-299 | MISSING (APPC-S11) | `app.ts:15373` |
| APPC-300 | MISSING (APPC-S11) | `app.ts:15381` |
| APPC-301 | DUP SETTINGS-103 | here `app.ts:15389-15398`; SETTINGS-103 `asksage.ts:70`, `app.ts:15389-15399`, `app.ts:15419-15444` (missing) |
| APPC-302 | DUP SETTINGS-103 | here `app.ts:15419-15443`; SETTINGS-103 `asksage.ts:70`, `app.ts:15389-15399`, `app.ts:15419-15444` (missing). Rust has "No datasets on this account" at `lucid-ui/src/areas/settings/cards/asksage.rs:533` |
| APPC-303 | DUP SETTINGS-103 | here `app.ts:15425`, `app.ts:15431`; SETTINGS-103 `asksage.ts:70`, `app.ts:15389-15399`, `app.ts:15419-15444` (missing) |
| APPC-304 | MISSING (APPC-S20) | `app.ts:15403-15417` |
| APPC-305 | MISSING (APPC-S20) | `app.ts:15406`, `app.ts:15414` |
| APPC-306 | MISSING (APPC-S20) | `app.ts:15407`, `app.ts:15415` |
| APPC-307 | MISSING (APPC-S12) | `app.ts:15447-15452` |
| APPC-308 | DUP SETTINGS-104 | here `app.ts:15455-15477`; SETTINGS-104 `asksage.ts:86-104`, `app.ts:15455-15473`, `app.ts:15483-15516` (missing) |
| APPC-309 | DUP SETTINGS-104 | here `app.ts:15504-15515`; SETTINGS-104 `asksage.ts:86-104`, `app.ts:15455-15473`, `app.ts:15483-15516` (missing) |
| APPC-310 | DUP SETTINGS-105 | here `app.ts:15517-15529`; SETTINGS-105 `asksage.ts:106-121`, `dev.ts:6391-6401`, `app.ts:15517-15529` (missing) |
| APPC-311 | DUP SETTINGS-102 | here `app.ts:15533-15549`; SETTINGS-102 `asksage.ts:84-104`, `app.ts:5292-5298`, `app.ts:15533-15549` (missing). Rust has "RAG persona cleared" at `lucid-ui/src/areas/settings/cards/asksage.rs:442` |
| APPC-312 | DUP PLUGINS-445 | here `app.ts:15561-15566`; PLUGINS-445 `app.ts:501`, `app.ts:15561-15566` (missing) |
| APPC-313 | DUP PLUGINS-456 | here `app.ts:15568-15579`; PLUGINS-456 `app.ts:15567-15578` (missing). also PLUGINS-455 |
| APPC-314 | DUP PLUGINS-454 | here `app.ts:15581-15589`; PLUGINS-454 `app.ts:15580-15588`, `dev.ts:7245-7253` (missing) |
| APPC-315 | DUP PLUGINS-448 | here `app.ts:15590-15594`; PLUGINS-448 `app.ts:17790-17792`, `app.ts:15589-15593` (missing) |
| APPC-316 | DUP FLEET-568 | here `app.ts:15599-15600`; FLEET-568 `agent_builder.ts:34-48`, `app.ts:15600` (missing) |
| APPC-317 | MISSING (APPC-S13) | `app.ts:15601`, `app.ts:15611-15624` |
| APPC-318 | MISSING (APPC-S13) | `app.ts:15602-15605` |
| APPC-319 | MISSING (APPC-S13) | `app.ts:15627-15633` |
| APPC-320 | MISSING (APPC-S13) | `app.ts:15638-15652` |
| APPC-321 | DUP PLUGINS-447 | here `app.ts:15654-15659`; PLUGINS-447 `app.ts:17787`, `app.ts:15653-15658`, `skills.ts:497-500` (missing) |
| APPC-322 | DUP PLUGINS-449 | here `app.ts:15661-15669`; PLUGINS-449 `app.ts:17795-17797`, `app.ts:15665-15668` (missing). also PLUGINS-450 |
| APPC-323 | DUP PLUGINS-452 | here `app.ts:15673-15697`; PLUGINS-452 `app.ts:15673-15700`, `skills_import.ts:64-97`, `dev.ts:6475-6490` (missing). also PLUGINS-453 |
| APPC-324 | MISSING (APPC-S16) | `app.ts:15710-15761` |
| APPC-325 | MISSING (APPC-S16) | `app.ts:15716-15718` |
| APPC-326 | MISSING (APPC-S14) | `app.ts:15783-15815` |
| APPC-327 | MISSING (APPC-S14) | `app.ts:15797-15801` |
| APPC-328 | MISSING (APPC-S14) | `app.ts:15822-15866`, `app.ts:15901-15908`, `app.ts:15952-15972` |
| APPC-329 | MISSING (APPC-S14) | `app.ts:15961-15967`, `app.ts:15975-15988` |
| APPC-330 | DUP CHAT-079 | here `app.ts:15854-15860`; CHAT-079 `speech_queue.ts:94-98`, `app.ts:15854-15860` (missing) |
| APPC-331 | MISSING (APPC-S14) | `app.ts:15869-15882` |
| APPC-332 | DUP CHAT-080 | here `app.ts:15887-15893`; CHAT-080 `speech_queue.ts:121`, `app.ts:15862` (missing) |
| APPC-333 | MISSING (APPC-S14) | `app.ts:15918-15947` |
| APPC-334 | DUP CHAT-088 | here `app.ts:16004-16053`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-335 | DUP CHAT-088 | here `app.ts:16040-16054`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-336 | DUP CHAT-088 | here `app.ts:16057-16092`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-337 | DUP CHAT-088 | here `app.ts:16085-16090`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-338 | DUP CHAT-088 | here `app.ts:16084`, `app.ts:16095-16102`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-339 | DUP CHAT-077 | here `app.ts:16083`; CHAT-077 `speech_queue.ts:74-83`, `app.ts:19956` (missing) |
| APPC-340 | DUP CHAT-088 | here `app.ts:16123-16129`; CHAT-088 `voice_eq.ts:131-132`, `app.ts:16070-16100` (missing) |
| APPC-341 | MISSING (APPC-S15) | `app.ts:16104-16118` |
| APPC-342 | DUP CHAT-078 | here `app.ts:16119-16122`; CHAT-078 `speech_queue.ts:62`, `app.ts:15861` (missing) |
| APPC-343 | MISSING (APPC-S15) | `app.ts:16250-16304` |
| APPC-344 | MISSING (APPC-S15) | `app.ts:16172` |
| APPC-345 | MISSING (APPC-S15) | `app.ts:16173-16174`, `app.ts:16276` |
| APPC-346 | MISSING (APPC-S15) | `app.ts:16175-16176`, `app.ts:16278` |
| APPC-347 | MISSING (APPC-S15) | `app.ts:16155-16161`, `app.ts:16289-16293` |
| APPC-348 | MISSING (APPC-S15) | `app.ts:16157-16161`, `app.ts:16282-16287` |
| APPC-349 | MISSING (APPC-S15) | `app.ts:16169-16180` |
| APPC-350 | MISSING (APPC-S15) | `app.ts:16141-16150`, `app.ts:16294-16299` |
| APPC-351 | MISSING (APPC-S15) | `app.ts:16142-16143`, `app.ts:16182-16183` |
| APPC-352 | MISSING (APPC-S15) | `app.ts:16184`, `app.ts:16301` |
| APPC-353 | MISSING (APPC-S15) | `app.ts:16184`, `app.ts:16302` |
| APPC-354 | MISSING (APPC-S15) | `app.ts:16206-16217` |
| APPC-355 | MISSING (APPC-S14) | `app.ts:16195-16203` |
| APPC-356 | IN-RUST, propose `partial` | `lucid-ui/src/areas/settings/cards/voice.rs:320` raises "Couldn't save the voice setting" with the same text. Gap: no test drives the failed save, no after still, and the composer popover that also uses it is not ported |
| APPC-357 | MISSING (APPC-S15) | `app.ts:16245` |
| APPC-358 | DUP CHAT-060 | here `app.ts:16311-16330`; CHAT-060 `dictation_mic.ts:250-290` (missing). voice-approval part is CHAT-082 |
| APPC-359 | DUP CHAT-075 | here `app.ts:16318-16323`; CHAT-075 `app.ts:16310-16325` (missing) |
| APPC-360 | MISSING (APPC-S16) | `app.ts:16331-16436` |
| APPC-361 | MISSING (APPC-S16) | `app.ts:16336`, `app.ts:16478` |
| APPC-362 | MISSING (APPC-S16) | `app.ts:16451-16483` |
| APPC-363 | MISSING (APPC-S16) | `app.ts:16479-16482` |
| APPC-364 | MISSING (APPC-S16) | `app.ts:16454-16458` |
| APPC-365 | MISSING (APPC-S16) | `app.ts:16343-16350` |
| APPC-366 | DUP CHAT-197 | here `app.ts:16346`, `app.ts:16612`; CHAT-197 `app.ts:16345` (missing) |
| APPC-367 | MISSING (APPC-S16) | `app.ts:16352-16360`, `app.ts:16516` |
| APPC-368 | MISSING (APPC-S16) | `app.ts:16366`, `app.ts:16629-16670` |
| APPC-369 | MISSING (APPC-S16) | `app.ts:16367`, `app.ts:16672-16678` |
| APPC-370 | MISSING (APPC-S16) | `app.ts:16368`, `app.ts:16681-16686` |
| APPC-371 | MISSING (APPC-S16) | `app.ts:16369`, `app.ts:16688-16693` |
| APPC-372 | MISSING (APPC-S16) | `app.ts:16692-16706` |
| APPC-373 | MISSING (APPC-S16) | `app.ts:16377` |
| APPC-374 | DUP CHAT-195 | here `app.ts:16378`; CHAT-195 `app.ts:16374`, `loop_budget.ts:25-52`, `acp_backend.ts:2523-2527` (missing) |
| APPC-375 | MISSING (APPC-S16) | `app.ts:16379-16383`, `app.ts:16710-16735` |
| APPC-376 | MISSING (APPC-S16) | `app.ts:16384-16388`, `app.ts:16441` |
| APPC-377 | IN-RUST, propose `partial` | `lucid-ui/src/areas/fleet/shots/automations.rs:434-452` Schedule select in the Fleet > Automations panel; test `lucid-ui/tests/fleet_shots.rs` `save_creates_disabled_automation_or_warns`; still `FLEET-613-after-*`. Gap: no "Run once now" choice (it belongs to the unported goal modal) |
| APPC-378 | IN-RUST, propose `partial` | `lucid-ui/src/areas/fleet/shots/automations.rs:455-474` (button, "Add a goal") and `:333-350` ("Automation saved" / "Could not save"); test `lucid-ui/tests/fleet_shots.rs` `save_creates_disabled_automation_or_warns`; stills `docs/parity/evidence/FLEET-613-after-{lucid-dark,lucid-light}-{narrow,wide}.png` show the button. Gap: it is in the Fleet > Automations panel, not the goal modal (FLEET-613 is `partial` for the same reason) |
| APPC-379 | MISSING (APPC-S17) | `app.ts:16405-16413`, `app.ts:16545-16549` |
| APPC-380 | MISSING (APPC-S17) | `app.ts:16526-16543` |
| APPC-381 | MISSING (APPC-S17) | `app.ts:16521-16531` |
| APPC-382 | MISSING (APPC-S17) | `app.ts:16551-16580` |
| APPC-383 | MISSING (APPC-S16) | `app.ts:16581-16587` |
| APPC-384 | DUP CHAT-196 | here `app.ts:16740-16764`; CHAT-196 `app.ts:16740-16764`, `loop_estimate.ts:32-71` (missing) |
| APPC-385 | DUP CHAT-193 | here `app.ts:16599-16608`; CHAT-193 `app.ts:16599-16608`, `goal_memory.ts:204-237` (missing) |
| APPC-386 | DUP CHAT-203 | here `app.ts:16769-16795`, `app.ts:16471-16477`; CHAT-203 `app.ts:16769-16800`, `loop_runlog.ts:127-173` (missing) |
| APPC-387 | DUP CHAT-204 | here `app.ts:16798-16815`; CHAT-204 `app.ts:16801-16818`, `goal_memory.ts:94-123` (missing) |
| APPC-388 | DUP CHAT-205 | here `app.ts:16821-16845`; CHAT-205 `app.ts:16821-16845` (missing) |
| APPC-389 | DUP CHAT-197 | here `app.ts:17468-17505`; CHAT-197 `app.ts:16345` (missing) |
| APPC-390 | DUP CHAT-198 | here `app.ts:17507-17527`; CHAT-198 `app.ts:17506-17533`, `loop_preflight.ts:63-215` (missing) |
| APPC-391 | DUP CHAT-199 | here `app.ts:17528-17537`; CHAT-199 `app.ts:17534-17543`, `loop_preflight.ts:102-121` (missing) |
| APPC-392 | MISSING (APPC-S18) | `app.ts:17138-17205` |
| APPC-393 | MISSING (APPC-S18) | `app.ts:17149-17150` |
| APPC-394 | MISSING (APPC-S18) | `app.ts:17152-17159`, `app.ts:17207-17227` |
| APPC-395 | DUP WORKSPACE-340 | here `app.ts:17161`, `app.ts:17294-17305`; WORKSPACE-340 `app.ts:17162`, `app.ts:17290-17304` (missing) |
| APPC-396 | DUP WORKSPACE-335 | here `app.ts:17250-17291`; WORKSPACE-335 `app.ts:17257-17263` (missing). also WORKSPACE-336, -337 |
| APPC-397 | DUP WORKSPACE-338 | here `app.ts:17256-17262`; WORKSPACE-338 `app.ts:17255-17262`, `repo_collect.ts:111-123` (missing) |
| APPC-398 | DUP WORKSPACE-339 | here `app.ts:17166`, `app.ts:17273-17277`; WORKSPACE-339 `app.ts:17166`, `app.ts:17247-17249`, `app.ts:17273-17277` (missing) |
| APPC-399 | DUP WORKSPACE-341 | here `app.ts:17168-17170`, `app.ts:17307-17326`; WORKSPACE-341 `app.ts:17169-17170`, `app.ts:17306-17322`, `repo_collect.ts:126-146` (missing). also WORKSPACE-342 |
| APPC-400 | DUP WORKSPACE-343 | here `app.ts:17171`; WORKSPACE-343 `app.ts:17172`, `repo_collect.ts:260-269` (missing) |
| APPC-401 | MISSING (APPC-S18) | `app.ts:17172` |
| APPC-402 | MISSING (APPC-S18) | `app.ts:17174` |
| APPC-403 | MISSING (APPC-S18) | `app.ts:17424-17458` |
| APPC-404 | MISSING (APPC-S18) | `app.ts:17415-17422` |
| APPC-405 | MISSING (APPC-S18) | `app.ts:17179`, `app.ts:17330-17338` |
| APPC-406 | MISSING (APPC-S18) | `app.ts:17180`, `app.ts:17339-17347` |
| APPC-407 | DUP RUNTIME-494 | here `app.ts:17186`, `app.ts:17353-17411`; RUNTIME-494 `report_store.ts:40-61`, `dev.ts:3646-3650` (missing) |
| APPC-408 | DUP RUNTIME-495 | here `app.ts:17368-17389`; RUNTIME-495 `report_store.ts:63-69`, `dev.ts:3652-3656` (missing) |
| APPC-409 | MISSING (APPC-S19) | `app.ts:17377`, `app.ts:17390-17394`, `app.ts:16855` |
| APPC-410 | MISSING (APPC-S19) | `app.ts:17378`, `app.ts:17393` |
| APPC-411 | MISSING (APPC-S19) | `app.ts:17379`, `app.ts:17395` |
| APPC-412 | DUP RUNTIME-496 | here `app.ts:17373`, `app.ts:17396`; RUNTIME-496 `report_store.ts:71-79`, `dev.ts:3660-3664` (missing) |
| APPC-413 | DUP RUNTIME-497 | here `app.ts:17371`, `app.ts:17397`; RUNTIME-497 `report_store.ts:80-81`, `dev.ts:3665-3669` (missing) |
| APPC-414 | DUP RUNTIME-498 | here `app.ts:17372`, `app.ts:17398-17402`; RUNTIME-498 `report_store.ts:82-87`, `dev.ts:3670-3674` (missing) |
| APPC-415 | MISSING (APPC-S19) | `app.ts:16866-16886` |
| APPC-416 | DUP RUNTIME-495 | here `app.ts:17092-17136`; RUNTIME-495 `report_store.ts:63-69`, `dev.ts:3652-3656` (missing) |
| APPC-417 | MISSING (APPC-S19) | `app.ts:17098`, `app.ts:17128-17131` |
| APPC-418 | MISSING (APPC-S19) | `app.ts:17118-17124` |
| APPC-419 | MISSING (APPC-S19) | `app.ts:17099-17100`, `app.ts:17132-17133` |
| APPC-420 | MISSING (APPC-S19) | `app.ts:17101`, `app.ts:17127`, `app.ts:17073-17090` |
| APPC-421 | MISSING (APPC-S19) | `app.ts:17102`, `app.ts:17134` |
| APPC-422 | MISSING (APPC-S19) | `app.ts:17105`, `app.ts:17111-17116` |
| APPC-423 | MISSING (APPC-S19) | `app.ts:16998-17018`, `app.ts:16901-16960` |
| APPC-424 | MISSING (APPC-S19) | `app.ts:16988-16996`, `app.ts:17010-17011` |
| APPC-425 | MISSING (APPC-S19) | `app.ts:16839-16844`, `app.ts:17126`, `app.ts:17135` |

## Slices for the MISSING rows

Size: S under 200 lines of Rust, M 200 to 600, L over 600 (estimates). `app.ts` is `desktop/renderer/app.ts`.

| Slice | Title | Rows (APPC-) | TS sources | Engine routes | Rust area and files | Depends on | Acceptance test | Size |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| APPC-S01 | Preview tabs: Yours, Agent and Ask Lucid tabs with badges | 001-004, 020-022, 027 | `app.ts:11703-11724` `switchPrevLane`, `:11874`, `:11896-11924`, `:11964`; `preview_tabs.ts` | `/api/preview/file` | `areas/preview/{mod,view}.rs`, `preview_tabs.rs` (ported, only `unquote` is called) | Twins WORKSPACE-198..205 and ASK-092 (same strip, build together) | Agent load while on Yours badges the Agent tab and keeps the view; clicking it shows the page and clears the dot | M |
| APPC-S02 | Preview device viewports | 006-012 | `app.ts:11729-11803`, `:11937` | none | `areas/preview/{view,mod}.rs` | S01; web view for HTML pages | Pick Phone (Portrait): frame is 390x844 fit-scaled on every tab, button reads the device and is highlighted | S |
| APPC-S03 | Preview markup overlay (pen, rectangle, text, colours, clear) | 095-103 | `app.ts:12915-13011` | none | new `areas/preview/markup.rs` | S01; useful with WORKSPACE-066 (Screenshot to chat) | Draw a rectangle over an image, resize the panel: the drawing stays; loading another file clears it | M |
| APPC-S04 | Preview Browse button | 104 | `app.ts:13013-13019` | none | `areas/preview/view.rs` `path_row`, `lucid-shell/src/os/dialogs.rs` | none | Browse opens the native picker with the listed types and the chosen file renders | S |
| APPC-S05 | Send the preview to phone guests | 107-108 | `app.ts:13079-13089`, `:13120-13143` | `/api/collab/preview`, `/api/preview/probe` | `areas/preview`, `areas/remote` | Preview capture (SHELL-089), a live share, COLLAB-032/041/042 | With a share live, Send to phone toasts "Preview sent to phone" and the image has no toast in it; without one, "Start a share first" | S |
| APPC-S06 | Session recovery on launch: reconnect banners and settling a stale thread | 191, 194-195 | `app.ts:13940-14011` | `/api/chat/status`, `/api/chat/attach`, `/api/fleet/promoted`, `/api/session` | `areas/chat/{mod,session}.rs`, `lucid-api/src/fleet.rs` `fleet_promoted` | CHAT-131/132 (same function) | Launch with a promoted fleet agent shows the reopen banner; a turn that ended while on a lane is settled on return | M |
| APPC-S07 | Security inspector panel: intro, chips, live-block list, memory gauge, audit accordions | 216-217, 220, 222-223, 227-229 | `app.ts:14406-14505` | `/api/security`, `/api/security/approve` | new security area in the shell inspector (`shell/mod.rs:263` is a placeholder); `areas/settings/security/{sec_review,sandbox_panel}.rs` hold the ported logic | Twins SECURITY-090, -127, -129, -266..271 | With one quarantined block the panel lists it; Dismiss moves it to the dismissed list, still blocked | L |
| APPC-S08 | Developer Logs panel | 230-238, 243 | `app.ts:14519-14599`, `:14636` | `/api/dev` | new logs area; rail entry gated on developer mode | Twins SETTINGS-386, -388..393, SECURITY-240/241 | Developer mode on shows the Logs rail button; the panel lists gate decisions and turn transcripts | L |
| APPC-S09 | Memory inspector panel: cost ledger, context window, cache, compaction, provider budget, memory layers | 250-253, 259-263, 265-266, 269-271 | `app.ts:14662-14825` | `/api/memory`, `/api/budget`, `/api/usage`, `/api/code-activity`, `/api/ratelimits` | new memory area in the shell inspector; `lucid-api/src/personal.rs` `MemorySnapshot` | Twins SECURITY-243..247, CHAT-175, RUNTIME-475/476 | After one turn the panel shows spend, context gauge and cache savings from a fixture `/api/memory` | L |
| APPC-S10 | Status bar segments, data polling and budget toasts | 274, 276, 290, 292, 294, APPD-669 | `app.ts:14839-14875`, `:15193-15274`, `:23285` | `/api/usage`, `/api/budget`, `/api/ratelimits`, `/api/security`, `/api/memory` | `shell/mod.rs` `status` (placeholder), `areas/settings/security/{token_meter,budget_gate,usage_meter_seg}.rs` | S07, S09 for the polled panels; twins SETTINGS-099/395, CHAT-174 | Context ring shows % with tooltip; a fixture crossing 90% toasts "budget almost spent" once; the window becoming visible refreshes data, status and sessions at once (the session list alone is WORKSPACE-505) | M |
| APPC-S11 | DoD consent banner and CUI / Search session mode | 295-300 | `app.ts:15310-15385` | `/api/session-mode` | `shell/mod.rs` titlebar, `areas/settings/security/gov_onboarding.rs` | AskSage lockdown setting (SETTINGS-094) | Under lockdown launch shows the DoD modal (Esc does not close it); toggling to Search asks first | M |
| APPC-S12 | Sidebar collapse toggle | 307 | `app.ts:15447-15452` | none | `shell/mod.rs` rail and `areas/repo_git` sessions list | SHELL-265 (palette entry) | Hamburger hides the sessions list, survives restart | S |
| APPC-S13 | User slash commands: /command interview, send and skill modes, agent-created commands | 317-320 | `app.ts:15599-15652` | `/api/usercommand`, `/api/skill` | `areas/chat/composer` | FLEET-568, PLUGINS-447..456 | A saved send-mode command expands `$1` and `$ARGS`; an agent-created one toasts "Created /name" | M |
| APPC-S14 | Read replies aloud: button, auto-speak, digest, conversation toggle, thinking cues | 326-329, 331, 333, 355 | `app.ts:15783-15988`, `:16195-16203` | `/api/tts/speak`, `/api/voice/digest` | `areas/chat`, new speech queue on `lucid-audio` | CHAT-076..081 (same queue) | Read aloud on a reply shows spinner then Stop; turning auto-speak off silences it | L |
| APPC-S15 | Composer voice chip and popover | 341, 343-354, 357 | `app.ts:16104-16304` | `/api/voices`, `/api/voice-settings` | `areas/chat/composer`, reuse `areas/settings/cards/voice.rs` engine and voice lists | S14; SETTINGS-353/354 | Chip opens the popover; picking an engine reloads voices and the Settings card follows | M |
| APPC-S16 | Goal loop modal: guided and advanced steps, run-with pickers, checker, risk dial, run | 324-325, 360-365, 367-373, 375-376, 383 | `app.ts:15710-15761`, `:16331-16596`, `:16612-16735` | `/api/goal`, `/api/checker-model`, `/api/automations`, `/api/config` | new `areas/chat/goal.rs`; reuse `areas/fleet/shots/automations.rs` for the schedule step | CHAT-192..205 (same modal) | Open the modal, fill goal and verify command, Run loop starts a `/api/goal` stream; empty goal warns "Add a goal" | L |
| APPC-S17 | Engineering Update inside the goal modal | 379-382 | `app.ts:16405-16413`, `:16521-16580` | `/api/brief`, `/api/brief/audio`, `/api/voices` | `areas/chat/goal.rs` | S16 | Generate shows counts and brief; with a TTS provider it offers Download | S |
| APPC-S18 | Engineering Reports panel: role, audio, period, generate, rollup, security exports | 392-394, 401-406 | `app.ts:17138-17227`, `:17330-17347`, `:17415-17458` | `/api/brief`, `/api/brief/audio`, `/api/brief/poam`, `/api/brief/ckl`, `/api/eval/rollup`, `/api/report/repos` | new reports area with a rail entry | WORKSPACE-334..343 (repo picker), RUNTIME-494 (list) | Generate over a fixture repo shows the saved brief preview and adds it to the list | L |
| APPC-S19 | Report viewer and row actions: copy, download, KG push, listen, print, charts, NotebookLM | 409-411, 415, 417-425 | `app.ts:16855-17136`, `:17373-17399` | `/api/report`, `/api/report/to-kg`, `/api/tts/speak` | reports area viewer; `lucid-ui-kit` markdown | S18; RUNTIME-495..498; S14 for Listen | Open a saved brief: rendered markdown with charts, Copy toasts "Copied", Esc closes | L |
| APPC-S20 | Knowledge popover from the composer "+" | 304-306 | `app.ts:15403-15417` `openKnowledgeMenu` | none (the two items open existing flows) | `areas/chat/composer/mod.rs` (today "+" > Knowledge opens the panel directly, `:316`) | the KG import flow (`importKgFlow`); twin ASK-041 (same popover from Ask Lucid's "+") | "+" > Knowledge opens a popover at "+"; "Add an Obsidian vault or folder…" starts the import, "Open the Knowledge panel" opens it, Esc and an outside click close it | S |
