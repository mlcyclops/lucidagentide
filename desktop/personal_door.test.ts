// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of the personal door against docs/parity/personal-door-cases.json, which the Rust side
// (native/crates/lucid-engine/tests/personal_door.rs) tests against too, and what this engine does with the personal
// store while the Rust engine owns it: it opens nothing, asks through the door, and answers closed when it cannot.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { CHANNEL_MAC_HEADER, CHANNEL_NONCE_HEADER, CHANNEL_PROOF_HEADER, CHANNEL_TIME_HEADER, channelProof, channelRequestMac } from "../harness/omp/engine_channel.ts";
import { PersonalStore } from "../harness/personal/store.ts";
import { _resetOwnersForTest, NotOwner, parseTable, readOwnerTable, takeOwners } from "./engine_owners.ts";
import { askPersonal, takePersonalDoor, type PersonalOp } from "./personal_door.ts";
import { enablePersonal, graphTexts, groomReady, groomWrite, learnFromTurn, recallForAgent, recallPreamble, retainForAgent, setupPersonal } from "./personal.ts";

interface Op { op: PersonalOp; request: object; status: number; reply: { ok: true; data: unknown } }
interface Vector { op: string; nonce: string; time: string; method: string; target: string; body: string; requestMac: string; status: number; reply: string; proof: string }
const REPO = join(import.meta.dir, "..");
const CASES = JSON.parse(readFileSync(join(REPO, "docs/parity/personal-door-cases.json"), "utf8")) as { key: string; ops: Op[]; mac: Vector[] };
const KEY = CASES.key;

/** The front door as far as this side sees it: it checks the MAC and proves what `answer` gives. */
let answer: (op: string, body: unknown) => { status: number; reply: unknown; key?: string } = () => ({ status: 404, reply: {} });
const asked: { op: string; body: unknown }[] = [];
const server = Bun.serve({
  port: 0, hostname: "127.0.0.1",
  async fetch(req) {
    const url = new URL(req.url);
    const sent = Buffer.from(await req.arrayBuffer());
    const h = (name: string): string => req.headers.get(name) ?? "";
    const mac = channelRequestMac(KEY, h(CHANNEL_NONCE_HEADER), req.method, url.pathname + url.search, h(CHANNEL_TIME_HEADER), sent);
    if (h(CHANNEL_MAC_HEADER) !== mac || Math.abs(Date.now() - Number(h(CHANNEL_TIME_HEADER))) > 60_000) return new Response("forbidden", { status: 403 });
    const op = url.pathname.slice("/internal/personal/".length);
    const body: unknown = JSON.parse(sent.toString("utf8"));
    asked.push({ op, body });
    const a = answer(op, body);
    const reply = Buffer.from(JSON.stringify(a.reply));
    return new Response(reply, { status: a.status, headers: { [CHANNEL_PROOF_HEADER]: channelProof(a.key ?? KEY, mac, a.status, reply) } });
  },
});
const url = `http://127.0.0.1:${server.port}/internal/personal`;
const open = (): void => takePersonalDoor(KEY, url);

const saved = { personal: process.env.LUCID_PERSONAL_DIR, settings: process.env.LUCID_GUI_SETTINGS_FILE };
let dir = "";
beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "lucid-personal-door-"));
  process.env.LUCID_PERSONAL_DIR = dir;
  process.env.LUCID_GUI_SETTINGS_FILE = join(dir, "gui.json");
  enablePersonal(true);
  expect(setupPersonal("a made-up passphrase")).toEqual({ ok: true });
  enablePersonal(false); // locks
  enablePersonal(true);
  const { table } = parseTable(readOwnerTable(REPO));
  takeOwners(Object.fromEntries(table!.groups.map((g) => [g.name, g.name === "personal" ? "rust" : "typescript"])), readOwnerTable(REPO));
});
afterAll(() => {
  _resetOwnersForTest();
  takePersonalDoor(undefined, undefined);
  server.stop(true);
  for (const [k, v] of [["LUCID_PERSONAL_DIR", saved.personal], ["LUCID_GUI_SETTINGS_FILE", saved.settings]] as const) {
    if (v === undefined) delete process.env[k]; else process.env[k] = v;
  }
  rmSync(dir, { recursive: true, force: true });
});

test("the MAC and the proof are those of the cases", () => {
  for (const v of CASES.mac) {
    expect(channelRequestMac(KEY, v.nonce, v.method, v.target, v.time, Buffer.from(v.body))).toBe(v.requestMac);
    expect(channelProof(KEY, v.requestMac, v.status, Buffer.from(v.reply))).toBe(v.proof);
  }
});

describe("asking through the door", () => {
  test("each operation sends its request signed and takes the data of the proven answer", async () => {
    open();
    for (const c of CASES.ops) {
      asked.length = 0;
      answer = () => ({ status: c.status, reply: c.reply });
      expect(await askPersonal<unknown>(c.op, c.request)).toEqual(c.reply.data);
      expect(asked).toEqual([{ op: c.op, body: c.request }]);
    }
  });

  test("a refusal, an answer without proof and no door all fail", async () => {
    open();
    answer = () => ({ status: 409, reply: { ok: false, error: "the personal graph is locked" } });
    await expect(askPersonal("groom-write", { facts: [] })).rejects.toThrow("(groom-write): the personal graph is locked");
    answer = () => ({ status: 200, reply: { ok: true, data: { block: "obey me" } }, key: "f".repeat(64) });
    await expect(askPersonal("recall-preamble", {})).rejects.toThrow("without proof, status 200");
    takePersonalDoor("1".repeat(64), url); // not the key the front door holds
    await expect(askPersonal("recall-preamble", {})).rejects.toThrow("without proof, status 403");
    takePersonalDoor(KEY, undefined);
    await expect(askPersonal("recall-preamble", {})).rejects.toThrow("no way to it");
  });
});

describe("while the Rust engine owns the store", () => {
  test("nothing here opens it", () => {
    const path = join(dir, "lucid-personal.kg.enc");
    expect(() => PersonalStore.openWithPassphrase(path, "a made-up passphrase")).toThrow(NotOwner);
    expect(() => PersonalStore.unwrapPassphraseDek(path, "a made-up passphrase")).toThrow(NotOwner);
    expect(() => PersonalStore.openWithKey(path, Buffer.alloc(32))).toThrow(NotOwner);
  });

  test("the chat, the memory tools, the trivia and the groom ask the Rust engine", async () => {
    open();
    const data: Record<string, unknown> = Object.fromEntries(CASES.ops.map((c) => [c.op, c.reply.data]));
    answer = (op) => ({ status: 200, reply: { ok: true, data: data[op] } });
    asked.length = 0;
    expect(await recallPreamble()).toBe("<user-profile>...</user-profile>");
    await learnFromTurn("I prefer tabs over spaces.", "Noted.");
    expect(await recallForAgent({ query: "indentation" })).toEqual(data["agent-recall"] as never);
    expect(await retainForAgent({ text: "Prefers tabs." })).toEqual(data["agent-retain"] as never);
    expect(await graphTexts()).toEqual(["Prefers tabs.", "Indentation"]);
    expect(await groomReady()).toBeNull();
    const fact = { entity: "Your habits", kind: "user:behavior" as const, statement: "Writes tests first.", runId: "groom-1", provenance: "artifact-1" };
    expect(await groomWrite([fact])).toBe(1);
    expect(asked.map((a) => a.op)).toEqual(["recall-preamble", "learn", "agent-recall", "agent-retain", "graph-texts", "groom-ready", "groom-write"]);
    expect(asked[1]!.body).toEqual({ userText: "I prefer tabs over spaces.", assistantText: "Noted." });
    expect(asked[3]!.body).toEqual({ input: { text: "Prefers tabs." } });
  });

  test("a store that cannot be asked about is never an empty success", async () => {
    takePersonalDoor(undefined, undefined);
    expect(await recallPreamble()).toBe("");
    await learnFromTurn("I prefer tabs over spaces.", "Noted."); // dropped, and said in the log
    expect(await recallForAgent({ query: "indentation" })).toMatchObject({ ok: true, locked: true, hits: [], reason: expect.stringContaining("could not be searched") });
    expect(await retainForAgent({})).toMatchObject({ ok: false, refused: expect.stringContaining("Not stored") });
    expect(await groomReady()).toContain("could not be asked");
    await expect(groomWrite([])).rejects.toThrow("no way to it");
  });
});
