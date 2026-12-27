#!/usr/bin/env bun
// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/lucid_acp.ts
//
// ┌─────────────────────────────────────────────────────────────────────────┐
// │  P-EXT.1 (ADR-0038) — `lucid acp`, the single sanctioned, FAIL-CLOSED     │
// │  ACP entrypoint. The trust anchor for the marketplace IDE extensions:     │
// │  the editor (the ACP *client*) spawns THIS, never bare `omp acp`.          │
// │                                                                           │
// │  It reproduces the EXACT gated command desktop/acp_backend.ts uses — omp  │
// │  with the in-process security gate (+ AskSage provider) and the same      │
// │  appended policy bytes — and FAIL-CLOSES at startup: if the gate is       │
// │  missing or the scanner sidecar is unreachable it refuses to start        │
// │  (exit non-zero), so the IDE shows "agent unavailable", never an ungated  │
// │  session. Holds invariants #3 (fail-closed) + #4 (gate in-process)        │
// │  regardless of extension code. See docs/EXT-SECURE-BUILD.md.              │
// └─────────────────────────────────────────────────────────────────────────┘

import { spawn as nodeSpawn } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, join } from "node:path";
import { homedir } from "node:os";
import { BUILD_POLICY, DELEGATION_POLICY } from "../prompt/assembler.ts";
import { MASTER_APPENDED_POLICY, MASTER_ENGINE_ENV } from "../../desktop/master_extensions.ts"; // P-TUI.1: the attached TUI's policy
import { UNATTENDED_ENV } from "../omp/web_read_gate.ts"; // P-TUI.1 Addendum 2
import { ScannerClient, ScanUnavailableError } from "../security/scanner_client.ts";
import { runAgentFirewall } from "../mcp/agent_firewall.ts";
import { formatStats, rateLimits, sessionStats } from "../../tools/session_metrics.ts";
// NOTE: tools/kb_cli.ts is imported LAZILY inside the `kb` subcommand (never at module top).
// Its kb_store import pulls DuckDB's native bindings, whose loader require()s every platform's
// .node package - `bun build --compile` (compile-lucid) chases those statically and the release
// build dies resolving other-OS binaries. The dynamic import keeps the compiled launcher lean;
// `lucid kb` still works wherever node_modules exists (the packaged app + dev checkouts).
import { resolveBackend, sandboxDisclosure, wrapForProfile, type BackendResolution, type SandboxProxy } from "../runs/sandbox_exec.ts";
import { ensureEgressProxy } from "../runs/egress_proxy.ts"; // P-SANDBOX.2 (ADR-0166)
import { egressAuditSink } from "../../desktop/egress_audit.ts"; // P-SANDBOX.3 (ADR-0167)
import { caps } from "../runs/profiles.ts";
import { managedConfig, managedRequireIsolation } from "../../desktop/managed_config.ts";
import { resolvedRepo } from "../../desktop/repo_root.ts"; // P-GATE-PATH.1 (ADR-0356): the ONE probed repo root
import { programPath } from "../../desktop/exe_path.ts"; // P-SEC.SPAWNPATH1 (ADR-0833)
import { attachEngine, takeLauncherFlag, tuiEngineWanted } from "./tui_attach.ts"; // P-TUI.1
import { ompLaunch } from "../../desktop/omp_bin.ts"; // ADR-0838

type Env = Record<string, string | undefined>;
const EXE = process.platform === "win32" ? ".exe" : "";

/** Repo root. In a dev checkout / packaged resources/repo this file lives at <repo>/harness/launcher/.
 *  In a `bun build --compile` standalone `lucid` binary (P-EXT.4), import.meta is VIRTUALIZED, so the
 *  source-relative path is wrong: there the repo is derived from the real on-disk binary, which ships
 *  at <repo>/bin/lucid[.exe] (so repo = dirname(execPath)/..).
 *
 *  P-GATE-PATH.1 (ADR-0356): that probe now lives in ONE place (desktop/repo_root.ts) because the
 *  desktop engine lacked it and shipped `B:\~BUN\harness\omp\security_extension.ts` to omp on every
 *  packaged install. Two copies of this rule meant one of them could be, and was, missing. */
export function repoRoot(): string {
  return resolvedRepo().root;
}

/** The desktop app's userData dir (Electron app.getPath('userData') == productName under the OS app-data
 *  root) — where first-run provisioning puts the scanner venv. The standalone launcher mirrors it so it
 *  can find that interpreter when an IDE (not Electron) spawned it. */
function userDataDir(): string {
  const home = homedir();
  if (process.platform === "win32") return join(process.env.APPDATA || join(home, "AppData", "Roaming"), "LucidAgentIDE");
  if (process.platform === "darwin") return join(home, "Library", "Application Support", "LucidAgentIDE");
  return join(process.env.XDG_CONFIG_HOME || join(home, ".config"), "LucidAgentIDE");
}

/** Every interpreter the standalone launcher may use for the scanner, best first.
 *
 *  The BUNDLED relocatable CPython comes first, because that is the whole point of ADR-0225: a packaged
 *  install must provision its scanner interpreter OFFLINE. `desktop/runtime.ts` already does exactly
 *  this (`findScannerPython() = bundledPython() ?? venvs`), but it reads Electron's
 *  `process.resourcesPath`, which does not exist here, so this path had NO bundled branch at all and
 *  fell through `scanner_client.resolvePython()` to the bare name `python`.
 *
 *  P-SCANPY.1 (ADR-0366): that is why a packaged arm64 install failed `lucid check` with "scanner
 *  sidecar unreachable: scanner stdin not writable" on a box whose bundled interpreter was sitting
 *  right there and working. Ubuntu 24.04 ships `python3` and NO `python`, so the fallback could not
 *  resolve and the child died instantly. Nothing arm64-specific about it: `bin/lucid` is the binary the
 *  marketplace IDE extensions spawn (P-EXT.1/ADR-0038), so on ANY packaged platform without a global
 *  `python` or a pre-existing scanner venv, the gated ACP agent could not start.
 *
 *  Two bundled layouts, because the launcher runs from both: a packaged tree puts `repo` and `runtimes`
 *  side by side under `resources/`, while a dev checkout has `desktop/runtimes/` (build/fetch-runtimes
 *  writes there). POSIX prefers `bin/python3` and falls back to the versioned `bin/python3.12`, the real
 *  binary the aliases symlink to, matching runtime.ts bundledPython(). */
function scannerPythonCandidates(repo: string): string[] {
  const leaf = `python-${process.platform}-${process.arch}`;
  const rel = process.platform === "win32"
    ? [["python.exe"]]
    : [["bin", "python3"], ["bin", "python3.12"], ["bin", "python"]];
  const out: string[] = [];
  for (const base of [join(repo, "..", "runtimes", leaf), join(repo, "desktop", "runtimes", leaf)]) {
    for (const parts of rel) out.push(join(base, ...parts));
  }
  // Then the venvs: a dev checkout's project venv, then the desktop app's first-run provisioning.
  const venvPy = process.platform === "win32" ? ["Scripts", "python.exe"] : ["bin", "python"];
  for (const venv of [join(repo, "scanner-sidecar", ".venv"), join(userDataDir(), "runtimes", "scanner-venv")]) {
    out.push(join(venv, ...venvPy));
  }
  return out;
}

/** Point the scanner at the REAL on-disk sidecar + a usable Python, so the gate's fail-closed scan can
 *  actually run from a standalone/compiled launch. Best-effort: if no interpreter is found the preflight
 *  simply fails closed (never a false "safe"). Mutates `env` (and so the omp child inherits it). */
export function resolveScannerEnv(env: Env, repo: string): void {
  env.LUCID_SCANNER_DIR = join(repo, "scanner-sidecar");
  if (env.SCANNER_PYTHON && existsSync(env.SCANNER_PYTHON)) return;
  for (const cand of scannerPythonCandidates(repo)) {
    if (existsSync(cand)) {
      env.SCANNER_PYTHON = cand;
      return;
    }
  }
}

export interface LaunchAssets {
  repo: string;
  /** The security gate omp extension — MANDATORY (its absence is fail-closed). */
  gate: string;
  /** The MCP tool-result gate omp extension (P-MCP-GATE.1) — scans/withholds external MCP output. */
  mcpResultGate: string;
  /** The AskSage gov-gateway provider extension — no-op without ASKSAGE_API_KEY. */
  asksage: string;
  /** The Azure OpenAI Entra ID sign-in extension (ADR-0504), no-op unless AZURE_OPENAI_AUTH_MODE asks. */
  azureEntra: string;
  /** The LUCID skin extension (P-THEME.1) — cosmetic, fail-open; skins the TUI session only. */
  lucidTheme: string;
  /** The LUCID welcome extension (P-BRAND.1) — cosmetic, fail-open; paints the LUCID banner over omp's
   *  suppressed welcome. TUI only. */
  lucidWelcome: string;
  /** The `startup.quiet` config overlay that suppresses omp's own welcome box for the gated TUI. */
  lucidTuiConfig: string;
  /** The ACP config overlay (ADR-0028 and on): `lucid acp` and `lucid tui` (prompt-cache settings) load it. */
  acpConfig: string;
  /** P-TUI.1 (ADR-0868): the prompt-cache and compaction overlay. Every LUCID omp session loads it; `lucid tui` loads
   *  only it (and its quiet overlay), so the terminal keeps omp's own approvals, ask tool and edit mode. */
  cacheConfig: string;
  /** P-TUI.1 (ADR-0868, Ruling 4): browser_open's every-mode ask; with acpConfig everywhere, and on `lucid tui`
   *  whenever browser_extension.ts is on its argv. */
  browserApproval: string;
}

export function assets(repo: string = repoRoot()): LaunchAssets {
  const omp = (f: string) => join(repo, "harness", "omp", f);
  return { repo, gate: omp("security_extension.ts"), asksage: omp("asksage_extension.ts"), azureEntra: omp("azure_entra_extension.ts"), acpConfig: omp("acp_config.yml"), mcpResultGate: omp("mcp_result_gate.ts"), lucidTheme: omp("lucid_theme_extension.ts"), lucidWelcome: omp("lucid_welcome_extension.ts"), lucidTuiConfig: omp("lucid_tui.config.yml"), cacheConfig: omp("cache_config.yml"), browserApproval: omp("browser_approval.yml") };
}

/** Resolve the omp binary: explicit env → the bundled copy in the repo node_modules → the user's bun
 *  bin → the omp on PATH, by its absolute path. Mirrors acp_backend.ts ompBin(), and ALSO checks the bundled
 *  node_modules/.bin/omp that the desktop findOmp() misses (so a packaged launch needs no install). Null when
 *  there is none: never the bare `omp`, which Windows looks up in the working folder first (P-SEC.SPAWNPATH1,
 *  ADR-0833), and the launcher's working folder is usually the project the agent writes to. */
export function resolveOmp(env: Env = process.env, repo: string = repoRoot()): string | null {
  const candidates = [
    env.LUCID_OMP_BIN,
    join(repo, "node_modules", ".bin", `omp${EXE}`),
    join(homedir(), ".bun", "bin", `omp${EXE}`),
  ].filter((c): c is string => !!c);
  for (const c of candidates) if (existsSync(c)) return c;
  return programPath("omp", env);
}

/** The Bun that runs omp (ADR-0838): LUCID_BUN_BIN, else the install's bundled runtime beside the repo (the compiled
 *  launcher), else the Bun running this launcher; undefined when there is none (omp then starts through its shim). */
export function launcherBun(env: Env = process.env, repo: string = repoRoot()): string | undefined {
  if (env.LUCID_BUN_BIN) return env.LUCID_BUN_BIN;
  const bundled = join(repo, "..", "runtimes", `bun${EXE}`);
  if (existsSync(bundled)) return bundled;
  return /^bun(\.exe)?$/i.test(basename(process.execPath)) ? process.execPath : undefined;
}

const NO_OMP = "omp is not installed (LUCID looked at LUCID_OMP_BIN, the bundled copy, ~/.bun/bin and the folders on PATH). Install it with: bun add -g @oh-my-pi/pi-coding-agent\n";

/** The appended policy of `lucid acp` and an unattached `lucid tui`: DELEGATION then BUILD, no per-session bytes
 *  (inv. #6). The GUI master and an engine-attached TUI pass desktop/master_extensions.ts MASTER_APPENDED_POLICY,
 *  which starts with these same bytes and adds the policies for its engine-backed tools. */
export const APPENDED_POLICY = `${DELEGATION_POLICY}\n\n${BUILD_POLICY}`;

export interface BuildArgsOpts {
  gate: string;
  /** Included when present; a missing asksage extension is not security-critical, so it's omitted, not fatal. */
  asksage?: string;
  /** The Azure OpenAI Entra ID extension (ADR-0504); included when present, like asksage. */
  azureEntra?: string;
  acpConfig?: string;
  /** cache_config.yml then browser_approval.yml, loaded after acpConfig (ADR-0868); present-only, like acpConfig. */
  cacheConfig?: string;
  browserApproval?: string;
  /** The MCP tool-result gate extension (P-MCP-GATE.1); included when present. */
  mcpResultGate?: string;
  /** Opt-in task isolation (ADR-0028 containment). */
  isolate?: boolean;
}

/** Assemble the omp argv for the gated ACP session. The gate `-e` is mandatory and first. */
export function buildAcpArgs(o: BuildArgsOpts): string[] {
  const args = ["acp", "-e", o.gate];
  if (o.mcpResultGate) args.push("-e", o.mcpResultGate);
  if (o.asksage) args.push("-e", o.asksage);
  if (o.azureEntra) args.push("-e", o.azureEntra);
  // The same `--config` overlay the desktop gives every omp child (acp_backend ompConfigArgs): approval
  // prompts for egress/exec tools, the replace edit mode, and omp's `ask` tool off (P-ASK.1, ADR-0523).
  if (o.acpConfig) args.push("--config", o.acpConfig);
  if (o.cacheConfig) args.push("--config", o.cacheConfig);
  if (o.browserApproval) args.push("--config", o.browserApproval);
  if (o.isolate && o.acpConfig) args.push("--isolate", o.acpConfig);
  args.push("--append-system-prompt", APPENDED_POLICY);
  return args;
}

/** ADR-0724: the omp argv for a gated RPC session, the session omp's Chrome side panel starts through the
 *  browser relay's native host (`<launcher> --mode rpc [--resume <id>]`). The ACP session's gate, extensions,
 *  `--config` overlay and appended policy, without the `acp` subcommand; `passthru` carries `--mode rpc` and
 *  what the native host adds. No TUI-only extension: their output would corrupt the RPC stream. */
export function buildRpcArgs(o: Omit<BuildArgsOpts, "isolate"> & { passthru: readonly string[] }): string[] {
  return [...buildAcpArgs(o).slice(1), ...o.passthru];
}

export interface BuildTuiOpts {
  gate: string;
  /** Included when present; a missing asksage extension is not security-critical, so it's omitted, not fatal. */
  asksage?: string;
  /** The Azure OpenAI Entra ID extension (ADR-0504); included when present, like asksage. */
  azureEntra?: string;
  /** The MCP tool-result gate extension (P-MCP-GATE.1, ADR-0152); included when present so `lucid tui`
   *  scans external MCP tool results exactly like `lucid acp`. */
  mcpResultGate?: string;
  /** The LUCID skin extension (P-THEME.1, ADR-0160); included when present so the gated terminal wears
   *  the brand theme. Cosmetic + fail-open — never load-bearing, so absence is fine. */
  lucidTheme?: string;
  /** The LUCID welcome extension (P-BRAND.1, issue #314); included when present so the gated terminal
   *  paints the LUCID banner over omp's suppressed welcome. Cosmetic + fail-open — absence is fine. */
  lucidWelcome?: string;
  /** The `startup.quiet` overlay path passed via `--config` to suppress omp's own welcome box. Included
   *  only when the file exists (a missing --config file is a hard error in omp) and the welcome is on. */
  quietConfig?: string;
  /** omp args appended verbatim after the gated flags (initial prompt, --model, --continue, --resume, -p). */
  passthru?: string[];
  /** P-TUI.1: the engine-attached master extension argv (gate first). When set it REPLACES the
   *  gate/mcp/asksage/azure `-e` pairs; absent keeps the argv byte-identical to the unattached TUI. */
  engineExtensions?: string[];
  /** P-TUI.1 (ADR-0868, Ruling 3): harness/omp/cache_config.yml, the prompt-cache and compaction settings every LUCID
   *  omp session loads; the only LUCID overlay besides quietConfig, passed before it. */
  cacheConfig?: string;
  /** browser_approval.yml: passed (after cacheConfig) only when engineExtensions loads browser_extension.ts, whose
   *  browser_open asks in every mode only because of it (Ruling 4). */
  browserApproval?: string;
  /** The --append-system-prompt text; APPENDED_POLICY when absent. */
  appendedPolicy?: string;
}

/** Assemble the omp argv for the gated INTERACTIVE terminal session. Same gated `-e` extensions (gate
 *  first) + byte-identical appended policy as `buildAcpArgs`, but WITHOUT the `acp` subcommand — so omp
 *  runs its native TUI. User passthru args come last (omp reads them as flags + the initial prompt). */
export function buildTuiArgs(o: BuildTuiOpts): string[] {
  const args = o.engineExtensions ? [...o.engineExtensions] : ["-e", o.gate];
  if (!o.engineExtensions) {
    if (o.mcpResultGate) args.push("-e", o.mcpResultGate);
    if (o.asksage) args.push("-e", o.asksage);
    if (o.azureEntra) args.push("-e", o.azureEntra);
  }
  if (o.lucidTheme) args.push("-e", o.lucidTheme);
  if (o.lucidWelcome) args.push("-e", o.lucidWelcome);
  if (o.cacheConfig) args.push("--config", o.cacheConfig);
  if (o.browserApproval && o.engineExtensions?.some((p) => p.endsWith("browser_extension.ts"))) args.push("--config", o.browserApproval);
  if (o.quietConfig) args.push("--config", o.quietConfig);
  args.push("--append-system-prompt", o.appendedPolicy ?? APPENDED_POLICY);
  if (o.passthru?.length) args.push(...o.passthru);
  return args;
}

export interface PreflightResult { ok: boolean; reason?: string }

/** Probe the scanner sidecar: a trivial scan must succeed. ANY failure (dead sidecar, timeout,
 *  malformed reply) is fail-closed — the kill-the-sidecar guarantee, enforced at launch time. */
export async function probeScanner(timeoutMs = 4000): Promise<PreflightResult> {
  const client = new ScannerClient({ timeoutMs });
  try {
    client.start();
    await client.scan("lucid-acp-preflight");
    return { ok: true };
  } catch (e) {
    return { ok: false, reason: e instanceof ScanUnavailableError ? e.message : String(e) };
  } finally {
    client.stop();
  }
}

/** Fail-closed startup preflight: the gate extension must EXIST and the scanner must be REACHABLE.
 *  `scannerProbe` is injectable so the gate cannot be bypassed and so tests need no live sidecar. */
export async function preflight(o: { gate: string; scannerProbe?: () => Promise<PreflightResult> }): Promise<PreflightResult> {
  if (!existsSync(o.gate)) return { ok: false, reason: `security gate extension missing: ${o.gate}` };
  const scan = await (o.scannerProbe ?? probeScanner)();
  if (!scan.ok) return { ok: false, reason: `scanner sidecar unreachable: ${scan.reason ?? "unknown"}` };
  return { ok: true };
}

interface SpawnedLike { on(ev: "exit" | "error", cb: (arg: any) => void): void; kill?(sig?: NodeJS.Signals): unknown }
export type SpawnFn = (cmd: string, args: string[], opts: { cwd: string; stdio: "inherit"; env: Env }) => SpawnedLike;

export interface RunAcpOpts {
  cwd?: string;
  isolate?: boolean;
  env?: Env;
  /** Injectable for tests; defaults to the real sidecar probe. */
  scannerProbe?: () => Promise<PreflightResult>;
  /** Injectable for tests; defaults to node child_process.spawn. */
  spawnFn?: SpawnFn;
  /** Injectable for tests; defaults to the real platform/PATH/managed-policy resolution (ADR-0157). */
  sandbox?: BackendResolution;
  /** Injectable for tests; defaults to starting the real mediated-egress proxy (ADR-0166). */
  proxyStart?: ProxyStartFn;
  stderr?: (s: string) => void;
}

/** ADR-0157 (P-SANDBOX.1): the real backend resolution for this machine — platform + PATH + the
 *  managed require-isolation knob (admin-only file/registry, never env-forgeable). P-SEC.SPAWNPATH1 (ADR-0833):
 *  the child runs with the project as its working folder, so on Windows the `lucid-appcontainer` helper is
 *  located once on PATH's absolute entries and spawned by that path (resolveBackend); not found = unavailable. */
function liveSandboxResolution(): BackendResolution {
  return resolveBackend({ requireIsolation: managedRequireIsolation(managedConfig().config) });
}

/** P-SANDBOX.2 (ADR-0166): start (once) the mediated-egress proxy and hand back what the sandbox needs
 *  to steer the child at it, or null if it could not come up (⇒ the wrap falls back to network-off). */
export type ProxyStartFn = () => Promise<SandboxProxy | null>;

// P-SANDBOX.3 (ADR-0167): one deduped audit sink for the launcher process's proxy (blocked subprocess
// reach-outs → `egress` SecurityEvents on the audit / OCSF trail).
const launcherEgressAudit = egressAuditSink();

const liveProxyStart: ProxyStartFn = async () => {
  // Best-effort privileged :53 so a bound resolv.conf can point at us; degrades to ephemeral (HTTP(S)
  // mediation only) if unprivileged. Loopback HTTP bind failing ⇒ null ⇒ caller runs network-off.
  const ep = await ensureEgressProxy({ dnsPort: 53, onEvent: launcherEgressAudit });
  if (!ep) return null;
  return {
    host: ep.host,
    httpPort: ep.httpPort,
    httpProxyUrl: ep.httpProxyUrl,
    resolvConfPath: ep.dnsPort === 53 ? ep.resolvConfPath : undefined,
  };
};

/** Spawn the gated omp over inherited stdio; resolve the child's exit code (127 on spawn error). The
 *  single spawn path shared by `lucid acp` (ACP passthrough) and `lucid tui` (native terminal), so both
 *  surfaces inherit the same fail-closed launch. */
async function execGated(o: { omp: string; args: string[]; cwd: string; env: Env; spawnFn: SpawnFn; sandbox: BackendResolution; proxyStart?: ProxyStartFn; err: (s: string) => void; label: string }): Promise<number> {
  // P-SANDBOX.1 (ADR-0157): the runtime execution boundary, decided at THE spawn. The interactive
  // launcher session runs trusted-local caps; wrapForProfile owns the fail-closed rules (a managed
  // require-isolation with no backend refuses here, exactly like the scanner preflight).
  const profileCaps = caps("trusted-local");
  // P-SANDBOX.2 (ADR-0166): on an ISOLATING backend, a network-capable profile routes egress through the
  // mediated proxy. If the proxy cannot start, `proxy` stays undefined and `wrap` falls back to
  // --unshare-net (network-off) — fail-closed: no mediator ⇒ no raw network. A passthrough backend has
  // nothing to steer, so we skip the proxy (it discloses as un-isolated).
  let proxy: SandboxProxy | undefined;
  if (o.sandbox.ok && o.sandbox.backend.isolates && profileCaps.canNetwork) {
    proxy = (await (o.proxyStart ?? liveProxyStart)()) ?? undefined;
    if (!proxy) o.err(`[${o.label}] mediated egress proxy unavailable — running network-off (fail-closed, ADR-0166).\n`);
  }
  // ADR-0838: omp starts on LUCID's Bun with the project's bunfig.toml and .env unread (omp runs in the project).
  const d = wrapForProfile({ argv: [...ompLaunch(o.omp, launcherBun(o.env)), ...o.args], caps: profileCaps, ctx: { workspace: o.cwd, proxy }, resolution: o.sandbox });
  if (d.action === "refuse") {
    o.err(`[${o.label}] FAIL-CLOSED: ${d.reason}\n[${o.label}] refusing to start — exec must be runtime-isolated under this org's policy (ADR-0157).\n`);
    return Promise.resolve(1);
  }
  if (d.disclosed) o.err(`[${o.label}] ${sandboxDisclosure()}\n`);
  const child = o.spawnFn(d.plan.cmd, d.plan.args, { cwd: o.cwd, stdio: "inherit", env: { ...o.env, ...d.plan.env } });
  return new Promise<number>((resolve) => {
    child.on("exit", (code: number | null) => resolve(code ?? 0));
    child.on("error", (e: unknown) => { o.err(`[${o.label}] failed to launch omp: ${String(e)}\n`); resolve(127); });
  });
}

/**
 * Run `lucid acp`: preflight (fail-closed), then exec the gated omp over INHERITED stdio (a transparent
 * ACP passthrough between the IDE and omp). Returns the child's exit code. On preflight failure it
 * returns 1 and NEVER spawns omp — the IDE sees the process die and shows "agent unavailable", which is
 * the whole point: installing an untrusted extension can never produce an ungated agent.
 */
export async function runAcp(o: RunAcpOpts = {}): Promise<number> {
  const env = o.env ?? process.env;
  const err = o.stderr ?? ((s) => void process.stderr.write(s));
  const a = assets();

  // Real path only (tests inject scannerProbe): point the scanner at the on-disk sidecar + interpreter
  // so the fail-closed probe can actually run from a standalone/compiled launch. The omp child inherits it.
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);

  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid acp] FAIL-CLOSED: ${pf.reason}\n[lucid acp] refusing to start — the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }

  const omp = resolveOmp(env, a.repo);
  if (!omp) { err(`[lucid acp] ${NO_OMP}`); return 1; }
  const asksage = existsSync(a.asksage) ? a.asksage : undefined;
  const azureEntra = existsSync(a.azureEntra) ? a.azureEntra : undefined;
  // A missing --config file is a hard error in omp, so the overlay is present-only (as on the desktop).
  // --isolate needs it, so an isolation request without it refuses rather than running un-isolated.
  const acpConfig = existsSync(a.acpConfig) ? a.acpConfig : undefined;
  if (o.isolate && !acpConfig) {
    err(`[lucid acp] FAIL-CLOSED: --isolate needs ${a.acpConfig}, which is missing\n`);
    return 1;
  }
  const args = buildAcpArgs({ gate: a.gate, asksage, azureEntra, acpConfig, cacheConfig: existsSync(a.cacheConfig) ? a.cacheConfig : undefined, browserApproval: existsSync(a.browserApproval) ? a.browserApproval : undefined, isolate: o.isolate, mcpResultGate: existsSync(a.mcpResultGate) ? a.mcpResultGate : undefined });
  const cwd = o.cwd ?? env.LUCID_WORKSPACE ?? process.cwd();
  const spawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);

  return await execGated({ omp, args, cwd, env, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid acp" });
}

export interface RunTuiOpts {
  cwd?: string;
  /** User-supplied omp args appended verbatim (initial prompt, --model, --continue, --resume, -p). */
  passthru?: string[];
  env?: Env;
  /** Injectable for tests; defaults to the real sidecar probe. */
  scannerProbe?: () => Promise<PreflightResult>;
  /** Injectable for tests; defaults to node child_process.spawn. */
  spawnFn?: SpawnFn;
  /** Injectable for tests; defaults to the real platform/PATH/managed-policy resolution (ADR-0157). */
  sandbox?: BackendResolution;
  /** Injectable for tests; defaults to starting the real mediated-egress proxy (ADR-0166). */
  proxyStart?: ProxyStartFn;
  stderr?: (s: string) => void;
  /** Injectable for tests; defaults to the real engine attach (P-TUI.1). */
  attach?: typeof attachEngine;
}

/**
 * Run `lucid tui`: the SAME fail-closed preflight + gated omp command as `lucid acp`, but launched in
 * omp's native interactive TERMINAL UI instead of the ACP stdio passthrough — the terminal-native /
 * Neovim-friendly way to use the gated agent. stdio is inherited so omp owns the tty; extra args pass
 * through to omp (initial prompt, --model, --continue, --resume, -p). Fail-closes identically: a dead
 * scanner or missing gate returns 1 and NEVER spawns omp (never an ungated terminal agent).
 */
export async function runTui(o: RunTuiOpts = {}): Promise<number> {
  const env = o.env ?? process.env;
  const err = o.stderr ?? ((s) => void process.stderr.write(s));
  const a = assets();

  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);

  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid tui] FAIL-CLOSED: ${pf.reason}\n[lucid tui] refusing to start — the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }

  const omp = resolveOmp(env, a.repo);
  if (!omp) { err(`[lucid tui] ${NO_OMP}`); return 1; }
  // P-TUI.1 Addendum 1: the prompt-cache settings are not optional; a checkout without them is broken, not a variant.
  for (const f of [a.cacheConfig, a.browserApproval]) if (!existsSync(f)) { err(`[lucid tui] missing ${f}; refusing to start without LUCID's settings overlays.\n`); return 1; }
  const asksage = existsSync(a.asksage) ? a.asksage : undefined;
  const azureEntra = existsSync(a.azureEntra) ? a.azureEntra : undefined;
  const mcpResultGate = existsSync(a.mcpResultGate) ? a.mcpResultGate : undefined;
  const lucidTheme = existsSync(a.lucidTheme) ? a.lucidTheme : undefined;
  // P-BRAND.1 (issue #314): the LUCID welcome replaces omp's own welcome box. `LUCID_WELCOME=off` restores
  // omp's default (so we then skip BOTH the welcome -e AND the startup.quiet overlay). The overlay is only
  // passed when the file exists — a missing --config file is a hard error in omp, so absence must fail OPEN.
  const wantWelcome = !/^(off|0|false)$/i.test((env.LUCID_WELCOME ?? "").trim());
  const lucidWelcome = wantWelcome && existsSync(a.lucidWelcome) ? a.lucidWelcome : undefined;
  const quietConfig = wantWelcome && existsSync(a.lucidTuiConfig) ? a.lucidTuiConfig : undefined;
  // P-TUI.1: attach AFTER the fail-closed preflight; --no-engine / LUCID_TUI_ENGINE=0 keeps today's argv and env.
  const att = tuiAttended(env, o.passthru ?? []);
  const want = tuiEngineWanted(env, att.passthru);
  const eng = want.wanted ? await (o.attach ?? attachEngine)({ env, repo: a.repo, gate: a.gate, stderr: err }) : null;
  for (const n of eng?.notices ?? []) err(n);
  if (eng?.secretNotice) err(eng.secretNotice);
  const passthru = o.passthru ? want.passthru : undefined;
  const args = buildTuiArgs({ gate: a.gate, asksage, azureEntra, mcpResultGate, lucidTheme, lucidWelcome, quietConfig, passthru, engineExtensions: eng?.extArgs, cacheConfig: a.cacheConfig, browserApproval: a.browserApproval, appendedPolicy: eng ? MASTER_APPENDED_POLICY : undefined });
  const cwd = o.cwd ?? env.LUCID_WORKSPACE ?? process.cwd();
  const baseSpawn: SpawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);
  // P-TUI.1 Addendum 2: unattended unless asked; the gate then denies what would wait for a person (web_read_gate.ts).
  const mode = { [UNATTENDED_ENV]: att.attended ? "0" : "1" };
  if (!eng) return await execGated({ omp, args, cwd, env: { ...env, ...mode }, spawnFn: baseSpawn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid tui" });

  // A terminate/hangup is forwarded to omp so it never outlives the channel; its exit resolves execGated and the
  // finally detaches. SIGINT (Ctrl-C) already reaches omp through the terminal's process group, so with omp running the
  // launcher only stays alive for it (omp decides whether Ctrl-C ends the session); before omp starts, every one of the
  // three detaches and exits (130, 143, 129).
  // A `lucid` started from an agent's shell inherits that session's engine addresses, its token in them. This terminal has
  // its own from the engine; one it was not given stays absent.
  const own = Object.fromEntries(Object.entries(env).filter(([k]) => !MASTER_ENGINE_ENV.includes(k)));
  let child: SpawnedLike | null = null;
  const spawnFn: SpawnFn = (c, ar, op) => (child = baseSpawn(c, ar, op));
  const onTerm = (sig: NodeJS.Signals) => {
    if (child?.kill) { if (sig !== "SIGINT") child.kill(sig); return; }
    void eng.detach().finally(() => process.exit(sig === "SIGHUP" ? 129 : sig === "SIGINT" ? 130 : 143));
  };
  process.on("SIGINT", onTerm);
  process.on("SIGTERM", onTerm);
  process.on("SIGHUP", onTerm);
  try {
    return await execGated({ omp, args, cwd, env: { ...own, ...eng.env, ...mode }, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid tui" });
  } finally {
    process.off("SIGINT", onTerm);
    process.off("SIGTERM", onTerm);
    process.off("SIGHUP", onTerm);
    await eng.detach();
  }
}

/** P-TUI.1 Addendum 2 (ADR-0868): `lucid tui` is unattended by default; `--attended` (stripped from passthru so omp
 *  never sees it) or LUCID_ATTENDED=1 makes the web gate wait for a person again. */
export function tuiAttended(env: Env, passthru: readonly string[]): { attended: boolean; passthru: string[] } {
  const { found, rest } = takeLauncherFlag(passthru, "--attended");
  return { attended: found || /^(1|on|true)$/i.test((env.LUCID_ATTENDED ?? "").trim()), passthru: rest };
}

export interface RunRpcOpts extends Omit<RunAcpOpts, "isolate"> {
  /** `--mode rpc` and whatever the native host adds (`--resume <id>`). */
  passthru: string[];
}

/**
 * ADR-0724: run a gated omp RPC session over inherited stdio. omp's Chrome side panel asks the browser relay's
 * native host for a session, and the host starts `<its own launcher> --mode rpc`; with LUCID's host that
 * launcher is this file, so the panel's session gets the same fail-closed preflight, gate, MCP result gate,
 * `--config` overlay and appended policy as `lucid acp`. A failed preflight returns 1 and never spawns omp.
 */
export async function runRpc(o: RunRpcOpts): Promise<number> {
  const env = o.env ?? process.env;
  const err = o.stderr ?? ((s) => void process.stderr.write(s));
  const a = assets();
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);
  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid rpc] FAIL-CLOSED: ${pf.reason}\n[lucid rpc] refusing to start: the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }
  const omp = resolveOmp(env, a.repo);
  if (!omp) { err(`[lucid rpc] ${NO_OMP}`); return 1; }
  const args = buildRpcArgs({
    gate: a.gate,
    asksage: existsSync(a.asksage) ? a.asksage : undefined,
    azureEntra: existsSync(a.azureEntra) ? a.azureEntra : undefined,
    acpConfig: existsSync(a.acpConfig) ? a.acpConfig : undefined,
    cacheConfig: existsSync(a.cacheConfig) ? a.cacheConfig : undefined,
    browserApproval: existsSync(a.browserApproval) ? a.browserApproval : undefined,
    mcpResultGate: existsSync(a.mcpResultGate) ? a.mcpResultGate : undefined,
    passthru: o.passthru,
  });
  const cwd = o.cwd ?? process.cwd(); // the native host starts the child in the directory the panel chose
  const spawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);
  return await execGated({ omp, args, cwd, env, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid rpc" });
}

/** The omp modules the native host needs, loaded at run time so `bun build --compile` (compile-lucid) never
 *  bundles omp's relay into the launcher binary. Injectable for tests. */
export interface RelayHostModules {
  declareWorkerHostEntry(): void;
  runNativeHost(): Promise<void>;
}

async function loadRelayHostModules(): Promise<RelayHostModules> {
  const utils = "@oh-my-pi/pi-utils";
  const host = "@oh-my-pi/pi-coding-agent/tools/browser/relay/native-host";
  const [{ declareWorkerHostEntry }, { runNativeHost }] = await Promise.all([import(utils), import(host)]);
  return { declareWorkerHostEntry, runNativeHost };
}

/**
 * ADR-0724: `lucid browser-relay native-host`, the program Chrome starts for omp's native-messaging host
 * (`sh.omp.browser`) when LUCID registered it. It runs omp's own host in this process after the fail-closed
 * preflight. Declaring this file as the worker host entry makes omp's `resolveCliEntryCmd()` name
 * `<bun> <this file>`, so every side-panel session the host starts comes back through `runRpc` gated, never as
 * a bare omp. Returns 1 without serving Chrome when the gate or scanner is unavailable.
 */
export async function runRelayHost(o: { scannerProbe?: () => Promise<PreflightResult>; modules?: RelayHostModules; stderr?: (s: string) => void } = {}): Promise<number> {
  const err = o.stderr ?? ((s) => void process.stderr.write(s));
  const a = assets();
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);
  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid browser-relay] FAIL-CLOSED: ${pf.reason}\n[lucid browser-relay] refusing to serve Chrome: the panel's sessions must be gated.\n`);
    return 1;
  }
  const m = o.modules ?? (await loadRelayHostModules());
  m.declareWorkerHostEntry();
  await m.runNativeHost(); // exits the process itself once Chrome disconnects
  return 0;
}

/** CLI entry. Bare `lucid` (no subcommand — optionally with omp passthru args like an initial prompt,
 *  `--model`, `-p`) starts the gated TUI, exactly like `lucid tui`; `lucid acp [--isolate]` starts the
 *  gated ACP session; `lucid check` runs the fail-closed preflight and exits (a diagnostic the IDE /
 *  installer can use); `-h`/`--help`/`help` prints usage. `deps` is an injection seam for tests. */
export async function main(argv: string[], env: Env = process.env, deps?: { tui?: typeof runTui; acp?: typeof runAcp; rpc?: typeof runRpc; relayHost?: typeof runRelayHost }): Promise<number> {
  const tui = deps?.tui ?? runTui;
  const acp = deps?.acp ?? runAcp;
  const [sub, ...rest] = argv;
  if (sub === "check") {
    const a = assets();
    resolveScannerEnv(process.env, a.repo);
    const pf = await preflight({ gate: a.gate });
    process.stdout.write(pf.ok ? "[lucid check] OK: gate + scanner ready\n" : `[lucid check] FAIL-CLOSED: ${pf.reason}\n`);
    return pf.ok ? 0 : 1;
  }
  if (sub === "agent-firewall") {
    const ci = rest.indexOf("--conn");
    const connId = ci >= 0 ? rest[ci + 1] : undefined;
    if (!connId) { process.stderr.write("usage: lucid agent-firewall --conn <id>\n"); return 2; }
    // Point the scanner at the real on-disk sidecar so the fail-closed gate runs from a standalone launch.
    resolveScannerEnv(process.env, assets().repo);
    await runAgentFirewall(connId); // long-lived: resolves only when the process is signalled to exit
    return 0;
  }
  if (sub === "stats") {
    const json = rest.includes("--json");
    const wantBudgets = rest.includes("--budgets");
    const si = rest.indexOf("--session");
    const sessionArg = si >= 0 ? rest[si + 1] : undefined;
    const stats = sessionStats(sessionArg);
    const budgets = wantBudgets ? rateLimits() : undefined;
    if (json) process.stdout.write(JSON.stringify(wantBudgets ? { session: stats, budgets } : { session: stats }) + "\n");
    else process.stdout.write(formatStats(stats, budgets));
    return 0;
  }
  if (sub === "kb") {
    // Read-only KG viewer data source (P-NVIM.6): list | pages | show | search, over the shared ~/.omp
    // registry the GUI uses. No agent, no tool calls — so no fail-closed preflight (a pure data read).
    // Lazy, COMPUTED import: keeps DuckDB's native bindings out of the compiled launcher (see the note at
    // the top imports). Under bun-run the on-disk module loads in-process; in the COMPILED binary that
    // import can't resolve the repo's bare specifiers (virtualized module graph), so fall back to spawning
    // bun on the same file - the packaged app ships a bundled bun beside the repo (ADR-0225), dev has PATH.
    const kbCli = join(repoRoot(), "tools", "kb_cli.ts");
    try {
      const { pathToFileURL } = await import("node:url");
      const { runKb } = await import(pathToFileURL(kbCli).href);
      const { code, out } = await runKb(rest);
      process.stdout.write(out.endsWith("\n") ? out : `${out}\n`);
      return code;
    } catch {
      const bunBin = [join(repoRoot(), "..", "runtimes", `bun${EXE}`), `bun${EXE}`].find((b) => b === `bun${EXE}` || existsSync(b))!;
      const proc = nodeSpawn(bunBin, [kbCli, ...rest], { stdio: ["ignore", "inherit", "inherit"] });
      return await new Promise<number>((res) => proc.on("close", (c) => res(c ?? 1)));
    }
  }
  if (sub === "hub") {
    // ADR-0803: the terminal hub was removed; say so instead of passing `hub` to omp as a prompt.
    process.stderr.write("lucid: the terminal hub was removed (ADR-0803); use the desktop app or lucid herd.\n");
    return 2;
  }
  if (sub === "job") {
    // P-WAKE.1 (ADR-0483): the one command an OS or cloud scheduler runs. It never starts omp: it wakes an
    // armed job on LUCID's own engine (starting the headless engine when none answers).
    const { runJobCli, attachEngine } = await import("./job_cli.ts");
    return runJobCli(rest, env, { attach: attachEngine });
  }
  if (sub === "herd") {
    // ADR-0541: Herd is an optional add-on; core only launches its INSTALLED client, or says how to
    // install it. Lazy for the hub's reason: nothing Herd-related loads for any other subcommand.
    const { runHerd } = await import("./herd_cli.ts");
    return runHerd(rest, env, repoRoot());
  }
  if (sub === "tui") return tui({ passthru: rest, env });
  if (sub === "acp") return acp({ isolate: rest.includes("--isolate"), env });
  // ADR-0724: the browser relay's native host, and the gated RPC session it starts for omp's Chrome side panel.
  if (sub === "browser-relay" && rest[0] === "native-host") return (deps?.relayHost ?? runRelayHost)();
  if (sub === "--mode" && rest[0] === "rpc") return (deps?.rpc ?? runRpc)({ passthru: argv, env });

  if (sub === "-h" || sub === "--help" || sub === "help") {
    process.stderr.write(
      "usage: lucid [omp args…] | lucid acp [--isolate] | lucid tui [omp args…] | lucid herd [args…] | lucid kb [list|pages|show|search] | lucid stats [--json] | lucid check | lucid agent-firewall --conn <id>\n" +
        "  (default)       Bare `lucid` starts the gated TUI — same as `lucid tui`. Non-subcommand args pass through to omp (initial prompt, --model, -p, …).\n" +
        "  acp             Start the gated Lucid ACP agent (omp + the in-process security gate) for an IDE client.\n" +
        "  tui             Start the gated Lucid agent in omp's native terminal UI (explicit alias of the default).\n" +
        "                  Attaches to the LUCID engine (starting a headless one if none runs) for its engine-backed tools;\n" +
        "                  `--no-engine` or LUCID_TUI_ENGINE=0 starts without the engine.\n" +
        "                  Unattended by default: a website not on the allowed list is refused at once, never asked about;\n" +
        "                  `--attended` or LUCID_ATTENDED=1 asks instead. Allow a site: add it to allowHosts in ~/.omp/lucid-egress.json.\n" +
        "  job wake        Wake an ARMED scheduled job (what an OS task or cloud agent runs): `lucid job wake <jobId> [--trigger <name>]`.\n" +
        "  herd            Herd, the optional free add-on: a hub server that outlives the terminal (Q detaches, `lucid herd` reattaches). Install it in the IDE: Plugins, Free, Herd.\n" +
        "  stats           Print session spend + KV-cache + context metrics (--json for editors; --budgets adds rate limits).\n" +
        "  kb              Browse the knowledge graph(s): list | pages | show <id|slug> | search <query> (--json for editors, --kg <id> to target a KG).\n" +
        "  check           Run the fail-closed preflight (gate + scanner) and exit 0 (ready) / 1 (unavailable).\n" +
        "  agent-firewall  Serve the stdio MCP firewall proxy to a remote ACP agent (hermes/openclaw) — ADR-0147.\n" +
        "  Fail-closed: the TUI and `acp` refuse to start if the gate or scanner sidecar is unavailable.\n",
    );
    return 0;
  }

  // Default subcommand (ADR-0161): everything else IS the gated TUI — `lucid` == `lucid tui`,
  // and any args are omp passthru (`lucid "explain src/auth.ts"`, `lucid --model haiku -p hi`).
  return tui({ passthru: argv, env });
}

if (import.meta.main) {
  main(process.argv.slice(2))
    .then((code) => process.exit(code))
    .catch((e) => { process.stderr.write(`[lucid acp] fatal: ${String(e)}\n`); process.exit(1); });
}
