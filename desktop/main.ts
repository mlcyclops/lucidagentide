// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/main.ts - Electron main process for LucidAgentIDE.
//
// Thin shell: it spawns the Bun dev server (desktop/dev.ts) - which serves the
// renderer, the read-only dashboards, AND a real omp-ACP chat backend
// (desktop/acp_backend.ts, with the security gate loaded) - then loads it in a
// frameless window. Chat/config/data all flow over HTTP from that server, so the
// browser build and the desktop app share one real backend. The preload only
// adds native window controls + crisp zoom.

import { app, BrowserWindow, clipboard, crashReporter, dialog, ipcMain, Menu, powerMonitor, safeStorage, screen, shell } from "electron";
import { execFile, spawn, type ChildProcess } from "node:child_process";
import { createHash, randomBytes } from "node:crypto";
import { appendFileSync, chmodSync, copyFileSync, createWriteStream, existsSync, mkdirSync, readdirSync, readFileSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { connect, createServer } from "node:net";
import { homedir } from "node:os";
import { basename, join, resolve } from "node:path";
import { initAutoUpdate } from "./updater.ts";
import { parseUpdateCheck } from "./update_lanes.ts";
import { askLucidImagesDir, saveAsSource } from "./ask_lucid_images.ts"; // P-ASKLUCID.9 (ADR-0600): Save image as
import { ATTENTION_POLL_MS, createAttentionNotifier } from "./attention_notifier.ts"; // P-ATTN.1 (ADR-0781): "Needs you" OS notifications
import { ensureRuntimes, findBun, needsBootstrap, ompResolution } from "./runtime.ts";
import { ompUnavailableReport } from "./omp_bin.ts"; // P-OMP-BOOT.1 (ADR-0357): the one-shot loud boot report
import { createSplash, setSplashStatus } from "./splash.ts";
import { listCredentials, readCredential, type SafeStorageLike, type VaultIo } from "./cred_vault.ts";
import { credDeleteEverywhere, credListMerged, credRotateEngine, credStoreEngine, engineCredClient, migrateCredVault, type LegacyCredVault, type StoreInput } from "./cred_engine_client.ts"; // P-VAULT-V2.1 (ADR-0474)
import { credEnvPlan } from "./cred_env.ts"; // P-VAULT-V2.1 (ADR-0474): the one credential -> env plan
import { bestEngineLine, classifyEngineFailure, isProtectedInstallRoot, probeDirWritable, type WriteProbe } from "./engine_boot.ts";
import { resolveEngineSpawn } from "./engine_launch.ts"; // P-WINBOOT.2 (ADR-0260): prefer the compiled engine binary
import { crashDumpDirFor, MAIN_PIDS_FILE, nextMainPids, pruneCrashDumps } from "./crash_dumps.ts"; // P-CRASHDUMP.1 (ADR-0748)
import { materializeLocalProviders, registerLocalProviderEgress } from "./local_providers_runtime.ts";
import { GPU_SANDBOX_FLAG_FILE, GPU_SANDBOX_SWITCH, decideGpuAction, gpuDeathLogLine, relaunchArgs } from "./gpu_watchdog.ts";
import { decideReloadRetry, decideRendererAction, engineAppUrl, freshRendererWatch, reloadFailedLogLine, rendererGoneLogLine, rendererResponsivenessLogLine } from "./renderer_watchdog.ts";
import { formatPortIncident, formatSquatter, healthVerdict, ownerProbeSpec, parseOwnerProbe, type HealthVerdict, type SquatterInfo } from "./port_guard.ts"; // P-PORTGUARD.1 (ADR-0305): the engine port handshake
import { classifyPortHolder, orphanDialog, reapSpec } from "./orphan_engine.ts"; // P-PORTGUARD.3 (ADR-0382): reap our own orphan, after a warning
import { assessPreviousRun, freshLedger, markClean, readLedgerText, runLedgerPath, withEngine, writeLedger, type PreviousRun, type RunLedger } from "./run_ledger.ts"; // P-RECOVER.1 (ADR-0385)
import { currentEngineTargets, engineRecordFromProbe, listProcesses, planLeftovers, stopProcesses, type EngineVerdict, type ProcRow } from "./leftover_reaper.ts"; // P-RECOVER.1 (ADR-0385)
import { incidentDir, recordIncident } from "./incident_store.ts"; // P-RECOVER.1 (ADR-0385)
import { logTail } from "./engine_recovery.ts"; // P-RECOVER.1 (ADR-0385): one line-aligned tail reader
import type { IncidentEvent, IncidentInput, IncidentProcess } from "./incident_report.ts";
import { backfillCanonicalFromInstance, seedInstanceFromCanonical } from "./oscrypt_seed.ts"; // one safeStorage key across port-keyed instances
import { listLocalProviders, embeddingsConfig, personalBaseDir, personalProtectorsPath } from "./settings_store.ts";
import { DeviceUnlockError, helperSepRunner, KgDeviceUnlock, macSecureEnclaveProvider, windowsHelloProvider } from "./kg_device_unlock.ts"; // P-KGBIO.1 (ADR-0454)
import { parseKeyCombo } from "./browser_keys.ts"; // P-BROWSER.2: agent key combos, parsed by one shared rule
import { BROWSER_POLICY_WORLD, SNAPSHOT_JS, freshnessJs, isBrowserAction, isBrowserPageShape, settleJs, targetJs, type BrowserAction, type BrowserFreshness } from "./browser_snapshot.ts"; // P-JEV.4 (ADR-0379): the Jev policy's page scripts
import { captureCropFromCssRect } from "./preview_capture.ts"; // P-PREVIEW.1: CSS-px rect -> DIP crop (zoom-aware)
import { flavorInfo, resolveBuildFlavor } from "./build_flavor.ts"; // CREATOR-0 (ADR-0279): the product-line identity
import { engineBuildCapabilitiesEnv, fixBuildCapabilities, resolveBuildCapabilities } from "./build_capabilities.ts"; // P-CAPS.1 (ADR-0829)
import { installAppNavigation, openExternalHttp } from "./navigation_policy.ts";
import { ADMIN_BOUNDS_FILE, ADMIN_MIN_SIZE, ADMIN_PARTITION, ADMIN_WINDOW_TITLE, adminBounds, adminNavigation, adminOpenAction } from "./admin_window.ts"; // P-RS-WINDOW.1 (ADR-0543)
import { pluginOrigin } from "./plugins/ports.ts";
import { isEngineDocument } from "./origin_guard.ts"; // P-SANDBOX.15 (ADR-0396): the UI token goes only to our own window
import { installCliForwarder } from "./cli_forwarder.ts"; // P-TUI.2: `lucid` from any terminal on an installed machine

// P-PORTGUARD.4 (ADR-0458): every LUCID engine exports its own LUCID_* env (identity, data root, vault dir,
// token'd loopback URLs, its main's pid) to the agent's shells and terminals. An app launched from one of
// them (an agent asked to "open Creator") inherited all of it: the other app's flavor, its vault directory,
// its engine's URLs and tokens. LUCID_MAIN_PID is only ever set by a LUCID main for ITS engine, so seeing
// it here means this process was started inside another LUCID's tree: drop the inherited LUCID_* before
// anything reads them. LUCID_PORT stays (no engine sets it; it is only ever the launcher's own choice).
// Under another LUCID a deliberate override cannot be told from a leak, so dev overrides need a clean shell.
if (process.env.LUCID_MAIN_PID) {
  const inherited = Object.keys(process.env).filter((k) => k.startsWith("LUCID_") && k !== "LUCID_PORT");
  for (const k of inherited) delete process.env[k];
  console.log(`[main] started inside another LUCID's process tree: ignored ${inherited.length} inherited LUCID_* variable(s)`);
}

// CREATOR-0 (ADR-0279): resolve the BUILD FLAVOR before anything reads an identity-derived path.
// Order (ADR-0458): the packaged package.json's `lucidBuildFlavor` (electron-builder extraMetadata), then
// the env var (a dev run; build-creator.ts bakes it into the Creator dev bundle), then the standard Agent
// build. Renaming the app is what actually separates the two products on disk (userData, the
// single-instance lock, and the Windows os_crypt key all key on the app name), so it happens FIRST and only
// for the Creator flavor - the standard build's paths must not move by a single byte.
// The app's own package.json, read once: the flavor marker and (P-CAPS.1) the capability list both live there.
const packagedMetaText = ((): string | null => {
  try { return readFileSync(join(app.getAppPath(), "package.json"), "utf8"); } catch { return null; }
})();
const packagedBuildFlavor = ((): string => {
  try {
    const meta = JSON.parse(packagedMetaText ?? "") as { lucidBuildFlavor?: unknown };
    return typeof meta.lucidBuildFlavor === "string" ? meta.lucidBuildFlavor : "";
  } catch { return ""; }
})();
// The literal `process.env.LUCID_BUILD_FLAVOR` is what build-creator.ts's define replaces, so a dev Creator
// bundle carries "creator" baked in; passing `process.env` itself (as before ADR-0458) left the define with
// nothing to replace, and `start:creator` ran as the Agent.
const BUILD = flavorInfo(resolveBuildFlavor({ LUCID_BUILD_FLAVOR: process.env.LUCID_BUILD_FLAVOR }, packagedBuildFlavor));
if (BUILD.creatorBuild) {
  app.setName(BUILD.productName);
  if (process.platform === "win32") { try { app.setAppUserModelId(BUILD.appId); } catch { /* taskbar grouping only */ } }
}
// P-CAPS.1 (ADR-0829): the build capabilities, default none. Packaged: ONLY the stamped
// `lucidBuildCapabilities` (an inherited LUCID_BUILD_CAPABILITIES is ignored); a dev run: only the env var.
// Fixed once for this process; the engine gets the same list through engineBuildCapabilitiesEnv (startDevServer).
const BUILD_CAPS = fixBuildCapabilities(resolveBuildCapabilities({ packaged: app.isPackaged, packageJson: packagedMetaText, env: process.env }));
console.log(`[main] build capabilities: ${BUILD_CAPS.length ? BUILD_CAPS.join(", ") : "none"}`);

const DEFAULT_PORT = BUILD.defaultPort;
// P-PORTGUARD.4 (ADR-0458): two ports. IDENTITY_PORT is the port this instance is KEYED on (userData suffix,
// os_crypt seeding, the deep-link claim): the flavor default, or an explicit LUCID_PORT. PORT is where the
// engine actually binds: it starts as IDENTITY_PORT and moves only when the default is busy at launch
// (rollOffBusyPort), WITHOUT moving the identity, so a roll never strands settings, vault or sessions.
const PORT_EXPLICIT = typeof process.env.LUCID_PORT === "string" && process.env.LUCID_PORT.trim() !== "";
const IDENTITY_PORT = Number(process.env.LUCID_PORT ?? DEFAULT_PORT);
let PORT = IDENTITY_PORT;
// A LUCID on a NON-DEFAULT port is a deliberately separate instance: LucidAgentIDE.bat rolls a free port
// when 5319 is taken, precisely so a dev build can run beside an installed one. Electron's single-instance
// lock (below, ADR-0206) is keyed on the userData directory and knows nothing about the port, so without
// this the second launch hit the guard, quit, and merely FOCUSED the first window - making the control
// panel's port-picking dead effort. Two instances can never share a port, so keying identity on the port
// makes them never share a lock. The default-port instance keeps the canonical identity, so the lucid://
// OAuth deep-link still re-focuses the primary app rather than spawning an engine.
// Must run before requestSingleInstanceLock() and before anything resolves a userData path.
// P-FLEET.CONN1: Chromium allows six HTTP/1.1 connections per host, and every running agent holds one open for
// its whole turn (its NDJSON stream), as do Main's turn and each Visualize watch. With four agents working the
// window's other requests to the engine (fleet status, health, sessions) queued forever: Visualize showed
// "0 agents" and the status bar sat on "Checking". The engine is this machine's own loopback server, so the cap
// protects nothing here; it is lifted for the loopback hosts only, before app-ready as Chromium requires.
app.commandLine.appendSwitch("ignore-connections-limit", "127.0.0.1,localhost");
const CANONICAL_USER_DATA = app.getPath("userData"); // the unsuffixed install identity - owns the one true safeStorage key
if (IDENTITY_PORT !== DEFAULT_PORT) app.setPath("userData", `${app.getPath("userData")}-${IDENTITY_PORT}`);
// P-CRASHDUMP.1 (ADR-0748, issue #764): keep a local minidump when a process dies, under <userData>/crash-dumps
// (Windows: %LOCALAPPDATA%\<userData name>\crash-dumps, never the Roaming profile), owner-only (0700),
// capped at CRASH_DUMP_KEEP and CRASH_DUMP_MAX_AGE_MS, newest main-process dump always kept. Local only: uploadToServer false, no submitURL. Must follow the userData suffix
// above and precede app-ready so every child process is monitored. LUCID_CRASH_DUMP_DIR reaches the engine
// (inherited env) only when the reporter really started, so Settings never names a folder nothing writes to.
// Dev builds can prove it with LUCID_DEV_FORCE_CRASH=1.
{
  delete process.env.LUCID_CRASH_DUMP_DIR;
  const dumps = crashDumpDirFor(app.getPath("userData"), process.platform, process.env.LOCALAPPDATA);
  if (!dumps) console.error("[main] crash reporter off: LOCALAPPDATA or userData unset or relative");
  else {
    try {
      mkdirSync(dumps, { recursive: true, mode: 0o700 });
      if (process.platform !== "win32") chmodSync(dumps, 0o700); // mkdir leaves an existing folder's mode alone
      pruneCrashDumps(dumps);
      // Record this main pid so the next prune can tell a WER dump of main (<exe>.<pid>.dmp) from a child's.
      const pidsPath = join(dumps, MAIN_PIDS_FILE);
      let pids = "";
      try { pids = readFileSync(pidsPath, "utf8"); } catch { /* first launch */ }
      try { writeFileSync(pidsPath, nextMainPids(pids, process.pid), { mode: 0o600 }); } catch { /* best effort: dumps still kept by count */ }
      app.setPath("crashDumps", dumps);
      crashReporter.start({ uploadToServer: false });
      process.env.LUCID_CRASH_DUMP_DIR = dumps;
    } catch (err) { console.error("[main] crash reporter not started:", err); }
  }
  if (!app.isPackaged && process.env.LUCID_DEV_FORCE_CRASH === "1") process.crash();
}
// safeStorage on Windows is Chromium os_crypt: its AES key lives in `<userData>/Local State`, so the
// per-port userData above silently gave EVERY instance its own encryption key while the credential vault
// (~/.omp/lucid-cred-vault) is global. A key stored on port A was undecryptable on port B: readCredential
// failed closed, the Local Provider was skipped at engine spawn, and the model vanished from the picker
// with the UI still saying "key in vault". Seed this instance's Local State from the canonical dir NOW -
// before Chromium reads it at app-ready - so every instance shares the canonical key. macOS (Keychain)
// and Linux (libsecret) key by app NAME and already share; this is win32-only. Best-effort: a failed
// seed just means this instance mints its own key (the pre-fix behavior).
const localStatePath = (dir: string): string => join(dir, "Local State");
function readTextBestEffort(p: string): string { try { return readFileSync(p, "utf8"); } catch { return ""; } }
if (process.platform === "win32" && IDENTITY_PORT !== DEFAULT_PORT) {
  try {
    const instPath = localStatePath(app.getPath("userData"));
    const seed = seedInstanceFromCanonical(readTextBestEffort(localStatePath(CANONICAL_USER_DATA)), readTextBestEffort(instPath));
    if (seed.changed && seed.content !== undefined) {
      mkdirSync(app.getPath("userData"), { recursive: true });
      writeFileSync(instPath, seed.content);
    }
  } catch (err) { console.error("[main] os_crypt seed failed (instance will mint its own key):", err); }
}
let REPO = "";
const preloadPath = () => join(app.getAppPath(), "dist", "preload.js");
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

let win: BrowserWindow | null = null;
let dev: ChildProcess | null = null;
let runtimeEnv: Record<string, string> = {};
// P-WINBOOT.1 (ADR-0259): the engine child's exit + a bounded tail of its output, so a boot failure is
// diagnosed the instant it dies (see classifyEngineFailure) rather than after the full 30s health timeout.
let engineExit: { code: number | null } | null = null;
let engineTail = "";
// P-PORTGUARD.1 (ADR-0305): what startDevServer actually spawned, so the foreign-port incident block
// can name the EXPECTED engine next to the observed squatter.
let engineDesc = "";

// ── P-KGMARKET.4 (ADR-0206): lucid://auth deep link for hosted marketplace sign-in ──────────────────
// After the user signs in on the hosted page, the browser redirects to lucid://auth?token=...; the OS hands
// that URL to this app, which forwards it to the renderer (market_boot.handleAuthCallback). On Windows/Linux a
// cold or second launch delivers it as an argv entry (caught by the single-instance handler); on macOS it
// arrives via "open-url". A URL that lands before the window is ready is queued and flushed on did-finish-load.
// CREATOR-0: Creator claims `lucid-creator://`, NEVER `lucid://` - stealing the standard build's scheme
// would hand it the OAuth callback for a sign-in the user started in the other app.
const AUTH_PROTOCOL = BUILD.authProtocol;
let pendingAuthUrl: string | null = null;
const firstAuthUrl = (argv: string[]): string | null => argv.find((a) => a.startsWith(`${AUTH_PROTOCOL}://`)) ?? null;
function forwardAuthUrl(url: string | null): void {
  if (!url) return;
  if (win && !win.webContents.isLoading()) win.webContents.send("lucid:authCallback", url);
  else pendingAuthUrl = url; // deliver once the renderer has loaded
}

// ADR-0177: the engine's startup output is TEED to a log file, so a boot failure diagnoses itself.
// The v1.10.2 brick (a packaging filter stripped a runtime-imported file) was only debuggable by
// relaunching from a terminal - now the crash text is sitting in engine.log for the error dialog to
// point at. Best-effort: a failed tee never blocks the engine.
const engineLogPath = (): string => join(app.getPath("userData"), "engine.log");
function openEngineLog(): ((d: unknown) => void) {
  try {
    const s = createWriteStream(engineLogPath(), { flags: "a" });
    s.write(`\n--- engine start ${new Date().toISOString()} · v${app.getVersion()}${app.isPackaged ? " (packaged)" : " (dev)"} ---\n`);
    return (d) => { try { s.write(d as Buffer); } catch { /* never block the engine */ } };
  } catch { return () => { }; }
}
const appendEngineLog = (line: string): void => { try { appendFileSync(engineLogPath(), line); } catch { /* best-effort */ } };

// ── P-RECOVER.1 (ADR-0385): run ledger, startup leftovers, engine restart ────────────────────────────
// run_ledger.ts decides whether the previous run died; leftover_reaper.ts decides what it provably left
// running and stops exactly that. This is only the wiring. Every recovery writes ONE incident report
// (incident_store.ts); the window offers it to the user, and submitting is always the user's choice.
let runLedger: RunLedger | null = null; // null until this process owns the single-instance lock
let previousRun: PreviousRun = { verdict: "none" };
function saveRunLedger(next: RunLedger): void {
  runLedger = next;
  writeLedger(runLedgerPath(app.getPath("userData")), next);
}
/** A deliberate exit (normal quit, a Quit chosen on a startup dialog, the GPU relaunch, OS shutdown) is
 *  not a crash, so the next launch must not treat it as one. Only once nothing this run started is left
 *  running: exits that still own an engine go through endRun(). */
function markRunClean(): void {
  if (runLedger && !runLedger.clean) saveRunLedger(markClean(runLedger));
}
/** Upper bound on stopping and verifying the engine tree at exit, so a quit never hangs on it. */
const END_RUN_MS = 20_000;
/** Upper bound on the engine's graceful vault cleanup before the engine tree is stopped. */
const VAULT_SHUTDOWN_MS = 4_000;
let runEnding: Promise<void> | null = null;
/** End this run deliberately: stop the engine and everything under it (the omp agent tree included, which
 *  killing the engine alone does not reach), and mark the run clean only when that is VERIFIED. Otherwise
 *  the ledger stays unclean, so the next launch's reaper still looks for what this run left. Shared by
 *  every exit path that still owns an engine. */
function endRun(): Promise<void> {
  runEnding ??= (async () => {
    appendEngineLog(`\n--- ${new Date().toISOString()} P-RECOVER.1 exit: stopping the engine ---\n`);
    // Security review VAULT-ENV-MATERIALIZE-SYNCED: the kill below is TerminateProcess on Windows, so no exit
    // handler of the engine runs. Ask it first (main-only, MAC-authenticated) to blank any `.env` it wrote
    // temporarily and wipe its secret temp folders. Bounded: a hung engine never holds up the quit, and
    // whatever is left is cleaned at the next engine start.
    if (dev?.pid && dev.exitCode === null) {
      const cleaned = await Promise.race([engineVault().shutdown().then(() => true, () => false), sleep(VAULT_SHUTDOWN_MS).then(() => false)]);
      if (!cleaned) appendEngineLog("- The engine did not confirm its vault cleanup; the next engine start re-blanks and sweeps what is left.\n");
    }
    const timedOut = sleep(END_RUN_MS).then(() => false);
    const verified = await Promise.race([stopCurrentEngine([]).then((r) => r.verified, () => false), timedOut]);
    if (verified) markRunClean();
    else appendEngineLog("- The engine and its processes could not be verified stopped; the run stays unclean so the next launch checks for leftovers.\n");
  })();
  return runEnding;
}
/** Record the engine the moment it spawns (spawn time + spawned command), then refine with the OS's own
 *  creation time and image path: that is what the next launch's ownership proof compares against. */
function recordEngineInLedger(child: ChildProcess, cmd: string): void {
  const pid = child.pid;
  if (!runLedger || !pid) return;
  const spawnedAt = Date.now();
  saveRunLedger(withEngine(runLedger, engineRecordFromProbe(process.platform, pid, null, cmd, spawnedAt)));
  listProcesses(process.platform, pid).then((rows) => {
    const row = rows.find((r) => r.pid === pid);
    if (row && runLedger && dev === child) saveRunLedger(withEngine(runLedger, engineRecordFromProbe(process.platform, pid, row, cmd, spawnedAt)));
  }, () => { /* the provisional record stands */ });
}
function incidentIdentity(): Pick<IncidentInput, "product" | "version" | "platform" | "arch" | "home"> {
  return { product: BUILD.productName, version: app.getVersion(), platform: process.platform, arch: process.arch, home: homedir() };
}
const isoOrUndefined = (ms: number | null): string | undefined => (ms ? new Date(ms).toISOString() : undefined);
const ENGINE_VERDICT_TEXT: Record<EngineVerdict, string> = {
  "no-record": "The previous run recorded no engine process",
  "alive-ours": "The previous run's engine was still running (its pid, image path and start time match the run ledger)",
  gone: "The previous run's engine had already exited",
  "pid-reused": "The previous run's engine had exited and its process id now belongs to an unrelated program, which was left alone",
};

/** Wait (up to `ms`) for nothing to be listening on the engine port. True when it is free. */
async function waitPortFree(ms: number): Promise<boolean> {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline && (await portAccepting())) await sleep(200);
  return !(await portAccepting());
}

/**
 * The previous run did not record a clean exit. Stop what it provably left running (the ownership rules
 * live in leftover_reaper.ts: recorded engine by pid + image + start time and its descendants; never this
 * process or its children, never anything else). Processes that only name a gone engine's pid as parent
 * are reported and left running. Log it, and write ONE incident with outcome "pending". The window
 * settles it after it tries to resume the previous session.
 * Runs before the engine spawns and before P-PORTGUARD.3, whose dialog still covers what this cannot prove.
 */
async function recoverFromUncleanExit(prev: RunLedger): Promise<void> {
  const events: IncidentEvent[] = [{
    at: prev.mainStartedAt,
    what: `The previous run (version ${prev.appVersion || "unknown"}, main process ${prev.mainPid}) started and never recorded a clean exit.`,
  }];
  const lines = [
    `- Previous run: main pid ${prev.mainPid}, started ${new Date(prev.mainStartedAt).toISOString()}, version ${prev.appVersion || "unknown"}`,
    `- Recorded engine: ${prev.engine ? `pid ${prev.engine.pid}, started ${new Date(prev.engine.startedAt).toISOString()}, ${prev.engine.exe}` : "none"}`,
  ];
  let processes: IncidentProcess[] = [];
  let listFailed = false;
  if (prev.engine) {
    try {
      const plan = planLeftovers(await listProcesses(process.platform), prev.engine, { selfPid: process.pid, platform: process.platform });
      events.push({ at: Date.now(), what: `${ENGINE_VERDICT_TEXT[plan.engineVerdict]}. ${plan.targets.length} leftover process(es) were proven to belong to it.` });
      lines.push(`- Engine: ${plan.engineVerdict}`);
      const unproven = plan.unproven ?? [];
      if (unproven.length) {
        processes = unproven.map((u) => ({ pid: u.pid, name: u.name, role: u.role, startedAt: isoOrUndefined(u.startedAt), action: "left-running" as const }));
        for (const u of unproven) lines.push(`- left running: pid ${u.pid} ${u.name}, started ${u.startedAt === null ? "at an unknown time" : new Date(u.startedAt).toISOString()}; ${u.why}`);
        events.push({ at: Date.now(), what: `${unproven.length} process(es) could not be proven to be ${BUILD.productName}'s (they name a gone engine's process id as parent, or started after the process list was read), so they were left running.` });
      }
      if (plan.targets.length) {
        const fate = await stopProcesses(plan.targets);
        processes = [...processes, ...plan.targets.map((t) => ({ pid: t.pid, name: t.name, role: t.role, startedAt: isoOrUndefined(t.startedAt), action: fate.get(t.pid) ?? "stop-failed" }))];
        for (const t of plan.targets) lines.push(`- ${fate.get(t.pid) ?? "stop-failed"}: pid ${t.pid} ${t.name} (${t.role}), ${t.why}`);
        const stopped = processes.filter((p) => p.action === "stopped").length;
        events.push({ at: Date.now(), what: `Stopped ${stopped} of ${plan.targets.length} leftover process(es).` });
        const free = await waitPortFree(6000);
        lines.push(`- Port ${PORT}: ${free ? "free" : "still in use"}`);
        events.push({ at: Date.now(), what: free ? `Port ${PORT} is free.` : `Port ${PORT} is still in use; startup continues and reports it if the engine cannot bind.` });
      }
    } catch (e) {
      lines.push(`- The process list could not be read (${e instanceof Error ? e.message : String(e)}); nothing was stopped.`);
      listFailed = true;
      events.push({ at: Date.now(), what: "The process list could not be read, so nothing was stopped." });
    }
  } else {
    events.push({ at: Date.now(), what: "The previous run recorded no engine process, so there was nothing to stop." });
  }
  if (!processes.some((p) => p.action !== "left-running")) lines.push("- Nothing was stopped.");
  appendEngineLog(`\n--- ${new Date().toISOString()} P-RECOVER.1 startup recovery ---\n${lines.join("\n")}\n`);
  const stoppedAny = processes.some((p) => p.action === "stopped");
  const leftRunning = processes.filter((p) => p.action === "left-running").length;
  const leftNote = leftRunning
    ? ` ${leftRunning} process(es) that may have been started by the previous run were left running, because they could not be proven to be ${BUILD.productName}'s; they are listed in this report.`
    : "";
  const summary = stoppedAny
    ? `${BUILD.productName} did not shut down cleanly last time and left processes running. They were identified from the run ledger and stopped before the new engine started.${leftNote} The window will try to resume the previous chat session.`
    : `${BUILD.productName} did not shut down cleanly last time (a crash, a forced close, or a power loss). ${listFailed ? "The process list could not be read, so nothing was checked or stopped." : leftRunning ? "Nothing was stopped." : "No leftover process that could be linked to the previous run needed stopping; processes that could not be linked to it are not listed."}${leftNote} The window will try to resume the previous chat session.`;
  // Incidents live in userData, which the engine gets as LUCID_DATA_ROOT: never in ~/.omp, which the
  // contained agent may write (incident_store.ts).
  const meta = recordIncident({
    ...incidentIdentity(),
    kind: stoppedAny ? "leftover-processes" : "unclean-shutdown",
    outcome: "pending",
    summary,
    events,
    processes,
    logs: [{ name: "engine.log (tail)", text: logTail(engineLogPath()) }],
  }, incidentDir(app.getPath("userData")));
  appendEngineLog(meta ? `- Incident ${meta.id} recorded.\n` : "- The incident report could not be written.\n");
}

// Engine restart (window-requested via lucid:engineRestart, or a relaunch that finds no window and no
// engine). Refused while the engine answers health with this launch's nonce, and at most once a minute,
// so neither a buggy renderer nor repeated relaunches can turn into a kill loop.
type EngineRestartResult = { ok: boolean; reason: string; incidentId?: string };
const ENGINE_RESTART_MIN_INTERVAL_MS = 60_000;
let lastEngineRestartAt = 0;
let engineRestartInFlight: Promise<EngineRestartResult> | null = null;

/** One nonce-checked health probe: true only when OUR engine answers (a squatter never counts). */
async function engineAnswersHealth(): Promise<boolean> {
  try {
    const res = await fetch(`http://127.0.0.1:${PORT}/api/health`, { signal: AbortSignal.timeout(3000) });
    const text = await res.text();
    let body: unknown = text;
    try { body = JSON.parse(text); } catch { /* healthVerdict fails closed on the raw text */ }
    return healthVerdict(ENGINE_NONCE, res.ok, body) === "ours";
  } catch { return false; }
}

/** Stop the CURRENT engine and everything under it, and say whether that is VERIFIED. The root is our own
 *  child: its pid counts only when the handle still shows it running AFTER the process listing
 *  (currentEngineTargets), so a pid given away during the listing is never selected; descendants are walked with the creation-order
 *  check, and every pid is killed by name (never taskkill /T). When the root's creation time is unknown,
 *  no descendant can be proven, so only the child handle is killed and nothing is verified. An engine that
 *  already exited proves nothing about processes that name its pid: they are logged and left running, and
 *  the run is not verified, so the next launch reports them again. Verified means the process table was
 *  read, the engine is gone, and every process found was confirmed stopped. If the table cannot be read,
 *  only the child handle is killed (its omp child exits on stdin EOF) and nothing is verified. */
async function stopCurrentEngine(events: IncidentEvent[]): Promise<{ processes: IncidentProcess[]; verified: boolean }> {
  const child = dev;
  if (!child?.pid) return { processes: [], verified: true }; // this run never started an engine
  const running = (): boolean => child.exitCode === null && child.signalCode === null;
  const wasRunning = running();
  const exited = Promise.withResolvers<void>();
  child.once("exit", () => exited.resolve());
  let targets: Array<ProcRow & { role: string }> = [];
  let unproven: Array<ProcRow & { role: string }> = [];
  let walked = false;
  let runningAfterListing = wasRunning;
  try {
    const rows = await listProcesses(process.platform);
    // The handle is read again AFTER the listing: only an engine running through the whole listing makes
    // its pid's row ours; otherwise the ledger rules apply (currentEngineTargets).
    ({ targets, unproven, walked } = currentEngineTargets({
      rows, childPid: child.pid, stillRunning: (runningAfterListing = wasRunning && running()), ledgerEngine: runLedger?.engine ?? null,
      selfPid: process.pid, platform: process.platform, listedAt: Date.now(),
    }));
  } catch { /* fall through to the handle kill; nothing is verified */ }
  let processes: IncidentProcess[] = unproven.map((u) => ({ pid: u.pid, name: u.name, role: u.role, startedAt: isoOrUndefined(u.startedAt), action: "left-running" as const }));
  if (targets.length) {
    const fate = await stopProcesses(targets);
    processes = [...processes, ...targets.map((t) => ({ pid: t.pid, name: t.name, role: t.role, startedAt: isoOrUndefined(t.startedAt), action: fate.get(t.pid) ?? "stop-failed" }))];
  }
  if (running()) { try { child.kill("SIGKILL"); } catch { /* already gone */ } }
  if (running()) await Promise.race([exited.promise, sleep(5000)]);
  const stopped = processes.filter((p) => p.action === "stopped").length;
  events.push({
    at: Date.now(),
    what: !runningAfterListing
      ? `The engine process had already exited.${walked ? "" : " What it left could not be checked fully, so the stop is not verified."}${targets.length ? ` Stopped ${stopped} of ${targets.length} process(es) it left running.` : ""}${unproven.length ? ` ${unproven.length} process(es) could not be proven to be ${BUILD.productName}'s and were left running.` : ""}`
      : running() ? "The engine process did not exit when stopped." : `Stopped the engine and ${Math.max(0, stopped - 1)} process(es) under it.${unproven.length ? ` ${unproven.length} process(es) under it started after the process list was read and were left running.` : ""}`,
  });
  appendEngineLog(processes.map((p) => `- ${p.action}: pid ${p.pid} ${p.name} (${p.role})\n`).join("")
    || (runningAfterListing ? `- Stopped engine pid ${child.pid} by its process handle.\n` : `- Engine pid ${child.pid} had already exited; no process that could be linked to it was found.\n`));
  return { processes, verified: walked && !running() && processes.every((p) => p.action === "stopped") };
}

async function restartEngineNow(trigger: string): Promise<EngineRestartResult> {
  if (runEnding) return { ok: false, reason: "exiting" }; // the app is quitting: never spawn an engine it would orphan
  if (await engineAnswersHealth()) return { ok: false, reason: "engine-healthy" };
  const startedAt = Date.now();
  if (startedAt - lastEngineRestartAt < ENGINE_RESTART_MIN_INTERVAL_MS) return { ok: false, reason: "rate-limited" };
  lastEngineRestartAt = startedAt;
  appendEngineLog(`\n--- ${new Date(startedAt).toISOString()} P-RECOVER.1 engine restart (${trigger}) ---\n`);
  const events: IncidentEvent[] = [{ at: startedAt, what: `The engine stopped answering status checks and a restart was ${trigger}.` }];
  const { processes } = await stopCurrentEngine(events);
  const leftRunning = processes.filter((p) => p.action === "left-running").length;
  const free = await waitPortFree(6000);
  if (!free) events.push({ at: Date.now(), what: `Port ${PORT} was still in use after the engine stopped.` });
  startDevServer();
  const up = await waitForServer();
  const ok = up.status === "ready";
  const reason = ok ? "restarted" : up.status === "foreign" ? "port-foreign" : "engine-down";
  events.push({ at: Date.now(), what: ok ? "The new engine answered its health check." : up.status === "foreign" ? `Another program answered on port ${PORT}; it is not ${BUILD.productName}'s engine and was not shown.` : "The new engine did not answer its health check in time." });
  appendEngineLog(`- Restart ${ok ? "succeeded" : `failed (${reason})`}.\n`);
  if (ok) void migrateLegacyCreds(); // P-VAULT-V2.1 (ADR-0474): an engine that was down at boot migrates now
  const meta = recordIncident({
    ...incidentIdentity(),
    kind: "engine-unreachable",
    outcome: ok ? "recovered" : "not-recovered",
    summary: (ok
      ? `The window lost contact with ${BUILD.productName}'s engine, so the engine was stopped and started again. The new engine is answering.`
      : `The window lost contact with ${BUILD.productName}'s engine. It was stopped and started again, but the new engine is not answering (${reason}).`)
      + (leftRunning ? ` ${leftRunning} process(es) that may have been started by the old engine were left running, because they could not be proven to be ${BUILD.productName}'s; they are listed in this report.` : ""),
    events,
    processes,
    logs: [{ name: "engine.log (tail)", text: logTail(engineLogPath()) }],
  }, incidentDir(app.getPath("userData")));
  if (meta) appendEngineLog(`- Incident ${meta.id} recorded.\n`);
  return { ok, reason, ...(meta ? { incidentId: meta.id } : {}) };
}

/** Concurrent callers share one restart (and its result) instead of racing two kills. */
function restartEngine(trigger: string): Promise<EngineRestartResult> {
  engineRestartInFlight ??= restartEngineNow(trigger).finally(() => { engineRestartInFlight = null; });
  return engineRestartInFlight;
}

// Relaunching LUCID while it still runs must give the user a working window, never a silent no-op.
let bootComplete = false; // the whenReady path has created the first window (or decided not to)
let reopeningWindow = false;
async function reopenMainWindow(): Promise<void> {
  if (!bootComplete || reopeningWindow) return; // still booting: the boot path creates the window
  reopeningWindow = true;
  try {
    if (!(await engineAnswersHealth())) await restartEngine("triggered by relaunching the app while its window was gone");
    if (!win || win.isDestroyed()) createWindow();
  } finally { reopeningWindow = false; }
}

// ADR-0246 (P-GPUFIX.1): zombie-SID GPU-sandbox self-heal (electron/electron#51761). On machines
// where an unresolvable AppContainer SID in the install dir's DACL kills every sandboxed GPU child
// with 0xC0000022, the app used to die (FATAL after 9 retries) before the window showed. The
// watchdog (pure core: gpu_watchdog.ts) relaunches with --disable-gpu-sandbox on the 2nd
// pre-render fatal GPU death and persists a flag file in userData (which survives the NSIS
// reinstall that re-inherits the zombie SID). ONLY the GPU sandbox is dropped; the renderer
// sandbox is untouched. The switch must be appended at module load, before Chromium spawns the
// GPU process at the first window.
const gpuFlagPath = (): string => join(app.getPath("userData"), GPU_SANDBOX_FLAG_FILE);
let gpuSandboxOff = app.commandLine.hasSwitch(GPU_SANDBOX_SWITCH); // the relaunch carries it in argv
try {
  if (!gpuSandboxOff && existsSync(gpuFlagPath())) { app.commandLine.appendSwitch(GPU_SANDBOX_SWITCH); gpuSandboxOff = true; }
} catch { /* unreadable flag: sandbox stays on; the watchdog below re-heals if it bricks */ }
let gpuDeaths = 0;
let firstWindowRendered = false; // set in createWindow's ready-to-show
let gpuRelaunching = false;
app.on("child-process-gone", (_e, details) => {
  const r = decideGpuAction(details, { deathsBefore: gpuDeaths, windowRendered: firstWindowRendered, sandboxOff: gpuSandboxOff });
  gpuDeaths = r.deaths;
  if (r.action === "ignore") return;
  appendEngineLog(gpuDeathLogLine(details, r.deaths, r.action, new Date().toISOString()));
  if (r.action !== "relaunch" || gpuRelaunching) return;
  gpuRelaunching = true;
  try { writeFileSync(gpuFlagPath(), `GPU sandbox disabled ${new Date().toISOString()} after ${r.deaths} GPU child deaths (zombie-SID mitigation, electron/electron#51761). Delete this file to re-enable the GPU sandbox.\n`); }
  catch { /* the relaunch argv still carries the switch for this recovery */ }
  // P-RECOVER.1: a deliberate relaunch, not a crash. app.exit skips will-quit, so the run is ended here: the
  // engine tree is stopped first, and the run is marked clean only if that is verified.
  void endRun().then(() => {
    app.relaunch({ args: relaunchArgs(process.argv.slice(1)) });
    app.exit(0);
  });
});

function startDevServer(): void {
  // findBun() prefers the bundled runtime in packaged builds, falling back to the
  // user's bun. runtimeEnv carries LUCID_OMP_BIN / SCANNER_PYTHON / PATH down to
  // the dev server and its omp + scanner children.
  // P-LOCAL.2 (ADR-0135): the omp acp runs in this dev child, but the OS-encrypted vault (safeStorage) is
  // main-only. So MAIN materializes the Local Providers here — writes omp's ~/.omp/agent/models.yml and
  // resolves each provider's secret from the vault — and injects the keys into the dev child's env (models.yml
  // holds only the env-var NAME; omp resolves it from this env). Best-effort: never blocks the server start.
  // P-VAULT-V2.1 (ADR-0474): the engine resolves the same providers from its own vault too (vault_env.ts),
  // so a provider whose key already migrated out of safeStorage is routed by the engine's models.yml rewrite.
  const lpEnv = prepareLocalProviders();
  // P-FIGMA.1 / ADR-0216 / P-FLEET.L2 / ADR-0221 / P-MEET.1: the credentials STILL in safeStorage, injected
  // under the env names cred_env.ts defines (LUCID_FIGMA_TOKEN, LUCID_GIT_PAT[_<HOST>], LUCID_EMBEDDINGS_KEY,
  // LUCID_MEETING_HUB_TOKEN). P-VAULT-V2.1 (ADR-0474): once an entry migrates into the engine vault its
  // safeStorage copy is gone and the engine resolves the same name itself; this keeps the first boot after
  // the upgrade (and any entry not yet migrated) working exactly as before. Best-effort, never blocks start.
  const credEnv = prepareCredEnv();
  // CREATOR-0 (ADR-0279): the engine child learns its own identity and its own data roots. The standard
  // build gets ONLY the descriptive vars (no path relocation), so its on-disk layout is untouched; the
  // Creator build additionally isolates GUI settings, Personal Knowledge, the creator data root, and the
  // auxiliary ports (relay + managed whisper both bind, so two flavors cannot share them).
  const flavorEnv: Record<string, string> = {
    LUCID_BUILD_FLAVOR: BUILD.flavor,
    // P-CAPS.1 (ADR-0829): main's resolved list, written over anything inherited ("" = none).
    ...engineBuildCapabilitiesEnv(BUILD_CAPS),
    LUCID_APP_ID: BUILD.appId,
    LUCID_PRODUCT_NAME: BUILD.productName,
    LUCID_DISPLAY_NAME: BUILD.displayName,
    LUCID_AUTH_PROTOCOL: BUILD.authProtocol,
    LUCID_DATA_ROOT: app.getPath("userData"),
    LUCID_CRED_VAULT_DIR: CRED_DIR(),
    ...(BUILD.creatorBuild ? {
      LUCID_GUI_SETTINGS_FILE: process.env.LUCID_GUI_SETTINGS_FILE || join(app.getPath("userData"), "lucid-gui.json"),
      LUCID_PERSONAL_DIR: PERSONAL_DIR(),
      LUCID_CREATOR_DIR: process.env.LUCID_CREATOR_DIR || join(app.getPath("userData"), "creator"),
      LUCID_RELAY_PORT: process.env.LUCID_RELAY_PORT || String(BUILD.defaultRelayPort),
      LUCID_WHISPER_PORT: process.env.LUCID_WHISPER_PORT || String(BUILD.defaultWhisperPort),
    } : {}),
  };
  // P-WINBOOT.2 (ADR-0260): packaged builds spawn the COMPILED engine (bin/lucid-engine) - it embeds
  // dev.ts so Bun never module-loads a .ts from a protected install dir (the P-WINBOOT.1 EPERM brick).
  // Dev runs, and any package cut before compile-engine existed, fall back to `bun run desktop/dev.ts`.
  const engineSpec = resolveEngineSpawn({ packaged: app.isPackaged, repoRoot: REPO, bun: findBun(), exists: existsSync, platform: process.platform });
  engineDesc = engineSpec.compiled ? "compiled bin/lucid-engine" : "bun run desktop/dev.ts"; // ADR-0305: the incident block's "expected engine"
  console.log(`[main] engine: ${engineDesc}`);
  dev = spawn(engineSpec.cmd, engineSpec.args, {
    cwd: REPO,
    // LUCID_RESOURCES lets the dev child resolve the bundled whisper.cpp binary under <resources>/whisper
    // (P-STT.2c); process.resourcesPath is an Electron property, not an env var, so it must be threaded here.
    // P-BROWSER.1 (wave 2): LUCID_MAIN_TOKEN is the per-launch capability token, minted HERE (below)
    // and adopted by dev.ts as THE token - the only channel that lets this parent process authenticate
    // its agent-browser poll loop against the child's /api/browser routes.
    env: { ...process.env, ...runtimeEnv, ...lpEnv, ...credEnv, ...flavorEnv, LUCID_RESOURCES: app.isPackaged ? process.resourcesPath : "", PORT: String(PORT), LUCID_IDENTITY_PORT: String(IDENTITY_PORT) /* ADR-0458: the resume file follows identity, not a rolled bind */, LUCID_PORT_ROLL_HOLDER: portRoll?.holder ?? "", LUCID_MAIN_TOKEN: MAIN_TOKEN, LUCID_VAULT_MAIN_TOKEN: VAULT_MAIN_TOKEN /* P-VAULT-V2.1: main-only vault routes */, LUCID_ENGINE_NONCE: ENGINE_NONCE, LUCID_MAIN_PID: String(process.pid), LUCID_HOST_EXE: basename(process.execPath) /* P-LEGIBLE.1: the manifest's relatedProcess */, LUCID_ELECTRON_EXE: process.execPath /* P-PLUGINS.2 (ADR-0462): server plugins run under this binary with ELECTRON_RUN_AS_NODE */ },
    // NOT "inherit": in a packaged GUI app the Electron main has no console, so inheriting
    // makes the console-subsystem Bun allocate its OWN console window (the black pop-up).
    // Pipe instead + windowsHide so no window ever appears; forward output for dev runs.
    stdio: ["ignore", "pipe", "pipe"],
    windowsHide: true,
  });
  const tee = openEngineLog();
  engineExit = null;
  engineTail = "";
  // P-WINBOOT.1 (ADR-0259): keep a bounded tail of engine output + watch for an early exit, so a boot
  // failure (e.g. Bun's EPERM loading dev.ts from a Program Files install) is diagnosed the instant it
  // dies rather than after the full 30s health timeout.
  const child = dev;
  dev.stdout?.on("data", (d) => { process.stdout.write(d); tee(d); engineTail = (engineTail + d.toString()).slice(-4000); });
  dev.stderr?.on("data", (d) => { process.stderr.write(d); tee(d); engineTail = (engineTail + d.toString()).slice(-4000); });
  // P-RECOVER.1: after an engine restart the OLD child's late exit must not mark the NEW engine as dead.
  dev.on("exit", (code) => { if (dev === child) engineExit = { code: code ?? null }; });
  recordEngineInLedger(child, engineSpec.cmd); // P-RECOVER.1 (ADR-0385): the next launch's ownership proof
  // ADR-0246: a spawn failure (missing/blocked bun exe) used to vanish - no "error" listener, so
  // engine.log showed only the banner and the app just waited out the 30s health timeout. Tee it (and
  // feed the ADR-0259 tail + exit flag, so waitForServer bails at once and the dialog names the cause).
  dev.on("error", (err) => {
    const line = `[engine] dev-server spawn failed: ${(err as Error)?.message ?? String(err)}\n`;
    process.stderr.write(line);
    tee(line);
    engineTail = (engineTail + line).slice(-4000);
    engineExit = { code: null };
  });
}
// Resolves "ready" once the dev server answers /api/health WITH this launch's nonce, "down" if it never
// does within the window, "foreign" the instant something else answers.
// 30s headroom: the server's own init (DuckDB open + omp acp spawn) can outlast a slow first launch;
// the splash already covered the longer omp/scanner provisioning before we got here.
// P-PORTGUARD.1 (ADR-0305): "someone answered health" is not "my engine is up" - the field incident was a
// stranger's server squatting the port and getting rendered. A foreign verdict returns IMMEDIATELY: the
// squatter holds the bind, so our engine can never become the answerer within this launch; polling on
// would only delay the diagnosis by the full timeout.
type ServerWait = { status: "ready" } | { status: "foreign"; verdict: HealthVerdict } | { status: "down" };
async function waitForServer(timeoutMs = 30000): Promise<ServerWait> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const res = await fetch(`http://127.0.0.1:${PORT}/api/health`);
      const text = await res.text();
      let body: unknown = text;
      try { body = JSON.parse(text); } catch { /* healthVerdict fails closed on the raw text */ }
      const verdict = healthVerdict(ENGINE_NONCE, res.ok, body);
      if (verdict === "ours") return { status: "ready" };
      if (verdict !== "not-ready") return { status: "foreign", verdict };
    } catch { /* retry: nothing listening yet */ }
    // P-WINBOOT.1 (ADR-0259): a dead engine will never answer - stop waiting the moment it exits.
    if (engineExit) return { status: "down" };
    await sleep(180);
  }
  return { status: "down" };
}

// P-PORTGUARD.1 (ADR-0305): best-effort attribution of the process squatting the port - the incident
// block must name the process (name, pid, start time, command), not just a verdict. A failed probe
// degrades to null and formatPortIncident says attribution failed explicitly.
async function probePortOwner(): Promise<SquatterInfo | null> {
  const spec = ownerProbeSpec(process.platform, PORT);
  if (!spec) return null;
  try {
    const stdout = await new Promise<string>((res, rej) => {
      execFile(spec.cmd, spec.args, { timeout: 3000 }, (err, out) => (err ? rej(err) : res(out)));
    });
    return parseOwnerProbe(process.platform, stdout);
  } catch { return null; }
}

// P-PORTGUARD.3 (ADR-0382): is anything accepting connections on the engine port right now? A TCP
// connect, not an HTTP fetch: it answers in milliseconds, and a non-HTTP listener still counts as busy.
function portAccepting(): Promise<boolean> {
  const { promise, resolve } = Promise.withResolvers<boolean>();
  const sock = connect({ host: "127.0.0.1", port: PORT });
  const done = (v: boolean): void => { resolve(v); sock.destroy(); };
  sock.once("connect", () => done(true));
  sock.once("error", () => done(false));
  sock.setTimeout(500, () => done(false));
  return promise;
}

/** Reap OUR OWN orphaned engine before spawning a new one, after the user agrees (P-PORTGUARD.3).
 *  Upgraders from a build without ADR-0381's parent watch arrive with the previous session's engine (and
 *  its omp child) still holding the port; the parent watch cannot help them because the orphan predates
 *  it. Only a listener the owner probe attributes to a LUCID engine is offered for reaping (see
 *  orphan_engine.classifyPortHolder); anything else is left to the ADR-0305 / ADR-0381 dialogs. Returns
 *  false when the user chose Quit. */
async function reapOrphanedEngine(): Promise<boolean> {
  if (!(await portAccepting())) return true;
  const observed = await probePortOwner();
  const holder = classifyPortHolder(observed, process.pid, pidAlive);
  if (holder.kind !== "ours" || !observed) return true;
  const d = orphanDialog({ port: PORT, productName: BUILD.productName, observed, evidence: holder.evidence });
  appendEngineLog(`\n--- ${new Date().toISOString()} orphaned engine on port ${PORT} (P-PORTGUARD.3) ---\n${d.detail}\n`);
  const { response } = await dialog.showMessageBox({ type: "warning", title: d.title, message: d.message, detail: d.detail, buttons: [...d.buttons], defaultId: d.defaultId, cancelId: d.cancelId });
  if (response !== 0) { appendEngineLog(`- User chose Quit; the orphan (pid ${holder.pid}) was left running.\n`); return false; }
  const spec = reapSpec(process.platform, holder.pid);
  try {
    if (spec) { const done = Promise.withResolvers<void>(); execFile(spec.cmd, spec.args, { timeout: 5000 }, () => done.resolve()); await done.promise; }
    else process.kill(holder.pid, "SIGTERM");
  } catch (e) { appendEngineLog(`- Reap failed: ${e instanceof Error ? e.message : String(e)}\n`); }
  // Wait for the socket to close; a POSIX orphan that ignored SIGTERM gets SIGKILL after 3s.
  const deadline = Date.now() + 6000;
  let escalated = false;
  while (Date.now() < deadline && (await portAccepting())) {
    if (!spec && !escalated && Date.now() > deadline - 3000) { escalated = true; try { process.kill(holder.pid, "SIGKILL"); } catch { /* already gone */ } }
    const tick = Promise.withResolvers<void>(); setTimeout(tick.resolve, 200); await tick.promise;
  }
  const freed = !(await portAccepting());
  appendEngineLog(`- User chose Stop; pid ${holder.pid} ${freed ? "ended and the port is free" : "did not release the port in time (the bind will report it)"}.\n`);
  return true;
}

/** Is `pid` running? EPERM means it exists but belongs to someone else, which still counts. */
function pidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch (e) { return (e as NodeJS.ErrnoException).code === "EPERM"; }
}

/** A loopback port the OS says is free right now (bind 0, read it, release it). null if none. */
function pickFreeLoopbackPort(): Promise<number | null> {
  const { promise, resolve } = Promise.withResolvers<number | null>();
  const srv = createServer();
  srv.once("error", () => resolve(null));
  srv.listen(0, "127.0.0.1", () => {
    const addr = srv.address();
    const port = addr && typeof addr === "object" ? addr.port : null;
    srv.close(() => resolve(port));
  });
  return promise;
}

/** This launch's roll. The engine gets the holder (LUCID_PORT_ROLL_HOLDER) and /api/build-info reports it,
 *  so the window says where it runs and why: a native box shown during renderer startup was dismissed
 *  before anyone could read it. */
let portRoll: { from: number; to: number; holder: string } | null = null;
/** P-PORTGUARD.4 (ADR-0458): the default port is busy at launch (another program, or another LIVE LUCID),
 *  so the engine binds a free loopback port instead. Only the BIND moves: userData, the vault key, the
 *  single-instance lock and the deep-link claim stay on IDENTITY_PORT, which is what ADR-0305 refused
 *  to move silently. It is never silent either: engine.log names the holder and the window says where
 *  this instance runs. An explicit LUCID_PORT is the user's own choice and is never rolled (the ADR-0305
 *  dialog still reports it). Returns what happened, or null when nothing moved. */
async function rollOffBusyPort(): Promise<{ from: number; to: number; holder: string } | null> {
  if (PORT_EXPLICIT || !(await portAccepting())) return null;
  const observed = await probePortOwner();
  const kind = classifyPortHolder(observed, process.pid, pidAlive).kind;
  const who = observed ? `${observed.name ?? "unknown program"} (pid ${observed.pid ?? "unknown"})` : "a program that could not be identified";
  const holder = kind === "live" ? `another running LUCID engine, ${who}` : who;
  const to = await pickFreeLoopbackPort();
  const from = PORT;
  appendEngineLog(`\n--- ${new Date().toISOString()} default port busy (P-PORTGUARD.4) ---\n- Port ${from} is held by ${holder}.\n${formatSquatter(observed).join("\n")}\n`);
  if (to === null) { appendEngineLog("- No free loopback port could be reserved; the engine tries the default and reports the bind.\n"); return null; }
  PORT = to;
  if (runLedger) saveRunLedger({ ...runLedger, port: to }); // the next launch's recovery looks where this engine really is
  appendEngineLog(`- The engine binds port ${to} instead. Settings, vault and sessions stay on this install's own identity.\n`);
  return { from, to, holder };
}

// P-RECOVER.4 (ADR-0481): reload bookkeeping for the main window's renderer watchdog (pure core:
// renderer_watchdog.ts). Reset whenever a window is created, so a reopened window starts with a full cap.
let rendererWatch = freshRendererWatch();

function createWindow(): void {
  rendererWatch = freshRendererWatch();
  // Runtime window icon (taskbar/dev). Packaged Win/mac use the exe/app icon
  // baked in by electron-builder; this covers the dev run and Linux. Creator has its own icon (ADR-0618).
  const iconPath = join(app.getAppPath(), "build", BUILD.creatorBuild ? "icon-creator.png" : "icon.png");
  win = new BrowserWindow({
    width: 1320, height: 860, minWidth: 940, minHeight: 600,
    frame: false, backgroundColor: "#0a0b0f", show: false, title: BUILD.displayName,
    ...(existsSync(iconPath) ? { icon: iconPath } : {}),
    // `plugins` enables Chromium's BUILT-IN PDF viewer, and nothing else: NPAPI and PPAPI are long gone
    // from Chromium, so the internal PDF reader is the only "plugin" this flag can still turn on. It
    // defaults to FALSE, which is why a .pdf opened in the Preview panel rendered as a blank white frame
    // even though the bytes were served correctly with the right MIME (P-PREVIEW.17). The previewed
    // document stays inside the same opaque-origin, egress-blocked sandbox as every other preview kind.
    webPreferences: { preload: preloadPath(), contextIsolation: true, nodeIntegration: false, plugins: true },
  });
  win.once("ready-to-show", () => { firstWindowRendered = true; win!.show(); }); // ADR-0246: past here a GPU death is not the boot brick
  // P-RECOVER.4 (ADR-0481): a dead renderer used to leave the frameless window painting only its background
  // with no way back (no menu accelerator, the close button lived in the renderer, a second launch only
  // focuses an existing window). Log the reason + exit code (the only evidence of WHY it died) and load the
  // app again after a backoff, capped per minute so a renderer that dies at boot cannot loop. The engine and
  // its agent sessions are untouched: only the window's document is recreated.
  const thisWin = win;
  thisWin.webContents.on("render-process-gone", (_e, details) => {
    if (thisWin.isDestroyed()) return; // the window is closing: its renderer exiting is expected
    const r = decideRendererAction(details, rendererWatch, Date.now());
    rendererWatch = r.state;
    appendEngineLog(rendererGoneLogLine(details, r, new Date().toISOString()));
    if (r.action === "reload") scheduleReload(r.delayMs);
  });
  // P-RECOVER.4 (ADR-0481) upgrade review RELOAD-RETRY / RELOAD-ORIGIN: the reload uses the same
  // 127.0.0.1 app URL as the first load, and a failed load retries under the same per-minute cap.
  function scheduleReload(delayMs: number): void {
    setTimeout(() => {
      if (thisWin.isDestroyed()) return;
      // PORT is read at reload time: it is where the engine binds NOW (a launch-time roll, ADR-0458, is in it).
      thisWin.loadURL(engineAppUrl(PORT)).catch((err: unknown) => {
        if (thisWin.isDestroyed()) return;
        const retry = decideReloadRetry(rendererWatch, Date.now());
        rendererWatch = retry.state;
        appendEngineLog(reloadFailedLogLine(err instanceof Error ? err.message : String(err), retry, new Date().toISOString()));
        if (retry.action === "reload") scheduleReload(retry.delayMs);
      });
    }, delayMs);
  }
  thisWin.webContents.on("unresponsive", () => appendEngineLog(rendererResponsivenessLogLine("unresponsive", new Date().toISOString())));
  thisWin.webContents.on("responsive", () => appendEngineLog(rendererResponsivenessLogLine("responsive", new Date().toISOString())));
  // Spell-check suggestions: Electron's spellchecker underlines misspellings but the app must build the
  // correction menu itself. Only intercept when there's a misspelled word (so we don't fight Monaco's own
  // context menu elsewhere); offer the dictionary suggestions + "Add to dictionary".
  win.webContents.on("context-menu", (_e, params) => {
    if (!params.misspelledWord) return;
    const suggestions = params.dictionarySuggestions.slice(0, 6);
    const template: Electron.MenuItemConstructorOptions[] = suggestions.length
      ? suggestions.map((s) => ({ label: s, click: () => win?.webContents.replaceMisspelling(s) }))
      : [{ label: "No suggestions", enabled: false }];
    template.push(
      { type: "separator" },
      { label: "Add to dictionary", click: () => win?.webContents.session.addWordToSpellCheckerDictionary(params.misspelledWord) },
    );
    Menu.buildFromTemplate(template).popup({ window: win ?? undefined });
  });
  // ADR-0474 security review VAULT-TRANSPORT-LOCALHOST: every main-to-engine fetch and the window load use
  // 127.0.0.1, the engine's bind address. `localhost` can resolve to [::1] first, a socket any local
  // process may own, which would then receive the UI token and render as our window.
  installAppNavigation(win.webContents, `${engineAppUrl(PORT)}/`, (url) => shell.openExternal(url));
  // P-KGMARKET.4: once the renderer is up, flush any lucid://auth URL that arrived during a cold launch.
  win.webContents.on("did-finish-load", () => {
    if (pendingAuthUrl) { win?.webContents.send("lucid:authCallback", pendingAuthUrl); pendingAuthUrl = null; }
    void kgAutoUnlock(); // P-KGBIO.1 (ADR-0454): once per run, Windows Hello / Touch ID unlock at launch
  });
  win.loadURL(engineAppUrl(PORT));
  // P-RECOVER.1 (ADR-0385): a Windows log off or shutdown arrives as session-end; it is a deliberate
  // exit, so it must not surface as an unclean-shutdown incident on the next launch.
  win.on("session-end", () => markRunClean());
  win.on("closed", () => {
    win = null;
    // P-RECOVER.1 (ADR-0385): closing the MAIN window ends the app on win32/linux, even with the agent
    // browser window open. Otherwise that window kept a process with no main window alive, it held the
    // single-instance lock, and every relaunch just focused nothing until the user killed LUCID by hand.
    if (process.platform === "darwin") return;
    if (agentWin && !agentWin.isDestroyed()) { agentCloseByCommand = true; agentWin.destroy(); }
    app.quit();
  });
}

ipcMain.handle("lucid:pickFolder", async (e, opts: unknown) => {
  const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
  // Native OS folder dialog: browse anywhere on the machine and CREATE a new folder from within the dialog.
  // `createDirectory` enables the New Folder button on macOS (Windows always offers it); the whole tree is
  // reachable (no home confinement).
  // P-KG-INGEST.5 (ADR-0252): title/defaultPath/buttonLabel come from the renderer so EVERY folder picker
  // (workspace, chat-history import, pack export) is this real Explorer dialog, not the in-app browser.
  const o = (opts ?? {}) as { title?: unknown; defaultPath?: unknown; buttonLabel?: unknown };
  const r = await dialog.showOpenDialog(w!, {
    properties: ["openDirectory", "createDirectory"],
    title: typeof o.title === "string" ? o.title : "Choose or create a workspace folder",
    ...(typeof o.defaultPath === "string" && o.defaultPath ? { defaultPath: o.defaultPath } : {}),
    ...(typeof o.buttonLabel === "string" && o.buttonLabel ? { buttonLabel: o.buttonLabel } : {}),
  });
  return r.canceled || !r.filePaths[0] ? null : r.filePaths[0];
});

// P-NETWL.1 (ADR-0106): native FILE picker for uploading an auth config / token / PEM / API-key file. Like
// pickFolder, it uses the real OS dialog (reach anywhere), and returns the chosen path or null on cancel.
// Optional filters/title come from the renderer; unknown shapes fall back to "all files".
ipcMain.handle("lucid:pickFile", async (e, opts: unknown) => {
  const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
  const o = (opts ?? {}) as { title?: unknown; filters?: unknown };
  const filters = Array.isArray(o.filters) ? (o.filters as { name: string; extensions: string[] }[]) : undefined;
  const r = await dialog.showOpenDialog(w!, {
    properties: ["openFile"],
    title: typeof o.title === "string" ? o.title : "Choose a file",
    ...(filters ? { filters } : {}),
  });
  return r.canceled || !r.filePaths[0] ? null : r.filePaths[0];
});

// P-VAULT-UI.1 (ADR-0475): native SAVE dialog for a text file the renderer already holds (the encrypted
// `.lucidvault` backup: ciphertext, never a plaintext secret). The user picks the path; main writes the text
// there owner-only (0600 where the OS honors it). Returns the path, null on cancel, or { error }.
ipcMain.handle("lucid:saveTextFile", async (e, opts: unknown) => {
  const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
  const o = (opts ?? {}) as { title?: unknown; defaultName?: unknown; filters?: unknown; text?: unknown };
  if (typeof o.text !== "string") return { error: "nothing to save" };
  const filters = Array.isArray(o.filters) ? (o.filters as { name: string; extensions: string[] }[]) : undefined;
  const r = await dialog.showSaveDialog(w!, {
    title: typeof o.title === "string" ? o.title : "Save file",
    ...(typeof o.defaultName === "string" && o.defaultName ? { defaultPath: basename(o.defaultName) } : {}),
    ...(filters ? { filters } : {}),
  });
  if (r.canceled || !r.filePath) return null;
  try { writeFileSync(r.filePath, o.text, { encoding: "utf8", mode: 0o600 }); return r.filePath; } catch (err) { return { error: (err instanceof Error ? err.message : String(err)).slice(0, 200) }; }
});

// P-ASKLUCID.9 (ADR-0600): "Save image as..." for an image Ask Lucid edited. The renderer names a source; main
// copies it ONLY when it is a PNG, JPEG or WebP really inside ~/.omp/ask-lucid/images (links resolved: the agent
// can write under ~/.omp), to a path the user picks in the OS dialog. Returns the path, null on cancel, or { error }.
ipcMain.handle("lucid:saveEditedImageAs", async (e, source: unknown) => {
  const src = saveAsSource(askLucidImagesDir(homedir()), source, {
    realpath: (p) => realpathSync.native(p),
    isFile: (p) => statSync(p).isFile(),
  });
  if (!src.ok) return { error: src.error };
  const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
  const ext = src.name.split(".").pop()?.toLowerCase() ?? "png";
  const r = await dialog.showSaveDialog(w!, {
    title: "Save image as",
    defaultPath: join(app.getPath("pictures"), src.name),
    filters: [{ name: ext === "png" ? "PNG image" : ext === "webp" ? "WebP image" : "JPEG image", extensions: [ext] }],
  });
  if (r.canceled || !r.filePath) return null;
  if (resolve(r.filePath) === src.path) return r.filePath; // saving over itself: already there
  try { copyFileSync(src.path, r.filePath); return r.filePath; } catch (err) { return { error: (err instanceof Error ? err.message : String(err)).slice(0, 200) }; }
});

// P-NETWL.1 (ADR-0106): the legacy safeStorage credential vault (cred_vault.ts), main-only because Electron's
// safeStorage is. P-VAULT-V2.1 (ADR-0474): it is now only READ (env injection for entries not yet migrated)
// and drained into the engine vault (migrateLegacyCreds); every new credential goes to the engine. The
// renderer can STORE, LIST, ROTATE and DELETE; it can never READ a plaintext back.
// CREATOR-0 (ADR-0279): the Creator flavor gets its OWN vault root inside its userData. Two reasons:
// a standard-build provider key must not silently become creative-media egress credit, and on Windows
// the safeStorage key lives per profile directory, so a shared vault path across two app identities
// would fail closed on every read anyway (the ADR-0278 lesson).
const CRED_DIR = () => process.env.LUCID_CRED_VAULT_DIR
  || (BUILD.creatorBuild ? join(app.getPath("userData"), "lucid-cred-vault") : join(homedir(), ".omp", "lucid-cred-vault"));
const ELECTRON_SAFE_STORAGE: SafeStorageLike = {
  isEncryptionAvailable: () => safeStorage.isEncryptionAvailable(),
  encryptString: (s) => safeStorage.encryptString(s),
  decryptString: (b) => safeStorage.decryptString(b),
};
const VAULT_IO: VaultIo = {
  ensureDir: (dir) => mkdirSync(dir, { recursive: true }),
  writeFile: (p, data) => writeFileSync(p, data, { mode: 0o600 }),
  readFile: (p) => readFileSync(p),
  exists: (p) => existsSync(p),
  remove: (p) => rmSync(p, { force: true }),
  list: (dir) => (existsSync(dir) ? readdirSync(dir) : []),
};
// P-LOCAL.2 (ADR-0135): materialize the Local Providers for the omp child. Reads each declared provider's
// secret from the OS-encrypted vault (main-only), writes omp's models.yml (env-var references, never the
// secret), registers each endpoint in the network whitelist, and returns { ENV_VAR: secret } to inject into
// the dev-server child env so the omp grandchild can resolve them. Fail-soft: any error yields {} and the
// server still starts (authed local providers simply won't be available until fixed).
function prepareLocalProviders(): Record<string, string> {
  try {
    const defs = listLocalProviders();
    if (defs.length === 0) return {};
    const r = materializeLocalProviders({
      defs,
      readSecret: (ref) => { try { return readCredential(ELECTRON_SAFE_STORAGE, VAULT_IO, CRED_DIR(), ref); } catch { return null; } },
    });
    try { registerLocalProviderEgress(defs, Date.now()); } catch { /* egress registration is best-effort */ }
    // Tee the outcome into engine.log too: main's console is invisible in a packaged GUI app, and a
    // silently-skipped provider (vault miss) is exactly the failure that needs a trail to diagnose.
    const skippedNote = r.skipped.length ? `; skipped ${r.skipped.map((s) => `${s.id} (${s.reason})`).join(", ")}` : "";
    const line = r.wrote
      ? `[LOCAL_PROVIDERS] ${r.included.length} provider(s) → ~/.omp/agent/models.yml${skippedNote}`
      : `[LOCAL_PROVIDERS] models.yml not written: ${r.writeReason ?? "unknown"}${skippedNote}`;
    console.error(line);
    appendEngineLog(line + "\n");
    return r.childEnv;
  } catch (err) { console.error("[LOCAL_PROVIDERS] prepare failed:", err); return {}; }
}
// P-FIGMA.1 (ADR-0154), ADR-0216, P-FLEET.L2, ADR-0221, P-MEET.1: the safeStorage credentials the engine
// reads from its env (Figma PAT, git PATs generic and per host, embeddings key, Meeting Hub bearer; the
// engine's meetings_hub.ts takes the bearer out of process.env on load). The ref -> name rules live in
// cred_env.ts, shared with the engine's own resolution (vault_env.ts). A ref that cannot be decrypted is
// skipped. Secrets never reach the renderer or the agent.
function prepareCredEnv(): Record<string, string> {
  try {
    return credEnvPlan({
      refs: () => listCredentials(VAULT_IO, CRED_DIR()).map((m) => m.ref),
      read: (ref) => readCredential(ELECTRON_SAFE_STORAGE, VAULT_IO, CRED_DIR(), ref),
    }, embeddingsConfig());
  } catch { return {}; }
}
// P-VAULT-V2.1 (ADR-0474): the credential store is the ENGINE vault now (FIPS-routed crypto under an
// OS-held master key; safeStorage is not a FIPS 140-validated module). Main reaches it over the engine's
// main-only routes with the UI token plus this per-launch vault token, which only the engine (env, removed
// on load) and this process hold: the renderer and the agent never see it.
const VAULT_MAIN_TOKEN = randomBytes(32).toString("hex");
const legacyCredVault = (): LegacyCredVault => ({ ss: ELECTRON_SAFE_STORAGE, io: VAULT_IO, dir: CRED_DIR() });
const engineVault = () => engineCredClient({ baseUrl: `http://127.0.0.1:${PORT}`, uiToken: MAIN_TOKEN, vaultToken: VAULT_MAIN_TOKEN });
/** Move what is left in safeStorage into the engine vault (cred_engine_client.ts: import, engine verifies,
 *  only then delete). Runs after the engine answers its health check; idempotent; never throws. */
async function migrateLegacyCreds(): Promise<void> {
  const r = await migrateCredVault(legacyCredVault(), engineVault());
  if (!r.migrated.length && !r.kept.length) return;
  const line = `[vault] safeStorage -> engine vault: ${r.migrated.length} moved${r.kept.length ? `, ${r.kept.length} kept (${r.kept.map((k) => `${k.ref}: ${k.reason}`).join("; ").slice(0, 400)})` : ""}`;
  console.error(line);
  appendEngineLog(line + "\n");
}
// P-NETWL.1 / P-KEYS.2 / P-VAULT-V2.1: the bridge cred* calls keep their names and shapes; the store behind
// them is the engine vault. Fail-closed: an engine refusal (no OS backend, FIPS refusal, engine down) is an
// { error }, never a safeStorage or plaintext fallback.
ipcMain.handle("lucid:credStore", (_e, input: StoreInput) => credStoreEngine(engineVault(), legacyCredVault(), input));
// P-KEYS.2 (ADR-0107): rotate a stored secret IN PLACE (same ref), by paste or by file. The old secret stays
// intact on any failure; the secret bytes for the file path are read in main, never crossing to the renderer.
ipcMain.handle("lucid:credRotate", (_e, input: { ref: string; secret: string; expiresAt?: number }) => credRotateEngine(engineVault(), legacyCredVault(), input));
ipcMain.handle("lucid:credRotateFile", async (e, input: { ref: string }) => {
  try {
    const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
    const r = await dialog.showOpenDialog(w!, {
      properties: ["openFile"],
      title: "Choose the new secret file (rotation)",
      filters: [{ name: "Keys & tokens", extensions: ["pem", "key", "crt", "cer", "jwt", "json", "txt", "token"] }, { name: "All files", extensions: ["*"] }],
    });
    if (r.canceled || !r.filePaths[0]) return null;
    const secret = readFileSync(r.filePaths[0], "utf8");
    return await credRotateEngine(engineVault(), legacyCredVault(), { ref: input.ref, secret });
  } catch (err) { return { error: (err as Error)?.message ?? String(err) }; }
});
ipcMain.handle("lucid:credList", () => credListMerged(engineVault(), legacyCredVault()));
ipcMain.handle("lucid:credDelete", (_e, ref: unknown) => credDeleteEverywhere(engineVault(), legacyCredVault(), typeof ref === "string" ? ref : ""));
// "Can a credential be stored right now?": the engine vault is usable (custody ok).
ipcMain.handle("lucid:credEncryptionAvailable", async () => { try { return (await engineVault().status()).available; } catch { return false; } });

// P-KGBIO.1 (ADR-0454): unlock the personal knowledge graph with Windows Hello (face, fingerprint, PIN) or
// Touch ID (a Secure Enclave key, via bin/lucid-sep), each a protector in the store's Protector Spec v1 file. The VMK is unwrapped
// HERE in main (password at enrollment, the OS check at unlock); it reaches the engine over loopback
// (/api/personal/unlock-key) and never the renderer. The standard build's personal dir is the engine's
// default; the Creator flavor relocates it via the engine env only, so main resolves the same dir itself.
const PERSONAL_DIR = (): string => BUILD.creatorBuild ? (process.env.LUCID_PERSONAL_DIR || join(app.getPath("userData"), "personal")) : personalBaseDir();
const kgDevice = new KgDeviceUnlock({
  provider: process.platform === "win32" ? windowsHelloProvider()
    : process.platform === "darwin" ? macSecureEnclaveProvider(helperSepRunner(() => join(REPO, "bin", "lucid-sep")))
    : null,
  protectorsPath: () => personalProtectorsPath(PERSONAL_DIR()),
});
type KgDeviceReply = { ok: true } | { ok: false; code: string; error: string };
const kgDeviceFail = (e: unknown): KgDeviceReply => e instanceof DeviceUnlockError
  ? { ok: false, code: e.code, error: e.message }
  : { ok: false, code: "failed", error: String((e as Error)?.message ?? e) };
/** The `data` object of an engine `{ ok, data }` reply, or null for anything else. */
async function engineData(res: Response | null): Promise<Record<string, unknown> | null> {
  const body: unknown = await res?.json().catch(() => null);
  if (!body || typeof body !== "object" || !("data" in body)) return null;
  const { data } = body;
  return data && typeof data === "object" ? { ...data } : null;
}
/** Hand a released DEK to the engine, then zero main's copy. */
async function engineUnlockWithKey(dek: Buffer): Promise<KgDeviceReply> {
  try {
    const d = await engineData(await fetch(`http://127.0.0.1:${PORT}/api/personal/unlock-key`, {
      method: "POST", headers: { "x-lucid-token": MAIN_TOKEN, "content-type": "application/json" },
      body: JSON.stringify({ dek: dek.toString("base64") }),
    }));
    return d?.ok === true ? { ok: true } : { ok: false, code: "failed", error: typeof d?.error === "string" ? d.error : "The engine did not accept the key." };
  } catch { return { ok: false, code: "failed", error: "The LUCID engine is not reachable." }; }
  finally { dek.fill(0); }
}
async function kgDeviceUnlockEngine(): Promise<KgDeviceReply> {
  try { return await engineUnlockWithKey(await kgDevice.unlock()); } catch (e) { return kgDeviceFail(e); }
}
// Same gate as the UI token: only the app window's own engine document may drive the device unlock (the agent
// browser window shares the preload, and a page it visits must not be able to pop a Hello prompt).
const fromAppWindow = (e: Electron.IpcMainInvokeEvent): boolean =>
  !!win && !win.isDestroyed() && e.sender === win.webContents && isEngineDocument(e.senderFrame?.url, PORT);
ipcMain.handle("lucid:kgDeviceStatus", (e) => (fromAppWindow(e) ? kgDevice.status().catch(() => null) : null));
ipcMain.handle("lucid:kgDeviceEnroll", async (e, input: { passphrase?: unknown; autoUnlock?: unknown; companion?: unknown }): Promise<KgDeviceReply> => {
  if (!fromAppWindow(e)) return { ok: false, code: "failed", error: "refused" };
  try {
    const dek = await kgDevice.enroll(String(input?.passphrase ?? ""), { autoUnlock: input?.autoUnlock !== false, companion: input?.companion === true });
    return await engineUnlockWithKey(dek); // enrolling from the locked screen also unlocks; already unlocked is a no-op
  } catch (err) { return kgDeviceFail(err); }
});
ipcMain.handle("lucid:kgDeviceUnlock", (e) => (fromAppWindow(e) ? kgDeviceUnlockEngine() : { ok: false, code: "failed", error: "refused" }));
ipcMain.handle("lucid:kgDeviceAuto", (e, on: unknown) => (fromAppWindow(e) ? kgDevice.setAutoUnlock(on === true) : false));
ipcMain.handle("lucid:kgDeviceForget", async (e) => {
  if (!fromAppWindow(e)) return false;
  await kgDevice.forget().catch(() => {});
  return true;
});
/** Once per app run, as the window first loads: an enrolled, auto-unlock device with a locked store gets
 *  ONE OS prompt (with Windows Hello face recognition that is just looking at the camera). The renderer is
 *  told the outcome so it can re-render; a cancel is quiet and the passphrase field stays available. */
let kgAutoUnlockTried = false;
async function kgAutoUnlock(): Promise<void> {
  if (kgAutoUnlockTried) return;
  kgAutoUnlockTried = true;
  // The file answers first: status() starts the OS helper (a PowerShell compile on Windows), which a launch on a
  // machine that never turned device unlock on should not pay for.
  if (!kgDevice.autoUnlockEnrolled()) return;
  const st = await kgDevice.status().catch(() => null);
  if (!st?.enrolled || !st.autoUnlock) return;
  const p = await engineData(await fetch(`http://127.0.0.1:${PORT}/api/personal`, { headers: { "x-lucid-token": MAIN_TOKEN } }).catch(() => null));
  if (p?.enabled !== true || p.configured !== true || p.unlocked !== false) return;
  const r = await kgDeviceUnlockEngine();
  if (win && !win.isDestroyed()) win.webContents.send("lucid:kgDeviceUnlocked", { ...r, label: st.label });
}
// P-NETWL.2 (ADR-0106): upload an auth file (token / PEM / API-key / config) straight into the vault. The
// file is picked + read + encrypted ENTIRELY in main - the secret bytes never cross to the renderer (unlike a
// paste flow). Returns the credential metadata (+ the source filename as a default label) or { error }.
ipcMain.handle("lucid:credStoreFile", async (e, input: { kind: string; label?: string; expiresAt?: number; rotationIntervalDays?: number }) => {
  try {
    const w = BrowserWindow.fromWebContents(e.sender) ?? undefined;
    const r = await dialog.showOpenDialog(w!, {
      properties: ["openFile"],
      title: "Choose an auth file (token / PEM / API key / config)",
      filters: [{ name: "Keys & tokens", extensions: ["pem", "key", "crt", "cer", "jwt", "json", "txt", "token"] }, { name: "All files", extensions: ["*"] }],
    });
    if (r.canceled || !r.filePaths[0]) return null; // user canceled
    const p = r.filePaths[0];
    const secret = readFileSync(p, "utf8");
    const label = input.label && input.label.trim() ? input.label : p.replace(/^.*[\\/]/, ""); // default label = filename
    return await credStoreEngine(engineVault(), legacyCredVault(), { kind: input.kind, secret, label, expiresAt: input.expiresAt, rotationIntervalDays: input.rotationIntervalDays });
  } catch (err) { return { error: (err as Error)?.message ?? String(err) }; }
});

// P-PREVIEW.1 (ADR-0096): capture the preview region of the window into a PNG data URL. Crops the live
// window capture to the iframe's rect (sent by the renderer), so the agent/user gets just the previewed
// page. Metadata-safe (shows only what is already on screen); returns null on any failure, never throws.
//
// The renderer measures that rect in CSS pixels (`getBoundingClientRect`), but `capturePage` crops in DIP,
// and the two only coincide at zoom 1.0. Unscaled, a zoomed window (LUCID's zoom control, 118% here) cropped
// at 1/zoom of the box: the origin sat LEFT of the preview so the snip bled into the chat/composer column,
// and the box was short so the right/bottom of the previewed app was sliced off. captureCropFromCssRect does
// the conversion; the zoom is read HERE because this process owns the authoritative value.
ipcMain.handle("lucid:capturePreview", async (e, rect: unknown) => {
  const w = BrowserWindow.fromWebContents(e.sender);
  if (!w) return null;
  let zoomFactor = 1;
  try { zoomFactor = e.sender.getZoomFactor(); } catch { /* destroyed/detached contents: capture unscaled */ }
  const crop = captureCropFromCssRect(rect, zoomFactor);
  try {
    const img = crop.width > 0 && crop.height > 0 ? await w.webContents.capturePage(crop) : await w.webContents.capturePage();
    return img.isEmpty() ? null : img.toDataURL();
  } catch { return null; }
});

// P-VIZ.GPU1 (ADR-0651): read-only GPU facts for the renderer's quality tier (renderer/gpu_probe.ts classifies
// them with the page's WebGL string). Only the fields the classifier reads leave main: the feature status strings,
// each device's PCI vendor/device id and whether Chromium uses it, and the GL strings when the basic info has them.
// Null on any failure (the WebGL string alone then decides).
ipcMain.handle("lucid:gpuInfo", async () => {
  try {
    const featureStatus: Record<string, string> = {};
    for (const [k, v] of Object.entries(app.getGPUFeatureStatus() as unknown as Record<string, unknown>)) if (typeof v === "string") featureStatus[k] = v;
    const info = (await app.getGPUInfo("basic")) as { gpuDevice?: unknown; auxAttributes?: { glRenderer?: unknown; glVendor?: unknown } } | null;
    const devices: { vendorId: number; deviceId: number; active: boolean }[] = [];
    const gpuDevice = info?.gpuDevice;
    if (Array.isArray(gpuDevice)) {
      for (const d of gpuDevice as ({ vendorId?: unknown; deviceId?: unknown; active?: unknown } | null)[]) {
        if (typeof d?.vendorId === "number" && typeof d.deviceId === "number") devices.push({ vendorId: d.vendorId, deviceId: d.deviceId, active: d.active === true });
      }
    }
    const aux = info?.auxAttributes;
    return {
      featureStatus, devices,
      glRenderer: typeof aux?.glRenderer === "string" ? aux.glRenderer.slice(0, 200) : null,
      glVendor: typeof aux?.glVendor === "string" ? aux.glVendor.slice(0, 200) : null,
    };
  } catch { return null; }
});

// ── P-BROWSER.1 (wave 2): the agent-controlled VISIBLE browser window ────────────────────────────────
// A real Chromium BrowserWindow the AGENT drives through the dev server's command mailbox
// (desktop/browser_control.ts): agent tools enqueue on /api/browser/*, this loop drains
// GET /api/browser/commands every 500ms, executes on the window, and POSTs /api/browser/result.
// Deliberately VISIBLE: the user watches every step, can log in on real pages, and closing the window
// is a hard kill switch. capturePage reads compositor pixels, so DOM-locking/anti-agent pages cannot
// blind the agent (and a prior ADR rejects puppeteering the user's OWN browser - this sanctioned window
// is the alternative). Everything here is fail-quiet: the poll loop must never throw.
// AUTH: this parent cannot read the child's token, so it MINTS the per-launch token itself and hands it
// down via the spawn env (LUCID_MAIN_TOKEN, adopted by dev.ts as TOKEN); every call sends x-lucid-token.
const MAIN_TOKEN = randomBytes(32).toString("hex");
// P-SANDBOX.15 (ADR-0396): the renderer gets MAIN_TOKEN over this synchronous IPC (preload `lucid.token()`),
// no longer from a <meta> tag in the served HTML, which any local process could fetch with no token at all.
// Answered only for the app window's own engine document; anything else (the agent browser window, a page the
// window was somehow navigated to) gets "" and its /api calls are refused (fail-closed).
ipcMain.on("lucid:token", (e) => {
  const ours = !!win && !win.isDestroyed() && e.sender === win.webContents && isEngineDocument(e.senderFrame?.url, PORT);
  e.returnValue = ours ? MAIN_TOKEN : "";
});
// P-PORTGUARD.1 (ADR-0305): per-launch engine identity. Handed to the spawned engine via env; the engine
// echoes it in /api/health, and waitForServer only trusts a health answer carrying THIS value. A squatter
// that won the port bind race cannot know it, so the window never renders a stranger.
const ENGINE_NONCE = randomBytes(16).toString("hex");
let agentWin: BrowserWindow | null = null;
let agentCloseByCommand = false; // distinguishes the agent's own close from the user's X (kill switch)
let agentPollBusy = false;
// Width (px) of the newest snapshot handed to the agent. Click coordinates are expressed in THAT image's
// space, so this is the only number needed to map them back onto the live window. Null until a capture.
let agentLastShotWidth: number | null = null;
// Injected into every page the agent visits: a breathing accent glow on the html element (the user can
// tell at a glance which window the agent is driving) + the .lucid-snap-flash pulse replayed per shot.
const AGENT_FX_CSS = `
@keyframes lucidAgentBreathe {
  0%, 100% { box-shadow: inset 0 0 0 3px rgba(198, 75, 214, .55), inset 0 0 44px rgba(198, 75, 214, .16); }
  50% { box-shadow: inset 0 0 0 3px rgba(70, 200, 220, .70), inset 0 0 72px rgba(70, 200, 220, .28); }
}
@keyframes lucidSnapFlash {
  0% { filter: brightness(1.85) saturate(1.25); }
  100% { filter: none; }
}
html { animation: lucidAgentBreathe 3.2s ease-in-out infinite; }
html.lucid-snap-flash { animation: lucidAgentBreathe 3.2s ease-in-out infinite, lucidSnapFlash .45s ease-out 1; }
`;
async function browserApiPost(path: string, body: unknown): Promise<void> {
  try {
    await fetch(`http://127.0.0.1:${PORT}${path}`, {
      method: "POST",
      headers: { "x-lucid-token": MAIN_TOKEN, "content-type": "application/json" },
      body: JSON.stringify(body),
    });
  } catch { /* fail-quiet: the dev server may be restarting */ }
}
/** The live agent window's contents, or null once destroyed/never opened. */
function agentPage(): Electron.WebContents | null {
  return agentWin && !agentWin.isDestroyed() ? agentWin.webContents : null;
}
async function agentBrowserOpen(id: string, url: string): Promise<void> {
  if (!/^https?:\/\//i.test(url)) { await browserApiPost("/api/browser/result", { id, ok: false, error: "only http(s) URLs can be opened" }); return; }
  try {
    if (!agentWin || agentWin.isDestroyed()) {
      agentCloseByCommand = false;
      agentWin = new BrowserWindow({
        width: 1180, height: 800, show: true, autoHideMenuBar: true, title: "LUCID agent browser",
        webPreferences: { contextIsolation: true, nodeIntegration: false, sandbox: true },
      });
      // target=_blank / window.open stays in THIS window - the agent never fans out into new windows.
      agentWin.webContents.setWindowOpenHandler(({ url: u }) => {
        if (/^https?:\/\//i.test(u)) void agentWin?.loadURL(u).catch(() => {});
        return { action: "deny" };
      });
      agentWin.webContents.on("did-finish-load", () => { void agentPage()?.insertCSS(AGENT_FX_CSS).catch(() => {}); });
      agentWin.webContents.on("page-title-updated", () => {
        const wc = agentPage();
        if (wc) void browserApiPost("/api/browser/status", { active: true, title: wc.getTitle(), url: wc.getURL() });
      });
      agentWin.webContents.on("did-navigate", () => {
        const wc = agentPage();
        if (wc) void browserApiPost("/api/browser/status", { active: true, title: wc.getTitle(), url: wc.getURL() });
      });
      agentWin.on("closed", () => {
        agentWin = null;
        const byUser = !agentCloseByCommand;
        agentCloseByCommand = false;
        // User-X = KILL SWITCH: the server fails every queued/pending command with "browser closed by
        // user" and keeps failing browser calls until a fresh browser_open. Agent closes just go inactive.
        void browserApiPost("/api/browser/status", { active: false, closedByUser: byUser });
      });
    }
    await agentWin.loadURL(url);
    const wc = agentPage();
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc?.getTitle() ?? "", url: wc?.getURL() ?? url });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `could not load ${url}: ${e instanceof Error ? e.message : String(e)}` });
  }
}
async function agentBrowserCapture(id: string): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const img = await wc.capturePage();
    const scaled = img.getSize().width > 1100 ? img.resize({ width: 1100 }) : img;
    // Remember what the AGENT saw: click coordinates arrive in this image's pixel space, and mapping
    // them back needs the width that actually went out (never the raw capture, never the display ratio).
    agentLastShotWidth = scaled.getSize().width || null;
    // Pulse AFTER the pixels are read, so the flash marks the shot without contaminating it.
    void wc.executeJavaScript(
      `(() => { const h = document.documentElement; h.classList.remove("lucid-snap-flash"); void h.offsetWidth; h.classList.add("lucid-snap-flash"); setTimeout(() => h.classList.remove("lucid-snap-flash"), 500); })();`,
      true,
    ).catch(() => {});
    await browserApiPost("/api/browser/result", { id, ok: true, png: scaled.toDataURL(), title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `capture failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
/** Snapshot pixels -> window content coordinates. The agent aims at the downscaled image it was shown;
 *  contentBounds is in DIP, which is also what sendInputEvent expects, so one ratio covers both the
 *  downscale and the display's pixel ratio. No shot yet = treat the coordinates as already-live. */
function agentMapPoint(x: number, y: number): { x: number; y: number } | null {
  if (!agentWin || agentWin.isDestroyed()) return null;
  const b = agentWin.getContentBounds();
  const ratio = agentLastShotWidth && agentLastShotWidth > 0 ? b.width / agentLastShotWidth : 1;
  const clamp = (v: number, hi: number) => Math.max(0, Math.min(Math.max(hi - 1, 0), Math.round(v)));
  return { x: clamp(x * ratio, b.width), y: clamp(y * ratio, b.height) };
}
async function agentBrowserClick(id: string, x: number, y: number, button: "left" | "right"): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const pt = agentMapPoint(x, y);
    if (!pt) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
    // Move first: hover-gated controls (menus, custom dropdowns) need the pointer to arrive before the
    // press, exactly as it would for the user's own mouse.
    wc.sendInputEvent({ type: "mouseMove", x: pt.x, y: pt.y });
    wc.sendInputEvent({ type: "mouseDown", x: pt.x, y: pt.y, button, clickCount: 1 });
    wc.sendInputEvent({ type: "mouseUp", x: pt.x, y: pt.y, button, clickCount: 1 });
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `click failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
/** Press at one point, travel, release at another. The intermediate moves are the point: HTML5
 *  drag-and-drop, range sliders and canvas handles all read the move stream, and a bare down-then-up
 *  is indistinguishable from a click. Ten steps is enough for every such listener to see motion. */
async function agentBrowserDrag(id: string, x: number, y: number, toX: number, toY: number): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const from = agentMapPoint(x, y), to = agentMapPoint(toX, toY);
    if (!from || !to) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
    const STEPS = 10;
    wc.sendInputEvent({ type: "mouseMove", x: from.x, y: from.y });
    wc.sendInputEvent({ type: "mouseDown", x: from.x, y: from.y, button: "left", clickCount: 1 });
    for (let i = 1; i <= STEPS; i++) {
      const px = Math.round(from.x + ((to.x - from.x) * i) / STEPS);
      const py = Math.round(from.y + ((to.y - from.y) * i) / STEPS);
      wc.sendInputEvent({ type: "mouseMove", x: px, y: py });
      await new Promise((r) => setTimeout(r, 16)); // ~one frame between moves, so listeners actually run
    }
    wc.sendInputEvent({ type: "mouseUp", x: to.x, y: to.y, button: "left", clickCount: 1 });
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `drag failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
/** One key combo, modifiers held for the press. Re-parsed here (not trusted from the queue) so main is
 *  the authority on what actually reaches Chromium. */
async function agentBrowserKeys(id: string, keys: string): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  const parsed = parseKeyCombo(keys);
  if ("error" in parsed) { await browserApiPost("/api/browser/result", { id, ok: false, error: parsed.error }); return; }
  try {
    const { keyCode, modifiers } = parsed;
    wc.sendInputEvent({ type: "keyDown", keyCode, modifiers });
    // A char event is what puts a printable key into a field; a named key (Escape, Tab) must NOT get one,
    // or Chromium inserts a stray control character alongside the keydown the page is listening for.
    if ([...keyCode].length === 1 && !modifiers.includes("control") && !modifiers.includes("meta")) {
      wc.sendInputEvent({ type: "char", keyCode, modifiers });
    }
    wc.sendInputEvent({ type: "keyUp", keyCode, modifiers });
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `key press failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
async function agentBrowserType(id: string, text: string, pressEnter: boolean): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const enter = (): void => {
      wc.sendInputEvent({ type: "keyDown", keyCode: "Return" });
      wc.sendInputEvent({ type: "char", keyCode: "Return" });
      wc.sendInputEvent({ type: "keyUp", keyCode: "Return" });
    };
    for (const ch of text) {
      if (ch === "\n" || ch === "\r") { enter(); continue; }
      wc.sendInputEvent({ type: "char", keyCode: ch });
    }
    if (pressEnter) enter();
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `type failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
async function agentBrowserScroll(id: string, dy: number): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const step = Number.isFinite(dy) ? Math.max(-20_000, Math.min(20_000, Math.round(dy))) : 800;
    await wc.executeJavaScript(`window.scrollBy(0, ${step});`, true);
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `scroll failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
// ── P-JEV.4 (ADR-0379): the Jev browser policy's executor half ───────────────────────────────────────
// Both ops run the page scripts of desktop/browser_snapshot.ts in an ISOLATED world: the element cache
// and the freshness guards live in a V8 context the page's own scripts cannot reach or monkey-patch,
// while the DOM itself is shared. MAIN is the authority on what executes - it re-narrows the queued
// action, re-verifies the decision's freshness reference against the live page, and re-reads geometry
// right before input. Anything off -> NOTHING touches the page and the route learns why (stale).
const agentSleep = (ms: number): Promise<void> => {
  const { promise, resolve } = Promise.withResolvers<void>();
  setTimeout(resolve, ms);
  return promise;
};
function policyEval(wc: Electron.WebContents, code: string): Promise<unknown> {
  return wc.executeJavaScriptInIsolatedWorld(BROWSER_POLICY_WORLD, [{ code }]);
}
/** One indexed observation of the page. SNAPSHOT_JS answers null mid-navigation, so it is retried
 *  briefly; the fingerprint keys every decision the policy makes to exactly this observation. */
async function agentBrowserSnapshot(id: string): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    let raw: unknown = await policyEval(wc, SNAPSHOT_JS);
    for (let retry = 0; retry < 10 && raw === null; retry++) {
      await agentSleep(20);
      raw = await policyEval(wc, SNAPSHOT_JS);
    }
    if (!isBrowserPageShape(raw)) { await browserApiPost("/api/browser/result", { id, ok: false, error: "snapshot unavailable: the page is still loading" }); return; }
    const fingerprint = createHash("sha256")
      .update(JSON.stringify({ url: raw.url, text: raw.text, actions: raw.actions, scroll: raw.scroll }))
      .digest("hex");
    await browserApiPost("/api/browser/result", { id, ok: true, page: { ...raw, fingerprint }, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `snapshot failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
/** Execute ONE chosen candidate: freshness check, then live target resolution, then real input events
 *  (the page sees ordinary user interaction), then a short settle so the next snapshot sees the result.
 *  Either check failing is reported as `stale` with nothing executed - the policy re-snapshots. */
async function agentBrowserAct(id: string, action: BrowserAction, fresh: BrowserFreshness, text: string): Promise<void> {
  const wc = agentPage();
  if (!wc) { await browserApiPost("/api/browser/result", { id, ok: false, error: "browser closed by user" }); return; }
  try {
    const scoped = action.kind === "click" || action.kind === "select";
    const reference: unknown = scoped ? [fresh.page_key, fresh.guard] : fresh.marker;
    const live = await policyEval(wc, freshnessJs(action));
    if (live === null || JSON.stringify(live) !== JSON.stringify(reference)) {
      await browserApiPost("/api/browser/result", { id, ok: false, stale: true, error: "page changed since this decision" });
      return;
    }
    if (action.kind === "wait") {
      await agentSleep(100);
      await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
      return;
    }
    if (action.kind === "scroll") {
      const step = Number.isFinite(action.delta) ? Math.max(-20_000, Math.min(20_000, Math.round(action.delta ?? 0))) : 0;
      await wc.executeJavaScript(`window.scrollBy(0, ${step});`, true);
    } else {
      const target = await policyEval(wc, targetJs(action));
      const pt = target && typeof target === "object" && "x" in target && "y" in target &&
        typeof target.x === "number" && typeof target.y === "number" && Number.isFinite(target.x) && Number.isFinite(target.y)
        ? { x: target.x, y: target.y } : null;
      if (!pt) {
        await browserApiPost("/api/browser/result", { id, ok: false, stale: true, error: "target changed or is covered" });
        return;
      }
      // A select was fully applied inside targetJs (value + input/change); click and fill go through the
      // window's own input path. CSS px -> DIP is the page zoom, since the rect is viewport-relative.
      if (action.kind !== "select") {
        const zoom = wc.getZoomFactor();
        const x = Math.round(pt.x * zoom), y = Math.round(pt.y * zoom);
        wc.sendInputEvent({ type: "mouseMove", x, y });
        wc.sendInputEvent({ type: "mouseDown", x, y, button: "left", clickCount: 1 });
        wc.sendInputEvent({ type: "mouseUp", x, y, button: "left", clickCount: 1 });
        if (action.kind === "fill") {
          wc.selectAll();
          await wc.insertText(text);
        }
      }
    }
    await policyEval(wc, settleJs(action));
    await browserApiPost("/api/browser/result", { id, ok: true, title: wc.getTitle(), url: wc.getURL() });
  } catch (e) {
    await browserApiPost("/api/browser/result", { id, ok: false, error: `act failed: ${e instanceof Error ? e.message : String(e)}` });
  }
}
async function agentBrowserClose(id: string): Promise<void> {
  if (agentWin && !agentWin.isDestroyed()) {
    agentCloseByCommand = true;
    try { agentWin.destroy(); } catch { /* already gone */ }
  }
  agentWin = null;
  await browserApiPost("/api/browser/result", { id, ok: true });
}
/** Drain + execute the agent's queued browser commands. Sequential: order matters (open -> capture). */
async function agentBrowserTick(): Promise<void> {
  if (agentPollBusy) return;
  agentPollBusy = true;
  try {
    const res = await fetch(`http://127.0.0.1:${PORT}/api/browser/commands`, { headers: { "x-lucid-token": MAIN_TOKEN } });
    if (!res.ok) return;
    const parsed: unknown = await res.json().catch(() => null);
    const data = parsed && typeof parsed === "object" && "data" in parsed ? parsed.data : null;
    const cmds = data && typeof data === "object" && "commands" in data && Array.isArray(data.commands) ? data.commands : [];
    for (const raw of cmds) {
      if (!raw || typeof raw !== "object") continue;
      const id = "id" in raw && typeof raw.id === "string" ? raw.id : "";
      if (!id) continue;
      const op = "op" in raw && typeof raw.op === "string" ? raw.op : "";
      if (op === "open") await agentBrowserOpen(id, "url" in raw && typeof raw.url === "string" ? raw.url : "");
      else if (op === "capture") await agentBrowserCapture(id);
      else if (op === "scroll") await agentBrowserScroll(id, "dy" in raw && typeof raw.dy === "number" ? raw.dy : 800);
      else if (op === "click") await agentBrowserClick(id, "x" in raw && typeof raw.x === "number" ? raw.x : 0, "y" in raw && typeof raw.y === "number" ? raw.y : 0, "button" in raw && raw.button === "right" ? "right" : "left");
      else if (op === "drag") await agentBrowserDrag(id, "x" in raw && typeof raw.x === "number" ? raw.x : 0, "y" in raw && typeof raw.y === "number" ? raw.y : 0, "toX" in raw && typeof raw.toX === "number" ? raw.toX : 0, "toY" in raw && typeof raw.toY === "number" ? raw.toY : 0);
      else if (op === "keys") await agentBrowserKeys(id, "keys" in raw && typeof raw.keys === "string" ? raw.keys : "");
      else if (op === "type") await agentBrowserType(id, "text" in raw && typeof raw.text === "string" ? raw.text : "", "pressEnter" in raw && raw.pressEnter === true);
      else if (op === "snapshot") await agentBrowserSnapshot(id);
      else if (op === "act") {
        // P-JEV.4: the action is re-narrowed HERE (main is the authority); a malformed one never executes.
        const action = "action" in raw ? raw.action : null;
        if (!isBrowserAction(action)) await browserApiPost("/api/browser/result", { id, ok: false, error: "act failed: malformed action" });
        else await agentBrowserAct(id, action, "fresh" in raw && raw.fresh && typeof raw.fresh === "object" ? raw.fresh : {}, "text" in raw && typeof raw.text === "string" ? raw.text : "");
      }
      else if (op === "close") await agentBrowserClose(id);
      else await browserApiPost("/api/browser/result", { id, ok: false, error: "unknown browser command" });
    }
  } catch { /* fail-quiet: never let the poll loop throw */
  } finally { agentPollBusy = false; }
}
function startAgentBrowserLoop(): void {
  setInterval(() => { void agentBrowserTick(); }, 500);
}

// P-ATTN.1 (ADR-0781): the "Needs you" OS notifications. Main polls the engine's inbox with the token it minted; the
// notifier decides what to show and opens the lane on a click. Fail-quiet: a restarting engine skips a beat.
const attentionNotifier = createAttentionNotifier(() => (win && !win.isDestroyed() ? win : null));
let attentionPollBusy = false;
function startAttentionLoop(): void {
  setInterval(() => {
    if (attentionPollBusy) return;
    attentionPollBusy = true;
    void (async () => {
      try { attentionNotifier.tick(await engineData(await fetch(`http://127.0.0.1:${PORT}/api/attention`, { headers: { "x-lucid-token": MAIN_TOKEN }, signal: AbortSignal.timeout(5000) }))); }
      catch { /* the engine may be restarting */ }
      finally { attentionPollBusy = false; }
    })();
  }, ATTENTION_POLL_MS);
}

// Open an EXTERNAL http(s) URL in the user's default browser via the OS — a reliable path for the OAuth
// sign-in page that doesn't depend on the renderer's window.open reaching setWindowOpenHandler (which can
// silently no-op in some contexts, leaving "Connect via OAuth" with a toast but no browser). Strictly
// http/https only, so a forged request can't launch file:// or a custom-scheme handler. Returns success.
ipcMain.handle("lucid:openExternal", async (e, u: unknown) => {
  if (!win || win.isDestroyed() || e.sender !== win.webContents || e.senderFrame !== win.webContents.mainFrame) return false;
  return openExternalHttp(u, (url) => shell.openExternal(url));
});

// P-RS-WINDOW.1 (ADR-0543): the Remote Spokes plugin's panel in ONE window of its own. The renderer mints a fresh
// panel URL through the engine first; this loads it top level, on the plugin's loopback origin only, in an
// in-memory session of its own, with no preload. Closing it leaves the plugin running. Same sender check as
// openExternal: only the main window's main frame may ask.
let adminWin: BrowserWindow | null = null;
/** The one origin the admin window may show: the panel URL it was last given (a restarted plugin may move ports). */
let adminAllowed = "";
const adminBoundsPath = (): string => join(app.getPath("userData"), ADMIN_BOUNDS_FILE);
/** Window opens and top-level navigations: same origin stays, https goes to the system browser, the rest is refused. */
function adminRoute(url: string): boolean {
  const nav = adminNavigation(adminAllowed, url);
  if (nav === "external") void openExternalHttp(url, (out) => shell.openExternal(out));
  return nav === "allow";
}
function createAdminWindow(): BrowserWindow {
  const w = new BrowserWindow({
    ...adminBounds(readTextBestEffort(adminBoundsPath()), screen.getAllDisplays().map((d) => d.workArea)),
    minWidth: ADMIN_MIN_SIZE.width, minHeight: ADMIN_MIN_SIZE.height,
    show: false, autoHideMenuBar: true, title: ADMIN_WINDOW_TITLE, backgroundColor: "#0a0b0f",
    webPreferences: { contextIsolation: true, nodeIntegration: false, sandbox: true, partition: ADMIN_PARTITION },
  });
  w.webContents.setWindowOpenHandler(({ url }) => { adminRoute(url); return { action: "deny" }; });
  w.webContents.on("will-navigate", (ev, url) => { if (!adminRoute(url)) ev.preventDefault(); });
  w.webContents.on("will-redirect", (ev, url) => { if (ev.isMainFrame && adminNavigation(adminAllowed, url) !== "allow") ev.preventDefault(); });
  // The title stays the window's own, whatever the panel's document calls itself.
  w.on("page-title-updated", (ev) => { ev.preventDefault(); });
  const save = (): void => {
    if (w.isDestroyed() || w.isMinimized() || w.isMaximized() || w.isFullScreen()) return;
    try { writeFileSync(adminBoundsPath(), JSON.stringify(w.getBounds())); } catch { /* the default size next time */ }
  };
  w.on("resized", save);
  w.on("moved", save);
  w.on("close", save);
  w.on("closed", () => { if (adminWin === w) adminWin = null; });
  return w;
}
ipcMain.handle("lucid:openRemoteSpokesAdmin", async (e, u: unknown) => {
  if (!win || win.isDestroyed() || e.sender !== win.webContents || e.senderFrame !== win.webContents.mainFrame) return false;
  const origin = pluginOrigin(u);
  if (!origin || typeof u !== "string") return false;
  const w = adminWin && !adminWin.isDestroyed() ? adminWin : createAdminWindow();
  const fresh = w !== adminWin;
  adminWin = w;
  // Each Open carries a fresh one-time #bootstrap secret, so the window loads it unless it already shows that very
  // URL; a page kept on a spent token answers 403 to everything (a plugin restarted on the same port).
  const action = adminOpenAction(fresh ? "" : w.webContents.getURL(), u);
  adminAllowed = origin;
  try {
    if (action === "load") await w.loadURL(u);
  } catch { /* a failed load still shows the window, with the browser's error page */ }
  if (w.isDestroyed()) return false;
  if (w.isMinimized()) w.restore();
  w.show();
  w.focus();
  return true;
});

// P-RECOVER.1 (ADR-0385): the window lost the engine ("reconnecting" and nothing happens). Same sender
// check as openExternal: only the main window's main frame, never the agent browser or a preview frame.
// restartEngine refuses while the engine answers the nonce health probe and runs at most once a minute.
ipcMain.handle("lucid:engineRestart", async (e): Promise<EngineRestartResult> => {
  if (!win || win.isDestroyed() || e.sender !== win.webContents || e.senderFrame !== win.webContents.mainFrame) return { ok: false, reason: "forbidden" };
  try { return await restartEngine("requested by the window"); }
  catch (err) {
    appendEngineLog(`- Engine restart failed: ${err instanceof Error ? err.message : String(err)}\n`);
    return { ok: false, reason: "error" };
  }
});

// Reveal an export location in the OS file manager (#115). Only opens a path that actually exists, so a
// stray/forged request can't probe the filesystem. shell.openPath returns "" on success, else an error.
ipcMain.handle("lucid:revealPath", async (_e, p: unknown) => {
  const target = typeof p === "string" ? p : "";
  if (!target || !existsSync(target)) return false;
  return (await shell.openPath(target)) === "";
});

// P-FSREVEAL.1 (ADR-0212): reveal a FILE (or folder) in the OS file manager, HIGHLIGHTED in its parent
// folder — so a file the agent just wrote/edited is one click from the chat feed to Finder/Explorer/Files,
// no digging through the tree. `showItemInFolder` opens the containing folder with the item selected. Only
// an existing path is honored (a stray/forged request can't probe the filesystem).
ipcMain.handle("lucid:showInFolder", async (_e, p: unknown) => {
  const target = typeof p === "string" ? p : "";
  if (!target || !existsSync(target)) return false;
  shell.showItemInFolder(target);
  return true;
});

// P-LOCAL.3 polish: restart the app so the freshly-spawned dev server + omp pick up the current Local
// Providers (their secrets are injected into the dev child env at spawn — a restart is the clean apply).
ipcMain.handle("lucid:relaunch", () => {
  // The quit stops the engine tree (endRun in will-quit) before the relaunched app binds its port.
  app.relaunch();
  app.quit();
});

ipcMain.on("lucid:win", (e, action: string) => {
  const w = BrowserWindow.fromWebContents(e.sender);
  if (!w) return;
  if (action === "minimize") w.minimize();
  else if (action === "toggleMaximize") w.isMaximized() ? w.unmaximize() : w.maximize();
  else if (action === "close") w.close();
});

// P-KGMARKET.4 (ADR-0206): claim the lucid:// scheme and enforce a single instance so a deep-link launch
// re-focuses the running app and hands it the URL (rather than spawning a second engine).
// Only the DEFAULT-port instance claims the lucid:// scheme. A side-by-side test instance registering it
// would silently steal the OAuth callback from the app the user actually signed in from.
if (IDENTITY_PORT === DEFAULT_PORT) {
  if (process.defaultApp && process.argv.length >= 2) {
    app.setAsDefaultProtocolClient(AUTH_PROTOCOL, process.execPath, [resolve(process.argv[1]!)]); // dev
  } else {
    app.setAsDefaultProtocolClient(AUTH_PROTOCOL); // packaged
  }
}
pendingAuthUrl = firstAuthUrl(process.argv); // a cold launch may already carry the URL
const gotSingleInstanceLock = app.requestSingleInstanceLock();
if (!gotSingleInstanceLock) {
  app.quit();
} else {
  // P-RECOVER.1 (ADR-0385): read what the previous run left BEFORE this run overwrites it, then claim the
  // ledger for this run (clean:false until a deliberate exit marks it). A second instance never gets here,
  // so it can never touch the ledger of the run that owns the lock.
  const ledgerPath = runLedgerPath(app.getPath("userData"));
  previousRun = assessPreviousRun(readLedgerText(ledgerPath), process.pid);
  try { mkdirSync(app.getPath("userData"), { recursive: true }); } catch { /* writeLedger reports its own failure */ }
  saveRunLedger(freshLedger({ mainPid: process.pid, mainStartedAt: Date.now() - Math.round(process.uptime() * 1000), port: PORT, appVersion: app.getVersion() }));
  // P-RECOVER.1: the run is marked clean only after the engine and its omp tree are verified stopped
  // (endRun). The first will-quit defers the quit; quit() runs again once endRun settles, clean or not.
  let runEnded = false;
  app.on("will-quit", (e) => {
    if (runEnded) return;
    e.preventDefault();
    void endRun().then(() => { runEnded = true; app.quit(); });
  });
  app.on("second-instance", (_e, argv) => {
    // P-RECOVER.1: a relaunch must always end in a usable window. If the main window is gone, reopen it
    // (restarting the engine first when it no longer answers).
    if (win && !win.isDestroyed()) { if (win.isMinimized()) win.restore(); win.focus(); }
    else void reopenMainWindow();
    forwardAuthUrl(firstAuthUrl(argv));
  });
  app.on("open-url", (_e, url) => forwardAuthUrl(url)); // macOS delivers the deep link here

app.whenReady().then(async () => {
  // Dev: repo is the parent of desktop/. Packaged: the repo is bundled into
  // Resources/repo (electron-builder extraResources) so bun/omp can run it.
  REPO = app.isPackaged ? join(process.resourcesPath, "repo") : join(app.getAppPath(), "..");
  // P-TUI.2: the `lucid` command from any terminal. A packaged Windows app points the per-user WindowsApps
  // forwarder (on PATH by default) at the bin\lucid.exe it ships; a foreign lucid.cmd is left alone.
  if (app.isPackaged && process.platform === "win32" && process.env.LOCALAPPDATA) {
    console.log(`[main] lucid command: ${installCliForwarder({ localAppData: process.env.LOCALAPPDATA, resourcesPath: process.resourcesPath })}`);
  }

  // First-run setup: install omp + provision the scanner interpreter using the
  // bundled bun/uv. Only shows a splash when there's actually work to do, so a
  // provisioned/dev machine launches straight through.
  const splash = needsBootstrap() ? createSplash() : null;
  try {
    runtimeEnv = await ensureRuntimes((s) => setSplashStatus(splash, s));
  } catch (e) {
    console.warn("[main] runtime bootstrap failed (continuing):", (e as Error).message);
  }
  // P-OMP-BOOT.1 (ADR-0357): say it ONCE, HERE, where a human is looking. If provisioning could not
  // produce a runnable omp then no model can run at all, and the reported v2.2.0 outage proved what
  // happens when we stay quiet: dead turns on about half of all launches, 192 identical stack traces
  // buried in engine.log, and nothing on screen. This fires only when NOTHING is runnable; a merely
  // SLOW probe is indeterminate, not missing, so findOmp still returns a bin and this stays silent
  // (ADR-0358, which is also where the earlier "ten days" phrasing here was corrected).
  // The launch continues on purpose: the workspace, editor, settings and Providers UI are all still
  // useful, and the remedy is often entered there. It continues with the user INFORMED.
  // `ompResolution()` is memoized from the bootstrap probe, so this costs nothing extra and still names
  // every path that was tried, which is exactly what the earlier field report lacked.
  if (!runtimeEnv.LUCID_OMP_BIN) {
    const report = ompUnavailableReport(ompResolution());
    console.error(`[main] ${report.title}\n${report.detail}`);
    dialog.showErrorBox(report.title, report.detail);
  }

  // os_crypt convergence, backfill direction: on a machine that only ever ran port-suffixed instances
  // the canonical dir has no key, so adopt the key Chromium just minted for THIS instance as the
  // canonical one - every later instance then seeds from it (module-load seed above). Never overwrites
  // an existing canonical key. Best-effort: a miss self-heals on a later launch.
  if (process.platform === "win32" && IDENTITY_PORT !== DEFAULT_PORT) {
    try {
      const canonPath = localStatePath(CANONICAL_USER_DATA);
      const fill = backfillCanonicalFromInstance(readTextBestEffort(canonPath), readTextBestEffort(localStatePath(app.getPath("userData"))));
      if (fill.changed && fill.content !== undefined) {
        mkdirSync(CANONICAL_USER_DATA, { recursive: true });
        writeFileSync(canonPath, fill.content);
      }
    } catch (err) { console.error("[main] os_crypt canonical backfill failed:", err); }
  }
  // P-RECOVER.1 (ADR-0385): the previous run died. Stop what the run ledger PROVES it left running, and
  // write the startup incident, before anything binds. What the ledger cannot prove still goes through
  // the P-PORTGUARD.3 dialog below. A clean previous run skips this entirely.
  if (previousRun.verdict === "unclean") await recoverFromUncleanExit(previousRun.ledger);
  // Linux/macOS shutdown: a deliberate exit, like will-quit (Windows uses the window's session-end).
  powerMonitor.on("shutdown", () => markRunClean());
  // P-PORTGUARD.3 (ADR-0382): an engine WE left behind (a build before the parent watch, or a crash it
  // could not observe) is offered for reaping before the bind is even attempted. Quit = leave it alone.
  if (!(await reapOrphanedEngine())) { splash?.close(); markRunClean(); app.exit(0); return; }
  // P-PORTGUARD.4 (ADR-0458): still busy (a foreign program, another live LUCID, or an orphan the user
  // stopped that did not let go) -> bind a free port instead of failing. The handshake below still applies.
  portRoll = await rollOffBusyPort();
  startDevServer();
  const serverUp = await waitForServer();
  // P-PORTGUARD.1 (ADR-0305): a FOREIGN process answered the engine port. Never render it - the window
  // would paint a stranger's UI (in the field incident, another app's sign-in page) inside LUCID's
  // trusted chrome. And never roll to a free port silently: userData is port-keyed identity (ADR-0278),
  // so a silent roll would move the user onto a suffixed profile and "lose" their settings and vault.
  // Fail loudly with forensics instead; the user quits the squatter or deliberately picks another port.
  if (serverUp.status === "foreign") {
    const observed = await probePortOwner();
    const block = formatPortIncident({
      port: PORT,
      productName: BUILD.productName,
      appVersion: app.getVersion(),
      platform: process.platform,
      engineDescription: engineDesc,
      verdict: serverUp.verdict,
      observed,
    });
    appendEngineLog(`\n--- ${new Date().toISOString()} foreign port incident (ADR-0305) ---\n${block}\n`);
    splash?.close();
    const { response } = await dialog.showMessageBox({
      type: "error",
      title: "Another program is using LUCID's port",
      message: `Another program on this computer is already listening on port ${PORT}, the port ${BUILD.productName}'s engine uses. ${BUILD.productName} refuses to display a foreign program and never renders it. To fix this, quit that program and relaunch ${BUILD.productName}, or launch a separate ${BUILD.productName} instance on another port.`,
      detail: block,
      buttons: ["Copy report and quit", "Quit"],
      defaultId: 0,
    });
    if (response === 0) clipboard.writeText(block);
    // P-RECOVER.1: the user quit on purpose. app.exit skips will-quit (and the "quit" handler that normally
    // kills the engine), so the run is ended here: engine tree stopped, clean only if that is verified.
    await endRun();
    app.exit(1);
    return;
  }
  createWindow();
  bootComplete = true; // P-RECOVER.1: from here a relaunch with no window reopens one (reopenMainWindow)
  // P-BROWSER.1 (wave 2): start the agent-browser command poll once the server answered /api/health.
  // Started even on a timeout - the loop is fail-quiet and a late-starting server self-heals into it.
  startAgentBrowserLoop();
  startAttentionLoop(); // P-ATTN.1 (ADR-0781)
  if (serverUp.status === "ready") void migrateLegacyCreds(); // P-VAULT-V2.1 (ADR-0474): safeStorage -> engine vault
  splash?.close();
  // Don't leave the user staring at a black window with no explanation: if the local engine never
  // came up (e.g. no usable bun runtime), say so. The window keeps retrying via did-fail-load, so a
  // late start still recovers; this only fires when it genuinely failed to answer in time.
  if (serverUp.status === "down") {
    // P-WINBOOT.1 (ADR-0259): classify the failure into an ACTIONABLE dialog. The dominant field case is
    // a Program Files install where Bun's loader EPERMs on dev.ts; waitForServer already returned early on
    // the child's exit, so this fires immediately (not 30s later) and tells the user how to recover.
    const probe: WriteProbe = { write: (p, data) => writeFileSync(p, data), remove: (p) => rmSync(p, { force: true }) };
    const report = classifyEngineFailure({
      packaged: app.isPackaged,
      repoRoot: REPO,
      repoWritable: probeDirWritable(REPO, probe),
      protectedRoot: isProtectedInstallRoot(REPO),
      exited: !!engineExit,
      exitCode: engineExit?.code ?? null,
      lastLogLine: bestEngineLine(engineTail),
      port: PORT,
      logPath: engineLogPath(),
      platform: process.platform,
    });
    // P-PORTGUARD.2: when the engine lost the BIND there is no health verdict to classify (nothing of
    // ours ever listened), but the user still needs to know WHICH process to end - "port 5319 is busy"
    // without a pid is the same dead end the ADR-0305 incident block exists to prevent. Attribute it
    // with the same probe and the same renderer, and put it in engine.log too.
    let detail = report.detail;
    if (report.kind === "port-busy") {
      const owner = formatSquatter(await probePortOwner()).join("\n");
      detail = `${detail}\n\nWhat is holding port ${PORT}:\n${owner}`;
      appendEngineLog(`\n--- ${new Date().toISOString()} port-busy incident (P-PORTGUARD.2) ---\n- Port: ${PORT}\n${owner}\n`);
    }
    dialog.showErrorBox(report.title, detail);
  }
  // Packaged-only; checks GitHub Releases, prompts on download. P-HOLDER.2 (ADR-0574): the prompt names the lanes
  // that run and offers to stop the idle and stuck ones first.
  initAutoUpdate(() => win, {
    check: async () => parseUpdateCheck(await engineData(await fetch(`http://127.0.0.1:${PORT}/api/fleet/update-check`, { headers: { "x-lucid-token": MAIN_TOKEN }, signal: AbortSignal.timeout(5000) }).catch(() => null))),
    stop: async (laneIds) => {
      const d = await engineData(await fetch(`http://127.0.0.1:${PORT}/api/fleet/stop-for-update`, {
        method: "POST", headers: { "x-lucid-token": MAIN_TOKEN, "content-type": "application/json" }, body: JSON.stringify({ laneIds }), signal: AbortSignal.timeout(20_000),
      }).catch(() => null));
      return d && Array.isArray(d.stopped) ? { stopped: d.stopped.filter((x): x is string => typeof x === "string") } : null;
    },
    commit: async (on) => {
      const d = await engineData(await fetch(`http://127.0.0.1:${PORT}/api/fleet/commit-install`, {
        method: "POST", headers: { "x-lucid-token": MAIN_TOKEN, "content-type": "application/json" }, body: JSON.stringify({ on }), signal: AbortSignal.timeout(5000),
      }).catch(() => null));
      return d && d.committed === on && typeof d.pending === "number" ? { pending: d.pending } : null;
    },
  });
  app.on("activate", () => { if (BrowserWindow.getAllWindows().length === 0) createWindow(); });
});
} // end single-instance guard (P-KGMARKET.4)
app.on("window-all-closed", () => { if (process.platform !== "darwin") app.quit(); });
app.on("quit", () => { dev?.kill(); });
