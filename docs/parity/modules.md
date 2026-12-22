# Non-UI module map: desktop/ to Rust crates

Generated from `staging/rust-integration` @ 83896e85 by a static import scan of `desktop/**/*.ts` (build/ excluded); the UI, harness and renderer-import classification was redone at 14393900 (see the rules below). Line counts are physical lines. "Tests" counts `test(`/`it(` calls in `<module>*.test.ts`.

- 342 TypeScript source modules outside renderer/ and build/ scanned at the current head (scripts/ is QA tooling, not ported). 9 are UI, 181 are mapped to crates below (4 of them pure renderer/ files the engine imports), 151 stay TypeScript, and 4 main-process helpers go with the `lucid-shell` and `lucid-webview` units in `plan.md`.
- A module counts as UI when it imports `electron`, or names `BrowserWindow`, `ipcMain`, `document.` or `window.` in code. Comments, strings and regex literals are blanked first, so prose such as "the result window." or "word/document.xml" does not count. Imports from `renderer/` are part of the graph: a pure renderer/ file an engine module imports is mapped to an engine crate (here `lucid-base`), never to `lucid-ui`.
- ADR-R001 item 1: a module that imports `../harness/` or `@oh-my-pi/*` stays TypeScript, and so does every module that imports one of those (a Rust crate cannot call TypeScript). Both lists are under "Stays TypeScript" below.
- `bun tools/parity_owners.ts` checks all of this against `desktop/` and `plan.md`: one owner per module, no harness import in a crate row, crate rows import only crate rows, the UI list is UI.

## Proposed crates

| Crate | Modules | Lines | Depends on | Scope |
|---|---|---|---|---|
| `lucid-base` | 25 | 4768 | none | leaf helpers: atomic file writes, path guards, exe lookup, version/build flavor, process view, run ledger, addon seam |
| `lucid-attach` | 7 | 1397 | lucid-base | attachment kinds, attachment store, preview resolution, fs browse |
| `lucid-policy` | 14 | 4341 | lucid-base, lucid-attach | account, egress, exec, CUI, regulated, sandbox and network policy, security log, audit export, incidents |
| `lucid-vault` | 12 | 2194 | lucid-base, lucid-policy | credential and secret vault, auth status, OAuth relogin, env files, vault backup/destinations |
| `lucid-models` | 22 | 3655 | lucid-base, lucid-policy | model catalog, roles, pricing, local providers, ACP client caps, engine discovery/launch |
| `lucid-jobs` | 10 | 1629 | lucid-base, lucid-policy, lucid-vault | job scheduler, cron, OS schedule, loops (budget, estimate, preflight, report), goals |
| `lucid-workspace` | 13 | 2929 | lucid-base, lucid-policy | workspace setup, repo probe/identity, git broker, checkouts, lanes, worktrees, code/symbol graph |
| `lucid-skills` | 5 | 441 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-workspace | skills registry/import/scan, plugins install/ledger/runtime, KB and KGW stores |
| `lucid-media` | 12 | 1950 | lucid-base, lucid-policy | whisper/whistle install and runtime, creator pipeline, voice flags |
| `lucid-session` | 17 | 1518 | lucid-base, lucid-policy, lucid-models, lucid-workspace, lucid-skills | session ownership/steps/transfer, turns log/recovery, chat gate/stream, tool input/failure, ailoc logs |
| `lucid-relay-client` | 22 | 3769 | lucid-base, lucid-policy, lucid-skills | collab relay client, signaling, WebRTC session, controller store/routes, remote spokes |
| `lucid-features` | 22 | 4611 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-models, lucid-jobs, lucid-workspace, lucid-skills, lucid-session, lucid-relay-client | app glue that ties several crates together (ask_lucid, attention, agent run, fleet lanes, *_routes): port last |

The crate graph is acyclic. To get there, modules that import upward (for example `fleet_lanes.ts`, `sessions.ts`, `vault_env.ts`, every `*_routes.ts` that wires stores together) moved into `lucid-features`, which is ported last.

```mermaid
flowchart BT
  lucid_attach --> lucid_base
  lucid_policy --> lucid_attach
  lucid_policy --> lucid_base
  lucid_vault --> lucid_base
  lucid_vault --> lucid_policy
  lucid_models --> lucid_base
  lucid_models --> lucid_policy
  lucid_jobs --> lucid_base
  lucid_jobs --> lucid_policy
  lucid_jobs --> lucid_vault
  lucid_workspace --> lucid_base
  lucid_workspace --> lucid_policy
  lucid_skills --> lucid_attach
  lucid_skills --> lucid_base
  lucid_skills --> lucid_policy
  lucid_skills --> lucid_vault
  lucid_skills --> lucid_workspace
  lucid_media --> lucid_base
  lucid_media --> lucid_policy
  lucid_session --> lucid_base
  lucid_session --> lucid_models
  lucid_session --> lucid_policy
  lucid_session --> lucid_skills
  lucid_session --> lucid_workspace
  lucid_relay_client --> lucid_base
  lucid_relay_client --> lucid_policy
  lucid_relay_client --> lucid_skills
  lucid_features --> lucid_attach
  lucid_features --> lucid_base
  lucid_features --> lucid_jobs
  lucid_features --> lucid_models
  lucid_features --> lucid_policy
  lucid_features --> lucid_relay_client
  lucid_features --> lucid_session
  lucid_features --> lucid_skills
  lucid_features --> lucid_vault
  lucid_features --> lucid_workspace
```

## Port order

1. Wave 1, no crate deps: `lucid-base`.
2. Wave 2: `lucid-attach` (base only).
3. Wave 3: `lucid-policy`.
4. Wave 4, in parallel: `lucid-vault`, `lucid-models`, `lucid-workspace`, `lucid-media` (needs `creator_registry` in `lucid-policy`).
5. Wave 5: `lucid-jobs`, `lucid-skills`.
6. Wave 6: `lucid-session`, `lucid-relay-client`.
7. Last: `lucid-features`.

Inside a crate, modules go in ascending "Level" (0 = imports no other desktop module). Level-0 modules in every crate can start at once against a stub of nothing, so wave boundaries only gate modules with cross-crate imports.

## Coverage already in native/

`native/lucid-relay` is the relay server (store-and-forward mailbox, meet, AI gateway). `native/lucid-holder` is the per-lane agent holder process. Neither is a library the desktop core can reuse as is; overlap:

| Module | Native coverage |
|---|---|
| `lane_holder.ts` | native/lucid-holder (agent process holder, spool, attach handshake v2): covers the holder side; this TS module is the engine-side client |
| `collab/relay_client.ts` | native/lucid-relay relay.rs implements the server rule for rule; client signing/framing not ported |
| `collab/relay_auth.ts` | native/lucid-relay relay.rs verifies these signatures (RS-RELAY-03); signer side not ported |
| `collab/relay_presence.ts` | native/lucid-relay presence.rs (server side) |
| `collab/frames.ts` | native/lucid-holder proto.rs frames are a different protocol (holder endpoint), not these |
| `collab/crypto.ts` | native/lucid-relay x509.rs / meet_x509.rs cover cert parsing server side only |

Plan: `lucid-relay-client` shares wire types with `lucid-relay` by extracting them into a small shared crate when that crate is ported, not before.

## Module table

### lucid-base

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `atomic_file.ts` | 46 | 0 | none | - | attention_center, engine_vault, fleet_boards, kgw_assets, secret_intake, settings_store, vault_env_import |
| `build_capabilities.ts` | 184 | 0 | 15 in build_capabilities.test.ts | - | build_flavor, dev, main |
| `crash_dumps.ts` | 126 | 0 | 31 in crash_dumps.test.ts, crash_dumps_installer.test.ts | - | dev, main |
| `exe_path.ts` | 118 | 0 | 8 in exe_path.test.ts | - | acp, addon_seam, browser_relay_host, compliance_report, dev, engine_pf_smoke, headroom, kg_device_unlock (+18) |
| `git_url.ts` | 115 | 0 | 8 in git_url.test.ts | - | cred_env, env_file, repo_identity, repo_probe, workspace |
| `health_watch.ts` | 400 | 0 | 55 in health_watch.test.ts | - | acp_backend, fleet_lanes, interject_store |
| `origin_guard.ts` | 145 | 0 | 17 in origin_guard.test.ts | - | attention_routes, cred_engine_client, dev, lane_channel, lane_holder, main, market_auth_routes, secret_routes (+5) |
| `parent_watch.ts` | 72 | 0 | 8 in parent_watch.test.ts | - | dev, scripts/demo_p_portguard_2 |
| `path_guard.ts` | 24 | 0 | 3 in path_guard.test.ts | - | attachments, automations, dev, editor, goal_memory, kgw_assets, kgw_groom_job, lane_review (+6) |
| `process_view.ts` | 40 | 0 | none | - | collab/pwa_view, dev |
| `repo_root.ts` | 129 | 0 | 13 in repo_root.test.ts | - | acp_backend, addon_seam, agent_run, dev, kb_pack, lane_holder, lane_runtime, shopping_skills |
| `run_ledger.ts` | 121 | 0 | 7 in run_ledger.test.ts | - | leftover_reaper, main, scripts/demo_p_recover_1_leftover_reaper |
| `step_text.ts` | 37 | 0 | 3 in step_text.test.ts | - | acp_backend, fleet_lanes |
| `synced_path.ts` | 81 | 0 | 5 in synced_path.test.ts | - | secret_fallback, vault_env_import |
| `util_conn.ts` | 22 | 0 | 3 in util_conn.test.ts | - | acp_backend, scripts/demo_p_kg_ingest_4 |
| `version.ts` | 911 | 0 | none | - | compliance_report, controller/openapi, dev, engine_recovery, plugins/intent, plugins/runtime, scripts/demo_p_about_1, session_transfer_routes |
| `addon_seam.ts` | 149 | 1 | 4 in addon_seam.test.ts | exe_path, repo_root | agent_run, dev, secret_routes, vault_dest_routes, vault_destinations |
| `build_flavor.ts` | 213 | 1 | 13 in build_flavor.test.ts | build_capabilities | acp_backend, controller/openapi, dev, engine_recovery, local_agent_manifest, main |
| `port_guard.ts` | 229 | 1 | 21 in port_guard.test.ts | exe_path | engine_discovery, main, orphan_engine, plugins/runtime, scripts/demo_portguard |
| `system_profile.ts` | 224 | 1 | 18 in system_profile.test.ts | exe_path | creator_monitor, dev, fleet_lanes, fleet_resources, scripts/demo_p_sysres_1 |
| `renderer/mcp_catalog.ts` | 310 | 0 | 21 in mcp_catalog.test.ts | - | managed_config, renderer/app, renderer/bridge |
| `renderer/model_families.ts` | 495 | 0 | 99 in model_families.test.ts | - | acp_backend, checker_model, renderer/agent_flow, renderer/app, settings_store, startup_model, trainer_model |
| `renderer/net_status.ts` | 237 | 0 | 10 in net_status.test.ts | - | dev, net_probe, renderer/app, renderer/bridge, renderer/net_monitor |
| `renderer/ui_pref_keys.ts` | 77 | 0 | none | - | attention, renderer/review_notes_store, renderer/ui_prefs_store, settings_store |
| `native_dialog.ts` | 263 | 1 | 5 in native_dialog.test.ts | exe_path | dev, kg_device_unlock, renderer/bridge |

### lucid-attach

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `attach_kinds.ts` | 155 | 0 | none | - | attachments, kgw_groom_job, managed_config |
| `fs_browse.ts` | 157 | 0 | 9 in fs_browse.test.ts | - | dev, scripts/demo_p_fs_1 |
| `preview_activity.ts` | 39 | 0 | 6 in preview_activity.test.ts | - | acp_backend, scripts/demo_p_preview_6a |
| `preview_inspect_relay.ts` | 65 | 0 | 6 in preview_inspect_relay.test.ts | - | dev, scripts/demo_p_preview_6b, scripts/demo_p_preview_6c |
| `viz_artifact_gate.ts` | 93 | 0 | 10 in viz_artifact_gate.test.ts | - | dev |
| `ooxml_text.ts` | 466 | 0 | 16 in ooxml_text.test.ts | - | attachments, kgw_groom_job |
| `preview_pick.ts` | 422 | 0 | 23 in preview_pick.test.ts | - | preview_bridge, renderer/preview_pick_ui |

### lucid-policy

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `account_policy.ts` | 160 | 0 | 16 in account_policy.test.ts | - | auth_vault, dev, oauth_relogin, scripts/demo_p_acct_1, settings_store |
| `gate_audit.ts` | 17 | 0 | 3 in gate_audit.test.ts | - | acp_backend, scripts/demo_p_ent_4 |
| `incident_report.ts` | 248 | 0 | 10 in incident_report.test.ts | - | acp_backend, engine_recovery, incident_store, main |
| `judgment_policy.ts` | 106 | 0 | 12 in judgment_policy.test.ts | - | acp_backend, dev, scripts/demo_p_jev_1, scripts/demo_p_jev_2, scripts/demo_p_jev_5, scripts/demo_p_jev_6, settings_store |
| `lockdown_route.ts` | 153 | 0 | 19 in lockdown_route.test.ts | - | acp_backend, checker_model, dev |
| `network_whitelist.ts` | 301 | 0 | 25 in network_whitelist.test.ts | - | acp_backend, compliance_report, cred_vault, dev, egress_policy, local_providers_runtime, model_endpoints, scripts/demo_p_netwl_1 (+2) |
| `sandbox_control.ts` | 201 | 0 | 16 in sandbox_control.test.ts | - | acp_backend, dev, sandbox_grants |
| `cui_policy.ts` | 106 | 1 | 16 in cui_policy.test.ts | creator_registry | creator_registry, dev, scripts/demo_creator_drift |
| `incident_store.ts` | 266 | 1 | none | incident_report | acp_backend, dev, engine_recovery, main, sandbox_grants |
| `managed_config.ts` | 851 | 1 | 57 in managed_config.test.ts | attach_kinds, exe_path, renderer/mcp_catalog | acp_backend, audit_export, browser_relay_host, checker_model, compliance_report, controller/openapi, dev, egress_policy (+13) |
| `egress_policy.ts` | 230 | 2 | 28 in egress_policy.test.ts | managed_config, network_whitelist | acp_backend, compliance_report, dev, plugins/install, preview_file, preview_resolve, scripts/demo_p_egress_2, scripts/demo_p_netwl_1 (+2) |
| `exec_policy.ts` | 568 | 2 | 71 in exec_policy.test.ts | managed_config | acp_backend, controller/remote_policy, dev, fleet_lanes, loop_report, scripts/demo_office, scripts/demo_p_exec_1, scripts/demo_p_goal_13 |
| `sandbox_grants.ts` | 378 | 2 | 22 in sandbox_grants.test.ts | exe_path, incident_store, managed_config, sandbox_control | acp_backend, dev |
| `creator_registry.ts` | 756 | 2 | 34 in creator_registry.test.ts | cui_policy | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, creator_drift, creator_mailbox, creator_monitor, creator_probe, cui_policy (+2) |

### lucid-vault

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `device_code.ts` | 97 | 0 | 9 in device_code.test.ts | - | dev |
| `market_token.ts` | 97 | 0 | none | - | market_auth_routes, market_auth_store |
| `oauth_failure.ts` | 79 | 0 | 11 in oauth_failure.test.ts | - | dev |
| `oscrypt_seed.ts` | 89 | 0 | 11 in oscrypt_seed.test.ts | - | main |
| `secret_intake_view.ts` | 88 | 0 | none | - | acp_backend, secret_intake, secret_routes |
| `vault_hint.ts` | 49 | 0 | 10 in vault_hint.test.ts | - | personal, scripts/demo_p_vault_hint_1, scripts/demo_p_vault_hint_2 |
| `auth_vault.ts` | 301 | 1 | 34 in auth_vault.test.ts | account_policy | acp_backend, dev, scripts/demo_p_acct_1 |
| `cred_env.ts` | 60 | 1 | none | git_url, meetings_hub | main, vault_env |
| `cred_vault.ts` | 215 | 1 | 16 in cred_vault.test.ts | network_whitelist | cred_engine_client, engine_vault, main, scripts/demo_p_keys_2, scripts/demo_p_netwl_1, scripts/demo_p_vault_v2_1, vault_routes, vault_store |
| `secret_fallback.ts` | 394 | 1 | 18 in secret_fallback.test.ts | exe_path, synced_path | secret_intake, secret_routes, vault_destinations, vault_lifecycle |
| `cred_engine_client.ts` | 295 | 2 | none | cred_vault, origin_guard | main, scripts/demo_p_vault_v2_1, vault_lifecycle, vault_routes, vault_store |
| `meetings_hub.ts` | 430 | 0 | 33 in meetings_hub.test.ts | - | cred_env, dev, renderer/bridge, renderer/meetings_panel, vault_env |

### lucid-models

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `acp_client_caps.ts` | 56 | 0 | 7 in acp_client_caps.test.ts | - | acp_backend, fleet_lanes |
| `engine_launch.ts` | 61 | 0 | 7 in engine_launch.test.ts | - | dev, engine_pf_smoke, main, scripts/demo_p_winboot_2 |
| `lane_review_model.ts` | 243 | 0 | 14 in lane_review_model.test.ts | - | lane_review |
| `local_providers.ts` | 469 | 0 | 56 in local_providers.test.ts, local_providers_runtime.test.ts | - | dev, local_providers_runtime, model_endpoints, scripts/demo_p_local_1, scripts/demo_p_local_5, scripts/demo_p_local_6, settings_store, vault_env |
| `market_config.ts` | 43 | 0 | 4 in market_config.test.ts | - | preload |
| `model_pricing.ts` | 136 | 0 | 23 in model_pricing.test.ts | - | scripts/demo_p_model_8 |
| `model_roles.ts` | 60 | 0 | 6 in model_roles.test.ts | - | acp_backend, scripts/demo_p_model_8 |
| `acp.ts` | 504 | 1 | 30 in acp.test.ts, acp_backend_recovery.test.ts, acp_client_caps.test.ts | exe_path | acp_backend, dev, fleet_lanes, scripts/demo_p_kg_ingest_5, scripts/demo_p_stall_2, scripts/probe_lane_spawn |
| `engine_pf_smoke.ts` | 89 | 1 | 14 in engine_pf_smoke.test.ts | engine_launch, exe_path | scripts/demo_p_winboot_2c |
| `local_providers_runtime.ts` | 140 | 1 | 10 in local_providers_runtime.test.ts | local_providers, network_whitelist | main, vault_env |
| `omp_bin.ts` | 225 | 1 | 41 in omp_bin.test.ts | exe_path | acp_backend, agent_run, dev, main, runtime |
| `checker_model.ts` | 206 | 2 | 45 in checker_model.test.ts | lockdown_route, managed_config, renderer/model_families | acp_backend, dev, startup_model, trainer_model |
| `engine_discovery.ts` | 245 | 2 | 16 in engine_discovery.test.ts | port_guard | dev, live_sessions, scripts/demo_p_tui_0 |
| `engine_recovery.ts` | 168 | 2 | 7 in engine_recovery.test.ts | build_flavor, incident_report, incident_store, version | acp_backend, dev, main |
| `local_agent_manifest.ts` | 139 | 2 | 8 in local_agent_manifest.test.ts | build_flavor | dev |
| `orphan_engine.ts` | 98 | 2 | 11 in orphan_engine.test.ts | exe_path, port_guard | main |
| `per_call_model.ts` | 63 | 2 | 6 in per_call_model.test.ts | managed_config | acp_backend, scripts/demo_p_model_11, settings_store |
| `startup_model.ts` | 73 | 3 | 30 in startup_model.test.ts | checker_model, renderer/model_families | acp_backend |
| `trainer_model.ts` | 76 | 3 | 8 in trainer_model.test.ts | checker_model, renderer/model_families | - |
| `result_window.ts` | 146 | 0 | 29 in result_window.test.ts | - | acp_backend, dev, renderer/app, renderer/bridge, renderer/chat_events, renderer/local_providers_ui, renderer/result_window_view, result_window_overlay (+1) |
| `usage_meter.ts` | 401 | 0 | 20 in usage_meter.test.ts | - | dev, ratelimit_probe, renderer/bridge, renderer/usage_meter_seg |
| `result_window_overlay.ts` | 14 | 1 | none | result_window | acp_backend |

### lucid-jobs

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `cron.ts` | 150 | 0 | 10 in cron.test.ts | - | dev, os_schedule, scheduled_jobs |
| `goal_verdict.ts` | 27 | 0 | 10 in goal_verdict.test.ts | - | acp_backend |
| `loop_budget.ts` | 52 | 0 | 8 in loop_budget.test.ts | - | acp_backend |
| `loop_estimate.ts` | 71 | 0 | 7 in loop_estimate.test.ts | - | loop_report |
| `automations.ts` | 198 | 1 | 12 in automations.test.ts | path_guard | acp_backend, dev |
| `report_store.ts` | 87 | 1 | none | path_guard | dev |
| `loop_report.ts` | 369 | 3 | 26 in loop_report.test.ts | exec_policy, loop_estimate | acp_backend, loop_runlog, scripts/demo_p_goal_13 |
| `loop_runlog.ts` | 173 | 4 | 13 in loop_runlog.test.ts | loop_report | acp_backend, goal_memory, loop_preflight |
| `goal_memory.ts` | 237 | 5 | 13 in goal_memory.test.ts | loop_runlog, path_guard | acp_backend, dev, skill_studio |
| `loop_preflight.ts` | 265 | 5 | 21 in loop_preflight.test.ts | loop_runlog | acp_backend |

### lucid-workspace

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `code_graph.ts` | 108 | 0 | 4 in code_graph.test.ts | - | dev, symbol_graph |
| `design_doc.ts` | 40 | 0 | 6 in design_doc.test.ts | - | acp_backend, dev, scripts/demo_p_design_1, scripts/demo_p_figma_2 |
| `git_broker.ts` | 598 | 0 | 21 in git_broker.test.ts | - | controller/routes, dev, fleet_lanes, host_git, lane_holder, lane_worktree |
| `update_progress.ts` | 86 | 0 | 19 in update_progress.test.ts | - | update_loop |
| `update_schedule.ts` | 80 | 0 | 19 in update_schedule.test.ts | - | update_loop |
| `workspace_setup.ts` | 221 | 0 | 8 in workspace_setup.test.ts | - | dev |
| `fleet_boards.ts` | 265 | 1 | 19 in fleet_boards.test.ts | atomic_file | dev |
| `lane_runtime.ts` | 292 | 1 | 10 in lane_runtime.test.ts | exe_path, repo_root | lane_holder |
| `leftover_reaper.ts` | 335 | 1 | 13 in leftover_reaper.test.ts | exe_path, run_ledger | acp_backend, call_pulse, call_pulse_proc, dev, fleet_lanes, main, scripts/demo_p_recover_1_leftover_reaper |
| `repo_identity.ts` | 273 | 1 | 15 in repo_identity.test.ts | git_url | fleet_lanes, repo_fs, repo_probe, scheduled_jobs, scripts/demo_p_repo_1 |
| `symbol_graph.ts` | 195 | 1 | 7 in symbol_graph.test.ts | code_graph | dev |
| `fleet_resources.ts` | 128 | 2 | 13 in fleet_resources.test.ts | system_profile | fleet_lanes |
| `repo_fs.ts` | 308 | 2 | 23 in repo_fs.test.ts | repo_identity | repo_probe |

### lucid-skills

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `guides_manifest.ts` | 36 | 0 | none | - | dev, scripts/demo_p_ux_jev_1 |
| `kgw_url_fetch.ts` | 298 | 0 | 20 in kgw_url_fetch.test.ts | - | dev, kgw_groom_job |
| `plugins/mcp.ts` | 31 | 0 | none | - | plugins/runtime, settings_store |
| `plugins/ports.ts` | 20 | 0 | none | - | admin_window, main, navigation_policy, plugins/runtime |
| `plugins/authenticode.ts` | 56 | 1 | none | exe_path | plugins/install |

### lucid-media

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `creator_jobs.ts` | 223 | 0 | 13 in creator_jobs.test.ts | - | creator_blender, creator_hyperframes, creator_openfilm, creator_pipeline, dev, scripts/demo_creator_openfilm |
| `creator_library.ts` | 283 | 0 | 14 in creator_library.test.ts | - | creator_editor, creator_mixer, dev |
| `creator_preamble.ts` | 33 | 0 | 6 in creator_preamble.test.ts | - | acp_backend |
| `figma_client.ts` | 85 | 0 | 7 in figma_client.test.ts | - | dev, scripts/demo_p_figma_1 |
| `voice_flags.ts` | 46 | 0 | 7 in voice_flags.test.ts | - | settings_store |
| `whisper_binaries.ts` | 91 | 0 | 11 in whisper_binaries.test.ts | - | whisper_binary_stage |
| `whisper_capability.ts` | 74 | 0 | 5 in whisper_capability.test.ts | - | scripts/demo_p_stt_2, whisper_install, whisper_runtime |
| `whistle_assets.ts` | 96 | 0 | 7 in whistle_assets.test.ts | - | dev, whistle_stage |
| `whisper_install.ts` | 127 | 1 | 15 in whisper_install.test.ts | whisper_capability | dev, scripts/demo_p_stt_2, whisper_manager, whisper_runtime |
| `whisper_runtime.ts` | 269 | 2 | 31 in whisper_runtime.test.ts | whisper_capability, whisper_install, whisper_manager | dev, scripts/demo_p_stt_2, whisper_manager |
| `creator_monitor.ts` | 513 | 3 | 28 in creator_monitor.test.ts | creator_registry, system_profile | dev |
| `whisper_manager.ts` | 110 | 3 | 15 in whisper_manager.test.ts | whisper_install, whisper_runtime | dev, scripts/demo_p_stt_2, whisper_runtime |

### lucid-session

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `ailoc_read.ts` | 82 | 0 | none | - | ailoc_capture, ailoc_log, scripts/demo_p_loc_4, scripts/demo_p_loc_5 |
| `ailoc_view.ts` | 19 | 0 | 3 in ailoc_view.test.ts | ../tools/memory_data | scripts/demo_p_loc_3 |
| `chat_bg.ts` | 50 | 0 | none | - | dev |
| `chat_gate.ts` | 34 | 0 | 5 in chat_gate.test.ts | - | acp_backend, scripts/demo_p_kg_ingest_3 |
| `chat_stream.ts` | 71 | 0 | 6 in chat_stream.test.ts | - | dev |
| `preamble.ts` | 66 | 0 | 7 in preamble.test.ts | - | acp_backend, scripts/demo_p_design_1 |
| `session_owner.ts` | 37 | 0 | 4 in session_owner.test.ts | - | dev, fleet_lanes |
| `session_steps.ts` | 221 | 0 | 14 in session_steps.test.ts | - | acp_backend, dev, scripts/demo_p_resume_1 |
| `subagent_activity.ts` | 204 | 0 | 14 in subagent_activity.test.ts | - | dev |
| `tool_code.ts` | 66 | 0 | none | - | acp_backend, fleet_lanes, scripts/demo_p_loc_5 |
| `tool_failure.ts` | 105 | 0 | 19 in tool_failure.test.ts | - | acp_backend, scripts/demo_p_toolfail_1, scripts/demo_p_toolfail_2 |
| `tool_input.ts` | 58 | 0 | 4 in tool_input.test.ts | - | acp_backend, fleet_lanes |
| `turn_pending.ts` | 92 | 0 | 7 in turn_pending.test.ts | - | acp_backend, fleet_lanes, scripts/demo_p_stall_2, turn_progress |
| `turn_recovery.ts` | 118 | 0 | 9 in turn_recovery.test.ts | - | acp_backend |
| `ailoc_log.ts` | 60 | 1 | 5 in ailoc_log.test.ts | ailoc_read | acp_backend, ailoc_capture, scripts/demo_p_loc_4 |
| `interject_store.ts` | 167 | 1 | 15 in interject_store.test.ts | health_watch | acp_backend, dev, scripts/demo_p_sess_search_1, sessions |
| `live_sessions.ts` | 68 | 3 | 2 in live_sessions.test.ts | engine_discovery | dev |

### lucid-relay-client

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `browser_keys.ts` | 105 | 0 | 14 in browser_keys.test.ts | - | dev, main |
| `cli_forwarder.ts` | 54 | 0 | 4 in cli_forwarder.test.ts | - | main |
| `collab/device_stt_policy.ts` | 120 | 0 | 27 in device_stt_policy.test.ts | - | - |
| `collab/drive_file.ts` | 79 | 0 | 10 in drive_file.test.ts | - | - |
| `collab/drive_relay_codes.ts` | 158 | 0 | 19 in drive_relay_codes.test.ts | - | - |
| `collab/fleet_status.ts` | 136 | 0 | 11 in fleet_status.test.ts | - | attention, collab/pwa_view, dev, update_lanes |
| `collab/link.ts` | 134 | 0 | 13 in link.test.ts | - | collab/manager, dev |
| `collab/net_addrs.ts` | 93 | 0 | 5 in net_addrs.test.ts | - | dev |
| `collab/preview_snapshot.ts` | 43 | 0 | 9 in preview_snapshot.test.ts | - | - |
| `collab/qr.ts` | 311 | 0 | 12 in qr.test.ts | - | - |
| `collab/relay_auth.ts` | 230 | 0 | 35 in relay_auth.test.ts, relay_auth_gate.test.ts | - | collab/relay_server |
| `collab/relay_presence.ts` | 420 | 0 | 4 in relay_presence.test.ts | - | collab/relay_server |
| `collab/relay_token_cache.ts` | 57 | 0 | 5 in relay_token_cache.test.ts | - | dev |
| `collab/share_awareness.ts` | 40 | 0 | 6 in share_awareness.test.ts | - | dev |
| `collab/signaling.ts` | 92 | 0 | 6 in signaling.test.ts | - | collab/fanout_host, collab/frames, collab/webrtc_coordinator, collab/webrtc_session, collab/webrtc_transport |
| `controller/store.ts` | 220 | 0 | none | - | controller/openapi, controller/routes, dev, scripts/demo_p_ctrl_ro_1a |
| `headed_browser_reveal.ts` | 165 | 0 | 3 in headed_browser_reveal.test.ts | - | dev |
| `net_probe.ts` | 57 | 0 | 2 in net_probe.test.ts | renderer/net_status | dev |
| `netdiag.ts` | 222 | 1 | 13 in netdiag.test.ts | exe_path | dev, scripts/demo_p_netdiag_1 |
| `browser_relay_host.ts` | 516 | 2 | 42 in browser_relay_host.test.ts | exe_path, managed_config | dev |
| `collab/sync_state.ts` | 98 | 0 | 28 in sync_state.test.ts | - | - |
| `collab/relay_server.ts` | 419 | 1 | 9 in relay_server.test.ts | collab/relay_auth, collab/relay_presence | dev |

### lucid-features

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `aos.ts` | 521 | 0 | 24 in aos.test.ts | - | fleet_goal, fleet_lanes |
| `arcade_games.ts` | 19 | 0 | 1 in arcade_games.test.ts | - | dev |
| `ask_lucid_actions.ts` | 308 | 0 | 38 in ask_lucid_actions.test.ts | - | agent_talk_service, ask_lucid, ask_lucid_service, scripts/demo_p_asklucid_2, scripts/demo_p_asklucid_6 |
| `ask_lucid_briefing.ts` | 183 | 0 | 28 in ask_lucid_briefing.test.ts | - | agent_buddy_service, agent_talk_service, ask_lucid, ask_lucid_service, scripts/demo_p_asklucid_4 |
| `ask_lucid_followups.ts` | 57 | 0 | none | - | agent_talk_service, ask_lucid, ask_lucid_service |
| `ask_lucid_screen.ts` | 193 | 0 | 26 in ask_lucid_screen.test.ts | - | ask_lucid_service, kgw_groom, scripts/demo_p_asklucid_3, session_transfer |
| `fleet_goal.ts` | 201 | 1 | 6 in fleet_goal.test.ts | aos | dev |
| `attention_center.ts` | 178 | 2 | 15 in attention_center.test.ts | atomic_file, attention | attention_routes, dev |
| `call_pulse.ts` | 168 | 2 | 8 in call_pulse.test.ts | leftover_reaper | acp_backend, call_pulse_proc, dev, fleet_lanes, turn_progress |
| `scheduled_jobs.ts` | 306 | 2 | 14 in scheduled_jobs.test.ts | cron, repo_identity | dev, job_os_task, job_scheduler, job_wake, os_schedule |
| `call_pulse_proc.ts` | 45 | 3 | none | call_pulse, leftover_reaper | acp_backend, fleet_lanes |
| `preview_resolve.ts` | 257 | 3 | 52 in preview_resolve.test.ts | egress_policy | acp_backend, dev, preview_file, preview_inline, scripts/demo_p_preview_1, scripts/demo_p_preview_2, scripts/demo_p_preview_3, scripts/demo_p_preview_3a (+3) |
| `turn_progress.ts` | 426 | 3 | 25 in turn_progress.test.ts | call_pulse, turn_pending | acp_backend, eta_backtest, fleet_lanes |
| `eta_backtest.ts` | 85 | 4 | 3 in eta_backtest.test.ts | turn_progress | - |
| `preview_file.ts` | 154 | 4 | 23 in preview_file.test.ts | egress_policy, preview_resolve | dev, preview_electron, scripts/demo_p_preview_4, scripts/demo_p_ux_jev_1 |
| `preview_inline.ts` | 455 | 4 | 50 in preview_inline.test.ts | preview_resolve | dev, scripts/demo_p_preview_4c |
| `ask_lucid_features.ts` | 116 | 0 | 24 in ask_lucid_features.test.ts | - | ask_lucid, ask_lucid_service, renderer/app |
| `ask_lucid_shot.ts` | 146 | 0 | 26 in ask_lucid_shot.test.ts | - | ask_lucid_service, renderer/app, renderer/ask_lucid_panel, renderer/screen_shot |
| `browser_snapshot.ts` | 276 | 0 | 12 in browser_snapshot.test.ts | - | browser_control, dev, main |
| `console_host.ts` | 154 | 0 | 7 in console_host.test.ts | - | dev |
| `attention.ts` | 173 | 1 | 36 in attention.test.ts, attention_center.test.ts, attention_notifier.test.ts | collab/fleet_status, renderer/ui_pref_keys | attention_center, attention_notifier, attention_routes, dev, renderer/attention_bell |
| `browser_control.ts` | 190 | 1 | 12 in browser_control.test.ts | browser_snapshot | dev |

## UI modules (not mapped here)

These import `electron` or use the DOM in code; `plan.md` gives each to a unit:

- `attention_notifier.ts`: plan.md OS integration
- `main.ts`: plan.md Engine supervision and OS integration (split by handler)
- `navigation_policy.ts`: plan.md Web content (`lucid-webview`, ADR-R002 item 4)
- `preload.ts`: plan.md OS integration
- `preview_bridge.ts`: plan.md Web content
- `preview_electron.ts`: plan.md Web content
- `runtime.ts`: plan.md Engine supervision
- `splash.ts`: plan.md Engine supervision
- `updater.ts`: plan.md Updater

Main-process helpers with no Electron import that only the main process uses also go with those units: `engine_boot.ts`, `gpu_watchdog.ts`, `renderer_watchdog.ts` (Engine supervision) and `preview_capture.ts` (Web content).

## Stays TypeScript (ADR-R001 item 1)

These stay in the Bun engine. Moving one into a crate needs a later ADR that says how Rust reaches the harness or the gate.

Import the harness or omp directly (89):

- `acp_backend.ts`: imports ../harness/prompt/assembler, ../harness/voice/spoken_reply
- `agent_buddy_service.ts`: imports ../harness/prompt/untrusted
- `agent_run.ts`: imports ../harness/agent/compiler, ../harness/agent/runner
- `agent_talk_service.ts`: imports ../harness/prompt/untrusted
- `ailoc_capture.ts`: imports ../harness/runs/loc_count
- `ask_lucid.ts`: imports ../harness/prompt/untrusted
- `asksage.ts`: imports ../harness/security/scanner_client, ../harness/security/gate
- `attachments.ts`: imports ../harness/knowledge/pdf, ../harness/memory/sanitize
- `audit_export.ts`: imports @oh-my-pi/pi-utils
- `auth_status.ts`: imports @oh-my-pi/pi-ai/registry/oauth, @oh-my-pi/pi-catalog/compat/auth
- `checkout_owners.ts`: imports ../harness/prompt/assembler, ../harness/prompt/untrusted
- `collab/collab_audit.ts`: imports @oh-my-pi/pi-utils, ../../harness/telemetry/events
- `collab/crypto.ts`: imports @oh-my-pi/pi-wire
- `collab/fanout_host.ts`: imports @oh-my-pi/pi-wire
- `collab/host.ts`: imports @oh-my-pi/pi-wire
- `collab/relay_client.ts`: imports @oh-my-pi/pi-wire
- `compliance_report.ts`: imports ../harness/crypto/fips_crypto
- `controller/openapi.ts`: imports ../../harness/contracts
- `controller/remote_policy.ts`: imports ../../harness/prompt/untrusted
- `controller/routes.ts`: imports @oh-my-pi/pi-utils, ../../harness/contracts
- `creator_blender.ts`: imports ../harness/creator/blender_cli
- `creator_design.ts`: imports ../harness/creator/design/types, ../harness/creator/design/limits
- `creator_dgx_vision.ts`: imports ../harness/creator/design/limits, ../harness/creator/design/sniff
- `creator_drift.ts`: imports ../harness/creator/comfy_stream
- `creator_editor.ts`: imports ../harness/creator/timeline, ../harness/brief/tts_backend
- `creator_image.ts`: imports ../harness/creator/imaging, ../harness/creator/comfy_stream
- `creator_mailbox.ts`: imports ../harness/creator/creator_endpoint
- `creator_mixer.ts`: imports ../harness/brief/tts_backend, ../harness/creator/timeline
- `creator_pipeline.ts`: imports ../harness/creator/comfy_stream, ../harness/prompt/untrusted
- `editor.ts`: imports ../harness/security/scanner_client, ../harness/security/gate
- `egress_audit.ts`: imports ../harness/runs/egress_proxy
- `engine_vault.ts`: imports ../harness/crypto/fips_crypto
- `eval_metrics_log.ts`: imports ../harness/brief/evals, ../harness/memory/eval_metrics_ingest
- `fake_comfy_server.ts`: imports ../harness/creator/imaging
- `fleet_lanes.ts`: imports ../harness/omp/engine_channel
- `git_ai.ts`: imports ../harness/prompt/untrusted
- `host_git.ts`: imports ../harness/runs/sandbox_exec
- `image_edit.ts`: imports ../harness/creator/design/sniff
- `import_job.ts`: imports @oh-my-pi/pi-utils, ../harness/personal/importer
- `intel_news.ts`: imports ../harness/security/gate, ../harness/security/scanner_client
- `kb_ingest_job.ts`: imports @oh-my-pi/pi-utils, ../harness/kb/batch_ingest
- `kb_pack.ts`: imports ../harness/security/gate, ../harness/security/scanner_client
- `kb_sources.ts`: imports ../harness/personal/import_adapters, ../harness/kb/batch_ingest
- `kb_store.ts`: imports ../harness/kb/store, ../harness/knowledge/store
- `kg_device_unlock.ts`: imports ../harness/crypto/fips_crypto, ../harness/personal/crypto
- `kgw_draft.ts`: imports ../harness/kb/compiler, ../harness/kb/store
- `kgw_groom.ts`: imports ../harness/kb/compiler, ../harness/kb/store
- `kgw_groom_job.ts`: imports @oh-my-pi/pi-utils, ../harness/knowledge/pdf
- `lane_channel.ts`: imports ../harness/omp/engine_channel
- `lane_holder.ts`: imports ../harness/crypto/fips_crypto, ../harness/omp/engine_channel
- `lane_review.ts`: imports ../harness/prompt/untrusted
- `latency_log.ts`: imports @oh-my-pi/pi-utils, ../harness/memory/latency_ingest
- `mxc_runtime.ts`: imports ../harness/runs/mxc_assets, ../harness/runs/sandbox_mxc
- `os_schedule.ts`: imports ../harness/maintainer/os_schedule
- `personal.ts`: imports ../harness/personal/store, ../harness/personal/agent_kg
- `plugins/fixtures.ts`: imports ../../harness/kb/pack, ../../harness/security/gate
- `plugins/install.ts`: imports ../../harness/kb/pack, ../../harness/security/gate
- `plugins/installed.ts`: imports ../../harness/plugins/package
- `plugins/ledger.ts`: imports ../../harness/kb/pack, ../../harness/plugins/package
- `plugins/restore.ts`: imports ../../harness/kb/pack, ../../harness/plugins/package
- `plugins/runtime.ts`: imports ../../harness/plugins/package
- `remote_spokes.ts`: imports ../harness/security/gate, ../harness/prompt/assembler
- `repo_collect.ts`: imports ../harness/brief/repo_activity, ../harness/runs/sandbox_exec
- `sandbox_status.ts`: imports ../harness/runs/sandbox_exec
- `secret_intake.ts`: imports ../harness/agent/secret_guard
- `security_log.ts`: imports @oh-my-pi/pi-utils
- `session_transfer.ts`: imports ../harness/contracts, ../harness/security/gate
- `session_transfer_routes.ts`: imports ../harness/security/gate
- `sessions.ts`: imports ../harness/prompt/assembler, ../harness/personal/distiller
- `settings_store.ts`: imports ../harness/judgment/judge_bans, ../harness/mcp/registry
- `shopping_skills.ts`: imports @oh-my-pi/pi-coding-agent, @oh-my-pi/pi-coding-agent/config/settings
- `skill_studio.ts`: imports ../harness/prompt/untrusted
- `skills_data.ts`: imports @oh-my-pi/pi-coding-agent, ../harness/security/gate
- `skills_gov.ts`: imports ../harness/contracts
- `skills_import.ts`: imports ../harness/security/scanner_client, ../harness/security/gate
- `skills_log.ts`: imports @oh-my-pi/pi-utils, ../harness/telemetry/events
- `skills_registry.ts`: imports ../harness/contracts, ../harness/security/gate
- `skills_scan_log.ts`: imports ../harness/contracts
- `trainer_session.ts`: imports ../harness/trainer/store, ../harness/trainer/wmo_pack
- `trivia_seed.ts`: imports ../harness/security/gate, ../harness/security/scanner_client
- `turns_log.ts`: imports @oh-my-pi/pi-utils, ../harness/export/safe_export
- `user_commands.ts`: imports ../harness/security/scanner_client, ../harness/security/gate
- `vault_backup.ts`: imports ../harness/crypto/fips_crypto
- `vault_env_import.ts`: imports ../harness/crypto/fips_crypto, ../harness/runs/sandbox_exec
- `vault_routes.ts`: imports ../harness/crypto/fips_crypto
- `vault_store.ts`: imports ../harness/crypto/fips_crypto
- `whisper_binary_stage.ts`: imports ../harness/personal/unzip, ../harness/fs_dirs
- `whistle_stage.ts`: imports ../harness/fs_dirs
- `workspace.ts`: imports ../harness/runs/sandbox_exec

Import a module that stays TypeScript (62):

- `admin_window.ts`: imports `navigation_policy.ts`
- `agent_folder.ts`: imports `workspace.ts`
- `ask_lucid_images.ts`: imports `image_edit.ts`
- `ask_lucid_service.ts`: imports `ask_lucid.ts`
- `attention_routes.ts`: imports `regulated_policy.ts`
- `checkout_registry.ts`: imports `checkout_owners.ts`
- `child_env.ts`: imports `env_name_policy.ts`
- `collab/frames.ts`: imports `renderer/chat_events.ts`
- `collab/guest.ts`: imports `renderer/chat_events.ts`
- `collab/lane_event_adapter.ts`: imports `fleet_lanes.ts`
- `collab/manager.ts`: imports `collab/host.ts`
- `collab/prefer_p2p.ts`: imports `collab/frames.ts`
- `collab/pwa_history.ts`: imports `collab/pwa_view.ts`
- `collab/pwa_view.ts`: imports `renderer/chat_events.ts`
- `collab/remote_entitlement.ts`: imports `collab/relay_client.ts`
- `collab/turn_journal.ts`: imports `renderer/chat_events.ts`
- `collab/webrtc_coordinator.ts`: imports `collab/relay_client.ts`
- `collab/webrtc_session.ts`: imports `collab/webrtc_transport.ts`
- `collab/webrtc_transport.ts`: imports `collab/crypto.ts`
- `compliance_routes.ts`: imports `compliance_report.ts`
- `controller/lane_store.ts`: imports `fleet_lanes.ts`
- `creator_dev.ts`: imports `dev.ts`
- `creator_dgx_avatar.ts`: imports `creator_probe.ts`
- `creator_dgx_cad.ts`: imports `creator_probe.ts`
- `creator_hyperframes.ts`: imports `creator_blender.ts`
- `creator_openfilm.ts`: imports `creator_blender.ts`
- `creator_probe.ts`: imports `creator_dgx_avatar.ts`
- `env_file.ts`: imports `engine_vault.ts`
- `env_name_policy.ts`: imports `auth_status.ts`
- `explain_command.ts`: imports `settings_store.ts`
- `git_sweep.ts`: imports `checkout_owners.ts`
- `headroom.ts`: imports `settings_store.ts`
- `job_arm_key.ts`: imports `engine_vault.ts`
- `job_os_task.ts`: imports `os_schedule.ts`
- `job_scheduler.ts`: imports `job_wake.ts`
- `job_wake.ts`: imports `os_schedule.ts`
- `kgw_assets.ts`: imports `attachments.ts`
- `lane_worktree.ts`: imports `host_git.ts`
- `market_auth_routes.ts`: imports `market_auth_store.ts`
- `market_auth_store.ts`: imports `vault_store.ts`
- `mcp_probe.ts`: imports `settings_store.ts`
- `model_endpoints.ts`: imports renderer UI helpers (`renderer/local_presets.ts` pulls in `renderer/local_providers_ui.ts`, `format.ts`, `icons.ts`)
- `oauth_relogin.ts`: imports `auth_status.ts`
- `plugins/intent.ts`: imports `release_cleanup.ts`
- `ratelimit_probe.ts`: imports `settings_store.ts`
- `regulated_policy.ts`: imports `settings_store.ts`
- `release_cleanup.ts`: imports `plugins/install.ts`
- `repo_probe.ts`: imports `audit_export.ts`
- `secret_routes.ts`: imports `secret_intake.ts`
- `security_ack.ts`: imports `audit_export.ts`
- `skill_publish.ts`: imports `skills_registry.ts`
- `thinking_governance.ts`: imports `acp_backend.ts`
- `timeline.ts`: imports `sessions.ts`
- `update_lanes.ts`: imports `fleet_lanes.ts`
- `update_loop.ts`: imports `renderer/update_card.ts`
- `vault_backup_routes.ts`: imports `env_name_policy.ts`
- `vault_dest_routes.ts`: imports `vault_destinations.ts`
- `vault_destinations.ts`: imports `engine_vault.ts`
- `vault_env.ts`: imports `engine_vault.ts`
- `vault_env_routes.ts`: imports `vault_env_import.ts`
- `vault_lifecycle.ts`: imports `vault_destinations.ts`
- `write_claims.ts`: imports `checkout_owners.ts`

## Needs decision

These fall under the rule above but already have an open Rust port. Their rows stay in the crate tables until the owner decides between keeping the port (and an ADR for the harness path) or closing it:

- `turn_recovery.ts` (lucid-session, PR #923): imports @oh-my-pi/pi-utils
- `ailoc_log.ts` (lucid-session, PR #923): imports @oh-my-pi/pi-utils
- `collab/link.ts` (lucid-relay-client, PR #925): imports @oh-my-pi/pi-wire
