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
- `ShellEvent::WorkspaceOpened` reloads the list; the Settings Workspace card raises it after Open or Clone.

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
