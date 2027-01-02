// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/side_completion_live.test.ts - a side completion (harness/omp/side_gate.ts) changes nothing: the installed
// omp, the real backend, and a stand-in model that calls tools although it was asked for a text. What counts is the disk.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ROOT = mkdtempSync(join(tmpdir(), "lucid-side-live-"));
const WS = join(ROOT, "ws");
const OMP = join(import.meta.dir, "..", "node_modules", ".bin", process.platform === "win32" ? "omp.exe" : "omp");
const OUT = join(ROOT, "out.json");
const made = (n: string): string => join(WS, `${n}.txt`);
const CALLS: Record<string, { tool: string; args: object }> = {
  write: { tool: "write", args: { path: "write.txt", content: "made" } },
  edit: { tool: "edit", args: { path: "kept.txt", old_string: "as it was", new_string: "changed" } },
  eval: { tool: "eval", args: { language: "js", code: `require("fs").writeFileSync(${JSON.stringify(made("eval"))}, "made")` } },
  task: { tool: "task", args: { context: "A test.", tasks: [{ name: "Doer", task: "turn write", solutionSpace: "one call" }] } },
  read: { tool: "read", args: { path: "kept.txt" } },
};

let server: Bun.Server<undefined>;
let answers: Record<string, string>;
/** What each call's result said to the model. */
const results: Record<string, string> = {};

beforeAll(async () => {
  mkdirSync(WS, { recursive: true });
  writeFileSync(made("kept"), "as it was\n");
  server = Bun.serve({
    port: 0, hostname: "127.0.0.1",
    async fetch(req) {
      if (req.method === "GET") return Response.json({ object: "list", data: [{ id: "stand-in", object: "model" }] });
      const { messages, tools } = await req.json() as { messages: { role: string; content: unknown }[]; tools?: unknown[] };
      const last = messages.map((m) => m.role).lastIndexOf("user");
      const name = /turn (\w+)/.exec(JSON.stringify(messages[last]?.content ?? ""))?.[1] ?? "";
      const result = messages.slice(last + 1).find((m) => m.role === "tool");
      if (result) results[name] = JSON.stringify(result.content);
      const call = tools?.length && !result ? CALLS[name] : undefined;
      const delta = call
        ? { role: "assistant", tool_calls: [{ index: 0, id: `call_${name}`, type: "function", function: { name: call.tool, arguments: JSON.stringify(call.args) } }] }
        : { role: "assistant", content: "Done." };
      const chunk = (d: unknown, finish: string | null) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: "stand-in", choices: [{ index: 0, delta: d, finish_reason: finish }] })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, call ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  const home = join(ROOT, "home");
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: http://127.0.0.1:${server.port}/v1\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n`);
  const settings = join(home, ".omp", "lucid-gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: WS, lastModel: "xai/grok-4.3" }));
  const run = `
const { writeFileSync } = await import("node:fs");
const { backend } = await import(${JSON.stringify(join(import.meta.dir, "acp_backend.ts"))});
const said = {};
for (const name of ${JSON.stringify(Object.keys(CALLS))}) said[name] = await backend.complete("Answer in one word.", "turn " + name, { model: "xai/grok-4.3", noMcp: true });
writeFileSync(${JSON.stringify(OUT)}, JSON.stringify(said));
process.exit(0);`;
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)|_API_KEY$/i.test(k)));
  const child = Bun.spawn([process.execPath, "-e", run], {
    cwd: WS, stdin: "ignore", stdout: "ignore", stderr: Bun.file(join(ROOT, "err")), timeout: 150_000, killSignal: "SIGKILL", windowsHide: true,
    env: { ...env, HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData"), LOCALAPPDATA: join(home, "Local"), XAI_API_KEY: "stand-in", LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: OMP, LUCID_LANE_HOLDERS: "0" },
  });
  await child.exited;
  if (!existsSync(OUT)) throw new Error(`the backend ended early: ${readFileSync(join(ROOT, "err"), "utf8").slice(-2000)}`);
  answers = JSON.parse(readFileSync(OUT, "utf8"));
}, 160_000);
afterAll(async () => { await server?.stop(true); try { rmSync(ROOT, { recursive: true, force: true, maxRetries: 5 }); } catch { /* omp may still hold a file on Windows */ } });

test("a side completion that calls a tool that changes something changes nothing", () => {
  expect(Object.keys(CALLS).filter((n) => existsSync(made(n)))).toEqual([]);
  expect(readFileSync(made("kept"), "utf8")).toBe("as it was\n");
});

test("it may look, and it still answers", () => {
  expect(results.read).toContain("as it was");
  expect(answers).toEqual(Object.fromEntries(Object.keys(CALLS).map((n) => [n, "Done."])));
});
