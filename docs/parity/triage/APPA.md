# APPA triage

**Rule for applying this table:** a `DUP` of a `parity` row is closed only after a named check; a target row that is narrower gets a "carry" note. Carry notes here cover the rows the PR #1092 review compared; the other `DUP` rows were not compared for this.

Scope: the 640 APPA rows of [`../inventory.md`](../inventory.md) marked `missing` (624) or `partial` (16), read at
`staging/rust-integration` d19c2619. The 5 deferred APPA rows are left alone. No status changes here; the lead applies them.

## Counts

| Verdict | Rows |
|---|---|
| DUP | 401 |
| IN-RUST | 108 |
| MISSING | 131 |
| Total | 640 |

IN-RUST proposals: 29 `parity`, 79 `partial`. DUP targets by their status today: 1 `deferred (ADR-R004)`, 267 `missing`, 49 `parity`, 84 `partial`. A `DUP` naming several rows (`A + B`) closes only when all of them are done and counts under the least done.

## How verdicts were chosen

- A row that a non-APPA area also lists is `DUP`, even when Rust already has it; the evidence then says where.
  Rows with their own APPA after still (098, 254, 289 and the like) are `IN-RUST`.
- `DUP` never points at APPB, APPC or APPD, so that sibling triage cannot make two rows point at each other. Where the
  only twin is there, the APPA row is `MISSING` and its note names the twin, which should point back here.
- `IN-RUST` means the app can reach the code. Code with no caller (`gov_onboarding.rs`, `guides/link.rs`,
  `preview_tabs.rs`, `meetings.rs`) is not counted.
- `parity` is proposed only with code, a test and an after still that shows the feature. A still named after another
  row (for example `APPA-333-after-*`) is one that shows this row too.

## Things the lead should know

- `areas/creator`, `onboarding`, `remote`, `orbit`, `mascot`, `viz`, `kgw`, `design` are `NotPorted`; their rail
  entries show a "not ported" note.
- `areas/chat/PORTING.md` lists APPA-215 (paste an image) as done; there is no clipboard file paste, only drop.
- Many chat rows are built and tested but still `missing` under both APPA and CHAT ids. The DUP evidence names the test,
  so the CHAT rows can be updated from this table.
- APPA-046 (Trainer button) and APPA-162 (Games submenu) look like deferrals under ADR-R004, not work.
- Stills `APPA-394-after-*` show the lost-connection phase but not the Reconnect button.

## Missing slices

24 slices over 131 rows. Sizes are non-test Rust lines, a guess: S under 200, M 200 to 500, L over 500.

| Slice | Title | Rows (APPA-) | TS sources | Engine routes | Rust area and files | Depends on | Acceptance test | Size |
|---|---|---|---|---|---|---|---|---|
| APPA-S01 | Title bar shows the model and the context window it has | 009-010, 016 | `desktop/renderer/app.ts` 351, 435-471, 493-495 | `/api/config`, `/api/setConfig`, `/api/model/chosen`, `/api/usage` | `areas/providers/picker.rs` (titlebar_chip_ui), `areas/chat/hud.rs` | SETTINGS-543 picker work; none hard | Shell test: badge shows the default before `/api/config` answers, then the picked model with its context size; a click opens the picker | M ~300 |
| APPA-S02 | Inspector: Security, Memory and Resources tabs, collapsible to a rail | 012, 041, 110-115, 117, 501-502, 505-506, 509-510 | `desktop/renderer/app.ts` 343, 478, 542, 653-668, 4633-4652, 4662-4667, 4676-4686, 4705-4706 | `/api/security`, `/api/security/ack`, `/api/memory`, `/api/budget`, `/api/ratelimits`, `/api/dev`, `/api/creator/resources` | new `areas/inspector/`, `shell/mod.rs` (replaces the placeholder panel) | SECURITY, CREATOR-234..246 widgets | Shell test: each tab loads behind a skeleton, keeps scroll across a poll, drags to resize, collapses and expands | L ~900 |
| APPA-S03 | Collapsed inspector shows live metric tiles | 511-518, 523 | `desktop/renderer/app.ts` 4738-4750, 4766-4781 | `/api/usage`, `/api/code-activity`, `/api/security`, `/api/memory` | `areas/inspector/tiles.rs` | S02; FLEET-687 jobs tile moves here | Test: tiles render from fixtures, "lines" counts only after a click, a changed value marks its tile once | M ~400 |
| APPA-S04 | Sessions sidebar: toggle, resize, collapse on first prompt | 013, 038, 063 | `desktop/renderer/app.ts` 480, 539, 577 | none | `shell/mod.rs`, `areas/repo_git/` | owner call: Rust shows sessions as a main view, not a sidebar | Shell test: rail toggle hides and shows the list, drag changes its width, the first Send collapses it once | M ~300 |
| APPA-S05 | Rail and title bar open the command palette | 023, 055 | `desktop/renderer/app.ts` 513, 559 | none | new `areas/palette/`, `shell/mod.rs` | SHELL-249..272 (palette rows) | Test: title-bar pill and rail button open the palette and Esc closes it | S ~100 on top of the palette |
| APPA-S06 | CUI mode: CUI/Search toggle and banner under lockdown | 022, 090 | `desktop/renderer/app.ts` 507-510, 591-593 | `/api/session-mode`, `/api/managed` | `shell/mod.rs`, `areas/chat/mod.rs` | SETTINGS-094 lockdown toggle | Test: under lockdown the toggle posts the mode and the banner shows only in CUI mode | S ~180 |
| APPA-S07 | Immersive LUCID Agent stage | 034, 089, 617-618 | `desktop/renderer/app.ts` 529, 586-589, 5616-5635 | `/api/settings` (role) | new `areas/stage/` (mascot is NotPorted), `shell/mod.rs` | role picker (SHELL-286), mascot art | Shell test: lucid-agent role hides rails, Esc parks with a toast, the Stage chip returns, left edge peeks the rail | L ~600 |
| APPA-S08 | Run report from a finished turn, and the Reports rail entry | 050, 274-277 | `desktop/renderer/app.ts` 552, 2143-2151, 2162-2166 | `/api/eval/report`, `/api/report`, `/api/reports` | `areas/chat/views/` (footer), new `areas/reports/` | RUNTIME saved briefs | Test: a tool-using turn shows "N steps · M files" and Generate; the link opens the saved brief; failure toasts and restores the button | L ~700 |
| APPA-S09 | Share session from the rail | 051 | `desktop/renderer/app.ts` 553 | `/api/collab/start`, `/api/collab/status`, `/api/collab/stop` | new `areas/share/` over `lucid-relay-client` | COLLAB share rows (dock) | Test: rail button opens the share dock and the dot follows live state | S ~150 on top of the dock |
| APPA-S10 | Creator Studio opens from the rail with its library | 052, 124 | `desktop/renderer/app.ts` 555, 699-705 | `/api/creator/registry`, `/api/creator/library` | `areas/creator/` (today NotPorted) | CREATOR rows | Test: rail entry opens a panel with Close; no "not ported" note | M ~300 for the frame |
| APPA-S11 | Developer Logs view | 053 | `desktop/renderer/app.ts` 556 | `/api/dev` | new `areas/logs/` | SETTINGS-386 developer mode | Test: rail entry appears only with developer mode on and lists events | M ~300 |
| APPA-S12 | Trainer rail button | 046 | `desktop/renderer/app.ts` 548 | none | `shell/mod.rs` | APPA-180 deferred (ADR-R004) | Owner decision first: defer with the stage, or build | S |
| APPA-S13 | Message actions, code copy, sent images and keyboard scroll | 206-207, 210, 227, 231 | `desktop/renderer/app.ts` 1136, 1149-1157, 1303-1325, 1414-1422 | none (`/api/attachments` already wired) | `areas/chat/transcript.rs`, `lucid-ui-kit/src/markdown` | none | chat test: hover shows Copy and Save .md; code block has Copy; a sent image stays in the turn; PageUp/Down scroll the thread | M ~350 |
| APPA-S14 | Read replies aloud from the chat composer | 101, 208, 353-354 | `desktop/renderer/app.ts` 627, 1135, 3116-3120 | `/api/tts/speak`, `/api/voice-settings`, `/api/voices` | `lucid-audio`, `areas/chat/` | CHAT-076..081 voice rows | Test with fake engine and player: button picks engine and voice, per-reply Read aloud plays, a new turn stops it | L ~700 |
| APPA-S15 | Live activity window and tool drilldown | 244, 248, 251, 272, 288, 337 | `desktop/renderer/app.ts` 1660-1738, 1830-1850, 2118-2134, 2195-2212, 2927-2944 | `/api/chat` stream only | `areas/chat/views/steps.rs`, `views/answer.rs`, `hud.rs` | CHAT-111/139 drilldown | chat test: head shows the live step and count, long call shows elapsed, turn end collapses to the summary, a chip click opens its detail | M ~450 |
| APPA-S16 | Agent process died: restart it from the chat | 304-306, 339 | `desktop/renderer/app.ts` 2485-2509, 2844 | `/api/recovery/recover` | `areas/chat/turn_end.rs`, `hud.rs`, `Engine` contract in `areas/mod.rs` | COLLAB-219 stuck row | chat test: startup failure card and dead-agent line each show Restart agent; success and failure toasts | M ~300 |
| APPA-S17 | Send guards, startup grace and small dismissals | 309, 311, 316-317, 377, 408, 500 | `desktop/renderer/app.ts` 2535-2542, 2566-2582, 2704, 2714, 3286-3299, 3721, 4566 | `/api/chat/status`, `/api/chat/cancel`, `/api/goal/cancel`, `/api/settings` | `areas/chat/mod.rs`, `composer/mod.rs` | 408 needs a goal loop; 377 needs a cross-area event | chat tests per row: blocked send toasts, no Reconnect in the first 60 s, after it a failed probe with an empty thread shows the composer Reconnect button and a click re-probes and hides it, outside click closes Check-in | M ~250 |
| APPA-S18 | Slash commands in the composer | 322-325, 382 | `desktop/renderer/app.ts` 2728-2755, 3313 | `/api/commands`, `/api/usercommand`, `/api/skill/activated`, `/api/figma/import` | new `areas/chat/slash.rs` | skills registry (PLUGINS) | chat test: /skill activates without a turn, /figma opens the form, inline commands expand | M ~450 |
| APPA-S19 | Queue chooser when sending during a turn | 486-491 | `desktop/renderer/app.ts` 4512-4523, 4537-4545 | `/api/interject`, `/api/chat` | `areas/chat/views/queue.rs`, `queue.rs` | none (model already ported) | chat test: Enter mid-turn shows the chooser; Queue stages with attachments; Push interjects; X restores the text | S ~200 |
| APPA-S20 | Drive a Fleet lane from the main composer | 218, 331, 356, 396, 407, 432, 455, 457-458, 462, 464-465, 467, 469-472, 474-478, 481 | `desktop/renderer/app.ts` 1188, 2798-2811, 3138-3147, 3391, 3713-3718, 3840-3854, 4163-4167, 4174-4187, 4203-4206, 4221-4225, 4235-4239, 4283, 4296-4340, 4348-4355, 4367-4371, 4418-4436, 4461-4472 | `/api/fleet/promote`, `/api/fleet/demote`, `/api/fleet/watch`, `/api/fleet/prompt`, `/api/fleet/cancel`, `/api/fleet/transcript` | `areas/chat/` (new `lane.rs`), `areas/fleet/` | FLEET-067, CHAT-041..048; ShellEvent variant | test with fake engine: attach loads the lane transcript and live turn, send goes to the lane, detach restores chips and files | L ~1100, split: attach/detach, live watch, reconnect |
| APPA-S21 | Preview header and tab controls | 149, 151-152, 156-159, 164, 168-169, 175, 178 | `desktop/renderer/app.ts` 766, 775-786, 799-809, 817, 824-829 | `/api/preview/file`, `/api/preview/serve`, `/api/preview/image` | `areas/preview/`, `preview_tabs.rs`, `lucid-webview` | HTML rendering in a webview (178) gates markup and device view | preview test per control; an HTML file renders in a frame | L ~900 |
| APPA-S22 | Meetings panel: resize, refresh, close | 142, 144-145 | `desktop/renderer/app.ts` 748-754 | `/api/meetings`, `/api/meetings/detail` | new `areas/meetings/` over `meetings.rs` (model only) | COLLAB-221..228 (the panel) | test: Refresh re-reads the open meeting, Close returns to chat, edge drag resizes | S ~100 on top of the panel |
| APPA-S23 | Provider cards show subscription budgets | 558-560, 569 | `desktop/renderer/app.ts` 5027-5044, 5260 | `/api/auth`, `/api/usage/limits`, `/api/budget`, `/api/guides` | `areas/providers/hub_ui.rs` | a route that gives the hub the budget snapshot; PLAY-011 for the guide toast | hub test: connected OAuth card shows used/remaining/reset or the unknown state; missing guide toasts | M ~250 |
| APPA-S24 | First-run work email prompt and onboarding order | 594-596, 600 | `desktop/renderer/app.ts` 5341-5401 | `/api/settings`, `/api/managed` | new `areas/onboarding/` (today NotPorted) | SHELL-286..291, SECURITY-254..265 (mount `gov_onboarding.rs`) | shell test: fresh settings walk role, email, gov, provider, tour; managed policy removes Skip | M ~400 |

## Rows

`DUP` evidence: the APPA location, then the location of the row that covers it, both as the inventory cites them.

| Row | Verdict | Evidence |
|---|---|---|
| APPA-001 | DUP SHELL-314 | APPA `desktop/renderer/app.ts:162-163` = SHELL-314 `desktop/renderer/update_card.ts:214-219`, `desktop/renderer/app.ts:163`; SHELL-314 is missing |
| APPA-002 | DUP SHELL-331 | APPA `desktop/renderer/app.ts:288-321` = SHELL-331 `desktop/renderer/app.ts:7128-7144`, `desktop/renderer/theme.ts:220-224`; SHELL-331 is partial |
| APPA-003 | DUP SHELL-320 | APPA `desktop/renderer/app.ts:286-287` = SHELL-320 `desktop/renderer/index.html:13`; SHELL-320 is missing |
| APPA-004 | DUP SHELL-322 | APPA `desktop/renderer/app.ts:325-329` = SHELL-322 `desktop/renderer/app.ts:7114`, `desktop/renderer/app.ts:322-328`; SHELL-322 is partial |
| APPA-005 | DUP WORKSPACE-460 | APPA `desktop/renderer/app.ts:318` = WORKSPACE-460 `desktop/renderer/ide_panel.ts:22-34`, `desktop/renderer/ide_panel.ts:55-65`; WORKSPACE-460 is parity |
| APPA-006 | DUP SHELL-361 | APPA `desktop/renderer/app.ts:305-317` = SHELL-361 `desktop/renderer/app.ts:316-323`, `desktop/renderer/theme.ts:90-169`; SHELL-361 is missing |
| APPA-007 | DUP SHELL-362 | APPA `desktop/renderer/app.ts:332-337` = SHELL-362 `desktop/renderer/app.ts:331-338`; SHELL-362 is missing |
| APPA-008 | DUP SHELL-391 | APPA `desktop/renderer/app.ts:299-307` = SHELL-391 `desktop/renderer/ui_prefs_store.ts:37-76`, `desktop/renderer/ui_pref_keys.ts:13-56`; SHELL-391 is partial |
| APPA-009 | MISSING | APPA-S01: title bar has no model badge (APPD-306 should point at this row) |
| APPA-010 | MISSING | APPA-S01: HUD takes size from usage events; no per-model table |
| APPA-011 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/picker.rs:125`; test `native/crates/lucid-ui/tests/providers_picker.rs:798 ::providers_picker_clean_model_name_suffixes`; no after still. Propose partial: no title bar badge; session rows only strip the anthropic/ prefix |
| APPA-012 | MISSING | APPA-S02 |
| APPA-013 | MISSING | APPA-S04 |
| APPA-014 | IN-RUST | `native/crates/lucid-ui/src/areas/settings/cards/workspace.rs:97`; test `native/crates/lucid-ui/tests/settings_workspace.rs:232 ::workspace_token_saves_to_the_vault_and_clones_with_it`; no after still. Propose partial: no still for the memory-only token (WORKSPACE-386 covers the field) |
| APPA-015 | IN-RUST | `native/crates/lucid-ui/src/shell/mod.rs:510`; test `native/crates/lucid-ui/tests/shell.rs:37 ::shell_lucid_dark_wide`; after still: APPA-333-after-* (title bar). Propose partial: wordmark text only, no pi mark |
| APPA-016 | MISSING | APPA-S01: twin APPD-306 should point here; SETTINGS-543 is the composer chip, another control |
| APPA-017 | DUP WORKSPACE-407 | APPA `desktop/renderer/app.ts:497` = WORKSPACE-407 `desktop/renderer/app.ts:496-497`, `desktop/renderer/repo_chip.ts:27-58`; WORKSPACE-407 is parity |
| APPA-018 | DUP SETTINGS-104 | APPA `desktop/renderer/app.ts:499` = SETTINGS-104 `desktop/asksage.ts:86-104`, `desktop/renderer/app.ts:15455-15473`; SETTINGS-104 is missing |
| APPA-019 | DUP PLUGINS-445 | APPA `desktop/renderer/app.ts:501` = PLUGINS-445 `desktop/renderer/app.ts:501`, `desktop/renderer/app.ts:15561-15566`; PLUGINS-445 is missing |
| APPA-020 | DUP SETTINGS-103 | APPA `desktop/renderer/app.ts:503` = SETTINGS-103 `desktop/asksage.ts:70`, `desktop/renderer/app.ts:15389-15399`; SETTINGS-103 is missing |
| APPA-021 | DUP SHELL-389 | APPA `desktop/renderer/app.ts:505` = SHELL-389 `desktop/renderer/app.ts:17760-17782`; SHELL-389 is missing |
| APPA-022 | MISSING | APPA-S06: twins APPC-296, APPD-331 should point here |
| APPA-023 | MISSING | APPA-S05: twin APPD-215 |
| APPA-024 | DUP SHELL-251 | APPA `desktop/renderer/app.ts:513` = SHELL-251 `desktop/renderer/ui.ts:232-237`, `desktop/renderer/ui.ts:317-318`; SHELL-251 is missing |
| APPA-025 | DUP SHELL-250 | APPA `desktop/renderer/app.ts:513` = SHELL-250 `desktop/renderer/ui.ts:313-316`; SHELL-250 is missing |
| APPA-026 | DUP SHELL-011 | APPA `desktop/renderer/app.ts:516-517` = SHELL-011 `desktop/preload.ts:25`, `desktop/renderer/app.ts:23027-23036`; SHELL-011 is missing |
| APPA-027 | DUP SHELL-011 | APPA `desktop/renderer/app.ts:519` = SHELL-011 `desktop/preload.ts:25`, `desktop/renderer/app.ts:23027-23036`; SHELL-011 is missing |
| APPA-028 | DUP SHELL-011 | APPA `desktop/renderer/app.ts:520` = SHELL-011 `desktop/preload.ts:25`, `desktop/renderer/app.ts:23027-23036`; SHELL-011 is missing |
| APPA-029 | DUP SHELL-011 | APPA `desktop/renderer/app.ts:521` = SHELL-011 `desktop/preload.ts:25`, `desktop/renderer/app.ts:23027-23036`; SHELL-011 is missing |
| APPA-030 | DUP SHELL-011 | APPA `desktop/renderer/app.ts:519-521` = SHELL-011 `desktop/preload.ts:25`, `desktop/renderer/app.ts:23027-23036`; SHELL-011 is missing |
| APPA-031 | DUP FLEET-516 | APPA `desktop/renderer/app.ts:525` = FLEET-516 `desktop/renderer/app.ts:525`, `desktop/renderer/app.ts:6103-6108`; FLEET-516 is missing |
| APPA-032 | IN-RUST | `native/crates/lucid-ui/src/shell/mod.rs:476`; test `native/crates/lucid-ui/tests/shell_mounts.rs:207 ::bell_shows_in_the_title_bar_and_opens_the_agent`; after still: APPA-032-mounted-bell-*, APPA-032-needs-you-bell-*. Propose partial: choosing an item opens Fleet but the composer cannot attach to the agent |
| APPA-033 | DUP ASK-002 | APPA `desktop/renderer/app.ts:528` = ASK-002 `desktop/renderer/app.ts:528`, `desktop/renderer/app.ts:19829`; ASK-002 is partial |
| APPA-034 | MISSING | APPA-S07: twin APPD-307 |
| APPA-035 | DUP SHELL-003 | APPA `desktop/renderer/app.ts:531` = SHELL-003 `desktop/main.ts:1579-1585`, `desktop/preload.ts:84-88`; SHELL-003 is missing |
| APPA-036 | DUP SHELL-004 | APPA `desktop/renderer/app.ts:532` = SHELL-004 `desktop/main.ts:1583`, `desktop/preload.ts:86`; SHELL-004 is missing |
| APPA-037 | DUP SHELL-005 | APPA `desktop/renderer/app.ts:533` = SHELL-005 `desktop/main.ts:1584`, `desktop/preload.ts:87`; SHELL-005 is missing |
| APPA-038 | MISSING | APPA-S04: twin APPD-500 |
| APPA-039 | IN-RUST | `native/crates/lucid-ui/src/shell/mod.rs:575 (rail loop)`; test `native/crates/lucid-ui/tests/repo_git_switch.rs:377 (clicks "Conversation")`; after still: APPA-333-after-* (rail). Propose parity |
| APPA-040 | DUP SECURITY-271 | APPA `desktop/renderer/app.ts:541` = SECURITY-271 `desktop/renderer/app.ts:15204-15218`; SECURITY-271 is missing |
| APPA-041 | MISSING | APPA-S02 |
| APPA-042 | DUP KNOWLEDGE-001 | APPA `desktop/renderer/app.ts:543` = KNOWLEDGE-001 `desktop/renderer/app.ts:543`, `desktop/renderer/app.ts:19193`; KNOWLEDGE-001 is missing |
| APPA-043 | DUP COLLAB-221 | APPA `desktop/renderer/app.ts:544` = COLLAB-221 `desktop/renderer/app.ts:544`, `desktop/renderer/app.ts:19194`; COLLAB-221 is missing |
| APPA-044 | DUP COLLAB-245 | APPA `desktop/renderer/app.ts:546` = COLLAB-245 `desktop/renderer/app.ts:546`, `desktop/renderer/remote_spokes_view.ts:137`; COLLAB-245 is missing |
| APPA-045 | IN-RUST | `native/crates/lucid-ui/src/shell/mod.rs:575 (rail loop)`; test `native/crates/lucid-ui/tests/shell.rs:82 ::rail_switches_main_area (generic rail loop)`; after still: APPA-333-after-* (rail). Propose partial: no live dot |
| APPA-046 | MISSING | APPA-S12: Trainer stage APPA-180 is deferred (ADR-R004): lead should decide whether to defer this button too |
| APPA-047 | DUP FLEET-526 | APPA `desktop/renderer/app.ts:549` = FLEET-526 `desktop/renderer/app.ts:549`, `desktop/renderer/app.ts:12391-12414`; FLEET-526 is partial |
| APPA-048 | DUP PLUGINS-416 | APPA `desktop/renderer/app.ts:550` = PLUGINS-416 `desktop/renderer/app.ts:550`, `desktop/renderer/app.ts:10000`; PLUGINS-416 is partial |
| APPA-049 | DUP PLUGINS-001 | APPA `desktop/renderer/app.ts:551` = PLUGINS-001 `desktop/renderer/app.ts:551`, `desktop/renderer/app.ts:19499`; PLUGINS-001 is partial |
| APPA-050 | MISSING | APPA-S08: twins APPC-392, APPD-300 |
| APPA-051 | MISSING | APPA-S09 |
| APPA-052 | MISSING | APPA-S10: rail shows "Creator Studio" but areas/creator/mod.rs:12 is NotPorted |
| APPA-053 | MISSING | APPA-S11 |
| APPA-054 | DUP SHELL-301 | APPA `desktop/renderer/app.ts:558` = SHELL-301 `desktop/renderer/about.ts:23-30`, `desktop/renderer/update_card.ts:71-77`; SHELL-301 is partial |
| APPA-055 | MISSING | APPA-S05: twin APPD-214; SHELL-249 is the palette itself |
| APPA-056 | DUP SETTINGS-161 | APPA `desktop/renderer/app.ts:560` = SETTINGS-161 `desktop/renderer/app.ts:560`, `desktop/renderer/app.ts:19185-19188`; SETTINGS-161 is partial |
| APPA-057 | DUP WORKSPACE-370 | APPA `desktop/renderer/app.ts:564` = WORKSPACE-370 `desktop/renderer/app.ts:21315`; WORKSPACE-370 is parity |
| APPA-058 | DUP WORKSPACE-584 | APPA `desktop/renderer/app.ts:567` = WORKSPACE-584 `desktop/renderer/app.ts:567`, `desktop/renderer/app.ts:21361`; WORKSPACE-584 is parity |
| APPA-059 | DUP WORKSPACE-602 | APPA `desktop/renderer/app.ts:568` = WORKSPACE-602 `desktop/renderer/app.ts:568`, `desktop/renderer/app.ts:21336`; WORKSPACE-602 is missing |
| APPA-060 | DUP APPA-038 | APPA `desktop/renderer/app.ts:569` = APPA-038 `desktop/renderer/app.ts:539`; APPA-038 is missing |
| APPA-061 | DUP WORKSPACE-517 | APPA `desktop/renderer/app.ts:573` = WORKSPACE-517 `desktop/renderer/app.ts:571-575`, `desktop/renderer/app.ts:21337-21339`; WORKSPACE-517 is parity |
| APPA-062 | DUP WORKSPACE-531 | APPA `desktop/renderer/app.ts:574` = WORKSPACE-531 `desktop/renderer/app.ts:574`, `desktop/renderer/app.ts:896`; WORKSPACE-531 is parity |
| APPA-063 | MISSING | APPA-S04 |
| APPA-064 | DUP WORKSPACE-501 | APPA `desktop/renderer/app.ts:860-863` = WORKSPACE-501 `desktop/renderer/app.ts:858-863`, `desktop/renderer/app.ts:1072`; WORKSPACE-501 is parity |
| APPA-065 | DUP WORKSPACE-493 | APPA `desktop/renderer/app.ts:850-857` = WORKSPACE-493 `desktop/sessions.ts:186-223`, `desktop/renderer/app.ts:866-891`; WORKSPACE-493 is parity |
| APPA-066 | DUP WORKSPACE-535 | APPA `desktop/renderer/app.ts:868` = WORKSPACE-535 `desktop/renderer/session_switch.ts:16-29`, `desktop/session_owner.ts:18-37`; WORKSPACE-535 is parity |
| APPA-067 | DUP WORKSPACE-534 | APPA `desktop/renderer/app.ts:870` = WORKSPACE-534 `desktop/renderer/app.ts:869-870`, `desktop/renderer/app.ts:884`; WORKSPACE-534 is partial |
| APPA-068 | DUP WORKSPACE-542 | APPA `desktop/renderer/app.ts:872` = WORKSPACE-542 `desktop/renderer/app.ts:872`; WORKSPACE-542 is parity |
| APPA-069 | DUP WORKSPACE-585 | APPA `desktop/renderer/app.ts:874` = WORKSPACE-585 `desktop/renderer/app.ts:873-874`, `desktop/sessions.ts:96-99`; WORKSPACE-585 is parity |
| APPA-070 | DUP WORKSPACE-522 | APPA `desktop/renderer/app.ts:882` = WORKSPACE-522 `desktop/renderer/session_search.ts:13-26`, `desktop/renderer/app.ts:882`; WORKSPACE-522 is parity |
| APPA-071 | DUP WORKSPACE-536 | APPA `desktop/renderer/app.ts:877` = WORKSPACE-536 `desktop/renderer/app.ts:875-877`, `desktop/renderer/app.ts:888`; WORKSPACE-536 is parity |
| APPA-072 | DUP WORKSPACE-543 | APPA `desktop/renderer/app.ts:876` = WORKSPACE-543 `desktop/renderer/app.ts:876`, `desktop/renderer/app.ts:999-1005`; WORKSPACE-543 is parity |
| APPA-073 | DUP WORKSPACE-561 | APPA `desktop/renderer/app.ts:889` = WORKSPACE-561 `desktop/renderer/app.ts:889`, `desktop/renderer/app.ts:21328-21329`; WORKSPACE-561 is parity |
| APPA-074 | DUP WORKSPACE-568 | APPA `desktop/renderer/app.ts:866-891` = WORKSPACE-568 `desktop/renderer/app.ts:21330-21334`, `desktop/renderer/app.ts:14158-14171`; WORKSPACE-568 is parity |
| APPA-075 | DUP WORKSPACE-527 | APPA `desktop/renderer/app.ts:923` = WORKSPACE-527 `desktop/renderer/app.ts:923`; WORKSPACE-527 is parity |
| APPA-076 | DUP WORKSPACE-526 | APPA `desktop/renderer/app.ts:926-927` = WORKSPACE-526 `desktop/renderer/app.ts:927`; WORKSPACE-526 is parity |
| APPA-077 | DUP WORKSPACE-523 | APPA `desktop/renderer/app.ts:928-930` = WORKSPACE-523 `desktop/renderer/app.ts:928`; WORKSPACE-523 is parity |
| APPA-078 | DUP WORKSPACE-503 | APPA `desktop/renderer/app.ts:949-953` = WORKSPACE-503 `desktop/renderer/app.ts:949-953`; WORKSPACE-503 is parity |
| APPA-079 | DUP WORKSPACE-510 | APPA `desktop/renderer/app.ts:958-966` = WORKSPACE-510 `desktop/sessions.ts:132-140`, `desktop/sessions.ts:382`; WORKSPACE-510 is parity |
| APPA-080 | DUP WORKSPACE-513 | APPA `desktop/renderer/app.ts:963` = WORKSPACE-513 `desktop/renderer/app.ts:963`, `desktop/renderer/app.ts:21318`; WORKSPACE-513 is parity |
| APPA-081 | DUP WORKSPACE-540 | APPA `desktop/renderer/app.ts:972-989` = WORKSPACE-540 `desktop/renderer/app.ts:970-989`, `desktop/renderer/app.ts:950-952`; WORKSPACE-540 is parity |
| APPA-082 | DUP WORKSPACE-541 | APPA `desktop/renderer/app.ts:978` = WORKSPACE-541 `desktop/renderer/app.ts:977-979`, `desktop/renderer/app.ts:1007-1011`; WORKSPACE-541 is parity |
| APPA-083 | DUP WORKSPACE-548 | APPA `desktop/renderer/app.ts:985` = WORKSPACE-548 `desktop/renderer/app.ts:985`, `desktop/renderer/app.ts:21322-21323`; WORKSPACE-548 is missing |
| APPA-084 | DUP WORKSPACE-538 | APPA `desktop/renderer/app.ts:991-997` = WORKSPACE-538 `desktop/renderer/app.ts:991-997`; WORKSPACE-538 is parity |
| APPA-085 | DUP WORKSPACE-539 | APPA `desktop/renderer/app.ts:993` = WORKSPACE-539 `desktop/renderer/app.ts:993`, `desktop/dev.ts:5930-5931`; WORKSPACE-539 is parity |
| APPA-086 | DUP WORKSPACE-543 | APPA `desktop/renderer/app.ts:999-1005` = WORKSPACE-543 `desktop/renderer/app.ts:876`, `desktop/renderer/app.ts:999-1005`; WORKSPACE-543 is parity |
| APPA-087 | DUP CHAT-164 | APPA `desktop/renderer/app.ts:387` = CHAT-164 `desktop/renderer/app.ts:6982-7027`, `desktop/chat_bg.ts:12`; CHAT-164 is partial |
| APPA-088 | DUP ASK-179 | APPA `desktop/renderer/app.ts:583` = ASK-179 `desktop/renderer/app.ts:582-583`, `desktop/renderer/app.ts:7170-7184`; ASK-179 is missing |
| APPA-089 | MISSING | APPA-S07 |
| APPA-090 | MISSING | APPA-S06: twin APPC-297 |
| APPA-091 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:586`; test `native/crates/lucid-ui/tests/chat_area.rs:122 ::enter_sends_and_answer_appears`; after still: APPA-333-after-*. Propose parity |
| APPA-092 | DUP SHELL-383 | APPA `desktop/renderer/app.ts:600` = SHELL-383 `desktop/renderer/app.ts:1478-1482`, `desktop/renderer/scroll_jump.ts:55-67`; SHELL-383 is missing |
| APPA-093 | DUP SHELL-384 | APPA `desktop/renderer/app.ts:601` = SHELL-384 `desktop/renderer/app.ts:1486-1490`, `desktop/renderer/app.ts:1453-1467`; SHELL-384 is missing |
| APPA-094 | DUP CHAT-035 | APPA `desktop/renderer/app.ts:605` = CHAT-035 `desktop/renderer/composer_attachments.ts:24-42`; CHAT-035 is partial |
| APPA-095 | DUP CHAT-014 | APPA `desktop/renderer/app.ts:608` = CHAT-014 `desktop/renderer/attach_ui.ts:416-462`; CHAT-014 is missing. In Rust: composer/tray.rs, chat_attach.rs::send_not_accepted_puts_files_back_and_sending_has_no_x |
| APPA-096 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:30`; test `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:548 (placeholder unit test)`; after still: APPA-333-after-*. Propose parity |
| APPA-097 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:499`; test `native/crates/lucid-ui/tests/chat_area.rs:146 ::send_is_disabled_until_the_composer_has_text`; after still: APPA-289-after-*. Propose parity |
| APPA-098 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs (plus menu)`; test `native/crates/lucid-ui/tests/chat_attach.rs:247 ::plus_menu_rows_and_toggle`; after still: APPA-098-after-*. Propose parity |
| APPA-099 | DUP CHAT-060 | APPA `desktop/renderer/app.ts:621` = CHAT-060 `desktop/renderer/dictation_mic.ts:250-290`; CHAT-060 is missing |
| APPA-100 | DUP CHAT-067 | APPA `desktop/renderer/app.ts:624` = CHAT-067 `desktop/renderer/dictation_mic.ts:37-39`; CHAT-067 is missing |
| APPA-101 | MISSING | APPA-S14: twin APPC-341 |
| APPA-102 | DUP FLEET-676 | APPA `desktop/renderer/app.ts:630` = FLEET-676 `desktop/renderer/fleet_dock_model.ts:27-32`, `desktop/renderer/app.ts:20145-20151`; FLEET-676 is partial |
| APPA-103 | DUP APPA-311 | APPA `desktop/renderer/app.ts:638` = APPA-311 `desktop/renderer/app.ts:2566-2582`; APPA-311 is MISSING here (APPA-S17). The button hiding itself again is CHAT-132 |
| APPA-104 | DUP CHAT-151 | APPA `desktop/renderer/app.ts:640` = CHAT-151 `desktop/renderer/app.ts:640`; CHAT-151 is missing. In Rust: chat/timeline.rs, chat_timeline.rs::toggle_opens_reads_and_closes |
| APPA-105 | DUP FLEET-026 | APPA `desktop/renderer/app.ts:642` = FLEET-026 `desktop/renderer/fleet_grid.ts:310-311`; FLEET-026 is missing |
| APPA-106 | DUP CHAT-078 | APPA `desktop/renderer/app.ts:646` = CHAT-078 `desktop/renderer/speech_queue.ts:62`, `desktop/renderer/app.ts:15861`; CHAT-078 is missing |
| APPA-107 | DUP CHAT-088 | APPA `desktop/renderer/app.ts:646` = CHAT-088 `desktop/renderer/voice_eq.ts:131-132`, `desktop/renderer/app.ts:16070-16100`; CHAT-088 is missing |
| APPA-108 | DUP CHAT-077 | APPA `desktop/renderer/app.ts:646` = CHAT-077 `desktop/renderer/speech_queue.ts:74-83`, `desktop/renderer/app.ts:19956`; CHAT-077 is missing |
| APPA-110 | MISSING | APPA-S02 |
| APPA-111 | MISSING | APPA-S02 |
| APPA-112 | MISSING | APPA-S02 |
| APPA-113 | MISSING | APPA-S02: twin APPD-298 covers the chips only |
| APPA-114 | MISSING | APPA-S02 |
| APPA-115 | MISSING | APPA-S02 |
| APPA-116 | DUP FLEET-293 | APPA `desktop/renderer/app.ts:666` = FLEET-293 `desktop/renderer/app.ts:666`, `desktop/renderer/agents_rail.ts:266-284`; FLEET-293 is partial |
| APPA-117 | MISSING | APPA-S02 |
| APPA-118 | DUP SETTINGS-162 | APPA `desktop/renderer/app.ts:675-676` = SETTINGS-162 `desktop/renderer/app.ts:675-687`, `desktop/renderer/app.ts:8087-8101`; SETTINGS-162 is partial |
| APPA-119 | DUP SETTINGS-185 | APPA `desktop/renderer/app.ts:679` = SETTINGS-185 `desktop/renderer/app.ts:679`, `desktop/renderer/app.ts:8186`; SETTINGS-185 is partial |
| APPA-120 | DUP SETTINGS-167 | APPA `desktop/renderer/app.ts:680` = SETTINGS-167 `desktop/renderer/app.ts:680`, `desktop/renderer/app.ts:8166-8169`; SETTINGS-167 is partial |
| APPA-121 | DUP SETTINGS-166 | APPA `desktop/renderer/app.ts:681` = SETTINGS-166 `desktop/renderer/app.ts:681`, `desktop/renderer/app.ts:8183`; SETTINGS-166 is missing |
| APPA-122 | DUP SETTINGS-174 | APPA `desktop/renderer/app.ts:684` = SETTINGS-174 `desktop/renderer/app.ts:8156`, `desktop/renderer/settings_nav.ts:20-30`; SETTINGS-174 is partial |
| APPA-123 | DUP PLUGINS-416 | APPA `desktop/renderer/app.ts:689-695` = PLUGINS-416 `desktop/renderer/app.ts:550`, `desktop/renderer/app.ts:10000`; PLUGINS-416 is partial |
| APPA-124 | MISSING | APPA-S10: areas/creator/mod.rs:12 NotPorted; CREATOR-207 is the tab strip inside it |
| APPA-125 | DUP KNOWLEDGE-003 | APPA `desktop/renderer/app.ts:707-710` = KNOWLEDGE-003 `desktop/renderer/app.ts:707-710`, `desktop/renderer/app.ts:13382`; KNOWLEDGE-003 is missing |
| APPA-126 | DUP KNOWLEDGE-004 | APPA `desktop/renderer/app.ts:708` = KNOWLEDGE-004 `desktop/renderer/app.ts:708`, `desktop/renderer/app.ts:23062`; KNOWLEDGE-004 is missing |
| APPA-127 | DUP KNOWLEDGE-005 + KNOWLEDGE-006 + KNOWLEDGE-008 | APPA `desktop/renderer/app.ts:712` = KNOWLEDGE-005 `desktop/renderer/app.ts:19375-19380` (highlight and center, parity); KNOWLEDGE-006 `desktop/renderer/app.ts:19378` (ranked list, missing); KNOWLEDGE-008 `desktop/renderer/app.ts:19381-19391` (arrows, Enter, Esc, missing) |
| APPA-128 | DUP KNOWLEDGE-011 | APPA `desktop/renderer/app.ts:713-715` = KNOWLEDGE-011 `desktop/renderer/app.ts:713-715`, `desktop/renderer/app.ts:19445-19446`; KNOWLEDGE-011 is missing |
| APPA-129 | DUP KNOWLEDGE-014 | APPA `desktop/renderer/app.ts:716-718` = KNOWLEDGE-014 `desktop/renderer/app.ts:716-718`, `desktop/renderer/app.ts:10206-10208`; KNOWLEDGE-014 is missing |
| APPA-130 | DUP KNOWLEDGE-016 | APPA `desktop/renderer/app.ts:719` = KNOWLEDGE-016 `desktop/renderer/app.ts:719`; KNOWLEDGE-016 is missing |
| APPA-131 | DUP KNOWLEDGE-017 | APPA `desktop/renderer/app.ts:720` = KNOWLEDGE-017 `desktop/renderer/app.ts:720`, `desktop/renderer/app.ts:13289-13294`; KNOWLEDGE-017 is missing |
| APPA-132 | DUP KNOWLEDGE-021 | APPA `desktop/renderer/app.ts:721` = KNOWLEDGE-021 `desktop/renderer/app.ts:721`, `desktop/renderer/app.ts:10294-10298`; KNOWLEDGE-021 is parity |
| APPA-133 | DUP KNOWLEDGE-068 | APPA `desktop/renderer/app.ts:722` = KNOWLEDGE-068 `desktop/renderer/app.ts:722`; KNOWLEDGE-068 is missing |
| APPA-134 | DUP KNOWLEDGE-026 | APPA `desktop/renderer/app.ts:723` = KNOWLEDGE-026 `desktop/renderer/app.ts:723`, `desktop/renderer/kg_header.ts:111-121`; KNOWLEDGE-026 is parity |
| APPA-135 | DUP KNOWLEDGE-031 | APPA `desktop/renderer/app.ts:724` = KNOWLEDGE-031 `desktop/renderer/pack_cta.ts:28-36`, `desktop/renderer/app.ts:724`; KNOWLEDGE-031 is missing |
| APPA-136 | DUP KNOWLEDGE-002 | APPA `desktop/renderer/app.ts:725` = KNOWLEDGE-002 `desktop/renderer/app.ts:19180`, `desktop/renderer/app.ts:10665-10679`; KNOWLEDGE-002 is missing |
| APPA-137 | DUP KNOWLEDGE-054 | APPA `desktop/renderer/app.ts:728-734` = KNOWLEDGE-054 `desktop/renderer/app.ts:728-734`, `desktop/renderer/app.ts:10285-10291`; KNOWLEDGE-054 is missing |
| APPA-138 | IN-RUST | `native/crates/lucid-ui/src/areas/knowledge_flat/canvas.rs`; test `native/crates/lucid-ui/tests/knowledge_flat.rs:555 ::double_click_on_empty_canvas_fits_the_graph_again`; after still: KNOWLEDGE-005-after-*. Propose parity |
| APPA-139 | DUP KNOWLEDGE-032 | APPA `desktop/renderer/app.ts:737` = KNOWLEDGE-032 `desktop/renderer/app.ts:737`, `desktop/renderer/app.ts:13434`; KNOWLEDGE-032 is missing |
| APPA-140 | DUP KNOWLEDGE-033 | APPA `desktop/renderer/app.ts:738-739` = KNOWLEDGE-033 `desktop/renderer/app.ts:738`, `desktop/renderer/app.ts:13435-13440`; KNOWLEDGE-033 is missing |
| APPA-141 | DUP COLLAB-222 | APPA `desktop/renderer/app.ts:747-750` = COLLAB-222 `desktop/renderer/app.ts:10741`, `desktop/renderer/meetings_panel.ts:133`; COLLAB-222 is missing |
| APPA-142 | MISSING | APPA-S22 |
| APPA-143 | DUP COLLAB-223 | APPA `desktop/renderer/app.ts:752` = COLLAB-223 `desktop/renderer/app.ts:752`, `desktop/renderer/app.ts:19212`; COLLAB-223 is missing |
| APPA-144 | MISSING | APPA-S22 |
| APPA-145 | MISSING | APPA-S22 |
| APPA-146 | DUP COLLAB-222 | APPA `desktop/renderer/app.ts:757-760` = COLLAB-222 `desktop/renderer/app.ts:10741`, `desktop/renderer/meetings_panel.ts:133`; COLLAB-222 is missing |
| APPA-147 | DUP COLLAB-246 | APPA `desktop/renderer/app.ts:763` = COLLAB-246 `desktop/renderer/remote_spokes_view.ts:64`, `desktop/renderer/remote_spokes_view.ts:146`; COLLAB-246 is missing |
| APPA-148 | IN-RUST | `native/crates/lucid-ui/src/areas/preview/view.rs:73`; test `native/crates/lucid-ui/tests/preview_native.rs:204 ::an_image_is_drawn_at_its_size_and_zooms`; no after still. Propose partial: heading and file name only, no kind label |
| APPA-149 | MISSING | APPA-S21: Preview is a main view in Rust, not a docked panel |
| APPA-150 | DUP PLUGINS-002 | APPA `desktop/renderer/app.ts:774` = PLUGINS-002 `desktop/renderer/app.ts:774`, `desktop/renderer/app.ts:19500`; PLUGINS-002 is missing |
| APPA-151 | MISSING | APPA-S21: twin APPD-179 |
| APPA-152 | MISSING | APPA-S21: twins APPD-186, APPC-010/011 |
| APPA-153 | DUP SHELL-091 | APPA `desktop/renderer/app.ts:777` = SHELL-091 `desktop/main.ts:1552-1558`, `desktop/preload.ts:61`; SHELL-091 is missing |
| APPA-154 | DUP WORKSPACE-151 | APPA `desktop/renderer/app.ts:778` = WORKSPACE-151 `desktop/renderer/preview_pick_ui.ts:60-65`, `desktop/renderer/app.ts:778`; WORKSPACE-151 is missing |
| APPA-155 | DUP WORKSPACE-066 | APPA `desktop/renderer/app.ts:779` = WORKSPACE-066 `desktop/renderer/app.ts:779`, `desktop/renderer/app.ts:13022-13040`; WORKSPACE-066 is missing |
| APPA-156 | MISSING | APPA-S21: twin APPB-494 |
| APPA-157 | MISSING | APPA-S21: twin APPD-176 |
| APPA-158 | MISSING | APPA-S21: twin APPD-185 |
| APPA-159 | MISSING | APPA-S21: twin APPD-190 |
| APPA-160 | DUP WORKSPACE-141 | APPA `desktop/renderer/app.ts:787` = WORKSPACE-141 `desktop/renderer/app.ts:787`, `desktop/renderer/app.ts:12306-12367`; WORKSPACE-141 is missing |
| APPA-161 | DUP COLLAB-032 | APPA `desktop/renderer/app.ts:788` = COLLAB-032 `desktop/collab/preview_snapshot.ts:17`; COLLAB-032 is missing |
| APPA-162 | DUP ASK-170 | APPA `desktop/renderer/app.ts:789` = ASK-170 `desktop/renderer/mascot_game.ts:598-600`, `desktop/renderer/mascot_game.ts:926-932`; ASK-170 is deferred (ADR-R004). twin is the Games row; games are out of the port's scope (owner rule), lead should defer, not build |
| APPA-163 | DUP WORKSPACE-148 | APPA `desktop/renderer/app.ts:790` = WORKSPACE-148 `desktop/renderer/app.ts:790`, `desktop/renderer/app.ts:11617-11619`; WORKSPACE-148 is missing |
| APPA-164 | MISSING | APPA-S21: leaf model preview_tabs.rs exists, not drawn; twin APPD-184 |
| APPA-165 | DUP WORKSPACE-134 | APPA `desktop/renderer/app.ts:804` = WORKSPACE-134 `desktop/preview_resolve.ts:98-118`, `desktop/preview_file.ts:91-98`; WORKSPACE-134 is parity |
| APPA-166 | DUP WORKSPACE-134 | APPA `desktop/renderer/app.ts:805` = WORKSPACE-134 `desktop/preview_resolve.ts:98-118`, `desktop/preview_file.ts:91-98`; WORKSPACE-134 is parity |
| APPA-167 | DUP SHELL-092 | APPA `desktop/renderer/app.ts:806` = SHELL-092 `desktop/main.ts:1560-1569`, `desktop/preload.ts:63`; SHELL-092 is missing |
| APPA-168 | MISSING | APPA-S21: twins APPD-182, APPB-486 |
| APPA-169 | MISSING | APPA-S21: twin APPD-183 |
| APPA-170 | DUP WORKSPACE-208 | APPA `desktop/renderer/app.ts:812` = WORKSPACE-208 `desktop/renderer/preview_zoom.ts:41-55`, `desktop/renderer/app.ts:11673`; WORKSPACE-208 is partial |
| APPA-171 | DUP WORKSPACE-207 | APPA `desktop/renderer/app.ts:813` = WORKSPACE-207 `desktop/renderer/preview_zoom.ts:9-22`, `desktop/renderer/app.ts:11668-11672`; WORKSPACE-207 is parity |
| APPA-172 | DUP WORKSPACE-207 | APPA `desktop/renderer/app.ts:814` = WORKSPACE-207 `desktop/renderer/preview_zoom.ts:9-22`, `desktop/renderer/app.ts:11668-11672`; WORKSPACE-207 is parity |
| APPA-173 | DUP WORKSPACE-207 | APPA `desktop/renderer/app.ts:815` = WORKSPACE-207 `desktop/renderer/preview_zoom.ts:9-22`, `desktop/renderer/app.ts:11668-11672`; WORKSPACE-207 is parity |
| APPA-174 | DUP WORKSPACE-210 | APPA `desktop/renderer/app.ts:811` = WORKSPACE-210 `desktop/renderer/preview_zoom.ts:59-70`, `desktop/renderer/app.ts:11633-11640`; WORKSPACE-210 is parity |
| APPA-175 | MISSING | APPA-S21: twins APPB-533..536 |
| APPA-176 | DUP WORKSPACE-054 | APPA `desktop/renderer/app.ts:821` = WORKSPACE-054 `desktop/renderer/app.ts:821`, `desktop/renderer/app.ts:11403-11417`; WORKSPACE-054 is missing |
| APPA-177 | DUP WORKSPACE-118 | APPA `desktop/renderer/app.ts:823` = WORKSPACE-118 `desktop/renderer/app.ts:823`, `desktop/renderer/app.ts:12198-12213`; WORKSPACE-118 is missing |
| APPA-178 | MISSING | APPA-S21: preview draws markdown, text and images only; no HTML frames or markup canvas |
| APPA-179 | IN-RUST | `native/crates/lucid-ui/src/areas/preview/view.rs:23`; test `native/crates/lucid-ui/tests/preview_native.rs:150 ::the_empty_panel_says_what_to_do_and_asks_nothing`; no after still. Propose partial: no still cited; wording differs from the TS empty state |
| APPA-181 | DUP FLEET-526 | APPA `desktop/renderer/app.ts:842` = FLEET-526 `desktop/renderer/app.ts:549`, `desktop/renderer/app.ts:12391-12414`; FLEET-526 is partial |
| APPA-182 | IN-RUST | `native/crates/lucid-ui/src/shell/mod.rs:537 (status)`; test `native/crates/lucid-ui/tests/shell.rs:37 ::shell_lucid_dark_wide`; after still: APPA-333-after-* (status bar). Propose partial: name, engine state, view and theme only; no context ring, usage chips or network segment |
| APPA-183 | DUP SHELL-244 | APPA `desktop/renderer/app.ts:493-845` = SHELL-244 `desktop/renderer/ui.ts:28-88`, `desktop/renderer/app.ts:23097`; SHELL-244 is partial |
| APPA-184 | DUP WORKSPACE-544 | APPA `desktop/renderer/app.ts:999-1005` = WORKSPACE-544 `desktop/renderer/app.ts:1001`; WORKSPACE-544 is parity |
| APPA-185 | DUP WORKSPACE-547 | APPA `desktop/renderer/app.ts:1007-1011` = WORKSPACE-547 `desktop/renderer/app.ts:1082-1083`; WORKSPACE-547 is parity |
| APPA-186 | DUP WORKSPACE-549 | APPA `desktop/renderer/app.ts:1014-1026` = WORKSPACE-549 `desktop/renderer/app.ts:1013-1031`, `desktop/dev.ts:5939-5949`; WORKSPACE-549 is missing |
| APPA-187 | DUP WORKSPACE-550 | APPA `desktop/renderer/app.ts:1020` = WORKSPACE-550 `desktop/renderer/app.ts:1020`, `desktop/sessions.ts:607-615`; WORKSPACE-550 is missing |
| APPA-188 | DUP WORKSPACE-551 | APPA `desktop/renderer/app.ts:1021` = WORKSPACE-551 `desktop/renderer/app.ts:1021`, `desktop/sessions.ts:617-626`; WORKSPACE-551 is missing |
| APPA-189 | DUP WORKSPACE-552 | APPA `desktop/renderer/app.ts:1022` = WORKSPACE-552 `desktop/renderer/app.ts:1022`, `desktop/sessions.ts:612-615`; WORKSPACE-552 is missing |
| APPA-190 | DUP WORKSPACE-553 | APPA `desktop/renderer/app.ts:1017` = WORKSPACE-553 `desktop/renderer/app.ts:1017`, `desktop/renderer/app.ts:1023`; WORKSPACE-553 is missing |
| APPA-191 | DUP WORKSPACE-549 | APPA `desktop/renderer/app.ts:1024` = WORKSPACE-549 `desktop/renderer/app.ts:1013-1031`, `desktop/dev.ts:5939-5949`; WORKSPACE-549 is missing |
| APPA-192 | DUP WORKSPACE-554 | APPA `desktop/renderer/app.ts:1034-1039` = WORKSPACE-554 `desktop/renderer/app.ts:1025`, `desktop/renderer/app.ts:1034-1039`; WORKSPACE-554 is missing |
| APPA-193 | DUP WORKSPACE-555 | APPA `desktop/renderer/app.ts:1041-1061` = WORKSPACE-555 `desktop/renderer/app.ts:1041-1060`; WORKSPACE-555 is missing |
| APPA-194 | DUP WORKSPACE-550 | APPA `desktop/renderer/app.ts:1020` = WORKSPACE-550 `desktop/renderer/app.ts:1020`, `desktop/sessions.ts:607-615`; WORKSPACE-550 is missing |
| APPA-195 | DUP WORKSPACE-502 | APPA `desktop/renderer/app.ts:1064-1072` = WORKSPACE-502 `desktop/renderer/app.ts:1068-1072`, `desktop/renderer/app.ts:1084`; WORKSPACE-502 is parity |
| APPA-196 | DUP WORKSPACE-504 | APPA `desktop/renderer/app.ts:1076-1079` = WORKSPACE-504 `desktop/renderer/app.ts:1076-1078`; WORKSPACE-504 is partial |
| APPA-197 | DUP WORKSPACE-502 | APPA `desktop/renderer/app.ts:1076` = WORKSPACE-502 `desktop/renderer/app.ts:1068-1072`, `desktop/renderer/app.ts:1084`; WORKSPACE-502 is parity |
| APPA-198 | DUP WORKSPACE-517 | APPA `desktop/renderer/app.ts:1067` = WORKSPACE-517 `desktop/renderer/app.ts:571-575`, `desktop/renderer/app.ts:21337-21339`; WORKSPACE-517 is parity |
| APPA-199 | DUP WORKSPACE-532 | APPA `desktop/renderer/app.ts:1074` = WORKSPACE-532 `desktop/renderer/app.ts:903-914`; WORKSPACE-532 is parity |
| APPA-200 | DUP WORKSPACE-502 | APPA `desktop/renderer/app.ts:1084` = WORKSPACE-502 `desktop/renderer/app.ts:1068-1072`, `desktop/renderer/app.ts:1084`; WORKSPACE-502 is parity |
| APPA-201 | DUP WORKSPACE-571 | APPA `desktop/renderer/app.ts:1090-1104` = WORKSPACE-571 `desktop/renderer/app.ts:1087-1104`; WORKSPACE-571 is missing |
| APPA-202 | DUP WORKSPACE-514 | APPA `desktop/renderer/app.ts:1106-1122` = WORKSPACE-514 `desktop/renderer/app.ts:1105-1122`; WORKSPACE-514 is parity |
| APPA-203 | DUP WORKSPACE-515 | APPA `desktop/renderer/app.ts:1114-1117` = WORKSPACE-515 `desktop/renderer/app.ts:1114-1117`; WORKSPACE-515 is parity |
| APPA-204 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:580`; test `native/crates/lucid-ui/tests/repo_git_switch.rs:460 (asserts the hint)`; no after still. Propose partial: no logo, no still |
| APPA-205 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:657`; test `native/crates/lucid-ui/tests/chat_area.rs:122 ::enter_sends_and_answer_appears`; after still: APPA-333-after-*. Propose partial: bubble only: no author name or avatar |
| APPA-206 | MISSING | APPA-S13: twin APPD-303 |
| APPA-207 | MISSING | APPA-S13: twin APPD-304 |
| APPA-208 | MISSING | APPA-S14 |
| APPA-209 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/views/answer.rs:38`; test `native/crates/lucid-ui/tests/chat_views.rs:447 ::chips_between_prose_replace_the_window`; no after still. Propose partial: no still of a sectioned answer |
| APPA-210 | MISSING | APPA-S13: user turn keeps text only (transcript.rs:657) |
| APPA-211 | DUP CHAT-033 | APPA `desktop/renderer/app.ts:1159` = CHAT-033 `desktop/renderer/attach_ui.ts:481-508`; CHAT-033 is missing |
| APPA-212 | DUP SHELL-386 | APPA `desktop/renderer/app.ts:1161` = SHELL-386 `desktop/renderer/app.ts:1424`, `desktop/renderer/scroll_jump.ts:72-85`; SHELL-386 is missing |
| APPA-213 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/tray.rs:921`; test `native/crates/lucid-ui/tests/chat_attach.rs:907 ::queued_files_come_back`; no after still. Propose partial: staged prompts carry no files; tray not parked per composer target |
| APPA-214 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:229`; test `native/crates/lucid-ui/tests/chat_attach.rs:825 ::images_go_to_the_strip`; no after still. Propose partial: icon and name instead of a thumbnail |
| APPA-215 | DUP CHAT-035 | APPA `desktop/renderer/app.ts:1187-1194` = CHAT-035 `desktop/renderer/composer_attachments.ts:24-42`; CHAT-035 is partial. PORTING.md lists APPA-215 done, but Rust has no clipboard file paste (CHAT-010 note); only drop |
| APPA-216 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:203`; test `native/crates/lucid-ui/tests/chat_attach.rs:825 ::images_go_to_the_strip`; no after still. Propose partial: no still of the toast |
| APPA-217 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:172`; test `native/crates/lucid-ui/tests/chat_attach.rs:825 ::images_go_to_the_strip`; no after still. Propose partial: drop only, no paste |
| APPA-218 | MISSING | APPA-S20 |
| APPA-219 | DUP WORKSPACE-482 | APPA `desktop/renderer/app.ts:1213-1225` = WORKSPACE-482 `desktop/renderer/app.ts:10577-10600`, `desktop/dev.ts:7184-7188`; WORKSPACE-482 is missing |
| APPA-220 | DUP WORKSPACE-483 | APPA `desktop/renderer/app.ts:1231-1242` = WORKSPACE-483 `desktop/renderer/app.ts:1228-1258`, `desktop/import_job.ts:45-83`; WORKSPACE-483 is missing |
| APPA-221 | DUP WORKSPACE-487 | APPA `desktop/renderer/app.ts:1258-1268` = WORKSPACE-487 `desktop/renderer/app.ts:1259-1268`, `desktop/import_job.ts:30-33`; WORKSPACE-487 is missing |
| APPA-222 | DUP WORKSPACE-485 | APPA `desktop/renderer/app.ts:1269-1276` = WORKSPACE-485 `desktop/renderer/import_progress.ts:27-43`, `desktop/renderer/app.ts:1269-1276`; WORKSPACE-485 is missing |
| APPA-223 | DUP WORKSPACE-484 | APPA `desktop/renderer/app.ts:1249-1252` = WORKSPACE-484 `desktop/import_job.ts:51`, `desktop/renderer/app.ts:1248-1252`; WORKSPACE-484 is missing |
| APPA-224 | DUP WORKSPACE-489 | APPA `desktop/renderer/app.ts:1280-1283` = WORKSPACE-489 `desktop/renderer/app.ts:1280-1283`, `desktop/import_job.ts:75-81`; WORKSPACE-489 is missing |
| APPA-225 | DUP WORKSPACE-488 | APPA `desktop/renderer/app.ts:1284-1294` = WORKSPACE-488 `desktop/renderer/app.ts:1277-1294`, `desktop/import_job.ts:65-75`; WORKSPACE-488 is missing |
| APPA-226 | DUP WORKSPACE-490 | APPA `desktop/renderer/app.ts:1295` = WORKSPACE-490 `desktop/renderer/app.ts:1295`; WORKSPACE-490 is missing |
| APPA-227 | MISSING | APPA-S13: no copy button on code blocks; twin APPD-491; SHELL-239 is the context menu |
| APPA-228 | DUP WORKSPACE-436 | APPA `desktop/renderer/app.ts:1311` = WORKSPACE-436 `desktop/renderer/app.ts:1303-1313`, `desktop/renderer/app.ts:21302-21310`; WORKSPACE-436 is parity. In Rust: transcript.rs:622, ide_view.rs "View in IDE" |
| APPA-229 | DUP CHAT-141 | APPA `desktop/renderer/app.ts:1336-1353` = CHAT-141 `desktop/renderer/toolfail_group.ts:42-51`; CHAT-141 is missing. In Rust: chat/toolfail.rs, chat_views.rs::settled_turn_views |
| APPA-230 | DUP SHELL-386 | APPA `desktop/renderer/app.ts:1363-1434` = SHELL-386 `desktop/renderer/app.ts:1424`, `desktop/renderer/scroll_jump.ts:72-85`; SHELL-386 is missing |
| APPA-231 | MISSING | APPA-S13 |
| APPA-232 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:588`; no test (none asserts the scroll offset); no after still. Propose partial: egui stick_to_bottom; untested |
| APPA-233 | DUP SHELL-383 | APPA `desktop/renderer/app.ts:1454-1482` = SHELL-383 `desktop/renderer/app.ts:1478-1482`, `desktop/renderer/scroll_jump.ts:55-67`; SHELL-383 is missing |
| APPA-234 | DUP SHELL-384 | APPA `desktop/renderer/app.ts:1487-1491` = SHELL-384 `desktop/renderer/app.ts:1486-1490`, `desktop/renderer/app.ts:1453-1467`; SHELL-384 is missing |
| APPA-236 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:80`; test `native/crates/lucid-ui/src/areas/chat/hud.rs:911 ::intents_match_app_ts`; after still: APPA-333-after-*. Propose parity |
| APPA-237 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:291`; test `native/crates/lucid-ui/src/areas/chat/hud.rs:924 (phase_for_tool asserts)`; no after still. Propose partial: no still shows a tool phase |
| APPA-238 | DUP CHAT-139 | APPA `desktop/renderer/app.ts:1595-1611` = CHAT-139 `desktop/tool_code.ts:20-66`; CHAT-139 is missing |
| APPA-239 | DUP SHELL-092 | APPA `desktop/renderer/app.ts:1590-1610` = SHELL-092 `desktop/main.ts:1560-1569`, `desktop/preload.ts:63`; SHELL-092 is missing |
| APPA-240 | DUP WORKSPACE-437 | APPA `desktop/renderer/app.ts:1576-1609` = WORKSPACE-437 `desktop/renderer/app.ts:1605-1609`, `desktop/renderer/app.ts:1572-1585`; WORKSPACE-437 is missing |
| APPA-241 | DUP WORKSPACE-464 | APPA `desktop/renderer/app.ts:1612-1617` = WORKSPACE-464 `desktop/renderer/ide_panel.ts:114-131`, `desktop/renderer/app.ts:1610-1617`; WORKSPACE-464 is missing |
| APPA-242 | DUP CHAT-111 | APPA `desktop/renderer/app.ts:1618-1625` = CHAT-111 `desktop/renderer/linediff.ts:15-68`, `desktop/renderer/app.ts:1621-1628`; CHAT-111 is missing |
| APPA-243 | DUP CHAT-111 | APPA `desktop/renderer/app.ts:1626-1634` = CHAT-111 `desktop/renderer/linediff.ts:15-68`, `desktop/renderer/app.ts:1621-1628`; CHAT-111 is missing |
| APPA-244 | MISSING | APPA-S15 |
| APPA-245 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/views/steps.rs:99`; test `native/crates/lucid-ui/tests/chat_views.rs:560 ::step_window_folds_short_calls`; no after still. Propose partial: text "doing · state" only: no category icon, diffstat badge or state mark |
| APPA-246 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/views/steps.rs:124`; test `native/crates/lucid-ui/tests/chat_views.rs:560 ::step_window_folds_short_calls`; no after still. Propose partial: arguments only: no tool line, code or diff |
| APPA-247 | DUP CHAT-136 | APPA `desktop/renderer/app.ts:1693-1719` = CHAT-136 `desktop/renderer/tool_fold.ts:20-83`, `desktop/renderer/app.ts:1717`; CHAT-136 is missing. In Rust: chat/views/steps.rs:43, chat_views.rs::step_window_folds_short_calls |
| APPA-248 | MISSING | APPA-S15 |
| APPA-249 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:81`; test `native/crates/lucid-ui/tests/chat_views.rs:560 ::step_window_folds_short_calls`; no after still. Propose partial: no test asserts the relabel |
| APPA-250 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/views/steps.rs:59`; test `native/crates/lucid-ui/tests/chat_views.rs:560 ::step_window_folds_short_calls`; no after still. Propose partial: state text only, no tooltip |
| APPA-251 | MISSING | APPA-S15 |
| APPA-252 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:82`; test `native/crates/lucid-ui/tests/chat_turn.rs:286 ::live_reasoning_reads_thinking`; after still: APPA-333-after-*. Propose parity |
| APPA-253 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:31`; test `native/crates/lucid-ui/tests/chat_turn.rs:246 ::reasoning_streams_live_then_collapses_after_reattach`; after still: APPA-289-after-*. Propose parity |
| APPA-254 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:294`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose parity |
| APPA-255 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:314`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose partial: no test presses Copy |
| APPA-256 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:321`; test `native/crates/lucid-ui/tests/chat_turn.rs:401 ::website_radar_opens_through_open_external`; after still: APPA-254-after-*. Propose parity |
| APPA-257 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:297`; no test (none renders a local-file ask); no after still. Propose partial: no test, no still |
| APPA-258 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:303`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose partial: the "HIGH-RISK command" heading has no test and the still shows only the normal heading |
| APPA-259 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:314`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose partial: no test presses Copy |
| APPA-260 | DUP CHAT-053 | APPA `desktop/renderer/app.ts:1980-2000` = CHAT-053 `desktop/explain_command.ts:80-94`, `desktop/renderer/app.ts:1991`; CHAT-053 is missing |
| APPA-261 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:262`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose partial: no shield icon (the heading is text only) |
| APPA-262 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:262`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose partial: buttons are not tinted green/red by kind |
| APPA-263 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:200`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; no after still. Propose partial: no still of the result line |
| APPA-264 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:202`; test `native/crates/lucid-ui/tests/chat_turn.rs:380 ::inline_ask_left_open_reads_denied_turn_ended`; no after still. Propose partial: no still |
| APPA-265 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:219`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; no after still. Propose partial: no still of the toast |
| APPA-266 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/approvals.rs:286`; test `native/crates/lucid-ui/tests/chat_turn.rs:311 ::permission_cards_answer_dock_and_deny_at_turn_end`; after still: APPA-254-after-*. Propose parity |
| APPA-267 | DUP CHAT-108 | APPA `desktop/renderer/app.ts:2073-2078` = CHAT-108 `desktop/renderer/answer_sections.ts:28-58`, `desktop/renderer/app.ts:2080-2091`; CHAT-108 is missing. In Rust: chat/views/answer.rs:38, chat_views.rs::settled_turn_views |
| APPA-268 | DUP CHAT-108 | APPA `desktop/renderer/app.ts:2080-2092` = CHAT-108 `desktop/renderer/answer_sections.ts:28-58`, `desktop/renderer/app.ts:2080-2091`; CHAT-108 is missing. In Rust: chat_views.rs::settled_turn_views |
| APPA-269 | DUP CHAT-108 | APPA `desktop/renderer/app.ts:2177-2193` = CHAT-108 `desktop/renderer/answer_sections.ts:28-58`, `desktop/renderer/app.ts:2080-2091`; CHAT-108 is missing. In Rust: chat_views.rs::settled_turn_views |
| APPA-270 | DUP CHAT-109 | APPA `desktop/renderer/app.ts:2177-2186` = CHAT-109 `desktop/renderer/answer_chips.ts:97-157`, `desktop/renderer/app.ts:2177-2186`; CHAT-109 is missing. In Rust: chat_views.rs::chips_between_prose_replace_the_window |
| APPA-271 | DUP CHAT-110 | APPA `desktop/renderer/app.ts:2107-2116` = CHAT-110 `desktop/renderer/answer_chips.ts:64-91`, `desktop/renderer/app.ts:2104-2110`; CHAT-110 is partial. In Rust: chat/views/answer.rs:107, chat_views.rs::edit_chip_shows_line_counts |
| APPA-272 | MISSING | APPA-S15: no drilldown under a chip |
| APPA-273 | DUP CHAT-144 | APPA `desktop/renderer/app.ts:2127` = CHAT-144 `desktop/renderer/result_window_view.ts:10-13`, `desktop/renderer/app.ts:2127`; CHAT-144 is missing. Rust has the label model only (chat/steps.rs), no chip drilldown |
| APPA-274 | MISSING | APPA-S08 |
| APPA-275 | MISSING | APPA-S08: RUNTIME owns saved briefs, no row for the button |
| APPA-276 | MISSING | APPA-S08 |
| APPA-277 | MISSING | APPA-S08 |
| APPA-278 | DUP CHAT-187 | APPA `desktop/renderer/app.ts:2223-2235` = CHAT-187 `desktop/renderer/app.ts:2228-2330`, `desktop/subagent_activity.ts:164-193`; CHAT-187 is missing. In Rust: views/subagent.rs:126, chat_views.rs::settled_turn_views (no clipboard icon) |
| APPA-279 | DUP CHAT-187 | APPA `desktop/renderer/app.ts:2236-2238` = CHAT-187 `desktop/renderer/app.ts:2228-2330`, `desktop/subagent_activity.ts:164-193`; CHAT-187 is missing. In Rust: collapsible head views/subagent.rs card_ui (no test clicks it) |
| APPA-280 | DUP CHAT-187 | APPA `desktop/renderer/app.ts:2225-2226` = CHAT-187 `desktop/renderer/app.ts:2228-2330`, `desktop/subagent_activity.ts:164-193`; CHAT-187 is missing. In Rust: views/subagent.rs card_ui |
| APPA-281 | DUP CHAT-187 | APPA `desktop/renderer/app.ts:2264-2291` = CHAT-187 `desktop/renderer/app.ts:2228-2330`, `desktop/subagent_activity.ts:164-193`; CHAT-187 is missing. In Rust: views/subagent.rs:137, chat_views.rs::settled_turn_views (no dot) |
| APPA-282 | DUP CHAT-189 | APPA `desktop/renderer/app.ts:2272-2284` = CHAT-189 `desktop/renderer/app.ts:2266-2280`; CHAT-189 is missing. In Rust: chat/subagent.rs (model) |
| APPA-283 | DUP CHAT-190 | APPA `desktop/renderer/app.ts:2265-2268` = CHAT-190 `desktop/renderer/subagent_filter.ts:81-124`, `desktop/renderer/app.ts:2250-2262`; CHAT-190 is partial. In Rust: chat_views.rs::settled_turn_views ("took 42 s") |
| APPA-284 | DUP CHAT-190 | APPA `desktop/renderer/app.ts:2252-2261` = CHAT-190 `desktop/renderer/subagent_filter.ts:81-124`, `desktop/renderer/app.ts:2250-2262`; CHAT-190 is partial. whole-delegation ETA is not drawn in Rust |
| APPA-285 | DUP CHAT-188 | APPA `desktop/renderer/app.ts:2277-2297` = CHAT-188 `desktop/renderer/app.ts:2270-2290`, `desktop/subagent_activity.ts:97-126`; CHAT-188 is partial. In Rust: chat_views.rs::settled_turn_views |
| APPA-286 | DUP CHAT-191 | APPA `desktop/renderer/app.ts:2315-2329` = CHAT-191 `desktop/renderer/subagent_filter.ts:32-70`, `desktop/renderer/app.ts:2300-2330`; CHAT-191 is missing. In Rust: chat_views.rs::settled_turn_views (poll of /api/subagents) |
| APPA-287 | DUP CHAT-191 | APPA `desktop/renderer/app.ts:2299-2314` = CHAT-191 `desktop/renderer/subagent_filter.ts:32-70`, `desktop/renderer/app.ts:2300-2330`; CHAT-191 is missing. In Rust: chat_views.rs::settled_turn_views ("a settled card stops polling") |
| APPA-288 | MISSING | APPA-S15: ETA samples come from the current card only (views/subagent.rs card_ui) |
| APPA-289 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:131`; test `native/crates/lucid-ui/tests/chat_turn.rs:416 ::no_response_card_and_health_note_with_dismiss`; after still: APPA-289-after-*. Propose parity |
| APPA-290 | DUP SETTINGS-540 | APPA `desktop/renderer/app.ts:2361-2364` = SETTINGS-540 `desktop/renderer/model_families.ts:442-495`, `desktop/renderer/app.ts:2347-2400`; SETTINGS-540 is missing |
| APPA-291 | DUP SETTINGS-540 | APPA `desktop/renderer/app.ts:2365` = SETTINGS-540 `desktop/renderer/model_families.ts:442-495`, `desktop/renderer/app.ts:2347-2400`; SETTINGS-540 is missing |
| APPA-292 | DUP SETTINGS-540 | APPA `desktop/renderer/app.ts:2385` = SETTINGS-540 `desktop/renderer/model_families.ts:442-495`, `desktop/renderer/app.ts:2347-2400`; SETTINGS-540 is missing |
| APPA-293 | DUP SETTINGS-541 | APPA `desktop/renderer/app.ts:2371-2386` = SETTINGS-541 `desktop/renderer/model_families.ts:455-467`, `desktop/renderer/app.ts:2371-2403`; SETTINGS-541 is missing |
| APPA-294 | DUP SETTINGS-541 | APPA `desktop/renderer/app.ts:2387-2393` = SETTINGS-541 `desktop/renderer/model_families.ts:455-467`, `desktop/renderer/app.ts:2371-2403`; SETTINGS-541 is missing |
| APPA-295 | DUP SETTINGS-078 | APPA `desktop/renderer/app.ts:2408-2431` = SETTINGS-078 `desktop/account_policy.ts:132-144`, `desktop/dev.ts:6287-6291`; SETTINGS-078 is missing |
| APPA-296 | DUP SETTINGS-078 | APPA `desktop/renderer/app.ts:2417-2422` = SETTINGS-078 `desktop/account_policy.ts:132-144`, `desktop/dev.ts:6287-6291`; SETTINGS-078 is missing |
| APPA-297 | DUP SETTINGS-079 | APPA `desktop/renderer/app.ts:2432-2450` = SETTINGS-079 `desktop/renderer/app.ts:2432-2450`; SETTINGS-079 is missing |
| APPA-298 | DUP SETTINGS-079 | APPA `desktop/renderer/app.ts:2435-2438` = SETTINGS-079 `desktop/renderer/app.ts:2432-2450`; SETTINGS-079 is missing |
| APPA-299 | DUP SETTINGS-079 | APPA `desktop/renderer/app.ts:2441-2445` = SETTINGS-079 `desktop/renderer/app.ts:2432-2450`; SETTINGS-079 is missing |
| APPA-300 | DUP SETTINGS-405 | APPA `desktop/renderer/app.ts:2348-2355` = SETTINGS-405 `desktop/renderer/net_monitor.ts:224-262`, `desktop/renderer/app.ts:2347-2355`; SETTINGS-405 is missing |
| APPA-301 | DUP SETTINGS-406 | APPA `desktop/renderer/app.ts:2453-2479` = SETTINGS-406 `desktop/renderer/net_monitor.ts:263-275`, `desktop/renderer/net_status.ts:52`; SETTINGS-406 is missing |
| APPA-302 | DUP SETTINGS-406 | APPA `desktop/renderer/app.ts:2480-2481` = SETTINGS-406 `desktop/renderer/net_monitor.ts:263-275`, `desktop/renderer/net_status.ts:52`; SETTINGS-406 is missing |
| APPA-303 | DUP SETTINGS-407 | APPA `desktop/renderer/app.ts:2765-2778` = SETTINGS-407 `desktop/renderer/app.ts:2765-2777`, `desktop/renderer/net_monitor.ts:236-237`; SETTINGS-407 is missing |
| APPA-304 | MISSING | APPA-S16 |
| APPA-305 | MISSING | APPA-S16 |
| APPA-306 | MISSING | APPA-S16 |
| APPA-307 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:162`; test `native/crates/lucid-ui/tests/chat_turn.rs:416 ::no_response_card_and_health_note_with_dismiss`; after still: APPA-289-after-*. Propose parity |
| APPA-308 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:576`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: pauses up to 60 status checks, not 20 s |
| APPA-309 | MISSING | APPA-S17 |
| APPA-310 | DUP APPA-394 | APPA `desktop/renderer/app.ts:2555-2564` = APPA-394 `desktop/renderer/app.ts:3381-3385`; APPA-394 is missing |
| APPA-311 | MISSING | APPA-S17: showing the quiet button and its click (`showQuietReconnect`, `desktop/renderer/app.ts:2566-2582`); CHAT-132 covers only the button hiding itself. APPA-103 and APPC-193 point here |
| APPA-312 | DUP WORKSPACE-628 | APPA `desktop/renderer/app.ts:2584-2679` = WORKSPACE-628 `desktop/renderer/recovery_supervisor.ts:137-154`, `desktop/renderer/recovery_supervisor.ts:217-223`; WORKSPACE-628 is parity |
| APPA-313 | DUP WORKSPACE-631 | APPA `desktop/renderer/app.ts:2652-2657` = WORKSPACE-631 `desktop/renderer/recovery_supervisor.ts:229-235`, `desktop/renderer/recovery_supervisor.ts:272-275`; WORKSPACE-631 is partial |
| APPA-314 | DUP WORKSPACE-633 | APPA `desktop/renderer/app.ts:2665-2671` = WORKSPACE-633 `desktop/renderer/recovery_supervisor.ts:320-328`, `desktop/renderer/app.ts:2667-2672`; WORKSPACE-633 is parity |
| APPA-315 | DUP WORKSPACE-635 | APPA `desktop/renderer/app.ts:2672-2678` = WORKSPACE-635 `desktop/renderer/app.ts:2674-2679`, `desktop/renderer/recovery_supervisor.ts:113-118`; WORKSPACE-635 is parity |
| APPA-316 | MISSING | APPA-S17 |
| APPA-317 | MISSING | APPA-S17 |
| APPA-318 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:331`; test `native/crates/lucid-ui/tests/chat_attach.rs:473 ::scanning_chip_can_be_removed_and_late_copy_is_dropped`; no after still. Propose partial: the toast text is not asserted; no still |
| APPA-319 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:504`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: disabled Send with a tip, no toast |
| APPA-320 | DUP SETTINGS-538 | APPA `desktop/renderer/app.ts:2721-2727` = SETTINGS-538 `desktop/renderer/model_families.ts:129-142`, `desktop/renderer/app.ts:21628-21636`; SETTINGS-538 is missing |
| APPA-321 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:499`; test `native/crates/lucid-ui/tests/chat_attach.rs:418 ::pick_stage_send_and_settle`; after still: APPA-333-after-*. Propose parity |
| APPA-322 | MISSING | APPA-S18 |
| APPA-323 | MISSING | APPA-S18 |
| APPA-324 | MISSING | APPA-S18 |
| APPA-325 | MISSING | APPA-S18 |
| APPA-326 | DUP CHAT-043 | APPA `desktop/renderer/app.ts:2717-2720` = CHAT-043 `desktop/renderer/composer_target.ts:65-76`; CHAT-043 is missing |
| APPA-327 | DUP APPA-486 | APPA `desktop/renderer/app.ts:2756-2763` = APPA-486 `desktop/renderer/app.ts:4512-4523`; APPA-486 is missing |
| APPA-328 | DUP APPA-013 | APPA `desktop/renderer/app.ts:2779-2782` = APPA-013 `desktop/renderer/app.ts:480`; APPA-013 is missing |
| APPA-329 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs (settler)`; test `native/crates/lucid-ui/tests/chat_attach.rs:448 ::send_not_accepted_puts_files_back_and_sending_has_no_x`; no after still. Propose partial: no still of a sending chip |
| APPA-330 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:588`; no test (none asserts the scroll offset); no after still. Propose partial: sticks to bottom; untested |
| APPA-331 | MISSING | APPA-S20 |
| APPA-332 | DUP COLLAB-123 | APPA `desktop/renderer/app.ts:2796-2797` = COLLAB-123 `desktop/renderer/collab_p2p.ts:79`, `desktop/renderer/app.ts:3197`; COLLAB-123 is missing |
| APPA-333 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:866`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose partial: an accent dot stands where the bolt icon is, and no ADR accepts the difference |
| APPA-334 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:80`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose parity |
| APPA-335 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:805`; test `native/crates/lucid-ui/tests/chat_turn.rs:642 ::details_toggles_the_progress_strip`; after still: APPA-333-after-*. Propose parity |
| APPA-336 | DUP SHELL-379 | APPA `desktop/renderer/app.ts:2879-2891` = SHELL-379 `desktop/renderer/status_prefs.ts:77-100`, `desktop/renderer/app.ts:2884-2886`; SHELL-379 is partial |
| APPA-337 | MISSING | APPA-S15 |
| APPA-338 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:727`; test `native/crates/lucid-ui/tests/chat_turn.rs:642 ::details_toggles_the_progress_strip`; after still: APPA-333-after-*. Propose partial: no progress bar while the turn runs |
| APPA-339 | MISSING | APPA-S16 |
| APPA-340 | DUP COLLAB-217 | APPA `desktop/renderer/app.ts:2847` = COLLAB-217 `desktop/renderer/app.ts:2847`, `desktop/renderer/app.ts:2904`; COLLAB-217 is missing |
| APPA-341 | DUP COLLAB-218 | APPA `desktop/renderer/app.ts:2950-2959` = COLLAB-218 `desktop/renderer/app.ts:20011`, `desktop/renderer/app.ts:2847`; COLLAB-218 is partial |
| APPA-342 | DUP COLLAB-219 | APPA `desktop/renderer/app.ts:2960-2969` = COLLAB-219 `desktop/renderer/app.ts:2847`; COLLAB-219 is missing |
| APPA-343 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:657`; test `native/crates/lucid-ui/tests/chat_turn.rs:246 ::reasoning_streams_live_then_collapses_after_reattach`; after still: APPA-394-after-* (live cursor). Propose partial: the test checks text only, the blinking cursor is untested |
| APPA-344 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:323`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose parity |
| APPA-345 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:561`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose parity |
| APPA-346 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:672`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose parity |
| APPA-347 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:688`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose parity |
| APPA-348 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:805`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose parity |
| APPA-349 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:661`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; no after still. Propose partial: Full status detail that keeps the settled bar cannot be turned on |
| APPA-350 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:727`; test `native/crates/lucid-ui/tests/chat_turn.rs:642 ::details_toggles_the_progress_strip`; no after still. Propose partial: quiet default only, nothing turns on Full detail |
| APPA-351 | DUP APPA-264 | APPA `desktop/renderer/app.ts:3065` = APPA-264 `desktop/renderer/app.ts:2047`; APPA-264 is missing |
| APPA-352 | DUP APPA-275 | APPA `desktop/renderer/app.ts:3076-3111` = APPA-275 `desktop/renderer/app.ts:2147`; APPA-275 is missing |
| APPA-353 | MISSING | APPA-S14 |
| APPA-354 | MISSING | APPA-S14 |
| APPA-355 | DUP WORKSPACE-628 | APPA `desktop/renderer/app.ts:3124-3130` = WORKSPACE-628 `desktop/renderer/recovery_supervisor.ts:137-154`, `desktop/renderer/recovery_supervisor.ts:217-223`; WORKSPACE-628 is parity |
| APPA-356 | MISSING | APPA-S20 |
| APPA-357 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:23`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: no still of the refusal line |
| APPA-358 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:26`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: no still |
| APPA-359 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs (turn-snapshot)`; test `native/crates/lucid-ui/tests/chat_turn.rs:246 ::reasoning_streams_live_then_collapses_after_reattach`; no after still. Propose partial: no still of a reattached turn |
| APPA-360 | DUP SETTINGS-157 | APPA `desktop/renderer/app.ts:3190` = SETTINGS-157 `desktop/renderer/secret_intake.ts:53-75`, `desktop/renderer/secret_intake.ts:89-92`; SETTINGS-157 is partial |
| APPA-361 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:657`; test `native/crates/lucid-ui/tests/chat_turn.rs:246 ::reasoning_streams_live_then_collapses_after_reattach`; after still: APPA-394-after-* (live cursor). Propose partial: the test checks text only, the cursor and auto-scroll are untested |
| APPA-362 | DUP SETTINGS-354 | APPA `desktop/renderer/app.ts:3198` = SETTINGS-354 `desktop/renderer/app.ts:6553-6555`, `desktop/renderer/app.ts:20422-20429`; SETTINGS-354 is partial |
| APPA-363 | DUP APPA-252 | APPA `desktop/renderer/app.ts:3199-3206` = APPA-252 `desktop/renderer/app.ts:1866-1888`; APPA-252 is missing |
| APPA-364 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/views/steps.rs:99`; test `native/crates/lucid-ui/tests/chat_views.rs:560 ::step_window_folds_short_calls`; no after still. Propose partial: no still of the step window |
| APPA-365 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:291`; test `native/crates/lucid-ui/src/areas/chat/hud.rs:924 (phase_for_tool asserts)`; no after still. Propose partial: no still shows a tool phase |
| APPA-366 | DUP CHAT-109 | APPA `desktop/renderer/app.ts:3227` = CHAT-109 `desktop/renderer/answer_chips.ts:97-157`, `desktop/renderer/app.ts:2177-2186`; CHAT-109 is missing. In Rust: chat_views.rs::chips_between_prose_replace_the_window |
| APPA-367 | DUP APPA-249 | APPA `desktop/renderer/app.ts:3240-3256` = APPA-249 `desktop/renderer/app.ts:1797-1808`; APPA-249 is missing |
| APPA-368 | DUP FLEET-104 | APPA `desktop/renderer/app.ts:3231-3234` = FLEET-104 `desktop/renderer/fleet_grid.ts:2048-2051`; FLEET-104 is missing |
| APPA-369 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:630`; no test (none asserts the phase); no after still. Propose partial: no test or still |
| APPA-370 | DUP CHAT-179 | APPA `desktop/renderer/app.ts:3265-3269` = CHAT-179 `desktop/renderer/judgment_trace_view.ts:52-90`, `desktop/renderer/app.ts:3266`; CHAT-179 is missing. In Rust: chat/views/judgment.rs:148, chat_views.rs::settled_turn_views |
| APPA-371 | DUP CHAT-182 | APPA `desktop/renderer/app.ts:3349` = CHAT-182 `desktop/renderer/judgment_trace_view.ts:119-123`, `desktop/renderer/app.ts:3349`; CHAT-182 is missing. copy constants only in Rust |
| APPA-372 | DUP CHAT-187 | APPA `desktop/renderer/app.ts:3270-3276` = CHAT-187 `desktop/renderer/app.ts:2228-2330`, `desktop/subagent_activity.ts:164-193`; CHAT-187 is missing. In Rust: chat/hud.rs:617 phase plus delegation card |
| APPA-373 | DUP FLEET-219 | APPA `desktop/renderer/app.ts:3277-3284` = FLEET-219 `desktop/renderer/fleet_orbit.ts:1489-1532`, `desktop/renderer/app.ts:3283`; FLEET-219 is missing |
| APPA-374 | DUP APPA-261 | APPA `desktop/renderer/app.ts:3285-3305` = APPA-261 `desktop/renderer/app.ts:2001-2009`; APPA-261 is missing |
| APPA-375 | DUP APPA-266 | APPA `desktop/renderer/app.ts:3303` = APPA-266 `desktop/renderer/app.ts:2049-2058`; APPA-266 is missing |
| APPA-376 | DUP CHAT-082 | APPA `desktop/renderer/app.ts:3300` = CHAT-082 `desktop/renderer/voice_approval.ts:84-131`, `desktop/renderer/app.ts:6139-6145`; CHAT-082 is missing |
| APPA-377 | MISSING | APPA-S17 |
| APPA-378 | DUP CHAT-038 | APPA `desktop/renderer/app.ts:3308` = CHAT-038 `desktop/renderer/chat_images.ts:20-80`; CHAT-038 is partial. In Rust: inline images and Download; no push-to-preview |
| APPA-379 | DUP WORKSPACE-045 | APPA `desktop/renderer/app.ts:3309-3310` = WORKSPACE-045 `desktop/preview_resolve.ts:223-242`, `desktop/acp_backend.ts:1412-1422`; WORKSPACE-045 is missing |
| APPA-380 | DUP WORKSPACE-439 | APPA `desktop/renderer/app.ts:3311` = WORKSPACE-439 `desktop/renderer/app.ts:11433`, `desktop/renderer/app.ts:11460`; WORKSPACE-439 is missing |
| APPA-381 | DUP FLEET-569 | APPA `desktop/renderer/app.ts:3312` = FLEET-569 `desktop/renderer/app.ts:12829-12850`; FLEET-569 is missing |
| APPA-382 | MISSING | APPA-S18 |
| APPA-383 | DUP SETTINGS-132 | APPA `desktop/renderer/app.ts:3314` = SETTINGS-132 `desktop/renderer/secret_intake.ts:94-104`, `desktop/renderer/secret_intake.ts:147-150`; SETTINGS-132 is partial |
| APPA-384 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:688`; test `native/crates/lucid-ui/tests/chat_turn.rs:219 ::hud_clock_ticks_then_settles_with_figures`; after still: APPA-333-after-*. Propose partial: only the HUD updates; no status bar or metrics rail |
| APPA-385 | DUP CHAT-149 | APPA `desktop/renderer/app.ts:3320-3326` = CHAT-149 `desktop/turn_pending.ts:42-92`; CHAT-149 is missing. In Rust: chat_views.rs::slow_notice_and_one_toast |
| APPA-386 | DUP RUNTIME-459 | APPA `desktop/renderer/app.ts:3329` = RUNTIME-459 `desktop/renderer/app.ts:3329`, `desktop/health_watch.ts:24`; RUNTIME-459 is missing. In Rust: chat/hud.rs:648, hud.rs unit test at 949 |
| APPA-387 | DUP SETTINGS-540 | APPA `desktop/renderer/app.ts:3332` = SETTINGS-540 `desktop/renderer/model_families.ts:442-495`, `desktop/renderer/app.ts:2347-2400`; SETTINGS-540 is missing |
| APPA-388 | DUP SETTINGS-078 | APPA `desktop/renderer/app.ts:3340-3343` = SETTINGS-078 `desktop/account_policy.ts:132-144`, `desktop/dev.ts:6287-6291`; SETTINGS-078 is missing |
| APPA-389 | DUP FLEET-299 | APPA `desktop/renderer/app.ts:3351` = FLEET-299 `desktop/renderer/agents_rail.ts:400-412`, `desktop/renderer/app.ts:3351`; FLEET-299 is partial |
| APPA-390 | IN-RUST | `native/crates/lucid-ui/src/areas/repo_git/mod.rs:434`; test `native/crates/lucid-ui/tests/repo_git_sessions.rs:293 ::the_list_reloads_after_fifteen_seconds_a_turn_and_a_workspace_switch`; no after still. Propose partial: session list and repo refresh only; no budget, mode or knowledge refresh |
| APPA-391 | DUP FLEET-489 | APPA `desktop/renderer/app.ts:3366` = FLEET-489 `desktop/renderer/agent_activate.ts:83-96`, `desktop/renderer/app.ts:4105`; FLEET-489 is partial |
| APPA-392 | DUP CHAT-114 | APPA `desktop/renderer/app.ts:3367` = CHAT-114 `desktop/renderer/queue_model.ts:87-93`; CHAT-114 is missing. In Rust: chat_views.rs::turn_end_sends_the_first_staged_prompt |
| APPA-393 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:249`; test `native/crates/lucid-ui/tests/chat_area.rs:225 ::dropped_stream_shows_a_notice_not_answer_text`; no after still. Propose partial: notice text differs from "Connection interrupted: <error>" |
| APPA-394 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:17`; test `native/crates/lucid-ui/tests/chat_turn.rs:488 ::reconnect_banner_rejoins_or_says_why_not`; after still: APPA-394-after-*. Propose partial: still shows the lost phase while recovery runs, not the Reconnect button |
| APPA-395 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:700`; test `native/crates/lucid-ui/tests/chat_turn.rs:488 ::reconnect_banner_rejoins_or_says_why_not`; no after still. Propose partial: no still of Reconnect or its error |
| APPA-396 | MISSING | APPA-S20 |
| APPA-397 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:357`; test `native/crates/lucid-ui/tests/chat_turn.rs:542 ::failed_stop_shows_the_banner`; no after still. Propose partial: no still |
| APPA-398 | DUP CHAT-141 | APPA `desktop/renderer/app.ts:3436-3443` = CHAT-141 `desktop/renderer/toolfail_group.ts:42-51`; CHAT-141 is missing. In Rust: chat_views.rs::settled_turn_views |
| APPA-399 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/transcript.rs:505`; no test (none); no after still. Propose partial: plain notice: not clickable, no Security panel; untested |
| APPA-400 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:540`; no test (none); no after still. Propose partial: no Review or Dismiss buttons; untested |
| APPA-401 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:484`; no test (none); no after still. Propose partial: 3-row cap unverified (chat PORTING.md APPA-401) |
| APPA-402 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:499`; test `native/crates/lucid-ui/tests/chat_area.rs:146 ::send_is_disabled_until_the_composer_has_text`; after still: APPA-289-after-*. Propose parity |
| APPA-403 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:516`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: no still of the tooltip |
| APPA-404 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:504`; test `native/crates/lucid-ui/tests/chat_turn.rs:450 ::refused_send_pauses_then_gives_the_prompt_back`; no after still. Propose partial: no still of the tooltip |
| APPA-405 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/composer/mod.rs:496`; test `native/crates/lucid-ui/tests/chat_area.rs:178 ::stop_then_late_reply_adds_no_turn`; after still: APPA-333-after-*. Propose partial: text "Stop" without the square icon; no Stop for an attached lane turn |
| APPA-406 | DUP CHAT-115 | APPA `desktop/renderer/app.ts:3703-3722` = CHAT-115 `desktop/renderer/app.ts:3703-3709`; CHAT-115 is missing. In Rust: chat_views.rs::stop_guard_stop_holds_and_send_now |
| APPA-407 | MISSING | APPA-S20 |
| APPA-408 | MISSING | APPA-S17: no goal loop in Rust |
| APPA-409 | DUP CHAT-112 | APPA `desktop/renderer/app.ts:3505-3534` = CHAT-112 `desktop/renderer/queue_model.ts:35-50`, `desktop/renderer/app.ts:3505-3540`; CHAT-112 is missing. In Rust: chat_views.rs::staging_update_and_remove |
| APPA-410 | DUP CHAT-116 | APPA `desktop/renderer/app.ts:3527-3528` = CHAT-116 `desktop/renderer/app.ts:3527-3530`; CHAT-116 is partial. In Rust: chat_views.rs::staging_update_and_remove (no mid-turn badge after steer) |
| APPA-411 | DUP CHAT-116 | APPA `desktop/renderer/app.ts:3530` = CHAT-116 `desktop/renderer/app.ts:3527-3530`; CHAT-116 is partial. In Rust: chat_views.rs::staging_update_and_remove |
| APPA-412 | DUP CHAT-117 | APPA `desktop/renderer/app.ts:3517` = CHAT-117 `desktop/renderer/app.ts:3515-3516`; CHAT-117 is missing |
| APPA-413 | DUP CHAT-117 | APPA `desktop/renderer/app.ts:3556` = CHAT-117 `desktop/renderer/app.ts:3515-3516`; CHAT-117 is missing |
| APPA-414 | DUP CHAT-118 | APPA `desktop/renderer/app.ts:3519-3520` = CHAT-118 `desktop/renderer/app.ts:3518-3520`; CHAT-118 is missing |
| APPA-415 | DUP CHAT-119 | APPA `desktop/renderer/app.ts:3524` = CHAT-119 `desktop/renderer/app.ts:3524`; CHAT-119 is missing. In Rust: chat_views.rs::stop_guard_stop_holds_and_send_now |
| APPA-416 | DUP CHAT-119 | APPA `desktop/renderer/app.ts:3573` = CHAT-119 `desktop/renderer/app.ts:3524`; CHAT-119 is missing. In Rust: chat_views.rs::stop_guard_stop_holds_and_send_now |
| APPA-417 | DUP CHAT-120 | APPA `desktop/renderer/app.ts:3525` = CHAT-120 `desktop/renderer/app.ts:3522-3525`, `desktop/renderer/queue_model.ts:96-110`; CHAT-120 is missing |
| APPA-418 | DUP CHAT-120 | APPA `desktop/renderer/app.ts:3523` = CHAT-120 `desktop/renderer/app.ts:3522-3525`, `desktop/renderer/queue_model.ts:96-110`; CHAT-120 is missing |
| APPA-419 | DUP CHAT-120 | APPA `desktop/renderer/app.ts:3602-3612` = CHAT-120 `desktop/renderer/app.ts:3522-3525`, `desktop/renderer/queue_model.ts:96-110`; CHAT-120 is missing. copy model only (chat/queue.rs notices). carry: the starting and running toasts and the transcript note "Running in parallel in <lane> (branch <b>): <text>" (`app.ts:3602-3612`); CHAT-263 has only the not-mid-turn wording |
| APPA-420 | DUP CHAT-259 | APPA `desktop/renderer/app.ts:3567` = CHAT-259 `desktop/renderer/queue_model.ts:183-188`, `desktop/renderer/app.ts:3616`; CHAT-259 is missing. refusal model only (chat/queue.rs) |
| APPA-421 | DUP CHAT-121 | APPA `desktop/renderer/app.ts:3526` = CHAT-121 `desktop/renderer/queue_model.ts:49-58`, `desktop/renderer/app.ts:3526`; CHAT-121 is partial. In Rust: text only, chat_views.rs::staging_update_and_remove |
| APPA-422 | DUP CHAT-121 | APPA `desktop/renderer/app.ts:3548` = CHAT-121 `desktop/renderer/queue_model.ts:49-58`, `desktop/renderer/app.ts:3526`; CHAT-121 is partial. In Rust: chat_views.rs::staging_update_and_remove |
| APPA-423 | DUP CHAT-122 | APPA `desktop/renderer/app.ts:3532` = CHAT-122 `desktop/renderer/app.ts:3532`; CHAT-122 is missing. In Rust: chat_views.rs::staging_update_and_remove |
| APPA-424 | DUP CHAT-123 | APPA `desktop/renderer/app.ts:3512` = CHAT-123 `desktop/renderer/app.ts:3631-3640`; CHAT-123 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-425 | DUP CHAT-123 | APPA `desktop/renderer/app.ts:3637` = CHAT-123 `desktop/renderer/app.ts:3631-3640`; CHAT-123 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-426 | DUP CHAT-123 | APPA `desktop/renderer/app.ts:3638` = CHAT-123 `desktop/renderer/app.ts:3631-3640`; CHAT-123 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-427 | DUP CHAT-124 | APPA `desktop/renderer/app.ts:3640-3649` = CHAT-124 `desktop/interject_store.ts:42-60`, `desktop/renderer/app.ts:3564-3570`; CHAT-124 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-428 | DUP SHELL-236 | APPA `desktop/renderer/app.ts:3659` = SHELL-236 `desktop/renderer/ctxmenu.ts:132`, `desktop/renderer/ctxmenu.ts:145`; SHELL-236 is missing |
| APPA-429 | DUP CHAT-124 | APPA `desktop/renderer/app.ts:3754-3757` = CHAT-124 `desktop/interject_store.ts:42-60`, `desktop/renderer/app.ts:3564-3570`; CHAT-124 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-430 | DUP CHAT-125 | APPA `desktop/renderer/app.ts:3758-3772` = CHAT-125 `desktop/renderer/queue_model.ts:66-84`; CHAT-125 is missing. In Rust: chat_views.rs::context_menu_copy_and_steer |
| APPA-431 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/turn_end.rs:182`; test `native/crates/lucid-ui/tests/chat_turn.rs:416 ::no_response_card_and_health_note_with_dismiss`; after still: APPA-289-after-*. Propose parity |
| APPA-432 | MISSING | APPA-S20 |
| APPA-433 | DUP FLEET-706 | APPA `desktop/renderer/app.ts:3836-3884` = FLEET-706 `desktop/renderer/spoke_prefs.ts:104-112`, `desktop/renderer/app.ts:7033-7041`; FLEET-706 is missing |
| APPA-434 | DUP FLEET-481 | APPA `desktop/renderer/app.ts:3908-3911` = FLEET-481 `desktop/renderer/agent_activate.ts:58-68`, `desktop/renderer/app.ts:3908-3911`; FLEET-481 is partial |
| APPA-435 | DUP FLEET-497 | APPA `desktop/renderer/app.ts:3916-3939` = FLEET-497 `desktop/renderer/app.ts:3912-3939`; FLEET-497 is partial |
| APPA-437 | DUP FLEET-499 | APPA `desktop/renderer/app.ts:3934` = FLEET-499 `desktop/renderer/agent_activate.ts:109-111`, `desktop/renderer/app.ts:3934`; FLEET-499 is partial |
| APPA-438 | DUP FLEET-483 | APPA `desktop/renderer/app.ts:3965` = FLEET-483 `desktop/renderer/app.ts:3965`, `desktop/renderer/app.ts:3977`; FLEET-483 is partial |
| APPA-439 | DUP FLEET-495 | APPA `desktop/renderer/app.ts:3962` = FLEET-495 `desktop/renderer/app.ts:3962`; FLEET-495 is missing |
| APPA-440 | DUP FLEET-496 | APPA `desktop/renderer/app.ts:3963` = FLEET-496 `desktop/renderer/app.ts:3963`, `desktop/renderer/app.ts:4020-4029`; FLEET-496 is missing |
| APPA-441 | DUP FLEET-489 | APPA `desktop/renderer/app.ts:3971` = FLEET-489 `desktop/renderer/agent_activate.ts:83-96`, `desktop/renderer/app.ts:4105`; FLEET-489 is partial |
| APPA-442 | DUP FLEET-471 | APPA `desktop/renderer/app.ts:3975` = FLEET-471 `desktop/renderer/agent_spinup.ts:439-445`, `desktop/renderer/app.ts:4951-4960`; FLEET-471 is missing |
| APPA-443 | DUP FLEET-493 | APPA `desktop/renderer/app.ts:3995-4003` = FLEET-493 `desktop/renderer/agent_activate.ts:123-125`, `desktop/renderer/app.ts:3999-4003`; FLEET-493 is partial |
| APPA-444 | DUP FLEET-486 | APPA `desktop/renderer/app.ts:3992-3994` = FLEET-486 `desktop/renderer/agent_activate.ts:67`, `desktop/renderer/app.ts:4068`; FLEET-486 is partial |
| APPA-445 | DUP FLEET-484 | APPA `desktop/renderer/app.ts:4056-4099` = FLEET-484 `desktop/renderer/agent_activate.ts:147-157`, `desktop/renderer/app.ts:4056-4099`; FLEET-484 is partial |
| APPA-446 | DUP FLEET-485 | APPA `desktop/renderer/app.ts:4067` = FLEET-485 `desktop/renderer/app.ts:4067`, `desktop/renderer/app.ts:4097`; FLEET-485 is partial |
| APPA-447 | DUP FLEET-486 | APPA `desktop/renderer/app.ts:4068` = FLEET-486 `desktop/renderer/agent_activate.ts:67`, `desktop/renderer/app.ts:4068`; FLEET-486 is partial |
| APPA-448 | DUP FLEET-487 | APPA `desktop/renderer/app.ts:4069` = FLEET-487 `desktop/renderer/app.ts:4069`, `desktop/renderer/app.ts:4081`; FLEET-487 is missing |
| APPA-449 | DUP FLEET-487 | APPA `desktop/renderer/app.ts:4080-4096` = FLEET-487 `desktop/renderer/app.ts:4069`, `desktop/renderer/app.ts:4081`; FLEET-487 is missing |
| APPA-450 | DUP FLEET-488 | APPA `desktop/renderer/app.ts:4101-4118` = FLEET-488 `desktop/renderer/agent_activate.ts:140-142`, `desktop/renderer/app.ts:4101-4108`; FLEET-488 is missing |
| APPA-451 | DUP FLEET-489 | APPA `desktop/renderer/app.ts:4105` = FLEET-489 `desktop/renderer/agent_activate.ts:83-96`, `desktop/renderer/app.ts:4105`; FLEET-489 is partial |
| APPA-452 | DUP FLEET-490 | APPA `desktop/renderer/app.ts:4128` = FLEET-490 `desktop/renderer/app.ts:4128`; FLEET-490 is missing |
| APPA-453 | DUP FLEET-067 | APPA `desktop/renderer/app.ts:4132-4207` = FLEET-067 `desktop/renderer/fleet_grid.ts:1651`, `desktop/renderer/fleet_grid.ts:1813-1829`; FLEET-067 is missing |
| APPA-454 | DUP CHAT-046 | APPA `desktop/renderer/app.ts:4145-4152` = CHAT-046 `desktop/renderer/composer_target.ts:92-115`, `desktop/renderer/app.ts:4149`; CHAT-046 is missing |
| APPA-455 | MISSING | APPA-S20 |
| APPA-456 | DUP CHAT-044 | APPA `desktop/renderer/app.ts:4168` = CHAT-044 `desktop/renderer/composer_target.ts:80-83`; CHAT-044 is missing |
| APPA-457 | MISSING | APPA-S20 |
| APPA-458 | MISSING | APPA-S20 |
| APPA-459 | DUP CHAT-048 | APPA `desktop/renderer/app.ts:4193` = CHAT-048 `desktop/renderer/composer_target.ts:128-148`; CHAT-048 is missing |
| APPA-460 | DUP FLEET-014 | APPA `desktop/renderer/app.ts:4198-4199` = FLEET-014 `desktop/renderer/fleet_grid.ts:335-337`, `desktop/renderer/app.ts:4194-4198`; FLEET-014 is missing |
| APPA-461 | DUP FLEET-706 | APPA `desktop/renderer/app.ts:4156` = FLEET-706 `desktop/renderer/spoke_prefs.ts:104-112`, `desktop/renderer/app.ts:7033-7041`; FLEET-706 is missing |
| APPA-462 | MISSING | APPA-S20 |
| APPA-463 | DUP CHAT-042 | APPA `desktop/renderer/app.ts:4211-4254` = CHAT-042 `desktop/renderer/composer_target.ts:56`; CHAT-042 is missing |
| APPA-464 | MISSING | APPA-S20 |
| APPA-465 | MISSING | APPA-S20 |
| APPA-466 | DUP CHAT-045 | APPA `desktop/renderer/app.ts:4249` = CHAT-045 `desktop/renderer/composer_target.ts:85-88`; CHAT-045 is missing |
| APPA-467 | MISSING | APPA-S20 |
| APPA-468 | DUP FLEET-219 | APPA `desktop/renderer/app.ts:4269-4272` = FLEET-219 `desktop/renderer/fleet_orbit.ts:1489-1532`, `desktop/renderer/app.ts:3283`; FLEET-219 is missing |
| APPA-469 | MISSING | APPA-S20 |
| APPA-470 | MISSING | APPA-S20 |
| APPA-471 | MISSING | APPA-S20 |
| APPA-472 | MISSING | APPA-S20 |
| APPA-473 | DUP FLEET-104 | APPA `desktop/renderer/app.ts:4322-4324` = FLEET-104 `desktop/renderer/fleet_grid.ts:2048-2051`; FLEET-104 is missing |
| APPA-474 | MISSING | APPA-S20 |
| APPA-475 | MISSING | APPA-S20 |
| APPA-476 | MISSING | APPA-S20 |
| APPA-477 | MISSING | APPA-S20 |
| APPA-478 | MISSING | APPA-S20 |
| APPA-479 | DUP FLEET-299 | APPA `desktop/renderer/app.ts:4359` = FLEET-299 `desktop/renderer/agents_rail.ts:400-412`, `desktop/renderer/app.ts:3351`; FLEET-299 is partial |
| APPA-480 | DUP FLEET-730 | APPA `desktop/renderer/app.ts:4409-4414` = FLEET-730 `desktop/renderer/lane_view.ts:182-187`, `desktop/renderer/lane_view.ts:337-349`; FLEET-730 is missing |
| APPA-481 | MISSING | APPA-S20 |
| APPA-482 | DUP CHAT-041 | APPA `desktop/renderer/app.ts:4477-4497` = CHAT-041 `desktop/renderer/composer_target.ts:43-57`, `desktop/renderer/app.ts:4484`; CHAT-041 is missing |
| APPA-483 | DUP CHAT-042 | APPA `desktop/renderer/app.ts:4489-4495` = CHAT-042 `desktop/renderer/composer_target.ts:56`; CHAT-042 is missing |
| APPA-484 | DUP FLEET-204 | APPA `desktop/renderer/app.ts:4480-4481` = FLEET-204 `desktop/renderer/fleet_orbit.ts:1348-1415`, `desktop/renderer/fleet_orbit.ts:1326-1345`; FLEET-204 is missing |
| APPA-485 | DUP CHAT-043 | APPA `desktop/renderer/app.ts:4501-4507` = CHAT-043 `desktop/renderer/composer_target.ts:65-76`; CHAT-043 is missing |
| APPA-486 | MISSING | APPA-S19 |
| APPA-487 | MISSING | APPA-S19 |
| APPA-488 | MISSING | APPA-S19: "Not staged" toast exists (mod.rs:1176) but no chooser |
| APPA-489 | MISSING | APPA-S19 |
| APPA-490 | MISSING | APPA-S19 |
| APPA-491 | MISSING | APPA-S19 |
| APPA-492 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:879`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose parity |
| APPA-493 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:751`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose parity |
| APPA-494 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:751`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose parity |
| APPA-495 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:771`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose partial: only the empty line is tested, not the "Waiting on:" list |
| APPA-496 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:751`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose parity |
| APPA-497 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/hud.rs:897`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; after still: APPA-333-after-*. Propose partial: main session only, no attached-lane target |
| APPA-498 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:718`; test `native/crates/lucid-ui/tests/chat_turn.rs:603 ::checkin_card_opens_closes_and_asks`; no after still. Propose partial: only the "sent" note is tested; no still |
| APPA-499 | IN-RUST | `native/crates/lucid-ui/src/areas/chat/mod.rs:737`; no test (none); no after still. Propose partial: refusal untested |
| APPA-500 | MISSING | APPA-S17: Esc and x close it, click outside does not (hud.rs:879) |
| APPA-501 | MISSING | APPA-S02 |
| APPA-502 | MISSING | APPA-S02 |
| APPA-503 | DUP CREATOR-234 | APPA `desktop/renderer/app.ts:4657-4661` = CREATOR-234 `desktop/renderer/creator_monitor.ts:139-180`; CREATOR-234 is missing |
| APPA-504 | DUP CREATOR-238 | APPA `desktop/renderer/app.ts:4659` = CREATOR-238 `desktop/renderer/app.ts:4657-4661`, `desktop/renderer/creator_monitor.ts:284-299`; CREATOR-238 is missing |
| APPA-505 | MISSING | APPA-S02: background refresh of the tab; CREATOR-234..246 are the widgets inside it |
| APPA-506 | MISSING | APPA-S02 |
| APPA-507 | DUP APPA-111 | APPA `desktop/renderer/app.ts:4697` = APPA-111 `desktop/renderer/app.ts:655`; APPA-111 is missing |
| APPA-508 | DUP APPA-112 | APPA `desktop/renderer/app.ts:4697` = APPA-112 `desktop/renderer/app.ts:343`; APPA-112 is missing |
| APPA-509 | MISSING | APPA-S02 |
| APPA-510 | MISSING | APPA-S02 |
| APPA-511 | MISSING | APPA-S03 |
| APPA-512 | MISSING | APPA-S03 |
| APPA-513 | MISSING | APPA-S03 |
| APPA-514 | MISSING | APPA-S03 |
| APPA-515 | MISSING | APPA-S03 |
| APPA-516 | MISSING | APPA-S03 |
| APPA-517 | MISSING | APPA-S03 |
| APPA-518 | MISSING | APPA-S03 |
| APPA-520 | DUP FLEET-687 | APPA `desktop/renderer/app.ts:4763-4764` = FLEET-687 `desktop/renderer/jobs_view.ts:103-117`, `desktop/renderer/app.ts:4763-4764`; FLEET-687 is partial. In Rust: jobs/draw.rs tile in the Jobs area, not in a metrics rail |
| APPA-521 | DUP FLEET-688 | APPA `desktop/renderer/app.ts:4784` = FLEET-688 `desktop/renderer/jobs_view.ts:120-143`, `desktop/renderer/app.ts:4783-4784`; FLEET-688 is missing |
| APPA-522 | DUP FLEET-687 | APPA `desktop/renderer/app.ts:4785-4786` = FLEET-687 `desktop/renderer/jobs_view.ts:103-117`, `desktop/renderer/app.ts:4763-4764`; FLEET-687 is partial |
| APPA-523 | MISSING | APPA-S03 |
| APPA-524 | IN-RUST | `native/crates/lucid-ui/src/areas/jobs/mod.rs:479`; no test (none asserts the 60 s poll); no after still. Propose partial: polls while the Jobs area runs; untested; no metrics rail to refresh |
| APPA-525 | DUP FLEET-689 | APPA `desktop/renderer/app.ts:4817-4825` = FLEET-689 `desktop/renderer/jobs_view.ts:225-233`, `desktop/renderer/app.ts:4823-4825`; FLEET-689 is missing. In Rust: jobs_view.rs::fleet_689_esc_closes_the_sheet |
| APPA-526 | IN-RUST | `native/crates/lucid-ui/src/areas/jobs/mod.rs:463`; test `native/crates/lucid-ui/tests/jobs_view.rs:535 ::error_state_says_the_engine_did_not_answer`; no after still. Propose partial: no still of the toast |
| APPA-527 | DUP FLEET-690 | APPA `desktop/renderer/app.ts:4831` = FLEET-690 `desktop/renderer/jobs_view.ts:230`; FLEET-690 is missing. In Rust: jobs_view.rs::fleet_690_empty_state_text_exact |
| APPA-528 | DUP FLEET-689 | APPA `desktop/renderer/app.ts:4833-4834` = FLEET-689 `desktop/renderer/jobs_view.ts:225-233`, `desktop/renderer/app.ts:4823-4825`; FLEET-689 is missing |
| APPA-529 | DUP FLEET-698 | APPA `desktop/renderer/app.ts:4835-4844` = FLEET-698 `desktop/renderer/jobs_view.ts:211-222`, `desktop/renderer/app.ts:4841-4844`; FLEET-698 is missing |
| APPA-530 | DUP FLEET-700 | APPA `desktop/renderer/app.ts:4849-4856` = FLEET-700 `desktop/renderer/jobs_view.ts:327-335`, `desktop/renderer/jobs_view.ts:147-160`; FLEET-700 is missing |
| APPA-531 | DUP FLEET-700 | APPA `desktop/renderer/app.ts:4857` = FLEET-700 `desktop/renderer/jobs_view.ts:327-335`, `desktop/renderer/jobs_view.ts:147-160`; FLEET-700 is missing |
| APPA-532 | DUP FLEET-702 | APPA `desktop/renderer/app.ts:4895-4900` = FLEET-702 `desktop/renderer/jobs_view.ts:287-313`, `desktop/renderer/app.ts:4875-4903`; FLEET-702 is missing |
| APPA-533 | DUP FLEET-702 | APPA `desktop/renderer/app.ts:4877-4882` = FLEET-702 `desktop/renderer/jobs_view.ts:287-313`, `desktop/renderer/app.ts:4875-4903`; FLEET-702 is missing |
| APPA-534 | DUP FLEET-695 | APPA `desktop/renderer/app.ts:4907-4913` = FLEET-695 `desktop/renderer/jobs_view.ts:201`, `desktop/renderer/jobs_view.ts:262-267`; FLEET-695 is missing |
| APPA-535 | DUP FLEET-695 | APPA `desktop/renderer/app.ts:4878-4893` = FLEET-695 `desktop/renderer/jobs_view.ts:201`, `desktop/renderer/jobs_view.ts:262-267`; FLEET-695 is missing |
| APPA-536 | DUP FLEET-695 | APPA `desktop/renderer/app.ts:4865-4870` = FLEET-695 `desktop/renderer/jobs_view.ts:201`, `desktop/renderer/jobs_view.ts:262-267`; FLEET-695 is missing |
| APPA-537 | DUP FLEET-693 | APPA `desktop/renderer/app.ts:4915-4916` = FLEET-693 `desktop/renderer/jobs_view.ts:199`, `desktop/renderer/app.ts:4920-4921`; FLEET-693 is missing |
| APPA-538 | DUP FLEET-694 | APPA `desktop/renderer/app.ts:4917-4918` = FLEET-694 `desktop/renderer/jobs_view.ts:200`, `desktop/renderer/app.ts:4922-4923`; FLEET-694 is missing |
| APPA-539 | DUP FLEET-696 | APPA `desktop/renderer/app.ts:4919-4920` = FLEET-696 `desktop/renderer/jobs_view.ts:171-175`, `desktop/renderer/jobs_view.ts:202-205`; FLEET-696 is missing |
| APPA-540 | DUP FLEET-697 | APPA `desktop/renderer/app.ts:4921-4922` = FLEET-697 `desktop/renderer/jobs_view.ts:203`, `desktop/renderer/app.ts:4926-4927`; FLEET-697 is missing |
| APPA-541 | DUP FLEET-471 | APPA `desktop/renderer/app.ts:4941-4960` = FLEET-471 `desktop/renderer/agent_spinup.ts:439-445`, `desktop/renderer/app.ts:4951-4960`; FLEET-471 is missing |
| APPA-542 | DUP FLEET-444 | APPA `desktop/renderer/app.ts:4963-4980` = FLEET-444 `desktop/renderer/agent_buddy.ts:676`, `desktop/renderer/agent_buddy.ts:749-753`; FLEET-444 is missing |
| APPA-543 | DUP FLEET-446 | APPA `desktop/renderer/app.ts:4983-4984` = FLEET-446 `desktop/renderer/agent_buddy.ts:752`, `desktop/renderer/app.ts:4983-4984`; FLEET-446 is missing |
| APPA-544 | DUP APPA-114 | APPA `desktop/renderer/app.ts:4986-4996` = APPA-114 `desktop/renderer/app.ts:659`; APPA-114 is missing |
| APPA-545 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:220 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card; links are plain text |
| APPA-546 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:223 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card; links are plain text |
| APPA-547 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:226 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-548 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:229 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-549 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:232 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-550 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:235 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-551 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:238 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; after still: SETTINGS-066-hub-accounts-after-* (open Claude card). Propose partial: no test asserts the hint text |
| APPA-552 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:241 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-553 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:244 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-554 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:247 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-555 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:250 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-556 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub.rs:253 (drawn hub_ui.rs:1455)`; test `native/crates/lucid-ui/tests/providers_hub.rs:516 ::providers_tile_opens_accordion_save_posts_and_clears_and_esc_closes (opens a card)`; no after still. Propose partial: no test asserts the hint text; no still of the open card |
| APPA-557 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub_ui.rs:1658`; test `native/crates/lucid-ui/tests/providers_hub.rs ::providers_hub_shows_the_subscription_notice`; after still: SETTINGS-550-hub-after-*. Propose parity |
| APPA-558 | MISSING | APPA-S23 |
| APPA-559 | MISSING | APPA-S23 |
| APPA-560 | MISSING | APPA-S23 |
| APPA-561 | DUP SETTINGS-037 | APPA `desktop/renderer/app.ts:5050-5057` = SETTINGS-037 `desktop/auth_status.ts:402-429`, `desktop/renderer/app.ts:5050-5057`; SETTINGS-037 is missing |
| APPA-562 | DUP SETTINGS-039 | APPA `desktop/renderer/app.ts:5074` = SETTINGS-039 `desktop/auth_status.ts:422`, `desktop/renderer/app.ts:5074`; SETTINGS-039 is missing |
| APPA-563 | DUP SETTINGS-076 | APPA `desktop/renderer/app.ts:5070` = SETTINGS-076 `desktop/auth_vault.ts:275-301`, `desktop/renderer/app.ts:5070`; SETTINGS-076 is partial |
| APPA-564 | DUP SETTINGS-062 | APPA `desktop/renderer/app.ts:5071-5074` = SETTINGS-062 `desktop/auth_vault.ts:57-80`, `desktop/dev.ts:6251-6262`; SETTINGS-062 is partial |
| APPA-565 | DUP SETTINGS-003 | APPA `desktop/renderer/app.ts:5075` = SETTINGS-003 `desktop/auth_status.ts:273`, `desktop/renderer/app.ts:5075-5080`; SETTINGS-003 is partial |
| APPA-566 | DUP SETTINGS-003 | APPA `desktop/renderer/app.ts:5079` = SETTINGS-003 `desktop/auth_status.ts:273`, `desktop/renderer/app.ts:5075-5080`; SETTINGS-003 is partial |
| APPA-567 | DUP SETTINGS-054 | APPA `desktop/renderer/app.ts:5084-5086` = SETTINGS-054 `desktop/oauth_failure.ts:66-79`, `desktop/dev.ts:2887-2893`; SETTINGS-054 is missing |
| APPA-568 | DUP PLAY-011 | APPA `desktop/renderer/app.ts:5090-5092` = PLAY-011 `desktop/renderer/app.ts:5090-5092`, `desktop/guides_manifest.ts:12-36`; PLAY-011 is missing. link model only (guides/link.rs:8), no card draws it |
| APPA-569 | MISSING | APPA-S23: guides/open.rs:23 has the toast, nothing calls it |
| APPA-570 | DUP SETTINGS-038 | APPA `desktop/renderer/app.ts:5094-5100` = SETTINGS-038 `desktop/auth_status.ts:410-418`, `desktop/renderer/app.ts:5094-5109`; SETTINGS-038 is partial |
| APPA-571 | DUP SETTINGS-557 | APPA `desktop/renderer/app.ts:5097` = SETTINGS-557 `desktop/renderer/app.ts:22764-22802`; SETTINGS-557 is missing |
| APPA-572 | DUP SETTINGS-557 | APPA `desktop/renderer/app.ts:5098` = SETTINGS-557 `desktop/renderer/app.ts:22764-22802`; SETTINGS-557 is missing |
| APPA-573 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub_ui.rs (extra fields)`; test `native/crates/lucid-ui/tests/providers_hub.rs:1180 ::providers_card_badges_and_extra_fields_post_and_clear`; after still: SETTINGS-023-hub-bedrock-fields-after-*. Propose partial: stills show Bedrock only; Azure and Vertex fields have no still |
| APPA-574 | DUP SETTINGS-011 | APPA `desktop/renderer/app.ts:5113-5114` = SETTINGS-011 `desktop/auth_status.ts:307-311`; SETTINGS-011 is partial |
| APPA-575 | DUP SETTINGS-067 | APPA `desktop/renderer/app.ts:5171-5180` = SETTINGS-067 `desktop/account_policy.ts:94`, `desktop/renderer/app.ts:5171-5180`; SETTINGS-067 is partial |
| APPA-576 | DUP SETTINGS-066 | APPA `desktop/renderer/app.ts:5143-5154` = SETTINGS-066 `desktop/account_policy.ts:94-131`, `desktop/dev.ts:563-576`; SETTINGS-066 is partial |
| APPA-577 | DUP SETTINGS-070 | APPA `desktop/renderer/app.ts:5152` = SETTINGS-070 `desktop/account_policy.ts:155-160`, `desktop/dev.ts:6300-6304`; SETTINGS-070 is partial |
| APPA-578 | DUP SETTINGS-071 | APPA `desktop/renderer/app.ts:5153` = SETTINGS-071 `desktop/auth_vault.ts:213-232`, `desktop/dev.ts:6305-6326`; SETTINGS-071 is partial |
| APPA-579 | DUP SETTINGS-068 | APPA `desktop/renderer/app.ts:5149` = SETTINGS-068 `desktop/auth_vault.ts:122-150`, `desktop/auth_vault.ts:195-211`; SETTINGS-068 is partial |
| APPA-580 | DUP SETTINGS-069 | APPA `desktop/renderer/app.ts:5156-5162` = SETTINGS-069 `desktop/account_policy.ts:155-160`, `desktop/dev.ts:6292-6299`; SETTINGS-069 is partial |
| APPA-581 | DUP SETTINGS-075 | APPA `desktop/renderer/app.ts:5163-5165` = SETTINGS-075 `desktop/renderer/app.ts:5163-5165`; SETTINGS-075 is partial |
| APPA-582 | DUP SETTINGS-066 | APPA `desktop/renderer/app.ts:5186` = SETTINGS-066 `desktop/account_policy.ts:94-131`, `desktop/dev.ts:563-576`; SETTINGS-066 is partial |
| APPA-583 | IN-RUST | `native/crates/lucid-ui/src/areas/providers/hub_ui.rs`; test `native/crates/lucid-ui/tests/providers_hub.rs:739 ::providers_accounts_block_switch_add_rename_remove`; no after still. Propose partial: the Settings "Providers"/"Others" cards are not separately repainted or tested |
| APPA-584 | DUP SETTINGS-097 | APPA `desktop/renderer/app.ts:5265-5279` = SETTINGS-097 `desktop/asksage.ts:36-67`, `desktop/dev.ts:6388`; SETTINGS-097 is missing |
| APPA-585 | DUP SETTINGS-097 | APPA `desktop/renderer/app.ts:5266-5267` = SETTINGS-097 `desktop/asksage.ts:36-67`, `desktop/dev.ts:6388`; SETTINGS-097 is missing |
| APPA-586 | DUP SETTINGS-100 | APPA `desktop/renderer/app.ts:5262-5264` = SETTINGS-100 `desktop/renderer/app.ts:15261`; SETTINGS-100 is missing |
| APPA-587 | DUP SETTINGS-101 | APPA `desktop/renderer/app.ts:5284-5302` = SETTINGS-101 `desktop/asksage.ts:69-82`, `desktop/dev.ts:6389`; SETTINGS-101 is missing |
| APPA-588 | DUP SETTINGS-101 | APPA `desktop/renderer/app.ts:5288` = SETTINGS-101 `desktop/asksage.ts:69-82`, `desktop/dev.ts:6389`; SETTINGS-101 is missing |
| APPA-589 | DUP SETTINGS-101 | APPA `desktop/renderer/app.ts:5300` = SETTINGS-101 `desktop/asksage.ts:69-82`, `desktop/dev.ts:6389`; SETTINGS-101 is missing |
| APPA-590 | DUP SETTINGS-102 | APPA `desktop/renderer/app.ts:5292-5298` = SETTINGS-102 `desktop/asksage.ts:84-104`, `desktop/renderer/app.ts:5292-5298`; SETTINGS-102 is missing |
| APPA-591 | DUP SETTINGS-192 | APPA `desktop/renderer/app.ts:5313-5326` = SETTINGS-192 `desktop/renderer/app.ts:5320-5321`; SETTINGS-192 is missing |
| APPA-592 | DUP SETTINGS-191 | APPA `desktop/renderer/app.ts:5311-5319` = SETTINGS-191 `desktop/renderer/app.ts:5311-5319`, `desktop/renderer/app.ts:20943-20948`; SETTINGS-191 is missing |
| APPA-593 | DUP SETTINGS-230 | APPA `desktop/renderer/app.ts:5325` = SETTINGS-230 `desktop/renderer/app.ts:7496`; SETTINGS-230 is missing |
| APPA-594 | MISSING | APPA-S24 |
| APPA-595 | MISSING | APPA-S24 |
| APPA-596 | MISSING | APPA-S24 |
| APPA-597 | DUP SHELL-291 | APPA `desktop/renderer/app.ts:5377-5384` = SHELL-291 `desktop/renderer/first_run.ts:13-22`, `desktop/renderer/app.ts:5376-5384`; SHELL-291 is missing |
| APPA-598 | DUP SECURITY-009 | APPA `desktop/renderer/app.ts:5345` = SECURITY-009 `desktop/managed_config.ts:27-34`, `desktop/managed_config.ts:370-376`; SECURITY-009 is missing |
| APPA-599 | DUP SHELL-317 | APPA `desktop/renderer/app.ts:5340` = SHELL-317 `desktop/renderer/boot_cinematic.ts:141`, `desktop/renderer/boot_cinematic.ts:190-194`; SHELL-317 is missing |
| APPA-600 | MISSING | APPA-S24: areas/onboarding is NotPorted; twin APPD-664 |
| APPA-601 | DUP FLEET-294 | APPA `desktop/renderer/app.ts:5400` = FLEET-294 `desktop/renderer/agents_rail.ts:1413`, `desktop/renderer/app.ts:5400`; FLEET-294 is missing |
| APPA-602 | DUP SHELL-289 | APPA `desktop/renderer/app.ts:5407-5444` = SHELL-289 `desktop/renderer/app.ts:5418-5444`; SHELL-289 is missing |
| APPA-603 | DUP SETTINGS-548 | APPA `desktop/renderer/app.ts:5427` = SETTINGS-548 `desktop/renderer/app.ts:5407-5440`, `desktop/renderer/provider_hub.ts:96-102`; SETTINGS-548 is missing |
| APPA-604 | DUP SHELL-290 | APPA `desktop/renderer/app.ts:5428` = SHELL-290 `desktop/renderer/first_run.ts:7`, `desktop/renderer/app.ts:5413`; SHELL-290 is missing |
| APPA-605 | DUP SHELL-395 | APPA `desktop/renderer/app.ts:5430` = SHELL-395 `desktop/renderer/docs_links.ts:11-36`, `desktop/renderer/about.ts:66`; SHELL-395 is missing |
| APPA-606 | DUP SECURITY-254 | APPA `desktop/renderer/app.ts:5452-5489` = SECURITY-254 `desktop/renderer/app.ts:5452-5476`, `desktop/renderer/gov_onboarding.ts:46-50`; SECURITY-254 is missing. In Rust but not mounted: settings/security/gov_onboarding.rs has no app caller (same for 607-612) |
| APPA-607 | DUP SECURITY-255 | APPA `desktop/renderer/app.ts:5471` = SECURITY-255 `desktop/renderer/app.ts:5470`; SECURITY-255 is missing |
| APPA-608 | DUP SECURITY-256 | APPA `desktop/renderer/app.ts:5472` = SECURITY-256 `desktop/renderer/app.ts:5471`; SECURITY-256 is missing |
| APPA-609 | DUP SECURITY-258 | APPA `desktop/renderer/app.ts:5496-5545` = SECURITY-258 `desktop/renderer/app.ts:5496-5519`, `desktop/renderer/gov_onboarding.ts:20`; SECURITY-258 is missing |
| APPA-610 | DUP SECURITY-261 | APPA `desktop/renderer/app.ts:5508-5511` = SECURITY-261 `desktop/renderer/app.ts:5510-5511`; SECURITY-261 is missing |
| APPA-611 | DUP SECURITY-263 | APPA `desktop/renderer/app.ts:5516` = SECURITY-263 `desktop/renderer/app.ts:5516`, `desktop/renderer/gov_onboarding.ts:64-68`; SECURITY-263 is missing |
| APPA-612 | DUP SECURITY-265 | APPA `desktop/renderer/app.ts:5515` = SECURITY-265 `desktop/renderer/app.ts:5515`; SECURITY-265 is missing |
| APPA-613 | DUP SHELL-286 | APPA `desktop/renderer/app.ts:5549-5586` = SHELL-286 `desktop/renderer/tour.ts:40-62`, `desktop/renderer/app.ts:5549-5570`; SHELL-286 is missing |
| APPA-614 | DUP SHELL-287 | APPA `desktop/renderer/app.ts:5565` = SHELL-287 `desktop/renderer/app.ts:5566-5568`, `desktop/renderer/first_run.ts:13-22`; SHELL-287 is missing |
| APPA-615 | DUP SHELL-288 | APPA `desktop/renderer/app.ts:5569-5578` = SHELL-288 `desktop/renderer/tour.ts:67-69`; SHELL-288 is missing |
| APPA-616 | DUP APPA-089 | APPA `desktop/renderer/app.ts:5593-5606` = APPA-089 `desktop/renderer/app.ts:586-589`; APPA-089 is missing |
| APPA-617 | MISSING | APPA-S07 |
| APPA-618 | MISSING | APPA-S07 |
| APPA-619 | DUP APPA-034 | APPA `desktop/renderer/app.ts:5637-5649` = APPA-034 `desktop/renderer/app.ts:529`; APPA-034 is missing |
| APPA-620 | DUP FLEET-525 | APPA `desktop/renderer/app.ts:5647-5648` = FLEET-525 `desktop/renderer/agent_flow.ts:174-177`, `desktop/renderer/app.ts:6200-6222`; FLEET-525 is missing |
| APPA-621 | DUP ASK-001 | APPA `desktop/renderer/app.ts:5651-5695` = ASK-001 `desktop/renderer/ask_lucid_panel.ts:275-865`, `desktop/renderer/app.ts:5652-5695`; ASK-001 is partial |
| APPA-622 | DUP ASK-054 | APPA `desktop/renderer/app.ts:5658-5661` = ASK-054 `desktop/renderer/ask_lucid_panel.ts:160-177`, `desktop/renderer/ask_lucid_panel.ts:780-798`; ASK-054 is partial |
| APPA-623 | DUP ASK-011 | APPA `desktop/renderer/app.ts:5655` = ASK-011 `desktop/renderer/ask_lucid_panel.ts:855-859`, `desktop/dev.ts:7576-7579`; ASK-011 is missing |
| APPA-624 | DUP WORKSPACE-228 | APPA `desktop/renderer/app.ts:5864-5882` = WORKSPACE-228 `desktop/renderer/screen_digest.ts:134-161`, `desktop/renderer/app.ts:5864-5881`; WORKSPACE-228 is missing |
| APPA-625 | DUP ASK-070 | APPA `desktop/renderer/app.ts:5855-5858` = ASK-070 `desktop/ask_lucid_shot.ts:124-146`, `desktop/renderer/app.ts:5851-5859`; ASK-070 is missing |
| APPA-626 | DUP ASK-050 | APPA `desktop/renderer/app.ts:5691` = ASK-050 `desktop/renderer/ask_lucid_panel.ts:427-431`, `desktop/renderer/ask_lucid_panel.ts:766-768`; ASK-050 is partial |
| APPA-627 | DUP ASK-041 | APPA `desktop/renderer/app.ts:5692` = ASK-041 `desktop/renderer/ask_lucid_panel.ts:468-469`, `desktop/renderer/app.ts:5692`; ASK-041 is missing |
| APPA-628 | DUP ASK-055 | APPA `desktop/renderer/app.ts:5670-5671` = ASK-055 `desktop/renderer/ask_lucid_panel.ts:555-579`; ASK-055 is partial |
| APPA-629 | DUP ASK-020 | APPA `desktop/renderer/app.ts:5799-5828` = ASK-020 `desktop/renderer/ask_lucid_panel.ts:341-362`, `desktop/renderer/lucid_recs.ts:79-104`; ASK-020 is partial |
| APPA-630 | DUP ASK-031 | APPA `desktop/renderer/app.ts:5729-5731` = ASK-031 `desktop/renderer/app.ts:5728-5731`, `desktop/renderer/lucid_recs.ts:214-216`; ASK-031 is missing |
| APPA-631 | DUP ASK-035 | APPA `desktop/renderer/app.ts:5833-5849` = ASK-035 `desktop/renderer/lucid_recs.ts:166-171`, `desktop/renderer/app.ts:5836`; ASK-035 is partial |
| APPA-632 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5735-5752` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-633 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5760` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-634 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5761-5765` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-635 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5766-5770` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-636 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5771-5777` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-637 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5778-5782` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-638 | DUP WORKSPACE-559 | APPA `desktop/renderer/app.ts:5783-5791` = WORKSPACE-559 `desktop/renderer/app.ts:5739-5748`, `desktop/renderer/app.ts:5783-5791`; WORKSPACE-559 is missing |
| APPA-639 | DUP ASK-086 | APPA `desktop/renderer/app.ts:5792-5793` = ASK-086 `desktop/ask_lucid_actions.ts:94-102`, `desktop/renderer/app.ts:5756`; ASK-086 is partial |
| APPA-640 | DUP ASK-081 | APPA `desktop/renderer/app.ts:5758` = ASK-081 `desktop/renderer/ask_lucid_panel.ts:725-747`; ASK-081 is missing |
| APPA-641 | DUP ASK-085 | APPA `desktop/renderer/app.ts:5891-5904` = ASK-085 `desktop/renderer/app.ts:5891-5905`, `desktop/ask_lucid_actions.ts:26`; ASK-085 is partial |
| APPA-642 | DUP ASK-082 | APPA `desktop/renderer/app.ts:5907-5916` = ASK-082 `desktop/renderer/app.ts:5907-5915`, `desktop/ask_lucid_actions.ts:169-173`; ASK-082 is missing |
| APPA-643 | DUP ASK-083 | APPA `desktop/renderer/app.ts:5917-5922` = ASK-083 `desktop/renderer/app.ts:5916-5921`; ASK-083 is missing |
| APPA-644 | DUP ASK-087 | APPA `desktop/renderer/app.ts:5684-5690` = ASK-087 `desktop/renderer/app.ts:5926-5942`, `desktop/dev.ts:7471-7510`; ASK-087 is partial |
| APPA-645 | DUP ASK-084 | APPA `desktop/renderer/app.ts:5938-5940` = ASK-084 `desktop/renderer/app.ts:5944-5946`, `desktop/ask_lucid_actions.ts:181-204`; ASK-084 is missing |
