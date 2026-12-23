# repo_git porting notes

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
- The empty line also shows when only ingest sessions exist, since their group is not ported.
- Not ported: ingest and archived groups, row actions (delete, archive, restore).
- `ShellEvent::WorkspaceOpened` reloads the list; nothing raises it yet.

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
- A hit is marked archived as a row is, but has no Restore button (row actions are not ported); opening it restores it.
