# lucid-api porting notes

Source: `desktop/renderer/bridge.ts`, `ndjson_stream.ts`, `stream_end.ts`, `chat_events.ts` (ADR-R001). The
TypeScript is the specification; quirks are kept and listed below.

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

## Quirks kept

- After a turn ends, `cancelChat` still names the last turn (`chatIdentity` is not cleared by the reader's
  `finally`); `Chat::cancel` does the same, so Stop never cancels a different turn.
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
| `AccountsSnapshot` |  | todo |
| `AgentFolderView` |  | todo |
| `AgentRunReply` |  | todo |
| `AgentTemplateInfo` |  | todo |
| `AgentsInitResult` |  | todo |
| `ApprovalScope` |  | todo |
| `ArchivePolicyState` |  | todo |
| `ArchivePolicyView` |  | todo |
| `ArchiveRunView` |  | todo |
| `Attribution` |  | todo |
| `AuthStatus` |  | todo |
| `Automation` |  | todo |
| `AutomationSpec` |  | todo |
| `BlockRecord` |  | todo |
| `BrowserRelayInstallView` |  | todo |
| `BrowserRelayStatusView` |  | todo |
| `BrowserStatusView` |  | todo |
| `BuildInfoView` |  | todo |
| `Cadence` |  | todo |
| `CheckerModelInfo` |  | todo |
| `CodeActivity` |  | todo |
| `CodeGraphView` |  | todo |
| `CollabBindAddress` |  | todo |
| `CollabGuestFrame` |  | todo |
| `CollabP2PConfig` |  | todo |
| `CollabParticipantView` |  | todo |
| `CollabRelay` |  | todo |
| `CollabRelayServeStatus` |  | todo |
| `CollabSessionHeaderView` |  | todo |
| `CollabShareStatus` |  | todo |
| `ConfigOption` |  | todo |
| `CreatorArtifactView` |  | todo |
| `CreatorAvatarRenderInput` |  | todo |
| `CreatorCall` |  | todo |
| `CreatorGenerateInput` |  | todo |
| `CreatorLibraryOp` |  | todo |
| `CreatorModelView` |  | todo |
| `CredMetaView` |  | todo |
| `DevView` |  | todo |
| `EditorReadResult` |  | todo |
| `EditorSaveResult` |  | todo |
| `EgressPostureView` |  | todo |
| `ElevenVoiceView` |  | todo |
| `EmbeddingsConfigView` |  | todo |
| `EvalReportResult` |  | todo |
| `EvalReportTurn` |  | todo |
| `ExportEvent` |  | todo |
| `ExportSummary` |  | todo |
| `FleetGoalReply` |  | todo |
| `FleetStatusView` |  | todo |
| `FsList` |  | todo |
| `GoalDial` |  | todo |
| `GoalOpts` |  | todo |
| `GraphEdge` |  | todo |
| `GraphFact` |  | todo |
| `GraphNode` |  | todo |
| `HeadroomStatus` |  | todo |
| `HistoryExportScope` |  | todo |
| `HistoryExportView` |  | todo |
| `HistoryImportView` |  | todo |
| `HistoryTransferInfo` |  | todo |
| `ImageEditView` |  | todo |
| `InstalledPluginView` |  | todo |
| `IntelNewsView` |  | todo |
| `InterjectResult` |  | todo |
| `JudgmentView` |  | todo |
| `KbBatchResultView` |  | todo |
| `KbBlockedView` |  | todo |
| `KbGraphView` |  | todo |
| `KbIngestJobView` |  | todo |
| `KbIngestResultView` |  | todo |
| `KbIngestStartView` |  | todo |
| `KbLinkView` |  | todo |
| `KbPackExportView` |  | todo |
| `KbPackImportView` |  | todo |
| `KbPageMetadataView` |  | todo |
| `KbPageView` |  | todo |
| `KbRetrieveResultView` |  | todo |
| `KbRetrievedItemView` |  | todo |
| `KeyVaultStatus` |  | todo |
| `KgDeviceReply` |  | todo |
| `KgDeviceStatus` |  | todo |
| `KgListItemView` |  | todo |
| `KgListView` |  | todo |
| `KgwSystemView` |  | todo |
| `LaneEvent` |  | todo |
| `LaneImage` |  | todo |
| `LaneStatus` |  | todo |
| `LaneToolCode` |  | todo |
| `LaneView` |  | todo |
| `LoopRunRecord` |  | todo |
| `LoopRunStats` |  | todo |
| `LoopScopes` |  | todo |
| `LucidBridge` |  | todo |
| `ManagedPolicy` |  | todo |
| `McpCatalogTool` |  | todo |
| `McpServerStatus` |  | todo |
| `MemorySnapshot` |  | todo |
| `ModeOption` |  | todo |
| `ModeState` |  | todo |
| `ModelOption` |  | todo |
| `ModelUsage` |  | todo |
| `NetDiagView` |  | todo |
| `NetEventView` |  | todo |
| `NetSocketView` |  | todo |
| `OauthLoginWarning` |  | todo |
| `OfferedAddonView` |  | todo |
| `OmpCommand` |  | todo |
| `PersonalGraphData` |  | todo |
| `PersonalImportEstimate` |  | todo |
| `PersonalImportJob` |  | todo |
| `PersonalImportResult` |  | todo |
| `PersonalImportStart` |  | todo |
| `PersonalScopeView` |  | todo |
| `PersonalStatus` |  | todo |
| `PickFolderOpts` |  | todo |
| `PluginActionView` |  | todo |
| `PluginFileInspectView` |  | todo |
| `PluginGate` |  | todo |
| `PluginHealthItem` |  | todo |
| `PluginHealthView` |  | todo |
| `PluginInstallView` |  | todo |
| `PluginKind` |  | todo |
| `PluginLicenseView` |  | todo |
| `PluginRepairView` |  | todo |
| `PluginStartView` |  | todo |
| `PluginState` |  | todo |
| `PluginsListView` |  | todo |
| `PreflightResult` |  | todo |
| `PreflightSpec` |  | todo |
| `ProbedLimit` |  | todo |
| `ProfileSettings` | `ProfileSettings` | ported |
| `ProviderAuth` |  | todo |
| `ProviderFieldAuth` |  | todo |
| `ReadinessCheck` |  | todo |
| `ReadinessReport` |  | todo |
| `ReleaseCleanupView` |  | todo |
| `RemoteAgentStatus` |  | todo |
| `ReportEntry` |  | todo |
| `ReportRepo` |  | todo |
| `ReportRepoSelection` |  | todo |
| `ResultWindowView` |  | todo |
| `ResumableLoop` |  | todo |
| `RunStats` |  | todo |
| `RuntimeFolderView` |  | todo |
| `SandboxBlockView` |  | todo |
| `SandboxControlView` |  | todo |
| `SandboxGrantView` |  | todo |
| `SandboxStateView` |  | todo |
| `SandboxStatusView` |  | todo |
| `SecuritySnapshot` |  | todo |
| `SessionInfo` |  | todo |
| `SessionList` |  | todo |
| `SessionSearch` |  | todo |
| `SessionSwitchResult` |  | todo |
| `SignInCopy` |  | todo |
| `SkillCandidateView` |  | todo |
| `SkillImportResult` |  | todo |
| `SkillInspectView` |  | todo |
| `SkillRemoveView` |  | todo |
| `SkillRescanView` |  | todo |
| `SkillResourceView` |  | todo |
| `SkillScanView` |  | todo |
| `SkillStudioAnalyzeView` |  | todo |
| `SkillView` |  | todo |
| `SpecRevisionSummary` |  | todo |
| `StagedLanePromptView` |  | todo |
| `TimelineEntry` |  | todo |
| `TimelineKind` |  | todo |
| `TimelinePage` |  | todo |
| `TriviaSeedSources` |  | todo |
| `TriviaSeedView` |  | todo |
| `TtsEngineView` |  | todo |
| `TurnView` |  | todo |
| `UsageLedger` |  | todo |
| `UserRole` | `UserRole` | ported |
| `VoiceEndpointListView` |  | todo |
| `VoiceEndpointView` |  | todo |
| `VoiceListView` |  | todo |
| `VoiceSettingsView` |  | todo |
| `WhisperActionView` |  | todo |
| `WhisperStatusView` |  | todo |
| `WhisperTierView` |  | todo |
| `WhitelistEntryView` |  | todo |
| `WireFrameView` |  | todo |
| `WorkspaceInfo` |  | todo |
| `WorkspaceProfile` |  | todo |
| `WorkspacePurpose` |  | todo |
| `authHeaders` | `Client` (private `authed`): token header on every call | ported |
| `bridge` |  | todo |
| `saveNativeSkillOverrides` |  | todo |

## bridge object methods

| `bridge.<method>` | Family | First route | Rust | Status |
| --- | --- | --- | --- | --- |
| `accountAdd` | providers | `/api/accounts/add` | | todo |
| `accountAfterLimit` | providers | `/api/accounts/after-limit` | | todo |
| `accountRemove` | providers | `/api/accounts/remove` | | todo |
| `accountRename` | providers | `/api/accounts/rename` | | todo |
| `accountSwitch` | providers | `/api/accounts/switch` | | todo |
| `accounts` | providers | `/api/accounts` | | todo |
| `addReportRepo` | security | `/api/report/repos/add` | | todo |
| `agentDelete` | agents | `/api/agent/delete` | | todo |
| `agentExport` | agents | `/api/agent/export` | | todo |
| `agentFolderCancel` | agents | `/api/agents/folder/cancel` | | todo |
| `agentFolderChange` | agents | `/api/agents/folder` | | todo |
| `agentFolderProgress` | agents | `/api/agents/folder/progress` | | todo |
| `agentHistory` | agents | `/api/agent/history` | | todo |
| `agentHistoryRestore` | agents | `/api/agent/history/restore` | | todo |
| `agentImport` | agents | `/api/agent/import` | | todo |
| `agentList` | agents | `/api/agent` | | todo |
| `agentLoad` | agents | `/api/agent` | | todo |
| `agentMcpTools` | agents | `/api/agent/tools` | | todo |
| `agentN8nExport` | agents | `/api/agent/n8n-export` | | todo |
| `agentN8nPush` | agents | `/api/agent/n8n-push` | | todo |
| `agentRun` | agents | `/api/agent/run` | | todo |
| `agentRunApprove` | agents | `/api/agent/run/approve` | | todo |
| `agentSave` | agents | `/api/agent` | | todo |
| `agentShare` | agents | `/api/agent/share` | | todo |
| `agentTalk` | knowledge | `/api/agent-talk` | | todo |
| `agentTemplateUse` | agents | `/api/agent/template-use` | | todo |
| `agentTemplates` | agents | `/api/agent/templates` | | todo |
| `agentTrace` | agents | `/api/agent/trace` | | todo |
| `agentTraces` | agents | `/api/agent/traces` | | todo |
| `agentTrust` | agents | `/api/agent/trust` | | todo |
| `agentsInit` | workspace | `/api/workspace/agents-init` | | todo |
| `applyPersona` | providers | `/api/asksage/persona` | | todo |
| `arcadeGames` | app | `/api/arcade/games` | | todo |
| `archiveNow` | sessions | `/api/sessions/archive-now` | | todo |
| `archivePolicy` | sessions | `/api/sessions/archive-policy` | | todo |
| `archiveSession` | sessions | `/api/session/archive` | | todo |
| `archivedSessions` | sessions | `/api/sessions/archived` | | todo |
| `askLucid` | sessions | `/api/ask-lucid` | | todo |
| `askLucidWarm` | sessions | `/api/ask-lucid/warm` | | todo |
| `asksage` | providers | `/api/asksage` | | todo |
| `asksageDatasets` | providers | `/api/asksage/datasets` | | todo |
| `asksagePersonas` | providers | `/api/asksage/personas` | | todo |
| `asksageTokens` | providers | `/api/asksage/tokens` | | todo |
| `attachChat` | sessions | `/api/chat/attach` | `Chat::attach` | ported |
| `attachmentDescribe` | sessions | `/api/attachments/describe` | | todo |
| `attachmentPolicy` | sessions | `/api/attachments/policy` | | todo |
| `attachmentRemove` | sessions | `/api/attachments/remove` | | todo |
| `attachmentStage` | sessions | `/api/attachments` | | todo |
| `auth` | providers | `/api/auth` | | todo |
| `automationCreate` | agents | `/api/automations` | | todo |
| `automationDelete` | agents | `/api/automations/delete` | | todo |
| `automationEnable` | agents | `/api/automations/enable` | | todo |
| `automationRun` | agents | `/api/automations/run` | | todo |
| `automations` | agents | `/api/automations` | | todo |
| `browserClose` | remote | `/api/browser/close` | | todo |
| `browserRelayInstall` | remote | `/api/browser-relay/install` | | todo |
| `browserRelayStatus` | remote | `/api/browser-relay/status` | | todo |
| `browserShot` | remote | `/api/browser/shot` | | todo |
| `browserStatus` | remote | `/api/browser/status` | | todo |
| `browserStop` | remote | `/api/browser/close` | | todo |
| `buddySuggest` | knowledge | `/api/buddy/suggest` | | todo |
| `budget` | providers | `/api/budget` | | todo |
| `buildInfo` | app | `/api/build-info` | | todo |
| `cachePreviewShot` | workspace | `/api/preview/shot-cache` | | todo |
| `canRevealPath` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `canShowInFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `cancelChat` | sessions | `/api/chat/cancel` | `Chat::cancel` | ported |
| `cancelGoal` | agents | `/api/goal/cancel` | | todo |
| `capturePreview` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `chatBackground` | sessions | `/api/chat-bg` | | todo |
| `chatStatus` | sessions | `/api/chat/status` | `Chat::status` | ported |
| `checkerModel` | providers | `/api/checker-model` | | todo |
| `chinaAck` | security | `/api/china-ack` | | todo |
| `chosenModel` | providers | `/api/model/chosen` | | todo |
| `clearActiveSkill` | skills | `/api/skill` | | todo |
| `clearIngestSessions` | sessions | `/api/sessions/ingest/clear` | | todo |
| `cloneWorkspace` | workspace | `/api/workspace/clone` | | todo |
| `codeActivity` | app | `/api/code-activity` | | todo |
| `codeGraph` | knowledge | `/api/codegraph` | | todo |
| `codeGraphAgent` | knowledge | `/api/codegraph/agent` | | todo |
| `codeGraphIngest` | knowledge | `/api/codegraph` | | todo |
| `collabAudit` | remote | `/api/collab/audit` | | todo |
| `collabAuthorizeConnect` | remote | `/api/collab/authorize-connect` | | todo |
| `collabBroadcastPreview` | remote | `/api/collab/preview` | | todo |
| `collabGuestAbort` | remote | `/api/collab/guest-abort` | | todo |
| `collabGuestInbox` | remote | `/api/collab/guest-inbox` | | todo |
| `collabGuestSendPrompt` | remote | `/api/collab/guest-prompt` | | todo |
| `collabGuestSetModel` | remote | `/api/collab/guest-model` | | todo |
| `collabGuestSetWorkspace` | remote | `/api/collab/guest-workspace` | | todo |
| `collabJoin` | remote | `/api/collab/join` | | todo |
| `collabLeave` | remote | `/api/collab/leave` | | todo |
| `collabP2PConfig` | remote | `/api/collab/p2p` | | todo |
| `collabPushToken` | remote | `/api/collab/token` | | todo |
| `collabRelayServe` | remote | `/api/collab/relay/serve` | | todo |
| `collabRelayServeStatus` | remote | `/api/collab/relay/status` | | todo |
| `collabSetP2P` | remote | `/api/collab/p2p` | | todo |
| `collabSetRelay` | remote | `/api/collab/relay` | | todo |
| `collabStart` | remote | `/api/collab/start` | | todo |
| `collabStatus` | remote | `/api/collab/status` | | todo |
| `collabStop` | remote | `/api/collab/stop` | | todo |
| `commands` | agents | `/api/commands` | | todo |
| `config` | providers | `/api/config` | | todo |
| `creatorArtifactData` | creator | `/api/creator/artifacts` | | todo |
| `creatorArtifacts` | creator | `/api/creator/artifacts` | | todo |
| `creatorAvatarJob` | creator | `/api/creator/avatar/job` | | todo |
| `creatorAvatarRender` | creator | `/api/creator/avatar/render` | | todo |
| `creatorAvatarTemplates` | creator | `/api/creator/avatar/templates` | | todo |
| `creatorBuildGif` | creator | `/api/creator/gif` | | todo |
| `creatorBuildSheet` | creator | `/api/creator/sheet` | | todo |
| `creatorCadArtifact` | creator | `/api/creator/cad/artifact` | | todo |
| `creatorCadInspect` | creator | `/api/creator/cad/inspect` | | todo |
| `creatorCadModel` | creator | `/api/creator/cad/model` | | todo |
| `creatorCancelJob` | creator | `/api/creator/jobs` | | todo |
| `creatorDriftCall` | creator | `/api/creator/drift/call` | | todo |
| `creatorDriftLibrary` | creator | `/api/creator/drift/library` | | todo |
| `creatorDriftStatus` | creator | `/api/creator/drift/status` | | todo |
| `creatorEditorAlign` | creator | `/api/creator/align` | | todo |
| `creatorEditorOpen` | creator | `/api/creator/editor/open` | | todo |
| `creatorEditorSave` | creator | `/api/creator/editor/save` | | todo |
| `creatorEndpoint` | creator | `/api/creator/endpoint` | | todo |
| `creatorGenerateImage` | creator | `/api/creator/image` | | todo |
| `creatorHyperframesRender` | creator | `/api/creator/hyperframes/render` | | todo |
| `creatorImportMailbox` | creator | `/api/creator/endpoint/import-mailbox` | | todo |
| `creatorLibrary` | creator | `/api/creator/library` | | todo |
| `creatorMixerRender` | creator | `/api/creator/mixer/render` | | todo |
| `creatorMixerTracks` | creator | `/api/creator/mixer/tracks` | | todo |
| `creatorModels` | creator | `/api/creator/models` | | todo |
| `creatorOpenfilmJob` | creator | `/api/creator/openfilm/job` | | todo |
| `creatorOpenfilmLook` | creator | `/api/creator/openfilm/look` | | todo |
| `creatorOpenfilmRender` | creator | `/api/creator/openfilm/render` | | todo |
| `creatorProbe` | creator | `/api/creator/probe` | | todo |
| `creatorRender` | creator | `/api/creator/render` | | todo |
| `creatorResources` | creator | `/api/creator/resources` | | todo |
| `creatorStoreArtifact` | creator | `/api/creator/artifact` | | todo |
| `creatorStudio` | creator | `/api/creator/registry` | | todo |
| `creatorTarget` | creator | `/api/creator/target` | | todo |
| `creatorTrackAudio` | creator | `/api/creator/track` | | todo |
| `credDelete` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credEncryptionAvailable` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credList` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credRotate` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credRotateFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credStore` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `credStoreFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `deleteSession` | sessions | `/api/session/delete` | | todo |
| `designAckOps` | creator | `/api/creator/design/ops/ack` | | todo |
| `designDoc` | creator | `/api/design` | | todo |
| `designExport` | creator | `/api/creator/design/export` | | todo |
| `designPullOps` | creator | `/api/creator/design/ops` | | todo |
| `designPushState` | creator | `/api/creator/design/state` | | todo |
| `detachChat` | sessions | `(client only)` | `Chat::detach` | ported |
| `dev` | workspace | `/api/dev` | | todo |
| `editorRead` | creator | `/api/editor/file` | | todo |
| `editorSave` | creator | `/api/editor/save` | | todo |
| `embeddingsConfig` | personal | `/api/embeddings-config` | | todo |
| `embeddingsReindex` | personal | `/api/embeddings/reindex` | | todo |
| `embeddingsTest` | personal | `/api/embeddings/test` | | todo |
| `engineProbe` | fleet | `/api/session-health` | | todo |
| `engineeringBrief` | security | `/api/brief` | | todo |
| `engineeringBriefAudio` | security | `/api/brief/audio` | | todo |
| `engineeringBriefCkl` | security | `/api/brief/ckl` | | todo |
| `engineeringBriefPoam` | security | `/api/brief/poam` | | todo |
| `evalReport` | agents | `/api/eval/report` | | todo |
| `evalRollup` | agents | `/api/eval/rollup` | | todo |
| `explainCommand` | app | `/api/explain` | | todo |
| `exportHistory` | sessions | `/api/sessions/export` | | todo |
| `figmaImport` | creator | `/api/figma/import` | | todo |
| `fleetAnswer` | fleet | `/api/fleet/answer` | | ported |
| `fleetAuto` | fleet | `/api/fleet/auto` | | ported |
| `fleetBoardAgents` | fleet | `/api/fleet/boards/agents` | | ported |
| `fleetBoardCreate` | fleet | `/api/fleet/boards/create` | | ported |
| `fleetBoardLayout` | fleet | `/api/fleet/boards/layout` | | ported |
| `fleetBoardMove` | fleet | `/api/fleet/boards/move` | | ported |
| `fleetBoardRemove` | fleet | `/api/fleet/boards/remove` | | ported |
| `fleetBoardRename` | fleet | `/api/fleet/boards/rename` | | ported |
| `fleetBoards` | fleet | `/api/fleet/boards` | | ported |
| `fleetBoardsPrune` | fleet | `/api/fleet/boards/prune` | | ported |
| `fleetCancel` | fleet | `/api/fleet/cancel` | | ported |
| `fleetDemote` | fleet | `/api/fleet/demote` | | ported |
| `fleetDrain` | fleet | `/api/fleet/drain` | | ported |
| `fleetGoal` | fleet | `/api/fleet/goal` | | ported |
| `fleetGoalControl` | fleet | `/api/fleet/goal/control` | | ported |
| `fleetGoalCriterion` | fleet | `/api/fleet/goal/criterion` | | ported |
| `fleetGoalSet` | fleet | `/api/fleet/goal` | | ported |
| `fleetPromote` | fleet | `/api/fleet/promote` | | ported |
| `fleetPromoted` | fleet | `/api/fleet/promoted` | | ported |
| `fleetPrompt` | fleet | `/api/fleet/prompt` | | ported |
| `fleetQueueAdd` | fleet | `/api/fleet/queue` | | ported |
| `fleetQueueMove` | fleet | `/api/fleet/queue/move` | | ported |
| `fleetQueuePeek` | fleet | `/api/fleet/queue/peek` | | ported |
| `fleetQueueRemove` | fleet | `/api/fleet/queue/remove` | | ported |
| `fleetQueueTake` | fleet | `/api/fleet/queue/take` | | ported |
| `fleetRemove` | fleet | `/api/fleet/remove` | | ported |
| `fleetRespawn` | fleet | `/api/fleet/respawn` | | ported |
| `fleetRetry` | fleet | `/api/fleet/retry` | | ported |
| `fleetReview` | fleet | `/api/fleet/review` | | ported |
| `fleetReviewSend` | fleet | `/api/fleet/review/send` | | ported |
| `fleetSetModel` | fleet | `/api/fleet/model` | | ported |
| `fleetSpawn` | fleet | `/api/fleet/spawn` | | ported |
| `fleetStatus` | fleet | `/api/fleet/status` | | ported |
| `fleetStop` | fleet | `/api/fleet/stop` | | ported |
| `fleetTaskAdd` | fleet | `/api/fleet/goal/task` | | ported |
| `fleetTaskCancel` | fleet | `/api/fleet/goal/task/cancel` | | ported |
| `fleetTaskCheck` | fleet | `/api/fleet/goal/task/check` | | ported |
| `fleetTranscript` | fleet | `/api/fleet/transcript` | | ported |
| `fleetWatch` | fleet | `/api/fleet/watch` | | ported |
| `getSettings` | settings | `/api/settings` | `Client::settings` | ported |
| `guides` | app | `/api/guides` | | todo |
| `headroom` | providers | `/api/headroom` | | todo |
| `health` | fleet | `/api/session-health` | `Client::session_health` | ported |
| `healthTick` | fleet | `/api/session-health/tick` | `Client::health_tick` | ported |
| `historyTransferInfo` | sessions | `/api/sessions/transfer` | | todo |
| `imageEdit` | creator | `/api/image/edit` | | todo |
| `imageModels` | creator | `/api/image/models` | | todo |
| `importHistory` | sessions | `/api/sessions/import` | | todo |
| `incidentReport` | fleet | `/api/incidents/report` | | ported |
| `incidentSeen` | fleet | `/api/incidents/seen` | | ported |
| `incidentUpdate` | fleet | `/api/incidents/update` | | ported |
| `incidents` | fleet | `/api/incidents` | | ported |
| `intelNews` | app | `/api/intel-news` | | todo |
| `interject` | fleet | `/api/interject` | | ported |
| `isElectron` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `jobsCreate` | app | `/api/jobs` | | todo |
| `jobsDelete` | app | `/api/jobs/delete` | | todo |
| `jobsExternalWake` | app | `/api/jobs/external-wake` | | todo |
| `jobsList` | app | `/api/jobs` | | todo |
| `jobsRun` | app | `/api/jobs/run` | | todo |
| `jobsTargets` | app | `/api/jobs/targets` | | todo |
| `jobsUpdate` | app | `/api/jobs/update` | | todo |
| `judgment` | agents | `/api/judgment` | | todo |
| `judgmentResetBans` | agents | `/api/judgment/bans/reset` | | todo |
| `kbActivate` | knowledge | `/api/kb/activate` | | todo |
| `kbCounts` | knowledge | `/api/kb/counts` | | todo |
| `kbCreate` | knowledge | `/api/kb/create` | | todo |
| `kbGraph` | knowledge | `/api/kb/graph` | | todo |
| `kbIngest` | knowledge | `/api/kb/ingest` | | todo |
| `kbIngestBatch` | knowledge | `/api/kb/ingest-batch` | | todo |
| `kbIngestCancel` | knowledge | `/api/kb/ingest-batch/cancel` | | todo |
| `kbIngestStatus` | knowledge | `/api/kb/ingest-batch/status` | | todo |
| `kbList` | knowledge | `/api/kb/list` | | todo |
| `kbPackExport` | knowledge | `/api/kb/pack/export` | | todo |
| `kbPackImport` | knowledge | `/api/kb/pack/import` | | todo |
| `kbPackInstallFromUrl` | knowledge | `/api/kb/pack/install-from-url` | | todo |
| `kbPage` | knowledge | `/api/kb/page` | | todo |
| `kbRename` | knowledge | `/api/kb/rename` | | todo |
| `kbRetrieve` | knowledge | `/api/kb/retrieve` | | todo |
| `kgDeviceAuto` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceEnroll` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceForget` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceStatus` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgDeviceUnlock` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `kgwAssetRemove` | knowledge | `/api/kgw/asset/remove` | | todo |
| `kgwAssetUpload` | knowledge | `/api/kgw/asset` | | todo |
| `kgwAssetUrl` | knowledge | `/api/kgw/asset` | | todo |
| `kgwAssets` | knowledge | `/api/kgw/assets` | | todo |
| `kgwChatFile` | knowledge | `/api/kgw/chat-file` | | todo |
| `kgwCommit` | knowledge | `/api/kgw/draft/commit` | | todo |
| `kgwDraft` | knowledge | `/api/kgw/draft` | | todo |
| `kgwGroomActive` | knowledge | `/api/kgw/groom/active` | | todo |
| `kgwGroomCancel` | knowledge | `/api/kgw/groom/cancel` | | todo |
| `kgwGroomCommit` | knowledge | `/api/kgw/groom/commit` | | todo |
| `kgwGroomResult` | knowledge | `/api/kgw/groom/result` | | todo |
| `kgwGroomStart` | knowledge | `/api/kgw/groom` | | todo |
| `kgwGroomStatus` | knowledge | `/api/kgw/groom/status` | | todo |
| `kgwMusic` | knowledge | `/api/kgw/music` | | todo |
| `kgwRefine` | knowledge | `/api/kgw/draft/refine` | | todo |
| `kgwSystem` | knowledge | `/api/kgw/system` | | todo |
| `kgwTargets` | knowledge | `/api/kgw/targets` | | todo |
| `lastModel` | providers | `/api/model/last` | | todo |
| `listDir` | workspace | `/api/fs/list` | | todo |
| `localProviderDelete` | providers | `/api/local-providers/delete` | | todo |
| `localProviderDiscover` | providers | `/api/local-providers/discover` | | todo |
| `localProviderEnable` | providers | `/api/local-providers/enable` | | todo |
| `localProviderTest` | providers | `/api/local-providers/test` | | todo |
| `localProviderUpsert` | providers | `/api/local-providers` | | todo |
| `localProvidersList` | providers | `/api/local-providers` | | todo |
| `loopRunStats` | agents | `/api/goal/stats` | | todo |
| `loopScopes` | agents | `/api/goal/scopes` | | todo |
| `managed` | security | `/api/managed` | | todo |
| `marketAuthClear` | providers | `/api/market/auth/clear` | | todo |
| `marketAuthGet` | providers | `/api/market/auth` | | todo |
| `marketAuthPut` | providers | `/api/market/auth` | | todo |
| `marketAuthRenew` | providers | `/api/market/auth/renew` | | todo |
| `marketReceipts` | providers | `/api/market/receipts` | | todo |
| `marketReceiptsPut` | providers | `/api/market/receipts` | | todo |
| `mcpList` | skills | `/api/mcp` | | todo |
| `mcpRemove` | skills | `/api/mcp/remove` | | todo |
| `mcpToggle` | skills | `/api/mcp/toggle` | | todo |
| `mcpUpsert` | skills | `/api/mcp` | | todo |
| `meetingDetail` | voice | `/api/meetings/detail` | | todo |
| `meetingTodoMark` | voice | `/api/meetings/todo` | | todo |
| `meetings` | voice | `/api/meetings` | | todo |
| `meetingsPair` | voice | `/api/meetings/pair` | | todo |
| `memory` | personal | `/api/memory` | | todo |
| `modelEndpointAdd` | providers | `/api/model-endpoints/add` | | todo |
| `modelEndpoints` | providers | `/api/model-endpoints` | | todo |
| `modes` | providers | `/api/modes` | | todo |
| `mxcPrepare` | security | `/api/security/mxc/prepare` | | todo |
| `netStatus` | providers | `/api/net-status` | | todo |
| `newSession` | sessions | `/api/newSession` | | todo |
| `oauthCode` | providers | `/api/auth/oauth-code` | | todo |
| `oauthLogin` | providers | `/api/auth/oauth` | | todo |
| `oauthLoginAccepted` | providers | `/api/auth/oauth` | | todo |
| `oauthLoginWarning` | providers | `/api/auth/login-warning` | | todo |
| `oauthLogout` | providers | `/api/auth/logout` | | todo |
| `oauthLogoutAll` | providers | `/api/auth/logout-all` | | todo |
| `onKgDeviceUnlocked` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `openExternal` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `openRemoteSpokesAdmin` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pastReport` | agents | `/api/goal/reports` | | todo |
| `pastReports` | agents | `/api/goal/reports` | | todo |
| `pathForFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `perCallModel` | providers | `/api/per-call-model` | | todo |
| `personal` | personal | `/api/personal` | | todo |
| `personalAiExtract` | personal | `/api/personal/ai-extract` | | todo |
| `personalChangePassphrase` | personal | `/api/personal/passphrase` | | todo |
| `personalCuiArchive` | personal | `/api/personal/cui-archive` | | todo |
| `personalCuiDestroy` | personal | `/api/personal/cui/destroy` | | todo |
| `personalCuiLock` | personal | `/api/personal/cui/lock` | | todo |
| `personalCuiMigrate` | personal | `/api/personal/cui/migrate` | | todo |
| `personalCuiSetup` | personal | `/api/personal/cui/setup` | | todo |
| `personalCuiUnlock` | personal | `/api/personal/cui/unlock` | | todo |
| `personalEnable` | personal | `/api/personal/enable` | | todo |
| `personalExportVault` | personal | `/api/personal/vault` | | todo |
| `personalExports` | personal | `/api/personal/exports` | | todo |
| `personalForget` | personal | `/api/personal/forget` | | todo |
| `personalGraph` | personal | `/api/personal/graph` | | todo |
| `personalImport` | personal | `/api/personal/import` | | todo |
| `personalImportCancel` | personal | `/api/personal/import/cancel` | | todo |
| `personalImportEstimate` | personal | `/api/personal/import/estimate` | | todo |
| `personalImportStatus` | personal | `/api/personal/import/status` | | todo |
| `personalLock` | personal | `/api/personal/lock` | | todo |
| `personalRelate` | personal | `/api/personal/relate` | | todo |
| `personalScope` | personal | `/api/personal/scope` | | todo |
| `personalSetup` | personal | `/api/personal/setup` | | todo |
| `personalUnlock` | personal | `/api/personal/unlock` | | todo |
| `personalUnrelate` | personal | `/api/personal/unrelate` | | todo |
| `pickFile` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pickFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `pickFolderNative` | workspace | `/api/fs/pickfolder` | | todo |
| `pluginsHealth` | skills | `/api/plugins/health` | | todo |
| `pluginsInspectFile` | skills | `/api/plugins/inspect-file` | | todo |
| `pluginsInstallFile` | skills | `/api/plugins/install-file` | | todo |
| `pluginsInstallFromUrl` | skills | `/api/plugins/install-from-url` | | todo |
| `pluginsInstallOffered` | skills | `/api/plugins/install-offered` | | todo |
| `pluginsLicense` | skills | `/api/plugins/license` | | todo |
| `pluginsList` | skills | `/api/plugins` | | todo |
| `pluginsRestore` | skills | `/api/plugins/restore` | | todo |
| `pluginsStart` | skills | `/api/plugins/start` | | todo |
| `pluginsStop` | skills | `/api/plugins/stop` | | todo |
| `pluginsUninstall` | skills | `/api/plugins/uninstall` | | todo |
| `preflightAudit` | agents | `/api/goal/preflight` | | todo |
| `previewEgressAllows` | workspace | `/api/preview/egress-check` | | todo |
| `previewElectronDetect` | workspace | `/api/preview/electron-detect` | | todo |
| `previewElectronLaunch` | workspace | `/api/preview/electron-launch` | | todo |
| `previewFile` | workspace | `/api/preview/file` | | todo |
| `previewImage` | workspace | `/api/preview/image` | | todo |
| `previewInspectNext` | workspace | `/api/preview/inspect/next` | | todo |
| `previewInspectResult` | workspace | `/api/preview/inspect/result` | | todo |
| `previewProbe` | workspace | `/api/preview/probe` | | todo |
| `previewProbeInfo` | workspace | `/api/preview/probe` | | todo |
| `previewServeUrl` | workspace | `/api/preview/serve` | | todo |
| `rateLimits` | providers | `/api/ratelimits` | | todo |
| `recoveryRecover` | fleet | `/api/recovery/recover` | | ported |
| `recoveryResume` | fleet | `/api/recovery/resume` | | ported |
| `recoveryState` | fleet | `/api/recovery/state` | | ported |
| `refreshConfig` | providers | `/api/config/refresh` | | todo |
| `relaunch` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `releaseCleanup` | workspace | `/api/release-cleanup` | | todo |
| `releaseCleanupAck` | workspace | `/api/release-cleanup/ack` | | todo |
| `reloginRestored` | providers | `/api/auth/relogin-restored` | | todo |
| `remoteAgentList` | agents | `/api/agents` | | todo |
| `remoteAgentRemove` | agents | `/api/agents/remove` | | todo |
| `remoteAgentToggle` | agents | `/api/agents/toggle` | | todo |
| `remoteAgentUpsert` | agents | `/api/agents` | | todo |
| `remoteSpokeAct` | remote | `/api/remote-spokes/` | | todo |
| `remoteSpokeApprovals` | remote | `/api/remote-spokes/approvals` | | todo |
| `remoteSpokeDecide` | remote | `/api/remote-spokes/decide` | | todo |
| `remoteSpokeRecall` | remote | `/api/remote-spokes/recall` | | todo |
| `remoteSpokeStatus` | remote | `/api/remote-spokes/status` | | todo |
| `remoteSpokes` | remote | `/api/remote-spokes` | | todo |
| `removeRecentWorkspace` | workspace | `/api/workspace/recent-remove` | | todo |
| `repoChoices` | workspace | `/api/repo/choices` | | todo |
| `repoContext` | workspace | `/api/repo/context` | | todo |
| `repoGithub` | workspace | `/api/repo/github` | | todo |
| `report` | security | `/api/report` | | todo |
| `reportArchive` | security | `/api/report/archive` | | todo |
| `reportDelete` | security | `/api/report/delete` | | todo |
| `reportRepos` | security | `/api/report/repos` | | todo |
| `reportRestore` | security | `/api/report/restore` | | todo |
| `reportToKg` | security | `/api/report/to-kg` | | todo |
| `reports` | security | `/api/reports` | | todo |
| `respondPermission` | sessions | `/api/chat/permission` | `Chat::respond_permission` | ported |
| `restartEngine` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `restoreSession` | sessions | `/api/session/restore` | | todo |
| `resultWindow` | providers | `/api/result-window` | | todo |
| `resumableLoops` | agents | `/api/goal/resumable` | | todo |
| `resumeSession` | sessions | `/api/session/load` | | todo |
| `revealPath` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `runGoal` | agents | `/api/goal` | | todo |
| `sandboxGrantAdd` | security | `/api/security/sandbox-grant/add` | | todo |
| `sandboxGrantRevoke` | security | `/api/security/sandbox-grant/revoke` | | todo |
| `sandboxMode` | security | `/api/security/sandbox/mode` | | todo |
| `saveAsksage` | providers | `/api/asksage` | | todo |
| `saveEditedImageAs` | creator | `/api/image/edited` | | todo |
| `saveKey` | providers | `/api/auth/key` | | todo |
| `saveProfile` | settings | `/api/settings` | `Client::update_settings` (`username`, `email`) | ported |
| `saveRole` | settings | `/api/settings` | `Client::update_settings` (`role`) | ported |
| `saveUsername` | settings | `/api/settings` | `Client::update_settings` (`username`) | ported |
| `searchSessions` | sessions | `/api/sessions/search` | | todo |
| `secretCancel` | security | `/api/secret/cancel` | | todo |
| `secretFallback` | security | `/api/secret/fallback` | | todo |
| `secretFallbackWait` | security | `/api/secret/fallback/wait` | | todo |
| `secretManagerInfo` | security | `/api/secret/manager` | | todo |
| `secretManagerRecord` | security | `/api/secret/manager` | | todo |
| `secretPending` | security | `/api/secret/pending` | | todo |
| `secretSubmit` | security | `/api/secret/submit` | | todo |
| `secretSubmitFile` | security | `/api/secret/submit-file` | | todo |
| `security` | security | `/api/security` | | todo |
| `securityAck` | security | `/api/security/ack` | | todo |
| `securityApprove` | security | `/api/security/approve` | | todo |
| `securityDismiss` | security | `/api/security/dismiss` | | todo |
| `securityDismissAll` | security | `/api/security/dismiss-all` | | todo |
| `sendPrompt` | sessions | `/api/chat` | `Chat::send_prompt` | ported |
| `sessionBusy` | sessions | `/api/session/busy` | | todo |
| `sessionMessages` | sessions | `/api/session` | | todo |
| `sessionMode` | providers | `/api/session-mode` | | todo |
| `sessions` | sessions | `/api/sessions` | | todo |
| `setActiveSkill` | skills | `/api/skill` | | todo |
| `setChatBackground` | sessions | `/api/chat-bg` | | todo |
| `setCheckerModel` | providers | `/api/checker-model` | | todo |
| `setChinaAck` | security | `/api/china-ack` | | todo |
| `setChosenModel` | providers | `/api/model/chosen` | | todo |
| `setCodeGraphAgent` | knowledge | `/api/codegraph/agent` | | todo |
| `setConfig` | providers | `/api/setConfig` | | todo |
| `setDeveloperMode` | workspace | `/api/dev` | | todo |
| `setEmbeddingsConfig` | personal | `/api/embeddings-config` | | todo |
| `setGovconCui` | settings | `/api/settings` | `Client::update_settings` (`govcon_cui`) | ported |
| `setHeadroom` | providers | `/api/headroom` | | todo |
| `setJudgment` | agents | `/api/judgment` | | todo |
| `setMode` | providers | `/api/modes` | | todo |
| `setPerCallModel` | providers | `/api/per-call-model` | | todo |
| `setRateLimitProbe` | providers | `/api/ratelimits` | | todo |
| `setResultWindow` | providers | `/api/result-window` | | todo |
| `setSessionMode` | providers | `/api/session-mode` | | todo |
| `setTheme` | settings | `/api/settings` | `Client::update_settings` (`theme`) | ported |
| `setThirdPartyAck` | security | `/api/thirdparty-ack` | | todo |
| `setTourSeen` | settings | `/api/settings` | `Client::update_settings` (`tour_seen`) | ported |
| `setUiMode` | providers | `/api/uimode` | | todo |
| `setUiPref` | app | `/api/ui/prefs` | | todo |
| `setVoiceSettings` | voice | `/api/voice-settings` | | todo |
| `setWhatsNewSeen` | settings | `/api/settings` | `Client::update_settings` (`whats_new_seen`) | ported |
| `setWhitelistPosture` | skills | `/api/whitelist/posture` | | todo |
| `setWorkspace` | workspace | `/api/workspace` | | todo |
| `setWorldUpdateNotices` | knowledge | `/api/worlds/update-notices` | | todo |
| `setZoom` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `showInFolder` | shell | | `lucid-shell`: native window or IPC (`window.lucid`), no engine route | n/a |
| `skillActivated` | skills | `/api/skill/activated` | | todo |
| `skillImport` | skills | `/api/skills/import` | | todo |
| `skillInspect` | skills | `/api/skills/inspect` | | todo |
| `skillRemove` | skills | `/api/skills/remove` | | todo |
| `skillRescan` | skills | `/api/skills/rescan` | | todo |
| `skillStudioAnalyze` | skills | `/api/skill-studio/analyze` | | todo |
| `skillStudioDraft` | skills | `/api/skill-studio/draft` | | todo |
| `skills` | skills | `/api/skills` | | todo |
| `skipEmail` | settings | `/api/settings` | `Client::update_settings` (`skip`) | ported |
| `speak` | voice | `/api/tts/speak` | | todo |
| `stopCall` | fleet | `/api/liveness/stop-call` | | todo |
| `subagents` | fleet | `/api/subagents` | | ported |
| `systemStatus` | app | `/api/system` | | todo |
| `thirdPartyAck` | security | `/api/thirdparty-ack` | | todo |
| `timelineList` | fleet | `/api/timeline` | | ported |
| `timelineSession` | fleet | `/api/timeline/session` | | ported |
| `transcribe` | voice | `/api/transcribe` | | todo |
| `triviaReseed` | app | `/api/trivia/reseed` | | todo |
| `uiPrefs` | app | `/api/ui/prefs` | | todo |
| `usage` | providers | `/api/usage` | | todo |
| `usageLimits` | providers | `/api/usage/limits` | | todo |
| `userCommandCreate` | agents | `/api/usercommand` | | todo |
| `userCommandDelete` | agents | `/api/usercommand/delete` | | todo |
| `userCommands` | agents | `/api/usercommand` | | todo |
| `vaultDest` | security | `(caller path)` | | todo |
| `visionCall` | creator | `/api/creator/vision/` | | todo |
| `visionJob` | creator | `/api/creator/vision/job` | | todo |
| `voiceDigest` | voice | `/api/voice/digest` | | todo |
| `voiceEndpointActivate` | voice | `/api/voice/endpoints/activate` | | todo |
| `voiceEndpointImport` | voice | `/api/voice/endpoints/import` | | todo |
| `voiceEndpointRemove` | voice | `/api/voice/endpoints/remove` | | todo |
| `voiceEndpoints` | voice | `/api/voice/endpoints` | | todo |
| `voiceSettings` | voice | `/api/voice-settings` | | todo |
| `voices` | voice | `/api/voices` | | todo |
| `whisperInstall` | voice | `/api/whisper/install` | | todo |
| `whisperRemove` | voice | `/api/whisper/remove` | | todo |
| `whisperStart` | voice | `/api/whisper/start` | | todo |
| `whisperStatus` | voice | `/api/whisper/status` | | todo |
| `whisperStop` | voice | `/api/whisper/stop` | | todo |
| `whitelistList` | skills | `/api/whitelist` | | todo |
| `whitelistPosture` | skills | `/api/whitelist/posture` | | todo |
| `whitelistRemove` | skills | `/api/whitelist/remove` | | todo |
| `whitelistUpsert` | skills | `/api/whitelist` | | todo |
| `workspace` | workspace | `/api/workspace` | | todo |
| `workspaceSetupDismiss` | workspace | `/api/workspace/setup-dismiss` | | todo |
| `workspaceSetupProfile` | workspace | `/api/workspace/setup-profile` | | todo |
| `worldExportUrl` | knowledge | `/api/worlds/export` | | todo |
| `worldImport` | knowledge | `/api/worlds/import` | | todo |
| `worldUninstall` | knowledge | `/api/worlds/uninstall` | | todo |
| `worldUpdateNotices` | knowledge | `/api/worlds/update-notices` | | todo |
| `worldsList` | knowledge | `/api/worlds` | | todo |
