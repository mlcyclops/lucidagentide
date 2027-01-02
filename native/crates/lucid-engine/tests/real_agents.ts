// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group agent-builder before the REAL engine (desktop/dev.ts): the same requests are answered and the same files
// written with the TypeScript engine owning the group and with the Rust front door owning it, as the built-in table
// says. What stays with the engine is answered by it both times. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_agents.ts BINARY'

import { existsSync, mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { ws, ask } = L;

const spec = {
  spec_id: "one", spec_version: 2, name: "Triage bot", mode: "built-agent", selfEdit: "off", tools: ["read"], egress: ["example.com"],
  secrets: [{ name: "DESK", kind: "apikey", purpose: "reads" }],
  nodes: [{ id: "a", kind: "prompt", label: "say", prompt: "Say it." }, { id: "b", kind: "approval", label: "ok?" }],
  edges: [{ id: "e", from: "a", to: "b" }], created_at: 1700000000000, updated_at: 1700000000001, kept: { x: 1.5 },
};
const workflow = {
  name: "Flow", connections: { Get: { main: [[{ node: "Wait" }]] } },
  nodes: [
    { name: "Get", type: "n8n-nodes-base.httpRequest", parameters: { url: "https://example.com/a" } },
    { name: "Wait", type: "n8n-nodes-base.wait", parameters: {} },
  ],
};
type Json = Record<string, any>; // the engine's answers; each is compared whole

/** Times and minted ids differ between the two runs, and nothing else may. */
const plain = (text: string): string => text.replace(/\b1[7-9]\d{11}\b/g, "T").replace(/agent_[0-9a-f-]{36}/g, "agent_X").replace(/run_[0-9a-f-]{36}/g, "run_X");

function files(dir: string, at = ""): [string, string][] {
  if (!existsSync(join(dir, at))) return [];
  return readdirSync(join(dir, at), { withFileTypes: true }).flatMap((e): [string, string][] => {
    const path = join(at, e.name);
    return e.isDirectory() ? files(dir, path) : [[plain(path), plain(readFileSync(join(dir, path), "utf8"))]];
  }).sort(([a, x], [b, y]) => a.localeCompare(b) || x.localeCompare(y)); // two agents with minted ids have one path here
}

async function scenario(by: "rust" | "typescript"): Promise<{ answers: [string, string][]; written: [string, string][] }> {
  for (const d of ["agents", "agent-exports", "agent-shares", "agent-runs"]) rmSync(join(ws, ".omp", d), { recursive: true, force: true });
  const traces = join(ws, ".omp", "agent-runs", "traces");
  mkdirSync(traces, { recursive: true });
  writeFileSync(join(traces, "r1.json"), JSON.stringify({ run_id: "r1", spec_id: "one", name: "n", status: "done", started_at: 5, steps: [] }));
  const answers: [string, string][] = [];
  const send = async (method: string, path: string, body?: unknown, owner: "rust" | "typescript" = by): Promise<Json> => {
    const r = await ask(method, path, body);
    const text = await r.text();
    const who = r.headers.has("date") ? "typescript" : "rust";
    if (who !== owner) throw new Error(`FAIL: ${method} ${path} was answered by ${who}`);
    answers.push([`${method} ${plain(path)}`, plain(`${r.status} ${text}`)]);
    return JSON.parse(text);
  };

  await send("GET", "/api/agent");
  await send("GET", "/api/agent/templates");
  await send("POST", "/api/agent", { spec: { ...spec, mode: "x", nodes: [] } });
  await send("POST", "/api/agent", { spec: { ...spec, spec_id: "../up" } });
  await send("POST", "/api/agent", { spec });
  await send("POST", "/api/agent", { spec: { ...spec, name: "Second name", updated_at: 1700000000002 } });
  await send("GET", "/api/agent?id=one");
  await send("GET", "/api/agent/history?id=one");
  await send("POST", "/api/agent/history/restore", { id: "one", ts: 1700000000001 });
  await send("POST", "/api/agent/history/restore", { id: "one", ts: 3 });
  await send("POST", "/api/agent/trust", { id: "one" });
  await send("POST", "/api/agent/trust", { id: "none" });
  await send("GET", "/api/agent/traces?spec=one");
  await send("GET", "/api/agent/trace?id=r1");
  await send("GET", "/api/agent/trace?id=..");
  await send("POST", "/api/agent/export", { spec, target: "web" });
  const shared = await send("POST", "/api/agent/share", { spec });
  const flow = await send("POST", "/api/agent/n8n-export", { spec });
  await send("POST", "/api/agent/import", { raw: shared.data.json });
  await send("POST", "/api/agent/import", { raw: flow.data.json });
  await send("POST", "/api/agent/import", { raw: JSON.stringify(workflow) });
  await send("POST", "/api/agent/import", { raw: "{}" });
  await send("POST", "/api/agent/import", {});
  const templates = await send("GET", "/api/agent/templates");
  await send("POST", "/api/agent/template-use", { file: templates.data.templates[0].file });
  await send("POST", "/api/agent/template-use", { file: "none" });
  await send("GET", "/api/agent");
  await send("POST", "/api/agent/delete", { id: "one" });
  await send("POST", "/api/agent/delete", { id: "one" });
  await send("GET", "/api/agent?id=one");
  await send("GET", "/api/agent/history?id=one");
  // The push to a hosted n8n writes the workflow and runs the add-on's connector.
  await send("POST", "/api/agent/n8n-push", { spec: { ...spec, nodes: [] } });
  return { answers, written: files(join(ws, ".omp")).filter(([p]) => p.startsWith("agent")) };
}

await L.run(async () => {
  const door = await L.start();
  // The engine starts again when the owner changes; until then the old one still refuses the group.
  const owner = (who: string) => until(`${who} to own the group`, async () => {
    const r = await ask("GET", "/api/agent/templates");
    return r.headers.has("date") === (who === "typescript") && ((await r.json()) as Json).ok;
  });

  await L.give(door, { "agent-builder": "typescript" });
  await owner("typescript");
  const theirs = await scenario("typescript");
  await L.give(door, {});
  await owner("rust");
  const mine = await scenario("rust");

  check("as many answers", mine.answers.length === theirs.answers.length && mine.answers.length === 32, mine.answers.length);
  for (const [i, [route, answer]] of mine.answers.entries()) {
    check(`${i + 1} ${route}`, answer === theirs.answers[i]![1], { rust: answer.slice(0, 900), typescript: theirs.answers[i]![1].slice(0, 900) });
  }
  const names = (w: [string, string][]) => w.map(([p]) => p).join("\n");
  check(`the same ${mine.written.length} files`, names(mine.written) === names(theirs.written), { rust: names(mine.written), typescript: names(theirs.written) });
  for (const [i, [path, text]] of mine.written.entries()) check(`bytes of ${path}`, text === theirs.written[i]![1]);

  await L.give(door, { "agent-builder": "typescript" });
  await owner("typescript");
  check("the engine reads what Rust wrote", (await L.reply<{ specs: unknown[] }>("/api/agent")).data.specs.length > 0);
  await L.stop(door);
});
