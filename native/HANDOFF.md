# Handoff of the Rust port

State of 2026-12-24, 06:45 UTC, staging at `afe01c89e`. Sources: GitHub, and the lead's backlog, last update and review ledger on r630. Where they disagree, GitHub is used. "Not checked" marks what nobody verified for this file.

## 1. What this is

The Rust port replaces LUCID's Electron desktop app with a native Rust program. The code is one Cargo workspace at `native/Cargo.toml` with crates under `native/crates/`; `native/lucid-relay` and `native/lucid-holder` stay outside it. All port work merges into the branch `staging/rust-integration`. The umbrella pull request is #914 (staging into master, a draft). Its body holds the merge gate and an index of every pull request merged into staging, 171 at the last count.

Who decides what:

- Alexander Blackwell directs the port. He set the order of work on 2026-12-23 (core first) and proposes the records ADR-R001, R004, R008 and R010.
- mlcyclops owns LUCID and accepts those records by merging #914, or says before what should be different. A person marks #914 ready. Nobody who works on the port merges it.
- emertins reviews. He reviewed about fifty of the port's pull requests on 2026-12-24 between 05:04 and 05:43 UTC, and his PC runs the Windows tests.

## 2. Where it stands

Milestone 1 is a packaged Rust app with the core screens on today's engine. It is reached when CoreSmoke (#1220, an 18-step day of a user in the real app) passes on the package on Linux and the ARM Mac, and on Windows as far as emertins' machines allow.

Merged into staging: the workspace and the client of the engine's HTTP API, the core screens (#1228), Settings in the look of the old app (#1187), the front door that starts the engine (#1152, #1211, #1223), omp and whisper-server started on demand (#1202), the close that ends omp's helpers (#1234), omp started in a folder of LUCID's own (#1230), and the TypeScript tests in staging's CI (#1241).

With a build from staging a person can start the app, sign in with a provider key, choose a folder, chat with a streamed answer, attach a file, run a slash command, change the model, allow or refuse a tool, stop an answer, open and resume sessions, change a setting, read a security notice and run a Fleet agent. CoreSmoke passed 16 of 18 steps on a package; the two failing steps were cured by #1228 and #1234, which are merged since. The run after those merges is not checked.

Not there: a package that people have been given (it is held, see step 6), a signed or notarized build, and a green Windows run. No ported engine module is in use: all 15 route groups in `docs/parity/engine-owners.json` belong to the TypeScript engine, so the engine's memory is what it was. Pages that are not ported open nowhere yet, because the old window (#1245) is a draft and off by default. Everything under "later" in section 4 is missing from the Rust app.

## 3. The next steps, in order

1. **#1253**, staging's own clippy line (one function had 101 lines of the 100 allowed). Marked ready. It waits for its Linux check and a merge. Until it is in, the Rust check of every other pull request fails on the merge with staging.
2. **#1250**, emertins' fix for points 1 and 2 of his review of #1228. Marked ready. It waits for its macOS check; its Windows run failed with 5 tests, whether all 5 are staging's own is not checked. #1254 (points 3 to 10) stands on it.
3. **#1248**, sessions start when LUCID's own extensions have reported. A draft. Its own review point is fixed; it waits for the commits that answer three review points it shares with #1246, its twin against master.
4. **#1249**, an answer names its request. A draft with conflicts. It waits for the fix of emertins' blocking point, which comes for it and for its twin #1247 together, then for a merge of staging and a check in the real window.
5. **#1235**, omp stops only when it says that nothing is open. A draft with conflicts, finished locally on top of #1248. It waits for #1248, then one push with an answer to each of the three review points.
6. **The cure of #1208** (the package). emertins' review has one blocking point, and the first package is held until that point is cured and shown by a real run. #1208 conflicts with staging; #1229 stands on it.
7. **The first package**, built from staging with #1228 and #1235. CoreSmoke (#1220) and `tools/lean_measure.ts` (#1194) run on it, and the table of both goes to the head. The Mac package is tried by hand (section 6) while the runner has no Accessibility permission.
8. **emertins' blocking points** on #1185, #1193 and #1200. Each blocks only its own draft and what stands on it. The review ledger lists all 83 points of his reviews with what is on staging.

## 4. Open pull requests of the port

Base is `staging/rust-integration` unless the row says otherwise. "Conflicts" is GitHub's word for the branch against its base. Grouping follows the order of work; a pull request that the order does not name is placed by its area. For the rows under "later", the order of work says: no review and no follow-up for now.

| # | What it is | State | Branch | Next step |
|---|---|---|---|---|
| 914 | Umbrella: staging into master | draft | `staging/rust-integration` | stays a draft until the parity gate passes |
| **Milestone 1** | | | | |
| 1253 | Engine port chosen in own function | ready, checks running | `fix/boot-start-lines` | merge (step 1) |
| 1250 | Approve releases the block pressed | ready, macOS check open | `fix/approve-names-its-block` | merge (step 2) |
| 1254 | Review points 3 to 10, core screens | draft, 2 checks failed | `fix/core-review-3-10` | after #1250; fix the checks |
| 1255 | Plugin card presses, one save per press | draft | `fix/rows-keep-their-press` | review |
| 1256 | Three tests that fail on Windows | draft, checks running | `fix/win-three` | Windows run on emertins' PC |
| 1251 | A read does not wait for the key store | draft, no review yet | `fix/vault-key-once` | review |
| 1248 | Sessions wait for LUCID's extensions | draft, waits for shared commits | `port/session-start` | step 3 |
| 1249 | A Fleet answer names its request | draft, conflicts | `port/ask-ids-window` | step 4 |
| 1235 | omp stops only when nothing is open | draft, conflicts, waits for #1248 | `port/lean-work` | step 5 |
| 1236 | Typed text kept, quieter idle window | draft, 1 check failed | `port/core-faults-ui` | green, then ready by the lead |
| 1237 | One press one row, Settings choices kept | draft, checks running | `port/settings-list` | third fix round |
| 1242 | Typed text, picked model, Fleet models | draft, conflicts | `port/core-list` | merge staging, review points |
| 1243 | More room for tests under load | ready, 2 checks failed | `port/loaded-limits` | checks; emertins found nothing to change |
| 1245 | Old window for pages not ported | draft, off by default | `port/old-window` | review points, internal review |
| 1225 | Old window in web view, trial | draft, conflicts | `port/old-pages-spike` | review points |
| 1208 | Installable builds of the Rust app | draft, conflicts, blocking point | `port/pack-app` | step 6 |
| 1229 | Windows draws without OpenGL 2 | draft, base `port/pack-app` | `port/pack-windows-gl` | after #1208 |
| 1220 | CoreSmoke: a user's day, real app | draft, conflicts | `port/core-smoke` | merge staging; runs on the package |
| 1194 | Measure Rust app beside released app | draft, conflicts | `port/lean-measure` | merge staging; runs on the package |
| 1177 | Lane runtime copied on demand | draft, 1 check failed | `port/lane-copy` | two review points |
| **Milestone 2** | | | | |
| 1239 | Engine start: front door, two LUCIDs | draft, 1 check failed | `port/review-engine-start` | green, then ready by the lead |
| 1233 | Settings path, review points 6 to 9 | draft, 2 checks failed | `port/review-settings` | fix the checks |
| 1240 | Vault and policy, review points 10 to 16 | draft, 1 check failed | `port/review-vault-policy` | one fix still in work, then the check |
| 1163 | One chat turn with tool calls | draft, conflicts | `port/agent-turn` | recheck of its three blocking points |
| 1176 | One start of omp for the engine | draft, conflicts | `port/omp-start` | one review with #1197 and #1212 |
| 1197 | Chat rule for a tool omp asks about | draft, conflicts | `port/turn-judge` | same review |
| 1212 | Chat around turns: resume, stall, stop | draft, conflicts | `port/turn-life` | same review; three review points |
| 1198 | Route group changes engine while running | draft, conflicts | `port/owner-switch` | one review point |
| 1200 | Fleet lanes in the Rust engine | draft, conflicts, 2 blocking points | `port/lanes-core` | step 8 |
| 1186 | Usage group in Rust, compare tool | draft, conflicts | `port/usage-group` | merges #1198, keeps its `--owners` |
| 1188 | Resolved addresses, egress proxy | draft, conflicts | `port/address-rules` | one review point |
| **Later** | | | | |
| 1120 | Job modules in lucid-jobs | draft, conflicts | `port/jobs-modules-3` | base of #1161 and #1185 |
| 1161 | Loop files as plain workspace files | draft, base `port/jobs-modules-3` | `port/workspace-report-files` | after #1120 |
| 1185 | Goal loops, run ownership, schedules | draft, conflicts, blocking point | `port/goal-loops` | step 8 |
| 1118 | Stores for agent notes and reports | draft, conflicts | `port/small-modules-2` | none |
| 1156 | Unicode 17.0.0 in both scanners | draft | `port/scanner-unicode` | one review point, part of this draft |
| 1180 | Clean up and start, leftover lock | draft, conflicts | `port/clean-start` | none |
| 1181 | Skills routes, stricter skill files | draft, conflicts | `port/skill-rules` | none |
| 1182 | Git in reports, agent folder rules | draft, conflicts | `port/workspace-rules` | none |
| 1183 | Meetings panel | draft, conflicts | `port/ui-meetings` | none |
| 1184 | Goal loop form and saved runs | draft, conflicts | `port/ui-goal` | none |
| 1189 | Share and join a session | draft, conflicts | `port/ui-share` | none |
| 1190 | Engineering Reports panel and viewer | draft, conflicts | `port/ui-reports` | none |
| 1191 | Preview beside the chat (unfinished) | draft, conflicts | `port/ui-preview` | none |
| 1192 | Plugins drawer, install from a file | draft, conflicts | `port/ui-plugins` | none |
| 1193 | Edit and save in the Editor | draft, conflicts, blocking point | `port/ui-editor` | step 8 |
| 1195 | Voice on the composer | draft, conflicts | `port/ui-voice` | none |
| 1215 | Shorter porting notes | draft, conflicts | `docs/porting-notes-short` | merge staging, then ready by the lead |
| 1129 | List of harness behaviors to cover | draft | `docs/harness-behaviors` | not checked |
| 1119 | One inventory file per area | draft, conflicts | `port/inventory-split` | not checked |
| 1122 | ADR-R007 proposal: no price lines | draft, conflicts | `docs/adr-r-price-lines` | not checked |
| 1096 | ADR-R006 proposal: visual acceptance | draft, conflicts | `docs/visual-check-adr` | not checked |
| 1016 | Parity rows, Claude release table | ready, conflicts (emertins) | `docs/parity-claude-releases` | question in section 7 |

The drafts 1183, 1184, 1189 to 1193 and 1195 have an old base and need a merge of staging before any review goes on. #1246 and #1247 are the twins of #1248 and #1249 against master. The other open pull requests against master are TypeScript fixes for the shipped app and are not listed here.

## 5. Rules that cost us when broken

- A pull request is marked ready only after its reviews and comments are read and every point is fixed or answered. #1228 was merged with a blocking point of emertins still in it, because it was marked ready on green checks alone. #1250 is the repair.
- A pull request stays a draft until its review is finished, also with green CI. The merge job takes only reviewed ones.
- Nobody on the port merges a pull request, pushes to master or to `staging/rust-integration`, rebases or force-pushes. A branch that is behind takes staging in by a merge.
- One cargo target folder per worktree, never one for a base and its branch or for two agents. With a shared folder cargo can run the other worktree's test program and report ok.
- The whole `lucid-ui` picture suite is not run locally (about 20 minutes). A unit runs the test programs it touched and clippy; CI runs the rest on the same commit.
- The gate is Linux and the ARM Mac. Windows runs by hand: `git push origin HEAD:refs/heads/windows/<name>`, and the branch is deleted after. A cancelled CI run is not a result.
- PROGRESS.md is not changed on feature branches.
- Security work has internal notes; see the head. Nothing of it belongs in this repository.

## 6. How to pick up

Worktrees are under `~/projects/personal/lucidagentide-wt/<name>` on r630, on frmwrk and on the 3090 host, one per unit and named after it or its branch. r630 held 236 of them when this was written. A worktree is removed only when `git status --porcelain` is empty and nothing in it is unpushed.

Each unit's report is `/tmp/rexagents/LaRustLead2/<Unit>/result.md` on r630. The lead's own files are in the same folder: `backlog.md` (the order of work is at its top), `update-latest.md` (the last report to the head) and `windows-open.md`. `/tmp` on r630 is a tmpfs: all of this is gone after a reboot, so what has to last must be copied out first.

The saved reviews of emertins are `/tmp/rexagents/LaRustLead2/emertins-reviews/<number>.md`, 59 files. The table made from them is `ReviewLedger/ledger.md` in the same folder, with a summary in `ReviewLedger/result.md`. Both are on the tmpfs too; the reviews themselves are on GitHub.

The list for trying the Mac package by hand is `/tmp/rexagents/LaRustLead2/mac-by-hand.md`: 18 steps in the order of CoreSmoke, about 15 minutes. The link to the package is added at its top once the package is built. The package is not signed.

On GitHub, #914 is the place to start: its index links each merged change to a comment with that change's description and evidence.

## 7. Open decisions for Alexander

1. Seven groups of emertins' review points are on TypeScript pull requests against master (#1164, #1142 with #1172, #1173, #1149 with #1157, #1167, #1138, #1147). They are in no unit of the port. Who takes them on the master side?
2. Does the ARM Mac runner get the Accessibility permission, so that CoreSmoke can run there? Until then the Mac is tried by hand.
3. Signing and notarization of the package are open with mlcyclops. When, and with whose certificate?
4. #1173 and #1166 are in staging through #1230 but not in master. Are they closed, or do they go to master on their own?
5. #914 still lists one open check before the merge to master: the real Electron app and the real Rust app run at the same time on one machine (item 8 of ADR-R004). Who runs it, and when?
6. #1016 (emertins, marked ready, in conflict since 2026-12-22): merge after a refresh, or close?
7. The reviews of #1157 announce more points by email. They are not in the saved files. Who has them?
