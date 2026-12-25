// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tests/support/model.ts - a model on this machine for tests/omp_real.rs, as two providers: `/chosen/v1` and `/other/v1`.
//   bun model.ts <folder>   writes its address to <folder>/address and each request to <folder>/requests; ends with stdin
// A prompt with `CALLS:<hex of [[tool, args], ...]>` gets these calls one after the other, then a closing text. One
// with FAIL gets status 500 from `/chosen`, one with SLOW its answer after a second. What omp sends to `/otel` is
// kept in <folder>/telemetry.

import { appendFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

interface Request { model?: string; tools?: { function?: { name?: string } }[]; messages?: { role: string; content?: string | { text?: string }[] | null; tool_calls?: unknown[] }[] }

const folder = process.argv[2]!;
const server = Bun.serve({
  port: 0, hostname: "127.0.0.1", idleTimeout: 0,
  async fetch(r) {
    const { pathname } = new URL(r.url);
    if (pathname.startsWith("/otel/")) {
      appendFileSync(join(folder, "telemetry"), Buffer.from(await r.arrayBuffer()));
      return new Response("");
    }
    if (!pathname.endsWith("/chat/completions")) return Response.json({ data: [{ id: "m", object: "model" }] });
    const body = await r.json() as Request;
    const messages = body.messages ?? [];
    const text = messages.map((m) => typeof m.content === "string" ? m.content : (m.content ?? []).map((c) => c.text ?? "").join("\n")).join("\n");
    const provider = pathname.split("/")[1];
    appendFileSync(join(folder, "requests"), `${JSON.stringify({ provider, tools: (body.tools ?? []).map((t) => t.function?.name), text })}\n`);
    if (provider === "chosen" && text.includes("FAIL")) return Response.json({ error: { message: "overloaded" } }, { status: 500 });
    if (text.includes("SLOW")) await Bun.sleep(1000);
    const list = /CALLS:([0-9a-f]+)(?=\s|$)/.exec(text)?.[1];
    const calls = list && body.tools?.length ? JSON.parse(Buffer.from(list, "hex").toString()) as [string, object][] : [];
    const n = messages.filter((m) => m.role === "assistant" && m.tool_calls?.length).length;
    const call = calls[n];
    const delta = call ? { role: "assistant", content: null, tool_calls: [{ index: 0, id: `c${n}_${Date.now()}`, type: "function", function: { name: call[0], arguments: JSON.stringify(call[1]) } }] } : { role: "assistant", content: `by ${provider}` };
    const chunk = (d: object, end: string | null): string => `data: ${JSON.stringify({ id: "x", object: "chat.completion.chunk", created: 1, model: "m", choices: [{ index: 0, delta: d, finish_reason: end }] })}\n\n`;
    return new Response(`${chunk(delta, null)}${chunk({}, call ? "tool_calls" : "stop")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
  },
});
writeFileSync(join(folder, "address"), `http://127.0.0.1:${server.port}`);
process.stdin.resume();
process.stdin.on("end", () => process.exit(0));
