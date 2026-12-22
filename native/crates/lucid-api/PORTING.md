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

## bridge.ts exports

Status: `ported` (in this crate), `todo` (a later PR of this stack), `n/a` (not an engine call: window, IPC or
DOM; moves to `lucid-shell` or `lucid-ui`).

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

| `bridge.<method>` | Rust | Status |
| --- | --- | --- |
| `accountAdd` |  | todo |
| `accountAfterLimit` |  | todo |
| `accountRemove` |  | todo |
| `accountRename` |  | todo |
| `accountSwitch` |  | todo |
| `accounts` |  | todo |
| `addReportRepo` |  | todo |
| `agentDelete` |  | todo |
| `agentExport` |  | todo |
| `agentFolderCancel` |  | todo |
| `agentFolderChange` |  | todo |
| `agentFolderProgress` |  | todo |
| `agentHistory` |  | todo |
| `agentHistoryRestore` |  | todo |
| `agentImport` |  | todo |
| `agentList` |  | todo |
| `agentLoad` |  | todo |
| `agentMcpTools` |  | todo |
| `agentN8nExport` |  | todo |
| `agentN8nPush` |  | todo |
| `agentRun` |  | todo |
| `agentRunApprove` |  | todo |
| `agentSave` |  | todo |
| `agentShare` |  | todo |
| `agentTalk` |  | todo |
| `agentTemplateUse` |  | todo |
| `agentTemplates` |  | todo |
| `agentTrace` |  | todo |
| `agentTraces` |  | todo |
| `agentTrust` |  | todo |
| `agentsInit` |  | todo |
| `applyPersona` |  | todo |
| `arcadeGames` |  | todo |
| `archiveNow` |  | todo |
| `archivePolicy` |  | todo |
| `archiveSession` |  | todo |
| `archivedSessions` |  | todo |
| `askLucid` |  | todo |
| `askLucidWarm` |  | todo |
| `asksage` |  | todo |
| `asksageDatasets` |  | todo |
| `asksagePersonas` |  | todo |
| `asksageTokens` |  | todo |
| `attachChat` | `Chat::attach` | ported |
| `attachmentDescribe` |  | todo |
| `attachmentPolicy` |  | todo |
| `attachmentRemove` |  | todo |
| `attachmentStage` |  | todo |
| `auth` |  | todo |
| `automationCreate` |  | todo |
| `automationDelete` |  | todo |
| `automationEnable` |  | todo |
| `automationRun` |  | todo |
| `automations` |  | todo |
| `browserClose` |  | todo |
| `browserRelayInstall` |  | todo |
| `browserRelayStatus` |  | todo |
| `browserShot` |  | todo |
| `browserStatus` |  | todo |
| `browserStop` |  | todo |
| `buddySuggest` |  | todo |
| `budget` |  | todo |
| `buildInfo` |  | todo |
| `cachePreviewShot` |  | todo |
| `canRevealPath` |  | todo |
| `canShowInFolder` |  | todo |
| `cancelChat` | `Chat::cancel` | ported |
| `cancelGoal` |  | todo |
| `capturePreview` |  | todo |
| `chatBackground` |  | todo |
| `chatStatus` | `Chat::status` | ported |
| `checkerModel` |  | todo |
| `chinaAck` |  | todo |
| `chosenModel` |  | todo |
| `clearActiveSkill` |  | todo |
| `clearIngestSessions` |  | todo |
| `cloneWorkspace` |  | todo |
| `codeActivity` |  | todo |
| `codeGraph` |  | todo |
| `codeGraphAgent` |  | todo |
| `codeGraphIngest` |  | todo |
| `collabAudit` |  | todo |
| `collabAuthorizeConnect` |  | todo |
| `collabBroadcastPreview` |  | todo |
| `collabGuestAbort` |  | todo |
| `collabGuestInbox` |  | todo |
| `collabGuestSendPrompt` |  | todo |
| `collabGuestSetModel` |  | todo |
| `collabGuestSetWorkspace` |  | todo |
| `collabJoin` |  | todo |
| `collabLeave` |  | todo |
| `collabP2PConfig` |  | todo |
| `collabPushToken` |  | todo |
| `collabRelayServe` |  | todo |
| `collabRelayServeStatus` |  | todo |
| `collabSetP2P` |  | todo |
| `collabSetRelay` |  | todo |
| `collabStart` |  | todo |
| `collabStatus` |  | todo |
| `collabStop` |  | todo |
| `commands` |  | todo |
| `config` |  | todo |
| `creatorArtifactData` |  | todo |
| `creatorArtifacts` |  | todo |
| `creatorAvatarJob` |  | todo |
| `creatorAvatarRender` |  | todo |
| `creatorAvatarTemplates` |  | todo |
| `creatorBuildGif` |  | todo |
| `creatorBuildSheet` |  | todo |
| `creatorCadArtifact` |  | todo |
| `creatorCadInspect` |  | todo |
| `creatorCadModel` |  | todo |
| `creatorCancelJob` |  | todo |
| `creatorDriftCall` |  | todo |
| `creatorDriftLibrary` |  | todo |
| `creatorDriftStatus` |  | todo |
| `creatorEditorAlign` |  | todo |
| `creatorEditorOpen` |  | todo |
| `creatorEditorSave` |  | todo |
| `creatorEndpoint` |  | todo |
| `creatorGenerateImage` |  | todo |
| `creatorHyperframesRender` |  | todo |
| `creatorImportMailbox` |  | todo |
| `creatorLibrary` |  | todo |
| `creatorMixerRender` |  | todo |
| `creatorMixerTracks` |  | todo |
| `creatorModels` |  | todo |
| `creatorOpenfilmJob` |  | todo |
| `creatorOpenfilmLook` |  | todo |
| `creatorOpenfilmRender` |  | todo |
| `creatorProbe` |  | todo |
| `creatorRender` |  | todo |
| `creatorResources` |  | todo |
| `creatorStoreArtifact` |  | todo |
| `creatorStudio` |  | todo |
| `creatorTarget` |  | todo |
| `creatorTrackAudio` |  | todo |
| `credDelete` |  | todo |
| `credEncryptionAvailable` |  | todo |
| `credList` |  | todo |
| `credRotate` |  | todo |
| `credRotateFile` |  | todo |
| `credStore` |  | todo |
| `credStoreFile` |  | todo |
| `deleteSession` |  | todo |
| `designAckOps` |  | todo |
| `designDoc` |  | todo |
| `designExport` |  | todo |
| `designPullOps` |  | todo |
| `designPushState` |  | todo |
| `detachChat` | `Chat::detach` | ported |
| `dev` |  | todo |
| `editorRead` |  | todo |
| `editorSave` |  | todo |
| `embeddingsConfig` |  | todo |
| `embeddingsReindex` |  | todo |
| `embeddingsTest` |  | todo |
| `engineProbe` |  | todo |
| `engineeringBrief` |  | todo |
| `engineeringBriefAudio` |  | todo |
| `engineeringBriefCkl` |  | todo |
| `engineeringBriefPoam` |  | todo |
| `evalReport` |  | todo |
| `evalRollup` |  | todo |
| `explainCommand` |  | todo |
| `exportHistory` |  | todo |
| `figmaImport` |  | todo |
| `fleetAnswer` |  | todo |
| `fleetAuto` |  | todo |
| `fleetBoardAgents` |  | todo |
| `fleetBoardCreate` |  | todo |
| `fleetBoardLayout` |  | todo |
| `fleetBoardMove` |  | todo |
| `fleetBoardRemove` |  | todo |
| `fleetBoardRename` |  | todo |
| `fleetBoards` |  | todo |
| `fleetBoardsPrune` |  | todo |
| `fleetCancel` |  | todo |
| `fleetDemote` |  | todo |
| `fleetDrain` |  | todo |
| `fleetGoal` |  | todo |
| `fleetGoalControl` |  | todo |
| `fleetGoalCriterion` |  | todo |
| `fleetGoalSet` |  | todo |
| `fleetPromote` |  | todo |
| `fleetPromoted` |  | todo |
| `fleetPrompt` |  | todo |
| `fleetQueueAdd` |  | todo |
| `fleetQueueMove` |  | todo |
| `fleetQueuePeek` |  | todo |
| `fleetQueueRemove` |  | todo |
| `fleetQueueTake` |  | todo |
| `fleetRemove` |  | todo |
| `fleetRespawn` |  | todo |
| `fleetRetry` |  | todo |
| `fleetReview` |  | todo |
| `fleetReviewSend` |  | todo |
| `fleetSetModel` |  | todo |
| `fleetSpawn` |  | todo |
| `fleetStatus` |  | todo |
| `fleetStop` |  | todo |
| `fleetTaskAdd` |  | todo |
| `fleetTaskCancel` |  | todo |
| `fleetTaskCheck` |  | todo |
| `fleetTranscript` |  | todo |
| `fleetWatch` |  | todo |
| `getSettings` | `Client::settings` | ported |
| `guides` |  | todo |
| `headroom` |  | todo |
| `health` | `Client::session_health` | ported |
| `healthTick` | `Client::health_tick` | ported |
| `historyTransferInfo` |  | todo |
| `imageEdit` |  | todo |
| `imageModels` |  | todo |
| `importHistory` |  | todo |
| `incidentReport` |  | todo |
| `incidentSeen` |  | todo |
| `incidentUpdate` |  | todo |
| `incidents` |  | todo |
| `intelNews` |  | todo |
| `interject` |  | todo |
| `isElectron` |  | todo |
| `jobsCreate` |  | todo |
| `jobsDelete` |  | todo |
| `jobsExternalWake` |  | todo |
| `jobsList` |  | todo |
| `jobsRun` |  | todo |
| `jobsTargets` |  | todo |
| `jobsUpdate` |  | todo |
| `judgment` |  | todo |
| `judgmentResetBans` |  | todo |
| `kbActivate` |  | todo |
| `kbCounts` |  | todo |
| `kbCreate` |  | todo |
| `kbGraph` |  | todo |
| `kbIngest` |  | todo |
| `kbIngestBatch` |  | todo |
| `kbIngestCancel` |  | todo |
| `kbIngestStatus` |  | todo |
| `kbList` |  | todo |
| `kbPackExport` |  | todo |
| `kbPackImport` |  | todo |
| `kbPackInstallFromUrl` |  | todo |
| `kbPage` |  | todo |
| `kbRename` |  | todo |
| `kbRetrieve` |  | todo |
| `kgDeviceAuto` |  | todo |
| `kgDeviceEnroll` |  | todo |
| `kgDeviceForget` |  | todo |
| `kgDeviceStatus` |  | todo |
| `kgDeviceUnlock` |  | todo |
| `kgwAssetRemove` |  | todo |
| `kgwAssetUpload` |  | todo |
| `kgwAssetUrl` |  | todo |
| `kgwAssets` |  | todo |
| `kgwChatFile` |  | todo |
| `kgwCommit` |  | todo |
| `kgwDraft` |  | todo |
| `kgwGroomActive` |  | todo |
| `kgwGroomCancel` |  | todo |
| `kgwGroomCommit` |  | todo |
| `kgwGroomResult` |  | todo |
| `kgwGroomStart` |  | todo |
| `kgwGroomStatus` |  | todo |
| `kgwMusic` |  | todo |
| `kgwRefine` |  | todo |
| `kgwSystem` |  | todo |
| `kgwTargets` |  | todo |
| `lastModel` |  | todo |
| `listDir` |  | todo |
| `localProviderDelete` |  | todo |
| `localProviderDiscover` |  | todo |
| `localProviderEnable` |  | todo |
| `localProviderTest` |  | todo |
| `localProviderUpsert` |  | todo |
| `localProvidersList` |  | todo |
| `loopRunStats` |  | todo |
| `loopScopes` |  | todo |
| `managed` |  | todo |
| `marketAuthClear` |  | todo |
| `marketAuthGet` |  | todo |
| `marketAuthPut` |  | todo |
| `marketAuthRenew` |  | todo |
| `marketReceipts` |  | todo |
| `marketReceiptsPut` |  | todo |
| `mcpList` |  | todo |
| `mcpRemove` |  | todo |
| `mcpToggle` |  | todo |
| `mcpUpsert` |  | todo |
| `meetingDetail` |  | todo |
| `meetingTodoMark` |  | todo |
| `meetings` |  | todo |
| `meetingsPair` |  | todo |
| `memory` |  | todo |
| `modelEndpointAdd` |  | todo |
| `modelEndpoints` |  | todo |
| `modes` |  | todo |
| `mxcPrepare` |  | todo |
| `netStatus` |  | todo |
| `newSession` |  | todo |
| `oauthCode` |  | todo |
| `oauthLogin` |  | todo |
| `oauthLoginAccepted` |  | todo |
| `oauthLoginWarning` |  | todo |
| `oauthLogout` |  | todo |
| `oauthLogoutAll` |  | todo |
| `onKgDeviceUnlocked` |  | todo |
| `openExternal` |  | todo |
| `openRemoteSpokesAdmin` |  | todo |
| `pastReport` |  | todo |
| `pastReports` |  | todo |
| `pathForFile` |  | todo |
| `perCallModel` |  | todo |
| `personal` |  | todo |
| `personalAiExtract` |  | todo |
| `personalChangePassphrase` |  | todo |
| `personalCuiArchive` |  | todo |
| `personalCuiDestroy` |  | todo |
| `personalCuiLock` |  | todo |
| `personalCuiMigrate` |  | todo |
| `personalCuiSetup` |  | todo |
| `personalCuiUnlock` |  | todo |
| `personalEnable` |  | todo |
| `personalExportVault` |  | todo |
| `personalExports` |  | todo |
| `personalForget` |  | todo |
| `personalGraph` |  | todo |
| `personalImport` |  | todo |
| `personalImportCancel` |  | todo |
| `personalImportEstimate` |  | todo |
| `personalImportStatus` |  | todo |
| `personalLock` |  | todo |
| `personalRelate` |  | todo |
| `personalScope` |  | todo |
| `personalSetup` |  | todo |
| `personalUnlock` |  | todo |
| `personalUnrelate` |  | todo |
| `pickFile` |  | todo |
| `pickFolder` |  | todo |
| `pickFolderNative` |  | todo |
| `pluginsHealth` |  | todo |
| `pluginsInspectFile` |  | todo |
| `pluginsInstallFile` |  | todo |
| `pluginsInstallFromUrl` |  | todo |
| `pluginsInstallOffered` |  | todo |
| `pluginsLicense` |  | todo |
| `pluginsList` |  | todo |
| `pluginsRestore` |  | todo |
| `pluginsStart` |  | todo |
| `pluginsStop` |  | todo |
| `pluginsUninstall` |  | todo |
| `preflightAudit` |  | todo |
| `previewEgressAllows` |  | todo |
| `previewElectronDetect` |  | todo |
| `previewElectronLaunch` |  | todo |
| `previewFile` |  | todo |
| `previewImage` |  | todo |
| `previewInspectNext` |  | todo |
| `previewInspectResult` |  | todo |
| `previewProbe` |  | todo |
| `previewProbeInfo` |  | todo |
| `previewServeUrl` |  | todo |
| `rateLimits` |  | todo |
| `recoveryRecover` |  | todo |
| `recoveryResume` |  | todo |
| `recoveryState` |  | todo |
| `refreshConfig` |  | todo |
| `relaunch` |  | todo |
| `releaseCleanup` |  | todo |
| `releaseCleanupAck` |  | todo |
| `reloginRestored` |  | todo |
| `remoteAgentList` |  | todo |
| `remoteAgentRemove` |  | todo |
| `remoteAgentToggle` |  | todo |
| `remoteAgentUpsert` |  | todo |
| `remoteSpokeAct` |  | todo |
| `remoteSpokeApprovals` |  | todo |
| `remoteSpokeDecide` |  | todo |
| `remoteSpokeRecall` |  | todo |
| `remoteSpokeStatus` |  | todo |
| `remoteSpokes` |  | todo |
| `removeRecentWorkspace` |  | todo |
| `repoChoices` |  | todo |
| `repoContext` |  | todo |
| `repoGithub` |  | todo |
| `report` |  | todo |
| `reportArchive` |  | todo |
| `reportDelete` |  | todo |
| `reportRepos` |  | todo |
| `reportRestore` |  | todo |
| `reportToKg` |  | todo |
| `reports` |  | todo |
| `respondPermission` | `Chat::respond_permission` | ported |
| `restartEngine` |  | todo |
| `restoreSession` |  | todo |
| `resultWindow` |  | todo |
| `resumableLoops` |  | todo |
| `resumeSession` |  | todo |
| `revealPath` |  | todo |
| `runGoal` |  | todo |
| `sandboxGrantAdd` |  | todo |
| `sandboxGrantRevoke` |  | todo |
| `sandboxMode` |  | todo |
| `saveAsksage` |  | todo |
| `saveEditedImageAs` |  | todo |
| `saveKey` |  | todo |
| `saveProfile` | `Client::update_settings` (`username`, `email`) | ported |
| `saveRole` | `Client::update_settings` (`role`) | ported |
| `saveUsername` | `Client::update_settings` (`username`) | ported |
| `searchSessions` |  | todo |
| `secretCancel` |  | todo |
| `secretFallback` |  | todo |
| `secretFallbackWait` |  | todo |
| `secretManagerInfo` |  | todo |
| `secretManagerRecord` |  | todo |
| `secretPending` |  | todo |
| `secretSubmit` |  | todo |
| `secretSubmitFile` |  | todo |
| `security` |  | todo |
| `securityAck` |  | todo |
| `securityApprove` |  | todo |
| `securityDismiss` |  | todo |
| `securityDismissAll` |  | todo |
| `sendPrompt` | `Chat::send_prompt` | ported |
| `sessionBusy` |  | todo |
| `sessionMessages` |  | todo |
| `sessionMode` |  | todo |
| `sessions` |  | todo |
| `setActiveSkill` |  | todo |
| `setChatBackground` |  | todo |
| `setCheckerModel` |  | todo |
| `setChinaAck` |  | todo |
| `setChosenModel` |  | todo |
| `setCodeGraphAgent` |  | todo |
| `setConfig` |  | todo |
| `setDeveloperMode` |  | todo |
| `setEmbeddingsConfig` |  | todo |
| `setGovconCui` | `Client::update_settings` (`govcon_cui`) | ported |
| `setHeadroom` |  | todo |
| `setJudgment` |  | todo |
| `setMode` |  | todo |
| `setPerCallModel` |  | todo |
| `setRateLimitProbe` |  | todo |
| `setResultWindow` |  | todo |
| `setSessionMode` |  | todo |
| `setTheme` | `Client::update_settings` (`theme`) | ported |
| `setThirdPartyAck` |  | todo |
| `setTourSeen` | `Client::update_settings` (`tour_seen`) | ported |
| `setUiMode` |  | todo |
| `setUiPref` |  | todo |
| `setVoiceSettings` |  | todo |
| `setWhatsNewSeen` | `Client::update_settings` (`whats_new_seen`) | ported |
| `setWhitelistPosture` |  | todo |
| `setWorkspace` |  | todo |
| `setWorldUpdateNotices` |  | todo |
| `setZoom` |  | todo |
| `showInFolder` |  | todo |
| `skillActivated` |  | todo |
| `skillImport` |  | todo |
| `skillInspect` |  | todo |
| `skillRemove` |  | todo |
| `skillRescan` |  | todo |
| `skillStudioAnalyze` |  | todo |
| `skillStudioDraft` |  | todo |
| `skills` |  | todo |
| `skipEmail` | `Client::update_settings` (`skip`) | ported |
| `speak` |  | todo |
| `stopCall` |  | todo |
| `subagents` |  | todo |
| `systemStatus` |  | todo |
| `thirdPartyAck` |  | todo |
| `timelineList` |  | todo |
| `timelineSession` |  | todo |
| `transcribe` |  | todo |
| `triviaReseed` |  | todo |
| `uiPrefs` |  | todo |
| `usage` |  | todo |
| `usageLimits` |  | todo |
| `userCommandCreate` |  | todo |
| `userCommandDelete` |  | todo |
| `userCommands` |  | todo |
| `vaultDest` |  | todo |
| `visionCall` |  | todo |
| `visionJob` |  | todo |
| `voiceDigest` |  | todo |
| `voiceEndpointActivate` |  | todo |
| `voiceEndpointImport` |  | todo |
| `voiceEndpointRemove` |  | todo |
| `voiceEndpoints` |  | todo |
| `voiceSettings` |  | todo |
| `voices` |  | todo |
| `whisperInstall` |  | todo |
| `whisperRemove` |  | todo |
| `whisperStart` |  | todo |
| `whisperStatus` |  | todo |
| `whisperStop` |  | todo |
| `whitelistList` |  | todo |
| `whitelistPosture` |  | todo |
| `whitelistRemove` |  | todo |
| `whitelistUpsert` |  | todo |
| `workspace` |  | todo |
| `workspaceSetupDismiss` |  | todo |
| `workspaceSetupProfile` |  | todo |
| `worldExportUrl` |  | todo |
| `worldImport` |  | todo |
| `worldUninstall` |  | todo |
| `worldUpdateNotices` |  | todo |
| `worldsList` |  | todo |
