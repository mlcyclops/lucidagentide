// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Prepares a real `omp acp` for tests/real_omp.rs: a temporary home and workspace, and a model on loopback that
// answers with the script a prompt carries. Nothing leaves the machine: the proxy variables point at a closed port.
//
//   bun native/crates/lucid-jobs/diff/real_omp.ts <omp package folder> <root folder>
//
// Prints one JSON line `{ cmd, args, env, cwd, version }`, how to start omp, and serves the model until its
// standard input closes.
//
// A prompt carries `SCRIPT:<base64 JSON>`, a list of steps. Every request of a session gets the next one:
//   ["say", { "text": "..." }]   an answer, which ends the turn
//   ["bash", { "command": ... }]  any other name: a call of that tool with these arguments
// `"wait": <ms>` in the arguments of a step holds the reply back that long. After the last step every answer is
// "FINISHED". Each reply reports 1000 tokens in and 500 out, which the price below makes 0.15 dollars.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

type Step = [tool: string, args: Record<string, unknown>];
interface ChatRequest { messages?: { role: string; content?: string | { text?: string }[] }[] }

const [pkg, root] = process.argv.slice(2);
if (!pkg || !root) throw new Error("usage: real_omp.ts <omp package folder> <root folder>");
const manifest = JSON.parse(readFileSync(join(pkg, "package.json"), "utf8")) as { version: string; bin: { omp: string } };
const home = join(root, "home");
const workspace = join(root, "ws");
for (const d of [join(home, ".omp", "agent"), workspace, join(root, "data")]) mkdirSync(d, { recursive: true });
Bun.spawnSync(["git", "init", "-q", workspace]);

let seq = 0;
const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  idleTimeout: 0,
  async fetch(req) {
    if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
    const messages = ((await req.json().catch(() => ({}))) as ChatRequest).messages ?? [];
    let script = "";
    for (const m of messages) {
      if (m.role !== "user" && m.role !== "developer") continue;
      const content = typeof m.content === "string" ? m.content : (m.content ?? []).map((part) => part.text ?? "").join("\n");
      script = /SCRIPT:([A-Za-z0-9+/=]+)/.exec(content)?.[1] ?? "";
      if (script) break;
    }
    const steps: Step[] = script ? JSON.parse(Buffer.from(script, "base64").toString()) : [];
    const step = steps[messages.filter((m) => m.role === "assistant").length] ?? ["say", { text: "FINISHED" }];
    const { wait, ...args } = step[1] as { wait?: number };
    if (wait) await Bun.sleep(wait);
    const id = `call_${++seq}`;
    const tool = step[0] !== "say";
    const delta = tool
      ? { role: "assistant", content: null, tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: step[0], arguments: JSON.stringify(args) } }] }
      : { role: "assistant", content: String((args as { text?: string }).text ?? "") };
    const chunk = (d: object, finish: string | null) =>
      `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta: d, finish_reason: finish }], usage: finish ? { prompt_tokens: 1000, completion_tokens: 500, total_tokens: 1500 } : undefined })}\n\n`;
    return new Response(chunk(delta, null) + chunk({}, tool ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
  },
});

const url = `http://127.0.0.1:${server.port}`;
writeFileSync(
  join(home, ".omp", "agent", "models.yml"),
  `providers:\n  fake:\n    baseUrl: ${url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n        cost:\n          input: 100\n          output: 100\n          cacheRead: 0\n          cacheWrite: 0\n`,
);
writeFileSync(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");

console.log(JSON.stringify({
  cmd: process.execPath,
  args: [join(pkg, manifest.bin.omp), "acp", "--no-title", "--no-lsp", "--model", "fake/fake-1"],
  cwd: workspace,
  version: manifest.version,
  env: {
    HOME: home,
    TMPDIR: root,
    TERM: "dumb",
    HTTP_PROXY: "http://127.0.0.1:9",
    HTTPS_PROXY: "http://127.0.0.1:9",
    NO_PROXY: "127.0.0.1,localhost",
    OMP_DAEMON_IDLE_GRACE_MS: "500",
    OMP_DAEMON_RESUME_LEASE_GRACE_MS: "500",
  },
}));

for await (const _ of Bun.stdin.stream()) { /* until the test is over */ }
server.stop(true);
