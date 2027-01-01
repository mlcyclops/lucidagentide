// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/acp_backend.ts
//
// A real omp-ACP-backed chat/config singleton for the dev server. This is what
// makes the browser build produce GENUINE model replies (not a simulation):
// dev.ts exposes /api/chat, /api/config, etc. over it. It spawns
// `omp acp` with the arguments of harness/launcher/omp_start.ts, so the security gate is loaded
// on the chat path here too. The wire format was captured from a live omp turn
// (DECISIONS ADR-0006).

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { StepTextJoiner } from "./step_text.ts"; // P-STEPTEXT.1: a paragraph break between a turn's tool steps
import { designDocPath, designInvariantsBlock, isDesignDocPath } from "./design_doc.ts"; // P-DESIGN.1/.2 (ADR-0154): honor DESIGN.md + detect writes
import { homedir } from "node:os";
import { join } from "node:path";
import { ACPClient, acpLogPath } from "./acp.ts";
import { LiveTurn, type TurnAttachment, type TurnSnapshot, type TurnStatus } from "./turn_recovery.ts";
import { engineIncident, logTail } from "./engine_recovery.ts"; // P-RECOVER.1 (ADR-0385)
import { engineDataRoot, incidentDir, recordIncident } from "./incident_store.ts"; // P-RECOVER.1 (ADR-0385)
import { IdleStop, ompWork, readCatalog, selected, type SessionReply, writeCatalog } from "./lean_start.ts"; // docs/parity/lean-start.md
import { APP_VERSION } from "./version.ts";
import type { IncidentEvent, IncidentKind, IncidentOutcome } from "./incident_report.ts";
import { ACP_INTERACTIVE_CLIENT_CAPS } from "./acp_client_caps.ts"; // P-FLEET.L14 (ADR-0337): one shared definition
import { BUILD_POLICY, DELEGATION_POLICY } from "../harness/prompt/assembler.ts";
import { currentWorkspace } from "./workspace.ts";
import { workspaceSecretEnv } from "./vault_env_import.ts"; // P-VAULT-ENV.1 (ADR-0477): the workspace's scoped secrets
import { vaultRedactEnv } from "./vault_env.ts"; // security review SECRET-INTAKE-AGENT-ENV-READBACK: names the redaction hook hides
import { masterSecretRequestEnv } from "./secret_routes.ts"; // security review SECRET-INTAKE-REQUESTER-SPOOF: master-only request_secret env
import { PendingWrites } from "./checkout_owners.ts"; // P-OWN.1: ownership only for writes that completed
import { PREVIEW_ACTIVITY, previewActivityLabel, type PreviewActivityKind } from "./preview_activity.ts"; // P-PREVIEW.6a (ADR-0153): reviewing/testing pill
import { extractToolImages } from "./renderer/chat_images.ts"; // P-IMG.1 (ADR-0208): images out of tool results
import { isInternalUri } from "./ailoc_log.ts"; // #483: device/internal-URI calls are never authored code
import { AiLocCaptureTracker } from "./ailoc_capture.ts";
import { toolCode } from "./tool_code.ts";
import { learnFromTurn, recallPreamble } from "./personal.ts";
import { buildUserTurnPreamble } from "./preamble.ts";
import { flavorInfo, normalizeUiMode, resolveBuildFlavor, uiModePosture, type UiMode } from "./build_flavor.ts"; // CREATOR-0 (ADR-0279)
import { creatorModePreamble } from "./creator_preamble.ts"; // CREATOR-0 (ADR-0284): Creator standing guidance
import { MASTER_APPENDED_POLICY } from "./master_extensions.ts"; // P-TUI.1: the master policy, shared with `lucid tui`
import { replyMedium, spokenReplyGuidance } from "../harness/voice/spoken_reply.ts"; // P-VOICE.5 (ADR-0248)
import { ChatGate } from "./chat_gate.ts";
import { completionPath } from "./util_conn.ts";
import { recordTurns } from "./turns_log.ts";
import { recordLatency } from "./latency_log.ts"; // P-EVAL.2 (ADR-0187): per-turn API-latency capture
import { beginStepTurn, endStepTurn, noteStepEvent } from "./session_steps.ts"; // P-RESUME.1 (ADR-0171)
import { isLearnableAssistantText } from "./thinking_governance.ts";
import { recordBlock } from "./security_log.ts";
import { bunProbeVerdict, OMP_PROBE_TIMEOUT_MS, ompEntryOf, ompHeadLength, ompSessionLaunch, type OmpResolution, resolveOmpBin, resolveOmpBinAsync } from "./omp_bin.ts"; // one probed omp resolver, shared with dev.ts + agent_run.ts
import { chatSession, LANE_SESSION, sessionArgs, SIDE_SESSION } from "../harness/launcher/omp_start.ts"; // P-GATE.2 (ADR-0853)
import { extensionLeftOut, partLabel, refusalIn } from "../harness/omp/protection_refusal.ts";
import { repoAsset, resolvedRepo } from "./repo_root.ts"; // P-GATE-PATH.1 (ADR-0356): one probed repo root, never import.meta.dir
import { activeAccountId, addModelsSeen, asksageOnly, attribution, checkerModel, chosenModel, localProviderPrefixes, judgeFailures, judgmentOverlayFile, judgmentProvider, lastModel, listLocalProviders, load as loadSettings, mcpServersForAcp, modelRolesOverlayFile, modelsSeen, perCallModelOverlayFile, perCallModelSetting, resultWindowOverlayFile, resultWindowSetting, savedKeysReady, sessionMode, setCheckerModel, setLastModel, voiceSettings } from "./settings_store.ts";
import { heavyRoleModel, writeModelRolesOverlay } from "./model_roles.ts"; // P-MODEL.8 (ADR-0448)
import { chatModelContextWindow, resolveResultWindow, spillFromRawOutput, type ResultSpill } from "./result_window.ts"; // P-CTX.2b (ADR-0579)
import { writeResultWindowOverlay } from "./result_window_overlay.ts";
import { setAside, writeBashRulesOverlay } from "./bash_rules.ts";
import { resolvePerCallModel, writePerCallModelOverlay, type PerCallModelView } from "./per_call_model.ts"; // P-MODEL.11 (ADR-0602)
import { judgeChain, resolveJudgmentProvider, writeJudgmentOverlay, type ResolvedJudgmentProvider } from "./judgment_policy.ts"; // P-JEV.1 (ADR-0374) + P-JEV.5 (ADR-0416)
import { bannedJudges, judgeBanEnv } from "../harness/judgment/judge_bans.ts"; // P-JEV.5 (ADR-0416): local judges that failed more than once
import type { JudgmentReport } from "../harness/judgment/trace.ts"; // P-JEV.2 (ADR-0377): the per-turn judgment trace
import { dangerModeAllowed, managedAsksageOnly, managedConfig, managedPolicyNow, managedRequireIsolation, managedSandboxFoldersLocked, managedSandboxLocksOn, modelAllowed } from "./managed_config.ts";
import { hostGit } from "./host_git.ts";
import { appContainerRuntimeGrants, carriedAgentEnv, laneContainmentRefusal, lanePosture, windowsCommandLineVerdict, discoverGitRoot, gitCmdDir, gitExe, installFolders, loopbackExempted, pinnedShell, prepareOmpDaemon, prependPathOverlay, resolveBackend, runtimeProbeVerdict, sandboxDisclosure, wrapForProfile, type BackendResolution, type SandboxCtx, type SandboxDecision, type SandboxFallback, type SandboxPlan, type SandboxProxy } from "../harness/runs/sandbox_exec.ts"; // P-SANDBOX.1 (ADR-0157)
import { START_ENV } from "../harness/omp/loaded_marks.ts";
import { SessionStart } from "./session_start.ts";
import { mxcRequestFileOf, type MxcHost } from "../harness/runs/sandbox_mxc.ts"; // P-MXC.1 (ADR-0441)
import type { HeldSpawn } from "./lane_holder.ts"; // P-SANDBOX.21 (ADR-0826)
import { mxcHost, mxcOffer, releaseMxcRequest } from "./mxc_runtime.ts"; // P-MXC.1 (ADR-0441): the staged, verified MXC executor
import { ensureEgressProxy } from "../harness/runs/egress_proxy.ts"; // P-SANDBOX.2 (ADR-0166)
import { egressAuditSink } from "./egress_audit.ts"; // P-SANDBOX.3 (ADR-0167)
import { cachedProbeVerdict, folderGrantRefusal, sandboxStatus, setSandboxState } from "./sandbox_status.ts"; // P-SANDBOX.5 (ADR-0169)
import { inWorkspace, lucidStart, startFolder } from "./start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)
import { observeToolCall } from "./repo_probe.ts"; // P-REPO.1 (ADR-0406): which repo a session works on
import { dataRootRefusal, userTurnedSandboxOff } from "./sandbox_control.ts"; // P-SANDBOX.12 (ADR-0390)
import { approveFolder, managedPolicyFolderPlan, verifiedMxcFolders, type GrantMode } from "./sandbox_grants.ts"; // P-SANDBOX.8: user-approved directory grants
import { caps, type ProfileCaps } from "../harness/runs/profiles.ts";
import { recommendCheckerModel, resolveCheckerModel, resolveGovernedModel, withSeenModels, type ModelOption, type ModelResolution } from "./checker_model.ts";
import { enclaveHostSet, enclaveProviderSet, isAsksageRouted, isLockdownRoutable, lockdownEgressExempt, LOCKDOWN_SWITCH_FAILED_ERROR } from "./lockdown_route.ts"; // CUI lockdown: AskSage + DGX enclave routes
import { resolveStartupModel, type StartupModelPick } from "./startup_model.ts"; // P-MODEL.1 (ADR-0250): fresh-session picker default
import { isLocalModel, providerAllowedOnPlatform, providerPrefixOf } from "./renderer/model_families.ts"; // P-MODEL.6: platform-bound providers
import { GATEWAY, MAJORS, OTHERS, providerAuth, typesafeKeySet, type ProviderAuth } from "./auth_status.ts";
import { enforceOneActiveOauth } from "./auth_vault.ts"; // P-ACCT.2 (ADR-0831): one active account per provider at every spawn
// P-ACCT.2 (ADR-0831): omp's own usage-limit matcher (the one its account rotation uses). Static on purpose: a
// rename in omp fails the build and acp_backend_recovery.test.ts, instead of silently never offering the switch.
import { matchesUsageLimitText } from "@oh-my-pi/pi-ai/error";
import type { EndedTurn } from "./internal_routes.ts";
import type { GoalBlock, GoalThere, OutsideChat } from "./outside_chat.ts";
import { OutsideTurn } from "./outside_turn.ts";
import { turnError } from "./provider_error.ts";
import { sessionFilePath } from "./sessions.ts";
import { providerForModel } from "./renderer/budget_gate.ts"; // DOM-free (see its header note)
import { parseGoalVerdict } from "./goal_verdict.ts";
import { appendGoalIteration, appendRunLog, finishGoalMemory, type GoalMemory, loopIdOf, readRunLog, resumeGoalMemory, saveGoalReport, savePreflightReport, startGoalMemory } from "./goal_memory.ts";
import { extractUrls, type IterStat, type LocStat, type LoopBlock, type LoopMetrics, type LoopOutcome, normalizeToolName, parseNumstat, renderLoopReport, stallSignature, summarizeLoop } from "./loop_report.ts";
import { DIAL_TYPES, type DialType, type LoopDial, clampDialRow, loopVerdict } from "./exec_policy.ts";
import { DIAL_DEFAULT, dialRow, ROW_TIER } from "./goal_dial.ts"; // P-GOAL.DIAL2 (ADR-0866)
import { type PendingCall, type PendingView, parseTaskCall, pendingSnapshot, settleToolCall, trackToolCall } from "./turn_pending.ts"; // P-STALL.2 (ADR-0263)
import { CompactionWatch, HEALTH_DEFAULTS, HEALTH_PROBE_NOTE, RecoverMarker, RESUME_MAX_PER_RUN, buildResumeNote, healthVerdict, newEpisode, onActivity, onProbe, onRecover, resumeVerdict, type HealthAction, type HealthEpisode, type HealthInput, type HealthVerdict } from "./health_watch.ts"; // P-HEALTH.1; P-HEALTH.2 resume
import { addInterject, restartLine } from "./interject_store.ts"; // P-HEALTH.1: the probe rides the operator-note path
import { DurationHistory, PROGRESS_TICK_MS, QUIET_MS, progressView, type ProgressView } from "./turn_progress.ts"; // P-PROGRESS.1
import { PulseTracker, oldestCallStart, pulseVerdict, stoppedCallNote, type SubagentSignal } from "./call_pulse.ts"; // P-LIVENESS.1 (ADR-0418)
import { stopCallProcesses, workerProcesses } from "./call_pulse_proc.ts"; // P-LIVENESS.1
import type { ProcRow } from "./leftover_reaper.ts";
import { WriteClaims, type WaitView } from "./write_claims.ts"; // P-WAIT.1: file-scoped write waits shared with the fleet
import { toolInput, toolIntent } from "./tool_input.ts"; // P-PROGRESS.1
import { emitSecurityEvent } from "./audit_export.ts";
import { aggregateRuns, type LoopRunRecord, type RunStats, summarizeRunStats, toRunRecord } from "./loop_runlog.ts";
import { addTurnSpend, type LoopSpend, newLoopSpend, normalizeBudget, overBudget } from "./loop_budget.ts";
import { formatSpend } from "./loop_report.ts";
import { assessReadiness, maturedGoalFrom, mergeMatured, parsePreflightJson, type PreflightSpec, preflightSystemPrompt, preflightUserPrompt, type ReadinessReport, relevantPriorRuns, renderLoopDesign, successCriteria, summarizePriorRuns } from "./loop_preflight.ts";
import { type Automation, agentAutomationGate, automationDigest, listAutomations, nextDueAutomation, updateAutomation } from "./automations.ts";
import { loadSpecFile, loadSpecTrust } from "../harness/agent/file_store.ts"; // P-AGENT.14: scheduled agent runs
import { startAgentRun } from "./agent_run.ts"; // P-AGENT.14: same gated pipeline as the Builder's Run
import { type EgressChoice, type EgressDecision, egressDecisionDetailed, fullAutoEgress, egressPosture, extractHost, recordEgress } from "./egress_policy.ts";
import { isLocalFileTarget } from "./local_file_target.ts";
import { withinCallBudget } from "./network_whitelist.ts";
import { normalizePreviewPath, previewOpenPath, previewablePath } from "./preview_resolve.ts";
import { agentBuilderOpenSpec } from "../harness/agent/handoff.ts"; // P-AGENT.8.2: chat -> Agent Builder handoff
import type { AgentSpec } from "../harness/agent/spec.ts";
import { slashCommandCreateDraft } from "../harness/commands/handoff.ts"; // P-CMD.1: chat -> user slash command
import type { UserCommand } from "../harness/commands/spec.ts";
import type { SecretRequestView } from "./secret_intake_view.ts"; // P-SECRET-INTAKE.1 (ADR-0476)
import { gateDenyReason } from "./gate_audit.ts";
import { type ElicitationAnswer, type ExecChoice, type ExecClass, askToolName, classifyExecAsk, deniedProgram, elicitationOptions, execStore, execVerdict, recordExec, allowedForTurn, allowForTurn, debuggerEnds } from "./exec_policy.ts";
import { TOOL_APPROVAL_ENV } from "../harness/omp/call_gate.ts";
import { CHANGES_SETTINGS, changesSettings, settingsCall } from "../harness/omp/own_settings.ts";
import { isRuled, type WebTarget } from "../harness/omp/web_targets.ts";
import { AnnouncedTools, ASK_ALL_ARGS, cardApproval, isAllowed, planApproval, questionAbout, type ToolApproval, toolApproval } from "./tool_approval.ts"; // P-ASK.2 (ADR-0863)
import { browserPermission } from "./browser_permission.ts";
import { cuiLocked, lockdownBlocks, type WebAnswer, WebReads, webReadRule, type WebRule } from "./web_read_policy.ts"; // P-EGRESS.3 (ADR-0864)
import { toolFailureCommand, toolFailureDetail, toolFailureReason } from "./tool_failure.ts";
import { writeShoppingSkillsOverlay } from "./shopping_skills.ts";

// P-EGRESS.1 (ADR-0062): the network-reaching tools omp is told to PROMPT for (acp_config.yml). When omp
// requests permission for one of these, the desktop shows the per-website approval dialog instead of
// silently auto-approving in Agent mode.
const EGRESS_TOOLS = new Set(["browser", "web_search", "web", "fetch", "navigate"]);

// P-EXEC.1 (ADR-0066): each exec call (EXEC_TOOLS by name, or a command in its rawInput) is classified
// per-command — read-only auto-approves, risky gates, a catastrophic set always prompts.
const EXEC_OPTIONS_FULL = [
  { optionId: "exec:allow-once", name: "Allow once (this command)", kind: "allow" },
  { optionId: "exec:allow-turn", name: "Allow for the rest of this turn", kind: "allow" },
  { optionId: "exec:allow-program", name: "Always allow this program", kind: "allow" },
  { optionId: "exec:danger", name: "Always allow every command", kind: "danger" },
  { optionId: "exec:deny", name: "Block", kind: "reject" },
];
// Catastrophic or compound calls (no single program to pin) expose only once / this-turn / deny.
const EXEC_OPTIONS_LIMITED = [
  { optionId: "exec:allow-once", name: "Allow once (this command)", kind: "allow" },
  { optionId: "exec:allow-turn", name: "Allow for the rest of this turn", kind: "allow" },
  { optionId: "exec:deny", name: "Block", kind: "reject" },
];
// The dialog's choices — clear and non-overlapping. ("allow once" and an "ask every time" pin had the
// same outcome — both ask again next time — so the pin was dropped.) Each maps to an EgressChoice the
// store folds in; the "allow" variants approve the call to omp, "deny" blocks it.
const EGRESS_OPTIONS: { optionId: string; name: string; kind?: string }[] = [
  { optionId: "egress:allow-once", name: "Allow once", kind: "allow" },
  { optionId: "egress:allow-site", name: "Always allow this site", kind: "allow" },
  { optionId: "egress:danger", name: "Always allow every site", kind: "danger" },
  { optionId: "egress:deny", name: "Block", kind: "reject" },
];
// P-SANDBOX.8: the directory-grant dialog's choices. A grant is standing (an ACE persists on the host
// until revoked in the Security panel), so the allow label says exactly that — no "once" variant: a
// one-shot ACE is a lie (the DACL change would outlive the call anyway).
const SANDBOX_GRANT_OPTIONS: { optionId: string; name: string; kind?: string }[] = [
  { optionId: "grant:allow", name: "Grant until revoked", kind: "allow" },
  { optionId: "grant:deny", name: "Deny", kind: "reject" },
];
// P-EGRESS.2 (ADR-0094): opening a LOCAL file in a browser has no "site" to remember, so it offers only
// open-once / block (a host-pin would persist a junk key for a file path). Still a PROMPT — never auto-allow.
const EGRESS_LOCAL_OPTIONS: { optionId: string; name: string; kind?: string }[] = [
  { optionId: "egress:allow-once", name: "Open once", kind: "allow" },
  { optionId: "egress:deny", name: "Block", kind: "reject" },
];
/** Pull the URL (browser) or query (web_search) an egress tool call targets, from its rawInput/title. */
function egressTarget(tc: any): string | null {
  const ri = tc?.rawInput ?? tc?.input ?? {};
  for (const k of ["url", "href", "uri", "link"]) if (typeof ri[k] === "string" && ri[k].trim()) return ri[k].trim();
  if (typeof ri.query === "string" && ri.query.trim()) return ri.query.trim();
  const m = /(https?:\/\/[^\s)]+)/i.exec(String(tc?.title ?? ""));
  return m ? m[1]! : (String(tc?.title ?? "").trim() || null);
}

// Which extensions a session has, and in which order, is harness/launcher/omp_start.ts (P-GATE.2, ADR-0853). P-GATE-PATH.1
// (ADR-0356): their paths come from repo_root.ts, never from import.meta.dir, which is virtual in a compiled engine.
// P-TASK.3/4 (ADR-0028): the settings overlay every ACP session of LUCID gets.
/** How often the chat's omp says what it has open, at most (harness/omp/open_work_extension.ts, docs/parity/lean-start.md);
 *  the engine waits three of these for its word. */
const OPEN_WORK_REPORT_MS = 2_000;
/** What omp's word may hold: the entries of `open`, and the sessions kept. A session's name needs no bound of its own:
 *  only a name the engine gave out itself is taken up. */
const OPEN_WORK_OPEN_MAX = 16;
const OPEN_WORK_SESSIONS_MAX = 64;
const ACP_CONFIG = repoAsset("harness", "omp", "acp_config.yml");
// P-TUI.1 (ADR-0868): the prompt-cache and compaction settings, split out of acp_config.yml so `lucid tui` loads the
// same file; loaded right after ACP_CONFIG, so the merged settings are the ones acp_config.yml alone gave before.
const CACHE_CONFIG = repoAsset("harness", "omp", "cache_config.yml");
// P-TUI.1 (ADR-0868, Ruling 4): browser_open's every-mode ask, split out of acp_config.yml so `lucid tui` loads it with
// the browser extension; loaded after CACHE_CONFIG, so the merged settings are the ones acp_config.yml alone gave before.
const BROWSER_APPROVAL = repoAsset("harness", "omp", "browser_approval.yml");
const ACP_DESKTOP = repoAsset("harness", "omp", "acp_desktop.yml");
/** P-AUTO.FULL2 (ADR-0865): the settings the main session and lanes get on top of ompConfigs. omp's own questions about
 *  commands go off for sub-agents only where the security gate can ask the engine instead (call_gate.ts). */
const desktopConfigs = (workspace: string = currentWorkspace()): string[] => (process.env[TOOL_APPROVAL_ENV] && existsSync(ACP_DESKTOP) ? [ACP_DESKTOP, writeBashRulesOverlay(workspace)] : []);

/** The settings overlays EVERY ACP omp child gets (master, util, fleet lane), in order: the static overlay
 *  (present-only, fail-open on a non-security knob: the gate still scans every call) and then the LUCID
 *  judgment overlay (P-JEV.1, ADR-0374), rewritten at each spawn from the stored choice + the LIVE lock state
 *  so a session spawned under AskSage lockdown is pinned to `llm` even if the user saved `typesafe` earlier.
 *  omp deep-merges later files over earlier ones. If the overlay cannot be written, refuse to spawn: with a
 *  saved TYPESAFE_API_KEY, omp's default `auto` would route judgments to api.typesafe.ai, which under
 *  lockdown is CUI backflow, so "could not pin" must never degrade to "unpinned". */
async function ompConfigs(workspace: string = currentWorkspace()): Promise<string[]> {
  enforceOneActiveAccounts();
  const configs = [ACP_CONFIG, CACHE_CONFIG, BROWSER_APPROVAL].filter((c) => existsSync(c)); // ADR-0868: acp_config + its two split-outs, in order
  const overlay = judgmentOverlayFile();
  const plan = judgePlan();
  writeJudgmentOverlay(overlay, plan.chain); // throws -> the caller's spawn rejects, named
  // P-JEV.5 (ADR-0416): the judgment extension in the child skips a banned local judge in-process and counts
  // new failures against the same list; children inherit process.env, so this is set here, at every spawn.
  Object.assign(process.env, judgeBanEnv(plan.localProviders, plan.banned));
  // P-MODEL.8 (ADR-0448): a Gemini session's Thinking / Architect / Subtask roles go to Gemini 4 Argon.
  // Rewritten every spawn (an empty map when it does not apply) so a stale role never survives a switch.
  const roles = modelRolesOverlayFile();
  writeModelRolesOverlay(roles, heavyRoleModel({ chatModel: lastModel(), locked: asksageOnly() || managedAsksageOnly(), allowed: modelAllowed }));
  // P-CTX.2b (ADR-0579): omp's tool-result window, sized to the chat model's context window when a Local
  // Provider serves it. Rewritten every spawn (an empty map when omp's 50 KB default stands) so a small
  // window never survives a switch to a large model. A write failure throws and the spawn rejects, named,
  // like the two overlays above: a window the user chose must not silently fall back to 50 KB.
  const windowFile = resultWindowOverlayFile();
  writeResultWindowOverlay(windowFile, resolveResultWindow(resultWindowSetting(), chatModelContextWindow(lastModel(), listLocalProviders())));
  // P-MODEL.11 (ADR-0602): may a subagent call pick its model. omp reads `task.perCallModel` only from operator
  // layers, so this overlay is the one place it can be turned on; the value is always written (off included) so a
  // global config.yml cannot reopen what lockdown or org policy closed. A write failure throws, like the others.
  const perCallFile = perCallModelOverlayFile();
  writePerCallModelOverlay(perCallFile, perCallModelView().effective);
  // LUCID's answer to the user's own allow rules is over their files, and under LUCID's: what these say of a tool stays.
  return [writeBashRulesOverlay(workspace), ...configs, overlay, roles, windowFile, perCallFile, await writeShoppingSkillsOverlay(workspace)];
}

/** P-ACCT.2 (ADR-0831): before any omp child starts (master, util, fleet lane; and at engine start, dev.ts),
 *  leave each provider ONE active OAuth account: the one LUCID has on record, the rest parked, losslessly.
 *  Otherwise a login that landed outside the broker's exit handler would let omp rotate accounts on its own. */
export function enforceOneActiveAccounts(): void {
  const providers = [...GATEWAY, ...MAJORS, ...OTHERS];
  for (const r of enforceOneActiveOauth((vaultId) => { const prov = providers.find((x) => x.oauthId === vaultId); return prov ? activeAccountId(prov.id) : undefined; })) {
    console.log(`[accounts] ${r.provider}: ${r.parked} extra active account(s) parked; one active account kept`);
  }
}

/** P-MODEL.11 (ADR-0602): the stored per-call model choice under the LIVE lock and managed model policy. One
 *  place, so the spawn overlay and the Settings card say the same thing. */
export function perCallModelView(): PerCallModelView {
  return resolvePerCallModel(perCallModelSetting(), { asksageLocked: asksageOnly() || managedAsksageOnly(), models: managedConfig().config?.models });
}

/** P-JEV.5 (ADR-0416): everything the judge chain is built from, read live: the stored choice under the
 *  lock state, the TypeSafe key, the enabled LUCID local providers' models minus the banned ones, and the
 *  session's chat model. One place, so the spawn overlay and the Settings card say the same chain. */
export interface JudgePlan { resolved: ResolvedJudgmentProvider; chain: string[]; keySet: boolean; localProviders: string[]; banned: string[] }
export function judgePlan(): JudgePlan {
  const resolved = resolveJudgmentProvider(judgmentProvider(), asksageOnly() || managedAsksageOnly());
  const keySet = typesafeKeySet();
  const providers = listLocalProviders();
  const localProviders = providers.map((p) => p.ompProvider);
  const banned = bannedJudges(judgeFailures());
  const locals = providers.filter((p) => p.enabled).flatMap((p) => p.models.map((m) => `${p.ompProvider}/${m.id}`)).filter((l) => !banned.includes(l));
  // P-JEV.6 (ADR-0421): a banned model is never NAMED in the chain, the chat model included (omp still
  // appends the live session model itself for the effort pick; the breaker refuses that call in-process).
  const chatModel = lastModel();
  const chain = judgeChain({ effective: resolved.effective, keySet, locals, chatModel: banned.includes(chatModel) ? "" : chatModel });
  return { resolved, chain, keySet, localProviders, banned };
}

// P-DESIGN.1 (ADR-0154): read the workspace DESIGN.md (if any) and wrap it as standing design-invariant
// guidance for the user-turn preamble. Re-read every turn (cheap, small file) so edits take effect live.
// Resilient: any read failure just yields "" (the agent proceeds without design invariants, never blocks).
// P-VOICE.5 (ADR-0248): the voice medium for THIS turn, read live so the block appears the turn after the
// user switches conversation mode on and vanishes the turn after they switch it off - no session restart, no
// renderer round-trip. Fail-soft: an unreadable settings file just means the agent answers normally.
function spokenReplyForTurn(): string | null {
  try {
    const v = voiceSettings();
    return spokenReplyGuidance(replyMedium(v.ttsAutoSpeak, v.ttsConversation));
  } catch { return null; }
}

function readDesignInvariants(workspace: string): string {
  try {
    const p = designDocPath(workspace);
    return existsSync(p) ? designInvariantsBlock(readFileSync(p, "utf8")) : "";
  } catch { return ""; }
}

// The omp binary, resolved once and PROVEN runnable. Shares desktop/omp_bin.ts with dev.ts and
// agent_run.ts: three private copies of this resolver had already drifted once (commit c2d8cf9 exists
// only because the OAuth broker picked a different omp than this file did), and the v2.0.0 EPERM
// regression came from accepting a path on existence alone. See omp_bin.ts for the full reasoning.
let ompBinCache: string | null = null;
/** P-SANDBOX.WIN1 (ADR-0658): the headline reason Windows exec is not isolated, logged once per engine run
 *  (respawns resolve again; the line repeats only when the reason itself changes). */
let loggedSandboxFallback = "";
function logSandboxFallbackOnce(f: SandboxFallback): void {
  const line = `[sandbox] not isolated (${f.kind}): ${f.detail}`;
  if (line === loggedSandboxFallback) return;
  loggedSandboxFallback = line;
  console.error(line);
}
/** P-SANDBOX.10 (ADR-0387): run the wrapped `<omp> --version` once per distinct plan and judge it with
 *  runtimeProbeVerdict. Cached per engine process: a runtime that could not boot is not re-probed on
 *  every respawn, and one that did is not paid for twice. Never throws.
 *  P-SANDBOX.21 (ADR-0826 amendment 2): keyed by what the plan is made of (`key`), and wrapped only on a miss: an MXC
 *  plan names a fresh request file each time it is wrapped, which is deleted once the probe has run.
 *  ADR-0827: `keepFailure` is false for a spawn carrying the user's folders, whose failed probe refuses the start;
 *  that verdict is not cached (cachedProbeVerdict), so one transient failure does not refuse every retry. */
const runtimeProbeCache = new Map<string, Promise<ReturnType<typeof runtimeProbeVerdict>>>();
function appContainerRuntimeProbe(key: string, wrap: () => SandboxPlan, keepFailure: boolean): Promise<ReturnType<typeof runtimeProbeVerdict>> {
  return cachedProbeVerdict(runtimeProbeCache, key, async () => {
    let plan: SandboxPlan | undefined;
    try {
      plan = wrap();
      const child = Bun.spawn([plan.cmd, ...plan.args], { ...lucidStart({ ...process.env, ...plan.env }), stdin: "ignore", stdout: "pipe", stderr: "pipe", windowsHide: true });
      let timedOut = false;
      const timer = setTimeout(() => { timedOut = true; child.kill(); }, 60_000);
      const [stdout, stderr, exitCode] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text(), child.exited]);
      clearTimeout(timer);
      return runtimeProbeVerdict({ exitCode, stdout, stderr, timedOut });
    } catch (e) {
      return { ok: false as const, reason: `the contained agent runtime could not be probed (${String((e as Error).message ?? e)})` };
    } finally {
      if (plan) releaseMxcRequest(mxcRequestFileOf(plan.args));
    }
  }, keepFailure);
}

/** P-SANDBOX.21 (ADR-0826): which runtime would contain an omp spawn right now. It touches nothing of the main
 *  session's posture, so a fleet lane can ask the same question. */
interface AgentSandbox {
  profileCaps: ProfileCaps;
  /** The user's Off switch in the Security panel is on (managed policy can override it). */
  offSwitch: boolean;
  mxc: MxcHost | undefined;
  res: BackendResolution;
}
function resolveAgentSandbox(): AgentSandbox {
  // P-SANDBOX.7 (ADR-0173): the packaged Windows helper ships at <repo>/bin/lucid-appcontainer.exe
  // (bin/** rides the `repo` extraResources), resolved through repo_root (NEVER import.meta.dir,
  // ADR-0356) and passed ONLY when it exists on disk; bare-name PATH lookup stays the dev loop.
  // P-SANDBOX.7b (ADR-0174): a mediated (network-on) profile inside an AppContainer reaches the
  // loopback egress proxy ONLY when the one-time elevated loopback exemption is registered.
  // Without it, committing to isolation cuts EVERY byte of the child's traffic (provider APIs
  // included, i.e. a dead chat session), so network-on profiles stay the DISCLOSED passthrough
  // until `lucid-appcontainer --register-loopback` has run; network-off profiles isolate
  // regardless (they need no loopback and no exemption).
  const profileCaps = caps("trusted-local");
  const acHelper = process.platform === "win32" ? repoAsset("bin", "lucid-appcontainer.exe") : null;
  const acBundled = !!acHelper && existsSync(acHelper);
  // P-SANDBOX.12 (ADR-0390): the user's Off switch (a LUCID setting, no admin needed). Managed
  // require-isolation wins: a policy-required sandbox is never turned off from the panel. P-SANDBOX.14
  // (ADR-0394): so does a managed sandbox.allowUserOff === false.
  const offSwitch = process.platform === "win32" && userTurnedSandboxOff(loadSettings().sandboxWindowsMode, managedSandboxLocksOn(managedConfig().config));
  const userOff = acBundled && offSwitch;
  const acUsable = acBundled && !userOff && (!profileCaps.canNetwork || loopbackExempted());
  // P-SANDBOX.WIN1 (ADR-0658): each runtime passed over carries its concrete reason into the resolution;
  // the headline one is logged once per engine run (logSandboxFallbackOnce) and shown in the panel.
  const helperFallback: SandboxFallback | undefined = acBundled && !userOff && !acUsable
    ? { kind: "helper-loopback", detail: `lucid-appcontainer helper bundled but its loopback exemption is not registered; enable it once from an elevated shell: "${acHelper}" --register-loopback` }
    : undefined;
  // P-MXC.1 (ADR-0441): the Microsoft eXecution Container executor is tried BEFORE the first-party
  // helper when it is staged, verified against the pin and answered --probe. Same Off switch; the same
  // loopback precondition for a network-on profile on the AppContainer (DACL) tier, because MXC runs under
  // the helper's moniker and reaches the egress proxy only through that one-time exemption; the kernel
  // tier (BaseContainer) takes an explicit host-loopback allow and needs no exemption.
  // The executor's own --probe names the elevated steps the host still needs (system-drive metadata, the
  // NUL device). Until they are done, cmd.exe / node / bun subprocesses die with EPERM inside the
  // container, so mxcOffer answers "host prep pending" at once, without running the round trip.
  let mxc: MxcHost | undefined;
  let mxcFallback: SandboxFallback | undefined;
  if (process.platform === "win32") {
    if (offSwitch) mxcFallback = { kind: "user-off", detail: "you turned the Windows sandbox off in the Security panel" };
    else {
      const o = mxcOffer(mxcHost({ resourcesPath: process.env.LUCID_RESOURCES || undefined }), { needsNetwork: profileCaps.canNetwork, loopbackExempted });
      if ("mxc" in o) mxc = o.mxc;
      else mxcFallback = o.fallback;
    }
  }
  // P-SEC.SPAWNPATH1 (ADR-0833): with no usable bundled helper, resolveBackend locates `lucid-appcontainer` on
  // PATH's absolute entries (the dev loop) and spawns that absolute path, never the bare name in the workspace.
  // A bundled helper held back (Off switch, loopback missing) is not swapped for a PATH copy: locate finds none.
  const res = resolveBackend({
    requireIsolation: managedRequireIsolation(managedConfig().config),
    appContainerHelper: acUsable ? acHelper! : undefined,
    locate: acBundled && !acUsable ? () => null : undefined,
    mxc,
    mxcFallback,
    helperFallback,
  });
  return { profileCaps, offSwitch, mxc, res };
}

/** P-SANDBOX.3 (ADR-0167): one deduped audit sink for the mediated-egress proxy: a blocked subprocess reach-out
 *  becomes a canonical `egress` SecurityEvent (audit / OCSF). One per process (the dedupe set is stateful, and
 *  the proxy singleton keeps the first sink it is given), shared by the main session and the fleet lanes. */
const agentEgressAudit = egressAuditSink();

/** P-SANDBOX.2 (ADR-0166): the mediated egress proxy for an isolating backend, or undefined (the spawn then
 *  runs network-off, fail-closed). P-SANDBOX.21 (ADR-0826): it binds the port the previous engine run used
 *  (`<data root>/egress-proxy-port`), because a held lane outlives the engine and keeps the proxy address it
 *  was started with; a new port would cut its network until it is restarted. */
async function agentEgressProxy(): Promise<SandboxProxy | undefined> {
  const file = process.env.LUCID_DATA_ROOT ? join(process.env.LUCID_DATA_ROOT, "egress-proxy-port") : null;
  let saved = 0;
  try { if (file) saved = Number.parseInt(readFileSync(file, "utf8"), 10) || 0; } catch { /* first run: any port */ }
  let ep = saved ? await ensureEgressProxy({ dnsPort: 53, httpPort: saved, onEvent: agentEgressAudit }) : null;
  ep ??= await ensureEgressProxy({ dnsPort: 53, onEvent: agentEgressAudit }); // the saved port is taken: a new one
  if (!ep) {
    console.error("[sandbox] mediated egress proxy unavailable - this session runs network-off (fail-closed, ADR-0166).");
    return undefined;
  }
  if (file && ep.httpPort !== saved) {
    try { writeFileSync(file, String(ep.httpPort)); } catch { /* the next run takes any port */ }
  }
  return { host: ep.host, httpPort: ep.httpPort, httpProxyUrl: ep.httpProxyUrl, resolvConfPath: ep.dnsPort === 53 ? ep.resolvConfPath : undefined };
}

/** Where a contained omp's own files are: the repo it runs from, its bun, and the PATH it would get. */
interface AgentRuntimeRoots {
  /** The lane runtime copy that holds all of it, when it runs from one. */
  copy?: string;
  repoRoot: string;
  bunBin: string | undefined;
  /** The spawn's environment (the engine's, or a held lane's mapped onto its runtime copy). */
  env: Record<string, string | undefined>;
}

/** The sandbox context for `ompBin` in `workspace` under the resolved backend: grants and environment for an
 *  AppContainer runtime (helper or MXC), just the workspace and proxy for the others. */
function agentSandboxCtx(res: Extract<BackendResolution, { ok: true }>, ompBin: string, workspace: string, proxy: SandboxProxy | undefined, roots: AgentRuntimeRoots): SandboxCtx & { userFolders?: string[] } {
  if (res.backend.name !== "appcontainer" && res.backend.name !== "mxc") return { workspace, proxy, startFolder: startFolder(), installRoots: installFolders(roots.repoRoot, roots.bunBin, roots.copy), daemonDir: res.backend.isolates ? prepareOmpDaemon(homedir()) : undefined };
  // P-SANDBOX.9 (ADR-0386): an AppContainer child reads NOTHING it was not granted, so the contained
  // omp also needs the repo tree, the bun runtime its shim execs, and rw on ~/.omp (+ a temp dir in it).
  // P-SANDBOX.11 (ADR-0389): a shellPath pinned in omp's config must be reachable inside the container.
  const g = appContainerRuntimeGrants({ repoRoot: roots.repoRoot, home: homedir(), bunBin: roots.bunBin, ompBin, shellPath: pinnedShell(homedir(), workspace), gitRoot: discoverGitRoot(process.env) });
  // P-SANDBOX.14 (ADR-0394): the admin-approved folders ride every contained spawn (the runtime probe
  // uses the same ctx, so a grant the helper cannot apply keeps the session off the container).
  const policy = managedPolicyFolderPlan();
  // MXC snapshots the folder list at launch. AppContainer already consumes the Windows ACE directly.
  const grantRx = [...g.grantRx, ...policy.grantRx];
  const grantRw = [...g.grantRw, ...policy.grantRw];
  const user = res.backend.name === "mxc" && !managedSandboxFoldersLocked(managedConfig().config)
    ? verifiedMxcFolders(repoAsset("bin", "lucid-appcontainer.exe"), { grantRx, grantRw, skipped: [] }) : null;
  if (user) {
    grantRx.push(...user.grantRx);
    grantRw.push(...user.grantRw);
  }
  const dataRootRefused = dataRootRefusal(workspace, grantRw, grantRx, engineDataRoot()); // ADR-0827 decision 1
  if (dataRootRefused) throw new Error(dataRootRefused);
  // P-SANDBOX.17 (ADR-0399): Git for Windows cannot start inside the AppContainer, so the contained agent's
  // `git` is the broker shim (tools/git-broker/git.cmd), which asks the engine to run the real git.
  // P-SANDBOX.20 (ADR-0825): the backend sets the contained child's PATH (the spawn's, broker shim first: an MXC
  // container would otherwise start from the user's default PATH) and gives omp its own daemon directory (the
  // per-user daemon's pipe refuses an AppContainer, which failed session/new; a contained agent must not
  // reach an uncontained daemon anyway).
  // P-SANDBOX.21 (ADR-0826): and what the engine adds to an agent's environment (carriedAgentEnv), which an MXC
  // container would otherwise never see.
  const pathKey = Object.keys(roots.env).find((k) => k.toUpperCase() === "PATH") ?? "PATH";
  const env: Record<string, string> = { ...carriedAgentEnv(roots.env), [pathKey]: roots.env[pathKey] ?? "", ...prependPathOverlay(roots.env, join(roots.repoRoot, "tools", "git-broker")), OMP_DAEMON_DIR: join(homedir(), ".omp", "run", "daemon-contained") };
  try { mkdirSync(g.tmpDir, { recursive: true }); } catch { /* the helper's grant then fails closed, loudly */ }
  return { workspace, proxy, startFolder: startFolder(), grantRx, grantRw, tmpDir: g.tmpDir, env, userFolders: user ? [...user.grantRw, ...user.grantRx] : [] };
}

/** P-SANDBOX.10 (ADR-0387) + P-SANDBOX.21 (ADR-0826): did the real runtime start through `plan`'s wrap? The
 *  probe runs `<omp> --version` through the same wrap (`ompHead`: the argv that starts omp, ADR-0838); and on
 *  Windows the real spawn must also fit in a command line, which the short probe does not show. */
async function containedRuntimeVerdict(backend: Extract<BackendResolution, { ok: true }>["backend"], plan: { cmd: string; args: string[] }, ompHead: string[], profileCaps: ProfileCaps, ctx: SandboxCtx & { userFolders?: string[] }): Promise<ReturnType<typeof runtimeProbeVerdict>> {
  if (process.platform === "win32") {
    const fits = windowsCommandLineVerdict([plan.cmd, ...plan.args]);
    if (!fits.ok) return fits;
  }
  if (ctx.env) ctx = { ...ctx, env: Object.fromEntries(Object.entries(ctx.env).filter(([k]) => k !== START_ENV)) }; // new at each start: not part of the answer
  return appContainerRuntimeProbe(JSON.stringify([plan.cmd, backend.name, ompHead, profileCaps, ctx]), () => backend.wrap([...ompHead, "--version"], profileCaps, ctx), !ctx.userFolders?.length);
}

/** P-SANDBOX.21 (ADR-0826): a fleet lane's omp spawn, contained the way the main session's is. `copy` is the lane
 *  runtime copy the spawn was mapped onto (P-HOLDER.2), null when it runs from the install or a checkout.
 *  No isolating runtime (or the Off switch): the spawn unchanged, the disclosed passthrough lanes always were.
 *  Amendment 3: a lane follows the main session's actual posture (lanePosture). While the main session runs as the
 *  disclosed passthrough because its own runtime check failed, the lane does too. Otherwise a runtime the lane's agent
 *  cannot start in (its runtime check failed, the Windows command-line limit included) refuses the lane by name, with
 *  or without managed policy (amendment 2). `spawn.env` is the lane's whole environment (the fleet passes it without the
 *  engine's agent token). `release` deletes the MXC request file once the child has read it (the caller calls it on
 *  the child's first output or its end). */
export async function containLaneSpawn(laneId: string, spawn: HeldSpawn, cwd: string, copy: string | null): Promise<HeldSpawn> {
  const { profileCaps, res } = resolveAgentSandbox();
  if (!res.ok) throw new Error(`agent "${laneId}" was not started: ${res.reason}`);
  if (!res.backend.isolates) return spawn;
  const requireIso = managedRequireIsolation(managedConfig().config);
  if (lanePosture(sandboxStatus().state, requireIso) === "passthrough") {
    console.error(`[sandbox] agent "${laneId}" runs as the disclosed passthrough, like the main session, whose agent could not start inside the container (ADR-0826 amendment 3)`);
    return spawn;
  }
  const proxy = profileCaps.canNetwork ? await agentEgressProxy() : undefined;
  const roots: AgentRuntimeRoots = copy
    ? { copy, repoRoot: join(copy, "repo"), bunBin: join(copy, "runtimes", process.platform === "win32" ? "bun.exe" : "bun"), env: spawn.env }
    : { repoRoot: resolvedRepo().root, bunBin: process.env.LUCID_BUN_BIN, env: spawn.env };
  const argv = [spawn.cmd, ...spawn.args];
  const ctx = agentSandboxCtx(res, ompEntryOf(argv), cwd, proxy, roots);
  const d = wrapForProfile({ argv, caps: profileCaps, ctx, resolution: res });
  if (d.action === "refuse") throw new Error(`agent "${laneId}" was not started: ${d.reason}`);
  const runtime = res.backend.name;
  const request = runtime === "mxc" ? mxcRequestFileOf(d.plan.args) : null;
  if (runtime === "appcontainer" || runtime === "mxc") {
    const verdict = await containedRuntimeVerdict(res.backend, d.plan, argv.slice(0, ompHeadLength(argv)), profileCaps, ctx);
    if (!verdict.ok) {
      releaseMxcRequest(request);
      if (ctx.userFolders?.length) throw new Error(`agent "${laneId}" was not started: ${folderGrantRefusal(ctx.userFolders, verdict.reason, process.platform, new Date().toISOString()).execBlocked}`);
      const refusal = laneContainmentRefusal(laneId, runtime, verdict.reason, requireIso);
      console.error(`[sandbox] ${refusal} (ADR-0826)`);
      throw new Error(refusal);
    }
  }
  console.error(`[sandbox] agent "${laneId}" runs contained (${res.backend.name}${proxy ? ", network through the egress proxy" : ", network off"}) (ADR-0826)`);
  return { cmd: d.plan.cmd, args: d.plan.args, env: { ...spawn.env, ...d.plan.env }, release: () => releaseMxcRequest(request) };
}

function ompBin(): string {
  if (ompBinCache) return ompBinCache;
  startFolder(); // throws its own reason (ADR-0858); inside the probe it would read as "no omp"
  // P-OMP-BOOT.2 (ADR-0358): a timeout is "slow machine", not "missing binary". See omp_bin.ts.
  const probe = (candidate: string): boolean | "timeout" => {
    try {
      return bunProbeVerdict(Bun.spawnSync([candidate, "--version"], { ...lucidStart(), stdout: "ignore", stderr: "ignore", timeout: OMP_PROBE_TIMEOUT_MS }));
    } catch { return false; }
  };
  return adoptOmpResolution(resolveOmpBin({ envBin: process.env.LUCID_OMP_BIN, home: homedir(), exeSuffix: process.platform === "win32" ? ".exe" : "", join }, probe));
}
function adoptOmpResolution(r: OmpResolution): string {
  if (r.indeterminate) console.error(`[omp] probe timed out; using ${r.bin} anyway (slow cold start, not a missing binary): ${r.timedOut.join(", ")}`);
  else if (!r.proven) console.error(`[omp] no runnable omp found; tried: ${r.rejected.join(", ")}`);
  ompBinCache = r.bin;
  return r.bin;
}
/** P-BOOTPERF.1 (ADR-pending): the same proven resolution as ompBin(), probed WITHOUT blocking the
 *  engine. The sync probe is Bun.spawnSync on the event loop that serves every route, so on a cold,
 *  antivirus-scanned Windows launch (OMP_PROBE_TIMEOUT_MS per candidate) the renderer's workspace bar,
 *  turn-status and net-status probes all hung behind it; the status probe then timed out into the
 *  composer's Reconnect button. start() awaits this first, so the sync ompBin() callers after it hit the
 *  cache. One resolution per engine, shared by concurrent callers. Rejects only when the start folder cannot be made. */
let ompBinPending: Promise<string> | null = null;
async function ompBinAsync(): Promise<string> {
  if (ompBinCache) return ompBinCache;
  startFolder(); // as in ompBin()
  ompBinPending ??= resolveOmpBinAsync(
    { envBin: process.env.LUCID_OMP_BIN, home: homedir(), exeSuffix: process.platform === "win32" ? ".exe" : "", join },
    ompProbeAsync,
  ).then(adoptOmpResolution);
  return ompBinPending;
}
/** `<candidate> --version` as a non-blocking capability probe: true ran, false failed to run or exited
 *  non-zero, "timeout" did not answer in OMP_PROBE_TIMEOUT_MS (slow machine, not a missing binary). */
async function ompProbeAsync(candidate: string): Promise<boolean | "timeout"> {
  try {
    const child = Bun.spawn([candidate, "--version"], { ...lucidStart(), stdin: "ignore", stdout: "ignore", stderr: "ignore", windowsHide: true });
    let timedOut = false;
    const timer = setTimeout(() => { timedOut = true; child.kill(); }, OMP_PROBE_TIMEOUT_MS);
    try { await child.exited; } finally { clearTimeout(timer); }
    return timedOut ? "timeout" : bunProbeVerdict({ exitCode: child.exitCode, signalCode: child.signalCode });
  } catch { return false; } // ENOENT / EPERM / EACCES: cannot run this one
}

/** P-FLEET.L1: the gated omp argv for a LOCAL LANE. Same extensions that protect a session as the master (invariant 4),
 *  WITHOUT the renderer-coupled ones (preview / agent-builder / slash-command / fleet_status - a lane has no canvas,
 *  and a lane calling fleet_status would recurse). A missing protecting file REFUSES (sessionArgs throws):
 *  FleetLaneManager.spawn turns this into a named refusal on the lane card. */
export async function fleetLaneArgv(workspace: string = currentWorkspace(), running = false): Promise<{ cmd: string; args: string[] }> {
  if (!running) await savedKeysReady(); // an agent that already runs has its keys; a slow keyring must not end it
  const session = sessionArgs({ ...LANE_SESSION, repo: resolvedRepo().root, configs: [...(await ompConfigs(workspace)), ...desktopConfigs(workspace)] });
  const [cmd, ...head] = ompSessionLaunch(ompBin(), workspace);
  return { cmd: cmd!, args: [...head, "acp", ...session, ...ASK_ALL_ARGS, "--append-system-prompt", `${DELEGATION_POLICY}\n\n${BUILD_POLICY}`] };
}

/** P-ASK.2 (ADR-0863): a lane's web search, by the rules of the main session's (`session/request_permission` below):
 *  never from a CUI session under AskSage lockdown, else unasked when the user's settings allow web search. */
export function laneWebSearch(sessionId: string | null): "allow" | "ask" | "block" {
  if (cuiLocked(sessionId)) return "block";
  return egressPosture().allowWebSearch ? "allow" : "ask";
}

/** P-INTERJECT.1: the per-child env overlay that routes mid-turn operator notes to ONE omp child.
 *  `target` is "master" for the master chat session or the laneId for a fleet lane; the child's
 *  interject_extension polls the dev server with it. LUCID_DEV_URL / LUCID_INTERJECT_URL are set on
 *  process.env by dev.ts once the server binds (children inherit process.env; the overlay re-states
 *  LUCID_DEV_URL only for determinism - LUCID_INTERJECT_TARGET is the genuinely per-child part).
 *  P-BROWSER.1 (wave 2): LUCID_BROWSER_URL (the token'd /api/browser base for browser_extension.ts)
 *  rides along the same way, re-stated for determinism. */
export function interjectChildEnv(target: string): Record<string, string> {
  const env: Record<string, string> = { LUCID_INTERJECT_TARGET: target };
  if (process.env.LUCID_DEV_URL) env.LUCID_DEV_URL = process.env.LUCID_DEV_URL;
  if (process.env.LUCID_BROWSER_URL) env.LUCID_BROWSER_URL = process.env.LUCID_BROWSER_URL;
  return env;
}
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
// CREATOR-0 (ADR-0279/0284): this engine's flavor. `creator` is offerable as a UI mode only here; its
// omp mode and permission posture are IDENTICAL to Agent (uiModePosture), so no gate behavior changes.
const BUILD_INFO = flavorInfo(resolveBuildFlavor(process.env));
// getConfig() caps the session warm-up at this bound so the model picker never blocks on a slow/hung
// omp session init — it returns the current config and the renderer re-polls for the live list.
const CONFIG_WARM_MS = 6000;
// P-KG-INGEST.5 (ADR-0264): hard bounds on the ACP handshake / session lifecycle calls. Before these, a
// spawned-but-mute omp left `initialize` or `session/new` pending FOREVER, which wedged the whole chat
// history import at "0/500 messages" with no way to stop it. Prompts are excluded: they keep their own
// idle clock (a real turn can legitimately think for minutes).
const HANDSHAKE_MS = 20_000; // initialize
const SESSION_MS = 30_000;   // session/new, session/set_config_option
/** P-ASKLUCID.SPEED1: a warm spare side-completion session older than this is closed and reopened (omp config,
 *  keys or the workspace may have changed under it). */
const SPARE_MAX_AGE_MS = 10 * 60_000;
// Whole-completion ceiling for ONE utility extraction (spawn + handshake + session + prompt). The import
// runs hundreds of these back-to-back behind utilLock, so one wedged call must never stall the queue.
const COMPLETE_MS = 180_000;
// P-RECOVER.1 (ADR-0385): a recovery's session/load is bounded. Unbounded, one hung load held the watchdog's
// healthBusy forever, so no later recovery could ever run. Generous: omp replays the whole history on load.
const RESUME_MS = 120_000;
/** The refusal a second concurrent chat turn gets. Exported so dev.ts can pass it through verbatim. */
export const TURN_ALREADY_RUNNING = "A chat turn is already running";
/** P-RECOVER.1: why no replacement agent starts while the previous one's process tree may still be running. */
const AGENT_NOT_STOPPED = "The previous agent process could not be confirmed stopped, so LUCID will not start another one beside it. Quit and reopen LUCID.";

/** P-RECOVER.1: one bounded line for a recovery log/incident. ACP errors arrive as plain `{ code, message }`
 *  objects (ACPClient rejects with the JSON-RPC error as-is), not Error instances. */
function errText(e: unknown): string {
  if (e instanceof Error) return e.message.slice(0, 200);
  if (e && typeof e === "object" && "message" in e && typeof e.message === "string") return e.message.slice(0, 200);
  return String(e).slice(0, 200);
}

/** omp refused a change the user made. The message is for the user. */
export class NotTaken extends Error {
  constructor(why: unknown) { super(`The agent did not take the change: ${errText(why)}`); }
}

/** P-ASKLUCID.SPEED1: where a side completion is, for a caller that shows it: behind another one, opening its
 *  throwaway session, or receiving the answer's first text. */
export type CompletePhase = "queued" | "starting" | "writing";
/** Options for one utility completion. `signal` lets a batch caller (chat-history import) stop mid-flight. */
export type CompleteOpts = {
  idleMs?: number; model?: string; signal?: AbortSignal;
  /** P-ASKLUCID.7 (ADR-0588): picture blocks that ride after the text, the same ACP shape a user-attached image
   *  uses (P-VISION.1). Absent or empty is a text-only completion, as before. */
  images?: readonly { data: string; mimeType: string }[];
  /** A text-only side completion (Ask Lucid, the buddy ideas) opens its throwaway session with NO MCP servers:
   *  it never uses tools, and every server (plugin, agent-firewall stdio child) would otherwise be connected or
   *  spawned for each call. */
  noMcp?: boolean;
  onPhase?: (p: CompletePhase) => void;
  /** P-ASKLUCID.MODEL1: the model to use when omp refuses `model` (e.g. one its list has not loaded yet); clamped
   *  by lockdown like `model`. `onModel` hears the model the session actually runs on. */
  fallbackModel?: string;
  onModel?: (model: string | undefined) => void;
};
/** The ACP prompt for a side completion: the text, then any pictures. */
function completionPrompt(system: string, user: string, opts: CompleteOpts): { type: "text" | "image"; text?: string; data?: string; mimeType?: string }[] {
  const images = (opts.images ?? []).filter((im) => !!im?.data && !!im?.mimeType).map((im) => ({ type: "image" as const, data: im.data, mimeType: im.mimeType }));
  return [{ type: "text" as const, text: `${system}\n\n${user}` }, ...images];
}

/** The resolved omp spawn: the command (omp itself, or a sandbox wrapper around it), its args, the env
 *  overlay for this child only, and whether the command is the Windows AppContainer helper (P-BROWSER.4). */
export type SpawnPlan = { cmd: string; args: string[]; env: Record<string, string>; contained: boolean };

/** A composed abort: fires after `ms`, or as soon as `parent` aborts. dispose() clears the timer. */
export type Deadline = { readonly signal: AbortSignal; dispose(): void };

function deadlineSignal(ms: number, parent?: AbortSignal): Deadline {
  const ctl = new AbortController();
  const onParent = () => ctl.abort(new Error("cancelled"));
  const timer = setTimeout(() => ctl.abort(new Error(`completion exceeded ${ms}ms`)), ms);
  timer.unref?.();
  if (parent?.aborted) onParent();
  else parent?.addEventListener("abort", onParent, { once: true });
  return { signal: ctl.signal, dispose() { clearTimeout(timer); parent?.removeEventListener("abort", onParent); } };
}

/** Wait for the chat gate to go idle, but give up the moment the caller aborts (a chat turn whose end()
 *  never fires must not park a background extraction forever). Resolves either way; the caller's next
 *  bounded request observes the abort and unwinds. */
function whenIdleOrAborted(gate: ChatGate, signal?: AbortSignal): Promise<void> {
  if (!signal) return gate.whenIdle();
  if (signal.aborted) return Promise.resolve();
  const { promise, resolve } = Promise.withResolvers<void>();
  const done = () => { signal.removeEventListener("abort", done); resolve(); };
  signal.addEventListener("abort", done, { once: true });
  void gate.whenIdle().then(done);
  return promise;
}

/** ADR-R010: set only by the Rust app, which can show the old window beside its own. */
const COMPANION_ON = process.env.LUCID_COMPANION === "1";

export type ChatEvent =
  | { type: "turn-snapshot"; snapshot: TurnSnapshot }
  | { type: "token"; text: string }
  | { type: "thinking"; text: string }
  // P-CHAT.1 (ADR-0104): `code` carries the tool's authored content so the chat can show an inline,
  // expandable code/diff preview — a write's `content`, or an edit's `oldText`/`newText` (rendered as a
  // diff). Bounded server-side. Absent for tools with no authored code (read/search/bash command shown as detail).
  // P-EVAL.4 (ADR-0318): `id` is omp's toolCallId. It is the join key for the REAL tool name, which the
  // ACP update itself cannot carry (`name` here is only the coarse ACP `kind`: "other" for every custom
  // and MCP tool). The renderer keeps it on the chip so a later `tool-meta` event can relabel it, and
  // sends it with the engineering report so the server can resolve real names.
  // P-PROGRESS.1: `input` (bounded, code-stripped arguments) and `intent` (the agent's `i` phrase).
  | { type: "tool"; id?: string; name: string; detail: string; code?: { path: string; content?: string; oldText?: string; newText?: string; patch?: string }; input?: string; intent?: string }
  // P-EVAL.4 (ADR-0318): the tool_meta extension reported the real name (and later the pass/fail) for a
  // call already streamed as `tool`. Display + report metadata only, never a gate.
  // P-PROGRESS.1: the engine's own settle report adds `elapsedMs`.
  // P-CTX.2b (ADR-0579): `window` says how much of the result the model was shown when omp cut it.
  | { type: "tool-meta"; id: string; name: string; ok?: boolean; elapsedMs?: number; window?: ResultSpill }
  // P-PROGRESS.1: the turn's progress view (every PROGRESS_TICK_MS and on each settled call) and the
  // same-folder wait. Both go through onEvent directly, never the activity sink, like `slow`.
  | { type: "progress"; progress: ProgressView }
  | { type: "waiting"; wait: WaitView }
  // P-JEV.2 (ADR-0377): one typed judgment the omp child answered during this turn (question, answers with
  // probabilities, which backend answered, latency, error). Self-reported by the judgment extension, which
  // awaits the desktop's acknowledgment before omp acts on the answer, so this always precedes `done`.
  | { type: "judgment"; report: JudgmentReport }
  // P-IMG.1 (ADR-0208): a tool result carried image content (generated image, chart, rendered figure). The
  // images are validated + capped in extractToolImages before this event is emitted; the UI renders them
  // inline in the reply with a download + "send to preview" (for markup) affordance.
  | { type: "tool-image"; images: { dataUrl: string; mimeType: string }[]; tool?: string; title?: string }
  | { type: "subagent"; id: string; agent: string; title: string; assignments: string[]; names?: string[] } // names = per-task names from the task call (parseTaskCall; absent when all auto-generated)
  | { type: "block"; tool: string; reason: string; severity: string; findings: string; id?: string; quarantined?: boolean; command?: string; detail?: string }
  | { type: "permission"; id: string; tool: string; detail: string; options: { optionId: string; name: string; kind?: string }[]; url?: string; egress?: boolean; localFile?: boolean; exec?: boolean; program?: string; reason?: string; note?: string; danger?: boolean }
  | { type: "preview-available"; path: string } // P-PREVIEW.2 (ADR-0096): the agent wrote a previewable file
  | { type: "preview-activity"; label: string } // P-PREVIEW.6a (ADR-0153): the agent is reviewing/testing the live preview
  | { type: "design-available"; path: string } // P-FIGMA.2 (ADR-0154): the agent wrote/updated DESIGN.md → offer to pop it out in the IDE
  | { type: "agent-builder-open"; spec: AgentSpec } // P-AGENT.8.2 (ADR-0134): open the Agent Builder pre-populated
  | { type: "slash-command-created"; command: UserCommand } // P-CMD.1 (ADR-0146): the agent created a user "/" command
  | { type: "secret-request"; request: SecretRequestView } // P-SECRET-INTAKE.1 (ADR-0476): show the secret dialog (names only, never a value)
  | { type: "usage"; used: number; size: number; cost: number }
  // P-STALL.1 (ADR-0186) / P-STALL.2 (ADR-0263): the provider has emitted NOTHING for waitedMs — the UI
  // shows "still waiting" instead of a frozen pane. Repeats each silent 2-min mark; any real activity
  // clears the silence. `pending` names the OPEN tool calls / spawned subagent tasks the turn is still
  // waiting on (longest-running first), so a long quiet stretch is legible instead of opaque.
  | { type: "slow"; waitedMs: number; pending?: PendingView[] }
  // P-GOAL.1 (ADR-0046): /goal loop events — an iteration begins, the separate checker's verdict,
  // the loop met its condition, or it stopped (cap / no-progress).
  | { type: "goal-memory"; path: string }
  | { type: "goal-iter"; n: number; max: number }
  | { type: "goal-check"; n: number; done: boolean; reason: string }
  | { type: "goal-done"; iters: number; reason: string }
  | { type: "goal-stop"; reason: string }
  // P-GOAL.9 (ADR-0054): the loop's last task — an After-Action Report (metrics + portable graphs).
  | { type: "goal-report"; path: string; summary: string; markdown: string }
  // P-NORESP.1: the model produced NOTHING (no token/thinking/tool) without erroring — a silent failure,
  // typically an overloaded/oversubscribed gov model. The UI surfaces it + recommends a fallback model.
  // P-ACCT.2 (ADR-0831): `usageLimit` - the error is a provider usage limit (omp's matcher, on the FULL error).
  | { type: "no-response"; model: string; stopReason?: string; reason?: string; usageLimit?: boolean }
  | { type: "error"; message: string } // P-GATE.2 (ADR-0853): the session did not start; the message says why and how to repair it
  // P-HEALTH.1: the harness acted on this session BY ITSELF - it probed a silent turn with the canned
  // status ask, or canceled and resumed a wedged one in place. Kept in parity with the renderer's
  // chat_events.ts union (the two are mirrored at this one boundary, like every other variant here).
  | { type: "permission-resolved"; id: string } // only beside the Rust app (LUCID_COMPANION): answered, in whichever window
  | { type: "health"; action: "probe" | "recover"; reason: string; /** P-HEALTH.3: the run did not continue on its own, so the user has to act. Only then does the chat keep a note. */ needsUser?: boolean }
  // docs/parity/lean-start.md: one line the transcript keeps as a small note (the agent process was replaced, or the
  // conversation could not be opened again). The Rust app shows it (lucid-ui, ChatEvent::Note); the Electron renderer
  // has no case for it.
  | { type: "note"; text: string; returned?: boolean }
  | { type: "extension-left-out"; name: string } // P-GATE.2 (ADR-0853): a tool or meter of LUCID did not load; the session goes on
  | { type: "done"; text?: string; model?: string; usageLimit?: boolean; providerStatus?: number }; // providerStatus = the provider refused the request; text = the authoritative full assistant reply (reconciles lossy streaming); model/usageLimit = P-ACCT.2 (ADR-0831), the model the turn ran on and whether it died of a usage limit after output

// The agent often writes/edits with a RELATIVE path (relative to the workspace it runs in). Preview +
// "Open in editor" need an ABSOLUTE path, so resolve any relative path against the workspace (a path that
// is already file://, a URL, or OS-absolute is left untouched). Module-level since P-PREVIEW.11
// (ADR-0308): both the tool_call stream handler and openPreview() resolve paths the SAME way.
function absWorkspacePath(p: string): string {
  if (!p || /^(file:\/\/|https?:\/\/|[A-Za-z]:[\\/]|\/|\\\\|~[\\/])/i.test(p)) return p;
  try { return join(currentWorkspace(), p); } catch { return p; }
}

class Backend {
  private acp: ACPClient | null = null;
  // P-RECOVER.1 (ADR-0385): every write of the master session id goes through the setter, so the id is
  // persisted (dev.ts: ~/.omp/lucid-last-session-<PORT>.json) whichever of the many paths set it. That file
  // is what the NEXT engine offers to resume after an unclean exit.
  private liveSessionId: string | null = null;
  private get sessionId(): string | null { return this.liveSessionId; }
  private set sessionId(v: string | null) {
    const changed = v !== this.liveSessionId;
    this.liveSessionId = v;
    if (v && changed) { try { this.persistSession?.(v); } catch { /* bookkeeping never breaks a chat */ } }
  }
  private persistSession: ((id: string) => void) | null = null;
  private incidentsDir = incidentDir();
  /** Test override of the log an incident quotes; null reads the one acp.ts writes (acpLogPath). */
  private acpLogOverride: string | null = null;
  /** P-RECOVER.1: the session a DEAD master was holding. start() resumes it on the replacement child, and
   *  keeps it across a failed spawn so the next attempt still resumes rather than starting fresh. */
  private reviveId: string | null = null;
  /** P-RECOVER.1: an on-demand revival is under way and has not yet written its incident. */
  private revivePending = false;
  /** P-RECOVER.1: the event sink of the current chat turn. clearTurnRecovery releases the listener only
   *  when it is still THIS sink, so a util completeShared() listener is never clobbered. */
  private turnSink: ((e: ChatEvent) => void) | null = null;
  /** P-RECOVER.1: true while a session/load replays history. The replay is old conversation, and it must
   *  not stream into a live turn's pane (or its step sidecar) when a revival happens mid-prompt. */
  private replaying = false;
  /** P-RECOVER.1: the master child restart() stopped, until its whole process tree is confirmed ended.
   *  start() spawns nothing while this is set. */
  private retired: ACPClient | null = null;
  /** P-AGENT.FOLDER1 (ADR-0806): set while Main's own folder is being moved. start() and startUtil() spawn nothing
   *  until it settles, so no agent is started in the folder mid-move or in the old path after it. */
  private folderHold: Promise<void> | null = null;
  private starting: Promise<void> | null = null;
  private sessioning: Promise<void> | null = null; // dedupe concurrent session/new (getConfig races it with a timeout)
  /** The switch of a fresh session to the user's model, which session init does not wait for, and the session it
   *  belongs to: another session waits for none. `done` never rejects. */
  private modelSet: { sid: string | null; done: Promise<unknown> } | null = null;
  /** The session whose init (`sessioning`) has not started that switch yet. */
  private settling: string | null = null;
  /** The model that switch leads to, with its session. */
  private modelNextOf: { sid: string | null; model: string } | null = null;
  /** The model the switch of the open session leads to; "" when none runs. Until it ends omp still reports its own
   *  default, which the user never picked: the window, a new Fleet agent and the last-used model go by this one. The
   *  switch of another session says nothing about the open one. */
  private get modelNext(): string { return this.modelNextOf?.sid === this.sessionId ? this.modelNextOf.model : ""; }
  private set modelNext(model: string) { this.modelNextOf = model ? { sid: this.sessionId, model } : null; }
  /** How long a prompt waits for it. */
  modelWaitMs = SESSION_MS;
  private listener: ((e: ChatEvent) => void) | null = null;
  // P-INTERJECT.1: when the current chat turn armed its listener (null when idle) - the /api/processes
  // "Master chat turn" entry. Meaningful only while `listener` is non-null.
  private turnStartedAtMs: number | null = null;
  // Approved (scanned + delimited) AskSage persona. STANDING guidance: re-delivered EVERY turn in the
  // user turn (never the frozen prefix; ADR-0007 / invariant #5) so it doesn't fade (issue #54).
  private persona: string | null = null;
  // Personalization recall (P9.2): the live <user-profile> block, re-read and re-delivered every turn
  // (never the frozen prefix). Off unless personalization is enabled+unlocked.
  // Cross-session memory recall (ADR-0009 Phase A): a <recalled-memory> block of facts distilled in
  // EARLIER sessions, delivered ONCE per session in the user turn (a session-start recall, not standing
  // guidance) — never the frozen prefix (invariant #5/#6). Distinct from the P9.2 recall above.
  private memoryRecall: string | null = null;
  private memoryRecallDelivered = false;
  private preambleSession = ""; // the session of the Rust engine that preambleFor() spoke to last
  // P-OWN.1: the checkout ownership seams dev.ts wires. `onAuthoredPath` is told every path the master's
  // write/edit tool calls name (path only); `checkoutBriefing` yields the standing "who else writes
  // here" block for each prompt ("" when alone). `lastTask` is what the registry reports as this
  // session's task to the other writers (the user's last prompt, clipped).
  onAuthoredPath: ((path: string) => void) | null = null;
  private readonly pendingWrites = new PendingWrites();
  // -- docs/parity/lean-start.md: all of it null, and never looked at again, unless the engine's starter asked for it --
  /** Stops the chat's omp after an idle time. */
  private idle: IdleStop | null = null;
  /** The same for the omp of side completions. */
  private utilIdle: IdleStop | null = null;
  /** Why omp has to stay although no turn runs (a guest who may drive). */
  private neededElsewhere: () => string | null = () => null;
  /** The session the stopped omp held and what it had selected. start() opens it again before anyone gets the process. */
  private asleep: { id: string; mode: string; selected: Record<string, string> } | null = null;
  /** Counts restart(), so that a start it overtook does not hand out a process with the old settings. */
  private restarts = 0;
  /** How often the agent was restarted: a process of the Rust engine beside this one starts again then. */
  get restartCount(): number { return this.restarts; }
  /** Set while a prompt waits for omp; Stop marks it, and then it is not sent. */
  private unsent: { stopped: boolean } | null = null;
  private catalogFile: string | null = null;
  /** restart() was asked for because something changed: only a new omp knows the lists. */
  private catalogStale = false;
  /** When omp gave the lists; null once it has given them in this run and nothing changed since. */
  private listsAt: number | null = 0;
  /** Where omp is told to say what it has open, and the name of the omp that runs now. */
  private openWorkUrl: (() => string) | null = null;
  private openWorkSpawn = "";
  private openWorkMs = OPEN_WORK_REPORT_MS;
  /** When each session of the running omp spoke last, and when it last named something open and what. */
  private readonly openWork = new Map<string, { at: number; openAt: number; open: string }>();
  private openWorkHeard: (() => void) | null = null;
  /** The process and session the last prompt went to: a later prompt in the same session on another process tells the
   *  agent that what the old one held is gone. */
  private promptedIn: { acp: ACPClient | null; session: string } | null = null;
  private restartWhy = "";
  /** The conversation could not be opened again; the next prompt's stream says so once. */
  private lostNote = "";
  /** What wake() could not set again in the session it opened. The next prompt in that session says so once. */
  private unset: { session: string; text: string } | null = null;
  /** restart() let go of a session that had a prompt, and nobody has chosen a session since. */
  private leftByRestart = false;

  /** Run omp only while it is needed. Called once, before the first request. */
  startLean(o: { idleMs: number; neededElsewhere: () => string | null; sessionFile: (id: string) => string | undefined; openWorkUrl: () => string }): void {
    this.neededElsewhere = o.neededElsewhere;
    this.openWorkUrl = o.openWorkUrl;
    this.openWorkMs = Math.max(50, Math.min(OPEN_WORK_REPORT_MS, Math.floor(o.idleMs / 2))); // a short idle time is asked about as quickly
    this.idle = new IdleStop({
      idleMs: o.idleMs,
      runs: () => !!this.acp && !this.acp.isDead,
      busy: () => this.whyAwake(),
      look: async () => (await ompWork(this.acp!, (this.sessionId && o.sessionFile(this.sessionId)) || null, o.idleMs)) ?? (await this.ompSaysOpen()),
      stays: (why) => console.log(`[lean] omp stays: ${why}`),
      stop: () => this.fallAsleep(),
    });
    this.utilIdle = new IdleStop({
      idleMs: o.idleMs,
      runs: () => !!this.utilAcp && !this.utilAcp.isDead,
      busy: () => this.utilPending > 0 || this.spareWarming || this.utilAcp?.isWaiting ? "a side completion runs" : null,
      stop: () => { const old = this.utilAcp; this.utilAcp = null; this.spare = null; void old?.stop(); },
    });
    void ompBinAsync().catch(() => {}); // which omp to run is found out once, and not when somebody waits
    const root = engineDataRoot();
    this.catalogFile = root && join(root, "omp-catalog.json");
    const known = readCatalog(this.catalogFile, currentWorkspace(), APP_VERSION);
    if (!known) return;
    this.configOptions = known.configOptions;
    this.listsAt = known.at;
    if (known.here) { this.availableModes = known.modes; this.commands = known.commands; }
    else this.catalogStale = true;
  }

  /** omp is about to be used: have it ready, with the session open. */
  async needed(): Promise<void> { if (this.idle) await this.ensureSession(); }

  /** omp's mode for the next new session: it stands in for one that had it. */
  private modeNext = "";
  private async applyModeNext(): Promise<void> {
    const mode = this.modeNext, sessionId = this.sessionId;
    this.modeNext = "";
    if (!mode || mode === this.currentModeId) return;
    try {
      await this.acp!.request("session/set_mode", { sessionId, modeId: mode }, { timeoutMs: SESSION_MS });
      this.currentModeId = mode;
    } catch (e) {
      this.permissionMode = "ask"; // never wider than it was
      this.tellNext(`The mode ${mode} could not be set again (${errText(e)}). The agent asks before each tool: choose the mode again.`);
    }
  }

  /** Shows `text` with the next turn, once. */
  tellNext(text: string): void { this.lostNote ||= text; }

  /** Not to be stopped yet; one that sleeps is left asleep. */
  keepAwake(): void { this.idle?.used(); }

  /** open_work_extension.ts in the omp that runs now says what `session` has open. Never a sign of use. */
  noteOpenWork(r: { spawn: string; session: string; open: string[] }): boolean {
    if (!this.idle || !r.spawn || r.spawn !== this.openWorkSpawn || !r.session) return false;
    if (r.open.length > OPEN_WORK_OPEN_MAX) return false;
    const now = performance.now();
    const was = this.openWork.get(r.session);
    if (!was) {
      // A session is taken up only while it is the chat's, and only so many of them; one that has been silent for
      // longer than any question looks back makes room.
      if (r.session !== this.sessionId) return false;
      if (this.openWork.size >= OPEN_WORK_SESSIONS_MAX) for (const [id, said] of this.openWork) if (said.at < now - 6 * this.openWorkMs) this.openWork.delete(id);
      if (this.openWork.size >= OPEN_WORK_SESSIONS_MAX) return false;
    }
    const named = r.open.length > 0;
    this.openWork.set(r.session, { at: now, openAt: named ? now : was?.openAt ?? -Infinity, open: named ? r.open[0]! : was?.open ?? "" });
    if (r.session === this.sessionId) this.openWorkHeard?.();
    return true;
  }

  /** omp's own word. Null only if the chat's session said after this question that it has nothing open, and no session
   *  of this omp named something open in that time: a later empty answer does not take that back. No answer, an older
   *  omp, an error: omp stays. */
  private async ompSaysOpen(): Promise<string | null> {
    const asked = performance.now();
    const id = this.sessionId;
    const wait = 3 * this.openWorkMs;
    const { promise, resolve } = Promise.withResolvers<void>();
    const timer = setTimeout(resolve, wait);
    this.openWorkHeard = resolve;
    await promise;
    clearTimeout(timer);
    this.openWorkHeard = null;
    const mine = id && id === this.sessionId ? this.openWork.get(id) : undefined;
    if (!mine || mine.at < asked) return "omp did not say that nothing is open";
    for (const said of this.openWork.values()) if (said.openAt >= asked - wait) return said.open;
    return null;
  }

  /** Whether the open session had a prompt in this run, so that omp wrote it down. */
  hadPrompt(): boolean { return !!this.sessionId && this.promptedIn?.session === this.sessionId; }

  /** The line for the agent, when the process that got the last prompt of this session is not the one that runs. */
  private restartedLine(): string {
    const was = this.promptedIn;
    return was && was.session === this.sessionId && was.acp !== this.acp ? restartLine(this.restartWhy) : "";
  }

  /** What speaks against stopping omp now, or null. */
  private whyAwake(): string | null {
    if (this.switchBlocker() || this.listener) return "a turn runs";
    if (this.permPending.size > 0 || this.pendingPerms > 0) return "a question is open";
    if (this.openCalls.size > 0) return "a tool runs";
    if (this.compaction.active) return "omp shortens its context";
    if (this.sessioning || this.acp?.isWaiting) return "omp works on a request";
    if (this.healthBusy || this.folderHold) return "a recovery or a folder change runs";
    if (this.utilPending > 0) return "a side completion runs";
    return this.neededElsewhere();
  }

  private fallAsleep(): void {
    const old = this.acp!;
    if (this.sessionId) this.asleep = { id: this.sessionId, mode: this.currentModeId, selected: selected(this.configOptions) };
    this.acp = null;
    this.starting = null;
    this.retired = old; // start() waits for its end
    this.restartWhy = "after an idle time";
    console.log("[lean] omp was idle and is stopped until it is needed");
    const { asleep } = this;
    void old.stop().then(() => { if (old.endedBefore && asleep && this.asleep === asleep && this.retired === old) this.wasDead(old); });
  }

  /** The omp that was put to rest had died just then: the chat stands as after any other death. */
  private wasDead(old: ACPClient): void {
    console.error("[lean] omp had died before it was stopped");
    const { starting } = this;
    this.asleep = this.retired = null;
    this.restartWhy = "";
    this.acp = old;
    if (!starting) return; // the next start finds it
    this.dropDeadMaster();
    this.starting = starting;
  }

  /** Open the session of the stopped omp in the new one, `acp`, with the same mode, model and thinking. If that fails
   *  nothing is handed out and the next start tries again; only a session omp no longer has is given up. */
  private async wake(acp: ACPClient): Promise<void> {
    const was = this.asleep!;
    const at = Date.now();
    this.replaying = true;
    try {
      const s = await acp.request<SessionReply | null>("session/resume", { sessionId: was.id, cwd: currentWorkspace(), mcpServers: mcpServersForAcp() }, { timeoutMs: RESUME_MS });
      if (Array.isArray(s?.configOptions)) this.configOptions = s.configOptions;
      if (s?.modes) this.availableModes = s.modes.availableModes ?? [];
      this.currentModeId = String(s?.modes?.currentModeId ?? "default");
      if (was.mode !== this.currentModeId) {
        await acp.request("session/set_mode", { sessionId: was.id, modeId: was.mode }, { timeoutMs: SESSION_MS });
        this.currentModeId = was.mode;
      }
      let unset = "";
      for (const [configId, what] of [["model", "model"], ["thinking", "thinking level"]] as const) {
        const value = was.selected[configId];
        if (!value || selected(this.configOptions)[configId] === value) continue;
        // A model the new process refuses (another account may not have it) does not keep the chat shut.
        try {
          const r = await acp.request<SessionReply | null>("session/set_config_option", { sessionId: was.id, configId, value }, { timeoutMs: SESSION_MS });
          if (Array.isArray(r?.configOptions)) this.configOptions = r.configOptions;
        } catch (e) {
          console.warn(`[lean] ${configId} not set again: ${errText(e)}`);
          const now = selected(this.configOptions)[configId];
          unset ||= `The ${what} ${value} could not be set again.${now ? ` This chat goes on with ${now}.` : ""}`;
        }
      }
      if (this.asleep === was) {
        this.asleep = null;
        if (unset) this.unset = { session: was.id, text: unset };
        this.syncModelEnv();
      }
    } catch (e) {
      if (!/session not found/i.test(errText(e))) {
        this.retired = acp;
        void acp.stop();
        throw new Error(`The chat session could not be opened again: ${errText(e)}`);
      }
      if (this.asleep !== was) return;
      this.asleep = null;
      this.sessionId = null;
      this.modeNext = this.currentModeId = was.mode;
      this.memoryRecallDelivered = false;
      this.lostNote = "The earlier conversation could not be opened again after an idle time. This message starts a new chat session; the agent does not know what was said before.";
      this.recordRecovery("session-unrecoverable", "not-recovered",
        "LUCID tried to reopen the chat session after an idle time and the agent no longer has it. The next message starts a new chat session.",
        [{ at, what: "The agent process was started again after an idle time." }, { at: Date.now(), what: `The agent could not open the session (${errText(e)}).` }]);
    } finally {
      this.replaying = false;
    }
  }

  /** Write down the lists for the next run of the engine. */
  private keepCatalog(): void {
    if (this.catalogStale) return;
    writeCatalog(this.catalogFile, currentWorkspace(), APP_VERSION, { configOptions: this.shownOptions(), modes: this.availableModes, commands: this.commands });
  }

  /** The Rust engine runs the chat: the models to choose from are those of its agent, and not what this engine's own
   *  omp said last, which may never have run. */
  async listsThere(): Promise<void> {
    const options = await this.elsewhere?.options().catch((e: unknown) => { console.error(`[chat] the models of the chat are not known: ${e instanceof Error ? e.message : String(e)}`); return []; });
    if (!options?.length) return;
    this.configOptions = options;
    this.catalogStale = false;
  }

  /** Whether the lists omp gave last can be shown without asking it. */
  private catalogKnown(): boolean { return !!this.idle && !this.catalogStale && this.configOptions.length > 0; }
  private readonly aiLoc = new AiLocCaptureTracker();
  checkoutBriefing: (() => Promise<string>) | null = null;
  /** ADR-0414: drains the operator notes still waiting for "master" into a block that opens the next
   *  prompt ("" when none). dev.ts wires interject_store.carryPendingNotes. */
  carriedNotes: (() => string) | null = null;
  private lastTask = "";
  /** P-OWN.1: what this session is working on, for the other writers' briefing. */
  currentTask(): string { return this.elsewhere ? this.elsewhere.state.task : this.lastTask; }
  // P-IDE.2 (ADR-0029): an active BUNDLED skill's trusted guidance. STANDING guidance: re-delivered
  // every turn (never the frozen prefix, never --append-system-prompt) so the skill keeps guiding the
  // agent until cleared (issue #54). Already wrapped (`<active-skill name="…">…</active-skill>`).
  private skill: string | null = null;
  private skillName = "";
  configOptions: any[] = [];
  commands: any[] = [];
  // P-ACP.2 (ADR-0027): ACP session modes (omp exposes [default, plan]). Plan is a read-only
  // planner; default ("Agent") is autonomous. Switched via session/set_mode; omp echoes the
  // active mode back with a current_mode_update notification (and may change it itself, e.g.
  // Plan auto-exiting once a plan is drafted), so we track that to keep the UI in sync.
  availableModes: any[] = [];
  currentModeId = "default";
  // P-ACP.3 (ADR-0027): "Ask" is a CLIENT mode (omp has no native ask) — omp mode stays `default`
  // (so it can edit) but every tool-permission request is forwarded to the UI for an explicit
  // decision instead of being auto-approved. The composer's 3-way Plan/Ask/Agent is derived from
  // (currentModeId, permissionMode). Fail-closed: no decision (timeout / disconnect) ⇒ deny.
  permissionMode: "auto" | "ask" = "auto";
  /** P-AUTO.FULL2 (ADR-0865): Agent asks about nothing. Only where Agent runs: Ask and Plan are never full auto. A
   *  scheduled goal goes by its own switch instead: a timer starts it, from a file in the workspace, so the choice made
   *  in the chat is not for it. */
  private fullAutoOn = false;
  private scheduleFullAuto = false;
  /** The words of this turn came over the edit link of a shared session, and the user turned full auto off for those
   *  (Share, `guestFullAuto`): the turn asks as Agent does. */
  private guestSpeaks = false;
  get fullAuto(): boolean {
    const chosen = this.elsewhere ? this.elsewhere.state.fullAuto : this.fullAutoOn;
    return (this.autoOwnsMain ? this.scheduleFullAuto : chosen) && !this.guestSpeaks && this.permissionMode === "auto" && this.currentModeId !== "plan";
  }
  /** Words from an edit link reach the agent now, or with the next turn when none runs. Holds until the turn ends, or the goal. */
  guestSpoke(): void {
    // What a person allowed of a debugger for the turn does not carry to words a guest adds to it.
    this.endDebuggerAllowance();
    if (loadSettings().guestFullAuto !== false) return;
    // A goal that started in full auto goes on by the dial's defaults (ADR-0866), under the organization's ceiling.
    if (this.fullAuto && this.goalActive && this.loopDial) this.loopDial = this.dialFrom({});
    this.guestSpeaks = true;
  }
  private dialFrom(set: LoopDial): LoopDial {
    const max = managedPolicyNow().config?.security?.loop?.maxAutoTier;
    return Object.fromEntries(DIAL_TYPES.map((row) => [row, clampDialRow(set[row] ?? DIAL_DEFAULT[row], max)]));
  }
  /** The round of a goal that the Rust chat runs now, by its request id. */
  private goalRound: string | null = null;
  /** Names the running goal, so that the Rust chat counts its calls over all rounds. */
  private goalId = "";
  /** What the turn of a running goal goes by while the Rust engine has the chat, or null. */
  goalThere(requestId: unknown): GoalThere | null {
    if (!this.goalActive || !this.loopDial) return null;
    return { id: this.goalId, own: requestId !== undefined && requestId === this.goalRound, unattended: this.unattended, fullAuto: this.fullAuto, dial: this.loopDial, guestDial: loadSettings().guestFullAuto === false && this.fullAuto ? this.dialFrom({}) : this.loopDial };
  }
  /** The Rust chat kept a goal's call from running. */
  goalBlocked({ why, ...event }: GoalBlock): void {
    if (this.goalActive) this.loopBlocks.push({ iter: this.loopIter, tool: event.tool.slice(0, 40), tier: event.tier, reason: why });
    if (why !== "call-budget") emitSecurityEvent({ category: "loop", type: "loop_block", decision: "block", ...event });
  }

  /** dev.ts: the choice of the last run. */
  restoreFullAuto(on: boolean): void { this.fullAutoOn = on; }
  // CREATOR-0: true only after setUiMode("creator") in a Creator build. It selects the Creator workspace
  // + its standing prompt block; it never touches permissionMode (see uiModePosture).
  private creatorModeActive = false;
  // P-GOAL.2 (ADR-0046): a /goal loop is running, and a request to stop it after the current iteration.
  private goalActive = false;
  private goalCancelled = false;
  /** #460 case 1: resolves when runGoal has FULLY unwound (goalActive false, report written, `done`
   *  emitted), so a forced session switch can wait for the loop instead of racing it. Null when idle. */
  private goalSettled: Promise<void> | null = null;
  // P-GOAL.5 (ADR-0047): in-process automation scheduler. A timer ticks while the app is open and runs
  // the first DUE automation through runGoal. `autoRunning` guards against a tick overlapping itself.
  private autoTimer: ReturnType<typeof setInterval> | null = null;
  private autoRunning = false;
  // #460 case 2: true only while the RUNNING automation drives Main's ACP session (every kind except
  // "agent", which runs through startAgentRun's own child pipeline). Only that kind may block a switch.
  private autoOwnsMain = false;
  private static readonly AUTO_TICK_MS = 30_000;
  private askActive = false;            // true only during a chat turn (never the util `complete()`)
  // P-EXEC.1 (ADR-0066): the in-memory allow-turn scope — risky programs the user OK'd for the rest of
  // THIS interactive turn only (allowForTurn: a program, one command or every command, each in its folder).
  // NEVER persisted; cleared at every turn boundary.
  private execTurn = new Set<string>();
  /** P-GATE.2 (ADR-0853): LUCID's own extensions that did not load, until the window was told at the next turn. */
  private readonly extensionsLeftOut = new Set<string>();
  private endDebuggerAllowance(): void { debuggerEnds(this.execTurn); }
  // P-GOAL.13 (ADR-0067): the active unattended-loop dial (per-command-type Speed↔Risk ceiling) + the
  // blocks it caused. Set while a /goal loop runs; null otherwise. `loopIter` tags each block.
  private loopDial: LoopDial | null = null;
  private loopBlocks: LoopBlock[] = [];
  private loopIter = 0;
  // P-NETWL.3 (ADR-0106): per-loop count of auto-allowed calls to each whitelisted host, so a whitelist
  // entry's `callBudget` caps how many times it auto-allows PER LOOP. Reset at each /goal loop start.
  private loopHostCalls = new Map<string, number>();
  private permSeq = 0;
  private permPending = new Map<string, (optionId: string | null) => void>();
  /** The answers each of those was shown with. */
  private permOffered = new Map<string, ReadonlySet<string>>();
  private pendingPerms = 0;             // while > 0 the turn's slow-notice clock is paused
  // P-STALL.2 (ADR-0263): the OPEN tool calls of the current turn (spawned subagent tasks included),
  // keyed by toolCallId - snapshot rides on every { type:"slow" } notice so the user can SEE what a
  // long-quiet turn is still waiting on. Cleared at turn boundaries + restart.
  private openCalls = new Map<string, PendingCall>();
  /** The current turn's assistant text across its tool steps; reset at each turn start. */
  private stepText = new StepTextJoiner();
  /** How long a question waits before it is a no: 5 min, and no time at all in a goal the timer started (ADR-0865):
   *  nobody sees its card, so waiting would only hold the run up. */
  private get permMs(): number { return this.unattended ? 0 : 300_000; }
  private unattended = false;
  // -- P-PROGRESS.1: progress and the estimate; P-WAIT.1: the file-scoped write claims ---------------------
  /** Turn and tool lengths behind the estimate. dev.ts hands in the instance shared with the fleet lanes
   *  (seeded from the latency ledger); a backend built without one keeps its own. */
  durations = new DurationHistory();
  /** Write claims shared with the fleet lanes: a write waits only on a file another worker's running turn
   *  is editing. The master's claims drop when its turn ends. */
  readonly writeClaims = new WriteClaims();
  /** Tool calls settled in the current turn. */
  private stepsDone = 0;
  /** Per-turn: the real tool name behind a toolCallId, once the tool_meta extension reported it. */
  private toolNames = new Map<string, string>();
  /** The live turn's progress emitter (set for the turn's life), so a settled call can push a fresh view. */
  private progressTick: (() => void) | null = null;

  /** P-WAIT.1: one of this turn's writes waits for another worker's file (null: the wait ended). Told
   *  to the window directly, never through the sink, so a wait never counts as activity. A bounded wait
   *  (under omp's 30 s hook limit), far below the health watch's quiet threshold, so it needs no flag. */
  noteWriteWait(w: WaitView | null): void {
    if (!w) return;
    if (!this.listener && this.outside.push({ type: "waiting", wait: w })) return;
    try { this.recoveryTurn?.emit({ type: "waiting", wait: w }); } catch { /* stream gone */ }
  }

  /** P-PROGRESS.1: where the master turn stands right now: elapsed, last sign of life, steps, the liveness
   *  verdict and the history-based estimate. Read-only; also served on GET /api/session-health. */
  progressView(now = Date.now()): ProgressView {
    return progressView({
      busy: this.listener !== null, dead: this.acp?.isDead ?? false,
      startedAt: this.turnStartedAtMs, lastActivityAt: this.healthActivityAt, compacting: this.compaction.active,
      stepsDone: this.stepsDone, stepsOpen: pendingSnapshot(this.openCalls, now), lastHealth: this.lastHealth,
      model: this.activeModel(), scope: this.sessionId ?? "", history: this.durations, now, // P-PROGRESS.4: the session keys its own history
      toolNameOf: (label) => { for (const [id, c] of this.openCalls) if (c.label === label) return this.toolNames.get(id); return undefined; },
      pulse: this.openCalls.size ? this.pulse.evidence : null,
    });
  }

  // -- P-LIVENESS.1 (ADR-0418): evidence for an open call, never an action ----------------------------
  /** The master turn's open-call watch, fed by dev.ts's process sampler. */
  private pulse = new PulseTracker();

  /** Should the sampler look at the master now? Yes while a turn has an open call and nothing has streamed
   *  for QUIET_MS. Otherwise the watch is forgotten: a streaming or idle turn needs no evidence, and the
   *  next quiet stretch starts a fresh one. Returns what the sampler needs for the subagent read. */
  pulseTarget(now = Date.now()): { sessionId: string | null; since: number } | null {
    const want = this.listener !== null && this.openCalls.size > 0 && this.acp?.pid != null && now - this.healthActivityAt >= QUIET_MS;
    if (!want) { this.pulse.reset(); return null; }
    return { sessionId: this.sessionId, since: this.turnStartedAtMs ?? now };
  }

  /** Fold one process-table look (null = the look failed) into the master's watch. */
  observePulse(rows: ProcRow[] | null, at: number, subagent: SubagentSignal): void {
    const pid = this.acp?.pid;
    const oldest = oldestCallStart(this.openCalls);
    if (pid == null || oldest === null) { this.pulse.reset(); return; }
    this.pulse.observe({ at, work: rows ? workerProcesses(rows, pid, process.platform) : null, callStartedAt: oldest, subagent });
    this.progressTick?.();
  }

  /** The user's "Stop command": end only the processes the oldest open call started, then tell the agent
   *  why its call failed. The turn keeps running; this never cancels it. */
  async stopOpenCall(): Promise<{ ok: boolean; stopped: string[]; reason: string }> {
    const pid = this.acp?.pid;
    const oldest = oldestCallStart(this.openCalls);
    if (!this.listener || pid == null || oldest === null) return { ok: false, stopped: [], reason: "No tool call is running in the chat." };
    const label = pendingSnapshot(this.openCalls, Date.now())[0]?.label ?? "the running call";
    const ev = this.pulse.evidence;
    const flatMs = ev ? pulseVerdict(ev, this.healthActivityAt, Date.now() - oldest).flatMs : 0;
    const r = await stopCallProcesses(pid, oldest);
    if (!r.stopped.length) return { ok: false, stopped: [], reason: r.failed.length ? `Could not stop ${r.failed.join(", ")}.` : "The running call has no process of its own to stop. Use Stop to end the turn." };
    try { addInterject("master", stoppedCallNote(label, flatMs)); } catch { /* the kill already ended the call */ }
    this.pulse.reset();
    return { ok: true, stopped: r.stopped, reason: `Stopped ${r.stopped.join(", ")}. The agent is told why and continues.${r.failed.length ? ` Could not stop ${r.failed.join(", ")}.` : ""}` };
  }

  /** Set/clear the active persona. Pass the ALREADY-scanned, delimiter-wrapped text. */
  setPersona(wrapped: string | null): void { this.persona = wrapped; }

  /** Set/clear the cross-session recall block. Pass the ALREADY-escaped, delimiter-wrapped
   *  text from buildRecall(); re-delivered in the first user turn of each session. */
  setRecall(wrapped: string | null): void { this.memoryRecall = wrapped; this.memoryRecallDelivered = false; }

  /** P-IDE.2: set/clear the active bundled skill. `wrapped` is the trusted `<active-skill …>` block
   *  (or null to clear). Re-delivered on the next turn so a skill change takes effect immediately. */
  setSkill(wrapped: string | null, name = ""): void { this.skill = wrapped; this.skillName = wrapped ? name : ""; }
  activeSkillName(): string { return this.skillName; }

  // P-RESUME.1 (ADR-0171): every event funnels through here, so this is the ONE tee that records
  // thinking/tool/failure steps into the per-session sidecar (survives session switches). Cheap for
  // hot token chunks (noteStepEvent returns immediately on any other type) and never throws.
  private emit(e: ChatEvent): void {
    if (this.replaying) return;
    if (e.type === "permission") {
      for (const id of this.permOffered.keys()) if (!this.permPending.has(id)) this.permOffered.delete(id);
      this.permOffered.set(e.id, new Set(e.options.map((o) => o.optionId)));
    }
    noteStepEvent(this.sessionId, e);
    this.listener?.(e);
  }

  /** The turn of the chat while the Rust engine runs it. */
  readonly outside = new OutsideTurn<ChatEvent>();
  /** The chat the Rust engine runs, set by dev.ts when it does. This class then has the goals and automations only, in a
   *  session of its own, and says of Main what that chat says. */
  elsewhere: OutsideChat | null = null;
  private get outsideRuns(): boolean { return !this.listener && this.outside.running !== null; }
  /** Show what the agent's tools and extensions told this engine, in the turn that runs, here or there. */
  private show(e: ChatEvent): void { if (this.listener) this.emit(e); else this.outside.push(e); }

  /** P-PREVIEW.11 (ADR-0308): open the Preview panel on `path`, driven by the `preview_open` tool's OWN
   *  HTTP call (dev.ts /api/preview/open) instead of pattern-matching omp's ACP call title.
   *
   *  WHY this exists: with intent tracing on (omp sdk.ts injects an `i` field into every tool schema),
   *  acp-event-mapper's buildToolTitle returns the model's INTENT prose as the title, shadowing the
   *  `"preview_open: <path>"` form the title match keyed on - and buildToolCallStartUpdate carries no
   *  tool-name field at all, so no title/kind inspection can identify a custom tool. The tool therefore
   *  reports itself, exactly like preview_screenshot / preview_inspect / preview_act already do.
   *
   *  Emits into the ACTIVE turn's event stream (the same one /api/chat is draining), which is where the
   *  renderer listens. The path is still re-gated by resolvePreview + readPreviewFile before anything
   *  renders, so this adds a trigger, never a trust bypass. Returns false when there is nothing to open. */
  openPreview(path: string): boolean {
    const p = normalizePreviewPath(path ?? "");
    if (!p) return false;
    this.show({ type: "preview-available", path: absWorkspacePath(p) });
    this.show({ type: "preview-activity", label: PREVIEW_ACTIVITY.open });
    return true;
  }

  /** P-PREVIEW.11b (ADR-0308): the panel's glow + "reviewing / testing" pill, reported BY KIND from the
   *  route the agent's tool actually hit (dev.ts), because the title it used to be inferred from is the
   *  model's intent prose once intent tracing is on. Visual only - never a gate - so it stays a
   *  fire-and-forget emit with no return value to check. */
  notePreviewActivity(kind: PreviewActivityKind): void {
    this.show({ type: "preview-activity", label: PREVIEW_ACTIVITY[kind] });
  }

  /** P-SECRET-INTAKE.1 (ADR-0476): show the secret dialog for a parked `request_secret` call (dev.ts
   *  /api/secret/request -> secret_intake.ts). Emits into the ACTIVE turn's stream like the approval cards;
   *  the view names what is asked and why, never a value. A renderer that missed it re-syncs from
   *  /api/secret/pending. */
  requestSecretDialog(request: SecretRequestView): void {
    this.show({ type: "secret-request", request });
  }

  /** P-EVAL.4 (ADR-0318): relay a self-reported tool name (and, on the result report, its pass/fail) into
   *  the ACTIVE turn's event stream. Called by dev.ts /api/tool/meta, which the tool_meta omp extension
   *  POSTs to.
   *
   *  WHY a relay and not a cache: omp's ACP tool_call update carries only a coarse `kind` ("other" for
   *  every custom and MCP tool) plus a title that intent tracing rewrites to model prose (ADR-0308), so
   *  the desktop cannot name a tool from the stream. The hook API inside omp can, so it tells us. Each
   *  call reports twice (start carries the name, result adds the outcome) and the RENDERER merges them
   *  per turn, keyed by toolCallId: that is the correct scope, because a per-turn map cannot leak a name
   *  from an earlier turn onto a reused id and cannot grow without bound. Holding a second copy here
   *  would buy nothing and would need its own eviction policy.
   *
   *  Returns false on an unusable report so the route can say so; the caller never acts on it, since a
   *  dropped label costs a coarser report and nothing else. */
  noteToolMeta(report: { id: string; name: string; ok?: boolean }): boolean {
    const id = (report.id ?? "").trim(), name = (report.name ?? "").trim();
    if (!id || !name) return false;
    this.toolNames.set(id, name); // P-PROGRESS.1: the settle report and the estimate key on the real name
    this.show({ type: "tool-meta", id, name, ...(report.ok === undefined ? {} : { ok: report.ok }) });
    return true;
  }

  /** P-HEALTH.3: stream_beat_extension says the model is still writing a tool call's arguments in
   *  `sessionId`. Credited only to THIS session's running turn (a lane's beat must never hide a master
   *  stall), through the same `arm` every ACP update uses, so the slow notice and the watchdog agree. */
  noteStreaming(sessionId: string): boolean {
    if (sessionId && !this.listener && sessionId === this.outside.running) return this.outside.push({ type: "beat" });
    if (!sessionId || sessionId !== this.sessionId || !this.streamArm) return false;
    this.streamArm();
    return true;
  }

  /** P-JEV.2 (ADR-0377): relay one traced judgment into the live chat stream. Only the MASTER child's
   *  reports belong to the chat turn this backend streams; a fleet lane's report (target = lane id) is
   *  dropped here rather than drawn under the wrong reply. Returns false when it was not delivered so the
   *  route can say so; nothing acts on it, a dropped trace costs one table row and nothing else. */
  noteJudgment(report: JudgmentReport): boolean {
    if (report.target !== "master" || (!this.listener && !this.outsideRuns)) return false;
    this.show({ type: "judgment", report });
    return true;
  }

  // P-ASKSAGE.1 (ADR-0059): a bounded ring of AskSage tool-loop diagnostics, parsed from the omp child's
  // `[ASKSAGE_DIAG]` stderr lines. Surfaced (developer-mode only) in the Logs panel so the non-streamed
  // AskSage tool loop — and the "empty-response → gives up early" anomaly — is observable from a UI test.
  private asksageDiag: Array<Record<string, unknown>> = [];
  /** Recent AskSage call diagnostics (most-recent last), capped. Empty unless developer mode is on. */
  asksageDiagnostics(): Array<Record<string, unknown>> { return this.asksageDiag.slice(-100); }

  // P-GATE-DIAG.1 (ADR-0066/0062): a bounded ring recording the interactive-check inputs + decision for
  // every exec/egress permission request. Surfaced (developer mode) in the Logs panel so the "I never got
  // a prompt — it was just denied" anomaly is observable: it shows WHY the gate auto-denied (askActive /
  // listener / goalActive / autoRunning) instead of prompting. Best-effort; never throws.
  private gateDiag: Array<Record<string, unknown>> = [];
  /** Recent exec/egress gate-decision diagnostics (most-recent last), capped. */
  gateDiagnostics(): Array<Record<string, unknown>> { return this.gateDiag.slice(-100); }
  private recordGateDiag(rec: Record<string, unknown>): void {
    try { this.gateDiag.push({ at: Date.now(), ...rec }); if (this.gateDiag.length > 200) this.gateDiag.shift(); } catch { /* never break the gate on a log */ }
  }

  /** The tools of the calls omp announced: its permission cards name them by the call's id only (ADR-0867). */
  private readonly announced = new AnnouncedTools();
  /** P-ASK.2 (ADR-0863): a tool approval, by LUCID's rules (`permit`) or, for a tool without one, by the mode. */
  private async answerTool(call: ToolApproval, permit: (params: unknown) => Promise<unknown>): Promise<unknown> {
    const reply = await (call.ruled ? permit(call.request) : this.permitByMode(call.request, call.request.options));
    this.recordGateDiag({ kind: "tool-approval", tool: call.tool, decision: isAllowed(reply) ? "allow" : "deny" });
    return call.answer(reply);
  }
  /** P-ASK.2 (ADR-0863): answer one of omp's forms. A tool approval goes through the same rules as
   *  `session/request_permission` (`permit`), a plan approval to the user. Any other form is declined: LUCID has
   *  no form dialog, and an answer nobody gave must not read as a yes. */
  private async answerElicitation(params: unknown, permit: (params: unknown) => Promise<unknown>): Promise<unknown> {
    const call = toolApproval(params);
    if (call) return this.answerTool(call, permit);
    const plan = planApproval(params);
    let answer: ElicitationAnswer = { action: "decline" };
    if (plan && this.askActive && this.listener) answer = plan.answer(await this.askUser(plan.request, plan.request.options));
    this.recordGateDiag({ kind: "elicitation", tool: plan ? "plan" : "", options: elicitationOptions(params).slice(0, 8), decision: answer.action });
    return answer;
  }

  /** A call no rule of LUCID's covers: Ask mode asks the user, Agent and Plan mode allow it. In Ask mode a turn
   *  whose window is gone has nobody to ask, so the call is refused. */
  private permitByMode(params: any, opts: any[]): Promise<any> {
    const tc = params?.toolCall ?? params?.tool_call ?? {};
    if (changesSettings(String(params?.tool ?? tc.toolName ?? tc.kind ?? ""), tc.rawInput, currentWorkspace())) return this.settingsAsk(() => this.askUser(params, opts, CHANGES_SETTINGS));
    const row = dialRow(String(params?.tool ?? tc.kind ?? ""), String(tc.title ?? ""), tc.rawInput) ?? dialRow(String(tc.kind ?? ""), String(tc.title ?? ""), tc.rawInput);
    if (row && this.dialStops(row, String(params?.tool ?? tc.kind ?? row))) return Promise.resolve({ outcome: { outcome: "cancelled" } });
    if (this.permissionMode === "ask" && this.askActive) {
      return this.listener ? this.askUser(params, opts) : Promise.resolve({ outcome: { outcome: "cancelled" } });
    }
    const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
    return Promise.resolve(a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } });
  }

  /** Why a change of the settings is refused without a question, or null when a person can be asked. */
  private settingsRefusal(): string | null {
    if (this.fullAuto) return `${CHANGES_SETTINGS}, which full auto does not allow. Ask the user to do it`;
    if (this.elsewhere) return null; // the Rust engine knows who is there
    return this.askActive && this.listener && !this.goalActive && !this.autoRunning ? null : `${CHANGES_SETTINGS}, and nobody is here to answer. Ask the user to do it`;
  }

  /** A change of LUCID's or omp's own settings is a person's decision in every mode. Full auto asks nothing, so it
   *  refuses, and so does a turn without a person. */
  private settingsAsk(ask: () => Promise<unknown>): Promise<unknown> {
    if (this.settingsRefusal() === null) return ask();
    emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "block", severity: "high", tool: "settings", reason: CHANGES_SETTINGS, sessionId: this.currentSessionId() ?? undefined });
    return Promise.resolve({ outcome: { outcome: "cancelled" } });
  }

  /** What the security gate asks before omp asks about a call of the main agent that may change the settings: omp's
   *  question takes no reason back, so a refusal that needs no question says it here. */
  precheckCall(tool: string, input: unknown): WebAnswer {
    const call = questionAbout(tool, input).toolCall;
    const reason = settingsCall(tool, classifyExecAsk(call, tool), input, currentWorkspace(), this.fullAuto) ? this.settingsRefusal() : null;
    return { allow: reason === null, reason: reason ?? "" };
  }

  /** P-GOAL.DIAL2 (ADR-0866): whether the running /goal's dial keeps `tool` from running; the report lists the block.
   *  False outside of a goal. A shell command is decided by its own tier, not here. */
  private dialStops(row: DialType, tool: string): boolean {
    if (!this.goalActive || !this.loopDial || row === "shell") return false;
    const tier = ROW_TIER[row];
    if (loopVerdict(this.loopDial[row], tier) === "auto") return false;
    this.loopBlocks.push({ iter: this.loopIter, tool: tool.slice(0, 40), tier, reason: "risk-dial" });
    emitSecurityEvent({ category: "loop", type: "loop_block", decision: "block", severity: tier === "T3" ? "high" : "medium", tool: tool.slice(0, 40), tier, reason: `the /goal dial for ${row} is at ${this.loopDial[row] ?? "T0"}`, sessionId: this.currentSessionId() ?? undefined });
    return true;
  }

  // Turn-lifecycle diagnostics (developer mode). Prints to the dev-server console so a hung long
  // multi-tool turn reveals WHERE it stalls: did prompt() resolve (server finished, browser orphaned) or
  // never resolve (omp wedge)? did complete() clobber the chat listener? did the browser stream break?
  private turnDiag(msg: string): void {
    if (!loadSettings().developerMode) return;
    try { console.error(`[TURN_DIAG] ${msg}`); } catch { /* never break a turn on a log */ }
  }

  // P-SANDBOX.1 (ADR-0157): non-null means managed policy requires runtime isolation this machine
  // cannot provide - every exec permission is DENIED (fail-closed) at the request_permission seam.
  private sandboxExecBlock: string | null = null;

  /** ADR-0157: resolve the runtime-sandbox spawn plan for the omp argv. bwrap wrap on Linux; the
   *  DISCLOSED passthrough elsewhere; managed require-isolation without a backend = spawn with exec
   *  DENIED (chat/read tools stay useful - the ADR's "block exec rather than disclose").
   *
   *  P-SANDBOX.2 (ADR-0166): on an ISOLATING backend, egress is routed through the mediated proxy — its
   *  HTTP(S)_PROXY env rides back in `env` (applied to the child only, never process.env). If the proxy
   *  can't start, `wrap` falls back to network-off (fail-closed). Async because starting the proxy is. */
  // P-BROWSER.4 (ADR-0415): `contained` = the command is the AppContainer helper. That spawn stays console-less
  // (CREATE_NO_WINDOW, the helper's own rule when it has no console); only a passthrough omp shares the
  // engine's hidden console. Whether a contained omp can attach to a console it inherits is not proven.
  // P-SANDBOX.21 (ADR-0826): `childEnv` is what the engine adds to the child's environment; an MXC container
  // gets the part of it (and of the engine's own) that carriedAgentEnv picks, since it inherits nothing.
  private async resolveSandboxPlan(argv: string[], childEnv: Record<string, string>): Promise<SpawnPlan> {
    const at = new Date().toISOString(); // P-SANDBOX.5 (ADR-0169): surface the posture in the Security panel
    const { profileCaps, offSwitch, mxc, res } = resolveAgentSandbox();
    if (offSwitch) console.error("[sandbox] the Windows sandbox is turned OFF in the Security panel - this session runs as the disclosed passthrough (ADR-0390).");
    if (res.ok && res.fallback?.[0]) logSandboxFallbackOnce(res.fallback[0]);
    if (!res.ok) {
      this.sandboxExecBlock = res.reason;
      setSandboxState({ backend: null, isolated: false, disclosed: false, platform: process.platform, execBlocked: res.reason, proxied: false, at });
      console.error(`[sandbox] FAIL-CLOSED: ${res.reason} - exec is BLOCKED for this session (ADR-0157).`);
      return { cmd: argv[0]!, args: argv.slice(1), env: {}, contained: false };
    }
    const proxy = res.backend.isolates && profileCaps.canNetwork ? await agentEgressProxy() : undefined;
    let ctx: SandboxCtx & { userFolders?: string[] };
    try {
      ctx = agentSandboxCtx(res, ompEntryOf(argv), currentWorkspace(), proxy, { repoRoot: resolvedRepo().root, bunBin: process.env.LUCID_BUN_BIN, env: { ...process.env, ...childEnv } });
    } catch (e) {
      // ADR-0827: the panel shows why the agent cannot start (the data root refusal), not the previous posture.
      this.sandboxExecBlock = (e as Error).message;
      setSandboxState({ backend: null, isolated: false, disclosed: false, platform: process.platform, execBlocked: this.sandboxExecBlock, proxied: false, at });
      throw new Error(`The agent was not started: ${this.sandboxExecBlock}`);
    }
    const d: SandboxDecision = wrapForProfile({ argv, caps: profileCaps, ctx, resolution: res });
    if (d.action === "refuse") {
      this.sandboxExecBlock = d.reason;
      setSandboxState({ backend: null, isolated: false, disclosed: false, platform: process.platform, execBlocked: d.reason, proxied: false, at });
      console.error(`[sandbox] FAIL-CLOSED: ${d.reason} - exec is BLOCKED for this session (ADR-0157).`);
      throw new Error(`The agent was not started: ${d.reason}`);
    }
    // P-SANDBOX.10 (ADR-0387): presence and a stdio round trip are not "chat works". Before committing
    // to the AppContainer, prove the REAL runtime boots through the SAME wrap. A failure keeps chat up on
    // the disclosed passthrough (or blocks exec under managed require-isolation), with the reason logged. P-SANDBOX.21
    // (ADR-0826 amendment 3): fleet lanes follow the posture recorded here (containLaneSpawn, lanePosture).
    if (res.backend.name === "appcontainer" || res.backend.name === "mxc") {
      const verdict = await containedRuntimeVerdict(res.backend, d.plan, argv.slice(0, ompHeadLength(argv)), profileCaps, ctx);
      if (!verdict.ok) {
        releaseMxcRequest(mxcRequestFileOf(d.plan.args)); // ADR-0826 amendment 2: this plan is not spawned
        if (ctx.userFolders?.length) {
          // ADR-0827: the panel shows the refusal and the way out, not the previous session's posture.
          const refused = folderGrantRefusal(ctx.userFolders, verdict.reason, process.platform, at);
          this.sandboxExecBlock = refused.execBlocked;
          setSandboxState(refused);
          throw new Error(`The agent was not started: ${refused.execBlocked}`);
        }
        const requireIso = managedRequireIsolation(managedPolicyNow().config);
        console.error(`[sandbox] the AppContainer is available but ${verdict.reason} - ${requireIso ? "exec is BLOCKED (managed policy requires isolation)" : "this session runs as the disclosed passthrough"} (ADR-0387).`);
        this.sandboxExecBlock = requireIso ? `managed policy requires runtime isolation, but ${verdict.reason}` : null;
        const runtimeFallback: SandboxFallback = { kind: "runtime-probe", detail: `the agent could not start inside the ${res.backend.name === "mxc" ? "MXC container" : "AppContainer"}: ${verdict.reason}` };
        if (!requireIso) logSandboxFallbackOnce(runtimeFallback);
        setSandboxState({ backend: requireIso ? null : "noop", isolated: false, disclosed: !requireIso, platform: process.platform, execBlocked: this.sandboxExecBlock, proxied: false, at, ...(requireIso ? {} : { fallback: [runtimeFallback] }) });
        if (!requireIso) console.error(sandboxDisclosure());
        return { cmd: argv[0]!, args: argv.slice(1), env: {}, contained: false };
      }
    }
    this.sandboxExecBlock = null;
    setSandboxState({ backend: res.backend.name, ...(mxc && res.backend.name === "mxc" ? { tier: mxc.tier } : {}), isolated: d.isolated, disclosed: d.disclosed, platform: process.platform, execBlocked: null, proxied: !!proxy, at, ...(res.fallback ? { fallback: res.fallback } : {}) });
    if (d.disclosed) console.error(sandboxDisclosure());
    return { cmd: d.plan.cmd, args: d.plan.args, env: d.plan.env, contained: res.backend.name === "appcontainer" || res.backend.name === "mxc" };
  }

  private async start(): Promise<void> {
    // P-RECOVER.1 (ADR-0385): a dead connection is ABSENT. Returning early on it (the old `if (this.acp)`)
    // handed every caller a corpse that rejects each request with "agent process exited" until the 30s
    // watchdog noticed, and after the watchdog's budget it never did. The util connection already had
    // this rule (startUtil); the master now shares it, and resumes the session the dead child held.
    if (this.acp?.isDead) this.dropDeadMaster();
    this.idle?.used();
    if (this.acp) return;
    if (!this.starting) {
      const restarts = this.restarts;
      this.starting = (async () => {
        // P-RECOVER.1 (ADR-0385): never spawn beside the child restart() retired. Its whole process tree must
        // be confirmed ended first (ACPClient.stop), or the old agent and its tools could still be working in
        // the workspace while the replacement resumes the same turn. If it cannot be confirmed, every start
        // refuses; each attempt asks the old client again, which retries while its root is still running.
        while (this.folderHold) await this.folderHold; // P-AGENT.FOLDER1: start in the folder the move leaves behind
        await savedKeysReady(); // the agent gets the saved keys at its start
        while (this.retired) {
          const old = this.retired;
          if (!(await old.stop())) throw new Error(AGENT_NOT_STOPPED);
          if (this.retired === old) this.retired = null;
        }
        // P-TASK.2 (ADR-0028): append the byte-stable proactive-delegation policy to omp's system
        // prompt. omp owns the system prompt on the ACP path, so --append-system-prompt is how our
        // cached, stable layer-3 policy reaches the chat model (no volatile bytes → cache stays hot).
        // The settings overlays (P-JEV.1 judgment pin and the rest) come from ompConfigs() below.
        // P-LOC.1 (ADR-0031): thread the AI-LOC attribution context to the gate via env. The spawned
        // omp child inherits process.env, so the in-process gate tags each AI-authored edit with the
        // authoring model + the attribution identity + the edited workspace. Set BEFORE spawn (env is
        // copied at exec; the child can't see later changes).
        this.applyAttributionEnv();
        // P-ASKSAGE.1 (ADR-0059): enable AskSage tool-loop diagnostics in the omp child when developer
        // mode is on (the child inherits process.env at spawn). Off otherwise — zero overhead in normal use.
        if (loadSettings().developerMode) process.env.LUCID_ASKSAGE_DEBUG = "1"; else delete process.env.LUCID_ASKSAGE_DEBUG;
        // ADR-0033: also append the build / anti-over-refusal policy so the chat model doesn't decline
        // a buildable task (e.g. "make a game/graphics/music in one HTML file") by mis-reading its scope.
        const appendedPolicy = MASTER_APPENDED_POLICY; // P-TUI.1: one constant, shared with an engine-attached `lucid tui`
        const chat = chatSession({ codeGraph: loadSettings().codeGraphAgent === true });
        // P-SANDBOX.1 (ADR-0157): the runtime execution boundary, decided at THE spawn. On Linux with
        // bwrap the whole omp process tree (bash/eval/python/pip children included) is namespaced; on
        // platforms without a backend this is the DISCLOSED passthrough - unless managed policy
        // requires isolation, in which case exec fail-closes (this.sandboxExecBlock) rather than runs
        // unisolated: the spawn still happens (chat/read tools stay useful) but every exec permission
        // is denied at the session/request_permission seam below.
        // P-GATE.2 (ADR-0853): a protecting extension that is not on disk stops the spawn (sessionArgs throws). start()
        // rejects, so the user sees the refusal in chat and `this.starting` is cleared for a retry after a repair.
        // P-BOOTPERF.1 (ADR-pending): probe omp off the event loop; the engine keeps serving meanwhile.
        const ompArgv = [...ompSessionLaunch(await ompBinAsync(), currentWorkspace()), "acp", ...sessionArgs({ ...chat, repo: resolvedRepo().root, configs: [...(await ompConfigs()), ...desktopConfigs()] }), ...ASK_ALL_ARGS, "--append-system-prompt", appendedPolicy];
        // P-VAULT-ENV.1 (ADR-0477): this workspace's scoped secrets, under everything the plan sets. The
        // request_secret URL + master-only token and the names the redaction hook hides ride this spawn only.
        // P-INTERJECT.1: the master session drains operator notes addressed to "master".
        const wsCwd = currentWorkspace();
        const wsSecrets = workspaceSecretEnv(wsCwd);
        this.openWork.clear();
        this.openWorkSpawn = this.openWorkUrl ? crypto.randomUUID() : "";
        const openWorkEnv: Record<string, string> = this.openWorkSpawn ? { LUCID_OPEN_WORK_URL: this.openWorkUrl!(), LUCID_OPEN_WORK_SPAWN: this.openWorkSpawn, LUCID_OPEN_WORK_MS: String(this.openWorkMs) } : {};
        const starts = SessionStart.of(ompArgv);
        const sessionEnv = { ...interjectChildEnv("master"), ...masterSecretRequestEnv(), ...vaultRedactEnv(wsSecrets), ...openWorkEnv, ...starts?.env };
        const spawnPlan = await this.resolveSandboxPlan([ompArgv[0]!, ...inWorkspace(ompArgv.slice(1), wsCwd)], { ...wsSecrets, ...sessionEnv });
        // P-SANDBOX.16 (ADR-0397): a git the host never put on PATH (MinGit, scoop, GitHub Desktop's copy)
        // goes first on the agent's PATH - unless the plan already set PATH (the contained agent's git broker
        // shim, P-SANDBOX.17).
        const planSetsPath = Object.keys(spawnPlan.env).some((k) => k.toUpperCase() === "PATH");
        const gitEnv = process.platform === "win32" && !planSetsPath ? prependPathOverlay(process.env, gitCmdDir()) : {};
        const acp = new ACPClient(spawnPlan.cmd, spawnPlan.args, wsCwd, { ...wsSecrets, ...spawnPlan.env, ...gitEnv, ...sessionEnv }, { starts, ...(spawnPlan.contained ? { windowsHide: true } : {}) });
        // P-SANDBOX.21 (ADR-0826 amendment 2): an MXC plan's request file (the session's tokens and vault credentials,
        // kept off the command line) is deleted once the agent has started.
        const requestFile = mxcRequestFileOf(spawnPlan.args);
        if (spawnPlan.contained && requestFile) acp.releaseAfterStart(() => releaseMxcRequest(requestFile));
        acp.onNotify = (method, params) => {
          this.idle?.used();
          if (method !== "session/update") {
            if (this.acp === acp && !this.replaying && this.streamArm && this.compaction.observe(method, params?.sessionId, this.sessionId)) {
              this.streamArm();
              this.progressTick?.();
            }
            return;
          }
          const u = params?.update ?? params;
          this.announced.note(u);
          // P-LOC.5: exclude history and shared utility sessions, whose model is not Main's.
          const notificationSessionId = typeof params?.sessionId === "string" ? params.sessionId : this.sessionId;
          if (!this.replaying && this.sessionId && notificationSessionId === this.sessionId &&
              (u?.sessionUpdate === "tool_call" || u?.sessionUpdate === "tool_call_update")) {
            const a = attribution();
            this.aiLoc.observe(notificationSessionId, u, {
              model: this.activeModel() || lastModel(), identity: a.identity,
              identitySource: a.source, repo: currentWorkspace(),
            });
          }
          switch (u?.sessionUpdate) {
            case "agent_message_chunk": if (u.content?.type === "text") this.emit({ type: "token", text: this.stepText.text(String(u.content.text ?? "")) }); break;
            // P-ACP.1 (ADR-0027): the model's reasoning stream. omp emits these BEFORE the answer when
            // thinking is on; without this case they were dropped, so the whole reasoning phase showed
            // nothing and the answer then arrived in a burst (the "big dump"). Surface them so the UI
            // streams thinking live, like the omp TUI. Display-only — never added to the assistant buffer
            // the personalization distiller learns from, and never persisted.
            case "agent_thought_chunk": if (u.content?.type === "text") this.emit({ type: "thinking", text: u.content.text }); break;
            case "tool_call": {
              this.stepText.tool(); // every call, job-coordination ones included: text after it is a new message
              trackToolCall(this.openCalls, u, Date.now()); // P-STALL.2: this call is now awaited
              // P-REPO.1 (ADR-0406): which repo this session works on. Keyed by the notification's own
              // session id so a session/load replay (which streams before this.sessionId is set) counts too.
              observeToolCall(typeof params?.sessionId === "string" ? params.sessionId : this.sessionId, u, currentWorkspace());
              // P-TASK.1 (ADR-0028): omp's `task` tool surfaces as a generic tool_call (kind "other").
              // Detect it by shape (parseTaskCall, P-TASK.6 / ADR-0398: omp 18's per-item agent) and emit a
              // distinct `subagent` event so the UI shows a delegation card instead of a nameless "other"
              // chip. (The rawInput strings are still scanned by the pre-hook gate.)
              const ri = u.rawInput ?? {};
              const taskItems = parseTaskCall(ri);
              if (taskItems) {
                const agent = [...new Set(taskItems.map((t) => t.agent))].join(" + ");
                // P-TASK.5a: per-task names (also each run's transcript stem) scope each delegation card to
                // ITS batch's runs - without them two batches in one turn render the union of all runs on
                // every card. Only emitted when at least one task carried a name (omp may generate them).
                const names = taskItems.map((t) => t.name).filter(Boolean);
                this.emit({
                  type: "subagent", id: String(u.toolCallId ?? u.title ?? ""), agent,
                  title: String(u.title ?? `${agent} subagent`),
                  assignments: taskItems.map((t) => t.task.replace(/^#+\s*/gm, "").replace(/\s+/g, " ").trim().slice(0, 200)).filter(Boolean),
                  ...(names.length ? { names } : {}),
                });
              } else if (ri.op === "wait" || ri.op === "jobs" || ri.op === "inbox" || (ri.op === "cancel" && Array.isArray(ri.ids))) {
                // job-coordination calls on background subagents (omp 18 moved them from the task tool to
                // the `hub` tool) are internal bookkeeping while a task runs - no separate tool chips.
              } else {
                // Display previews are bounded. P-LOC.5 counts the successful result independently.
                const absPath = absWorkspacePath;
                const rawPath = typeof ri.path === "string" ? ri.path : typeof ri.file_path === "string" ? ri.file_path : "";
                // #483: xd:// device calls (and other internal URIs: local://, agent://, skill://, ...)
                // send JSON `content` to a scheme path. They are tool INVOCATIONS, not authored workspace
                // files - never build `code` for them: no ownership claim, no inline diff, and no preview
                // below. (Before this guard, `xd://knowledge_search` was resolved against the workspace into
                // `<workspace>/xd:/knowledge_search` and counted as code.) The AI-LOC tracker refuses them too.
                const internalUri = isInternalUri(rawPath);
                const code = internalUri ? undefined : toolCode(u, absPath);
                const codePath = code?.path ?? absPath(rawPath);
                // P-EVAL.4 (ADR-0318): carry omp's toolCallId so the real tool name (self-reported by the
                // tool_meta extension, which is the only place it exists) can be joined onto this call.
                const callId = typeof u.toolCallId === "string" ? u.toolCallId : "";
                // P-PROGRESS.1: the arguments (only when no authored code rides along) and the agent's own
                // intent line, so the live step can say what the call is doing and open on it.
                const input = code ? undefined : toolInput(u);
                const intent = toolIntent(u);
                this.emit({ type: "tool", ...(callId ? { id: callId } : {}), name: String(u.kind ?? u.title ?? "tool"), detail: String(u.title ?? ri.command ?? ""), ...(code ? { code } : {}), ...(input ? { input } : {}), ...(intent ? { intent } : {}) });
                // P-PROGRESS.1: a call that arrives already terminal never gets a tool_call_update; settle its
                // step now so the live row does not spin forever.
                if (callId && !this.openCalls.has(callId)) { this.stepsDone++; this.emit({ type: "tool-meta", id: callId, name: String(u.kind ?? "tool"), ok: u.status === "completed", elapsedMs: 0 }); }
                // P-OWN.1: ownership also waits for a completed write, independently of the AI-LOC ledger.
                if (code) {
                  const now = code.path ? this.pendingWrites.opened(callId, code.path, u.status) : null;
                  if (now && this.onAuthoredPath) { try { this.onAuthoredPath(now); } catch { /* the ledger never breaks the chat */ } }
                }
                // P-PREVIEW.2 (ADR-0096): if this write/edit produced a browser-previewable file, tell the UI
                // so it can auto-surface it in the Preview panel. Pure detection (previewablePath); the path
                // is still gated by the resolver before anything renders.
                // P-PREVIEW.3a (ADR-0096): the agent's own `preview_open` tool call drives the panel too —
                // same `preview-available` path (the renderer re-gates via resolvePreview before rendering).
                // A CUSTOM tool's name does NOT survive as `u.kind` (ACP maps it to "other"); omp renders the
                // call title as `"preview_open: <path>"`, so preview_open must be matched against the TITLE.
                // A write/edit, by contrast, keeps a real `kind` ("edit"), which previewablePath keys on.
                const pvRaw = internalUri ? undefined : previewOpenPath(String(u.title ?? ""), ri) ?? previewablePath(String(u.kind ?? u.title ?? ""), ri);
                const pv = pvRaw ? absPath(pvRaw) : pvRaw; // resolve a relative write path to absolute so the panel can render it
                if (pv) this.emit({ type: "preview-available", path: pv });
                // P-PREVIEW.6a (ADR-0153): the agent is looking at / testing the live preview (screenshot,
                // inspect, open, structured action) — tell the UI to glow the panel + show a "reviewing" pill.
                const paLabel = previewActivityLabel(String(u.title ?? u.kind ?? ""));
                if (paLabel) this.emit({ type: "preview-activity", label: paLabel });
                // P-FIGMA.2 (ADR-0154): the agent wrote/updated DESIGN.md → tell the UI so it can offer to pop
                // it out in the IDE for the user to review/edit. `code` set = a write/edit tool call.
                if (code && isDesignDocPath(codePath)) this.emit({ type: "design-available", path: codePath });
                // P-AGENT.8.2 (ADR-0134): the agent's `agent_builder_open` tool call opens the Agent Builder
                // pre-populated. Re-parsed + validated + secret-scanned here (authoritative) before it opens.
                // NOTE: omp renders a custom tool's call TITLE as a human summary (e.g. "Opening agent builder
                // for X"), NOT the tool name — so we key on the unique `specJson` arg (in rawInput OR input),
                // not the title. Fail-closed: a leaky/invalid draft parses to null here and never opens.
                const abArgs = (u.rawInput ?? (u as { input?: unknown }).input ?? ri) as unknown;
                const abSpec = agentBuilderOpenSpec(String(u.title ?? ""), abArgs);
                if (abSpec) this.emit({ type: "agent-builder-open", spec: abSpec });
                // P-CMD.1 (ADR-0146): the agent's `slash_command_create` tool call creates a user "/" command.
                // Same detection shape as agent_builder_open — key on the unique `commandJson` arg, re-parse +
                // validate + secret-scan here (fail-closed: a leaky/invalid draft parses to null and is ignored).
                // The renderer then persists it authoritatively through the gate (createUserCommand).
                const scCommand = slashCommandCreateDraft(String(u.title ?? ""), abArgs);
                if (scCommand) this.emit({ type: "slash-command-created", command: scCommand });
              }
              break;
            }
            // A failed/rejected tool call is omp's GENERIC signal — it fires for the security
            // gate AND for ordinary tool failures, so it must NOT claim "blocked by the security
            // gate" (that mislabel made benign failures look like quarantines). The authoritative
            // security block is the gate's own stderr signal, handled in onStderr below.
            // P-TOOLFAIL.1 (ADR-0093): surface omp's ACTUAL status + message instead of a flat
            // "tool call rejected" — distinguish a tool that ran-and-errored ("failed") from one that
            // never ran ("rejected": refused / unavailable / canceled), so the neutral chip says WHY
            // and is never mistaken for a security denial. (toolFailureReason is pure; see tool_failure.ts.)
            // P-TOOLFAIL.2 (ADR-0163): also carry the COMMAND the call attempted + the full error
            // text, so the renderer's collapsed toolbox badge can expand into an honest per-action view.
            case "tool_call_update": {
              // P-PROGRESS.1: read the open call before it settles; its startedAt is the step's only clock.
              const settleId = typeof u.toolCallId === "string" ? u.toolCallId : "";
              const wasOpen = settleId ? this.openCalls.get(settleId) : undefined;
              settleToolCall(this.openCalls, u); // P-STALL.2: a terminal status closes the awaited call
              if (typeof u.toolCallId === "string") { // P-OWN.1: a completed write is now this session's
                const wrote = this.pendingWrites.settled(u.toolCallId, u.status);
                if (wrote && this.onAuthoredPath) { try { this.onAuthoredPath(wrote); } catch { /* the ledger never breaks the chat */ } }
              }
              if (wasOpen && !this.openCalls.has(settleId)) {
                const elapsedMs = Math.max(0, Date.now() - wasOpen.startedAt);
                const realName = this.toolNames.get(settleId);
                this.stepsDone++;
                this.durations.addTool(realName ?? String(u.kind ?? "tool"), elapsedMs);
                // P-CTX.2b (ADR-0579): a completed call whose result omp cut reports stored and shown bytes.
                // A failed or withheld result reports none: nothing of it was shown.
                const spill = u.status === "completed" ? spillFromRawOutput((u as { rawOutput?: unknown }).rawOutput) : null;
                this.emit({ type: "tool-meta", id: settleId, name: realName ?? String(u.kind ?? "tool"), ok: u.status === "completed", elapsedMs, ...(spill ? { window: spill } : {}) });
                this.progressTick?.();
              }
              if (u.status === "failed" || u.status === "rejected") { this.emit({ type: "block", tool: String(u.kind ?? "tool"), reason: toolFailureReason(u).reason, command: toolFailureCommand(u) || undefined, detail: toolFailureDetail(u) || undefined, severity: "low", findings: "", quarantined: false }); break; }
              // P-IMG.1 (ADR-0208): surface image output from a tool result (a generated image, a rendered
              // chart, etc.). extractToolImages validates every block through the strict image-data-URL gate
              // and caps count/bytes, so a malformed or oversized/script-bearing block is dropped fail-closed.
              const imgs = extractToolImages((u as { content?: unknown }).content);
              if (imgs.length) this.emit({ type: "tool-image", images: imgs.map((i) => ({ dataUrl: i.dataUrl, mimeType: i.mimeType })), tool: String(u.kind ?? "tool"), title: typeof u.title === "string" ? u.title : undefined });
              break;
            }
            case "usage_update": this.emit({ type: "usage", used: Number(u.used ?? 0), size: Number(u.size ?? 0), cost: Number(u.cost?.amount ?? 0) }); break;
            case "available_commands_update": this.commands = u.availableCommands ?? []; this.keepCatalog(); break;
            // Another session's options say nothing about the open one.
            case "config_option_update": if (u.configOptions && notificationSessionId === this.sessionId) { this.configOptions = u.configOptions; this.syncModelEnv(); } break;
            case "current_mode_update": this.currentModeId = String(u.currentModeId ?? this.currentModeId); break;
          }
        };
        acp.onRequest = async (m, params) => {
          this.idle?.used();
          // P-ASK.2 (ADR-0863): bash, deletes and moves say what they do themselves. Every other approval (eval, web
          // search, the browser, a write, an MCP tool) is read by tool_approval.ts first; a plan comes as a form.
          const card = m === "session/request_permission" ? cardApproval(params, this.announced) : null;
          if (card) return this.answerTool(card, async (request) => acp.onRequest!("session/request_permission", request));
          if (m === "elicitation/create") return this.answerElicitation(params, async (request) => acp.onRequest!("session/request_permission", request));
          if (m === "session/request_permission") {
            const opts: any[] = params?.options ?? [];
            const tc = params?.toolCall ?? params?.tool_call ?? {};
            const toolName = askToolName(tc, params?.tool, params?.toolName);
            const browser = params?.tool === "browser" && tc.kind === "browser" ? browserPermission(tc.rawInput) : null;
            // A tab inspection has no new host. An operation that can act or run code needs a fresh answer,
            // not a standing site grant for the string "browser browser". Keep lockdown and the /goal dial.
            if (browser && browser.kind !== "site") {
              if (lockdownBlocks(null, this.sessionId) || this.dialStops("web-fetch", "browser")) return { outcome: { outcome: "cancelled" } };
              if (browser.kind === "inspect" && !managedPolicyNow().config?.security?.egress) return this.permitByMode(params, opts);
              return this.askActive && this.listener ? this.askUser(params, opts) : { outcome: { outcome: "cancelled" } };
            }
            const target = browser?.kind === "site" ? browser.url : egressTarget(tc);
            if (browser?.kind === "site" && browser.confirm && lockdownBlocks(null, this.sessionId)) return { outcome: { outcome: "cancelled" } };
            // P-SANDBOX.8: the agent asks for standing access to a user-named directory. Handled FIRST
            // (before the exec/egress classifiers can mis-bucket it): always the grant dialog, never an
            // auto-approve — a persistent host DACL change requires an explicit human yes.
            if (toolName.includes("sandbox_grant_dir")) return this.askSandboxGrant(params, opts);
            // P-EXEC.1 (ADR-0066): an exec tool (bash/eval). Classify the command BEFORE the Agent
            // auto-approve — read-only auto-approves, risky gates, a catastrophic set always prompts. A
            // shell command is handled here (not egress), so `curl … | sh` is caught as catastrophic exec.
            const exec = classifyExecAsk(tc, toolName);
            if (exec) {
              // P-SANDBOX.1 (ADR-0157): managed policy requires runtime isolation this machine cannot
              // provide - exec fail-closes outright (never prompted, never auto-approved), audited.
              if (this.sandboxExecBlock) {
                emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "block", severity: "high", tool: "shell", reason: `runtime isolation required by managed policy but unavailable: ${this.sandboxExecBlock}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
                this.recordGateDiag({ kind: "exec", tool: toolName.slice(0, 40), decision: "block(sandbox-required)" });
                return { outcome: { outcome: "cancelled" } };
              }
              const cls: ExecClass = exec.cls;
              // The places count whatever the command is rated: a harmless `command` beside a `path` hides nothing.
              const called = String(params?.tool ?? tc.toolName ?? tc.kind ?? "");
              if (settingsCall(called, exec, tc.rawInput, currentWorkspace(), this.fullAuto)) {
                return this.settingsAsk(() => changesSettings(called, tc.rawInput, currentWorkspace())
                  ? this.askUser(params, opts, CHANGES_SETTINGS)
                  : this.askExec(params, opts, { ...cls, key: null, alwaysPrompt: true, reason: CHANGES_SETTINGS }, exec.shown));
              }
              // Interactive = a live chat turn with a UI listener and NOT an unattended loop/automation.
              const interactive = this.askActive && !!this.listener && !this.goalActive && !this.autoRunning;
              const approveOpt = () => { const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0]; return a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } }; };
              // P-GOAL.13 (ADR-0067): an unattended /goal loop is governed by the per-command-type DIAL,
              // not the interactive allowlist: a command auto-runs iff its tier ≤ the shell dial. A block is recorded for the AAR.
              if (this.goalActive && this.loopDial) {
                // P-AUTO.FULL1 (ADR-0639): even a full-auto (T4) dial never runs a program the org's managed policy denies.
                const managedDenied = deniedProgram(execStore(), cls) !== null;
                if (!managedDenied && loopVerdict(this.loopDial.shell, cls.tier) === "auto") return approveOpt();
                this.loopBlocks.push({ iter: this.loopIter, tool: cls.key ?? "shell", tier: cls.tier, reason: managedDenied ? "managed-deny" : cls.alwaysPrompt ? "catastrophic" : "risk-dial" });
                // P-ENT.2: a loop dial/catastrophic block is a SecurityEvent (fail-safe; never throws).
                emitSecurityEvent({ category: "loop", type: "loop_block", decision: "block", severity: cls.alwaysPrompt ? "critical" : "high", tool: cls.key ?? "shell", tier: cls.tier, reason: cls.reason, sessionId: this.sessionId ?? undefined });
                return { outcome: { outcome: "cancelled" } }; // blocked by the dial
              }
              const turnAllowed = interactive && allowedForTurn(this.execTurn, tc, cls, exec.shown, params?.lucidAgent);
              // P-AUTO.FULL2 (ADR-0865): full auto is danger mode for as long as it is on. The organization's policy holds.
              const store = this.fullAuto && dangerModeAllowed("exec") ? { ...execStore(), dangerMode: true } : execStore();
              const verdict = execVerdict(store, cls, { unattended: !interactive, turnAllowed });
              // P-GATE-DIAG.1: record WHY this exec call gets its outcome (esp. a no-prompt block).
              this.recordGateDiag({ kind: "exec", tool: cls.key ?? toolName, tier: cls.tier, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, interactive, verdict, decision: verdict === "allow" ? "allow" : (verdict === "prompt" && interactive) ? "prompt" : "block(no-ui)" });
              if (verdict === "allow") return approveOpt();
              if (verdict === "prompt" && interactive) return this.askExec(params, opts, cls, exec.shown);
              // P-ENT.2: an exec call blocked with no human to ask (unattended risky / catastrophic).
              emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "block", severity: cls.alwaysPrompt ? "critical" : "high", tool: cls.key ?? "shell", tier: cls.tier, reason: cls.reason, sessionId: this.sessionId ?? undefined });
              return { outcome: { outcome: "cancelled" } }; // block: unattended risky, catastrophic, or no UI to ask
            }
            // P-EGRESS.1 (ADR-0062): a network-reaching tool — matched by name OR by carrying an external
            // http(s) URL (omp may report the browser tool with a generic kind, so name alone can miss it).
            // Unless a standing decision already allows the target, force the per-website approval dialog —
            // EVEN in Agent mode (egress is never silently auto-approved). Fail-closed: no live UI ⇒ deny.
            const isEgress = [...EGRESS_TOOLS].some((t) => toolName.includes(t)) || (!!target && /^https?:\/\//i.test(target));
            if (isEgress) {
              // P-EGRESS.2 (ADR-0094): a browser-open of a LOCAL file (file:// or an absolute path) is not a
              // website visit — a host-based standing allow can't apply, so we still PROMPT, but with an
              // accurate local-file dialog (and never persist a host decision for it).
              const localFile = !!target && isLocalFileTarget(target);
              // ADR-0218/0219: under AskSage lockdown, FAIL-CLOSED block ALL public egress (web_search / browser
              // / fetch / navigate / any external http(s) target) for a session in CUI mode — a public search or
              // fetch would backflow CUI to a non-accredited service. This overrides the allowWebSearch
              // auto-approve below and covers browse/fetch too (a browser open leaks as much as a search).
              // Local-file previews (file://) are NOT public egress and stay allowed. A session explicitly in
              // SEARCH mode (user affirmed no CUI datasets) is exempt and falls through to the normal posture.
              // The mode is per-session (ADR-0219), read fail-closed (default CUI) by the ACTIVE session id; the
              // sanctioned "search" for a CUI thread is a SEPARATE Search-mode session, or the AskSage RAG model.
              // CUI lockdown: an http(s) target on LOOPBACK or an enabled DGX enclave Local Provider host (user lock
              // only; the org-managed lock gets loopback alone) is not public egress either, so it falls through
              // to the normal whitelist/approval posture. Never for a
              // web_search call: that goes to omp's public search providers whatever URL it carries.
              const isWebSearch = toolName.includes("web_search") || toolName.includes("web-search");
              if (!localFile && (isWebSearch ? cuiLocked(this.sessionId) : lockdownBlocks(target, this.sessionId))) {
                this.recordGateDiag({ kind: "egress", tool: toolName.slice(0, 40), target: (target ?? "").slice(0, 80), localFile: false, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, decision: "block(asksage-lockdown-cui)" });
                emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "egress-lockdown-cui", reason: `public web egress blocked: CUI session under AskSage lockdown · ${target ?? toolName}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
                return { outcome: { outcome: "cancelled" } };
              }
              if (this.dialStops(isWebSearch ? "web-search" : "web-fetch", toolName)) return { outcome: { outcome: "cancelled" } };
              // Some opens do more than navigate. A site decision must not approve the extra operation.
              const confirmBrowser = browser?.confirm === true;
              const askBrowser = () => this.askActive && this.listener ? this.askUser(params, opts) : { outcome: { outcome: "cancelled" } };
              if (this.fullAuto && fullAutoEgress(localFile || isWebSearch ? null : target, managedPolicyNow().config?.security?.egress)) {
                this.recordGateDiag({ kind: "egress", tool: toolName.slice(0, 40), target: (target ?? "").slice(0, 80), localFile, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, decision: "allow(full-auto)" });
                if (confirmBrowser) return askBrowser();
                const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
                return a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } };
              }
              // P-NETWL.5 (ADR-0108): a web_search call (omp's default search providers, no arbitrary browse)
              // auto-approves when the user's posture allows web search - the pre-checked personal default.
              if (isWebSearch && egressPosture().allowWebSearch) {
                this.recordGateDiag({ kind: "egress", tool: toolName.slice(0, 40), target: (target ?? "").slice(0, 80), localFile: false, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, decision: "allow(web-search)" });
                const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
                return a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } };
              }
              // P-NETWL.3 (ADR-0106): decide WITH context so `project`/`loop`-scoped whitelist entries apply,
              // and enforce a matched entry's per-loop `callBudget`. In a loop, once a budgeted host's calls
              // are used up the whitelist stops auto-allowing it (falls through to prompt/fail-closed block).
              const inLoop = this.goalActive;
              const d = !localFile && !!target
                ? egressDecisionDetailed(target, { project: currentWorkspace(), loop: inLoop })
                : { verdict: "prompt" as const, via: "host" as const };
              const standingAllow = this.standingEgress(d, target ?? "");
              // P-GATE-DIAG.1: record WHY this egress call gets its outcome (esp. a no-prompt block).
              this.recordGateDiag({ kind: "egress", tool: toolName.slice(0, 40), target: (target ?? "").slice(0, 80), localFile, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, decision: standingAllow ? "allow(standing)" : (this.askActive && this.listener) ? "prompt" : "block(no-ui)" });
              if (standingAllow) {
                if (confirmBrowser) return askBrowser();
                const a = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
                return a ? { outcome: { outcome: "selected", optionId: a.optionId } } : { outcome: { outcome: "cancelled" } };
              }
              if (this.askActive && this.listener) {
                const reply = await this.askEgress(params, opts, target ?? toolName, localFile);
                return confirmBrowser && isAllowed(reply) ? askBrowser() : reply;
              }
              // P-ENT.3 (ADR-0094): no live UI to ask → fail-closed block, now AUDITED (was a silent block
              // with no SecurityEvent — the one gate path that left no trail).
              emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "medium", tool: localFile ? "egress-local-file" : "egress", reason: `blocked (no UI to ask) · ${target ?? toolName}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
              return { outcome: { outcome: "cancelled" } }; // no UI to ask → block the egress
            }
            return this.permitByMode(params, opts);
          }
          return {};
        };
        acp.onStderr = (chunk) => {
          for (const line of chunk.split("\n")) {
            const absent = extensionLeftOut(line); // P-GATE.2 (ADR-0853)
            if (absent) { this.extensionsLeftOut.add(absent.name); console.error(`[extensions] ${absent.name} did not load and is left out: ${absent.reason}`); continue; }
            // P-ASKSAGE.1 (ADR-0059): capture AskSage call diagnostics into the ring + echo to the dev
            // server console for terminal visibility. Best-effort parse — a malformed line is ignored.
            const di = line.indexOf("[ASKSAGE_DIAG]");
            if (di !== -1) {
              const jstart = line.indexOf("{", di);
              if (jstart !== -1) {
                try {
                  const rec = JSON.parse(line.slice(jstart));
                  this.asksageDiag.push({ at: Date.now(), ...rec });
                  if (this.asksageDiag.length > 200) this.asksageDiag.shift();
                  console.error(line.slice(di)); // surface in the dev server / Electron log
                } catch { /* not valid JSON — ignore */ }
              }
              continue;
            }
            const m = /\[BLOCKED tool_call:(\w+)\].*?severity=(\w+).*?findings=([^\s]+)/.exec(line);
            if (m) {
              // The authoritative security-gate block. Persist it GUI-side (the gate's own omp
              // child can't co-write the DB) so it reaches the Security panel + is reviewable.
              // P-SCANLIVE.1 (ADR-0571): `scan-unavailable` means NOTHING was found; the scanner could not
              // answer and the gate failed closed. Labeling that "hidden-Unicode" sent a user hunting for
              // invisible characters in content that had none.
              const reason = m[3] === "scan-unavailable" ? "security scanner unavailable, blocked fail-closed" : "hidden-Unicode content quarantined";
              const rec = recordBlock({ tool: m[1]!, severity: m[2]!, findings: m[3]!, reason, sessionId: this.sessionId ?? undefined });
              this.emit({ type: "block", tool: m[1]!, reason, severity: m[2]!, findings: m[3]!, id: rec.id, quarantined: true });
            }
          }
        };
        acp.start();
        // P-EXEC.2 (ADR-0110): advertise `elicitation.form` so omp delivers its per-tool approval (and
        // plan-mode approval) as an `elicitation/create` we can answer (see answerElicitation). Without it
        // omp's tool wrapper silently denies every gated tool call ("Tool call denied by user").
        try {
          // P-FLEET.L14 (ADR-0337): shared with fleet_lanes, because these two drifting is what broke
          // every bash/eval call in a fleet lane. See acp_client_caps.ts for the two-gate explanation.
          await acp.request("initialize", { protocolVersion: 1, clientCapabilities: ACP_INTERACTIVE_CLIENT_CAPS }, { timeoutMs: HANDSHAKE_MS });
        } catch (e) {
          try { acp.stop(); } catch { /* ignore */ }
          // P-SANDBOX.18 (ADR-0424): say WHERE the agent failed to start. A contained handshake failure read
          // exactly like a model or network fault, and the only way anyone found the sandbox was by turning it off.
          if (/lucid-appcontainer(\.exe)?$/i.test(spawnPlan.cmd)) throw new Error(`${errText(e)} (inside the Windows AppContainer sandbox)`);
          throw e;
        }
        // P-RECOVER.1: log the death the moment it happens (main tees stderr into engine.log). The revival
        // itself is on demand, in start(), so a child that dies while idle costs nothing until it is needed.
        acp.onExit = (code) => { if (this.acp === acp) console.error(`[recover] master agent process exited (code ${code ?? "null"})`); };
        // A revival resumes the dead child's session BEFORE the connection is published: until then every
        // other caller awaits `starting`, so none can see a session-less child and mint a fresh session
        // that the resume would then silently replace.
        if (this.revivePending || this.reviveId) await this.finishRevival(acp);
        else if (this.asleep) await this.wake(acp);
        if (restarts !== this.restarts) {
          // restart() came in between: this process has the old settings and belongs to nobody.
          if (!(await acp.stop())) throw new Error(AGENT_NOT_STOPPED);
          return this.start();
        }
        this.acp = acp;
        this.idle?.used();
      })().catch((e) => {
        // A failed handshake must not poison every later call: drop the memoized promise so the NEXT
        // start() respawns. Without this, one timed-out initialize disables chat until app restart.
        if (restarts === this.restarts) this.starting = null;
        if (this.revivePending) this.failRevival(e);
        throw e;
      });
    }
    await this.starting;
  }

  private async ensureSession(): Promise<void> {
    await this.start();
    if (this.sessionId) {
      // The init of this very session still runs and has not started its switch (modelSet): a prompt waits for that.
      if (this.settling === this.sessionId) await this.sessioning?.catch(() => {});
      return;
    }
    // Dedupe: getConfig() races ensureSession against a timeout, so several callers can pile up while a
    // slow session/new is in flight. Share ONE init so we never spawn duplicate sessions; if session/new
    // hangs, `sessioning` stays pending and later callers await the same promise (getConfig still returns
    // via its own timeout).
    if (!this.sessioning) {
      const restarts = this.restarts;
      const current = () => { if (restarts !== this.restarts) throw new Error("The agent was restarted while its session was starting. Try again."); };
      const init = (async () => {
        // P-MODEL.1: capture the persisted last-used model BEFORE session/new - syncModelEnv() below stamps
        // omp's hardcoded default into the store the moment omp reports it, which would erase the real value.
        const remembered = lastModel();
        const s: any = await this.acp!.request("session/new", { cwd: currentWorkspace(), mcpServers: mcpServersForAcp() }, { timeoutMs: SESSION_MS });
        current();
        this.sessionId = this.settling = s?.sessionId ?? s?.id ?? null;
        if (Array.isArray(s?.configOptions)) this.configOptions = s.configOptions;
        this.catalogStale = false; this.listsAt = null;
        this.modelNext = this.startupTarget(remembered);
        if (s?.modes) { this.availableModes = s.modes.availableModes ?? []; this.currentModeId = String(s.modes.currentModeId ?? "default"); }
        await this.applyModeNext();
        current();
        if (!this.idle) await sleep(350); // let available_commands_update arrive
        current();
        this.syncModelEnv();
        // ADR-0217 + R-07 (#347): on a FRESH session (launch / respawn), apply the model policy (AskSage
        // lockdown + managed allowed/denied) so the picker + status reflect a permitted model. FIRE-AND-FORGET
        // (never awaited): a slow/hung model switch must NOT block session init - which getConfig()/loadConfig()
        // lean on - else the picker freezes on "updating...". prompt() waits for it instead (modelReady), and its
        // clamp before every turn is the authoritative fail-closed guarantee.
        const sid = this.sessionId;
        let set: Promise<unknown>;
        if (this.asksageLocked()) set = this.enforceModelPolicy().catch(() => ({ ok: false }));
        // P-MODEL.1 (ADR-0250): otherwise never leave the fresh session on omp's hardcoded Opus default -
        // open on the last-used model, else the best one the user's configured providers expose, THEN clamp it to
        // the managed policy (a no-op when unmanaged), so a remembered model the organization denies never stays.
        else set = this.applyStartupModel(remembered).catch(() => {}).then(() => this.enforceModelPolicy()).catch(() => ({ ok: false }));
        this.modelSet = { sid, done: set.finally(() => {
          if (this.modelNextOf?.sid === sid) this.modelNextOf = null;
          if (this.sessionId === sid) this.syncModelEnv();
        }) };
      })().finally(() => { if (this.sessioning === init) this.sessioning = this.settling = null; });
      this.sessioning = init;
    }
    await this.sessioning;
  }

  /** The fresh session has the user's model. Until then omp would answer with its own default. */
  private async modelReady(): Promise<void> {
    const set = this.modelSet;
    if (!set || set.sid !== this.sessionId) return; // no switch, or the switch of a session that is no longer the open one
    const late = Promise.withResolvers<"late">();
    const timer = setTimeout(() => late.resolve("late"), this.modelWaitMs);
    const done = await Promise.race([set.done, late.promise]);
    clearTimeout(timer);
    if (done === "late") throw new Error("The agent has not switched to your model yet, so your message was not sent. Send it again in a moment.");
  }

  /** P-MODEL.1 (ADR-0250): apply the fresh-session model default. `remembered` is the last-used model
   *  captured before syncModelEnv() stamped omp's default over it. Best-effort: a null resolution (nothing
   *  configured, no options yet) leaves omp's default standing. */
  private async applyStartupModel(remembered: string): Promise<void> {
    const pick = this.startupPick(remembered);
    if (pick && pick.value !== this.activeModel()) await this.setConfig("model", pick.value);
  }

  /** The model ensureSession's switch ends on, by the same two rules: the user's, then the policy. */
  private startupTarget(remembered: string): string {
    const locked = this.asksageLocked();
    const start = (locked ? null : this.startupPick(remembered)?.value) ?? this.activeModel();
    const r = resolveGovernedModel(locked, managedConfig().config?.models, start, this.modelOptionValues(), this.enclaveProviders());
    return (r.ok && r.model) || "";
  }

  /** The model a fresh chat of the Rust engine opens on ("": omp's own stands). `configOptions` is what its omp offers. */
  startupModelFor(configOptions: unknown[], remembered: string): string {
    return this.startupPick(remembered, configOptions)?.value ?? "";
  }

  private startupPick(remembered: string, configOptions: any[] = this.configOptions): StartupModelPick | null {
    const current = this.activeModel(configOptions);
    const auth = providerAuth();
    // providerConfigured's exact test (renderer/provider_hub.ts), inlined: importing provider_hub would
    // pull the DOM-typed bridge.ts into the server program.
    const configured = (p: ProviderAuth) => !!(p.oauthActive || p.keySet || (p.fields ?? []).some((f) => f.set));
    // Cloud-only default: only an EXPLICIT picker choice may restore a local model; the automatic rungs
    // skip anything local (omp's implicit Ollama/llama.cpp/LM Studio engines or a configured Local Provider).
    const localPx = localProviderPrefixes();
    return resolveStartupModel({
      chosen: chosenModel(),
      isLocal: (value) => isLocalModel(value, localPx),
      lastUsed: remembered,
      current,
      options: this.accessibleModels(false, configOptions),
      // Gov-routed ids belong to the AskSage GATEWAY credential - providerForModel deliberately maps them
      // to the underlying family provider (right for the budget pill, wrong here). Unknown providers
      // (user-added local ones) count as configured: they are only listed because the user added them.
      isConfigured: (value) => {
        if (isAsksageRouted(value)) return auth.gateway.some(configured);
        const prov = providerForModel(auth, value);
        return prov ? configured(prov) : true;
      },
    });
  }

  /** P-LOC.1: the omp-reported active model id (from the `model` config option), or "" if unknown. */
  private activeModel(configOptions: any[] = this.configOptions): string {
    const opt = configOptions.find((c) => c?.id === "model");
    const v = opt?.currentValue ?? opt?.value;
    return typeof v === "string" ? v : "";
  }
  /** P-LOC.1: set the AI-LOC attribution env for the NEXT omp spawn (model from the persisted last
   *  value; identity/source/repo from settings). The running child keeps the env it was spawned with. */
  private applyAttributionEnv(): void {
    const a = attribution();
    process.env.LUCID_MODEL = lastModel(); // "" until omp first reports one → gate records "unknown"
    process.env.LUCID_IDENTITY = a.identity;
    process.env.LUCID_IDENTITY_SOURCE = a.source;
    process.env.LUCID_REPO = currentWorkspace();
  }
  /** P-LOC.1: reconcile the authoring model for AI-LOC. Once omp reports its active model, persist it
   *  (so the NEXT omp spawn tags edits with it) and update process.env so any later respawn — provider
   *  key change, manual "Refresh models" — is accurate. We deliberately do NOT force a respawn here: a
   *  respawn drops the ACP session and slows cold start, and AI-LOC is best-effort. Net effect: edits in
   *  a brand-new install's first session (before the model is learned) record model 'unknown'; every
   *  session after that is exact. (ADR-0031, revised under P-IDE.1b.) */
  private syncModelEnv(): void {
    this.keepCatalog();
    const model = this.activeModel();
    if (!model || (this.modelNext && model !== this.modelNext)) return;
    setLastModel(model);
    process.env.LUCID_MODEL = model;
  }

  /** `/api/config`. With omp on demand it answers at once with what is known, and `asOf` says how old that is (0: nothing
   *  is known) until omp has given the list in this run. `fresh` gives omp's own list: it waits for a start that is
   *  under way or about to come, and asks for one itself only if nothing is known. */
  async config(fresh: boolean): Promise<{ data: any[]; asOf?: number }> {
    if (!this.idle) return { data: await this.getConfig() };
    if (fresh && this.listsAt !== null) {
      const coming = () => this.starting || this.sessioning || !this.catalogKnown();
      for (let i = 0; i < 50 && !coming() && this.listsAt !== null; i++) await sleep(200);
      if (coming()) await this.ensureSession().catch(() => {});
    }
    return { data: this.shownOptions(), ...(this.listsAt === null ? {} : { asOf: this.listsAt }) };
  }
  async getConfig(): Promise<any[]> {
    if (this.catalogKnown()) return this.shownOptions();
    // Never block the model picker on a slow/hung omp session init. Warm the session, but cap the wait:
    // if it isn't ready in time, return whatever config we have so far and let ensureSession keep warming
    // in the background — the renderer re-polls and adopts the live list once session/new lands. This turns
    // "picker frozen on 'updating…' forever" into "worst case, a briefly-stale list that self-heals".
    await Promise.race([this.ensureSession().catch(() => {}), sleep(CONFIG_WARM_MS)]);
    return this.shownOptions();
  }
  /** The options with the model that is being switched to. */
  private shownOptions(): any[] {
    const next = this.modelNext;
    return next ? this.configOptions.map((c) => (c?.id === "model" ? { ...c, currentValue: next } : c)) : this.configOptions;
  }
  /** The composer's control, derived from the omp mode + the client permission posture (+ the Creator
   *  workspace flag in a Creator build). */
  uiMode(): UiMode {
    if (this.currentModeId === "plan") return "plan";
    if (this.permissionMode === "ask") return "ask";
    if (this.creatorModeActive && BUILD_INFO.creatorBuild) return "creator";
    return this.fullAuto ? "auto" : "agent";
  }
  /** P-ACP.2/3: the ACP session modes + the active omp mode + the derived 3-way UI mode. */
  async getModes(): Promise<{ available: any[]; current: string; ui: string; permissionMode: string }> {
    if (!this.catalogKnown()) await this.ensureSession();
    return { available: this.availableModes, current: this.currentModeId, ui: this.uiMode(), permissionMode: this.permissionMode };
  }
  /** Switch the ACP session mode via session/set_mode (canonical; emits current_mode_update). */
  async setMode(modeId: string): Promise<{ available: any[]; current: string }> {
    this.modeNext = "";
    await this.ensureSession();
    await this.acp!.request("session/set_mode", { sessionId: this.sessionId, modeId }).catch((e: unknown) => { throw new NotTaken(e); });
    this.currentModeId = modeId;
    return { available: this.availableModes, current: this.currentModeId };
  }
  /** P-ACP.3: set the composer's Plan/Ask/Agent. Plan→omp `plan`; Agent/Ask→omp `default`, with
   *  Ask flipping permission forwarding on (the user approves each tool call). */
  async setUiMode(uiMode: UiMode): Promise<{ available: any[]; current: string; ui: string; permissionMode: string }> {
    // CREATOR-0: normalize first - a `creator` request at a standard build folds to `agent` and can never
    // activate a surface that build does not ship.
    const mode = normalizeUiMode(uiMode, BUILD_INFO.creatorBuild);
    const posture = uiModePosture(mode);
    this.creatorModeActive = mode === "creator";
    this.permissionMode = posture.permissionMode;
    // Off at once, on only when the session took the mode: a failure must not leave full auto on behind a window that
    // says Agent.
    if (!posture.fullAuto) this.fullAutoOn = false;
    await this.setMode(posture.ompMode);
    this.fullAutoOn = posture.fullAuto === true;
    return { available: this.availableModes, current: this.currentModeId, ui: this.uiMode(), permissionMode: this.permissionMode };
  }

  /** P-ACP.3: forward one tool-permission request to the UI and await the user's choice. Parks the
   *  JSON-RPC response until /api/chat/permission resolves it; fail-closed to "deny" on timeout. */
  /** `why` is a line for the card about why it asks. */
  private askUser(params: any, opts: any[], why?: string): Promise<any> {
    const id = `perm_${++this.permSeq}`;
    const tc = params?.toolCall ?? params?.tool_call ?? {};
    this.pendingPerms++; // pause the turn's idle/stall clock while we wait for a human
    this.emit({
      type: "permission", id,
      tool: String(tc.kind ?? tc.title ?? params?.tool ?? "tool"),
      detail: String(params?.detail ?? tc.title ?? tc.rawInput?.command ?? ""),
      note: [why, setAside(currentWorkspace(), String(params?.tool ?? tc.toolName ?? tc.kind ?? ""), null)].filter(Boolean).join(". ") || undefined,
      options: opts.map((o) => ({ optionId: String(o.optionId ?? o.id ?? ""), name: String(o.name ?? o.optionId ?? "option"), kind: o.kind })),
    });
    return new Promise((resolve) => {
      const settle = (outcome: any) => { clearTimeout(t); this.permPending.delete(id); this.recoveryTurn?.resolvePermission(id, COMPANION_ON); this.pendingPerms = Math.max(0, this.pendingPerms - 1); resolve(outcome); };
      const t = setTimeout(() => settle({ outcome: { outcome: "cancelled" } }), this.permMs); // fail-closed
      this.permPending.set(id, (optionId) => settle(optionId ? { outcome: { outcome: "selected", optionId } } : { outcome: { outcome: "cancelled" } }));
    });
  }

  /** P-EGRESS.1 (ADR-0062): forward an EGRESS request as the per-website approval dialog (the rich
   *  options + the target URL for the Cloudflare-Radar check). The user's choice is persisted to the
   *  egress store, then mapped back to omp's own allow/deny option. Fail-closed: timeout ⇒ deny.
   *  P-EGRESS.2 (ADR-0094): when `localFile`, the target is a local file open (not a website) — show the
   *  open-once/block options, label it a local-file event in the audit, and persist no host decision. */
  private askEgress(params: any, opts: any[], target: string, localFile = false): Promise<any> {
    const id = `perm_${++this.permSeq}`;
    const tc = params?.toolCall ?? params?.tool_call ?? {};
    this.pendingPerms++;
    this.emit({ type: "permission", id, tool: String(tc.kind ?? "browser"), detail: target, url: target, egress: true, localFile, options: localFile ? EGRESS_LOCAL_OPTIONS : EGRESS_OPTIONS });
    const allowOpt = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
    const denyOpt = opts.find((o) => /(deny|reject|cancel|no)/i.test(o.kind ?? o.optionId ?? ""));
    const approve = () => allowOpt ? { outcome: { outcome: "selected", optionId: allowOpt.optionId } } : { outcome: { outcome: "cancelled" } };
    const block = () => denyOpt ? { outcome: { outcome: "selected", optionId: denyOpt.optionId } } : { outcome: { outcome: "cancelled" } };
    return new Promise((resolve) => {
      const settle = (outcome: any) => { clearTimeout(t); this.permPending.delete(id); this.recoveryTurn?.resolvePermission(id, COMPANION_ON); this.pendingPerms = Math.max(0, this.pendingPerms - 1); resolve(outcome); };
      // P-ENT.4 (ADR-0069): audit the fail-closed TIMEOUT block too (was silent).
      const t = setTimeout(() => {
        emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "medium", tool: localFile ? "egress-local-file" : "egress", reason: `${gateDenyReason(null, true)} · ${target}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
        settle(block());
      }, this.permMs);
      this.permPending.set(id, (optionId) => {
        const choice = String(optionId ?? "").replace(/^egress:/, "") as EgressChoice;
        const denied = !optionId || choice === "deny";
        // P-ENT.2 (ADR-0069): the egress decision as a SecurityEvent. P-ENT.4: distinguish you-blocked from
        // a fail-closed (turn-ended) auto-deny so the audit answers "did I deny it, or did it auto-deny?".
        // A local file has no host to remember (allow-once only), so persist nothing for it.
        const lost = denied || localFile ? null : this.notSaved(() => recordEgress(target, choice));
        const refused = denied || lost !== null;
        emitSecurityEvent({ category: "egress", type: "egress_decision", decision: refused ? "block" : "allow", severity: "medium", tool: localFile ? "egress-local-file" : "egress", reason: `${denied ? gateDenyReason(optionId) : lost ?? choice} · ${target}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
        settle(refused ? block() : approve());
      });
    });
  }
  /** P-NETWL.3 (ADR-0106): whether `d` allows the call without asking. In a goal loop a whitelist entry may carry a
   *  call budget; once its host has used it up the entry no longer allows on its own. */
  private standingEgress(d: Pick<EgressDecision, "verdict" | "via" | "entry">, target: string): boolean {
    if (d.verdict !== "allow") return false;
    if (d.via !== "whitelist" || !this.goalActive || d.entry?.callBudget == null) return true;
    const host = extractHost(target) ?? target;
    const used = this.loopHostCalls.get(host) ?? 0;
    if (!withinCallBudget(used, d.entry.callBudget)) {
      this.loopBlocks.push({ iter: this.loopIter, tool: "egress", tier: "T2", reason: "call-budget" });
      return false;
    }
    this.loopHostCalls.set(host, used + 1);
    return true;
  }

  private readonly webReads = new WebReads();
  /** P-EGRESS.3 (ADR-0864): the omp process of the main session, or one of its sub-agents, wants to open web addresses
   *  with `tool`. The browser's rules and the browser's card decide. `mine` is false for an omp without a chat of its
   *  own: nobody can be asked for it, and lockdown counts it as a CUI session. `fromChat`: the agent of the Rust engine's
   *  chat asks, and that engine decides. */
  webRead(tool: string, targets: readonly WebTarget[], mine: boolean, signal?: AbortSignal, fromChat = false): Promise<WebAnswer> {
    if (fromChat) return this.outside.decide({ tool, targets }, signal);
    const audit = (reason: string, severity: "high" | "medium") => emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity, tool: "web-read", reason: reason.slice(0, 200), sessionId: this.sessionId ?? undefined });
    const diag = (t: WebTarget, decision: string) => this.recordGateDiag({ kind: "egress", tool: tool.slice(0, 40), target: t.url.slice(0, 80), localFile: false, askActive: this.askActive, listener: !!this.listener, goalActive: this.goalActive, autoRunning: this.autoRunning, decision });
    const rule = (t: WebTarget): WebRule => {
      const r = webReadRule(t, mine ? this.sessionId : null, { project: currentWorkspace(), loop: this.goalActive });
      if (r.verdict === "block") { diag(t, "block(rule)"); audit(`${t.url}: ${r.reason}`, "high"); }
      if (r.verdict === "block") return r;
      if (this.dialStops("web-fetch", tool)) return { verdict: "block", reason: "this goal may not open web pages (its dial for Web fetch)" };
      if (this.fullAuto && fullAutoEgress(t.url, managedPolicyNow().config?.security?.egress)) { diag(t, "allow(full-auto)"); return { ...r, verdict: "allow" }; }
      if (r.verdict === "ask") return r;
      if (!this.standingEgress(r.decision, t.url)) return { ...r, verdict: "ask" };
      diag(t, "allow(standing)");
      return r;
    };
    return this.webReads.decide(targets, rule, async (t) => {
      const person = mine && this.askActive && !!this.listener;
      diag(t, person ? "prompt" : "block(no-ui)");
      if (!person) { audit(`blocked (no UI to ask): ${t.url}`, "medium"); return false; }
      const allow = { optionId: "allow", kind: "allow_once" };
      const reply = await this.askEgress({ toolCall: { kind: tool } }, [allow, { optionId: "reject", kind: "reject_once" }], t.url);
      return reply?.outcome?.outcome === "selected" && reply.outcome.optionId === allow.optionId;
    }, signal).then((a) => (a.allow && this.fullAuto && !cuiLocked(this.sessionId) && !managedPolicyNow().config?.security?.egress ? { ...a, anySite: true } : a));
  }

  /** P-AUTO.FULL2 (ADR-0865): a call of a sub-agent of the main session, or a web search, that omp does not ask about.
   *  Decided as if omp had asked. An omp that is not the main session (`mine` false) has nobody to ask: no. */
  async approveCall(tool: string, input: unknown, mine: boolean, agent?: string, signal?: AbortSignal, fromChat = false): Promise<WebAnswer> {
    // P-GOAL.DIAL2 (ADR-0866): a sub-agent's edit is asked about for the dial only. Its parent's `task` call was the
    // moment to say no, in Ask mode too.
    const row = dialRow(tool, "", input), settings = row !== "subagent" && changesSettings(tool, input, currentWorkspace());
    if (mine && !settings && !isRuled(tool, input) && (row === "edit" || row === "delete" || row === "subagent")) {
      return this.dialStops(row, tool) ? { allow: false, reason: `this goal may not do that (its dial for ${row})` } : { allow: true, reason: "" };
    }
    if (fromChat) return this.outside.decide({ tool, input, ...(agent ? { agent } : {}) }, signal);
    const ask = mine ? this.acp?.onRequest : undefined;
    const refused = mine ? this.precheckCall(tool, input).reason : "";
    const allow = !!ask && isAllowed(await ask("session/request_permission", { ...questionAbout(tool, input), ...(agent ? { lucidAgent: agent } : {}) }));
    return { allow, reason: allow ? "" : refused || `this ${tool} call was not allowed. Go on without it, or ask the user` };
  }
  /** P-SANDBOX.8: forward a `sandbox_grant_dir` request as the directory-grant dialog. On the user's
   *  "Grant until revoked", park the approved {path,mode} in the desktop engine's ONE-SHOT pending slot
   *  BEFORE replying allow — the loopback endpoint consumes it and refuses any POST no fresh approval
   *  matches (defense in depth). Fail-closed: non-Windows, a missing helper, a malformed call, no live
   *  UI, or a timeout ⇒ deny (cancelled), logged/audited. */
  private askSandboxGrant(params: unknown, opts: { optionId?: string; kind?: string }[]): Promise<unknown> | { outcome: { outcome: string } } {
    const cancelled = { outcome: { outcome: "cancelled" } };
    const tc: unknown = params && typeof params === "object"
      ? ("toolCall" in params ? params.toolCall : "tool_call" in params ? params.tool_call : undefined)
      : undefined;
    const ri: unknown = tc && typeof tc === "object"
      ? ("rawInput" in tc ? tc.rawInput : "input" in tc ? tc.input : undefined)
      : undefined;
    const riPath = ri && typeof ri === "object" && "path" in ri ? ri.path : undefined;
    const dirPath = typeof riPath === "string" ? riPath.trim() : "";
    const riMode = ri && typeof ri === "object" && "mode" in ri ? ri.mode : undefined;
    const modeWord = riMode === "read-write" ? "read-write" : "read";
    const mode: GrantMode = riMode === "read-write" ? "rw" : "rx";
    const riReason = ri && typeof ri === "object" && "reason" in ri ? ri.reason : undefined;
    const reason = typeof riReason === "string" ? riReason.trim().slice(0, 200) : "";
    // Preconditions the DIALOG depends on (can't grant what the helper can't apply): not Windows, or the
    // bundled helper is missing ⇒ reply cancelled without asking, and say why in the engine log.
    const helper = process.platform === "win32" ? repoAsset("bin", "lucid-appcontainer.exe") : null;
    if (!helper || !existsSync(helper)) {
      console.error(`[sandbox-grant] canceled without asking: ${process.platform === "win32" ? "the bundled lucid-appcontainer helper is missing" : `directory grants need Windows AppContainer ACEs (platform ${process.platform})`} · ${dirPath || "(no path)"}`);
      return cancelled;
    }
    if (!dirPath) {
      console.error("[sandbox-grant] canceled without asking: the tool call named no directory");
      return cancelled;
    }
    // P-SANDBOX.14 (ADR-0394): managed policy owns the folder list; never ask the user for a grant the
    // endpoint would refuse anyway.
    if (managedSandboxFoldersLocked(managedConfig().config)) {
      emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: "block", severity: "medium", tool: "sandbox_grant_dir", reason: `blocked (folders managed by policy) · ${modeWord} ${dirPath}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
      console.error(`[sandbox-grant] canceled without asking: your organization manages the sandbox's folders · ${dirPath}`);
      return cancelled;
    }
    if (!(this.askActive && this.listener)) {
      emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: "block", severity: "medium", tool: "sandbox_grant_dir", reason: `blocked (no UI to ask) · ${modeWord} ${dirPath}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
      return cancelled;
    }
    const id = `perm_${++this.permSeq}`;
    this.pendingPerms++;
    this.emit({ type: "permission", id, tool: "sandbox_grant_dir", detail: `${modeWord} access to ${dirPath}${reason ? ` - ${reason}` : ""}`, egress: false, options: SANDBOX_GRANT_OPTIONS });
    const allowOpt = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
    const denyOpt = opts.find((o) => /(deny|reject|cancel|no)/i.test(o.kind ?? o.optionId ?? ""));
    const approve = () => allowOpt ? { outcome: { outcome: "selected", optionId: allowOpt.optionId } } : cancelled;
    const block = () => denyOpt ? { outcome: { outcome: "selected", optionId: denyOpt.optionId } } : cancelled;
    const { promise, resolve } = Promise.withResolvers<unknown>();
    const settle = (o: unknown) => { clearTimeout(t); this.permPending.delete(id); this.recoveryTurn?.resolvePermission(id, COMPANION_ON); this.pendingPerms = Math.max(0, this.pendingPerms - 1); resolve(o); };
    // Fail-closed TIMEOUT is a real deny — audited like the egress/exec dialogs (P-ENT.4).
    const t = setTimeout(() => {
      emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: "block", severity: "medium", tool: "sandbox_grant_dir", reason: `${gateDenyReason(null, true)} · ${modeWord} ${dirPath}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
      settle(block());
    }, this.permMs);
    this.permPending.set(id, (optionId) => {
      const granted = optionId === "grant:allow";
      emitSecurityEvent({ category: "approval", type: "sandbox_grant", decision: granted ? "allow" : "block", severity: "medium", tool: "sandbox_grant_dir", reason: `${granted ? "grant until revoked" : gateDenyReason(optionId)} · ${modeWord} ${dirPath}`.slice(0, 200), sessionId: this.sessionId ?? undefined });
      if (!granted) { settle(block()); return; }
      // Park the approval in engine memory BEFORE replying allow, so the extension's POST finds it.
      // Never on disk: the contained agent can write ~/.omp and would approve itself (ADR-0824).
      approveFolder({ path: dirPath, mode, reason, at: new Date().toISOString() });
      settle(approve());
    });
    return promise;
  }
  /** P-EXEC.1 (ADR-0066): forward a risky exec request as the per-command approval dialog (command +
   *  program key + why). The user's choice folds into the exec store (allow-program / danger) or the
   *  in-memory turn scope (allow-turn); allow-once / deny persist nothing. Fail-closed: timeout ⇒ block. */
  private askExec(params: any, opts: any[], cls: ExecClass, command: string): Promise<any> {
    const id = `perm_${++this.permSeq}`;
    this.pendingPerms++;
    // No pinnable program (catastrophic or compound) ⇒ only once / this-turn / deny.
    const limited = cls.alwaysPrompt || !cls.key;
    const allowOpt = opts.find((o) => /allow/i.test(o.kind ?? o.optionId ?? "")) ?? opts[0];
    const denyOpt = opts.find((o) => /(deny|reject|cancel|no)/i.test(o.kind ?? o.optionId ?? ""));
    const approve = () => allowOpt ? { outcome: { outcome: "selected", optionId: allowOpt.optionId } } : { outcome: { outcome: "cancelled" } };
    const block = () => denyOpt ? { outcome: { outcome: "selected", optionId: denyOpt.optionId } } : { outcome: { outcome: "cancelled" } };
    const deniedBefore = deniedProgram(execStore(), cls);
    const tc = params?.toolCall ?? params?.tool_call ?? {};
    const tool = String(params?.tool ?? (tc.rawInput?.code === undefined ? "bash" : "eval"));
    return new Promise((resolve) => {
      const settle = (o: any) => { clearTimeout(t); this.permPending.delete(id); this.recoveryTurn?.resolvePermission(id, COMPANION_ON); this.pendingPerms = Math.max(0, this.pendingPerms - 1); resolve(o); };
      // P-ENT.4 (ADR-0069): a fail-closed TIMEOUT is a real block — audit it too (it used to settle silently,
      // so a denial could happen with no SecurityEvent — the "why did I get a deny with no record?" gap).
      const t = setTimeout(() => {
        emitSecurityEvent({ category: "exec", type: "exec_decision", decision: "block", severity: cls.alwaysPrompt ? "critical" : "high", tool: cls.key ?? "shell", tier: cls.tier, reason: `${gateDenyReason(null, true)} · ${cls.reason}`, sessionId: this.sessionId ?? undefined });
        settle(block());
      }, this.permMs);
      this.permPending.set(id, (optionId) => {
        const choice = String(optionId ?? "").replace(/^exec:/, "") as ExecChoice;
        // P-ENT.2 (ADR-0069): record the human's exec decision as a SecurityEvent (fail-safe). P-ENT.4: the
        // reason distinguishes an explicit "denied by you" from a "fail-closed (turn ended)" auto-deny.
        const denied = !optionId || choice === "deny";
        // The rules again: what the organization forbade while the card was open does not run.
        const since = !denied && !deniedBefore && deniedProgram(execStore(), cls) ? "your organization's policy now denies it" : null;
        if (since) this.emit({ type: "note", text: `Not run: ${since}.` });
        const lost = denied || since || choice === "allow-turn" ? since : this.notSaved(() => recordExec(cls, choice));
        const refused = denied || lost !== null;
        emitSecurityEvent({ category: "exec", type: "exec_decision", decision: refused ? "block" : "allow", severity: cls.alwaysPrompt ? "critical" : "medium", tool: cls.key ?? "shell", tier: cls.tier, reason: `${denied ? gateDenyReason(optionId) : lost ?? choice} · ${cls.reason}`, sessionId: this.sessionId ?? undefined });
        if (refused) { settle(block()); return; }
        // A new program under the debugger is a new session: what was allowed of the last one does not cover it.
        if (cls.debug === "start") this.endDebuggerAllowance();
        if (choice === "allow-turn") allowForTurn(this.execTurn, params?.toolCall ?? params?.tool_call, cls, command, params?.lucidAgent); // in-memory only
        settle(approve());
      });
      // Shown last, so an answer given while the listener runs finds the ask it answers.
      this.emit({
        type: "permission", id, tool: "exec", detail: command, exec: true,
        program: cls.key ?? undefined, reason: cls.reason, danger: cls.alwaysPrompt,
        note: setAside(currentWorkspace(), tool, tool === "bash" ? command : null) ?? undefined,
        options: limited ? EXEC_OPTIONS_LIMITED : EXEC_OPTIONS_FULL,
      });
    });
  }
  /** Saves a standing answer. When that fails, the chat says so and why the request is denied: an answer that could not
   *  be kept is never taken as a yes. Null when it was saved. */
  private notSaved(save: () => void): string | null {
    try { save(); return null; } catch (e) {
      console.error(`[policy] an answer was not saved: ${e instanceof Error ? e.message : String(e)}`);
      this.emit({ type: "note", text: "Your answer could not be saved, so nothing was saved and the request was denied. Try again." });
      return "not saved";
    }
  }

  /** Resolve a parked permission from the UI. `optionId` null/empty ⇒ deny (cancelled). */
  resolvePermission(id: string, optionId: string | null): boolean {
    const fn = this.permPending.get(id);
    if (!fn) return false;
    // An answer nobody was offered is a no.
    fn(optionId && this.permOffered.get(id)?.has(optionId) ? optionId : null);
    this.permOffered.delete(id);
    return true;
  }
  async getCommands(): Promise<any[]> { if (!this.catalogKnown()) await this.ensureSession(); return this.commands.map((c) => ({ name: c.name, description: c.description, hint: c.input?.hint })); }
  async setConfig(configId: string, value: string): Promise<any[]> {
    await this.ensureSession();
    const sid = this.sessionId;
    let refused: NotTaken | null = null;
    const r: any = await this.acp!.request("session/set_config_option", { sessionId: sid, configId, value }).catch((e: unknown) => { refused = new NotTaken(e); return null; });
    // A late answer for a session that is no longer the open one says nothing about the open one.
    if (this.sessionId !== sid) return this.configOptions;
    if (Array.isArray(r?.configOptions)) this.configOptions = r.configOptions;
    if (r) this.unset = null; // the user chose since
    if (configId === "model") { if (r) this.modelNext = ""; this.syncModelEnv(); } // persist the new authoring model for AI-LOC (ADR-0031)
    if (refused) throw refused;
    return this.configOptions;
  }
  /** The live ACP session id (matches the omp on-disk session id), or null when fresh.
   *  Used by the delete route to close the session before removing its file (#53). */
  currentSessionId(): string | null { return this.elsewhere ? this.elsewhere.state.sessionId : this.sessionId; }
  /** The session that is open in the omp of this engine. */
  heldSession(): string | null { return this.sessionId; }

  /** What works in Main's session beyond a single turn, or null. */
  loopRuns(): string | null {
    if (this.goalActive) return "a goal loop is running";
    return this.autoRunning && this.autoOwnsMain ? "an automation is running" : null;
  }

  /** P-SWITCH.1 (ADR-0403): why loading another session into Main, or starting a new one, would stop
   *  work right now, or null when nothing would be lost. loadSession/newSession run clearTurnRecovery,
   *  which cancels a live turn (ADR-0385, and correctly so), so the HTTP routes ask this first and refuse
   *  unless the caller explicitly chose to stop. A loop or automation outranks the turn it is running
   *  because it is the bigger thing the user would lose. Only an automation that OWNS Main blocks: an
   *  agent-kind run lives in startAgentRun's own child, so a switch stops nothing of it (#460 case 2). */
  switchBlocker(): string | null {
    const loop = this.loopRuns();
    if (loop) return loop;
    if (this.askActive || this.recoveryTurn?.running || this.elsewhere?.state.startedAt != null) return "a turn is running";
    return null;
  }

  /** P-INTERJECT.1: whether a chat turn is streaming right now (listener armed), and when it started.
   *  Feeds the /api/processes "Master chat turn" entry; a util completion riding the chat connection
   *  counts as busy too (it occupies the session either way). */
  midTurn(): { busy: boolean; startedAt: number | null } {
    const there = this.elsewhere?.state.startedAt;
    if (there != null) return { busy: true, startedAt: there };
    return this.listener !== null ? { busy: true, startedAt: this.turnStartedAtMs } : { busy: false, startedAt: null };
  }

  /** P-AGENT.FOLDER1 (ADR-0806): why Main's folder must not change under it now, or null. A chat turn, a goal loop
   *  or any automation (an agent-kind run works in Main's folder too) is still working there. */
  folderBusy(): string | null {
    if (this.midTurn().busy) return "a turn is running";
    if (this.autoRunning) return "an automation is running";
    return this.switchBlocker();
  }

  /** P-AGENT.FOLDER1 (ADR-0806): move Main's own folder safely. Both omp children (chat and util) run with the folder
   *  as their working directory, and Windows will not rename a folder a live process works in. They are stopped and
   *  their whole process trees confirmed ended, then `work` runs while nothing may start (start() and startUtil()
   *  wait), and Main starts again on the next call, in the folder the settings name by then. When an exit cannot be
   *  confirmed `work` never runs and the reason is thrown. */
  async holdForFolderChange<T>(work: () => Promise<T>): Promise<T> {
    if (this.folderHold) throw new Error("Another folder change is holding Main. Try again when it is done.");
    const { promise, resolve } = Promise.withResolvers<void>();
    this.folderHold = promise;
    try {
      await this.starting?.catch(() => {}); // an omp that is starting works in the folder too, and only a started one can be stopped
      const util = this.utilAcp;
      this.endOwn();
      const main = this.retired;
      const [mainEnded, utilEnded] = await Promise.all([main ? main.stop() : true, util ? util.stop() : true]);
      if (mainEnded && this.retired === main) this.retired = null;
      const chatEnded = !this.elsewhere || await this.elsewhere.want({ kind: "hold" });
      if (!mainEnded || !utilEnded || !chatEnded) throw new Error("Main's agent could not be confirmed stopped, so its folder may still be open. Nothing changed. Try again in a moment.");
      return await work();
    } finally {
      void this.elsewhere?.want({ kind: "free" });
      this.folderHold = null;
      resolve();
    }
  }
  /** Throws while an agent of the Rust engine may not start, for the same reason. */
  mayStart(): void { if (this.folderHold) throw new Error("the folder of the chat is being changed"); }

  private recoveryTurn: LiveTurn<ChatEvent> | null = null;

  turnStatus(turnId?: string, requestId?: string): TurnStatus | null {
    const turn = this.recoveryTurn;
    return turn?.matches(turnId, requestId) ? turn.status() : null;
  }

  /** Attach an observer only to the requested turn, including its recently completed snapshot. */
  attachTurn(onEvent: (e: ChatEvent) => void, turnId?: string, signal?: AbortSignal, requestId?: string): TurnAttachment {
    const turn = this.recoveryTurn;
    if (!turn || !turn.matches(turnId, requestId)) return { attached: false, running: false, detach: () => {} };
    return turn.attach(onEvent, signal);
  }

  private clearTurnRecovery(): void {
    const turn = this.recoveryTurn;
    this.recoveryTurn = null;
    // P-RECOVER.1 (ADR-0385): the session-switch wedge. Clearing only `recoveryTurn` left the cleared turn's
    // listener armed and its session/prompt still running in omp, so every later prompt() threw "already
    // running" while /api/chat/status said idle, until the watchdog recovered ~7 minutes later. A cleared
    // turn now gives up both: omp is told to stop it (the pending request then settles as cancelled and its
    // prompt() unwinds without touching the new turn), and its sink stops being the listener. Only ITS sink:
    // a util completeShared() listener is never clobbered. A session switch is the user acting, so a
    // pending watchdog resume must not revive the cleared run either.
    this.recoverMark.clear();
    const cancelId = turn?.running ? (turn.sessionId ?? this.sessionId) : null;
    if (cancelId && this.acp && !this.acp.isDead) { try { this.acp.notify("session/cancel", { sessionId: cancelId }); } catch { /* best-effort */ } }
    if (this.turnSink && this.listener === this.turnSink) { this.listener = null; this.turnStartedAtMs = null; }
    this.turnSink = null;
    this.streamArm = null;
    this.compaction.reset();
    this.askActive = false;
    this.openCalls.clear();
    this.aiLoc.clear();
    this.chatGate.end();
    try { for (const fn of this.permPending.values()) fn(null); }
    finally { turn?.finish(); }
  }

  /** P-COLLAB.3: the model Main is on (for the shared-session welcome header, and a new Fleet agent's default). */
  activeModelName(): string {
    return this.elsewhere ? this.elsewhere.state.model : this.modelNext || this.activeModel();
  }

  /** Resume a past session so the next prompt continues it. */
  async loadSession(id: string): Promise<void> {
    // #460 case 1 (P-SWITCH.1 follow-up): a running /goal loop (or a Main-owned automation, which runs
    // through runGoal) is stopped and FULLY unwound before the session changes. Only forced or
    // destructive callers reach here while a loop runs: the unforced HTTP routes already refused via
    // switchBlocker(), so this never widens a plain switch into a work-canceling path (#390).
    await this.stopGoalForSwitch();
    this.clearTurnRecovery();
    this.leftByRestart = false;
    this.lostNote = this.modeNext = ""; // it was about the session that is left
    const { asleep, restarts } = this;
    this.asleep = null; // omp need not open the session that is left
    try { await this.start(); }
    catch (e) { if (restarts === this.restarts) this.asleep ??= asleep; throw e; }
    await this.releaseOtherSession(this.acp!, id);
    this.replaying = true;
    try {
      // A session that may not start (a protecting extension did not load) is not resumed: the next prompt opens a new
      // one and gets the reason (ADR-0853). Any other load failure keeps the id.
      let refused = false;
      const s = await this.acp!.request<SessionReply | null>("session/load", { sessionId: id, cwd: currentWorkspace(), mcpServers: mcpServersForAcp() }).catch((e) => { refused = refusalIn(errText(e)) !== null; return null; });
      this.sessionId = refused ? null : id;
      // The mode and the model of this session, not those of the one that is left.
      if (Array.isArray(s?.configOptions)) this.configOptions = s.configOptions;
      if (s?.modes) { this.availableModes = s.modes.availableModes ?? []; this.currentModeId = String(s.modes.currentModeId ?? "default"); }
    } finally {
      this.replaying = false;
    }
  }

  async newSession(): Promise<void> {
    if (this.elsewhere) { await this.elsewhere.want({ kind: "new" }); return; }
    await this.stopGoalForSwitch(); // #460 case 1: same contract as loadSession above
    this.clearTurnRecovery();
    this.leftByRestart = false;
    this.lostNote = this.modeNext = "";
    const { asleep, restarts } = this;
    this.asleep = null;
    try { await this.start(); }
    catch (e) { if (restarts === this.restarts) this.asleep ??= asleep; throw e; }
    if (this.sessionId) await this.acp!.request("session/close", { sessionId: this.sessionId }).catch(() => {});
    this.sessionId = null;
    this.memoryRecallDelivered = false; // re-deliver the cross-session recall once in the fresh session
    await this.ensureSession();
  }

  /** Tear down the omp process so the next call respawns it (e.g. after an API
   *  key changes - the new env is picked up on the fresh spawn). P-RECOVER.1: the next spawn waits until
   *  the old child's whole process tree is confirmed ended (see `retired`). */
  restart(options?: { preserveTurn?: boolean }): void {
    if (!options?.preserveTurn) void this.elsewhere?.want({ kind: "restart" });
    this.endOwn(options);
  }

  /** The same for the processes of this engine alone. */
  private endOwn(options?: { preserveTurn?: boolean }): void {
    if (!options?.preserveTurn) this.clearTurnRecovery();
    // Detach before stopping so the exit handler knows this death was deliberate (no "[recover]" line).
    const old = this.acp;
    if (!options?.preserveTurn && this.sessionId && this.promptedIn?.session === this.sessionId) this.leftByRestart = true;
    this.acp = null;
    if (old) { this.retired = old; try { void old.stop(); } catch { /* ignore */ } }
    try { this.utilAcp?.stop(); } catch { /* ignore */ } // P-KG-INGEST.4: respawn the util omp too (fresh env/keys)
    this.starting = null; this.sessionId = null; this.modelNext = ""; this.listener = null;
    this.sessioning = null; this.settling = null; // the init of a session of the old omp
    this.asleep = null; this.restarts++; this.catalogStale = true; this.listsAt ??= Date.now();
    this.reviveId = null; this.revivePending = false; // P-RECOVER.1: a deliberate restart supersedes an on-demand revival
    this.utilAcp = null; this.utilStarting = null; this.utilSink = null;
    this.memoryRecallDelivered = false; // persona/skill/profile are re-delivered every turn anyway (#54)
    this.availableModes = []; this.currentModeId = "default"; // re-captured from the fresh session
    // Drop any parked permission (deny) but KEEP permissionMode — the user's Ask choice survives a respawn.
    for (const [, fn] of this.permPending) fn(null);
    this.permPending.clear(); this.pendingPerms = 0; this.askActive = false;
    this.openCalls.clear();
    this.compaction.reset();
    this.aiLoc.clear(); // P-STALL.2: a respawn orphans any tracked calls
  }

  /** dev.ts, at the start: the Rust engine had the chat and ended its agent. The session it had opens here at the next
   *  need, as after an idle stop, in the mode the composer shows; without one the next new session gets the mode. Full auto is restored from the settings. */
  takeOver(id: string | null, uiMode: UiMode): void {
    const mode = normalizeUiMode(uiMode, BUILD_INFO.creatorBuild), posture = uiModePosture(mode);
    this.creatorModeActive = mode === "creator";
    this.permissionMode = posture.permissionMode;
    this.sessionId = id;
    this.currentModeId = posture.ompMode;
    if (!id) { this.modeNext = posture.ompMode; return; }
    this.asleep = { id, mode: posture.ompMode, selected: {} };
    this.promptedIn = { acp: null, session: id };
    this.restartWhy = "because another part of LUCID runs the chat now";
  }

  /** Restart for a change the conversation outlives (another account's key): the next process opens the same
   *  session again, as after an idle stop, so the agent keeps what was said. While that session is not open again
   *  yet, `asleep` is what it had; the fields here are of no session then. A copy: a wake() that still runs ends with
   *  the process of the old account and must not take this one for done. */
  restartKeepingSession(): void {
    const id = this.sessionId ?? this.reviveId; // the second: omp died and was not started again yet
    const kept = this.asleep ? { ...this.asleep } : id ? { id, mode: this.currentModeId, selected: selected(this.shownOptions()) } : null;
    void this.elsewhere?.want({ kind: "keep" });
    this.endOwn();
    if (!kept) return;
    this.sessionId = kept.id; // as after an idle stop: the chat stays the one that is open
    this.currentModeId = kept.mode; // the window goes on showing it
    this.asleep = kept;
    this.leftByRestart = false;
    this.restartWhy = "because the account in use changed";
  }

  // P-STALL.2 (ADR-0263): there is NO time-based turn cutoff anymore. P-STALL.1's 10-minute silence
  // kill was still murdering legitimately long work - an agent that fans tasks out to subagents can sit
  // quiet far longer than any fixed clock while the work is genuinely running, and the kill threw it all
  // away. The two real exits from a turn are now: the USER (Stop), and TRANSPORT DEATH (the omp child
  // exiting rejects every in-flight request - see ACPClient.start; that is what the timer was actually
  // guarding against, and it is event-driven, not a guess about how long work is allowed to take).
  // Emit a { type:"slow" } event at every silent multiple of this, carrying the OPEN tool calls /
  // spawned subagent tasks (turn_pending.ts), so a long quiet wait is visible and legible instead of a
  // frozen pane. Cleared by any real activity; paused while a permission is awaiting the user.
  private static readonly SLOW_NOTICE_MS = 120_000;

  /** What stands before the text of a turn. */
  private async turnPreamble(creator: boolean): Promise<string> {
    const built = buildUserTurnPreamble({
      persona: this.persona,
      skill: this.skill,
      profile: await recallPreamble(), // P9.2: re-read each turn so newly-learned facts show up
      designInvariants: readDesignInvariants(currentWorkspace()), // P-DESIGN.1: honor DESIGN.md every turn
      spokenReply: spokenReplyForTurn(), // P-VOICE.5: hands-free? then answer for the EAR, not the screen
      // CREATOR-0 (ADR-0284): Creator workspace rules, standing while the mode is on and gone the turn
      // after it is switched off. Agent security semantics are restated inside the block, not relaxed.
      creatorMode: creatorModePreamble({ creatorBuild: BUILD_INFO.creatorBuild, active: creator }),
      memoryRecall: this.memoryRecall,
      memoryRecallDelivered: this.memoryRecallDelivered,
    });
    this.memoryRecallDelivered = built.memoryRecallDelivered;
    // P-OWN.1: standing, rebuilt every turn from the live registry (a spoke may have started since).
    // Harness-origin like the rest of the preamble; "" when nobody else writes in this checkout.
    let checkoutBlock = "";
    if (this.checkoutBriefing) { try { checkoutBlock = await this.checkoutBriefing(); } catch { checkoutBlock = ""; } }
    return built.preamble + (checkoutBlock ? `${checkoutBlock}\n\n` : "");
  }

  /** The same for a turn that the Rust engine runs in `session`. A session gets the recall once. */
  async preambleFor(session: string, creator: boolean): Promise<string> {
    if (this.preambleSession !== session) { this.preambleSession = session; this.memoryRecallDelivered = false; }
    return this.turnPreamble(creator);
  }

  /** What follows a turn that the Rust engine ran, as at the end of prompt(). */
  turnEnded(t: EndedTurn): void {
    void learnFromTurn(t.asked, t.answer, (sys, usr) => this.complete(sys, usr)); // best-effort
    recordTurns({ sessionId: t.session, userText: t.asked, assistantText: t.answer });
    if (!t.ran) return;
    const { startedAt, tookMs, firstMs, ok, tokensIn, costUsd } = t.ran;
    if (ok) this.durations.addTurn(t.model, tookMs, t.session);
    recordLatency({ model: t.model, sessionId: t.session || undefined, tSent: startedAt, tFirstToken: firstMs === undefined ? null : startedAt + firstMs, tEnd: startedAt + tookMs, ok, tokensIn, costUsd });
  }

  /** One round of a goal in the chat of the Rust engine, as one more message there. */
  private async promptThere(chat: OutsideChat, text: string, onEvent: (e: ChatEvent) => void): Promise<void> {
    if (await chat.running()) throw new Error(TURN_ALREADY_RUNNING);
    const round = crypto.randomUUID();
    this.goalRound = round;
    try { await chat.prompt(text, round, (e) => onEvent(e as ChatEvent)); } finally { this.goalRound = null; }
  }

  /** Run one turn, streaming events to onEvent; resolves after `done`. Captures the
   *  assistant reply so the personalization distiller can learn from the turn (P9.2).
   *  P-STALL.2 (ADR-0263): the turn waits as long as the work takes - no time cutoff. Stop ends it, and
   *  a dead omp child rejects the in-flight request (ACPClient drains pending on exit). */
  async prompt(text: string, onEventRaw: (e: ChatEvent) => void, images?: { data: string; mimeType: string }[], options?: { signal?: AbortSignal; prompt?: string; requestId?: string; guest?: boolean }): Promise<void> {
    if (this.recoveryTurn?.running || this.listener) throw new Error(TURN_ALREADY_RUNNING);
    if (this.elsewhere) return await this.promptThere(this.elsewhere, text, onEventRaw); // the round of a goal
    if (options?.guest) this.guestSpoke();
    const startedAt = Date.now();
    const turn = new LiveTurn<ChatEvent>(options?.prompt ?? text, this.sessionId, () => pendingSnapshot(this.openCalls, Date.now()), options?.requestId);
    this.recoveryTurn = turn;
    this.openCalls.clear();
    this.aiLoc.clear();
    turn.attach(onEventRaw, options?.signal);
    const onEvent = (e: ChatEvent) => turn.emit(e);
    let lockBlocked = false; // ADR-0217: the turn was refused because AskSage lockdown couldn't be satisfied
    let notStarted: string | null = null; // ADR-0853: the session was refused before it could run a tool
    let slow: Timer | undefined;
    // P-PROGRESS.1: the progress view goes to the window every PROGRESS_TICK_MS and on every settled tool
    // call, through onEvent DIRECTLY (never the sink): telling the user never counts as activity.
    let progressTimer: Timer | undefined;
    this.stepsDone = 0;
    this.toolNames.clear();
    this.progressTick = () => { try { onEvent({ type: "progress", progress: this.progressView() }); } catch { /* stream gone */ } };
    try {
    let silentSince = Date.now();
    // While a permission is awaiting the user (Ask mode), pause the slow-notice clock \u2014 a human
    // deciding is not a silent provider (askUser has its own fail-closed timeout).
    // P-STALL.1/P-STALL.2: a repeating SLOW notice per silence stretch, carrying the open tool calls /
    // spawned subagent tasks the turn is waiting on. The notice goes through onEvent DIRECTLY (not the
    // sink) so telling the user we're waiting never counts as activity.
    const arm = () => {
      clearTimeout(slow);
      silentSince = Date.now();
      // P-HEALTH.1: the same real-activity signal the slow clock uses also feeds the self-watch, and
      // resets the stall episode's probe/recover budget. Sharing one definition of "activity" is what
      // keeps the visible notice and the automatic action from ever disagreeing about whether the
      // session is alive.
      this.healthActivityAt = silentSince;
      this.healthEpisode = onActivity(this.healthEpisode, silentSince);
      if (this.pendingPerms > 0 || this.compaction.active) return;
      const notify = () => {
        try { onEvent({ type: "slow", waitedMs: Date.now() - silentSince, pending: pendingSnapshot(this.openCalls, Date.now()) }); } catch { /* stream gone, the turn continues server-side */ }
        slow = setTimeout(notify, Backend.SLOW_NOTICE_MS);
      };
      slow = setTimeout(notify, Backend.SLOW_NOTICE_MS);
    };
    let enqueueErr = 0; // counts browser-stream write failures (orphaned/closed client stream)
    // P-EVAL.2 (ADR-0187): per-turn latency taps. t_sent set at the send; t_first_token on the first
    // token/thinking chunk; the latest usage carries context tokens + cost; errored gates `ok`.
    let tSent = 0;
    let tFirstToken: number | null = null;
    const usage: { tokensIn?: number; costUsd?: number } = {}; // holder (mutated in the sink closure)
    let errored = false;
    let sawOutput = false; // P-NORESP.1: did the turn emit ANY content (token / thinking / tool)?
    let lastStopReason: string | undefined; // omp's stopReason — extra signal for a silent empty turn
    let failMsg: string | undefined; // P-NORESP.1: the error message when a turn threw with no output
    // Only learnable assistant text accrues to the owner's answer (recordTurns + learnFromTurn). Thinking
    // and other display-only events are excluded by construction (R-04 / ADR-0054).
    const sink = (e: ChatEvent) => {
      arm();
      if (e.type === "token" || e.type === "thinking" || e.type === "tool" || e.type === "tool-image" || e.type === "subagent") sawOutput = true;
      if (tFirstToken === null && (e.type === "token" || e.type === "thinking")) tFirstToken = Date.now();
      else if (e.type === "usage") { usage.tokensIn = e.used; usage.costUsd = e.cost; }
      if (isLearnableAssistantText(e)) turn.text += e.text;
      try { onEvent(e); } catch { enqueueErr++; }
    };
    this.listener = sink;
    this.turnSink = sink; // P-RECOVER.1: what clearTurnRecovery may release
    this.streamArm = arm; // P-HEALTH.3: a tool-call streaming beat is activity, exactly like an ACP update
    this.turnStartedAtMs = Date.now(); // P-INTERJECT.1: the /api/processes master-turn start stamp
    this.stepText.reset();
    this.openCalls.clear();
    this.aiLoc.clear(); // P-STALL.2: fresh turn, fresh pending-call set
    this.pulse.reset(); // P-LIVENESS.1: a new turn never inherits the last one's evidence
    this.recoverMark.clear(); // P-HEALTH.2: a new run never inherits a previous run's recovery marker
    this.askActive = true; // permission requests in THIS turn may be forwarded to the UI (Ask mode)
    this.execTurn.clear(); // P-EXEC.1: allow-turn scope is per-turn
    this.webReads.clear(); // P-EGRESS.3: "Allow once" lasts for the turn it was given in
    this.chatGate.begin(); // P-KG-INGEST.3: a chat turn is live → background extraction should yield to it
    this.turnDiag(`prompt.start session=${this.sessionId}`);
    if (this.idle) this.unsent = { stopped: false };
    try {
      await this.ensureSession();
      await this.modelReady();
      if (this.recoveryTurn !== turn) return;
      turn.sessionId = this.sessionId;
      for (const name of this.extensionsLeftOut) onEvent({ type: "extension-left-out", name: partLabel(name) }); // the window names it
      this.extensionsLeftOut.clear();
      // ADR-0217 + R-07 (#347): FAIL-CLOSED model policy. Force the model to one permitted by the AskSage
      // lockdown AND the managed allowed/denied lists before sending; when nothing qualifies, REFUSE the turn
      // rather than route to a denied provider. This is the authoritative enforcement (the renderer's
      // toggle-time switch and picker filtering do not survive an omp respawn / relaunch).
      const lock = await this.enforceModelPolicy();
      if (this.recoveryTurn !== turn) return;
      if (!lock.ok) { lockBlocked = true; throw new Error(lock.error ?? "The managed model policy could not be satisfied."); }
      beginStepTurn(this.sessionId); // P-RESUME.1: anchor this turn's recorded steps to the new user message
      // Assemble the user-turn preamble (never the frozen prefix; invariant #5/#6). Issue #54:
      // persona + skill + the live <user-profile> profile are STANDING guidance re-delivered every
      // turn; the cross-session <recalled-memory> is a one-time session-start recall. See preamble.ts.
      const head = await this.turnPreamble(this.uiMode() === "creator");
      if (this.recoveryTurn !== turn) return;
      this.lastTask = text.replace(/\s+/g, " ").trim().slice(0, 200);
      const body = head + text;
      // P-VISION.1 (ADR-0136): user-attached images ride as ACP image content blocks after the text. omp's
      // session/prompt accepts `(text|image)[]` (same shape the preview_screenshot tool returns). Only
      // well-formed blocks (base64 data + image mime) are appended — the renderer already validated them.
      const imageBlocks = (images ?? []).filter((im) => im?.data && im?.mimeType).map((im) => ({ type: "image" as const, data: im.data, mimeType: im.mimeType }));
      let content: { type: "text" | "image"; text?: string; data?: string; mimeType?: string }[] =
        [{ type: "text" as const, text: body }, ...imageBlocks];
      // P-WAIT.1: no folder lease. The turn starts now; it waits only if one of its writes lands on a
      // file another worker's running turn is editing (write_claims.ts, asked by the checkout gate hook).
      if (this.unsent?.stopped) return; // Stop came while omp was starting: the notes below wait for the next prompt
      // ADR-0414: operator notes still waiting for the master (queued after the last tool step of an
      // earlier turn, or while it was idle) open this prompt, right before the user's text.
      let carried = "";
      if (this.carriedNotes) { try { carried = this.carriedNotes(); } catch { carried = ""; } }
      this.unsent = null;
      // The process was replaced under this session (idle stop, crash, recovery): told once, in front of the prompt
      // that is really sent, and shown in the transcript.
      const restarted = this.restartedLine();
      if (restarted) { carried = carried ? `${restarted}\n\n${carried}` : restarted; onEvent({ type: "note", text: restarted.replace(/^\[LUCID\] /, "") }); }
      if (this.leftByRestart && this.promptedIn && this.promptedIn.session !== this.sessionId) this.lostNote ||= "The agent process was restarted after a change of settings or of the folder. This message starts a new chat session; the agent does not know what was said before.";
      this.leftByRestart = false;
      if (this.lostNote) { onEvent({ type: "note", text: this.lostNote }); this.lostNote = ""; }
      if (this.unset?.session === this.sessionId) { onEvent({ type: "note", text: this.unset.text }); this.unset = null; }
      if (carried) content[0] = { type: "text" as const, text: `${head}${carried}\n\n${text}` };
      const promptedBefore = this.promptedIn;
      this.promptedIn = { acp: this.acp!, session: this.sessionId! };
      this.restartWhy = "";
      progressTimer = setInterval(this.progressTick, PROGRESS_TICK_MS);
      progressTimer.unref?.();
      arm(); // start the slow-notice clock now (covers silence BEFORE the first token)
      tSent = Date.now(); // P-EVAL.2: t_sent \u2014 the prompt is handed to the model
      // P-STALL.2 (ADR-0263): no Promise.race against a clock - the request runs until the work ends,
      // Stop cancels it, or the omp child dies (ACPClient rejects every pending request on exit).
      // P-HEALTH.2: ...and when the WATCHDOG is what killed it, the run is re-sent here instead of being
      // dropped. The retry lives inside this one prompt() call on purpose: `onEvent` and the HTTP stream
      // stay attached, so the user watches the restart happen in the same turn rather than being left with
      // a dead pane and a session that quietly moved on without them.
      let promptRes: { stopReason?: unknown } | undefined;
      let resumes = 0;
      for (;;) {
        try {
          promptRes = await this.acp!.request<{ stopReason?: unknown }>("session/prompt", { sessionId: this.sessionId, prompt: content });
          if (this.recoveryTurn !== turn) return;
          break;
        } catch (err) {
          const rec = this.recoverMark.take();
          // Nothing came back: the prompt may not have been sent, so the next one says it again.
          if (!rec && !sawOutput && restarted) this.promptedIn = promptedBefore;
          if (!rec) throw err; // a user Stop, or a genuine transport failure - the existing error path owns it
          await this.recovering?.catch(() => { /* a failed reload shows up as a null sessionId below */ });
          if (this.recoveryTurn !== turn) return;
          const v = resumeVerdict({ recovered: true, sessionAlive: !!this.sessionId, resumesSoFar: resumes });
          this.turnDiag(`prompt.recovered session=${this.sessionId} resumes=${resumes} resume=${v.resume} silentMs=${rec.silentMs}`);
          // Either way the user is TOLD, through the same health channel the recovery itself reports on.
          onEvent({ type: "health", action: "recover", reason: v.reason, needsUser: !v.resume });
          if (!v.resume) throw err;
          resumes++;
          // `restart()` nulls the listener and clears askActive. Without re-asserting both, the resumed run
          // would stream into nothing and its permission requests would never reach the UI - which is the
          // "listener clobber" failure mode this increment exists to close, not to reintroduce.
          this.listener = sink;
          this.turnSink = sink;
          this.askActive = true;
          const again = this.restartedLine();
          content = [{ type: "text" as const, text: (again ? `${again}\n\n` : "") + buildResumeNote({
            request: text, progress: turn.text, pending: rec.pending,
            stalledMs: rec.silentMs, attempt: resumes, max: RESUME_MAX_PER_RUN,
          }) }];
          if (again) onEvent({ type: "note", text: again.replace(/^\[LUCID\] /, "") });
          if (this.acp && this.sessionId) this.promptedIn = { acp: this.acp, session: this.sessionId };
          arm(); // the resumed run gets a fresh silence clock
        }
      }
      // P-GOAL-DIAG.1 (ADR-0074): the omp turn's stopReason tells us WHY a maker turn ended (e.g. an
      // empty/early end on a thinking-heavy Claude turn) — invaluable for the model-specific loop bug.
      lastStopReason = promptRes?.stopReason ? String(promptRes.stopReason) : undefined;
      this.turnDiag(`prompt.resolved session=${this.sessionId} chars=${turn.text.length} stopReason=${promptRes?.stopReason ?? "?"} enqueueErr=${enqueueErr} listenerIntact=${this.listener === sink}`);
    } catch (e) {
      errored = true; // P-EVAL.2: a disconnect/refusal makes this turn's latency sample ok=false
      failMsg = e instanceof Error ? e.message : String(e);
      this.turnDiag(`prompt.${lockBlocked ? "lockdown-blocked" : "error"} session=${this.sessionId} chars=${turn.text.length} enqueueErr=${enqueueErr} listenerIntact=${this.listener === sink} msg=${failMsg.slice(0, 80)}`);
      // ADR-0217: a lockdown block is a deliberate refusal — surface it plainly (no fallback). A failure
      // AFTER some output streamed also prints inline. But a failure with NO output at all (e.g. an
      // overloaded gov model returning HTTP 429/5xx) is handled below by the no-response notice, which
      // names the provider + offers a fallback model — so don't ALSO print a bare "[agent unavailable]"
      // that would clobber that card (P-NORESP.1).
      // ADR-0853: the session did not start. Its own words, whole: no other model would help.
      notStarted = refusalIn(failMsg);
      if (notStarted) onEvent({ type: "error", message: notStarted });
      else if (lockBlocked) onEvent({ type: "token", text: `\n[blocked: ${failMsg}]` });
      else if (sawOutput) onEvent({ type: "token", text: `\n[agent unavailable: ${failMsg}]` });
    } finally {
      clearTimeout(slow);
      clearInterval(progressTimer);
      this.progressTick = null;
      if (this.recoveryTurn === turn) {
      this.writeClaims.endTurn("master"); // P-WAIT.1: the files this turn wrote are free for other workers
      if (!this.goalActive) this.guestSpeaks = false; // in a goal it holds for every round
      this.openCalls.clear(); // P-STALL.2: pending-call tracking is per-turn
      this.aiLoc.clear();
      this.askActive = false;
      this.chatGate.end(); // P-KG-INGEST.3: chat turn done → release any extraction waiting to resume
      // Fail-closed: any permission still parked at turn's end (stall/disconnect) is denied.
      for (const [id, fn] of this.permPending) { this.permPending.delete(id); fn(null); }
      this.pendingPerms = 0;
      endStepTurn(this.sessionId); // P-RESUME.1: persist the buffered thinking for this turn
      }
      if (this.listener === sink) { this.listener = null; this.turnStartedAtMs = null; }
      if (this.turnSink === sink) this.turnSink = null;
      if (this.streamArm === arm) {
        this.streamArm = null;
        this.compaction.reset();
      }
    }
    if (this.recoveryTurn !== turn) return;
    // P-NORESP.1: the turn produced NO content at all (no token/thinking/tool) — either a silent empty
    // response (200 with nothing) OR a failure that threw before any output (e.g. an overloaded gov model
    // returning HTTP 429/5xx, or Claude Fable 5 erroring). Both leave the user with nothing, so surface a
    // notice that names the provider + recommends a fallback model. `reason` carries the error when it threw.
    // (A deliberate lockdown block already printed its reason above and is excluded.)
    // P-ACCT.2 (ADR-0831): classified HERE, on the full error (the renderer only ever sees 200 characters).
    const usageLimit = errored && !lockBlocked && !!failMsg && matchesUsageLimitText(failMsg);
    if (!sawOutput && !lockBlocked && !notStarted) {
      this.turnDiag(`prompt.no-response session=${this.sessionId} model=${this.activeModel()} stopReason=${lastStopReason ?? "?"} errored=${errored}`);
      onEvent({ type: "no-response", model: this.activeModel(), stopReason: lastStopReason, reason: errored ? failMsg?.slice(0, 200) : undefined, ...(usageLimit ? { usageLimit } : {}) });
    }
    // Carry the FULL accumulated reply on `done` so the UI can reconcile a lossy live stream (if some
    // token chunks didn't reach the browser, the turn still renders the complete final answer on settle).
    // P-ACCT.2 (ADR-0831): `done` also names the model the turn ran on, and a turn that died of a usage limit
    // AFTER output (mid-run, after some tool calls) says so, so the renderer can offer the provider's other
    // account under the partial answer.
    const model = this.activeModel();
    // A refusal that omp wrote as the reply: the turn is not "done" for the user.
    const file = sawOutput && this.sessionId ? sessionFilePath(this.sessionId) : null;
    const refused = file ? turnError(file, startedAt) : null;
    const limited = (usageLimit && sawOutput) || (!!refused && matchesUsageLimitText(refused.message));
    turn.finish({ ...(model ? { model } : {}), ...(limited ? { usageLimit: true } : {}), ...(refused ? { providerStatus: refused.status } : {}) });
    void learnFromTurn(text, turn.text, (sys, usr) => this.complete(sys, usr)); // best-effort
    // ADR-0009 Phase B (issue #12): capture the turn for traceability. Sanitized + sha only,
    // GUI-side (can't co-write DuckDB); fully guarded so it never affects the chat.
    recordTurns({ sessionId: this.sessionId ?? "", userText: text, assistantText: turn.text });
    // P-EVAL.2 (ADR-0187): capture this turn's API latency (t_sent -> first token -> end) to the append-only
    // latency log; the single writer ingests it into api_latency for the per-model p50/p95 rollup. A turn
    // that never reached the send (tSent==0) records nothing. Guarded + fail-open inside recordLatency.
    //
    // P-TURNFAIL.1 (ADR-0361): `ok` is NOT `!errored`. `errored` is only set when `session/prompt` THREW.
    // When omp instead RESOLVES a turn carrying `stopReason: "error"` and zero content blocks, which is
    // what a provider 4xx looks like from here, the old expression logged `ok: true` for a turn that
    // produced nothing. The reported field case shows exactly that:
    //   {"model":"xai-oauth/grok-...","ttftMs":0,"totalMs":300,"tokensIn":21723,"ok":true}
    // 21.7k tokens sent, no first token, dead in 300 ms, recorded as a SUCCESS. Diagnosing it needed
    // three files cross-referenced by timestamp, because the one file that should have said "this turn
    // failed" said the opposite. A turn that emitted NO output is not ok, whichever way it ended.
    //
    // Deliberately NOT also logging stopReason/failReason here: LatencySample is the DuckDB-ingested
    // shape and invariant 10 freezes that schema behind numbered migrations. `ok` alone already makes
    // this case self-evident in one line (no first token, 21.7k in, NOT ok), and stopReason still
    // reaches the user through the no-response event above. Adding columns is its own increment.
    const produced = sawOutput && !errored;
    if (tSent > 0 && produced) this.durations.addTurn(this.activeModel(), Date.now() - tSent, this.sessionId ?? ""); // P-PROGRESS.1; .4: keyed by session like the ledger line below
    if (tSent > 0) recordLatency({
      model: this.activeModel(), sessionId: this.sessionId ?? undefined,
      tSent, tFirstToken, tEnd: Date.now(), ok: produced,
      tokensIn: usage.tokensIn, costUsd: usage.costUsd, // tokens_out has no reliable server-side per-turn count
    });
    } finally {
      clearTimeout(slow);
      try {
      if (this.recoveryTurn === turn) {
        this.listener = null;
        this.turnStartedAtMs = null;
        this.askActive = false;
        this.openCalls.clear();
        this.aiLoc.clear();
        this.chatGate.end();
        for (const fn of this.permPending.values()) fn(null);
      }
      } finally { turn.finish(); }
    }
  }

  // P-GOAL.1 (ADR-0046): the /goal loop. Run MAKER iterations on the persistent session toward `goal`,
  // and after each one a SEPARATE checker decides if the verifiable `condition` is met (running `command`
  // when given). Capped at `maxIters`, auto-stops on no-progress. Runs UNATTENDED — permissions are
  // auto-approved for the duration, but every tool call is still scanned fail-closed by the in-process
  // gate (that, not human approval, is the safety boundary). Streams the usual chat events plus goal-*.
  async runGoal(opts: { goal: string; condition: string; command?: string; maxIters: number; resume?: string; budgetUsd?: number; criteria?: string; dial?: LoopDial }, onEvent: (e: ChatEvent) => void): Promise<void> {
    const goal = opts.goal.trim();
    const condition = (opts.condition || opts.command || "the goal is fully accomplished").trim();
    const command = opts.command?.trim() || "";
    const criteria = opts.criteria?.trim() || ""; // P-GOAL.12: matured success criteria for the checker
    const maxIters = Math.min(Math.max(1, Math.floor(opts.maxIters) || 6), 20); // hard ceiling
    const budgetUsd = normalizeBudget(opts.budgetUsd); // P-GOAL.11: 0 = no cap (iteration cap stays the ceiling)
    const prevMode = this.permissionMode;
    this.permissionMode = "auto"; // unattended: auto-approve tool calls (the gate still scans every one)
    this.goalActive = true; this.goalCancelled = false;
    this.goalId = crypto.randomUUID();
    let settleGoal: () => void = () => {};
    this.goalSettled = new Promise<void>((r) => { settleGoal = r; });
    // P-GOAL.13 (ADR-0067): the loop's exec policy is the per-command-type DIAL, clamped by the managed
    // loop ceiling (ADR-0068, tighten-only). A row the user did not set stands at DIAL_DEFAULT (goal_dial.ts).
    // P-AUTO.FULL2 (ADR-0865): a goal started in full auto runs in full auto; the organization's ceiling still caps it.
    try { await this.elsewhere?.askFullAuto(); } catch (e) { console.warn(`[goal] the chat did not say its mode: ${errText(e)}`); }
    this.loopDial = this.dialFrom(this.fullAuto ? Object.fromEntries(DIAL_TYPES.map((row) => [row, "T4"])) : opts.dial ?? {});
    this.loopBlocks = []; this.loopIter = 0; this.loopHostCalls.clear();
    // P-GOAL.3/4: durable on-disk memory (best-effort). `resume` continues an existing loop-memory file
    // and injects its prior progress; otherwise start a fresh record.
    const resumed = opts.resume ? resumeGoalMemory(currentWorkspace(), opts.resume) : null;
    // P-GOAL.9: a stable id shared by the memory file and the After-Action Report (same `<id>-<slug>`
    // stem). When resuming, reuse the existing file's id so the report lands beside it.
    const loopId = resumed ? (loopIdOf(resumed.mem.rel) || Date.now().toString(36)) : Date.now().toString(36);
    const mem: GoalMemory | null = resumed ? resumed.mem : startGoalMemory(currentWorkspace(), loopId, { goal, condition, command });
    if (mem) onEvent({ type: "goal-memory", path: mem.rel });
    const memNote = mem ? ` Your durable progress memory is the file ${mem.rel} (it records what's done across iterations).` : "";
    // P-GOAL.9 fix: inject the TAIL of the prior progress (the most-recent iterations), not the head —
    // a long resumed loop must see what it just did, not the stale opening rounds.
    const resumeNote = resumed ? `\n\nThis loop was already in progress. Below is the most recent progress — do NOT redo completed work, continue from where it stopped:\n${resumed.prior.slice(-3000)}` : "";

    // ── P-GOAL.9 (ADR-0054): run-time instrumentation feeding the After-Action Report ──────────────
    const startedAt = Date.now();
    const toolCalls: Record<string, number> = {};
    const errors: { iter: number; detail: string }[] = [];
    const websites = new Set<string>();
    const perIteration: IterStat[] = [];
    // LOC: pin a baseline COMMIT now; at the end, diff the tree against it (captures committed-since +
    // uncommitted) and subtract any changes that were already present at start. Best-effort, git-only.
    const startRef = await this.gitHead();
    const startDiff = startRef ? await this.gitDiffVs(startRef) : null;
    let terminalOutcome: LoopOutcome = "stopped";
    let terminalReason = `stopped: hit the ${maxIters}-iteration cap without meeting the condition`;

    let noProgress = 0;
    let lastSig = "";       // P-GOAL.9 (#2 Infinite Fix Loop): the prior round's blocker signature
    let stallCount = 0;     // consecutive rounds stuck on the SAME blocker
    let lastIterErrors = 0; // P-GOAL.9 (#3): tool failures last round, fed back into the next prompt
    // P-GOAL.11 (ADR-0056): live spend + budget kill switch. We own the turn boundaries, so spend is
    // just the sum of each maker turn's PEAK cost; context tokens are tracked as a peak, never summed.
    let spend: LoopSpend = newLoopSpend();
    let sawUsage = false;   // false ⇒ no usage telemetry at all ⇒ report spend as "unknown", not "$0"
    try {
      for (let i = 1; i <= maxIters; i++) {
        if (this.goalCancelled) { terminalOutcome = "cancelled"; terminalReason = "stopped by you"; onEvent({ type: "goal-stop", reason: terminalReason }); finishGoalMemory(mem, terminalReason); return; }
        this.loopIter = i; // P-GOAL.13: tag any dial/scanner block this iteration with its round number
        onEvent({ type: "goal-iter", n: i, max: maxIters });
        let work = "";
        let actedThisIter = false;
        let iterTools = 0, iterErrors = 0;
        let iterThink = 0, iterThinkChars = 0; // P-GOAL-DIAG.1 (ADR-0074): catch a thinking-only maker turn
        let turnPeakCost = 0, turnPeakCtx = 0, budgetHit = false;
        // Forward the maker's stream, but swallow the per-iteration `done` so the client sees ONE loop.
        const sink = (e: ChatEvent) => {
          if (e.type === "done") return;
          if (e.type === "token") work += e.text;
          if (e.type === "tool") { actedThisIter = true; iterTools++; const t = normalizeToolName(e.name); toolCalls[t] = (toolCalls[t] ?? 0) + 1; for (const u of extractUrls(e.detail)) websites.add(u); }
          else if (e.type === "subagent") { actedThisIter = true; iterTools++; toolCalls.subagent = (toolCalls.subagent ?? 0) + 1; }
          else if (e.type === "block") {
            iterErrors++; errors.push({ iter: i, detail: `${e.tool}: ${e.reason}`.slice(0, 200) });
            // P-GOAL.13: a fail-closed SCANNER block (quarantined) is also a first-class loop block —
            // a DIFFERENT layer from the risk dial, tallied separately in the AAR's Blocks section.
            if (e.quarantined) this.loopBlocks.push({ iter: i, tool: e.tool, tier: "T4", reason: "security-gate" });
          }
          else if (e.type === "thinking") { iterThink++; iterThinkChars += e.text.length; }
          else if (e.type === "usage") {
            sawUsage = true;
            turnPeakCost = Math.max(turnPeakCost, e.cost);
            turnPeakCtx = Math.max(turnPeakCtx, e.used);
            // P-GOAL.11 kill switch: abort THIS turn the instant running spend crosses the cap.
            if (!budgetHit && overBudget(spend.usd + turnPeakCost, budgetUsd)) { budgetHit = true; this.cancel({ overBudget: true }); }
          }
          onEvent(e);
        };
        // P-GOAL.9 (#3): when the previous round had failed/blocked tool calls, tell the maker so it
        // changes approach instead of re-issuing the same failing call.
        const failNote = lastIterErrors > 0 ? ` Note: ${lastIterErrors} tool call${lastIterErrors === 1 ? "" : "s"} failed or were blocked last round — fix the cause (paths, permissions, syntax) rather than repeating them.` : "";
        const iterText = i === 1
          ? `${goal}\n\nWork toward this goal now. The stop condition is: ${condition}${command ? ` (verified by running \`${command}\`)` : ""}. Take the next concrete step.${memNote}${resumeNote}`
          : `Continue toward the goal. Stop condition: ${condition}. Take the next concrete step; if you believe the condition now holds, say so briefly and stop.${memNote}${failNote}`;
        await this.prompt(iterText, sink);
        // P-GOAL-DIAG.1 (ADR-0074): dev-mode breakdown of WHAT this maker turn emitted. A model-specific
        // empty turn (e.g. Claude with high thinking streaming thinking-only, no tool calls / no answer)
        // shows here as answer_chars=0 tools=0 with thinking_chars>0 — the exact signature behind the
        // checker's "no output / no changes" verdict. Off unless developer mode is on.
        this.turnDiag(`goal.iter ${i} maker-turn: answer_chars=${work.length} thinking=${iterThink}/${iterThinkChars}c tools=${iterTools} blocks=${iterErrors} acted=${actedThisIter}`);
        for (const u of extractUrls(work)) websites.add(u); // links the maker mentioned in its own text
        lastIterErrors = iterErrors;
        spend = addTurnSpend(spend, turnPeakCost, turnPeakCtx); // P-GOAL.11: fold this turn's peak into the running spend
        if (this.goalCancelled) { perIteration.push({ n: i, tools: iterTools, errors: iterErrors, done: false, reason: "cancelled" }); terminalOutcome = "cancelled"; terminalReason = "stopped by you"; onEvent({ type: "goal-stop", reason: terminalReason }); finishGoalMemory(mem, terminalReason); return; }
        // P-GOAL.11 (ADR-0056): budget kill switch — once spend crosses the cap, stop the loop (the
        // current turn was already aborted mid-stream above). The bill can't run away unattended.
        if (overBudget(spend.usd, budgetUsd)) {
          perIteration.push({ n: i, tools: iterTools, errors: iterErrors, done: false, reason: `budget cap ${formatSpend(budgetUsd)} reached` });
          terminalReason = `stopped: budget cap ${formatSpend(budgetUsd)} reached (spent ${formatSpend(spend.usd)})`;
          onEvent({ type: "goal-stop", reason: terminalReason }); finishGoalMemory(mem, terminalReason); return;
        }

        const verdict = await this.checkGoal({ goal, condition, command, lastWork: work, criteria });
        onEvent({ type: "goal-check", n: i, done: verdict.done, reason: verdict.reason });
        appendGoalIteration(mem, i, work, verdict);
        perIteration.push({ n: i, tools: iterTools, errors: iterErrors, done: verdict.done, reason: verdict.reason });
        if (verdict.done) { terminalOutcome = "met"; terminalReason = verdict.reason; onEvent({ type: "goal-done", iters: i, reason: verdict.reason }); finishGoalMemory(mem, `Goal met in ${i} iteration${i === 1 ? "" : "s"}: ${verdict.reason}`); return; }

        // P-GOAL.9 (#2): if the checker reports the SAME blocker three rounds running, the loop is not
        // converging — stop and surface it rather than burning iterations on an unbreakable wall.
        const sig = stallSignature(verdict.reason);
        stallCount = sig && sig === lastSig ? stallCount + 1 : 1;
        lastSig = sig;
        if (stallCount >= 3) { terminalReason = `stopped: not converging; the same blocker held for ${stallCount} rounds (${verdict.reason})`; onEvent({ type: "goal-stop", reason: terminalReason }); finishGoalMemory(mem, terminalReason); return; }

        noProgress = actedThisIter ? 0 : noProgress + 1;
        if (noProgress >= 2) { terminalReason = "stopped: two iterations with no actions and the condition still unmet"; onEvent({ type: "goal-stop", reason: terminalReason }); finishGoalMemory(mem, "stopped: no progress for two iterations"); return; }
      }
      onEvent({ type: "goal-stop", reason: terminalReason });
      finishGoalMemory(mem, terminalReason);
    } catch (e) {
      terminalOutcome = "error";
      terminalReason = `loop error: ${String((e as Error)?.message ?? e)}`;
      onEvent({ type: "goal-stop", reason: terminalReason });
      finishGoalMemory(mem, terminalReason);
    } finally {
      this.goalActive = false;
      this.permissionMode = prevMode;
      // P-GOAL.9: the loop's LAST task — assemble metrics + render the After-Action Report. Wholly
      // best-effort: a failure here is swallowed so the turn always settles with `done`.
      try {
        let loc: LocStat | null = null;
        if (startRef) {
          const end = await this.gitDiffVs(startRef);
          if (end) loc = { added: Math.max(0, end.added - (startDiff?.added ?? 0)), removed: Math.max(0, end.removed - (startDiff?.removed ?? 0)), files: end.files };
        }
        const metrics: LoopMetrics = {
          goal, condition, command: command || undefined,
          outcome: terminalOutcome, outcomeReason: terminalReason || "(no reason recorded)",
          iterations: perIteration.length, maxIters, durationMs: Date.now() - startedAt,
          toolCalls, loc, errors, websites: [...websites], perIteration,
          // P-GOAL.13 (ADR-0067): what the dial/scanner stopped, and the dial posture this run used.
          blocks: [...this.loopBlocks], dial: this.loopDial ?? undefined,
          // P-GOAL.11: actual spend (null when no usage telemetry was seen) + the cap that was in force.
          spendUsd: sawUsage ? spend.usd : null,
          peakContextTokens: sawUsage ? spend.peakContextTokens : null,
          budgetUsd: budgetUsd || undefined,
        };
        const markdown = renderLoopReport(metrics);
        const path = saveGoalReport(currentWorkspace(), loopId, goal, markdown) ?? "";
        if (mem && path) { try { finishGoalMemory(mem, `After-Action Report: ${path}`); } catch { /* best-effort */ } }
        // P-GOAL.10: append this run to the cross-run evaluation ledger (best-effort).
        try { appendRunLog(currentWorkspace(), toRunRecord(metrics, { id: loopId, ts: Date.now() })); } catch { /* best-effort */ }
        onEvent({ type: "goal-report", path, summary: summarizeLoop(metrics), markdown });
      } catch { /* the report never blocks the loop's completion */ }
      // P-GOAL.13: clear the loop's exec posture so a later interactive turn isn't governed by a stale dial.
      this.guestSpeaks = false;
      this.loopDial = null; this.loopBlocks = []; this.loopIter = 0;
      // #460 case 1: release the forced-switch waiter. Placed before the `done` emit on purpose: both run
      // in this same synchronous frame, so `done` still reaches the stream before any waiter resumes, and
      // a theoretical throw from the emit can never strand the waiter until its timeout.
      this.goalSettled = null; settleGoal();
      onEvent({ type: "done" });
    }
  }

  /** P-GOAL.9: the current HEAD commit, or null when the workspace isn't a git repo / git is absent.
   *  Best-effort and quick (5s cap); a missing baseline just means the report shows "LOC n/a". */
  private async gitHead(): Promise<string | null> {
    const r = await hostGit(currentWorkspace(), ["rev-parse", "HEAD"], { timeoutMs: 5_000 });
    return r.ok ? r.out.trim() || null : null;
  }
  /** P-GOAL.9: parsed `git diff --numstat <ref>` for the working tree vs `ref` (tracked changes,
   *  staged + unstaged + committed-since). Null on any git failure or refusal: LOC tracking is best-effort.
   *  A working-tree diff in the agent's workspace would run a `core.fsmonitor` command or a clean filter the
   *  agent put in .git/config, so it goes through host_git.ts (ADR-0804) and never enters a submodule. */
  private async gitDiffVs(ref: string): Promise<LocStat | null> {
    const r = await hostGit(currentWorkspace(), ["diff", "--numstat", "--no-textconv", "--no-ext-diff", "--ignore-submodules=dirty", ref], { timeoutMs: 5_000, cap: 4 * 1024 * 1024 });
    return r.ok && !r.capped ? parseNumstat(r.out) : null;
  }

  /** P-GOAL.2: stop a running /goal loop — aborts the current maker turn and halts further iterations.
   *  No-op when no loop is active. */
  cancelGoal(): void { if (this.goalActive) { this.goalCancelled = true; this.cancel(); } }
  /** Whether a /goal loop is currently running (so the UI routes Stop to cancelGoal, not cancelChat). */
  isGoalRunning(): boolean { return this.goalActive; }

  /** #460 case 1 (P-SWITCH.1 follow-up): stop the running /goal loop, or a Main-owned automation (those
   *  run through runGoal), and WAIT for it to unwind before the caller touches the session. Canceling
   *  alone is not enough: the forced switch previously canceled only the maker TURN (clearTurnRecovery),
   *  goalCancelled stayed false, and the loop's checker or next iteration then ran inside the newly
   *  loaded session. Bounded so a wedged unwind can never hang the switch; goalCancelled stays true, so
   *  a late-waking loop still exits at its next checkpoint without doing any work. No-op when idle. */
  async stopGoalForSwitch(timeoutMs = 15_000): Promise<void> {
    if (!this.goalActive) return;
    this.cancelGoal();
    const settled = this.goalSettled;
    if (!settled) return;
    await new Promise<void>((resolve) => {
      const timer = setTimeout(resolve, timeoutMs);
      void settled.then(() => { clearTimeout(timer); resolve(); });
    });
  }

  /** P-GOAL.10 (ADR-0055): the cross-run evaluation surface — aggregate stats over the run-log plus the
   *  most-recent runs for a compact history view. Reads the workspace's `.omp/loops/run-log.jsonl`. */
  loopRunStats(limit = 10): { stats: RunStats; summary: string; recent: LoopRunRecord[] } {
    const records = readRunLog(currentWorkspace());
    const stats = aggregateRuns(records);
    return { stats, summary: summarizeRunStats(stats), recent: records.slice(0, Math.max(0, limit)) };
  }

  /** P-GOAL.12 (ADR-0057): the branches + worktrees the Pre-Flight Audit offers as loop scope. Best-effort. */
  private async gitLines(args: string[]): Promise<string[]> {
    const r = await hostGit(currentWorkspace(), args, { timeoutMs: 5_000, cap: 2 * 1024 * 1024 });
    return r.ok && !r.capped ? r.out.split("\n").map((s) => s.trim()).filter(Boolean) : [];
  }
  async loopScopes(): Promise<{ current: string; branches: string[]; worktrees: string[] }> {
    const [head, branches, listed] = await Promise.all([
      this.gitLines(["rev-parse", "--abbrev-ref", "HEAD"]), this.gitLines(["branch", "--format=%(refname:short)"]), this.gitLines(["worktree", "list", "--porcelain"]),
    ]);
    const current = head[0] ?? "";
    const worktrees = listed.filter((l) => l.startsWith("worktree ")).map((l) => l.slice(9).trim());
    return { current, branches, worktrees };
  }

  /** P-GOAL.12 (ADR-0057): the Pre-Flight Audit. Reads prior-run history (so the new loop carries past
   *  context, not re-solving old blockers), runs ONE prompt-engineering interview pass on the cheap checker
   *  model to mature the goal (best-effort; falls back to the user's structured answers), scores readiness
   *  against the rubric, and writes a durable Loop Design report. Returns the matured goal to adopt + the
   *  report. Never mutates the loop or the session — it's a planning step. */
  async preflightAudit(spec: PreflightSpec): Promise<{ maturedGoal: string; criteria: string; reportMd: string; reportPath: string; readiness: ReadinessReport; prior: { total: number; relevant: number } }> {
    const ws = currentWorkspace();
    const records = readRunLog(ws);                                  // history awareness
    const relevant = relevantPriorRuns(records, spec.goal, 3);
    let matured: PreflightSpec = spec;
    let maturedGoal = "";
    try {
      await this.listsThere();
      const model = resolveCheckerModel({ chosen: checkerModel(), models: this.accessibleModels(), current: this.activeModelName() }).value;
      const out = await this.complete(preflightSystemPrompt(), preflightUserPrompt(spec, summarizePriorRuns(relevant)), { idleMs: 90_000, model });
      const fields = parsePreflightJson(out);
      matured = mergeMatured(spec, fields);
      maturedGoal = fields.maturedGoal || "";
    } catch { /* model unavailable — fall back to the user's structured answers */ }
    if (!maturedGoal) maturedGoal = maturedGoalFrom(matured);        // deterministic fallback
    const readiness = assessReadiness(matured);
    const reportMd = renderLoopDesign(matured, readiness, maturedGoal, { total: records.length, relevant });
    const reportPath = savePreflightReport(ws, Date.now().toString(36), spec.goal || "loop", reportMd) ?? "";
    return { maturedGoal, criteria: successCriteria(matured), reportMd, reportPath, readiness, prior: { total: records.length, relevant: relevant.length } };
  }

  // P-GOAL.5 (ADR-0047): the automation scheduler. Arm a timer that, while the app is open, fires the
  // first DUE automation through runGoal — same maker/checker loop, same fail-closed gate, same durable
  // memory. The OS is never involved; nothing runs once the app is closed (that's the safe envelope).
  startAutomationScheduler(): void {
    if (this.autoTimer) return;
    this.autoTimer = setInterval(() => { void this.tickAutomations(); }, Backend.AUTO_TICK_MS);
    if (typeof (this.autoTimer as any)?.unref === "function") (this.autoTimer as any).unref(); // don't keep the process alive
  }
  stopAutomationScheduler(): void { if (this.autoTimer) { clearInterval(this.autoTimer); this.autoTimer = null; } }

  /** One scheduler tick: never overlap a live chat turn or another loop; run at most one due automation. */
  private async tickAutomations(): Promise<void> {
    if (this.askActive || this.goalActive || this.autoRunning || this.pendingPerms > 0 || this.elsewhere?.state.startedAt != null) return; // never preempt the user
    const due = nextDueAutomation(currentWorkspace(), Date.now());
    if (!due) return;
    await this.runAutomation(due.id).catch(() => {}); // a background run must never crash the timer
  }

  /** Run one saved automation now (the scheduler's tick, or a manual "run now"). Records the outcome to
   *  the store so the UI can show last-run status. Background runs stream nowhere — the durable goal
   *  memory file (written by runGoal) is the audit trail. */
  async runAutomation(id: string, onEvent?: (e: ChatEvent) => void): Promise<{ ran: boolean; result?: string }> {
    if (this.autoRunning || this.goalActive || this.askActive || await this.elsewhere?.running()) return { ran: false };
    const ws = currentWorkspace();
    const a: Automation | undefined = listAutomations(ws).find((x) => x.id === id);
    if (!a) return { ran: false };
    this.autoRunning = true;
    this.scheduleFullAuto = dangerModeAllowed("exec") && dangerModeAllowed("egress") && !!loadSettings().autoSchedules?.includes(automationDigest(ws, a));
    this.unattended = a.kind !== "agent" && !onEvent;
    this.autoOwnsMain = a.kind !== "agent"; // agent runs live in startAgentRun's child, never Main's session
    // Stamp lastRunAt up-front so a slow run can't be re-fired by the next tick before it finishes.
    updateAutomation(ws, id, { lastRunAt: Date.now() });
    // P-AGENT.14 (ADR-0142): scheduled BUILT-AGENT runs. Fail-closed gate first: only a trusted, loadable,
    // approval-free spec runs unattended. A missing/untrusted agent SUSPENDS the schedule (disable + reason);
    // approval checkpoints refuse the tick but keep the schedule armed. The run itself goes through the SAME
    // startAgentRun pipeline as the Builder's Run button — gate first, allow-list, stored trust, run trace.
    if (a.kind === "agent") {
      let result = "ran";
      try {
        const spec = a.agentSpecId ? loadSpecFile(ws, a.agentSpecId) : null;
        const trust = a.agentSpecId ? loadSpecTrust(ws, a.agentSpecId) : { trustLabel: "quarantined" as const, reason: "no agent" };
        const gate = agentAutomationGate(spec, trust.trustLabel);
        if (!gate.run) {
          result = gate.result ?? "refused";
          if (gate.disable) updateAutomation(ws, id, { enabled: false });
        } else {
          // ADR-0218: a scheduled BUILT-AGENT run must honor AskSage lockdown too - force a gov model, and
          // REFUSE the run (never route to a direct provider like the default "haiku") when the lock is on but
          // no gov model is available. This is the last un-clamped model-routing path noted in ADR-0217.
          const lockRes = this.resolveAgentRunModel(a.agentModel || "haiku");
          if (!lockRes.ok) {
            result = `refused: ${lockRes.error}`;
          } else {
            const r = await startAgentRun({ spec: spec!, prompt: a.agentPrompt ?? "", model: lockRes.model || a.agentModel || "haiku", workspace: ws, trustLabel: trust.trustLabel });
            result = r.blocked ? `blocked: ${r.reason ?? "refused"}` : r.error ? `error: ${r.error}` : r.paused ? "refused: halted at an approval checkpoint" : `ok: ${(r.output ?? "").slice(0, 160) || "(no output)"}${r.runId ? ` [${r.runId}]` : ""}`;
          }
        }
      } catch (e) {
        result = `error: ${e instanceof Error ? e.message : String(e)}`;
      } finally {
        this.autoRunning = false;
        this.autoOwnsMain = false;
        updateAutomation(ws, id, { lastRunAt: Date.now(), lastResult: result.slice(0, 200) });
      }
      return { ran: true, result };
    }
    let result = "ran";
    try {
      await this.runGoal(
        { goal: a.goal, condition: a.condition, command: a.command, maxIters: a.maxIters },
        (e) => {
          if (e.type === "goal-done") result = `goal met: ${e.reason}`;
          else if (e.type === "goal-stop") result = e.reason;
          onEvent?.(e);
        },
      );
    } catch (e) {
      result = `error: ${String((e as Error)?.message ?? e)}`;
    } finally {
      this.autoRunning = false;
      this.autoOwnsMain = false;
      this.unattended = false;
      updateAutomation(ws, id, { lastRunAt: Date.now(), lastResult: result.slice(0, 200) });
    }
    return { ran: true, result };
  }

  /** The "AskSage only" model lock, from either the user's setting or org-managed config (the new
   *  `models.asksageOnly` block plus the legacy top-level flag, via managedAsksageOnly). */
  private asksageLocked(): boolean { return asksageOnly() || managedAsksageOnly(); }

  /** CUI lockdown: omp provider keys of the enabled Local Providers attested as DGX enclave hosts, the
   *  allowed routes under lockdown next to AskSage. Empty under the org-managed lock (a user attestation
   *  never widens an org control). Read fresh per call (a Settings edit applies at once). */
  private enclaveProviders(): Set<string> { return enclaveProviderSet(listLocalProviders(), managedAsksageOnly()); }

  /** The model ids omp currently reports in the `model` config option. */
  private modelOptionValues(): string[] {
    const opt = this.configOptions.find((c) => c?.id === "model");
    return (Array.isArray(opt?.options) ? opt!.options : []).map((o: any) => String(o?.value ?? "")).filter(Boolean);
  }

  /** ADR-0217 + R-07 (#347): FAIL-CLOSED server-side enforcement of the model policy: the AskSage lockdown
   *  AND the managed allowed/denied model lists (ADR-0068, schema-only until #347 wired it here). When the
   *  active model is not permitted, switch omp to the first option satisfying BOTH constraints BEFORE a turn
   *  is sent. Returns { ok:false, error } when nothing qualifies so the caller can BLOCK the turn - a turn
   *  must NEVER route to a denied provider. No-op when unlocked and unmanaged. This is the authoritative
   *  guarantee: renderer-side picker filtering is cosmetic and does not survive an omp respawn or a fresh
   *  launch with policy already persisted. */
  private async enforceModelPolicy(): Promise<{ ok: boolean; error?: string }> {
    const managed = managedConfig().config?.models;
    const enclave = this.enclaveProviders();
    const r = resolveGovernedModel(this.asksageLocked(), managed, this.activeModel(), this.modelOptionValues(), enclave);
    if (!r.ok) return { ok: false, error: r.error };
    if (r.model && r.model !== this.activeModel()) {
      await this.setConfig("model", r.model).catch(() => {});
      const now = this.activeModel();
      if (this.asksageLocked() && !isLockdownRoutable(now, enclave)) return { ok: false, error: LOCKDOWN_SWITCH_FAILED_ERROR };
      if (!modelAllowed(now, managed)) return { ok: false, error: "Could not switch to a model permitted by your organization's policy." };
    }
    return { ok: true };
  }

  /** ADR-0218 + R-07: resolve the model a BUILT-AGENT run must use, honoring the AskSage lockdown AND the
   *  managed allowed/denied lists. PUBLIC so the dev.ts Builder "Run" route can clamp before spawning a run
   *  (the scheduled-automation path calls it too). A denied model is swapped for a permitted one;
   *  `{ ok:false }` ⇒ the caller must REFUSE, never route denied. Unlocked + unmanaged ⇒ the desired model
   *  passes through unchanged. */
  resolveAgentRunModel(desired: string): ModelResolution {
    return resolveGovernedModel(this.asksageLocked(), managedConfig().config?.models, desired || "haiku", this.modelOptionValues(), this.enclaveProviders());
  }

  /** CUI lockdown: the model a utility completion (complete()) MUST run on. Lock off: the caller's model
   *  (undefined = omp's default) exactly as before. Lock on: ALWAYS an explicit allowed model (the caller's,
   *  else the active one, clamped like a turn: AskSage or a user-lock enclave provider), or `{ ok:false }`.
   *  PUBLIC so a route can report the refusal before spending a request (dev.ts /api/explain). */
  completionModel(requested: string | undefined): ModelResolution {
    if (!this.asksageLocked()) return { ok: true, model: requested };
    return resolveGovernedModel(true, managedConfig().config?.models, requested || this.activeModel(), this.modelOptionValues(), this.enclaveProviders());
  }

  // P-GOAL.6 (ADR-0048): the user's accessible models, as the model config reports them (provider-
  // prefixed value + display name). Empty until omp has reported a config.
  private accessibleModels(withSeen = false, configOptions: any[] = this.configOptions): ModelOption[] {
    const opt = configOptions.find((c) => c?.id === "model");
    const list = Array.isArray(opt?.options) ? opt!.options : [];
    let models = list.filter((o: any) => o?.value).map((o: any) => ({ value: String(o.value), name: o.name, description: o.description }));
    this.noteSeen(models.map((m: ModelOption) => m.value));
    // P-ASKLUCID.MODEL1: for a recommendation, add the ids omp offered here before, for providers live now: right
    // after a start omp lists only its built-in models (Haiku 4.5) while the picker shows Haiku 5.5.
    if (withSeen) models = withSeenModels(models, this.seenModels());
    // P-MODEL.6: the same platform rule the picker applies (omp's on-device `apple` on darwin only), so the
    // startup default and the checker recommendation can never pick a model the picker would not list.
    models = models.filter((m: ModelOption) => providerAllowedOnPlatform(providerPrefixOf(m.value), process.platform));
    // P-GOAL.6.1: when the AskSage lock is on, the checker must use a model routed through the AskSage gateway.
    // Fail-safe: only narrow if such models exist (never empty the list, which would drop the picker / the
    // recommendation to the maker model). ADR-0217: match on the `asksage` provider prefix - real gov ids like
    // `asksage-openai/gpt-5.6-luna` carry no "gov" SUBSTRING (the earlier `/gov/i` test matched none of them, so the
    // checker silently fell through to ALL models, including direct providers). CUI lockdown: the same shared
    // predicate as the turn clamp, so an enabled DGX enclave Local Provider's models qualify too.
    if (this.asksageLocked()) {
      const enclave = this.enclaveProviders();
      const allowed = models.filter((m: ModelOption) => isLockdownRoutable(m.value, enclave));
      if (allowed.length) models = allowed;
    }
    // R-07 (#347): the managed allowed/denied lists narrow the pickers too. Same fail-safe shape as the
    // AskSage narrowing (only narrow when non-empty); enforceModelPolicy's pre-turn clamp stays authoritative.
    const managed = managedConfig().config?.models;
    if (managed) {
      const permitted = models.filter((m: ModelOption) => modelAllowed(m.value, managed));
      if (permitted.length) models = permitted;
    }
    return models;
  }
  /** P-ASKLUCID.MODEL1: the model ids omp has offered on this machine (settings `modelsSeen`), read once. */
  private seen: Set<string> | null = null;
  private seenModels(): Set<string> {
    this.seen ??= new Set(modelsSeen());
    return this.seen;
  }
  private noteSeen(values: readonly string[]): void {
    const seen = this.seenModels();
    const fresh = values.filter((v) => !seen.has(v));
    if (!fresh.length) return;
    for (const v of fresh) seen.add(v);
    try { addModelsSeen(fresh); } catch { /* a settings write failure only costs the memory across restarts */ }
  }
  /** P-GOAL.6: the CHECKER model picker state for the UI — the user's saved choice, the auto
   *  recommendation, the current (maker) model, and the full accessible list. */
  checkerModelInfo(): { selected: string; recommended: string; recommendedWhy: string; current: string; options: ModelOption[]; newest: string } {
    const models = this.accessibleModels();
    const current = this.activeModel();
    const rec = recommendCheckerModel(models, current);
    // P-ASKLUCID.MODEL1: the same pick over every model omp has offered here (providers live now), so a list omp
    // has not finished loading never downgrades Ask Lucid to an older generation. Callers fall back to
    // `recommended` when omp refuses it.
    const newest = recommendCheckerModel(this.accessibleModels(true), current)?.value ?? rec?.value ?? current;
    return { selected: checkerModel(), recommended: rec?.value ?? current, recommendedWhy: rec?.why ?? "", current, options: models, newest };
  }
  /** P-GOAL.6: persist the checker-model choice ("" = auto/recommended). Returns the refreshed state. */
  setCheckerModelChoice(value: string): ReturnType<Backend["checkerModelInfo"]> {
    setCheckerModel(value);
    return this.checkerModelInfo();
  }

  /** P-GOAL.1: the loop's "done" checker, run in a SEPARATE complete() session (maker ≠ checker). With a
   *  verification command it runs it and reports exit-0 (a real proof); otherwise it judges the goal
   *  against the maker's reported work, conservatively. Fail-closed: an empty/failed reply ⇒ not done.
   *  P-GOAL.6: runs on the resolved CHECKER model (the user's choice, else a cheap/capable recommendation,
   *  else the maker's model) — a distinct, cheaper judge that costs less to run every iteration. */
  private async checkGoal(a: { goal: string; condition: string; command: string; lastWork: string; criteria?: string }): Promise<{ done: boolean; reason: string }> {
    await this.listsThere();
    const model = resolveCheckerModel({ chosen: checkerModel(), models: this.accessibleModels(), current: this.activeModelName() }).value;
    // P-GOAL.12 (ADR-0057): give the small checker the matured SUCCESS CRITERIA from the Pre-Flight design,
    // and have it report back against EACH — appropriate context for a deterministic grade, not a bare check.
    const criteriaBlock = a.criteria ? `\n\nGrade against these success criteria (report which are met / unmet):\n${a.criteria.slice(0, 1500)}` : "";
    if (a.command) {
      const out = await this.complete(
        `You are a verification CHECKER, separate from the agent that did the work. Run the given command EXACTLY in the workspace and report only the outcome. Do NOT modify any files or try to fix anything. ${a.criteria ? "Also note any success criterion that the command does not cover. " : ""}Output ONLY strict JSON on one line: {"done": <true only if the command finished with exit code 0${a.criteria ? " AND every success criterion holds" : ""}>, "reason": "<short summary: what happened + which criteria are met/unmet>"}.`,
        `Run this verification command and report whether it passed:\n\n\`\`\`\n${a.command}\n\`\`\`${criteriaBlock}`,
        { idleMs: 180_000, model },
      );
      return parseGoalVerdict(out);
    }
    const out = await this.complete(
      `You are a strict CHECKER, separate from the agent that did the work. Decide whether the goal is fully met against the success criteria. Be conservative: if you are not sure, answer done=false. Output ONLY strict JSON on one line: {"done": bool, "reason": "<one line: which criteria are met/unmet>"}.`,
      `Goal: ${a.goal}\nStop condition: ${a.condition}${criteriaBlock}\n\nThe agent reported:\n${(a.lastWork || "(no output)").slice(0, 4000)}\n\nIs the goal fully met?`,
      { idleMs: 120_000, model },
    );
    return parseGoalVerdict(out);
  }

  /** P-ACP.4: interrupt the in-flight turn. Sends the ACP `session/cancel` notification — omp aborts
   *  the streaming reply AND in-flight tool calls and returns the pending `session/prompt` with a
   *  cancelled stopReason, so the turn's `done` fires normally and the UI settles. No-op when idle. */
  cancel(opts?: { forRecover?: boolean; overBudget?: boolean }): void {
    // P-HEALTH.2: a USER Stop is never auto-resumed - stopping means stop. Only the recovery path keeps the
    // marker, and it passes `forRecover` because it cancels the wedged turn through this same method.
    if (!opts?.forRecover) this.recoverMark.clear();
    // A user Stop that reaches a running /goal loop through the plain chat cancel (the composer's turn view
    // routes Stop there) must end the LOOP, not just this iteration, or the next iteration starts at once.
    // The budget of a goal stops its turn too; the loop ends by itself then and says why.
    if (!opts?.forRecover && !opts?.overBudget && this.goalActive) this.goalCancelled = true;
    if (this.goalRound) void this.elsewhere?.cancel(this.goalRound).catch(() => {}); // a front door that is gone took the turn along
    if (this.unsent) this.unsent.stopped = true;
    try { if (this.acp && this.sessionId) this.acp.notify("session/cancel", { sessionId: this.sessionId }); } catch { /* best-effort */ }
  }

  // -- P-HEALTH.1: the harness watches its OWN master session ----------------------------------------
  //
  // The user's manual habit was: when a long run stalls, type "Status?"; if that does not wake it,
  // restart the whole LUCID app. The restart is the expensive part, and it is never actually necessary:
  // the wedged thing is the omp child, and the session log on disk lets a fresh child resume the same
  // conversation. So this ladder automates the habit and recovers IN PLACE.
  //
  // The refusal that makes it safe: an OPEN TOOL CALL caps the verdict at `quiet`, so a turn that is
  // genuinely running a long build is never probed (a note interleaved into a running call is noise) and
  // never canceled (ADR-0263 removed the wall-clock kill precisely because it destroyed that work).
  // Only a DEAD child overrides, and that is evidence rather than a guess about how long work may take.
  private readonly compaction = new CompactionWatch();
  private healthEpisode: HealthEpisode = newEpisode(Date.now());
  private healthActivityAt = Date.now();
  /** P-HEALTH.3: the running turn's activity clock (its `arm`), so a streaming beat can reset it. */
  private streamArm: (() => void) | null = null;
  private healthTimer: Timer | null = null;
  private healthBusy = false;
  /** The last self-action, surfaced in status so the user can see the harness handled it. */
  lastHealth: { action: "probe" | "recover"; reason: string; at: number } | null = null;
  /** P-HEALTH.2: the one-shot handoff from the watchdog to the run it interrupts. Set just before a
   *  recovery drops the child, so the in-flight prompt can tell a harness recovery apart from a user Stop
   *  when its request rejects. The lifecycle rules (take once, a Stop clears it) live in health_watch.ts
   *  where they are tested. */
  private recoverMark = new RecoverMarker();
  /** The in-flight recovery. A rejected request awaits this, so the resume happens only after the respawn
   *  and `session/load` have finished and `sessionId` is either restored or definitively null. */
  private recovering: Promise<unknown> | null = null;
  /** P-RECOVER.1: the stall episode (by its start stamp) that already wrote its recovery-exhausted incident. */
  private exhaustedEpisodeAt: number | null = null;

  /** Where the master session stands right now. Read-only: takes no action, mutates nothing.
   *  P-RECOVER.1: `exhausted` = the ladder stopped retrying (the window offers Recover); `dead` = the
   *  child is gone (the next use revives it). */
  healthStatus(): { action: HealthAction; silentMs: number; reason: string; pending: PendingView[]; last: { action: string; reason: string; at: number } | null; exhausted: boolean; dead: boolean } {
    const now = Date.now();
    const input: HealthInput = {
      busy: this.listener !== null, dead: this.acp?.isDead ?? false,
      lastActivityAt: this.healthActivityAt, now, openCalls: this.openCalls.size, compacting: this.compaction.active, episode: this.healthEpisode,
    };
    const v = healthVerdict(input);
    return { action: v.action, silentMs: v.silentMs, reason: v.reason, pending: pendingSnapshot(this.openCalls, now), last: this.lastHealth, exhausted: this.ladderExhausted(v, input), dead: input.dead };
  }

  /** Run the ladder once and act on it. Returns what it did, or null when nothing was warranted.
   *  Serialized by `healthBusy`: a recover awaits a respawn plus a session/load, which takes longer than
   *  the poll interval, and two overlapping recoveries would race two children onto one session id. */
  async healthTick(): Promise<{ action: "probe" | "recover"; reason: string } | null> {
    if (this.healthBusy) return null;
    const now = Date.now();
    const input: HealthInput = {
      busy: this.listener !== null, dead: this.acp?.isDead ?? false,
      lastActivityAt: this.healthActivityAt, now, openCalls: this.openCalls.size, compacting: this.compaction.active, episode: this.healthEpisode,
    };
    const v = healthVerdict(input);
    if (v.action !== "probe" && v.action !== "recover") {
      // P-RECOVER.1 (ADR-0385): the first frame of an episode where the ladder has given up writes ONE
      // report. Before this the pin at "needs a manual restart" was silent: nothing on disk said so.
      if (this.ladderExhausted(v, input) && this.exhaustedEpisodeAt !== this.healthEpisode.startedAt) {
        this.exhaustedEpisodeAt = this.healthEpisode.startedAt;
        console.error(`[recover] automatic recovery stopped retrying after ${this.healthEpisode.recovers} attempts`);
        this.recordRecovery("recovery-exhausted", "not-recovered",
          `LUCID's automatic recovery restarted the chat agent process ${this.healthEpisode.recovers} times without the chat making progress, and stopped retrying so it would not loop. The chat needs a manual recovery.`,
          [{ at: this.healthEpisode.startedAt, what: "The chat stopped making progress." }, { at: now, what: v.reason }]);
      }
      return null;
    }
    this.healthBusy = true;
    try {
      this.lastHealth = { action: v.action, reason: v.reason, at: now };
      // Tell the live turn's stream first, so the pane shows the harness working instead of going quiet
      // for another two minutes while a respawn happens behind it.
      try { this.listener?.({ type: "health", action: v.action, reason: v.reason }); } catch { /* stream gone */ }
      if (v.action === "probe") {
        this.healthEpisode = onProbe(this.healthEpisode, now);
        // An OPERATOR note on the interject path, not a prompt: the turn is still open, and a second
        // session/prompt on one session would cross collectors (the ADR-0268 lesson).
        try { addInterject("master", HEALTH_PROBE_NOTE); } catch { /* a failed note is not fatal */ }
        return { action: "probe", reason: v.reason };
      }
      this.healthEpisode = onRecover(this.healthEpisode, now);
      // P-HEALTH.2: mark the recovery BEFORE the child dies. Dropping the child rejects the in-flight
      // `session/prompt`, and the prompt's catch reads this marker to know the run is resumable rather
      // than failed. The pending labels are captured here for the same reason: `restart()` clears them.
      this.recoverMark.set({
        reason: v.reason, at: now, silentMs: v.silentMs,
        pending: pendingSnapshot(this.openCalls, now).map((p) => p.label),
      });
      console.error(`[recover] watchdog: ${v.reason}`);
      const hadSession = this.sessionId !== null;
      const pending = this.healthRecover();
      this.recovering = pending;
      const r = await pending;
      // P-RECOVER.1 (ADR-0385): every automatic recovery leaves a report, whether or not it worked.
      this.recordRecovery("agent-child-failed", r.ok ? "recovered" : "not-recovered",
        "The chat session stopped making progress (or its agent process exited), so LUCID's watchdog canceled the turn, restarted the agent process, and tried to resume the same session.",
        [{ at: now, what: v.reason }, { at: Date.now(), what: !r.ok ? `The recovery did not complete (${r.error ?? "unknown error"}).` : hadSession ? "The agent process was restarted and the chat session was resumed." : "The agent process was restarted. No chat session was open." }]);
      return { action: "recover", reason: v.reason };
    } finally {
      this.healthBusy = false;
      this.healthActivityAt = Date.now(); // the action itself buys a fresh window before the next verdict
    }
  }

  /** Recover the master session in place: cancel, drop the wedged child, then RESUME the same session id
   *  so the conversation survives. This is the whole point of the increment - restart() alone would mint
   *  a fresh session on the next prompt and silently throw the thread away, which is worse than the stall
   *  it was fixing. A resume that fails leaves sessionId null, so the next prompt starts clean rather
   *  than talking to a half-dead child (fail-closed: no session is better than a phantom one).
   *  P-RECOVER.1 (ADR-0385): the replacement is spawned only after the wedged child's whole process tree is
   *  confirmed ended (start() waits on `retired`). If it cannot be confirmed, the recovery fails here with
   *  nothing spawned and no session, so the interrupted turn is not re-sent beside the old agent. */
  private async healthRecover(): Promise<{ ok: boolean; error?: string }> {
    const resumeId = this.sessionId;
    this.cancel({ forRecover: true }); // keep the resume marker: this is the harness acting, not the user
    this.restart({ preserveTurn: true });
    try {
      await this.start();
    } catch (e) {
      console.error(`[recover] the replacement agent process could not be started: ${errText(e)}`);
      return { ok: false, error: errText(e) };
    }
    return resumeId ? this.loadVerified(resumeId) : { ok: true };
  }

  /** P-ASYNCJOBS.1: omp gives its AsyncJobManager ONLY to the first live top-level session in a process
   *  (sdk.ts: `!AsyncJobManager.instance()`); any later one gets none. Boot's ensureSession() opens an empty
   *  session, so a chat resumed beside it had no manager: long bash never auto-backgrounds, `async: true`
   *  fails, `task` runs synchronously, and the turn sits silent inside one tool call for as long as the
   *  command takes (the "waiting on 1 task, quiet for 8 min" stall). Close the session this child already
   *  holds, including a session/new still in flight, so the chat about to be loaded becomes the owner.
   *  A replacement child (revival) is not `this.acp` yet and holds nothing, so it is left alone. */
  private async releaseOtherSession(acp: ACPClient, keep: string): Promise<void> {
    if (acp !== this.acp) return;
    await this.sessioning?.catch(() => {});
    const prev = this.sessionId;
    if (prev && prev !== keep) await acp.request("session/close", { sessionId: prev }, { timeoutMs: SESSION_MS }).catch(() => {});
  }

  // -- P-RECOVER.1 (ADR-0385): self-recovery the user can see, and a report of every one ------------------

  /** `session/load` on the live master, VERIFIED: the one resume primitive the watchdog, the on-demand
   *  revival and the recovery API share. Success restores the id; failure leaves it null so the next prompt
   *  starts clean (fail-closed, as P-HEALTH.2). omp replays the whole history as session/update during a
   *  load; that is old conversation, so it is muted rather than streamed into a live turn's pane. */
  private async loadVerified(id: string, acp: ACPClient | null = this.acp): Promise<{ ok: boolean; error?: string }> {
    this.replaying = true;
    try {
      if (!acp) throw new Error("no agent process");
      await this.releaseOtherSession(acp, id);
      await acp.request("session/load", { sessionId: id, cwd: currentWorkspace(), mcpServers: mcpServersForAcp() }, { timeoutMs: RESUME_MS });
      this.sessionId = id;
      console.error("[recover] chat session resumed on the agent process");
      return { ok: true };
    } catch (e) {
      this.sessionId = null;
      console.error(`[recover] chat session could not be resumed: ${errText(e)}`);
      return { ok: false, error: errText(e) };
    } finally {
      this.replaying = false;
    }
  }

  /** Write one incident. Best-effort (the store returns null rather than throw). The log tail is the omp
   *  children's shared stderr log, redacted by the store before it touches disk and never part of the
   *  public issue body. `summary`/`events` are harness-authored: never prompts, transcripts or model text. */
  private recordRecovery(kind: IncidentKind, outcome: IncidentOutcome, summary: string, events: IncidentEvent[]): string | undefined {
    const tail = logTail(this.acpLogOverride ?? acpLogPath());
    const meta = recordIncident(engineIncident(kind, outcome, summary, events, tail ? [{ name: "lucid-acp.log", text: tail }] : undefined), this.incidentsDir);
    if (meta) console.error(`[recover] incident ${meta.id} recorded (${kind}, ${outcome})`);
    return meta?.id;
  }

  /** A dead master is forgotten and start() replaces it, resuming the session it held. Everything that
   *  belonged to the dead child goes with it: parked permissions are denied (fail-closed) and open calls
   *  can never settle. No kill here: the child is already gone, and a pid it no longer owns is never
   *  signaled. */
  private dropDeadMaster(): void {
    this.acp = null;
    this.starting = null;
    if (this.sessionId) this.reviveId = this.sessionId;
    this.sessionId = null;
    this.revivePending = true;
    for (const fn of this.permPending.values()) fn(null);
    this.permPending.clear(); this.pendingPerms = 0;
    this.openCalls.clear();
    this.aiLoc.clear();
    console.error(`[recover] master agent process is gone; starting a replacement${this.reviveId ? " and resuming the same chat session" : ""}`);
  }

  /** The replacement child is up: resume the dead child's session and write the incident. */
  private async finishRevival(acp: ACPClient): Promise<void> {
    const at = Date.now();
    const id = this.reviveId;
    this.reviveId = null;
    this.revivePending = false;
    const r: { ok: boolean; error?: string } = id ? await this.loadVerified(id, acp) : { ok: true };
    const after = !id ? "No chat session was open, so there was nothing to resume."
      : r.ok ? "The same chat session was resumed on the new agent process."
      : `The chat session could not be resumed (${r.error ?? "unknown error"}). The next message starts a new chat session.`;
    this.recordRecovery("agent-child-failed", r.ok ? "recovered" : "not-recovered",
      "The agent process behind the chat had exited. LUCID started a replacement the next time the chat needed it and tried to resume the same session.",
      [{ at, what: "The chat agent process was found exited; a replacement was started." }, { at: Date.now(), what: after }]);
  }

  /** The replacement could not be spawned. One incident per revival; `reviveId` stays so the next start()
   *  still resumes the session instead of silently starting fresh. */
  private failRevival(e: unknown): void {
    this.revivePending = false;
    this.recordRecovery("agent-child-failed", "not-recovered",
      "The agent process behind the chat had exited, and LUCID could not start a replacement. It will try again with the next message.",
      [{ at: Date.now(), what: `Starting a replacement agent process failed (${errText(e)}).` }]);
  }

  /** Has the ladder spent its recovery budget and pinned at `quiet`? Mirrors health_watch's recoverOrStop:
   *  a quiet verdict with the budget spent, on a frame where the ladder WOULD otherwise recover (a dead
   *  child, or a turn silent past recoverMs with no tool call open). */
  private ladderExhausted(v: HealthVerdict, i: HealthInput): boolean {
    if (v.action !== "quiet" || i.episode.recovers < HEALTH_DEFAULTS.maxRecovers) return false;
    return i.dead || (i.busy && !i.compacting && i.openCalls === 0 && v.silentMs >= HEALTH_DEFAULTS.recoverMs);
  }

  /** Configure where recovery bookkeeping goes. dev.ts wires the last-session persister (it owns PORT);
   *  tests point the incident directory and log at a temp dir. */
  configureRecovery(opts: { persistSession?: (id: string) => void; incidentDir?: string; acpLog?: string }): void {
    if (opts.persistSession) this.persistSession = opts.persistSession;
    if (opts.incidentDir) this.incidentsDir = opts.incidentDir;
    if (opts.acpLog) this.acpLogOverride = opts.acpLog;
  }

  /** POST /api/recovery/resume: a VERIFIED resume of `id` as the master session. Unlike loadSession (the
   *  sidebar, which swallows a failed load), ok is true only when omp accepted the session/load. A failure
   *  records a session-unrecoverable incident and leaves no session, so the next prompt starts fresh.
   *  Serialized with the watchdog. `id` is shape-validated by the route. */
  async resumeSession(id: string): Promise<{ ok: boolean; sessionId?: string; error?: string; incidentId?: string }> {
    if (this.healthBusy) return { ok: false, error: "A recovery is already in progress. Try again in a moment." };
    this.healthBusy = true;
    const at = Date.now();
    try {
      this.clearTurnRecovery();
      if (this.sessionId === id && this.acp && !this.acp.isDead) return { ok: true, sessionId: id };
      let r: { ok: boolean; error?: string };
      try {
        await this.start();
        r = await this.loadVerified(id);
      } catch (e) {
        this.sessionId = null;
        r = { ok: false, error: errText(e) };
      }
      if (r.ok) return { ok: true, sessionId: id };
      this.memoryRecallDelivered = false; // a fresh session gets the one-time recall again
      const incidentId = this.recordRecovery("session-unrecoverable", "not-recovered",
        "LUCID tried to reopen the previous chat session and the agent could not load it. A new chat session starts with the next message.",
        [{ at, what: "Resuming the previous chat session was requested." }, { at: Date.now(), what: `The agent could not load it (${r.error ?? "unknown error"}).` }]);
      return { ok: false, error: "The previous chat session could not be loaded. A new session will start with your next message.", ...(incidentId ? { incidentId } : {}) };
    } finally {
      this.healthBusy = false;
      this.healthActivityAt = Date.now();
    }
  }

  /** POST /api/recovery/recover: the window asks for the same in-place recovery the watchdog performs
   *  (cancel, drop the child tree, respawn, session/load the same id), on demand. Serialized with the
   *  watchdog through `healthBusy`. A live turn is marked exactly as the watchdog marks it, so its run
   *  resumes in place (bounded by RESUME_MAX_PER_RUN). The user acting restores the watchdog's budget. */
  async recoverMaster(): Promise<{ ok: boolean; sessionId: string | null; reason: string; incidentId?: string }> {
    if (this.healthBusy) return { ok: false, sessionId: this.sessionId, reason: "A recovery is already in progress. Try again in a moment." };
    this.healthBusy = true;
    const now = Date.now();
    const hadSession = this.sessionId !== null;
    const wasDead = this.acp?.isDead ?? false;
    try {
      console.error("[recover] recovery of the master agent process requested from the window");
      const reason = "Recovery was requested from the window, so the harness is canceling and respawning the agent process in place.";
      this.lastHealth = { action: "recover", reason, at: now };
      try { this.listener?.({ type: "health", action: "recover", reason }); } catch { /* stream gone */ }
      if (this.recoveryTurn?.running) {
        this.recoverMark.set({ reason, at: now, silentMs: Math.max(0, now - this.healthActivityAt), pending: pendingSnapshot(this.openCalls, now).map((p) => p.label) });
      }
      const pending = this.healthRecover();
      this.recovering = pending;
      const r = await pending;
      this.healthEpisode = newEpisode(Date.now());
      const result = !r.ok ? `The agent process could not be recovered (${r.error ?? "unknown error"}).${hadSession ? " The next message starts a new chat session." : ""}`
        : hadSession ? "The agent process was restarted and the chat session was resumed."
        : "The agent process was restarted. No chat session was open.";
      const incidentId = this.recordRecovery("agent-child-failed", r.ok ? "recovered" : "not-recovered",
        "The chat stopped making progress and recovery was requested from the window. LUCID canceled the turn, restarted the agent process, and tried to resume the same session.",
        [{ at: now, what: `Recovery was requested from the window (agent process ${wasDead ? "had exited" : "was still running"}).` }, { at: Date.now(), what: result }]);
      return { ok: r.ok, sessionId: this.sessionId, reason: result, ...(incidentId ? { incidentId } : {}) };
    } finally {
      this.healthBusy = false;
      this.healthActivityAt = Date.now();
    }
  }

  /** Start/stop the self-watch ticker. dev.ts owns the lifecycle so tests can drive healthTick directly.
   *  Unref'd: a watchdog must never be the reason the process refuses to exit. */
  startHealthWatch(intervalMs = 30_000): void {
    if (this.healthTimer) return;
    this.healthTimer = setInterval(() => { void this.healthTick().catch(() => {}); }, intervalMs);
    (this.healthTimer as { unref?: () => void }).unref?.();
  }

  stopHealthWatch(): void {
    if (this.healthTimer) clearInterval(this.healthTimer);
    this.healthTimer = null;
  }

  // Serializes utility completions so they never clobber a concurrent chat turn's listener.
  private utilLock: Promise<void> = Promise.resolve();
  /** Side completions queued or running on utilLock (P-ASKLUCID.SPEED1: a new one reports "queued" when > 0). */
  private utilPending = 0;
  // P-KG-INGEST.3 (ADR-0081): lets background extraction (complete()) yield to a live chat turn on the
  // SHARED connection (the fallback path below). Superseded by the dedicated util connection when available.
  private chatGate = new ChatGate();

  // P-KG-INGEST.4 (ADR-0085): a SECOND, dedicated omp connection for utility completions (import / AI-learn
  // extraction + the /goal checker). It runs TRULY concurrently with chat — separate process, separate
  // event sink — so a long AI ingest never touches the chat connection. Fail-safe: if this second omp can't
  // spawn, complete() falls back to the shared connection (with the ChatGate so chat still preempts).
  private utilAcp: ACPClient | null = null;
  private utilStarting: Promise<ACPClient | null> | null = null;
  private utilSink: ((text: string) => void) | null = null; // active util completion's text collector

  /** P-ASKLUCID.SPEED1: one fresh, MCP-free throwaway session opened ahead of time on the util connection (model
   *  already set), so the next text-only completion skips session/new and the model switch: measured 5 to 17 s
   *  per Ask Lucid answer on a loaded machine. Used once, then closed; never shared, never prompted twice. */
  private spare: { acp: ACPClient; sid: string; model: string | undefined; cwd: string; at: number } | null = null;
  private spareWarming: Promise<void> | null = null;

  /** Open the spare for `model` if there is none (or it is stale or for another model). Best effort: a failure
   *  just means the next completion opens its own session, as before. CUI lockdown pins the model the same way a
   *  completion does; a refused pin warms nothing. */
  warmSpare(model: string | undefined): Promise<void> {
    const pin = this.completionModel(model);
    if (!pin.ok) return Promise.resolve();
    const fresh = this.spare && !this.spare.acp.isDead && this.spare.model === pin.model && Date.now() - this.spare.at < SPARE_MAX_AGE_MS;
    if (fresh || this.spareWarming) return this.spareWarming ?? Promise.resolve();
    this.spareWarming = (async () => {
      try {
        this.dropSpare();
        const acp = await this.startUtil();
        if (!acp) return;
        const cwd = currentWorkspace();
        const s: any = await acp.request("session/new", { cwd, mcpServers: [] }, { timeoutMs: SESSION_MS });
        const sid: string | null = s?.sessionId ?? s?.id ?? null;
        if (!sid) return;
        if (pin.model) {
          const ok = await acp.request("session/set_config_option", { sessionId: sid, configId: "model", value: pin.model }, { timeoutMs: SESSION_MS }).then(() => true, () => false);
          if (!ok) { acp.request("session/close", { sessionId: sid }, { timeoutMs: SESSION_MS }).catch(() => {}); return; }
        }
        this.spare = { acp, sid, model: pin.model, cwd, at: Date.now() };
      } catch { /* the next completion opens its own session */ }
      finally { this.spareWarming = null; }
    })();
    return this.spareWarming;
  }
  /** The spare, if it fits this call (same connection, model and workspace, MCP-free, not stale); taken = gone. */
  private takeSpare(acp: ACPClient, model: string | undefined, noMcp: boolean): string | null {
    const s = this.spare;
    if (!s || !noMcp || s.acp !== acp || s.model !== model || s.cwd !== currentWorkspace() || Date.now() - s.at >= SPARE_MAX_AGE_MS) return null;
    this.spare = null;
    return s.sid;
  }
  private dropSpare(): void {
    const s = this.spare;
    this.spare = null;
    if (s && !s.acp.isDead) s.acp.request("session/close", { sessionId: s.sid }, { timeoutMs: SESSION_MS }).catch(() => {});
  }

  /** Lazily spawn the dedicated util omp. Returns null on spawn failure (→ shared-connection fallback). */
  private async startUtil(): Promise<ACPClient | null> {
    if (this.utilAcp?.isDead) this.utilAcp = null; // a dead connection is worse than none: it never answers
    this.utilIdle?.used();
    if (this.utilAcp) return this.utilAcp;
    if (!this.utilStarting) {
      this.utilStarting = (async () => {
        let spawned: ACPClient | null = null;
        try {
          while (this.folderHold) await this.folderHold; // P-AGENT.FOLDER1: same rule as start()
          await savedKeysReady();
          this.applyAttributionEnv(); // same env threading as the chat spawn
          // P-GATE-PATH.1 (ADR-0356): the util connection is a real omp child running real tools, so it
          // gets the same refusal as the chat spawn. Returning null degrades to the shared (also gated)
          // connection; it never becomes an ungated shortcut. Logged because the catch below is silent.
          // Security review residual: the util child inherits the engine env (global provider keys, credential
          // env) and runs real tools, so it gets the same fail-closed redaction hook as master and lanes, last.
          const args = sessionArgs({ ...SIDE_SESSION, repo: resolvedRepo().root, configs: await ompConfigs() }); // throws when a protecting file is missing
          const [utilCmd, ...utilHead] = ompSessionLaunch(ompBin(), currentWorkspace());
          const acp = spawned = new ACPClient(utilCmd!, [...utilHead, "acp", ...args], currentWorkspace(), vaultRedactEnv({}));
          // A util completion is TEXT-ONLY: collect assistant text into the active sink, ignore everything
          // else (no tool calls, no permissions, no gate-block surfacing — that's the chat connection's job).
          acp.onNotify = (method: string, params: any) => {
            if (method !== "session/update") return;
            const u = params?.update ?? params;
            if (u?.sessionUpdate === "agent_message_chunk" && u.content?.type === "text") this.utilSink?.(u.content.text);
          };
          acp.onRequest = async () => ({}); // no interactive permissions during extraction
          acp.onStderr = () => { /* no tools here → nothing to surface */ };
          // If this second omp dies, FORGET it, otherwise every later completion is handed a corpse and
          // waits on a connection that can never answer (the import would sit at 0 forever).
          acp.onExit = () => { if (this.utilAcp === acp) this.utilAcp = null; this.utilSink = null; };
          acp.start();
          await acp.request("initialize", { protocolVersion: 1, clientCapabilities: { fs: { readTextFile: false, writeTextFile: false } } }, { timeoutMs: HANDSHAKE_MS });
          this.utilAcp = acp;
          this.utilIdle?.used();
          return acp;
        } catch (e) {
          const refused = refusalIn(e instanceof Error ? e.message : ""); // ADR-0853: said here, since the caller only gets null
          if (refused) console.error(`[acp:util] ${refused}`);
          // Handshake timed out or the spawn failed: kill the half-open child so it can't linger, and
          // report null so complete() falls back to the shared connection instead of waiting on a corpse.
          try { spawned?.stop(); } catch { /* ignore */ }
          this.utilAcp = null;
          return null;
        }
      })();
    }
    const acp = await this.utilStarting;
    this.utilStarting = null; // allow a retry on a later call if this spawn failed
    return acp;
  }

  /** One-shot, non-streaming completion in a THROWAWAY session — never touches the chat
   *  session, persona, or recall. Returns the aggregated assistant text ("" on any failure).
   *  Serialized via utilLock so it can't race a chat turn. Used by the import model-extractor:
   *  the model only ever sees text that already passed the scanner gate, and tool-call events
   *  (if any) are ignored — only assistant text is collected. */
  async complete(system: string, user: string, opts: CompleteOpts = {}): Promise<string> {
    if (this.utilPending > 0) opts.onPhase?.("queued"); // another side completion holds utilLock
    this.utilPending++;
    const run = this.utilLock.then(async () => {
      if (opts.signal?.aborted) return "";
      // Hard ceiling for the WHOLE attempt. Every inner await is individually bounded, but this is the
      // backstop that guarantees utilLock always advances, so a batch import can never wedge on one call.
      const deadline = deadlineSignal(COMPLETE_MS, opts.signal);
      try {
        if (!this.catalogKnown()) await this.start(); // the list of models below comes from it
        // CUI lockdown: a throwaway util session starts on omp's DEFAULT model (a direct provider), so under
        // lockdown the model is always pinned through the same governed clamp as a turn, or refused + audited.
        const pin = this.completionModel(opts.model);
        if (!pin.ok) {
          emitSecurityEvent({ category: "egress", type: "egress_decision", decision: "block", severity: "high", tool: "complete-lockdown", reason: (pin.error ?? "no allowed model").slice(0, 200), sessionId: this.sessionId ?? undefined });
          return "";
        }
        // P-KG-INGEST.4: prefer the DEDICATED util connection (true concurrency, never touches chat). If it
        // couldn't spawn, fall back to the shared connection with the ChatGate (chat preempts, max 1 extraction).
        const util = await this.startUtil();
        const fb = opts.fallbackModel && opts.fallbackModel !== opts.model ? this.completionModel(opts.fallbackModel) : null;
        const inner = { ...opts, model: pin.model, fallbackModel: fb?.ok ? fb.model : undefined, signal: deadline.signal };
        if (!util) await this.start();
        return completionPath(!!util) === "dedicated" ? await this.completeOn(util!, system, user, inner) : await this.completeShared(system, user, inner);
      } catch { return ""; } // start()/startUtil() can now REJECT (timeout); an extraction failure is just "no facts"
      finally { deadline.dispose(); }
    });
    this.utilLock = run.then(() => {}, () => {}); // next complete() waits for this one
    void this.utilLock.then(() => { this.utilPending--; this.utilIdle?.used(); });
    return run;
  }

  /** Put a throwaway session on `opts.model`, else (P-ASKLUCID.MODEL1) on `opts.fallbackModel` when omp refuses
   *  the first, and tell `onModel` which one it runs. False = stop: under CUI lockdown a session omp would leave
   *  on its default (direct) model is never used. No model asked = omp's default, as before. */
  private async pinSessionModel(acp: ACPClient, sid: string, opts: CompleteOpts, signal?: AbortSignal): Promise<boolean> {
    if (!opts.model) { opts.onModel?.(undefined); return true; }
    const set = (value: string): Promise<boolean> =>
      acp.request("session/set_config_option", { sessionId: sid, configId: "model", value }, { timeoutMs: SESSION_MS, signal }).then(() => true, () => false);
    if (await set(opts.model)) { opts.onModel?.(opts.model); return true; }
    if (opts.fallbackModel && (await set(opts.fallbackModel))) { opts.onModel?.(opts.fallbackModel); return true; }
    if (this.asksageLocked()) return false; // CUI lockdown: never fall back to omp's default (direct) model
    opts.onModel?.(undefined);
    return true;
  }

  /** Run a completion on the DEDICATED util connection (P-KG-INGEST.4): independent process + sink, so it
   *  never swaps the chat listener and never needs to yield to chat. Serialized via utilLock, so utilSink
   *  is never contended. */
  private async completeOn(acp: ACPClient, system: string, user: string, opts: CompleteOpts): Promise<string> {
    const signal = opts.signal;
    let sid: string | null = null;
    let text = "";
    let idle: ReturnType<typeof setTimeout> | undefined;
    let onStall: (e: Error) => void = () => {};
    try {
      // P-ASKLUCID.SPEED1: a warm spare (opened ahead, model already set) skips both round trips below.
      sid = this.takeSpare(acp, opts.model, !!opts.noMcp);
      if (sid) opts.onModel?.(opts.model);
      else {
        opts.onPhase?.("starting");
        const s: any = await acp.request("session/new", { cwd: currentWorkspace(), mcpServers: opts.noMcp ? [] : mcpServersForAcp() }, { timeoutMs: SESSION_MS, signal });
        sid = s?.sessionId ?? s?.id ?? null;
        if (!sid) return "";
        if (!(await this.pinSessionModel(acp, sid, opts, signal))) return "";
      }
      const IDLE = opts.idleMs ?? 60_000;
      const arm = () => { clearTimeout(idle); idle = setTimeout(() => onStall(new Error("stall")), IDLE); };
      this.utilSink = (t) => { arm(); if (!text) opts.onPhase?.("writing"); text += t; };
      arm();
      const stall = Promise.withResolvers<never>();
      onStall = stall.reject;
      stall.promise.catch(() => {}); // the race below handles it; keep it from surfacing as unhandled
      await Promise.race([
        acp.request("session/prompt", { sessionId: sid, prompt: completionPrompt(system, user, opts) }, { signal }),
        stall.promise,
      ]);
      return text;
    } catch { return text; }
    finally {
      clearTimeout(idle);
      this.utilSink = null;
      this.turnDiag(`complete.util chars=${text.length}`);
      // Cancel a still-running turn before closing, else omp keeps generating into a dead session.
      if (sid && signal?.aborted) { try { acp.notify("session/cancel", { sessionId: sid }); } catch { /* best-effort */ } }
      if (sid) acp.request("session/close", { sessionId: sid }, { timeoutMs: SESSION_MS }).catch(() => {});
    }
  }

  /** Fallback path: run on the SHARED chat connection, swapping the listener + yielding to a live chat turn
   *  via the ChatGate (P-KG-INGEST.3). Used only when the dedicated util omp couldn't spawn. */
  private async completeShared(system: string, user: string, opts: CompleteOpts): Promise<string> {
    const signal = opts.signal;
    const prev = this.listener;
    let sid: string | null = null;
    let text = "";
    let idle: ReturnType<typeof setTimeout> | undefined;
    let onStall: (e: Error) => void = () => {};
    let myListener: ((e: ChatEvent) => void) | null = null;
    try {
      // Chat preempts extraction here, but a chat turn whose end() never fires must not park us forever:
      // the deadline/cancel signal from complete() releases the wait.
      await whenIdleOrAborted(this.chatGate, signal);
      opts.onPhase?.("starting");
      const s: any = await this.acp!.request("session/new", { cwd: currentWorkspace(), mcpServers: opts.noMcp ? [] : mcpServersForAcp() }, { timeoutMs: SESSION_MS, signal });
      sid = s?.sessionId ?? s?.id ?? null;
      if (!sid) return "";
      if (!(await this.pinSessionModel(this.acp!, sid, opts, signal))) return "";
      const IDLE = opts.idleMs ?? 60_000;
      const arm = () => { clearTimeout(idle); idle = setTimeout(() => onStall(new Error("stall")), IDLE); };
      myListener = (e: ChatEvent) => { arm(); if (e.type === "token") { if (!text) opts.onPhase?.("writing"); text += e.text; } };
      this.listener = myListener;
      arm();
      const stall = Promise.withResolvers<never>();
      onStall = stall.reject;
      stall.promise.catch(() => {}); // the race below handles it; keep it from surfacing as unhandled
      await Promise.race([
        this.acp!.request("session/prompt", { sessionId: sid, prompt: completionPrompt(system, user, opts) }, { signal }),
        stall.promise,
      ]);
      return text;
    } catch { return text; }
    finally {
      clearTimeout(idle);
      if (sid && signal?.aborted) { try { this.acp?.notify("session/cancel", { sessionId: sid }); } catch { /* best-effort */ } }
      // Only restore if WE are still the active listener (a chat turn may have taken over a long overlap).
      const clobber = myListener !== null && this.listener !== myListener;
      this.turnDiag(`complete.shared clobberAvoided=${clobber} chars=${text.length}`);
      // P-RECOVER.1: restore the previous listener only if it is still the live turn's sink. A turn cleared
      // meanwhile (session switch) released its sink, and restoring it would re-create the wedge.
      if (!clobber) this.listener = prev !== null && prev !== this.turnSink ? null : prev;
      if (sid) this.acp?.request("session/close", { sessionId: sid }, { timeoutMs: SESSION_MS }).catch(() => {});
    }
  }
}

export const backend = new Backend();
