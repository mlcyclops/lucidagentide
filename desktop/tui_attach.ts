// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-TUI.1 (ADR-0868): a `lucid tui` process attaches to the engine as its own channel client. The engine mints a
// channel key (ADR-0544 MAC format), registers it under `tui-<random>` in the same LaneChannels a held lane uses,
// and hands the TUI the master's engine env with every agent token emptied. A client is bound to its pid AND that
// process's start time: once the pid is gone, owned by another user, or reused by a later process, the client is
// forgotten and its MACs are refused. Engine side only; dev.ts owns the route and the auth.
//
// Exports: TUI_CLIENT_PREFIX, TUI_DROPPED_ENV, TuiCapabilities, TuiAttachDeps, TuiAttachReply, TuiClients,
// tuiAttachRequestOk, ownPidAlive.

import { randomBytes } from "node:crypto";
import { CHANNEL_ENV, mintChannelKey } from "../harness/omp/engine_channel.ts";
import { ENDPOINT_ENV } from "../harness/omp/engine_endpoint.ts";
import { withoutAgentToken } from "./lane_channel.ts";
import { masterEngineEnv } from "./master_extensions.ts";

export const TUI_CLIENT_PREFIX = "tui-";

/** Master env vars a TUI never gets:
 *  - LUCID_STREAM_BEAT_URL: the beat's speaker is the omp session the engine runs for a lane; the engine runs none
 *    for a TUI (sessionOf(tui-*) is null), so a beat could never be admitted.
 *  - LUCID_SANDBOX_GRANT_URL: grants widen the GUI master's own sandbox (not a channel route).
 *  - LUCID_GIT_URL: the git broker serves a contained agent that has no other git; a TUI omp runs the user's git. */
export const TUI_DROPPED_ENV: readonly string[] = ["LUCID_STREAM_BEAT_URL", "LUCID_SANDBOX_GRANT_URL", "LUCID_GIT_URL"];

export interface TuiCapabilities { browser: boolean; secretIntake: boolean; creator: boolean; codeGraphAgent: boolean }

export interface TuiAttachDeps {
  channels: { register(id: string, key: unknown): void; forget(id: string): void };
  /** True only for a live pid this user may signal (see ownPidAlive). */
  pidAlive: (pid: number) => boolean;
  /** What tells a process apart from a later one with the same pid (lane_holder processStartId); null: unreadable. */
  startId: (pid: number) => string | null;
  engineEnv: () => Record<string, string | undefined>;
  endpointFile: () => string | null;
  capabilities: () => TuiCapabilities;
  /** Never given the key. */
  audit: (event: "attach" | "detach" | "reaped", clientId: string, pid: number) => void;
  /** Tokens no reply value may contain (the agent and UI tokens); a variable holding one is dropped. */
  secrets?: () => string[];
  /** Called after a client leaves (detach or reaped) and none remain. */
  onEmpty?: () => void;
}

export interface TuiAttachReply { clientId: string; env: Record<string, string>; capabilities: TuiCapabilities }

/** How often a client's start time is read again (darwin reads it with `ps`); kill(pid, 0) runs on every check. */
const START_RECHECK_MS = 5_000;

/** `process.kill(pid, 0)` succeeds: the pid exists and this user may signal it. EPERM (another user's process) is
 *  not alive for a TUI client, unlike engine discovery's pidAlive. */
export function ownPidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch { return false; }
}

interface Client { pid: number; start: string; checkedAt: number }

export class TuiClients {
  readonly #deps: TuiAttachDeps;
  readonly #clients = new Map<string, Client>();

  constructor(deps: TuiAttachDeps) { this.#deps = deps; }

  get size(): number { return this.#clients.size; }

  attach(pid: unknown, now: number = Date.now()): TuiAttachReply | { error: string; status: 400 | 409 } {
    if (typeof pid !== "number" || !Number.isInteger(pid) || pid <= 1) return { error: "pid must be an integer above 1", status: 400 };
    if (!this.#deps.pidAlive(pid)) return { error: "pid is not alive", status: 409 };
    const start = this.#deps.startId(pid);
    if (start === null) return { error: "pid start time unreadable", status: 409 };
    const key = mintChannelKey();
    const clientId = TUI_CLIENT_PREFIX + randomBytes(8).toString("hex");
    const secrets = (this.#deps.secrets?.() ?? []).filter((s) => s.length > 0);
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(withoutAgentToken(masterEngineEnv(this.#deps.engineEnv())))) {
      if (v === undefined || TUI_DROPPED_ENV.includes(k) || secrets.some((s) => v.includes(s))) continue;
      env[k] = v;
    }
    env[CHANNEL_ENV] = key;
    env.LUCID_INTERJECT_TARGET = clientId;
    const endpoint = this.#deps.endpointFile();
    if (endpoint) env[ENDPOINT_ENV] = endpoint;
    this.#deps.channels.register(clientId, key);
    this.#clients.set(clientId, { pid, start, checkedAt: now });
    this.#deps.audit("attach", clientId, pid);
    return { clientId, env, capabilities: this.#deps.capabilities() };
  }

  detach(clientId: unknown): boolean {
    if (typeof clientId !== "string") return false;
    const c = this.#clients.get(clientId);
    if (!c) return false;
    this.#forget(clientId);
    this.#deps.audit("detach", clientId, c.pid);
    this.#leftOne();
    return true;
  }

  /** Whether `id` is a registered TUI client (by registration, never by its prefix: a lane may be named tui-...). */
  isTui(id: string): boolean { return this.#clients.has(id); }

  /** Whether client `id` still runs as the process that attached; a dead or replaced one is forgotten. */
  alive(id: string, now: number = Date.now()): boolean {
    const c = this.#clients.get(id);
    if (!c) return false;
    let ok = this.#deps.pidAlive(c.pid);
    if (ok && now - c.checkedAt >= START_RECHECK_MS) {
      ok = this.#deps.startId(c.pid) === c.start;
      c.checkedAt = now;
    }
    if (ok) return true;
    this.#forget(id);
    this.#deps.audit("reaped", id, c.pid);
    this.#leftOne();
    return false;
  }

  sweep(now: number = Date.now()): void { for (const id of [...this.#clients.keys()]) this.alive(id, now + START_RECHECK_MS); } // the sweep always rereads the start time

  #forget(id: string): void { this.#clients.delete(id); this.#deps.channels.forget(id); }
  #leftOne(): void { if (this.#clients.size === 0) this.#deps.onEmpty?.(); }
}

/** Whether a request may reach /api/tui/attach: a browser always sends Origin or Sec-Fetch-* on a cross-site or
 *  same-site fetch; the TUI (Bun fetch) sends neither. Refused even when the Origin is the engine's own host. */
export function tuiAttachRequestOk(req: Request): boolean {
  if (req.headers.has("origin")) return false;
  for (const name of req.headers.keys()) if (name.toLowerCase().startsWith("sec-fetch-")) return false;
  return true;
}
