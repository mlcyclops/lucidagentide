// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/whisper_runtime.ts - P-STT.2b: the no-code lifecycle for on-device Whisper (install -> start ->
// wire STT -> stop). It stitches the tested pieces together: whisper_capability (the gate), whisper_install
// (catalog + serve URL/args), whisper_manager (bin resolve + model download). ALL side effects are INJECTED
// (spawn / download / fs / set-stt-url / health) so the orchestration is unit-tested; dev.ts supplies the
// real ones and holds the single running-process handle. Invariant #2: whisper.cpp is a native binary.

import { whisperCapability, type MachineSpecs, type WhisperTier } from "./whisper_capability.ts";
import { DEFAULT_WHISPER_TIER, isOfferedTier, offeredRecommendation, planWhisperInstall, WHISPER_MODELS, whisperModelFileNames, whisperServeUrl, whisperServerArgs, type WhisperModel } from "./whisper_install.ts";
import type { DownloadResult, ResolvedBin } from "./whisper_manager.ts";
import { OpenAiCompatibleSttBackend, WhisperCppSttBackend, sttTransportFailed, type TranscribeOptions } from "../harness/voice/transcription.ts";

export interface WhisperProc {
  pid: number;
  kill: () => void;
  /** A native launch error or exit reason, including bounded stderr when available. */
  failure?: () => string | null;
}

export interface WhisperRuntimeDeps {
  specs: () => MachineSpecs;
  modelDir: string;
  /** Filenames present in `modelDir` (which tier models are already downloaded). */
  listModels: () => string[];
  resolveBin: () => ResolvedBin | null;
  download: (model: WhisperModel, destPath: string, onProgress: (fraction: number) => void) => Promise<DownloadResult>;
  spawn: (bin: string, args: string[]) => WhisperProc;
  health: (port: number) => Promise<boolean>;
  /** Point the STT engine at the managed server (set sttUrl + sttProvider=whisper). */
  setSttUrl: (url: string) => void;
  sleep: (ms: number) => Promise<void>;
  /** P-STT.5, P-RECOVER.5 (ADR-0848): stop a listener on the port only when it is the managed
   *  whisper-server. Resolves to the listeners left running because they are not (pid null when the
   *  listing failed or named none); if the port still answers, startWhisper reports it as in use, naming
   *  them. Optional: when absent, startWhisper adopts a survivor instead of double-spawning. */
  reapPort?: (port: number) => Promise<Array<{ pid: number | null; name: string }> | void>;
  /** P-STT.6: delete a model file from `modelDir` (basename only). true = gone. Optional: without it,
   *  removeWhisperModel reports removal as unavailable rather than pretending. */
  removeModel?: (fileName: string) => boolean;
  /** P-STT.6: on-disk size of a model file in MB, or null when unreadable (drives the installed list). */
  modelSizeMB?: (fileName: string) => number | null;
}

// P-STT.6 (ADR-0267): `offered` = installable/startable through the picker (tiny/base/small; medium/large
// proved slow + buggy via the local server and are remove-only now). `reason` explains a non-runnable tier
// so the UI can GRAY IT OUT instead of hiding it. `diskMB` is the real on-disk size when installed.
export interface WhisperTierView {
  tier: WhisperTier;
  label: string;
  runnable: boolean;
  installed: boolean;
  offered: boolean;
  reason: string;
  approxMB: number;
  diskMB: number | null;
}
// P-STT.2d: live install/start progress for the no-code Voice card (the renderer polls status while a
// download runs and renders a real progress bar instead of a blind spinner).
export type WhisperInstallPhase = "idle" | "downloading" | "starting" | "done" | "error";
export interface WhisperInstallState { active: boolean; tier: WhisperTier | null; fraction: number; phase: WhisperInstallPhase; reason?: string }
export interface WhisperStatusView {
  capable: boolean;
  recommended: WhisperTier | null;
  /** The tier used when nothing is picked (tiny) - the Voice-card picker preselects it. */
  defaultTier: WhisperTier;
  summary: string;
  binAvailable: boolean;
  binHint: string;
  running: boolean;
  port: number;
  activeTier: WhisperTier | null;
  serveUrl: string | null;
  tiers: WhisperTierView[];
  install: WhisperInstallState;
}

// CREATOR-0 (ADR-0279): whisper.cpp binds SO_REUSEPORT, so two LUCID flavors sharing this port would
// silently split requests across two model loads (the P-STT.5 bug). Each flavor gets its own default,
// threaded down as LUCID_WHISPER_PORT by main.ts; a bad value folds back to the standard port.
const DEFAULT_PORT = Number(process.env.LUCID_WHISPER_PORT) > 0 ? Number(process.env.LUCID_WHISPER_PORT) : 9111;
// The single running server (module-scoped: one managed Whisper at a time).
let proc: WhisperProc | null = null;
let running: { port: number; tier: WhisperTier | null } = { port: DEFAULT_PORT, tier: null };
// P-STT.5: true when we ADOPTED a server we did not spawn (an unkillable squatter on the port). Its pid is
// unknown, so stop falls back to reapPort; its model tier is unknowable, so status never claims one.
let adopted = false;
// The port of the latest start request, and whether a server of LUCID's own has answered on it in this
// run: one this module spawned, or a listener the port reaper identified as the managed whisper-server.
// Dictation uses the managed address (loopback on that port) only while this holds (managedSttHold).
let managedPort = DEFAULT_PORT;
let ownAnswered = false;

const BIN_HINT = "No whisper.cpp binary found. Set LUCID_WHISPER_BIN to a whisper-server, or the packaged app bundles one.";

// The current download/start progress (module-scoped, like the running proc). whisperStatus() reports it so
// the renderer can poll it during an in-flight install and paint a progress bar.
let installState: WhisperInstallState = { active: false, tier: null, fraction: 0, phase: "idle" };
export function whisperInstallState(): WhisperInstallState { return installState; }
function setInstall(patch: Partial<WhisperInstallState>): void { installState = { ...installState, ...patch }; }

/** A read-only snapshot for the UI: capability, which models are downloaded, and whether the server runs. */
export function whisperStatus(deps: WhisperRuntimeDeps): WhisperStatusView {
  const failure = proc?.failure?.();
  if (failure) {
    proc = null;
    running = { port: running.port, tier: null };
    setInstall({ active: false, phase: "error", reason: failure });
  }
  const caps = whisperCapability(deps.specs());
  const present = new Set(deps.listModels());
  const bin = deps.resolveBin();
  const tiers: WhisperTierView[] = caps.tiers.map((t) => {
    const model = WHISPER_MODELS[t.tier];
    const installed = present.has(model.fileName);
    return {
      tier: t.tier,
      label: model.label,
      runnable: t.runnable,
      installed,
      offered: isOfferedTier(t.tier),
      reason: t.reason,
      approxMB: model.approxMB,
      diskMB: installed ? deps.modelSizeMB?.(model.fileName) ?? null : null,
    };
  });
  // P-STT.6: recommend within the OFFERED set; the raw capability may suggest medium/large, which the
  // picker no longer carries. Keep the summary naming the tier the picker actually defaults to.
  const recommended = offeredRecommendation(caps);
  const summary = caps.recommended && recommended && caps.recommended !== recommended
    ? caps.summary.replace(`recommended model: ${caps.recommended}`, `recommended model: ${recommended}`)
    : caps.summary;
  return {
    capable: caps.capable,
    recommended, // clamped to the OFFERED set (ADR-0267 housekeeping) - never medium/large
    defaultTier: DEFAULT_WHISPER_TIER, // the product default (P-STT.6: tiny runs anywhere, autostart-safe)
    summary,
    binAvailable: !!bin,
    binHint: bin ? `whisper-server (${bin.source})` : BIN_HINT,
    running: !!proc || adopted,
    port: running.port,
    activeTier: running.tier,
    serveUrl: proc || adopted ? whisperServeUrl(running.port) : null,
    tiers,
    install: installState,
  };
}

export interface WhisperActionResult { ok: boolean; reason?: string; tier?: WhisperTier }

/** Download a model tier (DEFAULT_WHISPER_TIER if unspecified). Fail-closed on an incapable machine. */
export async function installWhisper(deps: WhisperRuntimeDeps, tier: WhisperTier | undefined, onProgress: (fraction: number) => void): Promise<WhisperActionResult> {
  const present = new Set(deps.listModels());
  const plan = planWhisperInstall(whisperCapability(deps.specs()), { tier, presentModels: present });
  if (!plan.ok) return { ok: false, reason: plan.reason };
  if (plan.alreadyInstalled) return { ok: true, tier: plan.tier };
  const dest = `${deps.modelDir.replace(/\/$/, "")}/${plan.model.fileName}`;
  setInstall({ active: true, tier: plan.tier, fraction: 0, phase: "downloading", reason: undefined });
  const r = await deps.download(plan.model, dest, (f) => { setInstall({ fraction: f }); onProgress(f); });
  if (r.ok) { setInstall({ active: false, fraction: 1, phase: "done", reason: undefined }); return { ok: true, tier: plan.tier }; }
  setInstall({ active: false, phase: "error", reason: r.reason });
  return { ok: false, reason: r.reason };
}

/** Start the managed server: resolve the binary, ensure the model is present (download if needed), spawn,
 *  health-check, and point STT at it. Idempotent-ish: a running server is stopped first. Fail-closed. */
export async function startWhisper(deps: WhisperRuntimeDeps, opts: { tier?: WhisperTier; port?: number; onProgress?: (fraction: number) => void } = {}): Promise<WhisperActionResult> {
  const bin = deps.resolveBin();
  if (!bin) return { ok: false, reason: BIN_HINT };
  const caps = whisperCapability(deps.specs());
  const plan = planWhisperInstall(caps, { tier: opts.tier, presentModels: new Set(deps.listModels()) });
  if (!plan.ok) return { ok: false, reason: plan.reason };
  const modelPath = `${deps.modelDir.replace(/\/$/, "")}/${plan.model.fileName}`;
  setInstall({ active: true, tier: plan.tier, fraction: plan.alreadyInstalled ? 1 : 0, phase: plan.alreadyInstalled ? "starting" : "downloading", reason: undefined });
  if (!plan.alreadyInstalled) {
    const dl = await deps.download(plan.model, modelPath, (f) => { setInstall({ fraction: f }); opts.onProgress?.(f); });
    if (!dl.ok) { setInstall({ active: false, phase: "error", reason: dl.reason }); return { ok: false, reason: dl.reason }; }
    setInstall({ fraction: 1, phase: "starting" });
  }
  if (proc) await stopWhisper();
  const port = opts.port ?? DEFAULT_PORT;
  managedPort = port;
  ownAnswered = false;
  // P-STT.5: a server may ALREADY hold the port - an orphan from a previous app run (nothing killed the
  // child on quit) or a user's own instance. whisper.cpp binds with SO_REUSEPORT, so a duplicate spawn
  // "works" and the kernel silently splits requests across TWO model loads (seen live: two whisper-server
  // pids both LISTENing on 9111). Reclaim the port first so the requested tier actually serves; if the
  // squatter survives (no reaper / no permission), adopt it rather than double-spawn.
  if (await deps.health(port)) {
    const leftRunning = await deps.reapPort?.(port);
    await deps.sleep(300);
    if (leftRunning?.length && await deps.health(port)) {
      const who = leftRunning.map((l) => (l.pid === null ? l.name : `${l.name} (pid ${l.pid})`)).join(", ");
      const reason = `Port ${port} is in use by ${who}, which could not be identified as LUCID's whisper-server, so it was left running. End that program and start voice again.`;
      setInstall({ active: false, phase: "error", reason });
      return { ok: false, reason };
    }
    if (await deps.health(port)) {
      adopted = true;
      ownAnswered = leftRunning !== undefined; // the reaper ran and named every listener as the managed binary
      running = { port, tier: null }; // the squatter's loaded model is unknowable - never claim a tier
      deps.setSttUrl(whisperServeUrl(port));
      setInstall({ active: false, fraction: 1, phase: "done", reason: undefined });
      return { ok: true, reason: `adopted an already-running whisper server on port ${port}` };
    }
  }
  adopted = false;
  let started: WhisperProc;
  try {
    started = deps.spawn(bin.path, whisperServerArgs(modelPath, port));
  } catch (e) {
    const reason = `Could not start whisper-server: ${e instanceof Error ? e.message : String(e)}`;
    setInstall({ active: false, phase: "error", reason });
    return { ok: false, reason };
  }
  proc = started;
  running = { port, tier: plan.tier };
  // Wait for the server to answer, then wire STT to it. whisper.cpp loads the model + inits Metal/CUDA on
  // first start, which can take several seconds (esp. larger tiers) - so poll patiently (~30s) before failing.
  await deps.sleep(300); // let the process bind before the first probe
  for (let i = 0; i < 60; i++) {
    const failure = started.failure?.();
    if (failure) {
      if (proc === started) await stopWhisper();
      setInstall({ active: false, phase: "error", reason: failure });
      return { ok: false, reason: failure };
    }
    if (await deps.health(port)) { ownAnswered = true; deps.setSttUrl(whisperServeUrl(port)); setInstall({ active: false, fraction: 1, phase: "done", reason: undefined }); return { ok: true, tier: plan.tier }; }
    await deps.sleep(500);
  }
  await stopWhisper();
  setInstall({ active: false, phase: "error", reason: "the whisper server did not become healthy in time" });
  return { ok: false, reason: "the whisper server did not become healthy in time" };
}

/** P-STT.6 + P-STT.7: should the app autostart the managed server on launch? Pure, so the gate is
 *  unit-tested; dev.ts feeds it the live status + voice settings. Autostart only when:
 *  - a binary RESOLVED (status.binAvailable): the packaged bundle, the runtime-staged dev binary,
 *    LUCID_WHISPER_BIN, or one on PATH. This replaced the old packaged-only gate - a dev run that has
 *    staged the pinned binary (clicked Install & start once) autostarts exactly like the installed app,
 *    while a fresh dev checkout with no binary still does nothing surprising,
 *  - Whisper is the chosen STT engine (never race an ElevenLabs user),
 *  - the sttUrl is empty or loopback - a REMOTE url means the user runs their own server elsewhere,
 *    and startWhisper would clobber that wiring via setSttUrl,
 *  - the machine is capable, and nothing is running or mid-install. */
export function shouldAutostartWhisper(status: WhisperStatusView, voice: { sttProvider: string; sttUrl: string }): boolean {
  if (voice.sttProvider !== "whisper") return false;
  if (!status.capable || !status.binAvailable || status.running || status.install.active) return false;
  if (voice.sttUrl) {
    try {
      if (!isLoopbackHost(new URL(voice.sttUrl).hostname)) return false;
    } catch { /* unparseable url: treat as unset and manage locally */ }
  }
  return true;
}

function isLoopbackHost(host: string): boolean {
  return host === "127.0.0.1" || host === "localhost" || host === "::1" || host === "[::1]";
}

/** The managed address is loopback on the managed port. It is used for dictation only while a server of
 *  LUCID's own has answered on it in this run and is still held (spawned and not exited, or identified by
 *  the port reaper). Otherwise this returns the text the user reads: the reason the last start reported,
 *  or that on-device voice is not running. Any other address (the user's own server) returns null. */
export function managedSttHold(sttUrl: string): string | null {
  let url: URL;
  try { url = new URL(sttUrl); } catch { return null; }
  if (!isLoopbackHost(url.hostname) || Number(url.port) !== managedPort) return null;
  if (ownAnswered && (adopted || (proc !== null && !proc.failure?.()))) return null;
  return (installState.phase === "error" && installState.reason) || "On-device voice is not running. Start it in Settings, Voice, then dictate again.";
}

/** One clip to the offline Whisper address: whisper.cpp's /inference first, then the OpenAI-compatible
 *  route only on a transport failure. A held managed address gets its note and no request at all. */
export async function whisperTranscribe(sttUrl: string, audio: Uint8Array, topts: TranscribeOptions, openAi: { apiKey?: string; model: string }): Promise<{ text: string; note: string }> {
  const held = managedSttHold(sttUrl);
  if (held) return { text: "", note: held };
  let r = await new WhisperCppSttBackend({ baseUrl: sttUrl }).transcribe(audio, topts);
  if (sttTransportFailed(r)) r = await new OpenAiCompatibleSttBackend({ baseUrl: sttUrl, apiKey: openAi.apiKey, model: openAi.model }).transcribe(audio, topts);
  return { text: r.text, note: r.note ?? "" };
}

/** Stop the managed server (no-op if not running). An ADOPTED server has no pid handle, so stopping it
 *  needs the injected port reaper (pass deps from the API route); without one it is left running. */
export async function stopWhisper(deps?: WhisperRuntimeDeps): Promise<WhisperActionResult> {
  if (proc) { try { proc.kill(); } catch { /* already gone */ } proc = null; }
  if (adopted) { try { await deps?.reapPort?.(running.port); } catch { /* best-effort */ } adopted = false; }
  ownAnswered = false;
  running = { port: running.port, tier: null };
  return { ok: true };
}

/** Full model-file set (used by dev.ts to list which tiers are on disk). */
export function whisperModelFiles(): string[] {
  return whisperModelFileNames();
}

/** P-STT.6 (ADR-0267): delete a downloaded model's weights. Fail-closed: never the tier the running
 *  server has loaded (stop it first); a filesystem failure is reported, not thrown. Idempotent when the
 *  file is already absent. Works for EVERY catalog tier, offered or not - reclaiming disk from a
 *  no-longer-offered medium/large install is exactly the point. */
export function removeWhisperModel(deps: WhisperRuntimeDeps, tier: WhisperTier): WhisperActionResult {
  const model = WHISPER_MODELS[tier];
  if (!model) return { ok: false, reason: `unknown model tier: ${String(tier)}` };
  if ((proc || adopted) && running.tier === tier) return { ok: false, reason: `The ${tier} model is loaded by the running server - stop it first.` };
  if (!deps.listModels().includes(model.fileName)) return { ok: true, tier }; // already gone
  if (!deps.removeModel) return { ok: false, reason: "model removal is unavailable in this build" };
  return deps.removeModel(model.fileName)
    ? { ok: true, tier }
    : { ok: false, reason: `couldn't delete ${model.fileName} from ${deps.modelDir}` };
}
