# lucid-ui porting notes

## Contract 2: shell seams (areas/mod.rs, shell/mod.rs)

| Need | Rust | Electron original |
|---|---|---|
| Relaunch | `AreaCtx::relaunch(Relaunch::App or Engine)`, `Requests::take_relaunch`, `Shell::take_relaunch`; lucid-app `relaunch()` seam | `lucid:relaunch` (desktop/main.ts:1573), `lucid:engineRestart` (desktop/main.ts:1543) |
| UI preferences | `UiPrefs` trait, `AreaCtx::prefs`, `MemPrefs`; lucid-app `FilePrefs` (any key, so `lucid.settings.layout` and `lucid.settings.category` included) | renderer `localStorage` (table below) |
| Floating slot | `Area::floating_rect`, `Area::floating_ui`, `Area::wants_float`, `AreaCtx::float` | Ask Lucid panel (ask_lucid_panel.ts), vault credential request dialog |
| Title bar chip | `Area::titlebar_chip_ui` | `#tbAskLucid` (app.ts:19829) |
| Metrics rail | `Area::metrics_ui` (in the inspector) | Jobs tile |
| Global shortcuts | `shell::SHORTCUTS` (Ctrl or Cmd+Shift+L toggles the Ask Lucid float) | app.ts:19838 capture-phase keydown |
| Shell events | `ShellEvent::WorkspaceOpened`, `ShellEvent::TurnEnded` (raised by chat), `AreaCtx::raise`, `Area::on_event` | workspace open; `renderChatTurn` finally (app.ts:17657) |
| File dialogs | `AreaCtx::file_dialog` returns a `DialogTicket`; `AreaCtx::dialog_result` on a later frame; `FileDialogs` trait, `NoDialogs`, `FakeDialogs` | `lucid:pickFolder`, `lucid:pickFile`, `lucid:saveTextFile` (desktop/main.ts:801-842) |
| Theme switch | `AreaCtx::set_theme`, `Requests::take_theme`, applied by `Shell::set_theme` | title bar theme menu |
| In-flight engine tests | `HeldEngine` holds calls until `release` | |
| Markdown links | `lucid_ui_kit::markdown::show_links` returns the clicked URL; area passes it to `AreaCtx::open_external` | |
| Placeholder fields | `text_field_hint`, `secret_field_hint` | `placeholder` attribute |

Notes:

- `EngineCall` and `FileDialog::SaveText` have hand-written `Debug` that never prints a body or text (credential values pass through them). `EngineError::Failed` text is a user-facing status by contract.
- The floating slot draws in an `egui::Area` on `Order::Foreground`, moved to the top each frame, so it sits over an open overlay as Ask Lucid opens over any popup (ADR-0584). While something floats, `Shell::main_rect` is `None` so an embedded web view hides (ADR-R002).
- Engine restart is not wired: lucid-shell (PR #935) owns it; the seam in lucid-app does nothing for `Relaunch::Engine` until then. lucid-app has no native file dialogs yet (`NoDialogs` fails every request); `rfd` or lucid-shell wires them.
- The ellipsizing tile button was not added to the kit: only Providers built one.

### Where `FilePrefs` keeps its file

`$LUCID_DATA_ROOT/lucid-native-ui-prefs.json`, else `~/.omp/lucid-native-ui-prefs.json`, the same folder rule as `discoveryDir` (desktop/engine_discovery.ts:57). Electron keeps `localStorage` in Chromium's own store under userData; the Rust app has no Chromium, so this is new state. The name collides with nothing the app writes there: the engine's files are `lucid-gui.json` (settings_store.ts:44), `lucid-last-session-<port>.json`, `lucid-*.jsonl` logs, `lucid-briefs/`, `engine-discovery-<port>.json`, `run-state.json`, `incidents/`, `secrets.lock`. Writes go to a temp file in the same folder, are synced, then renamed over the file.

Quirk kept for later: keys in `desktop/renderer/ui_pref_keys.ts` are mirrored to the engine (`/api/ui/prefs`, ui_prefs_store.ts, ADR-0697) with the engine as source of truth. `FilePrefs` is only the local mirror; syncing those keys with the engine is the engine unit's work.

### localStorage keys in desktop/renderer (no sessionStorage use)

Line numbers point at the key constant unless a get/set line is given.

| Key | Where |
|---|---|
| `lucid.buddies.v1`, `lucid.buddies.settings.v1` | agent_buddy.ts:31-32 |
| `lucid.agents.v1`, `lucid.rail.view` | agents_store.ts:20-21; agents_rail.ts:209-210 |
| `lucid.theme` | app.ts:288, 291, 7129 |
| `lucid.season.auto`, `.pick`, `.scene`, `.where` | app.ts:299-302 |
| `lucid.subagentRunMs.v1` | app.ts:2197-2209 |
| `lucid.sessions.spokes` | app.ts:896 |
| `lucid.agent-tier` | app.ts:6099 |
| `lucid.kgEngine` | app.ts:10207 |
| `lucid.trivia`, `lucid.trivia-enabled`, `lucid.trivia-sources` | app.ts:14885, 14886, 14976 |
| `lucid.asklucid.imageModel.v1` | ask_image_card.ts:19 |
| `lucid.asklucid.dock.v1` | ask_lucid_panel.ts:122 |
| `lucid.asklucid.recs.v1` | lucid_recs.ts:124 |
| `lucid.asklucid.picture` | screen_shot.ts:16 |
| `lucid.provPromptLater` | first_run.ts:7 |
| `lucid.fleetDock.v1`, `lucid.fleetLayout.v1` | fleet_grid.ts:144-145 |
| `lucid.fleetGroups.v1`, `lucid.fleetByRepo`, `lucid.fleetBoard.v1`, `lucid.fleetBoardsOpen` | fleet_grid.ts:236, 238, 243, 246 |
| `lucid.fleetHome.v1`, `lucid.orbitMode.v1` | fleet_orbit.ts:108, 137 |
| `lucid.orbitHidden.v1`, `lucid.orbitArchive.v1` | fleet_orbit.ts:228-229 |
| `lucid.ide-w` | ide_panel.ts:192, 200 |
| `lucid.kgw.exports.v1` | kgw_bench.ts:87 |
| `lucid.kgw.larder.v1`, `lucid.kgw.cookpro.v1` | kgw_cook.ts:30, 379 |
| `lucid.kgw.fishpro.v1` | kgw_fishing_model.ts:194 |
| `lucid.kgw.harmonica.v1` | kgw_harmonica.ts:253 |
| `lucid.kgw.huntpro.v1` | kgw_hunt_model.ts:751 |
| `lucid.kgw.v1` | kgw_model.ts:684 |
| `lucid.kgw.music.v1` | kgw_music.ts:60 |
| `lucid.kgw.points.v1` | kgw_points.ts:52 |
| `lucid.kgw.roast.v1` | kgw_roast.ts:30 |
| `lucid.kgw.sasquatch.v1` | kgw_sasquatch_model.ts:110 |
| `lucid.kgw.tackle.v1` | kgw_tackle.ts:164 |
| `lucid.kgw.tour.v1` | kgw_tour_model.ts:40 |
| `lucid.kgw.huntlog.v1`, `lucid.kgw.fish.v1`, `lucid.kgw.groom.v1` | kgw_view.ts:157, 160, 191 |
| `lucid.suggest.enabled`, `.holiday`, `.news`, `.pin` | lucid_suggest.ts:26-29 |
| `lucid.market.auth` (legacy, moved to the engine vault) | market_auth.ts:48, 78-80 |
| `lucid.mini.presence`, `lucid.mini.visits`, `lucid.mascot.size`, `lucid.mascot.hidden` | mini_lucid.ts:32, 33, 58, 78 |
| `lucid.model-favs` | model_favorites.ts:17 |
| `lucid.remoteSpokes.dismissedAlerts` | orbit_remote.ts:130 |
| `lucid.perfMode` | perf_tier.ts:235 |
| `lucid.plugins.repairs-seen.v1`, `lucid.plugins.restore-given-up.v1` | plugin_restore.ts:19, 21 |
| `lucid.repoFind.v1` | repo_picker.ts:52 |
| `lucid.reviewNotes.v1` | review_notes_store.ts:19 |
| `lucid.settings.layout`, `lucid.settings.category` | settings_nav.ts:14, 16 |
| `lucid.shareDock.v1`, `lucid.joinDock.v1` | share_dock.ts:60, 63 |
| `lucid.skill-usage`, `lucid.skill-enabled` | skills.ts:430, 444 |
| `lucid.spoke-model`, `lucid.spoke-switch-scroll` | spoke_prefs.ts:18-19 |
| `lucid.status-detail`, `lucid.status-eta`, `lucid.status-ring` | status_prefs.ts:31-33 |
| `lucid.timelineDock.v1`, `.open`, `.selfTest` | timeline_dock.ts:26, 27, 30 |
| `lucid.vaultEnvOffered` | vault_env_panel.ts:16 |
| `lucid.viz.cast.v1` | viz_cast_prefs.ts:18 |
| `lucid.viz.ledger.v1` | viz_ledger.ts:23 |
| `lucid.viz.panelSize.v1` | viz_panel_size.ts:11 |
| `lucid.viz.v1`, `.backdrop.v1`, `.flyToApprovals.v1`, `.autoCamera` | viz_view.ts:232, 259, 285, 787 |
| `lucid.viz.voice.v1` | viz_voice.ts:15 |
| `lucid.worlds.receipts.v1` (legacy), `lucid.worlds.options.v1` | viz_worlds.ts:40-41 |
| SWR caches `lucid.sessions`, `lucid.transcripts`, `lucid.skills`, `lucid.shareDock.snapshot`, `lucid.workspace` | swr_cache.ts:33, 40, 71, 76, 87 |
| Arcade games (`chimneyrush_meta`, `silentFathom.best`, `silentFathom.muted`, `dgh.t`, per-game keys) | desktop/renderer/games/*.html |

## New agent form: Find repos

- Stricter than the original: a token belongs to the host it was typed for. A changed host, an
  ssh remote or a picked repo drops it (`tests/fleet_spawn.rs`
  `spawn_token_belongs_to_the_host_it_was_typed_for`, `tests/fleet_repo_picker.rs`
  `a_local_pick_drops_the_typed_token`).
- A GitHub pick reads `/api/workspace` again, so it clones into the folder Main has now.
- A form reopened while its spawn is on the way keeps the old one until that spawn has answered.
- Row icons, the arrow glyph and the refresh icon are not ported; the inventory rows are `partial`.
