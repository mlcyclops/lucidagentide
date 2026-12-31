# lucid-ui porting notes

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/preview_resolve.ts` | `37d41999ed3f9bbf4f640ba41293db5716f07fb5` | `1456393c62` |
| `desktop/renderer/composer_target.ts` | `1bb8e57364d35a4c2f4e98bc8852b6e4366ed4d9` | `1456393c62` |
| `desktop/renderer/creator_images.ts` | `ff6ed592bb8bbd4b0ccdf43e6dcb3efdbc6ff213` | `e3e7a694c4` |
| `desktop/renderer/creator_video.ts` | `5ba256508bc159768332bd335bbb82b8a733523d` | `e3e7a694c4` |
| `desktop/renderer/dictation.ts` | `b7746e8a62b74e0be13ffddbf07085945b641f07` | `9504378ee7` |
| `desktop/renderer/kg_header.ts` | `4e657c33013b85ad6593fc3610705e566ec9e380` | `e3e7a694c4` |
| `desktop/renderer/kg_ops.ts` | `a925c5e6d01405611523931c8ca1bed41f38f499` | `1456393c62` |
| `desktop/renderer/kg_orbit_layout.ts` | `fbbe28c682a60266383dc7373432a70dd9fd06c2` | `1456393c62` |
| `desktop/renderer/kg_packs.ts` | `34b2a3e74cca92a68e9b888b7b14ab65a22812da` | `e3e7a694c4` |
| `desktop/renderer/meetings_panel.ts` | `8d47d7f01e1be92545a2b85bcc5226027fc6dcbf` | `e3e7a694c4` |
| `desktop/renderer/preview_curtain.ts` | `31e367dafe2aec793ca35683cefaf9f99f86ca1b` | `9504378ee7` |
| `desktop/renderer/preview_tabs.ts` | `f1ad66d8390338e60cb79677d6b4dd1112d85fe2` | `1456393c62` |
| `desktop/renderer/preview_zoom.ts` | `1709e9a884fe2a8568bf3be6f4642cc2aaf0f6a4` | `9504378ee7` |
| `desktop/renderer/session_switch.ts` | `edd84c5b663035834793abc7a7a9f05286c64626` | `1456393c62` |
| `desktop/repo_identity.ts` | `fd9efdcace3a0b9e435756569b8f875742ecb22b` | `e3e7a694c4` |
| `desktop/session_owner.ts` | `a8463b08b85822f27e6b4e71fed791448187e963` | `1456393c62` |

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
| Saved theme | `shell/saved_theme.rs`: the `lucid.theme` preference paints the first frame and the splash, then `data.theme` of `GET /api/settings` wins | `bootTheme`, `pickTheme` and the `getSettings` reconcile in app.ts |
| In-flight engine tests | `HeldEngine` holds calls until `release` | |
| Markdown links | `AreaCtx::open_external` for HTTP(S); Main and Fleet messages also offer a one-time document confirmation (see `src/areas/chat/PORTING.md`) | |
| Placeholder fields | `text_field_hint`, `secret_field_hint` | `placeholder` attribute |

Notes:

- `EngineCall` and `FileDialog::SaveText` have hand-written `Debug` that never prints a body or text (credential values pass through them). `EngineError::Failed` text is a user-facing status by contract.
- The floating slot draws in an `egui::Area` on `Order::Foreground`, moved to the top each frame, so it sits over an open overlay as Ask Lucid opens over any popup (ADR-0584). While something floats, `Shell::main_rect` is `None` so an embedded web view hides (ADR-R002).
- Engine restart is not wired: lucid-shell (PR #935) owns it; the seam in lucid-app does nothing for `Relaunch::Engine` until then. lucid-app has no native file dialogs yet (`NoDialogs` fails every request); `rfd` or lucid-shell wires them.
- The ellipsizing tile button was not added to the kit: only Providers built one.

### Where `FilePrefs` keeps its file

`$LUCID_DATA_ROOT/lucid-native-ui-prefs.json`, else `~/.omp/lucid-native-ui-prefs.json`, the same folder rule as `engineDataDir` (desktop/engine_discovery.ts:63). Electron keeps `localStorage` in Chromium's own store under userData; the Rust app has no Chromium, so this is new state. The name collides with nothing the app writes there: the engine's files are `lucid-gui.json` (settings_store.ts:44), `lucid-last-session-<port>.json`, `lucid-*.jsonl` logs, `lucid-briefs/`, `run-state.json`, `incidents/`, `secrets.lock`. Writes go to a temp file in the same folder, are synced, then renamed over the file.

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

- A token belongs to the host it was typed for. A changed host, an
  ssh remote or a picked repo drops it (`tests/fleet_spawn.rs`
  `spawn_token_belongs_to_the_host_it_was_typed_for`, `tests/fleet_repo_picker.rs`
  `a_local_pick_drops_the_typed_token`). A host that is still being typed
  drops nothing (`spawn_token_stays_while_the_host_is_typed_again`).
- ADR-0846: the request names the host the token was typed for (`patHost`, host and port) and a
  token is sent over https only. The form reads an address with `lucid_base::git_url`, the port of
  `desktop/git_url.ts`. The Settings clone sends `patSaved`. The source's line about a cleared token
  and its note for an http address show above "Clone from a URL".
- The typed token is used for that clone and not saved: saving it with its host needs a route the
  Rust window cannot call yet (`/api/vault/main/store`). There is no Remember box; one line under the
  field says so (`tests/fleet_repo_picker.rs` `the_token_row_says_the_token_is_not_saved`).
- A GitHub pick reads `/api/workspace` again, so it clones into the folder Main has now.
- A form reopened while its spawn is on the way keeps the old one until that spawn has answered.
- Row icons, the arrow glyph and the refresh icon are not ported; the inventory rows are `partial`.
