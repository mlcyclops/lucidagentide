// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/settings_store.ts
//
// Local GUI settings: username + provider API keys. Stored in `<engine data root>/lucid-gui.json` (ADR-0837;
// ~/.omp/lucid-gui.json before, and still for a standalone engine with no data root) with user-only file
// perms, and injected into the environment so a spawned `omp acp` inherits the keys (env vars are omp's
// primary API-key mechanism). Keys never leave the machine; the HTTP API only ever returns masked status
// (set? + last-4), never the raw key.
//
// ADR-0837: the contained agent can write all of ~/.omp, and this file decides what the next spawn may do
// (the sandbox switch, the workspace it is granted, local providers and the vault entry each sends, remote MCP
// servers, the closed-app jobs switch). So it lives in the engine data root, which the sandbox is never given.
// The omp `--config` overlays and the engine vault stay where they were (ompStateFile): omp reads the overlays
// from inside the sandbox, and the vault's OS key-store account is tied to its folder.
//
// P-VAULT-KEYS.1 (ADR-0472): the secret fields (provider keys, named-account keys, MCP bearer tokens,
// the TURN credential) live in the engine's OS vault (engine_vault.ts), not in lucid-gui.json. load()
// hydrates them back into the same GuiSettings shape, so every consumer is unchanged; save() seals them
// first and writes the file without them. With no usable OS vault the file keeps them (0600), as before.
//
// (OAuth is handled separately via omp's own credential vault / auth-broker -
//  that's the more secure path and omp owns the storage there.)

import { closeSync, constants, copyFileSync, existsSync, fstatSync, fsyncSync, lstatSync, mkdirSync, openSync, readdirSync, readFileSync, realpathSync, renameSync, statSync, unlinkSync, writeFileSync, type Stats } from "node:fs";
import { randomUUID } from "node:crypto";
import { homedir, hostname } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { groupLockSync } from "./common_lock.ts";
import { errCode, RETRYABLE, withRetry, writeAtomic as writeFileAtomic } from "./atomic_file.ts";
import { engineVaultDir, keyringAnswered, readVault, updateVault, vaultStatus, type VaultDelta, type VaultSource, type VaultStatus } from "./engine_vault.ts"; // P-VAULT-KEYS.1 (ADR-0472), P-VAULT-V2.1 (ADR-0474)
import { engineDataRoot } from "./incident_store.ts"; // ADR-0837: the settings file lives in the engine data root
import { HANDOFF_ENV } from "./engine_handoff.ts";
import { emailDomainAllowed, managedConfig, skipAllowed } from "./managed_config.ts";
import { DEFAULT_JUDGMENT_PROVIDER, parseJudgmentProvider, type JudgmentProvider } from "./judgment_policy.ts"; // P-JEV.1 (ADR-0374) + P-JEV.5
import { bannedJudges, noteJudgeOutcome, type JudgeFailureLedger } from "../harness/judgment/judge_bans.ts"; // P-JEV.5 (ADR-0416)
import { validAccountName, type StoredAccount } from "./account_policy.ts"; // P-ACCT.1 (ADR-0375)
import { remoteAgentMcpServers } from "../harness/mcp/registry.ts";
import { pluginMcpServers } from "./plugins/mcp.ts"; // P-PLUGINS.2 (ADR-0462)
import { DEFAULT_RELAY_URL } from "@oh-my-pi/pi-wire"; // P-COLLAB.3: the public-relay fallback origin
import { baseUrlOrigin, HostConfirmRequired, localProviderOwnVaultRef, sanitizeModelCompat, validateLocalProvider, vaultBindingReasons, type LocalModelDef, type LocalProviderDef } from "./local_providers.ts";
import { isLocalModel } from "./renderer/model_families.ts"; // cloud-only default: explicit-choice migration
import { sanitizeAnnounced } from "./renderer/world_update_keys.ts"; // P-WORLDS.UPDATE1 (ADR-0685); import-free (ADR-0695)
import { isUiPrefKey, isUiPrefValue, sanitizeUiPrefs, type UiPrefKey } from "./renderer/ui_pref_keys.ts"; // P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698); import-free
import { validateCreatorEndpoint, type CreatorEndpointDef } from "./creator_registry.ts"; // CREATOR-0 (ADR-0282)
import { parseResultWindowSetting, type ResultWindowSetting } from "./result_window.ts"; // P-CTX.2b (ADR-0579)
import { parsePerCallModelSetting, type PerCallModelSetting } from "./per_call_model.ts"; // P-MODEL.11 (ADR-0602)
import {
  applySettings, diffSettings, effectsOf, EXPIRED, openChanges, sameJson, settingAt, SETTINGS_UNCONFIRMED, SettingsSender, settingsOwner, type ChangeResult, type SettingsChange, type SettingsEffect,
} from "./settings_path.ts";

// LUCID_GUI_SETTINGS_FILE is a supported instance-isolation seam. Creator and Fleet builds point it at
// their own settings file; tests use the same seam for temporary stores. Read per call so environment
// changes made before engine startup are honored without a module-cache dependency.
const legacySettingsFile = (): string => join(homedir(), ".omp", "lucid-gui.json");
let mainDataRoot: string | null = null;
/** ADR-0837: Electron main hands LUCID_DATA_ROOT to the engine but does not have it in its own environment; it
 *  names its userData here so the settings it reads (local providers, embeddings) are the engine's file. */
export function setSettingsDataRoot(root: string | null): void { mainDataRoot = root; }
/** ADR-0837: the GUI settings file. LUCID_GUI_SETTINGS_FILE (the seam), else `<engine data root>/lucid-gui.json`
 *  (Electron main's userData, also the root `lucid job wake` hands a wake engine), else ~/.omp/lucid-gui.json for
 *  a standalone engine with no data root outside ~/.omp. */
export function settingsFile(): string {
  const explicit = process.env.LUCID_GUI_SETTINGS_FILE;
  if (explicit) return explicit;
  const root = mainDataRoot !== null ? engineDataRoot(mainDataRoot) : engineDataRoot();
  return root ? join(root, "lucid-gui.json") : legacySettingsFile();
}
/** ADR-0837: the file whose folder holds the omp `--config` overlays and the engine vault: the seam's file, else
 *  ~/.omp/lucid-gui.json. Neither moved with the settings: omp reads the overlays from inside the sandbox (LUCID
 *  rewrites them before every spawn), and the vault's OS key-store account is derived from its folder. */
export function ompStateFile(): string {
  return process.env.LUCID_GUI_SETTINGS_FILE || legacySettingsFile();
}

/**
 * ADR-0837: copy the settings file and its `.bak` from ~/.omp to the data-root location once, when that file does
 * not exist yet (the first start of a build that keeps settings in the data root). Never overwrites, never deletes
 * the old copy (an older build still reads it; this one never does again), never throws. Not for the seam, and
 * not for the Creator build, whose settings never lived in ~/.omp. True when the data-root file now exists from
 * this copy.
 */
export function migrateLegacySettings(file: string = settingsFile(), legacy: string = legacySettingsFile()): boolean {
  if (process.env.LUCID_GUI_SETTINGS_FILE || file === legacy || existsSync(file) || !existsSync(legacy)) return false;
  try {
    mkdirSync(dirname(file), { recursive: true });
    alone(file, () => {
      for (const [from, to] of [[legacy, file], [bakFile(legacy), bakFile(file)]] as const) {
        try { copyFileSync(from, to, constants.COPYFILE_EXCL); } catch { /* no .bak, or another process copied first */ }
      }
    });
  } catch (e) {
    console.error(`[settings] could not copy ${legacy} to ${file}: ${String((e as Error)?.message ?? e).slice(0, 160)} (ADR-0837)`);
    return false;
  }
  const ok = existsSync(file);
  if (ok) console.error(`[settings] settings now live in ${file}; ${legacy} is no longer read (ADR-0837)`);
  return ok;
}

// P-MCP.1 (ADR-0020): one configured MCP server. The token is a bearer credential sent as an
// Authorization header to a remote (HTTP/SSE) MCP server.
export interface McpServerEntry {
  id: string;
  name: string;
  transport: "http" | "sse";
  url: string;
  token?: string;
  /** The token's name in the vault; absent: `mcp:<id>`, "": no token (docs/parity/settings-path.md, "Secrets"). */
  tokenRef?: string;
  enabled: boolean;
}

// ADR-0088 (P-ROLE.1): the four onboarding roles. A role is a COSMETIC presentation preset — it
// shapes which surfaces are foregrounded by default. It never reads into or weakens the security
// gate (invariant #3). Unset folds to "developer", the safe, full-surface default.
// P-AVATAR.1 (ADR-0251): "lucid-agent" is the ONE behavioral role - it additionally drives the immersive
// stage layout (rails hidden). The other four stay cosmetic; none of them ever gates security (invariant #3).
export type UserRole = "developer" | "security" | "manager" | "executive" | "lucid-agent";
export const USER_ROLES: UserRole[] = ["developer", "security", "manager", "executive", "lucid-agent"];

export interface GuiSettings {
  username?: string;
  // Corporate email — the attribution identity for code-activity / per-model LOC (ADR-0030).
  // Prompted on first open if unset. Stored locally only (like username); never sent off-host.
  email?: string;
  // How code activity is attributed. "email" = use `email`; "workstation" = the user skipped the
  // email prompt, so fall back to the machine hostname (still traceable, still rolls up to the
  // dashboard / MCP push). `undefined` = not decided yet → show the first-open prompt.
  attributionMode?: "email" | "workstation";
  // Provider API keys + config, by env var. P-VAULT-KEYS.1 (ADR-0472): held in the engine OS vault and
  // hydrated by load(); in lucid-gui.json only when no OS vault is usable (0600 fallback).
  keys?: Record<string, string>;
  workspace?: string;
  recentWorkspaces?: string[];
  // P-SESS-ARCHIVE.1 (ADR-0517): the session auto-archive rule (sessions.ts archivePolicy clamps it on read).
  sessionArchive?: { auto?: boolean; days?: number; spokeDays?: number };
  // P-REPORT.9 (ADR-0162): repos the user wants INCLUDED IN REPORTS but not necessarily opened as the
  // active workspace. Tracked separately from `workspace`/`recentWorkspaces` so adding a report target
  // never restarts the omp session. The Reports repo picker offers the union of all three.
  reportRepos?: string[];
  // AskSage gov gateway (ADR-0007): non-secret base URL + lockdown flag. The key
  // itself lives in `keys.ASKSAGE_API_KEY` like any other provider key.
  asksageBaseUrl?: string;
  asksageOnly?: boolean;
  // ADR-0219: per chat-session CUI vs Search mode. Under lockdown, a "cui" session blocks ALL public egress
  // (spillage protection); a "search" session allows web search (the user affirmed no CUI datasets). Absent/
  // unknown ⇒ "cui" (fail-closed). Keyed by omp session id; pruned to a bounded size.
  sessionModes?: Record<string, "cui" | "search">;
  // P-JEV.1 (ADR-0374) + P-JEV.5 (ADR-0416): the judgment backend (none | auto | typesafe | llm) as the USER
  // chose it. The value omp is told comes from judgment_policy.resolveJudgmentProvider, which pins `llm` under
  // lockdown; the stored choice is kept so lifting the lock restores it. Absent = "none" (judging is opt-in).
  judgmentProvider?: JudgmentProvider; // absent = "none"; explicit "none" is never written
  // P-JEV.5 (ADR-0416): failed judgments per LOCAL judge label (`provider/model`); two or more = banned
  // until reset. P-JEV.6 (ADR-0421): a judge of ANY provider whose account said the model does not exist
  // is banned outright. Fed by the judgment trace, read at every omp spawn.
  judgeFailures?: JudgeFailureLedger;
  // P-ACCT.1 (ADR-0375): named provider accounts. Key accounts carry their secret in `key` (same custody
  // as `keys`: the engine OS vault, ADR-0472); oauth records exist only to carry a rename of an identity that lives in omp's
  // vault. `activeAccount` maps providerId -> accountId ("key:<uuid>" | "oauth:<identityKey>").
  accounts?: Record<string, StoredAccount[]>;
  activeAccount?: Record<string, string>;
  // P-FLEET.L6: fleet full-auto approvals. `fleetAutoApprove` is the default for NEW lanes (per-lane
  // toggles live in the running manager). Enabling auto anywhere is refused server-side until the user
  // has explicitly accepted the risk warning once - `fleetAutoRiskAcceptedAt` records that acceptance
  // (epoch ms). The in-omp security gate still scans every tool call either way; auto-mode only stops
  // asking the human for permission.
  fleetAutoApprove?: boolean;
  fleetAutoRiskAcceptedAt?: number;
  // P-AUTO.FULL2 (ADR-0865): the main chat was last in full auto. The same acceptance covers it.
  mainFullAuto?: boolean;
  /** Prompts that come over an edit link (the user's own phone, a guest) follow the main chat's full auto. Absent: yes. */
  guestFullAuto?: boolean;
  /** Scheduled goals the user put in full auto (`automationDigest`). */
  autoSchedules?: string[];
  // P-WSINIT.1: workspaces already offered the init/.agents-framework popup (path -> epoch ms of the
  // offer). Bounded to the 50 most recent so the map can never grow without limit.
  workspaceSetupAsked?: Record<string, number>;
  // ADR-0221: bring-your-own-embeddings config for SEMANTIC knowledge search (non-AskSage RAG increment 2).
  // Non-secret (baseUrl/model/dim/auth); the token lives in the OS vault behind `vaultRef` and is injected into
  // the dev child env by main as LUCID_EMBEDDINGS_KEY (the Figma/git-PAT vault→env pattern). Off ⇒ lexical only.
  embeddings?: { enabled: boolean; baseUrl: string; model: string; dim: number; authKind: "none" | "bearer" | "apikey"; headerName?: string; vaultRef?: string };
  // Monthly inference-token allowance. AskSage's API reports tokens USED but not
  // the ceiling (admins grant more in the AskSage console - no API to read it), so
  // the limit is a local, user-adjustable value. Everyone starts at 200k.
  asksageLimit?: number;
  // Datasets selected for RAG grounding via AskSage's /query route (ADR-0007).
  asksageDatasets?: string[];
  // Underlying model the "AskSage RAG" (/query) route uses. Default gpt-5.6-luna (newest mid-tier GPT).
  asksageQueryModel?: string;
  // Native AskSage persona id applied server-side on the /query (RAG) route. Unlike
  // the composer persona (scanned + delimited into the prompt), this is just an id
  // passed to AskSage - no untrusted text enters our prompt, so no scan is needed.
  asksagePersona?: string;
  // headroom token-compression proxy (opt-in, on-device). See ADR-0008.
  headroomEnabled?: boolean;
  // P10.3: opt-in live rate-limit probe for API-KEY providers (Anthropic/OpenAI). OFF by default —
  // it makes a tiny request per provider to read the rate-limit headers, which costs a token or two.
  rateLimitProbe?: boolean;
  /** P-WAKE.1 (ADR-0483): run armed scheduled jobs while LUCID is closed (an OS task per armed job). OFF by default;
   *  managed `jobs.allowExternalWake: false` keeps it off whatever this says. */
  jobsExternalWake?: boolean;
  /** P-SANDBOX.12 (ADR-0390): the user's Windows AppContainer switch. "off" = the disclosed passthrough by
   *  choice (no admin needed); absent/"auto" = isolate when the host can. Managed require-isolation wins. */
  sandboxWindowsMode?: "auto" | "off";
  // ADR-0009 Phase D: developer-mode logging view (telemetry + lineage + audit trails, read-only).
  // OFF by default; flips on the "Logs" rail tab. Gated server-side too.
  developerMode?: boolean;
  // P-KG-SYM.1: expose the workspace code graph to the agent as a read-only `codegraph_query` tool.
  codeGraphAgent?: boolean;
  // P-CTX.2b (ADR-0579): the tool-result window. Absent = sized to the chat model ("auto"); "omp" = omp's
  // 50 KB default; a number = a fixed spill threshold in KB. Read through resultWindowSetting().
  resultWindow?: "omp" | number;
  // P-MODEL.11 (ADR-0602): may a subagent call pick its model (omp `task.perCallModel`). Absent = "off".
  // Read through perCallModelSetting().
  perCallModel?: "eval" | "on";
  // P-MCP.1 (ADR-0020): configured MCP servers, fed into omp's session/new mcpServers. Tokens have the
  // same custody as provider keys: the engine OS vault (ADR-0472), this file only as the 0600 fallback.
  mcpServers?: McpServerEntry[];
  // Personalization knowledge graph (ADR-0010, P9.x): opt-in, encrypted-at-rest.
  // OFF by default - no user-fact distillation, recall, or store until enabled.
  personalizationEnabled?: boolean;
  // OFF by default - opt-in richer learning: use the MODEL extractor (one extra model call per
  // turn) instead of the offline heuristic, for semantic facts + relations. Cost vs quality.
  personalAiExtract?: boolean;
  // Active compartment (ADR-0012): work | personal | cui | combined (view). Default personal.
  personalScope?: "work" | "personal" | "cui" | "combined";
  // P-LOC.1 (ADR-0031): the last model omp reported active, persisted so the AI-LOC gate can tag
  // edits with the authoring model from the very first edit of a fresh session (env at spawn).
  lastModel?: string;
  // P-MODELDEF: the model the USER explicitly picked in the picker. DISTINCT from lastModel, which the
  // backend also writes from omp's reported default "did the user deliberately choose a model?". Empty ⇒
  // never chosen ⇒ the renderer boots to the highest-level available model for the active provider.
  chosenModel?: string;
  // fix/v2.5.1-provider-default-models: the explicit-choice marker written by setChosenModel. Absent on
  // values written before the fix; chosenModel() then refuses to restore a LOCAL value (read-time migration).
  chosenModelSource?: "user";
  // P-AUTH.RELOGIN1 (ADR-0640): OAuth providers LUCID has seen signed in, and the model each one displaced
  // when its sign-in was lost (desktop/oauth_relogin.ts). Lets a vanished login be told apart from a fresh install.
  oauthMemory?: { seen: string[]; displaced: Record<string, string> };
  // P-WORLDS.UPDATE1 (ADR-0685): the purchased-world updates already announced, as "<id>@<version>" (newest last,
  // bounded). Engine-side because renderer localStorage is per origin and a port-rolled launch starts empty.
  worldUpdatesAnnounced?: string[];
  // P-IDE.1c (ADR-0029): the user acknowledged the data-sovereignty warning for China-origin models
  // (DeepSeek/Kimi/MiniMax/GLM/…). Until set, those models are hidden from the picker. Off by default.
  chinaModelsAcknowledged?: boolean;
  // The user acknowledged the third-party / non-U.S. / custom "More providers" warning. Until set, that
  // section's provider list stays hidden behind a typed ACKNOWLEDGE gate. Off by default.
  thirdPartyProvidersAcknowledged?: boolean;
  // P-GOAL.6 (ADR-0048): the model the /goal loop's CHECKER runs on, overriding the maker's model.
  // "" / unset = auto (the harness recommends a cheap, capable, recent model from the user's picker).
  checkerModel?: string;
  // P-ASKLUCID.MODEL1: every model id omp's model list has offered on this machine. Right after a start omp lists
  // only its built-in models (Haiku 4.5, not the Haiku 5.5 the picker shows from its last full list), so the
  // small-tier recommendation also considers these, for providers that are live now.
  modelsSeen?: string[];
  // ADR-0088 (P-ROLE.1): the user's chosen role. Cosmetic preset; unset = "developer". Captured at
  // first-run onboarding (before the email step) and switchable in Settings → Profile.
  userRole?: UserRole;
  // P-THEME.1: the chosen app theme id (desktop/renderer/theme.ts). Cosmetic, like userRole. Unset means
  // "never chosen", which follows the OS light/dark preference; a KNOWN id always wins over the OS, since
  // an explicit choice must not be overridden by a system setting change.
  theme?: string;
  // ADR-0089 (P-ROLE.1b): the first-run guided walkthrough has been shown (finished OR skipped).
  // Replay-guard so the tour never re-appears uninvited; the About "Take the tour" button ignores it.
  tourSeen?: boolean;
  // P-WHATSNEW.1 (ADR-0686): the APP_VERSION whose What's new notes the user has seen (or that a fresh install
  // recorded silently). Engine-side on purpose: the renderer's localStorage is per origin and a port-rolled
  // launch (ADR-0458) starts empty. Unset = an install from before the popup existed.
  whatsNewSeen?: string;
  // P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698): renderer preferences (ui_pref_keys.ts: Visualize's view and
  // options, which first-run toasts were seen, Lucid's suggestion memory, the special theme), each the string the
  // renderer kept in localStorage under that key. Engine-side for the same reason as above.
  uiPrefs?: Record<string, string>;
  // P-GOVCUI.1: the first-run "are you a Government/GovCon user handling CUI?" answer. Cosmetic onboarding
  // state (like userRole/tourSeen). `undefined` = not asked yet (drives the first-run gov step); `true` = the
  // user is on the CUI (gov gateway) path; `false` = standard use. It NEVER weakens the gate; the actual
  // sovereignty control is `asksageOnly` (lockdown) + the fail-closed backend clamp (ADR-0217).
  govconCui?: boolean;
  // P-VOICE.1 (ADR-0115): voice (TTS/STT) config.
  // sttProvider: mic engine - "elevenlabs" (cloud Scribe), "whisper" (offline, air-gap/DoD) or "whistle"
  // (CREATOR-WHISTLE, ADR-0432: in-process, ships with LUCID). Default whisper.
  sttProvider?: SttProvider;
  // sttUrl: the offline OpenAI-compatible Whisper server (whisper.cpp / faster-whisper). Default :9000.
  sttUrl?: string;
  // ttsProvider: default engine for the brief podcast + read-aloud.
  ttsProvider?: "elevenlabs" | "openai-tts" | "local-tts" | "dots-tts";
  // dotsTtsUrl: the self-hosted dots.tts service (P-VOICE.6) - normally an SSH -L forward of the DGX's
  // loopback :8084, or an nginx /voice/ proxy URL. Only used when ttsProvider is "dots-tts".
  dotsTtsUrl?: string;
  // ttsDigest: speak a short model-written digest instead of the verbatim reply (P-VOICE.6) - built for
  // slow self-hosted engines (dots.tts synthesizes 5-10s per clip).
  ttsDigest?: boolean;
  // P-VOICE.7: imported voice-endpoint configs (the portable lucid-voice-endpoint contract) + which one
  // is active. Environment data, never code: no box name is ever hardcoded anywhere in LUCID.
  voiceEndpoints?: VoiceEndpointConfig[];
  activeVoiceEndpointId?: string;
  // dotsTtsModel: the checkpoint the active endpoint serves (set by activation; overridable).
  dotsTtsModel?: string;
  // ttsVoice: LEGACY single voice id (an ElevenLabs id — the only engine whose picker worked pre-P-VOICE.2).
  // Superseded by ttsVoices, which remembers a voice PER ENGINE so switching engines never sends a foreign
  // voice id (an ElevenLabs id would 400 against Kokoro). Read as the ElevenLabs fallback, then retired.
  ttsVoice?: string;
  ttsVoices?: Record<string, string>;
  // ttsVoiceFavorites: starred ElevenLabs voice ids (listed first in the picker; also the brief's two hosts).
  ttsVoiceFavorites?: string[];
  // P-VOICE.2 (ADR-0247): ttsAutoSpeak - read every assistant reply aloud as it streams, without clicking the
  // per-message button. OFF by default: it is cloud egress (the reply text goes to the TTS provider) plus
  // per-character cost, so it is strictly opt-in, chosen from the composer's voice chip.
  ttsAutoSpeak?: boolean;
  // P-VOICE.3: ttsConversation - hands-free turn-taking. When the spoken reply ENDS, the mic opens by
  // itself; a longer silence ends your turn and sends it. Requires ttsAutoSpeak (it is the other half of the
  // loop) and is opt-in on top of it: it holds the microphone open between turns.
  ttsConversation?: boolean;
  // P-VOICE.8 (ADR-0400): the user set read-aloud / conversation with their own click at least once, so the
  // LUCID Agent stage never switches them on by itself again.
  ttsReadAloudChosen?: boolean;
  // P-LOCAL.1 (ADR-0135): self-hosted / custom OpenAI-compatible LLM endpoints (Ollama, llama.cpp,
  // vLLM, a DGX box over a VPN tunnel, …). DECLARATIONS only — each carries an opaque `vaultRef`; the
  // API key/token lives ONLY in the OS-encrypted vault (cred_vault.ts), never in this file.
  localProviders?: LocalProviderDef[];
  // P-COLLAB.3 (ADR-0192): live-session collaboration relay. Self-hosted is the DEFAULT posture — a bare
  // public relay is used only when the user opts in. The relay only ever sees ciphertext (E2E), but it is
  // still network egress, so the URL is explicit and, absent both a self-hosted URL and the opt-in,
  // sharing fails closed (no relay authorized → cannot start a share).
  collabRelayUrl?: string;          // wss:// self-hosted relay origin (no /r/… path); empty = none configured
  collabPublicRelayOptIn?: boolean; // allow the public DEFAULT_RELAY_URL fallback when no self-hosted URL is set
  // P-COLLAB.17 (ADR-0202): prefer a DIRECT WebRTC peer-to-peer connection - the relay is used only for the
  // signaling handshake + as an automatic fallback, so session frames never transit the broker when a
  // DataChannel forms. STUN/TURN servers help traverse NAT (empty = LAN/VPN host candidates suffice).
  collabPreferDirectP2P?: boolean;
  collabIceUrls?: string[];         // stun:/turn: server URLs for NAT traversal
  collabTurnUsername?: string;      // TURN long-term credential username (user-local file)
  collabTurnCredential?: string;    // its secret: engine OS vault like provider keys (ADR-0472)
  collabTurnCredentialRef?: string; // its name there; absent: `turn:credential`, "": none (settings-path.md, "Secrets")
  // CREATOR-0 (ADR-0282): Creator integration endpoints (ComfyUI, a dots.tts server, a Suno partner base
  // URL, Blender, Unreal). DECLARATIONS only - each carries an opaque `vaultRef`; the token itself lives
  // in the OS-encrypted vault, exactly like localProviders. Only a Creator build ever writes these.
  creatorEndpoints?: CreatorEndpointDef[];
  // CREATOR-0 (ADR-0283): remote monitoring targets (a DGX Spark, a GPU VM) - a DCGM/Prometheus exporter
  // or a LUCID JSON agent URL plus an optional vault credential NAME. Never a secret value.
  creatorTargets?: CreatorRemoteTargetDef[];
  // P-VAULT-DEST.1 (ADR-0478, Contract C): enterprise secrets-manager destinations the vault backs up to.
  // NON-SECRET config only (vault name, cloud, auth mode, tenant/client ids); a client secret is named by
  // `clientSecretRef`, a vault ref, and resolved just-in-time per call. Read and written by vault_destinations.ts.
  vaultDestinations?: VaultDestination[];
}

/** P-VAULT-DEST.1 (Contract C): the kinds of enterprise secrets manager a destination can be. */
export type VaultDestinationKind = "azure-kv" | "aws-sm" | "gcp-sm" | "hashicorp-vault";
/** P-VAULT-DEST.1 (Contract C): one stored destination. `config` is NON-SECRET (for azure-kv: vaultName,
 *  cloud, auth, tenantId?, clientId?, clientSecretRef? = a vault ref, never the secret). Validated and
 *  written only by vault_destinations.ts. */
export interface VaultDestination {
  id: string;
  name: string;
  kind: VaultDestinationKind;
  config: Record<string, string>;
  autoBackup?: boolean;
  addedAt: number;
}

/** CREATOR-0: the stored shape of a remote monitoring target. Mirrors creator_monitor's RemoteTargetDef
 *  without importing that module (it pulls node child_process in through system_profile). */
export interface CreatorRemoteTargetDef {
  id: string;
  label: string;
  url: string;
  kind: "dcgm-exporter" | "lucid-agent";
  vaultRef?: string;
  enabled: boolean;
}

export const ASKSAGE_DEFAULT_LIMIT = 200_000;

/** Base directory for all personalization artifacts. Defaults to `~/.omp`; `LUCID_PERSONAL_DIR`
 *  relocates the whole set (store, CUI store, audit, exports) as one unit for isolated Creator/Fleet
 *  instances and tests. It changes WHERE the encrypted file lives, never WHETHER content is gated.
 *  The security gate is independent of this path. */
export function personalBaseDir(): string {
  return process.env.LUCID_PERSONAL_DIR || join(homedir(), ".omp");
}
/** Default on-disk location of the encrypted personalization store (P9.1) - work + personal. `base` lets
 *  the Electron main process resolve the Creator flavor's relocated dir (set only in the engine's env). */
export function personalStorePath(base = personalBaseDir()): string {
  return join(base, "lucid-personal.kg.enc");
}
/** P-KGBIO.1 (ADR-0454): the main store's Lucid Vault Protector Spec v1 file (the Hub's `protectors.json`
 *  format): the mandatory password protector plus any Windows Hello / Touch ID protector. */
export function personalProtectorsPath(base = personalBaseDir()): string {
  return join(base, "lucid-personal.kg.protectors.json");
}
/** The SEPARATE encrypted CUI store (P9.5a, ADR-0014) — its own file, DEK, and passphrase, so
 *  one key never decrypts both CUI and non-CUI. */
export function personalCuiStorePath(): string {
  return join(personalBaseDir(), "lucid-cui.kg.enc");
}
/** Metadata-only audit log for personalization exports (P9.4). NDJSON; counts + hashes
 *  only, never fact content (the full, private trail lives encrypted inside the store). */
export function personalAuditPath(): string {
  return join(personalBaseDir(), "lucid-personal-audit.ndjson");
}
/** Default export destinations (P9.4). The CUI archive is deliberately separate. */
export function personalVaultDir(): string { return join(personalBaseDir(), "lucid-vault"); }
export function personalCuiArchiveDir(): string { return join(personalBaseDir(), "lucid-cui-archive"); }
export function setPersonalization(enabled: boolean): GuiSettings {
  const s = load(); s.personalizationEnabled = enabled; save(s); return s;
}
export function setPersonalAiExtract(enabled: boolean): GuiSettings {
  const s = load(); s.personalAiExtract = enabled; save(s); return s;
}
export function setRateLimitProbe(enabled: boolean): GuiSettings {
  const s = load(); s.rateLimitProbe = enabled; save(s); return s;
}
export function setJobsExternalWake(enabled: boolean): GuiSettings {
  const s = load(); s.jobsExternalWake = enabled; save(s); return s;
}
export function setSandboxWindowsMode(mode: "auto" | "off"): GuiSettings {
  const s = load(); s.sandboxWindowsMode = mode; save(s); return s;
}
export function setDeveloperMode(enabled: boolean): GuiSettings {
  const s = load(); s.developerMode = enabled; save(s); return s;
}
export function setCodeGraphAgent(enabled: boolean): GuiSettings {
  const s = load(); s.codeGraphAgent = enabled; save(s); return s;
}
/** P-CTX.2b (ADR-0579): the stored tool-result window choice. Anything unrecognized reads as "auto". */
export function resultWindowSetting(): ResultWindowSetting { return parseResultWindowSetting(load().resultWindow); }
/** Persist the choice. "auto" is stored as absence, so a settings file that never chose stays untouched. */
export function setResultWindowSetting(v: unknown): ResultWindowSetting {
  const next = parseResultWindowSetting(v);
  const s = load();
  if (next === "auto") delete s.resultWindow; else s.resultWindow = next;
  save(s);
  return next;
}
/** P-MODEL.11 (ADR-0602): the stored per-call model choice. Anything unrecognized reads as "off". */
export function perCallModelSetting(): PerCallModelSetting { return parsePerCallModelSetting(load().perCallModel); }
/** Persist the choice. "off" is stored as absence. */
export function setPerCallModelSetting(v: unknown): PerCallModelSetting {
  const next = parsePerCallModelSetting(v);
  const s = load();
  if (next === "off") delete s.perCallModel; else s.perCallModel = next;
  save(s);
  return next;
}

// P-COLLAB.3 (ADR-0192): the authorized live-collab relay, or null when none is (fail-closed). Self-hosted
// wins; the public relay is used only on explicit opt-in. `wsBase` is the origin (no path); `httpBase` is
// its http(s) form for the browser deep link.
export interface CollabRelayConfig { wsBase: string; httpBase: string; label: string; source: "self-hosted" | "public" }
export function collabRelayConfig(): CollabRelayConfig | null {
  const s = load();
  const self = (s.collabRelayUrl ?? "").trim().replace(/\/+$/, "");
  if (self) return { wsBase: self, httpBase: wsToHttp(self), label: originLabel(self), source: "self-hosted" };
  if (s.collabPublicRelayOptIn) {
    const pub = DEFAULT_RELAY_URL.replace(/\/+$/, "");
    return { wsBase: pub, httpBase: wsToHttp(pub), label: `${originLabel(pub)} (public)`, source: "public" };
  }
  return null; // no relay authorized → sharing cannot start
}
export function setCollabRelay(patch: { url?: string; publicOptIn?: boolean }): GuiSettings {
  const s = load();
  if (patch.url !== undefined) s.collabRelayUrl = patch.url.trim();
  if (patch.publicOptIn !== undefined) s.collabPublicRelayOptIn = !!patch.publicOptIn;
  save(s); return s;
}

// P-COLLAB.17 (ADR-0202): the direct-P2P preference + STUN/TURN config. `iceUrls` are stun:/turn: URLs; the
// creds apply to TURN only. Kept in the same user-local file as the relay URL (never committed).
export interface CollabP2PConfig { preferDirect: boolean; iceUrls: string[]; turnUsername?: string; turnCredential?: string }
export function collabP2PConfig(): CollabP2PConfig {
  const s = load();
  return {
    preferDirect: !!s.collabPreferDirectP2P,
    iceUrls: Array.isArray(s.collabIceUrls) ? s.collabIceUrls.filter((u) => typeof u === "string" && u.trim()).map((u) => u.trim()) : [],
    turnUsername: (s.collabTurnUsername ?? "").trim() || undefined,
    turnCredential: (s.collabTurnCredential ?? "").trim() || undefined,
  };
}
export function setCollabP2P(patch: { preferDirect?: boolean; iceUrls?: string[]; turnUsername?: string; turnCredential?: string }): GuiSettings {
  const s = load();
  if (patch.preferDirect !== undefined) s.collabPreferDirectP2P = !!patch.preferDirect;
  if (patch.iceUrls !== undefined) {
    const before = new Set(Array.isArray(s.collabIceUrls) ? s.collabIceUrls : []);
    s.collabIceUrls = patch.iceUrls.filter((u) => typeof u === "string" && u.trim()).map((u) => u.trim());
    // The credential was entered for the TURN servers of that time: a new one gets it only when it comes along. An
    // empty field brings none: the Share form sends one while the vault cannot be read.
    if (!patch.turnCredential?.trim() && s.collabIceUrls.some((u) => /^turns?:/i.test(u) && !before.has(u))) {
      delete s.collabTurnCredential;
      s.collabTurnCredentialRef = "";
    }
  }
  if (patch.turnUsername !== undefined) s.collabTurnUsername = patch.turnUsername.trim();
  if (patch.turnCredential !== undefined) s.collabTurnCredential = patch.turnCredential.trim();
  save(s); return s;
}
function wsToHttp(u: string): string { return u.replace(/^wss:/i, "https:").replace(/^ws:/i, "http:"); }
function originLabel(u: string): string { try { return new URL(u).host; } catch { return u; } }

import type { VoiceEndpointConfig } from "../harness/voice/voice_endpoint.ts"; // P-VOICE.7 portable endpoints
import { applyReadAloudPatch, effectiveReadAloud, touchesReadAloud } from "./voice_flags.ts"; // P-VOICE.8 (ADR-0400)

// P-VOICE.1 (ADR-0115): voice (TTS/STT) config. Effective values with defaults, for the server + UI.
export type SttProvider = "elevenlabs" | "whisper" | "whistle";
const STT_PROVIDERS: Record<SttProvider, true> = { elevenlabs: true, whisper: true, whistle: true };

export interface VoiceSettings {
  sttProvider: SttProvider;
  sttUrl: string;
  ttsProvider: "elevenlabs" | "openai-tts" | "local-tts" | "dots-tts";
  /** P-VOICE.6: base URL of the self-hosted dots.tts service (SSH forward / proxy of the DGX's :8084). */
  dotsTtsUrl: string;
  ttsVoice: string;
  ttsVoiceFavorites: string[];
  ttsAutoSpeak: boolean;
  ttsConversation: boolean;
  /** P-VOICE.6: speak a short digest aloud instead of the verbatim reply (slow-engine mode). */
  ttsDigest: boolean;
  /** P-VOICE.8 (ADR-0400): the user set read-aloud / conversation themselves, so LUCID (the LUCID Agent
   *  stage) never turns them on by its own. Set by any user click on those controls; never cleared. */
  ttsReadAloudChosen: boolean;
  /** P-VOICE.7: imported portable endpoint configs (labels + urls; environment data, never code). */
  voiceEndpoints: VoiceEndpointConfig[];
  activeVoiceEndpointId: string;
  /** P-VOICE.7: model checkpoint for the dots engine (activation sets it; env overrides win). */
  dotsTtsModel: string;
}
export function voiceSettings(): VoiceSettings {
  const s = load();
  const ttsProvider = s.ttsProvider ?? "elevenlabs";
  // P-VOICE.2: the voice is remembered PER ENGINE. `ttsVoice` (pre-P-VOICE.2, when only ElevenLabs had a
  // working picker) is read as the legacy ElevenLabs choice, so an existing install keeps its voice.
  const perProvider = s.ttsVoices?.[ttsProvider];
  const readAloud = effectiveReadAloud(s);
  return {
    sttProvider: s.sttProvider && STT_PROVIDERS[s.sttProvider] ? s.sttProvider : "whisper", // offline is the safe default
    sttUrl: s.sttUrl || process.env.LUCID_STT_URL || "http://localhost:9000",
    ttsProvider,
    ttsVoice: perProvider ?? (ttsProvider === "elevenlabs" ? s.ttsVoice ?? "" : ""),
    ttsVoiceFavorites: Array.isArray(s.ttsVoiceFavorites) ? s.ttsVoiceFavorites : [],
    ttsAutoSpeak: readAloud.ttsAutoSpeak, // opt-in only (cloud egress + per-character cost)
    // P-VOICE.8 (ADR-0400): conversation needs auto-speak; turning auto-speak off clears it (voice_flags.ts),
    // and an older file that still stores it under auto-speak off reads false here.
    ttsConversation: readAloud.ttsConversation,
    dotsTtsUrl: s.dotsTtsUrl || process.env.LUCID_DOTS_TTS_URL || "http://127.0.0.1:8084",
    // Digest is a preference about HOW replies are spoken: it survives auto-speak off but only reads true
    // (and only takes effect) while auto-speak is on.
    ttsDigest: readAloud.ttsDigest && readAloud.ttsAutoSpeak,
    ttsReadAloudChosen: s.ttsReadAloudChosen === true,
    voiceEndpoints: Array.isArray(s.voiceEndpoints) ? s.voiceEndpoints : [],
    activeVoiceEndpointId: s.activeVoiceEndpointId ?? "",
    dotsTtsModel: process.env.LUCID_DOTS_TTS_MODEL || s.dotsTtsModel || "rednote-hilab/dots.tts-soar",
  };
}

/** P-VOICE.7: upsert an imported endpoint (validated upstream by parseVoiceEndpointConfig). Dedupe by
 *  id; a re-import of the same id replaces the stored copy (the Private AI Platform re-exports after edits). The
 *  list is capped defensively - an import can never grow the settings file without bound. */
export function importVoiceEndpoint(cfg: VoiceEndpointConfig): VoiceSettings {
  const s = load();
  const rest = (s.voiceEndpoints ?? []).filter((e) => e.id !== cfg.id);
  s.voiceEndpoints = [cfg, ...rest].slice(0, 20);
  save(s);
  return voiceSettings();
}

/** P-VOICE.7: make an imported endpoint THE speaking engine in one click: url + model + provider all
 *  switch together, so "Send to LUCID" then "Activate" is the whole transfer. Unknown id: no-op. */
export function activateVoiceEndpoint(id: string): VoiceSettings {
  const s = load();
  const cfg = (s.voiceEndpoints ?? []).find((e) => e.id === id);
  if (cfg) {
    s.activeVoiceEndpointId = cfg.id;
    s.dotsTtsUrl = cfg.url;
    s.dotsTtsModel = cfg.model || undefined;
    s.ttsProvider = "dots-tts";
    save(s);
  }
  return voiceSettings();
}

/** P-VOICE.7: forget an imported endpoint. Removing the ACTIVE one keeps the effective url (the user
 *  may have tuned it) but clears the active marker so the UI stops claiming the pairing. */
export function removeVoiceEndpoint(id: string): VoiceSettings {
  const s = load();
  s.voiceEndpoints = (s.voiceEndpoints ?? []).filter((e) => e.id !== id);
  if (!s.voiceEndpoints.length) s.voiceEndpoints = undefined;
  if (s.activeVoiceEndpointId === id) s.activeVoiceEndpointId = undefined;
  save(s);
  return voiceSettings();
}
/** Merge a partial voice-settings patch. Favorites are replaced wholesale (the UI sends the full list).
 *  `ttsVoice` targets whichever engine is selected AFTER this patch applies, so the UI can switch engine and
 *  voice independently and each engine keeps its own remembered voice. */
export function setVoiceSettings(patch: Partial<VoiceSettings>): VoiceSettings {
  const s = load();
  if (patch.sttProvider) s.sttProvider = STT_PROVIDERS[patch.sttProvider] ? patch.sttProvider : "whisper";
  if (patch.sttUrl !== undefined) s.sttUrl = patch.sttUrl.trim() || undefined;
  if (patch.ttsProvider) s.ttsProvider = patch.ttsProvider;
  if (patch.ttsVoice !== undefined) {
    const voices = { ...(s.ttsVoices ?? {}) };
    const target = s.ttsProvider ?? "elevenlabs";
    const id = patch.ttsVoice.trim();
    if (id) voices[target] = id; else delete voices[target];
    s.ttsVoices = Object.keys(voices).length ? voices : undefined;
    if (target === "elevenlabs") s.ttsVoice = undefined; // the per-engine map supersedes the legacy scalar
  }
  if (patch.ttsVoiceFavorites) s.ttsVoiceFavorites = patch.ttsVoiceFavorites.slice(0, 100);
  // P-VOICE.8 (ADR-0400): the read-aloud flags change through the ONE shared rule (voice_flags.ts), applied
  // to the EFFECTIVE flags, so auto-speak off clears conversation for good instead of masking a preference
  // that comes back when auto-speak does. The UI sends checkbox state as a real boolean.
  if (touchesReadAloud(patch)) {
    const next = applyReadAloudPatch(effectiveReadAloud(s), patch);
    s.ttsAutoSpeak = next.ttsAutoSpeak;
    s.ttsConversation = next.ttsConversation;
    s.ttsDigest = next.ttsDigest; // P-VOICE.6
  }
  if (patch.ttsReadAloudChosen === true) s.ttsReadAloudChosen = true;
  if (patch.dotsTtsUrl !== undefined) s.dotsTtsUrl = patch.dotsTtsUrl.trim() || undefined; // P-VOICE.6
  save(s); return voiceSettings();
}

// ── ADR-0088 / ADR-0089 (P-ROLE.1 / .1b): onboarding role + first-run tour state ──────────────
/** Fold any stored/incoming value to a valid role — unknown/empty → the safe "developer" default.
 *  Pure (no file IO) so it is unit-testable without touching the on-disk settings. */
export function normalizeRole(r: string | undefined | null): UserRole {
  return r && (USER_ROLES as string[]).includes(r) ? (r as UserRole) : "developer";
}
/** The user's effective role. Unset or unknown folds to the safe, full-surface "developer" default. */
export function userRole(): UserRole { return normalizeRole(load().userRole); }
/** Whether the user has explicitly chosen a role yet (drives the first-run role step). */
export function roleChosen(): boolean {
  const r = load().userRole;
  return !!r && (USER_ROLES as string[]).includes(r);
}
export function setUserRole(role: UserRole): GuiSettings {
  const s = load(); s.userRole = normalizeRole(role); save(s); return s;
}
/** Whether the first-run walkthrough has already been shown (finished or skipped). */
export function tourSeen(): boolean { return !!load().tourSeen; }
export function setTourSeen(seen: boolean): GuiSettings {
  const s = load(); s.tourSeen = !!seen; save(s); return s;
}
/** P-WHATSNEW.1 (ADR-0686): the version whose What's new notes were last seen, or null when never recorded. */
export function whatsNewSeen(): string | null { return load().whatsNewSeen ?? null; }
/** Records `version` as seen. Only a semver string is stored; anything else is refused (returns false). */
export function setWhatsNewSeen(version: string): boolean {
  if (!/^\d{1,4}\.\d{1,4}\.\d{1,4}(-[0-9A-Za-z.-]{1,40})?$/.test(version)) return false;
  const s = load(); s.whatsNewSeen = version; save(s); return true;
}
/** P-GOVCUI.1: whether the first-run Government/CUI question has been answered (either way) yet. Drives the
 *  first-run gov step so it asks exactly once. */
export function govconCuiChosen(): boolean { return load().govconCui !== undefined; }
/** P-GOVCUI.1: the recorded Government/CUI answer (false when unset). */
export function govconCui(): boolean { return !!load().govconCui; }
export function setGovconCui(v: boolean): GuiSettings {
  const s = load(); s.govconCui = !!v; save(s); return s;
}

// ── P-MCP.1 (ADR-0020): MCP server registry ───────────────────────────────────────
export function listMcpServers(): McpServerEntry[] { return load().mcpServers ?? []; }
/** Add or update (by id) an MCP server. Returns the stored entry. */
export function upsertMcpServer(e: { id?: string; name: string; transport?: "http" | "sse"; url: string; token?: string; enabled?: boolean }): McpServerEntry {
  const s = load(); s.mcpServers = s.mcpServers ?? [];
  const id = e.id || `mcp-${randomUUID().slice(0, 8)}`;
  const entry: McpServerEntry = { id, name: e.name.trim() || "MCP server", transport: e.transport ?? "http", url: e.url.trim(), token: e.token?.trim() || undefined, enabled: e.enabled ?? true };
  // Saved without a token, the entry says that it has none: what the vault holds under its name is not its token.
  if (!entry.token) entry.tokenRef = "";
  const i = s.mcpServers.findIndex((x) => x.id === id);
  if (i >= 0) s.mcpServers[i] = entry; else s.mcpServers.push(entry);
  save(s); return entry;
}
export function removeMcpServer(id: string): void { const s = load(); s.mcpServers = (s.mcpServers ?? []).filter((x) => x.id !== id); save(s); }
export function setMcpServerEnabled(id: string, enabled: boolean): void { const s = load(); const e = (s.mcpServers ?? []).find((x) => x.id === id); if (e) { e.enabled = enabled; save(s); } }
/** The ACP `session/new.mcpServers` array for ENABLED servers (ADR-0020 Decision 6: omp owns the
 *  MCP transport; we only assemble the authenticated config). Bearer token → Authorization header. */
export function mcpServersForAcp(): Record<string, unknown>[] {
  const http = (load().mcpServers ?? [])
    .filter((e) => e.enabled && e.url)
    .map((e) => ({ type: e.transport, name: e.name, url: e.url, headers: e.token ? [{ name: "Authorization", value: `Bearer ${e.token}` }] : [] }));
  // P-AGENTFW.1 (ADR-0147): enabled remote ACP agents (hermes/openclaw) attach as stdio "agent-firewall"
  // MCP servers — omp spawns `lucid agent-firewall --conn <id>`, which scans both directions fail-closed.
  // P-PLUGINS.2 (ADR-0462): every RUNNING plugin that declares `mcp` (desktop/plugins/mcp.ts).
  return [...http, ...remoteAgentMcpServers(), ...pluginMcpServers()];
}
export function setPersonalScope(scope: GuiSettings["personalScope"]): GuiSettings {
  const s = load(); s.personalScope = scope; save(s); return s;
}

// ── P-LOCAL.1 (ADR-0135): Local Providers registry ────────────────────────────────────────────
// Persist ONLY the declaration. `vaultRef` is an opaque handle into the OS-encrypted vault; the
// secret itself never reaches this file (fail-closed: a def failing validateLocalProvider throws,
// and any stray secret-ish field is stripped before write).
export function listLocalProviders(): LocalProviderDef[] { return load().localProviders ?? []; }
/** Whether the engine vault holds `ref`; null when it cannot be read (callers treat that as held). */
export function vaultHoldsRef(ref: string): boolean | null {
  const v = readVault(keyVaultDir());
  return v.problem ? null : Object.hasOwn(v.secrets, ref);
}
/** Add or update (by id) a Local Provider. Validates first (invalid → throws, never persisted) and
 *  writes a CLEAN copy carrying only known fields (no inline secret can ride along). A save that would
 *  send an existing vault entry to a new host, or rebind a keyed provider (vaultBindingReasons), throws
 *  HostConfirmRequired unless `confirmOrigin` names that exact origin AND `confirmVaultRef` that exact vault
 *  entry ("" for none): the user saw both and said yes. A confirm for anything else is no confirm. */
export function upsertLocalProvider(def: LocalProviderDef, opts: { confirmOrigin?: string; confirmVaultRef?: string } = {}): LocalProviderDef {
  const clean: LocalProviderDef = {
    id: def.id, name: def.name?.trim() ?? "", ompProvider: def.ompProvider, baseUrl: def.baseUrl?.trim() ?? "",
    api: def.api, authKind: def.authKind, vaultRef: def.vaultRef || undefined, headerName: def.headerName?.trim() || undefined,
    zone: def.zone, enabled: def.enabled !== false,
    // CUI lockdown: the DGX enclave attestation is part of the declaration. Carried raw so a non-boolean is
    // REJECTED by validateLocalProvider below (never coerced into an attestation); false is dropped after.
    enclave: def.enclave,
    // P-LOCAL.5: `compat` is part of the DECLARATION (a preset's wire shape), so it has to survive the
    // clean copy or the runtime overlay reads a stored def that lost it and GLM's reasoning stream dies
    // silently. Re-sanitized HERE as well as at emission: this is the file a user hand-edits, and omp
    // discards the whole models.yml on one out-of-enum value.
    models: (def.models ?? []).map((m) => {
      const cm: LocalModelDef = {
        id: m.id, name: m.name?.trim() || undefined, contextWindow: m.contextWindow, maxTokens: m.maxTokens,
        reasoning: m.reasoning || undefined, vision: m.vision || undefined, supportsTools: m.supportsTools,
      };
      const compat = sanitizeModelCompat(m.compat);
      if (compat) cm.compat = compat;
      return cm;
    }),
    createdAt: def.createdAt, updatedAt: def.updatedAt,
  };
  const errs = validateLocalProvider(clean);
  if (errs.length) throw new Error("invalid local provider: " + errs.join("; "));
  if (clean.enclave !== true) delete clean.enclave;
  const s = load(); s.localProviders = s.localProviders ?? [];
  const reasons = vaultBindingReasons(clean, s.localProviders, vaultHoldsRef);
  const origin = baseUrlOrigin(clean.baseUrl) ?? clean.baseUrl;
  const vaultRef = clean.vaultRef ?? "";
  if (reasons.length && (opts.confirmOrigin !== origin || opts.confirmVaultRef !== vaultRef)) throw new HostConfirmRequired(origin, vaultRef, reasons);
  const i = s.localProviders.findIndex((x) => x.id === clean.id);
  const own = localProviderOwnVaultRef(clean.id);
  const unnamed = i >= 0 && s.localProviders[i]!.vaultRef === own && clean.vaultRef !== own;
  if (i >= 0) s.localProviders[i] = clean; else s.localProviders.push(clean);
  if (unnamed) saveDroppingOwnKey(s, clean.id); else save(s);
  return clean;
}
/** A provider's own key was stored for that provider's host. Once the provider is gone or no longer names it, the key
 *  goes too, so a later provider with the same id cannot take it along to another host. In a sender that is when the
 *  owner has confirmed the change: a refused or unanswered one leaves the provider and its key as they were. */
function saveDroppingOwnKey(s: GuiSettings, id: string): void {
  const ref = localProviderOwnVaultRef(id);
  const file = settingsFile();
  const drop = (): void => {
    try {
      if ((sharedFile(file).localProviders ?? []).some((x) => x.id === id && x.vaultRef === ref)) return;
      removeSecrets(engineVaultDir(file), [ref]);
    } catch (e) { console.error(`[settings] ${String((e as Error)?.message ?? e).slice(0, 200)}`); }
  };
  const sent = sender ? saveAsSender(file, s, sender) : (save(s), null);
  if (!sent) return drop();
  // Unanswered: the owner may have written it, so the file is asked again once the change is over everywhere.
  void sent.then((error) => { if (!error) drop(); else if (error === SETTINGS_UNCONFIRMED) setTimeout(drop, UNSURE_MS).unref(); });
}
export function removeLocalProvider(id: string): void {
  const s = load(); s.localProviders = (s.localProviders ?? []).filter((x) => x.id !== id);
  saveDroppingOwnKey(s, id);
}
export function setLocalProviderEnabled(id: string, enabled: boolean): void {
  const s = load(); const e = (s.localProviders ?? []).find((x) => x.id === id); if (e) { e.enabled = enabled; save(s); }
}

// P-PERF.5 (ADR-0132): load() used to read + JSON.parse the file on EVERY call - and nearly every
// request handler calls it (often several times). Memoize the parse on the file's mtime; callers get a
// structuredClone so today's read-modify-save pattern keeps its exact semantics (every load() is an
// independent object - a caller mutating without save() can never corrupt the memo). A missing file is
// just {}; a corrupt one is NOT (P-SETTINGS.1, see below).
// Memo key = mtime AND size: two writes can land in the same mtime tick, but a content change almost
// always changes the byte length too. (Residual blind spot - same-ms, same-size external rewrite -
// is accepted: this process is the file's only writer in practice.)
// stat and read/write go through ONE file descriptor (fstat on the open fd), so the metadata the memo
// is keyed on always describes the exact bytes read/written - no check-then-use race (js/file-system-race).
//
// P-SETTINGS.1 (ADR-0439): the settings file must never be silently wiped. save() used to open the
// file with "w" (truncate) and write in place, and load() turned ANY read/parse failure into {}. An
// engine killed mid-save (the window's frozen-engine restart does exactly that), or a load() racing a
// save(), saw an empty profile; the next read-modify-save then persisted that empty profile, onboarding
// re-ran, and every setting (Windows sandbox off, model, keys) silently reverted to its default. Now:
//   - save() writes a temp file, fsyncs it, and renames it over the original (readers see old or new
//     bytes, never a torn file), after copying the last good file to `<file>.bak`.
//   - load() treats a corrupt file as corrupt, not empty: it keeps the bad bytes aside as
//     `<file>.corrupt-<ts>`, restores `<file>.bak` if that parses, and only then falls back to {}.
//   - Review fixes (2026-10-09): only a MISSING file is {}. A file that exists but cannot be opened or
//     read (a lock that outlives the retries, a permission or I/O error) throws, so no read-modify-save
//     can persist an empty profile over it. A parsed backup is served even when the primary cannot be
//     rewritten. Recovery acts only on the file that failed to parse: if another writer replaced the
//     path after the read, the replacement is loaded, never renamed aside or overwritten.
let loadMemo: { file: string; mtimeMs: number; size: number; s: GuiSettings } | null = null;
const bakFile = (file: string): string => `${file}.bak`;

/** The fs calls whose Windows failure modes P-SETTINGS.1 must survive. Production always uses node:fs;
 *  tests swap entries through _setSettingsIoForTest to hold a lock or land a concurrent save on cue.
 *  The open is NOT swappable: `openFault` runs just before the real openSync and can only throw, so the
 *  descriptor that is fstat'd and read stays visibly an openSync handle (CodeQL js/file-system-race). */
const realIo = { renameSync, statSync, fsyncSync, openFault: null as ((file: string) => void) | null };
const io = { ...realIo };
/** Test-only: replace some of the fs calls above; null restores node:fs. */
export function _setSettingsIoForTest(patch: Partial<typeof realIo> | null): void { Object.assign(io, realIo, patch ?? {}); }

/** How long a save waits for another program that writes the file. That one may be waiting for a keyring. */
const LOCK_WAIT_MS = 5000;
/** The file this process has the lock of. All work under it is synchronous. */
let writing: string | null = null;
/** Read and write the settings file with no other program (LUCID in Rust or TypeScript) doing so meanwhile. The vault's
 *  locks are taken inside this one, never the other way round. Throws when the lock cannot be had: then do not write. */
function alone<T>(file: string, work: () => T): T {
  if (writing === file) return work();
  const folder = dirname(file);
  for (const p of [join(folder, "locks"), join(folder, "locks", "settings-file.lock")]) {
    if (lstatSync(p, { throwIfNoEntry: false })?.isSymbolicLink()) throw new Error("the settings were not saved: the lock of the settings file is a link");
  }
  const lock = groupLockSync(folder, "settings-file", LOCK_WAIT_MS);
  if (!lock) throw new Error("the settings were not saved: another LUCID is writing them. Try again in a moment");
  writing = file;
  loadMemo = null; // two writes in one clock tick can leave the time and the size as they were
  try { return work(); } finally { writing = null; lock.release(); }
}

/** Parse settings bytes; anything that is not a JSON object is corrupt (throws). */
function parseSettings(text: string): GuiSettings {
  const v: unknown = JSON.parse(text);
  if (!v || typeof v !== "object" || Array.isArray(v)) throw new Error("settings file is not a JSON object");
  return v as GuiSettings;
}

/** Write `data` to `path` atomically (atomic_file.ts), renaming and syncing through the test seam above. */
function writeAtomic(path: string, data: string | Uint8Array): { mtimeMs: number; size: number } {
  return writeFileAtomic(path, data, (from, to) => io.renameSync(from, to), (fd) => io.fsyncSync(fd));
}

/** True while `file` is still the exact file whose bytes were read (same identity, size and mtime). */
function samePrimary(file: string, read: Stats): boolean {
  try {
    const now = io.statSync(file);
    return now.ino === read.ino && now.size === read.size && now.mtimeMs === read.mtimeMs;
  } catch { return false; } // gone or unreadable: not ours to touch
}

/** The primary parsed as corrupt: restore the backup if it parses, keep the bad bytes for forensics, and
 *  never act on a path another writer replaced after the read (that writer's save would be lost). */
function recoverCorrupt(file: string, err: unknown, read: { st: Stats; bytes: Buffer }, mayReread: boolean): GuiSettings {
  if (!samePrimary(file, read.st)) {
    if (mayReread) return loadFile(file, false);
    throw new Error(`settings: ${file} kept changing during corrupt-file recovery; refusing to guess`);
  }
  const restored = readBackup(file); // throws while the backup is held: defaults now would replace a good profile
  const why = String((err as Error)?.message ?? err).slice(0, 120);
  const kept = `${file}.corrupt-${Date.now()}`;
  if (!restored) {
    // Nothing to restore: move the bad file aside (copy it if the rename is refused) and start from defaults.
    try { withRetry(() => io.renameSync(file, kept)); } catch {
      try { writeFileSync(kept, read.bytes, { flag: "wx", mode: 0o600 }); } catch (e) {
        // Neither moved nor copied: the next save would replace the only copy of these bytes.
        throw new Error(`settings: ${file} is damaged (${why}) and could not be set aside (${errCode(e) ?? String(e).slice(0, 120)}); it stays as it is`, { cause: e });
      }
    }
    console.error(`[settings] ${file} was unreadable (${why}); no usable backup, starting from defaults.`);
    loadMemo = null;
    return {};
  }
  // A copy, not a rename: the restore below replaces the primary atomically, so the path is never empty.
  try { writeFileSync(kept, read.bytes, { flag: "wx", mode: 0o600 }); } catch { /* best effort */ }
  console.error(`[settings] ${file} was unreadable (${why}); restored the last good copy from ${bakFile(file)}.`);
  try {
    const st = writeAtomic(file, JSON.stringify(restored, null, 2));
    loadMemo = { file, mtimeMs: st.mtimeMs, size: st.size, s: restored };
  } catch (e) {
    // A lock outlived the retries. The parsed backup is still the user's profile: serve it, never {},
    // and let the next load() finish the restore.
    loadMemo = null;
    console.error(`[settings] could not rewrite ${file} from the backup (${errCode(e) ?? String(e).slice(0, 120)}); serving the backup until it can be.`);
  }
  return restored;
}

/** The last good copy; null when there is none or it is damaged too. Throws while another program holds it. */
function readBackup(file: string): GuiSettings | null {
  const copy = bakFile(file);
  let text: string;
  try { text = withRetry(() => { io.openFault?.(copy); return readFileSync(copy, "utf8"); }); } catch (e) {
    if (errCode(e) === "ENOENT") return null;
    throw new Error(`settings: ${copy} exists but cannot be read (${errCode(e) ?? String(e).slice(0, 120)}); refusing to start from an empty profile`, { cause: e });
  }
  try { return parseSettings(text); } catch { return null; }
}

/** The file's bytes with the stat of the same descriptor; bytes null when `known` recognizes the stat, null when there
 *  is no file. */
function readPrimary(file: string, known: (st: Stats) => boolean): { st: Stats; bytes: Buffer | null } | null {
  try {
    let missing = 0;
    for (let attempt = 0; ; attempt++) { // withRetry inlined: fd must stay a direct openSync handle
      try {
        io.openFault?.(file);
        const fd = openSync(file, "r");
        try {
          const st = fstatSync(fd);
          return { st, bytes: known(st) ? null : readFileSync(fd) }; // a locked range refuses the read, not the open
        } finally { closeSync(fd); }
      } catch (e) {
        // On Windows the name can be gone for a moment while a rename replaces the file. A file that was ever
        // replaced has a `.bak`; taking that moment for a first run would go by the defaults.
        if (process.platform === "win32" && errCode(e) === "ENOENT" && missing < 5 && existsSync(bakFile(file))) {
          missing++;
          Bun.sleepSync(5);
          continue;
        }
        if (attempt >= 9 || !RETRYABLE.includes(errCode(e) ?? "")) throw e;
        Bun.sleepSync(15);
      }
    }
  } catch (e) {
    if (errCode(e) === "ENOENT" || errCode(e) === "ENOTDIR") return null; // ENOTDIR: a parent is not a folder, so there is no file
    // It exists but cannot be opened or read (a lock that outlived the retries, a permission or I/O
    // error). An empty profile here is what the next read-modify-save would persist over it.
    throw new Error(`settings: ${file} exists but cannot be read (${errCode(e) ?? String(e).slice(0, 120)}); refusing to treat it as an empty profile`, { cause: e });
  }
}

/** What the file holds. Never changed in place. */
function loadFile(file: string, mayReread: boolean): GuiSettings {
  const memo = loadMemo;
  const read = readPrimary(file, (st) => !!memo && memo.file === file && memo.mtimeMs === st.mtimeMs && memo.size === st.size);
  if (!read) return {}; // missing (first run, or the user deleted it) -> {}
  const { st, bytes } = read;
  if (!bytes) return memo!.s;
  let s: GuiSettings;
  try { s = parseSettings(bytes.toString("utf8")); } catch (e) {
    if (writing === file) return recoverCorrupt(file, e, { st, bytes }, mayReread);
    let failed: unknown;
    try { return alone(file, () => loadFile(file, mayReread)); } catch (e2) { failed = e2; }
    // It cannot be repaired now. The copy is still the user's profile.
    const copy = readBackup(file);
    if (!copy) throw failed;
    return copy;
  }
  loadMemo = { file, mtimeMs: st.mtimeMs, size: st.size, s };
  return s;
}

// ── P-VAULT-KEYS.1 (ADR-0472): secret custody ─────────────────────────────────────────────────────────
// Vault refs: keys[ENV] -> "key:<ENV>", accounts[p][i].key -> "account:<id>", mcpServers[i].token ->
// "mcp:<id>", collabTurnCredential -> "turn:credential". An entry that names its secret (keyRef, tokenRef,
// collabTurnCredentialRef: "<ref>@<hex>", or "" for none) uses that name instead (docs/parity/settings-path.md,
// "Secrets"). loadMemo above holds the file AS WRITTEN (no vaulted secrets); every load() merges the vault in from
// readVault, which is itself memoized on the secrets file's mtime + size, so the effective memo key covers both files.

/** One place in the settings that holds a secret other than `keys`: `o[field]`, named by `o[refField]`. */
interface SecretSlot { o: Record<string, unknown>; field: string; refField: string; base: string }
function secretSlots(s: GuiSettings): SecretSlot[] {
  const out: SecretSlot[] = [];
  const add = (o: unknown, field: string, refField: string, prefix: string): void => {
    if (o && typeof o === "object") out.push({ o: o as Record<string, unknown>, field, refField, base: `${prefix}${(o as { id?: unknown }).id}` });
  };
  for (const list of Object.values(s.accounts ?? {})) if (Array.isArray(list)) for (const a of list) add(a, "key", "keyRef", "account:");
  for (const e of Array.isArray(s.mcpServers) ? s.mcpServers : []) add(e, "token", "tokenRef", "mcp:");
  out.push({ o: s as Record<string, unknown>, field: "collabTurnCredential", refField: "collabTurnCredentialRef", base: "turn:credential" });
  return out;
}
/** The vault ref of a slot's secret; "" when its entry says that it has none, or names one that is not its own. */
function refOf(x: SecretSlot): string {
  const ref = x.o[x.refField];
  if (ref === undefined) return x.base;
  return typeof ref === "string" && ref.startsWith(`${x.base}@`) ? ref : "";
}

/** Visit every vault-owned secret value in `s` as (ref, value); with `strip`, also delete those fields
 *  from `s` (mutates). Empty values are dropped, never vaulted. */
function eachSecret(s: GuiSettings, visit: (ref: string, value: string) => void, strip: boolean): void {
  if (s.keys && typeof s.keys === "object") {
    for (const [env, v] of Object.entries(s.keys)) if (typeof v === "string" && v) visit(`key:${env}`, v);
    if (strip) delete s.keys;
  }
  for (const x of secretSlots(s)) {
    if (!(x.field in x.o)) continue;
    const v = x.o[x.field];
    if (typeof v === "string" && v) visit(refOf(x) || x.base, v);
    if (strip) delete x.o[x.field];
  }
}
function holdsSecrets(s: GuiSettings): boolean {
  let any = false;
  eachSecret(s, () => { any = true; }, false);
  return any;
}
/** The secrets `s` holds, keyed by vault ref. */
function secretsOf(s: GuiSettings): Record<string, string> {
  const out: Record<string, string> = {};
  eachSecret(s, (ref, v) => { out[ref] = v; }, false);
  return out;
}
/** A deep copy of `s` without its secret fields. */
function withoutSecrets(s: GuiSettings): GuiSettings {
  const copy = structuredClone(s);
  eachSecret(copy, () => {}, true);
  return copy;
}
/** Put vaulted secrets back into `s` (mutates). A value already in the file wins: it is what an older
 *  build or a crash between the two writes left there, and the next save moves it into the vault. */
function hydrateSecrets(s: GuiSettings, vault: Readonly<Record<string, string>>): void {
  for (const [ref, v] of Object.entries(vault)) {
    if (!ref.startsWith("key:")) continue;
    const env = ref.slice("key:".length);
    s.keys = s.keys ?? {};
    if (!s.keys[env]) s.keys[env] = v;
  }
  for (const x of secretSlots(s)) {
    const ref = refOf(x);
    if (!x.o[x.field] && ref && vault[ref]) x.o[x.field] = vault[ref];
  }
}

// Several engines share one vault, so a save never writes back a whole map: it sends the vault a DELTA
// (engine_vault.updateVault applies it under a cross-process lock to a freshly decrypted map). The delta is
// measured against what the vault held, per ref, for the object load() returned (`baselines`): only refs
// this caller actually changed are set or deleted, so a stale object can neither drop a key another
// engine added nor bring back one another engine deleted. An object load() did not return (a literal, a
// spread copy) has no baseline: its secrets are set and nothing is deleted.
const baselines = new WeakMap<GuiSettings, Record<string, string | undefined>>();

function deltaFor(s: GuiSettings, current: Record<string, string>, source: VaultSource): VaultDelta {
  const base = baselines.get(s);
  if (!base) return { set: { ...current }, del: [], source };
  const set: Record<string, string> = {};
  for (const [ref, v] of Object.entries(current)) if (base[ref] !== v) set[ref] = v;
  const del = Object.keys(base).filter((ref) => base[ref] !== undefined && current[ref] === undefined);
  return { set, del, source };
}

/** The secrets that the settings file holds itself. */
function secretsIn(file: string): Record<string, string> {
  try { return secretsOf(parseSettings(withRetry(() => readFileSync(file, "utf8")))); } catch { return {}; }
}

/** Write `s`: secrets to the vault first, then the file without them. Returns true when the file was
 *  written stripped. The plaintext fallback (file keeps its secrets, 0600) is decided BEFORE any write and
 *  only when the vault was already not usable; a vault write that fails throws, and the file is left
 *  untouched, so a failed write can never push a secret into lucid-gui.json. A crash between the two
 *  writes leaves the secrets in both places, which is safe: the file value wins on load and moves.
 *  `source` (P-VAULT-V2.1) is the provenance a ref NEW to the vault is recorded with. */
function persist(file: string, s: GuiSettings, source: VaultSource = "typed", expires?: number): boolean {
  for (const x of secretSlots(s)) if (x.o[x.field] && !refOf(x)) delete x.o[x.refField]; // it has a secret again
  const dir = keyVaultDir();
  const current = secretsOf(s);
  const status = vaultStatus(dir);
  let vaulted = false;
  let unused: string[] = [];
  let inFile: Record<string, string> | null = null;
  if (status.state !== "unavailable") {
    const delta = deltaFor(s, current, source);
    // The key store refuses or is silent: a secret that the file itself still holds stays there and is no change.
    if (status.state === "unreadable") for (const [ref, v] of Object.entries(inFile = secretsIn(file))) if (delta.set[ref] === v) delete delta.set[ref];
    const empty = Object.keys(delta.set).length === 0 && delta.del.length === 0;
    if (status.state === "ok") {
      // The owner removes a secret only when the file no longer names it: others read both.
      if (role === "owner") unused = delta.del.splice(0);
      if (delta.del.length || Object.keys(delta.set).length) updateVault(dir, delta);
      vaulted = true;
    } else if (!empty) {
      // Unreadable: a real change starts a fresh vault (the old record is set aside), and that vault must
      // receive every secret this object holds, not just the change. Only when this account's master key
      // is readable: with the key record missing over sealed data, or a file in a newer format,
      // updateVault throws and nothing is written (ADR-0474 security review).
      updateVault(dir, { set: current, del: [], source });
      vaulted = true;
    } // Unreadable and nothing secret changed: leave every secret-related byte as it is.
  }
  // Keep the previous generation as the backup, but never let a corrupt primary overwrite a good backup.
  // Once the vault holds the secrets the backup is written stripped too: plaintext never survives in .bak.
  try {
    const prev = withRetry(() => readFileSync(file, "utf8"));
    const prevS = parseSettings(prev);
    writeAtomic(bakFile(file), vaulted && holdsSecrets(prevS) ? JSON.stringify(withoutSecrets(prevS), null, 2) : prev);
  } catch { /* first save, or the primary is unreadable: leave the existing backup alone */ }
  // While the key store refuses, only the secrets that are in the file already: the others came from the vault.
  const held = inFile;
  const plain = !vaulted && Object.keys(current).every((ref) => !held || ref in held);
  const body = plain ? structuredClone(s) : withoutSecrets(s);
  if (!vaulted && !plain) hydrateSecrets(body, Object.fromEntries(Object.entries(current).filter(([ref]) => ref in held!)));
  const text = JSON.stringify(body, null, 2);
  const st = writeFileAtomic(file, text, (from, to) => {
    if (expires !== undefined && Date.now() > expires) throw new ChangeExpired();
    io.renameSync(from, to);
  }, (fd) => io.fsyncSync(fd));
  loadMemo = { file, mtimeMs: st.mtimeMs, size: st.size, s: JSON.parse(text) }; // as a read gives it: without what is `undefined`
  if (vaulted) baselines.set(s, { ...current });
  if (unused.length) removeSecrets(dir, unused);
  return vaulted;
}
/** The time of a change from outside was over before the file could be put in place; nothing was written. */
class ChangeExpired extends Error {}
/** Take secrets out of the vault that no entry names. The settings are saved already, so this never fails them. */
function removeSecrets(dir: string, refs: string[]): void {
  try { updateVault(dir, { set: {}, del: refs }); } catch (e) {
    console.error(`[settings] an unused secret could not be removed from the OS vault: ${String((e as Error)?.message ?? e).slice(0, 160)}`);
  }
}

const SCRUB_MARKER = "scrub.pending";
const MOVED = "[moved to OS vault]";

/** After a migration: strip the secret fields from `.bak` and every parseable `.corrupt-*` copy, and in
 *  copies that do not parse replace each moved secret VALUE (as written, and JSON-escaped) with
 *  `[moved to OS vault]`, keeping every other byte for forensics. True when nothing was left behind. */
function scrubSecretCopies(file: string, values: readonly string[]): boolean {
  const dir = dirname(file);
  const base = basename(file);
  let names: string[];
  try { names = readdirSync(dir); } catch { return false; }
  // Byte-exact needles (latin1 maps each byte to one char); very short values would shred unrelated bytes.
  const needles = [...new Set(values.filter((v) => v.length >= 6).flatMap((v) => [v, JSON.stringify(v).slice(1, -1)]))]
    .map((n) => Buffer.from(n, "utf8").toString("latin1"))
    .sort((a, b) => b.length - a.length);
  let clean = true;
  for (const name of names) {
    if (name !== `${base}.bak` && !name.startsWith(`${base}.corrupt-`)) continue;
    const path = join(dir, name);
    try {
      const bytes = readFileSync(path);
      let copy: GuiSettings | null = null;
      try { copy = parseSettings(bytes.toString("utf8")); } catch { /* unparseable: redact by value below */ }
      if (copy) {
        if (holdsSecrets(copy)) writeAtomic(path, JSON.stringify(withoutSecrets(copy), null, 2));
        continue;
      }
      const raw = bytes.toString("latin1");
      let text = raw;
      for (const n of needles) text = text.split(n).join(MOVED);
      if (text !== raw) writeAtomic(path, Buffer.from(text, "latin1"));
    } catch { clean = false; }
  }
  return clean;
}

/** Scrub the copies; on any failure leave `scrub.pending` in the vault dir so later loads retry. */
function scrubAfterMigration(file: string, dir: string, values: readonly string[]): void {
  const marker = join(dir, SCRUB_MARKER);
  if (scrubSecretCopies(file, values)) {
    try { unlinkSync(marker); } catch { /* there was none */ }
    return;
  }
  try { writeFileAtomic(marker, `${file}\n`); } catch { /* retried with the next migration */ }
  console.error(`[settings] could not yet remove plaintext keys from the backups of ${file}; retrying on a later load.`);
}

let migrateRetryAt = 0;
/** The file still holds plaintext secrets and the vault is usable: move them now (existing installs
 *  migrate on the first engine load, with no re-entry). Idempotent; a failure keeps the plaintext and
 *  retries a minute later. */
function migratePlaintext(file: string, s: GuiSettings): void {
  const dir = keyVaultDir();
  if (!migrationDue(dir)) return;
  try {
    if (persist(file, s, "migrated-settings")) {
      scrubAfterMigration(file, dir, Object.values(secretsOf(s)));
      console.error(`[settings] moved saved keys and tokens from ${file} into the OS vault (${vaultStatus(dir).custody}).`);
      return;
    }
  } catch (e) { return notMoved(file, e); }
  migrateRetryAt = Date.now() + 60_000;
}
const migrationDue = (dir: string): boolean => Date.now() >= migrateRetryAt && vaultStatus(dir).state === "ok";
function notMoved(file: string, e: unknown): void {
  console.error(`[settings] could not move saved keys into the OS vault yet (${String((e as Error)?.message ?? e).slice(0, 160)}); they stay in ${file}.`);
  migrateRetryAt = Date.now() + 60_000;
}

let unreadableNoted = "";
function noteUnreadableVault(file: string, problem: string): void {
  const note = `${file}|${problem}`;
  if (note === unreadableNoted) return;
  unreadableNoted = note;
  console.error(`[settings] saved keys in the OS vault could not be read (${problem}); they are left untouched.`);
}

// ── One owner for the file (docs/parity/settings-path.md) ─────────────────────────────────────────────
// Unset, this process reads and writes the file alone, as above. With LUCID_SETTINGS_ROLE one program owns it:
//   owner   writes the file and applies what others send (settingsRoute). Its own saves write only what they changed,
//           because a change from outside may have landed since the object was loaded.
//   sender  never writes: save() sends the difference. load() shows an ordinary setting at once, a security setting
//           (settings_path.ts) when the owner has confirmed it; whoever acts on one awaits settingsSaved() first.
//   reader  never writes and never sends: a process whose settings file LUCID_SETTINGS_OWNED names.
// A sender and a reader take a damaged or old file as it is; only the owner repairs or migrates it.

export type SettingsRole = "owner" | "sender" | "reader";
export interface SettingsPathConfig { role: SettingsRole; url?: string; host?: string; token?: string; waitMs?: number }
const SETTINGS_ENV = { role: "LUCID_SETTINGS_ROLE", url: "LUCID_SETTINGS_OWNER_URL", host: "LUCID_SETTINGS_OWNER_HOST", token: "LUCID_SETTINGS_TOKEN" } as const;
const SETTINGS_OWNED = "LUCID_SETTINGS_OWNED";
const SETTINGS_WAIT_MS = 5000;

let role: SettingsRole | null = null;
let sender: SettingsSender | null = null;
let ownerRoute: ((req: Request) => Promise<Response>) | null = null;
let afterHook: (effects: ReadonlySet<SettingsEffect>) => void | Promise<void> = () => {};

/** The owner's address: http, a loopback address in numbers, a port and a path. Nothing else gets the token. */
function ownerAddress(url: string | undefined): string {
  const u = url && URL.canParse(url) ? new URL(url) : null;
  if (!u || u.protocol !== "http:" || !/^(127\.\d+\.\d+\.\d+|\[::1\])$/.test(u.hostname) || !u.port || u.username || u.password || u.search || u.hash) {
    throw new Error(`[settings] ${SETTINGS_ENV.url} is not the address of an owner on this machine`);
  }
  return u.href;
}

/** Choose this process's part. The environment chooses it at start (below); tests call this. null: alone. */
export function configureSettingsPath(c: SettingsPathConfig | null): void {
  role = c?.role ?? null;
  sender = null; ownerRoute = null; shared = null; shown = null;
  if (!c || c.role === "reader") return;
  if (!c.token) throw new Error(`[settings] ${SETTINGS_ENV.token} is missing`);
  if (c.role === "owner") { ownerRoute = settingsOwner({ token: c.token, apply: applySent, after: (effects) => afterHook(effects) }); return; }
  sender = new SettingsSender({
    url: ownerAddress(c.url), token: c.token, host: c.host || undefined, waitMs: c.waitMs ?? SETTINGS_WAIT_MS,
    file: () => withoutSecrets(sharedFile(settingsFile())),
    confirmed: (changes) => { if (effectsOf(changes).has("env")) reloadEnv(); },
  });
}

/** Whether this process writes the settings file itself: it is alone or the owner. */
export function writesSettings(): boolean { return role === null || role === "owner"; }
/** The owner's route for changes from outside; null when this process is not the owner. */
export function settingsRoute(req: Request): Promise<Response> | null { return ownerRoute ? ownerRoute(req) : null; }
/** What the owner does after a change from outside is written (the effects are named in settings_path.ts). */
export function onSettingsChanged(hook: (effects: ReadonlySet<SettingsEffect>) => void | Promise<void>): void { afterHook = hook; }

/** Run a request handler and answer only when the settings it changed are on disk. A change that was not saved replaces
 *  the handler's answer with the reason. `mayChange` false: a request that only reads never waits for an open change
 *  before it starts. Without a sender this is the handler. */
export async function withSettingsSaved(handler: () => Promise<Response>, mayChange = true): Promise<Response> {
  if (!sender) return handler();
  const { value, error } = await sender.request(handler, mayChange);
  if (!error) return value;
  void value?.body?.cancel().catch(() => {});
  return Response.json({ ok: false, error });
}
/** For a caller that acts on a change: resolves once the changes made so far are on disk, throws SettingsNotSaved when
 *  one is not. */
export async function settingsSaved(): Promise<void> { await sender?.saved(); }

/** Wait for a keyring that is slow to answer, before something starts that needs the saved keys. Throws, in words for the
 *  user, when it has not answered in time. */
export async function savedKeysReady(limitMs = 30_000): Promise<void> {
  const dir = keyVaultDir();
  if (!readVault(dir).problem) return;
  if (!(await keyringAnswered(dir, limitMs))) throw new Error("The keyring has not answered yet, so LUCID cannot read your saved keys. Unlock it if it asks, then try again.");
}
/** The objects load() returned while the vault could not be read: a secret one of them lacks was not taken out. */
const blind = new WeakSet<GuiSettings>();

/** What each object load() returned was made from, so a save knows what its caller changed. */
const loaded = new WeakMap<GuiSettings, { raw: GuiSettings; secrets: Record<string, string> }>();
/** As it would be in the file: no secrets, no undefined. */
const asWritten = (s: GuiSettings): GuiSettings => JSON.parse(JSON.stringify(withoutSecrets(s))) as GuiSettings;
const notLoaded = (): Error => new Error("settings can only be saved in the object load() returned");

/** Give each secret that `s` holds anew a name of its own, and note "" where one was taken away, so that an entry and
 *  its secret change together when the file does. `raw` and `had` are what load() returned `s` with. */
function nameSecrets(s: GuiSettings, raw: GuiSettings, had: Readonly<Record<string, string>>, vault: Readonly<Record<string, string>>): void {
  const before = new Map(secretSlots(raw).map((x) => [x.base, x.o[x.refField]]));
  for (const x of secretSlots(s)) {
    const ref = refOf(x);
    if (x.o[x.field]) { if (!ref || had[ref] !== x.o[x.field]) x.o[x.refField] = `${x.base}@${randomUUID().slice(0, 8)}`; }
    else if ((ref && had[ref]) || (ref === x.base && (vault[ref] || before.get(ref) !== undefined))) x.o[x.refField] = "";
  }
}

/** Owner: apply `changes` when the file still holds every old value (or the new one already), all or none. */
function applySent(changes: SettingsChange[], expires: number): ChangeResult {
  for (const { path, to } of changes) if (holdsSecrets((path.length === 1 ? { [path[0]!]: to } : { [path[0]!]: { [path[1]!]: to } }) as GuiSettings)) return { result: "invalid", error: `${path[0]} carries a secret` };
  const file = settingsFile();
  return alone(file, () => {
    const s = load();
    const next = withoutSecrets(s);
    const { open, other } = openChanges(next, changes);
    if (other) return { result: "changed", error: `${other.path.join(".")} has another value` };
    try { if (open.length) writeMerged(file, s, next, open, expires); } catch (e) {
      if (e instanceof ChangeExpired) return EXPIRED;
      throw e;
    }
    return { result: "done" };
  });
}
/** Where a slot's secret is sent, each address as it is written. What is no text counts as an address of its own. */
function sentTo(x: SecretSlot): string[] {
  const one = (v: unknown, turnOnly: boolean): string[] =>
    typeof v === "string" ? (!turnOnly || /^turns?:/i.test(v.trim()) ? [v.trim()] : []) : v == null ? [] : [JSON.stringify(v)];
  if (x.base === "turn:credential") { const urls = x.o.collabIceUrls; return Array.isArray(urls) ? urls.flatMap((u) => one(u, true)) : one(urls, true); }
  return x.base.startsWith("mcp:") && typeof x.o.id === "string" && x.o.id ? one(x.o.url, false) : [];
}
/** An entry of `now` that has a new address and still names the secret it named in `before` names none: whoever
 *  sends a new address sends the name of its secret with it. */
function unnameMoved(before: GuiSettings, now: GuiSettings): void {
  const was = new Map(secretSlots(before).map((x) => [x.base, { to: sentTo(x), name: x.o[x.refField] }]));
  for (const x of secretSlots(now)) {
    const old = was.get(x.base);
    if (old && x.o[x.refField] === old.name && sentTo(x).some((a) => !old.to.includes(a))) x.o[x.refField] = "";
  }
}
/** Owner: write `next` (the file's settings without secrets) with `changes`, and the secrets `from` carries. */
function writeMerged(file: string, from: GuiSettings, next: GuiSettings, changes: readonly SettingsChange[], expires?: number): void {
  const before = structuredClone(next);
  applySettings(next, changes);
  unnameMoved(before, next);
  hydrateSecrets(next, secretsOf(from));
  const base = baselines.get(from);
  if (base) baselines.set(next, base);
  persist(file, next, "typed", expires);
}
function saveAsOwner(file: string, s: GuiSettings): void {
  const seen = loaded.get(s);
  if (!seen) throw notLoaded();
  const vault = readVault(keyVaultDir());
  if (keyVaultStatus().state !== "unavailable") nameSecrets(s, seen.raw, seen.secrets, blind.has(s) ? {} : vault.secrets);
  const before = asWritten(seen.raw), now = asWritten(load());
  if (sameJson(now, before)) persist(file, s);
  else {
    writeMerged(file, s, now, diffSettings(before, asWritten(s)));
    if (keyVaultStatus().state === "ok") baselines.set(s, secretsOf(s));
  }
  loaded.set(s, { raw: asWritten(s), secrets: secretsOf(s) });
}

/** The file as the owner last wrote it. Another program writes it, so a copy read right after a write is read again:
 *  a second write in the same clock tick can leave the time and the size as they were. Never changed in place. */
let shared: { file: string; ino: number; mtimeMs: number; size: number; settled: boolean; s: GuiSettings } | null = null;
const SETTLE_MS = 100;
let damagedNoted = "";
function sharedFile(file: string): GuiSettings {
  const memo = shared?.file === file ? shared : null;
  const at = Date.now();
  const read = readPrimary(file, (st) => !!memo?.settled && memo.ino === st.ino && memo.mtimeMs === st.mtimeMs && memo.size === st.size);
  if (!read) return {};
  const { st, bytes } = read;
  if (!bytes) return memo!.s;
  try {
    const s = parseSettings(bytes.toString("utf8"));
    shared = { file, ino: st.ino, mtimeMs: st.mtimeMs, size: st.size, settled: at - st.mtimeMs > SETTLE_MS, s };
    return s;
  } catch (e) {
    const why = String((e as Error)?.message ?? e).slice(0, 120);
    const copy = memo?.s ?? readBackup(file);
    if (!copy) {
      throw new Error(`settings: ${file} is damaged (${why}) and there is no good copy of it. This part of LUCID does not repair it: start the part that keeps the settings first`, { cause: e });
    }
    if (damagedNoted !== file) console.error(`[settings] ${file} is damaged (${why}); using the last good copy until its owner has repaired it.`);
    damagedNoted = file;
    return copy;
  }
}
/** The file with this process's open changes to ordinary settings. Never changed in place. */
let shown: { file: GuiSettings; version: number; s: GuiSettings } | null = null;
function view(file: string): GuiSettings {
  const s = sharedFile(file);
  const version = sender?.version ?? 0;
  if (shown?.file === s && shown.version === version) return shown.s;
  const open = sender?.shown() ?? [];
  const merged = open.length ? structuredClone(s) : s;
  applySettings(merged, open);
  shown = { file: s, version, s: merged };
  return merged;
}

function loadShared(file: string): GuiSettings {
  const raw = view(file);
  const s = structuredClone(raw);
  const vault = readVault(keyVaultDir());
  if (vault.problem) { noteUnreadableVault(file, vault.problem); blind.add(s); } else hydrateSecrets(s, vault.secrets);
  loaded.set(s, { raw, secrets: secretsOf(s) });
  return s;
}

/** Returns the owner's answer to the change it sent (an error, or none when it is on disk); null when nothing changed. */
function saveAsSender(file: string, s: GuiSettings, to: SettingsSender): Promise<string | null> | null {
  const seen = loaded.get(s);
  if (!seen) throw notLoaded();
  const dir = keyVaultDir();
  nameSecrets(s, seen.raw, seen.secrets, blind.has(s) ? {} : readVault(dir).secrets);
  const after = asWritten(s);
  // Secrets first and into the vault, never into a message: a save that cannot seal them changes nothing. A new one has
  // a name of its own, so the entry in the file keeps its old secret until the owner has written the new entry.
  const secrets = secretsOf(s);
  const set = Object.fromEntries(Object.entries(secrets).filter(([ref, v]) => seen.secrets[ref] !== v));
  const del = Object.keys(seen.secrets).filter((ref) => ref.startsWith("key:") && !(ref in secrets));
  const keys = [...Object.keys(set), ...del].filter((ref) => ref.startsWith("key:"));
  if (Object.keys(set).length || del.length) {
    if (vaultStatus(dir).state === "unavailable") throw new Error("the key was not saved: there is no usable OS vault");
    const inFile = secretsOf(sharedFile(file));
    if (keys.some((ref) => ref in inFile)) throw new Error("the key was not saved: the settings file still holds the old one, which its owner has to move into the OS vault first. Try again in a minute");
    updateVault(dir, { set, del, source: "typed" });
  }
  const changes = diffSettings(asWritten(seen.raw), after);
  loaded.set(s, { raw: after, secrets });
  let sent: Promise<string | null> | null = null;
  if (changes.length) {
    const added = Object.keys(set).filter((ref) => !ref.startsWith("key:"));
    sent = to.send(changes);
    void sent.then((error) => { if (error && added.length) dropRefused(file, added, error === SETTINGS_UNCONFIRMED ? UNSURE_MS : 0); });
  }
  if (keys.length) to.credentialsChanged();
  return sent;
}
/** How long after a change nobody answered the file is asked again: by then its time is over everywhere. */
const UNSURE_MS = 10_000;
/** The secrets a refused save had stored are unused: remove those that no entry in the file names. */
function dropRefused(file: string, refs: string[], after: number): void {
  const drop = (): void => {
    try {
      const named = new Set(secretSlots(sharedFile(file)).map(refOf));
      const unused = refs.filter((ref) => !named.has(ref));
      if (unused.length) removeSecrets(keyVaultDir(), unused);
    } catch (e) { console.error(`[settings] ${String((e as Error)?.message ?? e).slice(0, 200)}`); }
  };
  if (after) setTimeout(drop, after).unref(); else drop();
}

export function load(): GuiSettings {
  const file = settingsFile();
  if (role === "sender" || role === "reader") return loadShared(file);
  const raw = loadFile(file, true);
  const s = structuredClone(raw);
  const dir = keyVaultDir();
  const vault = readVault(dir);
  if (vault.problem) {
    // Fail closed: serve the file as it is, never strip or rewrite anything secret-related.
    noteUnreadableVault(file, vault.problem);
    blind.add(s);
    baselines.set(s, secretsOf(s)); // only what the caller changes from here is a delta
    loaded.set(s, { raw, secrets: secretsOf(s) });
    return s;
  }
  const plaintext = holdsSecrets(s);
  if (plaintext && writing !== file && migrationDue(dir)) {
    let moved: GuiSettings | null = null;
    try { moved = alone(file, load); } catch (e) { notMoved(file, e); }
    if (moved) return moved;
  }
  hydrateSecrets(s, vault.secrets);
  loaded.set(s, { raw, secrets: secretsOf(s) });
  // Baseline = what the VAULT holds for each secret this object carries (undefined for a file-only value,
  // so the next save moves it).
  const base: Record<string, string | undefined> = {};
  for (const ref of Object.keys(secretsOf(s))) base[ref] = vault.secrets[ref];
  baselines.set(s, base);
  if (plaintext && writing === file) migratePlaintext(file, s);
  else if (vault.exists && existsSync(join(dir, SCRUB_MARKER))) scrubAfterMigration(file, dir, Object.values(vault.secrets));
  return s;
}

/** Persist `s`. Throws when its secret changes cannot be sealed into a usable vault (the file is then
 *  left untouched); callers that take a key from the user surface that error. */
export function save(s: GuiSettings): void {
  const file = settingsFile();
  if (role === "reader") throw new Error("this part of LUCID only reads the settings");
  if (sender) saveAsSender(file, s, sender);
  else alone(file, () => role === "owner" ? saveAsOwner(file, s) : saveAlone(file, s));
}
/** Without an owner there may still be another LUCID on this file. What it saved since `s` was loaded stays, unless `s`
 *  changed the same setting. A list, such as the MCP servers, is one setting. */
function saveAlone(file: string, s: GuiSettings): void {
  const seen = loaded.get(s);
  const fresh = seen ? load() : s;
  const now = loaded.get(fresh);
  if (!seen || !now || sameJson(now.raw, seen.raw)) persist(file, s);
  else {
    const next = withoutSecrets(fresh);
    applySettings(next, diffSettings(asWritten(seen.raw), asWritten(s)));
    const secrets = { ...now.secrets }, mine = secretsOf(s);
    for (const [ref, v] of Object.entries(mine)) if (seen.secrets[ref] !== v) secrets[ref] = v;
    for (const ref of Object.keys(seen.secrets)) if (!(ref in mine)) delete secrets[ref];
    hydrateSecrets(next, secrets);
    baselines.set(next, baselines.get(fresh) ?? {});
    persist(file, next);
    if (keyVaultStatus().state === "ok") baselines.set(s, mine);
  }
  if (seen) loaded.set(s, { raw: asWritten(s), secrets: secretsOf(s) });
}
/** Put back what a caller changed: every setting that differs between `before` and `after` and that nobody has changed
 *  since. */
export function undoSettings(before: GuiSettings, after: GuiSettings): void {
  const s = load();
  applySettings(s, diffSettings(asWritten(after), asWritten(before)).filter((c) => sameJson(settingAt(s, c.path), c.from)));
  save(s);
}

/** P-VAULT-KEYS.1: where saved keys live for this settings file (the Settings note; never a secret). */
export function keyVaultStatus(): VaultStatus {
  return vaultStatus(keyVaultDir());
}

/** P-VAULT-V2.1 (ADR-0474): the engine vault directory for this settings file (the one vault every
 *  engine-side secret lives in: settings keys, migrated safeStorage credentials, new credentials). ADR-0837: it
 *  stays beside ompStateFile when the settings file moves to the data root (its OS key-store account is tied to
 *  the folder, so moving it would lose the master key on macOS and Linux). */
export function keyVaultDir(): string {
  return engineVaultDir(ompStateFile());
}

/** Push stored keys + AskSage base URL into process.env so child `omp acp`
 *  (and the AskSage extension) inherit them. `allow` filters the key names: the engine passes
 *  env_name_policy.mayHoldGlobalEnv, so a key under a reserved env name (PATH, NODE_*, *_PROXY,
 *  *_BASE_URL, LUCID_*, ...) that Settings > Providers does not configure itself stays in the vault and
 *  out of the env every child inherits (security review SECRET-INTAKE-ENVNAME-UNRESTRICTED). Injected,
 *  not imported: this module is also bundled into Electron main, which must not load the provider table. */
export function applyEnv(allow: (envName: string) => boolean = () => true): void {
  envAllow = allow;
  for (const [k, v] of Object.entries(envFor(load(), envAllow))) putEnv(k, v);
}
function envFor(s: GuiSettings, allow: (envName: string) => boolean): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(s.keys ?? {})) if (v && allow(k)) out[k] = v;
  if (s.asksageBaseUrl) out.ASKSAGE_BASE_URL = s.asksageBaseUrl;
  if (s.asksageDatasets?.length) out.ASKSAGE_DATASETS = s.asksageDatasets.join(",");
  if (s.asksageQueryModel) out.ASKSAGE_QUERY_MODEL = s.asksageQueryModel;
  if (s.asksagePersona) out.ASKSAGE_PERSONA = s.asksagePersona;
  return out;
}
/** Which stored keys may go into the environment. None until applyEnv() or reloadEnv() is given the rule. */
let envAllow: (envName: string) => boolean = () => false;
/** What this module put into process.env. */
const exported: Record<string, string> = Object.create(null) as Record<string, string>;
function putEnv(name: string, value: string | undefined): void {
  if (value !== undefined) exported[name] = process.env[name] = value;
  else { delete exported[name]; delete process.env[name]; }
}
/** applyEnv() again, and take out what it put there that is no longer stored. A name setKey() set stays with its key.
 *  `allow` is given where this can run before applyEnv(). */
export function reloadEnv(allow = envAllow): void {
  envAllow = allow;
  const next = envFor(load(), (k) => envAllow(k) || k in exported);
  for (const k of Object.keys(exported)) if (!(k in next) && process.env[k] === exported[k]) putEnv(k, undefined);
  for (const [k, v] of Object.entries(next)) putEnv(k, v);
}
/** The environment follows at once; in a sender when the owner has confirmed the change (configureSettingsPath). */
export function setAsksage(opts: { baseUrl?: string; only?: boolean; limit?: number; datasets?: string[]; queryModel?: string; persona?: string }): GuiSettings {
  const s = load();
  if (opts.baseUrl !== undefined) {
    s.asksageBaseUrl = opts.baseUrl || undefined;
    if (!sender) putEnv("ASKSAGE_BASE_URL", opts.baseUrl || undefined);
  }
  if (opts.only !== undefined) s.asksageOnly = opts.only;
  if (opts.limit !== undefined) s.asksageLimit = Math.max(0, Math.round(opts.limit)) || undefined;
  if (opts.datasets !== undefined) {
    s.asksageDatasets = opts.datasets.length ? opts.datasets : undefined;
    if (!sender) putEnv("ASKSAGE_DATASETS", opts.datasets.length ? opts.datasets.join(",") : undefined);
  }
  if (opts.queryModel !== undefined) {
    s.asksageQueryModel = opts.queryModel || undefined;
    if (!sender) putEnv("ASKSAGE_QUERY_MODEL", opts.queryModel || undefined);
  }
  if (opts.persona !== undefined) {
    s.asksagePersona = opts.persona || undefined;
    if (!sender) putEnv("ASKSAGE_PERSONA", opts.persona || undefined);
  }
  save(s); return s;
}
export function setUsername(name: string): GuiSettings {
  const s = load(); s.username = name; save(s); return s;
}
/** Set profile fields (username and/or corporate email). Only provided fields change. A non-empty
 *  email also locks attribution to "email". */
export function setProfile(p: { username?: string; email?: string }): GuiSettings {
  const s = load();
  if (p.username !== undefined) s.username = p.username;
  if (p.email !== undefined) {
    s.email = p.email.trim();
    if (s.email) s.attributionMode = "email";
  }
  save(s); return s;
}
/** P-IDE.1c (ADR-0029): the data-sovereignty acknowledgment gate for China-origin models. */
export function chinaModelsAcknowledged(): boolean { return !!load().chinaModelsAcknowledged; }
export function setChinaModelsAcknowledged(on: boolean): GuiSettings {
  const s = load(); s.chinaModelsAcknowledged = on; save(s); return s;
}
/** Acknowledgment gate for the third-party / non-U.S. / custom "More providers" section. */
export function thirdPartyProvidersAcknowledged(): boolean { return !!load().thirdPartyProvidersAcknowledged; }
export function setThirdPartyProvidersAcknowledged(on: boolean): GuiSettings {
  const s = load(); s.thirdPartyProvidersAcknowledged = on; save(s); return s;
}
/** P-LOC.1 (ADR-0031): the last omp-reported active model, used to tag AI-LOC ledger rows from the
 *  first edit of a session. Empty until omp reports one (then the gate records model 'unknown'). */
export function lastModel(): string { return lastModelPending ?? load().lastModel ?? ""; }
// P-PERF.5 (ADR-0132): omp reports its active model repeatedly and picker flips can burst, so the
// lastModel write is DEBOUNCED write-behind (250ms, generation-token - no stored timer handle).
// ONLY this low-stakes, high-frequency setter is deferred; keys/MCP/scopes stay synchronous.
// lastModel() reads its own pending write; a pending value is flushed on process exit.
let lastModelPending: string | null = null;
let lastModelGen = 0;
export function flushPendingSettings(): void {
  if (lastModelPending === null) return;
  const m = lastModelPending;
  lastModelPending = null; lastModelGen++;
  const s = load(); if (s.lastModel !== m) { s.lastModel = m; save(s); }
}
process.on("exit", flushPendingSettings);
export function setLastModel(model: string): void {
  const m = (model ?? "").trim(); if (!m) return;
  lastModelPending = m;
  const gen = ++lastModelGen;
  setTimeout(() => { if (gen === lastModelGen) flushPendingSettings(); }, 250);
}
/** P-MODELDEF: the user's explicitly-chosen model ("" if they've never picked one). Set ONLY on a genuine
 *  user selection in the picker; never from a system switch (lockdown clamp, no-response
 *  fallback, collab-guest mirror, boot default-select), so it cleanly signals an explicit preference. */
//
// Cloud-only default (fix/v2.5.1-provider-default-models): every write from now on carries
// `chosenModelSource: "user"`, the explicit-choice marker. MIGRATION: a stored LOCAL value WITHOUT the
// marker (written before this fix) is treated as not explicit and reads as "", so it never auto-applies;
// the user re-picks it once if they really want it. A legacy CLOUD value is still honored (it can only
// ever resolve to a cloud default). The stored value is left on disk untouched (read-time migration).
export function chosenModel(): string {
  const s = load();
  const v = s.chosenModel ?? "";
  if (!v || s.chosenModelSource === "user") return v;
  return isLocalModel(v, localProviderPrefixes()) ? "" : v;
}
export function setChosenModel(model: string): GuiSettings {
  const s = load(); const m = (model ?? "").trim();
  if (m) { s.chosenModel = m; s.chosenModelSource = "user"; } else { delete s.chosenModel; delete s.chosenModelSource; }
  save(s); return s;
}
/** P-AUTH.RELOGIN1 (ADR-0640): the OAuth sign-ins LUCID has seen, and the model each lost one displaced. */
export function oauthMemory(): { seen: string[]; displaced: Record<string, string> } {
  const m = load().oauthMemory;
  return { seen: Array.isArray(m?.seen) ? m.seen : [], displaced: m?.displaced && typeof m.displaced === "object" ? m.displaced : {} };
}
export function setOauthMemory(m: { seen: string[]; displaced: Record<string, string> }): void {
  const s = load(); s.oauthMemory = m; save(s);
}
/** P-VIZ.PREFS1 (ADR-0697), P-FIRSTRUN.1 (ADR-0698): the renderer preferences kept, known keys with bounded string
 *  values only. */
export function uiPrefs(): Partial<Record<UiPrefKey, string>> { return sanitizeUiPrefs(load().uiPrefs); }
/** Sets one renderer preference (`value` null removes it). An unknown key or a malformed value changes nothing and
 *  returns null; otherwise returns every preference now kept. One key per call, so two windows saving different
 *  preferences never overwrite each other's. */
export function setUiPref(key: unknown, value: unknown): Partial<Record<UiPrefKey, string>> | null {
  if (!isUiPrefKey(key) || (value !== null && !isUiPrefValue(value))) return null;
  const s = load();
  const next = sanitizeUiPrefs(s.uiPrefs);
  if (value === null) delete next[key]; else next[key] = value;
  s.uiPrefs = next;
  save(s);
  return next;
}
/** P-WORLDS.UPDATE1 (ADR-0685): the world updates already announced ("<id>@<version>"), well-formed keys only. */
export function worldUpdatesAnnounced(): string[] { return sanitizeAnnounced(load().worldUpdatesAnnounced); }
/** Replace the announced keys (sanitized and bounded); returns what was stored. */
export function setWorldUpdatesAnnounced(raw: unknown): string[] {
  const s = load();
  const keys = sanitizeAnnounced(raw);
  s.worldUpdatesAnnounced = keys;
  save(s);
  return keys;
}
/** Every configured Local Provider's omp prefix, enabled or not (a disabled one is still LOCAL), for
 *  isLocalModel. The implicit engines (Ollama, llama.cpp, LM Studio, ...) are covered by isLocalModel itself. */
export function localProviderPrefixes(): Set<string> {
  return new Set(listLocalProviders().map((p) => p.ompProvider).filter(Boolean));
}
// P-THEME.1: the user's chosen app theme id (see desktop/renderer/theme.ts THEMES). "" / unset means
// "not chosen", which resolveTheme folds to the DEFAULT (lucid-dark). P-THEME.2: it used to fold to the
// OS color-scheme preference, which silently moved long-time users off the dark UI they already had;
// following the OS is now the explicit `system` id. Stored as an opaque STRING, deliberately not a union:
// the renderer's
// theme registry is the single source of truth for which ids exist, and resolveTheme already treats an
// unknown id as unset, so shipping or retiring a theme never needs a migration here.
export function themeId(): string { return load().theme ?? ""; }
export function setThemeId(id: string): GuiSettings {
  const s = load(); const t = (id ?? "").trim();
  if (t) s.theme = t; else delete s.theme;
  save(s); return s;
}
// ── CREATOR-0 (ADR-0282/0283): Creator endpoint + remote-target declarations ──
// Storage only, and fail-closed on write: an invalid declaration is REFUSED rather than saved half-formed,
// and no path here ever accepts a secret value (the vault owns those; these carry a `vaultRef` NAME).

export function listCreatorEndpoints(): CreatorEndpointDef[] {
  const raw = load().creatorEndpoints;
  return Array.isArray(raw) ? raw : [];
}
export function upsertCreatorEndpoint(def: CreatorEndpointDef): { ok: boolean; errors: string[] } {
  const v = validateCreatorEndpoint(def);
  if (!v.ok) return v;
  const s = load();
  const list = Array.isArray(s.creatorEndpoints) ? s.creatorEndpoints : [];
  const i = list.findIndex((e) => e.id === def.id);
  if (i >= 0) list[i] = def; else list.push(def);
  s.creatorEndpoints = list;
  save(s);
  return { ok: true, errors: [] };
}
export function removeCreatorEndpoint(id: string): boolean {
  const s = load();
  const list = Array.isArray(s.creatorEndpoints) ? s.creatorEndpoints : [];
  const next = list.filter((e) => e.id !== id);
  if (next.length === list.length) return false;
  s.creatorEndpoints = next;
  save(s);
  return true;
}
export function listCreatorTargets(): CreatorRemoteTargetDef[] {
  const raw = load().creatorTargets;
  return Array.isArray(raw) ? raw : [];
}
export function upsertCreatorTarget(def: CreatorRemoteTargetDef): void {
  const s = load();
  const list = Array.isArray(s.creatorTargets) ? s.creatorTargets : [];
  const i = list.findIndex((t) => t.id === def.id);
  if (i >= 0) list[i] = def; else list.push(def);
  s.creatorTargets = list;
  save(s);
}
export function removeCreatorTarget(id: string): boolean {
  const s = load();
  const list = Array.isArray(s.creatorTargets) ? s.creatorTargets : [];
  const next = list.filter((t) => t.id !== id);
  if (next.length === list.length) return false;
  s.creatorTargets = next;
  save(s);
  return true;
}

/** Whether the user has set the "AskSage only" model lock (the org-managed lock is OR'd in by callers). */
export function asksageOnly(): boolean { return !!load().asksageOnly; }
// ── P-ACCT.1 (ADR-0375): named provider accounts. ────────────────────────────────────────────────────
/** Stored accounts for one provider (empty when none were ever named). */
export function providerAccounts(providerId: string): StoredAccount[] { return load().accounts?.[providerId] ?? []; }
/** The persisted active-account choice for one provider, if the user ever switched explicitly. */
export function activeAccountId(providerId: string): string | undefined { return load().activeAccount?.[providerId]; }
/** Add a named API-key account. Returns the new record, or null when the name is invalid or empty key. */
export function addKeyAccount(providerId: string, name: string, key: string): StoredAccount | null {
  const n = validAccountName(name);
  const k = key.trim();
  if (!n || !k || !providerId) return null;
  const s = load();
  const rec: StoredAccount = { id: `key:${randomUUID()}`, name: n, kind: "key", key: k, createdAt: Date.now() };
  s.accounts = { ...(s.accounts ?? {}), [providerId]: [...(s.accounts?.[providerId] ?? []), rec] };
  save(s);
  return rec;
}
/** A key saved in the provider's own field is listed only while it sits in the env slot. Before `next` is
 *  written over it, keep it as a stored account, unless one already holds it. Throws when the key cannot be
 *  stored: the caller then leaves the slot alone. */
export function keepSlotKey(providerId: string, env: string, next: string): void {
  const slot = (load().keys?.[env] ?? "").trim();
  if (!slot || slot === next.trim() || providerAccounts(providerId).some((a) => a.key === slot)) return;
  addKeyAccount(providerId, "API key", slot);
}
/** Rename an account. For an oauth-derived id with no record yet, a rename-only record is created. */
export function renameAccount(providerId: string, accountId: string, name: string): boolean {
  const n = validAccountName(name);
  if (!n || !providerId || !accountId) return false;
  const s = load();
  const list = s.accounts?.[providerId] ?? [];
  const hit = list.find((a) => a.id === accountId);
  if (hit) hit.name = n;
  else if (accountId.startsWith("oauth:")) list.push({ id: accountId, name: n, kind: "oauth", identityKey: accountId.slice("oauth:".length), createdAt: Date.now() });
  else return false; // "key:legacy" and unknown ids carry no record to rename
  s.accounts = { ...(s.accounts ?? {}), [providerId]: list };
  save(s);
  return true;
}
/** Remove a stored account record (key account, or an oauth rename). Clears the active pointer if it
 *  pointed here. The caller handles the vault side (disconnectOauthIdentity) and env side. */
export function removeAccount(providerId: string, accountId: string): boolean {
  const s = load();
  const list = s.accounts?.[providerId] ?? [];
  const next = list.filter((a) => a.id !== accountId);
  const hadRecord = next.length !== list.length;
  if (s.accounts && hadRecord) s.accounts[providerId] = next;
  if (s.activeAccount?.[providerId] === accountId) delete s.activeAccount[providerId];
  save(s);
  return hadRecord;
}
export function setActiveAccount(providerId: string, accountId: string): void {
  const s = load();
  s.activeAccount = { ...(s.activeAccount ?? {}), [providerId]: accountId };
  save(s);
}
/** P-JEV.1 (ADR-0374): the user's STORED judgment-backend choice. Callers wanting the value omp is told go
 *  through judgment_policy.resolveJudgmentProvider with the live lock state; this never applies the clamp. */
export function judgmentProvider(): JudgmentProvider { return parseJudgmentProvider(load().judgmentProvider); }
export function setJudgmentProvider(mode: unknown): GuiSettings {
  const s = load();
  const m = parseJudgmentProvider(mode);
  if (m === DEFAULT_JUDGMENT_PROVIDER) delete s.judgmentProvider; else s.judgmentProvider = m;
  save(s);
  return s;
}
/** P-JEV.5 (ADR-0416): the local-judge failure ledger (judge_bans.ts). */
export function judgeFailures(): JudgeFailureLedger { return load().judgeFailures ?? {}; }
/** Record one judgment report. Returns the labels banned AFTER it (unchanged when the report was not a
 *  local failure, so a caller can diff before/after to notice a fresh ban). */
export function noteJudgeFailure(report: { label: string; error?: string }, localProviders: readonly string[], now = Date.now()): string[] {
  const s = load();
  const next = noteJudgeOutcome(s.judgeFailures ?? {}, report, localProviders, now);
  if (next !== (s.judgeFailures ?? {})) { s.judgeFailures = next; save(s); }
  return bannedJudges(next);
}
/** Forget every judge failure (Settings > Judgment > Reset). */
export function resetJudgeBans(): GuiSettings {
  const s = load();
  delete s.judgeFailures;
  save(s);
  return s;
}
/** P-JEV.1: the omp `--config` overlay LUCID rewrites at every spawn, in ompStateFile's folder so the
 *  LUCID_GUI_SETTINGS_FILE isolation seam isolates it too (ADR-0837: not the data root, which omp cannot read
 *  from inside the sandbox). */
export function judgmentOverlayFile(): string { return join(dirname(ompStateFile()), "lucid-judgment.yml"); }
/** P-MODEL.8 (ADR-0448): the omp `--config` overlay carrying the heavy model roles (model_roles.ts). Same
 *  directory and isolation seam as the judgment overlay. */
export function modelRolesOverlayFile(): string { return join(dirname(ompStateFile()), "lucid-model-roles.yml"); }
/** P-CTX.2b (ADR-0579): the omp `--config` overlay carrying the tool-result window (result_window.ts). Same
 *  directory and isolation seam as the judgment overlay. */
export function resultWindowOverlayFile(): string { return join(dirname(ompStateFile()), "lucid-result-window.yml"); }
/** P-MODEL.11 (ADR-0602): the omp `--config` overlay carrying `task.perCallModel` (per_call_model.ts). Same
 *  directory and isolation seam as the judgment overlay. */
export function perCallModelOverlayFile(): string { return join(dirname(ompStateFile()), "lucid-per-call-model.yml"); }
/** ADR-0221: the stored embeddings config (non-secret), or null when semantic search was never set up. */
export type StoredEmbeddingsConfig = NonNullable<GuiSettings["embeddings"]>;
export function embeddingsConfig(): StoredEmbeddingsConfig | null { return load().embeddings ?? null; }
/** Persist (or clear, with null) the embeddings config. The secret is NOT here - it's vaulted behind vaultRef. A config
 *  that sends a stored key to a host it does not go to yet needs the same yes as a Local Provider
 *  (upsertLocalProvider), else HostConfirmRequired is thrown and nothing changes. */
export function setEmbeddingsConfig(cfg: StoredEmbeddingsConfig | null, opts: { confirmOrigin?: string; confirmVaultRef?: string } = {}): GuiSettings {
  const s = load();
  if (cfg) {
    // As a provider without an id, which no stored one is.
    const asProvider = (c: StoredEmbeddingsConfig) => ({ id: "", name: "Semantic search", baseUrl: c.baseUrl, vaultRef: c.authKind === "none" ? undefined : c.vaultRef }) as LocalProviderDef;
    const next = asProvider(cfg);
    const reasons = vaultBindingReasons(next, [...(s.embeddings ? [asProvider(s.embeddings)] : []), ...(s.localProviders ?? [])], vaultHoldsRef);
    const origin = baseUrlOrigin(cfg.baseUrl) ?? cfg.baseUrl;
    if (reasons.length && (opts.confirmOrigin !== origin || opts.confirmVaultRef !== next.vaultRef)) throw new HostConfirmRequired(origin, next.vaultRef!, reasons);
  }
  if (cfg) s.embeddings = cfg; else delete s.embeddings;
  save(s);
  return s;
}
/** ADR-0219: the CUI vs Search mode for a chat session. Fail-closed default "cui" (blocks egress under
 *  lockdown) for an unknown/absent session id. */
export function sessionMode(id: string): "cui" | "search" {
  const m = load().sessionModes?.[id];
  return m === "search" ? "search" : "cui";
}
/** ADR-0219's implicit CUI mode protects egress under lockdown. Standard chats have no
 *  mode picker. Block local viewer handoff for lockdown, a CUI profile or a marked chat. */
export function chatSessionBlocksDocuments(id: string): boolean {
  const settings = load();
  const mode = settings.sessionModes?.[id];
  return !!settings.asksageOnly || !!settings.govconCui || (mode !== undefined && mode !== "search");
}
/** ADR-0219: persist a session's CUI/Search mode. Prunes to the most recent ~200 entries so the map can't
 *  grow unbounded across many sessions (order-preserving: newest write kept). */
export function setSessionMode(id: string, mode: "cui" | "search"): GuiSettings {
  const s = load();
  const map = { ...(s.sessionModes ?? {}) };
  delete map[id]; // re-insert at the end so it survives pruning
  map[id] = mode === "search" ? "search" : "cui";
  const keys = Object.keys(map);
  if (keys.length > 200) for (const k of keys.slice(0, keys.length - 200)) delete map[k];
  s.sessionModes = map;
  save(s);
  return s;
}
/** P-GOAL.6: the user's chosen checker model ("" = auto/recommended). */
export function checkerModel(): string { return load().checkerModel ?? ""; }
/** Persist the checker-model choice. Empty string clears it (back to auto). */
export function setCheckerModel(model: string): void {
  const m = (model ?? "").trim();
  const s = load(); if ((s.checkerModel ?? "") === m) return; s.checkerModel = m || undefined; save(s);
}
/** P-ASKLUCID.MODEL1: the model ids omp has offered here (newest additions last, at most MODELS_SEEN_MAX). */
export function modelsSeen(): string[] { return load().modelsSeen ?? []; }
const MODELS_SEEN_MAX = 600;
/** Remember `values`; writes only when something new was offered. Returns the full list. */
export function addModelsSeen(values: readonly string[]): string[] {
  const s = load();
  const have = new Set(s.modelsSeen ?? []);
  const fresh = values.filter((v) => v && !have.has(v));
  if (!fresh.length) return s.modelsSeen ?? [];
  s.modelsSeen = [...(s.modelsSeen ?? []), ...fresh].slice(-MODELS_SEEN_MAX);
  save(s);
  return s.modelsSeen;
}
/** User skipped the email prompt: attribute by workstation hostname instead (recorded, not forced).
 *  No-op when managed policy disallows skipping (the caller should check `skipAllowed()` first). */
export function setAttributionSkip(): GuiSettings {
  const s = load(); if (skipAllowed()) s.attributionMode = "workstation"; save(s); return s;
}

export interface Attribution {
  identity: string; source: "email" | "workstation"; email: string; workstation: string; decided: boolean;
  // Managed-policy view (drives the UI: hide Skip, require/validate email, show "Managed by …").
  managed: boolean; orgName: string; requireEmail: boolean; allowSkip: boolean; allowedDomains: string[];
}
/** The effective attribution identity, folding in enterprise-managed policy. `decided` is false until
 *  the user satisfies policy (provides a compliant email, or skips when allowed) → drives the prompt.
 *  Workstation fallback keeps every metric traceable + roll-up-able when skipping is permitted. */
export function attribution(): Attribution {
  const s = load();
  const workstation = hostname();
  const email = s.email ?? "";
  const mc = managedConfig().config;
  const orgName = typeof mc?.orgName === "string" ? mc.orgName : "";
  const requireEmail = !!mc?.attribution?.requireEmail;
  const allowSkip = skipAllowed();
  const allowedDomains = mc?.attribution?.allowedEmailDomains ?? [];
  const base = { email, workstation, managed: !!mc, orgName, requireEmail, allowSkip, allowedDomains };
  const emailOk = !!email && emailDomainAllowed(email);
  // A prior skip only counts if skipping is (still) allowed by policy.
  if (s.attributionMode === "workstation" && allowSkip) return { ...base, identity: workstation, source: "workstation", decided: true };
  if (emailOk) return { ...base, identity: email, source: "email", decided: true };
  // Undecided (no compliant email, and skip not taken/allowed) → prompt; fall back to a traceable id.
  return { ...base, identity: email || workstation, source: email ? "email" : "workstation", decided: false };
}
export function setKey(env: string, key: string): GuiSettings {
  const s = load(); s.keys = s.keys ?? {};
  if (key) s.keys[env] = key; else delete s.keys[env];
  save(s); // throws when the vault cannot take the key: then the env slot keeps its old value too
  putEnv(env, key || undefined);
  return s;
}

/** The token of an engine that is started without a start line. */
function settingsToken(): string | undefined {
  const token = process.env[SETTINGS_ENV.token];
  delete process.env[SETTINGS_ENV.token];
  return token;
}
/** Whether two paths name one file: links and relative parts resolved, without letter case where the system has none. */
function sameFile(a: string, b: string): boolean {
  const real = (p: string): string => {
    const full = resolve(p);
    let out = full;
    try { out = realpathSync.native(full); } catch {
      try { out = join(realpathSync.native(dirname(full)), basename(full)); } catch { /* neither is there yet */ }
    }
    return process.platform === "win32" || process.platform === "darwin" ? out.toLowerCase() : out;
  };
  return real(a) === real(b);
}

let waiting: SettingsPathConfig | null = null;
/** The token from the engine's start line (engine_handoff.ts). An engine with a line reads the settings and changes
 *  nothing until this is called; it then takes the part its environment names. */
export function takeSettingsToken(token: string | undefined): void {
  if (!waiting) return;
  const part = waiting;
  waiting = null;
  configureSettingsPath({ ...part, token });
}

// The part this process plays comes from its environment. Its children learn only that the file has an owner: what runs
// under an engine must not write it, and has no use for the address or the token. An engine started from an agent's
// shell with a settings file of its own is not concerned.
{
  const chosen = process.env[SETTINGS_ENV.role];
  if (chosen) {
    if (chosen !== "owner" && chosen !== "sender") throw new Error(`[settings] ${SETTINGS_ENV.role} is not a role: ${JSON.stringify(chosen)}`);
    const part: SettingsPathConfig = { role: chosen, url: process.env[SETTINGS_ENV.url], host: process.env[SETTINGS_ENV.host], token: settingsToken() };
    if (process.env[HANDOFF_ENV]) { waiting = part; configureSettingsPath({ role: "reader" }); } // the line names the token
    else configureSettingsPath(part);
    for (const k of Object.values(SETTINGS_ENV)) delete process.env[k];
    process.env[SETTINGS_OWNED] = resolve(settingsFile());
  } else if (process.env[SETTINGS_OWNED] && sameFile(process.env[SETTINGS_OWNED], settingsFile())) configureSettingsPath({ role: "reader" });
  if (role && (waiting ?? { role }).role !== "owner") sharedFile(settingsFile()); // damaged and without a good copy: this process does not start
}
