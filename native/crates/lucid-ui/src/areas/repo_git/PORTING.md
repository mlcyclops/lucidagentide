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
- The highlighted row follows `/api/session/busy`'s `sessionId`; rows cannot be opened yet.
- The empty line also shows when only ingest sessions exist, since their group is not ported.
- `lucid.sessions.spokes` is read but has no toggle yet (WORKSPACE-531), so agent sessions stay hidden.
- Not ported: search, ingest and archived groups, row actions (delete, archive, restore).
- `ShellEvent::WorkspaceOpened` reloads the list; nothing raises it yet.
