// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The offline model of tests/lane_view.rs with a real omp: an OpenAI-compatible server on loopback. A turn is one
// `write` of a three-line file, then one `bash` call that runs until the file <go> is there, then words.
// Usage: bun lane_view_model.ts <go> <file for the url>. It ends with its stdin.
import { writeFileSync } from "node:fs";

const [go, urlFile] = process.argv.slice(2) as [string, string];
const DONE = "data: [DONE]\n\n";
let made = 0;

const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  idleTimeout: 0,
  async fetch(req) {
    if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
    const body = (await req.json().catch(() => ({}))) as { messages?: { role: string }[]; tools?: unknown[] };
    const id = `c${++made}`;
    const chunk = (delta: object, finish: string | null): string => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }], usage: finish ? { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } : undefined })}\n\n`;
    const results = (body.messages ?? []).filter((m) => m.role === "tool").length;
    const calls: [string, object][] = [
      ["write", { path: "notes.md", content: "a\nb\nc\n" }],
      ["bash", { command: `while [ ! -e '${go}' ]; do sleep 0.05; done` }],
    ];
    // omp's side requests (titles, judgments) carry no agent tools.
    const call = (body.tools?.length ?? 0) < 2 ? undefined : calls[results];
    const delta = call
      ? { role: "assistant", tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: call[0], arguments: JSON.stringify(call[1]) } }] }
      : { role: "assistant", content: "done" };
    return new Response(chunk(delta, null) + chunk({}, call ? "tool_calls" : "stop") + DONE, { headers: { "content-type": "text/event-stream" } });
  },
});
writeFileSync(urlFile, `http://127.0.0.1:${server.port}`);
process.stdin.on("end", () => process.exit(0));
process.stdin.resume();
