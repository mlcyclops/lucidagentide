# Handoff of the Rust port

State of 2026-12-24, 13:34 UTC, staging at `28c933cbd`. Sources: GitHub, and the lead's backlog, last update, package note and review ledger on r630. Where they disagree, GitHub is used. "Not checked" marks what nobody verified for this file.

## 1. What this is

The Rust port replaces LUCID's Electron desktop app with a native Rust program. The code is one Cargo workspace at `native/Cargo.toml` with crates under `native/crates/`; `native/lucid-relay` and `native/lucid-holder` stay outside it. All port work merges into the branch `staging/rust-integration`. The umbrella pull request is #914 (staging into master, a draft). Its body holds the merge gate and an index of every pull request merged into staging.

Who decides what:

- Alexander Blackwell directs the port. He set the order of work on 2026-12-23 (core first) and proposes the records ADR-R001, R004, R008 and R010.
- mlcyclops owns LUCID and accepts those records by merging #914, or says before what should be different. A person marks #914 ready. Nobody who works on the port merges it.
- emertins reviews. He reviewed about fifty of the port's pull requests on 2026-12-24 between 05:04 and 05:43 UTC. His PC runs the Windows tests and his Mac runs the macOS tests of each pushed head, and both post their result as a comment.

## 2. Where it stands

Milestone 1 is a packaged Rust app with the core screens on today's engine. It is reached when CoreSmoke (#1220, an 18-step day of a user in the real app) passes on the package on Linux and the ARM Mac, and on Windows as far as emertins' machines allow.

A package exists. The second build is commit `6aab33ba1` on the branch `package/first-real-2`, run 51577197395, built for Linux, macOS and Windows from that one commit. Staging at `28c933cbd` has the same tree. The artifacts are `lucid-agent-rust-linux` (224 MB), `lucid-agent-rust-macos` (214 MB) and `lucid-agent-rust-windows` (241 MB); each holds the package and a folder `LucidAgent-rust-by-hand` with the 18 steps, a test file and a script that lists the system places on a Mac. The packages are not signed.

What was run on that build:

- CoreSmoke on the Linux package: 18 of 18 steps in three runs, exit code 0. The step with the Fleet agent passed 13 of 13 times.
- A run beside the released LUCID 2.8.2-beta.4, on Linux and on a throwaway GitHub macOS machine. The system places (job tasks, autostart, browser host files) were the same before and after, line for line on Linux; on macOS the one new line was the preview's own data folder. Outside the preview's data folder and `~/.omp` no file of LUCID changed. On Linux the installed job still ran after the preview was deleted. On macOS its task fired and the released app took the job up, but the run ended in an error on that bare machine (no omp where the released app looks for it); a control run without the preview was going when this was written.
- `tools/lean_measure.ts` (#1194, not on staging), five runs a side in turns against the released app on one Linux machine, median: memory at rest after the start 1,375 MB against 255 MB, start to the window 2,094 ms against 48 ms, start to the first answer 4,873 ms against 2,702 ms, idle CPU 19.0 % against 0.8 % of one core. At rest the released app has omp, whisper-server and the scanner running and the package has not. With omp running after a session of work the package rests at about 690 MB; there is no such number for the released app.

Not run: the 18 steps on macOS or Windows (the program that drives them is Linux only). The Mac package and its note were given to the head for Alexander on 2026-12-24, to be tried by hand. Nobody else has a package.

The first build (commit `45be4634c`) is not to be used. It had four faults that the second build cures: the preview could disable or remove the job tasks of an installed LUCID (#1262), a first click on "+ Agent" in the Fleet sometimes did nothing (#1265), the part that reports second opinions on answers stayed out from the second new session of one omp on, and no window said so (#1264), and no copy of the shared settings existed before the preview changed them (#1261).

What the preview shares with an installed LUCID is `~/.omp`: the settings file, the vault file, the job list and the sessions. Before its first start it copies the first three to `~/.omp/lucid-preview-backup-<date>/`. The package has no `lucid` launcher, installs no browser relay, registers no system task and has no dictation.

Not there: a signed or notarized build, and a Windows run of the 18 steps. No ported engine module is in use: all 15 route groups in `docs/parity/engine-owners.json` belong to the TypeScript engine. Pages that are not ported open nowhere yet, because the old window (#1245) is a draft and off by default. Everything under "later" in section 4 is missing from the Rust app.

## 3. The next steps, in order

The order is the head's, given on 2026-12-24 after the second build.

1. **#1245, the old window for pages that are not ported.** It goes through an internal review and is then switched on by default. Its branch is behind staging. #1225 (the trial in a web view) and #1251 (a read does not wait for a key store that has to make the vault's key, with its Mac proof) belong to the same work.
2. **#1220 and #1194 into staging.** #1220 is CoreSmoke; its branch holds staging at `d16e4097e` and its last changes are from the package runs: step 0 knows how the package starts omp, any failed step ends the run with a non-zero exit code, and a line "did not load and is left out" in the app's log fails the run. #1194 is the measuring tool. For the package runs a private copy had two added switches, `--app` to measure a package as it is and `--only` to measure one side; they are not in the branch. The tool cannot send a chat and then read memory at rest.
3. **The launcher part of #1246.** The packages ship without the `lucid` launcher (`lucid acp`, `lucid tui`, `lucid rpc`), and the package build stops when one is in it. Of `harness/launcher` a package holds only the modules the engine imports. The launcher's own start does not wait for the report of LUCID's extensions on staging. That part comes from the other pull request's branch before any package that has the launcher: the launcher part of commit e60e20c00 (`harness/launcher/start_gate.ts`, `lucid_acp.ts`, `ide_client.ts` and their tests), then 879b597da, 0df86207f and 5a15a2e69. Not checked for this file: whether those commits still apply as they are.
4. **The macOS control run** of the installed job without the preview. Its result goes into the package note.
5. **emertins' blocking points** on #1185, #1193 and #1200. Each blocks only its own draft and what stands on it. The review ledger lists all 83 points of his reviews with the ones that are live on staging.

Open and without an owner, from the lead's backlog: the 22 sandbox tests that need a real bwrap run in no CI job; three tests each failed once in CI and are suspected to depend on the machine's load (`lucid-base tests/ts_native_dialog.rs:436` on Linux, `lucid-app boot.rs:1584` on macOS, and `desktop/settings_path.test.ts:802` in the TypeScript job, which passed on a rerun of the same head); on "Workspace & profile" two buttons are both named "Save"; three DPAPI tests and one socket test fail on emertins' Windows machines.

## 4. Open pull requests of the port

Base is `staging/rust-integration` unless the row says otherwise. "Conflicts" is GitHub's word for the branch against its base. The state column gives draft or ready and conflicts as GitHub reported them for this file; the state of the checks was not read for every row. For the rows under "later", the order of work says: no review and no follow-up for now.

| # | What it is | State | Branch | Next step |
|---|---|---|---|---|
| 914 | Umbrella: staging into master | draft | `staging/rust-integration` | stays a draft until the parity gate passes |
| **Milestone 1** | | | | |
| 1245 | Old window for pages not ported | draft, conflicts, off by default | `port/old-window` | merge staging, internal review, then on by default (step 1) |
| 1225 | Old window in web view, trial | draft, conflicts | `port/old-pages-spike` | review points; goes with #1245 |
| 1251 | A read does not wait for the key store | draft, conflicts | `fix/vault-key-once` | merge staging, one look; goes with #1245 |
| 1220 | CoreSmoke: a user's day, real app | draft | `port/core-smoke` | holds staging at d16e4097e; ready when green (step 2) |
| 1194 | Measure Rust app beside released app | draft, conflicts | `port/lean-measure` | merge staging, take in the two switches used for the package runs (`--app`, `--only`), then ready (step 2) |
| 1255 | Plugin card presses, one save per press | draft, conflicts | `fix/rows-keep-their-press` | merge staging; it was red on Linux before |
| 1236 | Typed text kept, quieter idle window | draft, conflicts | `port/core-faults-ui` | merge staging; four macOS pictures of the chat differ since the last merge |
| 1243 | More room for tests under load | ready | `port/loaded-limits` | waits for the merge job; green on emertins' Mac too |
| 1177 | Lane runtime copied on demand | draft | `port/lane-copy` | two review points |
| **Milestone 2** | | | | |
| 1239 | Engine start: front door, two LUCIDs | ready | `port/review-engine-start` | waits for the merge job |
| 1233 | Settings path, review points 6 to 9 | draft | `port/review-settings` | holds staging at eeabea0cc; stays a draft until the Share form has its pull request |
| 1163 | One chat turn with tool calls | draft, conflicts | `port/agent-turn` | recheck of its three blocking points |
| 1176 | One start of omp for the engine | draft, conflicts | `port/omp-start` | one review with #1197 and #1212 |
| 1197 | Chat rule for a tool omp asks about | draft, conflicts | `port/turn-judge` | same review |
| 1212 | Chat around turns: resume, stall, stop | draft, conflicts | `port/turn-life` | same review; three review points |
| 1198 | Route group changes engine while running | draft, conflicts | `port/owner-switch` | one review point |
| 1200 | Fleet lanes in the Rust engine | draft, conflicts, 2 blocking points | `port/lanes-core` | step 8 |
| 1186 | Usage group in Rust, compare tool | draft, conflicts | `port/usage-group` | merges #1198, keeps its `--owners` |
| 1188 | Resolved addresses, egress proxy | draft, conflicts | `port/address-rules` | one review point |
| **Later** | | | | |
| 1016 | Parity rows, Claude release table | ready, conflicts (emertins) | `docs/parity-claude-releases` | question in section 7 |
| 1096 | ADR-R006 proposal: visual acceptance | draft, conflicts | `docs/visual-check-adr` | not checked |
| 1118 | Stores for agent notes and reports | draft, conflicts | `port/small-modules-2` | none |
| 1119 | One inventory file per area | draft, conflicts | `port/inventory-split` | not checked |
| 1120 | Job modules in lucid-jobs | draft, conflicts | `port/jobs-modules-3` | base of #1161 and #1185 |
| 1122 | ADR-R007 proposal: no price lines | draft, conflicts | `docs/adr-r-price-lines` | not checked |
| 1129 | List of harness behaviors to cover | draft | `docs/harness-behaviors` | not checked |
| 1156 | Unicode 17.0.0 in both scanners | draft | `port/scanner-unicode` | one review point, part of this draft |
| 1180 | Clean up and start, leftover lock | draft, conflicts | `port/clean-start` | none |
| 1181 | Skills routes, stricter skill files | draft, conflicts | `port/skill-rules` | none |
| 1182 | Git in reports, agent folder rules | draft, conflicts | `port/workspace-rules` | none |
| 1183 | Meetings panel | draft, conflicts | `port/ui-meetings` | none |
| 1184 | Goal loop form and saved runs | draft, conflicts | `port/ui-goal` | none |
| 1161 | Loop files as plain workspace files | draft, base `port/jobs-modules-3` | `port/workspace-report-files` | after #1120 |
| 1185 | Goal loops, run ownership, schedules | draft, conflicts, blocking point | `port/goal-loops` | step 8 |
| 1189 | Share and join a session | draft, conflicts | `port/ui-share` | none |
| 1190 | Engineering Reports panel and viewer | draft, conflicts | `port/ui-reports` | none |
| 1191 | Preview beside the chat (unfinished) | draft, conflicts | `port/ui-preview` | none |
| 1192 | Plugins drawer, install from a file | draft, conflicts | `port/ui-plugins` | none |
| 1193 | Edit and save in the Editor | draft, conflicts, blocking point | `port/ui-editor` | step 8 |
| 1195 | Voice on the composer | draft, conflicts | `port/ui-voice` | none |
| 1215 | Shorter porting notes | draft, conflicts | `docs/porting-notes-short` | merge staging, then ready by the lead |
| 1257 | This file | draft | `docs/handoff` | this file |

Most drafts under "later" have an old base and need a merge of staging before any review goes on. #1246 and #1247 are the twins of #1248 and #1249 against master. The other open pull requests against master are TypeScript fixes for the shipped app and are not listed here.

## 5. Rules that cost us when broken

- A pull request is marked ready only after its reviews and comments are read and every point is fixed or answered. #1228 was merged with a blocking point of emertins still in it, because it was marked ready on green checks alone. #1250 is the repair.
- A pull request stays a draft until its review is finished, also with green CI. The merge job takes only reviewed ones.
- Nobody on the port merges a pull request, pushes to master or to `staging/rust-integration`, rebases or force-pushes. A branch that is behind takes staging in by a merge.
- One cargo target folder per worktree, never one for a base and its branch or for two agents. With a shared folder cargo can run the other worktree's test program and report ok.
- The whole `lucid-ui` picture suite is not run locally (about 20 minutes). A unit runs the test programs it touched and clippy; CI runs the rest on the same commit.
- The gate is Linux and the ARM Mac. Windows runs by hand: `git push origin HEAD:refs/heads/windows/<name>`, and the branch is deleted after. A cancelled CI run is not a result.
- PROGRESS.md is not changed on feature branches.
- Security work has internal notes; see the head. Nothing of it belongs in this repository.
- A rerun of a pull request's checks does not take in a newer staging. Only a new merge of staging into the branch does.
- Checks of an older head are never rerun: the rerun cancels the run of the newer head.
- The merge job holds every pull request that has a review text or comment of a person without a later answer. Reviews, comments and inline comments are read and answered before a pull request is marked ready.
- A branch that stands on staging from before #1240 and #1258 shows five or nine known test failures on emertins' Mac (the vault's lock tests, three `boot::tests` with the socket path, one helper test). The cure is a merge of staging, and it was confirmed on #1243.
- A trial of the preview beside an installed LUCID presses every control that can reach the installed app: the switch for jobs in both states, and edit, disarm and delete of the installed app's job. The first package's trial pressed none of these and missed two faults.

## 6. How to pick up

Worktrees are under `~/projects/personal/lucidagentide-wt/<name>` on r630, on frmwrk and on the 3090 host, one per unit and named after it or its branch. A worktree is removed only when `git status --porcelain` is empty and nothing in it is unpushed.

Each unit's report is `/tmp/rexagents/LaRustLead2/<Unit>/result.md` on the host where the unit ran. The lead's own files are in the same folder on r630: `backlog.md` (open items), `update-latest.md` (the last report to the head) and `first-package.md` (both builds with their proofs; the lists and reports it names are in the folders `first-real` and `second` beside it). `/tmp` on r630 is a tmpfs, so all of this is gone after a reboot. A timer copies the folder to `~/rexagents-backup` every 20 minutes on r630 and on frmwrk; read from there after a reboot.

The Linux package of the second build is unpacked on frmwrk under `~/.cache/lucid-packages/first-real-2/`. The released app used for the comparisons is the unpacked deb of 2.8.2-beta.4 on the same host.

The saved reviews of emertins are `/tmp/rexagents/LaRustLead2/emertins-reviews/<number>.md`, 59 files. The table made from them is `ReviewLedger/ledger.md` in the same folder. The reviews themselves are on GitHub.

The note for trying the Mac package by hand is `/tmp/rexagents/LaRustLead2/mac-by-hand.md`: where to get the package, how to open an unsigned app, what it shares with the installed LUCID, what was shown and what was not, and the 18 steps.

On GitHub, #914 is the place to start: its index links each merged change to a comment with that change's description and evidence.

## 7. Open decisions for Alexander

1. Answered on 2026-12-24: the review points on TypeScript pull requests against master (#1164, #1142 with #1172, #1173, #1149 with #1157, #1167, #1138, #1147) belong to the lead of that side, not to the port.
2. Answered on 2026-12-24: the port does not wait for the Accessibility permission on the ARM Mac runner. Alexander tries the Mac package by hand.
3. Answered on 2026-12-24: omp writes one line with its version to `~/.omp/browser-relay/installs.json` at its start when a relay is installed. That is accepted, and the package's README says it.
4. Open: the preview and the installed LUCID share one settings file, so the switch "Run armed jobs while LUCID is closed" is one setting for both. Switched off in the preview, the installed LUCID disables its own job tasks at its next start. A place of its own for the preview's settings, vault and job list would end that (three environment names the engine already reads); the user would sign in again in the preview.
5. Signing and notarization of the package are open with mlcyclops. When, and with whose certificate?
6. #1173 and #1166 are in staging through #1230 but not in master. Are they closed, or do they go to master on their own?
7. #914 still lists one open check before the merge to master: the real Electron app and the real Rust app run at the same time on one machine (item 8 of ADR-R004). The run beside the released app described in section 2 covers the system places and the shared files; whether it counts for that item is not decided.
8. #1016 (emertins, marked ready, in conflict since 2026-12-22): merge after a refresh, or close?
9. The reviews of #1157 announce more points by email. They are not in the saved files. Who has them?
