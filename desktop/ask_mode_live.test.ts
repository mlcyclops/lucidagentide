// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/ask_mode_live.test.ts - P-ASK.2 (ADR-0863): the installed omp, the real backend and a stand-in model that
// asks for one tool call. What a user sees and what is on the disk, for calls omp asks about on either route.
// The backend runs in a child process with a home folder of its own.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer, { type Browser } from "puppeteer-core";

const ROOT = mkdtempSync(join(tmpdir(), "lucid-ask-live-"));
const WS = join(ROOT, "ws");
const OMP = join(import.meta.dir, "..", "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp");
const OUT = join(ROOT, "out.json");
const at = (name: string): string => join(WS, name);

interface Turn { mode: "agent" | "ask"; tool: string; args: Record<string, unknown>; allow: boolean; siteChoice?: string }
interface Seen { cards: { tool: string; detail: string; exec?: boolean; egress?: boolean }[]; blocks: string[] }

const js = (file: string): string => `require("fs").writeFileSync(${JSON.stringify(at(file))}, "ran")`;
const TURNS: Record<string, Turn> = {
  askWriteDenied: { mode: "ask", tool: "write", args: { path: "w1.txt", content: "new" }, allow: false },
  askWriteAllowed: { mode: "ask", tool: "write", args: { path: "w2.txt", content: "new" }, allow: true },
  askEditDenied: { mode: "ask", tool: "edit", args: { path: "have.txt", old_string: "old text", new_string: "changed" }, allow: false },
  askEvalDenied: { mode: "ask", tool: "eval", args: { language: "js", code: js("e1.txt") }, allow: false },
  askRead: { mode: "ask", tool: "read", args: { path: "have.txt" }, allow: false },
  agentWrite: { mode: "agent", tool: "write", args: { path: "w3.txt", content: "new" }, allow: false },
  agentEvalDenied: { mode: "agent", tool: "eval", args: { language: "js", code: js("e2.txt") }, allow: false },
  agentEvalAllowed: { mode: "agent", tool: "eval", args: { language: "js", code: js("e3.txt") }, allow: true },
};
const browserTurn = (code: string, siteChoice?: string): Turn => ({ mode: "agent", tool: "eval", args: { language: "js", code }, allow: true, siteChoice });
const chrome = process.env.PUPPETEER_EXECUTABLE_PATH ?? (process.platform === "win32" ? "C:/Program Files/Google/Chrome/Application/chrome.exe" : "");
const headless = !!chrome && existsSync(chrome);

const run = (out: string): string => `
const { writeFileSync } = await import("node:fs");
const { backend } = await import(${JSON.stringify(join(import.meta.dir, "acp_backend.ts"))});
const seen = {};
// omp's first start in a new home can take longer than the backend waits for one.
for (let i = 0; i < 3; i++) { try { await backend.getModes(); break; } catch { /* the first turn reports it */ } }
try {
  for (const [name, turn] of Object.entries(${JSON.stringify(TURNS)})) {
    const s = seen[name] = { cards: [], blocks: [] };
    await backend.setUiMode(turn.mode);
    await backend.prompt("turn " + name, (e) => {
      if (e.type === "block") s.blocks.push(e.tool + ": " + e.reason);
      if (e.type !== "permission") return;
      s.cards.push({ tool: e.tool, detail: e.detail, exec: e.exec, egress: e.egress });
      const o = e.options.find((x) => /reject|deny|block/i.test(x.kind + x.optionId) !== turn.allow);
      const choice = e.egress && turn.siteChoice ? turn.siteChoice : e.tool === "browser" && !e.egress ? null : turn.allow ? o.optionId : null;
      setTimeout(() => backend.resolvePermission(e.id, choice), 0);
    });
  }
} catch (e) { seen.error = String(e && e.stack || e); }
writeFileSync(${JSON.stringify(out)}, JSON.stringify(seen));
process.exit(0);`;

let model: ReturnType<typeof Bun.serve>;
let chromium: Browser | undefined;
let seen: Record<string, Seen> & { error?: string };
const toolResults: Record<string, unknown> = {};

beforeAll(async () => {
  mkdirSync(WS, { recursive: true });
  writeFileSync(at("have.txt"), "old text\n");
  model = Bun.serve({
    port: 0, hostname: "127.0.0.1",
    async fetch(req) {
      if (new URL(req.url).pathname.startsWith("/browser/")) return new Response("<title>Permission regression page</title>", { headers: { "content-type": "text/html" } });
      if (req.method === "GET") return Response.json({ object: "list", data: [{ id: "stand-in", object: "model" }] });
      const body = await req.json() as { messages: { role: string; content: unknown }[]; tools?: unknown[] };
      const last = body.messages.map((m) => m.role).lastIndexOf("user");
      const name = /turn (\w+)/.exec(JSON.stringify(body.messages[last]?.content ?? ""))?.[1] ?? "";
      const result = body.messages.slice(last + 1).find((m) => m.role === "tool");
      if (result && name.startsWith("browser")) toolResults[name] = result.content;
      const turn = body.tools?.length && !result ? TURNS[name] : undefined;
      const delta = turn
        ? { role: "assistant", tool_calls: [{ index: 0, id: `call_${name}`, type: "function", function: { name: turn.tool, arguments: JSON.stringify(turn.args) } }] }
        : { role: "assistant", content: "Done." };
      const chunk = (d: unknown, finish: string | null) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: "stand-in", choices: [{ index: 0, delta: d, finish_reason: finish }] })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, turn ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  if (headless) {
    const url = (page: string) => JSON.stringify(`http://127.0.0.1:${model.port}/browser/${page}`);
    const open = (page: string) => `browser.open({ url: ${url(page)} })`;
    TURNS.browserDenied = browserTurn(`await ${open("blocked")}; ${js("blocked.txt")}`, "egress:deny");
    TURNS.browserAllowed = browserTurn(`
      const tab = await ${open("allowed")};
      const shot = await tab.screenshot({fullPage: true, silent: true});
      const title = await tab.title();
      if (!shot || title !== "Permission regression page") throw new Error("Capture returned " + JSON.stringify(shot) + " on " + title);
      ${js("screenshot.txt")}
    `, "egress:danger");
    TURNS.browserStanding = browserTurn(`
      await browser.tab().goto(${url("another")});
      if ((await browser.tabs()).some((tab) => tab.url === ${url("another")})) { ${js("standing.txt")} }
    `);
    TURNS.browserOperation = browserTurn(`await browser.tab().run(async () => document.title); ${js("ran-script.txt")}`);
  }
  const home = join(ROOT, "home");
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  if (headless) {
    chromium = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(ROOT, "chromium") });
    const cdpUrl = `http://${new URL(chromium.wsEndpoint()).host}`;
    writeFileSync(join(home, ".omp", "agent", "config.yml"), `browser:\n  cdpUrl: ${cdpUrl}\n`);
  }
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n`);
  const settings = join(home, ".omp", "lucid-gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));
  // Start with neither a site pin nor a global allow, independent of the product default.
  writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify({ entries: [], posture: { allowAll: false, allowWebSearch: true } }));
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)|_API_KEY$/i.test(k)));
  const child = Bun.spawn([process.execPath, "-e", run(OUT)], {
    cwd: WS, stdin: "ignore", stdout: Bun.file(join(ROOT, "log")), stderr: Bun.file(join(ROOT, "err")), timeout: 170_000, killSignal: "SIGKILL",
    env: { ...env, HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData"), LOCALAPPDATA: join(home, "Local"), XAI_API_KEY: "stand-in", LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: OMP },
  });
  await child.exited;
  if (!existsSync(OUT)) throw new Error(`the backend ended early: ${readFileSync(join(ROOT, "err"), "utf8").slice(-2000)}`);
  seen = JSON.parse(readFileSync(OUT, "utf8"));
  if (seen.error) throw new Error(seen.error);
}, 180_000);
afterAll(async () => { await chromium?.close(); await model?.stop(true); try { rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 }); } catch { /* omp may still hold a file on Windows */ } });

const on = (name: string): boolean => existsSync(at(name));

test("Ask mode: a write, an edit and eval wait for the user, and a no means nothing ran", () => {
  expect(seen.askWriteDenied!.cards).toMatchObject([{ tool: "write", detail: expect.stringContaining("w1.txt") }]);
  expect(on("w1.txt")).toBe(false);
  expect(seen.askEditDenied!.cards).toMatchObject([{ tool: "edit", detail: expect.stringMatching(/have\.txt\n[^]*old text[^]*changed/) }]);
  expect(readFileSync(at("have.txt"), "utf8")).toBe("old text\n");
  expect(seen.askEvalDenied!.cards).toMatchObject([{ exec: true, detail: expect.stringContaining("e1.txt") }]);
  expect(on("e1.txt")).toBe(false);
});

test("Ask mode: a yes runs the call once, and reading asks nothing", () => {
  expect(seen.askWriteAllowed!.cards).toHaveLength(1);
  expect(on("w2.txt")).toBe(true);
  expect(seen.askRead!.cards).toEqual([]);
});

test("Agent mode: a write goes on without a card, eval asks first (ADR-0066)", () => {
  expect(seen.agentWrite!.cards).toEqual([]);
  expect(on("w3.txt")).toBe(true);
  expect(seen.agentEvalDenied!.cards).toMatchObject([{ exec: true }]);
  expect(on("e2.txt")).toBe(false);
  expect(seen.agentEvalAllowed!.cards).toHaveLength(1);
  expect(on("e3.txt")).toBe(true);
});

test.skipIf(!headless)("the pinned browser opens and captures after an egress approval, with no fake website prompts", () => {
  const cards = (name: string) => seen[name]!.cards.filter(card => card.tool === "browser");
  expect(cards("browserDenied")).toMatchObject([{ egress: true, detail: expect.stringContaining("/browser/blocked") }]);
  expect(on("blocked.txt")).toBe(false);
  expect(cards("browserAllowed")).toMatchObject([{ egress: true, detail: expect.stringContaining("/browser/allowed") }]);
  expect(on("screenshot.txt"), JSON.stringify(toolResults.browserAllowed)).toBe(true);
  expect(cards("browserStanding")).toEqual([]);
  expect(on("standing.txt"), JSON.stringify(toolResults.browserStanding)).toBe(true);
  expect(cards("browserOperation")).toMatchObject([{ detail: expect.stringContaining('"action": "run"') }]);
  expect(cards("browserOperation")[0]?.egress).toBeUndefined();
  expect(on("ran-script.txt")).toBe(false);
});