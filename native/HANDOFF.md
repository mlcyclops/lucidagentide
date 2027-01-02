# Handoff of the Rust port

State of 2026-12-24, 14:30 UTC, staging at `34f87a76a`. Work stopped at that time because the model limit was nearly used up; every unit pushed what it had and wrote three lines (state, next step, traps) into its report. Sources: GitHub, and the lead's backlog, last update, package note and review ledger on r630. Where they disagree, GitHub is used. "Not checked" marks what nobody verified for this file.

## 1. What this is

The Rust port replaces LUCID's Electron desktop app with a native Rust program. The code is one Cargo workspace at `native/Cargo.toml` with crates under `native/crates/`; `native/lucid-relay` and `native/lucid-holder` stay outside it. All port work merges into the branch `staging/rust-integration`. The umbrella pull request is #914 (staging into master, a draft). Its body holds the merge gate and an index of every pull request merged into staging.

Who decides what:

- Alexander Blackwell directs the port. He set the order of work on 2026-12-23 (core first) and proposes the records ADR-R001, R004, R008 and R010.
- mlcyclops owns LUCID and accepts those records by merging #914, or says before what should be different. A person marks #914 ready. Nobody who works on the port merges it.
- emertins reviews. He reviewed about fifty of the port's pull requests on 2026-12-24 between 05:04 and 05:43 UTC. His PC runs the Windows tests and his Mac runs the macOS tests of each pushed head, and both post their result as a comment.

## 2. Where it stands

Milestone 1 is a packaged Rust app with the core screens on today's engine. It is reached when CoreSmoke (#1220, an 18-step day of a user in the real app) passes on the package on Linux and the ARM Mac, and on Windows as far as emertins' machines allow.

A package exists. The second build is commit `6aab33ba1` on the branch `package/first-real-2`, run 51577197395, built for Linux, macOS and Windows from that one commit. Staging at `28c933cbd` had the same tree; since then only #1220 (CoreSmoke) was merged. The artifacts are `lucid-agent-rust-linux` (224 MB), `lucid-agent-rust-macos` (214 MB) and `lucid-agent-rust-windows` (241 MB); each holds the package and a folder `LucidAgent-rust-by-hand` with the 18 steps, a test file and a script that lists the system places on a Mac. The packages are not signed.

What was run on that build:

- CoreSmoke on the Linux package: 18 of 18 steps in three runs, exit code 0. The step with the Fleet agent passed 13 of 13 times.
- A run beside the released LUCID 2.8.2-beta.4, on Linux and on a throwaway GitHub macOS machine. The system places (job tasks, autostart, browser host files) were the same before and after, line for line on Linux; on macOS the one new line was the preview's own data folder. Outside the preview's data folder and `~/.omp` no file of LUCID changed. On Linux the installed job still ran after the preview was deleted. On macOS its task fired and the released app took the job up, and the run ended in an error on that bare machine (no omp where the released app looks for it); a control run of the released app alone, on a machine where the preview never ran, ended with the same error.
- `tools/lean_measure.ts` (#1194, not on staging), five runs a side in turns against the released app on one Linux machine, median: memory at rest after the start 1,375 MB against 255 MB, start to the window 2,094 ms against 48 ms, start to the first answer 4,873 ms against 2,702 ms, idle CPU 19.0 % against 0.8 % of one core. At rest the released app has omp, whisper-server and the scanner running and the package has not. The like-for-like number came later from the tool itself (three runs a side in turns): after one chat turn and 60 seconds of rest, with omp running in both, the released app has 1,414 MB in 12 processes and the package 723 MB in 5. The released app's figure includes whisper-server (107 MB), which the package does not start.

Not run: the 18 steps on macOS or Windows (the program that drives them is Linux only). The Mac package and its note were given to the head for Alexander on 2026-12-24, to be tried by hand. Nobody else has a package.

The first build (commit `45be4634c`) is not to be used. It had four faults that the second build cures: the preview could disable or remove the job tasks of an installed LUCID (#1262), a first click on "+ Agent" in the Fleet sometimes did nothing (#1265), the part that reports second opinions on answers stayed out from the second new session of one omp on, and no window said so (#1264), and no copy of the shared settings existed before the preview changed them (#1261).

What the preview shares with an installed LUCID is `~/.omp`: the settings file, the vault file, the job list and the sessions. Before its first start it copies the first three to `~/.omp/lucid-preview-backup-<date>/`. The package has no `lucid` launcher, installs no browser relay, registers no system task and has no dictation.

Not there: a signed or notarized build, and a Windows run of the 18 steps. No ported engine module is in use: all 15 route groups in `docs/parity/engine-owners.json` belong to the TypeScript engine. Pages that are not ported open nowhere yet, because the old window (#1245) is a draft and off by default. Everything under "later" in section 4 is missing from the Rust app.

## 3. The next steps, in order

The order is the head's, given on 2026-12-24. Steps 1 and 2 were in work when the limit stopped it.

1. **The red runs of #914** (section 5). Nothing of this is pushed. The cause of the three Linux failures is found, the Windows failures are listed and not yet sorted, and the change to when `ci.yml` runs is not written.
2. **#1245, the old window for pages that are not ported**, through its internal review and then on by default (section 6). Both reviews are done and both say: not on by default yet. The default is off.
3. **#1194, the measuring tool, into staging.** It stands on today's staging with three files of its own (head `473ec1505`), has the switch `--app` that measures a package as it is, `--only` for one side, and a row after one chat turn. Its TypeScript job is red on two source rules of the engine's tests: `no bare deny-listed program name at a spawn` (every spawned program is named through `exe_path`) and `every start of bun goes through start_folder.ts`. The tool's new code does neither. That is the one thing between it and ready. #1220 (CoreSmoke) is merged.
4. **The launcher part of #1246.** The packages ship without the `lucid` launcher (`lucid acp`, `lucid tui`, `lucid rpc`), and the package build stops when one is in it. Of `harness/launcher` a package holds only the modules the engine imports. The launcher's own start does not wait for the report of LUCID's extensions on staging. That part comes from the other pull request's branch before any package that has the launcher: the launcher part of commit e60e20c00 (`harness/launcher/start_gate.ts`, `lucid_acp.ts`, `ide_client.ts` and their tests), then 879b597da, 0df86207f and 5a15a2e69. Not checked for this file: whether those commits still apply as they are. One more rule belongs to this step and is agreed with the lead of the TypeScript side: a packaged LUCID takes omp only from its package or from what the user set in the app, and the package check proves it for a job that fires while the app is closed.
5. **emertins' blocking points** on #1185, #1193 and #1200. Each blocks only its own draft and what stands on it. The review ledger lists all 83 points of his reviews with the ones that are live on staging.

Open and without an owner, from the lead's backlog: the 22 sandbox tests that need a real bwrap run in no CI job; three tests each failed once in CI and are suspected to depend on the machine's load (`lucid-base tests/ts_native_dialog.rs:436` on Linux, `lucid-app boot.rs:1584` on macOS, and `desktop/settings_path.test.ts:802` in the TypeScript job, which passed on a rerun of the same head); on "Workspace & profile" two buttons are both named "Save"; three DPAPI tests and one socket test fail on emertins' Windows machines; how the Rust Jobs screen shows "This job is run by the installed LUCID. Change it there." was never looked at.

## 4. Open pull requests of the port

Base is `staging/rust-integration` unless the row says otherwise. "Conflicts" is GitHub's word for the branch against its base. The state column gives draft or ready and conflicts as GitHub reported them for this file; the state of the checks was not read for every row. For the rows under "later", the order of work says: no review and no follow-up for now.

| # | What it is | State | Branch | Next step |
|---|---|---|---|---|
| 914 | Umbrella: staging into master | draft | `staging/rust-integration` | stays a draft until the parity gate passes |
| **Milestone 1** | | | | |
| 1245 | Old window for pages not ported | draft, conflicts, off by default | `port/old-window` | section 6; head `9b1b4fb7a` |
| 1267 | Old window: what a user meets | draft, WIP, base `port/old-window` | `port/old-window-ux` | section 6; head `9a67da6ce` |
| 1225 | Old window in web view, trial | draft, conflicts | `port/old-pages-spike` | review points; goes with #1245 |
| 1251 | A read does not wait for the key store | draft, conflicts | `fix/vault-key-once` | merge staging, one look; goes with #1245 |
| 1194 | Measure Rust app beside released app | draft, TypeScript job red | `port/lean-measure` | step 3: two source rules |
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
| 1016 | Parity rows, Claude release table | ready, conflicts (emertins) | `docs/parity-claude-releases` | question in section 9 |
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

## 5. The red runs of #914

#914 is a pull request against master, so `.github/workflows/ci.yml` (the gate for master) runs at every merge into staging, and every run that finished was red. Alexander gets a mail for each. The last run read for this file is 51598109611 at `34f87a76a`. A unit compared it with master's newest `ci.yml` run (51067843989 at `6d58df45e`) and was stopped before it cured anything. Its report is `/tmp/rexagents/LaRustLead2/CiGate/result.md`; its branch `fix/master-gate-for-staging` exists only in the worktree `master-gate` on r630 and has no commit of its own.

What is known:

- **None of the failing tests fails on master.** They are staging's own.
- **Master's runs are red for another reason, and #914 shares it.** In master's last five runs the one job that is not green is "Lane holder (macos-latest)", cancelled after 15 minutes because no hosted runner took it. The same job is cancelled in #914's run. So #914 stays red through it even when every test below is cured. That is a runner gap, not a code fault, and it belongs to master's side.
- **Linux, "Harness test suite", 3 tests, cause found.** `harness/omp/asksage_stream.test.ts` lines 275, 285 and 293 ("a 504 then success", "MALFORMED_FUNCTION_CALL then a valid tool call", "a persistent 504"). They count calls of `fetch` and read 34, 34 and 115 where 2, 2 and 3 are expected. A poll loop of `harness/omp/open_work_extension.ts:89` (through `engineFetch` in `harness/omp/engine_channel.ts:90`) is left running by an earlier test file in the same `bun test harness` process and calls the `globalThis.fetch` that this test file replaces. The three pass when their file runs alone. The cure is to end that loop in the test that starts it, most likely `open_work_extension.test.ts`, or to give the extension a stop that the test calls. Not done.
- **Windows, "Full test suite (Windows)", 18 failures, not sorted.** Whether each is a fault of the test or of the product on Windows is not decided; no product code was read. What the log says:

| File | Test | What the log says |
|---|---|---|
| `desktop/lean_start.test.ts:763` | the tests with real processes, in a process of their own | the inner run: 27 pass, 1 skipped, 13 fail; this row and the 13 below make 14 |
| `desktop/lean_start.test.ts` | 13 tests named `omp > ...` | each ends at 20 to 22 seconds, the time limit |
| `desktop/common_lock.test.ts:26` | unnamed, the `afterAll` | `EBUSY` on removing the temp folder `lucid-common-lock-*`; all 16 tests of the file pass |
| `desktop/session_start.test.ts:87` | SessionStart > a session omp replaced is found in the folder of the profile in use | `confirm` returns "did not report in time" where null is expected |
| `harness/launcher/left_out.test.ts:40` | without a folder given, the settings of the profile in use are read | got an empty list; the test sets HOME, USERPROFILE and OMP_PROFILE inside the process |
| `harness/launcher/lucid_acp.test.ts:425` | P-SEC.SPAWNPATH1: the AppContainer helper named by its bare name is spawned by its PATH location and starts omp in the start folder | `--workspace` is `D:\work\dir`, the test expects `/work/dir` |

The Windows gate can be run on a branch without a Windows machine: `gh workflow run ci.yml --ref <branch>` (`ci.yml` has `workflow_dispatch` on master).

What the head ordered for the workflows, none of it written yet:

- While #914 is a draft, `ci.yml` does not run at each push of staging. It runs once a night on staging's head and by hand, and at every push again as soon as #914 is marked ready. The reason stands in the file, and a draft still shows one short job that says why the gate did not run, so nothing is skipped silently.
- GitHub fires a `schedule` only from the workflow file on the default branch. A nightly run on staging's head therefore needs a small workflow on master, which is a pull request against master and needs the head's word. Not checked against GitHub's documentation for this file.
- Each push to staging runs `rust-app.yml` twice, once for the push and once for #914's pull request event. One is to stay: the push run, which tests everything.

## 6. #1245, the old window, after its two internal reviews

#1245 opens pages that are not ported in the old window, which is today's `desktop/renderer` in the system's web view inside the Rust window. It is off by default. The head ordered it through an internal review and then on by default. Both reviews read head `572a54342` and both say: not on by default yet.

Where the branches stand:

- `port/old-window` (#1245, draft) at `9b1b4fb7a`: staging `28c933cbd` merged in, emertins' three points answered in one comment, a test for the first of them that fails without the fix, and one more fix found by running the packaged app (a prompt that came along from the old window did not start after the turn ended). The packaged Linux app opened every entry once with no process left. The package workflow started the app with the old window on, on Linux, macOS and Windows (run 51598272170). Staging has moved by #1220 since, so GitHub shows a conflict.
- `port/old-window-ux` (#1267, draft, base `port/old-window`, marked WIP) at `9a67da6ce`: most points of the second review, each with a test. Not done there: clippy for Windows (`start.rs` calls `wry::webview_version` and was never compiled for it), the test files other than `tests/old_window.rs` after the last merge, a control run of the new tests on the old code, and the run in the packaged app with pictures. Its first edits were made with a script: the diff of `rail.rs`, `tools.rs`, `developer.rs` and the palette wants a careful read.

The review of what a user meets (report: `ReviewOldWinFresh/result.md` in the lead's folder). Its four points that block the default:

1. On a machine where the system's web view cannot start (no WebKitGTK on Linux, no WebView2 on Windows) the old window counted as available, and every entry opened a page saying "This page could not be shown". In #1267 the app asks once at its start whether a view can start, and otherwise every entry says what it said before.
2. Two entries start a sign-in that comes back through a `lucid://` link, which the Rust app hands to no screen. In #1267 those two entries stay closed.
3. A page that did not answer the question about leaving within 0.7 seconds was closed without asking, with its typed text and staged prompts. Changed in #1267.
4. The packaged app with the old window had run on Linux only. It has now started on all three systems; every entry was opened on Linux only.

Its other points, in #1267 unless said: with the switch off the rail's Agent Builder opens Fleet again; Tour, Mascot and Dictate stay closed; a key leads back from the page to the bar and Escape at the question means Stay; the default is one constant with a test of its decision table, still off, and `LUCID_OLD_WINDOW=0` wins also for an app started from a shell inside LUCID; the bar says when the main conversation waits for an answer; the way back asks for the session again when the engine did not answer. Open: about 700 MB stay after a World is closed on a Mac, measured and not explained; engine restart inside the old window is unchanged.

The security review is internal. Its report and its notes are on r630 and are named in section 8; nothing of its reasoning is in this repository. It has two points that block the default, one for Linux and one for macOS and Windows, and six smaller ones. None of them is started. The first step is a run on Linux that the unit prepared and its report names; the first cure goes as its own pull request from staging, because it also concerns code that staging already has.

The order from here: the security points, then #1267 finished and merged into `port/old-window`, then a second look by a reviewer at each blocking point, then the constant flipped in one line.

Three changes of #1267 reach files of #1245's owner: `window.js` (leaving no longer calls `window.stop`; the app sends an end before every close; F6 and relaunch post messages to the bar), `lucid-app/src/web.rs` (`can_start` decides whether the old window is offered) and `boot.rs` (`own_env` reads `LUCID_OLD_WINDOW` before the environment is scrubbed). Every close now takes 0.2 seconds after the page's answer.

## 7. Rules that cost us when broken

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

## 8. How to pick up

Worktrees are under `~/projects/personal/lucidagentide-wt/<name>` on r630, on frmwrk and on the 3090 host, one per unit and named after it or its branch. A worktree is removed only when `git status --porcelain` is empty and nothing in it is unpushed.

Each unit's report is `/tmp/rexagents/LaRustLead2/<Unit>/result.md` on the host where the unit ran. The lead's own files are in the same folder on r630: `backlog.md` (open items), `update-latest.md` (the last report to the head) and `first-package.md` (both builds with their proofs; the lists and reports it names are in the folders `first-real` and `second` beside it). `/tmp` on r630 is a tmpfs, so all of this is gone after a reboot. A timer copies the folder to `~/rexagents-backup` every 20 minutes on r630 and on frmwrk; read from there after a reboot.

The units that were stopped on 2026-12-24 at 14:30 UTC each left a report that starts with three lines, state, next step and traps: `CiGate/result.md` (r630), `OldWin/result.md` and `OldWinUx/result.md` (frmwrk, with copies on r630). The reports of the two reviews of #1245 are `ReviewOldWinFresh/result.md` and `ReviewOldWinSec/result.md` (the second with mode 0600); the security notes are `~/app-security/internal-notes.md` on r630, section "Old window, internal review, 2026-12-24".

The Linux package of the second build is unpacked on frmwrk under `~/.cache/lucid-packages/first-real-2/`. The released app used for the comparisons is the unpacked deb of 2.8.2-beta.4 on the same host.

The saved reviews of emertins are `/tmp/rexagents/LaRustLead2/emertins-reviews/<number>.md`, 59 files. The table made from them is `ReviewLedger/ledger.md` in the same folder. The reviews themselves are on GitHub.

The note for trying the Mac package by hand is `/tmp/rexagents/LaRustLead2/mac-by-hand.md`: where to get the package, how to open an unsigned app, what it shares with the installed LUCID, what was shown and what was not, and the 18 steps.

On GitHub, #914 is the place to start: its index links each merged change to a comment with that change's description and evidence.

## 9. Open decisions for Alexander

1. Answered on 2026-12-24: the review points on TypeScript pull requests against master (#1164, #1142 with #1172, #1173, #1149 with #1157, #1167, #1138, #1147) belong to the lead of that side, not to the port.
2. Answered on 2026-12-24: the port does not wait for the Accessibility permission on the ARM Mac runner. Alexander tries the Mac package by hand.
3. Answered on 2026-12-24: omp writes one line with its version to `~/.omp/browser-relay/installs.json` at its start when a relay is installed. That is accepted, and the package's README says it.
4. Open: the preview and the installed LUCID share one settings file, so the switch "Run armed jobs while LUCID is closed" is one setting for both. Switched off in the preview, the installed LUCID disables its own job tasks at its next start. A place of its own for the preview's settings, vault and job list would end that (three environment names the engine already reads); the user would sign in again in the preview.
5. Signing and notarization of the package are open with mlcyclops. When, and with whose certificate?
6. #1173 and #1166 are in staging through #1230 but not in master. Are they closed, or do they go to master on their own?
7. #914 still lists one open check before the merge to master: the real Electron app and the real Rust app run at the same time on one machine (item 8 of ADR-R004). The run beside the released app described in section 2 covers the system places and the shared files; whether it counts for that item is not decided.
8. #1016 (emertins, marked ready, in conflict since 2026-12-22): merge after a refresh, or close?
9. The reviews of #1157 announce more points by email. They are not in the saved files. Who has them?
