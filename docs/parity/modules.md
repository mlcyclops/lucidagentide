# Non-UI module map: desktop/ to Rust crates

Generated from `staging/rust-integration` @ 83896e85 by a static import scan of `desktop/**/*.ts` (build/ excluded); the UI, harness and renderer-import classification was redone at 14393900 (see the rules below). Line counts are physical lines. "Tests" counts `test(`/`it(` calls in `<module>*.test.ts`.

- Covers the TypeScript source modules outside renderer/ and build/ (scripts/ is QA tooling, not ported). The engine moves to Rust too (ADR-R001 amendment 3): the list below says which move last; every other one has a crate row here or a unit in `plan.md`. What ADR-R010 keeps in TypeScript is not ported, whatever a table below says ([Kept in TypeScript](#kept-in-typescript-adr-r010)). `harness/` files are under [Harness folders](#harness-folders). Some pure renderer/ files the engine imports are mapped to `lucid-base`, never to `lucid-ui`.
- A module counts as UI when it imports `electron`, or names `BrowserWindow`, `ipcMain`, `document.` or `window.` in code. Comments, strings and regex literals are blanked first, so prose such as "the result window." or "word/document.xml" does not count. Imports from `renderer/` are part of the graph: a pure renderer/ file an engine module imports is mapped to an engine crate (here `lucid-base`), never to `lucid-ui`.
- The sources that depend on omp, the gate or prompt assembly are listed under [Moves last](#moves-last-depends-on-omp-the-gate-or-prompt-assembly); `bun tools/parity_engine_boundary.ts --check` fails when that list, `desktop/` and `harness/` disagree (`--write` regenerates it).
- `bun tools/parity_owners.ts` checks ownership against `desktop/` and `plan.md`: one owner per module, crate rows import only modules in a crate or in that list, every `harness/` file has a crate or is in that list, the UI list is UI.

## Proposed crates

| Crate | Modules | Lines | Depends on | Scope |
|---|---|---|---|---|
| `lucid-base` | 36 | 6331 | none | leaf helpers: atomic file writes, path guards, exe lookup, version/build flavor, process view, run ledger, addon seam |
| `lucid-settings` | 1 | 457 | lucid-base | the settings file with one owner: owner, sender, reader (`settings-path.md`) |
| `lucid-attach` | 8 | 1856 | lucid-base | attachment kinds, attachment store, preview resolution, fs browse |
| `lucid-policy` | 25 | 4822 | lucid-base, lucid-attach | account, egress, exec, CUI, regulated, sandbox and network policy, security log, audit export, incidents |
| `lucid-vault` | 21 | 4340 | lucid-base, lucid-policy | credential and secret vault, auth status, OAuth relogin, env files, vault backup/destinations |
| `lucid-models` | 26 | 4064 | lucid-base, lucid-policy | model catalog, roles, pricing, local providers, ACP client caps, engine discovery/launch |
| `lucid-jobs` | 10 | 1485 | lucid-base, lucid-policy, lucid-vault | job scheduler, cron, OS schedule, loops (budget, estimate, preflight, report), goals |
| `lucid-workspace` | 20 | 5098 | lucid-base, lucid-policy | workspace setup, repo probe/identity, git broker, checkouts, lanes, worktrees, code/symbol graph |
| `lucid-skills` | 12 | 1413 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-workspace | skills registry/import/scan, plugins install/ledger/runtime, KB and KGW stores |
| `lucid-media` | 29 | 7243 | lucid-base, lucid-policy | whisper/whistle install and runtime, creator pipeline, voice flags |
| `lucid-session` | 19 | 1633 | lucid-base, lucid-policy, lucid-models, lucid-workspace, lucid-skills | session ownership/steps/transfer, turns log/recovery, chat gate/stream, tool input/failure, ailoc logs |
| `lucid-relay-client` | 42 | 8832 | lucid-base, lucid-policy, lucid-skills | collab relay client, signaling, WebRTC session, controller store/routes, remote spokes |
| `lucid-features` | 53 | 11376 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-models, lucid-jobs, lucid-workspace, lucid-skills, lucid-session, lucid-relay-client | app glue that ties several crates together (ask_lucid, attention, agent run, fleet lanes, *_routes): port last |
| `lucid-cli` | 1 | 103 | lucid-base, lucid-features | the terminal program `lucid` (ADR-R012): which mode an argv is, help, `stats`, and the start of omp with its gate; a mode that is not ported yet runs `harness/launcher/lucid_acp.ts` on Bun |

The crate graph is acyclic. To get there, modules that import upward (for example `fleet_lanes.ts`, `sessions.ts`, `vault_env.ts`, every `*_routes.ts` that wires stores together) moved into `lucid-features`, which is ported last.

```mermaid
flowchart BT
  lucid_attach --> lucid_base
  lucid_settings --> lucid_base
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
  lucid_cli --> lucid_base
  lucid_cli --> lucid_features
```

## Port order

1. Wave 1, no crate deps: `lucid-base`.
2. Wave 2: `lucid-attach` (base only).
3. Wave 3: `lucid-policy`.
4. Wave 4, in parallel: `lucid-vault`, `lucid-models`, `lucid-workspace`, `lucid-media` (needs `creator_registry` in `lucid-policy`).
5. Wave 5: `lucid-jobs`, `lucid-skills`.
6. Wave 6: `lucid-session`, `lucid-relay-client`.
7. Wave 7: `lucid-features`.
8. The "Moves last" modules below that ADR-R010 does not keep.
9. The cutover, one route group at a time (ADR-R011, `plan.md`). The UI waves U2 to U4 come after it.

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
| `common_lock.ts` | 237 | 0 | 9 in common_lock.test.ts | - | scripts/common_lock_child |
| `crash_dumps.ts` | 126 | 0 | 31 in crash_dumps.test.ts, crash_dumps_installer.test.ts | - | dev, main |
| `engine_handoff.ts` | 121 | 0 | 40 in engine_handoff_line.test.ts, engine_public_port.test.ts | - | dev, settings_store |
| `engine_owners.ts` | 180 | 0 | 5 in engine_owners.test.ts | common_lock | chat_bg, dev, engine_handoff, incident_store, kb_pack, kgw_assets, personal (+12) |
| `exe_path.ts` | 118 | 0 | 8 in exe_path.test.ts | - | acp, addon_seam, browser_relay_host, compliance_report, dev, engine_pf_smoke, headroom, kg_device_unlock (+18) |
| `start_folder.ts` | 133 | 0 | 22 in start_folder.test.ts, start_folder_sites.test.ts | - | acp, acp_backend, agent_run, browser_relay_host, dev, main, omp_bin, runtime |
| `git_url.ts` | 115 | 0 | 8 in git_url.test.ts | - | cred_env, env_file, repo_identity, repo_probe, workspace |
| `health_watch.ts` | 400 | 0 | 55 in health_watch.test.ts | - | acp_backend, fleet_lanes, interject_store |
| `internal_routes.ts` | 69 | 0 | in engine_owners.test.ts | origin_guard, outside_chat | dev |
| `outside_chat.ts` | 95 | 0 | 4 in outside_chat.test.ts | - | acp_backend, dev, internal_routes |
| `outside_share.ts` | 127 | 0 | in outside_share.test.ts | - | dev, internal_routes |
| `owned_program.ts` | 122 | 0 | in engine_owners.test.ts | engine_owners, exe_path | dev |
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
| `mxc_runtime.ts` | 370 | 1 | 16 in mxc_runtime.test.ts | ../harness/runs/mxc_assets, ../harness/runs/sandbox_exec, ../harness/runs/sandbox_mxc, exe_path | acp_backend, dev, lane_holder |
| `renderer/image_data_url.ts` | 35 | 0 | none | - | ask_lucid_service, collab/pwa_view, dev, renderer/ask_image_card, renderer/capture_driver, renderer/chat_images, renderer/composer_attachments |
| `renderer/clone_token_host.ts` | 74 | 0 | in clone_token_host.test.ts, clone_token_host_http.test.ts | - | renderer/fleet_grid, renderer/fleet_orbit, workspace |

### lucid-settings

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `settings_path.ts` | 457 | 1 | 57 in settings_path.test.ts, settings_path_engine.test.ts | origin_guard | dev, settings_store |

### lucid-attach

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `attach_kinds.ts` | 155 | 0 | none | - | attachments, kgw_groom_job, managed_config |
| `fs_browse.ts` | 157 | 0 | 9 in fs_browse.test.ts | - | dev, scripts/demo_p_fs_1 |
| `preview_activity.ts` | 39 | 0 | 6 in preview_activity.test.ts | - | acp_backend, scripts/demo_p_preview_6a |
| `preview_inspect_relay.ts` | 65 | 0 | 6 in preview_inspect_relay.test.ts | - | dev, scripts/demo_p_preview_6b, scripts/demo_p_preview_6c |
| `chat_link.ts` | 78 | 5 | 5 in chat_link.test.ts | preview_file, preview_resolve | dev, renderer/bridge |
| `ooxml_text.ts` | 466 | 0 | 16 in ooxml_text.test.ts | - | attachments, kgw_groom_job |
| `preview_pick.ts` | 422 | 0 | 23 in preview_pick.test.ts | - | preview_bridge, renderer/preview_pick_ui |
| `image_edit.ts` | 474 | 0 | 29 in image_edit.test.ts | ../harness/creator/design/sniff | ask_lucid_images, dev |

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
| `egress_policy.ts` | 230 | 2 | 28 in egress_policy.test.ts | managed_config, network_whitelist | acp_backend, compliance_report, dev, plugins/install, scripts/demo_p_netwl_1 (+2) |
| `local_file_target.ts` | 22 | 0 | 3 in egress_policy.test.ts | - | acp_backend, browser_permission, fleet_lanes, preview_file, preview_resolve, scripts/demo_p_egress_2 |
| `policy_lock.ts` | 31 | 1 | none (lucid-policy `tests/policy_lock.rs`) | common_lock | egress_policy, exec_policy |
| `command_words.ts` | 355 | 0 | none (policy_cases_more.test.ts) | - | controller/remote_policy, exec_policy |
| `goal_dial.ts` | 37 | 0 | 3 in goal_dial.test.ts | - | acp_backend, exec_policy, renderer/app |
| `browser_permission.ts` | 51 | 3 | none (tool_approval.test.ts) | egress_policy, local_file_target, lockdown_route | acp_backend, fleet_lanes |
| `web_read_policy.ts` | 82 | 5 | 9 in web_read_policy.test.ts | ../harness/omp/web_targets, egress_policy, lockdown_route, managed_config, settings_store | dev, ../harness/omp/web_read_gate |
| `sandbox_grants.ts` | 378 | 2 | 22 in sandbox_grants.test.ts | exe_path, incident_store, managed_config, sandbox_control | acp_backend, dev |
| `creator_registry.ts` | 756 | 2 | 34 in creator_registry.test.ts | cui_policy | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, creator_drift, creator_mailbox, creator_monitor, creator_probe, cui_policy (+2) |
| `sandbox_status.ts` | 108 | 0 | 6 in sandbox_status.test.ts | ../harness/runs/sandbox_exec | acp_backend, dev, egress_audit, scripts/demo_p_sandbox_5 |
| `thinking_governance.ts` | 30 | 1 | 3 in thinking_governance.test.ts | acp_backend | acp_backend |
| `egress_audit.ts` | 53 | 3 | 6 in egress_audit.test.ts | ../harness/runs/egress_proxy, audit_export, sandbox_status | acp_backend, scripts/demo_p_sandbox_5 |
| `security_ack.ts` | 109 | 3 | 9 in security_ack.test.ts | audit_export | dev, scripts/demo_p_secack_1 |
| `explain_command.ts` | 94 | 4 | 1 in explain_command.test.ts | settings_store | dev |
| `regulated_policy.ts` | 77 | 4 | 8 in regulated_policy.test.ts | managed_config, settings_store | attention_routes |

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
| `engine_vault.ts` | 739 | 2 | 15 in engine_vault.test.ts | ../harness/crypto/fips_crypto, atomic_file, cred_vault | auth_status, compliance_report, env_file, env_name_policy, job_arm_key, scripts/demo_p_vault_keys_1, secret_intake, settings_store (+5) |
| `kg_device_unlock.ts` | 385 | 2 | 22 in kg_device_unlock.test.ts | ../harness/crypto/fips_crypto, ../harness/personal/crypto, ../harness/personal/protectors, exe_path, native_dialog | main, scripts/demo_p_kgbio_1, scripts/demo_p_kgpass_1 |
| `env_file.ts` | 169 | 3 | 13 in env_file.test.ts | engine_vault, git_url | vault_env_import |
| `vault_store.ts` | 282 | 4 | none | ../harness/crypto/fips_crypto, cred_engine_client, cred_vault, engine_vault, settings_store | dev, market_auth_store, secret_intake, vault_backup, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `env_name_policy.ts` | 66 | 5 | none | auth_status, engine_vault | child_env, dev, secret_intake, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `oauth_relogin.ts` | 128 | 5 | 10 in oauth_relogin.test.ts | account_policy, auth_status | dev |
| `vault_backup.ts` | 179 | 5 | 9 in vault_backup.test.ts | ../harness/crypto/fips_crypto, vault_store | vault_backup_routes |
| `market_auth_routes.ts` | 92 | 6 | 7 in market_auth_routes.test.ts | market_auth_store, market_token, origin_guard | dev |
| `market_auth_store.ts` | 106 | 5 | none | market_token, vault_store | market_auth_routes |

### lucid-models

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `acp_client_caps.ts` | 56 | 0 | 7 in acp_client_caps.test.ts | - | acp_backend, fleet_lanes |
| `engine_launch.ts` | 61 | 0 | 7 in engine_launch.test.ts | - | dev, engine_pf_smoke, main, scripts/demo_p_winboot_2 |
| `lane_review_model.ts` | 243 | 0 | 14 in lane_review_model.test.ts | - | lane_review |
| `local_providers.ts` | 469 | 0 | 56 in local_providers.test.ts, local_providers_runtime.test.ts | - | dev, local_providers_runtime, model_endpoints, scripts/demo_p_local_1, scripts/demo_p_local_5, scripts/demo_p_local_6, settings_store, vault_env |
| `market_config.ts` | 43 | 0 | 4 in market_config.test.ts | - | preload |
| `claude_releases.ts` | 95 | 0 | 9 in claude_releases.test.ts | - | model_pricing, renderer/app |
| `model_pricing.ts` | 127 | 1 | 23 in model_pricing.test.ts | claude_releases | scripts/demo_p_model_8 |
| `model_roles.ts` | 60 | 0 | 6 in model_roles.test.ts | - | acp_backend, scripts/demo_p_model_8 |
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
| `headroom.ts` | 103 | 4 | none | exe_path, settings_store | dev |
| `mcp_probe.ts` | 146 | 4 | 6 in mcp_probe.test.ts | settings_store | dev |
| `ratelimit_probe.ts` | 86 | 4 | 4 in ratelimit_probe.test.ts | settings_store, usage_meter | dev |
| `model_endpoints.ts` | 492 | 1 | 41 in model_endpoints.test.ts | local_providers, network_whitelist, renderer/local_presets | dev, renderer/bridge, renderer/local_providers_ui |

### lucid-jobs

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `cron.ts` | 150 | 0 | 10 in cron.test.ts | - | dev, os_schedule, scheduled_jobs |
| `goal_verdict.ts` | 27 | 0 | 10 in goal_verdict.test.ts | - | acp_backend |
| `loop_budget.ts` | 52 | 0 | 8 in loop_budget.test.ts | - | acp_backend |
| `loop_estimate.ts` | 71 | 0 | 7 in loop_estimate.test.ts | - | loop_report |
| `report_store.ts` | 87 | 1 | none | path_guard | dev |
| `loop_report.ts` | 369 | 3 | 26 in loop_report.test.ts | exec_policy, loop_estimate | acp_backend, loop_runlog, scripts/demo_p_goal_13 |
| `loop_runlog.ts` | 173 | 4 | 13 in loop_runlog.test.ts | loop_report | acp_backend, goal_memory, loop_preflight |
| `goal_memory.ts` | 237 | 5 | 13 in goal_memory.test.ts | loop_runlog, path_guard | acp_backend, dev, skill_studio |
| `loop_preflight.ts` | 265 | 5 | 21 in loop_preflight.test.ts | loop_runlog | acp_backend |
| `job_arm_key.ts` | 54 | 3 | none | engine_vault | dev |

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
| `git_sweep.ts` | 268 | 1 | 18 in git_sweep.test.ts | checkout_owners | checkout_registry |
| `write_claims.ts` | 135 | 1 | 9 in write_claims.test.ts | checkout_owners | acp_backend, dev, fleet_lanes |
| `repo_probe.ts` | 328 | 3 | none | audit_export, exe_path, git_url, repo_fs, repo_identity | acp_backend, dev, scripts/demo_p_repo_1 |
| `workspace.ts` | 203 | 4 | 30 in workspace.test.ts, workspace_setup.test.ts | ../harness/runs/sandbox_exec, git_url, settings_store | acp_backend, agent_folder, dev, repo_collect, secret_intake, session_transfer_routes, sessions, skill_studio (+5) |
| `report_copy.ts` | 211 | 5 | in report_copy.test.ts | atomic_file, host_git, incident_store, repo_fs, settings_store | dev, host_git, repo_collect |
| `agent_folder.ts` | 745 | 5 | 45 in agent_folder.test.ts | workspace | dev |
| `repo_collect.ts` | 279 | 5 | 10 in repo_collect.test.ts | ../harness/brief/repo_activity, ../harness/runs/sandbox_exec, audit_export, exe_path, settings_store, workspace | dev, scripts/demo_p_report_10, scripts/demo_p_report_9 |

### lucid-skills

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `guides_manifest.ts` | 36 | 0 | none | - | dev, scripts/demo_p_ux_jev_1 |
| `kgw_url_fetch.ts` | 298 | 0 | 20 in kgw_url_fetch.test.ts | - | dev, kgw_groom_job |
| `plugins/mcp.ts` | 31 | 0 | none | - | plugins/runtime, settings_store |
| `plugins/ports.ts` | 20 | 0 | none | - | admin_window, main, navigation_policy, plugins/runtime |
| `plugins/authenticode.ts` | 56 | 1 | none | exe_path | plugins/install |
| `plugins/fixtures.ts` | 69 | 0 | none | ../harness/kb/pack, ../harness/security/gate, ../tools/build_plugin | scripts/demo_p_plugins_2 |
| `plugins/installed.ts` | 104 | 0 | none | ../harness/plugins/package | dev, plugins/install, plugins/intent, plugins/ledger, plugins/restore, plugins/runtime, release_cleanup |
| `plugins/ledger.ts` | 201 | 1 | none | ../harness/kb/pack, ../harness/plugins/package, plugins/installed | plugins/install, plugins/restore |
| `plugins/write_lock.ts` | 35 | 0 | 2 in write_lock.test.ts | common_lock | plugins/install |
| `kgw_assets.ts` | 269 | 2 | 12 in kgw_assets.test.ts | atomic_file, attachments, path_guard | dev |
| `kb_sources.ts` | 87 | 5 | 5 in kb_sources.test.ts | ../harness/kb/batch_ingest, ../harness/personal/import_adapters, personal | dev, scripts/demo_p_kgpack_3 |
| `skill_publish.ts` | 207 | 6 | 11 in skill_publish.test.ts | managed_config, path_guard, skills_registry | dev |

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
| `creator_image.ts` | 563 | 0 | 26 in creator_image.test.ts | ../harness/creator/comfy_stream, ../harness/creator/imaging | creator_design, creator_drift, creator_hyperframes, creator_openfilm, creator_pipeline, dev, scripts/demo_creator_openfilm |
| `fake_comfy_server.ts` | 346 | 0 | none | ../harness/creator/imaging | - |
| `creator_blender.ts` | 253 | 1 | 24 in creator_blender.test.ts | ../harness/creator/blender_cli, creator_jobs | creator_hyperframes, creator_openfilm, dev, scripts/demo_creator_openfilm |
| `whisper_binary_stage.ts` | 94 | 1 | 5 in whisper_binary_stage.test.ts | ../harness/fs_dirs, ../harness/personal/unzip, exe_path, whisper_binaries | dev |
| `whistle_stage.ts` | 95 | 1 | 8 in whistle_stage.test.ts | ../harness/fs_dirs, whistle_assets | dev |
| `creator_hyperframes.ts` | 229 | 2 | 12 in creator_hyperframes.test.ts | creator_blender, creator_image, creator_jobs | creator_openfilm, creator_probe, dev |
| `creator_mixer.ts` | 449 | 2 | 34 in creator_mixer.test.ts | ../harness/brief/tts_backend, ../harness/creator/mix, ../harness/creator/timeline, creator_editor, creator_library | dev |
| `creator_dgx_avatar.ts` | 249 | 3 | none | creator_probe, creator_registry | creator_probe, dev |
| `creator_dgx_cad.ts` | 214 | 3 | none | creator_probe, creator_registry | creator_probe, dev |
| `creator_drift.ts` | 287 | 3 | 12 in creator_drift.test.ts | ../harness/creator/comfy_stream, creator_image, creator_registry | creator_probe, dev, scripts/demo_creator_drift |
| `creator_mailbox.ts` | 60 | 3 | 7 in creator_mailbox.test.ts | ../harness/creator/creator_endpoint, creator_registry | dev |
| `creator_probe.ts` | 442 | 4 | 44 in creator_probe.test.ts | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, creator_drift, creator_hyperframes, creator_openfilm, creator_registry | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, dev, scripts/demo_creator_drift |
| `creator_dgx_vision.ts` | 576 | 5 | 20 in creator_dgx_vision.test.ts | ../harness/creator/design/limits, ../harness/creator/design/sniff, ../harness/creator/design/svg_check, creator_probe, creator_registry | creator_design, creator_openfilm, creator_probe, dev |
| `creator_dev.ts` | 6 | 13 | none | dev | - |
| `creator_editor.ts` | 472 | 1 | 26 in creator_editor.test.ts | creator_library | creator_mixer, dev |
| `creator_design.ts` | 403 | 6 | 19 in creator_design.test.ts | creator_dgx_vision, creator_image | dev |
| `creator_openfilm.ts` | 555 | 6 | 23 in creator_openfilm.test.ts | creator_blender, creator_dgx_vision, creator_hyperframes, creator_image, creator_jobs | creator_probe, dev |

### lucid-session

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `ailoc_read.ts` | 82 | 0 | none | - | ailoc_capture, ailoc_log, scripts/demo_p_loc_4, scripts/demo_p_loc_5 |
| `ailoc_view.ts` | 19 | 0 | 3 in ailoc_view.test.ts | ../tools/memory_data | scripts/demo_p_loc_3 |
| `chat_bg.ts` | 50 | 0 | none | - | dev |
| `chat_gate.ts` | 34 | 0 | 5 in chat_gate.test.ts | - | acp_backend, scripts/demo_p_kg_ingest_3 |
| `chat_stream.ts` | 71 | 0 | 6 in chat_stream.test.ts | - | dev |
| `outside_turn.ts` | 89 | 0 | in engine_owners.test.ts | - | acp_backend |
| `preamble.ts` | 66 | 0 | 7 in preamble.test.ts | - | acp_backend, scripts/demo_p_design_1 |
| `provider_error.ts` | 55 | 0 | 4 in provider_error.test.ts | - | acp_backend, dev |
| `session_owner.ts` | 37 | 0 | 4 in session_owner.test.ts | - | dev, fleet_lanes |
| `session_steps.ts` | 221 | 0 | 14 in session_steps.test.ts | - | acp_backend, dev, scripts/demo_p_resume_1 |
| `subagent_activity.ts` | 204 | 0 | 14 in subagent_activity.test.ts | - | dev |
| `tool_code.ts` | 66 | 0 | none | - | acp_backend, fleet_lanes, scripts/demo_p_loc_5 |
| `tool_failure.ts` | 105 | 0 | 19 in tool_failure.test.ts | - | acp_backend, scripts/demo_p_toolfail_1, scripts/demo_p_toolfail_2 |
| `tool_input.ts` | 58 | 0 | 4 in tool_input.test.ts | - | acp_backend, fleet_lanes |
| `turn_pending.ts` | 92 | 0 | 7 in turn_pending.test.ts | - | acp_backend, fleet_lanes, scripts/demo_p_stall_2, turn_progress |
| `interject_store.ts` | 167 | 1 | 15 in interject_store.test.ts | health_watch | acp_backend, dev, scripts/demo_p_sess_search_1, sessions |
| `live_sessions.ts` | 68 | 3 | 2 in live_sessions.test.ts | engine_discovery | dev |
| `eval_metrics_log.ts` | 37 | 0 | 3 in eval_metrics_log.test.ts | ../harness/brief/evals, ../harness/memory/eval_metrics_ingest | dev |
| `ailoc_capture.ts` | 112 | 2 | 13 in ailoc_capture.test.ts | ../harness/runs/loc_count, ailoc_log, ailoc_read | acp_backend, scripts/demo_p_loc_5 |

### lucid-relay-client

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `browser_keys.ts` | 105 | 0 | 14 in browser_keys.test.ts | - | dev, main |
| `cli_forwarder.ts` | 54 | 0 | 4 in cli_forwarder.test.ts | - | main |
| `collab/device_stt_policy.ts` | 120 | 0 | 27 in device_stt_policy.test.ts | - | - |
| `collab/drive_file.ts` | 79 | 0 | 10 in drive_file.test.ts | - | - |
| `collab/drive_relay_codes.ts` | 158 | 0 | 19 in drive_relay_codes.test.ts | - | - |
| `collab/fleet_status.ts` | 136 | 0 | 11 in fleet_status.test.ts | - | attention, collab/pwa_view, dev, update_lanes |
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
| `collab/frames.ts` | 259 | 1 | none | collab/signaling, renderer/chat_events | collab/crypto, collab/fanout_host, collab/guest, collab/host, collab/manager, collab/prefer_p2p, collab/pwa_view, collab/relay_client (+6) |
| `collab/prefer_p2p.ts` | 83 | 2 | 5 in prefer_p2p.test.ts | collab/frames | collab/webrtc_coordinator |
| `collab/host.ts` | 475 | 3 | 20 in host.test.ts | collab/frames, collab/turn_journal, renderer/chat_events | collab/fanout_host, collab/manager, collab/webrtc_coordinator, collab/webrtc_session |
| `collab/pwa_view.ts` | 613 | 3 | 46 in pwa_view.test.ts | collab/fleet_status, collab/frames, collab/guest, process_view, renderer/answer_chips, renderer/chat_events, renderer/image_data_url, renderer/lane_transcript | collab/pwa_history, scripts/demo_p_remote_13 |
| `collab/relay_client.ts` | 659 | 3 | 24 in relay_client.test.ts, relay_client_auth.test.ts | collab/crypto, collab/frames | collab/remote_entitlement, collab/webrtc_coordinator, collab/webrtc_session, dev |
| `collab/webrtc_transport.ts` | 199 | 3 | none | collab/crypto, collab/frames, collab/signaling | collab/webrtc_coordinator, collab/webrtc_session |
| `collab/fanout_host.ts` | 113 | 4 | 5 in fanout_host.test.ts | collab/frames, collab/host, collab/signaling | collab/webrtc_coordinator |
| `collab/manager.ts` | 213 | 4 | 7 in manager.test.ts | collab/crypto, collab/frames, collab/host, collab/link, renderer/chat_events | dev |
| `collab/pwa_history.ts` | 120 | 4 | 7 in pwa_history.test.ts | collab/pwa_view | - |
| `collab/remote_entitlement.ts` | 128 | 4 | 21 in remote_entitlement.test.ts | collab/relay_client | - |
| `collab/webrtc_coordinator.ts` | 109 | 5 | none | collab/fanout_host, collab/frames, collab/guest, collab/host, collab/prefer_p2p, collab/relay_client, collab/signaling, collab/webrtc_transport | collab/webrtc_session |
| `collab/webrtc_session.ts` | 235 | 6 | none | collab/crypto, collab/guest, collab/host, collab/relay_client, collab/signaling, collab/webrtc_coordinator, collab/webrtc_transport, renderer/collab_p2p | - |
| `renderer/linediff.ts` | 68 | 0 | 9 in linediff.test.ts | - | renderer/answer_chips, renderer/app, renderer/lane_transcript |
| `renderer/answer_chips.ts` | 157 | 1 | 10 in answer_chips.test.ts | renderer/linediff | collab/pwa_view, collab/turn_journal, fleet_lanes, renderer/app, renderer/lane_transcript, renderer/lane_view, renderer/tool_describe, renderer/tool_fold (+1) |
| `renderer/tool_describe.ts` | 76 | 2 | 4 in tool_describe.test.ts | renderer/answer_chips | renderer/app, renderer/lane_transcript |
| `renderer/lane_transcript.ts` | 270 | 3 | 30 in lane_transcript.test.ts | renderer/answer_chips, renderer/linediff, renderer/tool_describe | collab/pwa_view, renderer/fleet_grid, renderer/lane_view, renderer/viz_view |
| `renderer/chat_events.ts` | 105 | 4 | none | process_view, result_window, secret_intake_view, turn_progress, turn_recovery, write_claims | collab/frames, collab/guest, collab/host, collab/lane_event_adapter, collab/manager, collab/pwa_view, collab/turn_journal, renderer/app (+5) |
| `collab/guest.ts` | 434 | 5 | 17 in guest.test.ts | collab/frames, renderer/chat_events | collab/pwa_view, collab/webrtc_coordinator, collab/webrtc_session, dev, renderer/collab_p2p |
| `collab/turn_journal.ts` | 283 | 5 | 12 in turn_journal.test.ts | collab/frames, renderer/answer_chips, renderer/chat_events | collab/host, fleet_lanes |
| `renderer/collab_p2p.ts` | 208 | 6 | none | collab/crypto, collab/frames, collab/guest, collab/link, collab/relay_client, collab/webrtc_coordinator, renderer/chat_events | collab/webrtc_session, renderer/app |
| `controller/openapi.ts` | 390 | 2 | 7 in openapi.test.ts | build_flavor, controller/remote_policy, controller/store, fleet_lanes, managed_config, version | controller/routes |

### lucid-features

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `frame_tickets.ts` | 63 | 0 | 5 in frame_tickets.test.ts | - | dev |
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
| `job_report.ts` | 350 | 3 | in job_report.test.ts | ask_lucid_screen, scheduled_jobs | dev, job_scheduler |
| `call_pulse_proc.ts` | 45 | 3 | none | call_pulse, leftover_reaper | acp_backend, fleet_lanes |
| `lean_start.ts` | 253 | 3 | 36 in lean_start.test.ts | leftover_reaper | acp_backend, dev |
| `preview_resolve.ts` | 257 | 3 | 52 in preview_resolve.test.ts | egress_policy | acp_backend, dev, preview_file, preview_inline, scripts/demo_p_preview_1, scripts/demo_p_preview_2, scripts/demo_p_preview_3, scripts/demo_p_preview_3a (+3) |
| `turn_progress.ts` | 426 | 3 | 25 in turn_progress.test.ts | call_pulse, turn_pending | acp_backend, eta_backtest, fleet_lanes |
| `eta_backtest.ts` | 85 | 4 | 3 in eta_backtest.test.ts | turn_progress | - |
| `preview_file.ts` | 154 | 4 | 23 in preview_file.test.ts | egress_policy, preview_resolve | dev, preview_electron, scripts/demo_p_preview_4, scripts/demo_p_ux_jev_1 |
| `preview_inline.ts` | 455 | 4 | 50 in preview_inline.test.ts | preview_resolve | dev, scripts/demo_p_preview_4c |
| `ask_lucid_features.ts` | 116 | 0 | 24 in ask_lucid_features.test.ts | - | ask_lucid, ask_lucid_service, renderer/app |
| `browser_snapshot.ts` | 276 | 0 | 12 in browser_snapshot.test.ts | - | browser_control, dev, main |
| `console_host.ts` | 154 | 0 | 7 in console_host.test.ts | - | dev |
| `attention.ts` | 173 | 1 | 36 in attention.test.ts, attention_center.test.ts, attention_notifier.test.ts | collab/fleet_status, renderer/ui_pref_keys | attention_center, attention_notifier, attention_routes, dev, renderer/attention_bell |
| `browser_control.ts` | 190 | 1 | 12 in browser_control.test.ts | browser_snapshot | dev |
| `ask_lucid_images.ts` | 103 | 1 | 22 in ask_lucid_images.test.ts | image_edit | dev, main |
| `compliance_report.ts` | 459 | 3 | 22 in compliance_report.test.ts | ../harness/crypto/fips_crypto, audit_export, egress_policy, engine_vault, exe_path, managed_config, network_whitelist, version | compliance_routes |
| `os_schedule.ts` | 409 | 3 | 27 in os_schedule.test.ts, os_schedule.win32.test.ts | ../harness/maintainer/os_schedule, cron, scheduled_jobs | dev, job_os_task, job_wake |
| `compliance_routes.ts` | 20 | 4 | none | compliance_report | dev |
| `job_os_task.ts` | 150 | 4 | 11 in job_os_task.test.ts | os_schedule, scheduled_jobs | dev |
| `vault_env.ts` | 157 | 4 | 30 in vault_env_import.test.ts | cred_env, engine_vault, local_providers, local_providers_runtime, meetings_hub, settings_store | acp_backend, dev, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `attention_routes.ts` | 84 | 5 | none | attention, attention_center, origin_guard, regulated_policy | dev |
| `collab/lane_event_adapter.ts` | 98 | 5 | 10 in lane_event_adapter.test.ts | fleet_lanes, renderer/chat_events | dev |
| `controller/lane_store.ts` | 118 | 5 | none | fleet_lanes | controller/routes, dev |
| `job_scheduler.ts` | 254 | 5 | none | job_wake, scheduled_jobs | dev |
| `update_lanes.ts` | 157 | 5 | 14 in update_lanes.test.ts | collab/fleet_status, fleet_lanes | dev, main, update_loop, updater |
| `child_env.ts` | 44 | 6 | none | env_name_policy, settings_store | host_git |
| `release_cleanup.ts` | 153 | 6 | 8 in release_cleanup.test.ts | plugins/install, plugins/installed | dev, plugins/intent, plugins/runtime |
| `timeline.ts` | 221 | 6 | 12 in timeline.test.ts | fleet_lanes, sessions | dev |
| `vault_backup_routes.ts` | 97 | 6 | none | env_name_policy, origin_guard, vault_backup, vault_env, vault_store | dev |
| `vault_destinations.ts` | 614 | 6 | 16 in vault_destinations.test.ts | addon_seam, engine_vault, env_name_policy, secret_fallback, settings_store, vault_env, vault_store | dev, vault_dest_routes, vault_lifecycle |
| `vault_env_import.ts` | 602 | 6 | 30 in vault_env_import.test.ts | ../harness/crypto/fips_crypto, ../harness/runs/sandbox_exec, atomic_file, engine_vault, env_file, env_name_policy, settings_store, synced_path, vault_env, vault_store | acp_backend, dev, vault_env_routes, vault_lifecycle |
| `host_git.ts` | 201 | 7 | 6 in host_git.test.ts | ../harness/runs/sandbox_exec, child_env, git_broker | acp_backend, checkout_registry, git_ai, lane_review, lane_worktree |
| `plugins/intent.ts` | 145 | 7 | 15 in intent.test.ts | plugins/installed, release_cleanup, version | plugins/runtime |
| `vault_dest_routes.ts` | 100 | 7 | none | addon_seam, origin_guard, vault_destinations | vault_routes |
| `vault_env_routes.ts` | 60 | 7 | none | origin_guard, vault_env_import, vault_routes, workspace | vault_routes |
| `vault_lifecycle.ts` | 44 | 7 | none | cred_engine_client, secret_fallback, vault_destinations, vault_env_import | dev, vault_routes |
| `checkout_registry.ts` | 236 | 8 | 10 in checkout_registry.test.ts | checkout_owners, git_sweep, host_git | dev |
| `lane_worktree.ts` | 176 | 8 | 9 in lane_worktree.test.ts | git_broker, host_git | controller/routes, dev |
| `plugins/runtime.ts` | 516 | 8 | 17 in runtime.test.ts | ../harness/plugins/package, exe_path, plugins/install, plugins/installed, plugins/intent, plugins/mcp, plugins/ports, port_guard, release_cleanup, security_log, version | dev, plugins/restore |
| `vault_routes.ts` | 269 | 8 | none | ../harness/crypto/fips_crypto, cred_engine_client, cred_vault, engine_vault, env_name_policy, origin_guard, vault_dest_routes, vault_env, vault_env_routes, vault_lifecycle, vault_store | dev, secret_intake, vault_env_routes |
| `secret_intake.ts` | 397 | 9 | 32 in secret_intake.test.ts | ../harness/agent/secret_guard, atomic_file, audit_export, engine_vault, env_name_policy, secret_fallback, secret_intake_view, vault_routes, vault_store, workspace | secret_routes |
| `secret_routes.ts` | 201 | 10 | none | addon_seam, origin_guard, secret_fallback, secret_intake, secret_intake_view | acp_backend, dev |
| `job_wake.ts` | 160 | 4 | 17 in job_wake.test.ts | os_schedule, scheduled_jobs | dev, job_scheduler |

### lucid-cli

The binary `lucid` (`native/crates/lucid-cli`, ADR-R012). Most of `harness/launcher/` is in the "Moves last" list below, so it has no row here; what the crate holds of each source is in its `PORTING.md`.

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `harness/launcher/herd_cli.ts` | 103 | 2 | 6 in herd_cli.test.ts | exe_path, omp_bin, plugins/installed, start_folder | ../harness/launcher/job_cli, ../harness/launcher/lucid_acp |

## Kept in TypeScript (ADR-R010)

These are not ported. A crate row, a folder row or a "Moves last" row for one of them records where it would belong
and is not a port target. What is already merged in Rust stays. The routes the kept pages call are in
[`kept-areas.md`](kept-areas.md).

- Hooks and tools inside omp: `harness/omp/`, `harness/hooks/`, `harness/tools/`. The scanner and the gate decision
  move to Rust.
- The terminal hub and what only Bun can host: `harness/launcher/hub_*.ts`, and the subcommands `browser-relay
  native-host`, `agent-firewall`, `kb` and `herd`, which the Rust `lucid` passes on to `lucid_acp.ts` (ADR-R012).
  The rest of `harness/launcher/` is ported to `lucid-cli`.
- Test and maintainer code, and the 43 engine sources the port plan counts as not needed.
- Sources that serve only the kept pages (Agent Worlds, Knowledge World, visualizations, games, trainer, Creator
  Studio, guides), for example `kgw_*`, `creator_*` (not `creator_monitor.ts` or `creator_preamble.ts`),
  `harness/creator/`, `trainer_session.ts`, `harness/trainer/`, `arcade_games.ts`, `intel_news.ts`,
  `trivia_seed.ts` and `guides_manifest.ts`. A source another view also uses is still ported.
- What only the old window needs when the Rust app opens it: `frame_tickets.ts` and `renderer/companion.ts`.

## Harness folders

The crate each `harness/` folder goes to, for the files that are not in the "Moves last" list below. A new folder needs
a row here, or `bun tools/parity_owners.ts` fails. These are targets: a row does not mean the crate holds the port.

| Folder | Crate |
|---|---|
| `harness/agent/` | `lucid-features` |
| `harness/bench/` | `lucid-features` |
| `harness/brief/` | `lucid-features` |
| `harness/commands/` | `lucid-skills` |
| `harness/contracts.ts` | `lucid-base` |
| `harness/creator/` | `lucid-media` |
| `harness/crypto/` | `lucid-vault` |
| `harness/dashboards/` | `lucid-features` |
| `harness/fs_dirs.ts` | `lucid-base` |
| `harness/judgment/` | `lucid-features` |
| `harness/kb/` | `lucid-skills` |
| `harness/knowledge/` | `lucid-skills` |
| `harness/launcher/` | `lucid-cli` |
| `harness/maintainer/` | `lucid-jobs` |
| `harness/market/` | `lucid-skills` |
| `harness/mcp/` | `lucid-features` |
| `harness/memory/` | `lucid-session` |
| `harness/metrics/` | `lucid-session` |
| `harness/migrations_dir.ts` | `lucid-base` |
| `harness/personal/` | `lucid-vault` |
| `harness/plugins/` | `lucid-skills` |
| `harness/runs/` | `lucid-policy` |
| `harness/security/` | `lucid-policy` |
| `harness/trainer/` | `lucid-features` |
| `harness/voice/` | `lucid-media` |

<!-- engine-boundary:start (generated by bun tools/parity_engine_boundary.ts --write) -->
## Moves last: depends on omp, the gate or prompt assembly

ADR-R001 amendment 3. The `desktop/` modules and `harness/` source files listed here depend on omp, the gate or prompt assembly and move to Rust last, unless ADR-R010 keeps them in TypeScript ([Kept in TypeScript](#kept-in-typescript-adr-r010)); every other one has a crate. "Moves last, reason" names the first omp import or boundary harness file found on the source's value-import path, or the router or gate-decision reason (the gate decision rows are kept by review in `GATE_DECIDERS`).

Harness files that the other desktop modules import (the allowlist; none reaches omp, a hook, a tool, the gate, the scanner client, prompt assembly or the event log): `harness/agent/handoff.ts`, `harness/agent/secret_guard.ts`, `harness/agent/spec.ts`, `harness/brief/change_graph.ts`, `harness/brief/repo_activity.ts`, `harness/brief/tts_backend.ts`, `harness/commands/handoff.ts`, `harness/commands/spec.ts`, `harness/contracts.ts`, `harness/creator/blender_cli.ts`, `harness/creator/comfy_stream.ts`, `harness/creator/creator_endpoint.ts`, `harness/creator/design/agent_view.ts`, `harness/creator/design/anim.ts`, `harness/creator/design/color.ts`, `harness/creator/design/doc.ts`, `harness/creator/design/limits.ts`, `harness/creator/design/path.ts`, `harness/creator/design/sniff.ts`, `harness/creator/design/svg_check.ts`, `harness/creator/design/types.ts`, `harness/creator/design/util.ts`, `harness/creator/imaging.ts`, `harness/creator/imaging_core.ts`, `harness/creator/meme_layout.ts`, `harness/creator/mix.ts`, `harness/creator/timeline.ts`, `harness/crypto/fips_crypto.ts`, `harness/fs_dirs.ts`, `harness/kb/pack.ts`, `harness/maintainer/os_schedule.ts`, `harness/memory/eval_metrics_ingest.ts`, `harness/personal/crypto.ts`, `harness/personal/import_adapters.ts`, `harness/personal/lock.ts`, `harness/personal/protectors.ts`, `harness/personal/unzip.ts`, `harness/plugins/package.ts`, `harness/runs/egress_proxy.ts`, `harness/runs/loc_count.ts`, `harness/runs/mxc_assets.ts`, `harness/runs/sandbox_exec.ts`, `harness/runs/sandbox_mxc.ts`, `harness/voice/resample.ts`, `harness/voice/whistle.ts`.

| Module | Moves last, reason |
|---|---|
| `acp_backend.ts` | harness/prompt/assembler.ts |
| `acp.ts` | harness/omp/loaded_marks.ts |
| `agent_buddy_service.ts` | harness/prompt/untrusted.ts |
| `agent_run.ts` | harness/omp/call_gate.ts |
| `agent_talk_service.ts` | harness/prompt/untrusted.ts |
| `ailoc_log.ts` | @oh-my-pi |
| `ask_lucid_service.ts` | gate decision: withholds a block the injected scan blocked |
| `ask_lucid_shot.ts` | gate decision: sends a picture only when its text passed the scan |
| `ask_lucid.ts` | harness/prompt/untrusted.ts |
| `asksage.ts` | harness/security/scanner_client.ts |
| `attachments.ts` | harness/prompt/untrusted.ts |
| `audit_export.ts` | @oh-my-pi |
| `auth_status.ts` | @oh-my-pi |
| `automations.ts` | gate decision: suspends a scheduled agent whose trust label is not trusted |
| `bash_rules.ts` | @oh-my-pi |
| `checkout_owners.ts` | harness/prompt/assembler.ts |
| `cli_attach.ts` | harness/omp/engine_channel.ts |
| `collab/collab_audit.ts` | @oh-my-pi |
| `collab/crypto.ts` | @oh-my-pi |
| `collab/link.ts` | @oh-my-pi |
| `controller/remote_policy.ts` | harness/prompt/untrusted.ts |
| `controller/routes.ts` | @oh-my-pi |
| `creator_pipeline.ts` | harness/prompt/untrusted.ts |
| `dev.ts` | HTTP router |
| `editor.ts` | harness/security/scanner_client.ts |
| `exec_policy.ts` | harness/omp/web_targets.ts |
| `fleet_lanes.ts` | harness/omp/engine_channel.ts |
| `git_ai.ts` | harness/prompt/untrusted.ts |
| `harness/agent/import_gate.ts` | harness/security/gate.ts |
| `harness/bench/benchmark.ts` | @oh-my-pi |
| `harness/bench/devset/runner.ts` | @oh-my-pi |
| `harness/browser_policy.ts` | harness/prompt/untrusted.ts |
| `harness/dashboards/materialize.ts` | @oh-my-pi |
| `harness/export/safe_export.ts` | @oh-my-pi |
| `harness/export/vault_export.ts` | @oh-my-pi |
| `harness/hooks/quarantine_hook.ts` | harness/hooks/quarantine_hook.ts |
| `harness/kb/batch_ingest.ts` | harness/security/gate.ts |
| `harness/kb/compiler.ts` | harness/prompt/untrusted.ts |
| `harness/kb/ingest.ts` | harness/security/gate.ts |
| `harness/kb/registry.ts` | @oh-my-pi |
| `harness/kb/retrieve.ts` | harness/prompt/untrusted.ts |
| `harness/kb/store.ts` | @oh-my-pi |
| `harness/kb/sync.ts` | @oh-my-pi |
| `harness/knowledge/ingest.ts` | harness/prompt/untrusted.ts |
| `harness/knowledge/pdf.ts` | harness/prompt/untrusted.ts |
| `harness/knowledge/store.ts` | @oh-my-pi |
| `harness/launcher/hub_agents_panel.ts` | @oh-my-pi |
| `harness/launcher/hub_palette.ts` | @oh-my-pi |
| `harness/launcher/hub_tui.ts` | @oh-my-pi |
| `harness/launcher/job_cli.ts` | @oh-my-pi |
| `harness/launcher/lucid_acp.ts` | @oh-my-pi |
| `harness/launcher/omp_start.ts` | harness/omp/protection_refusal.ts |
| `harness/launcher/tui_attach.ts` | @oh-my-pi |
| `harness/mcp/agent_firewall.ts` | harness/prompt/assembler.ts |
| `harness/mcp/testing/fake_acp_agent.ts` | harness/omp/engine_channel.ts |
| `harness/mcp/testing/fake_acp_steps.ts` | harness/omp/loaded_marks.ts |
| `harness/mcp/testing/fake_session_omp.ts` | harness/omp/open_work_extension.ts |
| `harness/mcp/testing/fake_started.ts` | harness/omp/loaded_marks.ts |
| `harness/memory/compaction.ts` | @oh-my-pi |
| `harness/memory/db.ts` | harness/memory/db.ts |
| `harness/memory/ingest.ts` | @oh-my-pi |
| `harness/memory/memory.ts` | @oh-my-pi |
| `harness/memory/promotion_gate.ts` | @oh-my-pi |
| `harness/memory/recall.ts` | @oh-my-pi |
| `harness/memory/resume.ts` | @oh-my-pi |
| `harness/memory/turns.ts` | @oh-my-pi |
| `harness/omp/agent_builder_extension.ts` | harness/omp/agent_builder_extension.ts |
| `harness/omp/agent_tools_extension.ts` | harness/omp/agent_tools_extension.ts |
| `harness/omp/artifact_reentry.ts` | harness/omp/artifact_reentry.ts |
| `harness/omp/artifact_tools_extension.ts` | harness/omp/artifact_tools_extension.ts |
| `harness/omp/asksage_extension.ts` | harness/omp/asksage_extension.ts |
| `harness/omp/asksage_stream.ts` | harness/omp/asksage_stream.ts |
| `harness/omp/azure_entra_extension.ts` | harness/omp/azure_entra_extension.ts |
| `harness/omp/azure_entra.ts` | harness/omp/azure_entra.ts |
| `harness/omp/browser_extension.ts` | harness/omp/browser_extension.ts |
| `harness/omp/call_gate.ts` | harness/omp/call_gate.ts |
| `harness/omp/checkin_extension.ts` | harness/omp/checkin_extension.ts |
| `harness/omp/codegraph_extension.ts` | harness/omp/codegraph_extension.ts |
| `harness/omp/commit_gate_extension.ts` | harness/omp/commit_gate_extension.ts |
| `harness/omp/convenience_extensions.ts` | harness/omp/convenience_extensions.ts |
| `harness/omp/design_extension.ts` | harness/omp/design_extension.ts |
| `harness/omp/dotenv_read.ts` | harness/omp/dotenv_read.ts |
| `harness/omp/drift_extension.ts` | harness/omp/drift_extension.ts |
| `harness/omp/engine_answer.ts` | harness/omp/engine_answer.ts |
| `harness/omp/engine_channel.ts` | harness/omp/engine_channel.ts |
| `harness/omp/engine_endpoint.ts` | harness/omp/engine_endpoint.ts |
| `harness/omp/fleet_extension.ts` | harness/omp/fleet_extension.ts |
| `harness/omp/gate_probe/cases.ts` | harness/omp/gate_probe/cases.ts |
| `harness/omp/gate_probe/ext/gate_off.ts` | harness/omp/gate_probe/ext/gate_off.ts |
| `harness/omp/gate_probe/ext/late_tool.ts` | harness/omp/gate_probe/ext/late_tool.ts |
| `harness/omp/gate_probe/fake_model.ts` | harness/omp/gate_probe/fake_model.ts |
| `harness/omp/gate_probe/mcp_server.ts` | harness/omp/gate_probe/mcp_server.ts |
| `harness/omp/gate_probe/run.ts` | harness/omp/gate_probe/run.ts |
| `harness/omp/img2threejs_extension.ts` | harness/omp/img2threejs_extension.ts |
| `harness/omp/interject_extension.ts` | harness/omp/interject_extension.ts |
| `harness/omp/judgment_extension.ts` | harness/omp/judgment_extension.ts |
| `harness/omp/knowledge_extension.ts` | harness/omp/knowledge_extension.ts |
| `harness/omp/loaded_marks.ts` | harness/omp/loaded_marks.ts |
| `harness/omp/lucid_theme_extension.ts` | harness/omp/lucid_theme_extension.ts |
| `harness/omp/lucid_welcome_extension.ts` | harness/omp/lucid_welcome_extension.ts |
| `harness/omp/lucid_welcome.ts` | harness/omp/lucid_welcome.ts |
| `harness/omp/managed_models.ts` | harness/omp/managed_models.ts |
| `harness/omp/mcp_result_gate.ts` | harness/omp/mcp_result_gate.ts |
| `harness/omp/native_session.ts` | harness/omp/native_session.ts |
| `harness/omp/open_work_extension.ts` | harness/omp/open_work_extension.ts |
| `harness/omp/openfilm_extension.ts` | harness/omp/openfilm_extension.ts |
| `harness/omp/own_settings.ts` | harness/omp/own_settings.ts |
| `harness/omp/preview_extension.ts` | harness/omp/preview_extension.ts |
| `harness/omp/protection_refusal.ts` | harness/omp/protection_refusal.ts |
| `harness/omp/refuse_tools_extension.ts` | harness/omp/refuse_tools_extension.ts |
| `harness/omp/sandbox_grant_extension.ts` | harness/omp/sandbox_grant_extension.ts |
| `harness/omp/secret_intake_extension.ts` | harness/omp/secret_intake_extension.ts |
| `harness/omp/security_extension.ts` | harness/omp/security_extension.ts |
| `harness/omp/session_guard_extension.ts` | harness/omp/session_guard_extension.ts |
| `harness/omp/shared_scanner.ts` | harness/omp/shared_scanner.ts |
| `harness/omp/slash_command_extension.ts` | harness/omp/slash_command_extension.ts |
| `harness/omp/start_preload.ts` | harness/omp/start_preload.ts |
| `harness/omp/stderr_notice.ts` | harness/omp/stderr_notice.ts |
| `harness/omp/stream_beat_extension.ts` | harness/omp/stream_beat_extension.ts |
| `harness/omp/token_speed_extension.ts` | harness/omp/token_speed_extension.ts |
| `harness/omp/tool_meta_extension.ts` | harness/omp/tool_meta_extension.ts |
| `harness/omp/usage_capture_extension.ts` | harness/omp/usage_capture_extension.ts |
| `harness/omp/vault_redact_extension.ts` | harness/omp/vault_redact_extension.ts |
| `harness/omp/web_hops.ts` | harness/omp/web_hops.ts |
| `harness/omp/web_read_gate.ts` | harness/omp/web_read_gate.ts |
| `harness/omp/web_targets.ts` | harness/omp/web_targets.ts |
| `harness/personal/agent_kg.ts` | @oh-my-pi |
| `harness/personal/distiller.ts` | harness/security/gate.ts |
| `harness/personal/importer.ts` | harness/security/scanner_client.ts |
| `harness/personal/recall.ts` | @oh-my-pi |
| `harness/personal/store.ts` | @oh-my-pi |
| `harness/prompt/assembler.ts` | harness/prompt/assembler.ts |
| `harness/prompt/prompt_audit.ts` | harness/prompt/prompt_audit.ts |
| `harness/prompt/untrusted.ts` | harness/prompt/untrusted.ts |
| `harness/runs/lineage.ts` | @oh-my-pi |
| `harness/runs/loc_ledger.ts` | @oh-my-pi |
| `harness/runs/profiles.ts` | gate decision: suspicious or quarantined content forces a safer sandbox profile |
| `harness/runs/remote_gate.ts` | @oh-my-pi |
| `harness/runs/replay.ts` | @oh-my-pi |
| `harness/runs/security_review.ts` | @oh-my-pi |
| `harness/runs/task_gate.ts` | @oh-my-pi |
| `harness/security/approvals.ts` | @oh-my-pi |
| `harness/security/gate.ts` | harness/security/gate.ts |
| `harness/security/large_scan.ts` | harness/security/gate.ts |
| `harness/security/scanner_beside.ts` | harness/omp/stderr_notice.ts |
| `harness/security/scanner_client.ts` | harness/security/scanner_client.ts |
| `harness/security/spill_provenance.ts` | gate decision: the trust label of a spilled tool result follows it when read back |
| `harness/security/trust_propagation.ts` | gate decision: a derived fact takes the most severe trust label of its sources |
| `harness/telemetry/events.ts` | harness/telemetry/events.ts |
| `harness/telemetry/ingest_jsonl.ts` | harness/telemetry/ingest_jsonl.ts |
| `harness/telemetry/queries.ts` | harness/telemetry/queries.ts |
| `harness/testing/echo.ts` | @oh-my-pi |
| `harness/tools/artifact_primitives.ts` | harness/tools/artifact_primitives.ts |
| `harness/tools/result_adapter.ts` | harness/tools/result_adapter.ts |
| `harness/trainer/distiller.ts` | harness/prompt/untrusted.ts |
| `harness/trainer/store.ts` | @oh-my-pi |
| `harness/trainer/teachback.ts` | @oh-my-pi |
| `harness/verification/engine.ts` | gate decision: a run with unreviewed suspicious content cannot complete |
| `import_job.ts` | @oh-my-pi |
| `intel_news.ts` | harness/security/gate.ts |
| `kb_ingest_job.ts` | @oh-my-pi |
| `kb_pack.ts` | harness/security/gate.ts |
| `kb_store.ts` | @oh-my-pi |
| `kgw_draft.ts` | harness/prompt/untrusted.ts |
| `kgw_groom_job.ts` | @oh-my-pi |
| `kgw_groom.ts` | harness/prompt/untrusted.ts |
| `lane_channel.ts` | harness/omp/engine_channel.ts |
| `lane_holder.ts` | harness/omp/engine_channel.ts |
| `lane_review.ts` | harness/prompt/untrusted.ts |
| `latency_log.ts` | @oh-my-pi |
| `master_extensions.ts` | harness/prompt/assembler.ts |
| `personal_door.ts` | harness/omp/engine_channel.ts |
| `personal.ts` | @oh-my-pi |
| `plugins/install.ts` | harness/security/gate.ts |
| `plugins/restore.ts` | gate decision: quarantines bytes the install gate refused |
| `remote_spokes.ts` | harness/prompt/assembler.ts |
| `security_log.ts` | @oh-my-pi |
| `session_start.ts` | harness/omp/loaded_marks.ts |
| `session_transfer_routes.ts` | harness/security/gate.ts |
| `session_transfer.ts` | gate decision: imports or refuses a session on a GateDecision |
| `sessions.ts` | harness/prompt/assembler.ts |
| `settings_store.ts` | @oh-my-pi |
| `shopping_skills.ts` | @oh-my-pi |
| `skill_studio.ts` | harness/prompt/untrusted.ts |
| `skills_data.ts` | harness/security/gate.ts |
| `skills_gov.ts` | gate decision: a trust label decides whether a skill can be enabled |
| `skills_import.ts` | harness/security/scanner_client.ts |
| `skills_log.ts` | @oh-my-pi |
| `skills_registry.ts` | harness/security/gate.ts |
| `skills_scan_log.ts` | gate decision: stores scan verdicts as trust labels |
| `tool_approval.ts` | harness/omp/web_targets.ts |
| `trainer_session.ts` | @oh-my-pi |
| `trivia_seed.ts` | harness/security/gate.ts |
| `turn_recovery.ts` | @oh-my-pi |
| `turns_log.ts` | @oh-my-pi |
| `user_commands.ts` | harness/security/scanner_client.ts |
| `viz_artifact_gate.ts` | gate decision: serves or blocks an artifact on the scan verdict |
<!-- engine-boundary:end -->

## UI modules (not mapped here)

These import `electron` or use the DOM in code; `plan.md` gives each to a unit:

- `attention_notifier.ts`: plan.md OS integration
- `collab/ask_press.ts`: plan.md One press, one answer
- `main.ts`: plan.md Engine supervision and OS integration (split by handler)
- `navigation_policy.ts`: plan.md Web content (`lucid-webview`, ADR-R002 item 4)
- `preload.ts`: plan.md OS integration
- `preview_bridge.ts`: plan.md Web content
- `preview_electron.ts`: plan.md Web content
- `runtime.ts`: plan.md Engine supervision
- `splash.ts`: plan.md Engine supervision
- `updater.ts`: plan.md Updater

Main-process helpers with no Electron import that only the main process uses also go with those units: `engine_boot.ts`, `gpu_watchdog.ts`, `renderer_watchdog.ts` (Engine supervision) and `preview_capture.ts` (Web content).
