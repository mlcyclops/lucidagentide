// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
/**
 * P-TUI.1: `lucid tui` attaches to the LUCID engine so the terminal gets the GUI master's engine-backed
 * omp extensions. The engine mints a per-client HMAC lane channel (POST /api/tui/attach); the launcher
 * computes the extension argv locally from the reply's capabilities (the engine never sends paths).
 * Every failure degrades to today's TUI with one stderr line: the gate preflight already ran, so the
 * session stays gated either way (fail-closed on security, fail-soft on extras).
 */
import { existsSync } from "node:fs";
import { join } from "node:path";
import type { AttachedEngine, findEngine } from "./hub_tui.ts";
import { masterExtensionArgs } from "../../desktop/master_extensions.ts";

type Env = Readonly<Record<string, string | undefined>>;

/** `notices`: what the engine's kind turned off (headless: one line naming the browser and request_secret).
 *  `secretNotice`: on a GUI engine, the one line saying request_secret is not in the terminal (ADR-0868 item 5);
 *  null on a headless engine, whose notice already says so. The caller prints both. */
export interface EngineAttach { env: Record<string, string>; extArgs: string[]; notices: string[]; secretNotice: string | null; detach: () => Promise<void> }

interface Capabilities { browser: boolean; secretIntake: boolean; creator: boolean; codeGraphAgent: boolean }

/** `--no-engine` (stripped from passthru so omp never sees it) or LUCID_TUI_ENGINE=0|off|false turn the attach off. */
export function tuiEngineWanted(env: Env, passthru: readonly string[]): { wanted: boolean; passthru: string[] } {
  const { found, rest } = takeLauncherFlag(passthru, "--no-engine");
  const off = /^(0|off|false)$/i.test((env.LUCID_TUI_ENGINE ?? "").trim());
  return { wanted: !off && !found, passthru: rest };
}

/** Remove the launcher's own `flag` from omp's args, only before a `--`: everything after it reaches omp untouched. */
export function takeLauncherFlag(args: readonly string[], flag: string): { found: boolean; rest: string[] } {
  const end = args.indexOf("--");
  const head = end < 0 ? args : args.slice(0, end);
  const kept = head.filter((a) => a !== flag);
  return { found: kept.length !== head.length, rest: end < 0 ? kept : [...kept, ...args.slice(end)] };
}

interface AttachReply { clientId: string; env: Record<string, string>; capabilities: Capabilities }

function parseReply(v: unknown): AttachReply | null {
  if (!v || typeof v !== "object") return null;
  const r = v as Record<string, unknown>;
  if (typeof r.clientId !== "string" || !r.clientId) return null;
  if (!r.env || typeof r.env !== "object" || Array.isArray(r.env)) return null;
  const env: Record<string, string> = {};
  for (const [k, val] of Object.entries(r.env)) {
    if (typeof val !== "string" || !k.startsWith("LUCID_")) return null; // only LUCID_* engine vars, never PATH etc.
    env[k] = val;
  }
  const c = r.capabilities as Record<string, unknown> | undefined;
  if (!c || typeof c !== "object") return null;
  const caps = { browser: c.browser === true, secretIntake: c.secretIntake === true, creator: c.creator === true, codeGraphAgent: c.codeGraphAgent === true };
  return { clientId: r.clientId, env, capabilities: caps };
}

/** Spawn a headless engine with job wake's packaged-safe command (bin/lucid-engine in an install, dev.ts from
 *  source). The hub default `process.execPath dev.ts` is the `lucid` binary itself when compiled: it would
 *  re-enter `lucid tui` and recurse. */
async function spawnHeadless(env: Env): Promise<AttachedEngine | null> {
  const [{ attachOrSpawnEngine }, { wakeEngineSpawn, wakeDataRoot }] = await Promise.all([import("./hub_tui.ts"), import("./job_cli.ts")]);
  const s = wakeEngineSpawn({ execPath: process.execPath, importMetaDir: import.meta.dir, exists: existsSync, platform: process.platform });
  // Rooted at the desktop app's data root when one exists, so its discovery file, settings and lanes are the app's.
  const root = wakeDataRoot(env);
  // LUCID_TUI_SPAWNED: the engine stops itself once no TUI client is left (a killed launcher included, dev.ts).
  return await attachOrSpawnEngine({ ...env, ...(root ? { LUCID_DATA_ROOT: root } : {}), LUCID_TUI_SPAWNED: "1" }, s.cwd, { cmd: [s.cmd, ...s.args], cwd: s.cwd });
}

/** Find (or spawn headless) a verified engine, register this TUI as a channel client, and plan its extensions.
 *  Null on any failure, after one stderr line. A spawned engine is killed by detach(). */
export async function attachEngine(o: {
  env: Env;
  repo: string;
  gate: string;
  pid?: number;
  stderr: (s: string) => void;
  find?: typeof findEngine;
  spawnEngine?: (env: Env) => Promise<AttachedEngine | null>;
  fetchFn?: typeof fetch;
}): Promise<EngineAttach | null> {
  const fail = (reason: string): null => {
    o.stderr(`[lucid tui] engine unavailable (${reason}); starting without engine-backed tools\n`);
    return null;
  };
  const fetchFn = o.fetchFn ?? fetch;
  let attached: AttachedEngine | null;
  try {
    // Lazy, like `lucid hub` and job wake: pi-tui stays out of every launcher path that never attaches.
    // Every discovery root (the desktop app's userData instances, then ~/.omp), as job wake does: a GUI engine
    // publishes under its userData, so searching ~/.omp alone would spawn a second, headless engine.
    const find = o.find ?? (await import("./hub_tui.ts")).findEngine;
    const { wakeDiscoveryDirs } = await import("./job_cli.ts");
    let running = null;
    for (const root of wakeDiscoveryDirs(o.env)) if ((running = await find({ ...o.env, LUCID_DATA_ROOT: root }))) break;
    attached = running ? { engine: running, spawned: false, child: null } : await (o.spawnEngine ?? spawnHeadless)(o.env);
  } catch (e) {
    return fail(`discovery failed: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (!attached) return fail("no engine running and a headless one did not start");
  const killSpawned = () => { if (attached?.spawned) try { attached.child?.kill(); } catch { /* already gone */ } };
  const url = `http://127.0.0.1:${attached.engine.port}/api/tui/attach`;
  const headers = { "content-type": "application/json", "x-lucid-token": attached.engine.token };

  let reply: AttachReply | null;
  try {
    const res = await fetchFn(url, { method: "POST", headers, body: JSON.stringify({ pid: o.pid ?? process.pid }), signal: AbortSignal.timeout(5000) });
    if (!res.ok) { killSpawned(); return fail(`attach refused: HTTP ${res.status}`); }
    reply = parseReply(await res.json());
  } catch (e) {
    killSpawned();
    return fail(`attach failed: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (!reply) { killSpawned(); return fail("malformed attach reply"); }

  const { clientId, env, capabilities: caps } = reply;
  const plan = masterExtensionArgs({
    gate: o.gate,
    surface: "tui",
    hasMain: caps.browser,
    creator: caps.creator,
    codeGraphAgent: caps.codeGraphAgent,
    asset: (f) => join(o.repo, "harness", "omp", f),
  });
  const notices = caps.browser ? [] : ["[lucid tui] engine is headless: browser and request_secret tools are off\n"];
  const secretNotice = caps.browser ? "[lucid tui] request_secret is off in the terminal: its dialog shows only in a desktop chat turn\n" : null;

  let detached = false;
  const detach = async () => {
    if (detached) return;
    detached = true;
    // A spawned engine is killed only when this was its last client: another TUI may share it. Otherwise (or when
    // the engine did not answer) the engine stops itself once its last client is gone (LUCID_TUI_SPAWNED, dev.ts).
    let remaining: unknown = null;
    try {
      const res = await fetchFn(url, { method: "DELETE", headers, body: JSON.stringify({ clientId }), signal: AbortSignal.timeout(3000) });
      if (res.ok) remaining = ((await res.json().catch(() => null)) as { remaining?: unknown } | null)?.remaining;
    } catch { /* engine gone: its dead-pid sweep forgets the client */ }
    if (remaining === 0) killSpawned();
  };
  return { env, extArgs: plan.args, notices, secretNotice, detach };
}
