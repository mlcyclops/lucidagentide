// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/web_read_live.test.ts - P-EGRESS.3 (ADR-0864): the installed omp, the real backend and a stand-in model that
// opens web pages with `read` and `grep`, itself and through a sub-agent. The pages are on this machine and counted, so
// a page that was not allowed must never have been asked for. The user's list of allowed sites has `localhost` only.
// The backend runs in a child process with a home folder of its own.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ROOT = mkdtempSync(join(tmpdir(), "lucid-web-live-"));
const WS = join(ROOT, "ws");
const OMP = join(import.meta.dir, "..", "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp");
const OUT = join(ROOT, "out.json");

/** What the agent of a turn calls, and what the user answers: an option of the card, or null to close it. */
interface Turn { tool: string; args: (page: string) => object; answer: string | null }
const childTask = (name: string) => () => ({ context: "A test.", tasks: [{ name: "Reader", task: `turn ${name}`, solutionSpace: "one call" }] });
const TURNS: Record<string, Turn> = {
  readNo: { tool: "read", args: (p) => ({ path: `${p}/readNo` }), answer: "egress:deny" },
  readClosed: { tool: "read", args: (p) => ({ path: `${p}/readClosed` }), answer: null },
  readYes: { tool: "read", args: (p) => ({ path: `${p}/readYes` }), answer: "egress:allow-once" },
  grepNo: { tool: "grep", args: (p) => ({ pattern: "page", path: `${p}/grepNo` }), answer: "egress:deny" },
  parentNo: { tool: "task", args: childTask("childNo"), answer: "egress:deny" },
  parentYes: { tool: "task", args: childTask("childYes"), answer: "egress:allow-once" },
  redirectNo: { tool: "read", args: (p) => ({ path: `${p.replace("127.0.0.1", "localhost")}/redirectNo-start` }), answer: "egress:deny" },
  file: { tool: "read", args: () => ({ path: "have.txt" }), answer: "egress:deny" },
};
const CHILDREN: Record<string, Turn> = {
  childNo: { tool: "read", args: (p) => ({ path: `${p}/childNo` }), answer: null },
  childYes: { tool: "read", args: (p) => ({ path: `${p}/childYes` }), answer: null },
};

const run = (page: string): string => `
const { writeFileSync } = await import("node:fs");
const { backend } = await import(${JSON.stringify(join(import.meta.dir, "acp_backend.ts"))});
const { parseWebTargets } = await import(${JSON.stringify(join(import.meta.dir, "web_read_policy.ts"))});
// The route of dev.ts, which starts far more than this test needs.
const engine = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 0, async fetch(req) {
  const b = await req.json();
  return Response.json({ ok: true, data: await backend.webRead(b.tool, parseWebTargets(b.targets), b.target === "master", req.signal) });
} });
process.env.LUCID_WEB_READ_URL = "http://127.0.0.1:" + engine.port + "/api/agent/web-read";
const seen = {};
for (let i = 0; i < 3; i++) { try { await backend.getModes(); break; } catch { /* the first turn reports it */ } }
try {
  await backend.setUiMode("agent");
  for (const [name, answer] of ${JSON.stringify(Object.entries(TURNS).map(([n, t]) => [n, t.answer]))}) {
    const cards = seen[name] = [];
    await backend.prompt("turn " + name, (e) => {
      if (e.type !== "permission") return;
      cards.push({ tool: e.tool, url: e.url, egress: e.egress, options: e.options.map((o) => o.optionId) });
      setTimeout(() => backend.resolvePermission(e.id, answer), 0);
    });
  }
} catch (e) { seen.error = String(e && e.stack || e); }
writeFileSync(${JSON.stringify(OUT)}, JSON.stringify(seen));
process.exit(0);`;

let server: Bun.Server<undefined>;
let page = "";
const hits: string[] = [];
let seen: Record<string, { tool: string; url: string; egress: boolean; options: string[] }[]> & { error?: string };

beforeAll(async () => {
  mkdirSync(WS, { recursive: true });
  writeFileSync(join(WS, "have.txt"), "a file\n");
  server = Bun.serve({
    port: 0, hostname: "127.0.0.1",
    async fetch(req) {
      const path = new URL(req.url).pathname;
      if (path === "/page/redirectNo-start") return Response.redirect(`${page}/redirectNo`);
      if (path.startsWith("/page/")) { hits.push(path.slice(6)); return new Response("the page's text\n", { headers: { "content-type": "text/plain" } }); }
      if (req.method === "GET") return Response.json({ object: "list", data: [{ id: "stand-in", object: "model" }] });
      const body = await req.json() as { messages: { role: string; content: unknown }[]; tools?: unknown[] };
      const last = body.messages.map((m) => m.role).lastIndexOf("user");
      const name = /turn (\w+)/.exec(JSON.stringify(body.messages[last]?.content ?? ""))?.[1] ?? "";
      const turn = body.tools?.length && !body.messages.slice(last + 1).some((m) => m.role === "tool") ? (TURNS[name] ?? CHILDREN[name]) : undefined;
      const delta = turn
        ? { role: "assistant", tool_calls: [{ index: 0, id: `call_${name}`, type: "function", function: { name: turn.tool, arguments: JSON.stringify(turn.args(page)) } }] }
        : { role: "assistant", content: "Done." };
      const chunk = (d: unknown, finish: string | null) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: "stand-in", choices: [{ index: 0, delta: d, finish_reason: finish }] })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, turn ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  page = `http://127.0.0.1:${server.port}/page`;
  const home = join(ROOT, "home");
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: http://127.0.0.1:${server.port}/v1\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n`);
  writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, entries: [{ id: "l", kind: "domain", pattern: "localhost", zone: "internal", scope: "always" }], posture: { allowAll: false, allowWebSearch: false } }));
  const settings = join(home, ".omp", "lucid-gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)|_API_KEY$/i.test(k)));
  const child = Bun.spawn([process.execPath, "-e", run(page)], {
    cwd: WS, stdin: "ignore", stdout: Bun.file(join(ROOT, "log")), stderr: Bun.file(join(ROOT, "err")), timeout: 170_000, killSignal: "SIGKILL",
    env: { ...env, HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData"), LOCALAPPDATA: join(home, "Local"), XAI_API_KEY: "stand-in", LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: OMP },
  });
  await child.exited;
  if (!existsSync(OUT)) throw new Error(`the backend ended early: ${readFileSync(join(ROOT, "err"), "utf8").slice(-2000)}`);
  seen = JSON.parse(readFileSync(OUT, "utf8"));
  if (seen.error) throw new Error(seen.error);
}, 180_000);
afterAll(async () => { await server?.stop(true); try { rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 }); } catch { /* omp may still hold a file on Windows */ } });

const card = (name: string, tool = "read") => [{ tool, url: `${page}/${name}`, egress: true, options: ["egress:allow-once", "egress:allow-site", "egress:danger", "egress:deny"] }];

test("read and grep show the website card, and a page the user did not allow is never asked for", () => {
  expect(seen.readNo).toEqual(card("readNo"));
  expect(seen.readClosed).toEqual(card("readClosed"));
  expect(seen.grepNo).toEqual(card("grepNo", "grep"));
  expect(hits.filter((h) => /^(readNo|readClosed|grepNo)/.test(h))).toEqual([]);
});

test("a yes opens the page", () => {
  expect(seen.readYes).toEqual(card("readYes"));
  expect(hits).toContain("readYes");
});

test("a sub-agent asks on the same card, and the answer holds for it", () => {
  expect(seen.parentNo).toEqual(card("childNo"));
  expect(hits.filter((h) => h.startsWith("childNo"))).toEqual([]);
  expect(seen.parentYes).toEqual(card("childYes"));
  expect(hits).toContain("childYes");
});

test("a site on the list cannot pass the agent on to one that is not", () => {
  expect(seen.redirectNo).toEqual(card("redirectNo"));
  expect(hits.filter((h) => h.startsWith("redirectNo"))).toEqual([]);
});

test("reading a file asks nothing", () => {
  expect(seen.file).toEqual([]);
});
