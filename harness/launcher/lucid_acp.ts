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

import { launchDir } from "./launch_env.ts"; // stays first
import { spawn as nodeSpawn, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import type { Readable, Writable } from "node:stream";
import { fileURLToPath } from "node:url";
import { homedir } from "node:os";
import { setProjectDir } from "@oh-my-pi/pi-utils";
import { BUILD_POLICY, DELEGATION_POLICY } from "../prompt/assembler.ts";
import { ScannerClient, ScanUnavailableError } from "../security/scanner_client.ts";
import { resolveScannerEnv } from "../security/scanner_env.ts";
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
import { judgeOmp, TESTED_OMP, versionOfPackage } from "../../desktop/omp_version.ts"; // P-GATE.2 (ADR-0853)
import { protectionRefusal, REPAIR } from "../omp/protection_refusal.ts";
import { findLeftOut, LeftOutMemory, leftOutNote } from "./left_out.ts";
import { installedFolders, lastConfigs, sessionArgs, type SessionStart as Session, TERMINAL_SESSION } from "./omp_start.ts";
import { gateStart } from "./start_gate.ts";
import { SessionStart } from "../../desktop/session_start.ts";
import { inWorkspace, lucidStart, startEnv } from "../../desktop/start_folder.ts"; // P-SEC.STARTFOLDER1 (ADR-0858)
import { bunFlags, flagStartsOf, lucidOmpCandidates, nodeProbeVerdict, OMP_PROBE_TIMEOUT_MS, ompSessionLaunch, type OmpVerdict, resolveOmpBin } from "../../desktop/omp_bin.ts"; // ADR-0838
import { ISOLATE_REFUSAL } from "./ide_client.ts";

setProjectDir(launchDir); // the imports are loaded: back to the user's folder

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

export interface LaunchAssets {
  repo: string;
  /** The security gate omp extension: MANDATORY (its absence is fail-closed). */
  gate: string;
  /** The `startup.quiet` config overlay that suppresses omp's own welcome box for the gated TUI. */
  lucidTuiConfig: string;
  /** The settings overlay every ACP and RPC session gets (ADR-0028). */
  acpConfig: string;
}

export function assets(repo: string = repoRoot()): LaunchAssets {
  const omp = (f: string) => join(repo, "harness", "omp", f);
  return { repo, gate: omp("security_extension.ts"), acpConfig: omp("acp_config.yml"), lucidTuiConfig: omp("lucid_tui.config.yml") };
}

/** One omp, for the launcher: did it run, and was LUCID tested with its version (P-GATE.2, ADR-0853)? The script of an
 *  npm package has its version beside it; any other program is asked. */
function probeOmp(omp: string, env: Env): OmpVerdict {
  const own = versionOfPackage(omp);
  if (own !== null) return TESTED_OMP.includes(own) ? true : { untested: own };
  const r = spawnSync(omp, ["--version"], { ...lucidStart(env), encoding: "utf8", timeout: OMP_PROBE_TIMEOUT_MS, windowsHide: true });
  return judgeOmp(omp, nodeProbeVerdict(r), r.stdout ?? "");
}

/** The omp to start: the app's candidates in the app's order (omp_bin.ts): the one LUCID_OMP_BIN names, the bundled copy,
 *  the user's bun bin, the omp on PATH by its absolute path. The first that runs and is a tested version is taken, and
 *  `say` gets one line that names each untested one before it. Null when no candidate is a file; throws, with the text
 *  for the user, when none of those that are may be started. Never the bare `omp`, which Windows looks up in the working
 *  folder first (P-SEC.SPAWNPATH1, ADR-0833), and the launcher's working folder is usually the project the agent writes to. */
export function launcherOmp(env: Env = process.env, repo: string = repoRoot(), say: (s: string) => void = () => {}, home: string = homedir()): string | null {
  const r = resolveOmpBin(lucidOmpCandidates(env, repo, home), (c) => probeOmp(c, env));
  if (r.proven || r.indeterminate) {
    if (r.untested) say(`[lucid] LUCID was not tested with ${r.untested.map((u) => `omp ${u.version} (${u.bin})`).join(" or ")}, and runs ${r.bin}\n`);
    return r.bin;
  }
  if (r.refusal) throw new Error(r.refusal);
  const there = r.rejected.find((c) => existsSync(c));
  if (there === undefined) return null;
  throw new Error(`LUCID did not start its agent: ${there} did not run. ${REPAIR}`);
}

/** The Bun that runs omp (ADR-0838): LUCID_BUN_BIN, else the install's bundled runtime beside the repo (the compiled
 *  launcher), else the Bun running this launcher; undefined when there is none (omp then starts through its shim). */
export function launcherBun(env: Env = process.env, repo: string = repoRoot()): string | undefined {
  if (env.LUCID_BUN_BIN) return env.LUCID_BUN_BIN;
  const bundled = join(repo, "..", "runtimes", `bun${EXE}`);
  if (existsSync(bundled)) return bundled;
  return /^bun(\.exe)?$/i.test(basename(process.execPath)) ? process.execPath : undefined;
}

const NO_OMP = `omp is not installed (LUCID looked at LUCID_OMP_BIN, the bundled copy, ~/.bun/bin and the folders on PATH). Install it with: bun add -g @oh-my-pi/pi-coding-agent@${TESTED_OMP[0]}\n`;

/** The appended policy, byte-identical to acp_backend.ts:124 (DELEGATION then BUILD). Reproducing
 *  these bytes exactly keeps the cache prefix stable across the desktop shell and the IDE (inv. #6). */
export const APPENDED_POLICY = `${DELEGATION_POLICY}\n\n${BUILD_POLICY}`;

function refuse(err: (s: string) => void, label: string, e: unknown): number {
  err(`[${label}] FAIL-CLOSED: ${e instanceof Error ? e.message : String(e)}\n`);
  return 1;
}

/** Say once per set of files which program code for omp this session does not use. The search runs beside the start,
 *  which waits a moment for it at most: a note that is not ready comes the next time. */
function leftOutTeller(cwd: string, err: (s: string) => void, label: string): () => Promise<void> {
  let open = true;
  const told = (async () => {
    const memory = new LeftOutMemory();
    const items = await findLeftOut(cwd);
    if (!open || !(await memory.isNew(items)) || !open) return;
    err(`[${label}] ${leftOutNote(items)}\n`);
    await memory.told(items);
  })().catch(() => {});
  return async () => { await Promise.race([told, Bun.sleep(250)]); open = false; };
}

/** Assemble the omp argv for the gated ACP session: the extensions and settings of sessionArgs (gate first), then the
 *  policy. The same acp_config overlay the desktop gives every omp child (acp_backend ompConfigs): approval prompts
 *  for egress/exec tools, the replace edit mode, and omp's `ask` tool off (P-ASK.1, ADR-0523). A missing --config file
 *  is a hard error in omp, so an overlay goes in only when it is on disk. */
export function buildAcpArgs(o: { repo: string; workspace?: string }): string[] {
  return ["acp", ...sessionArgs(acpSession(o)), "--append-system-prompt", APPENDED_POLICY];
}

/** ADR-0724: the omp argv for a gated RPC session, the session omp's Chrome side panel starts through the
 *  browser relay's native host (`<launcher> --mode rpc [--resume <id>]`). The ACP session's gate, extensions,
 *  `--config` overlay and appended policy, without the `acp` subcommand; `passthru` carries `--mode rpc` and
 *  what the native host adds. No TUI-only extension: their output would corrupt the RPC stream. */
export function buildRpcArgs(o: { repo: string; workspace?: string; passthru: readonly string[] }): string[] {
  const session = acpSession({ ...o, userConfigs: userConfigs(o.passthru) });
  return [...sessionArgs(session), "--append-system-prompt", APPENDED_POLICY, ...withLastConfigs(o.passthru, session)];
}

function acpSession(o: { repo: string; workspace?: string; userConfigs?: string[] }): Session {
  const { acpConfig } = assets(o.repo);
  return { ...TERMINAL_SESSION, repo: o.repo, workspace: o.workspace ?? process.cwd(), userConfigs: o.userConfigs, configs: existsSync(acpConfig) ? [acpConfig] : [] };
}

/** omp's options that name an extension. */
const EXTENSION_FLAG = /^(?:-e|--extension|--hook|--trusted-extension)(?:=|$)/;
/** omp's options without a value that a `--` can follow. After any other option omp reads the `--` as its value. */
const NO_VALUE = /^(?:-p|--print|-c|--continue|--yolo|--auto-approve|--no-[a-z-]+)$/;
/** Where omp stops reading options in the user's arguments: at `--`, or at the end. */
function passthruEnd(args: readonly string[]): number {
  const i = args.findIndex((a, at) => a === "--" && !(args[at - 1]?.startsWith("-") && !args[at - 1]!.includes("=") && !NO_VALUE.test(args[at - 1]!)));
  return i < 0 ? args.length : i;
}

/** The settings files the user's arguments name. */
function userConfigs(passthru: readonly string[]): string[] {
  return passthru.slice(0, passthruEnd(passthru)).flatMap((a, i, all) => (all[i - 1] === "--config" ? [a] : a.startsWith("--config=") ? [a.slice("--config=".length)] : []));
}

/** The approval mode the user's arguments name, if any. */
function approvalMode(passthru: readonly string[]): string | undefined {
  const args = passthru.slice(0, passthruEnd(passthru));
  if (args.some((a) => a === "--yolo" || a === "--auto-approve")) return "yolo";
  return args.flatMap((a, i) => (args[i - 1] === "--approval-mode" ? [a] : a.startsWith("--approval-mode=") ? [a.slice("--approval-mode=".length)] : [])).at(-1);
}

/** The user's arguments, with LUCID's last settings files again after the user's own: the last file wins. */
function withLastConfigs(passthru: readonly string[], session: Session): string[] {
  if (!session.userConfigs?.length) return [...passthru];
  const end = passthruEnd(passthru);
  return [...passthru.slice(0, end), ...lastConfigs(session), ...passthru.slice(end)];
}

/** Refuse a user's option that names an extension: LUCID loads only its own. */
function refusedOption(passthru: readonly string[], err: (s: string) => void, label: string): boolean {
  const foreign = passthru.slice(0, passthruEnd(passthru)).find((x) => EXTENSION_FLAG.test(x));
  if (foreign) err(`[${label}] LUCID loads only its own extensions, so it does not take ${foreign.split("=")[0]}. In omp itself the option works as before.\n`);
  return foreign !== undefined;
}

/** Assemble the omp argv for the gated INTERACTIVE terminal session. The same protecting extensions + byte-identical
 *  appended policy as `buildAcpArgs`, plus LUCID's look (P-THEME.1, P-BRAND.1), but WITHOUT the `acp` subcommand, so omp
 *  runs its native TUI. User passthru args come last (omp reads them as flags + the initial prompt); when they name
 *  settings files, LUCID's session settings follow them, because the last file wins. */
export function buildTuiArgs(o: { repo: string; workspace?: string; welcome?: boolean; passthru?: readonly string[] }): string[] {
  const { lucidTuiConfig } = assets(o.repo);
  const passthru = o.passthru ?? [];
  const session: Session = {
    ...TERMINAL_SESSION,
    repo: o.repo,
    workspace: o.workspace ?? process.cwd(),
    // The terminal has no command policy of LUCID's: omp asks as the user set it, and not at all after --yolo.
    asks: "as set",
    convenience: [...TERMINAL_SESSION.convenience, "token_speed_extension", "lucid_theme_extension", ...(o.welcome ? ["lucid_welcome_extension"] : [])],
    configs: o.welcome && existsSync(lucidTuiConfig) ? [lucidTuiConfig] : [],
    userConfigs: userConfigs(passthru),
    mode: approvalMode(passthru),
  };
  return [...sessionArgs(session), "--append-system-prompt", APPENDED_POLICY, ...withLastConfigs(passthru, session)];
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
  if (!existsSync(o.gate)) return { ok: false, reason: protectionRefusal([basename(o.gate)]) };
  const scan = await (o.scannerProbe ?? probeScanner)();
  if (!scan.ok) return { ok: false, reason: `scanner sidecar unreachable: ${scan.reason ?? "unknown"}` };
  return { ok: true };
}

interface SpawnedLike { on(ev: "exit" | "error", cb: (arg: any) => void): void; stdin?: Writable | null; stdout?: Readable | null; stderr?: Readable | null; kill?(): void }
export type SpawnFn = (cmd: string, args: string[], opts: { cwd: string; stdio: "inherit" | ["pipe", "pipe", "pipe"]; env: Env }) => SpawnedLike;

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
  /** Injectable for tests; defaults to this process's own stdin and stdout, where the client speaks. */
  client?: { stdin?: Readable; stdout?: Writable };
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

/** Spawn the gated omp; resolve the child's exit code (127 on spawn error). The single spawn path shared by
 *  `lucid acp` and the browser panel's session (`client`: their prompts wait for omp's report, start_gate.ts) and
 *  `lucid tui` (native terminal, inherited stdio), so every surface has the same fail-closed launch. */
async function execGated(o: { client?: { stdin?: Readable; stdout?: Writable }; omp: string; args: string[]; cwd: string; env: Env; spawnFn: SpawnFn; sandbox: BackendResolution; proxyStart?: ProxyStartFn; err: (s: string) => void; label: string }): Promise<number> {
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
  // P-SEC.STARTFOLDER1 (ADR-0858): omp starts on LUCID's Bun (ADR-0838) in LUCID's start folder and goes to the project by --cwd.
  let start: ReturnType<typeof lucidStart>;
  let argv: string[], installRoots: string[];
  try {
    start = lucidStart(o.env);
    argv = [...ompSessionLaunch(o.omp, resolve(o.cwd), o.env, launcherBun(o.env)), ...inWorkspace(o.args, o.cwd)];
    installRoots = installedFolders(repoRoot(), o.env.LUCID_BUN_BIN);
  } catch (e) { o.err(`[${o.label}] ${e instanceof Error ? e.message : String(e)}\n`); return 1; }
  const d = wrapForProfile({ argv, caps: profileCaps, ctx: { workspace: resolve(o.cwd), proxy, startFolder: start.cwd, installRoots }, resolution: o.sandbox });
  if (d.action === "refuse") {
    o.err(`[${o.label}] FAIL-CLOSED: ${d.reason}\n[${o.label}] refusing to start — exec must be runtime-isolated under this org's policy (ADR-0157).\n`);
    return Promise.resolve(1);
  }
  if (d.disclosed) o.err(`[${o.label}] ${sandboxDisclosure()}\n`);
  const starts = o.client ? SessionStart.of(o.args) : null;
  const child = o.spawnFn(d.plan.cmd, d.plan.args, { cwd: start.cwd, stdio: starts ? ["pipe", "pipe", "pipe"] : "inherit", env: { ...start.env, ...d.plan.env, ...starts?.env } });
  let refused = false;
  const { stdin, stdout, stderr } = child;
  const ended = starts && stdin && stdout && stderr
    ? gateStart({ stdin, stdout, stderr, kill: () => { refused = true; child.kill?.(); } }, { stdin: o.client?.stdin ?? process.stdin, stdout: o.client?.stdout ?? process.stdout, err: o.err }, starts)
    : async () => {};
  return new Promise<number>((resolve) => {
    child.on("exit", (code: number | null) => { void ended().then(() => resolve(refused ? 1 : code ?? 0)); });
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

  if (o.isolate) {
    err(`[lucid acp] ${ISOLATE_REFUSAL} Start it without --isolate.\n`);
    return 2;
  }
  // Real path only (tests inject scannerProbe): point the scanner at the on-disk sidecar + interpreter
  // so the fail-closed probe can actually run from a standalone/compiled launch. The omp child inherits it.
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);
  const cwd = o.cwd ?? env.LUCID_WORKSPACE ?? process.cwd();
  const tellLeftOut = o.scannerProbe ? null : leftOutTeller(cwd, err, "lucid acp"); // the real path only, like the scanner

  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid acp] FAIL-CLOSED: ${pf.reason}\n[lucid acp] refusing to start — the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }

  let omp: string | null, args: string[];
  try { omp = launcherOmp(env, a.repo, err); args = buildAcpArgs({ repo: a.repo, workspace: cwd }); } catch (e) { return refuse(err, "lucid acp", e); }
  if (!omp) { err(`[lucid acp] ${NO_OMP}`); return 1; }
  const spawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);
  await tellLeftOut?.();

  return await execGated({ omp, args, cwd, env, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid acp", client: o.client ?? {} });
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

  if (refusedOption(o.passthru ?? [], err, "lucid tui")) return 2;
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);
  const cwd = o.cwd ?? env.LUCID_WORKSPACE ?? process.cwd();
  const tellLeftOut = o.scannerProbe ? null : leftOutTeller(cwd, err, "lucid tui"); // the real path only, like the scanner

  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid tui] FAIL-CLOSED: ${pf.reason}\n[lucid tui] refusing to start — the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }

  // P-BRAND.1 (issue #314): the LUCID welcome replaces omp's own welcome box. `LUCID_WELCOME=off` restores
  // omp's default (so we then skip BOTH the welcome extension AND the startup.quiet overlay).
  const welcome = !/^(off|0|false)$/i.test((env.LUCID_WELCOME ?? "").trim());
  let omp: string | null, args: string[];
  try { omp = launcherOmp(env, a.repo, err); args = buildTuiArgs({ repo: a.repo, workspace: cwd, welcome, passthru: o.passthru }); } catch (e) { return refuse(err, "lucid tui", e); }
  if (!omp) { err(`[lucid tui] ${NO_OMP}`); return 1; }
  const spawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);
  await tellLeftOut?.();

  return await execGated({ omp, args, cwd, env, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid tui" });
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
  if (refusedOption(o.passthru, err, "lucid rpc")) return 2;
  if (!o.scannerProbe) resolveScannerEnv(process.env, a.repo);
  const cwd = o.cwd ?? process.cwd(); // the native host starts the child in the directory the panel chose
  const tellLeftOut = o.scannerProbe ? null : leftOutTeller(cwd, err, "lucid rpc"); // the real path only, like the scanner
  const pf = await preflight({ gate: a.gate, scannerProbe: o.scannerProbe });
  if (!pf.ok) {
    err(`[lucid rpc] FAIL-CLOSED: ${pf.reason}\n[lucid rpc] refusing to start: the Lucid security gate must be loaded (never an ungated agent).\n`);
    return 1;
  }
  let omp: string | null, args: string[];
  try { omp = launcherOmp(env, a.repo, err); args = buildRpcArgs({ repo: a.repo, workspace: cwd, passthru: o.passthru }); } catch (e) { return refuse(err, "lucid rpc", e); }
  if (!omp) { err(`[lucid rpc] ${NO_OMP}`); return 1; }
  const spawnFn = o.spawnFn ?? ((c, ar, op) => nodeSpawn(c, ar, op as never) as unknown as SpawnedLike);
  await tellLeftOut?.();
  return await execGated({ omp, args, cwd, env, spawnFn, sandbox: o.sandbox ?? liveSandboxResolution(), proxyStart: o.proxyStart, err, label: "lucid rpc", client: o.client ?? {} });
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
  flagStartsOf(fileURLToPath(import.meta.url), bunFlags()); // P-SEC.STARTFOLDER1 (ADR-0858): the host starts this file in the panel's folder
  await m.runNativeHost(); // exits the process itself once Chrome disconnects
  return 0;
}

/** CLI entry. Bare `lucid` (no subcommand — optionally with omp passthru args like an initial prompt,
 *  `--model`, `-p`) starts the gated TUI, exactly like `lucid tui`; `lucid acp` starts the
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
      const proc = nodeSpawn(bunBin, [...bunFlags(), "--preload", join(repoRoot(), "harness", "omp", "dotenv_read.ts"), kbCli, ...rest], { env: startEnv(), stdio: ["ignore", "inherit", "inherit"] });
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
  if (sub === "acp") return acp({ isolate: rest.some((a) => /^--isolate(?:=|$)/.test(a)), env });
  // ADR-0724: the browser relay's native host, and the gated RPC session it starts for omp's Chrome side panel.
  if (sub === "browser-relay" && rest[0] === "native-host") return (deps?.relayHost ?? runRelayHost)();
  if (sub === "--mode" && rest[0] === "rpc") return (deps?.rpc ?? runRpc)({ passthru: argv, env });

  if (sub === "-h" || sub === "--help" || sub === "help") {
    process.stderr.write(
      "usage: lucid [omp args…] | lucid acp | lucid tui [omp args…] | lucid herd [args…] | lucid kb [list|pages|show|search] | lucid stats [--json] | lucid check | lucid agent-firewall --conn <id>\n" +
        "  (default)       Bare `lucid` starts the gated TUI — same as `lucid tui`. Non-subcommand args pass through to omp (initial prompt, --model, -p, …).\n" +
        "  acp             Start the gated Lucid ACP agent (omp + the in-process security gate) for an IDE client.\n" +
        "  tui             Start the gated Lucid agent in omp's native terminal UI (explicit alias of the default).\n" +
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
