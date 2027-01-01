# Porting notes: the `jobs` area

Source: `desktop/renderer/` files `jobs_*`, `attention_*`, `incident_*`, `recovery_*`, `update_*`,
`release_*`, `whats_*`, `about` (1,895 lines) and the lines of `app.ts` that wire them. Inventory:
`origin/parity/inventory:docs/parity/inventory.md` at PR #921.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/attention.ts` | `f9e1ad38980b23b7015dd27ff0a98bf13113a87f` | `2a93812bef` |
| `desktop/renderer/about.ts` | `b006b301d9d505cf6566ba2aa499492ff168ca12` | `b2458fc024` |
| `desktop/renderer/attention_bell.ts` | `71675af6f4b7dda22a83308963cd27d6ddf8e047` | `2fde8987a5` |
| `desktop/renderer/incident_notice.ts` | `388ad15fb8484bb9c148968fd3ae4b7cbdd555b6` | `0b8d29d825` |
| `desktop/renderer/recovery_supervisor.ts` | `e526ad9580cc5ddd4b348b523bc86e00a8fb9fc2` | `0b8d29d825` |
| `desktop/renderer/release_notes.ts` | `faed2c5e1a334f12b0e4efe4d7ee907ac682d33d` | `b2458fc024` |
| `desktop/renderer/update_card.ts` | `32f032ad307b0a58e6c58af3cc5c79484199dfd4` | `b2458fc024` |
| `desktop/renderer/whats_new.ts` | `a94c25bc2f02cdeb034678fa1834f6ae7710be40` | `b2458fc024` |

## Rows taken (87 of the 89 that name these files), by PR of the chain

Most used screen first.

| Table PR | Screen | Source | Rows | Count |
|---|---|---|---|---|
| 1 | Scheduled jobs: rail tile, hover card, sheet, row actions, form | `jobs_view.ts` | FLEET-687 to FLEET-702 | 16 |
| 2 | Needs you bell and Notifications settings | `attention_bell.ts` | APPA-032, APPB-145, SECURITY-165 to SECURITY-180, SECURITY-197, SECURITY-200 to SECURITY-208, SETTINGS-370 to SETTINGS-373 | 32 |
| 3 | About, What's new, release notes, update card | `about.ts`, `whats_new.ts`, `release_notes.ts`, `update_card.ts` | APPA-001, SHELL-142, SHELL-146, SHELL-300 to SHELL-314 | 18 |
| 4 | Recovery supervisor and incident notice | `recovery_supervisor.ts`, `incident_notice.ts` | WORKSPACE-628 to WORKSPACE-636, SECURITY-209 to SECURITY-212, SECURITY-218 to SECURITY-225 | 21 |

Status after SEC-07 (`port/sec-07`): 84 of the 87 rows done, each with a test named after its row id
(`tests/jobs_*.rs`, golden tests in `src/areas/jobs/*/tests.rs`; WORKSPACE-636 in `headlines_match_ts`,
SECURITY-211 in `workspace_629_633_resync_then_success_auto_hides_after_10s`). Partial: SECURITY-173 (a row opens
Fleet, promotes and acks, but the native composer cannot attach to the lane) and SECURITY-179 (the bell can end the
viewed lane's item, but nothing calls `set_viewing_lane`). SECURITY-197 (clicking an OS notification) is in `lucid-app/src/notify.rs`, which hands the lane to
`Shell::open_agent`, and the bell opens it as a press on its row does.

SECURITY-181 to 190 are not among the 87 and are still open: their rules run in the TypeScript engine
(`attention.ts`, `attention_center.ts`, `attention_routes.ts`), which moves to Rust too, and each row needs that port
and its own test. Today the bell shows the engine's results, and its tests feed it those answers rather than prove the
rules. The OS notification 183 names is Electron main's.

Not taken: SHELL-395 (`docs_links.ts`, shell) and SHELL-396 (`techlead_avatar.ts`, onboarding). The About
panel links to both; PR 3 calls whatever those units expose and shows a plain link until then.

Overlap: the Notifications rows (APPB-145, SETTINGS-370 to 373, SECURITY-200 to 208) sit in the Settings
overlay but are drawn by `attention_bell.ts`. PR 2 builds the card as a public function the settings area
can mount; settings owns where it appears.

## Quirks kept (flagged, not fixed)

Listed per PR as the port finds them.

PR 1 (Scheduled jobs, `jobs_view.ts`):

- `nextThree` formats dates with `toLocaleDateString`; the port writes the en-US form (`10/9/2026`) the goldens were taken in, whatever the user's locale. Run history is written the same way (`Thu, Oct 8, 2026, 2:00 PM`).

Run history, model and HTML report (P-SCHED.MODEL1, P-SCHED.REPORT1; `report.rs`, shared with the Fleet's Jobs sheet and "Schedule this Agent"):

- Open and Show in folder need the desktop shell (`preview::Desktop`); they run off the UI thread. A refused clipboard cannot be reported by egui.
- The model list is the lane cards' (`/api/config` filtered by the lockdown rules), not the composer's curated and starred list.
- `jobFormRead` turns a non-numeric Cap into `NaN` (sent to the engine as `null`). The port keeps the default 60; the egui field is a 1 to 720 number so it cannot happen from the form.
- The prompt preview cuts at 180 UTF-16 units in the TS; the port cuts at 180 characters (differs only for astral characters).
- An unknown `cadenceToCron` kind reads as daily (`CadenceKind::parse`).
- The tile hides while no job exists, so the original offers no way to add the first job from the rail. The area shows an "Add a scheduled job" button in that state.
- Local time is a fixed offset (`tz_offset_min`); `JobsArea::new` takes it from the system time zone at the current instant through `jiff`; when the system names no zone it uses UTC and the area, the sheet and the hover card say "Times are shown in UTC.". The cron's DST branches (spring gap, fall-back repeat) cannot occur at a fixed offset and are not ported, so a fire across a DST change is drawn at the current offset.
- The shell has no metrics rail yet, so the area's `ui()` draws the tile and opens the sheet as an egui `Modal` (Esc and backdrop close it, as `#jobsModal` does).
- Icons (calendar, folder, clock, info, pen, trash, bolt) are not drawn: the kit's icons are SVG strings with no egui painter yet. Buttons carry their text labels; the OS task and wake notes use a colored bullet.
- Name and Prompt are `required` in the form, so the browser refuses an empty submit with its own bubble. The port refuses it too and shows "Please fill out the Name and Prompt fields." inline (the bubble text is the browser's, not the app's). Name keeps `maxlength="80"` as an 80 character cut.
- `bridge.post()` keeps only `data` and swallows the engine's `error`, so a refused Arm, Disarm, Delete or wake change is silent: the list is redrawn and nothing says why. Kept: no toast.
- A refused Run now shows only "Job not started / It may be running already.", whatever the engine said. Kept.
- A refused create or edit shows "The engine refused the job (see the toast)." / "...the change (see the toast)." but no toast exists (post() swallowed it). Kept, text unchanged.
- Request bodies are written by `serde_json` without `preserve_order`, so keys come out sorted, not in the TS's order. The engine reads them by name.
- Wire timestamps are clamped to +-1e15 ms on read so time arithmetic cannot overflow on a hostile or corrupt store.
- The Name field is a plain egui `TextEdit` (it needs the "Nightly ticket triage" placeholder, which the kit's `text_field` cannot show), so it lacks the kit's Cut/Copy/Paste context menu.

### Quirks kept: About, What's new and update card

- The updater speaks Electron IPC, not the engine: `UpdateCard::set_state` takes what `lucid:updateCard` carries, `take_choice` and `AboutPanel::take_check_for_updates` hand the shell what `updateChoice` and `checkForUpdates` would send, `allow_update_checks` answers `canCheckForUpdates`. Only the seen version goes to the engine (`POST /api/settings`, fire and forget like the TS).
- The manifest ships as `fixtures/lucid-ui/jobs/about/release_notes.json`, exported from `release_notes.ts` by `export_about.ts`; re-run it on each release.
- `isNewerVersion`'s `localeCompare(.., {numeric:true})` is approximated for ASCII prerelease tags (punctuation < digits < letters, case-blind, then lowercase first); the goldens agree.
- Glyphs the bundled fonts lack are dropped: the button icons, the link arrows, the X is a plain multiplication sign, and the change-date arrow reads "to". The What's new images are not drawn (no image loader); a framed "Image: <alt>" line stands in. The TechLead avatar (SHELL-396) is not drawn.
- "Take the tour" opens the onboarding area; the role-aware `startTour` belongs to onboarding.
- Mounted by the shell (`shell/mounts.rs`): About at the foot of the rail, What's new 1.2 s after the engine
  answers, the update card over the window. The native updater is not ported (`lucid-updater` is empty), so
  nothing feeds the card (`Shell::set_update_state`), "Check for updates" never shows and no "Updates" toast
  is raised.
- The kit toast has no action buttons, so the "What's new is saved in About" hint is drawn as its own top-right card with Open About and Got it (9 s).
- `place` measured the card through the DOM; the port measures last frame's card and the shell passes the avoided rects, since egui has no selectors. Progress is also kept from going back within one version and phase (main's `UpdateProgress` already does).

### Quirks kept: Needs you bell and Notifications card

- `ArrowUp` with no row focused goes to the second-to-last row (`(-1 + n - 1) % n`), not the last. Kept.
- The Notifications switches send `/api/ui/prefs` with the JSON string `{enabled, sound, kinds}` in the TS key order (`Prefs::serialize` writes it by hand, since `serde_json` sorts keys).
- The bell icon is painted (dome, rim, clapper); the rows' five kind icons are traced from `icons.ts` in `attention/glyph.rs` (curves as short lines), because the kit has the icons as SVG text only and egui draws none.
- The dropdown is not the kit `Popover` (that sits on `Order::Foreground`, under every toast). `attention/dropdown.rs` places it the same way on the toasts' `Order::Tooltip` and asks for the top each frame; its tooltips are sublayers so they stay above it. egui context menus (`Order::Foreground`) are under it, where the TS has them over it: a press outside closes the dropdown first, so the two never show together.
- `attentionSettingChange` saved silently. The card says "The change was not saved: ..." and reads the engine's value back when `/api/ui/prefs` refuses, and shows a read error with Retry instead of defaults when the engine is down.
- `promoteLane` is the chat area's; the bell posts `/api/fleet/promote` itself, opens the Fleet area and toasts the engine's refusal (falling back to `promoteRefusal("")`). The native composer cannot attach to a lane (SECURITY-173).
- SECURITY-179: the bell ends the item of the lane named by `set_viewing_lane`, in a window known to be focused, but nothing calls it: no native view is attached to a lane. The feed's `viewing` field is not used, since it is the engine's promoted lane, which the native app does not show; ending items by it would drop news nobody saw.
- Fail closed: a refused, failed or malformed read (`ok` not `true`, no list, no readable row) keeps the items and marks the bell (`!`, "the list could not be read"); with nothing listed the header says "unknown", not "all clear". Some unreadable rows show the good ones and keep the mark. Only an engine that was never started, with nothing listed, leaves the bell hidden.
- A refused `ack` puts the items it took off back.
- A list asked for before an ack is dropped when it arrives after it.
- A list read unanswered for 10 s marks the bell and the next poll asks again; its late answer is dropped. `ApiEngine` has no request timeout, so each hung request stays open behind it.
- A refused Clear all or row ack toasts the engine's reason. The auto-end does not: it retries on every poll.
- An unknown window focus does not count as focused for the auto-end.
- Window focus refresh reads egui's `viewport().focused`.
- SECURITY-197 (clicking an OS notification) is Electron main plus the preload's `onAttentionOpen`: no engine route carries it. Not ported; the native app has no OS notifier yet.

### Quirks kept: Recovery supervisor and incident notice

- Contract gap (`areas/mod.rs` `EngineError`, not owned here): an HTTP error reply (401, 500) is indistinguishable from "not reached", so the probe counts it as unreachable where `probeRead` counts it as reached. Destructive: a burst of 401/500 answers on three probes asks the shell to restart the engine. Fix needs an `EngineError` variant for "reached, non-2xx". Golden `probe_from` cases with `reached && !ok` are skipped.
- Call deadlines, checked against the injected clock: probe reads 5 s (unanswered = unreached), recover 90 s (= not recovered), incidents 10 s (= empty list). A run cannot start while the last run's incidents lookup is out.
- Mounted by the shell, which ticks it every frame. Notices draw above the composer in the conversation and
  above the status line in every other area (the TS draws them in the thread only).
- `RestartEngine` is the app's engine relaunch, which leaves a healthy engine alone (`engine-healthy`), so the
  401/500 gap above costs a probe burst, not a restart. The native restart writes no incident.
- `Resync` answers "failed": the Rust conversation cannot reload a session's thread yet. A send refused while
  another turn runs cannot adopt that turn either, so `Reattach` fails there too.
- Electron-only steps are `RecoveryRequest`s the shell acts on: `RestartEngine` (answer with `engine_restart_result`, `None` = main could not be asked, reason `unavailable`), `ReloadWindow` (1200 ms after "The engine was restarted."), `ShowInFolder` (answer with `report_reveal`).
- `hooks.onDone` may add a sentence to the success notice; the port emits `RecoveryRequest::Done` and adds none. The held manual Reconnect banner (`active.deferred`) stays the chat area's: it holds it while `is_active()`.
- "Copy failed / Clipboard unavailable in this view." is not reachable: `egui::Context::copy_text` cannot report a failure.
- `isIncidentIssueUrl` is re-implemented over the WHATWG parts it reads (trim, tab/newline strip, `\` as `/`, host case, default port 443, dot segments); every golden case matches. `open_external`'s own check runs after it; if it refuses a URL that passed, the toast is "Could not open the link" and the incident is still marked seen. `window.open` fallback dropped.
- The shield icon is not drawn (no egui painter for kit SVG icons). Primary buttons ("Submit report", "Open GitHub issue") are bold, not the green `ok` fill.
- Notices sit at the supervisor's mount point, one row each, text ellipsized (invariant 11) instead of the CSS 560 px wrap.
- Each switch's bold label and its note sit on two lines (checkbox, then an indented note), not one wrapped `<label>`.
- No localStorage mirror: the card reads `/api/ui/prefs` on first draw and shows a loading line until it answers.
- Choosing an item switches to the Fleet area; reattaching the main composer to the lane (`promoteLane`'s UI half) is the chat area's.

### Startup recovery and incident reports (SEC-14: SECURITY-212 to 217, 226 to 236)

`recovery/startup.rs` is `startupRecovery` and `settleStartupIncident`, driven from `RecoverySupervisor::tick`
as soon as the engine runs, whatever area is open. Differences from Electron:

- The native app records no incident itself. In Electron the main process (`desktop/main.ts`, not the engine)
  writes `unclean-shutdown`, `leftover-processes` and `engine-unreachable` and the engine.log lines of
  SECURITY-236. `lucid-app/src/boot.rs` reaps the leftovers and restarts the engine but writes neither, so these
  notices appear only for incidents already in the store until it does. The kinds the engine records
  (`session-unrecoverable`, `agent-child-failed`, `recovery-exhausted`) work.
- `GET /api/recovery/state` without a valid answer is asked again every 3 s for the first minute
  (`STARTUP_GRACE_MS`), then a notice says "LUCID could not check how its last run ended." A malformed incident
  adds "Some incident reports could not be read."
- An answer counts only when its envelope says `ok: true` (`/api/chat/status`
  sends none).
- A `previous` that cannot be read is settled as not recovered, with a notice that
  says so.
- "A live turn was open" is the engine's `/api/chat/status`, since the supervisor does not see the conversation's
  view, or a prompt sent or session opened in this window since launch, which the conversation reports
  (`recovery_moved_on`). When the status gives no valid answer the restore is skipped and the notice says so.
- Send waits from the status read until the previous session is loaded or kept away (`SessionSwitching`, then
  `SessionOpened` or `SessionKept`), so no prompt can start a turn the resume would stop. A session
  cannot be opened or started meanwhile (a toast says so), and a switch or a prompt already out keeps the
  thread instead of the restore. A prompt refused because the engine is not up yet does not count.
- After an engine restart the state is read again, as the reloaded page does.
- The spin-up walker over the composer during the restore (FLEET-471, APPA-541) is not drawn: the walker of
  `fleet/activate/spinup.rs` is tied to lane cards.
- The sessions list does not mark the restored session as open: `repo_git` ignores `SessionOpened` from others.
- SECURITY-226 to 229: the store, the report text, redaction and pruning run in the engine (and
  `lucid-policy`, which no crate in the app build uses, ADR-R001). `tests/jobs_recovery.rs` shows the engine's own
  output (`fixtures/lucid-ui/jobs/recovery/incidents.json`, from `export_incidents.ts`) in the dialog and copies it.
- Up to five notices stack above the composer (the startup one, three others and "Some incident reports could
  not be read."), one line each, ellipsized with the whole text on hover.

Holds and unsent prompts (each with its test):

- While the restore runs, Open and Clone in the Workspace card and Delete in the session list are refused with a toast (`security_216_the_folder_stays_while_the_previous_session_is_restored`, `security_216_no_session_is_deleted_while_the_previous_one_is_restored`).
- A prompt that was not sent (engine not up, or refused) returns to the composer with its images, also when the thread changes before the status check answers (`security_216_a_prompt_that_never_left_does_not_cancel_the_restore`, `a_refused_prompt_survives_a_folder_change`).
- A transcript page not answered in 30 s counts as failed: Retry shows and Send is free (`a_transcript_page_that_is_never_answered_frees_send_and_offers_retry`).
