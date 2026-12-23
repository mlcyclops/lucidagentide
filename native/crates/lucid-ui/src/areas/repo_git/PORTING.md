# repo_git porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/renderer/icons.ts` | `92c413750bec8446c193f3afbbbe1352cd3efb30` | `6455606fd3` |
| `desktop/renderer/repo_chip.ts` | `ef63b401bb19fb10ea59b9348684113e1ccb514d` | `951503efe6` |
| `desktop/renderer/session_consent.ts` | `23c5ef792f7119e8038f687df7f10f8ceb20d3ad` | `2d62f65798` |
| `desktop/renderer/session_search.ts` | `11a8cb0ee0e8292368126176d999efe5bc546fea` | `ffa4c59ff3` |

## Session list (WORKSPACE-492..505, 534, 535)

| TypeScript | Rust |
|---|---|
| `sessions.ts` list, `dev.ts` `/api/sessions` | `sessions.rs` `Listing::parse` (engine reply and cache) |
| `app.ts` `relTime`, `sessRow`, `modelLabel` | `sessions.rs`, `view.rs` |
| `session_switch.ts` `liveBadge` | `crate::session_switch::live_badge` |
| `app.ts` `renderSessions`, `sessSkeleton` | `mod.rs`, `view.rs` |
| `swr_cache.ts` `lucid.sessions` | `AreaCtx::prefs`, same key, the reply's `data` |

Differences from the Electron app:

- The list is the Repository and sessions screen. The shell has no persistent left sidebar.
- It polls only while drawn, and loads at once when shown after 15 s or more. `adaptivePoll`'s battery pacing is not ported.
- "Window becomes visible" is the window regaining focus. "A chat turn ended" is `ShellEvent::TurnEnded`.
- While the engine is still starting it is not called: the skeleton or the cache stays.
- The load error writes "launcher, then G": the UI fonts have no arrow glyph.
- The highlighted row follows `/api/session/busy`'s `sessionId`, then the session a switch confirmed.
- `ShellEvent::WorkspaceOpened` reloads the list; the Settings Workspace card raises it after Open or Clone.

## Open a session and new session (WORKSPACE-568..586)

| TypeScript | Rust |
|---|---|
| `app.ts` `openSession`, `resumeSession`, `confirmNewSession`, `newSession`, `openInSpoke` | `switch.rs` |
| `app.ts` `showSwitchSheet`, `session_consent.ts` | `switch.rs` (the shell's dialog slot, `Area::wants_float`) |
| `session_switch.ts`, `composer_target.ts` `promoteRefusal` | `crate::session_switch` |
| `app.ts` `renderThread`, `RESUME_TAIL`, `adoptMasterTurn` | `chat/session.rs`, `chat/transcript.rs` |
| `dev.ts` `switchRefused`, `sessionHeld` | `switch.rs` `parse_answer`, read from a `StreamCall::Lines` answer so the 409 body survives |

Differences from the Electron app:

- The conversation changes only after the engine confirmed the switch. The original paints the target transcript first; a refusal then has to put the kept one back.
- The composer cannot attach to a fleet lane yet. A held session, and an agent started from the sheet, open Fleet instead, and the sheet's hint says so.
- The sheet, the unconfirmed and turn-check notices, the New session question and the imported-session consent share one floating dialog above the composer. The original uses a docked card, thread-tail banners and toasts with actions; kit toasts have no actions.
- New session asks only when Main's session is in the list (it has turns). The composer's draft survives either way.
- A transcript that does not load says so and offers Retry; the original shows an empty thread.
- Cached transcripts live in memory for the run (5 sessions), not in preferences.
- Not ported: transcript prefetch on AC power (WORKSPACE-571, no performance tier here) and restored agent activity (`page.steps`).

## Session search and the Agents toggle (WORKSPACE-517..532)

| TypeScript | Rust |
|---|---|
| `app.ts` `onSessSearchInput`, `renderSessionSearch` | `search.rs`, `view.rs` |
| `session_search.ts` `markTerms` | `search.rs` `mark_spans`, `view.rs` `marked` |
| `app.ts` `paintSpokesToggle`, `#sessSpokes` | `view.rs` `agents_toggle`, `mod.rs` `toggle_spokes` |
| `app.ts` `cachedSessionInfo` over `lastSearchHits` | `switch.rs` `Known` |
| `sessions.ts` `searchSessions` | the engine, unchanged |

Differences from the Electron app:

- The magnifier and the share glyph are painted; the hidden count is also in the toggle's accessible name.
- The 200 limit on a query counts characters; the engine counts UTF-16 units and cuts again.

## Workspace bar and repo chip (WORKSPACE-348..356, 366..370, 407, 409..415)

| TypeScript | Rust |
|---|---|
| `app.ts` `loadWorkspace`, `repo_chip.ts` `refreshTitlebarRepo` | `repo.rs` |
| `app.ts` `renderWorkspaceBar`, `.ws-bar` | `view.rs` `workspace_bar` |
| `repo_chip.ts` `paintRepoChip`, `openRepoDetails`, `titlebar_fit.ts` `trimRepoChip` | `chip.rs` |
| `repo_chip.ts` `repoChipHtml`, `detailHtml`, `repo_identity.ts` labels | `crate::repo_chip` |
| `icons.ts` git, folder, sliders, arrowRight | `glyph.rs` (painted; egui draws no SVG) |
| `#wsBar` click, `openSettingsTo("workspace")` | `ShellEvent::SettingsTarget` |
| `swr_cache.ts` `lucid.workspace` | `AreaCtx::prefs`, same key, the reply's `data` |

Which repo Main works on stays the engine's answer (`desktop/repo_probe.ts`, `repo_identity.ts`).

Differences from the Electron app:

- The bar is at the top of the Repository and sessions screen. The shell has no persistent left sidebar.
- `/api/workspace` is asked while that screen is drawn, every 15 s, so a switch made elsewhere shows without an event.
- The composer cannot attach to a Fleet lane yet, so the chip always speaks for Main and the card's tag reads
  "Main". The `agent <name>` tag and the lane border (`rc-on-lane`) wait for lane attach.
- The chip keeps 260 points free for the theme picker at the right of the title bar.
- The card's two buttons have no icons.
- egui cannot report a refused clipboard, so "Copy folder path" has no fallback.

## Archive, restore, delete and the ingest group (WORKSPACE-510..515, 536..547, 561..567)

| TypeScript | Rust |
|---|---|
| `app.ts` `archiveOne`, `restoreOne`, `loadArchived`, `confirmDeleteSession`, `confirmClearIngest` | `archive.rs` |
| `app.ts` `sessRow` buttons, ingest group, `archivedGroup` | `view.rs` |
| `ui.ts` `showToast` actions | `lucid-ui-kit` `ToastAction` |
| `sessions.ts` move and delete, `dev.ts` routes, `session_steps.ts` `deleteSteps` | the engine, unchanged |

Differences from the Electron app:

- Delete asks `/api/session/busy` first: it refuses while Main works (the original reads the composer's own stream), and the conversation resets only when the deleted session is the one Main holds (the original goes by the highlighted row).
- An archived list that does not load says so (the original shows "Nothing archived yet.").
- Row buttons show on the hovered or focused row and take keyboard focus; the original keeps them out of the tab order.
- The ingest group's trash button is always visible.

## Session history export and import, auto-archive rule (WORKSPACE-548..556, 602..611, 616..621, 625, 626)

| TypeScript | Rust |
|---|---|
| `session_transfer_ui.ts` | `transfer.rs` |
| `app.ts` `openArchiveRule` | `auto_archive.rs` |
| `app.ts` `#sessHistory`, the Archived header's rule button, the imported label | `view.rs` |

Differences from the Electron app:

- Cancel while the export scans drops the file; the original still opens the save dialog.
- Cancel and Escape are disabled while the save dialog is open.
- The export dialogs draw with the sessions screen. The import result uses the shell's dialog slot, so it shows over any screen, without a dimmed backdrop.
- Escape closes the left-out report first, then the export dialog.
- A failed rule save says so (the original is silent).
- The day fields clamp to 1..3650 while editing.

## Workspace setup offer (WORKSPACE-392..406)

| TypeScript | Rust |
|---|---|
| `app.ts` `maybeOfferWorkspaceSetup` | `setup.rs` (the shell's dialog slot, `Area::wants_float`) |
| `agents_store.ts` `purposeOf` | `fleet::purpose_of` |
| `workspace_setup.ts`, `dev.ts` setup routes | the engine, unchanged |

Differences from the Electron app:

- No icons yet (the visual kit brings them).
- Opening another folder while the offer shows replaces it with that folder's offer.
- Before either write the engine's current folder is read again: a clone switches folders without a click.
- The offer waits while a session switch or an import result shows.
