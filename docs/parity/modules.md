# Non-UI module map: desktop/ to Rust crates

Generated from `staging/rust-integration` @ 83896e85 by a static import scan of `desktop/**/*.ts` (renderer/ and build/ excluded). Line counts are physical lines. "Tests" counts `test(`/`it(` calls in `<module>*.test.ts`.

- 502 TypeScript source modules scanned; 59 touch Electron or the DOM (UI, owned by LaRustLead), 146 are build/dev scripts (not ported), 297 are non-UI core modules mapped below.
- A module counts as UI when it imports `electron` or touches `BrowserWindow`, `ipcMain`, `document.` or `window.`. Several of those (for example `main.ts`, settings handling inside it) hold logic worth extracting later; they are listed at the end.

## Proposed crates

| Crate | Modules | Lines | Depends on | Scope |
|---|---|---|---|---|
| `lucid-base` | 21 | 3756 | none | leaf helpers: atomic file writes, path guards, exe lookup, version/build flavor, process view, run ledger, addon seam |
| `lucid-attach` | 7 | 1432 | lucid-base | attachment kinds, attachment store, preview resolution, fs browse |
| `lucid-policy` | 21 | 4428 | lucid-base, lucid-attach | account, egress, exec, CUI, regulated, sandbox and network policy, security log, audit export, incidents |
| `lucid-vault` | 20 | 4233 | lucid-base, lucid-policy | credential and secret vault, auth status, OAuth relogin, env files, vault backup/destinations |
| `lucid-models` | 24 | 3751 | lucid-base, lucid-policy | model catalog, roles, pricing, local providers, ACP client caps, engine discovery/launch |
| `lucid-jobs` | 12 | 1774 | lucid-base, lucid-policy, lucid-vault | job scheduler, cron, OS schedule, loops (budget, estimate, preflight, report), goals |
| `lucid-workspace` | 22 | 5413 | lucid-base, lucid-policy | workspace setup, repo probe/identity, git broker, checkouts, lanes, worktrees, code/symbol graph |
| `lucid-skills` | 22 | 4171 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-workspace | skills registry/import/scan, plugins install/ledger/runtime, KB and KGW stores |
| `lucid-media` | 27 | 6248 | lucid-base | whisper/whistle install and runtime, creator pipeline, voice flags |
| `lucid-session` | 22 | 1962 | lucid-base, lucid-policy, lucid-models, lucid-workspace, lucid-skills | session ownership/steps/transfer, turns log/recovery, chat gate/stream, tool input/failure, ailoc logs |
| `lucid-relay-client` | 36 | 7724 | lucid-base, lucid-policy, lucid-skills | collab relay client, signaling, WebRTC session, controller store/routes, remote spokes |
| `lucid-features` | 63 | 18419 | lucid-base, lucid-attach, lucid-policy, lucid-vault, lucid-models, lucid-jobs, lucid-workspace, lucid-skills, lucid-session, lucid-relay-client | app glue that ties several crates together (ask_lucid, attention, agent run, fleet lanes, *_routes): port last |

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
2. Wave 2: `lucid-attach`, `lucid-media` (base only).
3. Wave 3: `lucid-policy`.
4. Wave 4, in parallel: `lucid-vault`, `lucid-models`, `lucid-workspace`.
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
| `mxc_runtime.ts` | 370 | 1 | 16 in mxc_runtime.test.ts | ../harness/runs/mxc_assets, ../harness/runs/sandbox_exec, ../harness/runs/sandbox_mxc, exe_path | acp_backend, dev, lane_holder |
| `port_guard.ts` | 229 | 1 | 21 in port_guard.test.ts | exe_path | engine_discovery, main, orphan_engine, plugins/runtime, scripts/demo_portguard |
| `system_profile.ts` | 224 | 1 | 18 in system_profile.test.ts | exe_path | creator_monitor, dev, fleet_lanes, fleet_resources, scripts/demo_p_sysres_1 |

### lucid-attach

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `attach_kinds.ts` | 155 | 0 | none | - | attachments, kgw_groom_job, managed_config |
| `fs_browse.ts` | 157 | 0 | 9 in fs_browse.test.ts | - | dev, scripts/demo_p_fs_1 |
| `image_edit.ts` | 474 | 0 | 29 in image_edit.test.ts | ../harness/creator/design/sniff | ask_lucid_images, dev |
| `preview_activity.ts` | 39 | 0 | 6 in preview_activity.test.ts | - | acp_backend, scripts/demo_p_preview_6a |
| `preview_inspect_relay.ts` | 65 | 0 | 6 in preview_inspect_relay.test.ts | - | dev, scripts/demo_p_preview_6b, scripts/demo_p_preview_6c |
| `viz_artifact_gate.ts` | 93 | 0 | 10 in viz_artifact_gate.test.ts | - | dev |
| `attachments.ts` | 449 | 1 | 37 in attachments.test.ts | ../harness/knowledge/pdf, ../harness/memory/sanitize, ../harness/prompt/untrusted, attach_kinds, ooxml_text, path_guard | dev, kgw_assets, kgw_groom_job, scripts/demo_p_attach_1 |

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
| `sandbox_status.ts` | 108 | 0 | 6 in sandbox_status.test.ts | ../harness/runs/sandbox_exec | acp_backend, dev, egress_audit, scripts/demo_p_sandbox_5 |
| `cui_policy.ts` | 106 | 1 | 16 in cui_policy.test.ts | creator_registry | creator_registry, dev, scripts/demo_creator_drift |
| `incident_store.ts` | 266 | 1 | none | incident_report | acp_backend, dev, engine_recovery, main, sandbox_grants |
| `managed_config.ts` | 851 | 1 | 57 in managed_config.test.ts | attach_kinds, exe_path, renderer/mcp_catalog | acp_backend, audit_export, browser_relay_host, checker_model, compliance_report, controller/openapi, dev, egress_policy (+13) |
| `thinking_governance.ts` | 30 | 1 | 3 in thinking_governance.test.ts | acp_backend | acp_backend |
| `audit_export.ts` | 207 | 2 | 9 in audit_export.test.ts | managed_config | acp_backend, compliance_report, dev, egress_audit, intel_news, repo_collect, repo_probe, scripts/demo_p_ent_2 (+5) |
| `egress_policy.ts` | 230 | 2 | 28 in egress_policy.test.ts | managed_config, network_whitelist | acp_backend, compliance_report, dev, plugins/install, preview_file, preview_resolve, scripts/demo_p_egress_2, scripts/demo_p_netwl_1 (+2) |
| `exec_policy.ts` | 568 | 2 | 71 in exec_policy.test.ts | managed_config | acp_backend, controller/remote_policy, dev, fleet_lanes, loop_report, scripts/demo_office, scripts/demo_p_exec_1, scripts/demo_p_goal_13 |
| `sandbox_grants.ts` | 378 | 2 | 22 in sandbox_grants.test.ts | exe_path, incident_store, managed_config, sandbox_control | acp_backend, dev |
| `egress_audit.ts` | 53 | 3 | 6 in egress_audit.test.ts | ../harness/runs/egress_proxy, audit_export, sandbox_status | acp_backend, scripts/demo_p_sandbox_5 |
| `security_ack.ts` | 109 | 3 | 9 in security_ack.test.ts | audit_export | dev, scripts/demo_p_secack_1 |
| `security_log.ts` | 165 | 3 | 4 in security_log.test.ts | audit_export | acp_backend, dev, intel_news, kb_pack, plugins/install, plugins/runtime, session_transfer, skills_data (+4) |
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
| `engine_vault.ts` | 739 | 2 | 15 in engine_vault.test.ts | ../harness/crypto/fips_crypto, atomic_file, cred_vault | auth_status, compliance_report, env_file, env_name_policy, job_arm_key, scripts/demo_p_vault_keys_1, secret_intake, settings_store (+5) |
| `kg_device_unlock.ts` | 385 | 2 | 22 in kg_device_unlock.test.ts | ../harness/crypto/fips_crypto, ../harness/personal/crypto, ../harness/personal/protectors, exe_path, native_dialog | main, scripts/demo_p_kgbio_1, scripts/demo_p_kgpass_1 |
| `env_file.ts` | 169 | 3 | 13 in env_file.test.ts | engine_vault, git_url | vault_env_import |
| `auth_status.ts` | 429 | 4 | 30 in auth_status.test.ts | engine_vault, settings_store | acp_backend, dev, env_name_policy, oauth_relogin, scripts/demo_p_jev_1, scripts/demo_p_prov_1, scripts/demo_p_prov_2 |
| `vault_store.ts` | 282 | 4 | none | ../harness/crypto/fips_crypto, cred_engine_client, cred_vault, engine_vault, settings_store | dev, market_auth_store, secret_intake, vault_backup, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `env_name_policy.ts` | 66 | 5 | none | auth_status, engine_vault | child_env, dev, secret_intake, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `oauth_relogin.ts` | 128 | 5 | 10 in oauth_relogin.test.ts | account_policy, auth_status | dev |
| `vault_backup.ts` | 179 | 5 | 9 in vault_backup.test.ts | ../harness/crypto/fips_crypto, vault_store | vault_backup_routes |
| `market_auth_routes.ts` | 92 | 6 | 7 in market_auth_routes.test.ts | market_auth_store, market_token, origin_guard | dev |

### lucid-models

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `acp_client_caps.ts` | 56 | 0 | 7 in acp_client_caps.test.ts | - | acp_backend, fleet_lanes |
| `claude_releases.ts` | 95 | 0 | 9 in claude_releases.test.ts | - | model_pricing |
| `engine_launch.ts` | 61 | 0 | 7 in engine_launch.test.ts | - | dev, engine_pf_smoke, main, scripts/demo_p_winboot_2 |
| `lane_review_model.ts` | 243 | 0 | 14 in lane_review_model.test.ts | - | lane_review |
| `local_providers.ts` | 469 | 0 | 56 in local_providers.test.ts, local_providers_runtime.test.ts | - | dev, local_providers_runtime, model_endpoints, scripts/demo_p_local_1, scripts/demo_p_local_5, scripts/demo_p_local_6, settings_store, vault_env |
| `market_config.ts` | 43 | 0 | 4 in market_config.test.ts | - | preload |
| `model_roles.ts` | 60 | 0 | 6 in model_roles.test.ts | - | acp_backend, scripts/demo_p_model_8 |
| `acp.ts` | 504 | 1 | 30 in acp.test.ts, acp_backend_recovery.test.ts, acp_client_caps.test.ts | exe_path | acp_backend, dev, fleet_lanes, scripts/demo_p_kg_ingest_5, scripts/demo_p_stall_2, scripts/probe_lane_spawn |
| `engine_pf_smoke.ts` | 89 | 1 | 14 in engine_pf_smoke.test.ts | engine_launch, exe_path | scripts/demo_p_winboot_2c |
| `local_providers_runtime.ts` | 140 | 1 | 10 in local_providers_runtime.test.ts | local_providers, network_whitelist | main, vault_env |
| `model_pricing.ts` | 126 | 1 | 25 in model_pricing.test.ts | claude_releases | scripts/demo_p_model_8 |
| `omp_bin.ts` | 225 | 1 | 41 in omp_bin.test.ts | exe_path | acp_backend, agent_run, dev, main, runtime |
| `checker_model.ts` | 206 | 2 | 45 in checker_model.test.ts | lockdown_route, managed_config, renderer/model_families | acp_backend, dev, startup_model, trainer_model |
| `engine_discovery.ts` | 245 | 2 | 16 in engine_discovery.test.ts | port_guard | dev, live_sessions, scripts/demo_p_tui_0 |
| `engine_recovery.ts` | 168 | 2 | 7 in engine_recovery.test.ts | build_flavor, incident_report, incident_store, version | acp_backend, dev, main |
| `local_agent_manifest.ts` | 139 | 2 | 8 in local_agent_manifest.test.ts | build_flavor | dev |
| `orphan_engine.ts` | 98 | 2 | 11 in orphan_engine.test.ts | exe_path, port_guard | main |
| `per_call_model.ts` | 63 | 2 | 6 in per_call_model.test.ts | managed_config | acp_backend, scripts/demo_p_model_11, settings_store |
| `startup_model.ts` | 73 | 3 | 30 in startup_model.test.ts | checker_model, renderer/model_families | acp_backend |
| `trainer_model.ts` | 76 | 3 | 8 in trainer_model.test.ts | checker_model, renderer/model_families | - |
| `asksage.ts` | 126 | 4 | none | ../harness/prompt/assembler, ../harness/prompt/untrusted, ../harness/security/gate, ../harness/security/scanner_client, settings_store | dev |
| `headroom.ts` | 102 | 4 | none | exe_path, settings_store | dev |
| `mcp_probe.ts` | 146 | 4 | 6 in mcp_probe.test.ts | settings_store | dev |
| `ratelimit_probe.ts` | 86 | 4 | 4 in ratelimit_probe.test.ts | settings_store, usage_meter | dev |
| `trainer_session.ts` | 197 | 4 | 3 in trainer_session.test.ts | ../harness/trainer/coverage, ../harness/trainer/planner, ../harness/trainer/quizgen, ../harness/trainer/rolepack, ../harness/trainer/store, ../harness/trainer/wmo_pack, settings_store | dev |

### lucid-jobs

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `cron.ts` | 150 | 0 | 10 in cron.test.ts | - | dev, os_schedule, scheduled_jobs |
| `goal_verdict.ts` | 27 | 0 | 10 in goal_verdict.test.ts | - | acp_backend |
| `kb_ingest_job.ts` | 91 | 0 | 4 in kb_ingest_job.test.ts | ../harness/kb/batch_ingest | dev, scripts/demo_p_kgpack_6 |
| `loop_budget.ts` | 52 | 0 | 8 in loop_budget.test.ts | - | acp_backend |
| `loop_estimate.ts` | 71 | 0 | 7 in loop_estimate.test.ts | - | loop_report |
| `automations.ts` | 198 | 1 | 12 in automations.test.ts | path_guard | acp_backend, dev |
| `report_store.ts` | 87 | 1 | none | path_guard | dev |
| `job_arm_key.ts` | 54 | 3 | none | engine_vault | dev |
| `loop_report.ts` | 369 | 3 | 26 in loop_report.test.ts | exec_policy, loop_estimate | acp_backend, loop_runlog, scripts/demo_p_goal_13 |
| `loop_runlog.ts` | 173 | 4 | 13 in loop_runlog.test.ts | loop_report | acp_backend, goal_memory, loop_preflight |
| `goal_memory.ts` | 237 | 5 | 13 in goal_memory.test.ts | loop_runlog, path_guard | acp_backend, dev, skill_studio |
| `loop_preflight.ts` | 265 | 5 | 21 in loop_preflight.test.ts | loop_runlog | acp_backend |

### lucid-workspace

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `checkout_owners.ts` | 254 | 0 | 20 in checkout_owners.test.ts | ../harness/prompt/assembler, ../harness/prompt/untrusted | acp_backend, checkout_registry, fleet_lanes, git_sweep, write_claims |
| `code_graph.ts` | 108 | 0 | 4 in code_graph.test.ts | - | dev, symbol_graph |
| `design_doc.ts` | 40 | 0 | 6 in design_doc.test.ts | - | acp_backend, dev, scripts/demo_p_design_1, scripts/demo_p_figma_2 |
| `git_broker.ts` | 598 | 0 | 21 in git_broker.test.ts | - | controller/routes, dev, fleet_lanes, host_git, lane_holder, lane_worktree |
| `update_progress.ts` | 86 | 0 | 19 in update_progress.test.ts | - | update_loop |
| `update_schedule.ts` | 80 | 0 | 19 in update_schedule.test.ts | - | update_loop |
| `workspace_setup.ts` | 221 | 0 | 8 in workspace_setup.test.ts | - | dev |
| `editor.ts` | 106 | 1 | 13 in editor.test.ts | ../harness/security/gate, ../harness/security/scanner_client, path_guard | dev |
| `fleet_boards.ts` | 265 | 1 | 19 in fleet_boards.test.ts | atomic_file | dev |
| `git_sweep.ts` | 268 | 1 | 18 in git_sweep.test.ts | checkout_owners | checkout_registry |
| `lane_channel.ts` | 166 | 1 | 12 in lane_channel.test.ts | ../harness/omp/engine_channel, origin_guard | dev, fleet_lanes, lane_holder |
| `lane_runtime.ts` | 292 | 1 | 10 in lane_runtime.test.ts | exe_path, repo_root | lane_holder |
| `leftover_reaper.ts` | 335 | 1 | 13 in leftover_reaper.test.ts | exe_path, run_ledger | acp_backend, call_pulse, call_pulse_proc, dev, fleet_lanes, main, scripts/demo_p_recover_1_leftover_reaper |
| `repo_identity.ts` | 273 | 1 | 15 in repo_identity.test.ts | git_url | fleet_lanes, repo_fs, repo_probe, scheduled_jobs, scripts/demo_p_repo_1 |
| `symbol_graph.ts` | 195 | 1 | 7 in symbol_graph.test.ts | code_graph | dev |
| `write_claims.ts` | 135 | 1 | 9 in write_claims.test.ts | checkout_owners | acp_backend, dev, fleet_lanes |
| `fleet_resources.ts` | 128 | 2 | 13 in fleet_resources.test.ts | system_profile | fleet_lanes |
| `repo_fs.ts` | 308 | 2 | 23 in repo_fs.test.ts | repo_identity | repo_probe |
| `repo_probe.ts` | 328 | 3 | none | audit_export, exe_path, git_url, repo_fs, repo_identity | acp_backend, dev, scripts/demo_p_repo_1 |
| `workspace.ts` | 203 | 4 | 30 in workspace.test.ts, workspace_setup.test.ts | ../harness/runs/sandbox_exec, git_url, settings_store | acp_backend, agent_folder, dev, repo_collect, secret_intake, session_transfer_routes, sessions, skill_studio (+5) |
| `agent_folder.ts` | 745 | 5 | 45 in agent_folder.test.ts | workspace | dev |
| `repo_collect.ts` | 279 | 5 | 10 in repo_collect.test.ts | ../harness/brief/repo_activity, ../harness/runs/sandbox_exec, audit_export, exe_path, settings_store, workspace | dev, scripts/demo_p_report_10, scripts/demo_p_report_9 |

### lucid-skills

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `guides_manifest.ts` | 36 | 0 | none | - | dev, scripts/demo_p_ux_jev_1 |
| `kb_store.ts` | 132 | 0 | 6 in kb_store.test.ts | ../harness/kb/registry, ../harness/kb/store, ../harness/knowledge/embedder, ../harness/knowledge/store, ../harness/security/scanner_client | dev, kb_pack, plugins/install, scripts/demo_p_kb_1, scripts/demo_p_kgmarket_4, scripts/demo_p_kgmarket_4b, scripts/demo_p_kgpack_1, scripts/demo_p_kgpack_3 (+3) |
| `kgw_url_fetch.ts` | 298 | 0 | 20 in kgw_url_fetch.test.ts | - | dev, kgw_groom_job |
| `plugins/fixtures.ts` | 69 | 0 | none | ../harness/kb/pack, ../harness/security/gate, ../tools/build_plugin | scripts/demo_p_plugins_2 |
| `plugins/installed.ts` | 104 | 0 | none | ../harness/plugins/package | dev, plugins/install, plugins/intent, plugins/ledger, plugins/restore, plugins/runtime, release_cleanup |
| `plugins/mcp.ts` | 31 | 0 | none | - | plugins/runtime, settings_store |
| `plugins/ports.ts` | 20 | 0 | none | - | admin_window, main, navigation_policy, plugins/runtime |
| `skills_gov.ts` | 139 | 0 | 12 in skills_gov.test.ts | ../harness/contracts | skills_data, skills_registry |
| `skills_log.ts` | 37 | 0 | 3 in skills_log.test.ts | ../harness/telemetry/events | collab/collab_audit, dev, turns_log, user_commands |
| `skills_scan_log.ts` | 82 | 0 | 5 in skills_scan_log.test.ts | ../harness/contracts | skills_data |
| `plugins/authenticode.ts` | 56 | 1 | none | exe_path | plugins/install |
| `plugins/ledger.ts` | 201 | 1 | none | ../harness/kb/pack, ../harness/plugins/package, plugins/installed | plugins/install, plugins/restore |
| `shopping_skills.ts` | 85 | 1 | 3 in shopping_skills.test.ts | repo_root | acp_backend, dev, skills_data |
| `kgw_assets.ts` | 269 | 2 | 12 in kgw_assets.test.ts | atomic_file, attachments, path_guard | dev |
| `kb_pack.ts` | 377 | 4 | 16 in kb_pack.test.ts, kb_pack_install.test.ts | ../harness/kb/pack, ../harness/kb/store, ../harness/kb/zip, ../harness/personal/unzip, ../harness/security/gate, ../harness/security/scanner_client, kb_store, repo_root, security_log | dev, plugins/install, scripts/demo_p_kgmarket_4, scripts/demo_p_kgmarket_4b, scripts/demo_p_kgpack_4, scripts/demo_p_kgpack_7, scripts/demo_p_kgpack_8, session_transfer |
| `personal.ts` | 833 | 4 | 20 in personal_agent_kg.test.ts, personal_paths.test.ts | ../harness/crypto/fips_crypto, ../harness/export/vault_export, ../harness/personal/agent_kg, ../harness/personal/crypto, ../harness/personal/distiller, ../harness/personal/import_adapters, ../harness/personal/importer, ../harness/personal/protectors, ../harness/personal/recall, ../harness/personal/store, ../harness/personal/unzip, ../harness/security/scanner_client, ../harness/security/trust_propagation, ../harness/telemetry/events, path_guard, settings_store, vault_hint | acp_backend, dev, import_job, kb_sources, scripts/demo_p_kg_ingest_5, scripts/demo_p_kgbio_1, scripts/demo_p_kgpass_1 |
| `kb_sources.ts` | 87 | 5 | 5 in kb_sources.test.ts | ../harness/kb/batch_ingest, ../harness/personal/import_adapters, personal | dev, scripts/demo_p_kgpack_3 |
| `plugins/install.ts` | 506 | 5 | 39 in install.test.ts | ../harness/kb/pack, ../harness/personal/unzip, ../harness/plugins/package, ../harness/plugins/publisher_key, ../harness/security/gate, egress_policy, kb_pack, kb_store, managed_config, plugins/authenticode, plugins/installed, plugins/ledger, renderer/plugin_catalog, security_log | dev, plugins/restore, plugins/runtime, release_cleanup |
| `skills_data.ts` | 302 | 5 | 11 in skills_data.test.ts | ../harness/contracts, ../harness/security/gate, ../harness/security/scanner_client, path_guard, security_log, shopping_skills, skills_gov, skills_scan_log, workspace | dev |
| `skills_import.ts` | 97 | 5 | none | ../harness/security/gate, ../harness/security/scanner_client, path_guard, security_log, workspace | dev, skill_studio |
| `skills_registry.ts` | 203 | 5 | 14 in skills_registry.test.ts | ../harness/contracts, ../harness/security/gate, ../harness/security/scanner_client, path_guard, security_log, skills_gov, workspace | dev, skill_publish |
| `skill_publish.ts` | 207 | 6 | 11 in skill_publish.test.ts | managed_config, path_guard, skills_registry | dev |

### lucid-media

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `creator_image.ts` | 563 | 0 | 26 in creator_image.test.ts | ../harness/creator/comfy_stream, ../harness/creator/imaging | creator_design, creator_drift, creator_hyperframes, creator_openfilm, creator_pipeline, dev, scripts/demo_creator_openfilm |
| `creator_jobs.ts` | 223 | 0 | 13 in creator_jobs.test.ts | - | creator_blender, creator_hyperframes, creator_openfilm, creator_pipeline, dev, scripts/demo_creator_openfilm |
| `creator_library.ts` | 283 | 0 | 14 in creator_library.test.ts | - | creator_editor, creator_mixer, dev |
| `creator_preamble.ts` | 33 | 0 | 6 in creator_preamble.test.ts | - | acp_backend |
| `fake_comfy_server.ts` | 346 | 0 | none | ../harness/creator/imaging | - |
| `figma_client.ts` | 85 | 0 | 7 in figma_client.test.ts | - | dev, scripts/demo_p_figma_1 |
| `voice_flags.ts` | 46 | 0 | 7 in voice_flags.test.ts | - | settings_store |
| `whisper_binaries.ts` | 91 | 0 | 11 in whisper_binaries.test.ts | - | whisper_binary_stage |
| `whisper_capability.ts` | 74 | 0 | 5 in whisper_capability.test.ts | - | scripts/demo_p_stt_2, whisper_install, whisper_runtime |
| `whistle_assets.ts` | 96 | 0 | 7 in whistle_assets.test.ts | - | dev, whistle_stage |
| `creator_blender.ts` | 253 | 1 | 24 in creator_blender.test.ts | ../harness/creator/blender_cli, creator_jobs | creator_hyperframes, creator_openfilm, dev, scripts/demo_creator_openfilm |
| `creator_pipeline.ts` | 435 | 1 | 30 in creator_pipeline.test.ts | ../harness/creator/comfy_stream, ../harness/prompt/untrusted, creator_image, creator_jobs | dev |
| `whisper_binary_stage.ts` | 94 | 1 | 5 in whisper_binary_stage.test.ts | ../harness/fs_dirs, ../harness/personal/unzip, exe_path, whisper_binaries | dev |
| `whisper_install.ts` | 127 | 1 | 15 in whisper_install.test.ts | whisper_capability | dev, scripts/demo_p_stt_2, whisper_manager, whisper_runtime |
| `whistle_stage.ts` | 95 | 1 | 8 in whistle_stage.test.ts | ../harness/fs_dirs, whistle_assets | dev |
| `creator_hyperframes.ts` | 229 | 2 | 12 in creator_hyperframes.test.ts | creator_blender, creator_image, creator_jobs | creator_openfilm, creator_probe, dev |
| `creator_mixer.ts` | 449 | 2 | 34 in creator_mixer.test.ts | ../harness/brief/tts_backend, ../harness/creator/mix, ../harness/creator/timeline, creator_editor, creator_library | dev |
| `whisper_runtime.ts` | 269 | 2 | 31 in whisper_runtime.test.ts | whisper_capability, whisper_install, whisper_manager | dev, scripts/demo_p_stt_2, whisper_manager |
| `creator_dgx_avatar.ts` | 249 | 3 | none | creator_probe, creator_registry | creator_probe, dev |
| `creator_dgx_cad.ts` | 214 | 3 | none | creator_probe, creator_registry | creator_probe, dev |
| `creator_drift.ts` | 287 | 3 | 12 in creator_drift.test.ts | ../harness/creator/comfy_stream, creator_image, creator_registry | creator_probe, dev, scripts/demo_creator_drift |
| `creator_mailbox.ts` | 60 | 3 | 7 in creator_mailbox.test.ts | ../harness/creator/creator_endpoint, creator_registry | dev |
| `creator_monitor.ts` | 513 | 3 | 28 in creator_monitor.test.ts | creator_registry, system_profile | dev |
| `whisper_manager.ts` | 110 | 3 | 15 in whisper_manager.test.ts | whisper_install, whisper_runtime | dev, scripts/demo_p_stt_2, whisper_runtime |
| `creator_probe.ts` | 442 | 4 | 44 in creator_probe.test.ts | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, creator_drift, creator_hyperframes, creator_openfilm, creator_registry | creator_dgx_avatar, creator_dgx_cad, creator_dgx_vision, dev, scripts/demo_creator_drift |
| `creator_dgx_vision.ts` | 576 | 5 | 20 in creator_dgx_vision.test.ts | ../harness/creator/design/limits, ../harness/creator/design/sniff, ../harness/creator/design/svg_check, creator_probe, creator_registry | creator_design, creator_openfilm, creator_probe, dev |
| `creator_dev.ts` | 6 | 13 | none | dev | - |

### lucid-session

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `ailoc_read.ts` | 82 | 0 | none | - | ailoc_capture, ailoc_log, scripts/demo_p_loc_4, scripts/demo_p_loc_5 |
| `ailoc_view.ts` | 19 | 0 | 3 in ailoc_view.test.ts | ../tools/memory_data | scripts/demo_p_loc_3 |
| `chat_bg.ts` | 50 | 0 | none | - | dev |
| `chat_gate.ts` | 34 | 0 | 5 in chat_gate.test.ts | - | acp_backend, scripts/demo_p_kg_ingest_3 |
| `chat_stream.ts` | 71 | 0 | 6 in chat_stream.test.ts | - | dev |
| `eval_metrics_log.ts` | 37 | 0 | 3 in eval_metrics_log.test.ts | ../harness/brief/evals, ../harness/memory/eval_metrics_ingest | dev |
| `latency_log.ts` | 62 | 0 | 9 in latency_log.test.ts | ../harness/memory/latency_ingest | acp_backend, dev |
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
| `turns_log.ts` | 111 | 1 | 3 in turns_log.test.ts | ../harness/export/safe_export, ../harness/telemetry/events, skills_log | acp_backend, dev |
| `ailoc_capture.ts` | 112 | 2 | 13 in ailoc_capture.test.ts | ../harness/runs/loc_count, ailoc_log, ailoc_read | acp_backend, scripts/demo_p_loc_5 |
| `live_sessions.ts` | 68 | 3 | 2 in live_sessions.test.ts | engine_discovery | dev |
| `user_commands.ts` | 122 | 5 | none | ../harness/agent/secret_guard, ../harness/commands/builtins, ../harness/commands/file_store, ../harness/commands/spec, ../harness/security/gate, ../harness/security/scanner_client, ../harness/telemetry/events, security_log, skills_log, workspace | dev |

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
| `collab/collab_audit.ts` | 109 | 1 | 7 in collab_audit.test.ts | ../harness/contracts, ../harness/telemetry/events, skills_log | dev |
| `collab/frames.ts` | 259 | 1 | none | collab/signaling, renderer/chat_events | collab/crypto, collab/fanout_host, collab/guest, collab/host, collab/manager, collab/prefer_p2p, collab/pwa_view, collab/relay_client (+6) |
| `netdiag.ts` | 222 | 1 | 13 in netdiag.test.ts | exe_path | dev, scripts/demo_p_netdiag_1 |
| `browser_relay_host.ts` | 516 | 2 | 42 in browser_relay_host.test.ts | exe_path, managed_config | dev |
| `collab/crypto.ts` | 88 | 2 | 8 in crypto.test.ts | collab/frames | collab/manager, collab/relay_client, collab/webrtc_session, collab/webrtc_transport, dev |
| `collab/prefer_p2p.ts` | 83 | 2 | 5 in prefer_p2p.test.ts | collab/frames | collab/webrtc_coordinator |
| `collab/host.ts` | 475 | 3 | 20 in host.test.ts | collab/frames, collab/turn_journal, renderer/chat_events | collab/fanout_host, collab/manager, collab/webrtc_coordinator, collab/webrtc_session |
| `collab/pwa_view.ts` | 613 | 3 | 46 in pwa_view.test.ts | collab/fleet_status, collab/frames, collab/guest, process_view, renderer/answer_chips, renderer/chat_events, renderer/image_data_url, renderer/lane_transcript | collab/pwa_history, scripts/demo_p_remote_13 |
| `collab/relay_client.ts` | 659 | 3 | 24 in relay_client.test.ts, relay_client_auth.test.ts | collab/crypto, collab/frames | collab/remote_entitlement, collab/webrtc_coordinator, collab/webrtc_session, dev |
| `collab/webrtc_transport.ts` | 199 | 3 | none | collab/crypto, collab/frames, collab/signaling | collab/webrtc_coordinator, collab/webrtc_session |
| `controller/remote_policy.ts` | 719 | 3 | none | ../harness/prompt/untrusted, exec_policy | controller/openapi, controller/routes, dev, fleet_lanes, remote_spokes |
| `collab/fanout_host.ts` | 113 | 4 | 5 in fanout_host.test.ts | collab/frames, collab/host, collab/signaling | collab/webrtc_coordinator |
| `collab/manager.ts` | 213 | 4 | 7 in manager.test.ts | collab/crypto, collab/frames, collab/host, collab/link, renderer/chat_events | dev |
| `collab/pwa_history.ts` | 120 | 4 | 7 in pwa_history.test.ts | collab/pwa_view | - |
| `collab/remote_entitlement.ts` | 128 | 4 | 21 in remote_entitlement.test.ts | collab/relay_client | - |
| `remote_spokes.ts` | 350 | 4 | 23 in remote_spokes.test.ts | ../harness/prompt/assembler, ../harness/prompt/untrusted, ../harness/security/gate, controller/remote_policy, renderer/remote_spokes_model | dev |
| `collab/webrtc_coordinator.ts` | 109 | 5 | none | collab/fanout_host, collab/frames, collab/guest, collab/host, collab/prefer_p2p, collab/relay_client, collab/signaling, collab/webrtc_transport | collab/webrtc_session |
| `collab/webrtc_session.ts` | 235 | 6 | none | collab/crypto, collab/guest, collab/host, collab/relay_client, collab/signaling, collab/webrtc_coordinator, collab/webrtc_transport, renderer/collab_p2p | - |

### lucid-features

| Module | Lines | Level | Tests | Imports (desktop) | Imported by |
|---|---|---|---|---|---|
| `aos.ts` | 521 | 0 | 24 in aos.test.ts | - | fleet_goal, fleet_lanes |
| `arcade_games.ts` | 19 | 0 | 1 in arcade_games.test.ts | - | dev |
| `ask_lucid_actions.ts` | 308 | 0 | 38 in ask_lucid_actions.test.ts | - | agent_talk_service, ask_lucid, ask_lucid_service, scripts/demo_p_asklucid_2, scripts/demo_p_asklucid_6 |
| `ask_lucid_briefing.ts` | 183 | 0 | 28 in ask_lucid_briefing.test.ts | - | agent_buddy_service, agent_talk_service, ask_lucid, ask_lucid_service, scripts/demo_p_asklucid_4 |
| `ask_lucid_followups.ts` | 57 | 0 | none | - | agent_talk_service, ask_lucid, ask_lucid_service |
| `ask_lucid_screen.ts` | 193 | 0 | 26 in ask_lucid_screen.test.ts | - | ask_lucid_service, kgw_groom, scripts/demo_p_asklucid_3, session_transfer |
| `ask_lucid.ts` | 225 | 1 | 216 in ask_lucid.test.ts, ask_lucid_actions.test.ts, ask_lucid_briefing.test.ts, ask_lucid_features.test.ts, ask_lucid_images.test.ts, ask_lucid_screen.test.ts, ask_lucid_shot.test.ts | ../harness/prompt/untrusted, ask_lucid_actions, ask_lucid_briefing, ask_lucid_features, ask_lucid_followups | agent_buddy_service, agent_talk_service, ask_lucid_service, dev, kgw_draft, kgw_groom, scripts/demo_p_asklucid_1, sessions |
| `ask_lucid_images.ts` | 103 | 1 | 22 in ask_lucid_images.test.ts | image_edit | dev, main |
| `fleet_goal.ts` | 201 | 1 | 6 in fleet_goal.test.ts | aos | dev |
| `agent_buddy_service.ts` | 210 | 2 | 17 in agent_buddy_service.test.ts | ../harness/prompt/untrusted, ask_lucid, ask_lucid_briefing, renderer/agents_store | dev |
| `agent_run.ts` | 422 | 2 | 7 in agent_run.test.ts, agent_run_kms.test.ts | ../harness/agent/compiler, ../harness/agent/file_store, ../harness/agent/import_gate, ../harness/agent/kms, ../harness/agent/runner, ../harness/agent/segments, ../harness/agent/spec, ../harness/agent/trace, ../harness/contracts, addon_seam, omp_bin, repo_root | acp_backend, dev |
| `ask_lucid_service.ts` | 372 | 2 | none | ask_lucid, ask_lucid_actions, ask_lucid_briefing, ask_lucid_features, ask_lucid_followups, ask_lucid_screen, ask_lucid_shot, renderer/image_data_url | agent_talk_service, dev, scripts/demo_p_asklucid_1, scripts/demo_p_asklucid_2, scripts/demo_p_asklucid_3, scripts/demo_p_asklucid_4, scripts/demo_p_asklucid_5, scripts/demo_p_asklucid_6 (+1) |
| `attention_center.ts` | 178 | 2 | 15 in attention_center.test.ts | atomic_file, attention | attention_routes, dev |
| `call_pulse.ts` | 168 | 2 | 8 in call_pulse.test.ts | leftover_reaper | acp_backend, call_pulse_proc, dev, fleet_lanes, turn_progress |
| `kgw_draft.ts` | 335 | 2 | 21 in kgw_draft.test.ts | ../harness/kb/compiler, ../harness/kb/store, ../harness/prompt/untrusted, ask_lucid | dev |
| `kgw_groom.ts` | 482 | 2 | 39 in kgw_groom.test.ts, kgw_groom_job.test.ts | ../harness/kb/compiler, ../harness/kb/store, ../harness/personal/store, ../harness/prompt/untrusted, ../harness/trainer/redact, ask_lucid, ask_lucid_screen | dev, kgw_groom_job |
| `scheduled_jobs.ts` | 306 | 2 | 14 in scheduled_jobs.test.ts | cron, repo_identity | dev, job_os_task, job_scheduler, job_wake, os_schedule |
| `agent_talk_service.ts` | 404 | 3 | 28 in agent_talk_service.test.ts | ../harness/prompt/untrusted, ask_lucid, ask_lucid_actions, ask_lucid_briefing, ask_lucid_followups, ask_lucid_service | dev |
| `call_pulse_proc.ts` | 45 | 3 | none | call_pulse, leftover_reaper | acp_backend, fleet_lanes |
| `compliance_report.ts` | 459 | 3 | 22 in compliance_report.test.ts | ../harness/crypto/fips_crypto, audit_export, egress_policy, engine_vault, exe_path, managed_config, network_whitelist, version | compliance_routes |
| `kgw_groom_job.ts` | 353 | 3 | 19 in kgw_groom_job.test.ts | ../harness/knowledge/pdf, ../harness/prompt/untrusted, attach_kinds, attachments, kgw_groom, kgw_url_fetch, ooxml_text, path_guard | dev |
| `os_schedule.ts` | 409 | 3 | 27 in os_schedule.test.ts, os_schedule.win32.test.ts | ../harness/maintainer/os_schedule, cron, scheduled_jobs | dev, job_os_task, job_wake |
| `preview_resolve.ts` | 257 | 3 | 52 in preview_resolve.test.ts | egress_policy | acp_backend, dev, preview_file, preview_inline, scripts/demo_p_preview_1, scripts/demo_p_preview_2, scripts/demo_p_preview_3, scripts/demo_p_preview_3a (+3) |
| `turn_progress.ts` | 426 | 3 | 25 in turn_progress.test.ts | call_pulse, turn_pending | acp_backend, eta_backtest, fleet_lanes |
| `compliance_routes.ts` | 20 | 4 | none | compliance_report | dev |
| `eta_backtest.ts` | 85 | 4 | 3 in eta_backtest.test.ts | turn_progress | - |
| `fleet_lanes.ts` | 2053 | 4 | 53 in fleet_lanes.test.ts | ../harness/omp/engine_channel, acp, acp_client_caps, aos, call_pulse, call_pulse_proc, checkout_owners, collab/frames, collab/turn_journal, controller/remote_policy, exec_policy, fleet_resources, git_broker, health_watch, lane_channel, lane_holder, leftover_reaper, renderer/answer_chips, renderer/fleet_dock_model, repo_identity, session_owner, step_text, system_profile, tool_code, tool_input, turn_pending, turn_progress, write_claims | collab/lane_event_adapter, controller/lane_store, controller/openapi, controller/routes, dev, lane_holder, timeline, update_lanes |
| `job_os_task.ts` | 150 | 4 | 11 in job_os_task.test.ts | os_schedule, scheduled_jobs | dev |
| `preview_file.ts` | 154 | 4 | 23 in preview_file.test.ts | egress_policy, preview_resolve | dev, preview_electron, scripts/demo_p_preview_4, scripts/demo_p_ux_jev_1 |
| `preview_inline.ts` | 455 | 4 | 50 in preview_inline.test.ts | preview_resolve | dev, scripts/demo_p_preview_4c |
| `vault_env.ts` | 157 | 4 | 30 in vault_env_import.test.ts | cred_env, engine_vault, local_providers, local_providers_runtime, meetings_hub, settings_store | acp_backend, dev, vault_backup_routes, vault_destinations, vault_env_import, vault_routes |
| `attention_routes.ts` | 84 | 5 | none | attention, attention_center, origin_guard, regulated_policy | dev |
| `collab/lane_event_adapter.ts` | 98 | 5 | 10 in lane_event_adapter.test.ts | fleet_lanes, renderer/chat_events | dev |
| `controller/lane_store.ts` | 118 | 5 | none | fleet_lanes | controller/routes, dev |
| `import_job.ts` | 115 | 5 | 9 in import_job.test.ts | ../harness/personal/importer, personal | dev, scripts/demo_p_kg_ingest_1, scripts/demo_p_kg_ingest_5 |
| `job_scheduler.ts` | 254 | 5 | none | job_wake, scheduled_jobs | dev |
| `lane_holder.ts` | 634 | 5 | 26 in lane_holder.test.ts | ../harness/crypto/fips_crypto, ../harness/omp/engine_channel, ../harness/omp/engine_endpoint, fleet_lanes, git_broker, lane_channel, lane_runtime, mxc_runtime, origin_guard, repo_root | acp_backend, dev, fleet_lanes, scripts/demo_p_endpoint_1, scripts/demo_p_holder_1 |
| `preview_electron.ts` | 94 | 5 | 11 in preview_electron.test.ts | preview_file | dev |
| `sessions.ts` | 908 | 5 | 44 in sessions.test.ts, sessions_archive.test.ts, sessions_asklucid.test.ts, sessions_delete.test.ts, sessions_index.test.ts, sessions_ingest.test.ts, sessions_search.test.ts | ../harness/personal/distiller, ../harness/prompt/assembler, ../tools/session_files, ask_lucid, interject_store, workspace | dev, scripts/demo_p_kg_ingest_1b, scripts/demo_p_kg_ingest_2, scripts/demo_p_perf_4, scripts/demo_p_sess_archive_1, scripts/demo_p_sess_search_1, session_transfer, session_transfer_routes (+2) |
| `update_lanes.ts` | 157 | 5 | 14 in update_lanes.test.ts | collab/fleet_status, fleet_lanes | dev, main, update_loop, updater |
| `child_env.ts` | 44 | 6 | none | env_name_policy, settings_store | host_git |
| `release_cleanup.ts` | 153 | 6 | 8 in release_cleanup.test.ts | plugins/install, plugins/installed | dev, plugins/intent, plugins/runtime |
| `session_transfer.ts` | 640 | 6 | 18 in session_transfer.test.ts | ../harness/contracts, ../harness/security/gate, ask_lucid_screen, kb_pack, security_log, sessions | dev, session_transfer_routes |
| `timeline.ts` | 221 | 6 | 12 in timeline.test.ts | fleet_lanes, sessions | dev |
| `vault_backup_routes.ts` | 97 | 6 | none | env_name_policy, origin_guard, vault_backup, vault_env, vault_store | dev |
| `vault_destinations.ts` | 614 | 6 | 16 in vault_destinations.test.ts | addon_seam, engine_vault, env_name_policy, secret_fallback, settings_store, vault_env, vault_store | dev, vault_dest_routes, vault_lifecycle |
| `vault_env_import.ts` | 602 | 6 | 30 in vault_env_import.test.ts | ../harness/crypto/fips_crypto, ../harness/runs/sandbox_exec, atomic_file, engine_vault, env_file, env_name_policy, settings_store, synced_path, vault_env, vault_store | acp_backend, dev, vault_env_routes, vault_lifecycle |
| `host_git.ts` | 201 | 7 | 6 in host_git.test.ts | ../harness/runs/sandbox_exec, child_env, git_broker | acp_backend, checkout_registry, git_ai, lane_review, lane_worktree |
| `plugins/intent.ts` | 145 | 7 | 15 in intent.test.ts | plugins/installed, release_cleanup, version | plugins/runtime |
| `session_transfer_routes.ts` | 127 | 7 | none | ../harness/security/gate, kb_store, origin_guard, session_transfer, sessions, version, workspace | dev |
| `vault_dest_routes.ts` | 100 | 7 | none | addon_seam, origin_guard, vault_destinations | vault_routes |
| `vault_env_routes.ts` | 60 | 7 | none | origin_guard, vault_env_import, vault_routes, workspace | vault_routes |
| `vault_lifecycle.ts` | 44 | 7 | none | cred_engine_client, secret_fallback, vault_destinations, vault_env_import | dev, vault_routes |
| `checkout_registry.ts` | 236 | 8 | 10 in checkout_registry.test.ts | checkout_owners, git_sweep, host_git | dev |
| `git_ai.ts` | 407 | 8 | 18 in git_ai.test.ts | ../harness/prompt/untrusted, host_git, managed_config | dev |
| `lane_review.ts` | 228 | 8 | 29 in lane_review.test.ts, lane_review_model.test.ts | ../harness/prompt/untrusted, host_git, lane_review_model, path_guard | dev |
| `lane_worktree.ts` | 176 | 8 | 9 in lane_worktree.test.ts | git_broker, host_git | controller/routes, dev |
| `plugins/runtime.ts` | 516 | 8 | 17 in runtime.test.ts | ../harness/plugins/package, exe_path, plugins/install, plugins/installed, plugins/intent, plugins/mcp, plugins/ports, port_guard, release_cleanup, security_log, version | dev, plugins/restore |
| `vault_routes.ts` | 269 | 8 | none | ../harness/crypto/fips_crypto, cred_engine_client, cred_vault, engine_vault, env_name_policy, origin_guard, vault_dest_routes, vault_env, vault_env_routes, vault_lifecycle, vault_store | dev, secret_intake, vault_env_routes |
| `controller/routes.ts` | 520 | 9 | none | ../harness/contracts, ../harness/security/gate, ../harness/telemetry/events, controller/lane_store, controller/openapi, controller/remote_policy, controller/store, fleet_lanes, git_broker, lane_worktree | dev |
| `plugins/restore.ts` | 249 | 9 | 15 in restore.test.ts | ../harness/kb/pack, ../harness/plugins/package, plugins/install, plugins/installed, plugins/ledger, plugins/runtime | dev |
| `secret_intake.ts` | 397 | 9 | 32 in secret_intake.test.ts | ../harness/agent/secret_guard, atomic_file, audit_export, engine_vault, env_name_policy, secret_fallback, secret_intake_view, vault_routes, vault_store, workspace | secret_routes |
| `secret_routes.ts` | 201 | 10 | none | addon_seam, origin_guard, secret_fallback, secret_intake, secret_intake_view | acp_backend, dev |

## UI modules (not mapped here)

`acp_backend.ts`, `admin_window.ts`, `ask_lucid_features.ts`, `ask_lucid_shot.ts`, `attention.ts`, `attention_notifier.ts`, `browser_control.ts`, `browser_snapshot.ts`, `collab/guest.ts`, `collab/relay_server.ts`, `collab/sync_state.ts`, `collab/turn_journal.ts`, `console_host.ts`, `controller/openapi.ts`, `creator_design.ts`, `creator_editor.ts`, `creator_openfilm.ts`, `creator_registry.ts`, `dev.ts`, `engine_boot.ts`, `gpu_watchdog.ts`, `intel_news.ts`, `job_wake.ts`, `main.ts`, `market_auth_store.ts`, `meetings_hub.ts`, `model_endpoints.ts`, `native_dialog.ts`, `navigation_policy.ts`, `ooxml_text.ts`, `preload.ts`, `preview_bridge.ts`, `preview_capture.ts`, `preview_pick.ts`, `renderer_watchdog.ts`, `result_window.ts`, `result_window_overlay.ts`, `runtime.ts`, `scripts/bench_devset.ts`, `scripts/demo_creator_openfilm.ts`, `scripts/demo_p_asklucid_4.ts`, `scripts/demo_p_attach_1.ts`, `scripts/demo_p_ctx_2b.ts`, `scripts/demo_p_fleet_conn_1.ts`, `scripts/demo_p_kgpack_5.ts`, `scripts/demo_p_model_12_window.ts`, `scripts/demo_p_preview_6b.ts`, `scripts/demo_p_preview_6c.ts`, `scripts/demo_p_recover_1_renderer.ts`, `scripts/demo_p_ux_jev_1.ts`, `scripts/demo_p_winboot_1.ts`, `scripts/demo_p_winboot_2.ts`, `settings_store.ts`, `skill_studio.ts`, `splash.ts`, `trivia_seed.ts`, `update_loop.ts`, `updater.ts`, `usage_meter.ts`
