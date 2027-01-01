// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/dev.ts
//
// Dev/preview server for the desktop renderer. Serves the static renderer,
// bundles renderer/app.ts → /app.js on the fly (Bun.build, browser target), and
// exposes the same live /api/security + /api/memory used by the web dashboard.
// Electron loads this exact renderer; this server makes it runnable + screenshot-
// able in a plain browser (the bridge falls back to simulated chat there).
//
//   bun run desktop:web        # http://localhost:5319

import { join, dirname, basename } from "node:path";
import { request as httpRequest } from "node:http";
import { existsSync, readFileSync, writeFileSync, mkdirSync, renameSync } from "node:fs";
import { ndjsonStream } from "./chat_stream.ts";
import { ENGINE_EXIT_PORT_BUSY } from "./engine_boot.ts"; // P-PORTGUARD.2: the bind-failure exit code main classifies on
import { discoveryDir, discoveryPath, engineDataDir, makeEngineFilesDir, nonceDir, noncePath, pidAlive, removeOwnDiscovery, resolveNonceGroup, takeOwnPort, writeDiscovery, writeNonceRecord, type EngineNonceRecord } from "./engine_discovery.ts"; // P-TUI.0 (ADR-0419), ADR-0503, ADR-R014
import { ownPidAlive, CliClients, cliAttachRequestOk } from "./cli_attach.ts"; // P-TUI.1: lucid in a terminal as a channel client
import { parentAlive, parentWatchConfig } from "./parent_watch.ts"; // P-PORTGUARD.2: never outlive the Electron main
import { buildEngineeringUpdate, mergeUpdates, renderEngineeringBrief, buildPodcastScript, renderScript, activityTotals, type EngineeringUpdate, type PodcastBackend, type BriefRole } from "../harness/brief/engineering_update.ts";
import { buildComplianceRows, renderPoamCsv, renderCkl } from "../harness/brief/compliance.ts"; // P-REPORT.6/.8: POA&M + CKL
import { renderTurnEvalReport, evalMetricsForTurn, type ObservedTool, type ObservedTurn } from "../harness/brief/eval_report.ts"; // P-CHAT.C (ADR-0190): settled-turn Model-Evaluation report
import { recordEvalMetrics, EVAL_METRICS_LOG_PATH } from "./eval_metrics_log.ts"; // P-EVAL.3 (ADR-0187): persist per-run eval metrics
import { LATENCY_LOG_PATH } from "./latency_log.ts"; // P-EVAL.2: the latency JSONL ledger
import { ingestEvalMetrics, readEvalMetricsRows } from "../harness/memory/eval_metrics_ingest.ts"; // P-EVAL.3 Part B: cross-run rollup
import { ingestLatency, readLatencyCalls } from "../harness/memory/latency_ingest.ts"; // P-EVAL.2: persisted latency
import { renderEvalMetricsRollupMarkdown } from "../harness/brief/eval_metrics_report.ts"; // P-EVAL.3 Part B
import { rollupLatency, renderLatencyRollupMarkdown } from "../harness/brief/evals.ts"; // P-EVAL.1 latency rollup
import { mkdtempSync, rmdirSync, rmSync } from "node:fs"; // P-EVAL.3 Part B: throwaway rollup DB
import { appendFileSync, copyFileSync } from "node:fs"; // CREATOR-0 (ADR-0281): the append-only track ledger
import { execFileSync } from "node:child_process"; // CREATOR-0 (ADR-0283): the fixed-argv GPU query
import { tmpdir, totalmem, cpus, freemem } from "node:os";
import { buildChangeGraph, buildSchemaChanges, renderAnnexes } from "../harness/brief/change_graph.ts"; // P-REPORT.8: report annexes
import { clean, foldActivity, renderRepoActivityAnnex } from "../harness/brief/repo_activity.ts"; // P-REPORT.9: cross-repo activity annex
import { addReportRepo, collectRepoActivity, ghAvailable, listReportRepos, periodStart, reportPeriod, windowDiff, type RepoSelection } from "./repo_collect.ts"; // P-REPORT.9 (ADR-0162)
import { loadChatBg, saveChatBg, type ChatBg } from "./chat_bg.ts"; // P-APPEAR.1: personalized chat background
import { ingestCodeGraph, loadCodeGraph } from "./code_graph.ts"; // P-KG-CODE.1: workspace code graph
import { ingestSymbolGraph, loadSymbolGraph } from "./symbol_graph.ts"; // P-KG-SYM.1: AST symbol graph
import { assessSystem, sampleSystem, topProcesses, type ProcGroup, type ProfileIo, type SystemSnapshot, type SystemVerdict } from "./system_profile.ts"; // P-SYSRES.1: resource guard
import { flavorInfo, buildInfoView, normalizeUiMode, resolveBuildFlavor, uiModePosture, type UiMode } from "./build_flavor.ts"; // CREATOR-0 (ADR-0279)
import { buildCapabilities, fixBuildCapabilities, resolveEngineBuildCapabilities, stampedPackageJson, type ReadRange } from "./build_capabilities.ts"; // P-CAPS.1 (ADR-0829)
import { reportedCrashDumpDir } from "./crash_dumps.ts"; // P-CRASHDUMP.1 (ADR-0748)
import { buildLocalAgentManifest, writeLocalAgentManifest } from "./local_agent_manifest.ts"; // P-LEGIBLE.1 (ADR-0384)
import { mcpServersForAcp } from "./settings_store.ts"; // P-LEGIBLE.1: the configured MCP servers the manifest declares
import { APP_VERSION } from "./version.ts"; // CREATOR-0: /api/build-info reports the single-sourced version
import { acknowledgeReleaseCleanup, pendingReleaseCleanup, readMarker as readReleaseMarker, runReleaseCleanup } from "./release_cleanup.ts"; // ADR-0542
import { annotateRelogin, clearDisplaced, forgetOauth, observeOauth } from "./oauth_relogin.ts"; // P-AUTH.RELOGIN1 (ADR-0640)
import {
  CREATOR_PRESSURE_PCT, CREATOR_SUSTAIN_MS, CREATOR_WARM_PCT, creatorAdmission, freshnessOf, gpuFromDcgm,
  pushCreatorSample, sampleCreatorCpu, sampleLocalGpu, sampleOf, telemetryFromAgentJson, validateRemoteTarget,
  type CreatorResourcesData, type CreatorSample, type TargetTelemetry,
} from "./creator_monitor.ts"; // CREATOR-0 (ADR-0283): normalized CPU/GPU telemetry + job admission
import { CREATOR_PROVIDER_IDS, creatorRegistryStatus, creatorSpec, type CreatorCapabilityId, type CreatorEndpointDef, type CreatorProviderId, type CreatorProviderStatus } from "./creator_registry.ts"; // CREATOR-0 (ADR-0282)
import { cuiProviderVerdict, cuiRefusal, gateCreatorProvider, isLoopbackHost, type CuiVerdict } from "./cui_policy.ts"; // CUI lockdown verdict for every provider-reaching Creator route
import { scanCreatorMailbox, type CreatorMailboxReport } from "./creator_mailbox.ts"; // lucid-creator-endpoint v1 mailbox import
import { DgxAvatarClient, buildAvatarSpec } from "./creator_dgx_avatar.ts"; // DGX avatar service client (contract 2a)
import { DgxCadClient, buildCadModelRequest, checkInspectName, modelRunBody, CAD_ARTIFACT_ID, CAD_MAX_UPLOAD_BYTES } from "./creator_dgx_cad.ts"; // DGX CAD service client (contract 2c)
import {
  DgxVisionClient, buildVisionRequest, checkVisionImage, decodeB64, isVisionOp, parseVisionResult, visionRemoteRow,
  VISION_MAX_IMAGE_BYTES, type VisionImage, type VisionRemoteRow,
} from "./creator_dgx_vision.ts"; // Design suite: DGX vision service client (design contract section 4)
import { DESIGN_STATE_MAX_BYTES, DesignStore, planDesignExport, planHyperframesExport } from "./creator_design.ts"; // Design suite: state, agent-op queue, export validation
// The child spawn shape is HyperFrames' (OpenfilmSpawn is the same type); one spawn helper serves both CLIs.
import { planHyperframesRender, preflightHyperframes, runHyperframesRender, type HyperframesFormat, type HyperframesQuality, type HyperframesSpawn as CreatorChildSpawn } from "./creator_hyperframes.ts"; // local HyperFrames renders
import {
  planOpenfilmLook, planOpenfilmRender, preflightOpenfilm, runOpenfilmLook, runOpenfilmRender,
  type OpenfilmDeps, type OpenfilmDirEntry, type OpenfilmFormat, type OpenfilmLookVerdict,
} from "./creator_openfilm.ts"; // CREATOR-OPENFILM (ADR-0457): local OpenFilm look + render
import { addTrack, foldLibrary, libraryLedger, libraryStats, removeTrack, trackAudio, updateTrack, type CreatorTrack, type LibraryIo, type LibraryStats, type TrackOrigin } from "./creator_library.ts"; // CREATOR-0 (ADR-0281)
import {
  ComfyClient, applyWorkflowTemplate, artifactDir, artifactLedger, buildGif, buildSpriteSheet, decodePngDataUrl,
  decodeWireFrames, foldArtifacts, storeArtifact, type ArtifactIo, type ArtifactKind, type CompositionInput,
  type CreatorArtifact,
} from "./creator_image.ts"; // CREATOR-IMG (ADR-0291): generation, mixing, sheets, GIFs, memes
import { decodeTimelineDoc, measureEditorAlignment, openEditor, saveEdit, type EditorIo } from "./creator_editor.ts"; // CREATOR-2 (ADR-0286): the follow-along audio editor
import { decodeMixGraph, mixerTracks, renderAndSaveMix } from "./creator_mixer.ts"; // CREATOR-5 (ADR-0289): the mixer
import { openComfyProgress, runRenderPipeline, type PipelineDeps, type ScanVerdict } from "./creator_pipeline.ts"; // CREATOR-3 (ADR-0287): the video/3D pipeline + its /ws telemetry
import { blenderJobNeed, runBlenderRender, type SpawnLike } from "./creator_blender.ts"; // CREATOR-3: Blender background renders
import { manifestCapabilities, parseModelManifest, reconcileManifest } from "../harness/creator/model_manifest.ts"; // CREATOR-3: declared models, reconciled against the probe
import type { MediaKind } from "../harness/creator/comfy_stream.ts"; // CREATOR-3: the closed media kinds
import { scanAndDecide } from "../harness/security/gate.ts"; // CREATOR-3: the fail-closed gate every artifact's metadata passes
import { ProbeCache, probeProvider, type ProbeDeps, type ProbeResult, type WhistleProbeAnswer } from "./creator_probe.ts"; // CREATOR-1 (ADR-0292): capability probes
import { DriftActivityLog, DriftClient, defaultDriftExePaths, driftSessionEndpointDef, driftSessionPath, driftSessionStatus, parseDriftSession, planDriftLibraryImport, type DriftActivityEntry, type DriftSessionState } from "./creator_drift.ts"; // CREATOR-DRIFT: CutWire Drift over its localhost agent protocol
import { driftOpPolicy, isDriftMutation, summarizeDriftCall } from "../harness/creator/drift_policy.ts"; // CREATOR-DRIFT: the shared CUI / mutation policy
import {
  closeLeftJobs, createJob, finishJob, jobStats, listJobs, recordJobArtifact, requestJobCancel, startJob,
  type CreatorJobKind, type JobAdmissionSnapshot, type JobIo,
} from "./creator_jobs.ts"; // CREATOR-1 (ADR-0292): the durable job ledger
import { saveSpecFile, loadSpecFile, listSpecFiles, deleteSpecFile, saveSpecTrust, saveImportedSpec, loadSpecTrust, listSpecHistory, loadSpecRevision, exportDir, shareStem } from "../harness/agent/file_store.ts"; // P-AGENT.2b/.9/.17: spec persistence + trust sidecar + revisions
import { validateSpec } from "../harness/agent/spec.ts"; // P-AGENT.1: fail-closed Agent Spec validation
import { buildAgent } from "../harness/agent/compiler.ts"; // P-AGENT.3: spec -> AgentBundle
import { exportBundle, writeExportPackage, EXPORT_TARGETS, type ExportTarget } from "../harness/agent/export.ts"; // P-AGENT.6: enterprise export
import { exportPortableAgent, parsePortableAgentJson, setupInstructions } from "../harness/agent/portable.ts"; // P-AGENT.9: shareable .lucid-agent JSON
import { specToN8n, n8nToSpec, isN8nWorkflowJson } from "../harness/agent/n8n.ts"; // P-AGENT.10: n8n interop
import { connectorStatus, runConnector } from "./addon_seam.ts"; // P-AGENT.10: enterprise add-on seam
import { importSpec } from "../harness/agent/import_gate.ts"; // P-AGENT.5/.9: fail-closed imported spec scan + trust label
import { ScannerClient } from "../harness/security/scanner_client.ts";
import { startAgentRun, approveAgentRun } from "./agent_run.ts"; // P-AGENT.4-live/.11a: gated runs + enforced approval halts
import { listTraces, loadTrace } from "../harness/agent/trace.ts"; // P-AGENT.13: run traces
import { probeEnabledServers } from "./mcp_probe.ts"; // P-AGENT.12: MCP tool discovery for the Builder catalog
import { cleanCopies, removeOldCopies } from "./report_copy.ts";
import { archiveBrief, deleteBrief, listBriefs, readBrief, restoreBrief, saveBrief } from "./report_store.ts";
import { OpenAiCompatibleTtsBackend } from "../harness/brief/tts_backend.ts";
import { ElevenLabsTtsBackend, ElevenLabsSttBackend, elevenLabsMusic, elevenLabsSpeak, listElevenVoices } from "../harness/voice/elevenlabs.ts";
import { TTS_PROVIDERS, mapDotsVoices, normalizeTtsProvider, resolveVoice, ttsEngineStatus, voicesForProvider, type TtsProviderInfo } from "../harness/voice/catalog.ts"; // P-VOICE.2 (ADR-0247) + P-VOICE.6 dots
import { digestSpokenReply } from "../harness/voice/spoken_digest.ts"; // P-VOICE.6: slow-engine spoken digest
import { parseVoiceEndpointConfig } from "../harness/voice/voice_endpoint.ts"; // P-VOICE.7: portable endpoint contract
import { activateVoiceEndpoint, importVoiceEndpoint, removeVoiceEndpoint, type VoiceSettings } from "./settings_store.ts";
import { noAccountInUse } from "./provider_error.ts";
import { enclaveHostSet, httpHost, lockdownEgressExempt, lockdownVoiceVerdict, type VoiceKind } from "./lockdown_route.ts"; // CUI lockdown: cloud voice refused, loopback/enclave engines allowed
import { OpenAiCompatibleSttBackend, WhisperCppSttBackend, WhistleSttBackend, sttTransportFailed } from "../harness/voice/transcription.ts";
import { WhistleClient, type WhistleTranscriber } from "../harness/voice/whistle_client.ts"; // CREATOR-WHISTLE (ADR-0432): the one in-process STT worker
import { WHISTLE_ASSETS, WHISTLE_MODEL_SHA256, resolveWhistleDir, verifyWhistleAsset } from "./whistle_assets.ts"; // CREATOR-WHISTLE: pinned assets
import { stageWhistleAssets } from "./whistle_stage.ts"; // CREATOR-WHISTLE: dev-run staging of the pinned assets
import { installWhisper, removeWhisperModel, shouldAutostartWhisper, startWhisper, stopWhisper, whisperOwned, whisperStatus as whisperRuntimeStatus, type WhisperRuntimeDeps } from "./whisper_runtime.ts"; // P-STT.2b: managed offline Whisper
import { downloadWhisperModel, leftWhisperServers, resolveWhisperBin, spawnWhisperServer } from "./whisper_manager.ts";
import { stageWhisperBinary } from "./whisper_binary_stage.ts"; // P-STT.7: dev-run pinned-binary staging
import { whisperServeUrl, type WhisperTier } from "./whisper_install.ts";
import { devSnapshot, securitySnapshot, type SecuritySnapshot } from "../tools/web/data.ts";
import { sandboxStatus } from "./sandbox_status.ts"; // P-SANDBOX.5 (ADR-0169)
import { addGrant, applyGrantAce, approveFolder, claimFolder, grantsFile, loadGrants, managedPolicyFolderPlan, migrateLegacyGrants, NO_GRANT_STORE, revokeGrantAce, revokeSavedGrant, sandboxGrantsView, saveGrants, setLoopbackRegistrationElevated, verifiedMxcFolders, type GrantMode } from "./sandbox_grants.ts"; // P-SANDBOX.8: user-approved directory grants
import { repoAsset, resolvedRepo } from "./repo_root.ts"; // P-SANDBOX.8: the bundled lucid-appcontainer helper, probed-root resolved (ADR-0356)
import { ensureNetdiagWatch, startNetdiagWatch, stopNetdiagWatch, netdiagView } from "./netdiag.ts";
import { activateLandedIdentity, clearAllOauthCredentials, credentialSnapshot, disconnectCredential, landedIdentity } from "./auth_vault.ts";
import { clearOauthFailure, extractOauthFailure, getOauthFailure, recordOauthFailure } from "./oauth_failure.ts";
import { DeviceCodeScanner, deviceUrlAllowed, isShowCodeLogin, vaultProviderFor } from "./device_code.ts"; // P-PROV.3: OpenAI device-code sign-in
import { mxcBootTaskInstalled, mxcHost, resetMxcProbeCache, runMxcHostPrepElevated } from "./mxc_runtime.ts"; // P-MXC.1 (ADR-0441): the MXC executor posture + host prep
import { GUIDE_FILES } from "./guides_manifest.ts";
import { ARCADE_GAMES } from "./arcade_games.ts";
import { FrameTickets } from "./frame_tickets.ts"; // ADR-R010: the old window beside the Rust app
import { approveBlock, dismissAllBlocks, dismissBlock, liveBlocks } from "./security_log.ts";
import { ackArtifact, ackFindings, ackView } from "./security_ack.ts"; // P-SECACK.1 (ADR-0170)
import { deleteSteps, readTurnSteps, syncStepTurns } from "./session_steps.ts"; // P-RESUME.1 (ADR-0171)
import { probeRateLimits } from "./ratelimit_probe.ts";
import { UsageMeterStore } from "./usage_meter.ts"; // P-USAGE.1 (ADR-0790): status-bar usage meter from captured rate-limit headers
import { OBS_DB_PATH, obsKey, cachedCodeActivity, codeActivity, setCodeActivityStore, setUsageLedgerStore, memorySnapshot, rateLimits, sessionPathById, usageLedger, type CodeActivity, type UsageLedger } from "../tools/memory_data.ts";
import { backend, containLaneSpawn, enforceOneActiveAccounts, fleetLaneArgv, laneWebSearch, interjectChildEnv, judgePlan, perCallModelView, NotTaken, TURN_ALREADY_RUNNING, type JudgePlan } from "./acp_backend.ts";
import { incidentView, lastSessionPath, parseIncidentIdBody, parseIncidentUpdate, parseResumeBody, type LastSession, readLastSession, writeLastSession } from "./engine_recovery.ts"; // P-RECOVER.1 (ADR-0385)
import { engineDataRoot, incidentReport, listIncidents, markIncidentSeen, updateIncident } from "./incident_store.ts"; // P-RECOVER.1 (ADR-0385)
import { FleetLaneManager, parseStageId, TRANSCRIPT_MAX_TURNS, type AnswerResult, type LaneTurnRecord } from "./fleet_lanes.ts"; // P-FLEET.L1: local lanes + the fleet grid
import { heldLaneAlive, heldSessionIn, HolderPool, processStartIdAsync } from "./lane_holder.ts"; // P-HOLDER.1 (ADR-0534): lanes outlive the engine
import { endpointPath, namesAnotherEngine } from "../harness/omp/engine_endpoint.ts";
import { stopForUpdate, updateCheck } from "./update_lanes.ts"; // P-HOLDER.2 (ADR-0574): the lanes an update meets
import { answerChannel, CHANNEL_ROUTES, type ChannelRequest, channelAdmits } from "./lane_channel.ts"; // LH-03 (ADR-0544): a held lane's channel
import { channelProofOfDigest } from "../harness/omp/engine_channel.ts";
import { ASK_CHANGED, displayStatus } from "./collab/fleet_status.ts"; // P-STUCK-SHOW.3 (ADR-0521): phone guests see likely-stuck spokes too
import { sessionLive, withLiveState, type SessionLiveSpoke } from "./session_owner.ts"; // P-SWITCH.2 (ADR-0404): one session, one owner
import { addInterject, addPeerNote, awaitPeerReply, carryPendingNotes, drainInterjects, drainPeerNotes, guestNoteWaits, IMAGES_NOT_ADDED, notAddedText, pendingInterjectCount, waitingNotes } from "./interject_store.ts"; // P-INTERJECT.1 + P-PWA-FLEET.1: mid-turn operator notes; P-OWN.1: peer notes
import { CheckoutRegistry, gitDirtyPaths, type CheckoutSession } from "./checkout_registry.ts"; // P-OWN.1: who is writing in which checkout
import { WRITE_WAIT_MAX_MS, writeRefusal, type WaitView } from "./write_claims.ts"; // P-WAIT.1: file-scoped write waits
import { browserProcesses, setBrowserProcessSource, type ProcessView } from "./process_view.ts"; // P-INTERJECT.1: the /api/processes shape + wave-2 browser seam
import { completeBrowserCommand, drainBrowserCommands, enqueueBrowserCommand, failAllBrowserCommands, getBrowserStatus, lastBrowserActivityAt, latestBrowserShot, setBrowserStatus, setLatestBrowserShot, waitBrowserResult } from "./browser_control.ts"; // P-BROWSER.1 (wave 2): agent-browser mailbox + status
import { parseKeyCombo } from "./browser_keys.ts"; // P-BROWSER.2: shared combo parse, so a typo fails fast at the route
import { isBrowserAction, isBrowserPageShape } from "./browser_snapshot.ts"; // P-JEV.4 (ADR-0379): the policy's act/snapshot shapes
import { FleetGoal } from "./fleet_goal.ts"; // P-AOS.1 (ADR-0452): the standing fleet goal + the AOS-1 heartbeat
import { addAgents, createBoard, dropAgents, moveBoard, openBoards, parseAgentsBody, parsePruneBody, pruneBoards, removeBoard, renameBoard, setLayout } from "./fleet_boards.ts"; // P-FLEET-BOARDS.1 (ADR-0601): the Fleet window's boards
import { appendLaneLedger, isTimelineKind, laneSessionNames, listTimeline, readLaneLedger, relocateLaneLedger } from "./timeline.ts"; // P-FLEET.L5: lane-session ledger + the reviewable timeline; P-SCHED.1 reads it to recover a job's lane; P-SESS-SEARCH.1 tags spoke sessions
import { JobScheduler, type LedgerHit } from "./job_scheduler.ts"; // P-SCHED.1 (ADR-0443): scheduled lane jobs
import { newReportIn, openReport, renderReport, saveReport } from "./job_report.ts"; // P-SCHED.REPORT1 (ADR-0860)
import { createJob as createScheduledJob, jobTargetRepo, loadJobs, normalizeJobSpec, saveJobs, updateJob, nextFireAt, jobsFile } from "./scheduled_jobs.ts"; // P-SCHED.1 (aliased: creator_jobs.ts exports a createJob too, and the second import silently replaced the first at runtime)
import { armJob, armSnapshot, CLI_CLIENT_HEADER, editResigns, injectTokenMeta, isUiHeartbeat, publishTokenDiscovery, setArmKey, shutdownRefusal, snapshotState, uiAttachedAt, wakeJob } from "./job_wake.ts"; // P-WAKE.1 (ADR-0483): external wake
import { applyWakeTask, type Platform as OsPlatform, type WakeTaskAction } from "./os_schedule.ts"; // P-WAKE.1: one OS task per armed job
import { ephemeralInstallReason, externalWakeState, jobOsTasks, launcherKey, REARM_TO_KEEP, startupWake, type ExternalWakeState, type OsTaskDeps } from "./job_os_task.ts"; // P-WAKE.1: arm, disarm and delete wiring
import { loadJobArmKey, type JobArmKey } from "./job_arm_key.ts"; // P-WAKE.1: the vault-held key the arm snapshot is signed with
import { keyringAnswered, readKeyringInBackground, readVault } from "./engine_vault.ts";
import { keyVaultDir } from "./settings_store.ts";
import { jobAutoAllowed, managedFleetMaxLanes, managedJobsPolicy, managedMcpListed } from "./managed_config.ts"; // P-WAKE.1 (ADR-0483 item 6): jobs.* and fleet.maxLanes
import type { ScheduledJob } from "./scheduled_jobs.ts";
import { firesBetween } from "./cron.ts"; // P-SCHED.1
import { LIVE_HEARTBEAT_MS, otherEnginesOpenSessions, otherEnginesSessions, publishLiveSessions, withdrawLiveSessions } from "./live_sessions.ts"; // P-SESS-ARCHIVE.1: sessions other engines hold
import { archivedSessions, archivePolicy, archiveSession, autoArchive, clearAskLucidSessions, clearIngestSessions, deleteSession, flushSessionIndex, listSessions, rekeySessions, restoreSession, searchSessions, sessionMessages, type ArchiveRun, type SpokeFilter } from "./sessions.ts";
import { isRiskGatedLogin, lockdownLoginRefusal, loginUrlPattern, loginWarningFor, providerAuth, resolveOauthPromptAnswer, RISK_GATED_LOGINS, signedInToOmp, typesafeKeySet, vaultRows, type ProviderAuthSnapshot } from "./auth_status.ts";
import { parseJudgmentReport } from "../harness/judgment/trace_schema.ts"; // P-JEV.2 (ADR-0377): the loopback boundary for judgment traces
import { createLaneWorktree, laneWorktreeRecord, removeLaneWorktree } from "./lane_worktree.ts"; // P-FLEET.WT1: a lane in its own git worktree
import { readLaneReview, sendReviewNotes } from "./lane_review.ts"; // P-DIFFNOTE.1 (ADR-0782): Review changes on a lane
import { cloneRepo, cloneWithToken, type CloneResult, CLONE_ROOT, generalTokenHost, hostTokenForUrl, removeRecentWorkspace, setWorkspace, workspaceInfo, wsName } from "./workspace.ts";
import { FOLDER_MODES, FolderChanges, readFolderJournal, recoverFolderChange, writeFolderJournal, type FolderRunDeps } from "./agent_folder.ts"; // P-AGENT.FOLDER1 (ADR-0806)
import { ompSessionDirName } from "./session_transfer.ts"; // P-AGENT.FOLDER1: a moved folder's chats go where omp keeps the new folder's
import { ghToken, githubRepoChoices, localRepoChoices, observeToolCall, peekRepoContext, repoContext, type RepoChoiceSource } from "./repo_probe.ts"; // P-REPO.1 (ADR-0406)
import { parseWebTargets } from "./web_read_policy.ts"; // P-EGRESS.3 (ADR-0864)
import { egressAllowAllManaged, egressDecision, egressDecisionDetailed, egressPosture, unreadableNetworkFiles } from "./egress_policy.ts"; // P-PREVIEW.3b + P-NETWL.5; P-ASKLUCID.9: image edits
import { editWhitelist, loadWhitelist, removeEntry, setPosture, upsertEntry, type WhitelistEntry } from "./network_whitelist.ts"; // P-NETWL.2/.5: whitelist CRUD + posture
import { probePreviewFile, readPreviewFile } from "./preview_file.ts";
import { getState as trainerState, submitAnswer as trainerAnswer, getGames as trainerGames, setRole as trainerSetRole, useDemoPack as trainerUseDemoPack } from "./trainer_session.ts"; // P-TRAINER.7/.8 (ADR-0255) // P-PREVIEW.4: read a local file's content for the preview
import { parseImageDataUrl } from "./renderer/image_data_url.ts"; // P-IMG.1 (ADR-0208): strict image gate
import { previewImageHtml } from "./renderer/chat_images.ts"; // P-IMG.1 (ADR-0208): image → preview wrapper
// P-PREVIEW.12: findBlockedRefs / blockedRefsMessage / injectBlockedRefsBanner make the frame CSP's
// refusal of REMOTE refs legible to both the user (an in-frame banner) and the agent (the tool result),
// instead of a silently blank page.
import { blockedRefsMessage, findBlockedRefs } from "./preview_inline.ts";
import { previewServeResponse } from "./preview_serve.ts";
import { InspectRelay } from "./preview_inspect_relay.ts"; // P-PREVIEW.6b: agent preview_inspect ↔ renderer relay
import { parseFigmaFileKey, collectTopFrames, figmaBoardHtml, FIGMA_API, type BoardFrame } from "./figma_client.ts"; // P-FIGMA.1 (ADR-0154)
import { designDocPath, DESIGN_DOC_NAME } from "./design_doc.ts"; // P-FIGMA.2 / P-DESIGN.1 (ADR-0154)
import { claimPairing, markTodo, meetingDetail, meetingsView, MEETING_HUB_CRED_REF, setMeetingHubToken } from "./meetings_hub.ts"; // P-MEET.1: Meeting Hub client; loading it takes LUCID_MEETING_HUB_TOKEN out of process.env before any child spawns
import { handleVaultRoutes, setMainVaultToken } from "./vault_routes.ts"; // P-VAULT-V2.1 (ADR-0474): /api/vault/*; loading it takes LUCID_VAULT_MAIN_TOKEN out of process.env
import { MEETING_HUB_ENV } from "./cred_env.ts";
import { findLeftOut, type LeftOut, LeftOutMemory, leftOutNote } from "../harness/launcher/left_out.ts"; // P-GATE.2 (ADR-0853)
import { CHALLENGE_HEADER, engineProof, HandoffError, takeHandoff } from "./engine_handoff.ts"; // ADR-0861
import { WhisperOnDemand } from "./lean_start.ts"; // docs/parity/lean-start.md
import { applyVaultEnv, vaultRedactEnv } from "./vault_env.ts"; // P-VAULT-V2.1 (ADR-0474): engine-side credential env; security review: a lane's redaction names
import { handleVaultBackupRoutes } from "./vault_backup_routes.ts"; // P-VAULT-UI.1 (ADR-0475): /api/vault/backup|restore
import { handleSessionTransferRoutes } from "./session_transfer_routes.ts"; // P-SESSXFER.1 (ADR-0682): /api/sessions/transfer|export|import
import { handleMarketAuthRoutes } from "./market_auth_routes.ts"; // P-MARKET.AUTH2 (ADR-0684): /api/market/auth*, /api/market/receipts
import { configureSecretRequestEndpoint, handleSecretRoutes, masterSecretRequestEnv, SECRET_AGENT_ROUTE } from "./secret_routes.ts"; // P-SECRET-INTAKE.1 (ADR-0476): /api/secret/*
import { workspaceSecretEnv } from "./vault_env_import.ts"; // P-VAULT-ENV.1 (ADR-0477): a lane's workspace-scoped secrets
import { upsertVaultDestination } from "./vault_destinations.ts"; // ADR-0476 x ADR-0478: a remembered secrets manager becomes a destination
import { vaultStartupCleanup } from "./vault_lifecycle.ts"; // security review: plaintext a dead engine left behind
import { mayHoldGlobalEnv } from "./env_name_policy.ts"; // security review SECRET-INTAKE-ENVNAME-UNRESTRICTED: the one reserved-name rule
import { engineDesktopDir } from "./engine_launch.ts"; // P-WINBOOT.2 (ADR-0260): compiled-engine base-dir resolution
import { ensureHiddenConsole, ompWindowsHide } from "./console_host.ts"; // P-BROWSER.4 (ADR-0415): a hidden console the omp children share
import { setDefaultWindowsHide } from "./acp.ts";
import { HeadedBrowserRevealer } from "./headed_browser_reveal.ts"; // P-BROWSER.5 (ADR-0456): show the headed browser omp's broker spawns hidden
import { lucidStart, startEnv, startFolder, StartFolderError } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)
import { bunFlags, bunProbeVerdict, isOmpSpawnFailure, OMP_PROBE_TIMEOUT_MS, ompLaunch, ompUnavailableReport, resolveOmpBin } from "./omp_bin.ts"; // the omp binary, PROVEN runnable (fixes the v2.0.0 OAuth EPERM)
import { listLocalProviders, upsertLocalProvider, removeLocalProvider, setLocalProviderEnabled, vaultHoldsRef } from "./settings_store.ts";
import { keyVaultStatus, onSettingsChanged, reloadEnv, savedKeysReady, settingsRoute, settingsSaved, takeSettingsToken, undoSettings, withSettingsSaved, writesSettings } from "./settings_store.ts";
import { SETTINGS_CHANGE_ROUTE, SettingsNotSaved } from "./settings_path.ts";
import { oauthMemory, setOauthMemory } from "./settings_store.ts"; // P-AUTH.RELOGIN1 (ADR-0640)
import { setWorldUpdatesAnnounced, worldUpdatesAnnounced } from "./settings_store.ts"; // P-WORLDS.UPDATE1 (ADR-0685)
import { setUiPref, uiPrefs } from "./settings_store.ts"; // P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698)
import { ATTENTION_PREFS_KEY } from "./attention.ts"; // P-ATTN.1 (ADR-0781)
import { ATTENTION_FILE, AttentionCenter } from "./attention_center.ts"; // P-ATTN.1 (ADR-0781): the "Needs you" inbox; P-PERSIST.1 (ADR-0796) saves it
import { handleAttentionRoutes } from "./attention_routes.ts"; // P-ATTN.1 (ADR-0781): /api/attention, /api/attention/ack
import { lastModel as lastChatModel, resultWindowSetting, setPerCallModelSetting, setResultWindowSetting } from "./settings_store.ts"; // P-CTX.2b (ADR-0579), P-MODEL.11 (ADR-0602)
import { chatModelContextWindow, resolveResultWindow } from "./result_window.ts"; // P-CTX.2b (ADR-0579)
import { parseQuestion, sanitizeHistory } from "./ask_lucid.ts"; // P-ASKLUCID.1 (ADR-0581)
import { answerAskLucid, NOTHING_SEEN } from "./ask_lucid_service.ts"; // P-ASKLUCID.1 (ADR-0581)
import { parseBuddyRequest, suggestForBuddy } from "./agent_buddy_service.ts"; // P-BUDDY.1 (ADR-0667)
import { recommendBuddyModel } from "./checker_model.ts"; // P-BUDDY.1: the buddy's mid-tier model
import type { BuddyReply } from "./agent_buddy_service.ts"; // P-BUDDY.1: shared API contract
import { answerAgentTalk, parseTalkRequest } from "./agent_talk_service.ts"; // P-WORLDS.TALK1 (ADR-0708)
import { buildDraft, commitDraft, existingPagesFrom, parseClientDraft, refineDraft, type ExistingPage, type KgwCommitView, type KgwTargets } from "./kgw_draft.ts"; // KG4 (ADR-0710): the crafting table
import { KGW_ASSET_LIMITS, KGW_CHAT_FILE_MAX_BYTES, kgwImportsRoot, listAssets, readAsset, removeAsset, saveChatUpload, storeAsset } from "./kgw_assets.ts"; // KG5/KG7/KG8: world images, music, chat uploads
import { commitGroom, GROOM_DOCS, GROOM_FILES_BYTES, GROOM_INDEX_MAX, groomPairKey, parseGroomStart } from "./kgw_groom.ts"; // KG11 (ADR-0716): grooming while you forge
import { dropGroomJob, groomActive, groomCancel, groomResult, groomRunning, groomStatus, resolveGroomSource, startGroom, type GroomSourceDeps } from "./kgw_groom_job.ts"; // KG11: the groom job slot
import { safeFetchText } from "./kgw_url_fetch.ts"; // KG11: one public page, every guard fail-closed
import { ATTACH_DISABLED, attachmentsPromptBlock, describeStaged, parseAttachmentIds, pdfTextReply, removeStagedAttachment, stageAttachment, sweepAttachments, withAttachmentBlock, withAttachmentReference, type AttachDeps } from "./attachments.ts"; // P-ATTACH.1 (ADR-0598)
import { attachmentRetentionDays, managedAttachmentPolicy } from "./managed_config.ts"; // P-ATTACH.1 (ADR-0598)
import { managedBrowserRelay } from "./managed_config.ts"; // the omp Chrome browser relay policy
import { autoRegisterRelayHost, installRelayHost, lucidLauncherCommand, realRelayHostDeps, RelayInstallRefused, relayHostStatus, relayInstallRunning, type RelayHostDeps } from "./browser_relay_host.ts"; // the omp 19 Chrome relay's per-user native-messaging host
import { scanAndDecideLarge } from "../harness/security/large_scan.ts"; // P-ATTACH.1: a whole file's text, chunked
import { GitAi, handleGitAiRoute, realGitAiIo, type GitAiDeps } from "./git_ai.ts"; // P-GITAI.1 (ADR-0783): the commit panel, Draft with AI
import { ARTIFACT_GONE_DOC, artifactFrameDoc, artifactFrameHeaders, gateVizArtifact, VizArtifactStore } from "./viz_artifact_gate.ts"; // P-WORLDS.BUILD1 (ADR-0653)
import { IMAGE_EDIT_LIMITS, availableImageModels, editImage, saveEditedImage } from "./image_edit.ts"; // P-ASKLUCID.9 (ADR-0600)
import { askLucidDataRoot, askLucidImagesDir, imageEgressVerdict, imageModelOptions, saveAsSource, type SaveAsSource } from "./ask_lucid_images.ts"; // P-ASKLUCID.9
import { mkdir as mkdirAsync, rm as rmAsync, writeFile as writeFileAsync } from "node:fs/promises"; // P-ASKLUCID.9: saveEditedImage's fs
import { realpathSync } from "node:fs"; // P-ASKLUCID.9: Save image as / download containment
import { discoveryHeaders, HostConfirmRequired, MAX_DISCOVERY_BYTES, parseDiscoveredModels, providerModelsUrl, type LocalProviderDef } from "./local_providers.ts";
import { vaultGet } from "./vault_store.ts"; // Discover reads a saved provider's key by its current vaultRef (ADR-0832)
import { confirmCovers, modelEndpointFsIo, planModelEndpointAdd, scanModelEndpointDir } from "./model_endpoints.ts"; // the Private AI Platform's LLM handoff mailbox
import { listRemoteAgents, upsertRemoteAgent, removeRemoteAgent, setRemoteAgentEnabled } from "../harness/mcp/registry.ts";
import { applyEnv, attribution, chinaModelsAcknowledged, chosenModel, govconCui, govconCuiChosen, listMcpServers, load as loadSettings, removeMcpServer, roleChosen, save as saveSettings, setAsksage, setChosenModel, setAttributionSkip, setChinaModelsAcknowledged, setCodeGraphAgent, setDeveloperMode, setGovconCui, setJobsExternalWake, setSandboxWindowsMode, setKey, setMcpServerEnabled, setPersonalAiExtract, setProfile, setRateLimitProbe, setThemeId, setThirdPartyProvidersAcknowledged, setTourSeen, setUserRole, setVoiceSettings, setWhatsNewSeen, themeId, thirdPartyProvidersAcknowledged, tourSeen, upsertMcpServer, whatsNewSeen, USER_ROLES, userRole, voiceSettings, type UserRole, type GuiSettings } from "./settings_store.ts";
// CREATOR-0: Creator endpoint + remote-target declarations, and the personalization root the build-info
// route reports (both flavors resolve it through the same seam).
import { listCreatorEndpoints, listCreatorTargets, personalBaseDir, removeCreatorEndpoint, removeCreatorTarget, upsertCreatorEndpoint, upsertCreatorTarget, type CreatorRemoteTargetDef } from "./settings_store.ts";
import { migrateLegacySettings, settingsFile } from "./settings_store.ts"; // ADR-0837

// ADR-0837: the settings file lives in the data root. Electron main copies it there before spawning this engine;
// an engine `lucid job wake` started (no main) copies it here, before anything below reads a setting. The Creator
// build never kept settings in ~/.omp.
if (!flavorInfo(resolveBuildFlavor(process.env)).creatorBuild) migrateLegacySettings();

// ADR-0088/0089: the /api/settings payload — profile + attribution + the cosmetic role/tour state.
// `role` is null until the user has EXPLICITLY chosen one (so the renderer can fire the first-run role
// picker); once chosen it's the concrete role. tourSeen guards the first-run walkthrough replay.
// P-THEME.1: `theme` rides here too - it is the same class of state (cosmetic, policy-free, per-user).
// "" means never chosen, which the renderer folds to the OS light/dark preference.
// P-WHATSNEW.1 (ADR-0686): `whatsNewSeen` is the version whose What's new notes were seen (null = never recorded).
function settingsData() {
  const s = loadSettings();
  return { username: s.username ?? "", email: s.email ?? "", attribution: attribution(), role: roleChosen() ? userRole() : null, tourSeen: tourSeen(), govconCui: govconCuiChosen() ? govconCui() : null, theme: themeId(), whatsNewSeen: whatsNewSeen() };
}

// P-STT.2b: the real WhisperRuntimeDeps for the managed offline-Whisper lifecycle - os specs, the model dir,
// the streamed downloader + integrity gate, spawn/health, and STT wiring. The single running server handle
// lives in whisper_runtime.ts. Bundling the whisper-server binary in the installer is the remaining packaging
// step; until then it resolves LUCID_WHISPER_BIN / a binary on PATH.
// P-REMOTE.12: ONE transcription path for the local mic (/api/transcribe) AND remote-guest voice clips.
// Provider from settings: elevenlabs (cloud Scribe) or offline whisper. whisper.cpp serves /inference
// (verified live); faster-whisper / any OpenAI-compatible server serves /v1/audio/transcriptions - try
// the whisper.cpp shape first, then the OpenAI shape ONLY on a real transport failure (never on silence,
// which would mislabel a healthy server - see sttTransportFailed).
function transcribeClip(audio: Uint8Array, mimeType?: string, language?: string): Promise<{ text: string; note: string }> {
  const transcribe = () => transcribeNow(audio, mimeType, language);
  return whisperOnDemand ? whisperOnDemand.use(transcribe) : transcribe();
}
async function transcribeNow(audio: Uint8Array, mimeType?: string, language?: string): Promise<{ text: string; note: string }> {
  const v = voiceSettings();
  const topts = { mimeType, language };
  const refused = voiceLockdownRefusal("stt", v.sttProvider, v);
  if (refused) return { text: "", note: refused };
  if (v.sttProvider === "elevenlabs") {
    const key = process.env.ELEVENLABS_API_KEY;
    if (!key) return { text: "", note: "Add your ElevenLabs API key (Settings \u2192 Voice), or switch STT to offline Whisper." };
    const er = await new ElevenLabsSttBackend({ apiKey: key }).transcribe(audio, topts);
    return { text: er.text, note: er.note ?? "" };
  }
  // CREATOR-WHISTLE (ADR-0432 decision 4): the in-process model. No server, no port; a missing or
  // mismatched asset is the note, never a silent fall-through to whisper.
  if (v.sttProvider === "whistle") {
    const w = await whistleClient();
    if (!w.ok) return { text: "", note: `Whistle STT unavailable (${w.reason})` };
    const wr = await new WhistleSttBackend(whistleTranscriber(w.client)).transcribe(audio, topts);
    return { text: wr.text, note: wr.note };
  }
  let r = await new WhisperCppSttBackend({ baseUrl: v.sttUrl }).transcribe(audio, topts);
  if (sttTransportFailed(r)) r = await new OpenAiCompatibleSttBackend({ baseUrl: v.sttUrl, apiKey: process.env.OPENAI_API_KEY, model: process.env.LUCID_STT_MODEL || "whisper-1" }).transcribe(audio, topts);
  return { text: r.text, note: r.note ?? "" };
}

/** CUI lockdown voice gate, run before ANY speech dispatch. Lock off: "". Lock on: cloud engines (ElevenLabs
 *  TTS/STT, OpenAI TTS) are refused, and a local engine must point at loopback or a DGX enclave host (an
 *  enabled enclave Local Provider, or an imported Loader voice endpoint). A refusal is AUDITED as a blocked
 *  egress decision and returns the user-facing reason. `audit: false` is for readiness listings, which
 *  only explain; the dispatch that would have sent content is what gets recorded. */
function voiceLockdownRefusal(kind: VoiceKind, engine: string, v: VoiceSettings, audit = true): string {
  const managed = managedAsksageOnly();
  if (!asksageOnly() && !managed) return "";
  const url = engine === "whisper" ? v.sttUrl : engine === "dots-tts" ? v.dotsTtsUrl : engine === "local-tts" ? LOCAL_TTS_URL() : undefined;
  // Under the org-managed lock no attestation or import widens it: loopback engines only.
  const hosts = enclaveHostSet(listLocalProviders(), managed);
  if (!managed) for (const e of v.voiceEndpoints) { const h = httpHost(e.url); if (h) hosts.add(h); }
  const verdict = lockdownVoiceVerdict(true, kind, engine, url, hosts);
  if (verdict.allowed) return "";
  if (audit) emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: `voice-lockdown-${kind}`, reason: `${engine}: ${verdict.reason}`.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
  return verdict.reason;
}

function whisperModelDir(): string { return join(homedir(), ".omp", "whisper"); }

// ── CREATOR-WHISTLE (ADR-0432): the in-process STT + word-timing model ──────────────────────────────
// One worker for the whole engine (the model is process-global and not thread-safe), started on the first
// align / probe / STT call, never at boot. Resolution mirrors whisper: LUCID_WHISTLE_DIR, then the
// packaged <resources>/whistle, then ~/.omp/whistle, which a dev run stages ON DEMAND from the pinned
// URLs once. All three files are hashed and checked against the pins before the first needle_load; a
// mismatch, a failed download or a dead worker is a NAMED reason, retried on the next call, never cached.
const WHISTLE_STAGED_DIR = join(homedir(), ".omp", "whistle");

function whistleDir(): string | null {
  const r = resolveWhistleDir({
    env: process.env,
    exists: existsSync,
    resourcesPath: process.env.LUCID_RESOURCES || engineDesktopDir(import.meta.dir, process.execPath, existsSync),
    stagedDir: WHISTLE_STAGED_DIR,
  });
  return r ? r.dir : null;
}

/** Null until a dev run has tried to stage; then the result of that ONE attempt (a failure is the probe's
 *  not-installed detail). */
let whistleStage: Promise<{ ok: boolean; reason: string }> | null = null;

/** The staged-or-bundled dir, staging once on a dev run that has none. `reason` names why there is none. */
async function ensureWhistleDir(): Promise<{ ok: true; dir: string } | { ok: false; reason: string }> {
  const found = whistleDir();
  if (found) return { ok: true, dir: found };
  if (!whistleStage) {
    whistleStage = stageWhistleAssets({}, WHISTLE_STAGED_DIR).then((r) => {
      if (r.ok) console.log(`[whistle] staged ${r.staged.length ? r.staged.join(", ") : "nothing new"} in ${r.dir}`);
      else console.warn(`[whistle] staging failed: ${r.reason}`);
      return { ok: r.ok, reason: r.ok ? "" : r.reason };
    });
  }
  const staged = await whistleStage;
  const after = staged.ok ? whistleDir() : null;
  if (after) return { ok: true, dir: after };
  return { ok: false, reason: staged.ok ? `Whistle assets are missing from ${WHISTLE_STAGED_DIR}` : staged.reason };
}

type WhistleReady = { ok: true; client: WhistleClient } | { ok: false; reason: string };
let whistleLive: WhistleClient | null = null;
let whistleStarting: Promise<WhistleReady> | null = null;

async function startWhistle(): Promise<WhistleReady> {
  const dir = await ensureWhistleDir();
  if (!dir.ok) return dir;
  const bytes: Uint8Array[] = [];
  for (const spec of WHISTLE_ASSETS) {
    let data: Uint8Array;
    try { data = new Uint8Array(readFileSync(join(dir.dir, spec.name))); }
    catch (e) { return { ok: false, reason: `${spec.name}: cannot read (${e instanceof Error ? e.message : String(e)})` }; }
    const hasher = new Bun.CryptoHasher("sha256");
    hasher.update(data);
    const verdict = verifyWhistleAsset(spec, data, hasher.digest("hex"));
    if (!verdict.ok) return { ok: false, reason: verdict.reason };
    bytes.push(data);
  }
  try {
    const client = await WhistleClient.start({ gluePath: join(dir.dir, WHISTLE_ASSETS[0]!.name), wasm: bytes[1]!, cact: bytes[2]!, modelSha256: WHISTLE_MODEL_SHA256 });
    whistleLive = client;
    console.log(`[whistle] worker ready (${dir.dir})`);
    return { ok: true, client };
  } catch (e) {
    return { ok: false, reason: e instanceof Error ? e.message : String(e) };
  }
}

/** The live worker, or the reason there is none. A success is cached; a failure is not (the next call
 *  verifies and starts again); a worker that dies mid-call is dropped by `whistleTranscriber`. */
async function whistleClient(): Promise<WhistleReady> {
  if (whistleLive) return { ok: true, client: whistleLive };
  if (!whistleStarting) {
    whistleStarting = startWhistle().finally(() => { whistleStarting = null; });
  }
  return whistleStarting;
}

/** A transcriber view of the live client that forgets the client when the worker reports itself dead, so
 *  the next caller starts a fresh one instead of talking to a corpse. */
function whistleTranscriber(client: WhistleClient): WhistleTranscriber {
  return {
    modelSha256: client.modelSha256,
    async transcribe(pcm, opts) {
      try { return await client.transcribe(pcm, opts); }
      catch (e) {
        if (e instanceof Error && /Whistle worker/.test(e.message) && whistleLive === client) { whistleLive = null; client.close(); }
        throw e;
      }
    },
  };
}

/** The probe's witness (creator_probe.ts `probeWhistle`): assets resolved and verified, worker started, one
 *  second of silence decoded to empty text. Anything else is the exact reason, verbatim. */
async function whistleProbe(): Promise<WhistleProbeAnswer> {
  const dir = await ensureWhistleDir();
  if (!dir.ok) return { state: "not-installed", detail: dir.reason, version: "" };
  const w = await whistleClient();
  if (!w.ok) return { state: "unreachable", detail: w.reason, version: "" };
  try {
    const t = await whistleTranscriber(w.client).transcribe(new Float32Array(16000), { wordTimestamps: false });
    if (t.text.trim()) return { state: "unreachable", detail: "Whistle answered non-empty text for silence", version: "" };
    return { state: "ready", detail: `Verified ${WHISTLE_ASSETS.length} pinned assets in ${dir.dir}; transcribed 1 s of silence to empty text.`, version: `whistle ${WHISTLE_MODEL_SHA256.slice(0, 12)}` };
  } catch (e) {
    return { state: "unreachable", detail: e instanceof Error ? e.message : String(e), version: "" };
  }
}

// P-VOICE.7: the same-machine handoff mailbox. The Private AI Platform's "Send to LUCID" writes
// <home>/.omp/voice_endpoints/<id>.json (ADR-0017 in that repo); LUCID auto-scans on every endpoints
// read, so the transfer is: click there, pick it here. Per-file fail-soft: one malformed file is
// reported by name and skipped, never fatal, and NOTHING is imported without passing the fail-closed
// contract gate (parseVoiceEndpointConfig - version/kind/slug/no-secrets).
const voiceEndpointHandoffDir = (): string => join(homedir(), ".omp", "voice_endpoints");
async function scanVoiceEndpointHandoff(): Promise<{ imported: number; rejects: { file: string; reason: string }[] }> {
  const rejects: { file: string; reason: string }[] = [];
  let imported = 0;
  let files: string[];
  try { files = readdirSync(voiceEndpointHandoffDir()).filter((f) => f.endsWith(".json")); } catch { return { imported, rejects }; } // no mailbox yet
  const have = voiceSettings().voiceEndpoints;
  for (const f of files) {
    let parsedJson: unknown;
    try { parsedJson = JSON.parse(readFileSync(join(voiceEndpointHandoffDir(), f), "utf8")); }
    catch { rejects.push({ file: f, reason: "unreadable or not JSON" }); continue; }
    const r = parseVoiceEndpointConfig(parsedJson);
    if (!r.ok) { rejects.push({ file: f, reason: r.reason }); continue; }
    const existing = have.find((e) => e.id === r.config.id);
    if (existing && (existing.exportedAt ?? 0) >= (r.config.exportedAt ?? 0)) continue; // already current
    importVoiceEndpoint(r.config);
    await settingsSaved(); // the next import builds on this one
    imported += 1;
  }
  return { imported, rejects };
}
/** P-STT.7: make a whisper-server resolvable, staging the pinned build when nothing resolves yet.
 *  Returns null when a binary is available (already or after staging), else the user-facing reason. */
async function ensureWhisperBinary(): Promise<string | null> {
  if (whisperDeps().resolveBin()) return null;
  const r = await stageWhisperBinary(join(whisperModelDir(), "bin"));
  if (!r.ok) return r.reason;
  console.log(`[whisper] staged the pinned whisper-server at ${r.path}`);
  return null;
}
function whisperDeps(): WhisperRuntimeDeps {
  const dir = whisperModelDir();
  if (owns("voice")) try { mkdirSync(dir, { recursive: true }); } catch { /* best-effort */ }
  return {
    specs: () => ({ arch: process.arch, platform: process.platform, totalRamGB: totalmem() / 1e9, cpuCores: cpus().length, accel: process.platform === "darwin" ? "metal" : "cpu" }),
    modelDir: dir,
    listModels: () => { try { return readdirSync(dir); } catch { return []; } },
    resolveBin: () => resolveWhisperBin({ env: process.env, exists: existsSync, which: (n) => Bun.which(n), resourcesPath: process.env.LUCID_RESOURCES || engineDesktopDir(import.meta.dir, process.execPath, existsSync), stagedDir: join(dir, "bin"), platform: process.platform }),
    download: async (model, dest, onProgress) => { mustOwn("voice"); return downloadWhisperModel(model, dest, {
      fetch: globalThis.fetch,
      writeStream: async (path, body, onBytes) => { const w = Bun.file(path).writer(); const rd = body.getReader(); let tot = 0; for (;;) { const { done, value } = await rd.read(); if (done) break; if (value) { w.write(value); tot += value.length; onBytes(value.length); } } await w.end(); return tot; },
      readHead: async (path, n) => new Uint8Array(await Bun.file(path).slice(0, n).arrayBuffer()),
      rename: async (a, b) => renameSync(a, b),
      remove: async (path) => { try { rmSync(path); } catch { /* best-effort */ } },
    }, onProgress); },
    spawn: spawnWhisperServer,
    health: async (port) => {
      try {
        const res = await fetch(`${whisperServeUrl(port)}/health`, { signal: AbortSignal.timeout(2000) });
        return res.ok && (await res.json() as { status?: unknown }).status === "ok";
      } catch { return false; }
    },
    setSttUrl: (url) => { setVoiceSettings({ sttProvider: "whisper", sttUrl: url }); },
    sleep: (ms) => { const { promise, resolve } = Promise.withResolvers<void>(); setTimeout(resolve, ms); return promise; },
    // P-STT.6 (ADR-0267): deletion + on-disk size for the installed-models list in the Voice card.
    removeModel: (f) => { mustOwn("voice"); try { rmSync(join(dir, f)); return true; } catch { return false; } },
    modelSizeMB: (f) => { try { return statSync(join(dir, f)).size / (1024 * 1024); } catch { return null; } },
    // P-STT.5: kill whatever LISTENs on the managed port (an orphan whisper-server from a previous run).
    // whisper.cpp binds SO_REUSEPORT, so a duplicate would otherwise co-bind and silently split requests
    // across two model loads. Best-effort: the caller re-probes health and adopts any survivor.
    reapPort: async (port) => {
      try {
        if (process.platform === "win32") {
          const out = Bun.spawnSync([system32Exe("NETSTAT.EXE"), "-ano", "-p", "TCP"]).stdout.toString();
          for (const line of out.split("\n")) {
            const m = /TCP\s+\S+:(\d+)\s+\S+\s+LISTENING\s+(\d+)/i.exec(line);
            if (m && Number(m[1]) === port) Bun.spawnSync([system32Exe("taskkill.exe"), "/PID", m[2]!, "/F"]);
          }
        } else {
          // Many Linux systems have no lsof.
          const pids = process.platform === "linux" && !Bun.which("lsof") ? leftWhisperServers()
            : Bun.spawnSync(["lsof", "-ti", `tcp:${port}`, "-sTCP:LISTEN"]).stdout.toString().split("\n").map((line) => Number(line.trim()));
          for (const pid of pids) {
            if (pid > 0 && pid !== process.pid) { try { process.kill(pid, "SIGTERM"); } catch { /* gone */ } }
          }
        }
      } catch { /* best-effort; the caller re-probes health */ }
    },
  };
}
import { authorizeRelayBind, collabServeAllowed, emailDomainAllowed, managedAsksageOnly, managedConfig, managedLocks, managedMcpCatalog, managedPolicyDamaged, managedRequireIsolation, managedSandboxFoldersLocked, managedSandboxLocksOn, modelAllowed, skipAllowed } from "./managed_config.ts";
import { mxcHostPrepSteps, planModeChange, refuseGrantPath, refuseUserFolderAdd, runtimeFolderView, sandboxControlView, type ModeRequest, type RuntimeFolderView, type SandboxControlView } from "./sandbox_control.ts"; // P-SANDBOX.12 (ADR-0390)
import { appContainerRuntimeGrants, discoverGitRoot, gitCmdDir, loopbackExempted, pinnedShell, prependPathOverlay, resetLoopbackExemptCache } from "../harness/runs/sandbox_exec.ts"; // P-SANDBOX.12/.13
import { absoluteProgram, system32Exe } from "./exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { runningEgressProxyUrl } from "../harness/runs/egress_proxy.ts";
import { brokerScope, refusedGitCall, runBrokeredGit } from "./git_broker.ts"; // P-SANDBOX.17 (ADR-0399)
import { startRelayServer, type RelayHandle } from "./collab/relay_server.ts"; // P-COLLAB.7 (ADR-0193): the optional embedded relay
import { localBindAddresses } from "./collab/net_addrs.ts"; // P-COLLAB.14 (ADR-0199): LAN/VPN bind options
import { asksageConfig, listDatasets, listPersonas, monthlyTokens, scanPersona, wrapPersona } from "./asksage.ts";
import { NetProbe } from "./net_probe.ts"; // P-NETSTAT.1 (ADR-0423): the status-bar network indicator's probe
import { probeTargetFor } from "./renderer/net_status.ts"; // P-NETSTAT.1: fixed model -> provider-host table (pure)
import { inspectSkill, listSkills, removeSkill, rescanSkill } from "./skills_data.ts"
import { builtinSkillOverrides, normalizeBuiltinSkillOverrides, setBuiltinSkillOverrides, writeShoppingSkillsOverlay } from "./shopping_skills.ts";
import { intelNews } from "./intel_news.ts"; // P-TRIV.3 (ADR-0176): the executive Trivia Wire's news feed
import { seedTrivia } from "./trivia_seed.ts"; // P-TRIV.4 (ADR-0191): AI re-seed the Trivia Wire (scanned, tool-free)
import { detectElectronApp, electronLaunchPlan, launchEnv } from "./preview_electron.ts"; // P-PREVIEW.7 (ADR-0179)
import { listSubagentRuns, readSubagentResult, subagentPulse } from "./subagent_activity.ts"; // P-TASK.5 (ADR-0180): live delegation-card activity; P-LIVENESS.1 pulse read; P-WORLDS.TALK1 run reports
import { listProcesses } from "./leftover_reaper.ts"; // P-LIVENESS.1 (ADR-0418): one process-table look per pulse sample
import { PULSE_SAMPLE_MS } from "./call_pulse.ts"; // P-LIVENESS.1
import { emitSecurityEvent } from "./audit_export.ts"; // P-PREVIEW.7: audit the user-initiated external launch
import { spawn as spawnChild } from "node:child_process";
import { installRegistrySkill, type RegistrySkillArtifact } from "./skills_registry.ts"
import { CollabManager, hostingRelayAuthzNow, isHostedRelay, tokenTransportOk, isRelayWsUrl, RelayRefusedError, type RelayTarget } from "./collab/manager.ts"; // P-COLLAB.3 (ADR-0192): the live-share host lifecycle
import { CollabSocket } from "./collab/relay_client.ts";
import { RelayTokenCache } from "./collab/relay_token_cache.ts"; // P-REMOTE.2c: renderer-pushed relay auth token
import { CollabGuest } from "./collab/guest.ts"; // P-COLLAB.10 (ADR-0196): watch a shared session read-only
import { parseShareLink } from "./collab/link.ts";
import { importRoomKey } from "./collab/crypto.ts";
import type { CollabOptions, CollabTranscriptTurn, SttSource } from "./collab/frames.ts"; // P-COLLAB.14 (ADR-0228): edit-guest model+folder picks; P-REMOTE.14: voice provenance; P-REMOTE.16: rich lane replay
import { laneEventToChatEvent } from "./collab/lane_event_adapter.ts"; // P-PWA-FOCUS.1: lane engine event -> guest-facing ChatEvent (pure)
import { MAX_FAVS, offeredModels } from "./renderer/model_favorites.ts"; // P-REMOTE.11b (ADR-0238): favorites-filtered guest picker (pure, DOM-free)
import { accessCounts, buildShareAwareness, type ShareCounts } from "./collab/share_awareness.ts"; // P-PREVIEW-PWA.3 (ADR-0240): agent share-awareness preamble
import { recordCollabShareStarted, recordCollabShareStopped, recordCollabGuestJoined, recordCollabGuestLeft, recordCollabAudit } from "./collab/collab_audit.ts"; // P-COLLAB.18 (ADR-0204)
import { authorizeRelayConnect } from "./managed_config.ts";
import { collabRelayConfig, setCollabRelay, collabP2PConfig, setCollabP2P } from "./settings_store.ts";
import { asksageOnly, sessionMode, setSessionMode } from "./settings_store.ts"; // ADR-0219: per-session CUI/Search mode; ADR-0217: the AskSage lockdown flag
import { embeddingsConfig, setEmbeddingsConfig } from "./settings_store.ts"; // ADR-0221: BYO-embeddings config
import { judgeFailures, judgmentProvider, noteJudgeFailure, resetJudgeBans, setJudgmentProvider } from "./settings_store.ts"; // P-JEV.1 (ADR-0374): the judgment backend choice; P-JEV.5: the local-judge ledger
import { jevActive, resolveJudgmentProvider } from "./judgment_policy.ts"; // P-JEV.1: the lockdown clamp; P-JEV.2: the Jev-active rule
import { JUDGE_BAN_FAILURES, judgeBanEnv } from "../harness/judgment/judge_bans.ts"; // P-JEV.5 (ADR-0416)
/** P-JEV.5 (ADR-0416): the Settings > Judgment card's answer (renderer/bridge.ts JudgmentView). */
function judgmentView(plan: JudgePlan) {
  const ledger = judgeFailures();
  return {
    ...plan.resolved,
    configured: jevActive(plan.resolved.effective, plan.keySet),
    chain: plan.chain,
    bans: plan.banned.map((label) => ({ label, failures: ledger[label]?.failures ?? JUDGE_BAN_FAILURES, lastError: ledger[label]?.lastError ?? "", lastAt: ledger[label]?.lastAt ?? 0 })),
  };
}
import { activeAccountId, addKeyAccount, keepSlotKey, providerAccounts, removeAccount, renameAccount, setActiveAccount } from "./settings_store.ts"; // P-ACCT.1 (ADR-0375)
import { activateOauthIdentity, disconnectOauthIdentity, listOauthRows, parkAllOauth } from "./auth_vault.ts"; // P-ACCT.1: omp-vault appliers
import { deriveAccounts, LEGACY_KEY_ACCOUNT_ID, oauthAccountId, switchOffer, type AccountView } from "./account_policy.ts"; // P-ACCT.1: pure derivation; P-ACCT.2: the usage-limit offer
import { GATEWAY, MAJORS, OTHERS, type Provider as ProviderDesc } from "./auth_status.ts";

// P-ACCT.1: one provider descriptor by id, across every section (gateway + majors + others).
function providerById(id: string): ProviderDesc | undefined {
  return [...GATEWAY, ...MAJORS, ...OTHERS].find((x) => x.id === id);
}
// P-ACCT.1: the full accounts snapshot the renderer consumes: providerId -> derived account views.
// Only providers that actually HAVE at least one account appear, so the payload stays small and the
// UI renders account chrome only where it means something.
function accountsSnapshot(): Record<string, AccountView[]> {
  const out: Record<string, AccountView[]> = {};
  const keys = loadSettings().keys ?? {};
  for (const prov of [...GATEWAY, ...MAJORS, ...OTHERS]) {
    const views = deriveAccounts({
      oauthRows: prov.oauthId ? listOauthRows(prov.oauthId) : [],
      stored: providerAccounts(prov.id),
      legacyKey: prov.env ? keys[prov.env] || undefined : undefined,
      activeId: activeAccountId(prov.id),
    });
    if (views.length) out[prov.id] = views;
  }
  return out;
}

// ADR-0221: the desktop's Embedder — an ApiEmbedder built from the stored config + the vault secret injected as
// LUCID_EMBEDDINGS_KEY by main, or null when semantic search is off/incomplete (retrieval stays lexical).
// CUI lockdown: embedding sends KB page text to the endpoint, so under lockdown it must be loopback or a DGX
// enclave host (user lock only); otherwise semantic search is OFF (retrieval stays lexical) and the refusal is
// audited once per endpoint host rather than on every query.
let embedLockAuditedHost = "";
function desktopEmbedder() {
  const cfg = embeddingsConfig() ?? undefined;
  const managed = managedAsksageOnly();
  if (cfg?.enabled && (asksageOnly() || managed) && !lockdownEgressExempt(cfg.baseUrl, enclaveHostSet(listLocalProviders(), managed))) {
    const host = httpHost(cfg.baseUrl) ?? "(invalid URL)";
    if (embedLockAuditedHost !== host) {
      embedLockAuditedHost = host;
      emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "embeddings-lockdown", reason: `CUI lockdown: embeddings endpoint ${host} is neither on this workstation nor a DGX enclave host; semantic search is off`.slice(0, 200) });
    }
    return null;
  }
  embedLockAuditedHost = "";
  return resolveApiEmbedder(cfg, process.env.LUCID_EMBEDDINGS_KEY);
}

// ADR-0221: (re)build a KG's SEMANTIC vector index from its COMPILED PAGES — the canonical, always-available
// corpus (so incremental ingest AND the explicit "re-index" action stay consistent). Idempotent: clears the
// dataset then re-embeds every page via the scan-gated ingestText (a page that fails the re-scan is dropped,
// never embedded). Returns page/chunk counts. Callers pass a resolved embedder.
async function syncVectorIndex(kgId: string, kgName: string, embedder: Embedder): Promise<{ pages: number; stored: number }> {
  const vstore = await knowledgeVectorStore(kgId);
  const datasetId = await vectorDatasetFor(vstore, kgName || "Knowledge", embedder);
  await vstore.clearChunks(datasetId);
  const pages = await (await kbStore(kgId)).listPages();
  let stored = 0;
  for (const pg of pages) {
    const res = await ingestText({
      store: vstore, scanner: kbScanner(), embedder, datasetId,
      sourcePath: `page:${pg.slug}`, text: `${pg.title}\n\n${pg.body_md}`,
      onBlock: (blk) => recordBlock({ tool: "kb_embed", severity: "high", findings: String(blk.findings), reason: `KB embed blocked: ${blk.reason}` }),
    });
    stored += res.stored;
  }
  return { pages: pages.length, stored };
}
import { hostname as osHostname } from "node:os";
import { analyzeWork, codifyCandidate, gatherWorkDigest, type SkillCandidate, type StudioWindow } from "./skill_studio.ts"
import { buildSkillArtifact, PublishDispatcher, publishersFor } from "./skill_publish.ts";
import { kbScanner, kbStore, kgEntry, listKgs, activeKgId, createKg, renameKg, setActiveKg, knowledgeVectorStore, vectorDatasetFor } from "./kb_store.ts"
import { readKbSources } from "./kb_sources.ts"
import { ingestSourcesIntoKg } from "../harness/kb/batch_ingest.ts"
import { exportKgPack, importPackFromPath, installPackFromUrl } from "./kb_pack.ts"
import { MAX_DOWNLOAD_BYTES as MAX_PLUGIN_PACKAGE_BYTES, addonsDir, exportWorld, inspectPluginFile, installOfferedPlugin, installPluginFile, installPluginFromUrl, installWorldBytes, readOfferedAddons, readPluginLicense, uninstallPlugin } from "./plugins/install.ts" // P-PLUGINS.2 (ADR-0462), P-PLUGINS.7 (ADR-0505), ADR-0541 offered add-ons, ADR-0648 worlds
import { listInstalledWorlds, readInstalled, resolveWorldAsset } from "./plugins/installed.ts" // ADR-0648 Lucid Agent Worlds
import { replacePluginMcp } from "./plugins/mcp.ts"
import { PluginRuntime, resolvePluginNode } from "./plugins/runtime.ts" // P-PLUGINS.2 (ADR-0462)
import { createPluginHealer } from "./plugins/restore.ts" // P-WORLDS.HEAL1: purchased plugins and worlds come back after a glitch
import { startKbIngest, kbIngestJobStatus, cancelKbIngest } from "./kb_ingest_job.ts"
import { ingestDocument } from "../harness/kb/ingest.ts"
import { retrieveKnowledge, type RetrieveMode, type RetrieveArgs } from "../harness/kb/retrieve.ts"
import { ingestText } from "../harness/knowledge/ingest.ts" // ADR-0221: vector (semantic) ingest, scan-gated
import { resolveApiEmbedder } from "../harness/knowledge/embed_config.ts" // ADR-0221
import { probeEmbeddings } from "../harness/knowledge/api_embedder.ts" // ADR-0221: "Test endpoint" probe
import type { Embedder } from "../harness/knowledge/embedder.ts"
import { recordBlock } from "./security_log.ts"
import { mustOwn, noGroupHeld, notOwnerReply, NotOwner, OwnersError, owns, readOwnerTable, refusedRequest, sharesGroups, takeGroups, takenGroups, takeOwners } from "./engine_owners.ts";
import { programsRunning, runProgram } from "./owned_program.ts";
import { OutsideChat } from "./outside_chat.ts";
import { AGENT_HEADER, handleInternal, INTERNAL_HEADER, type BrokerPlan, type ChatAsk, type InternalCalls, type SideView } from "./internal_routes.ts";
import { RustLanes } from "./rust_lanes.ts"; // the group "fleet" in the Rust engine
import { OutsideShare, type ShareAct } from "./outside_share.ts";
import { takePersonalDoor } from "./personal_door.ts";
import { matchesUsageLimitText } from "@oh-my-pi/pi-ai/error";
import { importSkill } from "./skills_import.ts";
import { createUserCommand, deleteUserCommand, listUserCommands } from "./user_commands.ts"; // P-CMD.1
import { archiveGoalReport, deleteGoalReport, listResumableLoops, listGoalReports, readGoalReport, recoverHalfMoves, restoreGoalReport } from "./goal_memory.ts";
import { type Automation, automationDigest, createAutomation, deleteAutomation, listAutomations, normalizeCadence, updateAutomation } from "./automations.ts";
import { currentWorkspace } from "./workspace.ts";
import { profileWorkspace, scaffoldAgentsFramework } from "./workspace_setup.ts"; // P-WSSETUP: .agents framework offer

// After a switch of the workspace: the agent starts again in it (its cwd changes), and edit guests of a shared
// session see the switch (P-COLLAB.14).
function workspaceChanged(): void {
  backend.restart();
  if (runningShare().active) runningShare().refreshOptions();
}

// P-WSSETUP: remember that this workspace was already offered setup (agents-init or an explicit
// dismissal), keyed by the exact folder path. Bounded to the 50 most recently asked folders so
// the map can never grow without limit.
function markWorkspaceSetupAsked(path: string): void {
  const s = loadSettings();
  const m = { ...(s.workspaceSetupAsked ?? {}) };
  m[path] = Date.now();
  const keep = Object.entries(m).sort((a, b) => b[1] - a[1]).slice(0, 50);
  s.workspaceSetupAsked = Object.fromEntries(keep);
  saveSettings(s);
}
import { EVENTS_LOG_PATH, recordSkillActivated } from "./skills_log.ts";
import { groupLock } from "./common_lock.ts";
import { auditTierVerdict, CONTROLLER_ROUTES, forgetControllerLane, handleController, ownControllerLanes, type ControllerDeps, type HeldLanes } from "./controller/routes.ts"; // P-CTRL.2 (ADR-0438); lane lifecycle ADR-0500/0501
import { ControllerLaneStore } from "./controller/lane_store.ts"; // ADR-0501: controller lanes survive a restart
import { OFF_TASK_SYSTEM, offTaskPrompt, parseOffTask } from "./controller/remote_policy.ts"; // P-CTRL-REMOTE.1 (ADR-0531)
import { PairingStore, type Pairing } from "./controller/store.ts"; // P-CTRL.2: the hashed pairing store
import { handleRemoteSpokes, REMOTE_SPOKES_PLUGIN, remoteSpokesPanelUrl, type RemoteSpokesDeps } from "./remote_spokes.ts"; // P-IDE-SPOKES.1 (ADR-0506)
import { recentTurns } from "./turns_log.ts";
import { headroomStatus, setHeadroomEnabled, startHeadroom, stopHeadroom } from "./headroom.ts";
import { addReportToKg, changePersonalPassphrase, currentImport, destroyCui, enablePersonal, graphTexts, groomReady, groomWrite, lockUnused, recallForAgent, retainForAgent, estimateChatExport, exportCuiArchive, exportHistory, exportVault, forgetFact, importChatExport, lockCui, lockPersonal, migrateCuiIntoStore, personalGraph, personalStatus, relateEntities, setScope, setupCui, setupPersonal, unlockCui, unlockPersonal, unlockPersonalWithKey, unrelateEntities } from "./personal.ts";
import { EXPLAIN_SYSTEM, explainCommand, explainUserPrompt } from "./explain_command.ts";
import type { PersonalScope } from "../harness/personal/store.ts";
import { readEditorFile, saveEditorFile } from "./editor.ts";
import { chatMediaResponse, resolveChatLink } from "./chat_link.ts";
import { cancelImport, importJobStatus, startImport } from "./import_job.ts";
import type { CompleteFn } from "../harness/personal/distiller.ts";
import { homedir } from "node:os";
import { readdirSync, statSync, openSync, fstatSync, closeSync, readSync } from "node:fs";
import { listDir } from "./fs_browse.ts";
import { pickFolderNative } from "./native_dialog.ts"; // P-FS.2 (ADR-0265): real OS folder dialog for the browser build
import { DIAL_TYPES, type LoopDial } from "./exec_policy.ts";
import { audit } from "./audit_export.ts";
import { handleComplianceRoutes } from "./compliance_routes.ts"; // P-COMPLY.1 (ADR-0479)
import { dangerModeAllowed, isRiskTier, managedPolicyNow, managedWorkspaceRoots } from "./managed_config.ts";
import { apiAuthorized, isAllowedRequest, reqShape, tokenValid } from "./origin_guard.ts";

/** P-AUTO.FULL2 (ADR-0865): the organization may forbid "allow everything" for commands or for sites; full auto is both. */
const fullAutoAllowed = (): boolean => dangerModeAllowed("exec") && dangerModeAllowed("egress");
/** P-AUTO.FULL2 (ADR-0865): a scheduled goal's own full auto, chosen by the user and kept in the user's settings. */
const scheduleView = (a: Automation): Automation & { fullAuto: boolean } =>
  ({ ...a, fullAuto: a.kind !== "agent" && fullAutoAllowed() && !!loadSettings().autoSchedules?.includes(automationDigest(currentWorkspace(), a)) });
const setScheduleFullAuto = (a: Automation, on: boolean, acceptRisk: boolean): string | null => {
  const s = loadSettings(), digest = automationDigest(currentWorkspace(), a);
  if (on) {
    if (a.kind === "agent") return "a built agent has no full auto of its own";
    if (!fullAutoAllowed()) return "your organization turned full auto off";
    if (!s.fleetAutoRiskAcceptedAt && !acceptRisk) return "full auto needs an explicit risk acceptance first";
    s.fleetAutoRiskAcceptedAt ??= Date.now();
  }
  s.autoSchedules = [...(s.autoSchedules ?? []).filter((d) => d !== digest), ...(on ? [digest] : [])];
  saveSettings(s);
  return null;
};
const fullAutoView = (): { allowed: boolean; accepted: boolean; guests: boolean } => ({ allowed: fullAutoAllowed(), accepted: !!loadSettings().fleetAutoRiskAcceptedAt, guests: loadSettings().guestFullAuto !== false });

/** Sanitize an untrusted /api/goal `dial` payload into a LoopDial — only known command types + valid
 *  risk tiers survive; everything else is dropped (the backend clamps it by the managed ceiling anyway). */
function parseLoopDial(raw: unknown): LoopDial | undefined {
  if (!raw || typeof raw !== "object") return undefined;
  const out: LoopDial = {};
  for (const t of DIAL_TYPES) {
    const v = (raw as Record<string, unknown>)[t];
    if (isRiskTier(v)) out[t] = v;
  }
  return Object.keys(out).length ? out : undefined;
}
import { pathWithin } from "./path_guard.ts";
import { createHash, randomBytes } from "node:crypto";
import { buildRecall } from "../harness/memory/recall.ts";
import { Db } from "../harness/memory/db.ts";
import type { ImportVendor } from "../harness/personal/import_adapters.ts";
import type { CuiDesignation } from "../harness/export/vault_export.ts";
import { migrateLegacyObsDb } from "../harness/memory/obs_path.ts"; // P-UPDATE.2 (ADR-0742)

/** An engine that has just been told to end may hold its groups a moment longer. */
const GROUP_LOCK_WAIT_MS = 5_000;
// The start line (ADR-0861, docs/parity/engine-start-line.md), before anything is started or listens. Null when none was
// announced; the tokens then come from the environment.
const HANDOFF = await takeHandoff().then(async (h) => {
  if (!h?.owners) await noGroupHeld(engineDataDir(process.env), GROUP_LOCK_WAIT_MS, () => readOwnerTable(resolvedRepo().root));
  if (!h) return null;
  setMainVaultToken(h.vaultToken ?? "");
  const { [MEETING_HUB_ENV]: hub, ...credentials } = h.credentials ?? {};
  if (hub) setMeetingHubToken(hub);
  Object.assign(process.env, credentials);
  takeSettingsToken(h.settingsToken);
  takePersonalDoor(h.personalKey, h.personalUrl); // kept by the door alone
  if (h.owners) { // only lucid-engine-rs sends it; without it this engine owns every group
    takeOwners(h.owners, readOwnerTable(resolvedRepo().root));
    if (owns("settings") !== writesSettings()) throw new OwnersError(`the group "settings" and LUCID_SETTINGS_ROLE name two different writers of the settings file`);
    await takeGroups(engineDataDir(process.env), h.publicPort ?? 0, GROUP_LOCK_WAIT_MS); // held until this process ends
  }
  return { mainToken: h.mainToken, publicPort: h.publicPort, engineSocket: h.engineSocket, engineSecret: h.engineSecret, internalToken: h.internalToken, chat: h.chat, ompIdleMs: h.ompIdleMs, whisperIdleMs: h.whisperIdleMs };
}, (e: unknown) => {
  console.error(`[engine] error: not started: ${e instanceof HandoffError ? e.message : "standard input could not be read"}`);
  process.exit(1);
}).catch((e: unknown) => {
  if (!(e instanceof OwnersError)) throw e;
  console.error(`[engine] error: not started: ${e.message}`);
  process.exit(1);
});
// With a public port, another program listens on it and passes requests on to the engine: over a socket file, or on
// PORT. PORT in this process's environment then names the public one.
const PUBLIC_PORT = HANDOFF?.publicPort ?? null;
const SOCKET = HANDOFF?.engineSocket ?? null;
const OWN_PORT = PUBLIC_PORT === null ? null : takeOwnPort(process.env, PUBLIC_PORT, SOCKET !== null);
// P-WAKE.1: set only by `lucid job wake` on the engine it spawns (job_cli.ts wakeSpawnEnv). Read once and dropped from
// the env, so no lane or child inherits it; only then does /api/engine/shutdown accept the wake.
const WAKE_SPAWNED = process.env.LUCID_ENGINE_WAKE_SPAWNED === "1";
delete process.env.LUCID_ENGINE_WAKE_SPAWNED;
// ADR-R014: a data folder has one engine of a wake at a time, so two wakes at once never run two. Taken before this
// engine listens or changes anything, and held until it ends.
if (WAKE_SPAWNED && !(await groupLock(engineDataDir(process.env), "wake-engine", 250))) {
  console.error("[engine] not started: a `lucid job wake` engine already runs on this data folder");
  process.exit(ENGINE_EXIT_PORT_BUSY);
}
vaultStartupCleanup(); // security review: re-blank a `.env` and wipe secret temp folders a killed or crashed engine left, before anything else
// What the routes below do after the same change, for one that another program made (settings-path.md, "The settings").
onSettingsChanged((effects) => {
  const s = loadSettings();
  try {
    if (effects.has("env") || effects.has("credentials")) reloadEnv();
    if (effects.has("credentials")) applyVaultEnv();
    if (effects.has("archive")) scheduleAutoArchive();
    if (effects.has("developer")) { if (s.developerMode) startNetdiagWatch(); else stopNetdiagWatch(); }
    if (effects.has("fleet")) { if (s.fleetAutoApprove) (rustLanes ?? fleet).setAutoDefault(true); else (rustLanes ?? fleet).setAutoAll(false); }
    if (effects.has("headroom")) { if (s.headroomEnabled) startHeadroom(); else stopHeadroom(); }
    if (effects.has("personal")) void lockUnused();
    if (effects.has("wake")) applyJobsExternalWake(s.jobsExternalWake === true);
  } finally { // whatever failed above: no agent goes on with the old value
    if (effects.has("restart") || effects.has("workspace")) backend.restart();
    if (effects.has("workspace") && runningShare().active) runningShare().refreshOptions();
  }
});
// A keyring that is slow to answer holds up only what needs a saved key (savedKeysReady), not the start. One that
// answers at once is waited for, so that nothing below ever sees the keys missing.
readKeyringInBackground((dir) => { if (dir === keyVaultDir()) { reloadEnv(mayHoldGlobalEnv); applyVaultEnv(); } });
keyVaultStatus(); // asks it
if (!(await keyringAnswered(keyVaultDir(), 1000))) console.error("[vault] the keyring has not answered yet; the engine starts without waiting for it");
applyEnv(mayHoldGlobalEnv); // make stored API keys available to a spawned omp acp (never under a reserved env name)
applyVaultEnv(); // P-VAULT-V2.1 (ADR-0474): credentials the engine vault holds, under the env names main used to inject
{ // P-POLICY.5 (ADR-0844): once per start, for the administrator reading the engine log
  const { damaged, reason, ignoredVariablePath } = managedConfig();
  if (damaged) console.error(`[policy] the company policy at ${damaged} cannot be read (${reason}); the strictest settings apply until the administrator repairs it and LUCID is restarted`);
  if (ignoredVariablePath) console.error(`[policy] ${ignoredVariablePath} (LUCID_MANAGED_CONFIG) is not used: the machine policy file or Group Policy is the policy on this computer`);
}
if (loadSettings().headroomEnabled) startHeadroom(); // resume the opt-in compression proxy

// P-COLLAB.3 (ADR-0192): the one live-share host for this backend. Real deps: a CollabSocket over the
// authorized relay (self-hosted default; public opt-in), the current session's metadata for the welcome
// header, and the wall clock. resolveRelay() returns null when no relay is authorized → start() fails closed.
// P-COLLAB.7 (ADR-0193): the OPTIONAL embedded relay this device hosts ("be the relay" toggle). One per
// backend; off until the user turns it on. Every start is governance-gated (fail-closed): a managed
// allowServe:false or a bind outside the absolute allowlist is refused BEFORE any listener opens.
let collabRelay: RelayHandle | null = null;
const DEFAULT_RELAY_PORT = Number(process.env.LUCID_RELAY_PORT) > 0 ? Number(process.env.LUCID_RELAY_PORT) : 8790;

/** The address of the relay this device serves now (an IPv6 host in brackets), or null. */
function servingRelayBase(): string | null {
  return collabRelay ? `ws://${collabRelay.hostname.includes(":") ? `[${collabRelay.hostname}]` : collabRelay.hostname}:${collabRelay.port}` : null;
}

function relayServeStatus() {
  const mc = managedConfig().config;
  return {
    running: !!collabRelay,
    hostname: collabRelay?.hostname,
    port: collabRelay?.port,
    // The address a guest points at (only reachable per the bind: loopback = same machine / a tunnel).
    wsBase: servingRelayBase() ?? undefined,
    rooms: collabRelay?.roomCount() ?? 0,
    // P-COLLAB.14: this machine's bindable addresses (loopback / LAN / VPN) for the toggle to offer, so a peer
    // on your network can reach the relay directly. Each is still bind-authorized fail-closed on serve.
    addresses: localBindAddresses(),
    // Governance the toggle must honor: locked ⇒ disable the control; allowServe:false ⇒ can't turn on.
    managed: { locked: managedLocks(mc).collab, allowServe: collabServeAllowed(mc), org: mc?.orgName ?? null },
  };
}

/** Start (or restart) the embedded relay on host:port, fail-closed against managed policy. */
function serveRelay(host: string, port: number): { ok: boolean; error?: string } {
  const mc = managedConfig().config;
  if (!collabServeAllowed(mc)) return { ok: false, error: `hosting a relay is disabled by ${mc?.orgName ?? "your organization"}` };
  const authz = authorizeRelayBind(host, port, mc);
  if (!authz.ok) return { ok: false, error: authz.reason };
  try { collabRelay?.stop(); } catch { /* already gone */ }
  try {
    collabRelay = startRelayServer({ port, hostname: host, authorizeBind: (h, p) => authorizeRelayBind(h, p, mc) });
    return { ok: true };
  } catch (e) { collabRelay = null; return { ok: false, error: clientError(e, "could not start the relay server") }; }
}

function stopRelay(): void { try { collabRelay?.stop(); } catch { /* already gone */ } collabRelay = null; }
// Best-effort: never leave the inbound listener open past the process (the OS reclaims the port anyway).
process.on("exit", () => { try { collabRelay?.stop(); } catch { /* already gone */ } });
// P-STT.5: never orphan the managed whisper-server. Electron stops this child with SIGTERM (main.ts
// dev?.kill()), and a DEFAULT SIGTERM terminates without running "exit" handlers - which is exactly how
// two whisper-server pids ended up co-bound to port 9111 (SO_REUSEPORT). Handle the signals explicitly:
// kill the child (stopWhisper's proc.kill() is synchronous), then re-exit, which also fires "exit" above.
process.on("exit", () => { void stopWhisper(); });
for (const sig of ["SIGTERM", "SIGINT"] as const) {
  process.on(sig, () => { void stopWhisper(); process.exit(0); });
}
// P-PORTGUARD.2: never OUTLIVE the Electron main that spawned this engine. main.ts kills this child
// from app.on("quit"), but that handler never runs when the main process dies any other way (crash,
// Task Manager, app.exit(), an updater swapping the binary), and Windows does not reap a spawned child
// with its parent. The orphan kept port 5319 - and its whisper/headroom children - forever, so the NEXT
// launch could not bind and died with "Failed to start server. Is port 5319 in use?" (2026-09-23).
// Exiting through process.exit(0) runs the "exit" handlers above, so the managed children go down too.
// Standalone runs (bun run desktop/dev.ts) set no LUCID_MAIN_PID and are never watched.
const parentWatch = parentWatchConfig(process.env, process.pid);
if (parentWatch) {
  const watchdog = setInterval(() => {
    if (parentAlive(parentWatch.pid, (pid) => process.kill(pid, 0))) return;
    clearInterval(watchdog);
    console.error(`[engine] parent process ${parentWatch.pid} is gone - exiting so ${SOCKET ?? `port ${server.port ?? PORT}`} and the managed children are released`);
    process.exit(0);
  }, parentWatch.intervalMs);
  watchdog.unref?.(); // diagnostic, never a reason to keep the loop alive
}
// docs/parity/lean-start.md: with an idle time in the start line, whisper-server starts for the first clip instead, and only
// its model is fetched here.
let whisperTier: WhisperTier | undefined; // what the user started last
const whisperOnDemand = HANDOFF?.whisperIdleMs ? new WhisperOnDemand({
  idleMs: HANDOFF.whisperIdleMs,
  wanted: () => shouldAutostartWhisper({ ...whisperRuntimeStatus(whisperDeps()), running: false }, voiceSettings()),
  answers: () => whisperDeps().health(whisperRuntimeStatus(whisperDeps()).port),
  start: () => startWhisper(whisperDeps(), { tier: whisperTier }),
  owned: whisperOwned,
  stop: () => { void stopWhisper(); },
}) : null;
// P-STT.6 + P-STT.7: autostart the managed offline Whisper so dictation works out of the box - in the
// INSTALLED app (bundled binary) AND in a dev run that has a resolvable binary (the runtime-staged
// pinned build, LUCID_WHISPER_BIN, or PATH). The gate (shouldAutostartWhisper, unit-tested) skips
// non-whisper STT, a user-pointed REMOTE sttUrl, incapable hardware, an already-running/adopted server,
// and any machine with NO binary (a fresh dev checkout stays quiet until Install & start stages one).
// First launch downloads the default tiny model (~78MB); fire-and-forget so the HTTP server never waits.
if (owns("voice")) void (async () => {
  try {
    // One that a crashed engine left would be used by the first clip and never stopped.
    if (whisperOnDemand) for (const pid of leftWhisperServers()) { try { process.kill(pid, "SIGTERM"); } catch { /* gone */ } }
    const d = whisperDeps();
    const v = voiceSettings();
    if (!shouldAutostartWhisper(whisperRuntimeStatus(d), v)) return;
    if (whisperOnDemand) { await installWhisper(d, undefined, () => {}); return; }
    const r = await startWhisper(d, {});
    console.log(r.ok ? `[whisper] autostarted${r.tier ? ` (${r.tier})` : " (adopted a running server)"}` : `[whisper] autostart did not run: ${r.reason}`);
  } catch (e) { console.warn("[whisper] autostart failed:", e); }
})();

/** The relay a new share will use: THIS device's embedded relay when running (no third party), else the
 *  configured external relay (self-hosted default / public opt-in), else null (start fails closed). */
function effectiveRelay(): { wsBase: string; httpBase: string; label: string; source: string; pwaBase?: string; gated?: boolean } | null {
  // P-REMOTE.2b (ADR-0226/0227): a PROVISIONED hosted build sets LUCID_REMOTE_PWA_BASE (MAIN -> dev-child env,
  // the same channel as the other provisioned config) to the phone PWA origin (e.g.
  // https://lucid-agent.web.app/remote). When set, invite BROWSER links point at the PWA so a phone can open
  // them. Unset (the OSS default: embedded / self-hosted / public relay) -> legacy relay-host browser links.
  const envPwaBase = process.env.LUCID_REMOTE_PWA_BASE?.trim() || undefined;
  const gatedEnv = process.env.LUCID_RELAY_GATED?.trim();
  if (collabRelay) {
    const origin = servingRelayBase()!.slice("ws://".length);
    return { wsBase: `ws://${origin}`, httpBase: `http://${origin}`, label: "this device (embedded relay)", source: "embedded", pwaBase: envPwaBase, gated: false };
  }
  const r = collabRelayConfig();
  if (!r) return null;
  // P-REMOTE.2b/.2c: the first-party HOSTED rendezvous (Cloud Run behind the LB) runs RELAY_AUTH=firebase and
  // pairs with the hosted phone PWA. Recognize it BY HOST so ANY install pointed at it (a) AUTHENTICATES
  // (gated -> the host presents a token, else the gated relay silently drops it and no room is created) and
  // (b) mints PHONE-openable PWA invite links that CARRY the write token for EDIT shares (the relay-host
  // fallback link is view-only, which is why an edit share showed the phone as view). All WITHOUT a
  // per-machine LUCID_RELAY_GATED / LUCID_REMOTE_PWA_BASE env var (that dance was lost on every restart).
  const hosted = isHostedRelay(r.wsBase);
  const pwaBase = envPwaBase ?? (hosted ? "https://lucid-agent.web.app/remote" : undefined);
  // P-COLLAB.22: the token goes over wss, or over plain ws only to this machine, whatever turned it on.
  const gated = (gatedEnv ? (gatedEnv === "1" || gatedEnv.toLowerCase() === "true") : (!!pwaBase || hosted)) && tokenTransportOk(r.wsBase);
  // P-SHARE.RELAY1 (ADR-0700): the hosted relay is TechLead 187 LLC's (Google Cloud), never "self-hosted", however
  // its URL was saved (the LUCID relay button or typed into the self-hosted field).
  return { wsBase: r.wsBase, httpBase: r.httpBase, label: r.label, source: hosted ? "lucid" : r.source, pwaBase, gated };
}

// P-COLLAB.10 (ADR-0196): the one shared session this backend is WATCHING as a guest (Phase 1: one at a time).
let collabGuest: { guest: CollabGuest; sock: CollabSocket } | null = null;
function collabDisplayName(): string { const s = loadSettings(); return (s.username ?? "").trim() || osHostname(); }
function leaveCollabGuest(): void { try { collabGuest?.guest.leave("you left the session"); } catch { /* already gone */ } collabGuest = null; }

// P-COLLAB.13 (ADR-0198): an EDIT guest's prompt/abort lands here; the HOST renderer polls this inbox and
// runs it through its OWN composer (so omp's scan gate + exec/egress approvals fire, and the turn taps back to
// collab). Consume-on-read. The prompt text is a remote guest's input - clamp its length defensively.
let pendingGuestPrompt: { text: string; from: string; images?: string[]; sttSource?: SttSource } | null = null;
let guestAbortRequested = false;
// P-COLLAB.14 (ADR-0228): a connected EDIT guest's model / already-used-folder pick, consumed-on-read by the
// host renderer's guest-inbox poll and applied through its OWN picker path (applyConfig / applyWorkspace).
let pendingGuestModel: { value: string; from: string } | null = null;
let pendingGuestWorkspace: { path: string; from: string } | null = null;
// OPAQUE id -> absolute workspace path, host-LOCAL only: a guest picks by id and never sends (or learns) a
// filesystem path. Rebuilt on every buildCollabOptions() (share start + refreshOptions).
let collabWsById: Record<string, string> = {};

// P-REMOTE.14: the SHORT provenance marker appended to a guest turn's author label. `from` is the ONE string
// that survives the whole staging path (this inbox -> the host renderer -> POST /api/chat -> tapUserTurn ->
// UserTurnFrame.from), so putting the marker there shows the provenance in the shared transcript AND the
// audited turn with NO protocol change and no UserTurnFrame consumer touched. `sttSource` also rides the
// inbox record as an adjacent field, for any consumer that wants the raw value instead of the label.
// Only the NOTABLE cases are marked. "host" is the default and safe path (the desktop's own offline
// whisper), so labeling it would put "(voice: desktop)" on every hold-to-talk turn and make the author
// column noise; absence of a marker already means "transcribed here".
const STT_MARKER: Record<SttSource, string> = {
  "device-local": " (voice: on-device)",
  "device-cloud": " (voice: vendor cloud)",
  host: "",
};
/** Build a staged guest turn's author label, keeping the whole string inside the 48-char clamp /api/chat
 *  applies to `from` - so the marker is never the part that gets truncated away. */
function guestTurnLabel(name: string, src?: SttSource): string {
  const marker = src ? STT_MARKER[src] : "";
  if (!marker) return name;
  return `${name.slice(0, Math.max(1, 48 - marker.length))}${marker}`;
}

/** P-COLLAB.14: a stable, path-revealing-nothing id for a workspace (short SHA-256 of the absolute path). */
function collabWorkspaceId(path: string): string { return createHash("sha256").update(path).digest("base64url").slice(0, 16); }

/** P-COLLAB.14: the model + already-used-folder allowlists offered to EDIT guests. Models come from omp's
 *  live `model` config option (value+name only); folders from the workspace history (current + recent), each
 *  keyed by an OPAQUE id the host resolves back to a path. Metadata only - never a credential or a path. */
// P-REMOTE.11b (ADR-0238): the host renderer's favorite model values, pushed with /api/collab/start (favorites
// live in renderer localStorage - this backend cannot read them). Guests are offered just these + the current.
let collabFavModels: string[] = [];
/** The favorites as a caller sent them, validated and capped. */
const favModelsOf = (sent: unknown): string[] => Array.isArray(sent) ? sent.filter((x): x is string => typeof x === "string" && x.length > 0).slice(0, MAX_FAVS) : [];

function buildCollabOptions(): CollabOptions {
  // backend.configOptions is omp's `any[]` config catalog (same access style as acp_backend.accessibleModels).
  const opt = backend.configOptions.find((c: { id?: string }) => c?.id === "model");
  const rawModels: { value?: unknown; name?: unknown }[] = Array.isArray(opt?.options) ? opt.options : [];
  const all = rawModels
    .map((o) => ({ value: String(o?.value ?? ""), name: String(o?.name ?? o?.value ?? "") }))
    .filter((m) => m.value);
  const activeModel = backend.activeModelName() || (loadSettings().lastModel ?? "");
  const models = offeredModels(all, collabFavModels, activeModel); // P-REMOTE.11b: favorites + current only
  const ws = workspaceInfo();
  const folders = [{ path: ws.current, name: ws.name, isGit: ws.isGit }, ...ws.recent];
  const byId: Record<string, string> = {};
  const workspaces = folders.map((f) => {
    const id = collabWorkspaceId(f.path);
    byId[id] = f.path;
    return { id, name: f.name, isGit: f.isGit };
  });
  collabWsById = byId;
  return { models, activeModel, workspaces, activeWorkspaceId: collabWorkspaceId(ws.current) };
}

// P-REMOTE.2c (ADR-0226/0227): the renderer pushes a fresh Firebase ID token here (POST /api/collab/token);
// the host + watch-guest sockets read it via authToken. Empty until pushed -> anonymous connect (unchanged
// for non-gated relays; a gated relay refuses, never a silent unauthenticated session).
const relayTokenCache = new RelayTokenCache();

/** P-COLLAB.22: why the relay check last ended the engine share; shown by status until the next start. */
let collabShareEnded: string | null = null;

/** P-COLLAB.22: the /api/collab/status relay fields - `relay` only when approved, else `relayRefused`. */
function relayForHosting(authz: { ok: boolean; reason?: string; relay?: RelayTarget }): { relay: RelayTarget | null; relayRefused?: string } {
  return { relay: authz.relay ?? null, ...(authz.reason ? { relayRefused: authz.reason } : {}) };
}

// What a share needs of this engine, whether it hosts it itself (collabManager) or the Rust engine does
// (outside_share.ts, /internal/share/*).
function shareSessionInfo(): { sessionId: string; title: string; model: string; hostName: string } {
  const s = loadSettings();
  return {
    sessionId: backend.currentSessionId() ?? "local",
    title: "LUCID session",
    model: backend.activeModelName() || (s.lastModel ?? "model"),
    hostName: (s.username ?? "").trim() || osHostname(),
  };
}
// P-REMOTE.14: the CUI + lockdown stance a phone needs to decide whether IT may transcribe (and the host's
// fail-closed backstop against cloud-transcribed text). Read FRESH on every call, never cached, so flipping
// a session's mode or the AskSage lock lands on the very next state push. `lockdown` mirrors
// acp_backend's asksageLocked() (the user's lock OR the org-managed one); sessionMode() already defaults
// an unknown session to "cui" fail-closed.
function sharePosture(): { cui: boolean; lockdown: boolean } {
  return { cui: sessionMode(backend.currentSessionId() ?? "") === "cui", lockdown: asksageOnly() || managedAsksageOnly() };
}
// P-PWA-FLEET.1: EDIT-guest fleet controls + mid-turn interjection. Edit rights + frame shapes were
// re-validated by the host of the share (mirrors set-model); the lane manager re-validates the laneId itself
// (an unknown lane is refused there, fail-closed). Guests follow progress via the fleet-status
// broadcast below, so the prompt sink only watches for the busy refusal.
function guestFleetPrompt(laneId: string, text: string): void {
  const clipped = String(text).slice(0, 20_000);
  // Queue-if-busy: run the turn NOW when the lane is idle; a mid-turn lane stages it on the existing
  // P-FLEET.L3 queue instead (drained FIFO when the lane goes idle), so the guest's prompt never drops.
  if (rustLanes) return rustLanes.guestPrompt(laneId, clipped);
  let busy = false;
  void fleet
    .prompt(laneId, clipped, (e) => { if (e.type === "error" && e.message.includes("busy")) busy = true; })
    .then(() => { if (busy) fleet.enqueue(laneId, clipped); })
    .catch(() => { /* non-fatal: the lane records its own error state */ });
}
/** Why the answer was not taken, or undefined. */
function guestFleetAnswer(laneId: string, askId: string, allow: boolean, scope: "once" | "session" | undefined, guest: string): string | undefined {
  return guestAnswered(fleet.answer(laneId, askId, allow, scope), laneId, allow, scope, guest);
}
/** Writes down what a guest's answer did; why it was not taken, or undefined. */
function guestAnswered(answered: AnswerResult, laneId: string, allow: boolean, scope: "once" | "session" | undefined, guest: string): string | undefined {
  if (answered.changed) return ASK_CHANGED;
  if (answered.ok) {
    const lane = (rustLanes ?? fleet).owners().find((o) => o.id === laneId), by = `guest ${guest.slice(0, 48)}`;
    emitSecurityEvent({ category: "approval", type: "lane_approval", decision: allow ? "allow" : "block", severity: "medium", tool: "fleet_agent", reason: `${by} answered a request of ${lane?.name ?? laneId}${allow && scope === "session" ? " for its session" : ""}`.slice(0, 200), sessionId: lane?.sessionId ?? undefined, identity: by });
  }
  return undefined;
}
// Target is "master" or a laneId; the store trims/caps the note (8 per target, 4000 chars). Delivery
// to the omp child lands OUTSIDE untrusted-content delimiters, marked operator-origin (AGENTS.md #5).
function guestInterject(target: string, text: string): void {
  if (target === "master" && backend.elsewhere) { void backend.elsewhere.want({ kind: "note", text: String(text), guest: true }); return; }
  if (target === "master") backend.guestSpoke(); // P-AUTO.FULL2 (ADR-0865): before the note can reach the agent
  addInterject(String(target).slice(0, 64), String(text), undefined, true);
}
// P-PWA-FOCUS.1: catch-up for a guest that taps a lane - the host answers its `watch` with the lane's
// conversation so far, so the phone opens a populated transcript instead of an empty pane awaiting the
// next token. The lane manager already returns a COPY; the explicit per-turn map is the deliberate part.
// LaneTurnRecord and CollabTranscriptTurn are structurally compatible TODAY, so passing the array
// straight through would typecheck - and would silently ship any future ENGINE-only field (cwd, model,
// internal ids) to a remote guest the moment someone widens LaneTurnRecord. Naming the fields here is
// what stops that: a new engine field cannot ride along, it has to be added on purpose.
// P-REMOTE.16 (ADR-0431): the replay is RICH (thinking / tool records with code + diffstat / error) at
// fleet-lane parity, and the lane's IN-FLIGHT turn rides last as `live: true` so a guest that taps a
// working lane sees the work so far. The host bounds the whole replay under the relay frame budget.
function replayTurn(t: CollabTranscriptTurn): CollabTranscriptTurn {
  const turn: CollabTranscriptTurn = { role: t.role, text: t.text };
  if (t.thinking !== undefined) turn.thinking = t.thinking;
  if (t.tools) turn.tools = t.tools;
  if (t.error !== undefined) turn.error = t.error;
  return turn;
}
function laneReplay(laneId: string): CollabTranscriptTurn[] {
  const turns = fleet.laneTranscript(laneId).map(replayTurn);
  const live = fleet.laneLiveTurn(laneId);
  if (live) turns.push(live);
  return turns;
}
/** The same replay of a lane of the Rust engine. */
async function rustReplay(lanes: RustLanes, laneId: string): Promise<CollabTranscriptTurn[]> {
  const { turns, live } = await lanes.transcript(laneId);
  return [...turns.map(replayTurn), ...(live ? [live] : [])];
}
/** The lanes' turns, for a helper that reads them without waiting. */
async function laneTurns(): Promise<(laneId: string) => unknown> {
  const rust = rustLanes;
  if (!rust) return (laneId) => fleet.laneTranscript(laneId);
  const all = new Map(await Promise.all(rust.laneViews().map(async (l) => [l.id, (await rust.transcript(l.id)).turns] as const)));
  return (laneId) => all.get(laneId) ?? [];
}
/** An act a guest of the Rust engine's share asked for; why it was refused, or null. */
function shareAct(act: ShareAct): string | null | Promise<string | null> {
  switch (act.action) {
    case "interject": guestInterject(act.target, act.text); return null;
    case "fleet-prompt": guestFleetPrompt(act.laneId, act.text); return null;
    case "fleet-stop": (rustLanes ?? fleet).stop(act.laneId); return null;
    case "fleet-answer": return rustLanes
      ? rustLanes.answer(act.laneId, act.askId, act.allow, act.scope).then((a) => guestAnswered(a, act.laneId, act.allow, act.scope, act.guest) ?? null)
      : guestFleetAnswer(act.laneId, act.askId, act.allow, act.scope, act.guest) ?? null;
  }
}

const collabManager = new CollabManager({
  resolveRelay: () => effectiveRelay(),
  authorizeRelay: (relay) => hostingRelayAuthzNow(relay, servingRelayBase()), // P-COLLAB.22 (ADR-0847): the policy as it is at each check
  onRelayEnded: (reason, share) => {
    collabShareEnded = reason;
    pendingGuestPrompt = null; guestAbortRequested = false; pendingGuestModel = null; pendingGuestWorkspace = null; // as /api/collab/stop
    recordCollabShareStopped({ transport: "relay", access: share.allowEdit ? "edit" : "view", roomId: share.roomId, relaySource: share.relaySource, reason: "relay_not_approved" });
  },
  sessionInfo: shareSessionInfo,
  // P-REMOTE.2c: present the renderer-pushed Firebase ID token ONLY when the relay is GATED (RELAY_AUTH). For
  // an anonymous relay (embedded / self-hosted / public - the default), authToken stays UNSET so the socket
  // connects anonymously exactly as before (a token frame to an un-gated relay would hang on a missing
  // auth-ok). Gated + empty cache -> null -> the relay refuses, never a silent unauthenticated session.
  makeTransport: ({ wsUrl, key, relay, authorizeDial }) => new CollabSocket({
    wsUrl, role: "host", key, authorizeDial,
    ...(relay.gated ? { authToken: () => relayTokenCache.get() } : {}),
  }),
  now: () => Date.now(),
  onGuestPrompt: (text, guest, images, audio, sttSource) => {
    // P-REMOTE.14: `src` is the provenance recorded WITH the turn: the guest's validated claim, or "host"
    // once the desktop's own offline transcription actually produced text (whatever the phone claimed).
    const stage = (finalText: string, src?: SttSource): void => {
      if (!finalText.trim() && !(Array.isArray(images) && images.length)) return;
      pendingGuestPrompt = { text: finalText.slice(0, 20_000), from: guestTurnLabel(guest.name, src), ...(Array.isArray(images) && images.length ? { images: images.slice(0, 6).map(String) } : {}), ...(src ? { sttSource: src } : {}) };
    };
    if (!audio) { stage(String(text), sttSource); return; }
    // P-REMOTE.12: a push-to-talk clip (already host-validated in CollabHost). Transcribe on the SAME
    // path as the local mic, fold the transcript into the guest text, and stage it like any typed
    // prompt - the fail-closed scan gate sees it identically. Fire-and-forget: a slow STT must never
    // block the relay pump; a silent/failed clip stages nothing (the guest keeps their local echo).
    void (async () => {
      try {
        const bytes = new Uint8Array(Buffer.from(audio.b64, "base64"));
        const r = await transcribeClip(bytes, audio.mime);
        stage([String(text).trim(), r.text.trim()].filter(Boolean).join(" "), r.text.trim() ? "host" : sttSource);
      } catch { stage(String(text), sttSource); }
    })();
  },
  onGuestAbort: () => { guestAbortRequested = true; },
  posture: sharePosture,
  // P-COLLAB.14 (ADR-0228): offer EDIT guests the model + already-used-folder allowlists, and honor their
  // picks. The host has already re-validated the value/id against the allowlist (fail-closed); here we just
  // stage it for the host renderer to apply through its OWN picker path (its UI + omp reconcile identically).
  collabOptions: buildCollabOptions,
  onGuestSetModel: (value, guest) => { pendingGuestModel = { value: String(value).slice(0, 200), from: guest.name }; },
  onGuestSetWorkspace: (id, guest) => { const path = collabWsById[String(id)]; if (path) pendingGuestWorkspace = { path, from: guest.name }; },
  onGuestFleetPrompt: guestFleetPrompt,
  onGuestFleetStop: (laneId) => { fleet.stop(laneId); },
  onGuestFleetAnswer: (laneId, askId, allow, scope, guest) => guestFleetAnswer(laneId, askId, allow, scope, guest.name),
  onGuestInterject: guestInterject,
  laneTranscript: laneReplay,
  // P-COLLAB.18 (ADR-0204): host-authoritative audit — a guest joined/left the RELAY share. Metadata only.
  onParticipant: (kind, guest) => {
    const meta = { transport: "relay" as const, access: guest.access, roomId: collabManager.status().roomId, guest: guest.name };
    if (kind === "join") recordCollabGuestJoined(meta); else recordCollabGuestLeft(meta);
  },
});

const outsideShare = new OutsideShare();
/** The share that runs: this engine's own, or the one the Rust engine hosts (group "share-host"). */
const runningShare = (): CollabManager | OutsideShare => owns("share-host") ? collabManager : outsideShare;

// P-PWA-FLEET.1: the fleet-status + process-list broadcasters. While a share is ACTIVE (whoever hosts it), poll the lane
// manager every 5s, map lane views to the guest-safe shape (cwd -> BASENAME: the frames.ts "no file
// paths" invariant), and tap a ChatEvent into the share ONLY when the payload changed (hash diff - an
// unchanged fleet sends nothing). The participant count rides in the stamp so a newly joined guest gets
// a fresh snapshot on the next tick without waiting for a real lane change; an all-lanes-gone tick sends
// one final empty snapshot so the phone clears its FLEET section. The process list follows the same
// discipline, reusing the /api/processes builder DIRECTLY (never a loopback fetch).
let lastFleetStamp = "";
let lastFleetSent = "[]";
let lastProcStamp = "";
let lastProcSent = "[]";
setInterval(() => {
  if (!runningShare().active) { lastFleetStamp = ""; lastFleetSent = "[]"; lastProcStamp = ""; lastProcSent = "[]"; return; }
  void (async () => {
    const count = runningShare().status().participantCount;
    try {
      const lanes = (await (rustLanes ?? fleet).status()).lanes.map((l) => ({
        id: l.id, name: l.name, status: l.status as string, cwd: basename(l.cwd), turns: l.turns,
        lastActivityAt: l.lastActivityAt,
        ...(l.pendingApproval ? { pendingApproval: l.pendingApproval } : {}),
        ...(displayStatus(l) === "likely-stuck" ? { stuck: true as const } : {}), // P-STUCK-SHOW.3 (ADR-0521)
      }));
      const body = JSON.stringify(lanes);
      const stamp = `${body}#${count}`;
      if (stamp !== lastFleetStamp && (lanes.length > 0 || lastFleetSent !== "[]")) {
        runningShare().tapEvent({ type: "fleet-status", lanes });
        lastFleetSent = body;
      }
      lastFleetStamp = stamp;
    } catch { /* non-fatal: a failed poll never breaks the share */ }
    try {
      const processes = await buildProcessViews();
      const body = JSON.stringify(processes);
      const stamp = `${body}#${count}`;
      if (stamp !== lastProcStamp && (processes.length > 0 || lastProcSent !== "[]")) {
        runningShare().tapEvent({ type: "process-list", processes });
        lastProcSent = body;
      }
      lastProcStamp = stamp;
    } catch { /* non-fatal */ }
  })();
}, 5000);

// P-PERF.IDLE1: /api/code-activity answers from the remembered counts (no git); `?count=1` is the user asking for
// a recount, and only that spawns `git log`. One count at a time; a second ask shares it.
let codeActivityCount: Promise<CodeActivity> | null = null;
setCodeActivityStore(join(homedir(), ".omp", "agent", "lucid-code-activity.json"));
setUsageLedgerStore(join(homedir(), ".omp", "agent", "lucid-usage-ledger.json")); // P-PERF.IDLE1: no cold re-parse per boot
// P-NETSTAT.1 (ADR-0423): one probe window per engine, shared by every renderer that polls it.
const netProbe = new NetProbe();
// P-PERF.3: the dashboard poll hammers these obs-DB reads (~every 4s). Each can take SECONDS as the DB grows,
// and they run on the server's single event loop — so overlapping polls pile up and stall model streaming
// (the "replies slow coming back" symptom). Memoize with SINGLE-FLIGHT (concurrent polls share one in-flight
// query, never overlap) + a short TTL so rapid polls are cheap and the loop stays free for the model stream.
const SNAP_TTL_MS = 8000; // > the ~4s dashboard poll, so the steady poll is served from cache (the DuckDB read runs at most ~every 8s). Live gate blocks are merged FRESH from liveBlocks() at request time, so nothing urgent is delayed by this cache.
// P-PERF.IDLE1: also keyed on the obs store's stamp, so an idle dashboard poll reuses the last snapshot instead of
// re-opening the DuckDB file (about a second of CPU) every SNAP_TTL_MS while nothing has written to it.
// A null snapshot (the live gate held the file) is retried on the old clock rather than kept until the next write.
let secSnapMemo: { at: number; key: string; empty: boolean; p: Promise<SecuritySnapshot | null> } | null = null;
async function securitySnapshotMemo(): Promise<SecuritySnapshot | null> {
  const t = Date.now(), key = await obsKey();
  if (!secSnapMemo || ((secSnapMemo.key !== key || secSnapMemo.empty) && t - secSnapMemo.at > SNAP_TTL_MS)) {
    const entry: NonNullable<typeof secSnapMemo> = { at: t, key, empty: false, p: securitySnapshot() };
    void entry.p.then((s) => { entry.empty = s === null; });
    secSnapMemo = entry;
  }
  return secSnapMemo.p; // concurrent callers await the SAME query
}
let usageMemo: { at: number; data: Promise<UsageLedger> } | null = null; // P-BOOTPERF.1: async, single-flight
function usageLedgerMemo(): Promise<UsageLedger> {
  const t = Date.now();
  if (!usageMemo || t - usageMemo.at > SNAP_TTL_MS) usageMemo = { at: t, data: usageLedger() };
  return usageMemo.data;
}
const memMemo = new Map<string, { at: number; p: ReturnType<typeof memorySnapshot> }>();
function memorySnapshotMemo(path: string | undefined): ReturnType<typeof memorySnapshot> {
  const key = path ?? "", t = Date.now();
  const hit = memMemo.get(key);
  if (hit && t - hit.at <= SNAP_TTL_MS) return hit.p;
  const p = memorySnapshot(path);
  memMemo.set(key, { at: t, p });
  if (memMemo.size > 8) for (const [k, v] of [...memMemo]) if (t - v.at > 10_000) memMemo.delete(k); // keep it tiny
  return p;
}

// 5s memo for /api/system — the process listing spawns one fixed-argv command (ADR-0182 P-SYSRES.1).
let sysResCache: { at: number; data: { snap: SystemSnapshot; verdict: SystemVerdict; procs: ProcGroup[] } } | null = null;
/** The memoized resource sample both /api/system and /api/kgw/system (KG5) read; `fresh` busts it. */
async function systemResources(fresh: boolean): Promise<{ snap: SystemSnapshot; verdict: SystemVerdict; procs: ProcGroup[] }> {
  const now = Date.now();
  if (fresh || !sysResCache || now - sysResCache.at > 5000) {
    const snap = await sampleSystem();
    sysResCache = { at: now, data: { snap, verdict: assessSystem(snap), procs: topProcesses() } };
  }
  return sysResCache.data;
}

// ---- CREATOR-0: the Creator control-plane helpers (ADR-0281/0282/0283) ----
// Every route below is Creator-build gated; these helpers are plumbing over the pure cores
// (creator_monitor / creator_registry / creator_library) so the routes stay thin.

const PROFILE_IO: ProfileIo = {
  // node's CpuInfo.times is a fixed-key struct; ProfileIo takes an index signature so tests can inject
  // fixtures. Structurally identical, so the cast only bridges what inference cannot unify (same as
  // system_profile's own REAL_IO).
  cpus: () => cpus() as unknown as { model: string; speed: number; times: Record<string, number> }[],
  totalmem,
  freemem,
  sleep: (ms) => {
    const { promise, resolve } = Promise.withResolvers<void>();
    setTimeout(resolve, ms);
    return promise;
  },
};

/** The one GPU command, run with a FIXED argv and a hard timeout. Never a shell. */
const gpuExec = (argv: readonly string[]): string =>
  execFileSync(absoluteProgram(argv[0]!), argv.slice(1), { encoding: "utf8", timeout: 4000, windowsHide: true, maxBuffer: 1024 * 1024 });

const libraryIo: LibraryIo = {
  ensureDir: (dir) => { try { mustOwn("creator"); mkdirSync(dir, { recursive: true }); } catch { /* best-effort */ } },
  readText: (path) => { try { return readFileSync(path, "utf8"); } catch { return ""; } },
  appendLine: (path, line) => { mustOwn("creator"); mkdirSync(dirname(path), { recursive: true }); appendFileSync(path, line + "\n", { mode: 0o600 }); },
  copyIn: (src, dest) => { mustOwn("creator"); copyFileSync(src, dest); return statSync(dest).size; },
  readBase64: (path) => readFileSync(path).toString("base64"),
  removeFile: (path) => { mustOwn("creator"); try { rmSync(path, { force: true }); } catch { /* the ledger is the truth */ } },
  exists: (path) => existsSync(path),
  now: () => Date.now(),
  id: () => `trk_${Date.now().toString(36)}_${randomBytes(4).toString("hex")}`,
};

interface CreatorLibraryData { tracks: CreatorTrack[]; stats: LibraryStats }
function creatorLibraryData(): CreatorLibraryData {
  const tracks = foldLibrary(libraryIo.readText(libraryLedger(CREATOR_DIR)));
  return { tracks, stats: libraryStats(tracks) };
}

/** Env var per provider that HOLDS its secret at runtime. Settings never carry a secret VALUE. */
const CREATOR_SECRET_ENV: Record<string, string> = {
  elevenlabs: "ELEVENLABS_API_KEY",
  suno: "LUCID_SUNO_TOKEN",
  comfyui: "LUCID_COMFY_TOKEN",
  heygen: "HEYGEN_API_KEY",
  "autodesk-aps": "LUCID_APS_TOKEN",
  "bluebeam-studio": "LUCID_BLUEBEAM_TOKEN",
  classcad: "LUCID_CLASSCAD_KEY",
  drift: "DRIFT_MCP_TOKEN",
};

// CREATOR-DRIFT: Drift writes mcp-session.json while Agent access is on and removes it when it goes off, so
// the file is read fresh on every use (read-then-parse: a vanished file is simply "no session"). The token
// inside it is only ever handed to DriftClient for the Authorization header.
function driftSessionState(): DriftSessionState {
  const path = driftSessionPath(process.env, process.platform, homedir());
  let text: string;
  try { text = readFileSync(path, "utf8"); }
  catch (e) {
    const code = e && typeof e === "object" && "code" in e && typeof e.code === "string" ? e.code : "";
    return { path, session: null, error: code === "ENOENT" ? "Agent access is off (no session file)." : `The session file could not be read${code ? ` (${code})` : ""}.` };
  }
  const session = parseDriftSession(text);
  return { path, session, error: session ? "" : "The session file is incomplete: turn Agent access off and on in Drift." };
}
// The in-memory collaboration feed (agent and user calls alike) and the version the last initialize reported.
const driftActivity = new DriftActivityLog();
let driftVersion = "";

interface CreatorRegistryData extends CreatorLibraryData {
  providers: CreatorProviderStatus[];
  /** CREATOR-1: the last probe per provider, so the UI can show what was proven and how fresh it is. */
  probes: ProbeResult[];
  /** The CUI lockdown (asksageLocked semantics) the per-provider `cui` verdicts were folded under. */
  cui: { lockdown: boolean };
}
// CREATOR-1 (ADR-0292): the last probe per provider. In memory by design - a capability answer goes stale
// the moment a node is installed or a VPN drops, so it is never persisted as if it were fact.
const probeCache = new ProbeCache();

function creatorSecretFor(id: CreatorProviderId): string {
  const env = CREATOR_SECRET_ENV[id];
  if (env && (process.env[env] ?? "").trim()) return process.env[env]!.trim();
  const ref = listCreatorEndpoints().find((e) => e.enabled && e.providerId === id && !!e.vaultRef)?.vaultRef;
  const name = ref ? `LUCID_CREATOR_TARGET_${ref.toUpperCase().replace(/[^A-Z0-9_]/g, "_")}` : "";
  const fromVault = name ? (process.env[name] ?? "").trim() : "";
  if (fromVault) return fromVault;
  // CREATOR-DRIFT: with no env var and no vault target, Drift's own session file carries the token.
  if (id === "drift") return driftSessionState().session?.token ?? "";
  return "";
}

const probeDeps: ProbeDeps = {
  fetchImpl: fetch,
  // P-SEC.SPAWNPATH1 (ADR-0833): the creator executable's `--version` probe, by absolute path (throws when absent).
  exec: (argv) => execFileSync(absoluteProgram(argv[0]!), argv.slice(1), { encoding: "utf8", timeout: 6000, windowsHide: true, maxBuffer: 512 * 1024 }),
  exists: (path) => existsSync(path),
  now: () => Date.now(),
  secret: creatorSecretFor,
  timeoutMs: 8000,
  driftSession: driftSessionState,
  platform: process.platform,
  env: process.env,
  whistle: whistleProbe, // CREATOR-WHISTLE (ADR-0432): the engine's own in-process witness
};

function creatorRegistryData(): CreatorRegistryData {
  const all = listCreatorEndpoints();
  const now = Date.now();
  const byProvider: Partial<Record<CreatorProviderId, { endpoints: CreatorEndpointDef[]; secretPresent: boolean; discovered?: readonly CreatorCapabilityId[] }>> = {};
  for (const id of CREATOR_PROVIDER_IDS) {
    const mine = all.filter((e) => e.providerId === id);
    const env = CREATOR_SECRET_ENV[id];
    // Honest "a credential is registered": either the engine env carries it, or the user stored one in the
    // vault and the declaration references it by NAME. Nothing here reads a secret value.
    let secretPresent = !!(env && (process.env[env] ?? "").trim()) || mine.some((e) => e.enabled && !!e.vaultRef);
    let endpoints: CreatorEndpointDef[] = mine;
    // CREATOR-DRIFT: Drift's own Agent access session stands in for a declaration (and its token for the
    // credential) when the user declared nothing. The status row sees a loopback endpoint, never the token.
    if (id === "drift" && !mine.some((e) => e.enabled)) {
      const s = driftSessionState().session;
      if (s) { endpoints = [...mine, driftSessionEndpointDef(s)]; secretPresent = true; }
    }
    // CREATOR-1: `ready` now requires a LIVE probe that attested something. An expired answer is dropped.
    byProvider[id] = { endpoints, secretPresent, discovered: probeCache.discovered(id, now) };
  }
  const lockdown = creatorLocked();
  return { providers: creatorRegistryStatus(byProvider, lockdown), probes: probeCache.all(), cui: { lockdown }, ...creatorLibraryData() };
}

// ---- CUI lockdown for Creator providers (contract section 4) ----
// The lockdown IS the AskSage lock (ADR-0217/0218/0219): the user's flag OR the org-managed one, exactly what
// acp_backend's asksageLocked() reads. No second toggle. Every route that reaches a provider calls
// creatorGate first; a refusal is audited through the same SecurityEvent sink as the lockdown egress block.

const creatorLocked = (): boolean => asksageOnly() || managedAsksageOnly();

function creatorGate(providerId: CreatorProviderId, ep: CreatorEndpointDef | undefined): CuiVerdict {
  return gateCreatorProvider(creatorLocked(), creatorSpec(providerId), ep, (ev) => {
    emitSecurityEvent({
      category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "creator-cui-lockdown",
      reason: `Creator provider ${ev.providerId}${ev.endpointId ? ` (${ev.endpointId})` : ""} refused under CUI lockdown: ${ev.reason}`.slice(0, 200),
    });
  });
}

/** The declaration a route uses: the named one when the caller picked an id, else the first enabled one the
 *  lockdown allows, else the first enabled one (whose refusal the gate then reports). Mirrors the registry row. */
function creatorEndpointFor(providerId: CreatorProviderId, endpointId?: string): CreatorEndpointDef | undefined {
  const enabled = listCreatorEndpoints().filter((e) => e.enabled && e.providerId === providerId);
  if (endpointId) return enabled.find((e) => e.id === endpointId);
  const spec = creatorSpec(providerId);
  const locked = creatorLocked();
  const declared = enabled.find((e) => cuiProviderVerdict(locked, spec, e).allowed) ?? enabled[0];
  if (declared || providerId !== "drift") return declared;
  // CREATOR-DRIFT: no declaration, so Drift's own Agent access session is the endpoint when it parses.
  const s = driftSessionState().session;
  return s ? driftSessionEndpointDef(s) : undefined;
}

/** The dots.tts voice backend as a Creator declaration, so the avatar route gates its speech step with the
 *  same verdict. A Creator dots-tts declaration for the same URL carries the user's own attestation; else an
 *  imported voice endpoint written by the Private AI Platform attests the enclave; else loopback counts as on-device. */
function dotsTtsEndpointDef(url: string): CreatorEndpointDef {
  const base = url.replace(/\/+$/, "");
  const declared = listCreatorEndpoints().find((e) => e.enabled && e.providerId === "dots-tts" && (e.baseUrl ?? "").replace(/\/+$/, "") === base);
  if (declared) return declared;
  const v = voiceSettings();
  const active = v.voiceEndpoints.find((e) => e.id === v.activeVoiceEndpointId && e.url.replace(/\/+$/, "") === base);
  let loopback = false;
  try { loopback = isLoopbackHost(new URL(base).hostname); } catch { loopback = false; }
  return {
    id: "voice-dots-tts", providerId: "dots-tts", label: active?.label ?? "dots.tts voice endpoint", baseUrl: base,
    zone: loopback ? "local" : "internal", ...(active && /^dgx-loader\b/i.test(active.source ?? "") ? { enclave: true } : {}), enabled: true,
  };
}

// lucid-creator-endpoint v1: the Private AI Platform writes <personal dir>/creator_endpoints/<id>.json. Scanned at
// engine start (Creator builds) and on POST /api/creator/endpoint/import-mailbox.
const creatorEndpointMailboxDir = (): string => join(personalBaseDir(), "creator_endpoints");
function scanCreatorEndpointMailbox(): Promise<CreatorMailboxReport> {
  return scanCreatorMailbox({
    listJson: (dir) => readdirSync(dir),
    readText: (path) => readFileSync(path, "utf8"),
    endpoints: () => listCreatorEndpoints(),
    upsert: async (def) => { const r = upsertCreatorEndpoint(def); await settingsSaved(); return r; },
  }, creatorEndpointMailboxDir());
}

// The avatar service's own job id, per Creator job, so GET /api/creator/avatar/job survives an engine restart.
const avatarRemoteLedger = (): string => join(CREATOR_DIR, "jobs", "avatar_remote.jsonl");
interface AvatarRemoteRow { jobId: string; endpointId: string; remoteJobId: string; artifactId?: string }
function avatarRemoteRow(jobId: string): AvatarRemoteRow | null {
  let found: AvatarRemoteRow | null = null;
  for (const line of jobIo.readText(avatarRemoteLedger()).split("\n")) {
    if (!line.trim()) continue;
    try {
      const r = JSON.parse(line) as Partial<AvatarRemoteRow>;
      if (r.jobId === jobId && typeof r.endpointId === "string" && typeof r.remoteJobId === "string") found = { jobId, endpointId: r.endpointId, remoteJobId: r.remoteJobId, ...(typeof r.artifactId === "string" ? { artifactId: r.artifactId } : {}) };
    } catch { /* torn line */ }
  }
  return found;
}

/** GET /api/creator/avatar/job's answer. `artifactId` appears once the video is in the Creator library. */
interface AvatarJobView { jobId: string; state: string; stage: string; message: string; error?: string; artifactId?: string }
type AvatarJobReply = { ok: true; data: AvatarJobView } | { ok: false; error: string; data?: { cui: CuiVerdict } | { jobId: string } };
// One download per job: a second poll while the first is storing the video reports progress, not a duplicate.
const avatarFinalizing = new Set<string>();

/** Poll the box for one avatar job and, on `done`, pull the composed video (else the plain avatar render)
 *  into the Creator library as a `video` artifact, settling the ledger job. Remote text is bounded data. */
async function avatarJobView(jobId: string): Promise<AvatarJobReply> {
  const row = avatarRemoteRow(jobId);
  if (!row) return { ok: false, error: "That is not an avatar job this LUCID started." };
  const job = listJobs(jobIo, CREATOR_DIR).find((j) => j.id === jobId);
  if (row.artifactId || job?.state === "done") {
    const artifactId = row.artifactId ?? job?.artifacts[0] ?? "";
    return { ok: true, data: { jobId, state: "done", stage: "done", message: "The video is in the Creator library.", ...(artifactId ? { artifactId } : {}) } };
  }
  if (job && (job.state === "failed" || job.state === "cancelled" || job.state === "refused")) {
    return { ok: true, data: { jobId, state: job.state, stage: "done", message: job.error || `The job ${job.state}.`, ...(job.error ? { error: job.error } : {}) } };
  }
  const ep = creatorEndpointFor("dgx-avatar", row.endpointId);
  if (!ep?.baseUrl) return { ok: false, error: `The avatar endpoint ${row.endpointId} is no longer declared or enabled.`, data: { jobId } };
  const verdict = creatorGate("dgx-avatar", ep);
  if (!verdict.allowed) return cuiRefusal(verdict);
  const client = new DgxAvatarClient({ baseUrl: ep.baseUrl });
  if (job?.cancelRequested) await client.cancel(row.remoteJobId);
  const st = await client.job(row.remoteJobId);
  if (!st.ok) return { ok: false, error: st.error, data: { jobId } };
  const s = st.data;
  if (s.state === "failed" || s.state === "cancelled") {
    const err = s.error || s.message || `the avatar render ${s.state}`;
    finishJob(jobIo, CREATOR_DIR, jobId, s.state === "failed" ? "failed" : "cancelled", err);
    return { ok: true, data: { jobId, state: s.state, stage: s.stage, message: s.message, error: err } };
  }
  if (s.state !== "done") return { ok: true, data: { jobId, state: s.state, stage: s.stage, message: s.message } };
  if (avatarFinalizing.has(jobId)) return { ok: true, data: { jobId, state: "running", stage: "done", message: "Downloading the video into the Creator library." } };
  avatarFinalizing.add(jobId);
  try {
    const variant = s.outputs.composed ? "composed" : "avatar";
    const v = await client.video(row.remoteJobId, variant);
    if (!v.ok) {
      finishJob(jobIo, CREATOR_DIR, jobId, "failed", v.error);
      return { ok: true, data: { jobId, state: "failed", stage: "done", message: v.error, error: v.error } };
    }
    const stored = storeArtifact(artifactIo, CREATOR_DIR, { kind: "video", bytes: v.data.bytes, mime: v.data.mime, width: 0, height: 0, source: "dgx-avatar", prompt: job?.label ?? "", model: variant });
    if (!stored.ok || !stored.artifact) {
      const err = stored.error ?? "The avatar video could not be stored.";
      finishJob(jobIo, CREATOR_DIR, jobId, "failed", err);
      return { ok: true, data: { jobId, state: "failed", stage: "done", message: err, error: err } };
    }
    recordJobArtifact(jobIo, CREATOR_DIR, jobId, stored.artifact.id);
    finishJob(jobIo, CREATOR_DIR, jobId, "done", "");
    jobIo.appendLine(avatarRemoteLedger(), JSON.stringify({ ...row, artifactId: stored.artifact.id }));
    return { ok: true, data: { jobId, state: "done", stage: "done", message: `Stored the ${variant} video in the Creator library.`, artifactId: stored.artifact.id } };
  } finally { avatarFinalizing.delete(jobId); }
}

/** A dgx-cad output's library kind and mime, by its declared kind (else its file extension). SVG previews
 *  ride the response inline and are never stored: the library refuses SVG as a script risk. */
function cadArtifactKind(a: { kind: string; name: string }): { kind: ArtifactKind; mime: string } | null {
  const k = (a.kind || a.name.split(".").pop() || "").toLowerCase();
  if (k === "step" || k === "stp") return { kind: "model-3d", mime: "model/step" };
  if (k === "stl") return { kind: "model-3d", mime: "model/stl" };
  if (k === "dxf") return { kind: "drawing", mime: "image/vnd.dxf" };
  return null;
}

// ---- Design suite: the Design editor's state + agent-op queue, and the DGX vision service ----
// The document lives in the renderer; the engine keeps only the last validated copy in memory (no CUI on disk
// from here) plus the queue of agent op batches. Vision jobs (decompose, upscale) ride the Creator job ledger
// with a remote-id row, like the avatar service, so a poll survives an engine restart.

const designStore = new DesignStore();
const visionRemoteLedger = (): string => join(CREATOR_DIR, "jobs", "vision_remote.jsonl");
// One artifact download per job: a second poll while the first is storing reports progress, not a duplicate.
const visionFinalizing = new Set<string>();
/** The engine's request body limit (Bun's default maxRequestBodySize). */
const ENGINE_MAX_BODY = 128 * 1024 * 1024;

/** P-USAGE.1 (review of #868, N3): an agent's rate-limit report is a handful of headers. */
const USAGE_REPORT_MAX = 64 * 1024;

/** Read a JSON body of at most `max` bytes. A declared length past it is refused before any read, and an undeclared
 *  (chunked) body stops being read once it passes `max`, so a caller never buffers more than the cap. */
async function readJsonCapped(req: Request, max: number): Promise<{ ok: true; body: unknown; bytes: number } | { ok: false; error: string }> {
  const limit = max >= 1024 * 1024 ? `${Math.round(max / (1024 * 1024))} MB` : `${Math.round(max / 1024)} KB`;
  const over = { ok: false as const, error: `That request is over the ${limit} limit.` };
  if (Number(req.headers.get("content-length") ?? "0") > max) return over;
  const chunks: Uint8Array[] = [];
  let size = 0;
  try {
    if (req.body) {
      const reader = req.body.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        size += value.byteLength;
        if (size > max) { void reader.cancel().catch(() => {}); return over; }
        chunks.push(value);
      }
    }
  } catch { return { ok: false, error: "That request body could not be read." }; }
  const text = Buffer.concat(chunks).toString("utf8");
  try { return { ok: true, body: JSON.parse(text), bytes: size }; } catch { return { ok: false, error: "That request was not JSON." }; }
}

const VISION_INPUT_MIMES: readonly string[] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/apng"];

/** A vision call's input: inline `{ dataB64 }` or a library `{ artifactId }`, sniffed and budget-checked. */
function visionImageFrom(raw: unknown): { ok: true; image: VisionImage } | { ok: false; error: string } {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { ok: false, error: "Send image: { dataB64 } or { artifactId }." };
  let bytes: Uint8Array;
  if ("artifactId" in raw && typeof raw.artifactId === "string") {
    const id = raw.artifactId;
    const art = creatorArtifacts().find((a) => a.id === id);
    if (!art) return { ok: false, error: "That artifact is not in the library." };
    if (!VISION_INPUT_MIMES.includes(art.mime)) return { ok: false, error: `That artifact is ${art.mime}, not an image the vision service takes.` };
    try { bytes = new Uint8Array(readFileSync(join(artifactDir(CREATOR_DIR), art.file))); }
    catch { return { ok: false, error: "That artifact's file is missing." }; }
  } else {
    const d = decodeB64("dataB64" in raw ? raw.dataB64 : undefined, VISION_MAX_IMAGE_BYTES);
    if (!d.ok) return { ok: false, error: `The image was refused: ${d.error}.` };
    bytes = d.bytes;
  }
  return checkVisionImage(bytes);
}

type VisionJobReply = { ok: true; data: Record<string, unknown> } | { ok: false; error: string; data?: { cui: CuiVerdict } | { jobId: string } };

/** Poll the box for one vision job. On `done` the result is validated against the input image; an upscale
 *  too big to ride inline is downloaded into the Creator library (kind image) and returned as that artifact. */
async function visionJobView(jobId: string): Promise<VisionJobReply> {
  const row: VisionRemoteRow | null = visionRemoteRow(jobIo.readText(visionRemoteLedger()), jobId);
  if (!row) return { ok: false, error: "That is not a vision job this LUCID started." };
  const job = listJobs(jobIo, CREATOR_DIR).find((j) => j.id === jobId);
  if (job && (job.state === "failed" || job.state === "cancelled" || job.state === "refused")) {
    return { ok: true, data: { jobId, state: job.state === "failed" ? "error" : "cancelled", progress: 1, message: job.error, ...(job.error ? { error: job.error } : {}) } };
  }
  const ep = creatorEndpointFor("dgx-vision", row.endpointId);
  if (!ep?.baseUrl) return { ok: false, error: `The vision endpoint ${row.endpointId} is no longer declared or enabled.`, data: { jobId } };
  const verdict = creatorGate("dgx-vision", ep);
  if (!verdict.allowed) return cuiRefusal(verdict);
  const client = new DgxVisionClient({ baseUrl: ep.baseUrl });
  const st = await client.job(row.remoteJobId);
  if (!st.ok) return { ok: false, error: st.error, data: { jobId } };
  const s = st.data;
  if (s.state === "error" || s.state === "cancelled") {
    const err = s.error || s.message || `the vision ${row.op} ${s.state === "error" ? "failed" : "was canceled"}`;
    finishJob(jobIo, CREATOR_DIR, jobId, s.state === "error" ? "failed" : "cancelled", err);
    return { ok: true, data: { jobId, state: s.state, progress: s.progress, message: s.message, error: err } };
  }
  if (s.state !== "done") return { ok: true, data: { jobId, state: s.state, progress: s.progress, message: s.message } };
  const parsed = parseVisionResult(row.op, s.result, { width: row.width, height: row.height }, row.scale);
  if (!parsed.ok) {
    finishJob(jobIo, CREATOR_DIR, jobId, "failed", parsed.error);
    return { ok: true, data: { jobId, state: "error", progress: 1, message: parsed.error, error: parsed.error } };
  }
  let result: Record<string, unknown> = parsed.data;
  const remoteArtifact = typeof result.artifactId === "string" ? result.artifactId : "";
  if (row.op === "upscale" && remoteArtifact) {
    const ow = row.width * row.scale;
    const oh = row.height * row.scale;
    const known = row.artifactId ? creatorArtifacts().find((a) => a.id === row.artifactId) : undefined;
    if (known) result = { width: ow, height: oh, artifact: known };
    else {
      if (visionFinalizing.has(jobId)) return { ok: true, data: { jobId, state: "running", progress: 1, message: "Downloading the upscaled image into the Creator library." } };
      visionFinalizing.add(jobId);
      try {
        const dl = await client.artifact(remoteArtifact, ow, oh);
        if (!dl.ok) {
          finishJob(jobIo, CREATOR_DIR, jobId, "failed", dl.error);
          return { ok: true, data: { jobId, state: "error", progress: 1, message: dl.error, error: dl.error } };
        }
        const stored = storeArtifact(artifactIo, CREATOR_DIR, { kind: "image", bytes: dl.data.bytes, mime: "image/png", width: ow, height: oh, source: "dgx-vision", prompt: `Upscale ${row.scale}x`, model: "upscale" });
        if (!stored.ok || !stored.artifact) {
          const err = stored.error ?? "The upscaled image could not be stored.";
          finishJob(jobIo, CREATOR_DIR, jobId, "failed", err);
          return { ok: true, data: { jobId, state: "error", progress: 1, message: err, error: err } };
        }
        recordJobArtifact(jobIo, CREATOR_DIR, jobId, stored.artifact.id);
        jobIo.appendLine(visionRemoteLedger(), JSON.stringify({ ...row, artifactId: stored.artifact.id }));
        result = { width: ow, height: oh, artifact: stored.artifact };
      } finally { visionFinalizing.delete(jobId); }
    }
  }
  finishJob(jobIo, CREATOR_DIR, jobId, "done", "");
  return { ok: true, data: { jobId, state: "done", progress: 1, message: s.message, result } };
}

/** HyperFrames and OpenFilm run as a fixed argument vector with an explicit env (never the engine's). No shell. */
const creatorChildSpawn: CreatorChildSpawn = async (argv, opts) => {
  // runProgram resolves argv[0] to an absolute path (P-SEC.SPAWNPATH1, ADR-0833).
  const withFlags = /^bun(\.exe)?$/i.test(basename(argv[0]!)) ? [argv[0]!, ...bunFlags(), ...argv.slice(1)] : argv;
  const { code, stdout, stderr } = await runProgram(withFlags, opts);
  return { code, stdout: stdout.slice(-20_000), stderr: stderr.slice(-20_000) };
};

// CREATOR-OPENFILM (ADR-0457): the look verdicts this engine produced, keyed by job id. Bounded; the oldest goes
// first. Job state, error, and artifacts are the ledger's; only the parsed verdict lives here.
const OPENFILM_VERDICTS_MAX = 64;
const openfilmVerdicts = new Map<string, OpenfilmLookVerdict>();
function rememberOpenfilmVerdict(jobId: string, verdict: OpenfilmLookVerdict): void {
  openfilmVerdicts.delete(jobId);
  openfilmVerdicts.set(jobId, verdict);
  while (openfilmVerdicts.size > OPENFILM_VERDICTS_MAX) {
    const oldest = openfilmVerdicts.keys().next().value;
    if (oldest === undefined) break;
    openfilmVerdicts.delete(oldest);
  }
}

/** The OpenFilm runners' real I/O: node:fs, the shared child spawn, and the Creator job + artifact ledgers. */
function openfilmDeps(): OpenfilmDeps {
  return {
    spawn: creatorChildSpawn,
    exists: (path) => existsSync(path),
    readText: (path) => readFileSync(path, "utf8"),
    readBytes: (path) => new Uint8Array(readFileSync(path)),
    fileSize: (path) => statSync(path).size,
    listDir: (dir) => readdirSync(dir, { withFileTypes: true })
      .map((d): OpenfilmDirEntry => ({ name: d.name, kind: d.isDirectory() ? "dir" : d.isFile() ? "file" : "other" })),
    writeText: (path, text) => { mustOwn("creator"); writeFileSync(path, text); },
    ensureDir: (dir) => { mustOwn("creator"); mkdirSync(dir, { recursive: true }); },
    jobIo, artifactIo, env: process.env, now: () => Date.now(),
  };
}

// ---- CREATOR-1: jobs ----

const jobIo: JobIo = {
  ensureDir: (dir) => { try { mustOwn("creator"); mkdirSync(dir, { recursive: true }); } catch { /* best-effort */ } },
  readText: (path) => { try { return readFileSync(path, "utf8"); } catch { return ""; } },
  appendLine: (path, line) => { mustOwn("creator"); mkdirSync(dirname(path), { recursive: true }); appendFileSync(path, line + "\n", { mode: 0o600 }); },
  now: () => Date.now(),
  id: () => `job_${Date.now().toString(36)}_${randomBytes(3).toString("hex")}`,
};

const creatorJobsData = () => { const jobs = listJobs(jobIo, CREATOR_DIR); return { jobs, stats: jobStats(jobs) }; };

/** CREATOR-3: MEASURE ONLY, write no job. The pipeline routes own their own job row (they attach artifacts
 *  to it), so they take the governor's snapshot and record the job themselves. One measurement path, two
 *  callers: `admitCreatorJob` below is this plus a job. */
async function creatorAdmissionSnapshot(label: string, need: { gpu?: boolean; vramMB?: number } = {}): Promise<JobAdmissionSnapshot> {
  const res = await creatorResources(false);
  const local = res.targets.find((t) => t.kind === "local");
  const verdict = creatorAdmission(res.history, { label, ...need }, local?.gpu ?? { available: false, source: "none", devices: [], note: "" });
  return {
    ok: verdict.ok, cpuPct: verdict.cpuPct, memPct: verdict.memPct, gpuPct: verdict.gpuPct, vramPct: verdict.vramPct,
    gpuEvidenceMissing: verdict.gpuEvidenceMissing, reason: verdict.reason,
  };
}

/** CREATOR-3: the fail-closed seam the render pipeline scans artifact metadata through. Same sidecar, same
 *  law as every other import path: a dead or slow scanner returns a BLOCKING decision, never a pass. */
const creatorScan = (text: string): Promise<ScanVerdict> => scanAndDecide(agentScanner(), text);

/** CREATOR-3: Blender runs as a fixed argument VECTOR through `Bun.spawn` (owned_program.ts). There is no shell here, and that
 *  is load-bearing rather than incidental: `ARGV_UNSAFE_CHARS` in blender_cli.ts only refuses what cannot
 *  ride an argv slot (NUL, newlines, control characters) precisely because nothing re-parses these strings.
 *  Reintroduce a shell and that guard becomes too weak; creator_blender.test.ts fails if anyone tries. */
const blenderSpawn: SpawnLike = runProgram;

/** Ask the governor, then record the answer as a job. A refusal becomes a `refused` job carrying the measured
 *  reason, so the user sees WHY nothing happened instead of a silent no-op. */
async function admitCreatorJob(kind: CreatorJobKind, label: string, provider: string, need: { gpu?: boolean; vramMB?: number } = {}):
  Promise<{ ok: boolean; jobId: string; reason: string }> {
  const snapshot = await creatorAdmissionSnapshot(label, need);
  const job = createJob(jobIo, CREATOR_DIR, { kind, label, provider, admission: snapshot });
  if (!snapshot.ok) return { ok: false, jobId: job.id, reason: snapshot.reason };
  startJob(jobIo, CREATOR_DIR, job.id, snapshot);
  return { ok: true, jobId: job.id, reason: "" };
}

// The pressure window lives in memory: it is presentation + admission evidence, never an audit log.
let creatorHistory: CreatorSample[] = [];
let creatorResCache: { at: number; data: CreatorResourcesData } | null = null;
let creatorProcsCache: { at: number; procs: ProcGroup[] } | null = null;

function errorTarget(t: { id: string; label: string }, at: number, reason: string): TargetTelemetry {
  return {
    id: t.id, label: t.label, kind: "remote", sampledAt: at, ageMs: 0, freshness: "blind",
    cpu: null, mem: null, gpu: { available: false, source: "none", devices: [], note: reason }, procs: [], error: reason,
  };
}

/** Read one remote target. A token rides an Authorization HEADER (never the URL) and never reaches an
 *  error string. Any failure is an honest blind target, not a fabricated reading. */
async function remoteTargetTelemetry(t: CreatorRemoteTargetDef): Promise<TargetTelemetry> {
  const at = Date.now();
  const headers: Record<string, string> = { accept: t.kind === "dcgm-exporter" ? "text/plain" : "application/json" };
  const token = t.vaultRef ? (process.env[`LUCID_CREATOR_TARGET_${t.vaultRef.toUpperCase().replace(/[^A-Z0-9_]/g, "_")}`] ?? "").trim() : "";
  if (token) headers.authorization = `Bearer ${token}`;
  try {
    const res = await fetch(t.url, { headers, signal: AbortSignal.timeout(2500) });
    if (!res.ok) return errorTarget(t, at, `that host answered ${res.status}`);
    if (t.kind === "dcgm-exporter") {
      const gpu = gpuFromDcgm(await res.text());
      return { id: t.id, label: t.label, kind: "remote", sampledAt: at, ageMs: 0, freshness: "fresh", cpu: null, mem: null, gpu, procs: [], error: "" };
    }
    return telemetryFromAgentJson(await res.json(), t, at);
  } catch {
    return errorTarget(t, at, "no answer from that host");
  }
}

async function creatorResources(fresh: boolean): Promise<CreatorResourcesData> {
  const now = Date.now();
  if (!fresh && creatorResCache && now - creatorResCache.at < 3000) return agedResources(creatorResCache.data, now);
  const { cpu, mem } = await sampleCreatorCpu(PROFILE_IO);
  const gpu = sampleLocalGpu(gpuExec);
  // The process list spawns a command, so it moves on a slower clock than the cheap CPU/GPU sample.
  if (fresh || !creatorProcsCache || now - creatorProcsCache.at > 15_000) creatorProcsCache = { at: now, procs: topProcesses() };
  const local: TargetTelemetry = {
    id: "local", label: "This machine", kind: "local", sampledAt: now, ageMs: 0, freshness: "fresh",
    cpu, mem, gpu, procs: creatorProcsCache.procs, error: "",
  };
  const remotes = await Promise.all(listCreatorTargets().filter((t) => t.enabled).map(remoteTargetTelemetry));
  creatorHistory = pushCreatorSample(creatorHistory, sampleOf(local));
  const data: CreatorResourcesData = {
    targets: [local, ...remotes],
    history: creatorHistory,
    admission: creatorAdmission(creatorHistory, { label: "a Creator job" }, gpu),
    policy: { pressurePct: CREATOR_PRESSURE_PCT, warmPct: CREATOR_WARM_PCT, sustainMs: CREATOR_SUSTAIN_MS },
  };
  creatorResCache = { at: now, data };
  return data;
}

// ---- CREATOR-IMG (ADR-0291): generation + artifact plumbing ----

const artifactIo: ArtifactIo = {
  ensureDir: (dir) => { try { mustOwn("creator"); mkdirSync(dir, { recursive: true }); } catch { /* best-effort */ } },
  writeBytes: (path, bytes) => { mustOwn("creator"); mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, bytes, { mode: 0o600 }); },
  writeText: (path, text) => { mustOwn("creator"); mkdirSync(dirname(path), { recursive: true }); writeFileSync(path, text, { mode: 0o600 }); },
  appendLine: (path, line) => { mustOwn("creator"); mkdirSync(dirname(path), { recursive: true }); appendFileSync(path, line + "\n", { mode: 0o600 }); },
  readText: (path) => { try { return readFileSync(path, "utf8"); } catch { return ""; } },
  now: () => Date.now(),
  id: () => `art_${Date.now().toString(36)}_${randomBytes(4).toString("hex")}`,
};

const creatorArtifacts = (): CreatorArtifact[] => foldArtifacts(artifactIo.readText(artifactLedger(CREATOR_DIR)));

// CREATOR-2 (ADR-0286): the editor renders a timeline in MEMORY and then hands it to the library's own
// addTrack, which imports from a path - so it needs the one capability LibraryIo lacks. Same byte writer
// the artifact store uses; nothing else about the library's IO changes.
const editorIo: EditorIo = { ...libraryIo, writeBytes: artifactIo.writeBytes };

/** The enabled ComfyUI declaration, or null. Its `workflow` field is the user's own exported graph. */
function comfyEndpoint(): CreatorEndpointDef | null {
  return listCreatorEndpoints().find((e) => e.enabled && e.providerId === "comfyui" && !!e.baseUrl) ?? null;
}
/** The credential for one Creator endpoint, by NAME: a declaration stores a vault REF, and the value only
 *  ever arrives through the environment the vault populated. Never inlined, never logged, never in a URL. */
function creatorEndpointToken(ep: CreatorEndpointDef): string {
  const envName = ep.vaultRef ? `LUCID_CREATOR_TARGET_${ep.vaultRef.toUpperCase().replace(/[^A-Z0-9_]/g, "_")}` : "";
  return (envName ? process.env[envName] : "") || process.env.LUCID_COMFY_TOKEN || "";
}

function comfyClient(ep: CreatorEndpointDef): ComfyClient {
  return new ComfyClient({ baseUrl: ep.baseUrl!, token: creatorEndpointToken(ep), timeoutMs: 20_000 });
}

interface GenerateReply { ok: boolean; error?: string; data?: { artifacts: CreatorArtifact[]; produced: CreatorArtifact[] } }

/** Generate through the user's OWN workflow template: upload mixed inputs, substitute, submit, wait, import.
 *  Refuses with the precise missing piece rather than guessing a graph. */
async function generateCreatorImage(b: Record<string, unknown>): Promise<GenerateReply> {
  const ep = comfyEndpoint();
  if (!ep) return { ok: false, error: "No ComfyUI endpoint is configured. Add one in Creator Studio first." };
  const templateRaw = typeof b.workflow === "string" && b.workflow.trim() ? b.workflow : ep.workflow;
  if (!templateRaw || !templateRaw.trim()) {
    return { ok: false, error: "No workflow template is saved for this endpoint. Export your graph from ComfyUI with Save (API Format) and paste it into the endpoint, using {{prompt}}, {{model}}, {{seed}} and {{image:role}} where LUCID should fill values in." };
  }
  let template: unknown;
  try { template = JSON.parse(templateRaw); }
  catch { return { ok: false, error: "That workflow template is not valid JSON." }; }
  const client = comfyClient(ep);
  const prompt = typeof b.prompt === "string" ? b.prompt.slice(0, 4000) : "";
  const model = typeof b.model === "string" ? b.model : "";
  // Mixed inputs: each carries a ROLE, so the template binds them by name rather than by position.
  const inputs: CompositionInput[] = [];
  const rawInputs = Array.isArray(b.inputs) ? b.inputs.slice(0, 6) : [];
  for (const [i, item] of rawInputs.entries()) {
    if (!item || typeof item !== "object") continue;
    const rec: Record<string, unknown> = item;
    const role = typeof rec.role === "string" && rec.role.trim() ? rec.role.trim().slice(0, 40) : `input${i + 1}`;
    const decoded = decodePngDataUrl(rec.dataUrl);
    if (!decoded.ok) return { ok: false, error: `Input "${role}": ${decoded.error}` };
    const up = await client.uploadImage(`lucid-${role.replace(/[^a-zA-Z0-9_-]/g, "-")}-${Date.now()}.png`, decoded.bytes, decoded.mime);
    if (!up.ok || !up.filename) return { ok: false, error: `Input "${role}" could not be uploaded: ${up.error ?? "unknown reason"}.` };
    inputs.push({ role, filename: up.filename });
  }
  const applied = applyWorkflowTemplate(template, {
    prompt,
    negative: typeof b.negative === "string" ? b.negative.slice(0, 2000) : "",
    model,
    seed: typeof b.seed === "number" ? b.seed : Math.floor(Math.random() * 2 ** 31),
    width: typeof b.width === "number" ? b.width : undefined,
    height: typeof b.height === "number" ? b.height : undefined,
    inputs,
  });
  if (applied.unresolved.length) {
    return { ok: false, error: `The workflow still needs: ${applied.unresolved.join(", ")}. Fill those fields (or remove the placeholders) before generating.` };
  }
  const sub = await client.submit(applied.workflow);
  if (!sub.ok || !sub.promptId) return { ok: false, error: `ComfyUI did not accept the workflow: ${sub.error ?? "unknown reason"}.` };
  const done = await client.waitForImages(sub.promptId, { pollMs: 1200, maxWaitMs: 240_000 });
  if (!done.ok || !done.refs) return { ok: false, error: done.error };
  const produced: CreatorArtifact[] = [];
  for (const ref of done.refs.slice(0, 8)) {
    const img = await client.fetchImage(ref);
    if (!img.ok || !img.bytes) continue;
    const stored = storeArtifact(artifactIo, CREATOR_DIR, {
      kind: "image", bytes: img.bytes, mime: img.mime ?? "image/png",
      width: typeof b.width === "number" ? b.width : 0, height: typeof b.height === "number" ? b.height : 0,
      source: `comfyui ${client.baseUrl}`, prompt, model,
    });
    if (stored.ok && stored.artifact) produced.push(stored.artifact);
  }
  if (!produced.length) return { ok: false, error: "That render finished but no image could be read back from the server." };
  return { ok: true, data: { produced, artifacts: creatorArtifacts() } };
}

/** Re-age a memoized payload so a cached reading can never present itself as brand new. */
function agedResources(data: CreatorResourcesData, now: number): CreatorResourcesData {
  return {
    ...data,
    targets: data.targets.map((t) => ({ ...t, ageMs: Math.max(0, now - t.sampledAt), freshness: t.error ? "blind" : freshnessOf(t.sampledAt, now) })),
  };
}

// The omp binary, resolved ONCE per engine process and PROVEN to run.
//
// v2.0.0 regression this fixes: this resolver accepted `LUCID_OMP_BIN` on existence alone. In a packaged
// Windows install that path lives under C:\Program Files, whose ACLs made Bun's read of the shim's target
// fail, so "Connect via OAuth" died with `EPERM reading ...pi-coding-agent\dist\cli.js` instead of
// returning a sign-in URL. Existence was never the question. resolveOmpBin probes each candidate by
// actually running it (`--version`) and falls through to one that works.
//
// Cached because the probe spawns: the broker, logout, and every later call reuse one answer.
// P-OMP-BOOT.1 (ADR-0357): set once by ompBin() when NOTHING runs. Read by the request catch so the
// hundredth identical failure costs one line, not one stack trace.
let ompUnrunnable: string | null = null;
let ompFailures = 0; // requests already refused for that one reason, so the log stops repeating itself
let ompBinCache: string | null = null;
function ompBin(): string {
  if (ompBinCache) return ompBinCache;
  startFolder(); // throws its own reason (ADR-0858); inside the probe it would read as "no omp"
  const probe = (candidate: string): boolean | "timeout" => {
    try {
      // A real capability probe. `--version` touches no auth, no network and no session state, so it is
      // safe to run at resolve time. P-OMP-BOOT.2 (ADR-0358): the budget is now OMP_PROBE_TIMEOUT_MS and
      // a timeout is reported as its own verdict, because 6 s condemned a perfectly good bundled omp on
      // a cold, antivirus-scanned launch (10 of 21 boots in the reported reproduction).
      return bunProbeVerdict(Bun.spawnSync([candidate, "--version"], { ...lucidStart(), stdout: "ignore", stderr: "ignore", timeout: OMP_PROBE_TIMEOUT_MS }));
    } catch { return false; } // EPERM / ENOENT / EACCES all mean "cannot run this one"
  };
  const r = resolveOmpBin(
    { envBin: process.env.LUCID_OMP_BIN, home: homedir(), exeSuffix: process.platform === "win32" ? ".exe" : "", join },
    probe,
  );
  if (r.indeterminate) {
    // NOT fatal, and deliberately does NOT set ompUnrunnable: a slow probe is no evidence that the
    // binary is missing, and the old code's fall-through to a bare `omp` is what turned a slow laptop
    // into ten days of dead turns. Use the candidate and say why once.
    console.error(`[omp] probe timed out; using ${r.bin} anyway (slow cold start, not a missing binary): ${r.timedOut.join(", ")}`);
  } else if (!r.proven) {
    // Name every path we tried. This is the line that turns "OAuth just fails" into a diagnosable report,
    // which is exactly what the field report for this bug lacked.
    // P-OMP-BOOT.1 (ADR-0357): and record it, so the per-request catch can report THIS instead of
    // reprinting a ten-line spawn stack on every /api/commands and /api/modes poll forever.
    ompUnrunnable = ompUnavailableReport(r).detail;
    console.error(`[omp] no runnable omp found; tried: ${r.rejected.join(", ")}`);
  } else if (r.rejected.length) {
    console.error(`[omp] using ${r.bin} (skipped unrunnable: ${r.rejected.join(", ")})`);
  }
  ompBinCache = r.bin;
  return r.bin;
}

// P-WINBOOT.2 (ADR-0260): the engine's on-disk base. In the `bun build --compile` engine binary,
// import.meta.dir is a VIRTUAL bunfs path, so engineDesktopDir derives the real <repo>/desktop from
// process.execPath (the on-disk binary at <repo>/bin/lucid-engine); a dev run uses import.meta.dir as-is.
const DESKTOP_DIR = engineDesktopDir(import.meta.dir, process.execPath, existsSync);
const REPO_DIR = join(DESKTOP_DIR, "..");
// P-UPDATE.2 (ADR-0742): move a pre-update install-folder gate DB into the data root once, here, before any
// omp child exists, so no gate child races the move and the Memory panel sees the history at once.
migrateLegacyObsDb(process.env, REPO_DIR);
// ADR-0541: the offered add-ons, <resources>/addons in a packaged app and desktop/addons in a dev run.
const ADDONS_DIR = addonsDir(process.env.LUCID_RESOURCES || DESKTOP_DIR);
const ROOT = join(DESKTOP_DIR, "renderer");
// CREATOR-0 (ADR-0279): the engine serves on its FLAVOR's native port (Agent 5319, Creator 5320) unless
// PORT overrides it, so both products can run side by side with no launcher gymnastics.
const BUILD = flavorInfo(resolveBuildFlavor(process.env));
// Behind a public port this is the engine's own one, and the addresses the engine hands out name the public one.
const PORT = OWN_PORT ?? Number(process.env.PORT ?? BUILD.defaultPort);
// CREATOR-0: the Creator data root (library ledger, artifacts). Falls back beside the settings file so a
// browser-only dev run still works without Electron having threaded LUCID_CREATOR_DIR.
const CREATOR_DIR = process.env.LUCID_CREATOR_DIR || join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "creator");
/** The providers whose jobs run as a program of this engine, on this machine. */
const LOCAL_RENDERERS = ["hyperframes", "openfilm", "blender"];
if (sharesGroups() && owns("creator")) { // only then is no other engine's program at work
  try { closeLeftJobs(jobIo, CREATOR_DIR, LOCAL_RENDERERS); } catch (e) { console.error("[creator] the jobs of the last engine could not be closed:", e); }
}
const SIGN_OUT_FAILED = "Could not sign out: the credential store did not take the change. Close other programs that use it and try again.";
// ADR-0024: per-launch capability token. Minted once per server process, injected into the served
// HTML (only a same-origin document can read it), and required on every sensitive /api call. A new
// random value each launch means a token never outlives the process that issued it.
// P-BROWSER.1 (wave 2): when the Electron main spawned us it minted the token itself and passed it
// down as LUCID_MAIN_TOKEN - adopting it means main's agent-browser poll loop can authenticate its
// /api/browser/commands + /api/browser/result calls with the standard x-lucid-token header (there is
// no other channel from this child back up to its parent). Still one random value per launch; a
// standalone `bun run desktop/dev.ts` has no main and mints its own exactly as before.
const TOKEN = HANDOFF?.mainToken || process.env.LUCID_MAIN_TOKEN || randomBytes(32).toString("hex");
// P-SANDBOX.15 (ADR-0396): whether an Electron main launched us (it delivers TOKEN to its window over IPC,
// so the served HTML must not carry it). Captured, then the variable is REMOVED from process.env so no omp
// child or fleet lane (they inherit process.env) ever holds the UI token.
const HAS_MAIN = !!(HANDOFF || process.env.LUCID_MAIN_TOKEN);
/** ADR-R010: set only by the Rust app, which can show the old window beside its own. */
const frameTickets = process.env.LUCID_COMPANION === "1" ? new FrameTickets() : null;
delete process.env.LUCID_MAIN_TOKEN;
// P-CAPS.1 (ADR-0829): this engine's build capabilities, fixed once at startup (a gate that asks before
// this line reads none). A packaged engine (the compiled binary, LUCID_RESOURCES set, or a desktop folder that
// sits in a packaged app's resources beside app.asar) reads the build's own stamped package.json from the
// resources folder its desktop folder lives in (derived from its executable, never from env) and keeps only
// the names main's LUCID_BUILD_CAPABILITIES handoff also names: env can narrow it, never widen it. A
// standalone dev run may name capabilities in LUCID_BUILD_CAPABILITIES.
{
  const resources = join(DESKTOP_DIR, "..", "..");
  const packaged = !!process.env.LUCID_RESOURCES || DESKTOP_DIR !== import.meta.dir || existsSync(join(resources, "app.asar"));
  const readRange: ReadRange = (path, offset, length) => {
    let fd: number | null = null;
    try {
      fd = openSync(path, "r");
      const n = Math.max(0, Math.min(length, fstatSync(fd).size - offset));
      const buf = Buffer.alloc(n);
      return buf.subarray(0, readSync(fd, buf, 0, n, offset));
    } catch { return null; } finally { if (fd !== null) { try { closeSync(fd); } catch { /* already closed */ } } }
  };
  fixBuildCapabilities(resolveEngineBuildCapabilities(process.env, { packaged, stamped: packaged ? stampedPackageJson(resources, readRange) : null }));
}
// P-BROWSER.4 (ADR-0415): before any omp child spawns, own a HIDDEN console window so those children can
// attach to it (acp.ts spawns them with windowsHide only when there is none). omp decides from its own
// console whether ITS children (the shared headed Chromium, the Python kernel, hub daemons) are spawned
// with SW_HIDE; without this the agent's visible browser came up as a white, unclosable rectangle.
{
  const con = ensureHiddenConsole();
  setDefaultWindowsHide(ompWindowsHide); // omp children attach to the (hidden) console from here on
  if (con.allocated) console.error(`[console] hidden console window allocated for the agent's children${con.hidden ? "" : " (WARNING: it could not be hidden)"}`);
  else if (process.platform === "win32" && !con.window) console.error(`[console] no console window for the agent's children (${con.reason ?? "unknown"}): windows the agent opens may stay hidden`);
}
// P-BROWSER.5 (ADR-0456): omp 18.8 spawns its broker detached and console-less, so the console above no longer
// reaches the shared headed Chromium: it is born hidden again (a white, frameless rectangle). Show it.
new HeadedBrowserRevealer().start();
// P-SANDBOX.15 (ADR-0396): the omp children's OWN token. Every LUCID_*_URL handed to a child carries this,
// never TOKEN, and the engine accepts it only on AGENT_ROUTES (below), so the agent cannot reach human-only
// routes such as /api/security/approve or the sandbox switch.
const AGENT_TOKEN = randomBytes(32).toString("hex");
// P-USAGE.1 (ADR-0790): the latest rate-limit reading per provider and auth kind, fed by usage_capture_extension.
const usageMeter = new UsageMeterStore();
// Routes the OMP CHILD (or the Electron main) calls directly. They cannot set an `x-lucid-token` header,
// so each inherits a ready URL with `?t=<TOKEN>` and these paths additionally accept the query token.
// Everything else stays header-only. Hoisted to module scope (was a 17-clause `||` chain rebuilt on every
// request) so adding a self-report route is a one-line edit and costs no per-request allocation.
const QUERY_TOKEN_ROUTES: ReadonlySet<string> = new Set([
  "/api/chat/media",          // Local player src, UI token only, like /api/preview/serve.
  "/api/preview/serve", "/api/preview/shot", "/api/preview/open", "/api/preview/inspect", "/api/preview/act",
  "/api/kb/retrieve",        // ADR-0220: the knowledge_search tool grounds on the local compiled KB
  "/api/fleet/status",       // P-FLEET.L1: the master's fleet_status tool
  "/api/sandbox/grant",      // P-SANDBOX.8: the omp child's sandbox_grant_dir tool POSTs the approved grant claim
  "/api/git/exec",           // P-SANDBOX.17 (ADR-0399): the contained agent's git shim asks the host to run git
  "/api/interject/pending",  // P-INTERJECT.1: the child drains operator notes addressed to it
  "/api/checkout/peers", "/api/checkout/gate", "/api/checkin", "/api/checkin/reply", // P-OWN.1: checkin_* tools + the commit gate
  "/api/checkout/write",     // P-WAIT.1: the checkout gate hook claims a write's file (waits only on the same file)
  "/api/tool/meta",          // P-EVAL.4 (ADR-0318): the tool_meta extension reports real tool names
  "/api/agent/beat",         // P-HEALTH.3: the stream_beat extension says a tool call is still being written
  "/api/agent/web-read",     // P-EGRESS.3 (ADR-0864): the security gate asks before a tool opens a web address
  "/api/agent/open-work",    // docs/parity/lean-start.md: the open_work extension says what omp still has open
  "/api/agent/tool-approval", // P-AUTO.FULL2 (ADR-0865): the security gate asks for a sub-agent's command
  "/api/usage/limits/report", // P-USAGE.1 (ADR-0790): the usage_capture extension forwards rate-limit headers
  "/api/judgment/trace",     // P-JEV.2 (ADR-0377): the judgment extension reports each typed judgment
  "/api/kg/recall", "/api/kg/retain", // P-KG.3: the memory_recall / memory_retain tools
  // Design suite: design_read / design_apply / design_request. The agent reads a manifest REBUILT from the
  // validated document and queues ops; it can never push state, ack batches, or export (UI token only).
  "/api/creator/design/manifest", "/api/creator/design/ops", "/api/creator/design/ops/result",
  // CREATOR-DRIFT: the drift_status / drift_read / drift_apply / drift_export tools (harness/omp/drift_extension.ts).
  "/api/creator/drift/status", "/api/creator/drift/call", "/api/creator/drift/library",
  // CREATOR-OPENFILM (ADR-0457): the openfilm_look / openfilm_render / openfilm_job tools. Each route still runs
  // the Creator build check, the CUI gate, the project scan, and the governor exactly as the UI's call does.
  "/api/creator/openfilm/look", "/api/creator/openfilm/render", "/api/creator/openfilm/job",
  "/api/browser/open", "/api/browser/capture", "/api/browser/scroll", "/api/browser/close",
  "/api/browser/shot", "/api/browser/click", "/api/browser/type", "/api/browser/drag", "/api/browser/keys",
  "/api/browser/snapshot", "/api/browser/act", // P-JEV.4 (ADR-0379): the browser_run policy loop
  "/api/worlds/export",      // ADR-0648: the drawer's Export is a plain download link, which cannot set a header
  "/api/viz/artifact/frame", // ADR-0653: the artifact popup's iframe src (an iframe GET cannot set a header)
  "/api/kgw/asset",          // KG5/KG7: a world image or song as an <img>/<audio> src (cannot set a header)
]);
// P-SANDBOX.15 (ADR-0396): the routes the AGENT token opens - every child-called route above. /api/preview/serve,
// /api/worlds/export, /api/viz/artifact/frame and /api/kgw/asset are left out: the renderer loads them with the UI
// token, and no child calls them.
const AGENT_ROUTES: ReadonlySet<string> = new Set([...QUERY_TOKEN_ROUTES].filter((r) => r !== "/api/chat/media" && r !== "/api/preview/serve" && r !== "/api/worlds/export" && r !== "/api/viz/artifact/frame" && r !== "/api/kgw/asset"));
// LH-03 (ADR-0544 as amended): the routes a held lane's channel opens. lane_channel.ts CHANNEL_ROUTES lists them with
// the speaker each one names; only agent routes count, so the channel never reaches a route the agent token cannot.
const CHANNEL_AUTH_ROUTES: ReadonlySet<string> = new Set(Object.keys(CHANNEL_ROUTES).filter((r) => AGENT_ROUTES.has(r)));
// P-FLEET.L1/L2/L4/L5: the local lane manager - N gated headless LUCID agents on this machine under the
// sustained-pressure guard. Lanes default to the MASTER session's current model unless the user picks
// another. Every spawned/recovered session is NAMED in the durable lane-session ledger (P-FLEET.L5), so
// the timeline can label its on-disk history and a stopped lane stays reviewable across engine restarts.
// P-INTERJECT.1: each lane's spawn env overlay stamps LUCID_INTERJECT_TARGET=<laneId> so the lane's
// interject_extension drains only the notes addressed to it (the master child gets target "master").
// P-OWN.1: who is writing where. Sessions = the main composer plus every live spoke; dirty files come
// from git itself (the user's git, or the sandbox's MinGit when that is what is on this host).
const checkouts: CheckoutRegistry = new CheckoutRegistry({
  sessions: (): CheckoutSession[] => [
    { id: "master", name: "main composer", cwd: currentWorkspace(), task: backend.currentTask(), running: backend.midTurn().busy },
    ...(rustLanes ?? fleet).sessionsView(),
  ],
  gitStatus: async (root) => gitDirtyPaths(root), // async: no git installed (gitExe throws in hostGit) reads as a rejection
});
backend.onAuthoredPath = (path) => checkouts.recordWrite({ id: "master", name: "main composer" }, path, currentWorkspace());
// P-WAIT.1: a write claim counts only while its holder's turn runs (the backstop behind endTurn).
if (!owns("chat")) backend.elsewhere = new OutsideChat((now, before) => {
  if (now.sessionId !== before.sessionId) publishOwnSessions();
  if (now.sessionId !== before.sessionId || now.model !== before.model) void backend.listsThere(); // for what is chosen from them here
  const goal = backend.goalThere(undefined);
  if (goal && now.guestGoal === goal.id) backend.guestSpoke();
  if (!runningShare().active) return;
  if (now.model !== before.model) runningShare().refreshOptions(); // P-COLLAB.14
  // As at /api/chat: a turn that began while the session is shared goes to the guests, a goal's does not.
  if (now.startedAt !== null && now.startedAt !== before.startedAt && !goal) void shareTurnThere();
}, undefined, () => ({ url: `http://127.0.0.1:${ENGINE_PORT}`, token: TOKEN }));
/** Shows the guests the turn the Rust chat runs. */
async function shareTurnThere(): Promise<void> {
  type Shared = Parameters<typeof collabManager.tapEvent>[0];
  const tap = (event: unknown): void => { try { runningShare().tapEvent(event as Shared); } catch { /* non-fatal */ } };
  try {
    await backend.elsewhere?.watch((event) => {
      tap(event);
      // What the turn said before this engine saw it.
      if (event.type === "turn-snapshot" && "snapshot" in event) { const { text } = event.snapshot as { text: string }; if (text) tap({ type: "token", text }); }
    });
  } catch (e) { console.error(`[collab] the guests lost sight of a turn: ${e instanceof Error ? e.message : String(e)}`); }
}
backend.writeClaims.isRunning = (id) => id === "master" ? backend.midTurn().busy : (rustLanes ?? fleet).sessionsView().some((s) => s.id === id && s.running);
backend.checkoutBriefing = () => checkouts.briefingFor("master", currentWorkspace());
// P-PROGRESS.1: the estimate's history starts from the latency ledger's tail (every past chat turn's
// length, per model), then grows live from master and lane turns alike. Fail-quiet: an unreadable ledger
// means the estimate starts empty, which shows nothing rather than a wrong number.
try {
  if (existsSync(LATENCY_LOG_PATH)) backend.durations.seedFromLatencyLines(readFileSync(LATENCY_LOG_PATH, "utf8").split("\n").slice(-200));
} catch { /* no history yet */ }
backend.carriedNotes = () => { // ADR-0414: same carry as the lanes
  if (guestNoteWaits("master")) backend.guestSpoke(); // the turn a guest wrote it in may be over (ADR-0865)
  return carryPendingNotes("master");
};
// P-HOLDER.1 (ADR-0534): lanes run under lucid-holder when it is built or shipped, so a restart, an update or a
// closed window leaves their agents running. LUCID_LANE_HOLDERS=0 turns it off (lanes are this engine's children).
// An engine the lucid CLI started for itself has none either: the held lanes of the data folder, and the endpoint
// file they find their engine by, stay with the engine that runs them (ADR-R014). The engine of `lucid job wake` has
// them unless the wake turns them off, or another engine runs the held lanes: that file names one (a desktop app on
// another port), or one lists the session of a held lane (an engine that writes no such file).
// An engine the lucid CLI started for itself (LUCID_CLI_SPAWNED=1) lives while its clients do: it stops when the last
// one leaves (detach, or its process is gone, a killed launcher included) unless a desktop window is attached, and
// stops if none attaches within CLI_FIRST_ATTACH_MS. Another session attached to it keeps it running. An engine with a GUI
// main ignores the variable: the window owns that engine. Once stopping, the attach route answers 503.
// ADR-R012 point 10: LUCID_TUI_SPAWNED is the variable's earlier name, which the TypeScript launcher still sets.
const CLI_SPAWNED = (process.env.LUCID_CLI_SPAWNED === "1" || process.env.LUCID_TUI_SPAWNED === "1") && !HAS_MAIN;
delete process.env.LUCID_CLI_SPAWNED;
delete process.env.LUCID_TUI_SPAWNED;
const wakeHolderDir = WAKE_SPAWNED && process.env.LUCID_DATA_ROOT ? join(process.env.LUCID_DATA_ROOT, "lane-holders") : null;
const holdersOff = !owns("fleet") ? "the lanes are the Rust engine's" : CLI_SPAWNED ? "the lucid CLI started this engine" : process.env.LUCID_LANE_HOLDERS === "0" ? "LUCID_LANE_HOLDERS=0"
  : wakeHolderDir && (heldSessionIn(wakeHolderDir, otherEnginesSessions()) || await namesAnotherEngine(endpointPath(wakeHolderDir), pidAlive)) ? "another engine runs the held lanes" : null;
const laneHolders = holdersOff ? null : HolderPool.forEngine();
console.log(laneHolders ? `[fleet] lane holders on (${laneHolders.binary})` : `[fleet] lane holders off (${holdersOff ?? "no holder binary or no data folder"}): lanes end with this engine`);
// Holders off: a lane whose agent another engine's holder still runs is left to it, not started or resumed again.
// A lane the Rust engine lists is its own, although this program runs no holder for it.
const heldElsewhere = laneHolders || !process.env.LUCID_DATA_ROOT ? undefined
  : (id: string) => !rustLanes?.laneViews().some((l) => l.id === id) && heldLaneAlive(join(process.env.LUCID_DATA_ROOT!, "lane-holders"), id);
const leftOutMemory = new LeftOutMemory();
const fleet: FleetLaneManager = new FleetLaneManager({
  holders: laneHolders,
  maxLanes: () => managedFleetMaxLanes(), // P-WAKE.1 (ADR-0483 item 6)
  webSearch: laneWebSearch, // P-ASK.2 (ADR-0863)
  argv: fleetLaneArgv, masterModel: () => backend.activeModelName() || chosenModel() || lastChatModel(), recordLaneSession: appendLaneLedger,
  contain: containLaneSpawn, // P-SANDBOX.21 (ADR-0826): lanes run in the main session's sandbox
  masterSessionId: () => backend.currentSessionId(), // P-SWITCH.2 (ADR-0404): one session, one owner
  claims: backend.writeClaims, history: backend.durations, // P-WAIT.1: one set of file claims, P-PROGRESS.1: one estimate history, with the master
  env: (laneId, cwd) => {
    const wsSecrets = workspaceSecretEnv(cwd); // P-VAULT-ENV.1; vaultRedactEnv: the lane's tool results hide them (security review)
    return { ...wsSecrets, ...(process.platform === "win32" ? prependPathOverlay(process.env, gitCmdDir()) : {}), ...interjectChildEnv(laneId), ...vaultRedactEnv(wsSecrets) };
  },
  interject: (laneId, text) => { addInterject(laneId, text); },
  carriedNotes: carryPendingNotes, // ADR-0414: notes no tool step picked up ride the lane's next prompt
  // P-OWN.1: a spoke's authored path lands in the ledger; its prompts open with the checkout briefing.
  onWrite: (lane, path) => checkouts.recordWrite({ id: lane.id, name: lane.name }, path, lane.cwd),
  preface: (lane): Promise<string> => checkouts.briefingFor(lane.id, lane.cwd),
  repo: { observe: observeToolCall, peek: peekRepoContext }, // P-REPO.1 (ADR-0406)
  // P-CTRL-REMOTE.1 (ADR-0531): the off-task check runs as a one-shot completion on the lane's own model (the
  // util connection, never the chat turn). Tighten only: "" (any failure) parses as unknown, which parks.
  offTask: async (lane, action) => parseOffTask(await backend.complete(OFF_TASK_SYSTEM, offTaskPrompt(lane.assignment, action), { model: lane.model, idleMs: 20_000 })),
  // Throws when the line cannot be written; the fleet then refuses the action instead of running it unaudited.
  remoteAudit: (laneId, v) => auditTierVerdict(controllerDeps, laneId, v),
});
/** The group "fleet" is the Rust engine's: it has the lanes and `fleet` stays empty. What this engine still shows,
 *  counts and asks of the lanes goes through here. */
const rustLanes = owns("fleet") ? null : new RustLanes(async (body, waits) => {
  const said = await callRust("/internal/fleet/ask", JSON.stringify(body), waits ? waits.signal : AbortSignal.timeout(30_000));
  if (said.error !== null) throw new Error(said.error);
  return said.data;
}, () => fleetRestored());
/** What a lane of the Rust engine needs of this one, as `fleet`'s own hooks give it. Null: this asks nothing. */
function rustLaneHost({ op, laneId, name, cwd, path, text }: Record<string, unknown>): object | null | Promise<object> {
  if (op === "session") return { id: backend.currentSessionId() };
  if (typeof laneId !== "string" || !laneId) return null;
  if (op === "carried") return { text: carryPendingNotes(laneId) };
  if (op === "interject" && typeof text === "string") { addInterject(laneId, text); return {}; }
  if (typeof name !== "string" || typeof cwd !== "string") return null;
  if (op === "preface") return checkouts.briefingFor(laneId, cwd).then((said) => ({ text: said }));
  if (op === "write" && typeof path === "string") { checkouts.recordWrite({ id: laneId, name }, path, cwd); return {}; }
  return null;
}
// P-TUI.1: an attached lucid CLI is a channel client of fleet.channels (cli-<random>), alive while its pid is.
// Its env is read at attach time, after the LUCID_*_URL vars are set below. The key is never audited.
const CLI_FIRST_ATTACH_MS = 60_000;
let cliStopping = false;
const stopCliSpawned = (why: string): void => {
  if (!CLI_SPAWNED || cliStopping || cliClients.size > 0 || uiAttachedAt(uiSeenAt, Date.now())) return;
  cliStopping = true;
  console.log(`[cli] ${why}; stopping the engine the lucid CLI started`);
  endEngine();
};
/** This engine is done: its lanes are stopped, and the Rust engine in front of it, which would start it again, ends too
 *  and stops its own (lucid-engine `proxy::END_PATH`). Waits so the answer to whoever asked is away first. */
function endEngine(): void {
  setTimeout(async () => {
    try { fleet.stopAll(); } catch { /* exiting anyway */ }
    if (INTERNAL_CALLS) await askRust("/internal/engine/end", "");
    process.exit(0);
  }, 50);
}
const cliClients = new CliClients({
  channels: fleet.channels,
  pidAlive: ownPidAlive,
  startId: processStartIdAsync,
  onEmpty: () => stopCliSpawned("the last lucid CLI left"),
  engineEnv: () => process.env,
  endpointFile: () => (laneHolders && existsSync(laneHolders.endpointFile) ? laneHolders.endpointFile : null),
  capabilities: () => ({ browser: HAS_MAIN, secretIntake: false, creator: BUILD.creatorBuild, codeGraphAgent: !!loadSettings().codeGraphAgent }),
  // A lifecycle record: attach, detach and reaped all describe a client coming or going, none is a refusal.
  audit: (event, clientId, pid) => { emitSecurityEvent({ category: "exec", type: `tui_${event}`, decision: "allow", severity: "info", tool: "tui_attach", reason: `${clientId} pid ${pid}` }); },
  secrets: () => [AGENT_TOKEN, TOKEN],
});
// Every 5 s: a gone pid, or a reused one (start time changed), ends its client. The start time is read here only, by an
// awaited `ps` on macOS, never on a request. A sweep still running skips the next tick.
let cliSweeping = false;
setInterval(() => {
  if (cliSweeping) return;
  cliSweeping = true;
  void cliClients.sweep().finally(() => { cliSweeping = false; });
}, 5_000).unref();
if (CLI_SPAWNED) setTimeout(() => stopCliSpawned("no lucid CLI attached"), CLI_FIRST_ATTACH_MS).unref();
// P-FLEET.L6: NEW lanes inherit the persisted full-auto default. The risk-ack gate lives in the
// /api/fleet/auto route; by the time this flag is true, the user already accepted the warning once.
if (!rustLanes) fleet.setAutoDefault(!!loadSettings().fleetAutoApprove); // the Rust engine reads it when it opens its lanes
backend.restoreFullAuto(loadSettings().mainFullAuto === true && fullAutoAllowed()); // P-AUTO.FULL2 (ADR-0865)
// P-FLEET-BOARDS.1 (ADR-0601): boards live in the engine, in fleet-boards.json under the data root, so every
// window of this engine shows the same boards.
const fleetBoards = openBoards(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"));
// P-AOS.1 (ADR-0452): the AOS-1 orchestrator state. Its heartbeat is this engine's own pulse: an orbit that
// sees it age past 1.5x / 3x the interval is looking at a frozen or dead engine.
const fleetGoal = new FleetGoal({
  lanes: () => fleet.goalLanes(),
  // P-AOS.2 (ADR-0453): a dispatched task turn rides the fleet's own prompt path (gate, approvals, write
  // claims and the card's live stream all apply), and resolves with the turn's text or its error.
  dispatch: async (laneId, text) => {
    const turn = { text: "", error: "" };
    await fleet.prompt(laneId, text, (e) => {
      if (e.type === "token") turn.text += e.text;
      else if (e.type === "error") turn.error = e.message;
    });
    return turn.error ? { ok: false, error: turn.error } : { ok: true, text: turn.text };
  },
});
fleetGoal.start();
// P-SCHED.1 (ADR-0443): scheduled lane jobs. The scheduler sees the fleet only through these six edges:
// the live lane list, "is it busy", the manager's own prompt path, Recover (the orbit's path: name,
// folder, model and the recorded session from the ledger), the per-lane auto-mode switch, and cancel.
function ledgerLookup(target: { laneId?: string; name: string; cwd: string }): LedgerHit | null {
  const rows = readLaneLedger();
  const same = (a: string, b: string) => a.replace(/[\\/]+$/, "").toLowerCase() === b.replace(/[\\/]+$/, "").toLowerCase();
  for (let i = rows.length - 1; i >= 0; i--) {
    const r = rows[i]!;
    if ((target.laneId && r.laneId === target.laneId) || (r.name === target.name && same(r.cwd, target.cwd))) {
      return { laneId: r.laneId, name: r.name, cwd: r.cwd, model: r.model, sessionId: r.sessionId };
    }
  }
  return null;
}
/** LUCID's gated launcher as an argv (bundled bun + harness/launcher/lucid_acp.ts), or null when either is missing.
 *  The one rule the browser relay host and the OS wake task share (lucidLauncherCommand). */
function lucidHostCommand(): string[] | null {
  // LUCID's bun: the runtime the app hands its children, else this engine's own interpreter when it is bun (a dev run).
  const bunBin = process.env.LUCID_BUN_BIN || (/^bun(\.exe)?$/i.test(basename(process.execPath)) ? process.execPath : undefined);
  const launcher = join(REPO_DIR, "harness", "launcher", "lucid_acp.ts"); // ADR-0724: the host runs gated, and so do its sessions
  return lucidLauncherCommand({ platform: process.platform, bunBin, launcher, exists: existsSync });
}
/** P-WAKE.1 (ADR-0483 item 3): the launcher an OS task runs: the compiled bin/lucid beside bin/lucid-engine, else the
 *  gated launcher on LUCID's bun. Never process.execPath alone: in a packaged engine that is lucid-engine, and a
 *  task running it would start a full engine. Neither found, or an install the task would outlive (AppImage, portable,
 *  MSI, Store, a disk image: job_os_task.ts ephemeralInstallReason): the arm is refused (LUCID must stay open). */
/** LUCID_JOB_TASK_OWNER, set by the packaged Rust app: it runs beside an installed LUCID on the same job store and is
 *  removed by deleting its folder (its `lucid` command sets it too). It registers no OS task, at its start it changes
 *  none it did not register, and it leaves the browser relay host to the installed LUCID. */
const JOB_TASK_OWNER = process.env.LUCID_JOB_TASK_OWNER?.trim() || undefined;
function wakeLauncher(): { exe: string; exeArgs: string[] } {
  const installDir = join(REPO_DIR, "..", "..");
  const packaged = existsSync(join(REPO_DIR, "..", "app.asar"));
  let hasUninstaller = false;
  if (packaged && process.platform === "win32") {
    try { hasUninstaller = readdirSync(installDir).some((n) => /^Uninstall .+\.exe$/i.test(n)); } catch { /* unreadable: treated as none */ }
  }
  const ephemeral = ephemeralInstallReason({ platform: process.platform, repoDir: REPO_DIR, env: process.env, tmpDir: tmpdir(), packaged, hasUninstaller, leavesTasks: !!JOB_TASK_OWNER });
  if (ephemeral) throw new Error(ephemeral);
  const bin = join(REPO_DIR, "bin", process.platform === "win32" ? "lucid.exe" : "lucid");
  if (existsSync(bin)) return { exe: bin, exeArgs: [] };
  const cmd = lucidHostCommand();
  if (!cmd) throw new Error("no lucid launcher was found (bin/lucid, or LUCID's bun with lucid_acp.ts)");
  return { exe: cmd[0]!, exeArgs: cmd.slice(1) };
}
/** P-WAKE.1 (ADR-0483): the arm-snapshot key, read (or minted) once from the engine vault. A failure is not cached, so
 *  a vault that comes back is used; until then armSnapshot throws and nothing arms or fires. */
let jobArmKeyCache: JobArmKey | null = null;
function jobArmKey(): JobArmKey { return (jobArmKeyCache ??= loadJobArmKey(keyVaultDir())); }
setArmKey(() => jobArmKey().key);
/** P-WAKE.1 (ADR-0483): external wake, OFF by default: managed policy, the user's Jobs-sheet switch, the key custody. */
function externalWake(): ExternalWakeState {
  const m = managedJobsPolicy();
  let keySealed = false;
  try { keySealed = jobArmKey().sealed; } catch (e) { console.error(`[jobs] the scheduled jobs arm key is unavailable: ${e instanceof Error ? e.message : String(e)}`); }
  return externalWakeState({ enabled: m.enabled, managedOn: m.allowExternalWake, managedOff: m.externalWakeForcedOff, userOn: loadSettings().jobsExternalWake === true, keySealed });
}
/** What the Jobs sheet's switch shows: the user's choice, whether wake is on, why not, and whether policy pins it. */
function externalWakeView(): { userOn: boolean; on: boolean; offReason?: string; managed: "on" | "off" | null; platform: string } {
  const m = managedJobsPolicy();
  const s = externalWake();
  return { userOn: loadSettings().jobsExternalWake === true, on: s.allowExternalWake, offReason: s.offReason, managed: m.externalWakeForcedOff || !m.enabled ? "off" : m.allowExternalWake ? "on" : null, platform: process.platform };
}
/** Register an OS task for every armed job, or take them away, after the switch has changed. */
function applyJobsExternalWake(on: boolean): void {
  const r = osTasks.reconcile(loadJobs(), { register: on });
  if (r.changed.length) saveJobs(r.jobs);
  emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "allow", severity: on ? "medium" : "info", tool: "scheduled_job", reason: `run armed jobs while LUCID is closed turned ${on ? "on" : "off"} (${r.changed.length} OS tasks changed)` });
}
const osTaskDeps: OsTaskDeps = {
  platform: process.platform as OsPlatform,
  policy: externalWake,
  launcher: wakeLauncher,
  owner: JOB_TASK_OWNER,
  removalsFile: `${jobsFile()}.removals`,
  apply: (plan, action) => applyWakeTask(plan, action),
  onFailure: (job, action, reason) => emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "block", severity: "medium", tool: "scheduled_job", reason: `os task ${action} failed for [${job.id}]: ${reason}`.slice(0, 200) }),
};
/** Register, disable or remove a job's OS task (job_os_task.ts). Never throws; the result is stored on the job. */
const osTasks = jobOsTasks(osTaskDeps);
const syncJobOsTask = osTasks.sync;
/** The job as the renderer sees it: never the wake nonce (it opens the wake route; `lucid job wake` reads it from the store). */
function publicJob<J extends ScheduledJob>(j: J): J { return { ...j, wakeNonce: undefined }; }
/** P-WAKE.1: when a desktop window last made an authenticated API call (isUiHeartbeat), so a `lucid job wake` that
 *  started the engine headless leaves it running while a window is attached, and not after it closes. */
let uiSeenAt = 0;
/** ADR-0483 item 6: managed `jobs.lock` refuses every job change except disarming. */
const JOBS_LOCKED = "your organization manages scheduled jobs (jobs.lock): they cannot be created, changed or deleted here";
/** ADR-0483 item 6: why arming this job is refused by managed policy, or null. */
function armRefusal(id: string): string | null {
  const policy = managedJobsPolicy();
  if (!policy.enabled) return "your organization has turned scheduled jobs off (jobs.enabled is false)";
  if (policy.maxArmed !== null && loadJobs().filter((j) => j.armed && j.id !== id).length >= policy.maxArmed) return `your organization allows at most ${policy.maxArmed} armed jobs`;
  return null;
}
const jobScheduler = new JobScheduler({
  lanes: async () => (await fleet.status()).lanes.map((l) => ({ id: l.id, name: l.name, cwd: l.cwd, model: l.model, status: l.status, autoApprove: l.autoApprove })),
  laneBusy: (id) => fleet.laneRunning(id),
  heldElsewhere,
  sessionElsewhere: (id) => otherEnginesOpenSessions().has(id),
  // An engine the lucid CLI started has no scheduler to run the lane again and no page to stop it with.
  ...(CLI_SPAWNED ? { stopBroughtBack: (laneId: string) => { fleet.stop(laneId); publishOwnSessions(); } } : {}),
  prompt: (laneId, text, sink) => fleet.prompt(laneId, text, sink),
  recover: async (hit) => {
    let resume: { sessionId: string; transcript: LaneTurnRecord[]; turns: number } | undefined;
    if (hit.sessionId) {
      // P-SESS-ARCHIVE.1: a spoke whose session the auto-archive rule moved comes back with its file, as it
      // does on /api/fleet/spawn. omp loads only from the sessions folder, so without this the job's recovery
      // would spawn against a session it cannot load.
      const back = restoreSession(hit.sessionId);
      if (!back.ok && back.error !== "session not found") return { ok: false, reason: `Could not restore the archived session: ${back.error}` };
      const page = sessionMessages(hit.sessionId, TRANSCRIPT_MAX_TURNS);
      const transcript: LaneTurnRecord[] = [];
      for (const m of page.messages) if ((m.role === "user" || m.role === "assistant") && m.text.trim()) transcript.push({ role: m.role, text: m.text });
      resume = { sessionId: hit.sessionId, transcript, turns: page.userTotal };
    }
    const r = await fleet.spawn({ cwd: hit.cwd, name: hit.name, model: hit.model, ...(resume ? { resume } : {}) });
    if (r.ok) publishOwnSessions(); // other engines see the session is open here now, not at the next beat
    return r.ok && r.lane ? { ok: true, lane: { id: r.lane.id, name: r.lane.name, cwd: r.lane.cwd, model: r.lane.model, status: r.lane.status, autoApprove: r.lane.autoApprove } } : { ok: false, reason: r.reason };
  },
  ledgerLookup,
  setAuto: (laneId, on) => { fleet.setAuto(laneId, on); },
  setModel: (laneId, model) => fleet.setModel(laneId, model),
  report: (job, run, answer) => {
    const { html, headline } = renderReport({ agent: job.target.name, jobName: job.name, prompt: job.prompt, folder: job.target.cwd, ...run }, answer);
    const path = saveReport(job.target.name, job.id, run.startedAt, html);
    openReport(path);
    return { path, headline };
  },
  ownReport: newReportIn,
  cancel: (laneId) => { fleet.cancel(laneId); },
  audit: (e) => {
    emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: e.outcome === "error" || e.outcome === "timeout" || e.outcome === "interrupted" || e.outcome === "suspended" ? "block" : "allow", severity: e.outcome === "started" || e.outcome === "ok" ? "info" : "medium", tool: "scheduled_job", reason: `${e.name} [${e.jobId}] ${e.outcome}${e.laneId ? ` lane ${e.laneId}` : ""}${e.note ? `: ${e.note}` : ""}`.slice(0, 200) });
  },
  enabled: () => managedJobsPolicy().enabled,
  wakeAllowed: () => externalWake().allowExternalWake,
  autoAllowed: () => jobAutoAllowed(),
  osDisarm: (job) => { updateJob(job.id, (j) => ({ ...j, osTask: syncJobOsTask(job, "disable") })); },
});
// P-AGENT.FOLDER1 (ADR-0806): what an Agent's folder change touches outside the folder: the lanes and Main that may
// work in it, the settings and jobs that name it, its chats and the lane ledger, the journal an interrupted change is
// finished or undone from, and the audit. The route and the start-up recovery share it. The jobs are written through
// saveJobs, the store's one writer, so the change is LUCID's own and the scheduler sees it as such.
const folderChanges = new FolderChanges();
/** A call back to the Rust engine in front of this one, with the token the two share. Null once it has done it, else why
 *  not. */
function askRust(path: string, body: string): Promise<string | null> {
  return callRust(path, body, AbortSignal.timeout(30_000)).then((said) => said.error);
}
/** `askRust` with what it answers; no `signal`: it may wait for a person. */
function callRust(path: string, body: string, signal: AbortSignal | undefined): Promise<{ data?: unknown; error: string | null }> {
  const port = HANDOFF?.publicPort, token = INTERNAL_CALLS?.token;
  if (!port || !token) return Promise.resolve({ error: "the engine that owns them cannot be reached" });
  const { promise, resolve } = Promise.withResolvers<{ data?: unknown; error: string | null }>();
  const call = httpRequest({ host: "127.0.0.1", port, path, method: "POST", headers: { [INTERNAL_HEADER]: token, "content-type": "application/json", "content-length": Buffer.byteLength(body) }, signal }, (res) => {
    let text = "";
    res.setEncoding("utf8").on("data", (d) => { text += d; });
    res.on("end", () => {
      let said: { ok?: unknown; error?: unknown; data?: unknown } = {};
      try { said = JSON.parse(text); } catch { /* not its answer */ }
      resolve(res.statusCode === 200 && said.ok === true ? { data: said.data, error: null } : { error: typeof said.error === "string" ? said.error : "the engine that owns them did not move them" });
    });
  });
  call.on("error", () => resolve({ error: "the engine that owns them cannot be reached" }));
  call.end(body);
  return promise;
}
/** Move jobs with their folder where the Rust engine owns the list (lucid-engine `jobs::RETARGET_PATH`); with no moves,
 *  only whether it can. */
const rustJobs = (moves: { id: string; from: string; to: string }[]): Promise<string | null> =>
  askRust("/internal/jobs/retarget", JSON.stringify({ moves }));
const folderDeps: FolderRunDeps<GuiSettings, ScheduledJob> = {
  lanes: async () => (await (rustLanes ?? fleet).status()).lanes,
  main: {
    folder: currentWorkspace,
    busy: () => backend.folderBusy(),
    hold: <T>(work: () => Promise<T>) => backend.holdForFolderChange(work),
    restart: () => { backend.restart(); if (runningShare().active) runningShare().refreshOptions(); },
  },
  settings: { load: loadSettings, save: (s) => saveSettings(Object.assign(loadSettings(), s)), undo: undoSettings, saved: settingsSaved },
  // P-WAKE.1 (ADR-0483): a folder change is LUCID's own edit of a job's target, so an armed job whose stored snapshot
  // still verified before the change is signed again (new nonce and snapshot, OS task re-registered for the new
  // folder). A job that did not verify keeps its stale snapshot, so the tick still suspends it as edited.
  jobs: {
    load: loadJobs,
    ready: async () => owns("jobs") ? null : rustJobs([]),
    save: async (next) => {
      const before = new Map(loadJobs().map((j) => [j.id, j]));
      if (!owns("jobs")) { // the list is the Rust engine's: it moves them, and signs them again
        const no = await rustJobs(next.flatMap((j) => {
          const from = before.get(j.id)?.target.cwd;
          return from === undefined || from === j.target.cwd ? [] : [{ id: j.id, from, to: j.target.cwd }];
        }));
        if (no) throw new Error(no);
        return;
      }
      saveJobs(next.map((j) => {
        const was = before.get(j.id);
        if (!j.armed || j.suspended || !was || was.target?.cwd === j.target?.cwd || snapshotState(was) !== "ok") return j;
        const armed = armJob(j);
        return { ...armed, osTask: syncJobOsTask(armed, "register") };
      }));
    },
  },
  sessions: (map) => rekeySessions(map, (cwd) => ompSessionDirName(cwd)),
  ledger: (map) => relocateLaneLedger(map),
  journal: { read: () => readFolderJournal(), write: (j) => writeFolderJournal(j) },
  audit: (e) => emitSecurityEvent({ category: "exec", type: "agent_folder", decision: e.ok ? "allow" : "block", severity: e.mode === "move" ? "medium" : "info", tool: "agent_folder", reason: e.reason }),
};
/** P-SESS-ARCHIVE.1 (ADR-0517): sessions archiving must never move: Main's, and every spoke's (a stopped spoke
 *  resumes its session on respawn). Moving a file omp appends to would split the session in two. */
function ownSessionIds(): Set<string> {
  const ids = new Set<string>();
  const main = backend.currentSessionId();
  if (main) ids.add(main);
  const own = backend.heldSession(); // a goal of this engine, while the chat is the Rust engine's
  if (own) ids.add(own);
  for (const l of fleet.owners()) if (l.sessionId) ids.add(l.sessionId);
  return ids;
}
/** Publish what this engine holds (live_sessions.ts). An id is `stopped` when only stopped lanes hold it. */
function publishOwnSessions(): void {
  const ids = ownSessionIds();
  const stopped = new Set(ids);
  const main = backend.currentSessionId();
  if (main) stopped.delete(main);
  const own = backend.heldSession();
  if (own) stopped.delete(own);
  for (const l of fleet.owners()) if (l.sessionId && l.status !== "stopped") stopped.delete(l.sessionId);
  publishLiveSessions(ids, stopped);
}
/** This engine's sessions plus every session another running engine publishes (live_sessions.ts): omp does
 *  not keep a session file open, so the OS would let another engine's session be moved out from under it. */
function liveSessionIds(): Set<string> {
  const ids = ownSessionIds();
  for (const id of otherEnginesSessions()) ids.add(id);
  return ids;
}
let liveHeartbeat: Timer | null = null;
/** Publish what this engine holds, now and every LIVE_HEARTBEAT_MS; withdrawn on exit. */
function startLiveHeartbeat(): void {
  publishOwnSessions();
  liveHeartbeat = setInterval(publishOwnSessions, LIVE_HEARTBEAT_MS);
  liveHeartbeat.unref();
  process.on("exit", () => { withdrawLiveSessions(); flushSessionIndex(); });
}
/** The last archive pass (automatic or Archive now), for the policy panel. */
let lastArchiveRun: (ArchiveRun & { at: number }) | null = null;
const AUTO_ARCHIVE_FIRST_MS = 120_000;
const AUTO_ARCHIVE_EVERY_MS = 6 * 3_600_000;
let autoArchiveTimer: Timer | null = null;
/** P-ASKLUCID.7 (ADR-0588): models that answered a picture of the screen with an error, for this run of the
 *  engine. In memory on purpose: a provider or a model can gain vision between runs. */
const askLucidNoPictures = new Set<string>();
/** P-BUDDY.1 (ADR-0667): each buddy's last answer (key: surface + lane id), reused for 20 s so many buddies
 *  asking at once cost one model call each. The promise is kept, so a request while one is in flight shares it. */
const BUDDY_CACHE_MS = 20_000;
const buddyCache = new Map<string, { at: number; reply: Promise<BuddyReply> }>();

/** P-ASKLUCID.5 (ADR-0586): sweep Ask Lucid's throwaway sessions (one per question) once they are an hour
 *  old: two minutes after start, then every six hours. Unref'd: it never keeps the engine alive. */
function scheduleAskLucidSweep(): void {
  const tick = (delay: number): void => {
    const t = setTimeout(() => {
      try { const r = clearAskLucidSessions(); if (r.cleared > 0) flushSessionIndex(); }
      catch (e) { console.error(`[ask-lucid] session sweep failed: ${e instanceof Error ? e.message : String(e)}`); }
      tick(AUTO_ARCHIVE_EVERY_MS);
    }, delay);
    t.unref();
  };
  tick(AUTO_ARCHIVE_FIRST_MS);
}

// P-ATTACH.1 (ADR-0598): files added to a prompt bar are staged under ~/.omp/attachments, NOT under
// LUCID_DATA_ROOT (userData): the contained agent's only read-write grant is ~/.omp (sandbox_exec.ts
// appContainerRuntimeGrants), and the staged copy is there so an agent with file tools can read all of it.
// Because the agent can also write there, attachments.ts never trusts the folder: it refuses links and
// scans the prompt block again at send.
const ATTACH_ROOT = join(homedir(), ".omp", "attachments");

/** P-ATTACH.1: staging and prompt-block deps, read per request so a policy change applies at once. */
function attachDeps(): AttachDeps {
  return {
    root: ATTACH_ROOT,
    // P-ATTACH.2 (ADR-0836): the finding types ride along, so a refusal names what was found.
    scan: async (text) => { const d = await scanAndDecideLarge(agentScanner(), text); return { block: d.block, reason: d.reason, types: [...new Set(d.findings.map((f) => f.type))] }; },
    policy: managedAttachmentPolicy(),
    audit: ({ name, reason }) => emitSecurityEvent({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "attachment", reason: `${name}: ${reason}`.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined }),
  };
}

// P-ASKLUCID.9 (ADR-0600): the images Ask Lucid edits for the user are saved under ~/.omp/ask-lucid/images, the
// same ~/.omp managed root as the attachments (the contained agent can read it) but outside ~/.omp/attachments,
// so the retention sweep never removes them: they are the user's results.
const ASK_IMAGES_DIR = askLucidImagesDir(homedir());

/** P-ASKLUCID.9: the egress check editImage runs before each request leaves (the provider call, and xAI's result
 *  link). CUI lockdown and the org ceiling block; otherwise the user's Confirm on the card is the approval. A
 *  block is audited with the existing egress_decision event. Fail-closed: a policy read that throws blocks. */
function imageEditEgress(url: string): { allow: boolean; reason?: string } {
  let v: { allow: boolean; reason?: string };
  try {
    const managed = managedAsksageOnly();
    const locked = asksageOnly() || managed;
    v = imageEgressVerdict({
      host: httpHost(url),
      verdict: egressDecisionDetailed(url, { project: currentWorkspace() }).verdict,
      locked,
      exempt: locked && lockdownEgressExempt(url, enclaveHostSet(listLocalProviders(), managed)),
      managed: managedPolicyNow().config?.security?.egress ?? null,
    });
  } catch {
    v = { allow: false, reason: "The network policy could not be read." };
  }
  if (!v.allow) emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "ask-lucid-image-edit", reason: `${httpHost(url) ?? "(invalid URL)"}: ${v.reason ?? "blocked"}`.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
  return v;
}

/** P-ASKLUCID.9: an edited image the user asked to download, checked like Save image as (inside the folder,
 *  links resolved, an image file). */
function editedImageSource(requested: unknown): SaveAsSource {
  return saveAsSource(ASK_IMAGES_DIR, requested, { realpath: (p) => realpathSync.native(p), isFile: (p) => statSync(p).isFile() });
}

/** P-ATTACH.1: the prompt with the block for the staged ids in a send body; a refusal blocks the send.
 *  No ids = the prompt unchanged (attachments off or not, a send without files always goes). */
async function promptWithAttachments(prompt: string, rawIds: unknown): Promise<{ ok: true; text: string; block: string; textPaths: string[] } | { ok: false; error: string }> {
  if (!parseAttachmentIds(rawIds).length) return { ok: true, text: prompt, block: "", textPaths: [] };
  const r = await attachmentsPromptBlock(rawIds, attachDeps());
  return r.ok ? { ok: true, text: withAttachmentBlock(prompt, r.text), block: r.text, textPaths: r.textPaths } : r;
}

/** Who wrote a message that came over the edit link of a shared session, or undefined for the user. */
const guestName = (from: unknown): string | undefined => typeof from === "string" && from.trim() ? from.slice(0, 48) : undefined;

/** What a message to the main chat is for the model, the windows and a turn that runs already, or why it goes nowhere.
 *  `model` is the one it would run on. The Rust engine asks for the same (/internal/chat/ask). */
async function askOfChat({ text, share, attachments }: Record<string, unknown>, model: string): Promise<ChatAsk> {
  // P-ATTACH.1 (ADR-0598): the staged files' block, built and scanned now. It goes to the MODEL after the typed
  // text; the clean text stays what guests are mirrored and what the turn records.
  const files = await promptWithAttachments("", attachments);
  if (!files.ok) return { refused: files.error };
  const noAccount = await noAccountInUse(model, [...GATEWAY, ...MAJORS, ...OTHERS], accountsSnapshot(), process.env, signedInToOmp);
  if (noAccount) return { refused: noAccount };
  const shown = String(text ?? "");
  // P-PREVIEW-PWA.3 (ADR-0240): while guests watch, the MODEL sees a trusted awareness preamble (counts only, guest
  // names are untrusted and withheld). The relay's roster is read here; a direct P2P share that the window hosts sends
  // its counts in the body (validated). Rebuilt per turn, so it goes with the last guest.
  let bodyShare: ShareCounts | null = null;
  if (share && typeof share === "object" && "view" in share && "edit" in share) {
    const view = Number(share.view), edit = Number(share.edit);
    if (Number.isFinite(view) && Number.isFinite(edit)) bodyShare = { view, edit };
  }
  const awareness = buildShareAwareness(runningShare().active ? accessCounts(runningShare().status().participants) : bodyShare);
  const withFiles = withAttachmentBlock(shown, files.block);
  return {
    text: awareness ? `${awareness}\n\n${withFiles}` : withFiles,
    shown,
    // An interjection holds at most a few thousand characters, so it names the files' text by path.
    note: withAttachmentReference(shown, files.textPaths).trim(),
  };
}

/** P-ATTACH.1: delete staged copies past the policy's retention: two minutes after start, then every six
 *  hours (scheduleAskLucidSweep's cadence). Unref'd: it never keeps the engine alive. */
function scheduleAttachmentSweep(): void {
  const tick = (delay: number): void => {
    const t = setTimeout(() => {
      const retentionDays = attachmentRetentionDays();
      // The engine that has the group `attachments` deletes; asked at each run, the owner can change.
      try { if (retentionDays !== null && owns("attachments")) sweepAttachments(ATTACH_ROOT, { now: Date.now(), retentionDays }); }
      catch (e) { console.error(`[attachments] retention sweep failed: ${e instanceof Error ? e.message : String(e)}`); }
      tick(AUTO_ARCHIVE_EVERY_MS);
    }, delay);
    t.unref();
  };
  tick(AUTO_ARCHIVE_FIRST_MS);
}

/** (Re)arm the auto-archive pass: first two minutes after start (or after the rule is saved), then every six
 *  hours, only while the rule is on. Unref'd: it never keeps the engine alive. */
function scheduleAutoArchive(): void {
  if (autoArchiveTimer) { clearTimeout(autoArchiveTimer); autoArchiveTimer = null; }
  if (!owns("history")) return; // the Rust engine runs the pass
  const tick = (delay: number): void => {
    autoArchiveTimer = setTimeout(async () => {
      const policy = archivePolicy(loadSettings().sessionArchive);
      if (!policy.auto) { autoArchiveTimer = null; return; }
      try { lastArchiveRun = { at: Date.now(), ...await autoArchive(policy, liveSessionIds(), laneSessionNames()) }; flushSessionIndex(); }
      catch (e) { console.error(`[archive] auto-archive pass failed: ${e instanceof Error ? e.message : String(e)}`); }
      tick(AUTO_ARCHIVE_EVERY_MS);
    }, delay);
    autoArchiveTimer.unref();
  };
  if (archivePolicy(loadSettings().sessionArchive).auto) tick(AUTO_ARCHIVE_FIRST_MS);
}

/** P-SWITCH.2 (ADR-0404): the live spoke holding session `id`, if any (Main's own claim is checked by the
 *  lane manager itself, through masterSessionId above). */
function spokeHolding(id: string): SessionLiveSpoke | null {
  // Holders off: the lane whose agent another engine's holder still runs on this session, which `fleet` does not list.
  // A lane is on the session of its newest ledger line.
  const held = heldElsewhere && [...new Map(readLaneLedger().map((l) => [l.laneId, l])).values()].find((l) => l.sessionId === id && heldElsewhere(l.laneId));
  const live = sessionLive(id, { sessionId: null, busy: false }, held ? [...(rustLanes ?? fleet).owners(), { id: held.laneId, name: held.name, sessionId: id, status: "working" }] : (rustLanes ?? fleet).owners());
  return live?.where === "spoke" ? live : null;
}
// P-LEGIBLE.1 (ADR-0384): publish the metadata-only local-agent manifest into this install's userData, so
// endpoint tooling (Defender / Intune) can identify the agent instead of classifying it as shadow AI. Only
// when Electron launched us (LUCID_DATA_ROOT); a standalone dev engine is not an install. Rewritten each
// launch, so MCP changes surface at the next start. Advisory: a failed write is logged, never fatal.
// ADR-0538: written once the port is bound (PORT=0 picks it then), so it never names port 0.
function publishLocalAgentManifest(port: number): void {
  if (!process.env.LUCID_DATA_ROOT) return;
  const manifest = buildLocalAgentManifest({
    build: BUILD,
    version: APP_VERSION,
    port,
    hostExecutable: process.env.LUCID_HOST_EXE || null,
    engineExecutable: basename(process.execPath),
    // Agent mode answers omp's per-tool asks itself (the in-process gate and the exec/egress tier prompts
    // still apply), and fleet full-auto removes the human ask for lanes.
    autoApprove: uiModePosture("agent").permissionMode === "auto" || !!loadSettings().fleetAutoApprove,
    mcpServers: mcpServersForAcp(),
    now: new Date(),
  });
  const written = writeLocalAgentManifest(process.env.LUCID_DATA_ROOT, manifest);
  if (!written.ok) console.error(`[legibility] local-agent manifest not written: ${written.error}`);
}
// P-HEALTH.1: the harness watches its OWN sessions so a stalled long run never needs an app restart. The
// master session and every lane climb the same ladder (quiet, then the canned status probe, then a
// cancel-and-resume in place). The ticker is coarse on purpose: the thresholds are minutes, and a tick
// that finds nothing wrong does no IO at all. Both calls are fail-quiet - a watchdog that can throw into
// the event loop is a worse bug than the stall it watches for.
backend.startHealthWatch();
// ADR-0827: import the old folder grant list from the agent-writable ~/.omp as unconfirmed rows (listed and
// revocable, never launched until the user adds the folder again), then delete it. Never throws.
migrateLegacyGrants();
cleanCopies(); // ADR-0851: each report copy's config is its plain format at start
void removeOldCopies(); // ADR-0851: the copies are kept in the app's data folder
setInterval(() => { void fleet.healthTick().catch(() => {}); }, 30_000).unref?.();
// P-LIVENESS.1 (ADR-0418): evidence for OPEN tool calls. The watchdog above never touches a turn with an open
// call (ADR-0263), so a hung command and a long build looked identical. While any worker has an open call
// and has been quiet for 30 s, one process-table look per tick is folded into that worker's watch, and the
// progress view marks the call "likely stuck" after minutes of no CPU, disk or subagent activity. Marking
// only: stopping is the user's Stop command. No quiet open call means no look at all.
let pulseLooking = false;
setInterval(() => {
  if (pulseLooking) return;
  const master = backend.pulseTarget();
  const lanes = fleet.pulseTargets();
  if (!master && !lanes.length) return;
  pulseLooking = true;
  void listProcesses().catch(() => null).then((rows) => {
    const at = Date.now();
    if (master) backend.observePulse(rows, at, subagentPulse(sessionPathById(master.sessionId), master.since));
    for (const l of lanes) fleet.observePulse(l.laneId, rows, at, subagentPulse(sessionPathById(l.sessionId), l.since));
  }).catch(() => {}).finally(() => { pulseLooking = false; });
}, PULSE_SAMPLE_MS).unref?.();
// P-RECOVER.1 (ADR-0385): the master session the PREVIOUS engine process was talking to, read here, once,
// BEFORE the persister below is wired (the backend can only write the file through it, so nothing in this
// process can overwrite the record first). /api/recovery/state offers it for resume after an unclean exit.
// P-PORTGUARD.4 (ADR-0458): keyed on the instance's IDENTITY port, so an engine Electron moved off a busy
// default port still resumes the session the same install recorded last time. Honored only from the
// Electron main that spawned THIS engine: an engine started from an agent shell inherits that shell's LUCID
// env and must not write another instance's resume file.
const IDENTITY_PORT = process.env.LUCID_MAIN_PID === String(process.ppid) ? Number(process.env.LUCID_IDENTITY_PORT) || (PUBLIC_PORT ?? PORT) : PUBLIC_PORT ?? PORT;
const LAST_SESSION_FILE = lastSessionPath(IDENTITY_PORT);
const { handedOver, ...lastSession }: Partial<LastSession> = readLastSession(LAST_SESSION_FILE) ?? {};
const PREVIOUS_SESSION = lastSession.sessionId === undefined ? null : lastSession as LastSession;
backend.configureRecovery({ persistSession: (sessionId) => { writeLastSession(LAST_SESSION_FILE, { sessionId, cwd: currentWorkspace(), at: Date.now() }); } });
// The Rust engine had the chat until now and ended its agent: the same conversation goes on here, once.
if (!backend.elsewhere && (HANDOFF?.chat || handedOver !== undefined)) {
  const session = handedOver !== undefined && PREVIOUS_SESSION?.cwd === currentWorkspace() ? PREVIOUS_SESSION.sessionId : null;
  if (PREVIOUS_SESSION && handedOver !== undefined) writeLastSession(LAST_SESSION_FILE, PREVIOUS_SESSION);
  // The mode stays as it was without a session too, so that nothing comes out wider than it went in.
  backend.takeOver(session, normalizeUiMode(HANDOFF?.chat?.mode ?? handedOver, BUILD.creatorBuild));
  if (!session && (HANDOFF?.chat?.session ?? true)) backend.tellNext("Another part of LUCID runs the chat now and could not take over the conversation. This message starts a new chat session; the agent does not know what was said before.");
}
/** Why omp must stay though Main does not use it. */
function neededElsewhere(): string | null {
  const waits = owns("share-host") ? pendingGuestPrompt !== null : outsideShare.promptWaiting;
  return waits ? "a guest's prompt waits" : runningShare().status().allowEdit ? "a guest may drive" : null;
}
if (HANDOFF?.ompIdleMs) backend.startLean({
  idleMs: HANDOFF.ompIdleMs,
  neededElsewhere,
  sessionFile: sessionPathById,
  openWorkUrl: () => `http://127.0.0.1:${ENGINE_PORT}/api/agent/open-work?t=${AGENT_TOKEN}`,
});
// P-PWA-FOCUS.1: the lane-to-guest tap. ONE persistent observer, registered here at module scope right
// after the lane manager exists (this file is evaluated once per engine process, and this statement sits
// outside every route handler and every poll tick) - so it is installed exactly once and covers all lanes
// present AND future, unlike a per-spawn sink that would need re-attaching. It is deliberately NOT next to
// the collab broadcaster above: `fleet` is still in its const TDZ up there, and observe() is an immediate
// call, not a closure like the deps and the 5s poll.
// The laneWatched() guard comes FIRST on purpose: a fleet grinding through turns with no phone attached
// must do ZERO per-event work - no translation, no allocation, no frame - so the guard has to precede the
// adapter, not follow it. It is false whenever the share is inactive, so the common case is one map lookup.
(rustLanes ?? fleet).observe((laneId, e) => {
  if (!runningShare().laneWatched(laneId)) return; // nobody is looking at this lane
  const ev = laneEventToChatEvent(e);
  if (!ev) return; // deliberately untranslatable (permission/status already ride the lane card)
  runningShare().tapEvent(ev, laneId); // scoped: only the guests watching THIS lane
});
// P-ATTN.1 (ADR-0781): the "Needs you" inbox looks at every lane each 1.5 s (attention_center.ts).
// P-PERSIST.1 (ADR-0796): saved under the data root, so open items survive a restart.
const attention = new AttentionCenter({ file: join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), ATTENTION_FILE) });
attention.start(() => (rustLanes ?? fleet).laneViews());
/** P-PERSIST.1 (ADR-0796): true until the lanes of the previous engine run are back (held lanes reattached, controller
 *  lanes restored). /api/fleet/status carries it so the renderer drops review notes only of lanes that are truly gone. */
let fleetRestoring = true;
function fleetRestored(): void {
  fleetRestoring = false;
  attention.fleetLoaded((rustLanes ?? fleet).laneViews()); // restored items of lanes that did not come back end
}

// P-INTERJECT.1: the unified Processes list - everything "running" in this app right now, assembled
// from the live sources this server already holds. One builder, two consumers: GET /api/processes
// and the collab process-list broadcast (P-PWA-FLEET.1). Every source is fail-quiet: a broken one
// drops its entries, never the whole list.
async function buildProcessViews(): Promise<ProcessView[]> {
  const processes: ProcessView[] = [];
  try {
    const mt = backend.midTurn();
    if (mt.busy) processes.push({ id: "master-turn", kind: "master-turn", label: "Master chat turn", status: "running", startedAt: mt.startedAt, lastActivityAt: null, detail: backend.activeModelName() });
  } catch { /* backend not up yet - no master entry */ }
  try {
    for (const lane of (await (rustLanes ?? fleet).status()).lanes) {
      if (lane.status === "stopped") continue;
      processes.push({ id: `lane:${lane.id}`, kind: "lane", label: lane.name, status: lane.status, startedAt: lane.createdAt, lastActivityAt: lane.lastActivityAt, detail: basename(lane.cwd) });
    }
  } catch { /* fleet status failed - no lane entries */ }
  try {
    const job = await currentImport();
    if (job?.state === "running") processes.push({ id: `import:${job.jobId}`, kind: "import", label: "Chat-history import", status: job.cancelRequestedAt ? "stopping" : "running", startedAt: job.startedAt, lastActivityAt: job.updatedAt, detail: `${job.messages}/${job.totalMessages} messages` });
  } catch { /* no import entry */ }
  processes.push(...browserProcesses()); // [] until wave 2 registers browser sessions
  return processes;
}
// P-FLEET.L3: the P-VISION.1 image filter for lane prompts and the staged queue - identical discipline to
// /api/chat (well-formed {data, mimeType} blocks only, capped at 6; anything torn is dropped, not trusted).
function laneImages(raw: unknown): { data: string; mimeType: string }[] {
  if (!Array.isArray(raw)) return [];
  const out: { data: string; mimeType: string }[] = [];
  for (const im of raw) {
    if (out.length >= 6) break;
    if (im && typeof im === "object" && "data" in im && "mimeType" in im && typeof im.data === "string" && typeof im.mimeType === "string") {
      out.push({ data: im.data, mimeType: im.mimeType });
    }
  }
  return out;
}
// Lanes are child processes: an engine shutdown must never orphan a worker turn (deny open asks, cancel,
// kill). "exit" is the last-resort sync path; SIGINT/SIGTERM cover a clean stop.
process.on("exit", () => { try { fleet.stopAll(); } catch { /* dying anyway */ } });
process.on("SIGINT", () => { try { fleet.stopAll(); } catch { /* dying */ } process.exit(0); });
process.on("SIGTERM", () => { try { fleet.stopAll(); } catch { /* dying */ } process.exit(0); });
// P-PLUGINS.2 (ADR-0462): installed plugins run as engine children (server kind under Electron's Node,
// LUCID_ELECTRON_EXE from main). A running plugin's MCP server joins omp's session config, so a change
// respawns omp exactly like an /api/mcp edit. The SIGINT/SIGTERM handlers above exit through "exit".
const plugins = new PluginRuntime({
  nodeExe: () => resolvePluginNode(DESKTOP_DIR),
  agentBin: () => { try { return ompBin(); } catch { return ""; } }, // a plugin runs without omp too
  onMcpChange: () => backend.restart(),
});
process.on("exit", () => { try { plugins.stopAllSync(); } catch { /* dying anyway */ } });
// P-WORLDS.HEAL1: the install ledger's self-heal (desktop/plugins/restore.ts). A restore stops a running copy before
// the damaged folder moves aside, like an update's switch.
const pluginHealer = createPluginHealer({ beforeSwitch: async (id) => { await plugins.stop(id); } });
// ADR-0542: the first start of a release after a dev build removes the development modules (data kept), before
// any plugin can start. Every start records the version that ran. A failure here must never stop the engine.
// P-AUTH.RELOGIN1 (ADR-0640): read the previous version FIRST (the cleanup rewrites the marker), so a re-login
// notice can say "after the update from X". A provider-side app update is the common reason a sign-in dies.
const PREVIOUS_RUN_VERSION = ((): string | null => { try { return readReleaseMarker(); } catch { return null; } })();
try { runReleaseCleanup(APP_VERSION); } catch (e) { console.error(`[release-cleanup] ${e instanceof Error ? e.message : String(e)}`); }
// Record the model each lost sign-in displaced NOW, before omp reports a fallback model and lastModel follows it.
try { authWithOauthErrors(); } catch (e) { console.error(`[relogin] ${e instanceof Error ? e.message : String(e)}`); }
// P-PREVIEW.3a-shot (ADR-0096): latest PNG of the rendered preview, pushed by the renderer after each render
// (Electron capturePage → /api/preview/shot-cache) and read by the agent's preview_screenshot tool. In-memory.
let latestPreviewShot: string | null = null;
// P-BROWSER.1 (wave 2): the live agent-browser session feeds the unified Processes list (the popover
// renders a Close action for kind "browser" rows). Label/detail come straight from the status store;
// `browserKilledByUser` flips when main reports a user-X close, so later commands fail with the honest
// "browser closed by user" instead of a generic timeout, until a fresh browser_open succeeds.
let browserKilledByUser = false;
let browserCmdSeq = 0;
setBrowserProcessSource(() => {
  const s = getBrowserStatus();
  if (!s.active) return [];
  return [{ id: "browser", kind: "browser", label: `Agent browser: ${s.title || s.url}`, status: "open", startedAt: s.startedAt, lastActivityAt: lastBrowserActivityAt() || s.startedAt, detail: s.url }];
});
// P-PREVIEW.6b (ADR-0153): relay for the agent's read-only DOM inspect of the sandboxed preview.
const inspectRelay = new InspectRelay();
const CT: Record<string, string> = { ".html": "text/html", ".css": "text/css", ".js": "text/javascript", ".svg": "image/svg+xml", ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg", ".webp": "image/webp", ".mp4": "video/mp4", ".woff2": "font/woff2", ".woff": "font/woff", ".ttf": "font/ttf" };
// Text-ish types take a charset; binary (images/fonts) must not (a bogus "image/png; charset" suffix).
const isTextCT = (ct: string) => /^(text\/|application\/(javascript|json)|image\/svg)/.test(ct);

// ADR-0009 Phase A — hand the cross-session recall block to the backend for first-user-turn
// injection (never the frozen prefix; invariant #5/#6). READ-ONLY: the omp gate child is the
// single writer of agent_obs.duckdb, so we open read-only and omit the sessionId — no
// fact_sessions write, hence no two-process DuckDB write contention. Best-effort: a recall
// failure clears recall (setRecall(null)) and never breaks chat.
async function refreshRecall(): Promise<void> {
  try {
    if (!existsSync(OBS_DB_PATH)) { backend.setRecall(null); return; }
    const db = await Db.openReadOnly(OBS_DB_PATH);
    try {
      const { block } = await buildRecall(db, { limit: 20 });
      backend.setRecall(block);
    } finally {
      db.close();
    }
  } catch {
    backend.setRecall(null);
  }
}

// Render a build failure AS the script body so the page shows the real error instead of nothing.
function bundleError(msg: string): { js: string; ok: boolean } {
  return { ok: false, js: `document.body.innerHTML='<pre style="color:#ef5f5f;padding:20px;font:13px monospace;white-space:pre-wrap">'+${JSON.stringify(msg)}+'</pre>';` };
}
// P-AVATAR.2a, retained through the P-MASCOT pivot (ADR-0251): the renderer bundles with code
// splitting, so any dynamic import in app.ts lands in a lazy hashed "./chunk-*.js" instead of bloating
// the entry (three.js used this before its removal; the capability stays for future heavy features).
// Every chunk is kept in memory and served at its emitted name - the browser resolves the entry's
// relative chunk imports against /app.js, i.e. /chunk-*.js. With no dynamic imports, output is a
// single entry and the chunk route simply never fires.
let appChunks = new Map<string, string>();
async function bundleApp(): Promise<{ js: string; ok: boolean }> {
  // P-WINBOOT.2 (ADR-0260): a packaged build ships a prebuilt renderer bundle (build-renderer), so the
  // engine never Bun.build()s renderer TypeScript from the (possibly protected) install dir at runtime -
  // the last path by which Bun would touch .ts on the install disk. Dev has no prebuilt bundle -> build live.
  const prebuilt = join(ROOT, "app.bundle.js");
  if (existsSync(prebuilt)) {
    try { return { ok: true, js: await Bun.file(prebuilt).text() }; }
    catch (e) { console.error("[bundleApp] prebuilt bundle unreadable, rebuilding:", e); }
  }
  try {
    const out = await Bun.build({ entrypoints: [join(ROOT, "app.ts")], target: "browser", sourcemap: "inline", splitting: true });
    if (!out.success) return bundleError(out.logs.map((l) => String(l)).join("\n"));
    let entry = "";
    const chunks = new Map<string, string>();
    for (const o of out.outputs) {
      const text = await o.text();
      if (o.kind === "entry-point") entry = text;
      else chunks.set("/" + o.path.replace(/^\.\//, ""), text);
    }
    appChunks = chunks;
    return { ok: true, js: entry };
  } catch (e) {
    // A THROW from Bun.build (e.g. an unresolved import in a packaged build where a renderer dep
    // wasn't bundled) must NOT fall through to the generic JSON error handler — that ships as
    // <script>{"ok":false,...}</script>, an invalid-JS blob that leaves the window a silent dark
    // shell (the katex-missing dark-screen bug). Surface the error MESSAGE in the page; the full
    // stack stays in the server log (CodeQL js/stack-trace-exposure — never ship stack frames).
    console.error("[bundleApp] renderer build failed:", e);
    return bundleError(`Renderer build failed:\n${e instanceof Error ? e.message : String(e)}`);
  }
}

/** Design suite: the Design editor's Web Worker (decode, composite, resample, trace, GIF quantize), served
 *  SAME-ORIGIN so `worker-src 'self'` covers it with no blob: or eval. Same ADR-0260 rule as bundleApp: a
 *  packaged build ships the prebuilt design_worker.bundle.js (build-renderer emits it) and never Bun.build()s
 *  renderer TypeScript at runtime; dev builds it live. Null on failure (the error stays in the server log). */
async function bundleDesignWorker(): Promise<string | null> {
  const prebuilt = join(ROOT, "design_worker.bundle.js");
  if (existsSync(prebuilt)) {
    try { return await Bun.file(prebuilt).text(); }
    catch (e) { console.error("[designWorker] prebuilt worker unreadable, rebuilding:", e); }
  }
  try {
    const out = await Bun.build({ entrypoints: [join(ROOT, "design_worker.ts")], target: "browser", sourcemap: "inline" });
    if (!out.success || !out.outputs[0]) { console.error("[designWorker] build failed:", out.logs.map((l) => String(l)).join("\n")); return null; }
    return await out.outputs[0].text();
  } catch (e) {
    console.error("[designWorker] build failed:", e);
    return null;
  }
}

const json = (data: unknown) =>
  new Response(JSON.stringify(data, (_k, v) => (typeof v === "bigint" ? Number(v) : v)), {
    headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" },
  });

/** P-SWITCH.1 (ADR-0403): the one refusal both session routes send while Main is busy. 409 because the
 *  request is fine and the state is not; `busy` is the engine's reason, shown to the user verbatim. */
const switchRefused = (busy: string, sessionId: string | null) =>
  Response.json({ ok: false, busy, sessionId, error: `Main is busy (${busy}). Send force: true to stop it and switch.` }, { status: 409, headers: { "cache-control": "no-store" } });
/** P-SWITCH.2 (ADR-0404): the 409 for a session a live spoke holds. `heldBy` lets a client attach to that
 *  spoke instead; no flag overrides it, because two processes on one session corrupt its history. */
const sessionHeld = (lane: SessionLiveSpoke) =>
  Response.json({ ok: false, heldBy: { laneId: lane.laneId, name: lane.name, status: lane.status }, error: `This session is running in agent "${lane.name}". Attach to that agent instead.` }, { status: 409, headers: { "cache-control": "no-store" } });

// P-SEC.1 (ADR-0209): a caught exception's message/stack must never flow into a client response
// (CWE-209/497 — CodeQL js/stack-trace-exposure). This control plane is loopback-only (ADR-0022 H1), so the
// real-world exposure is low, but we keep the boundary clean: log the FULL error server-side (dev console)
// and return a curated message that derives ONLY from `generic`, never from `e`. Every `catch` that surfaces
// ── P-VOICE.2 (ADR-0247): which TTS engines can actually speak right now ──────────────────────────────
// The picker used to list every engine unconditionally, so choosing ChatGPT/OpenAI with only a subscription
// sign-in offered thirteen voices and then failed on every reply. Readiness is computed here, once, and both
// the picker and /api/tts/speak render the SAME reason - a failure can never contradict the menu.
const LOCAL_TTS_URL = (): string => process.env.LUCID_TTS_URL || "http://localhost:8880";
// Is a self-hosted Kokoro actually listening? ANY HTTP answer counts - even a 404 proves something is bound.
// Cached for a few seconds because the picker probes on every open, and a refused connection costs a syscall
// round-trip we do not want in the menu's critical path.
let localTtsProbe = { at: 0, up: false, url: "" };
async function localTtsUp(url: string = LOCAL_TTS_URL()): Promise<boolean> {
  const now = Date.now();
  if (localTtsProbe.url === url && now - localTtsProbe.at < 5000) return localTtsProbe.up;
  let up = false;
  try { await fetch(url, { signal: AbortSignal.timeout(700) }); up = true; }
  catch { up = false; } // connection refused / DNS / timeout - nothing is serving there
  localTtsProbe = { at: now, up, url };
  return up;
}
// P-VOICE.6: the dots.tts probe is separate state (different URL, same any-HTTP-answer-counts rule) so
// flipping the picker between Kokoro and dots never serves one engine the other's cached verdict.
let dotsTtsProbe = { at: 0, up: false, url: "" };
async function dotsTtsUp(url: string): Promise<boolean> {
  const now = Date.now();
  if (dotsTtsProbe.url === url && now - dotsTtsProbe.at < 5000) return dotsTtsProbe.up;
  let up = false;
  try { await fetch(`${url.replace(/\/+$/, "")}/health`, { signal: AbortSignal.timeout(1500) }); up = true; }
  catch { up = false; } // tunnel down / VPN off / service stopped
  dotsTtsProbe = { at: now, up, url };
  return up;
}
/** Every TTS engine with its LIVE readiness + the specific reason it can't speak. */
async function ttsEngines(): Promise<(TtsProviderInfo & { ready: boolean; reason: string })[]> {
  const v = voiceSettings();
  const localUp = await localTtsUp();
  const dotsUp = await dotsTtsUp(v.dotsTtsUrl); // P-VOICE.6: 5s-cached like the Kokoro probe
  const auth = providerAuth(); // one SQLite read, not one per engine
  const rows = [...auth.majors, ...auth.others];
  const localUrl = LOCAL_TTS_URL();
  return TTS_PROVIDERS.map((e) => {
    // CUI lockdown: a refused engine reads not-ready with the lockdown reason, so the picker explains it.
    // Not audited here (a listing sends nothing); the dispatch routes audit the attempt.
    const locked = voiceLockdownRefusal("tts", e.id, v, false);
    if (locked) return { ...e, ready: false, reason: locked };
    return {
      ...e,
      ...ttsEngineStatus(e.id, {
        keySet: !!(e.keyEnv && process.env[e.keyEnv]),
        // The OpenAI engine's OAuth row is the CHAT sign-in ("openai"); ttsEngineStatus uses it to explain why
        // being signed in still isn't enough for the platform speech API.
        oauthActive: !!rows.find((r) => r.id === (e.id === "openai-tts" ? "openai" : e.id))?.oauthActive,
        localUp: e.id === "dots-tts" ? dotsUp : localUp,
        localUrl: e.id === "dots-tts" ? v.dotsTtsUrl : localUrl,
      }),
    };
  });
}

// A caught exception must never reach the client verbatim (CWE-209/497). Log it, return a curated message.
function clientError(e: unknown, generic: string): string {
  console.error(`[dev] ${generic}:`, e);
  if (e instanceof SettingsNotSaved) return e.message; // written for the user
  return generic;
}

const modesView = async () => ({ ...await backend.getModes(), fullAuto: fullAutoView() });
/** The answer when omp refused a change: why, and as `data` what holds now. */
async function notTaken(e: unknown, now: () => unknown): Promise<Response> {
  if (e instanceof NotTaken) return json({ ok: false, error: e.message, data: await now() });
  throw e;
}

// Typed read of a POST JSON body. Bun types `req.json()` as `unknown`; this helper is the single
// place that cast lives, so each handler below names the exact shape it expects and stays strict.
// Fields the handler funnels through String()/typeof guards are left `unknown` (the guard narrows them).
async function readBody<T>(req: Request): Promise<T> {
  return (await req.json()) as T;
}

// P-KGPACK.2 (ADR-0205): the named-KG picker's wire shape - every KG (id/name/read-only/source) + the
// active id, plus an optional `error` a mutation attaches instead of nulling the list.
function kgListView(error?: string) {
  return {
    // P-TUI (2026-09-29): `provenance` rides along so terminal clients can answer "where is this
    // knowledge FROM" without a second route. Additive; the GUI ignores unknown fields.
    kgs: listKgs().map((k) => ({ kg_id: k.kg_id, name: k.name, read_only: k.read_only, source_kind: k.source_kind, provenance: k.provenance })),
    activeId: activeKgId(),
    ...(error ? { error } : {}),
  };
}

// KG4 (ADR-0710): the crafting table's target KG: the named one, else the active one. A read-only KG (an imported
// pack) is refused by every draft route, so a draft never ends in a refused commit.
function kgwTarget(raw: unknown): { ok: true; kgId: string; kgName: string } | { ok: false; error: string } {
  const kgId = typeof raw === "string" && raw ? raw : (activeKgId() ?? "");
  const entry = kgId ? kgEntry(kgId) : undefined;
  if (!entry) return { ok: false, error: "Unknown knowledge graph." };
  if (entry.read_only) return { ok: false, error: `${entry.name} is read-only, so nothing can be added to it.` };
  return { ok: true, kgId: entry.kg_id, kgName: entry.name };
}

/** KG4: the pages already in a KG (the most connected first, for the prompt) and every page id (for links). */
async function kgwExisting(kgId: string): Promise<{ pages: ExistingPage[]; ids: Set<string> }> {
  const store = await kbStore(kgId);
  const pages = await store.listPages();
  const links = await store.listLinks();
  return { pages: existingPagesFrom(pages, links), ids: new Set(pages.map((p) => p.page_id)) };
}

/** KG4: the crafting table's scan: the KB scanner over text of any size, fail-closed; every block is audited. */
async function kgwScan(text: string): Promise<{ block: boolean; reason: string }> {
  const d = await scanAndDecideLarge(kbScanner(), text);
  if (d.block) recordBlock({ tool: "kgw_craft", severity: "high", findings: String(d.findings.length), reason: `Crafting table blocked: ${d.reason}`.slice(0, 200) });
  return { block: d.block, reason: d.reason };
}

/** KG4: the model call, pinned the way KB ingest pins it (the most-used model). */
async function kgwComplete(signal: AbortSignal): Promise<(system: string, user: string) => Promise<string>> {
  const model = (await usageLedger()).models[0]?.model;
  return (system, user) => backend.complete(system, user, { ...(model ? { model } : {}), signal });
}

/** P-GITAI.1 (ADR-0783): the commit panel for an agent's repo. The model call is Ask Lucid's (backend.complete on the
 *  newest small-tier model, the recommended one as fallback, text only); the scan is the KB scanner, fail-closed and
 *  audited. ADR-0783 amendment (F5): a managed policy that requires exec isolation refuses Commit (its hooks would run
 *  on the host), and each refusal is an audited exec_decision. */
const gitAiDeps: GitAiDeps = {
  ...realGitAiIo,
  complete: (system, user) => {
    const info = backend.checkerModelInfo();
    return backend.complete(system, user, { model: info.newest || undefined, fallbackModel: info.recommended || undefined, idleMs: 45_000, noMcp: true });
  },
  scan: async (text) => {
    const d = await scanAndDecideLarge(kbScanner(), text);
    if (d.block) recordBlock({ tool: "git_ai", severity: "high", findings: String(d.findings.length), reason: `Commit help blocked: ${d.reason}`.slice(0, 200) });
    return { block: d.block, reason: d.reason };
  },
  laneCwd: async (laneId) => (rustLanes ?? fleet).laneViews().find((l) => l.id === laneId)?.cwd ?? null,
  isolationRequired: () => managedRequireIsolation(managedConfig().config),
  policyDamaged: managedPolicyDamaged,
  refused: (reason) => emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "block", severity: "medium", tool: "git_ai.commit", reason: reason.slice(0, 200) }),
  allowed: (laneId, hooks) => emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "allow", severity: "medium", tool: "git_ai.commit", reason: `Commit runs the repository's own hooks on the host (${hooks.length ? hooks.join(", ") : "none present"}): ${laneId}`.slice(0, 200) }),
};
const gitAi = new GitAi(gitAiDeps);

/** KG11 (ADR-0716): the groom's scan: the KB scanner over text of any size, fail-closed; every block is audited. */
async function groomScan(text: string): Promise<{ block: boolean; reason: string }> {
  const d = await scanAndDecideLarge(kbScanner(), text);
  if (d.block) recordBlock({ tool: "kgw_groom", severity: "high", findings: String(d.findings.length), reason: `Grooming blocked: ${d.reason}`.slice(0, 200) });
  return { block: d.block, reason: d.reason };
}

/** KG11: the CUI lockdown refusal for grooming a web page, on the same lock /api/kgw/music refuses under (the user's
 *  AskSage flag or the org-managed one) and audited the same way (a blocked egress decision). A public page is never
 *  loopback or an enclave host, so the lock refuses every URL. "" when the lock is off. */
function groomUrlLockdown(url: string): string {
  if (!asksageOnly() && !managedAsksageOnly()) return "";
  emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "kgw-groom-url", reason: `${httpHost(url) ?? "(invalid URL)"}: refused under CUI lockdown`.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
  return "Under CUI lockdown Lucid does not fetch web pages. Groom a folder, files or one of your graphs instead.";
}

/** KG11: where a groom's documents come from: readKbSources for a folder or an uploaded export, the attachment
 *  extractors for picked files (one descriptor for the size check and the read), safeFetchText for a page, and the
 *  KG store for a graph's own pages. */
function groomSourceDeps(): GroomSourceDeps {
  return {
    readFolder: (path) => {
      const r = readKbSources(path);
      return r.ok ? { ok: true, docs: r.scan.docs.map((d) => ({ title: d.title, text: d.text })) } : r;
    },
    fileSize: (path) => { try { const s = statSync(path); return s.isFile() ? s.size : null; } catch { return null; } },
    readBytes: (path) => {
      const fd = openSync(path, "r");
      try {
        const st = fstatSync(fd);
        if (!st.isFile() || st.size > GROOM_FILES_BYTES) throw new Error("the file changed or is over 25 MB");
        return readFileSync(fd);
      } finally { closeSync(fd); }
    },
    fetchUrl: (url) => safeFetchText(url),
    kgPages: async (kgId) => {
      const entry = kgEntry(kgId);
      if (!entry) return null;
      const pages = await (await kbStore(entry.kg_id)).listPages();
      return { name: entry.name, pages: pages.map((pg) => ({ title: pg.title, body: pg.body_md })) };
    },
    uploadRoot: kgwImportsRoot(),
  };
}

// P-WORLDS.BUILD1 (ADR-0653): world-build artifacts that passed the gate, served only as the sandboxed popup frame.
const vizArtifacts = new VizArtifactStore();

// P-AGENT.9: lazy scanner sidecar for imported agent files. Shared across imports; FAIL-CLOSED by design —
// if the sidecar is dead or slow, importSpec quarantines the spec (ScanUnavailableError becomes a blocking
// decision), it never passes unscanned.
let _agentScanner: ScannerClient | null = null;
function agentScanner(): ScannerClient {
  if (!_agentScanner) {
    _agentScanner = new ScannerClient({ timeoutMs: 8000 });
    _agentScanner.start();
  }
  return _agentScanner;
}

// P-CTRL.2 (ADR-0438): the external-controller policy core. Pairings (hashed tokens, fixed workspace, owned
// lanes) persist owner-only under the engine data root; the prompt scan reuses the fail-closed agent scanner.
// ADR-0501: each controller lane's restart record sits beside the pairings. The restore gate is shut from here,
// before the server binds, until the boot-time restore (near the end of this file) settles, so a controller that
// asks in between waits for the full lane list instead of reading a half-restored one.
const controllerRestore = Promise.withResolvers<void>();
const controllerDeps: ControllerDeps = {
  store: new PairingStore(join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "controller-pairings.json")),
  lanes: new ControllerLaneStore(join(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "controller-lanes.json")),
  fleet,
  // ADR-0511: a controller may name one of the models the picker lists. checkerModelInfo().options is the backend's
  // accessible list (platform, AskSage and managed-policy narrowing applied), not only the checker's.
  models: () => backend.checkerModelInfo().options.map((o) => o.value),
  scan: (text) => scanAndDecide(agentScanner(), text),
  sink: EVENTS_LOG_PATH,
  restoring: controllerRestore.promise,
  heldElsewhere,
};

// P-IDE-SPOKES.1 (ADR-0506): the remote-spokes hub plugin, reached over its /host/* routes with the token the
// plugin runtime minted for this engine. Recalled text and parked actions pass the same fail-closed scanner.
const remoteSpokesDeps: RemoteSpokesDeps = {
  endpoint: () => plugins.hostEndpoint(REMOTE_SPOKES_PLUGIN),
  installed: () => plugins.list().some((p) => p.id === REMOTE_SPOKES_PLUGIN),
  scan: (text) => scanAndDecide(agentScanner(), text),
  record: recordBlock,
};

// P-AGENT.9/.10/.17: the ONE gated import path — every external spec (share file, n8n workflow, template)
// runs the P-AGENT.5 scanner gate and persists WITH its trust label; nothing external skips the gate.
interface GatedImportReply {
  ok: boolean;
  error?: string;
  data: Record<string, unknown>;
}
async function gatedAgentImport(specJson: string, notes: string[]): Promise<GatedImportReply> {
  try {
    const r = await importSpec(agentScanner(), specJson, "import");
    if (!r.ok || !r.spec) {
      const msg = r.errors.join("; ") || r.reason;
      return { ok: false, error: msg, data: { error: msg } };
    }
    saveImportedSpec(currentWorkspace(), r.spec, { trustLabel: r.trustLabel, reason: r.reason });
    return { ok: true, data: { spec: r.spec, trustLabel: r.trustLabel, canRun: r.canRun, reason: r.reason, findings: r.findings.length, setup: setupInstructions(r.spec), notes } };
  } catch (e) {
    const msg = clientError(e, "could not import the agent");
    return { ok: false, error: msg, data: { error: msg } };
  }
}

// P-AGENT.17: the in-repo starter-template gallery. Only digest-valid portable files are listed; a
// corrupted/tampered template simply disappears from the gallery (fail-soft for the UI, fail-closed for use).
const TEMPLATES_DIR = join(REPO_DIR, "templates", "agents");
interface AgentTemplateSummary {
  file: string;
  name: string;
  description: string;
  steps: number;
  tools: string[];
}
function listAgentTemplates(): AgentTemplateSummary[] {
  let files: string[];
  try {
    files = readdirSync(TEMPLATES_DIR).filter((f) => f.endsWith(".lucid-agent.json"));
  } catch {
    return [];
  }
  const out: AgentTemplateSummary[] = [];
  for (const f of files.sort()) {
    try {
      const parsed = parsePortableAgentJson(readFileSync(join(TEMPLATES_DIR, f), "utf8"));
      if (!parsed.ok || !parsed.spec) continue;
      out.push({ file: f, name: parsed.spec.name, description: parsed.spec.description ?? "", steps: parsed.spec.nodes.length, tools: parsed.spec.tools });
    } catch {
      /* unreadable template → not listed */
    }
  }
  return out;
}

/** P-REPORTS.FIT1 (ADR-0701): the brief's update from the repos it is about: each one's own PROGRESS.md and
 *  DECISIONS.md, dated to the period. (It read the engine's own folder, which an installed app ships without
 *  either file, so the installed brief said nothing shipped while its annex listed every commit.) */
function repoLogsUpdate(paths: string[], sinceDays: number): EngineeringUpdate {
  const sinceDate = periodStart(sinceDays);
  return mergeUpdates(paths.map((repo) => {
    const rd = (f: string) => { try { return readFileSync(join(repo, f), "utf8"); } catch { return ""; } };
    return { repo: wsName(repo), u: buildEngineeringUpdate({ label: wsName(repo), progressMd: rd("PROGRESS.md"), decisionsMd: rd("DECISIONS.md"), sinceDate }) };
  }));
}
/** The last generated brief's update + role: the podcast audio and the Security exports describe THAT report. */
let lastBrief: { u: EngineeringUpdate; role?: BriefRole } | null = null;
/** A file-name stem from a report label ("01-LucidAgentIDE, tools" -> "01-lucidagentide-tools"). */
function exportSlug(label: string): string {
  return label.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, 60) || "report";
}
/** The update for a route that follows a generated brief, or (none generated yet) the current workspace's. */
function briefUpdateOrWorkspace(): EngineeringUpdate {
  return lastBrief?.u ?? repoLogsUpdate([currentWorkspace()].filter((p) => p && existsSync(p)), 7);
}

/** providerAuth() + the last per-provider OAuth failure (oauth_failure.ts) merged onto the rows, so the
 *  Settings poller can STOP spinning and tell the user why the sign-in died. A connected row carries it too
 *  (P-ACCT.2, ADR-0831): "Add another account" signs in while the provider is already active, and its failure
 *  must still reach the poller. The slot is cleared when an attempt starts and when one lands, so a record is
 *  always the latest attempt's; the card shows the failure note only on a row that is not connected. */
function authWithOauthErrors(): ProviderAuthSnapshot {
  const a = providerAuth();
  for (const row of [...a.gateway, ...a.majors, ...a.others]) {
    if (!row.oauthId) continue;
    const f = getOauthFailure(row.oauthId);
    if (f) row.oauthError = f;
  }
  // P-AUTH.RELOGIN1 (ADR-0640): a sign-in that used to work and is gone gets `relogin`; one that came back
  // with a model to return to gets `restoreModel`. Memory is written only when it changed.
  const rows = vaultRows();
  const before = oauthMemory();
  const memory = observeOauth(a, rows, before, [chosenModel(), lastChatModel()]);
  if (memory !== before) setOauthMemory(memory);
  annotateRelogin(a, rows, memory);
  if (PREVIOUS_RUN_VERSION && PREVIOUS_RUN_VERSION !== APP_VERSION) a.upgradedFrom = PREVIOUS_RUN_VERSION;
  return a;
}

// OAuth via omp's `auth-broker login` — it opens the provider, runs a LOCAL callback server
// (e.g. :1455) for the redirect, exchanges the code, stores the token, then exits. It MUST stay
// alive AND have BOTH pipes drained until the callback lands — otherwise a full stdout/stderr pipe
// blocks it and the callback server goes down (browser → "localhost refused to connect"). We keep
// a reference (no GC), drain both streams in the background, and resolve once we see the auth URL.
// Map keyed by oauthId — lets us look up a running broker to send a device code to its stdin
// (xAI, GitHub, etc. use device-authorization flows where the user copies a code from the browser).
const oauthBrokers = new Map<string, ReturnType<typeof Bun.spawn>>();
// GitHub Copilot's broker (ADR-0210) begins with an `onPrompt` for the GitHub Enterprise domain (blank =
// github.com) and BLOCKS on stdin before it ever prints the device URL. So for github-copilot we must feed
// that first line up front, or the login hangs at the prompt and no URL surfaces. `promptAnswer` is that
// line (the GHE domain, or "" for github.com); it's written to stdin immediately after spawn.
/** What is checked before the program of a sign-in starts, also for the one the Rust engine starts: the lockdown, and
 *  the acceptance a risk-gated login needs. Gives the answer to omp's first prompt. */
async function oauthLoginGate(id: string, body: { promptAnswer?: unknown; acceptRisk?: unknown }): Promise<{ error: string } | { answer: string | undefined }> {
  // P-ULTRA.1 (ADR-0808): a login CUI lockdown refuses (the Google AI Ultra plan) never starts under the
  // lock, whatever the body says; the refusal is audited like any lockdown egress block.
  const lockRefusal = lockdownLoginRefusal(id, asksageOnly() || managedAsksageOnly());
  if (lockRefusal) {
    emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "oauth-cui-lockdown", reason: `sign-in ${id} refused under CUI lockdown`.slice(0, 200) });
    return { error: lockRefusal };
  }
  const resolved = await resolveOauthPromptAnswer(id, body);
  return resolved.ok ? { answer: resolved.answer } : { error: resolved.error };
}

/** How the Rust engine starts the program of a sign-in or sign-out, which it then runs itself. */
async function brokerPlan(verb: "login" | "logout", body: Record<string, unknown>): Promise<BrokerPlan> {
  const oauthId = String(body.oauthId);
  let answer: string | undefined;
  if (verb === "login") {
    const gate = await oauthLoginGate(oauthId, body);
    if ("error" in gate) return { oauthId, refused: gate.error };
    answer = gate.answer;
  }
  try {
    const argv = [...ompLaunch(ompBin()), "auth-broker", verb, oauthId];
    return { oauthId, argv, ...lucidStart(), answer: answer ?? null, riskGated: isRiskGatedLogin(oauthId), urlHost: RISK_GATED_LOGINS[oauthId]?.urlHost ?? null, developerMode: !!loadSettings().developerMode };
  } catch (e) {
    console.error(`[oauth] broker start failed for ${oauthId}:`, e);
    return { oauthId, failed: e instanceof StartFolderError ? e.message : "could not start login" };
  }
}

function startOauthBroker(oauthId: string, promptAnswer?: string): Promise<{ started: boolean; url: string; output: string; code?: string }> {
  // P-PROV.3: a login ALIAS (`openai-codex-device`) files its credential under its target provider
  // (`openai-codex`), so every vault read and the failure note use the stored id; otherwise a successful
  // device login reads as "no credential landed" and the OpenAI card never learns why a failed one died.
  const vaultId = vaultProviderFor(oauthId);
  const showCode = isShowCodeLogin(oauthId);
  // Snapshot the vault BEFORE the broker runs, so the exit handler below can tell whether a genuinely
  // fresh token landed rather than trusting the broker's exit code. Read-only; absent row => not present.
  const beforeCred = credentialSnapshot(vaultId);
  clearOauthFailure(vaultId); // a fresh attempt owns the failure slot - stale reasons never linger
  let proc: ReturnType<typeof Bun.spawn>;
  try { proc = Bun.spawn([...ompLaunch(ompBin()), "auth-broker", "login", oauthId], { ...lucidStart(), stdout: "pipe", stderr: "pipe", stdin: "pipe" }); }
  // stdin: "pipe" (NOT "ignore") — the broker reads stdin as a fallback for pasting the auth code.
  // "ignore" closes stdin immediately → broker sees EOF → shuts down its callback server
  // before the browser redirect arrives. "pipe" keeps it open; for device-flow providers (xAI)
  // we also WRITE the user-pasted code to it via sendOauthCode().
  // js/stack-trace-exposure: log the real spawn error server-side; hand the client a generic message
  // so an internal exception/stack never reaches the renderer (this object is returned via json()).
  catch (e) { console.error(`[oauth] broker spawn failed for ${oauthId}:`, e); return Promise.resolve({ started: false, url: "", output: e instanceof StartFolderError ? e.message : "could not start login" }); }
  oauthBrokers.set(oauthId, proc);
  // Answer the broker's leading prompt (Copilot's enterprise-domain question) so the device URL can appear.
  // A risk-gated login (issue #722) gets its `yes` only once omp prints the `Type "yes"` prompt: written at
  // spawn it is consumed before the prompt exists and the login waits forever (seen with omp 19.4.1).
  const writeAnswer = (answer: string): void => {
    const sink = proc.stdin;
    if (sink && typeof sink !== "number") { try { sink.write(new TextEncoder().encode(answer.trim() + "\n")); } catch { /* broker may have exited */ } }
  };
  let riskAnswer = promptAnswer !== undefined && isRiskGatedLogin(oauthId) ? promptAnswer : undefined;
  if (promptAnswer !== undefined && riskAnswer === undefined) writeAnswer(promptAnswer);
  proc.exited.finally(() => { if (oauthBrokers.get(oauthId) === proc) oauthBrokers.delete(oauthId); });
  // On a SUCCESSFUL login the credential lands in omp's vault, but the already-running omp child built
  // its model list at spawn and won't see it. Respawn so the new provider's models surface (mirrors what
  // adding an API key does). The front-end re-fetches /api/config after the badge flips.
  //
  // We deliberately do NOT gate this on the broker's exit code. The broker runs a local callback server,
  // and it can exit non-zero (or be torn down noisily, or linger) AFTER it has already written a valid
  // token. In that case the badge flips green - it reads the vault directly - while omp is never
  // respawned, which presents to the user as "the browser said I'm signed in, but the picker has no
  // models" and only clears on a full app restart. The vault is the ground truth, so compare a
  // before/after snapshot instead: a first row, a replaced row, a rewritten blob or a bumped
  // `updated_at` all mean a fresh token landed. This also keeps a FAILED login from resurrecting a
  // credential the user logged out of, which a blind clear-and-restart would.
  // Drained broker output, hoisted above the exit handler so it can extract a failure reason. The
  // browser shows "Authentication Successful" the instant the callback lands, but the token exchange
  // and provider onboarding (Gemini's loadCodeAssist/onboardUser project discovery, notably) run AFTER
  // that page renders - when one of those throws, the broker's stderr is the ONLY record of why. We
  // persist that reason (oauth_failure.ts) so /api/auth can show it instead of a forever-"not set" badge.
  const dec = new TextDecoder();
  let out = "", err = "";
  proc.exited.then(async (code) => {
    // P-ACCT.2 (ADR-0831): the exit code only gates a rewrite of a row that was already active (see landedIdentity).
    const landed = landedIdentity(beforeCred, credentialSnapshot(vaultId), code === 0);
    if (!landed) {
      const f = recordOauthFailure(vaultId, extractOauthFailure(out, err));
      console.error(`[oauth] ${oauthId} login left no new credential - not respawning omp: ${f.message}`);
      return;
    }
    clearOauthFailure(vaultId);
    // P-ACCT.2 (ADR-0831): the account just signed in to becomes the provider's one active account. Its rows
    // lose any stale `disabled_cause` (omp's login does not clear a prior logout's flag, so the fresh token
    // would stay ignored), and the provider's OTHER accounts are parked, switchable back without re-auth.
    // A second Anthropic account is therefore ADDED beside the first, never a replacement, and never two
    // active at once (omp would rotate between them on its own). THEN respawn omp to pick it up.
    const r = activateLandedIdentity(vaultId, landed.identityKey);
    const prov = [...GATEWAY, ...MAJORS, ...OTHERS].find((x) => x.oauthId === vaultId);
    if (prov) setActiveAccount(prov.id, oauthAccountId(landed.identityKey));
    await settingsSaved().catch(() => {}); // the credential landed either way; the log names a choice that was not saved
    console.log(`[oauth] ${oauthId} credential landed - ${r.parked} other account(s) parked; respawning omp so its models surface`);
    backend.restart();
  }).catch(() => { /* ignore */ });
  const { promise, resolve } = Promise.withResolvers<{ started: boolean; url: string; output: string; code?: string }>();
  {
    let done = false, ended = 0;
    // P-PROV.3: show-the-code flows carry the one-time code in the stream; the guarded scanner (device_code.ts,
    // issue #490) only accepts a standalone code after the official instruction, bounded across chunks.
    const codes = showCode ? new DeviceCodeScanner() : null;
    const finish = (url: string) => {
      if (done) return; done = true;
      if (!url && loadSettings().developerMode) {
        // No sign-in URL surfaced — the exact failure that leaves "Connect via OAuth" with a toast but no
        // browser. Log what we DID see so it's diagnosable (which omp, and its output on each stream).
        console.error(`[oauth] no URL from broker for ${oauthId} via ${ompBin()} — stdout=${JSON.stringify(out.slice(0, 200))} stderr=${JSON.stringify(err.slice(0, 200))}`);
      }
      // A device broker may only hand the UI an ALLOWLISTED https URL (the renderer opens it); anything
      // else is reported in the output text, never opened. Non-device flows keep today's behavior.
      const safeUrl = showCode && url && !deviceUrlAllowed(oauthId, url) ? "" : url;
      if (showCode && url && !safeUrl) console.error(`[oauth] ${oauthId} printed a sign-in URL outside its allowlist; not opening it`);
      const code = codes?.code ?? undefined;
      resolve({ started: true, url: safeUrl, output: (out || err).slice(0, 600), ...(code ? { code } : {}) });
    };
    // Match a COMPLETE url (followed by whitespace) so a chunk boundary mid-URL can't resolve a truncated
    // link; scan BOTH streams — omp prints the URL to stdout today, but tolerate a future move to stderr.
    // `m[1]` is `string | undefined` under noUncheckedIndexedAccess, and finish() takes a string: an
    // unguarded m[1] fails the desktop server typecheck AND would hand the caller `undefined` as a URL.
    // A show-the-code flow waits for BOTH the URL and the code (they arrive within one print), with a
    // short grace after the URL so a split chunk cannot leave the card with a link and no code.
    let urlSeen = "";
    // A risk-gated login (Antigravity) prints its warning prose BEFORE the sign-in URL; loginUrlPattern takes
    // the URL from that login's own host only, so nothing inside the warning is ever opened as the sign-in page.
    const urlRe = loginUrlPattern(oauthId);
    const scan = () => {
      if (riskAnswer !== undefined && /Type "yes"/.test(out + "\n" + err)) { writeAnswer(riskAnswer); riskAnswer = undefined; }
      // Each stream on its own: joined, the end of one would pass for the end of an address cut by a chunk.
      const m = out.match(urlRe) ?? err.match(urlRe);
      if (!m?.[1]) return;
      if (!codes) { finish(m[1]); return; }
      if (codes.code) { finish(m[1]); return; }
      if (!urlSeen) { urlSeen = m[1]; setTimeout(() => finish(urlSeen), 5_000); }
    };
    // Drain stdout + stderr fully (never stop) so the broker can't block on a full pipe; grab the URL when it appears.
    (async () => {
      try { for await (const c of proc.stdout as ReadableStream<Uint8Array>) { const s = dec.decode(c); out += s; codes?.push(s); scan(); } } catch { /* stream ended */ }
      if (++ended === 2) finish(""); // both streams hit EOF without a URL
    })();
    (async () => {
      try { for await (const c of proc.stderr as ReadableStream<Uint8Array>) { const s = dec.decode(c); err += s; codes?.push(s); scan(); } } catch { /* ended */ }
      if (++ended === 2) finish("");
    })();
    // 60s: OTP/MFA flows need time (phone unlock, SMS delay). The Antigravity CLI sign-in first downloads Google's
    // `agy` binary (omp's managed install), so its URL can take a few minutes on a first run.
    setTimeout(() => finish(""), isRiskGatedLogin(oauthId) ? 240_000 : 60_000);
  }
  return promise;
}
/** Send a device-authorization code to a running broker's stdin (xAI "Grok Build", GitHub device flow, etc.).
 *  The broker prints "Paste the authorization code (or full redirect URL)::" and reads a line from stdin. */
function sendOauthCode(oauthId: string, code: string): { sent: boolean; reason?: string } {
  // A code of a provider, or the address it redirected to, is far shorter.
  if (Buffer.byteLength(code) > 8 * 1024) return { sent: false, reason: "the code is too long" };
  const proc = oauthBrokers.get(oauthId);
  if (!proc) return { sent: false, reason: "no broker running for " + oauthId };
  const sink = proc.stdin; // Bun types this number | FileSink | undefined; the broker spawns with stdin:"pipe" → FileSink
  if (!sink || typeof sink === "number") return { sent: false, reason: "broker stdin is not writable" };
  try { sink.write(new TextEncoder().encode(code.trim() + "\n")); return { sent: true }; }
  // js/stack-trace-exposure: log detail server-side, return a generic reason to the client (goes via json()).
  catch (e) { console.error(`[oauth] send code failed for ${oauthId}:`, e); return { sent: false, reason: "could not send code" }; }
}

// lucid-creator-endpoint v1: import whatever the Private AI Platform dropped in the mailbox while LUCID was closed.
// Per-file fail-soft; a scan failure never blocks the engine from starting.
if (BUILD.creatorBuild && owns("creator")) {
  void scanCreatorEndpointMailbox().then((r) => {
    if (r.imported.length || r.rejected.length) console.log(`[creator] mailbox: imported ${r.imported.join(", ") || "nothing"}; rejected ${r.rejected.map((x) => `${x.file} (${x.reason})`).join("; ") || "nothing"}`);
  }).catch((e) => { console.warn("[creator] mailbox scan failed:", e); });
}

// P-ACCT.2 (ADR-0831): engine start leaves each provider ONE active OAuth account (a login that landed while LUCID
// was closed, or under a broker that never exited, can leave two). acp_backend repeats this before every spawn.
enforceOneActiveAccounts();

import { discoverRaw, skillNamesInUse } from "./skills_data.ts";
import { emitCommandEvent } from "./user_commands.ts";
/** The session of the Rust engine's chat that the recall block was read for. */
let recalledFor = "";
/** For the routes of the Rust engine that ask a model beside the chat: each view is what the route of this engine
 *  reads for the same call (/api/ask-lucid, /api/buddy/suggest, /api/skill-studio/analyze). */
async function sideView(view: SideView, arg: string): Promise<unknown> {
  switch (view) {
    case "session": return backend.currentSessionId() ?? null;
    case "models": {
      await backend.listsThere();
      const info = backend.checkerModelInfo();
      return { ...info, buddy: recommendBuddyModel(info.options, info.current)?.value ?? "", restarts: backend.restartCount };
    }
    case "status": return (rustLanes ?? fleet).status();
    case "goal": return rustLanes ? rustLanes.goal() : fleetGoal.snapshot();
    case "knowledge": return (await retrieveKnowledge({ query: arg, mode: "compiled", k: 4, compiled: { store: await kbStore() } })).items;
    case "sessions": return (await listSessions(undefined, undefined, { spokes: laneSessionNames(), show: true })).sessions;
    case "tail": return sessionMessages(arg, 8);
    case "buddy-tail": return sessionMessages(arg, 6);
    case "transcript": return rustLanes ? (await rustLanes.transcript(arg)).turns : fleet.laneTranscript(arg);
    case "work": return gatherWorkDigest(arg === "today" ? "today" : "week");
    // The block of a question's attached files, or why the question is refused: built and scanned here.
    case "attached": {
      const files = await promptWithAttachments("", JSON.parse(arg));
      return files.ok ? { block: files.block } : { refused: files.error };
    }
  }
}
/** LH-03: the held lane `req` authenticated as, or null. P-TUI.1: a dead TUI's MACs are refused. */
async function laneOf(req: Request, url: URL): Promise<ChannelRequest | null> {
  const channel = await fleet.channels.authenticate(req, url);
  return channel && cliClients.isCli(channel.laneId) && !cliClients.alive(channel.laneId) ? null : channel;
}
const laneMayOpen = (channel: ChannelRequest | null, url: URL): boolean =>
  channel !== null && channelAdmits(channel, url, (laneId) => (rustLanes ?? fleet).owners().find((o) => o.id === laneId)?.sessionId ?? null);

/** Lane requests that the Rust engine answers and still has to have proven, by MAC. */
const proofsOwed = new Map<string, ChannelRequest>();
/** For the browser and preview groups of the Rust engine: whether an agent's tool sent a request, by the same tokens
 *  and lane channels as a request here (the keys stay here), the proof of its answer to a lane, the browser
 *  window's state for the list of processes, and the glow of the preview panel. */
async function browserAndPreview(said: Record<string, unknown>): Promise<unknown> {
  switch (said.op) {
    case "sender": {
      const { method, target, headers, body } = said;
      if (typeof method !== "string" || typeof target !== "string" || typeof body !== "string" || !headers || typeof headers !== "object") return { ok: false };
      const url = new URL(target, `http://127.0.0.1:${ENGINE_PORT}`);
      const req = new Request(url.href, { method, headers: headers as Record<string, string>, ...(method === "GET" || method === "HEAD" ? {} : { body: Buffer.from(body, "base64") }) });
      const lane = await laneOf(req, url);
      const ok = apiAuthorized({ path: url.pathname, headerToken: req.headers.get("x-lucid-token"), queryToken: url.searchParams.get("t"), uiToken: TOKEN, agentToken: AGENT_TOKEN, queryRoutes: QUERY_TOKEN_ROUTES, agentRoutes: AGENT_ROUTES, controllerRoutes: CONTROLLER_ROUTES, controllerAuthorized: false, channelAuthorized: laneMayOpen(lane, url), channelRoutes: CHANNEL_AUTH_ROUTES });
      if (!ok || !lane) return { ok };
      for (const mac of proofsOwed.keys()) { if (proofsOwed.size < 256) break; proofsOwed.delete(mac); }
      proofsOwed.set(lane.mac, lane);
      return { ok, mac: lane.mac };
    }
    case "prove": {
      const { mac, status, digest } = said;
      if (typeof mac !== "string" || typeof status !== "number" || typeof digest !== "string") return { proof: null };
      const lane = proofsOwed.get(mac);
      proofsOwed.delete(mac);
      return { proof: lane ? channelProofOfDigest(lane.key, lane.mac, status, Buffer.from(digest, "hex")) : null };
    }
    case "activity": {
      if (said.kind === "inspect" || said.kind === "act" || said.kind === "screenshot") backend.notePreviewActivity(said.kind);
      return null;
    }
    case "status": {
      const s = (said.status ?? {}) as Record<string, unknown>;
      setBrowserStatus({ active: s.active === true, title: String(s.title ?? ""), url: String(s.url ?? ""), startedAt: typeof s.startedAt === "number" ? s.startedAt : null, shots: typeof s.shots === "number" ? s.shots : 0 });
      return null;
    }
    default: return null;
  }
}

/** What the Rust engine may ask for (internal_routes.ts); null without its token, and in every engine on a port. */
const INTERNAL_CALLS: InternalCalls | null = SOCKET && HANDOFF?.internalToken ? {
  token: HANDOFF.internalToken,
  restartAgent: () => backend.restart(),
  laneChannel: (laneId, key, drop) => fleet.channels.mirrored(laneId, key, drop), // P-FLEET-RS.6: the Rust engine's lanes
  workspaceChanged,
  reloadCredentials: () => { reloadEnv(); applyVaultEnv(); },
  recordBlock,
  authBroker: brokerPlan,
  signInEnded: (oauthId, why) => { recordOauthFailure(oauthId, why); },
  relayHost: (omp) => {
    const hostCommand = lucidHostCommand();
    if (!omp) return { hostCommand, ompBin: null };
    try { return { hostCommand, ompBin: ompBin() }; }
    catch (e) { if (e instanceof StartFolderError) return { hostCommand, ompBin: null, failed: e.message }; throw e; }
  },
  authSeen: () => ({
    current: [chosenModel(), lastChatModel()],
    ...(PREVIOUS_RUN_VERSION && PREVIOUS_RUN_VERSION !== APP_VERSION ? { upgradedFrom: PREVIOUS_RUN_VERSION } : {}),
  }),
  securityEvent: emitSecurityEvent,
  goalBlocked: (b) => backend.goalBlocked(b),
  pdfText: pdfTextReply,
  complete: (system, user, signal) => backend.complete(system, user, { signal }),
  sideView,
  browserAndPreview,
  commandEvent: emitCommandEvent,
  discoverSkills: discoverRaw,
  skillNames: skillNamesInUse,
  prepareAgent: async (workspace) => {
    backend.mayStart();
    enforceOneActiveAccounts();
    const links = Object.entries(process.env).filter((e): e is [string, string] => /^LUCID_\w+_URL$/.test(e[0]) && !!e[1]?.includes(AGENT_TOKEN));
    const img = process.env.LUCID_IMG2THREEJS;
    return { skills: await writeShoppingSkillsOverlay(workspace), env: { ...Object.fromEntries(links), ...(img ? { LUCID_IMG2THREEJS: img } : {}), ...masterSecretRequestEnv() }, mcpServers: mcpServersForAcp() };
  },
  chatPreamble: async (session, creator) => {
    if (session !== recalledFor) { recalledFor = session; await refreshRecall(); } // as at /api/newSession
    return backend.preambleFor(session, creator);
  },
  chatAsk: async (asked, model) => {
    const goal = backend.goalThere(asked.requestId) ?? undefined;
    const text = String(asked.text ?? "");
    if (goal?.own) return { text, shown: text, note: text, goal };
    const answer = await askOfChat(asked, model);
    if ("refused" in answer) return answer;
    if (runningShare().active) { try { runningShare().tapUserTurn(answer.shown, guestName(asked.from)); } catch { /* non-fatal */ } }
    return { ...answer, goal };
  },
  chatStartupModel: (configOptions, remembered) => backend.startupModelFor(configOptions, remembered),
  chatEnded: (turn) => backend.turnEnded(turn),
  chatEvents: (session) => backend.outside.next(session),
  chatAnswer: (id, answer) => backend.outside.answer(id, answer),
  chatSync: (state, done) => { if (!backend.elsewhere) throw new Error("this engine runs the chat itself"); return backend.elsewhere.next(state, done); },
  sessionHeld: (id) => { const l = spokeHolding(id); return l && { laneId: l.laneId, name: l.name, status: l.status }; },
  chatNeeded: () => neededElsewhere() ?? backend.loopRuns(),
  shareState: (state) => outsideShare.set(state),
  shareTaps: (gone) => outsideShare.taps(gone),
  shareContext: (favModels) => {
    collabFavModels = favModelsOf(favModels);
    const options = buildCollabOptions(); // fills collabWsById
    return { session: shareSessionInfo(), posture: sharePosture(), options, workspacePaths: collabWsById };
  },
  // Watched before it is read, with no await between: no event of the lane falls in between.
  shareLane: (laneId) => { outsideShare.watch(laneId); return rustLanes ? rustReplay(rustLanes, laneId) : laneReplay(laneId); },
  shareAct,
  fleetState: (state) => rustLanes?.take(state) ?? false,
  laneHost: rustLaneHost,
  transcribe: async (clip, mime) => { try { return (await transcribeClip(clip, mime)).text; } catch { return ""; } },
  shareAudit: recordCollabAudit,
  chatFolders: (given) => {
    if (process.platform !== "win32" || managedSandboxFoldersLocked(managedConfig().config)) return { rx: [], rw: [] };
    const plan = verifiedMxcFolders(repoAsset("bin", "lucid-appcontainer.exe"), { grantRx: given.rx, grantRw: given.rw, skipped: [] });
    return { rx: plan.grantRx, rw: plan.grantRw };
  },
  chatFolderGranted: (path, mode, reason) => approveFolder({ path, mode, reason, at: new Date().toISOString() }),
  isUsageLimit: matchesUsageLimitText,
  currentSession: () => { const sessionId = backend.currentSessionId() ?? null; return { sessionId, stored: backend.hadPrompt() || !!sessionPathById(sessionId), ui: backend.uiMode(), notes: waitingNotes("master") }; },
  chatNote: ({ text, guest }) => {
    if (guest) backend.guestSpoke();
    if (!addInterject("master", text, undefined, guest).ok) backend.tellNext("A message that waited for the agent was lost when another part of LUCID took over the chat. Send it again.");
  },
  cloneRepo: (url) => cloneRepo(url),
  liveSessions: () => ({
    appVersion: APP_VERSION,
    sessionId: backend.currentSessionId() ?? null,
    busy: backend.switchBlocker() !== null,
    driven: (rustLanes ?? fleet).promotedLane()?.sessionId ?? null,
    lanes: (rustLanes ?? fleet).owners().map(({ id, name, sessionId, status }) => ({ id, name, sessionId, status })),
  }),
  heldSessions: async (id, release) => {
    const holder = (id && spokeHolding(id)?.name) || null;
    if (release && !holder && backend.currentSessionId() === id) {
      await backend.newSession().catch(() => {});
      publishOwnSessions(); // the deleted id is not held any more
    }
    return { holder, own: [...ownSessionIds()], elsewhere: [...otherEnginesSessions()], spokes: [...laneSessionNames().keys()] };
  },
  pluginState: async ({ mcp }) => {
    if (replacePluginMcp(mcp)) backend.restart();
    return null;
  },
  sessionSteps: (sessionId, userTotal) => { syncStepTurns(sessionId, userTotal); return readTurnSteps(sessionId); },
  busy: () => backend.folderBusy()
    ?? ((rustLanes ?? fleet).sessionsView().some((l) => l.running) ? "an agent is working" : null)
    ?? (jobScheduler.running().length ? "a scheduled job is running" : null)
    ?? (relayInstallRunning() ? "the browser relay is being installed" : null)
    ?? (importJobStatus()?.state === "running" || kbIngestJobStatus()?.state === "running" ? "an import is running" : null)
    ?? (groomRunning() ? "a knowledge graph is being groomed" : null)
    ?? (programsRunning() ? "a render is running" : null),
} : null;

// P-PORTGUARD.2: the bind is the engine's first load-bearing act, and it CAN fail - something else may
// already hold the port (in the field: this app's own orphaned engine). Unguarded, Bun's throw escaped
// module evaluation and engine.log got a bare "[Uncaught Exception] ... Is port 5319 in use?" stack while
// the window sat behind a dialog blaming the install. Catch it, say what happened in one line a human can
// act on, and exit with ENGINE_EXIT_PORT_BUSY so main names the owning process instead of guessing.
// The body stays at its original indentation on purpose: the wrapper is 4 lines, not a 3300-line reflow.
const server = startEngineServer();
recoverHalfMoves(currentWorkspace()); // P-GOAL.15: finish report moves that stopped half way, once, at start
function startEngineServer() {
// Bun reads idleTimeout with a socket file too; its types leave it out, hence the cast.
const where = (SOCKET ? { unix: SOCKET } : { port: PORT, hostname: "127.0.0.1" }) as { port: number; hostname: string };
try {
return Bun.serve({
  ...where, // H1 (ADR-0022): loopback only, as this control plane handles keys/passphrases.
  // ADR-0305 invariant: the window only renders the nonce-verified LOOPBACK engine; this bind is load-bearing.
  // On a socket file there is none: Bun 1.4.4 ignores srv.timeout() there, which routes below use to answer late. The
  // program in front, the only client there, has limits of its own.
  idleTimeout: SOCKET ? 0 : 60,
  // LH-03 (ADR-0544 as amended): a request whose MAC verifies under a held lane's channel key (fresh time, new nonce)
  // is that lane's; its reply, whatever it is, carries the proof the lane's side checks. Every other reply passes
  // through untouched. The handler body below keeps its indentation (same reason as the bind wrapper).
  async fetch(req, srv) { const channel = await laneOf(req, new URL(req.url)); /* LH-03; ADR-0826 amendment 3: held lanes and contained child lanes */ const reply = await withSettingsSaved(async (): Promise<Response> => {
    const url = new URL(req.url);
    const p = url.pathname;
    let ctrlPairing: Pairing | null = null;
    // H2 (ADR-0022): reject anything a web page or DNS-rebind could forge against
    // the fixed local port (foreign Host/Origin, or a non-JSON state-changing body).
    // ADR-0538: PORT=0 binds an ephemeral port, so the Host a client must use is the bound one.
    // Behind a public port, Host and Origin must name that one.
    if (!isAllowedRequest(reqShape(req), PUBLIC_PORT ?? srv.port ?? PORT)) return new Response("forbidden", { status: 403 });
    // P-TUI.1: /api/cli/attach takes the UI token in the x-lucid-token header ONLY (no ?t=, no agent token, no
    // controller, no channel) and refuses anything a browser sent (Origin or Sec-Fetch-*), same-host included.
    // ADR-R012 point 10: /api/tui/attach is the route's earlier path, answered until the TypeScript launcher is gone.
    if (p === "/api/cli/attach" || p === "/api/tui/attach") {
      if (!cliAttachRequestOk(req) || !tokenValid(req.headers.get("x-lucid-token"), TOKEN) || url.searchParams.has("t")) return new Response("forbidden", { status: 403 });
      const body = await req.json().catch(() => null) as { pid?: unknown; clientId?: unknown } | null;
      if (req.method === "POST") {
        if (cliStopping) return Response.json({ ok: false, error: "engine is stopping" }, { status: 503 });
        const r = await cliClients.attach(body?.pid);
        if ("error" in r) return Response.json({ ok: false, error: r.error }, { status: r.status });
        // The stop was decided while the start time was read: hand nothing out.
        if (cliStopping) { cliClients.detach(r.clientId); return Response.json({ ok: false, error: "engine is stopping" }, { status: 503 }); }
        return Response.json(r);
      }
      if (req.method === "DELETE") return cliClients.detach(body?.clientId) ? Response.json({ ok: true, remaining: cliClients.size }) : Response.json({ ok: false, error: "unknown client" }, { status: 404 });
      return new Response("method not allowed", { status: 405 });
    }
    if (p === SETTINGS_CHANGE_ROUTE) return await settingsRoute(req) ?? new Response("not found", { status: 404 }); // its own token
    const internal = await handleInternal(req, p, INTERNAL_CALLS); if (internal) return internal; // its own token, on the socket file only
    const fromRust = INTERNAL_CALLS !== null && tokenValid(req.headers.get(INTERNAL_HEADER), INTERNAL_CALLS.token);
    // The agent of the chat that the Rust engine runs, which has a token of that engine. It opens what AGENT_TOKEN opens, by the token that engine checked.
    const fromChat = fromRust && req.headers.get(AGENT_HEADER) === "chat";
    // ADR-0024: the sensitive /api surface additionally requires the per-launch token (carried by
    // the renderer from the injected HTML). /api/health is exempt — main.ts polls it before the
    // page (and thus the token) exists, and it returns no data. Static assets/HTML aren't /api/*.
    // P-PREVIEW.4b (ADR-0096): `/api/preview/serve` is loaded via an <iframe src> (so the previewed app's
    // OWN CSP applies instead of the renderer's strict inherited one). An iframe `src` GET cannot send a
    // custom header, so this ONE endpoint also accepts the per-launch token as a `?t=` query param — same
    // token, still behind the loopback (H1) + Origin/Host/CSRF (H2) gate above. Every other /api needs the header.
    // Security review SECRET-INTAKE-REQUESTER-SPOOF: /api/secret/request takes only a requester token in
    // the header (the master's own, never AGENT_TOKEN or a `?t=`), which handleSecretRoutes checks itself.
    if (p.startsWith("/api/") && p !== "/api/health" && p !== SECRET_AGENT_ROUTE) {
      // `/api/preview/serve` (iframe src) and `/api/preview/shot` (fetched by the omp subprocess, which
      // inherits a ready URL incl. the token via LUCID_PREVIEW_SHOT_URL) can't set a header, so they also
      // accept the per-launch token as a `?t=` query param — same token, still behind the H1/H2 gate above.
      // ADR-0220: /api/kb/retrieve is also called by the omp subprocess's `knowledge_search` tool (via the
      // token'd LUCID_KB_RETRIEVE_URL it inherits), which can't set a header — accept the `?t=` token for it too.
      // P-FLEET.L1: /api/fleet/status is also fetched by the omp subprocess's fleet_status tool (via the
      // token'd LUCID_FLEET_STATUS_URL it inherits), which can't set a header - accept the ?t= token too.
      // P-INTERJECT.1: /api/interject/pending is drained by the omp child's interject_extension (via the
      // token'd LUCID_INTERJECT_URL it inherits), which can't set a header - accept the ?t= token too.
      // P-BROWSER.1 (wave 2): /api/browser/{open,capture,scroll,close,shot} are called by the omp child's
      // browser_* tools (via the token'd LUCID_BROWSER_URL it inherits), same ?t= convention. The two
      // main-process endpoints (/commands, /result) and the status push stay header-only: main MINTED the
      // token (LUCID_MAIN_TOKEN) and sends it as x-lucid-token on every poll.
      // P-SANDBOX.15 (ADR-0396): the agent's token (AGENT_TOKEN) opens AGENT_ROUTES only; TOKEN opens all.
      // P-CTRL.2 (ADR-0438): a paired controller's token (header only) opens CONTROLLER_ROUTES and nothing else.
      const headerToken = req.headers.get("x-lucid-token");
      ctrlPairing = CONTROLLER_ROUTES.has(p) && !tokenValid(headerToken, TOKEN) ? await controllerDeps.store.verify(headerToken) : null;
      // LH-03 (ADR-0544 as amended): a request that authenticated as a held lane (above) opens CHANNEL_AUTH_ROUTES,
      // and only where every speaker it names is that lane (a beat's session is the omp session the lane runs).
      const channelAuthorized = laneMayOpen(channel, url);
      const authorized = apiAuthorized({ path: p, headerToken, queryToken: frameTickets && await frameTickets.admits(url) ? TOKEN : url.searchParams.get("t"), uiToken: TOKEN, agentToken: fromChat ? url.searchParams.get("t") ?? "" : AGENT_TOKEN, queryRoutes: QUERY_TOKEN_ROUTES, agentRoutes: AGENT_ROUTES, controllerRoutes: CONTROLLER_ROUTES, controllerAuthorized: ctrlPairing !== null, channelAuthorized, channelRoutes: CHANNEL_AUTH_ROUTES });
      if (!authorized) return new Response("forbidden", { status: 403 });
      if (isUiHeartbeat(p, tokenValid(headerToken, TOKEN), req.headers.get(CLI_CLIENT_HEADER))) uiSeenAt = Date.now();
    }
    const refused = refusedRequest(req.method, p, fromRust); if (refused) return notOwnerReply(refused);
    try {
      if (frameTickets && p === "/api/frame-ticket" && req.method === "POST") {
        const b = await readBody<{ ticket?: unknown; address?: unknown }>(req);
        return json({ ok: frameTickets.register(b.ticket, b.address) });
      }
      if (p.startsWith("/api/controller/")) return await handleController(req, p, ctrlPairing, controllerDeps);
      if (p === "/api/remote-spokes" || p.startsWith("/api/remote-spokes/")) {
        srv.timeout(req, 0); // a recall pages the journal over the relay, and a decision may wait on a presence gesture
        return await handleRemoteSpokes(req, p, remoteSpokesDeps);
      }
      const vr = await handleVaultRoutes(req, p, { uiToken: TOKEN }); if (vr) return vr; // P-VAULT-V2.1 (ADR-0474)
      const vb = await handleVaultBackupRoutes(req, p, { uiToken: TOKEN }); if (vb) return vb; // P-VAULT-UI.1 (ADR-0475)
      if (p.startsWith("/api/git-ai/")) { srv.timeout(req, 0); const ga = await handleGitAiRoute(req, p, gitAi); if (ga) return ga; } // P-GITAI.1 (ADR-0783): UI token only; a hook or a draft can outlast the idle timeout
      // P-SESSXFER.1 (ADR-0682): history export/import, UI token only (not in AGENT_ROUTES). A lane's sessions are
      // every session the ledger says it ran plus the one it holds now.
      const sx = await handleSessionTransferRoutes(req, p, {
        uiToken: TOKEN,
        holdOpen: (r) => srv.timeout(r, 0), // scanning a whole project's history can outlast the idle timeout
        lanes: () => (rustLanes ?? fleet).owners(),
        laneSessionIds: (laneId) => {
          const ids = new Set(readLaneLedger().filter((r) => r.laneId === laneId).map((r) => r.sessionId));
          const held = (rustLanes ?? fleet).owners().find((l) => l.id === laneId)?.sessionId;
          if (held) ids.add(held);
          return [...ids];
        },
      });
      if (sx) return sx;
      const ma = await handleMarketAuthRoutes(req, p, { uiToken: TOKEN }); if (ma) return ma; // P-MARKET.AUTH2 (ADR-0684)
      const attnr = await handleAttentionRoutes(req, p, { uiToken: TOKEN, center: attention, viewing: () => (rustLanes ?? fleet).promotedLane()?.id ?? null, prefs: () => uiPrefs()[ATTENTION_PREFS_KEY] }); if (attnr) return attnr; // P-ATTN.1 (ADR-0781)
      const sr = await handleSecretRoutes(req, p, { uiToken: TOKEN, srv, emit: (r) => backend.requestSecretDialog(r), destinations: { upsert: upsertVaultDestination } }); if (sr) return sr; // P-SECRET-INTAKE.1 (ADR-0476)
      if (p === "/app.js") {
        const { js } = await bundleApp();
        return new Response(js, { headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "no-store" } });
      }
      // Design suite: the editor's same-origin module worker (`new Worker("/design_worker.js", { type: "module" })`).
      if (p === "/design_worker.js") {
        const js = await bundleDesignWorker();
        if (js === null) return new Response("// design worker build failed", { status: 500, headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "no-store" } });
        return new Response(js, { headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "no-store" } });
      }
      // P-AVATAR.2a: split chunks (lazy three.js). A miss after a server restart rebuilds once - the
      // entry the browser holds references the chunk names of ITS build, and bundleApp repopulates them.
      if (/^\/chunk-[\w-]+\.js$/.test(p)) {
        if (!appChunks.has(p)) await bundleApp();
        const chunk = appChunks.get(p);
        if (chunk) return new Response(chunk, { headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "no-store" } });
        return new Response("// stale chunk - reload", { status: 404, headers: { "content-type": "text/javascript" } });
      }
      // P-IDE.4 (ADR-0029): serve the vendored Monaco editor (AMD min build) from node_modules so it's
      // local/airgap-clean without committing ~16MB. The read-only viewer runs Monaco on the main thread
      // (no language-service worker). This route reads from THIS server's dir (resources/repo/desktop in
      // a packaged build), so the bundle MUST keep desktop/node_modules/monaco-editor/min — the repo
      // extraResources filter re-includes it past the desktop/node_modules exclusion (electron-builder
      // applies filters in order). The app.asar `files` copy is unreachable from here. Without the
      // re-include this 404s in the installed app (the editor never loads) while working in dev.
      // P-IDE.6: serve a SAME-ORIGIN worker bootstrap so Monaco's language-service workers run under
      // the strict `worker-src 'self'` CSP. Monaco's own getWorker wraps the language worker in a blob:
      // URL (which the CSP — and a locked-down browser — block). This is the same idea, but same-origin:
      // set MonacoEnvironment.baseUrl inside the worker, then importScripts the real (self-contained,
      // classic) language worker. `script-src 'self'` permits the same-origin importScripts.
      if (p === "/vendor/monaco-worker.js") {
        const label = url.searchParams.get("label") ?? "";
        const key = label === "typescript" || label === "javascript" ? "ts"
          : label === "json" ? "json"
          : label === "css" || label === "scss" || label === "less" ? "css"
          : label === "html" || label === "handlebars" || label === "razor" ? "html"
          : "editor";
        let asset = "";
        try {
          const dir = join(DESKTOP_DIR, "node_modules", "monaco-editor", "min", "vs", "assets");
          const re = new RegExp(`^${key}\\.worker-.*\\.js$`);
          for (const f of readdirSync(dir)) if (re.test(f)) { asset = `assets/${f}`; break; }
        } catch { /* no assets dir */ }
        const body = asset
          ? `self.MonacoEnvironment={baseUrl:self.location.origin+"/vendor/monaco/"};importScripts(self.location.origin+"/vendor/monaco/${asset}");`
          : "/* monaco worker asset not found */";
        return new Response(body, { headers: { "content-type": "text/javascript; charset=utf-8", "cache-control": "no-store" } });
      }
      if (p.startsWith("/vendor/monaco/")) {
        const base = join(DESKTOP_DIR, "node_modules", "monaco-editor", "min", "vs");
        const target = join(base, p.slice("/vendor/monaco/".length));
        if (!pathWithin(base, target)) return new Response("forbidden", { status: 403 }); // no path traversal
        const f = Bun.file(target);
        if (await f.exists()) {
          const ext = target.slice(target.lastIndexOf("."));
          return new Response(f, { headers: { "content-type": (CT[ext] ?? "application/octet-stream") + "; charset=utf-8", "cache-control": "max-age=86400" } });
        }
        return new Response("not found", { status: 404 });
      }
      // Security snapshot + the GUI-owned LIVE gate blocks (ADR-0019 C). Live blocks are merged
      // in even when the DuckDB snapshot is null, so a fresh machine still shows quarantines.
      if (p === "/api/security") {
        const snap = await securitySnapshotMemo(); // memoized + single-flight (P-PERF.3); live/sandbox/acks stay fresh (in-memory, cheap)
        // P-SANDBOX.8: the standing directory grants ride the sandbox slice so the panel lists them with Revoke.
        return json({ ok: true, data: { ...(snap ?? {}), live: liveBlocks(), sandbox: { ...sandboxStatus(), grants: sandboxGrantsView(), control: sandboxControlNow(), runtimeFolders: sandboxRuntimeFoldersNow() }, acks: ackView() } });
      }
      // P-SANDBOX.8: the omp child's sandbox_grant_dir tool claims a user-approved directory grant.
      // Defense in depth over the dialog: win32 + bundled helper + an EXISTING directory + a FRESH
      // one-shot approval acp_backend parked for exactly this {path,mode} — anything else applies
      // nothing (fail-closed). On success the helper stamps the ACE and the grant is recorded for the
      // Security panel (listed, revocable). Every outcome is a legible verdict for the agent.
      if (p === "/api/sandbox/grant" && req.method === "POST") {
        const b = await readBody<{ path?: unknown; mode?: unknown; reason?: unknown }>(req);
        const dirPath = String(b.path ?? "").trim();
        const mode: GrantMode = b.mode === "read-write" ? "rw" : "rx";
        const reason = String(b.reason ?? "").slice(0, 200);
        const deny = (why: string) => {
          console.error(`[sandbox-grant] refused: ${why} · ${mode} ${dirPath || "(no path)"}`);
          return json({ ok: true, data: { granted: false, detail: why } });
        };
        if (process.platform !== "win32") return deny("directory grants are Windows-only (AppContainer ACEs)");
        const helper = repoAsset("bin", "lucid-appcontainer.exe");
        if (!existsSync(helper)) return deny("the bundled lucid-appcontainer helper is missing");
        // ADR-0827: no ACE without a row in the engine store the panel lists and revokes.
        if (!grantsFile()) return deny(NO_GRANT_STORE);
        // ADR-0824: the same breadth rules as the Security panel's own picker (drive roots, home, OS folders, UNC).
        const refused = refuseGrantPath(dirPath, homedir(), engineDataRoot());
        if (refused) return deny(refused);
        // P-SANDBOX.14 (ADR-0394): managed policy owns the folder list (checked before the one-shot claim).
        if (managedSandboxFoldersLocked(managedConfig().config)) return deny("your organization manages which folders the sandbox can reach");
        // ONE-SHOT claim from engine memory (never the agent-writable JSON, ADR-0824): any attempt consumes
        // the parked approval; only a fresh exact match proceeds.
        const claim = claimFolder(dirPath, mode, Date.now());
        if (!claim.ok) return deny(`no matching user approval (${claim.reason ?? "unknown"}) - ask again so the user sees the dialog`);
        try { if (!statSync(dirPath).isDirectory()) return deny("not a directory"); }
        catch { return deny("folder is missing or inaccessible"); }
        const applied = applyGrantAce(helper, mode, dirPath);
        emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: applied.ok ? "allow" : "block", severity: "medium", tool: "sandbox_grant_dir", reason: `${applied.ok ? "acl granted" : `acl grant failed: ${applied.detail}`} · ${mode} ${dirPath}`.slice(0, 200) });
        if (!applied.ok) return deny(`the ACL grant did not apply: ${applied.detail}`);
        saveGrants(addGrant(loadGrants(), { path: dirPath, mode, grantedAt: new Date().toISOString(), reason }));
        console.log(`[sandbox-grant] granted ${mode} on ${dirPath}${reason ? ` (${reason})` : ""}`);
        return json({ ok: true, data: { granted: true, detail: `granted ${mode === "rw" ? "read-write" : "read-only"} access to ${dirPath} until revoked in Security (${applied.detail}). Restart affected MXC agents to use it.` } });
      }
      // P-SANDBOX.17 (ADR-0399): the contained agent's git. Git for Windows cannot start inside the
      // AppContainer, so its shim asks the engine to run the real git as the user. git_broker.ts owns
      // every check (subcommand + option allowlist, workspace-confined paths, validated and held repo
      // config, forced overrides, network through the egress proxy); every call is audited.
      if (p === "/api/git/exec" && req.method === "POST") {
        const b = await readBody<{ args?: unknown; cwd?: unknown; target?: unknown }>(req);
        const args = Array.isArray(b.args) ? b.args.map(String) : [];
        const cmdDir = gitCmdDir();
        // P-OWN.1: the shim names its session; a shim that names none is gated as "unknown", which owns
        // nothing, so any sweep over another session's dirty files is refused (fail-closed on identity).
        const gateTarget = String(b.target ?? "").trim() || "unknown";
        // P-SANDBOX.21 (ADR-0826 amendment 2): a lane's call (it authenticated on the lane's channel) is confined to that
        // lane's own folder, the one its sandbox grants, not to the main workspace. Amendment 3: and to the worktree the
        // engine created for it; a call with the agent token that names a lane as its target is refused.
        const gitCwd = String(b.cwd ?? "");
        const speaker = channel?.laneId ?? gateTarget, theirs = rustLanes ? await rustLanes.gitScope(speaker) : null;
        const scope = brokerScope({ laneId: channel?.laneId ?? null, target: gateTarget, cwd: gitCwd }, (laneId) => !rustLanes ? fleet.laneGitScope(laneId) : laneId === speaker ? theirs : null, currentWorkspace());
        const r = !scope.ok ? refusedGitCall(args, scope.reason) : await runBrokeredGit({ args, cwd: gitCwd }, {
          workspace: scope.workspace, worktree: scope.worktree, gitExe: cmdDir ? join(cmdDir, "git.exe") : null, proxyUrl: runningEgressProxyUrl(),
          sweepGate: async (command, cwd) => { const d = await checkouts.gate(gateTarget, cwd, command); return d.block ? d.reason ?? "refused by the checkout gate" : null; },
        });
        emitSecurityEvent({ category: "exec", type: "git_broker", decision: r.refused ? "block" : "allow", severity: r.refused ? "medium" : "info", tool: "git", reason: `${r.sub || "(none)"}${r.refused ? ` refused: ${r.refused}` : ` exit ${r.code}`}`.slice(0, 200) });
        return json({ ok: true, data: { code: r.code, stdout: Buffer.from(r.stdout).toString("base64"), stderr: Buffer.from(r.stderr, "utf8").toString("base64") } });
      }
      // P-SANDBOX.12 (ADR-0390): the Security panel's sandbox switch. Off is a LUCID setting (no admin);
      // On registers the loopback exemption behind UAC when it is missing; "unregister" removes it. Every
      // change is audited, and the agent is restarted so the next spawn takes the new posture.
      // P-MXC.1 (ADR-0441 decision 5): the operator's one elevated step for the MXC executor. The steps come
      // from the LIVE view (what --probe still recommends, plus the loopback exemption when a network-on
      // session needs it); they run behind one UAC prompt, and the truth is re-read afterwards. Audited; the
      // agent restarts so the next spawn takes the new posture.
      if (p === "/api/security/mxc/prepare" && req.method === "POST") {
        const before = sandboxControlNow();
        const steps = mxcHostPrepSteps(before);
        if (!steps) return json({ ok: true, data: { changed: false, detail: before.mxc?.staged ? "the host is already prepared" : "the MXC executor is not staged on this host" } });
        const m = mxcHost({ resourcesPath: process.env.LUCID_RESOURCES || undefined });
        if (!m.host) return json({ ok: true, data: { changed: false, detail: m.reason } });
        const launched = runMxcHostPrepElevated(m.executors.prep, steps, m.executors.prepSha256);
        resetMxcProbeCache(); resetLoopbackExemptCache();
        const after = sandboxControlNow();
        const remaining = mxcHostPrepSteps(after);
        // P-SANDBOX.WIN1: the re-read state decides; a failed boot-task registration (script exit 5) leaves the
        // host prepared for this boot, so it still counts as changed, and the detail says the task is missing.
        const changed = !remaining && (launched || !!steps.bootTask);
        const detail = changed
          ? `the host is prepared${steps.bootTask ? (after.mxc?.bootTask ? " and the NUL step re-runs at every boot" : " but the boot task could not be confirmed, so the NUL step may be needed again after a restart") : ""} - the agent restarts inside the MXC container`
          : !launched ? "the administrator prompt was declined or a step failed - nothing changed"
          : `the prompt ran but the host still needs: ${[remaining?.systemDrive && "prepare-system-drive", remaining?.nullDevice && "prepare-null-device", remaining?.loopback && "the loopback exemption"].filter(Boolean).join(", ")}`;
        emitSecurityEvent({ category: "approval", type: "sandbox_host_prep", decision: changed ? "allow" : "block", severity: "medium", tool: "wxc-host-prep", reason: detail.slice(0, 200) });
        if (changed) backend.restart();
        return json({ ok: true, data: { changed, detail } });
      }
      if (p === "/api/security/sandbox/mode" && req.method === "POST") {
        const b = await readBody<{ mode?: unknown }>(req);
        const mode = String(b.mode ?? "");
        if (mode !== "off" && mode !== "auto" && mode !== "unregister") return json({ ok: true, data: { changed: false, detail: "unknown mode" } });
        const helper = repoAsset("bin", "lucid-appcontainer.exe");
        const plan = planModeChange({ mode } as ModeRequest, sandboxControlNow());
        let changed = false;
        let detail = "";
        if (plan.action === "refuse") detail = plan.reason;
        else if (plan.action === "set-off") { setSandboxWindowsMode("off"); await settingsSaved(); changed = true; detail = "the sandbox is off - the agent restarts as the disclosed passthrough"; }
        else if (plan.action === "unregister") {
          const launched = setLoopbackRegistrationElevated(helper, false);
          resetLoopbackExemptCache();
          changed = launched && !loopbackExempted();
          detail = changed ? "the sandbox's Windows loopback registration was removed" : launched ? "the helper ran but the registration is still present" : "the administrator prompt was declined";
        } else {
          if (plan.registerFirst) {
            const launched = setLoopbackRegistrationElevated(helper, true);
            resetLoopbackExemptCache();
            if (!launched || !loopbackExempted()) detail = launched ? "the helper ran but Windows still lists no loopback exemption" : "the administrator prompt was declined - the sandbox stays off";
          }
          if (!detail) { setSandboxWindowsMode("auto"); await settingsSaved(); changed = true; detail = "the sandbox is on - the agent restarts inside the AppContainer if its runtime boots there"; }
        }
        emitSecurityEvent({ category: "approval", type: "sandbox_mode", decision: changed ? "allow" : "block", severity: "medium", tool: "sandbox_mode", reason: `${mode}: ${detail}`.slice(0, 200) });
        console.log(`[sandbox] panel request ${mode}: ${detail}`);
        if (changed && mode !== "unregister") backend.restart();
        return json({ ok: true, data: { changed, detail, control: sandboxControlNow() } });
      }
      // P-SANDBOX.13 (ADR-0391): the user adds a folder from the Security panel. The PATH NEVER COMES FROM
      // THE CALLER: the engine opens the native Explorer dialog itself and grants only what a person picks
      // there, so nothing holding the loopback token (the agent included) can name a folder to grant.
      if (p === "/api/security/sandbox-grant/add" && req.method === "POST") {
        const b = await readBody<{ mode?: unknown }>(req);
        const mode: GrantMode = b.mode === "rw" ? "rw" : "rx";
        // P-SANDBOX.14 (ADR-0394): refused before any dialog opens when policy owns the folder list.
        const refusedAdd = refuseUserFolderAdd(sandboxControlNow()) ?? (grantsFile() ? null : NO_GRANT_STORE); // ADR-0827
        if (refusedAdd) return json({ ok: true, data: { added: false, detail: refusedAdd } });
        // P-SANDBOX.13b (ADR-0393): helperFallback opens the shell's folder dialog through the bundled helper
        // when PowerShell's Constrained Language Mode (Smart App Control / WDAC) refuses the scripted picker.
        const picked = await pickFolderNative({ title: `Give the LUCID sandbox ${mode === "rw" ? "read-write" : "read-only"} access to a folder`, buttonLabel: mode === "rw" ? "Allow read-write" : "Allow read-only", helperFallback: repoAsset("bin", "lucid-appcontainer.exe") });
        if (!picked.supported) return json({ ok: true, data: { added: false, detail: `no folder dialog could open: ${picked.reason ?? "unknown cause"}` } });
        if (!picked.path) return json({ ok: true, data: { added: false, cancelled: true, detail: "cancelled" } });
        const refused = refuseGrantPath(picked.path, homedir(), engineDataRoot());
        if (refused) return json({ ok: true, data: { added: false, detail: refused } });
        const helper = repoAsset("bin", "lucid-appcontainer.exe");
        const applied = applyGrantAce(helper, mode, picked.path);
        emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: applied.ok ? "allow" : "block", severity: "medium", tool: "sandbox_panel", reason: `${applied.ok ? "acl granted by the user" : `acl grant failed: ${applied.detail}`} · ${mode} ${picked.path}`.slice(0, 200) });
        if (!applied.ok) return json({ ok: true, data: { added: false, detail: `the permission did not apply: ${applied.detail}` } });
        saveGrants(addGrant(loadGrants(), { path: picked.path, mode, grantedAt: new Date().toISOString(), reason: "added by you in the Security panel" }));
        console.log(`[sandbox-grant] user added ${mode} on ${picked.path}`);
        return json({ ok: true, data: { added: true, path: picked.path, detail: `${mode === "rw" ? "Read-write" : "Read-only"} access saved for ${picked.path}. Restart affected MXC agents to use it.` } });
      }
      // P-SANDBOX.8: revoke one standing directory grant from the Security panel. The record leaves the
      // list ONLY when the helper's `--revoke-acl` succeeded: a failed revoke keeps the row visible
      // (an ACE that persists while the panel forgets it would be invisible standing access). ADR-0827: an
      // unconfirmed row is revoked the same way (revokeSavedGrant), since its folder may still carry an ACE.
      if (p === "/api/security/sandbox-grant/revoke" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        const dirPath = String(b.path ?? "").trim();
        if (!dirPath) return json({ ok: true, data: { revoked: false, detail: "no path" } });
        const helper = process.platform === "win32" ? repoAsset("bin", "lucid-appcontainer.exe") : "";
        if (!helper || !existsSync(helper)) return json({ ok: true, data: { revoked: false, detail: "the bundled lucid-appcontainer helper is missing - cannot remove the ACE" } });
        const r = revokeSavedGrant(dirPath, (path) => revokeGrantAce(helper, path));
        emitSecurityEvent({ category: "approval", type: "sandbox_grant_revoke", decision: r.ok ? "allow" : "block", severity: "medium", tool: "sandbox_grant_dir", reason: `${r.ok ? "acl revoked" : `revoke failed: ${r.detail}`} · ${dirPath}`.slice(0, 200) });
        if (r.ok) console.log(`[sandbox-grant] revoked ${dirPath}`);
        else console.error(`[sandbox-grant] revoke failed for ${dirPath}: ${r.detail}`);
        return json({ ok: true, data: { revoked: r.ok, detail: r.detail } });
      }
      // Audited fail-closed override: release one quarantined call (ADR-0019 C).
      if (p === "/api/security/approve" && req.method === "POST") { const b = await readBody<{ id?: unknown }>(req); return json({ ok: true, data: approveBlock(String(b.id ?? "")) }); }
      if (p === "/api/security/dismiss" && req.method === "POST") { const b = await readBody<{ id?: unknown }>(req); return json({ ok: true, data: dismissBlock(String(b.id ?? "")) }); }
      // Bulk acknowledge: same acknowledge-without-release for the whole active queue (releases NOTHING).
      if (p === "/api/security/dismiss-all" && req.method === "POST") return json({ ok: true, data: dismissAllBlocks() });
      // P-SECACK.1 (ADR-0170): mark DB-backed security rows reviewed. GUI-owned ack ledger ONLY -
      // the provenance DB is never written and nothing is released; rows just leave the active view.
      if (p === "/api/security/ack" && req.method === "POST") {
        const b = await readBody<{ ids?: unknown; findings?: unknown }>(req);
        const ids = Array.isArray(b.ids) ? b.ids.map((x) => String(x)).filter((x) => x.trim()) : [];
        for (const id of ids) ackArtifact(id);
        let findingsSeen: number | null = null;
        if (b.findings === true) {
          // Server-side total - the watermark comes from what the DB says NOW, never a stale client count.
          const snap = await securitySnapshot();
          findingsSeen = ackFindings((snap?.findings ?? []).reduce((a, r) => a + Number(r.n ?? 0), 0));
        }
        return json({ ok: true, data: { acked: ids.length, findingsSeen } });
      }
      // Anchor the snapshot to the ACTIVE chat session (its on-disk transcript) so the Context window
      // + Prompt-cache gauges reflect the live conversation; fall back to findSession's cwd match only
      // when there's no active session yet (fresh launch).
      if (p === "/api/memory") return json({ ok: true, data: await memorySnapshotMemo(sessionPathById(backend.currentSessionId())) }); // P-PERF.3 memo
      // P-MCP.1 (ADR-0020): MCP server registry. The hub does auth + config assembly only; omp owns
      // the MCP transport (configs ride session/new.mcpServers). Changes respawn omp to apply. The
      // list NEVER returns raw tokens (masked status only — like provider keys).
      if (p === "/api/mcp") {
        if (req.method === "POST") {
          const b = await readBody<{ id?: string; name?: unknown; transport?: unknown; url?: unknown; token?: unknown; enabled?: boolean }>(req);
          const e = upsertMcpServer({ id: b.id, name: String(b.name ?? ""), transport: b.transport === "sse" ? "sse" : "http", url: String(b.url ?? ""), token: b.token != null ? String(b.token) : undefined, enabled: b.enabled });
          await settingsSaved();
          backend.restart(); // omp re-reads mcpServers on the next session
          return json({ ok: true, data: { id: e.id, name: e.name, transport: e.transport, url: e.url, enabled: e.enabled, hasToken: !!e.token } });
        }
        return json({ ok: true, data: listMcpServers().map((e) => ({ id: e.id, name: e.name, transport: e.transport, url: e.url, enabled: e.enabled, hasToken: !!e.token, tokenLast4: e.token ? e.token.slice(-4) : undefined })) });
      }
      if (p === "/api/mcp/remove" && req.method === "POST") { const b = await readBody<{ id?: unknown }>(req); removeMcpServer(String(b.id ?? "")); await settingsSaved(); backend.restart(); return json({ ok: true }); }
      if (p === "/api/mcp/toggle" && req.method === "POST") { const b = await readBody<{ id?: unknown; enabled?: unknown }>(req); setMcpServerEnabled(String(b.id ?? ""), !!b.enabled); await settingsSaved(); backend.restart(); return json({ ok: true }); }
      // P-AGENTFW.2 (ADR-0149): remote ACP agent (hermes/openclaw) connections the firewall proxies to. The
      // registry stores command/args (NOT secrets — prefer --token-file); a change respawns omp so enabled
      // connections attach as `agentfw-*` MCP servers on the next session.
      if (p === "/api/agents") {
        if (req.method === "POST") {
          const b = await readBody<{ id?: string; name?: unknown; kind?: unknown; command?: unknown; args?: unknown; cwd?: unknown; remoteUrl?: unknown; permissionPolicy?: unknown; enabled?: boolean }>(req);
          const kind = b.kind === "hermes" || b.kind === "openclaw" ? b.kind : "acp";
          const args = Array.isArray(b.args) ? b.args.map((a) => String(a)) : typeof b.args === "string" ? b.args.split(/\s+/).filter(Boolean) : [];
          const e = upsertRemoteAgent({ id: b.id, name: String(b.name ?? ""), kind, command: String(b.command ?? ""), args, cwd: b.cwd != null ? String(b.cwd) : undefined, remoteUrl: b.remoteUrl != null ? String(b.remoteUrl) : undefined, permissionPolicy: b.permissionPolicy === "allow" ? "allow" : "deny", enabled: b.enabled });
          backend.restart();
          return json({ ok: true, data: { id: e.id, name: e.name, kind: e.kind, command: e.command, args: e.args, remoteUrl: e.remoteUrl, permissionPolicy: e.permissionPolicy ?? "deny", enabled: e.enabled } });
        }
        return json({ ok: true, data: listRemoteAgents().map((e) => ({ id: e.id, name: e.name, kind: e.kind, command: e.command, args: e.args, remoteUrl: e.remoteUrl, permissionPolicy: e.permissionPolicy ?? "deny", enabled: e.enabled })) });
      }
      if (p === "/api/agents/remove" && req.method === "POST") { const b = await readBody<{ id?: unknown }>(req); removeRemoteAgent(String(b.id ?? "")); backend.restart(); return json({ ok: true }); }
      if (p === "/api/agents/toggle" && req.method === "POST") { const b = await readBody<{ id?: unknown; enabled?: unknown }>(req); setRemoteAgentEnabled(String(b.id ?? ""), !!b.enabled); backend.restart(); return json({ ok: true }); }
      // P-NETWL.2 (ADR-0106): the curated network whitelist CRUD the Settings UI drives. The stored config is
      // NON-secret (domain/IP patterns + zone/scope + an opaque vaultRef); the actual secret lives in the
      // OS-encrypted credential vault (main-process safeStorage), never here. egressDecision reads this file to
      // auto-allow. upsertEntry sanitizes (a malformed entry is dropped → data:null signals rejection).
      if (p === "/api/whitelist") {
        if (req.method === "POST") {
          const b = await readBody<Partial<WhitelistEntry>>(req);
          const id = typeof b.id === "string" && b.id ? b.id : `wl_${Date.now().toString(36)}_${Math.floor(Math.random() * 1e6).toString(36)}`;
          // A project-scoped entry (e.g. an Agent Builder connection the user approved) binds to THIS workspace.
          const project = b.scope === "project" && !b.project ? currentWorkspace() : b.project;
          const store = editWhitelist((s) => upsertEntry(s, { ...b, id, project } as WhitelistEntry));
          return json({ ok: true, data: store.entries.find((e) => e.id === id) ?? null });
        }
        const store = loadWhitelist();
        return json({ ok: true, data: store.entries, unreadable: !!store.unreadable }); // entries carry no secret, only an opaque vaultRef
      }
      if (p === "/api/whitelist/remove" && req.method === "POST") { const b = await readBody<{ id?: unknown }>(req); const id = String(b.id ?? ""); editWhitelist((s) => removeEntry(s, id)); return json({ ok: true }); }
      // P-NETWL.5 (ADR-0108): the egress posture (allow-all + web-search toggles). GET returns the EFFECTIVE
      // posture (clamped by any managed policy) + `managedLocked` so the UI can lock the toggle for enterprises, and
      // `unreadable`: the store files that could not be read (P-POLICY.4), which make every site ask.
      if (p === "/api/whitelist/posture") {
        if (req.method === "POST") {
          const b = await readBody<{ allowAll?: unknown; allowWebSearch?: unknown }>(req);
          const patch: { allowAll?: boolean; allowWebSearch?: boolean } = {};
          if (typeof b.allowAll === "boolean") patch.allowAll = b.allowAll;
          if (typeof b.allowWebSearch === "boolean") patch.allowWebSearch = b.allowWebSearch;
          editWhitelist((s) => setPosture(s, patch)); // stored raw; the effective value is clamped on read
        }
        return json({ ok: true, data: { ...egressPosture(), managedLocked: egressAllowAllManaged(), unreadable: unreadableNetworkFiles() } });
      }
      // ADR-0009 Phase D: developer-mode logging view. GET is gated server-side on developerMode
      // (returns null when off); POST {enabled} flips the mode. Read-only, metadata-only.
      if (p === "/api/dev") {
        if (req.method === "POST") {
          const b = await readBody<{ enabled?: unknown }>(req);
          const next = !!b.enabled;
          const changed = loadSettings().developerMode !== next;
          const data = setDeveloperMode(next);
          await settingsSaved();
          // P-ASKSAGE.1 (ADR-0059): the omp child reads LUCID_ASKSAGE_DEBUG only at spawn. Respawn on a
          // real change so toggling developer mode takes effect immediately (no app restart) — the fresh
          // omp picks up / drops the debug env. Same pattern as an API-key change (backend.restart()).
          if (changed) backend.restart();
          // Run the loopback/OAuth-callback watcher only while developer mode is on (it polls the OS).
          if (next) startNetdiagWatch(); else stopNetdiagWatch();
          return json({ ok: true, data });
        }
        if (!loadSettings().developerMode) return json({ ok: true, data: { enabled: false, snapshot: null, blocks: { quarantined: [], approved: [], total: 0 }, turns: [], asksage: [], gate: [], netdiag: null } });
        ensureNetdiagWatch(); // self-heal: live by the time the Logs panel (or boot-time loadDev) reads it
        return json({ ok: true, data: { enabled: true, snapshot: await devSnapshot(), blocks: liveBlocks(), turns: recentTurns(), asksage: backend.asksageDiagnostics(), gate: backend.gateDiagnostics(), audit: { events: audit.recent(60), sinks: audit.sinkStatuses() }, netdiag: netdiagView() } });
      }
      // Light, fast re-read of the provider rate-limit budget (omp's agent.db).
      // Used by the front-end's manual refresh + 5-minute auto-poll.
      if (p === "/api/budget") return json({ ok: true, data: rateLimits() });
      // P10.3: live rate-limit probe for API-KEY providers (opt-in). GET returns probed limits
      // (cached 5 min; [] when off); POST {enabled} flips the opt-in.
      if (p === "/api/ratelimits") {
        if (req.method === "POST") { const b = await readBody<{ enabled?: unknown }>(req); setRateLimitProbe(!!b.enabled); await settingsSaved(); return json({ ok: true, data: { enabled: !!b.enabled } }); }
        // CUI lockdown: no direct-provider turns run, so the probe (a keyed request to api.anthropic.com /
        // api.openai.com) has nothing to measure and is not sent.
        const probeLocked = asksageOnly() || managedAsksageOnly();
        return json({ ok: true, data: { enabled: !!loadSettings().rateLimitProbe, limits: probeLocked ? [] : await probeRateLimits(url.searchParams.get("force") === "1") } });
      }
      // P10.2: cross-model usage & cost ledger (per-model totals + estimated cache savings).
      if (p === "/api/usage") return json({ ok: true, data: await usageLedgerMemo() }); // P-PERF.3 memo
      // P-USAGE.1 (ADR-0790): the status-bar usage meter. GET is the per-provider view; POST is the usage_capture
      // extension forwarding one response's rate-limit headers (re-validated in UsageMeterStore.record).
      if (p === "/api/usage/limits") return json({ ok: true, data: usageMeter.view(Date.now()) });
      if (p === "/api/usage/limits/report" && req.method === "POST") {
        // An agent-token route: a report is a few rate-limit headers, so the body is capped (review of #868, N3).
        const read = await readJsonCapped(req, USAGE_REPORT_MAX);
        if (!read.ok) return Response.json({ ok: false, error: read.error }, { status: 413, headers: { "cache-control": "no-store" } });
        return json({ ok: true, data: { recorded: usageMeter.record(read.body, Date.now()) } });
      }
      // ADR-0030 P-CODE.1: per-workspace git diffstat for the current month (repo
      // activity, not AI authorship). Read-only, metadata-only, fail-closed per workspace.
      // P-PERF.IDLE1: the dashboard poll reads the remembered counts and spawns nothing; `?count=1` (the user clicked
      // the tile or opened the usage card) recounts. P-PERF.GIT1 still applies to that count: a repo whose HEAD has not
      // moved costs no git at all (tools/memory_data.ts).
      if (p === "/api/code-activity") {
        if (url.searchParams.get("count") !== "1") return json({ ok: true, data: await cachedCodeActivity() });
        if (!codeActivityCount) {
          const run = codeActivity();
          codeActivityCount = run;
          run.finally(() => { if (codeActivityCount === run) codeActivityCount = null; }).catch(() => { /* the route's await reports it */ });
        }
        return json({ ok: true, data: await codeActivityCount });
      }
      // P-PORTGUARD.1 (ADR-0305): echo the per-launch nonce main minted for THIS child. Main only
      // trusts a health answer carrying it, so a squatter on the port can never win the window. The
      // nonce gates nothing else, so echoing it leaks nothing (unlike LUCID_MAIN_TOKEN: NEVER here).
      // To the program in front of it the engine proves itself with its start line's secret; without one nothing is added.
      if (p === "/api/health") {
        const proof = engineProof(HANDOFF?.engineSecret, req.headers.get(CHALLENGE_HEADER));
        // Its groups, too: an engine of another release does not say that.
        const groups = proof ? takenGroups() : null;
        return json({ ok: true, nonce: process.env.LUCID_ENGINE_NONCE ?? null, ...(proof && { proof }), ...(groups && { owns: groups }) });
      }
      // P-ENT.2 (ADR-0069): the unified security-event stream (metadata-only, OCSF-ready) + per-sink
      // delivery status, for the in-app dashboard. Read-only; the file sink is the SIEM export source.
      if (p === "/api/audit") return json({ ok: true, data: { events: audit.recent(100), sinks: audit.sinkStatuses() } });
      const compliance = await handleComplianceRoutes(req, p); if (compliance) return compliance;
      // P-BRIEF.3 (ADR-0072): generate the Executive Engineering Update from the repo's own logs. Pure +
      // air-gap (reads DECISIONS.md/PROGRESS.md from the repo root); returns the written brief + the
      // two-host podcast script. Audio synthesis (a TTS backend) is a later slice; this is the brief.
      if (p === "/api/brief") {
        // P-REPORT.1 (ADR-0116): `?role=` tailors which sections lead + the framing; `?save=1` persists the
        // brief to the report store (so the Reports panel lists it). The goal-modal preview omits save.
        // P-REPORT.9 (ADR-0162): a POST body `{ role, save, repos, sinceDays }` aggregates commits + PRs across
        // the SELECTED repos (fetched read-only) into a Cross-repo activity annex.
        // P-REPORTS.FIT1 (ADR-0701): the whole brief is about the selected repos (no selection: the current
        // workspace, local history only) over the period (7, 14 or 30 days): their own logs, dated to the
        // period, plus their measured commits and PRs, so the headline never says "quiet" above a busy annex.
        const body = req.method === "POST" ? await readBody<{ role?: unknown; save?: unknown; repos?: unknown; sinceDays?: unknown }>(req) : {};
        const roleRaw = url.searchParams.get("role") ?? (body.role != null ? String(body.role) : null);
        const role: BriefRole | undefined = roleRaw === "developer" || roleRaw === "security" || roleRaw === "manager" || roleRaw === "executive" ? roleRaw : undefined;
        const days = reportPeriod(body.sinceDays ?? url.searchParams.get("since"));
        const rawRepos = Array.isArray(body.repos) ? (body.repos as unknown[]) : [];
        const picked: RepoSelection[] = rawRepos
          .map((r) => (r && typeof r === "object" ? r as Record<string, unknown> : {}))
          .filter((r) => typeof r.path === "string" && r.path)
          .map((r) => ({ path: String(r.path), fetch: r.fetch !== false, prs: r.prs === true }));
        const ws = currentWorkspace();
        const sel: RepoSelection[] = picked.length ? picked : ws && existsSync(ws) ? [{ path: ws, fetch: false, prs: false }] : [];
        const activities = await collectRepoActivity(sel, { fetch: true, prs: false, sinceDays: days });
        const u = foldActivity(repoLogsUpdate(sel.map((s) => s.path), days), activities, days);
        lastBrief = { u, role };
        const act = activityTotals(u);
        const counts = { commits: act?.commits ?? 0, "PRs merged": act?.prsMerged ?? 0, shipped: u.recentlyShipped.length, loadBearing: u.loadBearingDependencies.length, techDebt: u.techDebt.length, decisions: u.upcomingDecisions.length, risks: u.risks.length };
        let brief = renderEngineeringBrief(u, role);
        // P-REPORT.8: technical audiences (developer/security) get the change-annotated dependency graph +
        // schema-change annexes of the first selected repo appended (page-broken in print).
        if ((role === "developer" || role === "security") && sel[0]) {
          const gi = await windowDiff(sel[0].path, periodStart(days));
          brief += "\n\n" + renderAnnexes(buildChangeGraph(gi.numstat, gi.nameStatus, `the last ${days} days`), buildSchemaChanges(gi.numstat, gi.nameStatus), gi.why && `Not read: ${clean(gi.why, 200)}`);
        }
        // P-REPORT.9: the cross-repo activity annex, for ALL roles, when repos were selected.
        if (picked.length) brief += "\n\n" + renderRepoActivityAnnex(activities, { periodDays: days });
        const doSave = url.searchParams.get("save") === "1" || body.save === true;
        const savedRel = doSave ? saveBrief(Date.now().toString(36), role ?? "executive", brief) : null;
        return json({ ok: true, data: { brief, scriptText: renderScript(buildPodcastScript(u, role)), counts, role: role ?? "", savedRel } });
      }
      // P-REPORT.9 (ADR-0162): the candidate repos for a report (workspace ∪ recents ∪ report-only tracked)
      // + whether `gh` is authenticated (drives the PR toggle). Read-only; safe to poll.
      if (p === "/api/report/repos") return json({ ok: true, data: { repos: await listReportRepos(), ghAuth: await ghAvailable() } });
      // Add a report-target repo by local path or clone URL. Does NOT change the active workspace.
      if (p === "/api/report/repos/add" && req.method === "POST") {
        const b = await readBody<{ path?: unknown; url?: unknown }>(req);
        const r = await addReportRepo({ path: b.path != null ? String(b.path) : undefined, url: b.url != null ? String(b.url) : undefined });
        return json({ ok: r.ok, data: { repos: await listReportRepos(), ghAuth: await ghAvailable(), error: r.error } });
      }
      // P-REPORT.8: STIG Viewer .ckl export of the security control crosswalk (native XML checklist).
      // P-REPORTS.FIT1 (ADR-0701): both Security exports describe the last generated report's repos.
      if (p === "/api/brief/ckl") {
        const u = briefUpdateOrWorkspace();
        const ckl = renderCkl(u, u.label);
        return json({ ok: true, data: { ckl, rows: buildComplianceRows(u).length, filename: `${exportSlug(u.label)}-crosswalk.ckl` } });
      }
      // P-REPORT.6: POA&M export - the security control crosswalk as an eMASS-aligned POA&M CSV.
      if (p === "/api/brief/poam") {
        const u = briefUpdateOrWorkspace();
        const csv = renderPoamCsv(u, u.label);
        const rows = buildComplianceRows(u).length;
        return json({ ok: true, data: { csv, rows, filename: `${exportSlug(u.label)}-poam.csv` } });
      }
      // P-CHAT.C (ADR-0190): generate a Model-Evaluation engineering report for a just-settled chat turn.
      // The renderer POSTs what it OBSERVED that turn (tool calls + per-file diffstats + tokens/cost/
      // failures); we map it to evals.ts's RunRecord + render the reused Model-Evaluation markdown
      // (harness/brief/eval_report.ts), then SAVE it to the brief store so it lists in the Reports panel
      // (kind=brief, role=evals) and the settled turn's "Open in Reports" link opens it. Fields are coerced
      // defensively - a lossy/hostile payload can never yield a negative LOC or a NaN metric (pure guard).
      if (p === "/api/eval/report" && req.method === "POST") {
        const b = await readBody<Partial<ObservedTurn>>(req);
        const tools: ObservedTool[] = Array.isArray(b.tools)
          ? b.tools.filter((x): x is ObservedTool => !!x && typeof (x as ObservedTool).name === "string").map((x) => ({
              name: String(x.name),
              path: x.path != null ? String(x.path) : undefined,
              add: x.add != null ? Number(x.add) : undefined,
              del: x.del != null ? Number(x.del) : undefined,
            }))
          : [];
        const failures = Array.isArray(b.failures)
          ? b.failures.filter((f): f is NonNullable<ObservedTurn["failures"]>[number] => !!f && typeof f.tool === "string").map((f) => ({ tool: String(f.tool), reason: String(f.reason ?? ""), cmd: f.cmd != null ? String(f.cmd) : undefined }))
          : [];
        const turn: ObservedTurn = {
          runId: typeof b.runId === "string" && b.runId ? b.runId : String(Date.now()),
          model: typeof b.model === "string" && b.model ? b.model : "model",
          ctxTokens: Number(b.ctxTokens) || 0,
          outputTokens: Number(b.outputTokens) || 0,
          totalTokens: Number(b.totalTokens) || 0,
          costUsd: Number(b.costUsd) || 0,
          tools, failures,
          subagents: b.subagents != null ? Number(b.subagents) : undefined,
          when: typeof b.when === "string" ? b.when : undefined,
        };
        const { title, markdown } = renderTurnEvalReport(turn);
        // P-EVAL.3 (ADR-0187): persist this run's metrics to the append-only sink; the single writer ingests
        // them into eval_metrics for the cross-run rollup. Guarded + fail-open inside recordEvalMetrics.
        recordEvalMetrics(evalMetricsForTurn(turn), Date.now());
        const id = String(Date.now());
        const rel = saveBrief(id, "evals", markdown);
        return json({ ok: !!rel, data: { kind: "brief", id, rel, title }, error: rel ? undefined : "could not save report" });
      }
      // P-EVAL.3 Part B (ADR-0187): the CROSS-RUN Model-Evaluation rollup. The per-run metrics + API-latency
      // ledgers are GUI-owned append-only JSONL (the GUI can't co-write agent_obs.duckdb), so on demand we
      // ingest them into a THROWAWAY DuckDB the GUI owns (no write-lock contention), query via the same
      // readers, aggregate per model (means over runs-with-signal, honest null-not-zero) + roll latency into
      // per-model p50/p95, render the combined ASCII markdown the P-REPORT.4 viewer bar-ifies, and save it as
      // an `evals` brief (so it lists + opens in Reports). An empty ledger -> a friendly report, never an error.
      if (p === "/api/eval/rollup" && req.method === "POST") {
        const scratch = mkdtempSync(join(tmpdir(), "lucid-evalrollup-"));
        mustOwn("reports");
        const db = await Db.open(join(scratch, "rollup.duckdb"));
        try {
          if (existsSync(EVAL_METRICS_LOG_PATH)) await ingestEvalMetrics(db, EVAL_METRICS_LOG_PATH);
          if (existsSync(LATENCY_LOG_PATH)) await ingestLatency(db, LATENCY_LOG_PATH);
          const rows = await readEvalMetricsRows(db);
          let markdown = renderEvalMetricsRollupMarkdown(rows);
          const calls = await readLatencyCalls(db); // ok-only by default
          if (calls.length) {
            const roll = rollupLatency(calls, { period: "weekly", periodStart: Date.now(), metric: "ttft" });
            if (roll.models.length) markdown += "\n\n" + renderLatencyRollupMarkdown(roll);
          }
          const id = String(Date.now());
          const rel = saveBrief(id, "evals", markdown);
          return json({ ok: !!rel, data: { kind: "brief", id, rel, title: "Model Evaluation Rollup" }, error: rel ? undefined : "could not save report" });
        } finally { db.close(); rmSync(scratch, { recursive: true, force: true }); }
      }
      // P-REPORT.1 (ADR-0116): the unified Reports list - per-workspace loop AARs + repo-wide saved briefs,
      // most-recent first. GET `/api/report?kind=aar|brief&rel=` reads one (confined to its store).
      if (p === "/api/reports") {
        const archived = url.searchParams.get("archived") === "1"; // P-REPORT.2: the archive view
        const aars = listGoalReports(currentWorkspace(), 50, archived).map((r) => ({ kind: "aar" as const, id: r.id, title: r.goal, outcome: r.outcome, role: "", updatedAt: r.updatedAt, rel: r.rel }));
        const briefs = listBriefs(50, archived).map((b) => ({ kind: "brief" as const, id: b.id, title: b.title, outcome: "", role: b.role, updatedAt: b.updatedAt, rel: b.rel }));
        return json({ ok: true, data: [...aars, ...briefs].sort((a, b) => b.updatedAt - a.updatedAt) });
      }
      if (p === "/api/report") {
        const kind = url.searchParams.get("kind"); const rel = url.searchParams.get("rel") ?? "";
        const archived = url.searchParams.get("archived") === "1";
        const md = kind === "brief" ? readBrief(rel, archived) : readGoalReport(currentWorkspace(), rel);
        return md != null ? json({ ok: true, data: { kind, rel, markdown: md } }) : json({ ok: false, error: "report not found" });
      }
      // P-REPORT.2 (ADR-0117): two-stage lifecycle. `archive` = soft-delete (active → Archive); `restore` =
      // Archive → active; `delete` = PERMANENT and only ever operates on an archived item (the second delete).
      if (p === "/api/report/archive" && req.method === "POST") {
        const b = await readBody<{ kind?: unknown; rel?: unknown }>(req); const rel = String(b.rel ?? "");
        const ok = b.kind === "brief" ? archiveBrief(rel) : archiveGoalReport(currentWorkspace(), rel);
        return json({ ok: true, data: { archived: ok } });
      }
      if (p === "/api/report/restore" && req.method === "POST") {
        const b = await readBody<{ kind?: unknown; rel?: unknown }>(req); const rel = String(b.rel ?? "");
        const ok = b.kind === "brief" ? restoreBrief(rel) : restoreGoalReport(currentWorkspace(), rel);
        return json({ ok: true, data: { restored: ok } });
      }
      if (p === "/api/report/delete" && req.method === "POST") {
        const b = await readBody<{ kind?: unknown; rel?: unknown }>(req); const rel = String(b.rel ?? "");
        const ok = b.kind === "brief" ? deleteBrief(rel) : deleteGoalReport(currentWorkspace(), rel);
        return json({ ok, data: { deleted: ok }, error: ok ? undefined : "only archived reports can be permanently deleted" });
      }
      // P-REPORT.3 (ADR-0117): push a report into the personalization KG as ONE trusted node, in the chosen
      // compartment. `scope` must be an unlocked compartment (the store enforces cui isolation, fail-closed).
      if (p === "/api/report/to-kg" && req.method === "POST") {
        const b = await readBody<{ kind?: unknown; rel?: unknown; scope?: unknown; archived?: unknown }>(req);
        const kind = b.kind === "brief" ? "brief" : "aar", rel = String(b.rel ?? "");
        const scope: PersonalScope = b.scope === "work" || b.scope === "cui" ? b.scope : "personal";
        const md = kind === "brief" ? readBrief(rel, !!b.archived) : readGoalReport(currentWorkspace(), rel);
        if (md == null) return json({ ok: false, error: "report not found" });
        const title = /^#\s+(.+)$/m.exec(md)?.[1]?.trim() ?? (kind === "brief" ? "Engineering Update" : "After-Action Report");
        const r = addReportToKg(scope, title, md);
        return json({ ok: r.ok, data: r, error: r.error });
      }
      // P-KG-CODE.1: the workspace CODE graph (file → import dependency graph). GET = status + the stored
      // graph (nodes/edges) if already ingested; POST = ingest/re-sync the cwd and return the fresh graph.
      if (p === "/api/codegraph") {
        const root = currentWorkspace();
        // P-KG-SYM.1: `level` = file (import graph) | symbol (AST call/reference graph).
        const bodyLevel = req.method === "POST" ? (await readBody<{ level?: unknown }>(req)).level : url.searchParams.get("level");
        const level = bodyLevel === "symbol" ? "symbol" : "file";
        if (req.method === "POST") {
          if (level === "symbol") { const g = ingestSymbolGraph(root); return json({ ok: true, data: { level, ingested: true, root, fileCount: g.fileCount, symbolCount: g.symbolCount, edgeCount: g.edgeCount, updatedAt: g.updatedAt, nodes: g.nodes, edges: g.edges } }); }
          const g = ingestCodeGraph(root); return json({ ok: true, data: { level, ingested: true, root, fileCount: g.fileCount, symbolCount: 0, edgeCount: g.edgeCount, updatedAt: g.updatedAt, nodes: g.nodes, edges: g.edges } });
        }
        const g = level === "symbol" ? loadSymbolGraph(root) : loadCodeGraph(root);
        const symCount = level === "symbol" ? ((g as { symbolCount?: number } | null)?.symbolCount ?? 0) : 0;
        return json({ ok: true, data: { level, ingested: !!g, root, fileCount: g?.fileCount ?? 0, symbolCount: symCount, edgeCount: g?.edgeCount ?? 0, updatedAt: g?.updatedAt ?? 0, nodes: g?.nodes ?? [], edges: g?.edges ?? [] } });
      }
      // P-KG-SYM.1: expose the code graph to the agent (adds the `codegraph_query` omp tool). POST restarts
      // the backend so the extension loads/unloads; GET reports the current setting.
      if (p === "/api/codegraph/agent") {
        if (req.method === "POST") { const b = await readBody<{ enabled?: unknown }>(req); setCodeGraphAgent(!!b.enabled); await settingsSaved(); backend.restart(); return json({ ok: true, data: { enabled: !!b.enabled } }); }
        return json({ ok: true, data: { enabled: !!loadSettings().codeGraphAgent } });
      }
      // P-AGENT.2b (ADR-0133): Agent Builder spec persistence as workspace files (.omp/agents/). GET = list
      // all specs (or one via ?id=); POST body {spec} = validate-then-save FAIL-CLOSED (an invalid spec is
      // refused, never written). The engine writes workspace files here because it holds agent_obs.duckdb
      // READ-ONLY (omp's gate child is the DB writer) — so authored specs live with the workspace.
      if (p === "/api/agent") {
        const root = currentWorkspace();
        if (req.method === "POST") {
          const b = await readBody<{ spec?: unknown }>(req);
          const v = validateSpec(b.spec);
          if (!v.ok) return json({ ok: false, error: v.errors.join("; "), data: { errors: v.errors } });
          try {
            saveSpecFile(root, v.spec!);
            return json({ ok: true, data: { saved: true, spec_id: v.spec!.spec_id } });
          } catch (e) {
            return json({ ok: false, error: clientError(e, "could not save the agent spec") });
          }
        }
        const id = url.searchParams.get("id");
        if (id) return json({ ok: true, data: { spec: loadSpecFile(root, id) } });
        return json({ ok: true, data: { specs: listSpecFiles(root) } });
      }
      if (p === "/api/agent/delete" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const deleted = typeof b.id === "string" ? deleteSpecFile(currentWorkspace(), b.id) : false;
        return json({ ok: true, data: { deleted } });
      }
      // P-LOCAL.3 (ADR-0135): Local Providers CRUD. Declarations only — the API key lives in the OS-encrypted
      // vault (stored via the credStore IPC in the desktop app), never through this route. upsert validates
      // fail-closed (an invalid provider is refused, never persisted).
      if (p === "/api/local-providers") {
        if (req.method === "POST") {
          const b = await readBody<{ provider?: unknown; confirmOrigin?: unknown; confirmVaultRef?: unknown }>(req);
          try {
            // Sending an existing vault entry to a new host, or rebinding a keyed provider, needs the user's
            // confirm naming that origin AND that vault entry.
            const saved = upsertLocalProvider(b.provider as LocalProviderDef, {
              confirmOrigin: typeof b.confirmOrigin === "string" ? b.confirmOrigin : undefined,
              confirmVaultRef: typeof b.confirmVaultRef === "string" ? b.confirmVaultRef : undefined,
            });
            await settingsSaved();
            // The provider's env var must never keep a key for a binding it no longer has.
            applyVaultEnv();
            return json({ ok: true, data: { saved: true, id: saved.id } });
          } catch (e) {
            if (e instanceof HostConfirmRequired) {
              const msg = `confirm ${e.origin} first: ${e.reasons.join("; ")}`;
              return json({ ok: false, error: msg, data: { errors: [msg], confirm: { origin: e.origin, vaultRef: e.vaultRef, reasons: e.reasons } } });
            }
            const msg = clientError(e, "could not save the provider");
            return json({ ok: false, error: msg, data: { errors: [msg] } });
          }
        }
        return json({ ok: true, data: { providers: listLocalProviders() } });
      }
      // P-CTX.2b (ADR-0579): the tool-result window. GET reports the stored choice and what it resolves to
      // for the current chat model; POST stores a choice. The window is written at the next omp spawn.
      if (p === "/api/result-window") {
        if (req.method === "POST") { const b = await readBody<{ setting?: unknown }>(req); setResultWindowSetting(b.setting); await settingsSaved(); }
        const setting = resultWindowSetting();
        const model = lastChatModel();
        const contextTokens = chatModelContextWindow(model, listLocalProviders());
        return json({ ok: true, data: { setting, model, contextTokens, window: resolveResultWindow(setting, contextTokens) } });
      }
      // The Private AI Platform's "Send to LUCID" writes <home>/.omp/model_endpoints/<id>.json (lucid-model-endpoint
      // v1). The mailbox is untrusted (anything that can write ~/.omp can drop a file there), so the GET lists every
      // file that passes the fail-closed contract gate with the engine's review of what Add would do, and names the
      // rest as skipped. Add builds the provider HERE from the file, never from the request: the request carries
      // only the endpoint id and, when the review asks for it, the confirm naming the host's origin and the vault
      // entry. The file is re-read at click time, so a confirm for what the row showed is no confirm for a rewrite.
      if (p === "/api/model-endpoints") {
        const scan = await scanModelEndpointDir(modelEndpointFsIo, join(homedir(), ".omp", "model_endpoints"));
        const providers = listLocalProviders();
        const reviews = scan.endpoints.map((cfg) => planModelEndpointAdd(cfg, providers, vaultHoldsRef, Date.now()).review);
        return json({ ok: true, data: { ...scan, reviews } });
      }
      if (p === "/api/model-endpoints/add" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; confirmOrigin?: unknown; confirmVaultRef?: unknown }>(req);
        const scan = await scanModelEndpointDir(modelEndpointFsIo, join(homedir(), ".omp", "model_endpoints"));
        const cfg = typeof b.id === "string" ? scan.endpoints.find((e) => e.id === b.id) : undefined;
        if (!cfg) return json({ ok: false, error: "that endpoint file is no longer in the mailbox", data: { errors: ["that endpoint file is no longer in the mailbox"] } });
        // No await between this plan and the save, so a second click sees the provider the first one saved.
        const { def, review } = planModelEndpointAdd(cfg, listLocalProviders(), vaultHoldsRef, Date.now());
        if (review.action === "added") return json({ ok: true, data: { status: "added", review } });
        const confirmOrigin = typeof b.confirmOrigin === "string" ? b.confirmOrigin : undefined;
        const confirmVaultRef = typeof b.confirmVaultRef === "string" ? b.confirmVaultRef : undefined;
        if (review.confirm.length && !confirmCovers(review, confirmOrigin, confirmVaultRef)) return json({ ok: true, data: { status: "confirm", review } });
        try {
          const saved = upsertLocalProvider(def, { confirmOrigin, confirmVaultRef });
          await settingsSaved();
          applyVaultEnv(); // a rebound provider's env var now holds its new entry's key, or nothing
          return json({ ok: true, data: { status: review.action === "update" ? "updated" : "saved", review, provider: { id: saved.id, name: saved.name, vaultRef: saved.vaultRef ?? null } } });
        } catch (e) {
          const msg = clientError(e, "could not add the endpoint");
          return json({ ok: false, error: msg, data: { errors: [msg] } });
        }
      }
      if (p === "/api/local-providers/delete" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        if (typeof b.id === "string") removeLocalProvider(b.id);
        return json({ ok: true, data: { deleted: true } });
      }
      if (p === "/api/local-providers/enable" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; enabled?: unknown }>(req);
        if (typeof b.id === "string") setLocalProviderEnabled(b.id, !!b.enabled);
        return json({ ok: true, data: { ok: true } });
      }
      // P-LOCAL.3 polish: reachability/TLS probe. Hits the OpenAI-compatible /models endpoint with a short
      // timeout and NO key (the vault secret never leaves main) — any HTTP response (even 401/403) proves the
      // host is reachable + the TLS handshake succeeded; a network/TLS/timeout error means it's not.
      // P-FIGMA.1 (ADR-0154): import a Figma file's frames as inlined PNGs into a local design-board HTML,
      // loaded through the normal preview pipeline. The PAT is used SERVER-side only (from the request on the
      // first import, or LUCID_FIGMA_TOKEN injected from the vault by main); it never returns to renderer/agent.
      if (p === "/api/figma/import" && req.method === "POST") {
        const fail = (error: string) => json({ ok: false, error, data: { error } }); // error rides in data (post() unwraps .data)
        const b = await readBody<{ fileUrl?: unknown; pat?: unknown }>(req);
        const pat = typeof b.pat === "string" && b.pat.trim() ? b.pat.trim() : (process.env.LUCID_FIGMA_TOKEN ?? "");
        if (!pat) return fail("Enter a Figma personal access token.");
        const key = parseFigmaFileKey(String(b.fileUrl ?? ""));
        if (!key) return fail("That doesn't look like a Figma file URL or key.");
        try {
          const hdr = { headers: { "X-Figma-Token": pat } };
          const fileRes = await fetch(`${FIGMA_API}/files/${key}?depth=2`, { ...hdr, signal: AbortSignal.timeout(20000) });
          if (fileRes.status === 403) return fail("Figma rejected the token (403). Check the PAT and that it can read this file.");
          if (fileRes.status === 404) return fail("Figma file not found (404). Check the file URL/key.");
          if (!fileRes.ok) return fail(`Figma API error ${fileRes.status}.`);
          const file = (await fileRes.json()) as { name?: string; document?: unknown };
          const fileName = String(file?.name ?? "Figma file").slice(0, 200); // bound the network-derived title we persist
          const frames = collectTopFrames(file?.document as never);
          let board: BoardFrame[] = [];
          if (frames.length) {
            const ids = frames.map((f) => f.id).join(",");
            const imgRes = await fetch(`${FIGMA_API}/images/${key}?ids=${encodeURIComponent(ids)}&format=png&scale=2`, { ...hdr, signal: AbortSignal.timeout(25000) });
            // external API reply: narrow the images map with a guard instead of trusting the shape
            let imgMap: Record<string, string | null> = {};
            if (imgRes.ok) {
              const parsed: unknown = await imgRes.json();
              if (parsed && typeof parsed === "object" && "images" in parsed && parsed.images && typeof parsed.images === "object") {
                imgMap = parsed.images as Record<string, string | null>; // Figma /images contract: id → url | null
              }
            }
            const MAX_IMG_BYTES = 8 * 1024 * 1024; // cap per-frame render we inline + persist to disk
            board = await Promise.all(frames.map(async (f) => {
              const src = imgMap[f.id];
              let dataUrl = "";
              // The render URL comes from Figma's API response (network-controlled / untrusted, CodeQL
              // js/http-to-file-access): fetch it ONLY when it's an https URL (no file://, http://localhost,
              // or other SSRF targets) and BOUND the bytes we inline + write to the local board file.
              if (typeof src === "string" && /^https:\/\//i.test(src)) {
                try {
                  const r = await fetch(src, { signal: AbortSignal.timeout(20000) });
                  const buf = r.ok ? Buffer.from(await r.arrayBuffer()) : null;
                  if (buf && buf.length > 0 && buf.length <= MAX_IMG_BYTES) dataUrl = `data:image/png;base64,${buf.toString("base64")}`;
                } catch { /* leaves a placeholder */ }
              }
              return { name: f.name, page: f.page, dataUrl };
            }));
          }
          const dir = join(currentWorkspace(), ".omp", "figma");
          mkdirSync(dir, { recursive: true });
          const outPath = join(dir, `${key}.html`);
          writeFileSync(outPath, figmaBoardHtml(fileName, board), "utf8");
          // P-FIGMA.2: tell the UI whether this project already has a DESIGN.md, to drive the guided next step.
          const hasDesign = existsSync(designDocPath(currentWorkspace()));
          return json({ ok: true, data: { path: outPath, fileName, frames: board.length, hasDesign } });
        } catch (e) {
          return fail(clientError(e, "Couldn't import the Figma file. Check the file URL/key and that your token can read it."));
        }
      }
      // P-FIGMA.2 / P-DESIGN.1 (ADR-0154): read the workspace DESIGN.md so the renderer can pop it out in the
      // Monaco IDE for the user to review/edit. Content only — the agent honors it via the preamble (P-DESIGN.1).
      if (p === "/api/design") {
        const dp = designDocPath(currentWorkspace());
        const exists = existsSync(dp);
        let content = "";
        if (exists) { try { content = readFileSync(dp, "utf8"); } catch { /* leave empty */ } }
        return json({ ok: true, data: { exists, path: dp, name: DESIGN_DOC_NAME, content } });
      }
      if (p === "/api/local-providers/test" && req.method === "POST") {
        const b = await readBody<{ baseUrl?: unknown }>(req);
        const target = typeof b.baseUrl === "string" ? providerModelsUrl(b.baseUrl) : null;
        if (!target) return json({ ok: true, data: { reachable: false, error: "invalid base URL" } });
        try {
          const r = await fetch(target, { method: "GET", redirect: "manual", signal: AbortSignal.timeout(4500) });
          return json({ ok: true, data: { reachable: true, status: r.status, authed: r.status === 401 || r.status === 403 } });
        } catch (e) {
          return json({ ok: true, data: { reachable: false, error: clientError(e, "not reachable: check the URL and that the endpoint is up") } });
        }
      }
      // P-LOCAL.6: ASK THE SERVER. `GET <baseUrl>/models` is the same list omp's own discovery reads, so a
      // model's real id and real context window come from the endpoint instead of the catalog's editorial
      // guess. A SAVED provider (`id`) authenticates with the engine-vault entry its vaultRef names now
      // (ADR-0832); a key is NEVER accepted in this request body, because ADR-0135 keeps provider
      // secrets off the engine's HTTP surface entirely. An unsaved credentialed endpoint therefore reports
      // authRequired, and the user saves the provider first - one extra click instead of a new secret path.
      if (p === "/api/local-providers/discover" && req.method === "POST") {
        const b = await readBody<{ baseUrl?: unknown; id?: unknown }>(req);
        const saved = typeof b.id === "string" && b.id ? listLocalProviders().find((d) => d.id === b.id) : undefined;
        const target = providerModelsUrl(saved?.baseUrl ?? (typeof b.baseUrl === "string" ? b.baseUrl : ""));
        if (!target) return json({ ok: true, data: { reachable: false, error: "invalid base URL" } });
        // The key is read from the vault by the provider's CURRENT vaultRef, never from its env var: that var is
        // named after the provider, not the entry, so after a rebind it can still hold the old entry's key (main's
        // injection is never removed). No entry in the engine vault: no key is sent (authRequired), fail-closed.
        const secret = saved?.vaultRef && saved.authKind !== "none" ? vaultGet(saved.vaultRef)?.trim() || undefined : undefined;
        const headers = saved ? discoveryHeaders(saved, secret) : {};
        try {
          const r = await fetch(target, { method: "GET", headers, redirect: "manual", signal: AbortSignal.timeout(6000) });
          const base = { reachable: true, status: r.status, models: [] as unknown[], dropped: 0 };
          if (r.status === 401 || r.status === 403) return json({ ok: true, data: { ...base, authRequired: true } });
          if (!r.ok) return json({ ok: true, data: { ...base, error: `the endpoint answered HTTP ${r.status}` } });
          // The body is untrusted and remote: cap it before parsing so a broken or hostile endpoint
          // cannot make the engine buffer an unbounded response.
          const declared = Number(r.headers.get("content-length") ?? 0);
          if (declared > MAX_DISCOVERY_BYTES) return json({ ok: true, data: { ...base, error: "the model list is implausibly large" } });
          const raw = await r.text();
          if (raw.length > MAX_DISCOVERY_BYTES) return json({ ok: true, data: { ...base, error: "the model list is implausibly large" } });
          let parsed: unknown;
          try { parsed = JSON.parse(raw); }
          catch { return json({ ok: true, data: { ...base, error: "the endpoint did not answer with an OpenAI model list" } }); }
          const d = parseDiscoveredModels(parsed);
          return json({ ok: true, data: { reachable: true, status: r.status, authRequired: false, models: d.models, dropped: d.dropped } });
        } catch (e) {
          return json({ ok: true, data: { reachable: false, error: clientError(e, "not reachable - check the URL and that the endpoint is up") } });
        }
      }
      // P-AGENT.6: enterprise export — compile the spec + write a portable, tamper-evident bundle (with a
      // SHA-256 content digest) for a deploy target under .omp/agent-exports/<spec_id>/<target>/. Fail-closed:
      // an invalid spec is refused before anything is compiled or written.
      if (p === "/api/agent/export" && req.method === "POST") {
        const b = await readBody<{ spec?: unknown; target?: unknown }>(req);
        const v = validateSpec(b.spec);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; ") });
        const target: ExportTarget = (EXPORT_TARGETS as readonly string[]).includes(b.target as string) ? (b.target as ExportTarget) : "electron";
        try {
          const dir = exportDir(currentWorkspace(), v.spec!.spec_id, target);
          if (!dir) return json({ ok: false, error: "could not export the agent bundle" });
          const pkg = exportBundle(buildAgent(v.spec!), target);
          const written = writeExportPackage(pkg, dir);
          return json({ ok: true, data: { dir, target, digest: pkg.manifest.digest, files: written.length } });
        } catch (e) {
          return json({ ok: false, error: clientError(e, "could not export the agent bundle") });
        }
      }
      // P-AGENT.9: SHARE — write a portable .lucid-agent.json (spec + setup guidance + spec digest; NEVER
      // credential values) under .omp/agent-shares/ and return the JSON so the renderer can offer a download.
      if (p === "/api/agent/share" && req.method === "POST") {
        const b = await readBody<{ spec?: unknown }>(req);
        const v = validateSpec(b.spec);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; "), data: { error: v.errors.join("; ") } });
        try {
          const file = exportPortableAgent(v.spec!);
          const dir = join(currentWorkspace(), ".omp", "agent-shares");
          mkdirSync(dir, { recursive: true });
          const base = shareStem(dir, v.spec!.name, ".lucid-agent.json", v.spec!.spec_id, `"spec_id": ${JSON.stringify(v.spec!.spec_id)}`);
          const fileName = `${base}.lucid-agent.json`;
          const text = `${JSON.stringify(file, null, 2)}\n`;
          writeFileSync(join(dir, fileName), text);
          writeFileSync(join(dir, `${base}.SETUP.md`), file.setup_md);
          return json({ ok: true, data: { path: join(dir, fileName), fileName, json: text, setup: file.setup_md, digest: file.spec_digest } });
        } catch (e) {
          const msg = clientError(e, "could not write the agent share");
          return json({ ok: false, error: msg, data: { error: msg } });
        }
      }
      // P-AGENT.9/.10: IMPORT — accepts BOTH share formats: a portable .lucid-agent.json (digest-checked)
      // and a raw n8n workflow JSON (translated; an embedded LUCID block wins for lossless round-trip). Either
      // way the result runs the P-AGENT.5 quarantine gate (scanner sidecar, FAIL-CLOSED: scan unavailable =>
      // quarantined, never "safe") and persists WITH its trust label; non-trusted can't run until approved.
      if (p === "/api/agent/import" && req.method === "POST") {
        const b = await readBody<{ raw?: unknown }>(req);
        const raw = typeof b.raw === "string" ? b.raw : "";
        let specJson: string | null = null;
        let importNotes: string[] = [];
        const portable = parsePortableAgentJson(raw);
        if (portable.ok && portable.spec) {
          specJson = JSON.stringify(portable.spec);
        } else {
          try {
            const parsedRaw: unknown = JSON.parse(raw);
            if (isN8nWorkflowJson(parsedRaw)) {
              const conv = n8nToSpec(parsedRaw);
              importNotes = conv.notes;
              if (conv.embeddedPortableJson) {
                const embedded = parsePortableAgentJson(conv.embeddedPortableJson);
                if (!embedded.ok || !embedded.spec) { const msg = `embedded LUCID agent is invalid: ${embedded.errors.join("; ")}`; return json({ ok: false, error: msg, data: { error: msg } }); }
                specJson = JSON.stringify(embedded.spec);
              } else if (conv.spec) {
                specJson = JSON.stringify(conv.spec);
              }
            }
          } catch { /* not JSON at all — falls through to the honest error below */ }
        }
        if (!specJson) { const msg = portable.errors.join("; ") || "not a portable LUCID agent or an n8n workflow"; return json({ ok: false, error: msg, data: { error: msg } }); }
        return json(await gatedAgentImport(specJson, importNotes));
      }
      // P-AGENT.17: revision history — snapshots written on every save; restore re-saves an old revision as
      // the CURRENT spec (itself snapshotted, so restores are undoable). The trust sidecar is untouched:
      // trust applies to the spec identity, and restoring an untrusted import keeps it untrusted.
      if (p === "/api/agent/history") {
        const id = url.searchParams.get("id") ?? "";
        return json({ ok: true, data: { revisions: listSpecHistory(currentWorkspace(), id) } });
      }
      if (p === "/api/agent/history/restore" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; ts?: unknown }>(req);
        const id = typeof b.id === "string" ? b.id : "";
        const rev = loadSpecRevision(currentWorkspace(), id, Number(b.ts));
        if (!rev) return json({ ok: false, error: "unknown or corrupted revision", data: { error: "unknown or corrupted revision" } });
        const restored = { ...rev, updated_at: Date.now() };
        saveSpecFile(currentWorkspace(), restored);
        return json({ ok: true, data: { spec: restored } });
      }
      // P-AGENT.17: the starter-template gallery — curated .lucid-agent.json files shipped in-repo. \"Use\"
      // routes through the STANDARD import path (scanner gate + trust + approval); curated ≠ exempt.
      if (p === "/api/agent/templates") {
        return json({ ok: true, data: { templates: listAgentTemplates() } });
      }
      if (p === "/api/agent/template-use" && req.method === "POST") {
        const b = await readBody<{ file?: unknown }>(req);
        const file = typeof b.file === "string" ? b.file : "";
        const tpl = listAgentTemplates().find((t) => t.file === file);
        if (!tpl) return json({ ok: false, error: "unknown template", data: { error: "unknown template" } });
        const parsed = parsePortableAgentJson(readFileSync(join(TEMPLATES_DIR, tpl.file), "utf8"));
        if (!parsed.ok || !parsed.spec) return json({ ok: false, error: parsed.errors.join("; "), data: { error: parsed.errors.join("; ") } });
        // fresh identity per use — two users of the same template edit independent agents
        const spec = { ...parsed.spec, spec_id: `agent_${crypto.randomUUID()}`, created_at: Date.now(), updated_at: Date.now() };
        return json(await gatedAgentImport(JSON.stringify(spec), [`created from template ${tpl.file}`]));
      }
      // P-AGENT.10: EXPORT FOR n8n — lower the spec into an importable n8n workflow scaffold (real wait
      // nodes for approvals; provenance sticky embeds the portable agent for lossless round-trip). Written
      // under .omp/agent-shares/ and returned for download. Never carries credential values.
      if (p === "/api/agent/n8n-export" && req.method === "POST") {
        const b = await readBody<{ spec?: unknown }>(req);
        const v = validateSpec(b.spec);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; "), data: { error: v.errors.join("; ") } });
        try {
          const portable = `${JSON.stringify(exportPortableAgent(v.spec!), null, 2)}\n`;
          const wf = specToN8n(v.spec!, portable);
          const dir = join(currentWorkspace(), ".omp", "agent-shares");
          mkdirSync(dir, { recursive: true });
          const base = shareStem(dir, v.spec!.name, ".n8n.json", v.spec!.spec_id, `(\`${v.spec!.spec_id}\`)`);
          const fileName = `${base}.n8n.json`;
          const text = `${JSON.stringify(wf, null, 2)}\n`;
          writeFileSync(join(dir, fileName), text);
          const push = connectorStatus("n8n");
          return json({ ok: true, data: { path: join(dir, fileName), fileName, json: text, pushAvailable: push.installed, pushNote: push.note } });
        } catch (e) {
          const msg = clientError(e, "could not write the n8n workflow");
          return json({ ok: false, error: msg, data: { error: msg } });
        }
      }
      // P-AGENT.10: PUSH to a private hosted n8n — the CONNECTOR lives in the enterprise add-on
      // (lucidagentIDEaddon/connectors/n8n); this public seam exports the artifact and dispatches it. With
      // no add-on installed the reply is an honest "not installed" note, never a fake success.
      if (p === "/api/agent/n8n-push" && req.method === "POST") {
        const b = await readBody<{ spec?: unknown }>(req);
        const v = validateSpec(b.spec);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; "), data: { error: v.errors.join("; ") } });
        try {
          const portable = `${JSON.stringify(exportPortableAgent(v.spec!), null, 2)}\n`;
          const wf = specToN8n(v.spec!, portable);
          const dir = join(currentWorkspace(), ".omp", "agent-shares");
          mkdirSync(dir, { recursive: true });
          const base = v.spec!.name.replace(/[^A-Za-z0-9._-]+/g, "_").slice(0, 40) || "agent";
          const file = join(dir, `${base}.n8n.json`);
          writeFileSync(file, `${JSON.stringify(wf, null, 2)}\n`);
          const r = runConnector("n8n", "push", file);
          return json({ ok: r.ok, data: { ok: r.ok, detail: r.detail, url: r.url ?? "" }, error: r.ok ? undefined : r.detail });
        } catch (e) {
          const msg = clientError(e, "could not push to n8n");
          return json({ ok: false, error: msg, data: { error: msg } });
        }
      }
      // P-AGENT.9: APPROVE — the explicit human-review step for an imported agent. untrusted/suspicious can
      // be promoted to trusted after review; a QUARANTINED spec stays blocked (fix the content + re-import).
      if (p === "/api/agent/trust" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const id = typeof b.id === "string" ? b.id : "";
        if (!loadSpecFile(currentWorkspace(), id)) return json({ ok: false, error: "unknown agent id", data: { error: "unknown agent id" } });
        const cur = loadSpecTrust(currentWorkspace(), id);
        if (cur.trustLabel === "quarantined") {
          const msg = "this agent is quarantined (flagged content). It cannot be approved; fix the source and re-import";
          return json({ ok: false, error: msg, data: { error: msg } });
        }
        saveSpecTrust(currentWorkspace(), id, { trustLabel: "trusted", reason: "approved by the user after review", reviewed_at: Date.now() });
        return json({ ok: true, data: { trustLabel: "trusted" } });
      }
      // P-AGENT.4-live: run a built agent one-shot through omp (gate + generated allow-list + compiled prompt).
      // Fail-closed: an invalid or non-runnable-trust spec is refused before anything spawns. Returns the
      // agent's final text (or a refusal/error). model defaults to a fast model for cheap runs.
      if (p === "/api/agent/run" && req.method === "POST") {
        const b = await readBody<{ spec?: unknown; prompt?: unknown; model?: unknown }>(req);
        const v = validateSpec(b.spec);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; ") });
        const prompt = typeof b.prompt === "string" ? b.prompt : "";
        const model = typeof b.model === "string" && b.model.trim() ? b.model.trim() : "haiku";
        // P-AGENT.9: run under the STORED trust label — an imported, not-yet-approved spec is refused here.
        // P-AGENT.11a: a spec with approval nodes runs SEGMENTED — it halts at each boundary and returns
        // `paused`; the human resumes via /api/agent/run/approve. The halt is enforced by the SegmentedRun
        // machine (the post-approval prompt does not exist until approve), not by model compliance.
        const trust = loadSpecTrust(currentWorkspace(), v.spec!.spec_id);
        // ADR-0218: honor AskSage lockdown on the Builder "Run" too - clamp to a gov model, or REFUSE (never
        // route a built-agent run to a direct provider) when lockdown is on but no gov model is available.
        const lockRes = backend.resolveAgentRunModel(model);
        if (!lockRes.ok) return json({ ok: false, data: { output: "", error: "", blocked: true, reason: lockRes.error ?? "AskSage lockdown", paused: null, runId: "" } });
        const r = await startAgentRun({ spec: v.spec!, prompt, model: lockRes.model || model, workspace: currentWorkspace(), trustLabel: trust.trustLabel });
        return json({ ok: r.ok, data: { output: r.output ?? "", error: r.error ?? "", blocked: !!r.blocked, reason: r.reason ?? "", paused: r.paused ?? null, runId: r.runId ?? "" } });
      }
      // P-AGENT.13: run traces — file-backed provenance under .omp/agent-runs/traces/ (the desktop holds
      // agent_obs.duckdb read-only, so files are the v1 store; see ADR-0141 delta note).
      // P-AGENT.12: the DYNAMIC half of the Builder's tool catalog: tools discovered from the user's
      // ENABLED MCP servers, under the exact `mcp__<server>_<tool>` names omp registers at runtime (so the
      // compiled allow-list matches). Fail-soft: unreachable servers report an error and the picker just
      // shows the built-ins; a probe can never break the Builder.
      if (p === "/api/agent/tools") {
        const results = await probeEnabledServers(listMcpServers());
        return json({
          ok: true,
          data: {
            tools: results.flatMap((r) => r.tools),
            servers: results.map((r) => ({ server: r.server, ok: r.ok, count: r.tools.length, error: r.error ?? "" })),
          },
        });
      }
      if (p === "/api/agent/traces") {
        const spec = url.searchParams.get("spec") ?? "";
        return json({ ok: true, data: { traces: listTraces(currentWorkspace(), spec || undefined) } });
      }
      if (p === "/api/agent/trace") {
        const id = url.searchParams.get("id") ?? "";
        return json({ ok: true, data: { trace: loadTrace(currentWorkspace(), id) } });
      }
      // P-AGENT.11a: resolve a parked approval checkpoint. Deny is terminal; unknown/expired ids refuse.
      if (p === "/api/agent/run/approve" && req.method === "POST") {
        const b = await readBody<{ runId?: unknown; approve?: unknown; reason?: unknown }>(req);
        const runId = typeof b.runId === "string" ? b.runId : "";
        const r = approveAgentRun(runId, b.approve === true, typeof b.reason === "string" ? b.reason : undefined);
        return json({ ok: r.ok, data: { output: r.output ?? "", error: r.error ?? "", blocked: !!r.blocked, reason: r.reason ?? "", paused: r.paused ?? null, runId: r.runId ?? "" } });
      }
      // P-APPEAR.1: the personalized chat-interface background (image + display mode). Its own file, so
      // the hot settings load() never parses the image data URL.
      if (p === "/api/chat-bg") {
        if (req.method === "POST") { const b = await readBody<Partial<ChatBg>>(req); const r = saveChatBg(b); return json({ ok: r.ok, data: r.ok ? r.data : null, error: r.error }); }
        return json({ ok: true, data: loadChatBg() });
      }
      // P-EXEC.3: "TLDR" - explain an intimidating command in plain terms via a cheap keyed model.
      if (p === "/api/explain" && req.method === "POST") {
        const b = await readBody<{ command?: unknown }>(req);
        const cmd = String(b.command ?? "");
        // CUI lockdown: explainCommand refuses its direct keyed path (Anthropic / OpenAI / Gemini) and the SAME
        // prompt goes through the omp util session instead, which Backend.complete pins to an allowed model
        // (AskSage, or a user-lock DGX enclave provider) or refuses with an audit.
        let r = await explainCommand(cmd, asksageOnly() || managedAsksageOnly()); // direct keyed path first (cheapest, no session spawn)
        // P-EXEC.3 fix: OAuth-only users have NO direct API key - don't dead-end them. Route the SAME
        // inert-DATA prompt through the omp session (which holds the OAuth/key auth) with a cheap accessible
        // model. Uses the dedicated util connection, so it never clobbers the live chat turn.
        if (!r.ok && (r.lockdown || /Add an Anthropic/.test(r.error ?? ""))) {
          const trimmed = cmd.trim();
          if (trimmed && trimmed.length <= 8000) {
            try {
              const pin = backend.completionModel(backend.checkerModelInfo().recommended || undefined); // cheapest accessible (OAuth-safe), clamped under lockdown
              if (!pin.ok) {
                emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "explain-lockdown", reason: (pin.error ?? "no allowed model").slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
                return json({ ok: false, data: { ok: false, error: pin.error }, error: pin.error });
              }
              const model = pin.model;
              const text = (await backend.complete(EXPLAIN_SYSTEM, explainUserPrompt(trimmed), { model, idleMs: 20_000 })).trim();
              r = text
                ? { ok: true, text, model: model ? model.replace(/^[^/]*\//, "") : undefined }
                : { ok: false, error: "Could not explain right now. Make sure a provider is connected in Settings, then try again." };
            } catch { r = { ok: false, error: "Could not explain right now. Make sure a provider is connected in Settings, then try again." }; }
          }
        }
        return json({ ok: r.ok, data: r, error: r.error });
      }
      // P-BRIEF.4 (ADR-0113) + P-VOICE.1 (ADR-0115): SYNTHESIZE the podcast to WAV via a TTS backend,
      // returned base64 for the renderer to play + download. Providers:
      //   local-tts  → self-hosted Kokoro (air-gap; no key; LUCID_TTS_URL, default :8880)
      //   openai-tts → ChatGPT/OpenAI TTS (needs OPENAI_API_KEY)
      //   elevenlabs → ElevenLabs (needs ELEVENLABS_API_KEY; two-host uses the user's favorite voices)
      // Fail-safe: a missing key is an actionable note; a synth failure returns the note (never a 500).
      if (p === "/api/brief/audio" && req.method === "POST") {
        const b = await readBody<{ provider?: unknown; voiceId?: unknown }>(req);
        const provider = b.provider === "local-tts" ? "local-tts" : b.provider === "elevenlabs" ? "elevenlabs" : b.provider === "dots-tts" ? "dots-tts" : "openai-tts";
        // CUI lockdown: the podcast script is repo content, so a cloud engine is refused (and audited) first.
        const lockdownRefusal = voiceLockdownRefusal("tts", provider, voiceSettings());
        if (lockdownRefusal) return json({ ok: false, data: { note: lockdownRefusal, audioB64: null, mime: "audio/wav", turns: 0, blocked: true }, error: lockdownRefusal });
        const pickedVoice = typeof b.voiceId === "string" && b.voiceId ? b.voiceId : "";
        // P-REPORTS.FIT1 (ADR-0701): the audio narrates the report just generated (its repos, period and role)
        const script = buildPodcastScript(briefUpdateOrWorkspace(), lastBrief?.role);
        let backend: PodcastBackend;
        if (provider === "dots-tts") {
          // P-VOICE.6: the podcast through the user's own cloned voices. Host = the picked/stored voice;
          // Engineer = the next favorite when one exists (mirrors the ElevenLabs pairing below).
          const v = voiceSettings();
          const host = pickedVoice || v.ttsVoice || v.ttsVoiceFavorites[0] || "";
          if (!host) return json({ ok: true, data: { note: "Pick one of your DGX voices first (Settings \u2192 Voice).", audioB64: null, mime: "audio/wav", turns: 0 } });
          const engineer = v.ttsVoiceFavorites.find((id) => id !== host) || host;
          backend = new OpenAiCompatibleTtsBackend({ baseUrl: v.dotsTtsUrl, model: v.dotsTtsModel, voices: { Host: host, Engineer: engineer, default: host } });
        } else if (provider === "local-tts") {
          backend = new OpenAiCompatibleTtsBackend({ baseUrl: process.env.LUCID_TTS_URL || "http://localhost:8880", model: process.env.LUCID_TTS_MODEL || "kokoro", voices: { Host: "af_heart", Engineer: "am_onyx", default: "af_heart" } });
        } else if (provider === "elevenlabs") {
          const key = process.env.ELEVENLABS_API_KEY;
          if (!key) return json({ ok: true, data: { note: "Add your ElevenLabs API key (Settings → Voice) to use ElevenLabs TTS.", audioB64: null, mime: "audio/wav", turns: 0 } });
          const v = voiceSettings();
          const host = pickedVoice || v.ttsVoice || v.ttsVoiceFavorites[0]; // the picker's choice wins for this run
          const engineer = v.ttsVoiceFavorites.find((id) => id !== host) || host;
          backend = new ElevenLabsTtsBackend({ apiKey: key, voices: { ...(host ? { Host: host } : {}), ...(engineer ? { Engineer: engineer } : {}), ...(host ? { default: host } : {}) } });
        } else {
          const key = process.env.OPENAI_API_KEY;
          if (!key) return json({ ok: true, data: { note: "Add your OpenAI API key (Providers → OpenAI) to use ChatGPT TTS, or choose Local TTS (Kokoro) / ElevenLabs.", audioB64: null, mime: "audio/wav", turns: 0 } });
          backend = new OpenAiCompatibleTtsBackend({ baseUrl: process.env.OPENAI_TTS_URL || "https://api.openai.com", apiKey: key, model: process.env.OPENAI_TTS_MODEL || "gpt-4o-mini-tts", voices: { Host: "nova", Engineer: "onyx", default: "alloy" } });
        }
        const result = await backend.synthesize(script);
        const audioB64 = result.audio ? Buffer.from(result.audio).toString("base64") : null;
        return json({ ok: !!audioB64, data: { note: result.note, audioB64, mime: "audio/wav", turns: script.turns.length }, error: audioB64 ? undefined : result.note });
      }
      // P-VOICE.1 (ADR-0115): voice config (STT engine + TTS voice/favorites). GET reads; POST patches.
      if (p === "/api/voice-settings") {
        if (req.method === "POST") { const b = await readBody<Record<string, unknown>>(req); setVoiceSettings(b as never); await settingsSaved(); }
        return json({ ok: true, data: voiceSettings() });
      }
      // P-JEV.1 (ADR-0374): the judgment backend (omp `providers.judgmentProvider`). GET returns the stored
      // choice AND the effective value after the lockdown clamp, so the card can say why they differ. POST
      // persists the choice and restarts the omp child, because the overlay is written at spawn.
      // P-JEV.2 (ADR-0377): both answers also carry `configured`: can Jev answer a judgment in the running
      // child (effective mode + a saved TypeSafe key). The chat's per-turn "Jev not consulted" note is gated
      // on it, so a user who never set Jev up is never told about it.
      // P-JEV.5 (ADR-0416): the answer also carries the judge CHAIN omp is told at the next spawn and the
      // local judges banned after failing more than once; the reset forgets those failures and restarts.
      if (p === "/api/judgment") {
        if (req.method === "POST") {
          const b = await readBody<{ mode?: unknown }>(req);
          const before = judgePlan().chain.join(",");
          setJudgmentProvider(b.mode);
          await settingsSaved();
          const plan = judgePlan();
          if (plan.chain.join(",") !== before) backend.restart();
          return json({ ok: true, data: judgmentView(plan) });
        }
        return json({ ok: true, data: judgmentView(judgePlan()) });
      }
      // P-MODEL.11 (ADR-0602): may a subagent call pick its model. GET answers the stored choice, the effective
      // value after the AskSage-lockdown and org-policy clamps, and which clamp applies. POST persists the choice
      // and restarts the main omp child when the effective value changes, because the overlay is written at
      // spawn; fleet lanes take it at their next start.
      if (p === "/api/per-call-model") {
        if (req.method === "POST") {
          const b = await readBody<{ setting?: unknown }>(req);
          const before = perCallModelView().effective;
          setPerCallModelSetting(b.setting);
          await settingsSaved();
          const view = perCallModelView();
          if (view.effective !== before) backend.restart();
          return json({ ok: true, data: view });
        }
        return json({ ok: true, data: perCallModelView() });
      }
      if (p === "/api/judgment/bans/reset" && req.method === "POST") {
        const had = judgePlan().banned.length > 0;
        resetJudgeBans();
        if (had) backend.restart(); // the running child holds the ban in memory; a fresh spawn reads the ledger
        return json({ ok: true, data: judgmentView(judgePlan()) });
      }
      // P-JEV.2 (ADR-0377): the omp child reports each typed judgment here (the judgment extension wraps
      // pi-ai's judge classes in-process and AWAITS this POST, so the chat has the row before omp acts on the
      // answer). Same token'd self-report shape as /api/tool/meta. Parsed at this boundary, never trusted
      // because it was JSON; an unparseable body is ignored, never an error the child could stall on.
      // P-JEV.5 (ADR-0416): a FAILED judgment by a local model counts against it; from the second failure the
      // model is banned (left out of the chain at the next spawn; the child skips it at once). P-JEV.6
      // (ADR-0421): a judge whose account says the model does not exist is banned from that one answer.
      // P-EGRESS.3 (ADR-0864): `target` is "master" or the lane that asks; any other omp has nobody to ask.
      if (p === "/api/agent/web-read" && req.method === "POST") {
        srv.timeout(req, 0); // open until the user answered
        const b = await readBody<{ target?: unknown; tool?: unknown; targets?: unknown }>(req);
        const target = String(b.target ?? ""), tool = String(b.tool ?? "read").slice(0, 80);
        const targets = parseWebTargets(b.targets);
        if (!targets) return json({ ok: false, error: "no web address given" });
        const lane = target !== "" && target !== "master";
        return json({ ok: true, data: await (lane ? (rustLanes ?? fleet).webRead(target, tool, targets, req.signal) : backend.webRead(tool, targets, target === "master", req.signal, fromChat)) });
      }
      // P-AUTO.FULL2 (ADR-0865): what omp cannot ask about itself: a sub-agent's command, and every web search.
      if (p === "/api/agent/tool-approval" && req.method === "POST") {
        srv.timeout(req, 0); // open until the user answered
        const b = await readBody<{ target?: unknown; tool?: unknown; input?: unknown; precheck?: unknown; agent?: unknown }>(req);
        const target = String(b.target ?? ""), tool = String(b.tool ?? "").slice(0, 80);
        const lane = target !== "" && target !== "master";
        if (b.precheck === true) return json({ ok: true, data: lane ? await (rustLanes ?? fleet).precheckCall(target, tool, b.input) : backend.precheckCall(tool, b.input) });
        return json({ ok: true, data: await (lane ? rustLanes ? rustLanes.approveCall(target, tool, b.input, req.signal) : fleet.approveCall(target, tool, b.input) : backend.approveCall(tool, b.input, target === "master", typeof b.agent === "string" ? b.agent : undefined, req.signal, fromChat)) });
      }
      if (p === "/api/judgment/trace" && req.method === "POST") {
        const report = parseJudgmentReport(await readBody<unknown>(req));
        if (report?.error) {
          const before = judgePlan().banned.length;
          const banned = noteJudgeFailure(report, judgePlan().localProviders);
          if (banned.length > before) {
            console.error(`[judgment] ${report.label} is no longer asked as a judge (${report.error.slice(0, 120)}); Settings > Judgment resets this`);
            Object.assign(process.env, judgeBanEnv(judgePlan().localProviders, banned));
          }
        }
        return json({ ok: true, data: { noted: !!report && backend.noteJudgment(report) } });
      }
      // P-VOICE.1 + P-VOICE.2 (ADR-0247): list the selectable voices for ONE engine, so the picker works for
      // every engine rather than only ElevenLabs. OpenAI and Kokoro publish a FIXED voice set with no list
      // endpoint, so those come from the static catalog; ElevenLabs is per-account and fetched live.
      // `?provider=` previews another engine's voices without committing the setting.
      if (p === "/api/voices") {
        const v = voiceSettings();
        const provider = normalizeTtsProvider(url.searchParams.get("provider") || v.ttsProvider);
        const selected = resolveVoice(provider, provider === v.ttsProvider ? v.ttsVoice : "");
        const engines = await ttsEngines();
        const base = { provider, engines, favorites: v.ttsVoiceFavorites, selected, autoSpeak: v.ttsAutoSpeak, conversation: v.ttsConversation };
        // P-VOICE.6: dots.tts voices are per-BOX (the user's cloned voices) and fetched live, like
        // ElevenLabs' per-account list. A dead tunnel returns [] plus the same reason the picker shows.
        if (provider === "dots-tts") {
          try {
            const res = await fetch(`${v.dotsTtsUrl.replace(/\/+$/, "")}/v1/voices`, { signal: AbortSignal.timeout(4000) });
            return json({ ok: true, data: { ...base, voices: mapDotsVoices(await res.json()) } });
          } catch (e) {
            return json({ ok: true, data: { ...base, voices: [], note: clientError(e, `No dots.tts service answered at ${v.dotsTtsUrl} - bring the SSH forward / VPN up, or fix the URL.`) } });
          }
        }
        if (provider !== "elevenlabs") return json({ ok: true, data: { ...base, voices: voicesForProvider(provider) } });
        // CUI lockdown: the engine is refused, so its account is not contacted for a voice list either.
        const elLocked = voiceLockdownRefusal("tts", "elevenlabs", v, false);
        if (elLocked) return json({ ok: true, data: { ...base, voices: [], note: elLocked } });
        const key = process.env.ELEVENLABS_API_KEY;
        if (!key) return json({ ok: true, data: { ...base, voices: [], note: "Add your ElevenLabs API key (Settings → Voice) to list voices." } });
        try { return json({ ok: true, data: { ...base, voices: await listElevenVoices({ apiKey: key }) } }); }
        catch (e) { return json({ ok: true, data: { ...base, voices: [], note: clientError(e, "Could not list voices. Check the provider key/URL.") } }); }
      }
      // P-VOICE.7: portable voice endpoints. GET scans the handoff mailbox then lists; import is the
      // manual-upload fallback (the renderer posts the file's text); activate makes an endpoint THE
      // speaking engine in one click; remove forgets it.
      if (p === "/api/voice/endpoints") {
        const scan = await scanVoiceEndpointHandoff();
        const v = voiceSettings();
        return json({ ok: true, data: { endpoints: v.voiceEndpoints, active: v.activeVoiceEndpointId, handoffDir: voiceEndpointHandoffDir(), ...scan } });
      }
      if (p === "/api/voice/endpoints/import" && req.method === "POST") {
        const b = await readBody<{ json?: unknown }>(req);
        let parsedJson: unknown;
        try { parsedJson = JSON.parse(String(b.json ?? "")); }
        catch { return json({ ok: false, error: "That file is not JSON." }); }
        const r = parseVoiceEndpointConfig(parsedJson);
        if (!r.ok) return json({ ok: false, error: r.reason });
        importVoiceEndpoint(r.config);
        await settingsSaved();
        const v = voiceSettings();
        return json({ ok: true, data: { endpoints: v.voiceEndpoints, active: v.activeVoiceEndpointId, imported: r.config.id } });
      }
      if (p === "/api/voice/endpoints/activate" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        activateVoiceEndpoint(typeof b.id === "string" ? b.id : "");
        await settingsSaved();
        const v = voiceSettings();
        return json({ ok: true, data: { endpoints: v.voiceEndpoints, active: v.activeVoiceEndpointId, url: v.dotsTtsUrl } });
      }
      if (p === "/api/voice/endpoints/remove" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        removeVoiceEndpoint(typeof b.id === "string" ? b.id : "");
        await settingsSaved();
        const v = voiceSettings();
        return json({ ok: true, data: { endpoints: v.voiceEndpoints, active: v.activeVoiceEndpointId } });
      }
      // P-VOICE.6: compress a settled reply into a short SPOKEN digest (slow-engine mode). The verbatim
      // text stays in the composer; only the audio narration shrinks. Uses the session's own completion
      // seam (backend.complete), fail-soft: any failure returns the empty digest and the caller falls
      // back to speaking the tail verbatim rather than losing speech entirely.
      if (p === "/api/voice/digest" && req.method === "POST") {
        const b = await readBody<{ text?: unknown }>(req);
        const text = String(b.text ?? "").slice(0, 16_000);
        if (!text.trim()) return json({ ok: true, data: { digest: "" } });
        try {
          const d = digestSpokenReply(text);
          const out = await backend.complete(d.system, d.user);
          return json({ ok: true, data: { digest: (out ?? "").trim().slice(0, 1200) } });
        } catch (e) {
          return json({ ok: true, data: { digest: "", note: clientError(e, "digest unavailable") } });
        }
      }
      // P-VOICE.1: transcribe recorded mic audio \u2192 text. Provider from settings: elevenlabs (cloud Scribe)
      // or whisper (offline OpenAI-compatible server). The transcript is ordinary user input (scanned on send).
      if (p === "/api/transcribe" && req.method === "POST") {
        const b = await readBody<{ audioB64?: unknown; mime?: unknown; language?: unknown }>(req);
        const audio = typeof b.audioB64 === "string" && b.audioB64 ? new Uint8Array(Buffer.from(b.audioB64, "base64")) : new Uint8Array();
        const r = await transcribeClip(audio, typeof b.mime === "string" ? b.mime : undefined, typeof b.language === "string" ? b.language : undefined);
        return json({ ok: true, data: r });
      }
      // P-STT.2b: the no-code managed offline-Whisper lifecycle (hardware-gated install / start / stop / status).
      if (p === "/api/whisper/status") return json({ ok: true, data: whisperRuntimeStatus(whisperDeps()) });
      if (p === "/api/whisper/install" && req.method === "POST") {
        const wb = await readBody<{ tier?: unknown }>(req);
        // P-STT.7: a dev run with no binary stages the pinned whisper-server FIRST, so Install & start
        // means what it says on every path (previously it downloaded a model no server could load).
        const staged = await ensureWhisperBinary();
        if (staged) return json({ ok: false, data: { ok: false, reason: staged }, error: staged });
        const rr = await installWhisper(whisperDeps(), typeof wb.tier === "string" ? (wb.tier as WhisperTier) : undefined, () => {});
        return json({ ok: rr.ok, data: rr, error: rr.reason });
      }
      if (p === "/api/whisper/start" && req.method === "POST") {
        const wb = await readBody<{ tier?: unknown }>(req);
        const staged = await ensureWhisperBinary(); // P-STT.7: same stage-on-demand as install
        if (staged) return json({ ok: false, data: { ok: false, reason: staged }, error: staged });
        const rr = await startWhisper(whisperDeps(), { tier: typeof wb.tier === "string" ? (wb.tier as WhisperTier) : undefined });
        if (rr.ok) { whisperTier = rr.tier; whisperOnDemand?.switched(true); }
        return json({ ok: rr.ok, data: rr, error: rr.reason });
      }
      if (p === "/api/whisper/stop" && req.method === "POST") { whisperOnDemand?.switched(false); const rr = await stopWhisper(whisperDeps()); return json({ ok: rr.ok, data: rr }); }
      // P-STT.6 (ADR-0267): delete a downloaded model's weights (reclaim disk; the only path for the
      // no-longer-offered medium/large tiers). Fail-closed on the running tier - stop the server first.
      if (p === "/api/whisper/remove" && req.method === "POST") {
        const wb = await readBody<{ tier?: unknown }>(req);
        const rr = removeWhisperModel(whisperDeps(), (typeof wb.tier === "string" ? wb.tier : "") as WhisperTier);
        return json({ ok: rr.ok, data: rr, error: rr.reason });
      }
      // The omp Chrome browser relay (browser_relay_host.ts): the per-user native-messaging host, running LUCID's own omp.
      // install is refused (403, with the reason) under the `browserRelay: "off"` policy.
      if (p === "/api/browser-relay/status") return json({ ok: true, data: await relayHostStatus(relayHostDeps(), managedBrowserRelay()) });
      if (p === "/api/browser-relay/install" && req.method === "POST") {
        const rb = await readBody<{ extensionDir?: unknown; loadIntoChrome?: unknown }>(req);
        try {
          const rr = await installRelayHost(relayHostDeps(), managedBrowserRelay(), {
            ...(typeof rb.extensionDir === "string" && rb.extensionDir.trim() ? { extensionDir: rb.extensionDir.trim() } : {}),
            loadIntoChrome: rb.loadIntoChrome === true,
          });
          return json({ ok: rr.ok, data: rr, error: rr.ok ? undefined : rr.message });
        } catch (e) {
          if (e instanceof RelayInstallRefused) return Response.json({ ok: false, error: e.message }, { status: 403, headers: { "cache-control": "no-store" } });
          throw e;
        }
      }
      // P-VOICE.1 + P-VOICE.2: read arbitrary text aloud (assistant replies, an AAR summary), selected voice.
      if (p === "/api/tts/speak" && req.method === "POST") {
        const b = await readBody<{ text?: unknown; voiceId?: unknown; provider?: unknown }>(req);
        const text = String(b.text ?? "").slice(0, 8000);
        if (!text.trim()) return json({ ok: true, data: { audioB64: null, mime: "audio/mpeg", note: "nothing to speak" } });
        const v = voiceSettings();
        const provider = typeof b.provider === "string" && b.provider ? normalizeTtsProvider(b.provider) : v.ttsProvider;
        // CUI lockdown: refused fail-closed (and audited) BEFORE any text leaves for a cloud engine.
        const lockdownRefusal = voiceLockdownRefusal("tts", provider, v);
        if (lockdownRefusal) return json({ ok: true, data: { audioB64: null, mime: "audio/mpeg", note: lockdownRefusal, blocked: true } });
        try {
          // P-VOICE.2: the SAME readiness reason the picker shows, so a failure never contradicts the menu
          // (notably: an OpenAI OAuth sign-in cannot reach the speech API - only a platform key can).
          const status = (await ttsEngines()).find((e) => e.id === provider);
          if (status && !status.ready) return json({ ok: true, data: { audioB64: null, mime: "audio/mpeg", note: status.reason } });
          if (provider === "elevenlabs") {
            const key = process.env.ELEVENLABS_API_KEY!;
            const voiceId = (typeof b.voiceId === "string" && b.voiceId) || v.ttsVoice || v.ttsVoiceFavorites[0];
            const out = await elevenLabsSpeak(text, { apiKey: key, voiceId, format: "mp3" });
            return json({ ok: true, data: { audioB64: Buffer.from(out.audio).toString("base64"), mime: out.mime, note: "" } });
          }
          // P-VOICE.6: dots.tts speaks the SAME OpenAI /v1/audio/speech shape the Kokoro path uses, so the
          // one compatible backend covers all three self-hosted/platform engines; only base URL + model differ.
          if (provider === "dots-tts") {
            const voice = resolveVoice(provider, (typeof b.voiceId === "string" && b.voiceId) || v.ttsVoice);
            if (!voice) return json({ ok: true, data: { audioB64: null, mime: "audio/wav", note: "Pick one of your DGX voices first (Settings \u2192 Voice)." } });
            const backend = new OpenAiCompatibleTtsBackend({ baseUrl: v.dotsTtsUrl, model: v.dotsTtsModel, voices: { default: voice } });
            const r = await backend.synthesize({ title: "read", turns: [{ speaker: "default", text }] });
            const audioB64 = r.audio ? Buffer.from(r.audio).toString("base64") : null;
            return json({ ok: true, data: { audioB64, mime: "audio/wav", note: audioB64 ? "" : r.note } });
          }
          const kokoro = provider === "local-tts";
          const key = kokoro ? undefined : process.env.OPENAI_API_KEY; // presence guaranteed by the readiness check above
          // P-VOICE.2: honor the SELECTED voice (this was pinned to alloy/af_heart, which made the picker a
          // no-op for these engines). resolveVoice falls back to the engine default when the stored id
          // belongs to a different engine, so a mid-session provider switch can't 400 the request.
          const voice = resolveVoice(provider, (typeof b.voiceId === "string" && b.voiceId) || v.ttsVoice);
          const backend = new OpenAiCompatibleTtsBackend({ baseUrl: kokoro ? (process.env.LUCID_TTS_URL || "http://localhost:8880") : (process.env.OPENAI_TTS_URL || "https://api.openai.com"), apiKey: key, model: kokoro ? (process.env.LUCID_TTS_MODEL || "kokoro") : (process.env.OPENAI_TTS_MODEL || "gpt-4o-mini-tts"), voices: { default: voice } });
          const r = await backend.synthesize({ title: "read", turns: [{ speaker: "default", text }] });
          const audioB64 = r.audio ? Buffer.from(r.audio).toString("base64") : null;
          return json({ ok: true, data: { audioB64, mime: "audio/wav", note: audioB64 ? "" : r.note } });
        } catch (e) {
          return json({ ok: true, data: { audioB64: null, mime: "audio/mpeg", note: clientError(e, "TTS failed. Check the provider key/URL.") } });
        }
      }
      // In-app folder browser (works in the browser build AND Electron). Full-tree traversal
      // (ADR-0103/P-FS.1, superseding ADR-0022 M1): the local authenticated user can browse anywhere on
      // the machine, optionally confined to an org's managed `workspaceRoots`. The endpoint stays behind
      // ADR-0022's still-intact transport gates — loopback bind (H1) + Origin/Host/CSRF + token (H2).
      if (p === "/api/fs/list") {
        return json({ ok: true, data: listDir(url.searchParams.get("path"), { allowedRoots: managedWorkspaceRoots() }) });
      }
      // P-FS.2 (ADR-0265): open the REAL OS folder dialog from the browser build. The GUI server runs on
      // the same machine as the browser (loopback bind, H1), so it shows Explorer / Finder / zenity itself
      // and returns the chosen path. `supported:false` = headless or no dialog binary; the renderer then
      // falls back to the in-app browser (ADR-0103). A CANCEL is `supported:true, path:null` and the
      // renderer must NOT re-prompt. POST: it blocks on user interaction and must never be cacheable.
      if (p === "/api/fs/pickfolder" && req.method === "POST") {
        const b = await readBody<{ title?: unknown; buttonLabel?: unknown }>(req);
        const r = await pickFolderNative({
          title: typeof b.title === "string" ? b.title : undefined,
          buttonLabel: typeof b.buttonLabel === "string" ? b.buttonLabel : undefined,
          helperFallback: process.platform === "win32" ? repoAsset("bin", "lucid-appcontainer.exe") : undefined, // P-SANDBOX.13b
        });
        return json({ ok: true, data: r });
      }
      // P-PREVIEW.3b (ADR-0096): may a remote URL load in the preview iframe? Reuses the egress allow-list /
      // managed ceiling (ADR-0062/0094) — a remote preview reaches the internet, so it only loads for a site
      // the user already approved; anything else stays gated (the agent requests it via the normal flow).
      if (p === "/api/preview/egress-check") {
        const target = url.searchParams.get("url") ?? "";
        return json({ ok: true, data: { allow: !!target && egressDecision(target) === "allow" } });
      }
      // P-PREVIEW.4 (ADR-0096): return a LOCAL previewable file's CONTENT so the renderer can show it via
      // the iframe's `srcdoc`. Needed because the renderer is served over http and Chromium blocks a
      // `file://` iframe from an http origin — so `iframe.src = file://…` never rendered. The authenticated
      // bridge fetches this (transport gate: loopback + token), then sets srcdoc (same hardened sandbox).
      // Gated to a local .html/.htm/.svg file, existing, ≤ 5 MB. Read-only; the local user could read it anyway.
      if (p === "/api/preview/file") {
        const target = (url.searchParams.get("path") ?? "").trim();
        const r = readPreviewFile(target);
        // P-PREVIEW.12: `html` + `label` are unchanged for existing callers; `kind` + `mime` are additive
        // so a caller can tell a markdown report from an app, and `bytes` is base64 so an image can come
        // through this JSON route as well as the raw /serve one.
        return json(r.ok
          ? { ok: true, data: { html: r.html, label: r.label, kind: r.kind, mime: r.mime, ...(r.bytes ? { bytes: Buffer.from(r.bytes).toString("base64") } : {}) } }
          : { ok: false, error: r.error });
      }
      // P-PREVIEW-PWA.4 (ADR-0335): does this target resolve, WITHOUT reading it? The /serve route answers a
      // failed preview with HTTP 200 and an HTML body that says so (an iframe pointed at a 404 shows the
      // browser's own error chrome instead of our message), so nothing on the client could distinguish a
      // rendered preview from a rendered failure. That is how the phone auto-send captured an error page and
      // published it to a guest as a permanent snapshot. One `stat`, no read, no inlining.
      if (p === "/api/preview/probe") {
        const target = (url.searchParams.get("path") ?? "").trim();
        // P-PREVIEW-CURTAIN.1 (ADR-0621): a LOOPBACK dev server (the agent's `npm run dev`) is asked too, only
        // when the curtain says so (`remote=1`), so "connection refused" or an HTTP error never reaches the
        // screen. Loopback only: anything else is the egress gate's business, and this answers with a status
        // and a length, never the body.
        if (url.searchParams.get("remote") === "1" && /^https?:\/\//i.test(target)) {
          let host = "";
          try { host = new URL(target).hostname.toLowerCase(); } catch { /* not a URL */ }
          if (host !== "localhost" && host !== "127.0.0.1" && host !== "[::1]" && host !== "::1") return json({ ok: true, data: { resolves: false, error: "not a loopback URL" } });
          try {
            // Redirects are NOT followed: a loopback hop to a remote host would be engine egress. A 3xx counts
            // as answering (the frame follows it under the egress rules it always had), with no length.
            const res = await fetch(target, { redirect: "manual", signal: AbortSignal.timeout(3000) });
            if (res.status >= 400) return json({ ok: true, data: { resolves: false, status: res.status, error: `HTTP ${res.status}` } });
            const bytes = res.ok ? (await res.arrayBuffer()).byteLength : undefined;
            return json({ ok: true, data: { resolves: true, kind: "remote", status: res.status, ...(bytes === undefined ? {} : { bytes }) } });
          } catch {
            return json({ ok: true, data: { resolves: false, error: "connection refused or timed out" } });
          }
        }
        const r = probePreviewFile(target);
        return json({ ok: true, data: r.ok ? { resolves: true, kind: r.kind, bytes: r.bytes } : { resolves: false, error: r.error } });
      }
      // P-PREVIEW.4b (ADR-0096): serve a local previewable file's CONTENT as an HTML document with its OWN
      // per-frame CSP (PREVIEW_FRAME_CSP), loaded by the renderer via `iframe.src`. A `srcdoc` frame inherits
      // the renderer's `script-src 'self'`, which blocked a previewed app's inline scripts (it rendered only
      // its static HTML). Served via `src`, the document carries PREVIEW_FRAME_CSP: inline JS/CSS run, but
      // `connect-src 'none'` blocks all network egress. The opaque-origin sandbox (set on the iframe) keeps
      // it off LUCID's origin. Behind the transport gate (loopback + token, here via `?t=`). Read-only.
      // P-PREVIEW.3a-shot (ADR-0096): the renderer proactively caches a PNG of the current preview here after
      // each render (capturePage is Electron-only and lives in the main process, unreachable from omp). The
      // agent's `preview_screenshot` tool then FETCHES it from /api/preview/shot below. In-memory, last-writer-wins.
      if (p === "/api/preview/shot-cache" && req.method === "POST") {
        const b = await req.json().catch(() => null) as { png?: unknown } | null;
        latestPreviewShot = typeof b?.png === "string" && b.png.startsWith("data:image/") ? b.png : latestPreviewShot;
        return json({ ok: true, data: { cached: !!latestPreviewShot } });
      }
      // P-PREVIEW.6b (ADR-0153): the agent's `preview_inspect` tool (omp subprocess) reads the live preview
      // DOM. The iframe is opaque-origin sandboxed, so this request is HELD here until the RENDERER runs the
      // query on the frame (via the postMessage bridge) and posts the result back — or an 8s timeout returns a
      // helpful "no preview open" message. Read-only by construction (the command only describes a query).
      if (p === "/api/preview/inspect") {
        // P-PREVIEW.11b (ADR-0308): glow the panel from the ROUTE the agent hit. The old title-sniffing
        // path in acp_backend cannot see a custom tool once intent tracing rewrites the ACP title, so
        // every preview pill was dark. Emitted BEFORE the await so the pill shows during the wait.
        backend.notePreviewActivity("inspect");
        const { id, promise } = inspectRelay.enqueue({ selector: url.searchParams.get("selector") ?? undefined, what: url.searchParams.get("what") ?? undefined });
        const t = setTimeout(() => inspectRelay.abandon(id, { error: "no preview is open (or it didn't respond). Open a preview first, then inspect it" }), 8000);
        const result = await promise; clearTimeout(t);
        return json({ ok: true, data: { result } });
      }
      // P-PREVIEW.6c (ADR-0153): the agent's preview_click / preview_type tools — a STRUCTURED action (a named
      // op on a CSS selector) through the same held relay + bridge. Same fail-closed timeout. No arbitrary JS.
      if (p === "/api/preview/act") {
        backend.notePreviewActivity("act"); // P-PREVIEW.11b (ADR-0308): as above, before the await
        const { id, promise } = inspectRelay.enqueue({ action: url.searchParams.get("action") ?? undefined, selector: url.searchParams.get("selector") ?? undefined, value: url.searchParams.get("value") ?? undefined });
        const t = setTimeout(() => inspectRelay.abandon(id, { error: "no preview is open (or it didn't respond). Open a preview first, then act on it" }), 8000);
        const result = await promise; clearTimeout(t);
        return json({ ok: true, data: { result } });
      }
      // The renderer pulls the next queued inspect command (poll while a preview is open) …
      if (p === "/api/preview/inspect/next") {
        return json({ ok: true, data: inspectRelay.next() ?? { none: true } });
      }
      // … runs it on the sandboxed frame via postMessage, and posts the result back (resolves the held tool call).
      if (p === "/api/preview/inspect/result" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; result?: unknown }>(req);
        const resolved = typeof b.id === "string" ? inspectRelay.resolve(b.id, b.result) : false;
        return json({ ok: true, data: { resolved } });
      }
      if (p === "/api/preview/shot") {
        // P-PREVIEW.11b (ADR-0308): only the agent's preview_screenshot tool GETs this (the renderer
        // PUSHES to /api/preview/shot-cache and polls the relay routes), so a hit here is unambiguously
        // the agent looking at its own work - safe to glow the panel on.
        backend.notePreviewActivity("screenshot");
        return json({ ok: true, data: { png: latestPreviewShot } });
      }
      // P-PREVIEW.11 (ADR-0308): the agent's `preview_open` tool reports ITSELF here, instead of the
      // desktop pattern-matching omp's ACP call title. With intent tracing on (omp injects an `i` field
      // into every tool schema), buildToolTitle returns the model's intent prose, so the
      // `"preview_open: <path>"` title the old detection keyed on never arrives - and the ACP update
      // carries no tool-name field at all. Same shape as the shot/inspect/act channels beside it: the omp
      // child inherits a ready token'd URL (LUCID_PREVIEW_OPEN_URL) and POSTs the path. backend.openPreview
      // emits into the ACTIVE turn stream, and the renderer still re-gates the path through resolvePreview
      // + readPreviewFile before anything renders, so this is a trigger, never a trust bypass.
      if (p === "/api/preview/open" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        const target = typeof b.path === "string" ? b.path : "";
        const opened = backend.openPreview(target);
        // P-PREVIEW.12: close the feedback loop the agent never had. The frame CSP allows NO remote
        // origins, so a model's CDN <script src>, remote <img>, webfont or fetch() is refused and the
        // page renders blank or broken - previously with no signal to the user AND none to the model, so
        // it could not self-correct and would just try again. Report what was refused, in the tool's own
        // result, phrased as the fix (inline it, or vendor the asset next to the file and use a relative
        // path). HTML only: the other kinds have no remote refs to block. Best-effort, and never a gate:
        // a read failure here must not stop the panel from opening.
        let blocked = "";
        try {
          const r = readPreviewFile(target);
          if (r.ok && r.kind === "html") blocked = blockedRefsMessage(findBlockedRefs(r.html));
        } catch { /* the panel still opens; the agent simply gets no blocked-ref advice */ }
        return json({ ok: true, data: { opened, ...(blocked ? { blocked } : {}) } });
      }
      // P-EVAL.4 (ADR-0318): the omp child reports the REAL name of each tool call here. Same token'd
      // self-report shape as /api/preview/open above, and for the same structural reason: omp's ACP
      // tool_call update carries only a coarse `kind` ("other" for every custom + MCP tool) plus a title
      // that intent tracing rewrites to model prose, so the desktop cannot identify a tool from the
      // stream alone. The hook API inside omp CAN, so it posts `{ id, name, ok? }` and the backend joins
      // on toolCallId. Pure metadata: it labels chips and the engineering report's tool breakdown, and is
      // never consulted by a gate, so a dropped report costs a label and nothing more.
      if (p === "/api/tool/meta" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; name?: unknown; ok?: unknown }>(req);
        const noted = backend.noteToolMeta({
          id: typeof b.id === "string" ? b.id : "",
          name: typeof b.name === "string" ? b.name : "",
          ...(typeof b.ok === "boolean" ? { ok: b.ok } : {}),
        });
        return json({ ok: true, data: { noted } });
      }
      // P-HEALTH.3: omp's ACP mapper never forwards tool-call argument streaming, so a long write looked
      // like a wedged session to the stall watchdog. stream_beat_extension posts { session } while it streams;
      // the owner (master chat or the lane with that omp session id) counts it as activity. A beat for no
      // running turn is dropped. Liveness only: it never authorizes anything.
      if (p === "/api/agent/beat" && req.method === "POST") {
        const b = await readBody<{ session?: unknown }>(req);
        const session = typeof b.session === "string" ? b.session.trim() : "";
        const noted = backend.noteStreaming(session) || (rustLanes ? await rustLanes.noteStreaming(session) : fleet.noteStreaming(session));
        return json({ ok: true, data: { noted } });
      }
      // docs/parity/lean-start.md: open_work_extension posts { spawn, session, open } from the chat's omp. The idle stop
      // waits for an empty `open` from the omp that runs now; anything else keeps omp. It never counts as use.
      if (p === "/api/agent/open-work" && req.method === "POST") {
        // omp's word is a few short strings: a body without a stated length, or a longer one, is not read.
        if (!(Number(req.headers.get("content-length")) <= 8_192)) return json({ ok: true, data: { noted: false } });
        const b = await readBody<{ spawn?: unknown; session?: unknown; open?: unknown }>(req);
        const noted = typeof b.spawn === "string" && typeof b.session === "string" && Array.isArray(b.open)
          && backend.noteOpenWork({ spawn: b.spawn, session: b.session, open: b.open.filter((x): x is string => typeof x === "string").map((x) => x.slice(0, 200)) });
        return json({ ok: true, data: { noted } });
      }
      // ── P-BROWSER.1 (wave 2): the agent-controlled VISIBLE browser window ──────────────────────────
      // The Electron MAIN owns the real BrowserWindow (compositor-level capturePage defeats DOM-locking
      // pages; the user watches every step and closing the window is a hard kill switch). Main cannot be
      // imported from this child process, so these routes are the mailbox: agent tools enqueue + await,
      // main polls /commands (500ms) and posts /result. Mirrors the /api/preview conventions above.
      if (p === "/api/browser/open" && req.method === "POST") {
        const b = await readBody<{ url?: unknown }>(req);
        const target = String(b.url ?? "").trim();
        // http/https only - the visible window must never be steered at file:// or a custom scheme.
        if (!/^https?:\/\//i.test(target)) return json({ ok: false, error: "browser_open needs an http:// or https:// URL" });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "open", url: target });
        const r = await waitBrowserResult(id, 20_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "the browser window did not respond" });
        browserKilledByUser = false; // a fresh window supersedes an earlier user-X kill
        const wasActive = getBrowserStatus().active;
        setBrowserStatus({ active: true, title: r.title ?? target, url: r.url ?? target, ...(wasActive ? {} : { startedAt: Date.now(), shots: 0 }) });
        return json({ ok: true, data: { title: r.title ?? "", url: r.url ?? target } });
      }
      if (p === "/api/browser/capture" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "capture" });
        const r = await waitBrowserResult(id, 10_000);
        if (!r.ok || !r.png) return json({ ok: false, error: r.error ?? "capture failed" });
        setLatestBrowserShot(r.png);
        setBrowserStatus({ shots: getBrowserStatus().shots + 1, ...(r.title ? { title: r.title } : {}), ...(r.url ? { url: r.url } : {}) });
        return json({ ok: true, data: { png: r.png, title: r.title ?? "" } });
      }
      if (p === "/api/browser/scroll" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ dy?: unknown }>(req);
        const dy = Number.isFinite(Number(b.dy)) ? Math.max(-20_000, Math.min(20_000, Number(b.dy))) : 800;
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "scroll", dy });
        const r = await waitBrowserResult(id, 10_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "scroll failed" });
        return json({ ok: true, data: { dy, title: r.title ?? "" } });
      }
      // Click + type: the window's own input path, so the page sees ordinary user interaction (a
      // synthesized DOM .click() misses handlers that read real pointer state). Coordinates are the
      // agent's snapshot space; MAIN maps them onto the live content bounds. Both are pointless without
      // an open window, and both stay cheap acks - the agent re-screenshots to see what changed.
      if (p === "/api/browser/click" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ x?: unknown; y?: unknown; button?: unknown }>(req);
        const x = Number(b.x), y = Number(b.y);
        if (!Number.isFinite(x) || !Number.isFinite(y) || x < 0 || y < 0) return json({ ok: false, error: "browser_click needs finite x and y snapshot coordinates (0 or greater)" });
        const button = b.button === "right" ? "right" : "left";
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "click", x, y, button });
        const r = await waitBrowserResult(id, 10_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "click failed" });
        return json({ ok: true, data: { button, title: r.title ?? "", url: r.url ?? "" } });
      }
      if (p === "/api/browser/type" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ text?: unknown; pressEnter?: unknown }>(req);
        const text = String(b.text ?? "");
        if (!text || text.length > 2000) return json({ ok: false, error: "browser_type needs text of 1 to 2000 characters" });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "type", text, pressEnter: b.pressEnter === true });
        const r = await waitBrowserResult(id, 15_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "type failed" });
        return json({ ok: true, data: { typed: text.length, title: r.title ?? "" } });
      }
      // Drag needs intermediate moves between press and release: HTML5 drag-and-drop, sliders, and canvas
      // handles all watch the move stream, and a down-then-up with nothing between reads as a click.
      if (p === "/api/browser/drag" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ x?: unknown; y?: unknown; toX?: unknown; toY?: unknown }>(req);
        const x = Number(b.x), y = Number(b.y), toX = Number(b.toX), toY = Number(b.toY);
        const finite = [x, y, toX, toY].every((n) => Number.isFinite(n) && n >= 0);
        if (!finite) return json({ ok: false, error: "browser_drag needs finite x, y, toX and toY snapshot coordinates (0 or greater)" });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "drag", x, y, toX, toY });
        const r = await waitBrowserResult(id, 15_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "drag failed" });
        return json({ ok: true, data: { title: r.title ?? "", url: r.url ?? "" } });
      }
      // Key combos are parsed HERE as well as in main: an unknown name comes back as a named error
      // immediately instead of costing the agent a round trip that acks and changes nothing.
      if (p === "/api/browser/keys" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ keys?: unknown }>(req);
        const keys = String(b.keys ?? "");
        const parsed = parseKeyCombo(keys);
        if ("error" in parsed) return json({ ok: false, error: `browser_keys: ${parsed.error}` });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "keys", keys });
        const r = await waitBrowserResult(id, 10_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "key press failed" });
        return json({ ok: true, data: { keys, title: r.title ?? "", url: r.url ?? "" } });
      }
      // P-JEV.4 (ADR-0379): the Jev browser policy's two primitives. `snapshot` reads the indexed element
      // table MAIN builds in its isolated world (the model picks an offered index, never a selector or a
      // coordinate); `act` executes ONE chosen candidate only after main re-verifies the freshness reference
      // the decision was made against - a stale page comes back as { stale: true } with nothing executed,
      // so the tool re-snapshots instead of acting on a page the model never saw. Fail-closed throughout.
      if (p === "/api/browser/snapshot" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "snapshot" });
        const r = await waitBrowserResult(id, 10_000);
        if (!r.ok || !r.page) return json({ ok: false, error: r.error ?? "snapshot failed" });
        setBrowserStatus({ ...(r.title ? { title: r.title } : {}), ...(r.url ? { url: r.url } : {}) });
        return json({ ok: true, data: { page: r.page } });
      }
      if (p === "/api/browser/act" && req.method === "POST") {
        const s = getBrowserStatus();
        if (!s.active) return json({ ok: false, error: browserKilledByUser ? "browser closed by user" : "no browser window is open - call browser_open first" });
        const b = await readBody<{ action?: unknown; fresh?: unknown; text?: unknown }>(req);
        if (!isBrowserAction(b.action)) return json({ ok: false, error: "browser_act needs a snapshot action (id, kind, label, and node/delta for its kind)" });
        const fresh = b.fresh && typeof b.fresh === "object" && !Array.isArray(b.fresh) ? b.fresh : null;
        if (!fresh) return json({ ok: false, error: "browser_act needs the freshness reference of the snapshot the decision was made against" });
        const text = b.text === undefined ? undefined : String(b.text);
        if (b.action.kind === "fill") {
          if (!text || text.length > 2000) return json({ ok: false, error: "browser_act fill needs text of 1 to 2000 characters" });
        } else if (text !== undefined) {
          return json({ ok: false, error: "browser_act only accepts text for a fill action" });
        }
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "act", action: b.action, fresh, ...(text !== undefined ? { text } : {}) });
        const r = await waitBrowserResult(id, 15_000);
        if (!r.ok) return json({ ok: false, error: r.error ?? "act failed", ...(r.stale === true ? { stale: true } : {}) });
        return json({ ok: true, data: { title: r.title ?? "", url: r.url ?? "" } });
      }
      // Close is idempotent and shared by three callers (agent tool, pill button, Stop-agent path):
      // an already-closed window answers ok so a stop sequence never trips over a race with the user's X.
      if (p === "/api/browser/close" && req.method === "POST") {
        if (!getBrowserStatus().active) return json({ ok: true, data: { closed: true } });
        const id = `bcmd_${++browserCmdSeq}`;
        enqueueBrowserCommand({ id, op: "close" });
        await waitBrowserResult(id, 10_000); // best-effort ack; inactive either way below
        setBrowserStatus({ active: false });
        failAllBrowserCommands("browser window closed");
        return json({ ok: true, data: { closed: true } });
      }
      if (p === "/api/browser/shot") {
        const png = latestBrowserShot();
        return png ? json({ ok: true, data: { png } }) : json({ ok: false, error: "no shot yet" });
      }
      if (p === "/api/browser/status" && req.method === "POST") {
        // Push from MAIN: title/navigation updates while the window lives, and the close notification.
        // `closedByUser` is the kill switch - queued + pending commands settle immediately with the
        // honest error (never a 10-20s timeout), and stay failing until a fresh browser_open.
        const b = await readBody<{ active?: unknown; title?: unknown; url?: unknown; closedByUser?: unknown }>(req);
        if (b.closedByUser === true) {
          browserKilledByUser = true;
          setBrowserStatus({ active: false });
          failAllBrowserCommands("browser closed by user");
        } else if (b.active === false) {
          // A window that was not counted as open has no commands to fail, but for an `open` that waits for the next one.
          const wasActive = getBrowserStatus().active;
          setBrowserStatus({ active: false });
          if (wasActive) failAllBrowserCommands("browser window closed");
        } else if (getBrowserStatus().active) {
          setBrowserStatus({ ...(typeof b.title === "string" ? { title: b.title } : {}), ...(typeof b.url === "string" ? { url: b.url } : {}) });
        }
        return json({ ok: true, data: getBrowserStatus() });
      }
      if (p === "/api/browser/status") return json({ ok: true, data: getBrowserStatus() });
      // Drained by MAIN's 500ms poll loop (x-lucid-token header; main minted the token).
      if (p === "/api/browser/commands") return json({ ok: true, data: { commands: drainBrowserCommands() } });
      if (p === "/api/browser/result" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; ok?: unknown; error?: unknown; png?: unknown; title?: unknown; url?: unknown; page?: unknown; stale?: unknown }>(req);
        if (typeof b.id === "string" && b.id) {
          // P-JEV.4 (ADR-0379): a snapshot page is forwarded only when it is on-shape AND main fingerprinted
          // it - the policy keys every decision to that fingerprint, so an unfingerprinted page is no page.
          const page = isBrowserPageShape(b.page) && "fingerprint" in b.page && typeof b.page.fingerprint === "string"
            ? { ...b.page, fingerprint: b.page.fingerprint } : null;
          completeBrowserCommand(b.id, {
            ok: b.ok === true,
            ...(typeof b.error === "string" ? { error: b.error } : {}),
            ...(typeof b.png === "string" && b.png.startsWith("data:image/") ? { png: b.png } : {}),
            ...(typeof b.title === "string" ? { title: b.title } : {}),
            ...(typeof b.url === "string" ? { url: b.url } : {}),
            ...(page ? { page } : {}),
            ...(typeof b.stale === "boolean" ? { stale: b.stale } : {}),
          });
        }
        return json({ ok: true, data: { settled: typeof b.id === "string" && !!b.id } });
      }
      // P-PREVIEW.7 (ADR-0179): is the previewed file part of an ELECTRON app (which the sandboxed
      // frame cannot run - no Node/require)? Read-only detection for the renderer's explain-overlay.
      if (p === "/api/preview/electron-detect") {
        const det = detectElectronApp((url.searchParams.get("path") ?? "").trim());
        const plan = electronLaunchPlan(det, Bun.which("electron"));
        return json({ ok: true, data: { electron: det.electron, reasons: det.reasons, appDir: det.appDir, launchable: !!plan, via: plan?.via ?? null } });
      }
      // P-PREVIEW.7: USER-initiated external launch - runs the app as a real OS process OUTSIDE
      // LUCID (the sandbox stays sealed), audited as a first-party exec SecurityEvent. Refuses any
      // path that doesn't detect as an Electron app; a missing runtime returns the manual command.
      if (p === "/api/preview/electron-launch" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        const det = detectElectronApp(String(b.path ?? "").trim());
        if (!det.electron) return json({ ok: true, data: { launched: false, reason: "not an Electron app (no electron dependency or start script found)" } });
        const plan = electronLaunchPlan(det, Bun.which("electron"));
        if (!plan) return json({ ok: true, data: { launched: false, reason: "no Electron runtime found - run `npx electron .` in the app folder", appDir: det.appDir } });
        try {
          // The app is code in the workspace: it is started without this engine's settings and stored keys.
          const held = { names: Object.keys(loadSettings().keys ?? {}), values: Object.values(readVault(keyVaultDir()).secrets ?? {}) };
          const child = spawnChild(plan.cmd, plan.args, { cwd: plan.cwd, env: launchEnv(process.env, held), detached: true, stdio: "ignore", windowsHide: false });
          child.unref();
          emitSecurityEvent({ category: "exec", type: "preview_electron_launch", decision: "allow", severity: "info", tool: "preview", reason: `preview: user launched Electron app at ${det.appDir} (${plan.via} runtime)` });
          return json({ ok: true, data: { launched: true, via: plan.via, appDir: det.appDir } });
        } catch (e) {
          return json({ ok: true, data: { launched: false, reason: `launch failed: ${(e as Error).message}` } });
        }
      }
      if (p === "/api/preview/serve") return previewServeResponse((url.searchParams.get("path") ?? "").trim(), ASK_IMAGES_DIR);

      // P-TASK.5 (ADR-0180): live subagent activity for the delegation card. Reads the CURRENT
      // session's subtask transcripts (omp persists each subtask beside the parent session file) -
      // read-only, path-confined to the resolved session file, fail-quiet [] when nothing delegated.
      // P-VIZ.4 (ADR-0625): `?laneId=` reads that LANE's session instead (lane `task` calls run in the
      // background, so only their transcripts say when each subagent ends). Same read-only path, same gate.
      if (p === "/api/subagents") {
        const laneId = url.searchParams.get("laneId");
        try { return json({ ok: true, data: { runs: listSubagentRuns(sessionPathById(laneId ? (rustLanes ?? fleet).laneSessionId(laneId) : backend.currentSessionId())) } }); }
        catch { return json({ ok: true, data: { runs: [] } }); }
      }
      // P-SYSRES.1 (ADR-0182): system resource profile + guard verdict + top processes. Read-only
      // (fixed-argv process listing, nothing user-controlled reaches a command line), memoized 5s
      // (?fresh=1 busts it - the panel's Refresh button). FAIL-OPEN: a failed sample reads as "ok"
      // with no evidence - this is a UX load guard, never the security gate (ADR-0182).
      if (p === "/api/system") {
        return json({ ok: true, data: await systemResources(url.searchParams.get("fresh") === "1") });
      }
      // CREATOR-0 (ADR-0279): this build's identity - flavor, ports, data roots, and which Creator
      // surfaces exist. Token-gated like the rest of /api (it names local paths); it NEVER carries a
      // credential, a vault ref, or decrypted material.
      if (p === "/api/build-info") {
        return json({ ok: true, data: buildInfoView(BUILD, {
          version: APP_VERSION,
          port: ENGINE_PORT,
          dataRoot: process.env.LUCID_DATA_ROOT || "",
          crashDumpDir: reportedCrashDumpDir(process.env.LUCID_CRASH_DUMP_DIR), // set by main only when its reporter started
          settingsFile: settingsFile(),
          personalDir: personalBaseDir(),
          platform: process.platform,
          capabilities: buildCapabilities(), // P-CAPS.1 (ADR-0829): the renderer hides what this build lacks
          ...(IDENTITY_PORT !== (PUBLIC_PORT ?? PORT) ? { portRolledFrom: IDENTITY_PORT, portRollHolder: (process.env.LUCID_PORT_ROLL_HOLDER || "").slice(0, 200) } : {}),
        }) });
      }
      // CREATOR-0 (ADR-0283): normalized CPU/GPU/memory telemetry for the odometer rail. Creator builds
      // only; a standard build refuses rather than growing a surface it does not ship.
      if (p === "/api/creator/resources") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator resources are only in the Creator build." });
        return json({ ok: true, data: await creatorResources(url.searchParams.get("fresh") === "1") });
      }
      // CREATOR-0 (ADR-0282): the integration registry - every provider, its honest capability labels,
      // and whether THIS machine has an endpoint and a credential for it.
      if (p === "/api/creator/registry") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator registry is only in the Creator build." });
        return json({ ok: true, data: creatorRegistryData() });
      }
      // CREATOR-0: upsert / remove one endpoint DECLARATION. Fail-closed: an invalid declaration (shell
      // string, credential in the URL, pasted secret) is refused with its reasons and nothing is stored.
      if (p === "/api/creator/endpoint" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator registry is only in the Creator build." });
        const b = await readBody<{ remove?: unknown; endpoint?: unknown }>(req);
        if (typeof b.remove === "string" && b.remove) {
          const removed = removeCreatorEndpoint(b.remove);
          await settingsSaved();
          return json({ ok: true, data: { removed, registry: creatorRegistryData() } });
        }
        const raw = (b.endpoint ?? {}) as Partial<CreatorEndpointDef>;
        const def: CreatorEndpointDef = {
          id: String(raw.id ?? "").trim().toLowerCase(),
          providerId: (CREATOR_PROVIDER_IDS as readonly string[]).includes(String(raw.providerId)) ? String(raw.providerId) as CreatorProviderId : "comfyui",
          label: String(raw.label ?? "").trim(),
          baseUrl: raw.baseUrl ? String(raw.baseUrl).trim() : undefined,
          command: raw.command ? String(raw.command).trim() : undefined,
          args: Array.isArray(raw.args) ? raw.args.slice(0, 24).map((a) => String(a)) : undefined,
          zone: raw.zone === "internal" || raw.zone === "external" ? raw.zone : "local",
          vaultRef: raw.vaultRef ? String(raw.vaultRef).trim() : undefined,
          workflow: raw.workflow ? String(raw.workflow) : undefined,
          // CUI lockdown: the user's own attestation that this endpoint is a DGX enclave host. Only `true` counts.
          ...(raw.enclave === true ? { enclave: true } : {}),
          enabled: raw.enabled !== false,
        };
        const r = upsertCreatorEndpoint(def);
        await settingsSaved();
        return json({ ok: r.ok, error: r.ok ? undefined : r.errors.join("; "), data: { registry: creatorRegistryData() } });
      }
      // lucid-creator-endpoint v1: rescan the Private AI Platform mailbox (<personal dir>/creator_endpoints). Each file
      // passes the fail-closed contract gate and the declaration validator, or is reported by name.
      if (p === "/api/creator/endpoint/import-mailbox" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator registry is only in the Creator build." });
        const r = await scanCreatorEndpointMailbox();
        return json({ ok: true, data: { imported: r.imported, rejected: r.rejected, mailbox: creatorEndpointMailboxDir(), registry: creatorRegistryData() } });
      }
      // CREATOR-0 (ADR-0283): remote monitoring targets (a DGX Spark, a GPU VM behind the VPN).
      if (p === "/api/creator/target" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator resources are only in the Creator build." });
        const b = await readBody<{ remove?: unknown; target?: unknown }>(req);
        if (typeof b.remove === "string" && b.remove) return json({ ok: true, data: { removed: removeCreatorTarget(b.remove) } });
        const raw = (b.target ?? {}) as Record<string, unknown>;
        const def = {
          id: String(raw.id ?? "").trim().toLowerCase(),
          label: String(raw.label ?? "").trim(),
          url: String(raw.url ?? "").trim(),
          kind: raw.kind === "lucid-agent" ? "lucid-agent" as const : "dcgm-exporter" as const,
          vaultRef: raw.vaultRef ? String(raw.vaultRef).trim() : undefined,
          enabled: raw.enabled !== false,
        };
        const v = validateRemoteTarget(def);
        if (!v.ok) return json({ ok: false, error: v.errors.join("; ") });
        upsertCreatorTarget(def);
        return json({ ok: true, data: { saved: true } });
      }
      // CREATOR-0 (ADR-0281): the local track library - list, import, review, remix, re-prompt, remove.
      // Every one of these works with no provider API at all.
      if (p === "/api/creator/library") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator library is only in the Creator build." });
        if (req.method === "POST") {
          const b = await readBody<Record<string, unknown>>(req);
          const op = String(b.op ?? "");
          const id = typeof b.id === "string" ? b.id : "";
          if (op === "add" || op === "remix" || op === "reprompt") {
            const r = addTrack(libraryIo, CREATOR_DIR, {
              sourcePath: String(b.sourcePath ?? ""),
              title: typeof b.title === "string" ? b.title : undefined,
              origin: typeof b.origin === "string" ? b.origin as TrackOrigin : undefined,
              prompt: typeof b.prompt === "string" ? b.prompt : undefined,
              lyrics: typeof b.lyrics === "string" ? b.lyrics : undefined,
              tags: Array.isArray(b.tags) ? b.tags.map((t) => String(t)) : undefined,
              parentId: op === "add" ? null : id,
              kind: op === "add" ? "original" : op === "remix" ? "remix" : "reprompt",
            });
            return json({ ok: r.ok, error: r.error, data: creatorLibraryData() });
          }
          if (op === "update") {
            const r = updateTrack(libraryIo, CREATOR_DIR, id, {
              title: typeof b.title === "string" ? b.title : undefined,
              prompt: typeof b.prompt === "string" ? b.prompt : undefined,
              lyrics: typeof b.lyrics === "string" ? b.lyrics : undefined,
              tags: Array.isArray(b.tags) ? b.tags.map((t) => String(t)) : undefined,
              rating: b.rating === null ? null : typeof b.rating === "number" ? b.rating : undefined,
              review: typeof b.review === "string" ? b.review : undefined,
            });
            return json({ ok: r.ok, error: r.error, data: creatorLibraryData() });
          }
          if (op === "remove") {
            const r = removeTrack(libraryIo, CREATOR_DIR, id);
            return json({ ok: r.ok, error: r.error, data: creatorLibraryData() });
          }
          return json({ ok: false, error: "Unknown library operation." });
        }
        return json({ ok: true, data: creatorLibraryData() });
      }
      // CREATOR-1 (ADR-0292): probe one provider (or every declared one) and cache what it PROVED. This is
      // what turns registry state `configured` into a truthful `ready`.
      if (p === "/api/creator/probe" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator probes are only in the Creator build." });
        const b = await readBody<{ providerId?: unknown }>(req);
        const wanted = (CREATOR_PROVIDER_IDS as readonly string[]).includes(String(b.providerId))
          ? [String(b.providerId) as CreatorProviderId]
          : [...CREATOR_PROVIDER_IDS];
        for (const id of wanted) {
          // CUI lockdown first. A probe only reaches something when a declaration or a credential exists, so
          // only then is a refusal an audited block; otherwise the verdict is just the honest skip reason.
          const ep = creatorEndpointFor(id);
          const reaches = !!ep || !!creatorSecretFor(id);
          const verdict = reaches ? creatorGate(id, ep) : cuiProviderVerdict(creatorLocked(), creatorSpec(id), ep);
          const job = createJob(jobIo, CREATOR_DIR, { kind: "probe", label: `probe ${id}`, provider: id });
          startJob(jobIo, CREATOR_DIR, job.id);
          const r: ProbeResult = verdict.allowed
            ? await probeProvider(probeDeps, id, ep ? [ep] : [])
            : { providerId: id, state: "skipped", at: Date.now(), latencyMs: 0, detail: `CUI lockdown: ${verdict.reason}`, attested: [], version: "" };
          probeCache.set(r);
          finishJob(jobIo, CREATOR_DIR, job.id, r.state === "ready" ? "done" : "failed", r.state === "ready" ? "" : `${r.state}: ${r.detail}`);
        }
        return json({ ok: true, data: { registry: creatorRegistryData(), ...creatorJobsData() } });
      }
      // CREATOR-1: the job ledger - what ran, what it produced, what the governor measured, what failed.
      if (p === "/api/creator/jobs") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator jobs are only in the Creator build." });
        if (req.method === "POST") {
          const b = await readBody<{ cancel?: unknown }>(req);
          const r = requestJobCancel(jobIo, CREATOR_DIR, String(b.cancel ?? ""));
          return json({ ok: r.ok, error: r.error, data: creatorJobsData() });
        }
        return json({ ok: true, data: creatorJobsData() });
      }
      // CREATOR-IMG (ADR-0291): the model dropdown - a LIVE probe of the configured ComfyUI install's own
      // loaders. No hardcoded model list, and an unreachable server says so instead of offering fiction.
      if (p === "/api/creator/models") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const ep = comfyEndpoint();
        if (!ep) return json({ ok: true, data: { models: [], endpoint: "", note: "Connect a ComfyUI endpoint in Creator Studio to list its models." } });
        const cuiModels = creatorGate("comfyui", ep);
        if (!cuiModels.allowed) return json(cuiRefusal(cuiModels));
        const probe = await comfyClient(ep).probeModels();
        return json({ ok: true, data: { models: probe.models, endpoint: ep.baseUrl ?? "", note: probe.note } });
      }
      // CREATOR-IMG: generate an image from a prompt plus mixed input images, through the USER's own workflow
      // template. Fail-closed at every step: no endpoint, no template, or an unresolved placeholder refuses
      // with the exact reason rather than submitting a half-built graph.
      if (p === "/api/creator/image" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const imageEp = comfyEndpoint();
        if (imageEp) { const cuiImage = creatorGate("comfyui", imageEp); if (!cuiImage.allowed) return json(cuiRefusal(cuiImage)); }
        // CREATOR-1: a generation is a JOB - admitted by the governor, recorded with what it produced.
        const label = typeof b.prompt === "string" && b.prompt.trim() ? b.prompt.trim().slice(0, 80) : "image generation";
        const admit = await admitCreatorJob("image", label, "comfyui", { gpu: true });
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { ...creatorJobsData() } });
        const r = await generateCreatorImage(b);
        for (const a of r.data?.produced ?? []) recordJobArtifact(jobIo, CREATOR_DIR, admit.jobId, a.id);
        finishJob(jobIo, CREATOR_DIR, admit.jobId, r.ok ? "done" : "failed", r.error ?? "");
        return json({ ok: r.ok, error: r.error, data: r.data ? { ...r.data, ...creatorJobsData() } : { ...creatorJobsData() } });
      }
      // CREATOR-3 (ADR-0287): a VIDEO or 3D render through the user's own workflow. Every gate in one place
      // and in this order: a live probe must have ATTESTED the capability, the governor must admit the work,
      // the template must have no holes, the bytes must prove their own type, and the server-supplied
      // metadata must clear the fail-closed scanner before anything is written. The seam's result object is
      // returned WHOLE rather than hand-projected, so the pane reads the same fields the tests pin.
      if (p === "/api/creator/render" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator render pipelines are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const kind: MediaKind = b.kind === "model-3d" ? "model-3d" : b.kind === "image" ? "image" : "video";
        const ep = comfyEndpoint();
        if (!ep) return json({ ok: false, error: "No ComfyUI endpoint is configured. Add one in Creator Studio first." });
        const cuiRender = creatorGate("comfyui", ep);
        if (!cuiRender.allowed) return json(cuiRefusal(cuiRender));
        const templateRaw = typeof b.workflow === "string" && b.workflow.trim() ? b.workflow : ep.workflow;
        if (!templateRaw || !templateRaw.trim()) {
          return json({ ok: false, error: `No workflow template is saved for this endpoint. Export the graph that produces your ${kind} from ComfyUI with Save (API Format) and paste it into the endpoint, using {{prompt}}, {{model}} and {{seed}} where LUCID should fill values in.` });
        }
        let template: unknown;
        try { template = JSON.parse(templateRaw); }
        catch { return json({ ok: false, error: "That workflow template is not valid JSON." }); }
        const prompt = typeof b.prompt === "string" ? b.prompt.slice(0, 4000) : "";
        const label = prompt.trim() ? `${kind}: ${prompt.trim().slice(0, 70)}` : `${kind} render`;
        const deps: PipelineDeps = { client: comfyClient(ep), artifactIo, jobIo, scan: creatorScan, now: () => Date.now() };
        // The websocket is opened BEFORE the submit, so the first frames of a fast render are not missed,
        // and closed in the `finally` whatever happens: an unclosed socket would keep the drain alive past
        // the response. A server with no reachable socket simply yields no feed and polling decides.
        const clientId = `lucid-${randomBytes(8).toString("hex")}`;
        const socket = openComfyProgress(ep.baseUrl ?? "", creatorEndpointToken(ep), clientId);
        try {
        const run = await runRenderPipeline(deps, CREATOR_DIR, {
          kind,
          workflow: template,
          clientId,
          feed: socket?.feed,
          spec: {
            prompt,
            negative: typeof b.negative === "string" ? b.negative.slice(0, 2000) : "",
            model: typeof b.model === "string" ? b.model : "",
            seed: typeof b.seed === "number" ? b.seed : Math.floor(Math.random() * 2 ** 31),
            width: typeof b.width === "number" ? b.width : undefined,
            height: typeof b.height === "number" ? b.height : undefined,
          },
          // The probe cache is the ONLY source of attested capability, and it returns nothing once a probe
          // has expired, so a stale install refuses here rather than at the server.
          attested: probeCache.discovered("comfyui", Date.now()) ?? [],
          admission: await creatorAdmissionSnapshot(label, { gpu: true }),
          label,
          maxArtifacts: typeof b.maxArtifacts === "number" ? b.maxArtifacts : undefined,
          poll: { pollMs: 1200, maxWaitMs: 600_000 },
        });
        return json({ ok: run.ok, error: run.error, data: { run, artifacts: creatorArtifacts(), ...creatorJobsData() } });
        } finally { socket?.close(); }
      }
      // CREATOR-3: a Blender BACKGROUND render. Fixed argv, no shell. A user `--python` script is the user's
      // own code, so it needs `approved: true` (the exec-approval decision) before it will run: LUCID adds no
      // Python of its own (invariant 2) and never runs someone else's silently.
      if (p === "/api/creator/blender" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator render pipelines are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const ep = listCreatorEndpoints().find((e) => e.enabled && e.providerId === "blender" && !!e.command);
        const exe = typeof b.exe === "string" && b.exe.trim() ? b.exe.trim() : (ep?.command ?? "");
        if (!exe) return json({ ok: false, error: "No Blender executable is configured. Add it in Creator Studio first." });
        const cuiBlender = creatorGate("blender", ep);
        if (!cuiBlender.allowed) return json(cuiRefusal(cuiBlender));
        const range = b.range && typeof b.range === "object"
          ? { start: Number((b.range as Record<string, unknown>).start), end: Number((b.range as Record<string, unknown>).end) }
          : undefined;
        const input = {
          exe,
          blend: String(b.blend ?? ""),
          outPattern: String(b.outPattern ?? ""),
          format: b.format as "PNG" | "JPEG" | "OPEN_EXR" | "WEBP" | undefined,
          engine: b.engine as "CYCLES" | "BLENDER_EEVEE_NEXT" | "BLENDER_WORKBENCH" | undefined,
          scene: typeof b.scene === "string" ? b.scene : undefined,
          frame: typeof b.frame === "number" ? b.frame : undefined,
          range,
          pythonScript: typeof b.pythonScript === "string" ? b.pythonScript : undefined,
          approved: b.approved === true,
          label: typeof b.label === "string" ? b.label : undefined,
          timeoutMs: typeof b.timeoutMs === "number" ? b.timeoutMs : undefined,
          cwd: typeof b.cwd === "string" ? b.cwd : undefined,
          admission: null as JobAdmissionSnapshot | null,
        };
        const need = blenderJobNeed(input);
        input.admission = await creatorAdmissionSnapshot(need.label, need);
        const run = await runBlenderRender({ spawn: blenderSpawn, jobIo, exists: (path) => existsSync(path), now: () => Date.now() }, CREATOR_DIR, input);
        return json({ ok: run.ok, error: run.error, data: { run, ...creatorJobsData() } });
      }
      // DGX avatar (contract 2a): the template clips the box offers for one engine.
      if (p === "/api/creator/avatar/templates") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        const engine = url.searchParams.get("engine") ?? "musetalk";
        if (engine !== "musetalk" && engine !== "echomimic") return json({ ok: false, error: "engine must be musetalk or echomimic." });
        const ep = creatorEndpointFor("dgx-avatar", url.searchParams.get("endpointId") || undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX avatar endpoint is declared. Import one from the Private AI Platform mailbox in Creator Studio." });
        const cuiTpl = creatorGate("dgx-avatar", ep);
        if (!cuiTpl.allowed) return json(cuiRefusal(cuiTpl));
        const r = await new DgxAvatarClient({ baseUrl: ep.baseUrl }).templates(engine);
        return json(r.ok ? { ok: true, data: { templates: r.data.templates, folders: r.data.folders, endpointId: ep.id } } : { ok: false, error: r.error });
      }
      // DGX avatar: speak the text through the dots.tts backend, then queue the lip-sync render on the box.
      // Both hops are CUI-gated (the speech engine AND the avatar service); the job is recorded in the ledger
      // and GET /api/creator/avatar/job pulls the finished video into the library.
      if (p === "/api/creator/avatar/render" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That avatar request was not JSON." });
        const ep = creatorEndpointFor("dgx-avatar", typeof b.endpointId === "string" && b.endpointId ? b.endpointId : undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX avatar endpoint is declared. Import one from the Private AI Platform mailbox in Creator Studio." });
        const cuiAvatar = creatorGate("dgx-avatar", ep);
        if (!cuiAvatar.allowed) return json(cuiRefusal(cuiAvatar));
        const spec = buildAvatarSpec(b);
        if (!spec.ok) return json({ ok: false, error: spec.error });
        const text = typeof b.text === "string" ? b.text.trim().slice(0, 8000) : "";
        if (!text) return json({ ok: false, error: "Write the words the avatar should speak." });
        const vs = voiceSettings();
        const ttsStatus = (await ttsEngines()).find((e) => e.id === "dots-tts");
        if (ttsStatus && !ttsStatus.ready) return json({ ok: false, error: `dots.tts is not ready: ${ttsStatus.reason}` });
        const cuiTts = creatorGate("dots-tts", dotsTtsEndpointDef(vs.dotsTtsUrl));
        if (!cuiTts.allowed) return json(cuiRefusal(cuiTts));
        const voice = resolveVoice("dots-tts", (typeof b.voice === "string" && b.voice) || vs.ttsVoice);
        if (!voice) return json({ ok: false, error: "Pick one of your DGX voices first (Settings > Voice)." });
        let wav: Uint8Array = new Uint8Array(0);
        try {
          const speech = await new OpenAiCompatibleTtsBackend({ baseUrl: vs.dotsTtsUrl, model: vs.dotsTtsModel, voices: { default: voice } })
            .synthesize({ title: "avatar", turns: [{ speaker: "default", text }] });
          if (!speech.audio?.length) return json({ ok: false, error: `dots.tts produced no audio: ${speech.note || "no reason given"}` });
          wav = speech.audio;
        } catch (e) { return json({ ok: false, error: clientError(e, "dots.tts failed - check the voice endpoint.") }); }
        const job = createJob(jobIo, CREATOR_DIR, { kind: "render", label: `avatar (${spec.spec.engine}): ${text.slice(0, 60)}`, provider: "dgx-avatar" });
        startJob(jobIo, CREATOR_DIR, job.id);
        const sub = await new DgxAvatarClient({ baseUrl: ep.baseUrl }).submit(wav, spec.spec);
        if (!sub.ok) {
          finishJob(jobIo, CREATOR_DIR, job.id, "failed", sub.error);
          return json({ ok: false, error: sub.error, data: { jobId: job.id, busy: sub.status === 409 } });
        }
        jobIo.appendLine(avatarRemoteLedger(), JSON.stringify({ jobId: job.id, endpointId: ep.id, remoteJobId: sub.data.jobId }));
        return json({ ok: true, data: { jobId: job.id, remoteJobId: sub.data.jobId } });
      }
      // DGX avatar: one job's state; on `done` the video lands in the Creator library as kind "video".
      if (p === "/api/creator/avatar/job") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        return json(await avatarJobView(url.searchParams.get("jobId") ?? ""));
      }
      // HyperFrames: render a local composition folder on THIS machine. Fixed argv, telemetry off, one worker,
      // lint first, path-confined; the job returns at once and the artifact lands in the library when it ends.
      if (p === "/api/creator/hyperframes/render" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That HyperFrames request was not JSON." });
        const ep = creatorEndpointFor("hyperframes", typeof b.endpointId === "string" && b.endpointId ? b.endpointId : undefined);
        if (!ep?.command) return json({ ok: false, error: "No HyperFrames executable is declared. Add it in Creator Studio first." });
        const cuiHf = creatorGate("hyperframes", ep);
        if (!cuiHf.allowed) return json(cuiRefusal(cuiHf));
        const format: HyperframesFormat = b.format === "webm" || b.format === "mov" ? b.format : "mp4";
        const quality: HyperframesQuality = b.quality === "draft" || b.quality === "high" ? b.quality : "standard";
        const outDir = join(CREATOR_DIR, "hyperframes", `hf_${Date.now().toString(36)}_${randomBytes(4).toString("hex")}`);
        const planned = planHyperframesRender({
          exe: ep.command, prefixArgs: ep.args, projectDir: typeof b.projectDir === "string" ? b.projectDir : "",
          outPath: join(outDir, `render.${format}`), format, quality, roots: managedWorkspaceRoots() ?? [],
        });
        if (!planned.ok) return json({ ok: false, error: planned.error });
        const locked = creatorLocked();
        const pre = preflightHyperframes({ exists: (path) => existsSync(path), readText: (path) => readFileSync(path, "utf8") }, planned.plan, ep.command, locked);
        if (!pre.ok) {
          if (pre.stage === "external-refs") emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "creator-cui-lockdown", reason: `HyperFrames render refused under CUI lockdown: external URLs in ${planned.plan.projectDir}`.slice(0, 200) });
          return json({ ok: false, error: pre.error, data: { stage: pre.stage } });
        }
        const label = `HyperFrames ${format}: ${basename(planned.plan.projectDir)}`;
        const admit = await admitCreatorJob("render", label, "hyperframes");
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { jobId: admit.jobId } });
        try { mkdirSync(outDir, { recursive: true }); } catch { /* the runner reports a missing output */ }
        void runHyperframesRender({
          spawn: creatorChildSpawn, exists: (path) => existsSync(path), readText: (path) => readFileSync(path, "utf8"),
          readBytes: (path) => new Uint8Array(readFileSync(path)), ensureDir: (dir) => mkdirSync(dir, { recursive: true }),
          jobIo, artifactIo, env: process.env, now: () => Date.now(),
        }, CREATOR_DIR, admit.jobId, planned.plan, { label, note: pre.note })
          .then((r) => { if (!r.ok) console.warn(`[creator] hyperframes ${admit.jobId} ${r.stage}: ${r.error}`); })
          .catch((e) => { finishJob(jobIo, CREATOR_DIR, admit.jobId, "failed", String(e).slice(0, 300)); })
          .finally(() => { try { rmSync(outDir, { recursive: true, force: true }); } catch { /* the library copy is the record */ } });
        return json({ ok: true, data: { jobId: admit.jobId, note: pre.note } });
      }
      // CREATOR-OPENFILM (ADR-0457): `openfilm look` (determinism + film check, contact-sheet PNGs) and `openfilm
      // render` of a local film folder on THIS machine. Fixed argv, forced opt-outs, .film/opened written first so no
      // Studio server is spawned, path-confined, every page scanned for external URLs; the job returns at once.
      if ((p === "/api/creator/openfilm/look" || p === "/api/creator/openfilm/render") && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        const isLook = p === "/api/creator/openfilm/look";
        const b = await readBody<Record<string, unknown>>(req).catch(() => null);
        if (!b || typeof b !== "object" || Array.isArray(b)) return json({ ok: false, error: "That OpenFilm request was not JSON." });
        const ep = creatorEndpointFor("openfilm", typeof b.endpointId === "string" && b.endpointId ? b.endpointId : undefined);
        if (!ep?.command) return json({ ok: false, error: "No OpenFilm executable is declared. Add it in Creator Studio first." });
        const cuiOf = creatorGate("openfilm", ep);
        if (!cuiOf.allowed) return json(cuiRefusal(cuiOf));
        const projectDir = typeof b.projectDir === "string" ? b.projectDir : "";
        const roots = managedWorkspaceRoots() ?? [];
        const format: OpenfilmFormat = b.format === "webm" || b.format === "mov" ? b.format : "mp4";
        const outDir = join(CREATOR_DIR, "openfilm", `of_${Date.now().toString(36)}_${randomBytes(4).toString("hex")}`);
        // A present-but-mistyped field reaches the planner as is, so it is refused rather than silently dropped.
        const planned = isLook
          ? planOpenfilmLook({
            exe: ep.command, prefixArgs: ep.args, projectDir, roots,
            at: b.at == null ? undefined : b.at as number,
            range: b.range == null ? undefined : b.range as [number, number],
            count: b.count == null ? undefined : b.count as number,
          })
          : planOpenfilmRender({
            exe: ep.command, prefixArgs: ep.args, projectDir, roots, outPath: join(outDir, `render.${format}`), format,
            fps: b.fps == null ? undefined : b.fps as number, fourK: b.fourK === true, blur: b.blur === true,
          });
        if (!planned.ok) return json({ ok: false, error: planned.error });
        const locked = creatorLocked();
        const deps = openfilmDeps();
        const pre = preflightOpenfilm(deps, planned.plan, ep.command, locked);
        if (!pre.ok) {
          if (pre.stage === "external-refs") emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "creator-cui-lockdown", reason: `OpenFilm ${isLook ? "look" : "render"} refused under CUI lockdown: external URLs in ${planned.plan.projectDir}`.slice(0, 200) });
          return json({ ok: false, error: pre.error, data: { stage: pre.stage } });
        }
        const name = basename(planned.plan.projectDir);
        const label = isLook ? `OpenFilm look: ${name}` : `OpenFilm ${format}: ${name}`;
        const admit = await admitCreatorJob(isLook ? "test" : "render", label, "openfilm");
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { jobId: admit.jobId } });
        const runOpts = { label, home: join(CREATOR_DIR, "openfilm", "home"), locked, note: pre.note };
        const settle = (stage: string, ok: boolean, error: string): void => { if (!ok) console.warn(`[creator] openfilm ${admit.jobId} ${stage}: ${error}`); };
        const crashed = (e: unknown): void => { finishJob(jobIo, CREATOR_DIR, admit.jobId, "failed", String(e).slice(0, 300)); };
        if (planned.plan.kind === "look") {
          void runOpenfilmLook(deps, CREATOR_DIR, admit.jobId, planned.plan, runOpts)
            .then((r) => { if (r.verdict) rememberOpenfilmVerdict(admit.jobId, r.verdict); settle(r.stage, r.ok, r.error); })
            .catch(crashed);
        } else {
          try { mkdirSync(outDir, { recursive: true }); } catch { /* the runner reports a missing output */ }
          void runOpenfilmRender(deps, CREATOR_DIR, admit.jobId, planned.plan, runOpts)
            .then((r) => settle(r.stage, r.ok, r.error))
            .catch(crashed)
            .finally(() => { try { rmSync(outDir, { recursive: true, force: true }); } catch { /* the library copy is the record */ } });
        }
        return json({ ok: true, data: { jobId: admit.jobId, note: pre.note } });
      }
      // CREATOR-OPENFILM: one job's view. State, error, and artifacts come from the job ledger; the look verdict
      // from this engine's bounded memory (null after a restart, or for a render).
      if (p === "/api/creator/openfilm/job") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator video tools are only in the Creator build." });
        const jobId = url.searchParams.get("jobId") ?? "";
        if (!jobId) return json({ ok: false, error: "Name the OpenFilm job (jobId)." });
        const job = listJobs(jobIo, CREATOR_DIR).find((j) => j.id === jobId);
        if (!job || job.provider !== "openfilm") return json({ ok: false, error: "No OpenFilm job has that id." });
        const kind = job.kind === "test" ? "look" : "render";
        return json({
          ok: true,
          data: {
            jobId: job.id, kind, state: job.state, error: job.error, artifacts: [...job.artifacts],
            look: kind === "look" ? openfilmVerdicts.get(job.id) ?? null : null,
          },
        });
      }
      // DGX CAD (contract 2c): inspect a DXF / DWG / IFC / STEP file on the box. The origin guard requires a
      // JSON content type on every POST, so the bytes ride either as the raw body (sent with content-type
      // application/json) or as JSON `{ "dataB64": "..." }`; a CAD file never starts with "{".
      if (p === "/api/creator/cad/inspect" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator CAD tools are only in the Creator build." });
        const name = checkInspectName(url.searchParams.get("name"));
        if (!name.ok) return json({ ok: false, error: name.error });
        const ep = creatorEndpointFor("dgx-cad", url.searchParams.get("endpointId") || undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX CAD endpoint is declared. Import one from the Private AI Platform mailbox in Creator Studio." });
        const cuiInspect = creatorGate("dgx-cad", ep);
        if (!cuiInspect.allowed) return json(cuiRefusal(cuiInspect));
        if (Number(req.headers.get("content-length") ?? "0") > CAD_MAX_UPLOAD_BYTES * 1.4) return json({ ok: false, error: "That file is over the 200 MB inspect limit." });
        let bytes = new Uint8Array(await req.arrayBuffer());
        if (bytes[0] === 0x7b) {
          try {
            const parsed: unknown = JSON.parse(new TextDecoder().decode(bytes));
            if (!parsed || typeof parsed !== "object" || !("dataB64" in parsed) || typeof parsed.dataB64 !== "string") return json({ ok: false, error: "Send the file bytes, or JSON with a dataB64 field." });
            bytes = new Uint8Array(Buffer.from(parsed.dataB64, "base64"));
          } catch { return json({ ok: false, error: "That inspect body looked like JSON but did not parse." }); }
        }
        const r = await new DgxCadClient({ baseUrl: ep.baseUrl }).inspect(name.name, bytes);
        return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
      }
      // DGX CAD: run the user's CadQuery / build123d script on the box. It EXECUTES user code, so it needs
      // the exec-approval decision (`approved: true`, same contract as the Blender --python path) before the
      // service is ever called with approved:true. Outputs land in the library (STEP/STL as model-3d, DXF as
      // drawing); the SVG preview rides the response.
      if (p === "/api/creator/cad/model" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator CAD tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That CAD request was not JSON." });
        const ep = creatorEndpointFor("dgx-cad", typeof b.endpointId === "string" && b.endpointId ? b.endpointId : undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX CAD endpoint is declared. Import one from the Private AI Platform mailbox in Creator Studio." });
        const cuiModel = creatorGate("dgx-cad", ep);
        if (!cuiModel.allowed) return json(cuiRefusal(cuiModel));
        const built = buildCadModelRequest(b);
        if (!built.ok) return json({ ok: false, error: built.error });
        if (b.approved !== true) {
          return json({ ok: false, error: "This script is your own code and the CAD service would execute it on the DGX box. That needs exec approval first: LUCID never runs it silently.", data: { stage: "approval", needsApproval: true } });
        }
        emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "allow", severity: "medium", tool: "creator-cad-model", reason: `CAD script approved for ${ep.id}: ${built.request.script.length} chars, outputs ${built.request.outputs.join("+")}`.slice(0, 200) });
        const job = createJob(jobIo, CREATOR_DIR, { kind: "render", label: `CAD model: ${built.request.outputs.join(", ")}`, provider: "dgx-cad" });
        startJob(jobIo, CREATOR_DIR, job.id);
        const client = new DgxCadClient({ baseUrl: ep.baseUrl });
        const r = await client.modelRun(modelRunBody(built.request, true));
        if (!r.ok) { finishJob(jobIo, CREATOR_DIR, job.id, "failed", r.error); return json({ ok: false, error: r.error, data: { jobId: job.id } }); }
        if (!r.data.ok) {
          const err = r.data.error || "the script did not produce a result";
          finishJob(jobIo, CREATOR_DIR, job.id, "failed", err);
          return json({ ok: false, error: err, data: { jobId: job.id, result: r.data } });
        }
        const stored: CreatorArtifact[] = [];
        const skipped: { id: string; reason: string }[] = [];
        for (const a of r.data.artifacts) {
          const kind = cadArtifactKind(a);
          if (!kind) continue; // svg: inline in the result
          const dl = await client.artifact(a.id);
          if (!dl.ok) { skipped.push({ id: a.id, reason: dl.error }); continue; }
          const s = storeArtifact(artifactIo, CREATOR_DIR, { kind: kind.kind, bytes: dl.data.bytes, mime: kind.mime, width: 0, height: 0, source: "dgx-cad", prompt: `CAD model (${ep.id})`, model: a.name });
          if (!s.ok || !s.artifact) { skipped.push({ id: a.id, reason: s.error ?? "not stored" }); continue; }
          recordJobArtifact(jobIo, CREATOR_DIR, job.id, s.artifact.id);
          stored.push(s.artifact);
        }
        finishJob(jobIo, CREATOR_DIR, job.id, "done", "");
        return json({ ok: true, data: { jobId: job.id, result: r.data, stored, skipped } });
      }
      // DGX CAD: one artifact's bytes, passed through with its type and a sanitized file name. Never rendered
      // inline as a document of this origin (attachment + sandbox CSP + nosniff), because an SVG is a script.
      if (p === "/api/creator/cad/artifact") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator CAD tools are only in the Creator build." });
        const id = url.searchParams.get("id") ?? "";
        if (!CAD_ARTIFACT_ID.test(id)) return json({ ok: false, error: "That is not a CAD artifact id." });
        const ep = creatorEndpointFor("dgx-cad", url.searchParams.get("endpointId") || undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX CAD endpoint is declared." });
        const cuiArt = creatorGate("dgx-cad", ep);
        if (!cuiArt.allowed) return json(cuiRefusal(cuiArt));
        const r = await new DgxCadClient({ baseUrl: ep.baseUrl }).artifact(id);
        if (!r.ok) return json({ ok: false, error: r.error });
        const filename = r.data.filename.replace(/[^A-Za-z0-9._-]/g, "_").slice(0, 120) || `${id}.bin`;
        return new Response(r.data.bytes, {
          headers: {
            "content-type": r.data.mime, "content-disposition": `attachment; filename="${filename}"`,
            "cache-control": "no-store", "x-content-type-options": "nosniff", "content-security-policy": "sandbox",
          },
        });
      }
      // ── Design suite: DGX vision (design contract sections 3-4) ──────────────────────────────────────────
      // Every call: Creator build, then the dgx-vision declaration, then the CUI gate (refusals audited by
      // creatorGate), then the image sniff + decode budget, then a request REBUILT from validated fields.
      // decompose and upscale are jobs on the box: the route answers { jobId } and the renderer polls.
      if (p === "/api/creator/vision/job") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator vision tools are only in the Creator build." });
        return json(await visionJobView(url.searchParams.get("jobId") ?? ""));
      }
      if (p.startsWith("/api/creator/vision/") && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator vision tools are only in the Creator build." });
        const op = p.slice("/api/creator/vision/".length);
        if (!isVisionOp(op)) return json({ ok: false, error: "Unknown vision operation." });
        const read = await readJsonCapped(req, ENGINE_MAX_BODY);
        if (!read.ok) return json({ ok: false, error: read.error });
        if (!read.body || typeof read.body !== "object" || Array.isArray(read.body)) return json({ ok: false, error: "Send a JSON object." });
        const b = read.body as Record<string, unknown>;
        const ep = creatorEndpointFor("dgx-vision", typeof b.endpointId === "string" && b.endpointId ? b.endpointId : undefined);
        if (!ep?.baseUrl) return json({ ok: false, error: "No DGX vision endpoint is declared. Import one from the Private AI Platform mailbox in Creator Studio." });
        const cuiVision = creatorGate("dgx-vision", ep);
        if (!cuiVision.allowed) return json(cuiRefusal(cuiVision));
        const img = visionImageFrom(b.image);
        if (!img.ok) return json({ ok: false, error: img.error });
        const built = buildVisionRequest(op, b, img.image);
        if (!built.ok) return json({ ok: false, error: built.error });
        const client = new DgxVisionClient({ baseUrl: ep.baseUrl });
        if (op === "decompose" || op === "upscale") {
          const sub = await client.submit(op, built.body);
          if (!sub.ok) return json({ ok: false, error: sub.error });
          const job = createJob(jobIo, CREATOR_DIR, { kind: "render", label: `Vision ${op} ${img.image.width}x${img.image.height}`, provider: "dgx-vision" });
          startJob(jobIo, CREATOR_DIR, job.id);
          const row: VisionRemoteRow = {
            jobId: job.id, endpointId: ep.id, remoteJobId: sub.data.remoteJobId, op,
            width: img.image.width, height: img.image.height, scale: op === "upscale" && typeof built.body.scale === "number" ? built.body.scale : 1,
          };
          jobIo.appendLine(visionRemoteLedger(), JSON.stringify(row));
          return json({ ok: true, data: { jobId: job.id } });
        }
        const r = await client.run(op, built.body, img.image);
        return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
      }
      // ── Design suite: the editor's document, the agent-op queue, and exports ────────────────────────────
      // UI token: state (push/read), ops GET + ack, export. Agent token (AGENT_ROUTES): manifest, ops POST,
      // ops/result. The agent's manifest is rebuilt from the validated document, never taken from a request.
      if (p === "/api/creator/design/state") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        if (req.method === "POST") {
          const read = await readJsonCapped(req, DESIGN_STATE_MAX_BYTES);
          if (!read.ok) return json({ ok: false, error: read.error });
          const r = designStore.setState(read.body, read.bytes);
          return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
        }
        const s = designStore.state();
        return json({ ok: true, data: s ? { doc: s.doc, manifest: s.manifest, savedAt: s.savedAt, ...(s.thumbB64 ? { thumbB64: s.thumbB64 } : {}) } : null });
      }
      if (p === "/api/creator/design/manifest") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        return json({ ok: true, data: designStore.agentView(url.searchParams.get("thumb") === "1") });
      }
      if (p === "/api/creator/design/ops") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        if (req.method === "POST") {
          const read = await readJsonCapped(req, 2 * 1024 * 1024);
          if (!read.ok) return json({ ok: false, error: read.error });
          const r = designStore.enqueue(read.body);
          return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
        }
        return json({ ok: true, data: designStore.since(url.searchParams.get("since")) });
      }
      if (p === "/api/creator/design/ops/ack" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        const read = await readJsonCapped(req, 256 * 1024);
        if (!read.ok) return json({ ok: false, error: read.error });
        const r = designStore.ack(read.body);
        return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
      }
      if (p === "/api/creator/design/ops/result") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        const r = designStore.result(url.searchParams.get("seq"));
        return json(r.ok ? { ok: true, data: r.data } : { ok: false, error: r.error });
      }
      // CREATOR-DRIFT: CutWire Drift over its own localhost agent protocol. The agent reaches these through the
      // ?t= AGENT_TOKEN URLs it inherits; the Studio tab sends the UI token in the header. That is how a feed
      // entry knows whether the agent or the user made the call: a header UI token is the user, else the agent.
      if (p === "/api/creator/drift/status") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Drift is only in the Creator build." });
        const state = driftSessionState();
        const exePaths = defaultDriftExePaths(process.platform, process.env);
        const exePath = exePaths.find((x) => existsSync(x)) ?? "";
        const declared = listCreatorEndpoints().find((e) => e.enabled && e.providerId === "drift");
        const ep = creatorEndpointFor("drift");
        const lockdown = creatorLocked();
        const sinceRaw = url.searchParams.get("since");
        const since = sinceRaw !== null && /^\d{1,15}$/.test(sinceRaw) ? Number(sinceRaw) : null;
        return json({ ok: true, data: {
          installed: !!exePath || !!state.session || !!declared,
          exePath,
          session: driftSessionStatus(state),
          endpoint: ep ? { id: ep.id, label: ep.label, baseUrl: ep.baseUrl ?? "", source: declared && ep.id === declared.id ? "declared" : "session", cui: cuiProviderVerdict(lockdown, creatorSpec("drift"), ep) } : null,
          lockdown,
          probe: probeCache.get("drift"),
          version: driftVersion,
          activity: since === null ? driftActivity.latest(50) : driftActivity.since(since),
        } });
      }
      if (p === "/api/creator/drift/call" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Drift is only in the Creator build." });
        const read = await readJsonCapped(req, 4 * 1024 * 1024);
        if (!read.ok) return json({ ok: false, error: read.error });
        const b = read.body && typeof read.body === "object" && !Array.isArray(read.body) ? read.body : {};
        const tool = "tool" in b && typeof b.tool === "string" ? b.tool.trim().slice(0, 80) : "";
        if (!tool || !/^[a-z][a-z0-9_]*$/.test(tool)) return json({ ok: false, error: "`tool` must be a Drift tool name (lowercase letters, digits, underscores)." });
        const rawArgs = "args" in b ? b.args : undefined;
        if (rawArgs !== undefined && (!rawArgs || typeof rawArgs !== "object" || Array.isArray(rawArgs))) return json({ ok: false, error: "`args` must be an object." });
        const args: Record<string, unknown> = rawArgs && typeof rawArgs === "object" && !Array.isArray(rawArgs) ? { ...rawArgs } : {};
        const source: DriftActivityEntry["source"] = tokenValid(req.headers.get("x-lucid-token"), TOKEN) ? "ui" : "agent";
        const ep = creatorEndpointFor("drift");
        if (!ep) return json({ ok: false, error: "Drift is not reachable: no Agent access session and no declared endpoint. In Drift: Settings -> Agent access -> On, then try again." });
        const cui = creatorGate("drift", ep);
        if (!cui.allowed) return json(cuiRefusal(cui));
        const locked = creatorLocked();
        const verdict = driftOpPolicy(tool, args, locked);
        if (!verdict.allowed) {
          emitSecurityEvent({
            category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "creator-cui-lockdown",
            reason: `Drift op ${verdict.tool} refused under CUI lockdown: ${verdict.reason}`.slice(0, 200),
          });
          // The feed shows the attempt too, so the user sees what the agent tried and why nothing happened.
          const entry = driftActivity.push({ at: Date.now(), source, tool, ok: false, summary: `refused under CUI lockdown: ${verdict.tool}`.slice(0, 160), undoable: false, revision: null });
          return json({ ok: false, error: `CUI lockdown: ${verdict.reason}`, data: { cui: { allowed: false, posture: cui.posture, reason: verdict.reason }, entry } });
        }
        const token = creatorSecretFor("drift");
        if (!token) return json({ ok: false, error: `No Drift token: set DRIFT_MCP_TOKEN, store it in the vault under the declaration's credential name, or turn Agent access on in Drift (Settings -> Agent access) so it writes its session file.` });
        const client = new DriftClient({ baseUrl: ep.baseUrl ?? "", token, timeoutMs: 120_000 });
        if (!driftVersion) {
          const init = await client.initialize();
          if (!init.ok) {
            return json({ ok: false, error: init.status === 401 || init.status === 403
              ? "Drift refused the token. Turn Agent access off and on in Drift to rewrite its session file, or update the declared credential."
              : init.error });
          }
          driftVersion = init.version;
        }
        const r = await client.call(tool, args);
        const payload = r.payload && typeof r.payload === "object" && !Array.isArray(r.payload) ? r.payload : {};
        const revision = "revision" in payload && typeof payload.revision === "number" ? payload.revision : null;
        const entry = driftActivity.push({
          at: Date.now(), source, tool, ok: r.ok,
          // A transport or JSON-RPC failure has no payload: the summary quotes the client's error line instead.
          summary: r.payload === null && r.error ? summarizeDriftCall(tool, args, { error: r.error }, true) : summarizeDriftCall(tool, args, r.payload, r.isError),
          undoable: r.ok && isDriftMutation(tool), revision,
        });
        // No payload at all means Drift never ran the op (dead port, bad token, JSON-RPC rejection): a refusal.
        // A `{ok:false}` payload is Drift's own answer and travels back as data with isError set.
        if (r.status === 0 || r.status === 401 || r.status === 403) driftVersion = "";
        if (r.payload === null && !r.ok) {
          const error = r.status === 401 || r.status === 403
            ? "Drift refused the token. Turn Agent access off and on in Drift to rewrite its session file, or update the declared credential."
            : r.error ?? "Drift did not answer. In Drift: Settings -> Agent access -> On, then try again.";
          return json({ ok: false, error, data: { tool, entry } });
        }
        return json({ ok: true, data: { tool, isError: r.isError, text: r.text, payload: r.payload, images: r.images, entry } });
      }
      if (p === "/api/creator/drift/library" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Drift is only in the Creator build." });
        const read = await readJsonCapped(req, 256 * 1024);
        if (!read.ok) return json({ ok: false, error: read.error });
        const b = read.body && typeof read.body === "object" && !Array.isArray(read.body) ? read.body : {};
        const path = "path" in b && typeof b.path === "string" ? b.path.trim() : "";
        if (!path) return json({ ok: false, error: "`path` is required: the absolute path Drift's export_video echoed back." });
        if (!/^(?:[A-Za-z]:[\\/]|\\\\|\/)/.test(path)) return json({ ok: false, error: "The export path must be absolute." });
        const prompt = "prompt" in b && typeof b.prompt === "string" ? b.prompt.trim().slice(0, 4000) : "";
        const label = "label" in b && typeof b.label === "string" ? b.label.trim().slice(0, 200) : "";
        const source: DriftActivityEntry["source"] = tokenValid(req.headers.get("x-lucid-token"), TOKEN) ? "ui" : "agent";
        // One file handle for the size check and the read, so nothing can swap the file between the two.
        let fd = -1;
        try { fd = openSync(path, "r"); }
        catch { return json({ ok: false, error: `${path} does not exist yet. Wait for export_status to report done, then try again.` }); }
        let bytes: Uint8Array;
        try {
          const size = fstatSync(fd).size;
          if (size > 4 * 1024 * 1024 * 1024) return json({ ok: false, error: `${path} is ${Math.round(size / (1024 * 1024 * 1024))} GiB; the library import stops at 4 GiB.` });
          bytes = new Uint8Array(readFileSync(fd));
        } catch (e) {
          return json({ ok: false, error: `${path} could not be read: ${String(e).slice(0, 160)}` });
        } finally {
          try { closeSync(fd); } catch { /* already closed */ }
        }
        const plan = planDriftLibraryImport(path, bytes);
        if (!plan.ok) return json({ ok: false, error: plan.error });
        const stored = storeArtifact(artifactIo, CREATOR_DIR, {
          kind: plan.kind, bytes, mime: plan.mime, width: 0, height: 0, source: "drift",
          prompt: prompt || label || `Drift export: ${basename(path)}`, model: `drift ${driftVersion || "(version unknown)"}`,
        });
        if (!stored.ok || !stored.artifact) return json({ ok: false, error: stored.error ?? "The export could not be stored." });
        const entry = driftActivity.push({ at: Date.now(), source, tool: "library", ok: true, summary: `library <- ${basename(path)}`.slice(0, 160), undoable: false, revision: null });
        return json({ ok: true, data: { artifact: stored.artifact, path: stored.path, entry } });
      }
      // Exports land in the Creator library after magic-byte, svgSafetyCheck, and validateDoc gates. A
      // HyperFrames project is written to a fresh folder this engine owns (inside the first managed workspace
      // root when the organization sets roots, so planHyperframesRender accepts it) for /hyperframes/render.
      if (p === "/api/creator/design/export" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Design editor is only in the Creator build." });
        const read = await readJsonCapped(req, ENGINE_MAX_BODY);
        if (!read.ok) return json({ ok: false, error: read.error });
        const body = read.body;
        if (body && typeof body === "object" && !Array.isArray(body) && "kind" in body && body.kind === "hyperframes") {
          const hf = planHyperframesExport(body);
          if (!hf.ok) return json({ ok: false, error: hf.error });
          const roots = managedWorkspaceRoots() ?? [];
          const base = roots.length ? join(roots[0]!, ".lucid-design") : join(CREATOR_DIR, "design", "hyperframes");
          const projectDir = join(base, `hf_${Date.now().toString(36)}_${randomBytes(4).toString("hex")}`);
          try {
            mkdirSync(join(projectDir, "assets"), { recursive: true });
            for (const f of hf.data.files) writeFileSync(join(projectDir, ...f.path.split("/")), f.bytes, { mode: 0o600 });
          } catch (e) {
            try { rmSync(projectDir, { recursive: true, force: true }); } catch { /* nothing to clean */ }
            return json({ ok: false, error: `The HyperFrames project could not be written: ${String(e).slice(0, 200)}` });
          }
          return json({ ok: true, data: { projectDir, name: hf.data.name } });
        }
        const plan = planDesignExport(body);
        if (!plan.ok) return json({ ok: false, error: plan.error });
        const e = plan.data;
        const stored = storeArtifact(artifactIo, CREATOR_DIR, {
          kind: e.artifactKind, bytes: e.bytes, mime: e.mime, width: e.width, height: e.height,
          source: "design", prompt: `Design export: ${e.name}`, model: e.kind, ...(e.ext ? { ext: e.ext } : {}),
        });
        return json(stored.ok && stored.artifact ? { ok: true, data: { artifact: stored.artifact } } : { ok: false, error: stored.error ?? "The export could not be stored." });
      }
      // CREATOR-3: the model MANIFEST. A declaration of what a given install can do, reconciled against what
      // the probe actually reported: the probe is the truth and the manifest is only the claim, so a declared
      // model the server does not list is reported ABSENT rather than offered.
      if (p === "/api/creator/manifest" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator render pipelines are only in the Creator build." });
        const b = await readBody<{ manifest?: unknown }>(req);
        const parsed = parseModelManifest(b.manifest);
        if (!parsed.ok) return json({ ok: false, error: parsed.error });
        const ep = comfyEndpoint();
        if (ep) { const cuiManifest = creatorGate("comfyui", ep); if (!cuiManifest.allowed) return json(cuiRefusal(cuiManifest)); }
        const probe = probeCache.get("comfyui");
        const models = ep ? (await comfyClient(ep).probeModels()).models : [];
        const reconciliation = reconcileManifest(parsed.manifest, {
          models,
          attested: probe?.attested ?? [],
          probeState: probe?.state ?? "skipped",
          ageMs: probe ? Math.max(0, Date.now() - probe.at) : Number.MAX_SAFE_INTEGER,
        });
        return json({ ok: true, data: { reconciliation, claimed: manifestCapabilities(parsed.manifest), warnings: parsed.warnings } });
      }
      // CREATOR-IMG: store a renderer-encoded PNG (a meme, a markup export, a canvas composite) as an
      // artifact with its provenance. The data URL is gated: no SVG, no mislabeled bytes.
      if (p === "/api/creator/artifact" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const decoded = decodePngDataUrl(b.dataUrl);
        if (!decoded.ok) return json({ ok: false, error: decoded.error });
        const kinds: Record<string, ArtifactKind> = { image: "image", sheet: "sheet", gif: "gif", meme: "meme", markup: "markup" };
        const stored = storeArtifact(artifactIo, CREATOR_DIR, {
          kind: kinds[String(b.kind ?? "image")] ?? "image",
          bytes: decoded.bytes,
          mime: decoded.mime,
          width: typeof b.width === "number" ? b.width : 0,
          height: typeof b.height === "number" ? b.height : 0,
          source: typeof b.source === "string" ? b.source : "local",
          prompt: typeof b.prompt === "string" ? b.prompt : "",
          model: typeof b.model === "string" ? b.model : "",
        });
        return json({ ok: stored.ok, error: stored.error, data: stored.ok ? { artifact: stored.artifact, artifacts: creatorArtifacts() } : null });
      }
      // CREATOR-IMG: compose frames into a sprite sheet PNG plus its manifest and a steps() CSS animation.
      // Pure TypeScript encoding - no provider, no key, no network.
      if (p === "/api/creator/sheet" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const frames = decodeWireFrames(b.frames);
        if (!frames.ok) return json({ ok: false, error: frames.error });
        const admit = await admitCreatorJob("sheet", `sprite sheet - ${frames.frames.length} frames`, "local");
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { ...creatorJobsData() } });
        const r = buildSpriteSheet(artifactIo, CREATOR_DIR, frames.frames, {
          name: typeof b.name === "string" ? b.name : "sprite",
          columns: typeof b.columns === "number" ? b.columns : undefined,
          durationMs: typeof b.durationMs === "number" ? b.durationMs : undefined,
        });
        if (r.ok && r.result) recordJobArtifact(jobIo, CREATOR_DIR, admit.jobId, r.result.artifact.id);
        finishJob(jobIo, CREATOR_DIR, admit.jobId, r.ok ? "done" : "failed", r.error ?? "");
        return json({ ok: r.ok, error: r.error, data: r.ok ? { artifact: r.result!.artifact, css: r.result!.css, manifest: r.result!.manifest, artifacts: creatorArtifacts(), ...creatorJobsData() } : { ...creatorJobsData() } });
      }
      // CREATOR-IMG: encode frames into an animated GIF (GIF89a, global palette, LZW) in-process.
      if (p === "/api/creator/gif" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const b = await readBody<Record<string, unknown>>(req);
        const frames = decodeWireFrames(b.frames);
        if (!frames.ok) return json({ ok: false, error: frames.error });
        const delays = Array.isArray(b.delayMs) ? b.delayMs.filter((d): d is number => typeof d === "number") : undefined;
        const admit = await admitCreatorJob("gif", `gif - ${frames.frames.length} frames`, "local");
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { ...creatorJobsData() } });
        const r = buildGif(artifactIo, CREATOR_DIR, frames.frames, {
          delayMs: delays && delays.length ? delays : (typeof b.delayMs === "number" ? b.delayMs : 100),
          loop: typeof b.loop === "number" ? b.loop : 0,
        });
        if (r.ok && r.artifact) recordJobArtifact(jobIo, CREATOR_DIR, admit.jobId, r.artifact.id);
        finishJob(jobIo, CREATOR_DIR, admit.jobId, r.ok ? "done" : "failed", r.error ?? "");
        return json({ ok: r.ok, error: r.error, data: r.ok ? { artifact: r.artifact, artifacts: creatorArtifacts(), ...creatorJobsData() } : { ...creatorJobsData() } });
      }
      // CREATOR-IMG: the artifact list, and one artifact's bytes as a data URL (for inline display and for
      // the hand-off into the Preview panel's existing markup surface).
      if (p === "/api/creator/artifacts") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "Creator image tools are only in the Creator build." });
        const id = url.searchParams.get("id");
        if (!id) return json({ ok: true, data: { artifacts: creatorArtifacts() } });
        const art = creatorArtifacts().find((a) => a.id === id);
        if (!art) return json({ ok: false, error: "That artifact is not in the library." });
        try {
          const bytes = readFileSync(join(artifactDir(CREATOR_DIR), art.file));
          return json({ ok: true, data: { artifact: art, dataUrl: `data:${art.mime};base64,${bytes.toString("base64")}` } });
        } catch { return json({ ok: false, error: "That artifact's file is missing." }); }
      }
      // CREATOR-0: playable bytes for one track, base64 + mime like the TTS path (the renderer turns it
      // into one blob URL). Path-confined: the id resolves through the ledger, never a caller path.
      if (p === "/api/creator/track") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator library is only in the Creator build." });
        const r = trackAudio(libraryIo, CREATOR_DIR, url.searchParams.get("id") ?? "");
        return json({ ok: r.ok, error: r.error, data: r.ok ? { audioB64: r.audioB64, mime: r.mime, title: r.title } : null });
      }
      // CREATOR-2 (ADR-0286): open one track as a follow-along timeline - its audio, its waveform, the words
      // bound to it, and the PROVENANCE of that binding (carried verbatim from the aligner, never re-worded).
      // A container the editor cannot decode is refused by name; there is no transcoder to pretend with.
      if (p === "/api/creator/editor/open" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator editor is only in the Creator build." });
        const b = await readBody<{ trackId?: unknown; text?: unknown; buckets?: unknown }>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That editor request was not JSON." });
        const r = openEditor(libraryIo, CREATOR_DIR, {
          trackId: typeof b.trackId === "string" ? b.trackId : "",
          text: typeof b.text === "string" ? b.text : undefined,
          buckets: typeof b.buckets === "number" ? b.buckets : undefined,
        });
        return json({ ok: r.ok, error: r.error, session: r.session });
      }
      // CREATOR-WHISTLE (ADR-0432 decision 4): measure the word timing of one library track with the
      // in-process model. The track is read by id (no upload), refused by name exactly as the editor
      // refuses it, and the answer carries the mapped `measured` items plus what the model heard. There is
      // no creatorGate: the provider has no endpoint and its registry posture is on-device (checked, not
      // assumed), so nothing leaves the process. Admission still goes through the job ledger: a 3 minute
      // take is ~45 s of CPU, and a hot box refuses with the measured reason.
      if (p === "/api/creator/align" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator editor is only in the Creator build." });
        const b = await readBody<{ trackId?: unknown; text?: unknown; language?: unknown }>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That align request was not JSON." });
        if (creatorSpec("whistle").cui.posture !== "on-device") return json({ ok: false, error: "Whistle is not registered as on-device, so the alignment is refused." });
        const trackId = typeof b.trackId === "string" ? b.trackId.trim() : "";
        const w = await whistleClient();
        if (!w.ok) return json({ ok: false, error: w.reason });
        const track = foldLibrary(libraryIo.readText(libraryLedger(CREATOR_DIR))).find((t) => t.id === trackId);
        const admit = await admitCreatorJob("align", `align: ${track?.title || trackId || "(no track)"}`.slice(0, 80), "whistle", { gpu: false });
        if (!admit.ok) return json({ ok: false, error: admit.reason, data: { jobId: admit.jobId } });
        const r = await measureEditorAlignment(libraryIo, CREATOR_DIR, {
          trackId,
          text: typeof b.text === "string" ? b.text : undefined,
          language: typeof b.language === "string" ? b.language : undefined,
        }, whistleTranscriber(w.client));
        finishJob(jobIo, CREATOR_DIR, admit.jobId, r.ok ? "done" : "failed", r.ok ? "" : r.error);
        if (!r.ok) return json({ ok: false, error: r.error, data: { jobId: admit.jobId } });
        const { trackId: id, items, note, alignedBy, matched, interpolated, transcript, language, windows } = r;
        return json({ ok: true, data: { trackId: id, items, note, alignedBy, matched, interpolated, transcript, language, windows, jobId: admit.jobId } });
      }
      // CREATOR-2: save an edit. The document is gated off the wire fail-closed (one malformed word refuses
      // the body), then rendered and APPENDED as a remix - the edited track keeps its bytes and its row.
      if (p === "/api/creator/editor/save" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator editor is only in the Creator build." });
        const b = await readBody<{ trackId?: unknown; doc?: unknown; title?: unknown; prompt?: unknown }>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That editor request was not JSON." });
        const decoded = decodeTimelineDoc(b.doc);
        if (!decoded.ok) return json({ ok: false, error: decoded.error });
        const r = saveEdit(editorIo, CREATOR_DIR, {
          trackId: typeof b.trackId === "string" ? b.trackId : "",
          doc: decoded.doc,
          title: typeof b.title === "string" ? b.title : "",
          prompt: typeof b.prompt === "string" ? b.prompt : undefined,
        });
        // The result IS this route's wire shape, so it is returned whole. A hand-written field-by-field
        // projection here would be a SECOND copy of that contract living in the one file no headless test
        // can import, where a dropped or renamed field reaches the pane as a report its guard refuses on
        // every clean save, with the suite still green. Same reasoning as /api/creator/mixer/render.
        return json(r);
      }
      // CREATOR-5 (ADR-0289): the layers a mix can be built from, plus the format the mix will run at (the
      // MAJORITY WAV format in the library, because this build ships no resampler). Every WAV is listed with
      // its real sample rate and channel count, so the UI can say WHY a track is not offered instead of
      // hiding it; nulls mean the format is unknown to this build, never a guess and never 0.
      if (p === "/api/creator/mixer/tracks") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator mixer is only in the Creator build." });
        const r = mixerTracks(libraryIo, CREATOR_DIR);
        return json({ ok: r.ok, error: r.error, data: r.ok ? { tracks: r.tracks, sampleRate: r.sampleRate, channels: r.channels } : null });
      }
      // CREATOR-5: render a mix and APPEND it. The graph is untrusted input, gated field by field like a
      // timeline (one malformed clip refuses the body rather than rendering a layer short), and every source
      // it names must resolve - a mix that quietly substituted silence would be a lie the rendered file could
      // not admit. Headroom is opt-in, and the EXACT gain applied comes back in the answer.
      if (p === "/api/creator/mixer/render" && req.method === "POST") {
        if (!BUILD.creatorBuild) return json({ ok: false, error: "The Creator mixer is only in the Creator build." });
        const b = await readBody<{ graph?: unknown; title?: unknown; prompt?: unknown; primaryTrackId?: unknown; applyHeadroom?: unknown }>(req).catch(() => null);
        if (!b) return json({ ok: false, error: "That mixer request was not JSON." });
        const decoded = decodeMixGraph(b.graph);
        if (!decoded.ok) return json({ ok: false, error: decoded.error });
        const r = renderAndSaveMix(editorIo, CREATOR_DIR, {
          graph: decoded.graph,
          title: typeof b.title === "string" ? b.title : "",
          prompt: typeof b.prompt === "string" ? b.prompt : undefined,
          primaryTrackId: typeof b.primaryTrackId === "string" ? b.primaryTrackId : "",
          applyHeadroom: b.applyHeadroom === true,
        });
        // Deliberately NOT a field-by-field projection like the editor's save above: RenderMixResult IS this
        // route's wire shape (ok, error and the measurements, all top-level, which is why bridge.ts runs
        // isRenderMixReport on the body itself), and `error: undefined` drops on serialization. Re-listing
        // the fields here would put the same invariant in two places, and only the seam's copy is testable:
        // dev.ts cannot be imported headless, so a key dropped from a re-listing would reach the pane as "a
        // report this build cannot read" on every clean render with every test still green. One copy, owned
        // by desktop/creator_mixer.test.ts. The GET above keeps its projection because there the result is
        // NOT the wire shape: it nests under `data`.
        return json(r);
      }
      // real omp ACP backend (genuine model replies + live session config)
      if (p === "/api/sessions" || p === "/api/sessions/search") {
        // P-SWITCH.2 (ADR-0404): each row says where it is live (Main, working or not, or a spoke and its
        // state), so the sidebar shows what is running before anyone clicks.

        const main = { sessionId: backend.currentSessionId(), busy: backend.switchBlocker() !== null };
        const lanes = (rustLanes ?? fleet).owners();
        // P-SESS-SEARCH.1 (ADR-0515): sessions a fleet lane ran are hidden unless `spokes=1`; the session
        // Main holds and the lane the main composer is driving stay listed either way.
        const keep = new Set<string>();
        if (main.sessionId) keep.add(main.sessionId);
        const driven = (rustLanes ?? fleet).promotedLane()?.sessionId;
        if (driven) keep.add(driven);
        const filter: SpokeFilter = { spokes: laneSessionNames(), show: url.searchParams.get("spokes") === "1", keep };
        if (p === "/api/sessions/search") {
          const found = await searchSessions((url.searchParams.get("q") ?? "").slice(0, 200), { filter });
          return json({ ok: true, data: { ...found, hits: withLiveState(found.hits, main, lanes) } });
        }
        const list = await listSessions(undefined, undefined, filter);
        return json({ ok: true, data: { sessions: withLiveState(list.sessions, main, lanes), ingest: list.ingest, hiddenSpokes: list.hiddenSpokes, archived: list.archived } });
      }
      if (p === "/api/sessions/ingest/clear" && req.method === "POST") return json({ ok: true, data: clearIngestSessions() }); // P-KG-INGEST.2
      if (p === "/api/session" && url.searchParams.get("id")) { // P-PERF.4: tail-first page (limit=0 = all)
        const lim = Math.max(0, Math.trunc(Number(url.searchParams.get("limit")) || 0));
        const sid = url.searchParams.get("id")!;
        const page = sessionMessages(sid, lim);
        // P-RESUME.1 (ADR-0171): re-anchor the step recorder to the transcript's REAL user count
        // (turns run outside this GUI can't shift later anchors), then merge the restored activity.
        syncStepTurns(sid, page.userTotal);
        return json({ ok: true, data: { ...page, steps: readTurnSteps(sid) } });
      }
      // P-SWITCH.1 (ADR-0403): opening a session never stops Main's work unless the caller chose to. Every
      // client (desktop, PWA, a script) gets the same refusal; `force: true` is the explicit "stop it".
      if (p === "/api/session/busy") return json({ ok: true, data: { busy: backend.switchBlocker(), sessionId: backend.currentSessionId() } });
      if (p === "/api/session/load" && req.method === "POST") {
        const { id, force } = await readBody<{ id?: unknown; force?: unknown }>(req);
        // P-SWITCH.2 (ADR-0404): a session a live spoke holds is never loaded into Main as well; `force`
        // stops Main's own work, it does not take a session away from a spoke.
        const held = spokeHolding(String(id));
        if (held) return sessionHeld(held);
        const busy = force === true ? null : backend.switchBlocker();
        if (busy) return switchRefused(busy, backend.currentSessionId());
        // P-SESS-ARCHIVE.1 (ADR-0517): omp loads only from the sessions folder, and a load it cannot find is
        // swallowed (acp_backend.loadSession), so an archived session comes back BEFORE the load.
        const back = restoreSession(String(id));
        // Not 409: that status means "busy or held" to the client. Any other non-2xx is a plain failed switch.
        if (!back.ok && back.error !== "session not found") return Response.json({ ok: false, error: `Could not restore the archived session: ${back.error}` }, { status: 422, headers: { "cache-control": "no-store" } });
        await backend.loadSession(String(id));
        publishOwnSessions(); // other engines must not archive it from this moment
        return json({ ok: true });
      }
      // P-SESS-ARCHIVE.1 (ADR-0517): archive / restore one session, the Archived group, the auto-archive rule.
      if (p === "/api/session/archive" && req.method === "POST") {
        const { id } = await readBody<{ id?: unknown }>(req);
        const sid = String(id ?? "");
        if (ownSessionIds().has(sid)) return json({ ok: true, data: { ok: false, error: "This session is open in Main or an agent. Switch away from it (or stop the agent) first." } });
        if (otherEnginesSessions().has(sid)) return json({ ok: true, data: { ok: false, error: "This session is open in another LUCID window. Switch away from it there first." } });
        return json({ ok: true, data: archiveSession(sid, { cwd: currentWorkspace() }) });
      }
      if (p === "/api/session/restore" && req.method === "POST") {
        const { id } = await readBody<{ id?: unknown }>(req);
        return json({ ok: true, data: restoreSession(String(id ?? "")) });
      }
      if (p === "/api/sessions/archived") return json({ ok: true, data: { sessions: (await archivedSessions()).slice(0, 300) } });
      if (p === "/api/sessions/archive-policy") {
        if (req.method === "POST") {
          const s = loadSettings();
          s.sessionArchive = archivePolicy(await readBody<unknown>(req));
          saveSettings(s);
          await settingsSaved();
          scheduleAutoArchive();
        }
        const policy = archivePolicy(loadSettings().sessionArchive);
        const preview = await autoArchive(policy, liveSessionIds(), laneSessionNames(), { dryRun: true });
        return json({ ok: true, data: { policy, wouldArchive: preview.candidates, lastRun: lastArchiveRun } });
      }
      if (p === "/api/sessions/archive-now" && req.method === "POST") {
        lastArchiveRun = { at: Date.now(), ...await autoArchive(archivePolicy(loadSettings().sessionArchive), liveSessionIds(), laneSessionNames()) };
        flushSessionIndex();
        return json({ ok: true, data: lastArchiveRun });
      }
      if (p === "/api/session/delete" && req.method === "POST") {
        const { id } = await readBody<{ id?: unknown }>(req);
        const sid = String(id);
        // P-SWITCH.2: deleting the file under a running spoke would leave it appending to nothing.
        const held = spokeHolding(sid);
        if (held) return json({ ok: true, data: { ok: false, error: `This session is running in agent "${held.name}". Stop that agent first, then delete it.` } });
        // If it's the live session, close it first so omp releases the file handle (Windows
        // locks open files), then start fresh. newSession() does session/close + ensureSession.
        if (backend.currentSessionId() === sid) await backend.newSession().catch(() => {});
        const res = deleteSession(sid);
        if (res.ok) deleteSteps(sid); // P-RESUME.1: the activity sidecar goes with its session
        return json({ ok: true, data: res });
      }

      // workspace (the folder the agent works in; local or cloned remote)
      if (p === "/api/workspace") {
        if (req.method === "POST") { const b = await readBody<{ path?: unknown }>(req); setWorkspace(String(b.path ?? "")); await settingsSaved(); workspaceChanged(); }
        return json({ ok: true, data: workspaceInfo() });
      }
      // P-REPO.1 (ADR-0406): which repo Main works on (from its own tool calls, else the workspace folder)
      // and where its commits go. Lanes carry the same shape on /api/fleet/status (LaneView.repo).
      if (p === "/api/repo/context") return json({ ok: true, data: await repoContext(backend.currentSessionId(), currentWorkspace()) });
      // P-REPO.1: the repos a spoke can start on without typing a path. Local only (fast); GitHub is its own
      // route so a slow network never holds the list back.
      if (p === "/api/repo/choices") {
        const s = loadSettings();
        const ws = currentWorkspace();
        const lanes = (await (rustLanes ?? fleet).status()).lanes;
        const seeds: { path: string; source: RepoChoiceSource }[] = [
          { path: ws, source: "workspace" },
          ...lanes.map((l) => ({ path: l.cwd, source: "lane" as const })),
          ...(s.recentWorkspaces ?? []).map((path) => ({ path, source: "recent" as const })),
          ...(s.reportRepos ?? []).map((path) => ({ path, source: "report" as const })),
        ];
        return json({ ok: true, data: await localRepoChoices(seeds, [{ dir: ws, source: "nearby" }, { dir: CLONE_ROOT(), source: "clone" }]) });
      }
      if (p === "/api/repo/github") {
        return json({ ok: true, data: await githubRepoChoices({ ghAuthed: ghAvailable, token: hostTokenForUrl("https://github.com/x/y"), refresh: url.searchParams.get("refresh") === "1" }) });
      }
      // P-AGENT.FOLDER1 (ADR-0806): a right-rail Agent changes its folder: point at another one, copy it, or move it
      // (copy + remove the old one). Its own instruction files are repointed and LUCID's state follows (agent_folder.ts):
      // async off the event loop, one change per folder, transactional, journaled for a kill mid-change. Nothing runs
      // while an agent works in the folder: a move needs every Fleet lane there stopped and Main idle, and a move of
      // Main's own folder stops Main's agents first. `progress` feeds the module's progress line; `cancel` stops a copy
      // until it has been checked. UI token only (never AGENT_ROUTES): an agent must not be able to move or delete a folder.
      if (p === "/api/agents/folder" && req.method === "POST") {
        srv.timeout(req, 0); // a cross-volume move of a large folder can outlast the 60 s idle limit
        const b = await readBody<{ from?: unknown; to?: unknown; mode?: unknown; rewrite?: unknown }>(req);
        const mode = FOLDER_MODES.find((m) => m === b.mode);
        if (!mode) return json({ ok: false, error: "Choose point, copy or move." });
        return json(await folderChanges.run({ from: String(b.from ?? "").trim(), to: String(b.to ?? "").trim(), mode, rewrite: b.rewrite !== false }, folderDeps));
      }
      if (p === "/api/agents/folder/progress") return json({ ok: true, data: folderChanges.progress() });
      if (p === "/api/agents/folder/cancel" && req.method === "POST") {
        const b = await readBody<{ from?: unknown }>(req);
        return json({ ok: true, data: { cancelled: folderChanges.cancel(String(b.from ?? "")) } });
      }
      // Drop a folder from the recents pills. Local list change only - the active workspace is untouched, so
      // NO backend restart (unlike setWorkspace/clone). Returns the refreshed workspace info.
      if (p === "/api/workspace/recent-remove" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        return json({ ok: true, data: removeRecentWorkspace(typeof b.path === "string" ? b.path : "") });
      }
      if (p === "/api/workspace/clone" && req.method === "POST") {
        // `pat` (ADR-0216): an OPTIONAL, freshly-entered git token passed inline so a private clone works THIS
        // session before the vault-injected env var lands on the next launch. It is used only to spawn git
        // (redacted from any error) and is never logged, persisted here, or forwarded to the agent.
        // P-FLEET.L21 (ADR-0846): a typed token names the host it was typed for (`patHost`) and is used only
        // there. `patSaved` marks the general Settings token (the one main injects as LUCID_GIT_PAT): it goes
        // only to the public hosts that token is for; elsewhere the host's own token applies.
        const { url, pat, patHost, patSaved } = await readBody<{ url?: unknown; pat?: unknown; patHost?: unknown; patSaved?: unknown }>(req);
        const u = String(url ?? "");
        const p = typeof pat === "string" ? pat : undefined;
        let r: CloneResult;
        if (patSaved === true) {
          const use = !!p && generalTokenHost(u);
          r = await cloneWithToken(u, use ? p : undefined);
          if (!r.ok && p && !use) r = { ...r, error: `The saved general token is only for github.com, gitlab.com and Azure DevOps, so it was not sent to this host. Save a token for this host. ${r.error ?? ""}`.trim() };
        } else r = await cloneRepo(u, p, undefined, typeof patHost === "string" ? patHost : undefined);
        if (r.ok && r.path) { setWorkspace(r.path); await settingsSaved(); workspaceChanged(); }
        return json({ ok: r.ok, data: { ...workspaceInfo(), cloned: r.ok, error: r.error } });
      }
      // P-WSSETUP: the workspace-initialization offer. Profile the current folder (is it empty?
      // a code repo? already framework-equipped?), scaffold the .agents framework on accept, or
      // record a dismissal so the popup never re-asks for this folder.
      if (p === "/api/workspace/setup-profile") {
        const ws = currentWorkspace();
        return json({ ok: true, data: { ...profileWorkspace(ws), asked: !!loadSettings().workspaceSetupAsked?.[ws] } });
      }
      if (p === "/api/workspace/agents-init" && req.method === "POST") {
        const b = await readBody<{ purpose?: unknown; scan?: unknown }>(req);
        const purpose = b.purpose;
        if (purpose !== "app" && purpose !== "docs" && purpose !== "analysis" && purpose !== "other") return json({ ok: false, error: "invalid purpose" });
        const ws = currentWorkspace();
        const r = scaffoldAgentsFramework(ws, { purpose, scan: !!b.scan });
        markWorkspaceSetupAsked(ws);
        return json({ ok: r.ok, data: r, error: r.error });
      }
      if (p === "/api/workspace/setup-dismiss" && req.method === "POST") {
        markWorkspaceSetupAsked(currentWorkspace());
        return json({ ok: true, data: { asked: true } });
      }

      // settings + provider auth
      if (p === "/api/settings") {
        if (req.method === "POST") {
          const b = await readBody<{ skip?: unknown; email?: unknown; username?: unknown; role?: unknown; tourSeen?: unknown; govconCui?: unknown; theme?: unknown; whatsNewSeen?: unknown }>(req);
          // ADR-0088/0089 + P-GOVCUI.1: role + first-run-tour + gov/CUI answer are cosmetic onboarding state,
          // policy-free — set them up front, independent of the email-attribution policy gate below.
          if (b.role != null && (USER_ROLES as string[]).includes(String(b.role))) setUserRole(String(b.role) as UserRole);
          if (b.tourSeen != null) setTourSeen(!!b.tourSeen);
          // P-WHATSNEW.1 (ADR-0686): cosmetic too; a non-semver value is refused by setWhatsNewSeen.
          if (typeof b.whatsNewSeen === "string" && !setWhatsNewSeen(b.whatsNewSeen)) return json({ ok: false, error: "whatsNewSeen must be a version like 2.7.1", data: settingsData() });
          if (typeof b.govconCui === "boolean") setGovconCui(b.govconCui);
          // P-THEME.1: stored as an opaque string and NOT validated against a theme list here. The
          // renderer's THEMES registry is the single source of truth for which ids exist, and resolveTheme
          // already treats an unknown id as "not chosen", so validating here would only duplicate that
          // list server-side and break every time a theme ships. A junk value is inert, not dangerous:
          // it is only ever written into a [data-theme] attribute, escaped by the DOM API.
          if (typeof b.theme === "string") setThemeId(b.theme);
          // Enforce enterprise-managed attribution policy server-side (the UI also reflects it).
          if (b.skip && !skipAllowed()) return json({ ok: false, error: "Your organization requires a corporate email.", data: settingsData() });
          if (b.email != null && String(b.email).trim() && !emailDomainAllowed(String(b.email))) {
            if (managedConfig().damaged) return json({ ok: false, error: "The company policy cannot be read, so no work email can be accepted. Ask your administrator to repair it.", data: settingsData() });
            const ds = managedConfig().config?.attribution?.allowedEmailDomains ?? [];
            return json({ ok: false, error: `Use your corporate email${ds.length ? " (" + ds.map((d) => "@" + d).join(", ") + ")" : ""}.`, data: settingsData() });
          }
          if (b.skip) setAttributionSkip(); // user skipped the email prompt → workstation attribution
          else if (b.email != null || b.username != null) setProfile({ username: b.username != null ? String(b.username) : undefined, email: b.email != null ? String(b.email) : undefined });
          await settingsSaved();
        }
        return json({ ok: true, data: settingsData() });
      }
      // Enterprise-managed policy (read-only; placed by admins via GPO/MDM). Sanitized — policy only.
      if (p === "/api/managed") {
        const mc = managedConfig();
        return json({ ok: true, data: {
          managed: !!mc.config,
          orgName: typeof mc.config?.orgName === "string" ? mc.config.orgName : "",
          attribution: mc.config?.attribution ?? null,
          asksageOnly: managedAsksageOnly(mc.config),
          locks: managedLocks(mc.config),
          mcpCatalog: managedMcpCatalog(mc.config), // P-SETUX.1 (ADR-0616): org-authorized Quick connect list
          mcpListed: managedMcpListed(mc.config),
          damaged: mc.damaged, // P-POLICY.5 (ADR-0844)
          reason: mc.reason,
          ignoredVariablePath: mc.ignoredVariablePath,
        } });
      }
      // P-IDE.1c (ADR-0029): the China-origin data-sovereignty acknowledgment gate. GET returns the
      // flag; POST {acknowledge:true} after the user types ACKNOWLEDGE unlocks those models in the picker.
      if (p === "/api/china-ack") {
        if (req.method === "POST") { const b = await readBody<{ acknowledge?: unknown }>(req); return json({ ok: true, data: { acknowledged: !!setChinaModelsAcknowledged(!!b.acknowledge).chinaModelsAcknowledged } }); }
        return json({ ok: true, data: { acknowledged: chinaModelsAcknowledged() } });
      }
      // The third-party / non-U.S. / custom "More providers" acknowledgment gate (mirrors china-ack).
      if (p === "/api/thirdparty-ack") {
        if (req.method === "POST") { const b = await readBody<{ acknowledge?: unknown }>(req); return json({ ok: true, data: { acknowledged: !!setThirdPartyProvidersAcknowledged(!!b.acknowledge).thirdPartyProvidersAcknowledged } }); }
        return json({ ok: true, data: { acknowledged: thirdPartyProvidersAcknowledged() } });
      }
      // ADR-0219: per chat-session CUI vs Search mode. Defaults to the ACTIVE omp session so the renderer can
      // just ask "the current session's mode" without tracking ids. GET (?id= optional) → mode (default
      // "cui"); POST {mode, id?} → persist. Under lockdown the backend egress gate reads this to decide
      // whether to block public egress for the active session (CUI blocks; Search allows).
      if (p === "/api/session-mode") {
        if (req.method === "POST") {
          const b = await readBody<{ id?: unknown; mode?: unknown }>(req);
          const id = (typeof b.id === "string" && b.id) ? b.id : (backend.currentSessionId() ?? "");
          const mode = b.mode === "search" ? "search" : "cui";
          if (id) { setSessionMode(id, mode); await settingsSaved(); }
          return json({ ok: true, data: { id, mode: id ? sessionMode(id) : "cui" } });
        }
        const id = url.searchParams.get("id") || (backend.currentSessionId() ?? "");
        return json({ ok: true, data: { id, mode: id ? sessionMode(id) : "cui" } });
      }
      // ADR-0221: the "Semantic search" (BYO-embeddings) config. Non-secret (baseUrl/model/dim/auth); the token
      // is stored separately in the OS vault (credStore) and referenced by vaultRef. `active` reflects whether a
      // usable embedder resolves right now (config complete + any needed secret present in the child env).
      if (p === "/api/embeddings-config") {
        if (req.method === "POST") {
          const b = await readBody<{ config?: unknown; confirmOrigin?: unknown; confirmVaultRef?: unknown }>(req);
          const c = b.config as Record<string, unknown> | null;
          if (c === null) { setEmbeddingsConfig(null); await settingsSaved(); return json({ ok: true, data: { config: null, active: false } }); }
          if (!c || typeof c.baseUrl !== "string" || typeof c.model !== "string" || !c.baseUrl.trim() || !c.model.trim())
            return json({ ok: true, data: { config: embeddingsConfig(), active: !!desktopEmbedder(), error: "Base URL and model are required." } });
          const authKind = c.authKind === "bearer" || c.authKind === "apikey" ? c.authKind : "none";
          const next = {
            enabled: c.enabled !== false,
            baseUrl: c.baseUrl.trim(), model: c.model.trim(),
            dim: Math.max(1, Math.floor(Number(c.dim) || 0)),
            authKind, headerName: typeof c.headerName === "string" ? c.headerName : undefined,
            vaultRef: typeof c.vaultRef === "string" ? c.vaultRef : undefined,
          } as const;
          try {
            setEmbeddingsConfig(next, {
              confirmOrigin: typeof b.confirmOrigin === "string" ? b.confirmOrigin : undefined,
              confirmVaultRef: typeof b.confirmVaultRef === "string" ? b.confirmVaultRef : undefined,
            });
          } catch (e) {
            if (!(e instanceof HostConfirmRequired)) throw e;
            const { origin, vaultRef, reasons } = e;
            return json({ ok: true, data: { config: embeddingsConfig(), active: !!desktopEmbedder(), error: `confirm ${origin} first: ${reasons.join("; ")}`, confirm: { origin, vaultRef, reasons } } });
          }
          await settingsSaved();
          return json({ ok: true, data: { config: embeddingsConfig(), active: !!desktopEmbedder() } });
        }
        return json({ ok: true, data: { config: embeddingsConfig(), active: !!desktopEmbedder() } });
      }
      // P-MEET.1: the Meetings panel's window onto the Lucid Meeting Hub (its one write: marking an action item
      // done). UI token only - none of these is in AGENT_ROUTES, so an omp child cannot reach them. Everything here is a
      // pass-through to the Hub's bearer-scoped /ext/* surface, normalized for the renderer. Nothing about a
      // meeting is cached or written to disk on this side. The renderer never receives the bearer: it rides
      // from meetings_hub.ts straight to the Hub, and only the one-time pairing claim returns it (so the
      // renderer can push it into the OS-encrypted vault, which is reachable only from the Electron main
      // process - see meetings_hub.ts for why this transit exists).
      if (p === "/api/meetings") {
        const limit = Number(url.searchParams.get("limit") ?? 50);
        const offset = Number(url.searchParams.get("offset") ?? 0);
        return json({ ok: true, data: await meetingsView({ limit, offset, q: url.searchParams.get("q") ?? "" }) });
      }
      if (p === "/api/meetings/detail") {
        const r = await meetingDetail(url.searchParams.get("file") ?? "");
        return json({ ok: true, data: r });
      }
      if (p === "/api/meetings/todo" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; done?: unknown }>(req);
        return json({ ok: true, data: await markTodo(String(b.id ?? ""), !!b.done) });
      }
      if (p === "/api/meetings/pair" && req.method === "POST") {
        const b = await readBody<{ code?: unknown }>(req);
        const r = await claimPairing(String(b.code ?? ""));
        // `vaultRef` tells the renderer WHERE to store the token; the token itself is returned exactly once.
        return json({ ok: true, data: { ok: r.ok, error: r.error, token: r.token, vaultRef: MEETING_HUB_CRED_REF } });
      }
      // ADR-0221: "Test endpoint" - a one-vector connectivity probe against the ENTERED values (incl. an inline
      // key, so it works before saving/relaunch), reporting the dimension the model returns so the UI auto-fills it.
      if (p === "/api/embeddings/test" && req.method === "POST") {
        const b = await readBody<{ baseUrl?: unknown; model?: unknown; authKind?: unknown; headerName?: unknown; secret?: unknown }>(req);
        const baseUrl = String(b.baseUrl ?? "").trim(), model = String(b.model ?? "").trim();
        if (!baseUrl || !model) return json({ ok: true, data: { ok: false, error: "Base URL and model are required." } });
        const authKind = b.authKind === "bearer" || b.authKind === "apikey" ? b.authKind : "none";
        const secret = typeof b.secret === "string" && b.secret ? b.secret : (authKind !== "none" ? process.env.LUCID_EMBEDDINGS_KEY : undefined);
        try {
          const { dim } = await probeEmbeddings({ baseUrl, model, authKind, secret, headerName: typeof b.headerName === "string" ? b.headerName : undefined });
          return json({ ok: true, data: { ok: true, dim } });
        } catch (e) { return json({ ok: true, data: { ok: false, error: String((e as Error)?.message ?? e).slice(0, 200) } }); }
      }
      // ADR-0221: "Re-index" - rebuild every KG's semantic index from its compiled pages (idempotent). Only
      // meaningful once semantic search is active. Synchronous (KGs are few; embeddings are cheap next to compile).
      if (p === "/api/embeddings/reindex" && req.method === "POST") {
        const embedder = desktopEmbedder();
        if (!embedder) return json({ ok: true, data: { ok: false, error: "Semantic search isn't active. Enable it (and relaunch if it uses a cloud key) first." } });
        let kgs = 0, pages = 0, stored = 0;
        for (const kg of listKgs()) {
          try { const r = await syncVectorIndex(kg.kg_id, kg.name, embedder); kgs++; pages += r.pages; stored += r.stored; }
          catch (e) { console.error(`[REINDEX] ${kg.name} skipped:`, (e as Error)?.message); }
        }
        return json({ ok: true, data: { ok: true, kgs, pages, stored } });
      }
      // P-GUIDE.1/.2: bundled advisor guides (renderer/guides/*.html, packaged with the app). The Preview
      // panel renders LOCAL files by ABSOLUTE path (/api/preview/serve), and only the engine knows where
      // the packaged renderer tree lives (dev checkout vs installed resources), so this route is the path
      // oracle the Settings links resolve through. Read-only, no params, no user input touches the path.
      // Keys come from the shared GUIDE_FILES manifest; a missing file (partial build) is simply omitted,
      // so the renderer's fail-soft toast handles it instead of the preview 404ing.
      if (p === "/api/guides") {
        const out: Record<string, string> = {};
        for (const [id, file] of Object.entries(GUIDE_FILES)) {
          const abs = join(ROOT, "guides", file);
          if (existsSync(abs)) out[id] = abs;
        }
        return json({ ok: true, data: out });
      }
      // P-GAME.1: only manifest-listed local games can be opened in the same opaque Preview frame.
      if (p === "/api/arcade/games") {
        const out: Record<string, string> = {};
        for (const [id, game] of Object.entries(ARCADE_GAMES)) {
          const abs = join(ROOT, "games", game.file);
          if (existsSync(abs)) out[id] = abs;
        }
        return json({ ok: true, data: out });
      }
      if (p === "/api/auth" || p === "/api/accounts") { // which keys are there: unknown, not "none", until the keyring says
        try { await savedKeysReady(); } catch (e) { return json({ ok: false, error: clientError(e, "the saved keys could not be read") }); }
      }
      if (p === "/api/auth") return json({ ok: true, data: authWithOauthErrors() });
      if (p === "/api/auth/key" && req.method === "POST") {
        const { env, key } = await readBody<{ env?: unknown; key?: unknown }>(req);
        // P-VAULT-KEYS.1 (ADR-0472): a key the OS vault cannot take is refused, never written in plaintext.
        try { setKey(String(env), String(key ?? "")); }
        catch (e) { return json({ ok: false, error: clientError(e, "the key could not be stored in the OS vault - nothing was saved") }); }
        backend.restart(); // pick up the new env on next turn
        return json({ ok: true, data: providerAuth() });
      }
      if (p === "/api/auth/oauth" && req.method === "POST") {
        const body = await readBody<{ oauthId?: unknown; promptAnswer?: unknown; acceptRisk?: unknown }>(req);
        const id = String(body.oauthId);
        // GitHub Copilot's broker opens with an enterprise-domain prompt on stdin (blank = github.com); feed
        // it so the device URL surfaces. Other providers don't read a leading prompt, so leave it undefined.
        // Issue #722: a risk-gated login (Antigravity CLI) starts ONLY with the user's explicit `acceptRisk`
        // from the visible warning; then the broker's `Type "yes"` prompt is answered with exactly that.
        const gate = await oauthLoginGate(id, body);
        if ("error" in gate) return json({ ok: false, error: gate.error });
        if (isRiskGatedLogin(id)) srv.timeout(req, 0); // the first run fetches Google's agy CLI; can outlast the 60 s idle limit
        // omp owns the secure OAuth flow; the broker stays alive + drained until the callback lands.
        return json({ ok: true, data: await startOauthBroker(id, gate.answer) });
      }
      // Issue #722: the exact account-risk warning a risk-gated sign-in will ask the user to accept, read from
      // omp (`loginRiskWarning`), or LUCID's fixed copy flagged `source: "fallback"` when omp's text is unreadable.
      if (p === "/api/auth/login-warning") {
        return json({ ok: true, data: await loginWarningFor(url.searchParams.get("oauthId") ?? "") });
      }
      // Device-authorization flow: xAI "Grok Build", GitHub device flow, etc. The user copies a code
      // from the provider's browser page and pastes it here; we forward it to the broker's stdin.
      if (p === "/api/auth/oauth-code" && req.method === "POST") {
        const { oauthId, code } = await readBody<{ oauthId?: unknown; code?: unknown }>(req);
        const r = sendOauthCode(String(oauthId), String(code ?? ""));
        return json({ ok: true, data: r });
      }
      if (p === "/api/auth/logout" && req.method === "POST") {
        const { oauthId } = await readBody<{ oauthId?: unknown }>(req);
        const id = String(oauthId);
        // Best-effort omp bookkeeping (keychain/in-memory), THEN the authoritative clear: omp's logout only
        // soft-disables and can time out on a cold/reinstalled box, leaving the row "connected". Deleting the
        // credential row is what actually clears the login (the token lives in that row's `data`), so the
        // Settings status reflects it regardless of whether the omp spawn succeeded.
        try { Bun.spawnSync([...ompLaunch(ompBin()), "auth-broker", "logout", id], { ...lucidStart(), timeout: 4000 }); }
        catch (e) { console.warn(`[auth] omp logout did not run: ${e instanceof Error ? e.message : String(e)}`); }
        if (disconnectCredential(id).failed) return json({ ok: false, error: SIGN_OUT_FAILED });
        setOauthMemory(forgetOauth(oauthMemory(), [id])); // P-AUTH.RELOGIN1: a deliberate sign-out never prompts a re-login
        return json({ ok: true, data: providerAuth() });
      }
      // P-AUTH.RELOGIN1 (ADR-0640): the renderer put the user back on (or declined) the model a lost sign-in displaced.
      if (p === "/api/auth/relogin-restored" && req.method === "POST") {
        const { oauthId } = await readBody<{ oauthId?: unknown }>(req);
        const before = oauthMemory();
        const after = clearDisplaced(before, String(oauthId ?? ""));
        if (after !== before) setOauthMemory(after);
        return json({ ok: true, data: true });
      }
      // "Sign out of all providers" — clears EVERY OAuth login, including orphans the per-provider Disconnect
      // can't reach (a broker id with no Settings descriptor, or a key-only provider that still has an oauth
      // row). The reliable post-reinstall reset. API keys are untouched.
      if (p === "/api/auth/logout-all" && req.method === "POST") {
        const r = clearAllOauthCredentials();
        if (r.failed) return json({ ok: false, error: SIGN_OUT_FAILED });
        setOauthMemory({ seen: [], displaced: {} }); // P-AUTH.RELOGIN1: signed out of everything on purpose
        return json({ ok: true, data: providerAuth(), removed: r.removed });
      }
      // ── P-ACCT.1 (ADR-0375): named provider accounts. GET = the full snapshot; the mutations answer
      // with the refreshed snapshot so the renderer repaints from server truth. Switching is the only
      // route that touches omp state: it parks/unparks oauth rows in agent.db (omp's own soft-disable
      // column, LUCID's cause only) and swaps the single env-key slot, then restarts the omp child.
      if (p === "/api/accounts") return json({ ok: true, data: accountsSnapshot() });
      // P-ACCT.2 (ADR-0831): a turn stopped on a usage limit (acp_backend classified the full error with omp's own
      // matcher and flagged the event): offer the provider's other account. Read-only: the switch itself is the
      // user's click on /api/accounts/switch.
      if (p === "/api/accounts/after-limit" && req.method === "POST") {
        const b = await readBody<{ providerId?: unknown }>(req);
        const prov = providerById(String(b.providerId ?? ""));
        return json({ ok: true, data: prov ? switchOffer(prov.id, accountsSnapshot()[prov.id] ?? []) : null });
      }
      if (p === "/api/accounts/add" && req.method === "POST") {
        const b = await readBody<{ providerId?: unknown; name?: unknown; key?: unknown }>(req);
        const prov = providerById(String(b.providerId ?? ""));
        if (!prov?.env) return json({ ok: false, error: "unknown provider or no key slot" });
        const rec = addKeyAccount(prov.id, String(b.name ?? ""), String(b.key ?? ""));
        if (!rec) return json({ ok: false, error: "invalid name or empty key" });
        await settingsSaved();
        return json({ ok: true, data: accountsSnapshot() });
      }
      if (p === "/api/accounts/rename" && req.method === "POST") {
        const b = await readBody<{ providerId?: unknown; accountId?: unknown; name?: unknown }>(req);
        renameAccount(String(b.providerId ?? ""), String(b.accountId ?? ""), String(b.name ?? ""));
        await settingsSaved();
        return json({ ok: true, data: accountsSnapshot() });
      }
      if (p === "/api/accounts/remove" && req.method === "POST") {
        const b = await readBody<{ providerId?: unknown; accountId?: unknown }>(req);
        const prov = providerById(String(b.providerId ?? ""));
        const accountId = String(b.accountId ?? "");
        if (!prov) return json({ ok: false, error: "unknown provider" });
        // The restart below would end the running answer.
        const busy = backend.switchBlocker();
        if (busy) return json({ ok: false, error: `Wait for it to finish, or stop it: ${busy}.` });
        if (accountId.startsWith("oauth:")) {
          // Disconnect ONE identity: rows (token blob included) gone; other accounts untouched.
          const idk = accountId.slice("oauth:".length);
          disconnectOauthIdentity(prov.oauthId, idk === "unknown" ? null : idk);
          // P-AUTH.RELOGIN1: removing the last signed-in account is a deliberate sign-out, not a lost login.
          if (!vaultRows().some((r) => r.provider === prov.oauthId && r.credential_type === "oauth" && !r.disabled_cause)) setOauthMemory(forgetOauth(oauthMemory(), [prov.oauthId]));
        } else if (accountId === LEGACY_KEY_ACCOUNT_ID) {
          setKey(prov.env, ""); // the legacy slot IS the env slot
        } else {
          const rec = providerAccounts(prov.id).find((a) => a.id === accountId);
          // Removing the account whose key sits in the live env slot clears that slot too.
          if (rec?.key && (loadSettings().keys ?? {})[prov.env] === rec.key) setKey(prov.env, "");
        }
        removeAccount(prov.id, accountId);
        try { await settingsSaved(); } finally { backend.restartKeepingSession(); } // the credential is gone either way
        return json({ ok: true, data: accountsSnapshot() });
      }
      if (p === "/api/accounts/switch" && req.method === "POST") {
        const b = await readBody<{ providerId?: unknown; accountId?: unknown }>(req);
        const prov = providerById(String(b.providerId ?? ""));
        const accountId = String(b.accountId ?? "");
        if (!prov) return json({ ok: false, error: "unknown provider" });
        const view = (accountsSnapshot()[prov.id] ?? []).find((a) => a.id === accountId);
        if (!view) return json({ ok: false, error: "unknown account" });
        const busy = backend.switchBlocker();
        if (busy) return json({ ok: false, error: `Wait for it to finish, or stop it: ${busy}.` });
        if (view.kind === "oauth") {
          // Stored OAuth outranks an env key in omp, so unparking the identity is sufficient.
          const idk = accountId.slice("oauth:".length);
          activateOauthIdentity(prov.oauthId, idk === "unknown" ? null : idk);
        } else {
          const rec = providerAccounts(prov.id).find((a) => a.id === accountId);
          // The key in the field is kept before this account's key is written over it; if it cannot be, nothing changes.
          if (rec?.key) {
            try { keepSlotKey(prov.id, prov.env, rec.key); }
            catch (e) { return json({ ok: false, error: clientError(e, "the key in use could not be stored first - the account was not switched") }); }
          }
          // A key account only wins once NO active oauth row remains (omp precedence), so park them all.
          parkAllOauth(prov.oauthId);
          if (rec?.key) setKey(prov.env, rec.key); // legacy slot already holds its own key
        }
        setActiveAccount(prov.id, accountId);
        try { await settingsSaved(); } finally { backend.restartKeepingSession(); } // the credential has changed either way
        return json({ ok: true, data: accountsSnapshot() });
      }
      // P-IMG.1 (ADR-0208): "Send to preview" for a chat image. Validate the image through the strict gate,
      // write a self-contained wrapper HTML (image embedded as a data: URI — allowed by the preview frame CSP)
      // into the workspace, and hand back its path. The existing local-file preview pipeline then renders it
      // in the iframe with the markup canvas overlaid, so the user can annotate + screenshot → chat to iterate.
      if (p === "/api/preview/image" && req.method === "POST") {
        const { dataUrl } = await readBody<{ dataUrl?: unknown }>(req);
        const parsed = parseImageDataUrl(typeof dataUrl === "string" ? dataUrl : "");
        if (!parsed) return json({ ok: false, error: "not a valid PNG, JPEG, WebP or GIF image" });
        const html = previewImageHtml(`data:${parsed.mimeType};base64,${parsed.base64}`);
        if (!html) return json({ ok: false, error: "could not render the image for preview" });
        const dir = join(currentWorkspace(), ".omp", "images");
        mkdirSync(dir, { recursive: true });
        const outPath = join(dir, `img_${randomBytes(6).toString("hex")}.html`);
        writeFileSync(outPath, html, "utf8");
        return json({ ok: true, data: { path: outPath } });
      }
      // AskSage gov gateway (ADR-0007)
      if (p === "/api/asksage") {
        if (req.method === "POST") {
          const b = await readBody<{ baseUrl?: unknown; only?: unknown; limit?: unknown; datasets?: unknown; queryModel?: unknown; persona?: unknown }>(req);
          const prev = asksageConfig();
          const judgeBefore = resolveJudgmentProvider(judgmentProvider(), asksageOnly() || managedAsksageOnly()).effective; // P-JEV.1
          setAsksage({
            baseUrl: typeof b.baseUrl === "string" ? b.baseUrl : undefined,
            only: typeof b.only === "boolean" ? b.only : undefined,
            limit: typeof b.limit === "number" ? b.limit : undefined,
            datasets: Array.isArray(b.datasets) ? b.datasets.map(String) : undefined,
            queryModel: typeof b.queryModel === "string" ? b.queryModel : undefined,
            persona: typeof b.persona === "string" ? b.persona : undefined,
          });
          await settingsSaved();
          const next = asksageConfig();
          // The omp child reads datasets/model/persona/base from env at spawn - restart to apply. P-JEV.1: a
          // lockdown flip that changes the judgment pin (auto/typesafe -> llm, or back) restarts too, so a
          // saved TypeSafe key stops receiving judgments the moment the lock goes on, not at the next spawn.
          const judgeAfter = resolveJudgmentProvider(judgmentProvider(), asksageOnly() || managedAsksageOnly()).effective;
          if ((typeof b.baseUrl === "string" && next.base !== prev.base) || (b.datasets !== undefined && next.datasets.join(",") !== prev.datasets.join(",")) || (b.queryModel !== undefined && next.queryModel !== prev.queryModel) || (b.persona !== undefined && next.persona !== prev.persona) || judgeAfter !== judgeBefore) backend.restart();
        }
        const c = asksageConfig();
        return json({ ok: true, data: { configured: c.configured, base: c.base, only: c.only, limit: c.limit, datasets: c.datasets, queryModel: c.queryModel, persona: c.persona } });
      }
      if (p === "/api/asksage/tokens") return json({ ok: true, data: await monthlyTokens() });
      if (p === "/api/asksage/datasets") return json({ ok: true, data: await listDatasets() });
      if (p === "/api/asksage/personas") return json({ ok: true, data: await listPersonas() });
      if (p === "/api/asksage/persona" && req.method === "POST") {
        const { id, clear } = await readBody<{ id?: unknown; clear?: unknown }>(req);
        if (clear) { backend.setPersona(null); return json({ ok: true, data: { cleared: true } }); }
        const personas = (await listPersonas()) ?? [];
        const persona = personas.find((x) => x.id === String(id));
        if (!persona) return json({ ok: false, error: "persona not found" });
        const scan = await scanPersona(persona.text); // SAME scanner as tool calls - fail-closed
        if (!scan.ok) { backend.setPersona(null); return json({ ok: true, data: { applied: false, scan } }); }
        backend.setPersona(wrapPersona(persona.id, persona.text)); // delimited, delivered in the user turn
        return json({ ok: true, data: { applied: true, scan } });
      }
      // P-TRAINER.7 (ADR-0255): the in-app Trainer, driven by the real harness core over trainer.duckdb.
      // State (coverage/domains/gap/question) + games are pure over confirmed units; the answer -> unit
      // distiller is fail-closed on a model + the scanner sidecar (submitAnswer returns distilled:false when
      // absent, never storing unscanned text).
      if (p === "/api/trainer") return json({ ok: true, data: await trainerState() });
      if (p === "/api/trainer/answer" && req.method === "POST") { const b = await readBody<{ text?: unknown }>(req); return json({ ok: true, data: await trainerAnswer(typeof b.text === "string" ? b.text : "") }); }
      if (p === "/api/trainer/games") return json({ ok: true, data: await trainerGames() });
      // P-TRAINER.8: build + activate a coverage pack for ANY role from a name + tasks and/or a pasted
      // Position Description (the PD is the user's own text, parsed as data, never executed).
      if (p === "/api/trainer/role" && req.method === "POST") {
        const b = await readBody<{ role?: unknown; tasks?: unknown; pdText?: unknown; demo?: unknown }>(req);
        // demo:true = the user explicitly picked the labeled WMO sample; seed + activate it (idempotent).
        if (b.demo === true) return json({ ok: true, data: { ok: true, state: await trainerUseDemoPack() } });
        const role = typeof b.role === "string" ? b.role : "";
        const tasks = Array.isArray(b.tasks) ? b.tasks.filter((t): t is string => typeof t === "string") : [];
        const pdText = typeof b.pdText === "string" ? b.pdText : undefined;
        return json({ ok: true, data: await trainerSetRole({ role, tasks, pdText }) });
      }
      if (p === "/api/config") return json({ ok: true, ...(await backend.config(url.searchParams.get("fresh") === "1")) });
      // P-MODELDEF: the user's explicitly-chosen model (sticky default across launches). GET reads it;
      // POST {value} persists it ("" clears). The renderer sets it only on a genuine user pick.
      if (p === "/api/model/chosen") {
        if (req.method === "POST") { const b = await readBody<{ value?: unknown }>(req); setChosenModel(typeof b.value === "string" ? b.value : ""); await settingsSaved(); }
        return json({ ok: true, data: chosenModel() });
      }
      // P-MODEL.2: the LAST model the composer actually ran on, as persisted by the backend's syncModelEnv.
      // Read-only: it is written from omp's reported active model, never from the UI. The renderer needs it
      // because "what was I last using?" and "what did I once click in the picker?" (chosenModel, above)
      // are different questions, and the renderer's boot-time default used to consult only the latter. A
      // user who switched models via the composer and never opened the picker therefore had an empty
      // chosenModel and got re-defaulted to a heuristic pick on every launch, which is the "it keeps
      // going back to Opus 4.8" the user reported.
      if (p === "/api/model/last") return json({ ok: true, data: loadSettings().lastModel ?? "" });
      // Manual "Refresh models": respawn omp so it re-reads the credential vault, then return the
      // fresh model list. Used after connecting a provider (OAuth or key) without relaunching.
      if (p === "/api/config/refresh" && req.method === "POST") { backend.restart(); return json({ ok: true, data: await backend.getConfig() }); }
      if (p === "/api/commands") return json({ ok: true, data: await backend.getCommands() });
      // P-TRIV.3 (ADR-0176): executive Trivia Wire intel news - first-party curated feeds, fetched
      // server-side, scan-gated fail-closed, fail-quiet to [] offline. Audited per fetch (egress events).
      if (p === "/api/intel-news") return json({ ok: true, data: await intelNews() });
      // P-TRIV.4 (ADR-0191): AI re-seed the Trivia Wire. The renderer POSTs the role + opt-in sources; we
      // gather that on-device context, hand it to seedTrivia which SCANS it fail-closed (a finding or a dead
      // scanner drops the whole re-seed - the model is never called), delimits it late, and generates a pack
      // on the user's SELECTED model (throwaway util session, tool-free). Fail-quiet: the caller keeps the seed.
      if (p === "/api/trivia/reseed" && req.method === "POST") {
        const b = await readBody<{ model?: unknown; role?: unknown; sources?: { sessions?: unknown; kg?: unknown; codegraph?: unknown } }>(req);
        const sources = { sessions: !!b.sources?.sessions, kg: !!b.sources?.kg, codegraph: !!b.sources?.codegraph };
        const sessionTitles = sources.sessions ? (await listSessions()).sessions.map((s) => s.title) : [];
        const kgTexts = sources.kg ? await graphTexts() : [];
        const data = await seedTrivia(
          { role: typeof b.role === "string" ? b.role : "developer", sources, model: typeof b.model === "string" ? b.model : "" },
          {
            providers: {
              sessions: () => sessionTitles,
              kg: () => kgTexts,
              code: () => (loadCodeGraph(currentWorkspace())?.nodes ?? []).map((n) => n.name),
            },
            complete: (system, user, m) => backend.complete(system, user, m ? { model: m } : {}),
          },
        );
        return json({ ok: true, data });
      }
      if (p === "/api/skills" && req.method === "POST") {
        const b = await readBody<{ overrides?: unknown }>(req);
        const overrides = normalizeBuiltinSkillOverrides(b.overrides);
        if (JSON.stringify(overrides) === JSON.stringify(builtinSkillOverrides())) return json({ ok: true, data: { changed: false } });
        if (backend.turnStatus()?.running) return Response.json({ ok: false, error: "Stop the active turn before changing native skills." }, { status: 409 });
        const changed = setBuiltinSkillOverrides(overrides);
        if (changed) backend.restart(); // next master/util spawn reloads native discovery
        return json({ ok: true, data: { changed } });
      }
      if (frameTickets && p === "/api/skills/overrides") return json({ ok: true, data: builtinSkillOverrides() });
      if (p === "/api/skills") return json({ ok: true, data: await listSkills() });
      // P-GATE.2 (ADR-0853): program code for omp that LUCID does not use: Main's folder for the Skills view, and a note
      // for each folder with an agent whose set of files the user was not told about. POST: the user saw the note.
      if (p === "/api/left-out") {
        const folders = [...new Set([currentWorkspace(), ...(await (rustLanes ?? fleet).status()).lanes.map((l) => l.cwd)])];
        const found = await Promise.all(folders.map((f) => findLeftOut(f)));
        if (req.method === "POST") { for (const items of found) if (items.length) await leftOutMemory.told(items); return json({ ok: true, data: {} }); }
        const fresh = new Map<string, LeftOut>();
        for (const items of found) if (await leftOutMemory.isNew(items)) for (const x of items) fresh.set(x.path, x);
        return json({ ok: true, data: { items: found[0], note: fresh.size ? leftOutNote([...fresh.values()]) : null } });
      }
      // P-SKILL.1 (ADR-0045): gated drop-import. Each dropped .md is scanned fail-closed; clean ones
      // are written under .omp/skills/<slug>/SKILL.md, flagged ones are held for Security-panel review.
      if (p === "/api/skills/import" && req.method === "POST") {
        const b = await readBody<{ files?: { name?: unknown; content?: unknown }[] }>(req);
        const files = Array.isArray(b.files) ? b.files.slice(0, 20) : []; // cap one drop at 20 files
        const results = [];
        for (const f of files) {
          const content = String(f?.content ?? "");
          if (!content.trim()) { results.push({ ok: false, name: String(f?.name ?? "skill"), reason: "empty file" }); continue; }
          results.push(await importSkill(String(f?.name ?? "skill.md"), content));
        }
        return json({ ok: true, data: { results } });
      }
      // P-SKILL.4 (ADR-0097): the directory's per-skill management menu. All three resolve the skill by
      // NAME through omp's own discovery (never a client-supplied path) and are pathWithin-confined:
      //   inspect — read the SKILL.md body + resource tree as DATA (the renderer delimits it);
      //   rescan  — run the fail-closed gate + record the verdict (dead scanner ⇒ quarantined);
      //   remove  — delete a project/user skill dir; bundled/agents/plugin are refused (immutable).
      if (p === "/api/skills/inspect" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        return json({ ok: true, data: await inspectSkill(String(b.name ?? "")) });
      }
      if (p === "/api/skills/rescan" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        return json({ ok: true, data: await rescanSkill(String(b.name ?? "")) });
      }
      if (p === "/api/skills/remove" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        return json({ ok: true, data: await removeSkill(String(b.name ?? "")) });
      }
      // P-SKILLREG.1 (ADR-0098): the enterprise-registry READER seam. A connector (private add-on) POSTs a
      // fetched, signed skill artifact; the reader verifies its signature, runs it through the fail-closed
      // scan gate, and installs it locally ONLY if both pass \u2014 then it appears as a `registry` directory row.
      // Fail-closed: unsigned / bad-signature / scan-flagged / dead-scanner \u2192 blocked, nothing written.
      if (p === "/api/skills/registry/install" && req.method === "POST") {
        const b = await readBody<{ artifact?: RegistrySkillArtifact }>(req);
        if (!b.artifact) return json({ ok: true, data: { ok: false, name: "", installed: false, stage: "validate", reason: "missing artifact" } });
        return json({ ok: true, data: await installRegistrySkill(b.artifact) });
      }
      // P-SKILL.5 (ADR-0101): Skill Studio. `analyze` gathers the user's recent work into a delimited DATA
      // digest and asks the most-used model for candidate skills; `draft` codifies ONE reviewed candidate
      // through the SAME fail-closed import gate (clean writes to .omp/skills, flagged blocks). Analysis
      // uses backend.complete (the model call) with the digest's model; nothing is written at analyze time.
      if (p === "/api/skill-studio/analyze" && req.method === "POST") {
        const b = await readBody<{ window?: unknown }>(req);
        const window: StudioWindow = b.window === "today" ? "today" : "week";
        const data = await analyzeWork(window, {
          gather: gatherWorkDigest,
          complete: (system, user, model) => backend.complete(system, user, model ? { model } : {}),
        });
        return json({ ok: true, data });
      }
      if (p === "/api/skill-studio/draft" && req.method === "POST") {
        const b = await readBody<{ candidate?: SkillCandidate }>(req);
        const c = b.candidate;
        if (!c || typeof c.name !== "string" || typeof c.description !== "string" || typeof c.body !== "string") {
          return json({ ok: true, data: { ok: false, name: "", reason: "invalid candidate" } });
        }
        return json({ ok: true, data: await codifyCandidate({ name: c.name, description: c.description, body: c.body }) });
      }
      // P-KB.2b (ADR-0099/0100 desktop plumbing): the compiled knowledge base surface. ingest = scan the
      // source + compile (backend.complete, most-used model) + re-scan each derived page, all fail-closed;
      // retrieve = the router (the vector store is not desktop-wired yet, so vector/hybrid return the
      // compiled hits) delimited + cited; graph = pages + links for the force-graph view.
      if (p === "/api/kb/ingest" && req.method === "POST") {
        const b = await readBody<{ sourcePath?: unknown; title?: unknown; text?: unknown }>(req);
        const text = String(b.text ?? "");
        if (!text.trim()) return json({ ok: true, data: { documentId: "", status: "quarantined", pagesCompiled: 0, pagesQuarantined: 0, links: 0, pageIds: [], blocked: [{ stage: "source", reason: "empty document", trustLabel: "quarantined", findings: 0 }] } });
        const model = (await usageLedger()).models[0]?.model;
        const result = await ingestDocument({
          store: await kbStore(),
          scanner: kbScanner(),
          complete: (system, user) => backend.complete(system, user, model ? { model } : {}),
          sourcePath: String(b.sourcePath ?? "document"),
          title: String(b.title ?? "Untitled"),
          text,
          onBlock: (blk) => recordBlock({ tool: "kb_ingest", severity: "high", findings: String(blk.findings), reason: `KB ${blk.stage} blocked${blk.slug ? ` (${blk.slug})` : ""}: ${blk.reason}` }),
        });
        return json({ ok: true, data: result });
      }
      if (p === "/api/kb/retrieve" && req.method === "POST") {
        const b = await readBody<{ query?: unknown; mode?: unknown }>(req);
        const requested: RetrieveMode = b.mode === "vector" || b.mode === "hybrid" ? b.mode : "compiled";
        const store = await kbStore();
        // ADR-0221: auto-upgrade to HYBRID (semantic vectors + lexical compiled) when an embeddings endpoint is
        // configured AND the active KG has embedded chunks; else stay lexical. The knowledge_search tool always
        // asks for "compiled" — this transparently upgrades it when vectors exist, and degrades safely if not.
        const embedder = desktopEmbedder();
        let vector: RetrieveArgs["vector"];
        if (embedder) {
          try {
            const vstore = await knowledgeVectorStore();
            const ds = (await vstore.listDatasets()).find((d) => d.embedding_model === embedder.id && d.dim === embedder.dim);
            if (ds && (await vstore.chunkCount(ds.dataset_id)) > 0) vector = { store: vstore, datasetId: ds.dataset_id, embedder };
          } catch { /* no vector store yet → lexical */ }
        }
        const mode: RetrieveMode = vector ? "hybrid" : (requested === "vector" ? "compiled" : requested);
        return json({ ok: true, data: await retrieveKnowledge({ query: String(b.query ?? ""), mode, compiled: { store }, vector }) });
      }
      // ── P-KG.3: the agent's read/write path into the UNLOCKED personal knowledge graph ──────────────
      // Backs the omp-native `memory_recall` / `memory_retain` tools (harness/omp/knowledge_extension.ts),
      // which POST here through the token'd LUCID_KG_RECALL_URL / LUCID_KG_RETAIN_URL they inherit.
      //
      // Before this, the agent could only SEE the graph as a server-injected <user-profile> preamble and
      // could not write to it at all, so "remember that I prefer X" was a promise the product could not
      // keep. All gating (locked / trust / compartment / shape) lives in the pure agent_kg.ts and is
      // applied by desktop/personal.ts; these routes are transport only and add no policy of their own.
      //
      // FAIL-CLOSED on both sides, and the two failure modes are deliberately DISTINGUISHABLE to the
      // model: a locked vault reports `locked` with a reason, never an empty success on a read (which
      // would read as "the user has told me nothing") and never a silent success on a write (which would
      // teach the model it has memory it does not have).
      if (p === "/api/kg/recall" && req.method === "POST") {
        const b = await readBody<{ query?: unknown; kinds?: unknown; limit?: unknown }>(req);
        return json({ ok: true, data: await recallForAgent({
          query: String(b.query ?? ""),
          ...(Array.isArray(b.kinds) ? { kinds: b.kinds.filter((k): k is string => typeof k === "string") } : {}),
          ...(typeof b.limit === "number" ? { limit: b.limit } : {}),
        }) });
      }
      // The body is passed through UNVALIDATED on purpose: vetAgentWrite is the single validator, and
      // re-deriving the shape here would create a second, drifting copy of that contract. It receives
      // `unknown` and returns either a normalized write or a refusal reason.
      if (p === "/api/kg/retain" && req.method === "POST") {
        return json({ ok: true, data: await retainForAgent(await readBody<unknown>(req)) });
      }
      if (p === "/api/kb/graph") {
        try {
          // Capture identity before awaiting: changing the active KG cannot relabel this snapshot.
          const kgId = url.searchParams.get("kgId") ?? activeKgId();
          if (!kgId || !kgEntry(kgId)) return json({ ok: false, error: "Unknown knowledge graph.", data: null });
          const snapshot = await (await kbStore(kgId)).graphSnapshot();
          return json({ ok: true, data: { kgId, ...snapshot } });
        } catch (e) {
          return json({ ok: false, error: clientError(e, "could not load the knowledge graph"), data: null });
        }
      }
      if (p === "/api/kb/page") {
        try {
          // Detail reads must name the KG that supplied the selected node, never the current active KG.
          const kgId = url.searchParams.get("kgId");
          const pageId = url.searchParams.get("pageId");
          if (!kgId || !pageId) return json({ ok: false, error: "kgId and pageId are required.", data: null });
          if (!kgEntry(kgId)) return json({ ok: false, error: "Unknown knowledge graph.", data: null });
          const page = await (await kbStore(kgId)).getPage(pageId);
          if (!page) return json({ ok: false, error: "Knowledge page not found.", data: null });
          return json({ ok: true, data: page });
        } catch (e) {
          return json({ ok: false, error: clientError(e, "could not load the knowledge page"), data: null });
        }
      }
      // P-KGPACK.2 (ADR-0205): the named-KG picker. list/create/rename/activate over the KG registry
      // (file-per-KG, ADR-0205). Mutations return the refreshed list; a validation error rides on `error`
      // rather than nulling the list, so the picker can toast and still redraw. No trust path here - the
      // registry only maps ids↔files; ingest gating (fail-closed) is unchanged and lives in the pipeline.
      if (p === "/api/kb/list") {
        return json({ ok: true, data: kgListView() });
      }
      // P-KGUI.3 (ADR-0336): page count per KG, for the Personalization stat tiles. Each KG is its OWN
      // DuckDB file, so this costs one open per KG the first time (kbStore caches per kg_id after that).
      // That is exactly why the renderer fetches it AFTER the panel paints and never blocks on it, and why
      // a KG that fails to open is reported as absent rather than as zero: a missing number reads as "not
      // known yet", a fabricated 0 reads as "this graph is empty", and only one of those is honest.
      if (p === "/api/kb/counts") {
        const pages: Record<string, number> = {};
        for (const kg of listKgs()) {
          try { pages[kg.kg_id] = await (await kbStore(kg.kg_id)).pageCount(); }
          catch { /* leave it absent: the tile shows a dash, not a wrong zero */ }
        }
        return json({ ok: true, data: { pages } });
      }
      if (p === "/api/kb/create" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        try { createKg({ name: String(b.name ?? "") }); }
        catch (e) { return json({ ok: true, data: kgListView(clientError(e, "could not load knowledge graphs")) }); }
        return json({ ok: true, data: kgListView() });
      }
      if (p === "/api/kb/rename" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown; name?: unknown }>(req);
        try { renameKg(String(b.kgId ?? ""), String(b.name ?? "")); }
        catch (e) { return json({ ok: true, data: kgListView(clientError(e, "could not load knowledge graphs")) }); }
        return json({ ok: true, data: kgListView() });
      }
      if (p === "/api/kb/activate" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown }>(req);
        try { setActiveKg(String(b.kgId ?? "")); }
        catch (e) { return json({ ok: true, data: kgListView(clientError(e, "could not load knowledge graphs")) }); }
        return json({ ok: true, data: kgListView() });
      }
      // P-KGPACK.3 (ADR-0205): seed a named KG from a folder of AI-vendor conversations or Obsidian markdown.
      // `name` creates + names the KG at ingest ("rename at ingest"); otherwise an explicit `kgId`, else the
      // active KG. Each source is compiled through the SAME fail-closed pipeline (scan source + re-scan every
      // page); blocks are audited via recordBlock. Capped (KB_BATCH_CAP) with the remainder reported skipped.
      if (p === "/api/kb/ingest-batch" && req.method === "POST") {
        // P-KGPACK.6 (ADR-0205): start the seed as a BACKGROUND job and return a jobId immediately (the old
        // synchronous path capped at 50 to avoid hanging the request on hundreds of model calls). No cap now
        // — authoring compiles the WHOLE dataset; the UI polls /status + can /cancel.
        const b = await readBody<{ path?: unknown; name?: unknown; kgId?: unknown }>(req);
        const src = readKbSources(String(b.path ?? ""));
        if (!src.ok) return json({ ok: true, data: { ok: false, error: src.error } });
        let targetId: string, kgName: string;
        try {
          const name = typeof b.name === "string" ? b.name.trim() : "";
          if (name) { const e = createKg({ name, sourceKind: src.scan.kind, provenance: src.scan.vendor ? `import:${src.scan.vendor}` : "import:obsidian" }); targetId = e.kg_id; kgName = e.name; }
          else { targetId = (typeof b.kgId === "string" && b.kgId) ? b.kgId : (activeKgId() ?? ""); kgName = listKgs().find((k) => k.kg_id === targetId)?.name ?? ""; }
        } catch (e) { return json({ ok: true, data: { ok: false, error: clientError(e, "could not create or resolve the knowledge graph") } }); }
        if (!targetId) return json({ ok: true, data: { ok: false, error: "No target knowledge graph." } });
        const model = (await usageLedger()).models[0]?.model;
        const started = startKbIngest({
          kgId: targetId, kgName,
          run: async (onTick, signal) => {
            const result = await ingestSourcesIntoKg({
              store: await kbStore(targetId),
              scanner: kbScanner(),
              // The job's abort signal rides along, so Stop interrupts the in-flight compile call instead
              // of waiting it out (same fix as the chat-history import, ADR-0264).
              complete: (system: string, user: string) => backend.complete(system, user, { ...(model ? { model } : {}), signal }),
              docs: src.scan.docs,
              onProgress: onTick,
              signal,
              onBlock: (blk) => recordBlock({ tool: "kb_ingest", severity: "high", findings: String(blk.findings), reason: `KB ${blk.stage} blocked${blk.slug ? ` (${blk.slug})` : ""}: ${blk.reason}` }),
            });
            // ADR-0221: rebuild the KG's SEMANTIC index from its compiled pages, when an embeddings endpoint is
            // configured. Best-effort: a failure here (or no embedder) leaves the KG lexical-only; never fails
            // the compile job. Same routine as the explicit "re-index" action, so both stay consistent.
            try {
              const embedder = desktopEmbedder();
              if (embedder && !signal?.aborted) await syncVectorIndex(targetId, kgName, embedder);
            } catch (e) { console.error("[EMBED] semantic index skipped:", (e as Error)?.message); }
            return { ...result, kgId: targetId, kgName, kind: src.scan.kind, vendor: src.scan.vendor ?? null };
          },
        });
        return json({ ok: true, data: { ok: started.ok, jobId: started.ok ? started.jobId : undefined, kgId: targetId, kgName, error: started.ok ? undefined : started.error } });
      }
      if (p === "/api/kb/ingest-batch/status" && req.method === "GET")
        return json({ ok: true, data: kbIngestJobStatus(url.searchParams.get("jobId") ?? undefined) });
      if (p === "/api/kb/ingest-batch/cancel" && req.method === "POST") {
        const b = await readBody<{ jobId?: unknown }>(req);
        return json({ ok: true, data: cancelKbIngest(b.jobId == null ? undefined : String(b.jobId)) });
      }
      // P-KGPACK.4 (ADR-0205): author (export) + gated import of .lkgpack KG Packs. Export writes a
      // <slug>.lkgpack dir (db + signed-or-unsigned manifest); import verifies integrity + origin, re-scans
      // every page fail-closed, and installs a read-only, untrusted KG (keystone #2). See desktop/kb_pack.ts.
      if (p === "/api/kb/pack/export" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown; dest?: unknown; author?: unknown; version?: unknown; role?: unknown; description?: unknown }>(req);
        const kgId = String(b.kgId ?? ""), dest = String(b.dest ?? "");
        if (!kgId || !dest) return json({ ok: true, data: { ok: false, error: "kgId and dest are required" } });
        const r = await exportKgPack(kgId, dest, {
          author: typeof b.author === "string" ? b.author : undefined,
          version: typeof b.version === "string" ? b.version : undefined,
          role: typeof b.role === "string" ? b.role : undefined,
          description: typeof b.description === "string" ? b.description : undefined,
          createdAt: new Date().toISOString(),
        });
        return json({ ok: true, data: r });
      }
      if (p === "/api/kb/pack/import" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        const path = String(b.path ?? "");
        if (!path) return json({ ok: true, data: { ok: false, error: "path is required" } });
        // P-KGPACK.7 (ADR-0340): accepts the downloaded .lkgpack.zip, an unzipped .lkgpack folder, or the
        // manifest.json inside one. The picker used to be folder-only, so the delivered zip was unselectable.
        return json({ ok: true, data: await importPackFromPath(path) });
      }
      // P-KGMARKET.4 (ADR-0206): download a signed `.lkgpack.zip` (the entitlement backend's getPackDownload
      // URL) and install it through the SAME gate as a local import (verify + re-scan fail-closed, read-only).
      if (p === "/api/kb/pack/install-from-url" && req.method === "POST") {
        const b = await readBody<{ url?: unknown }>(req);
        const url = String(b.url ?? "");
        if (!url) return json({ ok: true, data: { ok: false, error: "url is required" } });
        return json({ ok: true, data: await installPackFromUrl(url) });
      }
      // KG4 (ADR-0710): the crafting table. UI token only (never AGENT_ROUTES): an agent must not be able to write
      // pages into the user's knowledge graph through it. draft = scan the goal and the documents fail-closed, ask the
      // model for NEW pages linked to the KG's pages, re-scan every page and question (desktop/kgw_draft.ts); nothing
      // is stored until commit, which re-scans every page and stores only the clean ones, untrusted. A drafted or
      // edited draft comes back from the renderer and is re-validated (parseClientDraft) before any use.
      if (p === "/api/kgw/targets" && req.method === "GET") {
        const data: KgwTargets = { active: activeKgId(), kgs: [] };
        for (const kg of listKgs()) {
          let pages: number | null = null;
          try { pages = await (await kbStore(kg.kg_id)).pageCount(); }
          catch { /* left null: "not known", never a wrong zero (same rule as /api/kb/counts) */ }
          data.kgs.push({ kg_id: kg.kg_id, name: kg.name, read_only: kg.read_only, pages });
        }
        return json({ ok: true, data });
      }
      if (p === "/api/kgw/draft" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown; goal?: unknown; attachments?: unknown }>(req);
        const target = kgwTarget(b.kgId);
        if (!target.ok) return json({ ok: false, error: target.error, data: null });
        // P-ATTACH.1 (ADR-0598): the staged documents' text, built and scanned by the same helper as Ask Lucid's files.
        const files = await promptWithAttachments("", b.attachments);
        if (!files.ok) return json({ ok: false, error: files.error, data: null });
        try {
          const existing = await kgwExisting(target.kgId);
          const r = await buildDraft({
            kgId: target.kgId, kgName: target.kgName, goal: typeof b.goal === "string" ? b.goal : "", sources: files.block,
            existing: existing.pages, complete: await kgwComplete(req.signal), scan: kgwScan,
          });
          return r.ok ? json({ ok: true, data: r.draft }) : json({ ok: false, error: r.error, data: null });
        } catch (e) { return json({ ok: false, error: clientError(e, "could not draft the idea"), data: null }); }
      }
      if (p === "/api/kgw/draft/refine" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown; draft?: unknown; instruction?: unknown }>(req);
        const target = kgwTarget(b.kgId);
        if (!target.ok) return json({ ok: false, error: target.error, data: null });
        try {
          const existing = await kgwExisting(target.kgId);
          const draft = parseClientDraft(b.draft, existing.ids);
          if (!draft) return json({ ok: false, error: "That draft could not be read. Start it again.", data: null });
          const r = await refineDraft({
            draft: { ...draft, kgId: target.kgId, kgName: target.kgName }, instruction: typeof b.instruction === "string" ? b.instruction : "",
            existing: existing.pages, complete: await kgwComplete(req.signal), scan: kgwScan,
          });
          return r.ok ? json({ ok: true, data: r.draft }) : json({ ok: false, error: r.error, data: null });
        } catch (e) { return json({ ok: false, error: clientError(e, "could not refine the draft"), data: null }); }
      }
      if (p === "/api/kgw/draft/commit" && req.method === "POST") {
        const b = await readBody<{ kgId?: unknown; draft?: unknown }>(req);
        const target = kgwTarget(b.kgId);
        if (!target.ok) return json({ ok: false, error: target.error, data: null });
        try {
          const existing = await kgwExisting(target.kgId);
          const draft = parseClientDraft(b.draft, existing.ids);
          if (!draft) return json({ ok: false, error: "That draft could not be read. Start it again.", data: null });
          const r = await commitDraft({ store: await kbStore(target.kgId), draft, existingIds: existing.ids, scan: kgwScan });
          if (!r.ok) return json({ ok: false, error: r.error, data: null });
          // ADR-0221: rebuild the KG's semantic index the way /api/kb/ingest-batch does, when an embeddings endpoint is
          // configured. Best-effort and off the request: the pages are stored either way, and a failure leaves the KG
          // lexical-only until the next index.
          try {
            const embedder = desktopEmbedder();
            if (embedder) void syncVectorIndex(target.kgId, target.kgName, embedder).catch((e) => console.error("[EMBED] semantic index skipped:", (e as Error)?.message));
          } catch (e) { console.error("[EMBED] semantic index skipped:", (e as Error)?.message); }
          const data: KgwCommitView = { pageIds: r.pageIds, links: r.links, quarantined: r.quarantined, kgId: target.kgId, kgName: target.kgName };
          return json({ ok: true, data });
        } catch (e) { return json({ ok: false, error: clientError(e, "could not add the draft"), data: null }); }
      }
      // KG5/KG7: the Knowledge World's images and music (desktop/kgw_assets.ts, ~/.omp/kgw/assets). UI token only (never
      // AGENT_ROUTES): an agent must not fill or empty the user's world. Upload takes the raw file bytes on a JSON content
      // type (the origin guard admits only that on a POST; the /api/worlds/import convention) with the name, kind and
      // origin in headers. The type comes from the bytes alone; svg, html and anything unrecognized is refused.
      if (p === "/api/kgw/asset" && req.method === "POST") {
        const kind = req.headers.get("x-kgw-kind");
        if (kind !== "image" && kind !== "audio") return json({ ok: false, error: "Say whether this is an image or audio.", data: null });
        const cap = kind === "image" ? KGW_ASSET_LIMITS.imageBytes : KGW_ASSET_LIMITS.audioBytes;
        if (Number(req.headers.get("content-length") ?? "0") > cap) return json({ ok: false, error: `That ${kind} is over the ${Math.round(cap / (1024 * 1024))} MB limit.`, data: null });
        let name = "";
        try { name = decodeURIComponent(req.headers.get("x-lucid-filename") ?? ""); } catch { /* the store names it by kind */ }
        const origin = req.headers.get("x-kgw-origin");
        const r = storeAsset({ kind, name, data: new Uint8Array(await req.arrayBuffer()), origin: origin === "painted" ? "painted" : "upload" });
        return r.ok ? json({ ok: true, data: { asset: r.asset } }) : json({ ok: false, error: r.error, data: null });
      }
      if (p === "/api/kgw/assets" && req.method === "GET") {
        const kind = url.searchParams.get("kind");
        return json({ ok: true, data: { assets: listAssets(kind === "image" || kind === "audio" ? kind : undefined) } });
      }
      // An <img>/<audio> src cannot set a header, so this GET also takes the UI token as ?t= (QUERY_TOKEN_ROUTES, and
      // left out of AGENT_ROUTES). The bytes are re-sniffed on every read and served with the sniffed type, never
      // sniffable as anything else, and never able to run script.
      if (p === "/api/kgw/asset" && req.method === "GET") {
        const a = readAsset(url.searchParams.get("id") ?? "");
        if (!a) return new Response("not found", { status: 404, headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store", "x-content-type-options": "nosniff" } });
        return new Response(a.data, { headers: { "content-type": a.mime, "x-content-type-options": "nosniff", "content-security-policy": "default-src 'none'", "cache-control": "private, max-age=3600" } });
      }
      if (p === "/api/kgw/asset/remove" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const removed = removeAsset(typeof b.id === "string" ? b.id : "");
        return removed ? json({ ok: true, data: { removed } }) : json({ ok: false, error: "That image or song is not in the world.", data: null });
      }
      // KG7: compose background music with ElevenLabs Music and keep it as an audio asset (origin elevenlabs-music). The
      // prompt leaves the machine, so it is bounded, refused under CUI lockdown (audited, like /api/tts/speak) and
      // scanned fail-closed before anything is sent.
      if (p === "/api/kgw/music" && req.method === "POST") {
        srv.timeout(req, 0); // a three-minute track can take longer to compose than the 60 s idle limit
        const b = await readBody<{ prompt?: unknown; seconds?: unknown; instrumental?: unknown }>(req);
        const prompt = typeof b.prompt === "string" ? b.prompt.trim() : "";
        if (!prompt) return json({ ok: false, error: "Describe the music first.", data: null });
        if (prompt.length > 600) return json({ ok: false, error: "Keep the music description under 600 characters.", data: null });
        const key = process.env.ELEVENLABS_API_KEY;
        if (!key) return json({ ok: false, error: "Music needs your ElevenLabs API key. Add it in Settings \u2192 Voice.", data: null });
        const locked = voiceLockdownRefusal("music", "elevenlabs", voiceSettings());
        if (locked) return json({ ok: false, error: locked, data: null });
        let scan: { block: boolean; reason: string };
        try { const d = await scanAndDecide(agentScanner(), prompt); scan = { block: d.block, reason: d.reason }; } catch { scan = { block: true, reason: "fail-closed: the scan could not run" }; }
        if (scan.block) {
          emitSecurityEvent({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "kgw-music", reason: (scan.reason || "blocked").slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
          return json({ ok: false, error: `The music description was blocked by the security scan: ${scan.reason || "blocked"}`.slice(0, 400), data: null });
        }
        const seconds = Number(b.seconds);
        try {
          const out = await elevenLabsMusic({ apiKey: key, prompt, lengthMs: (Number.isFinite(seconds) ? seconds : 30) * 1000, instrumental: b.instrumental === true });
          const r = storeAsset({ kind: "audio", name: `${prompt.slice(0, 60)}.mp3`, data: out.audio, origin: "elevenlabs-music" });
          return r.ok ? json({ ok: true, data: { asset: r.asset } }) : json({ ok: false, error: r.error, data: null });
        } catch (e) { return json({ ok: false, error: clientError(e, "ElevenLabs could not compose that music. Check the key and your plan in Settings \u2192 Voice."), data: null }); }
      }
      // KG8: a chat export uploaded from the browser build, which has no path to hand /api/kb/ingest-batch. The raw
      // bytes (.zip or .json, 120 MB at most, under the engine's request limit) stream to ~/.omp/kgw/imports/<random>.<ext>;
      // the reply is that path. A larger export goes through the desktop app, which hands the ingest its path.
      if (p === "/api/kgw/chat-file" && req.method === "POST") {
        srv.timeout(req, 0); // a hundred MB from a slow disk can outlast the idle limit
        if (Number(req.headers.get("content-length") ?? "0") > KGW_CHAT_FILE_MAX_BYTES) return json({ ok: false, error: "That export is over the 120 MB the browser can send. Open it from the LUCID desktop app instead.", data: null });
        let filename = "";
        try { filename = decodeURIComponent(req.headers.get("x-lucid-filename") ?? ""); } catch { /* refused as neither .zip nor .json */ }
        const r = await saveChatUpload(req.body, filename);
        return r.ok ? json({ ok: true, data: { path: r.path } }) : json({ ok: false, error: r.error, data: null });
      }
      // KG11 (ADR-0716): grooming while a lure or rod is forged. UI token only (never AGENT_ROUTES): an agent must not
      // start a pass over the user's files or write into their graphs through it. Start validates the request, refuses
      // an unknown or read-only target, a second groom, and a web page under CUI lockdown, resolves the source and
      // returns a jobId at once (desktop/kgw_groom_job.ts); the world polls status, may cancel, reads the result, and
      // commit stores only the accepted ids (desktop/kgw_groom.ts commitGroom), facts through the personal store.
      if (p === "/api/kgw/groom" && req.method === "POST") {
        const start = parseGroomStart(await readBody<unknown>(req));
        if ("error" in start) return json({ ok: false, error: start.error, data: null });
        const target = kgwTarget(start.kgId);
        if (!target.ok) return json({ ok: false, error: target.error, data: null });
        if (groomRunning()) return json({ ok: false, error: "Lucid is already grooming. Let it finish, or cancel it first.", data: null });
        if (start.source.kind === "url") {
          const locked = groomUrlLockdown(start.source.url);
          if (locked) return json({ ok: false, error: locked, data: null });
        }
        try {
          const src = await resolveGroomSource(start.source, GROOM_DOCS[start.depth], groomSourceDeps());
          if (!src.ok) return json({ ok: false, error: src.error, data: null });
          const store = await kbStore(target.kgId);
          const pages = await store.listPages();
          const links = await store.listLinks();
          const model = (await usageLedger()).models[0]?.model; // the model /api/kgw/draft uses
          const r = startGroom({
            kgId: target.kgId, kgName: target.kgName, source: src.label,
            run: {
              docs: src.docs,
              index: existingPagesFrom(pages, links).slice(0, GROOM_INDEX_MAX).map((pg) => ({ id: pg.page_id, title: pg.title })),
              existingPairs: new Set(links.map((l) => groomPairKey(l.from_page_id, l.to_page_id))),
              scan: groomScan,
              complete: (system, user, signal) => backend.complete(system, user, { ...(model ? { model } : {}), signal }),
            },
          });
          return r.ok ? json({ ok: true, data: { jobId: r.jobId } }) : json({ ok: false, error: r.error, data: null });
        } catch (e) { return json({ ok: false, error: clientError(e, "could not start grooming"), data: null }); }
      }
      if (p === "/api/kgw/groom/status" && req.method === "GET") return json({ ok: true, data: groomStatus(url.searchParams.get("job") ?? "") });
      if (p === "/api/kgw/groom/cancel" && req.method === "POST") {
        const b = await readBody<{ jobId?: unknown }>(req);
        return json({ ok: true, data: groomCancel(typeof b.jobId === "string" ? b.jobId : "") });
      }
      if (p === "/api/kgw/groom/result" && req.method === "GET") return json({ ok: true, data: groomResult(url.searchParams.get("job") ?? "") });
      if (p === "/api/kgw/groom/active" && req.method === "GET") return json({ ok: true, data: groomActive() });
      if (p === "/api/kgw/groom/commit" && req.method === "POST") {
        const b = await readBody<{ jobId?: unknown; accept?: unknown }>(req);
        const jobId = typeof b.jobId === "string" ? b.jobId : "";
        const proposals = groomResult(jobId);
        if (!proposals) return json({ ok: false, error: "Those finds are gone (they are kept for 24 hours). Groom again for new ones.", data: null });
        const target = kgwTarget(proposals.kgId);
        if (!target.ok) return json({ ok: false, error: target.error, data: null });
        const accept = Array.isArray(b.accept) ? b.accept.filter((a): a is string => typeof a === "string").slice(0, 5000) : [];
        try {
          const store = await kbStore(target.kgId);
          const pages = await store.listPages();
          const links = await store.listLinks();
          const r = await commitGroom({
            proposals, accept, store,
            existingIds: new Set(pages.map((pg) => pg.page_id)),
            existingPairs: new Set(links.map((l) => groomPairKey(l.from_page_id, l.to_page_id))),
            scan: groomScan, facts: { ready: groomReady, write: groomWrite },
          });
          if (!r.ok) return json({ ok: false, error: r.error, data: null });
          dropGroomJob(jobId); // unaccepted proposals are dropped with the job
          // ADR-0221: rebuild the KG's semantic index the way /api/kgw/draft/commit does. Best-effort and off the request.
          if (r.view.pages || r.view.links) {
            try {
              const embedder = desktopEmbedder();
              if (embedder) void syncVectorIndex(target.kgId, target.kgName, embedder).catch((e) => console.error("[EMBED] semantic index skipped:", (e as Error)?.message));
            } catch (e) { console.error("[EMBED] semantic index skipped:", (e as Error)?.message); }
          }
          return json({ ok: true, data: r.view });
        } catch (e) { return json({ ok: false, error: clientError(e, "could not add the chosen finds"), data: null }); }
      }
      // KG5: the /api/system load verdict alone, for the world's cheap polling (same 5 s memo, no process list sent).
      if (p === "/api/kgw/system" && req.method === "GET") {
        const d = await systemResources(false);
        return json({ ok: true, data: { level: d.verdict.level, cpuBusyPct: d.snap.cpuBusyPct, memFreeMB: d.snap.memFreeMB } });
      }
      // P-PLUGINS.2 (ADR-0462): `.lplugin` plugins. Install runs every gate fail-closed (download, manifest,
      // hash, signature, authenticode, scan; desktop/plugins/install.ts) and stops a running copy before the
      // version pointer moves; start/stop drive desktop/plugins/runtime.ts; uninstall keeps the data dir
      // unless keepData is explicitly false.
      // ADR-0541: `offered` is what this build ships in <resources>/addons (desktop/addons in a dev run), listed
      // so the card can say Install or Not in this build. Nothing there installs until install-offered.
      if (p === "/api/plugins" && req.method === "GET") {
        const offered = readOfferedAddons(ADDONS_DIR).map((a) => ({ id: a.id, version: a.version }));
        return json({ ok: true, data: { plugins: plugins.list(), offered } });
      }
      if (p === "/api/plugins/license" && req.method === "GET") return json({ ok: true, data: readPluginLicense(url.searchParams.get("id") ?? "") });
      // P-WORLDS.HEAL1: every purchase the install ledger records against the disk (ok / missing / broken), the ids
      // that need restoring and the reinstalls from backup since start; restore heals one id (or, with none, all)
      // from its backup through every install gate. Both wait for a heal pass in flight.
      if (p === "/api/plugins/health" && req.method === "GET") {
        srv.timeout(req, 0); // the startup pass may be re-scanning a restored package
        return json({ ok: true, data: await pluginHealer.health() });
      }
      if (p === "/api/plugins/restore" && req.method === "POST") {
        srv.timeout(req, 0);
        const b = await readBody<{ id?: unknown }>(req);
        return json({ ok: true, data: await pluginHealer.restore(typeof b.id === "string" && b.id ? b.id : undefined) });
      }
      if (p === "/api/plugins/install-from-url" && req.method === "POST") {
        srv.timeout(req, 0); // a large package (download + per-file scan) can outlast the 60 s idle limit
        const b = await readBody<{ url?: unknown; expectId?: unknown }>(req);
        const r = await installPluginFromUrl(String(b.url ?? ""), String(b.expectId ?? ""), { beforeSwitch: async (id) => { await plugins.stop(id); } });
        return json({ ok: true, data: r.ok ? { ok: true, id: r.id, version: r.version } : r });
      }
      // P-PLUGINS.7 (ADR-0505): a private install from a .lplugin.zip the user picked. inspect-file reads it
      // and installs nothing; install-file installs exactly the bytes the user reviewed (sha256) and, when
      // unsigned, only with acceptUnsigned. Same gates and runtime as a store install.
      if (p === "/api/plugins/inspect-file" && req.method === "POST") {
        srv.timeout(req, 0);
        const b = await readBody<{ path?: unknown }>(req);
        return json({ ok: true, data: inspectPluginFile(String(b.path ?? "")) });
      }
      if (p === "/api/plugins/install-file" && req.method === "POST") {
        srv.timeout(req, 0);
        const b = await readBody<{ path?: unknown; sha256?: unknown; acceptUnsigned?: unknown }>(req);
        const r = await installPluginFile(String(b.path ?? ""), { sha256: String(b.sha256 ?? ""), acceptUnsigned: b.acceptUnsigned === true }, { beforeSwitch: async (id) => { await plugins.stop(id); } });
        return json({ ok: true, data: r.ok ? { ok: true, id: r.id, version: r.version, signed: r.signed } : r });
      }
      // ADR-0541: install an add-on this build offers (the user pressed Install on its card). Only an id the
      // addons index names, only the bytes its sha256 names, signed, through the private-install gates.
      if (p === "/api/plugins/install-offered" && req.method === "POST") {
        srv.timeout(req, 0);
        const b = await readBody<{ id?: unknown }>(req);
        const r = await installOfferedPlugin(String(b.id ?? ""), ADDONS_DIR, { beforeSwitch: async (id) => { await plugins.stop(id); } });
        return json({ ok: true, data: r.ok ? { ok: true, id: r.id, version: r.version, signed: r.signed } : r });
      }
      if (p === "/api/plugins/start" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const id = String(b.id ?? "");
        const started = await plugins.start(id);
        // ADR-0514: the hub plugin's panel opens only with a one-time bootstrap secret it minted for this engine,
        // framed by nothing but this window's origin. ADR-0543: the IDE opens it top level in its own window.
        if (started.ok && id === REMOTE_SPOKES_PLUGIN) return json({ ok: true, data: await remoteSpokesPanelUrl(remoteSpokesDeps, `http://127.0.0.1:${ENGINE_PORT}`) });
        return json({ ok: true, data: started });
      }
      // ADR-0546: these are the USER's stop and uninstall, so the plugin also stays stopped at the next launch.
      if (p === "/api/plugins/stop" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        return json({ ok: true, data: await plugins.stop(String(b.id ?? ""), { byUser: true }) });
      }
      if (p === "/api/plugins/uninstall" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; keepData?: unknown }>(req);
        return json({ ok: true, data: await plugins.uninstall(String(b.id ?? ""), b.keepData !== false) });
      }
      // ADR-0648 (Lucid Agent Worlds): installed `.lplugin` packages of kind "world". The list names each world's
      // same-origin module URL; import installs a SIGNED world file (kind world + signature mandatory, then every
      // store gate) from the raw package bytes, sent with a JSON content type because the origin guard admits only
      // that on a POST (the CAD inspect convention); export hands back the kept original signed bytes.
      if (p === "/api/worlds" && req.method === "GET") return json({ ok: true, data: { worlds: listInstalledWorlds() } });
      if (p === "/api/worlds/import" && req.method === "POST") {
        srv.timeout(req, 0); // the per-file scan of a large world can outlast the 60 s idle limit
        if (Number(req.headers.get("content-length") ?? "0") > MAX_PLUGIN_PACKAGE_BYTES) return json({ ok: false, error: "that world package is over the size limit" });
        let filename = "";
        try { filename = decodeURIComponent(req.headers.get("x-lucid-filename") ?? ""); } catch { /* refused as not a .zip */ }
        const r = await installWorldBytes(Buffer.from(await req.arrayBuffer()), filename);
        return json(r.ok ? { ok: true, data: { world: r.world } } : { ok: false, error: r.reason });
      }
      if (p === "/api/worlds/export" && req.method === "GET") {
        const r = exportWorld(url.searchParams.get("id") ?? "");
        if (!r.ok) return json({ ok: false, error: r.error });
        return new Response(r.bytes, { headers: { "content-type": "application/zip", "content-disposition": `attachment; filename="${r.name}"`, "cache-control": "no-store", "x-content-type-options": "nosniff" } });
      }
      if (p === "/api/worlds/uninstall" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const id = String(b.id ?? "");
        if (readInstalled(id)?.manifest.kind !== "world") return json({ ok: true, data: { ok: false, error: "that world is not installed" } });
        return json({ ok: true, data: await plugins.uninstall(id, false) });
      }
      // P-WORLDS.UPDATE1 (ADR-0685): which purchased-world updates were already announced ("<id>@<version>"), kept in
      // the engine settings so a port-rolled launch (a new renderer origin, an empty localStorage) never re-announces.
      // UI token only (not in AGENT_ROUTES); POST replaces the list, sanitized and bounded.
      if (p === "/api/worlds/update-notices") {
        if (req.method === "POST") {
          const b = await readBody<{ announced?: unknown }>(req);
          return json({ ok: true, data: { announced: setWorldUpdatesAnnounced(b.announced) } });
        }
        return json({ ok: true, data: { announced: worldUpdatesAnnounced() } });
      }
      // P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698): renderer preferences (ui_pref_keys.ts), kept in the engine
      // settings so a port-rolled launch (a new renderer origin, an empty localStorage) keeps Visualize's choices, the
      // first-run toasts already seen, Lucid's suggestion memory and the special theme. UI token only (not in
      // AGENT_ROUTES). POST sets one known key (`value` null removes it); anything else is a 400.
      if (p === "/api/ui/prefs") {
        if (req.method === "POST") {
          const b = await readBody<{ key?: unknown; value?: unknown }>(req);
          const prefs = setUiPref(b.key, b.value ?? null);
          return prefs ? json({ ok: true, data: { prefs } }) : Response.json({ ok: false, error: "unknown preference or malformed value" }, { status: 400 });
        }
        return json({ ok: true, data: { prefs: uiPrefs() } });
      }
      // ADR-0653 (P-WORLDS.BUILD1): a world build's HTML artifact passes the in-process gate (shape, then the scanner,
      // FAIL-CLOSED) before the Visualize popup may show it; a pass is held under a random id and served only as the
      // sandboxed frame below (its own CSP, the artifact in a srcdoc child). A block is audited and never stored.
      if (p === "/api/viz/artifact" && req.method === "POST") {
        const b = await readBody<{ html?: unknown }>(req);
        const v = await gateVizArtifact(b.html, async (text) => { const d = await scanAndDecideLarge(agentScanner(), text); return { block: d.block, reason: d.reason }; });
        if (!v.ok) {
          emitSecurityEvent({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "viz_artifact", reason: v.reason.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
          return json({ ok: true, data: { ok: false, reason: v.reason, trust: "quarantined" } });
        }
        return json({ ok: true, data: { ok: true, id: vizArtifacts.put(b.html as string), trust: "untrusted" } });
      }
      if (p === "/api/viz/artifact/discard" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        return json({ ok: true, data: { dropped: vizArtifacts.drop(String(b.id ?? "")) } });
      }
      if (p === "/api/viz/artifact/frame" && req.method === "GET") {
        const html = vizArtifacts.get(url.searchParams.get("id") ?? "");
        return new Response(html === null ? ARTIFACT_GONE_DOC : artifactFrameDoc(html), { status: html === null ? 404 : 200, headers: artifactFrameHeaders() });
      }
      // A world's files, served like /app.js: no token (a dynamic import() cannot send a header), behind the loopback
      // bind and the Host gate. Only the current version of an installed world, only files its signed manifest lists.
      if (p.startsWith("/worlds/") && (req.method === "GET" || req.method === "HEAD")) {
        const asset = resolveWorldAsset(p);
        if (!asset) return new Response("not found", { status: 404, headers: { "cache-control": "no-cache" } });
        return new Response(Bun.file(asset.file), { headers: { "content-type": asset.contentType, "cache-control": "no-cache", "x-content-type-options": "nosniff" } });
      }
      // ADR-0542: the notice for the last dev-to-release cleanup, shown once; ack marks it seen.
      if (p === "/api/release-cleanup" && req.method === "GET") return json({ ok: true, data: pendingReleaseCleanup() });
      if (p === "/api/release-cleanup/ack" && req.method === "POST") return json({ ok: true, data: acknowledgeReleaseCleanup() });
      // P-SKILLREG.2 (ADR-0102): the PUBLISH seam. Reads a codified skill's SKILL.md and publishes it as a
      // versioned artifact to the configured targets (fail-safe fan-out). Public ships the LOCAL publisher;
      // a declared remote with no registered publisher is a clean no-op. Publishing establishes NO trust:
      // the signature + scan gate still run on the READ side (P-SKILLREG.1) before anything installs.
      if (p === "/api/skills/publish" && req.method === "POST") {
        const b = await readBody<{ name?: unknown; version?: unknown; targets?: unknown }>(req);
        const insp = await inspectSkill(String(b.name ?? ""));
        if (!insp.ok || !insp.body) return json({ ok: true, data: { ok: false, receipts: [], reason: insp.reason ?? "skill not found or empty" } });
        const version = typeof b.version === "string" && b.version ? b.version : "1.0.0";
        const targets = Array.isArray(b.targets) ? b.targets.filter((t): t is string => typeof t === "string") : undefined;
        const dispatcher = new PublishDispatcher();
        dispatcher.setPublishers(publishersFor());
        const receipts = await dispatcher.publish(buildSkillArtifact({ name: insp.name, version, content: insp.body }), targets);
        return json({ ok: true, data: { ok: receipts.some((r) => r.ok), receipts } });
      }
      // P-CMD.1 (ADR-0146): user-authored "/" slash commands. GET = list stored commands; POST = create one
      // (validate → secret-scan → Unicode-scan, all fail-closed → persist). The delete route removes one.
      if (p === "/api/usercommand" && req.method === "GET") return json({ ok: true, data: listUserCommands() });
      if (p === "/api/usercommand" && req.method === "POST") {
        const b = await readBody<{ command?: unknown }>(req);
        return json({ ok: true, data: await createUserCommand(b.command) });
      }
      if (p === "/api/usercommand/delete" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        return json({ ok: true, data: { deleted: deleteUserCommand(String(b.name ?? "")) } });
      }
      if (p === "/api/headroom") {
        if (req.method === "POST") { const b = await readBody<{ enabled?: unknown }>(req); return json({ ok: true, data: await setHeadroomEnabled(!!b.enabled) }); }
        return json({ ok: true, data: headroomStatus() });
      }
      // Personalization knowledge graph (ADR-0010 P9.1 / ADR-0012). Passphrase custody;
      // the passphrase never leaves this handler and is never persisted.
      if (p === "/api/personal") return json({ ok: true, data: personalStatus() });
      if (p === "/api/personal/enable" && req.method === "POST") { const b = await readBody<{ enabled?: unknown }>(req); enablePersonal(!!b.enabled); await settingsSaved(); return json({ ok: true, data: personalStatus() }); }
      if (p === "/api/personal/ai-extract" && req.method === "POST") { const b = await readBody<{ enabled?: unknown }>(req); setPersonalAiExtract(!!b.enabled); await settingsSaved(); return json({ ok: true, data: personalStatus() }); }
      if (p === "/api/personal/setup" && req.method === "POST") { const b = await readBody<{ passphrase?: unknown }>(req); return json({ ok: true, data: setupPersonal(String(b.passphrase ?? "")) }); }
      if (p === "/api/personal/unlock" && req.method === "POST") { const b = await readBody<{ passphrase?: unknown }>(req); return json({ ok: true, data: unlockPersonal(String(b.passphrase ?? "")) }); }
      // P-KGBIO.1 (ADR-0454): the desktop main process hands over the DEK a Windows Hello / Touch ID check released.
      if (p === "/api/personal/unlock-key" && req.method === "POST") { const b = await readBody<{ dek?: unknown }>(req); return json({ ok: true, data: unlockPersonalWithKey(String(b.dek ?? "")) }); }
      // P-KGPASS.1 (ADR-0455): change the main or CUI store's passphrase (a DEK re-wrap; both passphrases stay in this handler).
      if (p === "/api/personal/passphrase" && req.method === "POST") { const b = await readBody<{ which?: unknown; current?: unknown; next?: unknown }>(req); return json({ ok: true, data: changePersonalPassphrase(b.which === "cui" ? "cui" : "main", String(b.current ?? ""), String(b.next ?? "")) }); }
      if (p === "/api/personal/lock" && req.method === "POST") return json({ ok: true, data: lockPersonal() });
      if (p === "/api/personal/scope" && req.method === "POST") { const b = await readBody<{ scope?: unknown }>(req); setScope(String(b.scope ?? "personal") as any); await settingsSaved(); return json({ ok: true, data: personalStatus() }); }
      // P9.5a: the isolated CUI store has its OWN setup/unlock/lock (separate file + passphrase).
      if (p === "/api/personal/cui/setup" && req.method === "POST") { const b = await readBody<{ passphrase?: unknown }>(req); return json({ ok: true, data: setupCui(String(b.passphrase ?? "")) }); }
      if (p === "/api/personal/cui/unlock" && req.method === "POST") { const b = await readBody<{ passphrase?: unknown }>(req); return json({ ok: true, data: unlockCui(String(b.passphrase ?? "")) }); }
      if (p === "/api/personal/cui/lock" && req.method === "POST") return json({ ok: true, data: lockCui() });
      // P9.5b: audited migration (move legacy cui out of the main store) + records destruction.
      if (p === "/api/personal/cui/migrate" && req.method === "POST") return json({ ok: true, data: migrateCuiIntoStore() });
      if (p === "/api/personal/cui/destroy" && req.method === "POST") return json({ ok: true, data: destroyCui() });
      if (p === "/api/personal/graph") return json({ ok: true, data: personalGraph((url.searchParams.get("scope") ?? undefined) as any) });
      if (p === "/api/personal/forget" && req.method === "POST") { const b = await readBody<{ factId?: unknown }>(req); return json({ ok: true, data: forgetFact(String(b.factId ?? "")) }); }
      // P-KG-REL.1 (ADR-0075): user-authored relationship between two existing, visible nodes. First-party
      // (not external content) → no scanner; relateEntities validates both nodes + sanitizes the label.
      if (p === "/api/personal/relate" && req.method === "POST") { const b = await readBody<{ from?: unknown; to?: unknown; relation?: unknown }>(req); return json({ ok: true, data: relateEntities(String(b.from ?? ""), String(b.to ?? ""), b.relation == null ? undefined : String(b.relation)) }); }
      if (p === "/api/personal/unrelate" && req.method === "POST") { const b = await readBody<{ from?: unknown; to?: unknown; relation?: unknown }>(req); return json({ ok: true, data: unrelateEntities(String(b.from ?? ""), String(b.to ?? ""), b.relation == null ? undefined : String(b.relation)) }); } // P-KG-REL.3
      // P9.7: import a ChatGPT / Claude / Gemini export (folder, .json, or .zip). Every imported
      // user message is scanned by the fail-closed gate first. `model:true` runs the richer LLM
      // extractor via a throwaway omp completion (capped); otherwise the offline heuristic.
      if (p === "/api/personal/import" && req.method === "POST") {
        // P-KG-INGEST.1 (ADR-0076): start the import as a BACKGROUND job and return a jobId immediately,
        // so the request never blocks the app for ~25 minutes. The renderer polls /status + can /cancel.
        const b = await readBody<{ model?: unknown; path?: unknown; vendor?: ImportVendor }>(req);
        const path = String(b.path ?? ""), vendor = b.vendor;
        // The extractor's signal is the JOB's abort signal, so Stop interrupts the in-flight model call
        // instead of waiting for it (P-KG-INGEST.5, ADR-0264).
        const complete: CompleteFn | undefined = b.model
          ? (system, user, o) => backend.complete(system, user, { signal: o?.signal })
          : undefined;
        const started = startImport({
          vendor: typeof vendor === "string" ? vendor : undefined,
          run: (onProgress, signal) => importChatExport(path, { vendorHint: vendor, complete, onProgress, signal }),
        });
        return json({ ok: true, data: started });
      }
      if (p === "/api/personal/import/status" && req.method === "GET")
        return json({ ok: true, data: importJobStatus(url.searchParams.get("jobId") ?? undefined) });
      if (p === "/api/personal/import/cancel" && req.method === "POST") {
        const b = await readBody<{ jobId?: unknown }>(req);
        return json({ ok: true, data: cancelImport(b.jobId == null ? undefined : String(b.jobId)) });
      }
      // P-IMP.2 (ADR-0035): read-only pre-import estimate (message + char counts) so the renderer can
      // warn about AI-mode token cost + runtime before the capped, paid model extraction runs.
      if (p === "/api/personal/import/estimate" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        return json({ ok: true, data: await estimateChatExport(String(b.path ?? "")) });
      }
      // UI token only. A closed lane must never fall back to Main's copy of the file.
      if ((p === "/api/chat/file-link" && req.method === "POST") || (p === "/api/chat/media" && req.method === "GET")) {
        const body = req.method === "POST" ? await readBody<{ href?: unknown; laneId?: unknown }>(req) : null;
        const laneId = body ? body.laneId : url.searchParams.get("laneId") ?? undefined;
        const root = laneId === undefined ? currentWorkspace() : (rustLanes ?? fleet).sessionsView().find(s => s.id === laneId)?.cwd;
        if (!body) return chatMediaResponse(root, url, req.headers.get("range"));
        return json({ ok: true, data: await resolveChatLink(root, String(body.href ?? "")) });
      }
      // P-IDE.5 (ADR-0036): gated read/write for the in-app code editor. Reads + writes are confined to
      // the workspace; saves pass through the fail-closed scanner gate before anything touches disk.
      if (p === "/api/editor/file" && req.method === "POST") {
        const b = await readBody<{ path?: unknown }>(req);
        return json({ ok: true, data: readEditorFile(String(b.path ?? "")) });
      }
      if (p === "/api/editor/save" && req.method === "POST") {
        const b = await readBody<{ path?: unknown; content?: unknown; baseSha?: unknown; overwrite?: unknown }>(req);
        return json({ ok: true, data: await saveEditorFile({ path: String(b.path ?? ""), content: String(b.content ?? ""), baseSha: b.baseSha != null ? String(b.baseSha) : undefined, overwrite: !!b.overwrite }) });
      }
      // P9.4: audited decrypt→export. Vault excludes CUI unless explicitly listed; the
      // CUI archive is a separate, loud, NARA-aligned records-management path.
      if (p === "/api/personal/vault" && req.method === "POST") {
        const b = await readBody<{ scopes?: unknown; dest?: unknown; reviewer?: unknown }>(req);
        const scopes = Array.isArray(b.scopes) ? b.scopes.map(String).filter((x: string) => x === "personal" || x === "work" || x === "cui") : undefined;
        return json({ ok: true, data: exportVault({ scopes, dest: typeof b.dest === "string" ? b.dest : undefined, reviewer: typeof b.reviewer === "string" ? b.reviewer : undefined }) });
      }
      if (p === "/api/personal/cui-archive" && req.method === "POST") {
        const b = await readBody<{ dest?: unknown; reviewer?: unknown; designation?: CuiDesignation }>(req);
        return json({ ok: true, data: exportCuiArchive({ dest: typeof b.dest === "string" ? b.dest : undefined, reviewer: typeof b.reviewer === "string" ? b.reviewer : undefined, designation: typeof b.designation === "object" && b.designation ? b.designation : undefined }) });
      }
      if (p === "/api/personal/exports") return json({ ok: true, data: exportHistory() });
      if (p === "/api/setConfig" && req.method === "POST") { const { configId, value } = await readBody<{ configId?: unknown; value?: unknown }>(req); if (typeof configId !== "string" || typeof value !== "string") return json({ ok: false, error: "configId and value must be strings" }); const data = await backend.setConfig(configId, value).catch((e) => notTaken(e, () => backend.configOptions)); if (data instanceof Response) return data; if (configId === "model" && runningShare().active) runningShare().refreshOptions(); /* P-COLLAB.14: mirror the model switch to edit guests */ return json({ ok: true, data }); }
      // P-ACP.2 (ADR-0027): ACP session modes (Plan / Agent). GET lists them + the active one;
      // POST {modeId} switches via session/set_mode.
      if (p === "/api/modes") {
        if (req.method === "POST") { const b = await readBody<{ modeId?: unknown }>(req); const data = await backend.setMode(String(b.modeId ?? "default")).catch((e) => notTaken(e, modesView)); return data instanceof Response ? data : json({ ok: true, data }); }
        return json({ ok: true, data: await modesView() });
      }
      // P-ACP.3: the composer's 3-way Plan/Ask/Agent. Ask = omp `default` + per-tool approval prompts.
      if (p === "/api/uimode" && req.method === "POST") {
        const b = await readBody<{ uiMode?: unknown; acceptRisk?: unknown }>(req);
        // CREATOR-0 (ADR-0279): `creator` is accepted only in a Creator build; anywhere else it folds to
        // `agent`, so a forged POST cannot light up a surface this build does not ship.
        const m: UiMode = normalizeUiMode(b.uiMode, BUILD.creatorBuild);
        // P-AUTO.FULL2 (ADR-0865): full auto needs the risk accepted once, the acceptance Fleet's full auto-mode asks for.
        if (m === "auto") {
          if (!fullAutoAllowed()) return json({ ok: false, error: "your organization turned full auto off" });
          if (!loadSettings().fleetAutoRiskAcceptedAt && b.acceptRisk !== true) return json({ ok: false, error: "full auto needs an explicit risk acceptance first" });
        } else if (loadSettings().mainFullAuto) {
          const s = loadSettings(); s.mainFullAuto = false; saveSettings(s); // off is kept before the session answers, on after
        }
        const modes = await backend.setUiMode(m).catch((e) => notTaken(e, modesView));
        if (modes instanceof Response) return modes;
        if (m === "auto") {
          const s = loadSettings();
          s.mainFullAuto = true;
          s.fleetAutoRiskAcceptedAt ??= Date.now();
          saveSettings(s);
        }
        return json({ ok: true, data: { ...modes, fullAuto: fullAutoView() } });
      }
      // P-AUTO.FULL2 (ADR-0865): Share's switch, whether prompts from an edit link follow the main chat's full auto.
      if (p === "/api/collab/guest-auto" && req.method === "POST") {
        const b = await readBody<{ on?: unknown }>(req);
        const s = loadSettings(); s.guestFullAuto = b.on === true; saveSettings(s);
        return json({ ok: true, data: fullAutoView() });
      }
      // P-ACP.3: the renderer's answer to a forwarded tool-permission request (Ask mode). optionId
      // empty/absent ⇒ deny (fail-closed).
      if (p === "/api/chat/permission" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; optionId?: unknown }>(req);
        return json({ ok: true, data: { resolved: backend.resolvePermission(String(b.id ?? ""), b.optionId != null ? String(b.optionId) : null) } });
      }
      // P-ACP.4: Stop — interrupt the in-flight turn (reply + tool calls) via ACP session/cancel.
      if (p === "/api/chat/cancel" && req.method === "POST") {
        const body = req.body ? await readBody<{ turnId?: unknown; requestId?: unknown }>(req) : {};
        if ((body.turnId !== undefined && typeof body.turnId !== "string") || (body.requestId !== undefined && typeof body.requestId !== "string")) return Response.json({ ok: false, error: "turnId and requestId must be strings" }, { status: 400 });
        if ((body.turnId !== undefined || body.requestId !== undefined) && !backend.turnStatus(body.turnId, body.requestId)) return Response.json({ ok: false, error: "The requested chat turn is no longer available. A different turn will not be canceled." }, { status: 409 });
        backend.cancel();
        return json({ ok: true, data: { cancelled: true } });
      }
      if (p === "/api/goal/cancel" && req.method === "POST") { if ((await readBody<{ wait?: unknown }>(req)).wait === true) await backend.stopGoalForSwitch(); else backend.cancelGoal(); return json({ ok: true, data: { cancelled: true } }); } // P-GOAL.2: stop the loop
      // P-IDE.2 (ADR-0029): set/clear the active BUNDLED skill. Its prompt is TRUSTED (app corpus), so
      // it's wrapped in `<active-skill>` and delivered as a user-turn preamble (persona/recall path) —
      // never the frozen prefix. Clearing passes {clear:true}.
      if (p === "/api/skill" && req.method === "POST") {
        const b = await readBody<{ name?: unknown; prompt?: unknown; clear?: unknown }>(req);
        if (b.clear) { backend.setSkill(null); return json({ ok: true, data: { active: "" } }); }
        const name = String(b.name ?? "").slice(0, 80);
        const prompt = String(b.prompt ?? "").slice(0, 8000);
        if (!name || !prompt) return json({ ok: false, error: "name + prompt required" });
        backend.setSkill(`<active-skill name="${name.replace(/"/g, "&quot;")}">\n${prompt}\n</active-skill>`, name);
        return json({ ok: true, data: { active: backend.activeSkillName() } });
      }
      // P-IDE.3 (ADR-0029): record a skill activation as telemetry (metadata only — command/name/source).
      if (p === "/api/skill/activated" && req.method === "POST") {
        const b = await readBody<{ command?: unknown; name?: unknown; source?: unknown }>(req);
        const source = b.source === "project" || b.source === "task" ? b.source : "bundled";
        recordSkillActivated({ command: String(b.command ?? "").slice(0, 80), name: String(b.name ?? "").slice(0, 80), source });
        return json({ ok: true, data: { recorded: true } });
      }
      // ADR-0009 Phase A: re-load the cross-session recall block for the fresh session (read-only).
      if (p === "/api/newSession" && req.method === "POST") {
        const { force } = await readBody<{ force?: unknown }>(req).catch(() => ({ force: undefined }));
        const busy = force === true ? null : backend.switchBlocker(); // P-SWITCH.1 (ADR-0403)
        if (busy) return switchRefused(busy, backend.currentSessionId());
        await backend.newSession(); await refreshRecall();
        publishOwnSessions(); // P-SESS-ARCHIVE.1: other engines see the switch now, not at the next beat
        return json({ ok: true });
      }
      // P-FLEET.L5 (ADR-0274): the reviewable timeline - every session on this machine (master chats,
      // lane sessions labeled through the durable ledger, ingest throwaways), across ALL workspaces,
      // newest first. Reading a point reuses the same transcript reader the sidebar resume uses; the
      // injected user-turn preamble is already stripped for display there (issue #52).
      // `?selfTest=1` opts the repo's own echo/demo throwaways back IN (held back by default).
      // `?kind=lane|chat|ingest` narrows to one kind before paging (the orbit reads lanes only).
      if (p === "/api/timeline") {
        const limit = Number(url.searchParams.get("limit") ?? 100);
        const offset = Number(url.searchParams.get("offset") ?? 0);
        const includeSelfTest = url.searchParams.get("selfTest") === "1";
        const kindParam = url.searchParams.get("kind");
        const kind = kindParam === null ? undefined : isTimelineKind(kindParam) ? kindParam : null;
        if (kind === null) return Response.json({ ok: false, error: "kind must be chat, lane, or ingest" }, { status: 400 });
        return json({ ok: true, data: await listTimeline({ limit: Number.isFinite(limit) ? limit : 100, offset: Number.isFinite(offset) ? offset : 0, includeSelfTest, ...(kind ? { kind } : {}) }) });
      }
      if (p === "/api/timeline/session" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; limit?: unknown }>(req);
        const lim = Number(b.limit ?? 40);
        return json({ ok: true, data: sessionMessages(String(b.id ?? ""), Number.isFinite(lim) && lim > 0 ? lim : 40) });
      }
      // P-FLEET.L1/L2: the local lane fleet. Status is metadata (lanes + pressure evidence); prompt streams
      // the lane's turn as NDJSON exactly like /api/chat; answer resolves a pending approval (fail-closed on
      // silence).
      // P-SCHED.1 (ADR-0443): scheduled lane jobs. UI token only (never in AGENT_ROUTES): a prompt-injected
      // transcript must not be able to arm a 3:00 AM run of itself. The list carries each job's next fire
      // and the next seven days of fires for the rail tile's day-by-hour hover.
      if (p === "/api/jobs" && req.method === "GET") {
        const now = Date.now();
        const jobs = loadJobs().map((j) => ({ ...j, nextFireAt: j.armed && !j.suspended ? nextFireAt(j, now) : null }));
        const upcoming = jobs.flatMap((j) => (j.armed && !j.suspended ? firesBetween(j.cron, new Date(now), new Date(now + 7 * 86_400_000), 64).map((d) => ({ at: d.getTime(), jobId: j.id, name: j.name, lane: j.target.name, repo: j.target.repo ?? j.target.cwd.split(/[\\/]/).filter(Boolean).pop() ?? "" })) : []))
          .sort((a, b) => a.at - b.at).slice(0, 200);
        return json({ ok: true, data: { jobs: jobs.map(publicJob), running: jobScheduler.running(), upcoming, uiAttached: uiAttachedAt(uiSeenAt, now), externalWake: externalWakeView() } });
      }
      // P-WAKE.1 (ADR-0483): the user's "Run armed jobs while LUCID is closed" switch (UI token; off by default). Turning
      // it on registers an OS task for every armed job; turning it off (or managed policy keeping it off) disables them.
      if (p === "/api/jobs/external-wake" && req.method === "POST") {
        const b = await readBody<{ enabled?: unknown }>(req);
        const on = b.enabled === true;
        if (on && managedJobsPolicy().externalWakeForcedOff) return json({ ok: false, error: "your organization keeps scheduled jobs in-app (jobs.allowExternalWake is off)" });
        setJobsExternalWake(on);
        await settingsSaved();
        applyJobsExternalWake(on);
        return json({ ok: true, data: externalWakeView() });
      }
      if (p === "/api/jobs" && req.method === "POST") {
        if (managedJobsPolicy().lock) return json({ ok: false, error: JOBS_LOCKED });
        const v = normalizeJobSpec(await readBody<unknown>(req));
        if (!v.ok) return json({ ok: false, error: v.reason });
        let job = createScheduledJob({ ...v.spec, armed: false });
        if (v.spec.armed) {
          const refused = armRefusal(job.id);
          if (refused) return json({ ok: false, error: refused });
          job = armJob(job);
          job = { ...job, osTask: syncJobOsTask(job, "register") };
        }
        saveJobs([job, ...loadJobs()]);
        emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "allow", severity: "info", tool: "scheduled_job", reason: `created ${job.name} [${job.id}] ${job.cron}${job.armed ? " armed" : " disarmed"}`.slice(0, 200) });
        return json({ ok: true, data: publicJob(job) });
      }
      if (p === "/api/jobs/update" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; patch?: unknown }>(req);
        const id = String(b.id ?? "");
        const patch = (b.patch && typeof b.patch === "object" ? b.patch : {}) as Record<string, unknown>;
        if (managedJobsPolicy().lock && !(Object.keys(patch).length === 1 && patch.armed === false)) return json({ ok: false, error: JOBS_LOCKED });
        const current = loadJobs().find((j) => j.id === id);
        if (!current) return json({ ok: false, error: "no such job" });
        const elsewhere = osTasks.refusal(current); // an edit or a disarm would take another install's task away
        if (elsewhere) return json({ ok: false, error: elsewhere });
        const merged = normalizeJobSpec({ name: current.name, prompt: current.prompt, target: current.target, cron: current.cron, armed: current.armed, autoApprove: current.autoApprove, maxMinutes: current.maxMinutes, missed: current.missed, once: current.once === true, model: current.model, report: current.report === true, ...patch });
        if (!merged.ok) return json({ ok: false, error: merged.reason });
        // Arming a suspended job is the user saying "I fixed it": the suspension clears and the cursor
        // restarts from now, so the fires missed while suspended are not owed.
        const rearmed = merged.spec.armed && (!current.armed || current.suspended);
        if (rearmed) { const refused = armRefusal(id); if (refused) return json({ ok: false, error: refused }); }
        // P-WAKE.1: an edit re-signs an armed job only when what is stored is what the user signed. A job changed
        // outside LUCID keeps its stale snapshot through an edit (the tick suspends it); only an explicit re-arm signs it.
        // A disarm never reads the arm key, so it works while the vault cannot be read; an edit that keeps the job
        // armed then waits for the key instead of saving an unsigned change the tick would suspend.
        let signed: boolean;
        try { signed = editResigns(current, merged.spec.armed); } catch (e) {
          return json({ ok: false, error: `the scheduled jobs arm key cannot be read right now (${e instanceof Error ? e.message : String(e)}); disarm the job, or edit it once the vault can be read` });
        }
        // P-JOBEDIT.1 (ADR-0798): a new schedule applies from its next fire; fires the old cursor would owe under it are not.
        const recron = merged.spec.cron !== current.cron;
        let job = updateJob(id, (j) => ({ ...j, ...merged.spec, ...(rearmed ? { suspended: undefined } : {}), ...(rearmed || recron ? { lastFireAt: Date.now() } : {}) }));
        // P-WAKE.1: arming (or a user edit of an armed job) mints a new nonce and snapshot and re-registers the OS
        // task; disarming disables it. A file edit that bypasses this route leaves the snapshot stale: wakes refuse.
        if (job && job.armed && (rearmed || (signed && job.armedSnapshot !== armSnapshot(job)))) {
          const armed = armJob(job);
          job = updateJob(id, () => ({ ...armed, osTask: syncJobOsTask(armed, "register") }));
        } else if (job && !job.armed && current.armed) {
          // Disarm clears the arm record too: a store writer who flips `armed` back on gets a job with no nonce or
          // snapshot, which every check refuses and engine start disarms again.
          const hadTask = !!(current.wakeNonce || current.osTask);
          job = updateJob(id, (j) => ({ ...j, wakeNonce: undefined, armedSnapshot: undefined, armKeyId: undefined, ...(hadTask ? { osTask: syncJobOsTask(current, "disable") } : {}) }));
        }
        emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "allow", severity: "info", tool: "scheduled_job", reason: `updated ${merged.spec.name} [${id}]${"armed" in patch ? (merged.spec.armed ? " armed" : " disarmed") : ""}`.slice(0, 200) });
        return json({ ok: true, data: job && publicJob(job) });
      }
      if (p === "/api/jobs/delete" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const id = String(b.id ?? "");
        if (managedJobsPolicy().lock) return json({ ok: false, error: JOBS_LOCKED });
        const before = loadJobs();
        const elsewhere = before.filter((j) => j.id === id).map(osTasks.refusal).find((r) => r !== null);
        if (elsewhere) return json({ ok: false, error: elsewhere });
        const after = before.filter((j) => j.id !== id);
        if (after.length === before.length) return json({ ok: false, error: "no such job" });
        saveJobs(after);
        const gone = before.find((j) => j.id === id)!;
        if (gone.wakeNonce || gone.osTask) syncJobOsTask(gone, "remove");
        emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "allow", severity: "info", tool: "scheduled_job", reason: `deleted [${id}]` });
        return json({ ok: true, data: { deleted: true } });
      }
      if (p === "/api/jobs/run" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        if (managedJobsPolicy().lock) return json({ ok: false, error: JOBS_LOCKED });
        const job = loadJobs().find((j) => j.id === String(b.id ?? ""));
        if (!job) return json({ ok: false, error: "no such job" });
        if (!managedJobsPolicy().enabled) return json({ ok: false, error: "your organization has turned scheduled jobs off (jobs.enabled is false)" });
        if (jobScheduler.running().includes(job.id)) return json({ ok: false, error: "this job is running right now" });
        // Run now is a manual fire: it does not move the schedule's cursor past a future fire.
        void jobScheduler.fire(job, job.lastFireAt ?? job.createdAt, Date.now(), true);
        return json({ ok: true, data: { started: true } });
      }
      // P-WAKE.1 (ADR-0483): `lucid job wake` stops the headless engine it started through this route, so the engine
      // stops its lanes itself (on Windows a signal is a hard terminate that skips the SIGTERM handler). UI token
      // only, sent by the wake CLI, and refused while a desktop window is attached: that window owns the engine.
      if (p === "/api/engine/shutdown" && req.method === "POST") {
        const refused = shutdownRefusal({ client: req.headers.get(CLI_CLIENT_HEADER), attached: uiAttachedAt(uiSeenAt, Date.now()), wakeSpawned: WAKE_SPAWNED });
        if (refused) return new Response(JSON.stringify({ ok: false, error: refused.error }), { status: refused.status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });
        emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "allow", severity: "info", tool: "scheduled_job", reason: "engine shutdown requested by lucid job wake" });
        endEngine();
        return json({ ok: true, data: { stopping: true } });
      }
      // P-WAKE.1 (ADR-0483 item 2): an OS or cloud trigger, through `lucid job wake`. UI token only. It fires only an
      // armed, unedited job presenting its arm-time nonce, inside the wake window; everything else is refused,
      // audited, and runs nothing. An accepted wake goes through the scheduler's own fire path (the gate in-process).
      const wakeM = /^\/api\/jobs\/([A-Za-z0-9_-]{1,64})\/wake$/.exec(p);
      if (wakeM && req.method === "POST") {
        const b = await readBody<{ trigger?: unknown; nonce?: unknown }>(req);
        const trigger = String(b.trigger ?? "os").replace(/[^A-Za-z0-9._-]/g, "").slice(0, 32) || "os";
        const r = await wakeJob(wakeM[1]!, { nonce: typeof b.nonce === "string" ? b.nonce : undefined, trigger, now: Date.now(), allowExternalWake: externalWake().allowExternalWake }, {
          load: loadJobs,
          running: () => jobScheduler.running(),
          fire: (job, fireAt, now) => jobScheduler.wake(job, fireAt, now),
          audit: (e) => emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: e.outcome === "woken" ? "allow" : "block", severity: e.outcome === "woken" ? "info" : "medium", tool: "scheduled_job", reason: `wake [${e.jobId}] via ${e.trigger ?? "?"}: ${e.outcome}`.slice(0, 200) }),
        });
        return json(r.ok ? { ok: true, data: { fireAt: r.fireAt } } : { ok: false, refused: r.reason, error: `wake refused: ${r.reason}` });
      }
      // The lanes a job can target: live lanes first, then every lane the ledger remembers (newest line
      // per lane id), so a job can name a lane that is not running right now.
      if (p === "/api/jobs/targets" && req.method === "GET") {
        const live = (await fleet.status()).lanes.filter((l) => l.status !== "stopped").map((l) => ({ laneId: l.id, name: l.name, cwd: l.cwd, model: l.model, live: true, repo: jobTargetRepo(l.repo?.repo ?? null) }));
        const seen = new Set(live.map((l) => l.laneId));
        const remembered: { laneId: string; name: string; cwd: string; model?: string; live: boolean; repo?: string }[] = [];
        const rows = readLaneLedger();
        for (let i = rows.length - 1; i >= 0 && remembered.length < 60; i--) {
          const r = rows[i]!;
          if (seen.has(r.laneId)) continue;
          seen.add(r.laneId);
          remembered.push({ laneId: r.laneId, name: r.name, cwd: r.cwd, model: r.model, live: false });
        }
        return json({ ok: true, data: { targets: [...live, ...remembered] } });
      }
      if (p === "/api/fleet/status") return json({ ok: true, data: { ...(await fleet.status()), ...(fleetRestoring ? { restoring: true } : {}) } }); // P-PERSIST.1 (ADR-0796): `restoring` until the lanes are back
      // P-ATTACH.1 (ADR-0598): stage one file a prompt bar received (copy, extract, scan fail-closed), drop one,
      // and read the policy. UI token only (never AGENT_ROUTES): the agent must not be able to stage text into
      // the user's next message.
      if (p === "/api/attachments/policy" && req.method === "GET") return json({ ok: true, data: managedAttachmentPolicy() });
      if (p === "/api/attachments" && req.method === "POST") {
        const policy = managedAttachmentPolicy();
        if (!policy.enabled) return json({ ok: false, error: ATTACH_DISABLED, data: { ok: false, error: ATTACH_DISABLED } });
        // Base64 is 4 characters per 3 bytes; the JSON around it is small. Checked before anything is decoded.
        const maxB64 = Math.ceil(policy.bytes / 3) * 4;
        const read = await readJsonCapped(req, maxB64 + 64 * 1024);
        if (!read.ok) return json({ ok: false, error: read.error, data: { ok: false, error: read.error } });
        const b = read.body && typeof read.body === "object" && !Array.isArray(read.body) ? read.body as Record<string, unknown> : {};
        const name = typeof b.name === "string" ? b.name : "";
        let b64 = typeof b.dataBase64 === "string" ? b.dataBase64 : "";
        if (b64.startsWith("data:")) b64 = b64.slice(b64.indexOf(",") + 1);
        const refuse = (error: string) => json({ ok: false, error, data: { ok: false, error } });
        if (!name) return refuse("Send { name, dataBase64 }.");
        if (b64.length > maxB64 + 4) return refuse(`That file is over the ${Math.round(policy.bytes / (1024 * 1024))} MB limit for one file.`);
        if (!/^[A-Za-z0-9+/]*={0,2}$/.test(b64) || b64.length % 4 === 1) return refuse("That file's data was not valid base64.");
        const r = await stageAttachment({
          name,
          data: Buffer.from(b64, "base64"),
          ...(typeof b.mimeType === "string" ? { mimeType: b.mimeType } : {}),
          ...(typeof b.sourcePath === "string" ? { sourcePath: b.sourcePath } : {}),
        }, { ...attachDeps(), policy });
        return json({ ok: r.ok, data: r, ...(r.ok ? {} : { error: r.error }) });
      }
      if (p === "/api/attachments/remove" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        return json({ ok: true, data: { removed: typeof b.id === "string" && removeStagedAttachment(ATTACH_ROOT, b.id) } });
      }
      // P-ATTACH.1 (ADR-0598): the staged files a queued lane prompt carried, so Update brings them back as chips
      // without uploading them again. Expired or unknown ids come back in `missing`.
      if (p === "/api/attachments/describe" && req.method === "POST") {
        const policy = managedAttachmentPolicy();
        if (!policy.enabled) return json({ ok: false, error: ATTACH_DISABLED, data: { ok: false, error: ATTACH_DISABLED } });
        const b = await readBody<{ ids?: unknown }>(req);
        const ids = parseAttachmentIds(b.ids).slice(0, 100);
        return json({ ok: true, data: { ok: true, ...describeStaged(ATTACH_ROOT, ids) } });
      }
      // P-ASKLUCID.9 (ADR-0600): Ask Lucid's image edits. UI token only (never AGENT_ROUTES): an edit runs only after
      // the user confirmed a card that names the model, so the agent must never be able to send an image to a cloud
      // model, or read the edited files back through the engine.
      if (p === "/api/image/models" && req.method === "GET") {
        // Under CUI lockdown no cloud image model may be reached: the card says why instead of listing them.
        if (asksageOnly() || managedAsksageOnly()) return json({ ok: true, data: { options: [], blocked: "CUI lockdown is on, so images cannot be sent to a cloud image model." } });
        return json({ ok: true, data: { options: imageModelOptions(availableImageModels(process.env, (ref) => modelAllowed(ref))) } });
      }
      if (p === "/api/image/edit" && req.method === "POST") {
        const refuse = (error: string) => json({ ok: false, error, data: { ok: false, error } });
        // Base64 is 4 characters per 3 bytes; the JSON around it is small. Checked before anything is decoded.
        const read = await readJsonCapped(req, Math.ceil(IMAGE_EDIT_LIMITS.inputBytes / 3) * 4 + 64 * 1024);
        if (!read.ok) return refuse(read.error);
        const b = read.body && typeof read.body === "object" && !Array.isArray(read.body) ? read.body as Record<string, unknown> : {};
        const img = b.image && typeof b.image === "object" && !Array.isArray(b.image) ? b.image as Record<string, unknown> : null;
        const modelId = typeof b.modelId === "string" ? b.modelId : "";
        const prompt = typeof b.prompt === "string" ? b.prompt.trim() : "";
        const data = typeof img?.data === "string" ? img.data : "";
        const mimeType = typeof img?.mimeType === "string" ? img.mimeType : "";
        if (!modelId || !prompt || !data || !mimeType) return refuse("Send { modelId, prompt, image: { data, mimeType } }.");
        // The change leaves the machine: scanned like every other text that does (fail-closed).
        let scan: { block: boolean; reason: string };
        try { const d = await scanAndDecide(agentScanner(), prompt); scan = { block: d.block, reason: d.reason }; } catch { scan = { block: true, reason: "fail-closed: the scan could not run" }; }
        if (scan.block) {
          emitSecurityEvent({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "ask-lucid-image-edit", reason: (scan.reason || "blocked").slice(0, 200), sessionId: backend.currentSessionId() ?? undefined });
          return refuse(`The change was blocked by the security scan: ${scan.reason || "blocked"}`.slice(0, 400));
        }
        const edited = await editImage({ modelId, prompt, image: { data, mimeType } }, {
          env: process.env,
          fetch: (u, init) => fetch(u, init),
          egress: async (u) => imageEditEgress(u),
          allowed: (ref) => modelAllowed(ref), // the org's model policy covers image models too
        });
        if (!edited.ok) return refuse(edited.error);
        mustOwn("image-edit");
        const saved = await saveEditedImage(edited, { prompt }, {
          root: askLucidDataRoot(homedir()),
          now: () => Date.now(),
          id: () => `${Date.now().toString(36)}-${randomBytes(6).toString("hex")}`,
          fs: { mkdir: mkdirAsync, writeFile: writeFileAsync, rm: rmAsync },
        });
        if (!saved.ok) return refuse(saved.error);
        return json({ ok: true, data: { ok: true, path: saved.path, mimeType: edited.mimeType, model: edited.model, provider: edited.provider } });
      }
      // P-ASKLUCID.9: the bytes of one edited image, for the browser build's "Save image as" download. Same
      // containment as the desktop app's copy (inside ~/.omp/ask-lucid/images, links resolved, an image file).
      if (p === "/api/image/edited" && req.method === "GET") {
        const src = editedImageSource(url.searchParams.get("path"));
        if (!src.ok) return new Response(src.error, { status: 404, headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" } });
        const ext = src.name.split(".").pop()?.toLowerCase();
        const mime = ext === "png" ? "image/png" : ext === "webp" ? "image/webp" : "image/jpeg";
        return new Response(readFileSync(src.path), { headers: { "content-type": mime, "cache-control": "no-store", "x-content-type-options": "nosniff", "content-disposition": `attachment; filename="${src.name.replace(/[^A-Za-z0-9._-]/g, "_")}"` } });
      }
      // P-ASKLUCID.1 (ADR-0581): one question to Ask Lucid, the side conversation in the fly-out. UI token only
      // (never AGENT_ROUTES): the agent must not be able to hold a conversation with itself through it. Lucid
      // is shown the fleet lanes, the Fleet Orbit and the knowledge graph hits for the question, each scanned
      // and fenced as untrusted data, and answers through the side completion channel: no tools, no session,
      // no write. The lexical knowledge path is used, so a question never triggers an embeddings call.
      // P-ASKLUCID.2 (ADR-0582): the reply may carry PROPOSED actions. This route runs none of them; the user
      // confirms a card and the renderer then calls /api/fleet/spawn, /api/fleet/queue or /api/fleet/goal/task.
      if (p === "/api/ask-lucid" && req.method === "POST") {
        const b = await readBody<{ text?: unknown; history?: unknown; screen?: unknown; brief?: unknown; settings?: unknown; unusedFeatures?: unknown; shot?: unknown; images?: unknown; attachments?: unknown; stream?: unknown }>(req);
        const q = parseQuestion(b.text);
        if (!q.ok) return json({ ok: false, error: q.error, data: { ok: false, error: q.error, seen: { ...NOTHING_SEEN }, withheld: [], actions: [], actionsDropped: 0 } });
        // P-ATTACH.1 (ADR-0598): the attached files' block, built and scanned now; a refusal refuses the question.
        const files = await promptWithAttachments("", b.attachments);
        if (!files.ok) return json({ ok: false, error: files.error, data: { ok: false, error: files.error, seen: { ...NOTHING_SEEN }, withheld: [], actions: [], actionsDropped: 0 } });
        // P-ASKLUCID.SPEED1: with `stream: true` the answer arrives as NDJSON: `phase` lines while Lucid works (reading,
        // scanning, asking + model, queued, starting, writing), then one `reply` line. The panel shows the phase and
        // a timer instead of sitting silent for the whole answer.
        const modelInfo = backend.checkerModelInfo(), turnsOf = await laneTurns();
        let ranOn: string | undefined;
        const answer = (phase?: (e: { type: "phase"; phase: string; model?: string }) => void) => answerAskLucid(q.text, sanitizeHistory(b.history), {
          onPhase: (p, model) => phase?.({ type: "phase", phase: p, ...(model ? { model } : {}) }),
          fleetStatus: () => (rustLanes ?? fleet).status(),
          orbit: () => rustLanes ? rustLanes.goal() : fleetGoal.snapshot(),
          knowledge: async (query) => (await retrieveKnowledge({ query, mode: "compiled", k: 4, compiled: { store: await kbStore() } })).items,
          scan: async (text) => { const d = await scanAndDecide(agentScanner(), text); return { block: d.block, reason: d.reason }; },
          // P-ASKLUCID.MODEL1: the newest small-tier model omp has offered here for the picker's provider (Haiku 5.5,
          // not the Haiku 4.5 of a list omp has not finished loading); the live list's pick is the fallback.
          pinModel: () => backend.completionModel(modelInfo.newest || undefined),
          modelUsed: () => ranOn,
          // P-ASKLUCID.SPEED1: no MCP servers for this text-only call, and its own phases go to the panel too.
          complete: (system, user, model, images) => backend.complete(system, user, {
            model, fallbackModel: modelInfo.recommended || undefined, idleMs: 45_000, noMcp: true,
            onPhase: (p) => phase?.({ type: "phase", phase: p }),
            onModel: (m) => { if (m && m !== model) { ranOn = m; phase?.({ type: "phase", phase: "asking", model: m }); } },
            ...(images?.length ? { images } : {}),
          }),
          // P-ASKLUCID.7 (ADR-0588): a model that answered a picture with an error is not sent another this run.
          visionRefused: (model) => askLucidNoPictures.has(model ?? ""),
          noteVisionRefused: (model) => { askLucidNoPictures.add(model ?? ""); },
          onLockdownBlock: (reason) => emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "ask-lucid-lockdown", reason: reason.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined }),
          // P-ASKLUCID.4 (ADR-0585): reads only. Lane conversations and stored sessions, for a briefing.
          laneTranscript: turnsOf,
          sessions: async () => (await listSessions(undefined, undefined, { spokes: laneSessionNames(), show: true })).sessions,
          sessionTail: (id) => sessionMessages(id, 8),
          currentSessionId: () => backend.currentSessionId(),
          now: () => Date.now(),
        }, { screen: b.screen, brief: b.brief === true, settings: b.settings, unusedFeatures: b.unusedFeatures, shot: b.shot, images: b.images, ...(files.block ? { attachedFiles: files.block } : {}) }); // P-ASKLUCID.8: the user's pasted images; P-ATTACH.1: files
        // P-ASKLUCID.SPEED1: the next question finds a warm session (opened while the user reads this answer).
        const rewarm = () => { void backend.warmSpare(backend.checkerModelInfo().newest || undefined); };
        if (b.stream === true) return ndjsonStream("ask-lucid", async (emit) => { emit({ type: "reply", data: await answer(emit) }); rewarm(); }, req.signal);
        const reply = await answer();
        rewarm();
        return json({ ok: reply.ok, data: reply, ...(reply.error ? { error: reply.error } : {}) });
      }
      // docs/parity/lean-start.md: somebody is in front of the window. Answers once omp has the session open; without lean
      // start there is nothing to do. With `keep` it only stays if it runs. UI token only.
      if (p === "/api/needed" && req.method === "POST") {
        if ((await readBody<{ keep?: unknown }>(req)).keep === true) { backend.keepAwake(); return json({ ok: true, data: { ready: false } }); }
        try { await backend.needed(); return json({ ok: true, data: { ready: true } }); }
        catch (e) { return json({ ok: false, error: clientError(e, "omp could not be started") }); }
      }
      // P-ASKLUCID.SPEED1: the panel opened: open a warm side-completion session for the first question now. UI
      // token only, no body, nothing returned but ok; a failure just means the question opens its own session.
      if (p === "/api/ask-lucid/warm" && req.method === "POST") {
        void backend.warmSpare(backend.checkerModelInfo().newest || undefined);
        return json({ ok: true });
      }
      // P-BUDDY.1 (ADR-0667): a floating Agent buddy's read of one agent plus up to 3 next-step ideas, from a mid-tier
      // model. UI token only (never AGENT_ROUTES): an agent must not be able to feed itself ideas through it. Reads
      // only; the context and every idea are scanned (agent_buddy_service.ts). Running an idea is the user's press.
      if (p === "/api/buddy/suggest" && req.method === "POST") {
        const parsed = parseBuddyRequest(await readBody<unknown>(req));
        if (!parsed.ok) return json({ ok: false, error: parsed.error, data: { ok: false, error: parsed.error, doing: "", ideas: [], withheld: false } });
        const key = `${parsed.req.surface}:${parsed.req.laneId ?? ""}`;
        const now = Date.now();
        for (const [k, v] of buddyCache) if (now - v.at >= BUDDY_CACHE_MS) buddyCache.delete(k);
        let hit = buddyCache.get(key);
        if (!hit) {
          hit = {
            at: now,
            reply: laneTurns().then((turnsOf) => suggestForBuddy(parsed.req, {
              fleetStatus: () => (rustLanes ?? fleet).status(),
              laneTranscript: turnsOf,
              currentSessionId: () => backend.currentSessionId(),
              sessionTail: (id) => sessionMessages(id, 6),
              scan: async (text) => { const d = await scanAndDecide(agentScanner(), text); return { block: d.block, reason: d.reason }; },
              pinModel: () => { const info = backend.checkerModelInfo(); return backend.completionModel(recommendBuddyModel(info.options, info.current)?.value); },
              complete: (system, user, model) => backend.complete(system, user, { model, idleMs: 45_000, noMcp: true }), // P-ASKLUCID.SPEED1: text only
              now: () => Date.now(),
            })),
          };
          buddyCache.set(key, hit);
        }
        const reply = await hit.reply;
        return json({ ok: reply.ok, data: reply, ...(reply.error ? { error: reply.error } : {}) });
      }
      // P-WORLDS.TALK1 (ADR-0708): talk with the agent the user clicked in Agent World. UI token only (never AGENT_ROUTES):
      // an agent must not be able to hold a conversation with itself through it. Reads only: the agent's own work
      // and its subagents', scanned and fenced (agent_talk_service.ts). A proposed prompt_lane runs only on the user's Send.
      if (p === "/api/agent-talk" && req.method === "POST") {
        const parsed = parseTalkRequest(await readBody<unknown>(req));
        if (!parsed.ok) return json({ ok: false, error: parsed.error, data: { ok: false, error: parsed.error, actions: [], actionsDropped: 0, withheld: false } });
        const talkSession = (id: string) => sessionPathById(id === "main" ? backend.currentSessionId() : (rustLanes ?? fleet).laneSessionId(id));
        const modelInfo = backend.checkerModelInfo(), turnsOf = await laneTurns();
        const reply = await answerAgentTalk(parsed.req, {
          fleetStatus: () => (rustLanes ?? fleet).status(),
          laneTranscript: turnsOf,
          subagentRuns: (laneId) => { try { return listSubagentRuns(talkSession(laneId)); } catch { return []; } },
          subagentResult: (laneId, runName) => { try { return readSubagentResult(talkSession(laneId), runName, 4000); } catch { return null; } },
          currentSessionId: () => backend.currentSessionId(),
          sessionTail: (id) => sessionMessages(id, 12),
          scan: async (text) => { const d = await scanAndDecide(agentScanner(), text); return { block: d.block, reason: d.reason }; },
          pinModel: () => backend.completionModel(modelInfo.newest || undefined),
          complete: (system, user, model) => backend.complete(system, user, { model, fallbackModel: modelInfo.recommended || undefined, idleMs: 45_000, noMcp: true }), // P-ASKLUCID.SPEED1: text only
          now: () => Date.now(),
        });
        return json({ ok: reply.ok, data: reply, ...(reply.error ? { error: reply.error } : {}) });
      }
      // P-AOS.1 (ADR-0452): the standing fleet goal. UI token only (never AGENT_ROUTES): criteria are verified
      // and the goal is paused, resumed or canceled by the human, per AOS-1 section 7.
      if (p === "/api/fleet/goal" && req.method === "GET") return json({ ok: true, data: fleetGoal.snapshot() });
      if (p === "/api/fleet/goal" && req.method === "POST") return json({ ok: true, data: fleetGoal.set(await readBody<unknown>(req)) });
      if (p === "/api/fleet/goal/criterion" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; met?: unknown }>(req);
        return json({ ok: true, data: fleetGoal.criterion(b.id, b.met) });
      }
      if (p === "/api/fleet/goal/control" && req.method === "POST") {
        const b = await readBody<{ action?: unknown }>(req);
        return json({ ok: true, data: fleetGoal.control(b.action) });
      }
      // P-AOS.2 (ADR-0453): tasks under the goal. UI token only, like the goal: a person writes the task,
      // ticks its human checks, and cancels it.
      if (p === "/api/fleet/goal/task" && req.method === "POST") return json({ ok: true, data: fleetGoal.addTask(await readBody<unknown>(req)) });
      if (p === "/api/fleet/goal/task/check" && req.method === "POST") {
        const b = await readBody<{ taskId?: unknown; checkId?: unknown; passed?: unknown }>(req);
        return json({ ok: true, data: fleetGoal.taskCheck(b.taskId, b.checkId, b.passed) });
      }
      if (p === "/api/fleet/goal/task/cancel" && req.method === "POST") {
        const b = await readBody<{ taskId?: unknown }>(req);
        return json({ ok: true, data: fleetGoal.cancelTask(b.taskId) });
      }
      // P-FLEET-BOARDS.1 (ADR-0601): the Fleet window's boards. UI token only (never AGENT_ROUTES). Each change
      // answers the whole Boards, or the refusal in plain words; removing a board never stops its agents.
      if (p === "/api/fleet/boards" && req.method === "GET") return json({ ok: true, data: fleetBoards.read() });
      if (p === "/api/fleet/boards/create" && req.method === "POST") {
        const b = await readBody<{ name?: unknown }>(req);
        return json(fleetBoards.update((s) => createBoard(s, typeof b.name === "string" ? b.name : "")));
      }
      if (p === "/api/fleet/boards/rename" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; name?: unknown }>(req);
        return json(fleetBoards.update((s) => renameBoard(s, String(b.id ?? ""), typeof b.name === "string" ? b.name : "")));
      }
      if (p === "/api/fleet/boards/remove" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        return json(fleetBoards.update((s) => removeBoard(s, String(b.id ?? ""))));
      }
      if (p === "/api/fleet/boards/move" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; to?: unknown }>(req);
        return json(fleetBoards.update((s) => moveBoard(s, String(b.id ?? ""), typeof b.to === "number" ? b.to : Number.NaN)));
      }
      // Drops apply before adds, so a swap near the 200-agent cap fits.
      if (p === "/api/fleet/boards/agents" && req.method === "POST") {
        // Validated in full first: a bad id, list or key refuses the whole request before the store is read.
        const b = parseAgentsBody(await readBody<unknown>(req).catch(() => null));
        if (!b.ok) return Response.json({ ok: false, error: b.error }, { status: 400 });
        const { id, add, drop } = b.value;
        return json(fleetBoards.update((s) => {
          const dropped = dropAgents(s, id, drop);
          return dropped.ok ? addAgents(dropped.data, id, add) : dropped;
        }));
      }
      if (p === "/api/fleet/boards/layout" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; layout?: unknown; focus?: unknown }>(req);
        return json(fleetBoards.update((s) => setLayout(s, String(b.id ?? ""), typeof b.layout === "string" ? b.layout : "", typeof b.focus === "string" ? b.focus : undefined)));
      }
      if (p === "/api/fleet/boards/prune" && req.method === "POST") {
        // A missing or malformed `live` is refused with no write: pruning against it would empty every board.
        const b = parsePruneBody(await readBody<unknown>(req).catch(() => null));
        if (!b.ok) return Response.json({ ok: false, error: b.error }, { status: 400 });
        const { live } = b.value;
        return json(fleetBoards.update((s) => ({ ok: true, data: pruneBoards(s, live) })));
      }
      if (p === "/api/fleet/spawn" && req.method === "POST") {
        const b = await readBody<{ cwd?: unknown; model?: unknown; name?: unknown; repoUrl?: unknown; pat?: unknown; patHost?: unknown; sessionId?: unknown; worktree?: unknown }>(req);
        // P-FLEET.L2: a lane can be spawned straight from a GitHub / GitLab / Azure DevOps remote. The clone
        // lands INSIDE the folder the user picked in the OS dialog (or under ~/.omp/lucid-workspaces when
        // they picked none) and an existing clone is reused, so re-spawning the same repo is idempotent.
        // `pat` is the freshly-typed token: used only to spawn git, redacted out of any error, never logged,
        // never persisted here (the vault copy is written by the renderer through main's safeStorage) and
        // never forwarded to the agent.
        const sessionId = typeof b.sessionId === "string" ? b.sessionId.trim() : "";
        const holder = sessionId ? spokeHolding(sessionId) : null; // one session, one owner: before anything is made
        if (holder) return json({ ok: true, data: { ok: false, reason: `its session is already running in agent "${holder.name}".` } });
        const repoUrl = typeof b.repoUrl === "string" ? b.repoUrl.trim() : "";
        let cwd = String(b.cwd ?? "");
        if (repoUrl) {
          const pat = typeof b.pat === "string" && b.pat ? b.pat : undefined;
          // P-REPO.1 (ADR-0406): a private repo the picker listed through the GitHub CLI sign-in clones with
          // that same sign-in when no token was typed or saved for github.com. That token is bound to github.com
          // by this check, so it skips the typed-token host rule (P-FLEET.L21) that `pat` + `patHost` go through.
          const gh = !pat && /^https:\/\/github\.com\//i.test(repoUrl) && !hostTokenForUrl(repoUrl) && await ghAvailable() ? (await ghToken()) || undefined : undefined;
          const c = gh ? await cloneWithToken(repoUrl, gh, cwd || undefined) : await cloneRepo(repoUrl, pat, cwd || undefined, typeof b.patHost === "string" ? b.patHost : undefined);
          if (!c.ok || !c.path) return json({ ok: true, data: { ok: false, reason: c.error || "git clone failed" } });
          cwd = c.path;
        }
        // P-FLEET.WT1: the user accepted the merge-conflict risk and asked for the lane's OWN worktree, so it
        // works on its own branch beside other agents in this repo instead of sharing the checkout. A refused
        // spawn removes the worktree it just made; a started lane keeps it (its branch is the lane's work).
        const lane = b.worktree === true ? await createLaneWorktree(cwd, typeof b.name === "string" && b.name.trim() ? b.name : basename(cwd)) : null;
        if (lane && !lane.ok) return json({ ok: true, data: { ok: false, reason: lane.reason, ...(lane.code ? { code: lane.code } : {}) } }); // P-PUSH.PAR1: `code` lets Push now fall back
        if (lane?.ok) cwd = lane.laneCwd;
        // P-FLEET.L17: recovering a historical spoke brings its RECORDED session back (omp loads it
        // natively; the on-disk transcript seeds the composer and is the fallback memory).
        let resume: { sessionId: string; transcript: LaneTurnRecord[]; turns: number } | undefined;
        if (sessionId) {
          // P-SESS-ARCHIVE.1: a ghost spoke whose session was archived comes back with its file.
          const back = restoreSession(sessionId);
          if (!back.ok && back.error !== "session not found") return json({ ok: true, data: { ok: false, reason: `Could not restore the archived session: ${back.error}` } });
          const page = sessionMessages(sessionId, TRANSCRIPT_MAX_TURNS);
          const transcript: LaneTurnRecord[] = [];
          for (const m of page.messages) if ((m.role === "user" || m.role === "assistant") && m.text.trim()) transcript.push({ role: m.role, text: m.text });
          resume = { sessionId, transcript, turns: page.userTotal };
        }
        // P-SANDBOX.21 (ADR-0826 amendment 3): the engine's record of the worktree it just made, for the git broker.
        const worktree = lane?.ok ? laneWorktreeRecord(lane) : null;
        const r = await fleet.spawn({ cwd, model: typeof b.model === "string" && b.model ? b.model : undefined, name: typeof b.name === "string" && b.name ? b.name : undefined, ...(resume ? { resume } : {}), ...(worktree ? { worktree } : {}) });
        if (lane?.ok && !r.ok) await removeLaneWorktree(lane);
        return json({ ok: true, data: lane?.ok && r.ok ? { ...r, worktree: { path: lane.path, branch: lane.branch } } : r });
      }
      // P-FLEET.L3: lane prompts carry P-VISION.1 image blocks like /api/chat (defensively filtered,
      // capped at 6). The same filter guards the queue and its drain below.
      if (p === "/api/fleet/prompt" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; text?: unknown; images?: unknown; attachments?: unknown; stageId?: unknown }>(req);
        const laneId = String(b.laneId ?? "");
        // P-FLEET.STAGE1 (ADR-0609): with a stage id, a lane that is busy RIGHT NOW stages the prompt (raw text
        // and file ids, expanded at drain like any staged item) instead of refusing it. Checked again after the
        // attachment await, and stageIfBusy and prompt() both check synchronously, so no turn can start between.
        const stageId = parseStageId(b.stageId);
        const stageNow = (): Response | null => {
          if (!stageId) return null;
          const ids = parseAttachmentIds(b.attachments);
          if (ids.length && !managedAttachmentPolicy().enabled) return null; // the prompt path reports the refusal
          const r = fleet.stageIfBusy(laneId, String(b.text ?? ""), laneImages(b.images), ids, stageId);
          if (!r) return null;
          return ndjsonStream("fleet", async (emit) => { emit(r.ok ? { type: "staged", queued: r.queued ?? 0 } : { type: "error", message: r.reason ?? "could not stage the prompt" }); });
        };
        const early = stageNow();
        if (early) return early;
        // P-ATTACH.1 (ADR-0598): the staged files' block rides after the text; a refusal is the stream's error.
        const withFiles = await promptWithAttachments(String(b.text ?? ""), b.attachments);
        if (!withFiles.ok) { const error = withFiles.error; return ndjsonStream("fleet", async (emit) => { emit({ type: "error", message: error }); }); }
        const late = stageNow();
        if (late) return late;
        return ndjsonStream("fleet", (emit) => fleet.prompt(laneId, withFiles.text, emit, laneImages(b.images)));
      }
      // P-FLEET.L3: the staged-prompt queue - manager-owned (survives dock close), drained FIFO by the
      // renderer when the lane goes idle, so every drained turn streams into a visible card.
      // P-ATTACH.1 (ADR-0598): staged file ids are kept with the item and expanded (and scanned) at drain.
      if (p === "/api/fleet/queue" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; text?: unknown; images?: unknown; attachments?: unknown; stageId?: unknown }>(req);
        const ids = parseAttachmentIds(b.attachments);
        if (ids.length && !managedAttachmentPolicy().enabled) return json({ ok: true, data: { ok: false, reason: ATTACH_DISABLED } });
        // P-FLEET.STAGE1 (ADR-0609): the client's stage id makes a retried or doubled request stage once.
        return json({ ok: true, data: fleet.enqueue(String(b.laneId ?? ""), String(b.text ?? ""), laneImages(b.images), ids, parseStageId(b.stageId)) });
      }
      // P-DIFFNOTE.1 (ADR-0782): Review changes on a lane (lane_review.ts): its diff against its base, and the user's
      // line notes staged back on it as ONE prompt through the queue above. UI token only (never AGENT_ROUTES).
      if (p === "/api/fleet/review" && req.method === "GET") {
        const laneId = url.searchParams.get("laneId") ?? "";
        const lane = fleet.laneViews().find((l) => l.id === laneId);
        return json({ ok: true, data: lane ? await readLaneReview(lane.cwd) : { ok: false, reason: `unknown agent "${laneId}"` } });
      }
      if (p === "/api/fleet/review/send" && req.method === "POST") {
        const read = await readJsonCapped(req, 2 * 1024 * 1024);
        if (!read.ok) return json({ ok: true, data: { ok: false, reason: read.error } });
        const b = read.body && typeof read.body === "object" ? read.body as Record<string, unknown> : {};
        return json({ ok: true, data: await sendReviewNotes(String(b.laneId ?? ""), b.notes, parseStageId(b.stageId), {
          scan: async (text) => { const d = await scanAndDecideLarge(agentScanner(), text); return { block: d.block, reason: d.reason }; },
          enqueue: (laneId, text, stageId) => fleet.enqueue(laneId, text, [], [], stageId),
          audit: (reason) => emitSecurityEvent({ category: "scanner", type: "scanner_block", decision: "block", severity: "high", tool: "lane-review", reason: reason.slice(0, 200), sessionId: backend.currentSessionId() ?? undefined }),
        }) });
      }
      if (p === "/api/fleet/queue/remove" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; index?: unknown; expect?: unknown }>(req);
        // P-PUSH.PAR1 (ADR-pending): `expect` (the item's full text) guards a remove that lands seconds later.
        return json({ ok: true, data: fleet.queueRemove(String(b.laneId ?? ""), Number(b.index), typeof b.expect === "string" ? b.expect : undefined) });
      }
      // P-PUSH.PAR1 (ADR-pending): Copy and Push now read a staged item whole, without removing it.
      if (p === "/api/fleet/queue/peek" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; index?: unknown }>(req);
        return json({ ok: true, data: fleet.queuePeek(String(b.laneId ?? ""), Number(b.index)) });
      }
      // P-QUEUE-IMG.1 (ADR-0469): Update pulls a staged item (full text + its own images) back into the card.
      if (p === "/api/fleet/queue/take" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; index?: unknown }>(req);
        return json({ ok: true, data: fleet.queueTake(String(b.laneId ?? ""), Number(b.index)) });
      }
      if (p === "/api/fleet/queue/move" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; index?: unknown; dir?: unknown }>(req);
        return json({ ok: true, data: fleet.queueMove(String(b.laneId ?? ""), Number(b.index), Number(b.dir) < 0 ? -1 : 1) });
      }
      if (p === "/api/fleet/drain" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        const laneId = String(b.laneId ?? "");
        return ndjsonStream("fleet", (emit) => fleet.drain(laneId, emit, promptWithAttachments)); // P-ATTACH.1: files built at run time
      }
      // P-FLEET.L4 (ADR-0274): retry streams the re-sent last turn exactly like /api/fleet/prompt;
      // respawn revives an error/stopped lane IN PLACE (same id, memory carried) and returns its view.
      if (p === "/api/fleet/retry" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        const laneId = String(b.laneId ?? "");
        return ndjsonStream("fleet", (emit) => fleet.retry(laneId, emit));
      }
      if (p === "/api/fleet/respawn" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        return json({ ok: true, data: await fleet.respawn(String(b.laneId ?? "")) });
      }
      // `askId` is the `pendingApproval.id` the caller showed: only that request is answered.
      // P-FLEET.L6: answer carries an optional approval SCOPE - "session" remembers the pending ask's
      // kind for the lane's lifetime (only on an allow; the manager ignores scope on a deny, fail-closed).
      if (p === "/api/fleet/answer" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; askId?: unknown; allow?: unknown; scope?: unknown }>(req);
        if (b.scope !== undefined && b.scope !== "once" && b.scope !== "session") return json({ ok: false, error: `invalid scope "${String(b.scope)}"` });
        return json({ ok: true, data: fleet.answer(String(b.laneId ?? ""), typeof b.askId === "string" ? b.askId : "", b.allow === true, b.scope as "once" | "session" | undefined) });
      }
      // P-FLEET.L6: full auto-mode. laneId targets ONE lane; omitted applies to ALL lanes and persists
      // fleetAutoApprove as the default for new lanes. Turning auto ON anywhere is refused until the user
      // has explicitly accepted the risk once (fleetAutoRiskAcceptedAt; acceptRisk === true records it).
      // The in-omp security gate still scans every tool call in auto mode - only the human ask goes away.
      if (p === "/api/fleet/auto" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; on?: unknown; acceptRisk?: unknown }>(req);
        const on = b.on === true;
        if (on && !loadSettings().fleetAutoRiskAcceptedAt) {
          if (b.acceptRisk !== true) return json({ ok: false, error: "full auto-mode needs an explicit risk acceptance first" });
          const accepted = loadSettings(); accepted.fleetAutoRiskAcceptedAt = Date.now(); saveSettings(accepted); await settingsSaved(); // a load()-sourced object: secret deltas stay exact (ADR-0472)
        }
        const laneId = typeof b.laneId === "string" && b.laneId ? b.laneId : "";
        if (laneId) return json({ ok: true, data: fleet.setAuto(laneId, on) });
        if (!on) fleet.setAutoAll(false);
        const s = loadSettings(); s.fleetAutoApprove = on; saveSettings(s);
        await settingsSaved();
        if (on) fleet.setAutoAll(true);
        return json({ ok: true, data: { ok: true } });
      }
      if (p === "/api/fleet/cancel" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        return json({ ok: true, data: fleet.cancel(String(b.laneId ?? "")) });
      }
      if (p === "/api/fleet/stop" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        return json({ ok: true, data: fleet.stop(String(b.laneId ?? "")) });
      }
      // P-HOLDER.2 (ADR-0574): before an update installs, the IDE asks which lanes run (stuck, idle, working, and
      // which run from the install folder), and stops only the ones the person chose that are still idle or stuck.
      if (p === "/api/fleet/update-check" && req.method === "GET") return json({ ok: true, data: updateCheck((await fleet.status()).lanes) });
      if (p === "/api/fleet/stop-for-update" && req.method === "POST") {
        const b = await readBody<{ laneIds?: unknown }>(req);
        const ids = Array.isArray(b.laneIds) ? b.laneIds.filter((x): x is string => typeof x === "string").slice(0, 200) : [];
        const r = stopForUpdate(ids, (await fleet.status()).lanes, (id) => fleet.stop(id));
        if (r.stopped.length) console.log(`[fleet] stopped for an update: ${r.stopped.join(", ")}`);
        return json({ ok: true, data: r });
      }
      // The person chose to install (`on: true`): no held lane starts from the install folder from now on, and the
      // answer counts the starts from it still in progress (the install waits while any is). `on: false` lifts it.
      if (p === "/api/fleet/commit-install" && req.method === "POST") {
        const b = await readBody<{ on?: unknown }>(req);
        const on = b.on === true;
        const pending = laneHolders ? laneHolders.commitInstall(on) : 0;
        console.log(`[fleet] update install ${on ? "committed" : "released"} (${pending} start${pending === 1 ? "" : "s"} from the install folder in progress)`);
        return json({ ok: true, data: { committed: on, pending } });
      }
      // P-FLEET.L10: DISMISS a lane (stop parks it, this forgets it). Fail-closed on a live turn unless
      // the caller passes `force`, so one click can never destroy work in flight; the UI makes it a
      // two-step gesture instead. The lane's on-disk session log and its ledger line both survive, so a
      // dismissed lane is still reviewable on the timeline.
      if (p === "/api/fleet/remove" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; force?: unknown }>(req);
        const laneId = String(b.laneId ?? "");
        const existed = fleet.laneRunning(laneId) !== null;
        const r = fleet.remove(laneId, b.force === true);
        // ADR-0500: a dismissed controller lane is over for its controller too (it does not come back after a
        // restart, and a remote lane's review worktree is committed onto its branch and removed).
        if (existed && r.ok) await forgetControllerLane(controllerDeps, laneId);
        return json({ ok: true, data: r });
      }
      if (p === "/api/fleet/model" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown; model?: unknown }>(req);
        return json({ ok: true, data: await fleet.setModel(String(b.laneId ?? ""), String(b.model ?? "")) });
      }
      // P-FLEET.L8: the composer ATTACHES to a lane. Promotion does not move the ACP session - the
      // lane's omp child, cwd, and model are untouched - so it works MID-TURN and demotion is instant.
      // The response carries the lane's bounded transcript so the composer can render history without a
      // second round trip, and the manager writes the promote/demote provenance line itself.
      if (p === "/api/fleet/promote" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        return json({ ok: true, data: fleet.promote(String(b.laneId ?? "")) });
      }
      if (p === "/api/fleet/demote" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        const laneId = typeof b.laneId === "string" && b.laneId ? b.laneId : undefined;
        return json({ ok: true, data: fleet.demote(laneId) });
      }
      if (p === "/api/fleet/promoted") return json({ ok: true, data: { lane: fleet.promotedLane() } });
      // P-FLEET.L8: FOLLOW a lane's live events without owning its turn. This is what lets the composer
      // join a turn that is ALREADY RUNNING: fleet.observe() is a persistent sink that survives turn
      // boundaries and respawns, so a promote mid-turn starts streaming from the next chunk instead of
      // waiting for the turn to end. Distinct from /api/fleet/prompt, which OWNS a turn; a watcher must
      // never be able to start one.
      if (p === "/api/fleet/watch" && req.method === "POST") {
        const b = await readBody<{ laneId?: unknown }>(req);
        const laneId = String(b.laneId ?? "");
        if (!laneId) return json({ ok: false, error: "laneId is required" });
        return ndjsonStream("fleet-watch", async (emit) => {
          const gate = Promise.withResolvers<void>();
          const dispose = fleet.observe((id, e) => { if (id === laneId) emit(e); });
          // The stream lives until the CLIENT leaves. Without this it would resolve immediately and the
          // renderer would reconnect in a tight loop.
          const stop = () => { dispose(); gate.resolve(); };
          if (req.signal.aborted) stop();
          else req.signal.addEventListener("abort", stop, { once: true });
          const seed = fleet.laneTranscript(laneId);
          if (seed.length) emit({ type: "watch-seed", turns: seed });
          // The status as of NOW, after the observer is attached: a turn that ended between the promote
          // response and this subscription sends no further event, and the composer would keep treating
          // the lane as mid-turn (every send staged, nothing ever releasing it).
          const attached = fleet.promotedLane();
          if (attached?.id === laneId) emit({ type: "status", status: attached.status });
          await gate.promise;
        });
      }
      if (p === "/api/fleet/transcript") {
        const laneId = url.searchParams.get("laneId") ?? "";
        return json({ ok: true, data: { turns: fleet.laneTranscript(laneId) } });
      }
      // P-HEALTH.1: what the self-watch currently thinks, and a manual kick. The GET is read-only (it
      // takes no action), so the renderer can poll it beside the status poll; the POST forces one ladder
      // step, which is the "I do not want to wait for the next tick" button.
      //
      // NAMED `/api/session-health`, NOT `/api/health`: that path is already the ADR-0305 port-guard
      // nonce endpoint, and it is the ONE route deliberately exempt from the token gate above, because a
      // foreign process squatting the engine port has to be detectable before anything is authenticated.
      // Reusing it would have both shadowed this route (the guard is registered first and wins) and hung
      // session telemetry off an unauthenticated path.
      if (p === "/api/session-health" && req.method === "GET") return json({ ok: true, data: { master: backend.healthStatus(), lanes: await (rustLanes ?? fleet).healthReport(), progress: backend.progressView() } }); // P-PROGRESS.1: progress rides along
      if (p === "/api/session-health/tick" && req.method === "POST") {
        const [master, lanes] = await Promise.all([backend.healthTick(), (rustLanes ?? fleet).healthTick()]);
        return json({ ok: true, data: { master, lanes } });
      }
      // P-NETSTAT.1 (ADR-0423): the network indicator's feed. `model` only SELECTS a row of the fixed
      // provider-host table (probeTargetFor), so a caller can never make the engine fetch a URL of its
      // choosing; LUCID_NET_PROBE_URL is the operator's override for air-gapped or proxied networks.
      if (p === "/api/net-status") {
        const model = url.searchParams.get("model") || backend.activeModelName();
        const target = probeTargetFor(model, { override: process.env.LUCID_NET_PROBE_URL, asksageBase: asksageConfig().base });
        return json({ ok: true, data: await netProbe.check(target) });
      }
      // P-RECOVER.1 (ADR-0385): self-recovery the user can see. Behind the same token gate as every /api
      // route above. Every body field is type- and shape-checked before it reaches the backend or the
      // incident store (ids address files and ACP sessions, so a malformed one is a 400, never a lookup).
      // Nothing here submits anything: submission is the user opening the prefilled issue URL themselves.
      if (p === "/api/recovery/state" && req.method === "GET") {
        return json({ ok: true, data: { previous: PREVIOUS_SESSION, currentSessionId: backend.currentSessionId(), incidents: listIncidents().filter((m) => !m.seen).map(incidentView) } });
      }
      if (p === "/api/recovery/resume" && req.method === "POST") {
        const b = parseResumeBody(await readBody<unknown>(req).catch(() => null));
        if (!b.ok) return Response.json({ ok: false, error: b.error }, { status: 400 });
        const held = spokeHolding(b.value.sessionId); // P-SWITCH.2 (ADR-0404)
        if (held) return json({ ok: true, data: { ok: false, error: `That session is running in agent "${held.name}", so it was not reopened in Main.` } });
        return json({ ok: true, data: await backend.resumeSession(b.value.sessionId) });
      }
      if (p === "/api/recovery/recover" && req.method === "POST") return json({ ok: true, data: await backend.recoverMaster() });
      if (p === "/api/incidents" && req.method === "GET") {
        return json({ ok: true, data: listIncidents().map(incidentView) });
      }
      if (p === "/api/incidents/report" && req.method === "GET") {
        const q = parseIncidentIdBody({ id: url.searchParams.get("id") });
        if (!q.ok) return Response.json({ ok: false, error: q.error }, { status: 400 });
        // Rebuilt from the validated record (incident_store.ts), never a file's text: no path is read from
        // the metadata, and the report is redacted again on the way out.
        const markdown = incidentReport(q.value.id);
        if (markdown === null) return Response.json({ ok: false, error: "no such incident" }, { status: 404 });
        return json({ ok: true, data: { markdown } });
      }
      if (p === "/api/incidents/seen" && req.method === "POST") {
        const b = parseIncidentIdBody(await readBody<unknown>(req).catch(() => null));
        if (!b.ok) return Response.json({ ok: false, error: b.error }, { status: 400 });
        return json({ ok: true, data: { ok: markIncidentSeen(b.value.id) } });
      }
      if (p === "/api/incidents/update" && req.method === "POST") {
        const b = parseIncidentUpdate(await readBody<unknown>(req).catch(() => null));
        if (!b.ok) return Response.json({ ok: false, error: b.error }, { status: 400 });
        const { id, outcome, note } = b.value;
        // The store redacts the note (home folder included) before it is written.
        const meta = updateIncident(id, { outcome, events: note ? [{ at: Date.now(), what: note }] : [] });
        return json({ ok: true, data: meta ? incidentView(meta) : null });
      }
      // P-INTERJECT.1: mid-turn operator interjections. POST queues a note for "master" or a laneId
      // (store enforces trim/4000-char/8-note discipline; validation here mirrors it for a crisp error).
      // GET /pending returns AND clears atomically - the single consumer is the target's omp child
      // (interject_extension.ts polls it once per tool result via the token'd LUCID_INTERJECT_URL).
      // ADR-0414: a note for a session that does not exist is refused (`unknown-target`). `live: true`
      // marks the USER's push (Push now, Check in), which is also refused (`idle`) when the target's turn
      // is not running, because a push parked on an idle target is read by nothing until some later turn.
      // Every refusal carries `code` + `error`; the renderer shows the reason and keeps the text.
      if (p === "/api/interject" && req.method === "POST") {
        const b = await readBody<{ target?: unknown; text?: unknown; live?: unknown; guest?: unknown }>(req);
        const target = String(b.target ?? "").trim();
        const running = target === "master" ? backend.turnStatus()?.running === true : (rustLanes ?? fleet).laneRunning(target);
        if (b.guest === true && target === "master" && running) backend.guestSpoke(); // P-AUTO.FULL2 (ADR-0865)
        const r = addInterject(target, String(b.text ?? ""), { running, live: b.live === true }, b.guest === true);
        return r.ok ? json({ ok: true, data: { pending: pendingInterjectCount(target) } }) : json({ ok: false, code: r.code, error: r.reason });
      }
      // P-LIVENESS.1 (ADR-0418): the user's "Stop command" on a call marked likely stuck. Ends only the
      // processes the open call started ("master" or a laneId), queues a note so the agent knows why, and
      // leaves the turn running.
      if (p === "/api/liveness/stop-call" && req.method === "POST") {
        const b = await readBody<{ target?: unknown }>(req);
        const target = String(b.target ?? "").trim();
        if (!target) return json({ ok: false, error: "target required" });
        const r = target === "master" ? await backend.stopOpenCall() : await (rustLanes ?? fleet).stopOpenCall(target);
        return json({ ok: true, data: r });
      }
      if (p === "/api/interject/pending" && req.method === "GET") {
        const target = String(url.searchParams.get("target") ?? "").trim();
        // P-OWN.1: peer notes ride the same drain as a separate kind; the child marks them untrusted.
        return json({ ok: true, data: { notes: target ? drainInterjects(target) : [], peer: target ? drainPeerNotes(target) : [] } });
      }
      // P-OWN.1: one checkout, known writers. `peers` is what the checkin_peers tool and the prompt
      // briefing read; `gate` is asked by the commit_gate extension before a bash `git` call runs;
      // `checkin` queues an agent-to-agent note and `checkin/reply` waits for one. Every caller is an
      // omp child carrying its own LUCID_INTERJECT_TARGET as `target`/`from`; the engine never trusts a
      // child to speak for another session beyond that name (a wrong name only mislabels a note, and the
      // note is delivered as untrusted peer data either way).
      if (p === "/api/checkout/peers" && req.method === "GET") {
        const target = String(url.searchParams.get("target") ?? "").trim();
        const cwd = String(url.searchParams.get("cwd") ?? "").trim() || currentWorkspace();
        if (!target) return json({ ok: false, error: "target required" });
        await rustLanes?.refresh();
        return json({ ok: true, data: await checkouts.peers(target, cwd) });
      }
      // POST { command }. GET with &command= is what a held lane started before that sends.
      if (p === "/api/checkout/gate" && (req.method === "POST" || req.method === "GET")) {
        const target = String(url.searchParams.get("target") ?? "").trim();
        const cwd = String(url.searchParams.get("cwd") ?? "").trim() || currentWorkspace();
        const command = String((req.method === "POST" ? (await readBody<{ command?: unknown }>(req)).command : url.searchParams.get("command")) ?? "");
        if (!target) return json({ ok: false, error: "target required" });
        await rustLanes?.refresh();
        const d = await checkouts.gate(target, cwd, command);
        if (d.block) emitSecurityEvent({ category: "exec", type: "checkout_gate", decision: "block", severity: "low", tool: "git", reason: (d.reason ?? "").slice(0, 200) });
        return json({ ok: true, data: d });
      }
      // P-WAIT.1: a write/edit is about to run. Claim its file(s) for the caller's running turn, waiting
      // (bounded by waitMs, under omp's 30 s hook limit) only while ANOTHER worker's running turn holds one of
      // them. The caller's card or HUD says whom it waits for; a refusal names the holder for the model. An
      // unknown caller is let through: this is coordination between cooperating agents, not a trust boundary.
      if (p === "/api/checkout/write" && req.method === "GET") {
        const target = String(url.searchParams.get("target") ?? "").trim();
        const cwd = String(url.searchParams.get("cwd") ?? "").trim() || currentWorkspace();
        const paths = url.searchParams.getAll("path").map((s) => s.trim()).filter(Boolean);
        const waitMs = Math.min(WRITE_WAIT_MAX_MS, Math.max(0, Number(url.searchParams.get("waitMs")) || 0));
        if (!target || paths.length === 0) return json({ ok: false, error: "target and path required" });
        if (target !== "master") await rustLanes?.refresh();
        const lane = target === "master" ? null : (rustLanes ?? fleet).sessionsView().find((s) => s.id === target);
        if (target !== "master" && !lane) return json({ ok: true, data: { block: false } });
        const me = lane ? { id: lane.id, name: lane.name } : { id: "master", name: "Main" };
        const onWait = (w: WaitView | null) => { if (lane) (rustLanes ?? fleet).noteWriteWait(lane.id, w); else backend.noteWriteWait(w); };
        const startedAt = Date.now();
        const v = await backend.writeClaims.acquire(me, paths, cwd, { waitMs, onWait });
        return json({ ok: true, data: v.held ? { block: true, reason: writeRefusal(v, Date.now() - startedAt) } : { block: false } });
      }
      if (p === "/api/checkin" && req.method === "POST") {
        const b = await readBody<{ from?: unknown; to?: unknown; text?: unknown }>(req);
        const from = String(b.from ?? "").trim();
        const to = String(b.to ?? "").trim();
        const known = [{ id: "master", name: "main composer" }, ...(rustLanes ?? fleet).sessionsView()];
        const sender = known.find((s) => s.id === from);
        if (!sender) return json({ ok: true, data: { ok: false, reason: `unknown sender "${from}"` } });
        if (!known.some((s) => s.id === to)) return json({ ok: true, data: { ok: false, reason: `unknown session "${to}" - call checkin_peers for the live ids` } });
        return json({ ok: true, data: addPeerNote(to, from, sender.name, String(b.text ?? "")) });
      }
      if (p === "/api/checkin/reply" && req.method === "GET") {
        const target = String(url.searchParams.get("target") ?? "").trim();
        const from = String(url.searchParams.get("from") ?? "").trim();
        const timeoutMs = Math.min(90_000, Math.max(0, Number(url.searchParams.get("timeoutMs")) || 0));
        if (!target || !from) return json({ ok: false, error: "target and from required" });
        return json({ ok: true, data: { reply: await awaitPeerReply(target, from, timeoutMs) } });
      }
      // P-INTERJECT.1: the unified Processes list (master turn, live lanes, import job, wave-2 browsers).
      if (p === "/api/processes") return json({ ok: true, data: { processes: await buildProcessViews() } });
      if (p === "/api/chat/status" && req.method === "GET") return json({ data: backend.turnStatus() });
      // Recovery subscribes to exactly one execution; it never sends another model prompt.
      if (p === "/api/chat/attach" && req.method === "POST") {
        const body = await readBody<{ turnId?: unknown; requestId?: unknown }>(req);
        if ((body.turnId !== undefined && typeof body.turnId !== "string") || (body.requestId !== undefined && typeof body.requestId !== "string")) {
          return Response.json({ ok: false, error: "turnId and requestId must be strings" }, { status: 400 });
        }
        const status = backend.turnStatus(body.turnId, body.requestId);
        if (!status) return Response.json({ ok: false, error: "The requested chat turn is no longer available. A different turn will not be attached." }, { status: 409 });
        // No await between identity validation and synchronous observer attachment.
        return ndjsonStream("chat-attach", async (emit, connectionAbort) => {
          const attachment = backend.attachTurn(emit, status.turnId, connectionAbort);
          try { await attachment.ended; } finally { attachment.detach(); }
        }, req.signal);
      }
      if (p === "/api/chat" && req.method === "POST") {
        const { text, images, from, share, requestId, attachments } = await readBody<{ text?: unknown; images?: unknown; from?: unknown; share?: unknown; requestId?: unknown; attachments?: unknown }>(req);
        if (requestId !== undefined && typeof requestId !== "string") return Response.json({ ok: false, error: "requestId must be a string" }, { status: 400 });
        const asked = await askOfChat({ text, share, attachments }, backend.activeModelName());
        if ("refused" in asked) return ndjsonStream("chat", async (emit) => { emit({ type: "error", message: asked.refused }); emit({ type: "done" }); }, req.signal);
        // P-VISION.1 (ADR-0136): pasted-image content blocks ride alongside the text (defensively filtered).
        const imgs = Array.isArray(images)
          ? images.filter((im): im is { data: string; mimeType: string } => !!im && typeof (im as { data?: unknown }).data === "string" && typeof (im as { mimeType?: unknown }).mimeType === "string").slice(0, 6)
          : undefined;
        const { text: modelPrompt, shown: prompt, note: noteText } = asked;
        // P-COLLAB.3 (ADR-0192): when a share is live, mirror this turn to view-only guests. The tap is a
        // best-effort passthrough — a collab failure must never break the local chat stream.
        // P-COLLAB.15: `from` (present for a guest-driven turn) attributes the broadcast; else the host authors it.
        const turnFrom = guestName(from);
        if (runningShare().active) { try { runningShare().tapUserTurn(prompt, turnFrom); } catch { /* non-fatal */ } }
        // P-REATTACH.1 + P-INTERJECT.1: a prompt that arrives while the master turn is RUNNING is an
        // INTERJECTION, not a superseding turn. The old path called backend.prompt() unconditionally,
        // which silently stole the running turn's listener and raced a second session/prompt onto the
        // same session - omp canceled the in-flight turn (stopReason=cancelled), the new stream never
        // saw the events, and the composer froze on a blinking cursor while work continued invisibly.
        // Now: attach THIS stream as the running turn's live output, then queue the text on the
        // interject store (delivered into the turn at its next tool boundary). Attach BEFORE queueing:
        // if the turn ended in the race, fall through to a normal prompt and no orphan note is left.
        const runPrompt = async (emit: (e: unknown) => void, connectionAbort: AbortSignal) => {
          const execution = backend.prompt(modelPrompt, emit, imgs, { signal: connectionAbort, prompt, requestId, guest: turnFrom !== undefined });
          // Sharing observes execution independently of the originating browser connection.
          const shared = runningShare().active ? backend.attachTurn((event) => {
            try { runningShare().tapEvent(event as unknown as Parameters<typeof collabManager.tapEvent>[0]); } catch { /* non-fatal */ }
          }) : undefined;
          try { await execution; }
          catch (e) {
            // P-RECOVER.1 (ADR-0385): the stream wrapper masks every error as "The chat stream failed.", which
            // hid the one refusal the window can act on. Pass exactly that fixed text through; nothing else.
            if (!(e instanceof Error) || e.message !== TURN_ALREADY_RUNNING) throw e;
            emit({ type: "error", message: TURN_ALREADY_RUNNING });
            emit({ type: "done" });
          }
          finally { shared?.detach(); }
        };
        const activeTurn = backend.turnStatus();
        if (activeTurn?.running) {
          return ndjsonStream("chat-interject", async (emit, connectionAbort) => {
            // Said before the turn's snapshot, which would tell the window that the message was taken. No await until the
            // attachment, so a turn that runs here still runs there.
            const returned = !!imgs?.length && backend.turnStatus()?.turnId === activeTurn.turnId && backend.turnStatus()?.running === true;
            if (returned) emit({ type: "note", text: IMAGES_NOT_ADDED, returned });
            const attachment = backend.attachTurn(emit, activeTurn.turnId, connectionAbort);
            if (!attachment.attached || !attachment.running) { attachment.detach(); await runPrompt(emit, connectionAbort); return; }
            if (!returned && noteText && turnFrom !== undefined) backend.guestSpoke(); // P-AUTO.FULL2 (ADR-0865)
            const lost = !returned && noteText ? notAddedText(addInterject("master", noteText, undefined, turnFrom !== undefined)) : null;
            if (lost) emit({ type: "note", text: lost });
            try { await attachment.ended; } finally { attachment.detach(); }
          }, req.signal);
        }
        return ndjsonStream("chat", runPrompt, req.signal);
      }
      // P-COLLAB.3 (ADR-0192): live session sharing. `status` is the Share panel's poll; `start` mints a
      // room + view/full links + stands up the host (fail-closed if no relay is authorized); `stop` ends it.
      // `relay` GET/POST reads + configures the authorized relay (self-hosted default, public opt-in).
      // P-COLLAB.22 (ADR-0847): `relay` is what the renderer's direct peer-to-peer host signals through, so it is
      // handed out only when hosting policy approves it; otherwise `relayRefused` carries the reason.
      if (p === "/api/collab/status") return json({ ok: true, data: { ...collabManager.status(), ...relayForHosting(collabManager.authorizedRelay()), ...(collabShareEnded && !collabManager.active ? { shareEnded: collabShareEnded } : {}) } });
      // P-REMOTE.2c: the renderer pushes a fresh Firebase ID token for the GATED hosted relay. Token-gated like
      // every /api call; the token itself is never logged or echoed back (only whether one is now cached).
      if (p === "/api/collab/token" && req.method === "POST") {
        const b = await readBody<{ idToken?: unknown; expiresAt?: unknown }>(req);
        const idToken = typeof b.idToken === "string" ? b.idToken : "";
        const expiresAt = Number(b.expiresAt);
        if (!idToken) { relayTokenCache.clear(); return json({ ok: true, data: { present: false } }); }
        relayTokenCache.set(idToken, expiresAt);
        return json({ ok: true, data: { present: relayTokenCache.present } });
      }
      if (p === "/api/collab/start" && req.method === "POST") {
        const b = await readBody<{ allowEdit?: unknown; favModels?: unknown }>(req);
        // P-REMOTE.11b: snapshot the renderer's favorite models for the guest picker (validated, capped).
        collabFavModels = favModelsOf(b.favModels);
        pendingGuestPrompt = null; guestAbortRequested = false; pendingGuestModel = null; pendingGuestWorkspace = null; // fresh inbox per share
        try {
          collabShareEnded = null;
          const status = await collabManager.start({ allowEdit: b.allowEdit === true });
          // P-COLLAB.18: audit the RELAY share start (metadata only).
          recordCollabShareStarted({ transport: "relay", access: status.allowEdit ? "edit" : "view", roomId: status.roomId, relaySource: status.relaySource });
          return json({ ok: true, data: status });
        }
        catch (e) { return json({ ok: false, error: e instanceof RelayRefusedError ? e.message : clientError(e, "could not start the share") }); }
      }
      if (p === "/api/collab/stop" && req.method === "POST") {
        const prev = collabManager.status(); // capture the roomId/access before the share is torn down
        collabShareEnded = null;
        pendingGuestPrompt = null; guestAbortRequested = false; pendingGuestModel = null; pendingGuestWorkspace = null;
        const data = collabManager.stop("host ended the session");
        if (prev.active) recordCollabShareStopped({ transport: "relay", access: prev.allowEdit ? "edit" : "view", roomId: prev.roomId, relaySource: prev.relaySource });
        return json({ ok: true, data });
      }
      // P-PREVIEW-PWA.1 (ADR-0237): broadcast a Preview-panel snapshot to RELAY guests. The renderer captured +
      // downscaled it; we just tap it into the live CollabHost (E2E-sealed, relay sees only ciphertext). Fail-
      // closed: no active relay share OR a non-image payload -> sent:false, nothing broadcast.
      if (p === "/api/collab/preview" && req.method === "POST") {
        const b = await readBody<{ image?: unknown; label?: unknown }>(req);
        const image = typeof b.image === "string" ? b.image : "";
        const label = typeof b.label === "string" ? b.label.slice(0, 120) : undefined;
        if (!collabManager.active || !image.startsWith("data:image/")) return json({ ok: true, data: { sent: false } });
        try { collabManager.tapEvent({ type: "preview-snapshot", image, ...(label ? { label } : {}) }); } catch { /* non-fatal */ }
        return json({ ok: true, data: { sent: true } });
      }
      // P-COLLAB.13 (ADR-0198): the HOST renderer polls this while sharing with edit; it runs any pending
      // guest prompt through its own composer (gate + approvals) + aborts on request. Consume-on-read.
      if (p === "/api/collab/guest-inbox") {
        // P-COLLAB.14: also carry a guest's model / already-used-folder pick (workspace as a host-LOCAL path -
        // resolved from the opaque id here, never sent to the guest). Consume-on-read like prompt/abort.
        const out = { prompt: pendingGuestPrompt, abort: guestAbortRequested, model: pendingGuestModel, workspace: pendingGuestWorkspace };
        pendingGuestPrompt = null; guestAbortRequested = false; pendingGuestModel = null; pendingGuestWorkspace = null;
        return json({ ok: true, data: out });
      }
      // The connected GUEST drives the host (EDIT access only - CollabGuest.sendPrompt no-ops when read-only).
      if (p === "/api/collab/guest-prompt" && req.method === "POST") {
        const b = await readBody<{ text?: unknown; images?: unknown }>(req);
        const g = collabGuest?.guest;
        if (!g) return json({ ok: false, error: "you are not connected to a shared session" });
        // P-REMOTE.8: a desktop watch-guest may attach images too (validated image data URLs).
        const images = Array.isArray(b.images) ? b.images.filter((s): s is string => typeof s === "string") : undefined;
        const sent = g.sendPrompt(String(b.text ?? ""), images);
        return sent ? json({ ok: true, data: { sent: true } }) : json({ ok: false, error: "you are watching read-only - ask the host for an edit link" });
      }
      if (p === "/api/collab/guest-abort" && req.method === "POST") { collabGuest?.guest.abort(); return json({ ok: true, data: { aborted: true } }); }
      // P-COLLAB.14: the connected GUEST switches the host's active model / already-used folder (EDIT access
      // only - CollabGuest.setModel/setWorkspace no-op when read-only or the pick isn't in the offered list).
      if (p === "/api/collab/guest-model" && req.method === "POST") {
        const b = await readBody<{ value?: unknown }>(req);
        const g = collabGuest?.guest;
        if (!g) return json({ ok: false, error: "you are not connected to a shared session" });
        return g.setModel(String(b.value ?? "")) ? json({ ok: true, data: { sent: true } }) : json({ ok: false, error: "you can't switch the model here - ask the host for an edit link" });
      }
      if (p === "/api/collab/guest-workspace" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const g = collabGuest?.guest;
        if (!g) return json({ ok: false, error: "you are not connected to a shared session" });
        return g.setWorkspace(String(b.id ?? "")) ? json({ ok: true, data: { sent: true } }) : json({ ok: false, error: "you can't switch the folder here - ask the host for an edit link" });
      }
      if (p === "/api/collab/relay" && req.method === "GET") return json({ ok: true, data: { relay: collabRelayConfig() } });
      if (p === "/api/collab/relay" && req.method === "POST") {
        const b = await readBody<{ url?: unknown; publicOptIn?: unknown }>(req);
        if (typeof b.url === "string" && b.url.trim() && !isRelayWsUrl(b.url.trim())) return json({ ok: false, error: "a relay address starts with ws:// or wss://" });
        collabShareEnded = null;
        setCollabRelay({
          ...(typeof b.url === "string" ? { url: b.url } : {}),
          ...(typeof b.publicOptIn === "boolean" ? { publicOptIn: b.publicOptIn } : {}),
        });
        await settingsSaved();
        return json({ ok: true, data: { relay: collabRelayConfig() } });
      }
      // P-COLLAB.17 (ADR-0202): the "prefer direct P2P (WebRTC)" preference + STUN/TURN config. The renderer
      // owns the P2P host/guest (RTCPeerConnection is renderer-only); this just persists the choice + servers,
      // and reports the org lock so the toggle disables under managed policy. `guestName` labels a P2P watcher.
      if (p === "/api/collab/p2p" && req.method === "GET") {
        return json({ ok: true, data: { config: collabP2PConfig(), guestName: collabDisplayName(), managed: { locked: managedLocks(managedConfig().config).collab } } });
      }
      if (p === "/api/collab/p2p" && req.method === "POST") {
        if (managedLocks(managedConfig().config).collab) return json({ ok: false, error: "collaboration settings are locked by your organization" });
        const b = await readBody<{ preferDirect?: unknown; iceUrls?: unknown; turnUsername?: unknown; turnCredential?: unknown }>(req);
        setCollabP2P({
          ...(typeof b.preferDirect === "boolean" ? { preferDirect: b.preferDirect } : {}),
          ...(Array.isArray(b.iceUrls) ? { iceUrls: b.iceUrls.map((u) => String(u)) } : {}),
          ...(typeof b.turnUsername === "string" ? { turnUsername: b.turnUsername } : {}),
          ...(typeof b.turnCredential === "string" ? { turnCredential: b.turnCredential } : {}),
        });
        await settingsSaved();
        return json({ ok: true, data: { config: collabP2PConfig() } });
      }
      // P-COLLAB.17: authorize a relay endpoint for a DIRECT P2P join BEFORE the renderer connects to it - the
      // same fail-closed managed `allowedRelays` gate the backend join path applies (so P2P can't bypass policy).
      if (p === "/api/collab/authorize-connect" && req.method === "POST") {
        const b = await readBody<{ endpoint?: unknown }>(req);
        const endpoint = String(b.endpoint ?? "").trim();
        if (!endpoint) return json({ ok: false, error: "no relay endpoint" });
        const authz = authorizeRelayConnect(endpoint, managedConfig().config);
        return json({ ok: authz.ok, ...(authz.ok ? {} : { error: authz.reason }) });
      }
      // P-COLLAB.22 (ADR-0847): the hosting relay check for the renderer's direct peer-to-peer share, asked
      // again on each reconnect.
      if (p === "/api/collab/authorize-host" && req.method === "POST") {
        const b = await readBody<{ wsBase?: unknown }>(req);
        const wsBase = String(b.wsBase ?? "").trim();
        if (!wsBase) return json({ ok: false, error: "no relay endpoint" });
        const authz = hostingRelayAuthzNow({ wsBase, httpBase: "", label: "", source: "external" }, servingRelayBase());
        return json({ ok: authz.ok, ...(authz.ok ? {} : { error: authz.reason }) });
      }
      // P-COLLAB.18 (ADR-0204): the RENDERER hosts a direct-P2P share itself (RTCPeerConnection is renderer-only)
      // and can't write the audit log, so it reports its share/join lifecycle here. Fail-closed: the action is a
      // CLOSED set (recordCollabAudit refuses anything else) and the metadata is whitelisted - the renderer can
      // never name an off-enum event or smuggle a key/link/content field into the trail.
      if (p === "/api/collab/audit" && req.method === "POST") {
        const b = await readBody<{ action?: unknown; meta?: unknown }>(req);
        const ok = recordCollabAudit(b.action, b.meta);
        if (ok && b.action === "share_started") collabShareEnded = null; // P-COLLAB.22: a direct share started
        return json({ ok });
      }
      // P-COLLAB.7 (ADR-0193): the "be the relay" toggle - host the embedded relay on this device.
      // `serve` is governance-gated + fail-closed; `status` drives the toggle (running + bind + managed lock).
      if (p === "/api/collab/relay/status") return json({ ok: true, data: relayServeStatus() });
      if (p === "/api/collab/relay/serve" && req.method === "POST") {
        const b = await readBody<{ enabled?: unknown; host?: unknown; port?: unknown }>(req);
        if (b.enabled === false) { stopRelay(); return json({ ok: true, data: relayServeStatus() }); }
        const host = typeof b.host === "string" && b.host.trim() ? b.host.trim() : "127.0.0.1";
        const port = Number.isFinite(Number(b.port)) && Number(b.port) > 0 ? Number(b.port) : DEFAULT_RELAY_PORT;
        const r = serveRelay(host, port);
        return r.ok ? json({ ok: true, data: relayServeStatus() }) : json({ ok: false, error: r.error });
      }
      // P-COLLAB.10 (ADR-0196): JOIN a shared session as a read-only guest. Parse the pasted invite, resolve +
      // authorize the relay endpoint (fail-closed via managed allowedRelays), connect a CollabGuest, and stream
      // its view (welcome / event / state / error / end) to the renderer as NDJSON until it ends. `leave` stops.
      if (p === "/api/collab/leave" && req.method === "POST") { leaveCollabGuest(); return json({ ok: true, data: { left: true } }); }
      if (p === "/api/collab/join" && req.method === "POST") {
        const b = await readBody<{ link?: unknown }>(req);
        let parsed;
        try { parsed = parseShareLink(String(b.link ?? "")); } catch { return json({ ok: false, error: "that invite link is malformed" }); }
        const relayBase = parsed.relay || effectiveRelay()?.wsBase || null;
        if (!relayBase) return json({ ok: false, error: "this link carries no relay, and no relay is configured to fall back to" });
        const authz = authorizeRelayConnect(relayBase, managedConfig().config);
        if (!authz.ok) return json({ ok: false, error: authz.reason });
        leaveCollabGuest(); // Phase 1: one watched session at a time
        return ndjsonStream("collab-join", (emit) => new Promise<void>((resolve) => {
          void (async () => {
            let key: CryptoKey;
            try { key = await importRoomKey(parsed.key); } catch { emit({ kind: "error", message: "the invite link's key is invalid" }); resolve(); return; }
            const wsUrl = `${relayBase.replace(/\/+$/, "")}/r/${parsed.roomId}`;
            // NOTE (P-REMOTE.2c): the desktop watching ANOTHER host stays anonymous here - gated-relay watch
            // (presenting this device's token as a guest) is out of scope; the phone is the guest that matters.
            const sock = new CollabSocket({ wsUrl, role: "guest", key });
            const guest = new CollabGuest(sock, { name: collabDisplayName(), writeToken: parsed.writeToken }, {
              onWelcome: (w) => emit({ kind: "welcome", header: w.header, transcript: w.transcript, participants: w.participants, readOnly: w.readOnly }),
              onEvent: (e) => emit({ kind: "event", event: e }),
              onState: (participants, model, contextPct) => emit({ kind: "state", participants, model, contextPct }),
              onError: (m) => emit({ kind: "error", message: m }),
              onEnd: (reason) => { emit({ kind: "end", reason }); if (collabGuest?.guest === guest) collabGuest = null; resolve(); },
            });
            collabGuest = { guest, sock };
            guest.start();
          })();
        }));
      }
      // P-GOAL.1 (ADR-0046): run a /goal loop — maker iterations + a separate verifiable checker, capped
      // and gated. Streams the same NDJSON chat events plus goal-iter / goal-check / goal-done / goal-stop.
      // P-GOAL.4: loops that stopped without meeting their condition (resumable from their memory file).
      // P-GOAL.6 (ADR-0048): the /goal checker MODEL — a distinct, cheaper judge. GET returns the saved
      // choice + the auto recommendation + the accessible list; POST persists the choice ("" = auto).
      if (p === "/api/checker-model" && req.method === "GET") { await backend.listsThere(); return json({ ok: true, data: backend.checkerModelInfo() }); }
      if (p === "/api/checker-model" && req.method === "POST") {
        const b = await readBody<{ value?: unknown }>(req);
        await backend.listsThere();
        backend.setCheckerModelChoice(String(b.value ?? ""));
        await settingsSaved();
        return json({ ok: true, data: backend.checkerModelInfo() });
      }
      if (p === "/api/goal/resumable") return json({ ok: true, data: listResumableLoops(currentWorkspace()) });
      // P-GOAL.14 (ADR-0112): browse PAST After-Action Reports for this workspace. GET lists them
      // (most-recent first); GET with ?rel= returns one report's markdown (confined to .omp/loops/).
      if (p === "/api/goal/reports") {
        const rel = url.searchParams.get("rel");
        if (rel) { const md = readGoalReport(currentWorkspace(), rel); return md != null ? json({ ok: true, data: { rel, markdown: md } }) : json({ ok: false, error: "report not found" }); }
        return json({ ok: true, data: listGoalReports(currentWorkspace()) });
      }
      // P-GOAL.10 (ADR-0055): cross-run evaluation — success rate / avg iters / failure breakdown + recent runs.
      if (p === "/api/goal/stats") return json({ ok: true, data: backend.loopRunStats() });
      // P-GOAL.12 (ADR-0057): Pre-Flight Audit — git scopes for the picker, and the readiness/design pass.
      if (p === "/api/goal/scopes") return json({ ok: true, data: await backend.loopScopes() });
      if (p === "/api/goal/preflight" && req.method === "POST") {
        const b = await readBody<Record<string, unknown>>(req);
        const spec = {
          goal: String(b.goal ?? ""), command: b.command ? String(b.command) : undefined, scope: b.scope ? String(b.scope) : undefined,
          budgetUsd: Number(b.budgetUsd) || 0, maxIters: Number(b.maxIters) || undefined, checkerIsCheap: b.checkerIsCheap === true,
          doneDefinition: b.doneDefinition ? String(b.doneDefinition) : undefined, nonGoals: b.nonGoals ? String(b.nonGoals) : undefined,
          risks: b.risks ? String(b.risks) : undefined, feedback: b.feedback ? String(b.feedback) : undefined,
        };
        return json({ ok: true, data: await backend.preflightAudit(spec) });
      }
      if (p === "/api/goal" && req.method === "POST") {
        const b = await readBody<{ goal?: unknown; condition?: unknown; command?: unknown; maxIters?: unknown; resume?: unknown; budgetUsd?: unknown; criteria?: unknown; dial?: unknown }>(req);
        return ndjsonStream("goal", (emit) => backend.runGoal(
          { goal: String(b.goal ?? ""), condition: String(b.condition ?? ""), command: b.command ? String(b.command) : undefined, maxIters: Number(b.maxIters) || 6, resume: b.resume ? String(b.resume) : undefined, budgetUsd: Number(b.budgetUsd) || 0, criteria: b.criteria ? String(b.criteria) : undefined, dial: parseLoopDial(b.dial) },
          emit,
        ));
      }

      // P-GOAL.5 (ADR-0047): scheduled AUTOMATIONS — saved /goal specs the in-process scheduler runs on a
      // cadence (interval or daily) while the app is open. Created DISABLED; the user arms each explicitly.
      if (p === "/api/automations" && req.method === "GET") return json({ ok: true, data: listAutomations(currentWorkspace()).map(scheduleView) });
      if (p === "/api/automations" && req.method === "POST") {
        const b = await readBody<{ goal?: unknown; condition?: unknown; command?: unknown; maxIters?: unknown; cadence?: unknown; kind?: unknown; agentSpecId?: unknown; agentPrompt?: unknown; agentModel?: unknown; fullAuto?: unknown; acceptRisk?: unknown }>(req);
        const cadence = normalizeCadence(b.cadence);
        if (!cadence) return json({ ok: false, error: "invalid cadence" });
        const a = createAutomation(currentWorkspace(),
          {
            goal: String(b.goal ?? ""), condition: b.condition ? String(b.condition) : undefined, command: b.command ? String(b.command) : undefined, maxIters: Number(b.maxIters) || 6, cadence,
            // P-AGENT.14: scheduled built-agent runs (created DISARMED like every automation)
            kind: b.kind === "agent" ? "agent" : undefined,
            agentSpecId: b.agentSpecId ? String(b.agentSpecId) : undefined,
            agentPrompt: b.agentPrompt ? String(b.agentPrompt) : undefined,
            agentModel: b.agentModel ? String(b.agentModel) : undefined,
          },
          Date.now().toString(36) + Math.floor(Math.random() * 1e6).toString(36), Date.now());
        if (!a) return json({ ok: false, error: "could not create (check the goal/agent fields)" });
        if (b.fullAuto === true) setScheduleFullAuto(a, true, b.acceptRisk === true); // refused: the answer shows it off
        return json({ ok: true, data: scheduleView(a) });
      }
      if (p === "/api/automations/full-auto" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; on?: unknown; acceptRisk?: unknown }>(req);
        const a = listAutomations(currentWorkspace()).find((x) => x.id === String(b.id ?? ""));
        if (!a) return json({ ok: false, error: "not found" });
        const refused = setScheduleFullAuto(a, b.on === true, b.acceptRisk === true);
        return refused ? json({ ok: false, error: refused }) : json({ ok: true, data: scheduleView(a) });
      }
      if (p === "/api/automations/enable" && req.method === "POST") {
        const b = await readBody<{ id?: unknown; enabled?: unknown }>(req);
        const a = updateAutomation(currentWorkspace(), String(b.id ?? ""), { enabled: !!b.enabled });
        return a ? json({ ok: true, data: scheduleView(a) }) : json({ ok: false, error: "not found" });
      }
      if (p === "/api/automations/delete" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        const gone = listAutomations(currentWorkspace()).find((x) => x.id === String(b.id ?? ""));
        if (gone && scheduleView(gone).fullAuto) setScheduleFullAuto(gone, false, false);
        return json({ ok: deleteAutomation(currentWorkspace(), String(b.id ?? "")), data: { deleted: true } });
      }
      if (p === "/api/automations/run" && req.method === "POST") {
        const b = await readBody<{ id?: unknown }>(req);
        return ndjsonStream("automation", async (emit) => { await backend.runAutomation(String(b.id ?? ""), emit); });
      }

      const rel = p === "/" ? "index.html" : p.replace(/^\/+/, "");
      // ADR-0024: serve the HTML with the per-launch token injected as a meta tag. Same-origin
      // policy keeps a cross-origin page from reading this response body, so the token stays secret
      // to the real renderer; no-store so it's never cached across launches.
      // P-TRAINER.7: trainer.html is a same-origin iframe that calls the token-gated /api/trainer routes, so
      // it needs the per-launch token meta injected exactly like index.html.
      // P-SANDBOX.15 (ADR-0396): NOT when an Electron main launched us. `GET /` needs no token, so any local
      // process (the agent's own curl included) could read the meta tag; under Electron the preload fetches
      // the token from main over IPC instead. Only a standalone browser dev run (`bun run web`) still injects.
      if (rel === "index.html" || rel === "trainer.html") {
        const html = (await Bun.file(join(ROOT, rel)).text())
          // ADR-0458: the window and taskbar title is the page title, so Creator beside Agent reads "Lucid Creator".
          .replace("<title>Lucid Agent</title>", `<title>${BUILD.displayName}</title>`)
          // P-WAKE.1: nor when `lucid job wake` spawned us: that engine runs unattended with no window to serve.
          .replace("</head>", injectTokenMeta({ hasMain: HAS_MAIN, wakeSpawned: WAKE_SPAWNED, cliSpawned: CLI_SPAWNED }) ? `  <meta name="lucid-token" content="${TOKEN}">\n</head>` : "</head>");
        return new Response(html, { headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" } });
      }
      const file = Bun.file(join(ROOT, rel));
      if (await file.exists()) {
        const ext = rel.slice(rel.lastIndexOf("."));
        const ct = CT[ext] ?? "application/octet-stream";
        // Text assets (css/js/svg) must stay fresh so edits show on reload; cache only binary assets
        // (images/fonts), which are large and rarely change.
        return new Response(file, { headers: { "content-type": ct + (isTextCT(ct) ? "; charset=utf-8" : ""), "cache-control": isTextCT(ct) ? "no-store" : "max-age=86400" } });
      }
    } catch (err) {
      // js/stack-trace-exposure: log the detail server-side, return a generic message to the client
      // so an internal error/stack never reaches the renderer (or a forged caller).
      // P-OMP-BOOT.1 (ADR-0357): a repeated "omp cannot start" is ONE known condition, not N internal
      // errors. The v2.2.0 report shipped an engine.log that was mostly the same ten-line stack, once per
      // UI poll, which buried the single fact that mattered. Log the named cause once, then only count,
      // and tell the CLIENT the real reason so the UI can say it too (it is a boot/config fault, not a
      // leak: it names paths the user already owns, and never a credential).
      const cannot = err instanceof StartFolderError ? err.message : isOmpSpawnFailure(err) ? ompUnrunnable : null;
      if (cannot) {
        ompFailures++;
        if (ompFailures === 1) console.error(`[dev] ${p}: the omp agent cannot be started\n${cannot}`);
        else if (ompFailures % 100 === 0) console.error(`[dev] the omp agent still cannot be started (${ompFailures} requests affected)`);
        return json({ ok: false, error: "the omp agent cannot be started", detail: cannot });
      }
      if (err instanceof NotOwner) return notOwnerReply(err);
      if (err instanceof SettingsNotSaved) return json({ ok: false, error: err.message }); // written for the user
      console.error(`[dev] ${p}:`, err);
      return json({ ok: false, error: "internal error" });
    }
    return new Response("not found", { status: 404 });
  }, req.method !== "GET" && req.method !== "HEAD"); return channel === null ? reply : answerChannel(channel, reply); },
});
} catch (err) {
  const e = err as NodeJS.ErrnoException;
  if (SOCKET || e?.code !== "EADDRINUSE" && !/is port \d+ in use/i.test(e?.message ?? "")) throw err; // not ours to explain
  console.error(
    `[engine] FATAL: cannot start - port ${PORT} is already in use (EADDRINUSE). Another process is ` +
    `listening on 127.0.0.1:${PORT}; most often that is a leftover ${basename(process.execPath)} from a ` +
    `previous session. End it and relaunch, or set ${PUBLIC_PORT === null ? "LUCID_PORT to a free port for a separate instance" : "PORT, the engine's own port, to a free one (0 picks one)"}.`,
  );
  process.exit(ENGINE_EXIT_PORT_BUSY);
}
}

// P-TUI.0 (ADR-0419): publish this launch's coordinates for terminal clients (Herd, `lucid herd`).
// One 0600 file per given-out port in ~/.lucid-engine/<this data folder> (ADR-R014): port, per-launch nonce, UI
// token, pid, version, flavor. A client must still win the ADR-0305 health handshake against the file's nonce
// before trusting anything, so a stale or squatted-over file is inert. Standalone runs (no Electron main)
// mint the nonce here - /api/health reads process.env each request, and the nonce is deliberately
// non-secret (it proves launch identity, gates nothing else). Removed on every exit path the whisper/fleet
// handlers already cover (SIGINT/SIGTERM re-enter process.exit, which fires "exit").
if (!process.env.LUCID_ENGINE_NONCE) process.env.LUCID_ENGINE_NONCE = randomBytes(16).toString("hex");
const ENGINE_PORT: number = PUBLIC_PORT ?? server.port ?? PORT; // the port given out; Bun types port as optional (unix-socket servers), a TCP bind always has one
try { for (const dir of [homedir(), engineDataDir(process.env)]) mkdirSync(dir, { recursive: true }); } catch { /* the write below says why */ }
const DISCOVERY_PATH = discoveryPath(discoveryDir(process.env), ENGINE_PORT);
// ADR-0503: the nonce-only record (no UI token) for controller clients, owner-only by default; shared with
// LUCID_DISCOVERY_NONCE_GROUP (0640) in LUCID_DISCOVERY_NONCE_DIR when the operator names them.
const NONCE_PATH = noncePath(nonceDir(process.env), ENGINE_PORT);
const LAUNCH: EngineNonceRecord = {
  v: 1, pid: process.pid, port: ENGINE_PORT, nonce: process.env.LUCID_ENGINE_NONCE,
  version: APP_VERSION, flavor: BUILD.flavor, startedAt: new Date().toISOString(),
};
let engineFolder = false; // made and restricted: a record may be written in it
try {
  if (!makeEngineFilesDir()) throw new Error("there is no home folder");
  engineFolder = true;
  // P-WAKE.1 (ADR-0483): a wake-spawned engine publishes its token only for the desktop app's data root.
  if (publishTokenDiscovery({ wakeSpawned: WAKE_SPAWNED, dataRoot: process.env.LUCID_DATA_ROOT, home: homedir(), platform: process.platform })) writeDiscovery(DISCOVERY_PATH, { ...LAUNCH, token: TOKEN });
  else console.error("[discovery] a wake-started engine with no desktop data root publishes no token file (never ~/.omp)");
} catch (err) {
  // Advisory seam: a client that finds no file falls back to spawning its own engine. Fatal only for an engine that a
  // lucid command started for itself: that command waits for the file, and nobody else can join.
  console.error(`[discovery] could not publish ${DISCOVERY_PATH}: ${String(err)}`);
  if (CLI_SPAWNED || WAKE_SPAWNED) process.exit(1);
}
// P-ENDPOINT.1 (ADR-0789): held lanes read this engine's port from the endpoint file on every call back, so lanes an
// earlier engine started reach this one even when it bound another port. Written before any held lane is taken back
// (reattachHeldLanes, below). A failed write is logged; those lanes then keep calling the port they were launched with.
try { laneHolders?.publishEndpoint(ENGINE_PORT); } catch (err) { console.error(`[fleet] could not publish the engine endpoint file: ${String(err)}`); }
// Without the engine folder the record is written only where the operator names a folder of its own.
if (engineFolder || process.env.LUCID_DISCOVERY_NONCE_DIR) try {
  writeNonceRecord(NONCE_PATH, LAUNCH, resolveNonceGroup(process.env.LUCID_DISCOVERY_NONCE_GROUP));
} catch (err) {
  // Fail-closed: an unknown group or a refused chown publishes no record, never a wrongly shared one.
  console.error(`[discovery] could not publish ${NONCE_PATH}: ${String(err)}`);
}
process.on("exit", () => {
  removeOwnDiscovery(DISCOVERY_PATH);
  removeOwnDiscovery(NONCE_PATH);
  try { rmdirSync(dirname(DISCOVERY_PATH)); } catch { /* another engine's file is in it */ }
});
publishLocalAgentManifest(ENGINE_PORT);

// P-PREVIEW.3a-shot (ADR-0096): hand the omp subprocess a ready-to-use URL (the given-out port + token) for the
// agent's preview_screenshot tool to fetch the cached shot. omp is spawned later (lazily, by acp_backend in
// THIS process) and inherits process.env, so setting it here — after the server binds — is enough; no
// ACPClient env plumbing needed. 127.0.0.1 (not localhost) matches the loopback bind.
process.env.LUCID_PREVIEW_SHOT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/preview/shot?t=${AGENT_TOKEN}`;
// P-PREVIEW.6b (ADR-0153): the agent's preview_inspect tool GETs this (with ?selector=&what=) to read the DOM.
process.env.LUCID_PREVIEW_INSPECT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/preview/inspect?t=${AGENT_TOKEN}`;
// P-PREVIEW.6c (ADR-0153): preview_click / preview_type GET this (with ?action=&selector=&value=) to act.
process.env.LUCID_PREVIEW_ACT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/preview/act?t=${AGENT_TOKEN}`;
// P-PREVIEW.11 (ADR-0308): preview_open POSTs {path} here so the panel opens from the TOOL's own call.
// The old path (acp_backend matching "preview_open: <path>" in the ACP title) is dead under intent
// tracing, which rewrites that title to the model's intent prose; it stays only as a fallback.
process.env.LUCID_PREVIEW_OPEN_URL = `http://127.0.0.1:${ENGINE_PORT}/api/preview/open?t=${AGENT_TOKEN}`;
// ADR-0220: the `knowledge_search` tool (omp subprocess) POSTs the user's query here to ground on the local
// compiled knowledge base. Token'd URL, same pattern as the preview tools; retrieval returns delimited untrusted DATA.
process.env.LUCID_KB_RETRIEVE_URL = `http://127.0.0.1:${ENGINE_PORT}/api/kb/retrieve?t=${AGENT_TOKEN}`;
// P-FLEET.L1: the master agent's fleet_status tool (omp subprocess) GETs this to see local lane status -
// metadata only (lane replies render in the fleet dashboard, never through this URL).
process.env.LUCID_FLEET_STATUS_URL = `http://127.0.0.1:${ENGINE_PORT}/api/fleet/status?t=${AGENT_TOKEN}`;
startLiveHeartbeat(); // P-SESS-ARCHIVE.1 (ADR-0517): tell other engines which sessions must not be archived
scheduleAutoArchive(); // P-SESS-ARCHIVE.1: only does anything while the rule is on
scheduleAskLucidSweep(); // P-ASKLUCID.5 (ADR-0586): Ask Lucid's throwaway sessions do not pile up on disk
scheduleAttachmentSweep(); // P-ATTACH.1 (ADR-0598): staged attachment copies are kept for the policy's retention only
// P-SANDBOX.8: the sandbox_grant_dir tool (omp subprocess) POSTs its user-approved {path,mode,reason}
// claim here. Same token'd convention as LUCID_FLEET_STATUS_URL; the endpoint applies NOTHING without a
// fresh matching approval parked by the desktop's grant dialog (fail-closed, defense in depth).
process.env.LUCID_SANDBOX_GRANT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/sandbox/grant?t=${AGENT_TOKEN}`;
// P-SECRET-INTAKE.1 (ADR-0476): request_secret. Not in process.env (security review SECRET-INTAKE-REQUESTER-SPOOF):
// only the master spawn gets the URL and its own token (acp_backend.ts, secret_routes.masterSecretRequestEnv).
configureSecretRequestEndpoint(`http://127.0.0.1:${ENGINE_PORT}`);
// P-SANDBOX.17 (ADR-0399): tools/git-broker/git_shim.ts POSTs the contained agent's git calls here.
process.env.LUCID_GIT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/git/exec?t=${AGENT_TOKEN}`;
// P-EVAL.4 (ADR-0318): the tool_meta extension POSTs {id,name,ok?} here for every tool call, because the
// real tool name exists ONLY inside omp's hook API - the ACP update carries a coarse `kind` and an
// intent-shadowed title. Unset means the extension self-skips, and reports fall back to the coarse kind.
process.env.LUCID_TOOL_META_URL = `http://127.0.0.1:${ENGINE_PORT}/api/tool/meta?t=${AGENT_TOKEN}`;
// P-JEV.2 (ADR-0377): the judgment extension POSTs every typed judgment (question, answers, backend,
// latency, error) here, because omp records none of them and has no hook for them. Unset means the
// extension self-skips and the chat draws no judgment row.
// P-HEALTH.3: stream_beat_extension (master and lanes) POSTs { session } here while a tool call streams.
process.env.LUCID_STREAM_BEAT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/agent/beat?t=${AGENT_TOKEN}`;
// P-USAGE.1 (ADR-0790): usage_capture_extension (master and lanes) POSTs each response's rate-limit headers here.
process.env.LUCID_WEB_READ_URL = `http://127.0.0.1:${ENGINE_PORT}/api/agent/web-read?t=${AGENT_TOKEN}`; // P-EGRESS.3: harness/omp/web_read_gate.ts
process.env.LUCID_TOOL_APPROVAL_URL = `http://127.0.0.1:${ENGINE_PORT}/api/agent/tool-approval?t=${AGENT_TOKEN}`; // P-AUTO.FULL2: harness/omp/call_gate.ts
process.env.LUCID_USAGE_REPORT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/usage/limits/report?t=${AGENT_TOKEN}`;
process.env.LUCID_JUDGMENT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/judgment/trace?t=${AGENT_TOKEN}`;
// P-KG.3: the agent's memory_recall / memory_retain tools reach the UNLOCKED personal knowledge graph
// through these. Both fail closed when the vault is locked: recall returns no hits and retain refuses,
// so a locked vault can never be mistaken for an empty one (which would teach the model it has no memory)
// nor silently swallow a write (which would teach it that it does).
process.env.LUCID_KG_RECALL_URL = `http://127.0.0.1:${ENGINE_PORT}/api/kg/recall?t=${AGENT_TOKEN}`;
process.env.LUCID_KG_RETAIN_URL = `http://127.0.0.1:${ENGINE_PORT}/api/kg/retain?t=${AGENT_TOKEN}`;
// Design suite: design_read / design_apply / design_request (harness/omp/design_extension.ts). Creator builds
// only: without LUCID_DESIGN_OPS_URL the extension registers nothing, so other flavors never see the tools.
if (BUILD.creatorBuild) {
  process.env.LUCID_DESIGN_MANIFEST_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/design/manifest?t=${AGENT_TOKEN}`;
  process.env.LUCID_DESIGN_OPS_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/design/ops?t=${AGENT_TOKEN}`;
  process.env.LUCID_DESIGN_RESULT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/design/ops/result?t=${AGENT_TOKEN}`;
  // CREATOR-DRIFT: drift_status / drift_read / drift_apply / drift_export (harness/omp/drift_extension.ts).
  process.env.LUCID_DRIFT_STATUS_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/drift/status?t=${AGENT_TOKEN}`;
  process.env.LUCID_DRIFT_CALL_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/drift/call?t=${AGENT_TOKEN}`;
  process.env.LUCID_DRIFT_LIBRARY_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/drift/library?t=${AGENT_TOKEN}`;
  // CREATOR-OPENFILM (ADR-0457): openfilm_look / openfilm_render / openfilm_job (harness/omp/openfilm_extension.ts).
  // The job URL already carries ?t=; callers append &jobId=<encoded id>.
  process.env.LUCID_OPENFILM_LOOK_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/openfilm/look?t=${AGENT_TOKEN}`;
  process.env.LUCID_OPENFILM_RENDER_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/openfilm/render?t=${AGENT_TOKEN}`;
  process.env.LUCID_OPENFILM_JOB_URL = `http://127.0.0.1:${ENGINE_PORT}/api/creator/openfilm/job?t=${AGENT_TOKEN}`;
  // CREATOR-IMG2THREEJS (ADR-0562): img2threejs_* (harness/omp/img2threejs_extension.ts). A flag, not a URL: the
  // tools are pure and in-process, so there is no engine route for them to call. Unset outside Creator builds.
  process.env.LUCID_IMG2THREEJS = "1";
}
// P-INTERJECT.1: the omp children (master + lanes) reach this server for mid-turn operator notes.
// LUCID_DEV_URL is the bare base URL from the shared contract; LUCID_INTERJECT_URL is the ready-to-use
// token'd drain endpoint (same pattern as LUCID_FLEET_STATUS_URL - /api requires the per-launch token,
// which a child can only carry as ?t=). Per-child LUCID_INTERJECT_TARGET rides the spawn env overlay
// (interjectChildEnv in acp_backend.ts for the master, the fleet env dep above for lanes).
process.env.LUCID_DEV_URL = `http://127.0.0.1:${ENGINE_PORT}`;
process.env.LUCID_INTERJECT_URL = `http://127.0.0.1:${ENGINE_PORT}/api/interject/pending?t=${AGENT_TOKEN}`;
// P-OWN.1: the checkin_* tools and the commit gate, one complete token'd URL each (the child appends
// `&target=...` and the rest). Per-child identity is LUCID_INTERJECT_TARGET, as for the notes.
process.env.LUCID_CHECKIN_PEERS_URL = `http://127.0.0.1:${ENGINE_PORT}/api/checkout/peers?t=${AGENT_TOKEN}`;
process.env.LUCID_CHECKIN_SEND_URL = `http://127.0.0.1:${ENGINE_PORT}/api/checkin?t=${AGENT_TOKEN}`;
process.env.LUCID_CHECKIN_REPLY_URL = `http://127.0.0.1:${ENGINE_PORT}/api/checkin/reply?t=${AGENT_TOKEN}`;
process.env.LUCID_CHECKOUT_GATE_URL = `http://127.0.0.1:${ENGINE_PORT}/api/checkout/gate?t=${AGENT_TOKEN}`;
process.env.LUCID_CHECKOUT_WRITE_URL = `http://127.0.0.1:${ENGINE_PORT}/api/checkout/write?t=${AGENT_TOKEN}`; // P-WAIT.1
// P-BROWSER.1 (wave 2): the omp child's browser_* tools reach the agent-browser routes through this
// token'd BASE (the extension appends /open, /capture, /scroll, /close, /shot and keeps the ?t=).
// Gated on LUCID_MAIN_TOKEN: without the Electron main there is no window executor, so the env stays
// unset and browser_extension.ts skips registration entirely (bun-only / plain-browser dev runs).
if (HAS_MAIN) process.env.LUCID_BROWSER_URL = `http://127.0.0.1:${ENGINE_PORT}/api/browser?t=${AGENT_TOKEN}`;

// Build recall once at startup — the FIRST session is created lazily on the first /api/chat (never
// via /api/newSession), so this is what carries prior-session facts into it. Best-effort; the omp
// child isn't spawned yet here, so the read-only open is uncontended.
await refreshRecall();

// P-AGENT.FOLDER1 (ADR-0806): an Agent folder change the last engine was killed in is finished (its state written for
// where the folder is) or undone (a half-made copy removed) before the schedulers start. Never deletes an old folder.
await recoverFolderChange(folderDeps)
  .then((r) => { if (r) console.error(`[agent-folder] at start: ${r.done}`); })
  .catch((e) => { console.error(`[agent-folder] recovery: ${e instanceof Error ? e.message : String(e)}`); });

// P-GOAL.5 (ADR-0047): arm the in-process automation scheduler. It only ticks while this dev server
// (and thus the app) is running; nothing is registered with the OS, so closing the app stops it.
// P-TUI.1: not in an engine the lucid CLI started for itself. It ends with the terminal, and a run with it, half done; a
// schedule is for the app, or for `lucid job wake`.
if (!CLI_SPAWNED) backend.startAutomationScheduler();
// P-SCHED.1 (ADR-0443): the scheduled LANE jobs tick beside it, same envelope (only while the app runs).
// P-WAKE.1 (ADR-0483): before the first tick, reconcile the store with the OS tasks (job_os_task.ts): an armed job with no
// arm record (armed before P-WAKE.1, or stripped by a store writer) is disarmed for the user to re-arm, never signed
// here; a job no longer armed loses its task; a task registered with a launcher this install no longer has is
// registered again. No jobs: nothing to reconcile, and the OS key store is not touched.
async function startJobs(): Promise<void> {
  if (owns("jobs")) osTasks.retryRemovals(loadJobs());
  if (owns("jobs") && loadJobs().length) {
    // The key that signs a job comes from the keyring: no job is judged, and none fires, before it has answered.
    keyVaultStatus();
    while (!(await keyringAnswered(keyVaultDir(), 60_000))) { /* asked again */ }
    const jobs = loadJobs(); // only now: a job may have been changed or deleted meanwhile
    let launcher: string | null;
    try { launcher = launcherKey(wakeLauncher()); } catch { launcher = null; }
    // A key that cannot be read at this start leaves registered tasks alone (startupWake): disabling them here would
    // be for good, since only the Jobs sheet's switch registers tasks again.
    const wake = startupWake(jobArmKey, externalWake, (e) => console.error(`[jobs] the scheduled jobs arm key is unavailable at start, so OS tasks are left as they are: ${e instanceof Error ? e.message : String(e)}`));
    const r = osTasks.reconcile(jobs, { wake, ...(wake ? { launcher } : {}) });
    if (r.changed.length) {
      saveJobs(r.jobs);
      for (const id of r.changed) {
        const j = r.jobs.find((x) => x.id === id)!;
        if (j.suspended === REARM_TO_KEEP) emitSecurityEvent({ category: "exec", type: "scheduled_job", decision: "block", severity: "medium", tool: "scheduled_job", reason: `disarmed [${id}] at engine start: armed without an arm record; the user must re-arm it` });
      }
    }
  }
  if (!CLI_SPAWNED) jobScheduler.start();
}
void startJobs().catch((e) => { console.error(`[jobs] the scheduler did not start: ${e instanceof Error ? e.message : String(e)}`); });
// The omp Chrome browser relay: under the `browserRelay: "auto"` policy, register the per-user native-messaging host now.
// Detached (the bind never waits), idempotent (a host that is already ready is not touched), and it never loads the
// extension into Chrome. Under `user` it only repairs a host the user installed whose launcher omp rewrote (ADR-0724).
// A failure is logged, never fatal.
function relayHostDeps(): RelayHostDeps {
  return realRelayHostDeps({ home: homedir(), ompBin, hostCommand: lucidHostCommand, beside: !!JOB_TASK_OWNER });
}
// While the Rust engine owns the host, it registers it (native/crates/lucid-engine/src/browser_relay.rs).
if (owns("browser-relay")) void autoRegisterRelayHost(relayHostDeps(), managedBrowserRelay())
  .then((r) => { if (r.ran) console.log(`[browser-relay] ${r.result?.ok ? "registered" : "not registered"}: ${r.reason}`); })
  .catch((e) => console.warn("[browser-relay] auto registration failed:", e));
// P-PLUGINS.8 (ADR-0546): the plugins the user left running come back, once, now that the engine serves. Detached:
// the bind never waits on a plugin; each one gets a bounded retry, and a user's Stop meanwhile cancels its retry.
// P-WORLDS.HEAL1: first put back any purchased plugin or world that went missing or got damaged (from its backup,
// through every install gate), so autostart finds it whole. Detached like autostart; startup() never throws.
if (owns("plugins")) void pluginHealer.startup().then(() => plugins.autostart()).catch((e) => console.warn("[plugins] autostart failed:", e));
// ADR-0501: controller lanes the previous engine ran come back idle on their own lane ids and omp sessions (after
// the child env above is set, so a restored lane is wired like a new one). Detached: the bind never waits on omp;
// controller routes do (the gate set with controllerDeps), and open when this settles, success or not.
// P-HOLDER.1 (ADR-0534): first take back every lane a holder kept running (its turn, if any, carries on), so the
// controller restore below finds those lanes running instead of respawning them and calling their turns interrupted.
// A controller's lane (supervised) is taken back only by the LUCID that has the controller lanes (`ownControllerLanes`).
async function reattachHeldLanes(which: HeldLanes): Promise<void> {
  if (!laneHolders) return;
  for (const rec of laneHolders.all()) {
    if (which !== "all" && rec.supervised !== (which === "controller")) continue;
    // One record that throws must not keep the others (and the controller restore after them) from coming back.
    const r = await fleet.reattach(rec).catch((e) => ({ ok: false, reason: e instanceof Error ? e.message : String(e) }));
    console.log(r.ok ? `[fleet] reattached ${rec.laneId} (${rec.name})${rec.inFlight ? ", its turn carries on" : ""}` : `[fleet] ${rec.laneId} did not come back: ${r.reason}`);
  }
}
// One LUCID on a data folder has the controller lanes. The lock goes with this process; until it is held, this engine
// counts as the second one, which brings no lane back and starts none (a lock that cannot be asked for included).
controllerDeps.lanesElsewhere = true;
let firstAsk = true;
// A controller's lanes are `fleet`'s: where the Rust engine has the lanes, this one starts none (`lanesElsewhere` stays).
const restoreOwnControllerLanes = (): Promise<string[]> => rustLanes ? Promise.resolve([]) : ownControllerLanes(controllerDeps, async () => {
  const wait = firstAsk ? 2000 : 0;
  firstAsk = false;
  return (await groupLock(process.env.LUCID_DATA_ROOT || join(homedir(), ".omp"), "controller-lanes", wait)) !== null;
}, 2000, (which) => reattachHeldLanes(which).catch((e) => console.warn("[fleet] reattach failed:", e)));
void restoreOwnControllerLanes().then(
  (back) => { if (back.length) console.log(`[controller] restored ${back.length} lane(s): ${back.join(", ")}`); },
  (e) => console.warn("[controller] lane restore failed:", e),
).finally(() => { controllerDeps.restoring = null; controllerRestore.resolve(); if (!rustLanes) fleetRestored(); }); // else with the Rust engine's first rows

console.log(`\n  ◆ LucidAgentIDE desktop renderer (dev)\n  → http://localhost:${ENGINE_PORT}\n`);
if (PUBLIC_PORT !== null && !SOCKET) console.log(`[engine] listening on private port ${server.port}, given out as ${PUBLIC_PORT}`);

/** P-SANDBOX.12 (ADR-0390): the facts the panel's sandbox switch is drawn from (see sandbox_control.ts). */
function sandboxControlNow(): SandboxControlView {
  const helper = process.platform === "win32" ? repoAsset("bin", "lucid-appcontainer.exe") : "";
  const helperBundled = !!helper && existsSync(helper);
  // P-MXC.1 (ADR-0441): the MXC executor's posture rides the same view: staged + verified, its tier, and the
  // elevated steps still pending (the "Prepare host" button). The loopback exemption is shared with the helper.
  let mxc: SandboxControlView["mxc"];
  if (process.platform === "win32") {
    const m = mxcHost({ resourcesPath: process.env.LUCID_RESOURCES || undefined });
    // P-SANDBOX.WIN1 (ADR-0658): the concrete reason when it is not usable, and whether the boot task that
    // re-prepares the NUL device at every startup is registered (the NUL step exists only on the DACL tier).
    mxc = m.host
      ? { staged: true, tier: m.host.tier, prepNeeded: m.probe.prepNeeded, loopbackNeeded: m.host.tier !== "base-container" && !loopbackExempted(), source: m.executors.source, ...(m.host.tier === "appcontainer-dacl" ? { bootTask: mxcBootTaskInstalled(m.executors.prepSha256) } : {}) }
      : { staged: false, prepNeeded: [], loopbackNeeded: false, reason: m.reason };
  }
  return sandboxControlView({
    platform: process.platform,
    helperBundled,
    mode: loadSettings().sandboxWindowsMode,
    policyRequiresIsolation: managedSandboxLocksOn(managedConfig().config), // P-SANDBOX.14: either policy knob
    registered: (helperBundled || !!mxc?.staged) && loopbackExempted(),
    foldersLocked: managedSandboxFoldersLocked(managedConfig().config),
    mxc,
  });
}

/** P-SANDBOX.13 (ADR-0391): the folders LUCID itself grants the contained agent, for the panel's list. The
 *  same inputs acp_backend passes to appContainerRuntimeGrants, so the list matches the real grants. */
function sandboxRuntimeFoldersNow(): RuntimeFolderView[] {
  if (!sandboxControlNow().available) return [];
  const g = appContainerRuntimeGrants({ repoRoot: resolvedRepo().root, home: homedir(), bunBin: process.env.LUCID_BUN_BIN, ompBin: process.env.LUCID_OMP_BIN, shellPath: pinnedShell(homedir(), currentWorkspace()), gitRoot: discoverGitRoot(process.env) });
  return runtimeFolderView({ workspace: currentWorkspace(), grantRx: g.grantRx, grantRw: g.grantRw, tmpDir: g.tmpDir, policy: managedPolicyFolderPlan(false) });
}
