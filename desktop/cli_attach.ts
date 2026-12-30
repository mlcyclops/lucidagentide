// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-TUI.1 (ADR-0868): a lucid CLI process attaches to the engine as its own channel client. The engine mints a
// channel key (ADR-0544 MAC format), registers it under `cli-<random>` in the same LaneChannels a held lane uses,
// and hands the CLI the master's engine env with every agent token emptied. A client is bound to its pid AND that
// process's start time: once the pid is gone, owned by another user, or reused by a later process, the client is
// forgotten and its MACs are refused. Engine side only; dev.ts owns the route and the auth.
//
// Exports: CLI_CLIENT_PREFIX, CLI_DROPPED_ENV, CliCapabilities, CliAttachDeps, CliAttachReply, CliClients,
// cliAttachRequestOk, ownPidAlive.

import { randomBytes } from "node:crypto";
import { CHANNEL_ENV, mintChannelKey } from "../harness/omp/engine_channel.ts";
import { ENDPOINT_ENV } from "../harness/omp/engine_endpoint.ts";
import { withoutAgentToken } from "./lane_channel.ts";
import { masterEngineEnv } from "./master_extensions.ts";

export const CLI_CLIENT_PREFIX = "cli-";

/** Master env vars a CLI client never gets:
 *  - LUCID_STREAM_BEAT_URL: the beat's speaker is the omp session the engine runs for a lane; the engine runs none
 *    for a CLI client (sessionOf(cli-*) is null), so a beat could never be admitted.
 *  - LUCID_SANDBOX_GRANT_URL: grants widen the GUI master's own sandbox (not a channel route).
 *  - LUCID_WEB_READ_URL: the engine asks about a website on a lane's card or in the main chat. A terminal is neither, so
 *    the engine would refuse every address; the gate reads the same rules itself and asks in the terminal.
 *  - LUCID_TOOL_APPROVAL_URL: the same for a sub-agent's command (P-AUTO.FULL2). Without it omp asks in the terminal.
 *  - LUCID_GIT_URL: the git broker serves a contained agent that has no other git; the CLI's omp runs the user's git. */
export const CLI_DROPPED_ENV: readonly string[] = ["LUCID_STREAM_BEAT_URL", "LUCID_SANDBOX_GRANT_URL", "LUCID_WEB_READ_URL", "LUCID_TOOL_APPROVAL_URL", "LUCID_GIT_URL"];

export interface CliCapabilities { browser: boolean; secretIntake: boolean; creator: boolean; codeGraphAgent: boolean }

export interface CliAttachDeps {
  channels: { register(id: string, key: unknown): void; forget(id: string): void };
  /** True only for a live pid this user may signal (see ownPidAlive). */
  pidAlive: (pid: number) => boolean;
  /** What tells a process apart from a later one with the same pid (lane_holder processStartIdAsync); null:
   *  unreadable. Awaited at attach and in the sweep only, never on a channel request. */
  startId: (pid: number) => Promise<string | null>;
  engineEnv: () => Record<string, string | undefined>;
  endpointFile: () => string | null;
  capabilities: () => CliCapabilities;
  /** Never given the key. */
  audit: (event: "attach" | "detach" | "reaped", clientId: string, pid: number) => void;
  /** Tokens no reply value may contain (the agent and UI tokens); a variable holding one is dropped. */
  secrets?: () => string[];
  /** Called after a client leaves (detach or reaped) and none remain. */
  onEmpty?: () => void;
}

export interface CliAttachReply { clientId: string; env: Record<string, string>; capabilities: CliCapabilities }

/** `process.kill(pid, 0)` succeeds: the pid exists and this user may signal it. EPERM (another user's process) is
 *  not alive for a CLI client, unlike engine discovery's pidAlive. */
export function ownPidAlive(pid: number): boolean {
  try { process.kill(pid, 0); return true; } catch { return false; }
}

interface Client { pid: number; start: string }

export class CliClients {
  readonly #deps: CliAttachDeps;
  readonly #clients = new Map<string, Client>();

  constructor(deps: CliAttachDeps) { this.#deps = deps; }

  get size(): number { return this.#clients.size; }

  async attach(pid: unknown): Promise<CliAttachReply | { error: string; status: 400 | 409 }> {
    if (typeof pid !== "number" || !Number.isInteger(pid) || pid <= 1) return { error: "pid must be an integer above 1", status: 400 };
    if (!this.#deps.pidAlive(pid)) return { error: "pid is not alive", status: 409 };
    const start = await this.#deps.startId(pid);
    if (start === null || !this.#deps.pidAlive(pid)) return { error: "pid start time unreadable", status: 409 };
    const key = mintChannelKey();
    const clientId = CLI_CLIENT_PREFIX + randomBytes(8).toString("hex");
    const secrets = (this.#deps.secrets?.() ?? []).filter((s) => s.length > 0);
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(withoutAgentToken(masterEngineEnv(this.#deps.engineEnv())))) {
      if (v === undefined || CLI_DROPPED_ENV.includes(k) || secrets.some((s) => v.includes(s))) continue;
      env[k] = v;
    }
    env[CHANNEL_ENV] = key;
    env.LUCID_INTERJECT_TARGET = clientId;
    const endpoint = this.#deps.endpointFile();
    if (endpoint) env[ENDPOINT_ENV] = endpoint;
    this.#deps.channels.register(clientId, key);
    this.#clients.set(clientId, { pid, start });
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

  /** Whether `id` is a registered CLI client (by registration, never by its prefix: a lane may be named cli-...). */
  isCli(id: string): boolean { return this.#clients.has(id); }

  /** Request path, cheap: whether client `id`'s pid is still a process this user may signal (kill(pid, 0), no
   *  child process). A gone one is forgotten. A reused pid is caught by sweep(). */
  alive(id: string): boolean {
    const c = this.#clients.get(id);
    if (!c) return false;
    if (this.#deps.pidAlive(c.pid)) return true;
    this.#reap(id, c);
    return false;
  }

  /** Timer path: forget every client whose pid is gone or whose start time changed (a reused pid), or cannot be
   *  read (fail-closed). */
  async sweep(): Promise<void> {
    for (const [id, c] of [...this.#clients]) {
      const ok = this.#deps.pidAlive(c.pid) && (await this.#deps.startId(c.pid)) === c.start;
      if (!ok && this.#clients.get(id) === c) this.#reap(id, c);
    }
  }

  #reap(id: string, c: Client): void {
    this.#forget(id);
    this.#deps.audit("reaped", id, c.pid);
    this.#leftOne();
  }

  #forget(id: string): void { this.#clients.delete(id); this.#deps.channels.forget(id); }
  #leftOne(): void { if (this.#clients.size === 0) this.#deps.onEmpty?.(); }
}

/** Whether a request may reach /api/cli/attach: a browser always sends Origin or Sec-Fetch-* on a cross-site or
 *  same-site fetch; the lucid CLI sends neither. Refused even when the Origin is the engine's own host. */
export function cliAttachRequestOk(req: Request): boolean {
  if (req.headers.has("origin")) return false;
  for (const name of req.headers.keys()) if (name.toLowerCase().startsWith("sec-fetch-")) return false;
  return true;
}
