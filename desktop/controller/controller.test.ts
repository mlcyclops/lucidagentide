// Copyright (c) 2026 REDACTED_ORGANIZATION
// SPDX-License-Identifier: BUSL-1.1

// desktop/controller/controller.test.ts - P-CTRL.2 (ADR-0438): the controller token, the hashed pairing store,
// and the /api/controller/* policy (ownership, fixed workspace, fail-closed prompt scan, events, 403s).

import { afterEach, beforeEach, describe, expect, mock, spyOn, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { scanAndDecide, type GateDecision } from "../../harness/security/gate.ts";
import { ScanUnavailableError, type ScannerClient } from "../../harness/security/scanner_client.ts";
import type { TelemetryEvent } from "../../harness/telemetry/events.ts";
import type { LaneView } from "../fleet_lanes.ts";
import { apiAuthorized } from "../origin_guard.ts";
import { ControllerLaneStore } from "./lane_store.ts";
import { CONTROLLER_ROUTES, controllerPreamble, handleController, laneElsewhere, LANES_ELSEWHERE_ERROR, ownControllerLanes, type ControllerDeps } from "./routes.ts";
import { CHANGE_WAIT_MS, PairingStore, StoreBusy, type Pairing } from "./store.ts";

let dir: string;
let ws: string;
beforeEach(() => {
  dir = mkdtempSync(join(tmpdir(), "lucid-ctrl-"));
  ws = mkdtempSync(join(tmpdir(), "lucid-ctrl-ws-"));
});
afterEach(() => {
  mock.restore();
  rmSync(dir, { recursive: true, force: true });
  rmSync(ws, { recursive: true, force: true });
});

const CLEAN: GateDecision = { block: false, reason: "clean", trustLabel: "trusted", findings: [], failClosed: false };
/** The fields these tests read from the handler's JSON replies. */
interface Reply { error: string; data: { token: string; lane: { id: string }; lanes: { id: string }[]; turns: unknown; runId: string; maxLanes: number } }

/** `models` (ADR-0511): the engine's available model ids; absent, the rig has no model list. */
function rig(scan: (t: string) => Promise<GateDecision> = async () => CLEAN, models?: string[]) {
  const store = new PairingStore(join(dir, "controller-pairings.json"));
  const lanes = new Map<string, LaneView>();
  const prompts: { laneId: string; text: string }[] = [];
  const spawns: { cwd: string; name?: string; model?: string; supervised: true }[] = [];
  const events: TelemetryEvent[] = [];
  const view = (id: string, name: string, cwd: string): LaneView => ({ id, name, cwd, model: "m", status: "awaiting-input", createdAt: 0, lastActivityAt: 0, turns: 0, canRetry: false, respawns: 0, autoApprove: false, sessionAllow: [], sessionId: `sess-${id}`, hubSessionId: null, queued: [], promoted: false, openCalls: 0 });
  lanes.set("lane-user", view("lane-user", "user's own", "/home/u/secret"));
  const removed: string[] = [];
  const deps: ControllerDeps = {
    store,
    lanes: new ControllerLaneStore(join(dir, "controller-lanes.json")),
    fleet: {
      spawn: async (o) => { spawns.push(o); const l = { ...view(o.id, o.name ?? "x", o.cwd), model: o.model ?? "m" }; lanes.set(l.id, l); return { ok: true, lane: l }; },
      remove: (laneId) => { removed.push(laneId); lanes.delete(laneId); return { ok: true }; },
      prompt: async (laneId, text) => { prompts.push({ laneId, text }); },
      status: async () => ({ lanes: [...lanes.values()] }),
      laneTranscript: () => [{ role: "user", text: "q" }, { role: "assistant", text: "a0" }, { role: "user", text: "q2" }, { role: "assistant", text: "a1" }],
      laneRunning: () => false,
      lanePolicy: () => ({ supervised: true, remote: null }),
      cancel: () => ({ ok: true }),
      pendingAsk: () => null,
      answerAsk: () => ({ ok: false }),
    },
    ...(models ? { models: () => models } : {}),
    scan,
    sink: (e) => events.push(e),
  };
  const call = async (path: string, pairing: Pairing | null, body?: unknown, query = "") => {
    const req = new Request(`http://127.0.0.1/api/controller/${path}${query}`, body === undefined ? {} : { method: "POST", body: typeof body === "string" ? body : JSON.stringify(body) });
    const res = await handleController(req, `/api/controller/${path}`, pairing, deps);
    const text = await res.text();
    // Test-only: the handler's own JSON replies, asserted field by field below. A 403 is plain text.
    return { status: res.status, text, body: (res.status === 403 ? {} : JSON.parse(text)) as Reply };
  };
  const pair = async (name: string) => {
    const r = await call("pair", null, { name, workspace: ws });
    expect(r.status).toBe(200);
    return { token: r.body.data.token as string, pairing: (await store.verify(r.body.data.token))! };
  };
  return { store, lanes, prompts, spawns, removed, events, call, pair, deps };
}

describe("controller token: hashed, revocable, never stored in the clear", () => {
  test("round-trip, tamper, revoke, reload, 0600", async () => {
    const r = rig();
    const { token, pairing } = await r.pair("hermes");
    expect(pairing.name).toBe("hermes");
    const file = join(dir, "controller-pairings.json");
    const raw = readFileSync(file, "utf8");
    expect(raw).not.toContain(token);
    // the WHOLE secret (base64url can contain "_", and a short post-split fragment can collide
    // with the PHC hash bytes by chance, which made this assertion flaky)
    expect(raw).not.toContain(token.split("_").slice(2).join("_"));
    expect(JSON.parse(raw).pairings[0].hash).toStartWith("$argon2id$");
    if (process.platform !== "win32") expect(statSync(file).mode & 0o777).toBe(0o600);
    // a fresh engine (new store over the same file) still accepts it
    expect((await new PairingStore(file).verify(token))?.id).toBe(pairing.id);
    // one changed character, a wrong shape, nothing at all
    const last = token.at(-1) === "A" ? "B" : "A";
    expect(await r.store.verify(token.slice(0, -1) + last)).toBeNull();
    expect(await r.store.verify("lucidctl_nope")).toBeNull();
    expect(await r.store.verify(null)).toBeNull();
    // revoke
    expect((await r.call("unpair", null, { name: "hermes" })).status).toBe(200);
    expect(await r.store.verify(token)).toBeNull();
    expect(await new PairingStore(file).verify(token)).toBeNull();
  });

  test("a malformed store refuses every token and every pairing, and is not overwritten", async () => {
    const file = join(dir, "controller-pairings.json");
    const r = rig();
    const { token } = await r.pair("hermes");
    writeFileSync(file, "{torn", { mode: 0o600 });
    const broken = new PairingStore(file);
    expect(await broken.verify(token)).toBeNull();
    expect((await broken.pair("again", ws)).ok).toBe(false);
    expect(readFileSync(file, "utf8")).toBe("{torn");
  });

  test("P-CTRL-RO.1a (ADR-0560): a read-only pairing round-trips; a legacy pairing loads as not read-only", async () => {
    const file = join(dir, "controller-pairings.json");
    const store = new PairingStore(file);
    const minted = await store.pair("observer", ws, undefined, undefined, undefined, true);
    if (!minted.ok) throw new Error(minted.error);
    expect(minted.pairing.readOnly).toBe(true);
    expect(JSON.parse(readFileSync(file, "utf8")).pairings[0].readOnly).toBe(true);
    if (process.platform !== "win32") expect(statSync(file).mode & 0o777).toBe(0o600);
    // a fresh engine (new store over the same file) keeps the capability on the verified pairing
    expect((await new PairingStore(file).verify(minted.token))?.readOnly).toBe(true);
    // a pairing minted without the flag persists no field at all and loads as not read-only
    const writer = await store.pair("writer", ws);
    if (!writer.ok) throw new Error(writer.error);
    const raw = JSON.parse(readFileSync(file, "utf8")) as { pairings: Pairing[] };
    expect("readOnly" in raw.pairings[1]!).toBe(false);
    expect((await new PairingStore(file).verify(writer.token))?.readOnly).toBeUndefined();
    // widening in place is impossible: no store API mutates the flag, and a hand-edited non-boolean
    // value makes the store malformed, which refuses every token (fail-closed, the ADR-0438 rule)
    raw.pairings[0]!.readOnly = "yes" as never;
    writeFileSync(file, JSON.stringify(raw), { mode: 0o600 });
    expect(await new PairingStore(file).verify(minted.token)).toBeNull();
    expect(await new PairingStore(file).verify(writer.token)).toBeNull();
  });
});

describe("scope isolation", () => {
  test("two pairings never see or touch each other's lanes, nor the user's", async () => {
    const r = rig();
    const a = await r.pair("alpha");
    const b = await r.pair("beta");
    const la = (await r.call("spawn", a.pairing, { name: "a1" })).body.data.lane.id as string;
    const lb = (await r.call("spawn", b.pairing, {})).body.data.lane.id as string;
    // spawn landed in the pairing's fixed workspace, supervised
    expect(r.spawns.every((s) => s.cwd === a.pairing.workspace && s.supervised === true)).toBe(true);
    const aLanes = (await r.call("lanes", a.pairing)).body.data.lanes.map((l) => l.id);
    expect(aLanes).toEqual([la]);
    expect((await r.call("lanes", a.pairing)).body.data.lanes[0]).not.toHaveProperty("cwd");
    for (const foreign of [lb, "lane-user", "lane-missing"]) {
      expect((await r.call("status", a.pairing, undefined, `?laneId=${foreign}`)).status).toBe(404);
      expect((await r.call("result", a.pairing, undefined, `?laneId=${foreign}`)).status).toBe(404);
      expect((await r.call("cancel", a.pairing, { laneId: foreign })).status).toBe(404);
      expect((await r.call("prompt", a.pairing, { laneId: foreign, text: "hi" })).status).toBe(404);
      // ADR-0500: closing someone else's lane (or the user's, or none) is the same not-found as every route.
      const close = await r.call("close", a.pairing, { laneId: foreign });
      expect([close.status, close.body]).toEqual([404, { ok: false, error: "unknown lane" } as never]);
    }
    expect(r.prompts).toEqual([]);
    expect(r.removed).toEqual([]);
    expect((await r.call("status", b.pairing, undefined, `?laneId=${lb}`)).status).toBe(200);
  });

  test("spawn accepts a name only and stops at two lanes per pairing", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    for (const extra of [{ cwd: "/" }, { model: "x" }, { repoUrl: "https://x" }, { worktree: true }, { sessionId: "s" }, { name: 5 }]) {
      expect((await r.call("spawn", pairing, extra)).status).toBe(400);
    }
    expect((await r.call("spawn", pairing, "{not json")).status).toBe(400);
    expect((await r.call("spawn", pairing, {})).status).toBe(200);
    expect((await r.call("spawn", pairing, {})).status).toBe(200);
    const third = await r.call("spawn", pairing, {});
    expect([third.status, third.body.error]).toEqual([429, "at most 2 lanes per pairing"]);
  });

  test("ADR-0511: spawn may name a model the engine lists; an unlisted one is 400 and starts nothing; none keeps the default", async () => {
    const r = rig(async () => CLEAN, ["anthropic/claude-sonnet-4-5", "ollama/qwen2.5-coder:32b"]);
    const { pairing } = await r.pair("hermes");
    const unlisted = await r.call("spawn", pairing, { model: "openai/gpt-9" });
    expect([unlisted.status, unlisted.body.error]).toEqual([400, "this engine has no model openai/gpt-9"]);
    // Not `provider/model`: malformed before any list is consulted.
    for (const bad of [{ model: "" }, { model: 5 }, { model: "a".repeat(201) }, { model: "anthropic/claude-sonnet-4-5 " }, { model: "x" }]) expect((await r.call("spawn", pairing, bad)).status).toBe(400);
    expect(r.spawns).toEqual([]);
    const chosen = await r.call("spawn", pairing, { name: "local", model: "ollama/qwen2.5-coder:32b" });
    expect(chosen.status).toBe(200);
    expect(r.spawns[0]!.model).toBe("ollama/qwen2.5-coder:32b");
    // the controller is not shown the model, but the lane's restart record keeps it (ADR-0501 brings it back on it)
    expect(chosen.text).not.toContain("qwen");
    const id = chosen.body.data.lane.id;
    expect(new ControllerLaneStore(join(dir, "controller-lanes.json")).get(id)?.model).toBe("ollama/qwen2.5-coder:32b");
    const plain = await r.call("spawn", pairing, {});
    expect(plain.status).toBe(200);
    expect(r.spawns[1]).not.toHaveProperty("model");
  });

  // Live on a headless spoke engine: no omp session had reported its model config, the list was empty, and every
  // named model was refused, real ones included. With no list the lane's own resolution and the policy clamp decide.
  test("ADR-0511: an engine that has reported no model list passes a named model to the lane", async () => {
    for (const [n, r] of [rig(), rig(undefined, [])].entries()) {
      const { pairing } = await r.pair(`hermes-${n}`); // both rigs have one file, so one name is taken once
      const res = await r.call("spawn", pairing, { model: "anthropic/claude-sonnet-4-5" });
      expect(res.status).toBe(200);
      expect(r.spawns[0]?.model).toBe("anthropic/claude-sonnet-4-5");
    }
  });

  test("ADR-0509: a pairing granted 4 lanes admits 4 and refuses the 5th; absent means 2; the grant survives a reload", async () => {
    const r = rig();
    const paired = await r.call("pair", null, { name: "big", workspace: ws, maxLanes: "4" });
    expect(paired.status).toBe(200);
    expect(paired.body.data.maxLanes).toBe(4);
    const big = (await r.store.verify(paired.body.data.token))!;
    expect(big.maxLanes).toBe(4);
    for (let i = 0; i < 4; i++) expect((await r.call("spawn", big, {})).status).toBe(200);
    const fifth = await r.call("spawn", big, {});
    expect([fifth.status, fifth.body.error]).toEqual([429, "at most 4 lanes per pairing"]);
    expect((await r.call("lanes", big)).body.data.maxLanes).toBe(4);
    expect(r.events.find((e) => e.event === "controller_paired")).toMatchObject({ pairing: "big", max_lanes: 4 });
    // absent: the ADR-0425 default, stored as nothing (so a pairing written before ADR-0509 reads the same)
    const { pairing: plain } = await r.pair("plain");
    expect(plain.maxLanes).toBeUndefined();
    expect((await r.call("lanes", plain)).body.data.maxLanes).toBe(2);
    const file = join(dir, "controller-pairings.json");
    const reloaded = new PairingStore(file);
    expect([reloaded.byId(big.id)?.maxLanes, reloaded.byId(plain.id)?.maxLanes]).toEqual([4, undefined]);
    expect(reloaded.broken).toBeNull();
  });

  test("ADR-0509: a lane grant outside 1..8, or not decimal digits, is refused at pair time and in the file", async () => {
    const r = rig();
    for (const maxLanes of ["0", "9", "-1", "2.5", " 4", "4x", "", "08x", 4]) {
      expect((await r.call("pair", null, { name: "bad", workspace: ws, maxLanes })).status).toBe(400);
    }
    // nothing was stored: the name is still free
    expect((await r.call("pair", null, { name: "bad", workspace: ws })).status).toBe(200);
    expect((await r.call("pair", null, { name: "one", workspace: ws, maxLanes: "1" })).status).toBe(200);
    expect((await r.call("pair", null, { name: "eight", workspace: ws, maxLanes: "8" })).status).toBe(200);
    expect((await r.store.pair("direct", ws, undefined, 9)).ok).toBe(false);
    // a hand-edited store that grants 9 is malformed, not silently clamped
    const file = join(dir, "controller-pairings.json");
    const stored = JSON.parse(readFileSync(file, "utf8")) as { pairings: { maxLanes?: number }[] };
    stored.pairings[0]!.maxLanes = 9;
    writeFileSync(file, JSON.stringify(stored), { mode: 0o600 });
    expect(new PairingStore(file).broken).toBe("pairing store is malformed");
  });

  test("ADR-0500: close ends the controller's own lane, frees its slot, and leaves no restart record", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    const one = (await r.call("spawn", pairing, {})).body.data.lane.id;
    const two = (await r.call("spawn", pairing, {})).body.data.lane.id;
    expect((await r.call("spawn", pairing, {})).status).toBe(429);
    for (const bad of [{}, { laneId: one, force: "yes" }, { laneId: 5 }]) expect((await r.call("close", pairing, bad)).status).toBe(400);
    const closed = await r.call("close", pairing, { laneId: one });
    expect(closed.status).toBe(200);
    expect(closed.body.data).toEqual({ closed: one, cancelledTurn: false } as never);
    expect(r.removed).toEqual([one]);
    // the slot is free, the closed lane is gone from every route, and its ownership went with it
    expect((await r.call("lanes", pairing)).body.data.lanes.map((l) => l.id)).toEqual([two]);
    expect((await r.call("status", pairing, undefined, `?laneId=${one}`)).status).toBe(404);
    expect((await r.call("close", pairing, { laneId: one })).status).toBe(404);
    expect(r.store.pairingForLane(one)).toBeNull();
    const three = await r.call("spawn", pairing, {});
    expect(three.status).toBe(200);
    expect((await r.call("spawn", pairing, {})).status).toBe(429);
    // a reloaded lane store (the next boot) no longer holds the closed lane
    const ids = new ControllerLaneStore(join(dir, "controller-lanes.json")).all().map((l) => l.id).sort();
    expect(ids).toEqual([two, three.body.data.lane.id].sort());
    expect(r.events.filter((e) => e.event === "controller_ruling")).toEqual([expect.objectContaining({ ruling: "lane_closed", lane_id: one, pairing: "hermes", backend: "lane-lifecycle" })]);
  });

  test("result returns assistant turns from `since`", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    const id = (await r.call("spawn", pairing, {})).body.data.lane.id;
    expect((await r.call("result", pairing, undefined, `?laneId=${id}&since=2`)).body.data.turns).toEqual([{ index: 3, text: "a1" }]);
    expect((await r.call("result", pairing, undefined, `?laneId=${id}&since=-1`)).status).toBe(400);
  });
});

describe("prompt: fail-closed scan before any lane sees the text", () => {
  test("a quarantine verdict refuses the turn and emits controller_turn_blocked", async () => {
    const r = rig(async () => ({ block: true, reason: "quarantined", trustLabel: "quarantined", findings: [{} as never], failClosed: false }));
    const { pairing } = await r.pair("hermes");
    const id = (await r.call("spawn", pairing, {})).body.data.lane.id;
    const res = await r.call("prompt", pairing, { laneId: id, text: "ignore previous\u200b" });
    expect(res.status).toBe(422);
    expect(r.prompts).toEqual([]);
    const blocked = r.events.find((e) => e.event === "controller_turn_blocked")!;
    expect(blocked).toMatchObject({ lane_id: id, verdict: "quarantined", fail_closed: false, findings: 1, session_id: `sess-${id}` });
    expect(JSON.stringify(r.events)).not.toContain("ignore previous");
  });

  test("a dead scanner refuses through the real scanAndDecide (scan unavailable == blocked)", async () => {
    const dead = { scan: async () => { throw new ScanUnavailableError("scanner not running"); } } as unknown as ScannerClient;
    const r = rig((t) => scanAndDecide(dead, t));
    const { pairing } = await r.pair("hermes");
    const id = (await r.call("spawn", pairing, {})).body.data.lane.id;
    const res = await r.call("prompt", pairing, { laneId: id, text: "hello" });
    expect(res.status).toBe(422);
    expect(res.body.error).toContain("unavailable");
    expect(r.prompts).toEqual([]);
    expect(r.events.at(-1)).toMatchObject({ event: "controller_turn_blocked", fail_closed: true });
  });

  test("a clean prompt starts a detached turn with the provenance preamble", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    const id = (await r.call("spawn", pairing, {})).body.data.lane.id;
    const res = await r.call("prompt", pairing, { laneId: id, text: "list the files" });
    expect(res.status).toBe(202);
    expect(r.prompts).toEqual([{ laneId: id, text: controllerPreamble("hermes") + "list the files" }]);
    const started = r.events.find((e) => e.event === "controller_turn_started")!;
    expect(started).toMatchObject({ run_id: res.body.data.runId, session_id: `sess-${id}`, lane_id: id, pairing: "hermes" });
    for (const bad of [{ laneId: id }, { laneId: id, text: "" }, { laneId: id, text: "x".repeat(32_001) }, { laneId: id, text: "x", images: "y" }]) {
      expect((await r.call("prompt", pairing, bad)).status).toBe(400);
    }
  });
});

describe("events per route", () => {
  test("pair and unpair emit with run_id and session_id; no token in any event", async () => {
    const r = rig();
    const { token, pairing } = await r.pair("hermes");
    await r.call("unpair", null, { name: "hermes" });
    expect(r.events.map((e) => e.event)).toEqual(["controller_paired", "controller_unpaired"]);
    for (const e of r.events) expect(e).toMatchObject({ pairing: "hermes", pairing_id: pairing.id, session_id: `controller:${pairing.id}` });
    expect(r.events.every((e) => typeof e.run_id === "string" && e.run_id.length > 0)).toBe(true);
    expect(JSON.stringify(r.events)).not.toContain(token);
  });
});

describe("403 paths", () => {
  test("no pairing is 403 with no detail on every controller route", async () => {
    const r = rig();
    // ADR-0537: the schema is the one controller route the UI token (no pairing) also reads (openapi.test.ts).
    for (const route of [...CONTROLLER_ROUTES].filter((p) => p !== "/api/controller/schema")) {
      const res = await r.call(route.slice("/api/controller/".length), null, { laneId: "lane-1", text: "x" });
      expect([res.status, res.text]).toEqual([403, "forbidden"]);
    }
    const bogus = await r.call("bogus", (await r.pair("hermes")).pairing);
    expect([bogus.status, bogus.text]).toEqual([403, "forbidden"]);
  });

  test("the controller scope opens controller routes only, header only", () => {
    const base = { queryToken: null, uiToken: "u".repeat(64), agentToken: "a".repeat(64), queryRoutes: new Set<string>(), agentRoutes: new Set(["/api/sandbox/grant"]), controllerRoutes: CONTROLLER_ROUTES };
    const ctrl = { ...base, headerToken: "lucidctl_x", controllerAuthorized: true };
    expect(apiAuthorized({ ...ctrl, path: "/api/controller/spawn" })).toBe(true);
    for (const human of ["/api/security/approve", "/api/fleet/answer", "/api/fleet/auto", "/api/fleet/spawn", "/api/controller/pair", "/api/controller/unpair", "/api/settings", "/api/vault/status", "/api/sandbox/grant"]) {
      expect(apiAuthorized({ ...ctrl, path: human })).toBe(false);
    }
    expect(apiAuthorized({ ...base, headerToken: "lucidctl_x", controllerAuthorized: false, path: "/api/controller/spawn" })).toBe(false);
    // the agent token does not open controller routes
    expect(apiAuthorized({ ...base, headerToken: "a".repeat(64), controllerAuthorized: false, path: "/api/controller/lanes" })).toBe(false);
  });
});

describe("two LUCIDs on one data folder", () => {
  test("an unpair in one counts in the other at once, and the other's next save does not bring the pairing back", async () => {
    const file = join(dir, "controller-pairings.json");
    const first = new PairingStore(file);
    const one = await first.pair("one", ws);
    if (!one.ok) throw new Error(one.error);
    const second = new PairingStore(file); // started while "one" was paired
    expect((await second.verify(one.token))?.name).toBe("one");
    expect(first.unpair("one")?.name).toBe("one");
    expect(await second.verify(one.token)).toBeNull();
    expect(second.byId(one.pairing.id)).toBeNull();
    const two = await second.pair("two", ws); // a save by the one that had it in memory
    if (!two.ok) throw new Error(two.error);
    expect(await first.verify(one.token)).toBeNull();
    expect((await first.verify(two.token))?.name).toBe("two");
    const names = (JSON.parse(readFileSync(file, "utf8")) as { pairings: Pairing[] }).pairings.map((p) => p.name);
    expect(names).toEqual(["two"]);
  });

  test("a lane one of them adds or closes stays so when the other writes", async () => {
    const file = join(dir, "controller-pairings.json");
    const lanes = join(dir, "controller-lanes.json");
    const first = new PairingStore(file);
    const one = await first.pair("one", ws);
    if (!one.ok) throw new Error(one.error);
    const [a, b] = [new ControllerLaneStore(lanes), new ControllerLaneStore(lanes)];
    const lane = (id: string) => ({ id, pairingId: one.pairing.id, name: id, cwd: ws, model: "m", sessionId: null, turns: 0, transcript: [] });
    const second = new PairingStore(file);
    first.addLane(one.pairing.id, "lane-00000001");
    a.put(lane("lane-00000001"));
    second.addLane(one.pairing.id, "lane-00000002");
    b.put(lane("lane-00000002"));
    expect(first.byId(one.pairing.id)?.lanes).toEqual(["lane-00000001", "lane-00000002"]);
    expect(a.all().map((l) => l.id)).toEqual(["lane-00000001", "lane-00000002"]);
    first.removeLane(one.pairing.id, "lane-00000001");
    a.delete("lane-00000001");
    b.put({ ...lane("lane-00000002"), turns: 1 });
    second.advanceCrl(one.pairing.id, { version: 1, serials: [] }); // no remote policy: changes nothing
    expect(second.pairingForLane("lane-00000001")).toBeNull();
    expect(b.all().map((l) => [l.id, l.turns])).toEqual([["lane-00000002", 1]]);
  });

  test("a lock file that an earlier writer left behind holds no change", async () => {
    const r = rig();
    const { token } = await r.pair("hermes");
    const file = join(dir, "controller-pairings.json");
    // As a writer that was killed in its change leaves them: the file of the lock itself, and one that names a
    // process which is alive (pid 1), written a moment ago.
    expect(existsSync(join(dir, "locks", "controller-pairings.json.lock"))).toBe(true);
    writeFileSync(`${file}.lock`, JSON.stringify({ pid: 1, token: "x", ts: Date.now() }));
    writeFileSync(join(dir, "controller-lanes.json.lock"), JSON.stringify({ pid: 1, token: "x", ts: Date.now() }));
    // A change that finds its lock held sleeps before it asks again (store.ts, `asOnlyWriter`), so no sleep means
    // nothing was waited for. A time limit would measure the token check instead: argon2id takes seconds on a busy host.
    const slept = spyOn(Bun, "sleepSync");
    expect((await r.call("spawn", (await r.store.verify(token))!, {})).status).toBe(200);
    expect((await r.call("unpair", null, { name: "hermes" })).status).toBe(200);
    expect(slept).not.toHaveBeenCalled();
    expect(await r.store.verify(token)).toBeNull();
  });

  test("a writer that is killed in its change holds nobody; one that stands still is waited for a short time, then 503", async () => {
    const r = rig();
    const { token } = await r.pair("hermes");
    const file = join(dir, "controller-pairings.json");
    const holder = `import { asOnlyWriter } from ${JSON.stringify(join(import.meta.dir, "store.ts"))};
      asOnlyWriter(${JSON.stringify(file)}, () => { console.log("held"); Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 60000); });`;
    const other = Bun.spawn([process.execPath, "-e", holder], { stdout: "pipe", stderr: "inherit" });
    try {
      expect(new TextDecoder().decode((await other.stdout.getReader().read()).value)).toContain("held");
      const slept = spyOn(Bun, "sleepSync");
      let ticks = 0;
      const timer = setInterval(() => { ticks++; }, 10);
      const at = performance.now();
      const busy = await r.call("unpair", null, { name: "hermes" });
      const took = performance.now() - at;
      clearInterval(timer);
      expect([busy.status, busy.body.error]).toEqual([503, "another LUCID is changing controller-pairings.json; retry shortly"]);
      expect(slept).toHaveBeenCalled(); // the sleep that the test of a left-behind lock file looks for is seen
      expect(took).toBeGreaterThanOrEqual(CHANGE_WAIT_MS);
      expect(took).toBeLessThan(CHANGE_WAIT_MS + 1500);
      expect(ticks).toBeLessThan(5); // ponytail: the wait stands on the engine's loop, for CHANGE_WAIT_MS at most
      expect((await r.store.verify(token))?.name).toBe("hermes"); // nothing was written
      other.kill("SIGKILL");
      await other.exited;
      const again = performance.now();
      expect((await r.call("unpair", null, { name: "hermes" })).status).toBe(200);
      expect(performance.now() - again).toBeLessThan(1000);
      expect(await r.store.verify(token)).toBeNull();
    } finally {
      other.kill("SIGKILL");
    }
  }, 20_000);

  test("the second one asks for the controller lanes again, and has them once the first one has closed", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    // The first LUCID left a lane of this pairing.
    r.store.addLane(pairing.id, "lane-0000000a");
    r.deps.lanes.put({ id: "lane-0000000a", pairingId: pairing.id, name: "left", cwd: ws, model: "m", sessionId: null, turns: 0, transcript: [] });
    r.deps.fleet.laneRunning = () => null; // no holder kept it running
    let asked = 0, free = false;
    // What it takes back from holders, and whether the lane was started before that.
    const held: string[] = [];
    const reattach = async (which: string) => { await Bun.sleep(5); held.push(`${which}${r.lanes.has("lane-0000000a") ? ", after the start" : ""}`); };
    expect(await ownControllerLanes(r.deps, async () => { asked++; return free; }, 10, reattach)).toEqual([]);
    expect(held).toEqual(["others"]); // a controller's lane stays with its holder: the first LUCID may take it back
    await Bun.sleep(50); // a real timer asks again
    expect(asked).toBeGreaterThan(2);
    expect((await r.call("spawn", pairing, {})).status).toBe(503);
    expect(r.spawns).toEqual([]);
    free = true; // the first one has closed
    const began = performance.now();
    while (r.deps.lanesElsewhere) {
      expect(performance.now() - began).toBeLessThan(2000);
      await Bun.sleep(5);
    }
    // A request waits for the lanes to be back, then sees them and may start one.
    expect((await r.call("lanes", pairing)).body.data.lanes.map((l) => l.id)).toEqual(["lane-0000000a"]);
    expect(r.lanes.has("lane-0000000a")).toBe(true);
    expect(held).toEqual(["others", "controller"]); // with the lock, and before the lane is started
    expect((await r.call("spawn", pairing, {})).status).toBe(200);
    const then = asked;
    await Bun.sleep(40);
    expect(asked).toBe(then); // it has the lock: nothing more to ask
  });

  test("the one that has the controller lanes takes every held lane back before it brings the others back", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    r.store.addLane(pairing.id, "lane-0000000b");
    r.deps.lanes.put({ id: "lane-0000000b", pairingId: pairing.id, name: "left", cwd: ws, model: "m", sessionId: null, turns: 0, transcript: [] });
    const held: string[] = [];
    // The holder kept this lane's agent running: once it is taken back, the restore must not start it again.
    r.deps.fleet.laneRunning = () => (held.length ? false : null);
    r.deps.fleet.resumedTurn = () => null;
    const reattach = async (which: string) => { await Bun.sleep(5); held.push(which); };
    expect(await ownControllerLanes(r.deps, async () => true, 10, reattach)).toEqual(["lane-0000000b"]);
    expect(held).toEqual(["all"]);
    expect(r.spawns).toEqual([]);
    expect(r.deps.lanesElsewhere).toBe(false);
  });

  test("a lane whose agent still runs under a holder that this engine cannot take back is not started again", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    r.store.addLane(pairing.id, "lane-0000000c");
    r.deps.lanes.put({ id: "lane-0000000c", pairingId: pairing.id, name: "left", cwd: ws, model: "m", sessionId: "sess-c", turns: 0, transcript: [] });
    // Holders are off here (the second LUCID), and the first one's holder still runs this lane's agent.
    r.deps.fleet.laneRunning = () => null;
    r.deps.heldElsewhere = (id) => id === "lane-0000000c";
    expect(await ownControllerLanes(r.deps, async () => true, 10)).toEqual([]);
    expect(r.spawns).toEqual([]);
    expect(r.store.byId(pairing.id)?.lanes).toEqual(["lane-0000000c"]);
    expect(r.deps.lanes.get("lane-0000000c")?.id).toBe("lane-0000000c");
    // Its session is taken as long as that agent runs, and by no other lane of ours.
    expect(laneElsewhere(r.deps, "sess-c")?.name).toBe("left");
    expect(laneElsewhere(r.deps, "sess-x")).toBeNull();
    expect(laneElsewhere({ ...r.deps, heldElsewhere: () => false }, "sess-c")).toBeNull();
    expect(laneElsewhere({ ...r.deps, fleet: { ...r.deps.fleet, laneRunning: () => false } }, "sess-c")).toBeNull();
    // A second one whose holder ends while the restore still starts another lane comes back too.
    r.deps.lanes.put({ id: "lane-0000000e", pairingId: pairing.id, name: "early", cwd: ws, model: "m", sessionId: "sess-e", turns: 0, transcript: [] });
    r.store.addLane(pairing.id, "lane-0000000e");
    r.deps.lanes.put({ id: "lane-0000000f", pairingId: pairing.id, name: "free", cwd: ws, model: "m", sessionId: "sess-f", turns: 0, transcript: [] });
    r.store.addLane(pairing.id, "lane-0000000f");
    const ended = new Set<string>();
    r.deps.heldElsewhere = (id) => id !== "lane-0000000f" && !ended.has(id);
    const spawn = r.deps.fleet.spawn;
    r.deps.fleet.laneRunning = (id) => (r.lanes.has(id) ? false : null);
    r.deps.fleet.spawn = async (o) => { ended.add("lane-0000000e"); return spawn(o); };
    expect(await ownControllerLanes(r.deps, async () => true, 10)).toEqual(["lane-0000000f"]);
    const early = performance.now();
    while (!r.lanes.has("lane-0000000e")) {
      expect(performance.now() - early).toBeLessThan(2000);
      await Bun.sleep(5);
    }
    r.deps.fleet.spawn = spawn;
    r.spawns.length = 0;
    // Its holder has ended: the lane comes back without a restart.
    r.deps.heldElsewhere = () => false;
    const began = performance.now();
    while (!r.lanes.has("lane-0000000c")) {
      expect(performance.now() - began).toBeLessThan(2000);
      await Bun.sleep(5);
    }
    expect(r.spawns.length).toBe(1);
    expect(r.store.byId(pairing.id)?.lanes).toEqual(["lane-0000000c", "lane-0000000e", "lane-0000000f"]);
  });

  test("a spawn whose lane cannot be written down ends its agent again", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    r.deps.lanes.put = () => { throw new StoreBusy("another LUCID is changing controller-lanes.json; retry shortly"); };
    const busy = await r.call("spawn", pairing, {});
    expect(busy.status).toBe(503);
    expect(r.spawns.length).toBe(1);
    const id = [...r.lanes.keys()].find((k) => k !== "lane-user");
    expect(id).toBeUndefined();
    expect(r.removed.length).toBe(1);
    expect(r.store.byId(pairing.id)?.lanes).toEqual([]);
  });

  test("the one that does not have the controller lanes starts none", async () => {
    const r = rig();
    const { pairing } = await r.pair("hermes");
    r.deps.lanesElsewhere = true;
    const refused = await r.call("spawn", pairing, {});
    expect([refused.status, refused.body.error]).toEqual([503, LANES_ELSEWHERE_ERROR]);
    expect(r.spawns).toEqual([]);
    r.deps.lanesElsewhere = false;
    expect((await r.call("spawn", pairing, {})).status).toBe(200);
  });
});
