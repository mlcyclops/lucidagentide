// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/controller/testing/fake_spoke_plugin.ts - P-REMOTECHG.1 (ADR-0799), tests and the demo only.
//
// An in-process stand-in for the remote-spokes add-on: the hub plugin's /host/* routes, the sealed relay and the
// spoke agent collapsed into one `fetch`, driving a REAL spoke engine's controller routes (handleController) with a
// controller pairing, exactly as docs/addon-patches/p-remotechg-1.patch makes the add-on do:
//   GET  /host/spokes                       the hub snapshot (this hub's scopes, one spoke, its tasks)
//   POST /host/spokes/<node>/review         {task, snapshot?, part?}          -> GET  review
//   POST /host/spokes/<node>/commit         {task, action, message?}          -> commit-status | commit-draft | commit | commit-fix
//   POST /host/spokes/<node>/followup       {task, text}                      -> POST prompt
// A spoke reply is the plugin's: 200 with the route's `data`, or 422 `{ error }`. There is no encryption here
// because nothing leaves the process; the real add-on carries every request and reply inside its sealed envelope.

import { handleController, type ControllerDeps } from "../routes.ts";
import type { Pairing } from "../store.ts";

export interface FakeSpokeOpts {
  deps: ControllerDeps;
  pairing: Pairing;
  node: string;
  label: string;
  /** The hub certificate's scopes. */
  scopes: string[];
  /** Spoke task id -> the lane it runs on. */
  tasks: Map<string, string>;
  /** The name every task shows (default "task <last 4>"). */
  taskName?: string;
  deactivated?: boolean;
  /** Ops the add-on does not know (an old add-on): answered 404 like the plugin's unknown route. */
  missing?: string[];
  /** Change a reply's data before the hub sees it (a misbehaving spoke). */
  tamper?: (op: string, data: Record<string, unknown>) => Record<string, unknown>;
  /** Every plugin call, for assertions. */
  calls?: string[];
}

const ACTION_ROUTE: Record<string, string> = { status: "commit-status", draft: "commit-draft", commit: "commit", fix: "commit-fix" };

export function fakeSpokePlugin(o: FakeSpokeOpts): typeof fetch {
  const engine = async (route: string, method: "GET" | "POST", body?: Record<string, string>, query = ""): Promise<{ status: number; json: Record<string, unknown> }> => {
    const req = new Request(`http://127.0.0.1/api/controller/${route}${query}`, method === "GET" ? {} : { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) });
    const res = await handleController(req, `/api/controller/${route}`, o.pairing, o.deps);
    return { status: res.status, json: await res.json().catch(() => ({})) as Record<string, unknown> };
  };
  const taskRows = () => [...o.tasks.keys()].map((id) => ({ id, name: o.taskName ?? `task ${id.slice(-4)}`, state: "idle", turns: 1, updatedAt: Date.now() }));
  const out = (status: number, data: unknown) => new Response(JSON.stringify(data), { status, headers: { "content-type": "application/json" } });
  const relay = (op: string, r: { status: number; json: Record<string, unknown> }) => {
    if (r.json.ok !== true) return out(422, { error: typeof r.json.error === "string" ? r.json.error : `engine answered ${r.status}` });
    const data = (r.json.data ?? {}) as Record<string, unknown>;
    return out(200, o.tamper ? o.tamper(op, data) : data);
  };
  const fn = async (input: string | URL | Request, init?: RequestInit): Promise<Response> => {
    const url = new URL(typeof input === "string" ? input : input instanceof URL ? input.href : input.url);
    o.calls?.push(url.pathname);
    if (url.pathname === "/host/spokes") {
      return out(200, {
        hub: { node: `n_${"a".repeat(32)}`, label: "hub", scopes: o.scopes },
        spokes: [{ node: o.node, label: o.label, reachable: true, tasks: taskRows(), ...(o.deactivated ? { deactivated: { since: Date.now(), reason: "parked for the night" } } : {}) }],
      });
    }
    const m = /^\/host\/spokes\/(n_[0-9a-f]{32})\/([a-z]+)$/.exec(url.pathname);
    if (!m || m[1] !== o.node || o.missing?.includes(m[2]!)) return out(404, { error: "not found" });
    // The reads a remote card makes on its own (its live session, its parked actions): nothing to tell here.
    if (m[2] === "status") return out(200, { journalHead: 0, tasks: taskRows() });
    if (m[2] === "recall") return out(200, { entries: [] });
    if (m[2] === "approvals") return out(200, { approvals: [] });
    const b = JSON.parse(String(init?.body ?? "{}")) as Record<string, string>;
    const laneId = o.tasks.get(b.task ?? "");
    if (!laneId) return out(422, { error: "unknown task" });
    switch (m[2]) {
      case "review": {
        const q = new URLSearchParams({ laneId, ...(b.snapshot ? { snapshot: b.snapshot } : {}), ...(b.part ? { part: b.part } : {}) });
        return relay("review", await engine("review", "GET", undefined, `?${q}`));
      }
      case "commit": {
        const route = ACTION_ROUTE[b.action ?? ""];
        if (!route) return out(422, { error: "unknown action" });
        return relay(b.action!, route === "commit-status"
          ? await engine(route, "GET", undefined, `?laneId=${laneId}`)
          : await engine(route, "POST", { laneId, ...(b.action === "commit" ? { message: b.message ?? "" } : {}) }));
      }
      case "followup": return relay("followup", await engine("prompt", "POST", { laneId, text: b.text ?? "" }));
      default: return out(404, { error: "not found" });
    }
  };
  return fn as typeof fetch;
}
