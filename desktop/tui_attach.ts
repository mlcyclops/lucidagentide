// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-TUI.1: a `lucid tui` process attaches to the engine as its own channel client. The engine mints a channel key
// (ADR-0544 MAC format), registers it under `tui-<random>` in the same LaneChannels a held lane uses, and hands the
// TUI the master's engine env with every agent token emptied. A client whose pid died is forgotten, so its MACs
// are refused from then on. Engine side only; dev.ts owns the route and the auth.

import { randomBytes } from "node:crypto";
import { CHANNEL_ENV, mintChannelKey } from "../harness/omp/engine_channel.ts";
import { ENDPOINT_ENV } from "../harness/omp/engine_endpoint.ts";
import { withoutAgentToken } from "./lane_channel.ts";
import { masterEngineEnv } from "./master_extensions.ts";

export const TUI_CLIENT_PREFIX = "tui-";

export interface TuiCapabilities { browser: boolean; secretIntake: boolean; creator: boolean; codeGraphAgent: boolean }

export interface TuiAttachDeps {
  channels: { register(id: string, key: unknown): void; forget(id: string): void };
  pidAlive: (pid: number) => boolean;
  engineEnv: () => Record<string, string | undefined>;
  endpointFile: () => string | null;
  capabilities: () => TuiCapabilities;
  /** Never given the key. */
  audit: (event: "attach" | "detach" | "reaped", clientId: string, pid: number) => void;
  /** Tokens no reply value may contain (the agent and UI tokens); a variable holding one is dropped. */
  secrets?: () => string[];
}

export interface TuiAttachReply { clientId: string; env: Record<string, string>; capabilities: TuiCapabilities }

/** The beat is left out: the engine runs no omp session for a TUI client, so sessionOf(tui-*) is null and a
 *  channel beat could never be admitted. */
const DROPPED_ENV = "LUCID_STREAM_BEAT_URL";

export class TuiClients {
  readonly #deps: TuiAttachDeps;
  /** clientId -> pid */
  readonly #clients = new Map<string, number>();

  constructor(deps: TuiAttachDeps) { this.#deps = deps; }

  attach(pid: unknown): TuiAttachReply | { error: string; status: 400 | 409 } {
    if (typeof pid !== "number" || !Number.isInteger(pid) || pid <= 1) return { error: "pid must be an integer above 1", status: 400 };
    if (!this.#deps.pidAlive(pid)) return { error: "pid is not alive", status: 409 };
    const key = mintChannelKey();
    const clientId = TUI_CLIENT_PREFIX + randomBytes(8).toString("hex");
    const secrets = (this.#deps.secrets?.() ?? []).filter((s) => s.length > 0);
    const env: Record<string, string> = {};
    for (const [k, v] of Object.entries(withoutAgentToken(masterEngineEnv(this.#deps.engineEnv())))) {
      if (v === undefined || k === DROPPED_ENV || secrets.some((s) => v.includes(s))) continue;
      env[k] = v;
    }
    env[CHANNEL_ENV] = key;
    env.LUCID_INTERJECT_TARGET = clientId;
    const endpoint = this.#deps.endpointFile();
    if (endpoint) env[ENDPOINT_ENV] = endpoint;
    this.#deps.channels.register(clientId, key);
    this.#clients.set(clientId, pid);
    this.#deps.audit("attach", clientId, pid);
    return { clientId, env, capabilities: this.#deps.capabilities() };
  }

  detach(clientId: unknown): boolean {
    if (typeof clientId !== "string") return false;
    const pid = this.#clients.get(clientId);
    if (pid === undefined) return false;
    this.#forget(clientId);
    this.#deps.audit("detach", clientId, pid);
    return true;
  }

  isTui(id: string): boolean { return id.startsWith(TUI_CLIENT_PREFIX); }

  alive(id: string): boolean {
    const pid = this.#clients.get(id);
    if (pid === undefined) return false;
    if (this.#deps.pidAlive(pid)) return true;
    this.#forget(id);
    this.#deps.audit("reaped", id, pid);
    return false;
  }

  sweep(): void { for (const id of [...this.#clients.keys()]) this.alive(id); }

  #forget(id: string): void { this.#clients.delete(id); this.#deps.channels.forget(id); }
}

/** Whether a request may reach /api/tui/attach: a browser always sends Origin or Sec-Fetch-* on a cross-site or
 *  same-site fetch; the TUI (Bun fetch) sends neither. Refused even when the Origin is the engine's own host. */
export function tuiAttachRequestOk(req: Request): boolean {
  if (req.headers.has("origin")) return false;
  for (const name of req.headers.keys()) if (name.toLowerCase().startsWith("sec-fetch-")) return false;
  return true;
}
