// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
/**
 * P-TUI.1: `lucid tui` attaches to the LUCID engine so the terminal gets the GUI master's engine-backed
 * omp extensions. The engine mints a per-client HMAC lane channel (POST /api/tui/attach); the launcher
 * picks the session's extensions locally from the reply's capabilities (the engine never sends paths).
 * Every failure degrades to today's TUI with one stderr line: the gate preflight already ran, so the
 * session stays gated either way (fail-closed on security, fail-soft on extras).
 */
import { existsSync } from "node:fs";
import type { AttachedEngine, findEngine } from "./hub_tui.ts";
import { cliMasterSession } from "../../desktop/master_extensions.ts";
import type { SessionStart } from "./omp_start.ts";

type Env = Readonly<Record<string, string | undefined>>;

/** `notices`: what the engine's kind turned off (headless: one line naming the browser and request_secret).
 *  `secretNotice`: on a GUI engine, the one line saying request_secret is not in the terminal (ADR-0868 item 5);
 *  null on a headless engine, whose notice already says so. The caller prints both.
 *  `session`: the extensions omp_start.ts sessionArgs loads for this TUI (the GUI master's, minus the TUI exclusions). */
export type EngineSession = Pick<SessionStart, "protects" | "convenience">;
export interface EngineAttach { env: Record<string, string>; session: EngineSession; notices: string[]; secretNotice: string | null; detach: () => Promise<void> }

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
  const [{ findEngine }, { wakeEngineSpawn, wakeDataRoot }] = await Promise.all([import("./hub_tui.ts"), import("./job_cli.ts")]);
  const s = wakeEngineSpawn({ execPath: process.execPath, importMetaDir: import.meta.dir, exists: existsSync, platform: process.platform });
  // Rooted at the desktop app's data root when one exists, so its discovery file, settings and lanes are the app's.
  const root = wakeDataRoot(env);
  // LUCID_TUI_SPAWNED: the engine stops itself once no TUI client is left (a killed launcher included, dev.ts).
  // PORT=0: an ephemeral port (ADR-0538). The fixed default port is usually the desktop app's own engine, which is
  // why there is no engine to attach to, and a second engine on it exits at once (port busy).
  const spawnEnv = { ...env, ...(root ? { LUCID_DATA_ROOT: root } : {}), LUCID_TUI_SPAWNED: "1", PORT: "0" };
  const child = Bun.spawn([s.cmd, ...s.args], { cwd: s.cwd, env: spawnEnv, stdin: "ignore", stdout: "ignore", stderr: "pipe" });
  // The engine's own last words, for the one-line notice when it does not come up.
  let tail = "";
  void (async () => { for await (const chunk of child.stderr) tail = (tail + Buffer.from(chunk).toString()).slice(-4000); })().catch(() => {});
  const lastLine = (): string => tail.trim().split("\n").filter((l) => l.trim()).pop()?.trim().slice(0, 300) ?? "";
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    const engine = await findEngine(spawnEnv);
    if (engine && engine.pid === child.pid) return { engine, spawned: true, child };
    if (child.exitCode !== null) throw new Error(`the headless engine exited (code ${child.exitCode})${lastLine() ? `: ${lastLine()}` : ""}`);
    await Bun.sleep(250); // polling its discovery file: there is no event to await
  }
  try { child.kill(); } catch { /* already gone */ }
  throw new Error(`the headless engine did not come up within 45 s${lastLine() ? `: ${lastLine()}` : ""}`);
}

/** Find (or spawn headless) a verified engine, register this TUI as a channel client, and plan its extensions.
 *  Null on any failure, after one stderr line. A spawned engine is killed by detach(). */
export async function attachEngine(o: {
  env: Env;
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
    return fail(e instanceof Error ? e.message : String(e));
  }
  if (!attached) return fail("no engine running and a headless one did not start");
  const killSpawned = () => { if (attached?.spawned) try { attached.child?.kill(); } catch { /* already gone */ } };
  let url = `http://127.0.0.1:${attached.engine.port}/api/tui/attach`;
  let headers: Record<string, string> = { "content-type": "application/json", "x-lucid-token": attached.engine.token };

  let reply: AttachReply | null;
  try {
    const post = (u: string, h: Record<string, string>) =>
      fetchFn(u, { method: "POST", headers: h, body: JSON.stringify({ pid: o.pid ?? process.pid }), signal: AbortSignal.timeout(5000) });
    let res = await post(url, headers);
    // A running engine without the attach route (an older install, e.g. a desktop app from before P-TUI.1) answers
    // 404: start our own headless engine instead of going without engine-backed tools. Any other refusal stands.
    if (res.status === 404 && !attached.spawned) {
      const own = await (o.spawnEngine ?? spawnHeadless)(o.env);
      if (!own) return fail("the running engine has no attach route and a headless one did not start");
      attached = own;
      url = `http://127.0.0.1:${own.engine.port}/api/tui/attach`;
      headers = { "content-type": "application/json", "x-lucid-token": own.engine.token };
      res = await post(url, headers);
    }
    if (!res.ok) { killSpawned(); return fail(`attach refused: HTTP ${res.status}`); }
    reply = parseReply(await res.json());
  } catch (e) {
    killSpawned();
    return fail(`attach failed: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (!reply) { killSpawned(); return fail("malformed attach reply"); }

  const { clientId, env, capabilities: caps } = reply;
  const plan = cliMasterSession({ hasMain: caps.browser, creator: caps.creator, codeGraph: caps.codeGraphAgent });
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
  return { env, session: { protects: plan.protects, convenience: plan.convenience }, notices, secretNotice, detach };
}
