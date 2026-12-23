# lucid-api porting notes

Source: `desktop/renderer/bridge.ts`, `ndjson_stream.ts`, `stream_end.ts`, `chat_events.ts` (ADR-R001). The
TypeScript is the specification; quirks are kept and listed below.

## TypeScript copied

Read by `tools/port_drift.ts`; the form is in `docs/parity/README.md`. Each blob is the source in the tree of the
commit in the last column, the one that brought the port in.

| TypeScript source | blob | as of |
|---|---|---|
| `desktop/origin_guard.ts` | `5ae401a4af7e2fba9828e10059fc23bd423c7113` | `fec0a00aa9` |
| `desktop/renderer/bridge.ts` | `8e6b31c972fd685f833cd2a71691789c192bc470` | `525d3fcd93` |
| `desktop/renderer/chat_events.ts` | `74d40ece242d8f1239057d022fd7f23f3ec28790` | `fec0a00aa9` |
| `desktop/renderer/ndjson_stream.ts` | `a5fbca8794bf5c4cf77ae0f9c7f5194b2b1a9cc0` | `525d3fcd93` |
| `desktop/renderer/stream_end.ts` | `66f3c80f249110f3aa92a923625ea7ed14e28230` | `fec0a00aa9` |

## HTTP crate

`reqwest` 0.13 with `default-features = false`: MIT or Apache-2.0, no TLS, no proxy lookups (`no_proxy()`), only
hyper, hyper-util and tokio underneath. The client is loopback HTTP/1.1 only, so the TLS, HTTP/2, cookie and
charset features are left out. Raw `hyper` would save little (reqwest is a thin layer over it at this feature set)
and cost a hand-written pool, timeouts and redirect policy. `ureq` is blocking, and the UI thread must never block.
`tokio-util` supplies `CancellationToken`, the Rust form of the Stop `AbortSignal`. `uuid` v4 replaces
`crypto.randomUUID()` for the chat request id.

## Transport

- Every request goes to `http://127.0.0.1:<port>`, so the Host header is one the engine's `isAllowedRequest`
  accepts. A POST sends `content-type: application/json` and `origin: http://127.0.0.1:<port>`, as the renderer's
  same-origin `fetch` does. Tests run every request through a Rust copy of `isAllowedRequest` that is checked
  against 1,440 golden cases exported from `desktop/origin_guard.ts` (`native/fixtures/lucid-api/`).
- The token is `x-lucid-token`, sent only when non-empty (`authHeaders`). Under Electron the renderer got it over
  `lucid:token` IPC from main (`main.ts:1126`), which minted it and handed it to the engine as `LUCID_MAIN_TOKEN`.
  The Rust app is main: it mints the token, gives it to the engine and to `Client::new`.
- Unknown JSON fields are ignored everywhere; unknown event types arrive as `ChatEvent::Other` with their JSON;
  unknown enum values (`UserRole`, `AttributionSource`) read as `Unknown`.

## Deliberate differences (flagged)

- `getData`/`post` return `null` on every failure. `Client::get_data`/`post_data` return `Result<Option<T>>` with a
  typed `ApiError`; `.ok().flatten()` is the old behavior. Like the original they do not check the HTTP status.
- `ndjson_stream.ts` catches an exception thrown by `onEvent`/`onRecovery` and keeps reading. Rust callbacks cannot
  throw; a panic in one is a bug and propagates.
- A known event type whose fields do not match (`{"type":"token"}` without `text`) becomes `ChatEvent::Other`
  instead of being passed on as a malformed `token`.
- The headers thunk (`opts.headers`) that re-reads the token per attempt is not ported: the token is fixed per launch.
- `chatStatus` throws when `data` or `sessionId` is missing; `Chat::status` reads a missing `data` as no turn and a
  missing `sessionId` as `None`. The engine always sends both (`dev.ts` `/api/chat/status`).
- `ChatEvent::Error` is typed although `chat_events.ts` has no `error` member: the engine sends `{ type: "error",
  message }` (`dev.ts` `/api/chat` attachment refusal) and `TERMINAL_EVENT_TYPES` names it.
- Redirects are not followed (`fetch` follows them). The engine's API routes never redirect, and a followed redirect
  would carry `x-lucid-token` to wherever it points.
- Enums the engine may extend read an unknown value as `Unknown`. Sending one fails with `ApiError::Decode`
  before any request (`Client::post`): the engine does not refuse an unknown word, it picks a default (Agent mode
  for an unknown composer mode). It never panics.
- `jobsList` returns `Result<Option<T>>`, so a list the client cannot read never looks like "no jobs".
- Half emoji (`\ud83d`) in any reply reads as U+FFFD, as the renderer shows it.
- URLs that carry the token as `?t=` (`/api/worlds/export`, `/api/kgw/asset`, `/api/preview/serve`) are built
  by free functions that take the token from the caller (`world_export_url`, `kgw_asset_url`,
  `preview_serve_url`); `Client` exposes no token accessor.
- Some creator calls (`creator_generate_image`, `creator_store_artifact`, `creator_build_sheet`,
  `creator_build_gif`, `creator_editor_*`) return `ApiError::Refused` for `{ ok: false, error }` where the TS
  returns that object; the error text is the same.

## Quirks kept

- After a turn ends, `cancelChat` still names the last turn (`chatIdentity` is not cleared by the reader's
  `finally`); `Chat::cancel` does the same. `ChatStop` (from `Chat::begin_prompt` or `Chat::begin_attach`) is
  stricter: it names one turn for good, so a Stop that arrives late never cancels the next turn.
- `streamNdjson` with no reattach path has no idle deadline at all (a wedged engine holds the read until Stop).
- A settings POST refused by policy answers `{ ok: false, error, data }`; `post` keeps only `data`, so the refusal
  words are dropped. `update_settings` keeps that.
- `/api/chat/status` answers `{ data }` with no `ok`; the client reads `data` the same way.
- The NDJSON line buffer and JSON bodies have no size cap, as in the original; the peer is the loopback engine.

## Route families

One module per family under `src/`; `settings`, `chat` and `health` predate them. A family owns every method whose first route has one of its prefixes.

## bridge.ts exports

Types are `ported` when the family that returns them defines a Rust type of the same name, `n/a` when only the renderer uses them.

| bridge.ts | Rust | Status |
| --- | --- | --- |
| `AccountsSnapshot` | `providers::AccountsSnapshot` | ported |
| `AgentFolderView` | `agents::AgentFolderView` | ported |
| `AgentRunReply` | `agents::AgentRunReply` | ported |
| `AgentTemplateInfo` | `agents::AgentTemplateInfo` | ported |
| `AgentsInitResult` | `workspace::AgentsInitResult` | ported |
| `ApprovalScope` | `fleet::ApprovalScope` | ported |
| `ArchivePolicyState` | `sessions::ArchivePolicyState` | ported |
| `ArchivePolicyView` | `sessions::ArchivePolicy` | ported |
| `ArchiveRunView` | `sessions::ArchiveRun` | ported |
| `Attribution` | `settings::Attribution` | ported |
| `AuthStatus` | `providers::AuthStatus` | ported |
| `Automation` | `agents::Automation` | ported |
| `AutomationSpec` | `agents::AutomationSpec` | ported |
| `BlockRecord` | `security::BlockRecord` | ported |
| `BrowserRelayInstallView` | `remote::BrowserRelayInstallView` | ported |
| `BrowserRelayStatusView` | `remote::BrowserRelayStatusView` | ported |
| `BrowserStatusView` | `remote::BrowserStatusView` | ported |
| `BuildInfoView` | `app::BuildInfo` | ported |
| `Cadence` | `agents::Cadence` | ported |
| `CheckerModelInfo` | `providers::CheckerModelInfo` | ported |
| `CodeActivity` | `app::CodeActivity` | ported |
| `CodeGraphView` | `knowledge::CodeGraphView` | ported |
| `CollabBindAddress` | nested rows kept as `serde_json::Value` in `remote::CollabRelayServeStatus.addresses` | n/a |
| `CollabGuestFrame` | `remote::CollabGuestFrame` | ported |
| `CollabP2PConfig` | `remote::CollabP2PConfig` | ported |
| `CollabParticipantView` | `remote::CollabParticipant` | ported |
| `CollabRelay` | `remote::CollabRelay` | ported |
| `CollabRelayServeStatus` | `remote::CollabRelayServeStatus` | ported |
| `CollabSessionHeaderView` | `remote::CollabSessionHeader` | ported |
| `CollabShareStatus` | `remote::CollabShareStatus` | ported |
| `ConfigOption` | `providers::ConfigOption` | ported |
| `CreatorArtifactView` | `creator::CreatorArtifactView` | ported |
| `CreatorAvatarRenderInput` | `creator::CreatorAvatarRenderInput` | ported |
| `CreatorCall` | `creator::CreatorCall` | ported |
| `CreatorGenerateInput` | `creator::CreatorGenerateInput` | ported |
| `CreatorLibraryOp` | `creator::CreatorLibraryOp` | ported |
| `CreatorModelView` | `creator::CreatorModelView` | ported |
| `CredMetaView` | `lucid-shell`: credential IPC of `window.lucid`, no engine route | n/a |
| `DevView` | `workspace::DevView` | ported |
| `EditorReadResult` | `creator::EditorReadResult` | ported |
| `EditorSaveResult` | `creator::EditorSaveResult` | ported |
| `EgressPostureView` | `skills::EgressPostureView` | ported |
| `ElevenVoiceView` | `voice::ElevenVoiceView` | ported |
| `EmbeddingsConfigView` | `personal::EmbeddingsConfigView` | ported |
| `EvalReportResult` | `agents::EvalReportResult` | ported |
| `EvalReportTurn` | `agents::EvalReportTurn` | ported |
| `ExportEvent` | `personal::ExportEvent` | ported |
| `ExportSummary` | `personal::ExportSummary` | ported |
| `FleetGoalReply` | `fleet::FleetGoalReply` | ported |
| `FleetStatusView` | `fleet::FleetStatusView` | ported |
| `FsList` | `workspace::FsList` | ported |
| `GoalDial` | `agents::GoalDial` | ported |
| `GoalOpts` | `agents::GoalOpts` | ported |
| `GraphEdge` | `knowledge::GraphEdge` | ported |
| `GraphFact` | `personal::GraphFact` | ported |
| `GraphNode` | `knowledge::GraphNode` | ported |
| `HeadroomStatus` | `providers::HeadroomStatus` | ported |
| `HistoryExportScope` | `personal::ExportScope` | ported |
| `HistoryExportView` | `sessions::HistoryExport` | ported |
| `HistoryImportView` | `sessions::HistoryImport` | ported |
| `HistoryTransferInfo` | `sessions::HistoryTransferInfo` | ported |
| `ImageEditView` | `creator::ImageEditView` | ported |
| `InstalledPluginView` | `skills::InstalledPluginView` | ported |
| `IntelNewsView` | `app::IntelNews` | ported |
| `InterjectResult` | `fleet::InterjectResult` | ported |
| `JudgmentView` | `agents::JudgmentView` | ported |
| `KbBatchResultView` | `knowledge::KbBatchResultView` | ported |
| `KbBlockedView` | `knowledge::KbBlockedView` | ported |
| `KbGraphView` | `knowledge::KbGraphView` | ported |
| `KbIngestJobView` | `knowledge::KbIngestJobView` | ported |
| `KbIngestResultView` | `knowledge::KbIngestResultView` | ported |
| `KbIngestStartView` | `knowledge::KbIngestStartView` | ported |
| `KbLinkView` | `knowledge::KbLinkView` | ported |
| `KbPackExportView` | `knowledge::KbPackExportView` | ported |
| `KbPackImportView` | `knowledge::KbPackImportView` | ported |
| `KbPageMetadataView` | `knowledge::KbPageMetadataView` | ported |
| `KbPageView` | `knowledge::KbPageView` | ported |
| `KbRetrieveResultView` | `knowledge::KbRetrieveResultView` | ported |
| `KbRetrievedItemView` | `knowledge::KbRetrievedItemView` | ported |
| `KeyVaultStatus` | `providers::KeyVaultStatus` | ported |
| `KgDeviceReply` | `lucid-shell`: device unlock IPC of `window.lucid`, no engine route | n/a |
| `KgDeviceStatus` | `lucid-shell`: device unlock IPC of `window.lucid`, no engine route | n/a |
| `KgListItemView` | `knowledge::KgListItemView` | ported |
| `KgListView` | `knowledge::KgListView` | ported |
| `KgwSystemView` | `knowledge::KgwSystemView` | ported |
| `LaneEvent` | `fleet::LaneEvent` | ported |
| `LaneImage` | `fleet::LaneImage` | ported |
| `LaneStatus` | `fleet::LaneStatus` | ported |
| `LaneToolCode` | `fleet::LaneToolCode` | ported |
| `LaneView` | `fleet::LaneView` | ported |
| `LoopRunRecord` | `agents::LoopRunRecord` | ported |
| `LoopRunStats` | `agents::LoopRunStats` | ported |
| `LoopScopes` | `agents::LoopScopes` | ported |
| `LucidBridge` | the TS interface itself; its methods are the rows below | n/a |
| `ManagedPolicy` | `security::ManagedPolicy` | ported |
| `McpCatalogTool` | `agents::McpCatalogTool` | ported |
| `McpServerStatus` | `skills::McpServerStatus` | ported |
| `MemorySnapshot` | `personal::MemorySnapshot` | ported |
| `ModeOption` | `providers::ModeOption` | ported |
| `ModeState` | `providers::ModeState` | ported |
| `ModelOption` | `providers::ModelOption` | ported |
| `ModelUsage` | `providers::ModelUsage` | ported |
| `NetDiagView` | `workspace::NetDiagView` | ported |
| `NetEventView` | `workspace::NetEventView` | ported |
| `NetSocketView` | `workspace::NetSocketView` | ported |
| `OauthLoginWarning` | `providers::OauthLoginWarning` | ported |
| `OfferedAddonView` | `skills::OfferedAddonView` | ported |
| `OmpCommand` | `agents::OmpCommand` | ported |
| `PersonalGraphData` | `personal::PersonalGraphData` | ported |
| `PersonalImportEstimate` | `personal::PersonalImportEstimate` | ported |
| `PersonalImportJob` | `personal::PersonalImportJob` | ported |
| `PersonalImportResult` | `personal::PersonalImportResult` | ported |
| `PersonalImportStart` | `personal::PersonalImportStart` | ported |
| `PersonalScopeView` | `personal::PersonalScope` | ported |
| `PersonalStatus` | `personal::PersonalStatus` | ported |
| `PickFolderOpts` | `workspace::PickFolderOpts` | ported |
| `PluginActionView` | `skills::PluginActionView` | ported |
| `PluginFileInspectView` | `skills::PluginFileInspectView` | ported |
| `PluginGate` | `skills::PluginGate` | ported |
| `PluginHealthItem` | `skills::PluginHealthItem` | ported |
| `PluginHealthView` | `skills::PluginHealthView` | ported |
| `PluginInstallView` | `skills::PluginInstallView` | ported |
| `PluginKind` | `skills::PluginKind` | ported |
| `PluginLicenseView` | `skills::PluginLicenseView` | ported |
| `PluginRepairView` | `skills::PluginRepairView` | ported |
| `PluginStartView` | `skills::PluginStartView` | ported |
| `PluginState` | `skills::PluginState` | ported |
| `PluginsListView` | `skills::PluginsListView` | ported |
| `PreflightResult` | `agents::PreflightResult` | ported |
| `PreflightSpec` | `agents::PreflightSpec` | ported |
| `ProbedLimit` | `providers::ProbedLimit` | ported |
| `ProfileSettings` | `ProfileSettings` | ported |
| `ProviderAuth` | `providers::ProviderAuth` | ported |
| `ProviderFieldAuth` | `providers::ProviderFieldAuth` | ported |
| `ReadinessCheck` | `agents::ReadinessCheck` | ported |
| `ReadinessReport` | `agents::ReadinessReport` | ported |
| `ReleaseCleanupView` | `workspace::ReleaseCleanupView` | ported |
| `RemoteAgentStatus` | `agents::RemoteAgentStatus` | ported |
| `ReportEntry` | `security::ReportEntry` | ported |
| `ReportRepo` | `security::ReportRepo` | ported |
| `ReportRepoSelection` | `security::ReportRepoSelection` | ported |
| `ResultWindowView` | `providers::ResultWindowView` | ported |
| `ResumableLoop` | `agents::ResumableLoop` | ported |
| `RunStats` | `agents::RunStats` | ported |
| `RuntimeFolderView` | `security::RuntimeFolder` | ported |
| `SandboxBlockView` | nested rows kept as `serde_json::Value` in `security::SandboxStatus.egress_blocks` | n/a |
| `SandboxControlView` | `security::SandboxControl` | ported |
| `SandboxGrantView` | `security::SandboxGrant` | ported |
| `SandboxStateView` | `security::SandboxState` | ported |
| `SandboxStatusView` | `security::SandboxStatus` | ported |
| `SecuritySnapshot` | `security::SecuritySnapshot` | ported |
| `SessionInfo` | `sessions::SessionInfo` | ported |
| `SessionList` | `sessions::SessionList` | ported |
| `SessionSearch` | `sessions::SessionSearch` | ported |
| `SessionSwitchResult` | `sessions::SessionSwitch` | ported |
| `SignInCopy` | `providers::SignInCopy` | ported |
| `SkillCandidateView` | `skills::SkillCandidateView` | ported |
| `SkillImportResult` | `skills::SkillImportResult` | ported |
| `SkillInspectView` | `skills::SkillInspectView` | ported |
| `SkillRemoveView` | `skills::SkillRemoveView` | ported |
| `SkillRescanView` | `skills::SkillRescanView` | ported |
| `SkillResourceView` | `skills::SkillResourceView` | ported |
| `SkillScanView` | `skills::SkillScanView` | ported |
| `SkillStudioAnalyzeView` | `skills::SkillStudioAnalyzeView` | ported |
| `SkillView` | `skills::SkillView` | ported |
| `SpecRevisionSummary` | `agents::SpecRevisionSummary` | ported |
| `StagedLanePromptView` | `fleet::StagedLanePromptView` | ported |
| `TimelineEntry` | `fleet::TimelineEntry` | ported |
| `TimelineKind` | `fleet::TimelineKind` | ported |
| `TimelinePage` | `fleet::TimelinePage` | ported |
| `TriviaSeedSources` | `app::TriviaSeedSources` | ported |
| `TriviaSeedView` | `app::TriviaSeed` | ported |
| `TtsEngineView` | `voice::TtsEngineView` | ported |
| `TurnView` | `workspace::TurnView` | ported |
| `UsageLedger` | `providers::UsageLedger` | ported |
| `UserRole` | `UserRole` | ported |
| `VoiceEndpointListView` | `voice::VoiceEndpointListView` | ported |
| `VoiceEndpointView` | `voice::VoiceEndpointView` | ported |
| `VoiceListView` | `voice::VoiceListView` | ported |
| `VoiceSettingsView` | `voice::VoiceSettingsView` | ported |
| `WhisperActionView` | `voice::WhisperActionView` | ported |
| `WhisperStatusView` | `voice::WhisperStatusView` | ported |
| `WhisperTierView` | `voice::WhisperTierView` | ported |
| `WhitelistEntryView` | `skills::WhitelistEntryView` | ported |
| `WireFrameView` | `creator::WireFrameView` | ported |
| `WorkspaceInfo` | `workspace::WorkspaceInfo` | ported |
| `WorkspaceProfile` | `workspace::WorkspaceSetupProfile` | ported |
| `WorkspacePurpose` | `workspace::WorkspacePurpose` | ported |
| `authHeaders` | `Client` (private `authed`): token header on every call | ported |
| `bridge` | the TS object itself; replaced by `Client` | n/a |
| `saveNativeSkillOverrides` | `skills`: `save_native_skill_overrides` | ported |

## bridge object methods

| `bridge.<method>` | Family | First route | Rust | Status |
| --- | --- | --- | --- | --- |
| `accountAdd` | providers | `providers`: `account_add` | ported |
| `accountAfterLimit` | providers | `providers`: `account_after_limit` | ported |
| `accountRemove` | providers | `providers`: `account_remove` | ported |
| `accountRename` | providers | `providers`: `account_rename` | ported |
| `accountSwitch` | providers | `providers`: `account_switch` | ported |
| `accounts` | providers | `providers`: `accounts` | ported |
| `addReportRepo` | security | `security`: `add_report_repo` | ported |
| `agentDelete` | agents | `agents`: `agent_delete` | ported |
| `agentExport` | agents | `agents`: `agent_export` | ported |
| `agentFolderCancel` | agents | `agents`: `agent_folder_cancel` | ported |
| `agentFolderChange` | agents | `agents`: `agent_folder_change` | ported |
| `agentFolderProgress` | agents | `agents`: `agent_folder_progress` | ported |
| `agentHistory` | agents | `agents`: `agent_history` | ported |
| `agentHistoryRestore` | agents | `agents`: `agent_history_restore` | ported |
| `agentImport` | agents | `agents`: `agent_import` | ported |
| `agentList` | agents | `agents`: `agent_list` | ported |
| `agentLoad` | agents | `agents`: `agent_load` | ported |
| `agentMcpTools` | agents | `agents`: `agent_mcp_tools` | ported |
| `agentN8nExport` | agents | `agents`: `agent_n8n_export` | ported |
| `agentN8nPush` | agents | `agents`: `agent_n8n_push` | ported |
| `agentRun` | agents | `agents`: `agent_run` | ported |
| `agentRunApprove` | agents | `agents`: `agent_run_approve` | ported |
| `agentSave` | agents | `agents`: `agent_save` | ported |
| `agentShare` | agents | `agents`: `agent_share` | ported |
| `agentTalk` | knowledge | `knowledge`: `agent_talk` | ported |
| `agentTemplateUse` | agents | `agents`: `agent_template_use` | ported |
| `agentTemplates` | agents | `agents`: `agent_templates` | ported |
| `agentTrace` | agents | `agents`: `agent_trace` | ported |
| `agentTraces` | agents | `agents`: `agent_traces` | ported |
| `agentTrust` | agents | `agents`: `agent_trust` | ported |
| `agentsInit` | workspace | `workspace`: `agents_init` | ported |
| `applyPersona` | providers | `providers`: `apply_persona` | ported |
| `arcadeGames` | app | `app`: `arcade_games` | ported |
| `archiveNow` | sessions | `sessions`: `archive_now` | ported |
| `archivePolicy` | sessions | `sessions`: `archive_policy` | ported |
| `archiveSession` | sessions | `sessions`: `archive_session` | ported |
| `archivedSessions` | sessions | `sessions`: `archived_sessions` | ported |
| `askLucid` | sessions | `sessions`: `ask_lucid` | ported |
| `askLucidWarm` | sessions | `sessions`: `ask_lucid_warm` | ported |
| `asksage` | providers | `providers`: `asksage` | ported |
| `asksageDatasets` | providers | `providers`: `asksage_datasets` | ported |
| `asksagePersonas` | providers | `providers`: `asksage_personas` | ported |
| `asksageTokens` | providers | `providers`: `asksage_tokens` | ported |
| `attachChat` | sessions | `/api/chat/attach` | `Chat::attach` | ported |
| `attachmentDescribe` | sessions | `sessions`: `attachment_describe` | ported |
| `attachmentPolicy` | sessions | `sessions`: `attachment_policy` | ported |
| `attachmentRemove` | sessions | `sessions`: `attachment_remove` | ported |
| `attachmentStage` | sessions | `sessions`: `attachment_stage` | ported |
| `auth` | providers | `providers`: `auth` | ported |
| `automationCreate` | agents | `agents`: `automation_create` | ported |
| `automationDelete` | agents | `agents`: `automation_delete` | ported |
| `automationEnable` | agents | `agents`: `automation_enable` | ported |
| `automationRun` | agents | `agents`: `automation_run` | ported |
| `automations` | agents | `agents`: `automations` | ported |
| `browserClose` | remote | `remote`: `browser_close` | ported |
| `browserRelayInstall` | remote | `remote`: `browser_relay_install` | ported |
| `browserRelayStatus` | remote | `remote`: `browser_relay_status` | ported |
| `browserShot` | remote | `remote`: `browser_shot` | ported |
| `browserStatus` | remote | `remote`: `browser_status` | ported |
| `browserStop` | remote | `remote`: `browser_stop` | ported |
| `buddySuggest` | knowledge | `knowledge`: `buddy_suggest` | ported |
| `budget` | providers | `providers`: `budget` | ported |
| `buildInfo` | app | `app`: `build_info` | ported |
| `cachePreviewShot` | workspace | `workspace`: `cache_preview_shot` | ported |
| `canRevealPath` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `canShowInFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `cancelChat` | sessions | `/api/chat/cancel` | `Chat::cancel` | ported |
| `cancelGoal` | agents | `agents`: `cancel_goal` | ported |
| `capturePreview` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `chatBackground` | sessions | `sessions`: `chat_background` | ported |
| `chatStatus` | sessions | `/api/chat/status` | `Chat::status` | ported |
| `checkerModel` | providers | `providers`: `checker_model` | ported |
| `chinaAck` | security | `security`: `china_ack` | ported |
| `chosenModel` | providers | `providers`: `chosen_model` | ported |
| `clearActiveSkill` | skills | `skills`: `clear_active_skill` | ported |
| `clearIngestSessions` | sessions | `sessions`: `clear_ingest_sessions` | ported |
| `cloneWorkspace` | workspace | `workspace`: `clone_workspace` | ported |
| `codeActivity` | app | `app`: `code_activity` | ported |
| `codeGraph` | knowledge | `knowledge`: `code_graph` | ported |
| `codeGraphAgent` | knowledge | `knowledge`: `code_graph_agent` | ported |
| `codeGraphIngest` | knowledge | `knowledge`: `code_graph_ingest` | ported |
| `collabAudit` | remote | `remote`: `collab_audit` | ported |
| `collabAuthorizeConnect` | remote | `remote`: `collab_authorize_connect` | ported |
| `collabBroadcastPreview` | remote | `remote`: `collab_broadcast_preview` | ported |
| `collabGuestAbort` | remote | `remote`: `collab_guest_abort` | ported |
| `collabGuestInbox` | remote | `remote`: `collab_guest_inbox` | ported |
| `collabGuestSendPrompt` | remote | `remote`: `collab_guest_send_prompt` | ported |
| `collabGuestSetModel` | remote | `remote`: `collab_guest_set_model` | ported |
| `collabGuestSetWorkspace` | remote | `remote`: `collab_guest_set_workspace` | ported |
| `collabJoin` | remote | `remote`: `collab_join` | ported |
| `collabLeave` | remote | `remote`: `collab_leave` | ported |
| `collabP2PConfig` | remote | `/api/collab/p2p` | `remote`: `collab_p2p_config` | ported |
| `collabPushToken` | remote | `remote`: `collab_push_token` | ported |
| `collabRelayServe` | remote | `remote`: `collab_relay_serve` | ported |
| `collabRelayServeStatus` | remote | `remote`: `collab_relay_serve_status` | ported |
| `collabSetP2P` | remote | `/api/collab/p2p` | `remote`: `collab_set_p2p` | ported |
| `collabSetRelay` | remote | `remote`: `collab_set_relay` | ported |
| `collabStart` | remote | `remote`: `collab_start` | ported |
| `collabStatus` | remote | `remote`: `collab_status` | ported |
| `collabStop` | remote | `remote`: `collab_stop` | ported |
| `commands` | agents | `agents`: `commands` | ported |
| `config` | providers | `providers`: `config` | ported |
| `creatorArtifactData` | creator | `creator`: `creator_artifact_data` | ported |
| `creatorArtifacts` | creator | `creator`: `creator_artifacts` | ported |
| `creatorAvatarJob` | creator | `creator`: `creator_avatar_job` | ported |
| `creatorAvatarRender` | creator | `creator`: `creator_avatar_render` | ported |
| `creatorAvatarTemplates` | creator | `creator`: `creator_avatar_templates` | ported |
| `creatorBuildGif` | creator | `creator`: `creator_build_gif` | ported |
| `creatorBuildSheet` | creator | `creator`: `creator_build_sheet` | ported |
| `creatorCadArtifact` | creator | `creator`: `creator_cad_artifact` | ported |
| `creatorCadInspect` | creator | `creator`: `creator_cad_inspect` | ported |
| `creatorCadModel` | creator | `creator`: `creator_cad_model` | ported |
| `creatorCancelJob` | creator | `creator`: `creator_cancel_job` | ported |
| `creatorDriftCall` | creator | `creator`: `creator_drift_call` | ported |
| `creatorDriftLibrary` | creator | `creator`: `creator_drift_library` | ported |
| `creatorDriftStatus` | creator | `creator`: `creator_drift_status` | ported |
| `creatorEditorAlign` | creator | `creator`: `creator_editor_align` | ported |
| `creatorEditorOpen` | creator | `creator`: `creator_editor_open` | ported |
| `creatorEditorSave` | creator | `creator`: `creator_editor_save` | ported |
| `creatorEndpoint` | creator | `creator`: `creator_endpoint` | ported |
| `creatorGenerateImage` | creator | `creator`: `creator_generate_image` | ported |
| `creatorHyperframesRender` | creator | `creator`: `creator_hyperframes_render` | ported |
| `creatorImportMailbox` | creator | `creator`: `creator_import_mailbox` | ported |
| `creatorLibrary` | creator | `creator`: `creator_library` | ported |
| `creatorMixerRender` | creator | `creator`: `creator_mixer_render` | ported |
| `creatorMixerTracks` | creator | `creator`: `creator_mixer_tracks` | ported |
| `creatorModels` | creator | `creator`: `creator_models` | ported |
| `creatorOpenfilmJob` | creator | `creator`: `creator_openfilm_job` | ported |
| `creatorOpenfilmLook` | creator | `creator`: `creator_openfilm_look` | ported |
| `creatorOpenfilmRender` | creator | `creator`: `creator_openfilm_render` | ported |
| `creatorProbe` | creator | `creator`: `creator_probe` | ported |
| `creatorRender` | creator | `creator`: `creator_render` | ported |
| `creatorResources` | creator | `creator`: `creator_resources` | ported |
| `creatorStoreArtifact` | creator | `creator`: `creator_store_artifact` | ported |
| `creatorStudio` | creator | `creator`: `creator_studio` | ported |
| `creatorTarget` | creator | `creator`: `creator_target` | ported |
| `creatorTrackAudio` | creator | `creator`: `creator_track_audio` | ported |
| `credDelete` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credEncryptionAvailable` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credList` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credRotate` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credRotateFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credStore` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credStoreFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `deleteSession` | sessions | `sessions`: `delete_session` | ported |
| `designAckOps` | creator | `creator`: `design_ack_ops` | ported |
| `designDoc` | creator | `creator`: `design_doc` | ported |
| `designExport` | creator | `creator`: `design_export` | ported |
| `designPullOps` | creator | `creator`: `design_pull_ops` | ported |
| `designPushState` | creator | `creator`: `design_push_state` | ported |
| `detachChat` | sessions | `(client only)` | `Chat::detach` | ported |
| `dev` | workspace | `workspace`: `dev` | ported |
| `editorRead` | creator | `creator`: `editor_read` | ported |
| `editorSave` | creator | `creator`: `editor_save` | ported |
| `embeddingsConfig` | personal | `personal`: `embeddings_config` | ported |
| `embeddingsReindex` | personal | `personal`: `embeddings_reindex` | ported |
| `embeddingsTest` | personal | `personal`: `embeddings_test` | ported |
| `engineProbe` | fleet | `fleet`: `engine_probe` | ported |
| `engineeringBrief` | security | `security`: `engineering_brief` | ported |
| `engineeringBriefAudio` | security | `security`: `engineering_brief_audio` | ported |
| `engineeringBriefCkl` | security | `security`: `engineering_brief_ckl` | ported |
| `engineeringBriefPoam` | security | `security`: `engineering_brief_poam` | ported |
| `evalReport` | agents | `agents`: `eval_report` | ported |
| `evalRollup` | agents | `agents`: `eval_rollup` | ported |
| `explainCommand` | app | `app`: `explain_command` | ported |
| `exportHistory` | sessions | `sessions`: `export_history` | ported |
| `figmaImport` | creator | `creator`: `figma_import` | ported |
| `fleetAnswer` | fleet | `fleet`: `fleet_answer` | ported |
| `fleetAuto` | fleet | `fleet`: `fleet_auto` | ported |
| `fleetBoardAgents` | fleet | `fleet`: `fleet_board_agents` | ported |
| `fleetBoardCreate` | fleet | `fleet`: `fleet_board_create` | ported |
| `fleetBoardLayout` | fleet | `fleet`: `fleet_board_layout` | ported |
| `fleetBoardMove` | fleet | `fleet`: `fleet_board_move` | ported |
| `fleetBoardRemove` | fleet | `fleet`: `fleet_board_remove` | ported |
| `fleetBoardRename` | fleet | `fleet`: `fleet_board_rename` | ported |
| `fleetBoards` | fleet | `fleet`: `fleet_boards` | ported |
| `fleetBoardsPrune` | fleet | `fleet`: `fleet_boards_prune` | ported |
| `fleetCancel` | fleet | `fleet`: `fleet_cancel` | ported |
| `fleetDemote` | fleet | `fleet`: `fleet_demote` | ported |
| `fleetDrain` | fleet | `fleet`: `fleet_drain` | ported |
| `fleetGoal` | fleet | `fleet`: `fleet_goal` | ported |
| `fleetGoalControl` | fleet | `fleet`: `fleet_goal_control` | ported |
| `fleetGoalCriterion` | fleet | `fleet`: `fleet_goal_criterion` | ported |
| `fleetGoalSet` | fleet | `fleet`: `fleet_goal_set` | ported |
| `fleetPromote` | fleet | `fleet`: `fleet_promote` | ported |
| `fleetPromoted` | fleet | `fleet`: `fleet_promoted` | ported |
| `fleetPrompt` | fleet | `fleet`: `fleet_prompt` | ported |
| `fleetQueueAdd` | fleet | `fleet`: `fleet_queue_add` | ported |
| `fleetQueueMove` | fleet | `fleet`: `fleet_queue_move` | ported |
| `fleetQueuePeek` | fleet | `fleet`: `fleet_queue_peek` | ported |
| `fleetQueueRemove` | fleet | `fleet`: `fleet_queue_remove` | ported |
| `fleetQueueTake` | fleet | `fleet`: `fleet_queue_take` | ported |
| `fleetRemove` | fleet | `fleet`: `fleet_remove` | ported |
| `fleetRespawn` | fleet | `fleet`: `fleet_respawn` | ported |
| `fleetRetry` | fleet | `fleet`: `fleet_retry` | ported |
| `fleetReview` | fleet | `fleet`: `fleet_review` | ported |
| `fleetReviewSend` | fleet | `fleet`: `fleet_review_send` | ported |
| `fleetSetModel` | fleet | `fleet`: `fleet_set_model` | ported |
| `fleetSpawn` | fleet | `fleet`: `fleet_spawn` | ported |
| `fleetStatus` | fleet | `fleet`: `fleet_status` | ported |
| `fleetStop` | fleet | `fleet`: `fleet_stop` | ported |
| `fleetTaskAdd` | fleet | `fleet`: `fleet_task_add` | ported |
| `fleetTaskCancel` | fleet | `fleet`: `fleet_task_cancel` | ported |
| `fleetTaskCheck` | fleet | `fleet`: `fleet_task_check` | ported |
| `fleetTranscript` | fleet | `fleet`: `fleet_transcript` | ported |
| `fleetWatch` | fleet | `fleet`: `fleet_watch` | ported |
| `getSettings` | settings | `/api/settings` | `Client::settings` | ported |
| `guides` | app | `app`: `guides` | ported |
| `headroom` | providers | `providers`: `headroom` | ported |
| `health` | fleet | `/api/session-health` | `Client::session_health` | ported |
| `healthTick` | fleet | `/api/session-health/tick` | `Client::health_tick` | ported |
| `historyTransferInfo` | sessions | `sessions`: `history_transfer_info` | ported |
| `imageEdit` | creator | `creator`: `image_edit` | ported |
| `imageModels` | creator | `creator`: `image_models` | ported |
| `importHistory` | sessions | `sessions`: `import_history` | ported |
| `incidentReport` | fleet | `fleet`: `incident_report` | ported |
| `incidentSeen` | fleet | `fleet`: `incident_seen` | ported |
| `incidentUpdate` | fleet | `fleet`: `incident_update` | ported |
| `incidents` | fleet | `fleet`: `incidents` | ported |
| `intelNews` | app | `app`: `intel_news` | ported |
| `interject` | fleet | `fleet`: `interject` | ported |
| `isElectron` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `jobsCreate` | app | `app`: `jobs_create` | ported |
| `jobsDelete` | app | `app`: `jobs_delete` | ported |
| `jobsExternalWake` | app | `app`: `jobs_external_wake` | ported |
| `jobsList` | app | `app`: `jobs_list` | ported |
| `jobsRun` | app | `app`: `jobs_run` | ported |
| `jobsTargets` | app | `app`: `jobs_targets` | ported |
| `jobsUpdate` | app | `app`: `jobs_update` | ported |
| `judgment` | agents | `agents`: `judgment` | ported |
| `judgmentResetBans` | agents | `agents`: `judgment_reset_bans` | ported |
| `kbActivate` | knowledge | `knowledge`: `kb_activate` | ported |
| `kbCounts` | knowledge | `knowledge`: `kb_counts` | ported |
| `kbCreate` | knowledge | `knowledge`: `kb_create` | ported |
| `kbGraph` | knowledge | `knowledge`: `kb_graph` | ported |
| `kbIngest` | knowledge | `knowledge`: `kb_ingest` | ported |
| `kbIngestBatch` | knowledge | `knowledge`: `kb_ingest_batch` | ported |
| `kbIngestCancel` | knowledge | `knowledge`: `kb_ingest_cancel` | ported |
| `kbIngestStatus` | knowledge | `knowledge`: `kb_ingest_status` | ported |
| `kbList` | knowledge | `knowledge`: `kb_list` | ported |
| `kbPackExport` | knowledge | `knowledge`: `kb_pack_export` | ported |
| `kbPackImport` | knowledge | `knowledge`: `kb_pack_import` | ported |
| `kbPackInstallFromUrl` | knowledge | `knowledge`: `kb_pack_install_from_url` | ported |
| `kbPage` | knowledge | `knowledge`: `kb_page` | ported |
| `kbRename` | knowledge | `knowledge`: `kb_rename` | ported |
| `kbRetrieve` | knowledge | `knowledge`: `kb_retrieve` | ported |
| `kgDeviceAuto` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceEnroll` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceForget` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceStatus` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceUnlock` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgwAssetRemove` | knowledge | `knowledge`: `kgw_asset_remove` | ported |
| `kgwAssetUpload` | knowledge | `knowledge`: `kgw_asset_upload` | ported |
| `kgwAssetUrl` | knowledge | `knowledge`: `kgw_asset_url` | ported |
| `kgwAssets` | knowledge | `knowledge`: `kgw_assets` | ported |
| `kgwChatFile` | knowledge | `knowledge`: `kgw_chat_file` | ported |
| `kgwCommit` | knowledge | `knowledge`: `kgw_commit` | ported |
| `kgwDraft` | knowledge | `knowledge`: `kgw_draft` | ported |
| `kgwGroomActive` | knowledge | `knowledge`: `kgw_groom_active` | ported |
| `kgwGroomCancel` | knowledge | `knowledge`: `kgw_groom_cancel` | ported |
| `kgwGroomCommit` | knowledge | `knowledge`: `kgw_groom_commit` | ported |
| `kgwGroomResult` | knowledge | `knowledge`: `kgw_groom_result` | ported |
| `kgwGroomStart` | knowledge | `knowledge`: `kgw_groom_start` | ported |
| `kgwGroomStatus` | knowledge | `knowledge`: `kgw_groom_status` | ported |
| `kgwMusic` | knowledge | `knowledge`: `kgw_music` | ported |
| `kgwRefine` | knowledge | `knowledge`: `kgw_refine` | ported |
| `kgwSystem` | knowledge | `knowledge`: `kgw_system` | ported |
| `kgwTargets` | knowledge | `knowledge`: `kgw_targets` | ported |
| `lastModel` | providers | `providers`: `last_model` | ported |
| `listDir` | workspace | `workspace`: `list_dir` | ported |
| `localProviderDelete` | providers | `providers`: `local_provider_delete` | ported |
| `localProviderDiscover` | providers | `providers`: `local_provider_discover` | ported |
| `localProviderEnable` | providers | `providers`: `local_provider_enable` | ported |
| `localProviderTest` | providers | `providers`: `local_provider_test` | ported |
| `localProviderUpsert` | providers | `providers`: `local_provider_upsert` | ported |
| `localProvidersList` | providers | `providers`: `local_providers_list` | ported |
| `loopRunStats` | agents | `agents`: `loop_run_stats` | ported |
| `loopScopes` | agents | `agents`: `loop_scopes` | ported |
| `managed` | security | `security`: `managed` | ported |
| `marketAuthClear` | providers | `providers`: `market_auth_clear` | ported |
| `marketAuthGet` | providers | `providers`: `market_auth_get` | ported |
| `marketAuthPut` | providers | `providers`: `market_auth_put` | ported |
| `marketAuthRenew` | providers | `providers`: `market_auth_renew` | ported |
| `marketReceipts` | providers | `providers`: `market_receipts` | ported |
| `marketReceiptsPut` | providers | `providers`: `market_receipts_put` | ported |
| `mcpList` | skills | `skills`: `mcp_list` | ported |
| `mcpRemove` | skills | `skills`: `mcp_remove` | ported |
| `mcpToggle` | skills | `skills`: `mcp_toggle` | ported |
| `mcpUpsert` | skills | `skills`: `mcp_upsert` | ported |
| `meetingDetail` | voice | `voice`: `meeting_detail` | ported |
| `meetingTodoMark` | voice | `voice`: `meeting_todo_mark` | ported |
| `meetings` | voice | `voice`: `meetings` | ported |
| `meetingsPair` | voice | `voice`: `meetings_pair` | ported |
| `memory` | personal | `personal`: `memory` | ported |
| `modelEndpointAdd` | providers | `providers`: `model_endpoint_add` | ported |
| `modelEndpoints` | providers | `providers`: `model_endpoints` | ported |
| `modes` | providers | `providers`: `modes` | ported |
| `mxcPrepare` | security | `security`: `mxc_prepare` | ported |
| `netStatus` | providers | `providers`: `net_status` | ported |
| `newSession` | sessions | `sessions`: `new_session` | ported |
| `oauthCode` | providers | `providers`: `oauth_code` | ported |
| `oauthLogin` | providers | `providers`: `oauth_login` | ported |
| `oauthLoginAccepted` | providers | `providers`: `oauth_login_accepted` | ported |
| `oauthLoginWarning` | providers | `providers`: `oauth_login_warning` | ported |
| `oauthLogout` | providers | `providers`: `oauth_logout` | ported |
| `oauthLogoutAll` | providers | `providers`: `oauth_logout_all` | ported |
| `onKgDeviceUnlocked` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `openExternal` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `openRemoteSpokesAdmin` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pastReport` | agents | `agents`: `past_report` | ported |
| `pastReports` | agents | `agents`: `past_reports` | ported |
| `pathForFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `perCallModel` | providers | `providers`: `per_call_model` | ported |
| `personal` | personal | `personal`: `personal` | ported |
| `personalAiExtract` | personal | `personal`: `personal_ai_extract` | ported |
| `personalChangePassphrase` | personal | `personal`: `personal_change_passphrase` | ported |
| `personalCuiArchive` | personal | `personal`: `personal_cui_archive` | ported |
| `personalCuiDestroy` | personal | `personal`: `personal_cui_destroy` | ported |
| `personalCuiLock` | personal | `personal`: `personal_cui_lock` | ported |
| `personalCuiMigrate` | personal | `personal`: `personal_cui_migrate` | ported |
| `personalCuiSetup` | personal | `personal`: `personal_cui_setup` | ported |
| `personalCuiUnlock` | personal | `personal`: `personal_cui_unlock` | ported |
| `personalEnable` | personal | `personal`: `personal_enable` | ported |
| `personalExportVault` | personal | `personal`: `personal_export_vault` | ported |
| `personalExports` | personal | `personal`: `personal_exports` | ported |
| `personalForget` | personal | `personal`: `personal_forget` | ported |
| `personalGraph` | personal | `personal`: `personal_graph` | ported |
| `personalImport` | personal | `personal`: `personal_import` | ported |
| `personalImportCancel` | personal | `personal`: `personal_import_cancel` | ported |
| `personalImportEstimate` | personal | `personal`: `personal_import_estimate` | ported |
| `personalImportStatus` | personal | `personal`: `personal_import_status` | ported |
| `personalLock` | personal | `personal`: `personal_lock` | ported |
| `personalRelate` | personal | `personal`: `personal_relate` | ported |
| `personalScope` | personal | `personal`: `personal_scope` | ported |
| `personalSetup` | personal | `personal`: `personal_setup` | ported |
| `personalUnlock` | personal | `personal`: `personal_unlock` | ported |
| `personalUnrelate` | personal | `personal`: `personal_unrelate` | ported |
| `pickFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pickFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pickFolderNative` | workspace | `workspace`: `pick_folder_native` | ported |
| `pluginsHealth` | skills | `skills`: `plugins_health` | ported |
| `pluginsInspectFile` | skills | `skills`: `plugins_inspect_file` | ported |
| `pluginsInstallFile` | skills | `skills`: `plugins_install_file` | ported |
| `pluginsInstallFromUrl` | skills | `skills`: `plugins_install_from_url` | ported |
| `pluginsInstallOffered` | skills | `skills`: `plugins_install_offered` | ported |
| `pluginsLicense` | skills | `skills`: `plugins_license` | ported |
| `pluginsList` | skills | `skills`: `plugins_list` | ported |
| `pluginsRestore` | skills | `skills`: `plugins_restore` | ported |
| `pluginsStart` | skills | `skills`: `plugins_start` | ported |
| `pluginsStop` | skills | `skills`: `plugins_stop` | ported |
| `pluginsUninstall` | skills | `skills`: `plugins_uninstall` | ported |
| `preflightAudit` | agents | `agents`: `preflight_audit` | ported |
| `previewEgressAllows` | workspace | `workspace`: `preview_egress_allows` | ported |
| `previewElectronDetect` | workspace | `workspace`: `preview_electron_detect` | ported |
| `previewElectronLaunch` | workspace | `workspace`: `preview_electron_launch` | ported |
| `previewFile` | workspace | `workspace`: `preview_file` | ported |
| `previewImage` | workspace | `workspace`: `preview_image` | ported |
| `previewInspectNext` | workspace | `workspace`: `preview_inspect_next` | ported |
| `previewInspectResult` | workspace | `workspace`: `preview_inspect_result` | ported |
| `previewProbe` | workspace | `workspace`: `preview_probe` | ported |
| `previewProbeInfo` | workspace | `workspace`: `preview_probe_info` | ported |
| `previewServeUrl` | workspace | `workspace`: `preview_serve_url` | ported |
| `rateLimits` | providers | `providers`: `rate_limits` | ported |
| `recoveryRecover` | fleet | `fleet`: `recovery_recover` | ported |
| `recoveryResume` | fleet | `fleet`: `recovery_resume` | ported |
| `recoveryState` | fleet | `fleet`: `recovery_state` | ported |
| `refreshConfig` | providers | `providers`: `refresh_config` | ported |
| `relaunch` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `releaseCleanup` | workspace | `workspace`: `release_cleanup` | ported |
| `releaseCleanupAck` | workspace | `workspace`: `release_cleanup_ack` | ported |
| `reloginRestored` | providers | `providers`: `relogin_restored` | ported |
| `remoteAgentList` | agents | `agents`: `remote_agent_list` | ported |
| `remoteAgentRemove` | agents | `agents`: `remote_agent_remove` | ported |
| `remoteAgentToggle` | agents | `agents`: `remote_agent_toggle` | ported |
| `remoteAgentUpsert` | agents | `agents`: `remote_agent_upsert` | ported |
| `remoteSpokeAct` | remote | `remote`: `remote_spoke_act` | ported |
| `remoteSpokeApprovals` | remote | `remote`: `remote_spoke_approvals` | ported |
| `remoteSpokeDecide` | remote | `remote`: `remote_spoke_decide` | ported |
| `remoteSpokeRecall` | remote | `remote`: `remote_spoke_recall` | ported |
| `remoteSpokeStatus` | remote | `remote`: `remote_spoke_status` | ported |
| `remoteSpokes` | remote | `remote`: `remote_spokes` | ported |
| `removeRecentWorkspace` | workspace | `workspace`: `remove_recent_workspace` | ported |
| `repoChoices` | workspace | `workspace`: `repo_choices` | ported |
| `repoContext` | workspace | `workspace`: `repo_context` | ported |
| `repoGithub` | workspace | `workspace`: `repo_github` | ported |
| `report` | security | `security`: `report` | ported |
| `reportArchive` | security | `security`: `report_archive` | ported |
| `reportDelete` | security | `security`: `report_delete` | ported |
| `reportRepos` | security | `security`: `report_repos` | ported |
| `reportRestore` | security | `security`: `report_restore` | ported |
| `reportToKg` | security | `security`: `report_to_kg` | ported |
| `reports` | security | `security`: `reports` | ported |
| `respondPermission` | sessions | `/api/chat/permission` | `Chat::respond_permission` | ported |
| `restartEngine` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `restoreSession` | sessions | `sessions`: `restore_session` | ported |
| `resultWindow` | providers | `providers`: `result_window` | ported |
| `resumableLoops` | agents | `agents`: `resumable_loops` | ported |
| `resumeSession` | sessions | `sessions`: `resume_session` | ported |
| `revealPath` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `runGoal` | agents | `agents`: `run_goal` | ported |
| `sandboxGrantAdd` | security | `security`: `sandbox_grant_add` | ported |
| `sandboxGrantRevoke` | security | `security`: `sandbox_grant_revoke` | ported |
| `sandboxMode` | security | `security`: `sandbox_mode` | ported |
| `saveAsksage` | providers | `providers`: `save_asksage` | ported |
| `saveEditedImageAs` | creator | `creator`: `save_edited_image_as` | ported |
| `saveKey` | providers | `providers`: `save_key` | ported |
| `saveProfile` | settings | `/api/settings` | `Client::update_settings` (`username`, `email`) | ported |
| `saveRole` | settings | `/api/settings` | `Client::update_settings` (`role`) | ported |
| `saveUsername` | settings | `/api/settings` | `Client::update_settings` (`username`) | ported |
| `searchSessions` | sessions | `sessions`: `search_sessions` | ported |
| `secretCancel` | security | `security`: `secret_cancel` | ported |
| `secretFallback` | security | `security`: `secret_fallback` | ported |
| `secretFallbackWait` | security | `security`: `secret_fallback_wait` | ported |
| `secretManagerInfo` | security | `security`: `secret_manager_info` | ported |
| `secretManagerRecord` | security | `security`: `secret_manager_record` | ported |
| `secretPending` | security | `security`: `secret_pending` | ported |
| `secretSubmit` | security | `security`: `secret_submit` | ported |
| `secretSubmitFile` | security | `security`: `secret_submit_file` | ported |
| `security` | security | `security`: `security` | ported |
| `securityAck` | security | `security`: `security_ack` | ported |
| `securityApprove` | security | `security`: `security_approve` | ported |
| `securityDismiss` | security | `security`: `security_dismiss` | ported |
| `securityDismissAll` | security | `security`: `security_dismiss_all` | ported |
| `sendPrompt` | sessions | `/api/chat` | `Chat::send_prompt` | ported |
| `sessionBusy` | sessions | `sessions`: `session_busy` | ported |
| `sessionMessages` | sessions | `sessions`: `session_messages` | ported |
| `sessionMode` | providers | `providers`: `session_mode` | ported |
| `sessions` | sessions | `sessions`: `sessions` | ported |
| `setActiveSkill` | skills | `skills`: `set_active_skill` | ported |
| `setChatBackground` | sessions | `sessions`: `set_chat_background` | ported |
| `setCheckerModel` | providers | `providers`: `set_checker_model` | ported |
| `setChinaAck` | security | `security`: `set_china_ack` | ported |
| `setChosenModel` | providers | `providers`: `set_chosen_model` | ported |
| `setCodeGraphAgent` | knowledge | `knowledge`: `set_code_graph_agent` | ported |
| `setConfig` | providers | `providers`: `set_config` | ported |
| `setDeveloperMode` | workspace | `workspace`: `set_developer_mode` | ported |
| `setEmbeddingsConfig` | personal | `personal`: `set_embeddings_config` | ported |
| `setGovconCui` | settings | `/api/settings` | `Client::update_settings` (`govcon_cui`) | ported |
| `setHeadroom` | providers | `providers`: `set_headroom` | ported |
| `setJudgment` | agents | `agents`: `set_judgment` | ported |
| `setMode` | providers | `providers`: `set_mode` | ported |
| `setPerCallModel` | providers | `providers`: `set_per_call_model` | ported |
| `setRateLimitProbe` | providers | `providers`: `set_rate_limit_probe` | ported |
| `setResultWindow` | providers | `providers`: `set_result_window` | ported |
| `setSessionMode` | providers | `providers`: `set_session_mode` | ported |
| `setTheme` | settings | `/api/settings` | `Client::update_settings` (`theme`) | ported |
| `setThirdPartyAck` | security | `security`: `set_third_party_ack` | ported |
| `setTourSeen` | settings | `/api/settings` | `Client::update_settings` (`tour_seen`) | ported |
| `setUiMode` | providers | `providers`: `set_ui_mode` | ported |
| `setUiPref` | app | `app`: `set_ui_pref` | ported |
| `setVoiceSettings` | voice | `voice`: `set_voice_settings` | ported |
| `setWhatsNewSeen` | settings | `/api/settings` | `Client::update_settings` (`whats_new_seen`) | ported |
| `setWhitelistPosture` | skills | `skills`: `set_whitelist_posture` | ported |
| `setWorkspace` | workspace | `workspace`: `set_workspace` | ported |
| `setWorldUpdateNotices` | knowledge | `knowledge`: `set_world_update_notices` | ported |
| `setZoom` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `showInFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `skillActivated` | skills | `skills`: `skill_activated` | ported |
| `skillImport` | skills | `skills`: `skill_import` | ported |
| `skillInspect` | skills | `skills`: `skill_inspect` | ported |
| `skillRemove` | skills | `skills`: `skill_remove` | ported |
| `skillRescan` | skills | `skills`: `skill_rescan` | ported |
| `skillStudioAnalyze` | skills | `skills`: `skill_studio_analyze` | ported |
| `skillStudioDraft` | skills | `skills`: `skill_studio_draft` | ported |
| `skills` | skills | `skills`: `skills` | ported |
| `skipEmail` | settings | `/api/settings` | `Client::update_settings` (`skip`) | ported |
| `speak` | voice | `voice`: `speak` | ported |
| `stopCall` | fleet | `fleet`: `stop_call` | ported |
| `subagents` | fleet | `fleet`: `subagents` | ported |
| `systemStatus` | app | `app`: `system_status` | ported |
| `thirdPartyAck` | security | `security`: `third_party_ack` | ported |
| `timelineList` | fleet | `fleet`: `timeline_list` | ported |
| `timelineSession` | fleet | `fleet`: `timeline_session` | ported |
| `transcribe` | voice | `voice`: `transcribe` | ported |
| `triviaReseed` | app | `app`: `trivia_reseed` | ported |
| `uiPrefs` | app | `app`: `ui_prefs` | ported |
| `usage` | providers | `providers`: `usage` | ported |
| `usageLimits` | providers | `providers`: `usage_limits` | ported |
| `userCommandCreate` | agents | `agents`: `user_command_create` | ported |
| `userCommandDelete` | agents | `agents`: `user_command_delete` | ported |
| `userCommands` | agents | `agents`: `user_commands` | ported |
| `vaultDest` | security | `security`: `vault_dest` | ported |
| `visionCall` | creator | `creator`: `vision_call` | ported |
| `visionJob` | creator | `creator`: `vision_job` | ported |
| `voiceDigest` | voice | `voice`: `voice_digest` | ported |
| `voiceEndpointActivate` | voice | `voice`: `voice_endpoint_activate` | ported |
| `voiceEndpointImport` | voice | `voice`: `voice_endpoint_import` | ported |
| `voiceEndpointRemove` | voice | `voice`: `voice_endpoint_remove` | ported |
| `voiceEndpoints` | voice | `voice`: `voice_endpoints` | ported |
| `voiceSettings` | voice | `voice`: `voice_settings` | ported |
| `voices` | voice | `voice`: `voices` | ported |
| `whisperInstall` | voice | `voice`: `whisper_install` | ported |
| `whisperRemove` | voice | `voice`: `whisper_remove` | ported |
| `whisperStart` | voice | `voice`: `whisper_start` | ported |
| `whisperStatus` | voice | `voice`: `whisper_status` | ported |
| `whisperStop` | voice | `voice`: `whisper_stop` | ported |
| `whitelistList` | skills | `skills`: `whitelist_list` | ported |
| `whitelistPosture` | skills | `skills`: `whitelist_posture` | ported |
| `whitelistRemove` | skills | `skills`: `whitelist_remove` | ported |
| `whitelistUpsert` | skills | `skills`: `whitelist_upsert` | ported |
| `workspace` | workspace | `workspace`: `workspace` | ported |
| `workspaceSetupDismiss` | workspace | `workspace`: `workspace_setup_dismiss` | ported |
| `workspaceSetupProfile` | workspace | `workspace`: `workspace_setup_profile` | ported |
| `worldExportUrl` | knowledge | `knowledge`: `world_export_url` | ported |
| `worldImport` | knowledge | `knowledge`: `world_import` | ported |
| `worldUninstall` | knowledge | `knowledge`: `world_uninstall` | ported |
| `worldUpdateNotices` | knowledge | `knowledge`: `world_update_notices` | ported |
| `worldsList` | knowledge | `knowledge`: `worlds_list` | ported |
