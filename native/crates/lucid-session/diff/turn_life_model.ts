// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The offline model of tests/turn_life_real.rs: an OpenAI-compatible server on loopback for a real omp. A prompt with
// LIFE:<key>:<steps>:<words>:<gap ms> asks for that many steps; each is some words `<key.step.word>`, one by one, and
// one bash call that adds `key.step` to the ledger. It ends with words alone. It acts on nothing but the conversation:
// what is done is what a result in the conversation says, a call without one is run, and only a call that a note names
// as cut off is checked first, as the note says. "Go on" continues the last key.
// Usage: bun turn_life_model.ts <ledger> <file for the url>. It ends with its stdin.
import { writeFileSync } from "node:fs";

interface Message { role: string; content?: string | { text?: string }[]; tool_calls?: { function: { arguments: string } }[] }

const [ledger, urlFile] = process.argv.slice(2) as [string, string];
const textOf = (m: Message): string => typeof m.content === "string" ? m.content : (m.content ?? []).map((p) => p.text ?? "").join("\n");
const DONE = "data: [DONE]\n\n";
let made = 0;

const server = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  idleTimeout: 0,
  async fetch(req) {
    if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
    const body = (await req.json().catch(() => ({}))) as { messages?: Message[]; tools?: unknown[] };
    const messages = body.messages ?? [];
    const id = `c${process.pid}_${Date.now().toString(36)}_${++made}`;
    const chunk = (delta: object, finish: string | null): string => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }], usage: finish ? { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } : undefined })}\n\n`;
    const headers = { "content-type": "text/event-stream" };
    const asked = messages.filter((m) => m.role === "user" || m.role === "developer").map(textOf);
    const last = asked.flatMap((t) => [...t.matchAll(/LIFE:(\w+):(\d+):(\d+):(\d+)/g)]).at(-1);
    // omp's side requests (titles, judgments) carry no agent tools.
    if (!last || (body.tools?.length ?? 0) < 2) return new Response(chunk({ role: "assistant", content: "ok" }, null) + chunk({}, "stop") + DONE, { headers });
    const [, key, steps, words, gap] = last as unknown as [string, string, string, string, string];
    const results = messages.filter((m) => m.role === "tool").map(textOf);
    const done = (n: number): boolean => results.some((r) => r.includes(`did ${key}.${n};`));
    const cutOff = new Set(asked.flatMap((t) => [...t.matchAll(new RegExp(`Tool call, [^\\n]*?${key}\\.(\\d+) `, "g"))]).map((m) => Number(m[1])));
    let step = 0;
    while (step < Number(steps) && done(step)) step++;
    const name = `${key}.${step}`;
    const run = `echo ${name} >> ${ledger}; /bin/sleep 0.05`;
    const say = `echo 'did ${name};'`;
    const command = cutOff.has(step) ? `grep -qx ${name} ${ledger} || ( ${run} ); ${say}` : `${run}; ${say}`;
    const stream = new ReadableStream<string>({
      async start(out) {
        try {
          out.enqueue(chunk({ role: "assistant", content: "" }, null));
          for (let word = 0; word < Number(words); word++) {
            out.enqueue(chunk({ content: `<${name}.${word}>` }, null));
            await Bun.sleep(Number(gap));
          }
          const ends = step >= Number(steps);
          if (!ends) out.enqueue(chunk({ tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: "bash", arguments: JSON.stringify({ command }) } }] }, null));
          out.enqueue(chunk({}, ends ? "stop" : "tool_calls") + DONE);
          out.close();
        } catch { /* omp is gone */ }
      },
    });
    return new Response(stream.pipeThrough(new TextEncoderStream()), { headers });
  },
});
writeFileSync(`${urlFile}.new`, `http://127.0.0.1:${server.port}`);
await Bun.$`mv ${urlFile}.new ${urlFile}`.quiet();
process.stdin.resume();
process.stdin.on("end", () => { void server.stop(true); process.exit(0); });
