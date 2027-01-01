// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The model of the real_*.ts programs that run the REAL omp: a small server that calls what the message says, so every
// call goes the whole way: model, omp, LUCID's part in omp, the engine, the card.

import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export interface Call { name: string; args: object }
interface Option { optionId: string; kind?: string }
export interface Event { type: string; id?: string; text?: string; detail?: string; options?: Option[] }
interface Message { role: string; content?: string | { text?: string }[]; tool_calls?: unknown }
export interface Turn { cards: Event[]; events: Event[] }
export type Answer = (card: Event, n: number) => string;

const ORDER = "CALL64:";
export const order = (calls: Call[]): string => ORDER + Buffer.from(JSON.stringify(calls)).toString("base64");
/** Messages with an answer of their own: 1 MB in 4,096 pieces, and one that never ends. */
export const LONG = "a long answer", HANGS = "an answer without an end";
/** 256 characters, others for each `n`: omp stops an answer that repeats itself. */
const piece = (n: number): string => `${Array.from({ length: 32 }, (_, i) => Bun.hash(`${n} ${i}`).toString(36).slice(0, 7)).join(" ")}\n`;
const words = (m: Message): string => typeof m.content === "string" ? m.content : (m.content ?? []).map((p) => p.text ?? "").join("\n");

/** What the last request held: the whole conversation as the model gets it. */
export let heard: string[] = [];
let made = 0;
/** The last order in the messages, one call per answer; "finished" when none is left. */
export const model = Bun.serve({
  port: 0, hostname: "127.0.0.1", idleTimeout: 0,
  async fetch(req) {
    if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
    if (req.method !== "POST") return new Response(null, { status: 404 });
    const { messages = [], tools = [] } = await req.json() as { messages?: Message[]; tools?: unknown[] };
    if (tools.length > 1) heard = messages.map(words);
    const id = `c${++made}`;
    const chunk = (delta: object, finish: string | null): string => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }], usage: finish ? { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } : undefined })}\n\n`;
    let at = -1, calls: Call[] = [];
    messages.forEach((m, i) => {
      const found = m.role === "user" || m.role === "developer" ? [...words(m).matchAll(/CALL64:([A-Za-z0-9+/=]+)/g)].at(-1) : undefined;
      if (found) { at = i; calls = JSON.parse(Buffer.from(found[1]!, "base64").toString()) as Call[]; }
    });
    const done = messages.slice(at + 1).filter((m) => m.role === "assistant" && m.tool_calls).length;
    const next = tools.length > 1 ? calls[done] : undefined;
    const last = tools.length > 1 ? words(messages.at(-1)!) : "";
    if (last.endsWith(HANGS)) return new Response(new ReadableStream({ start: (c) => c.enqueue(new TextEncoder().encode(chunk({ role: "assistant", content: "it begins" }, null))) }), { headers: { "content-type": "text/event-stream" } });
    if (last.endsWith(LONG)) return new Response(`${chunk({ role: "assistant", content: "" }, null)}${Array.from({ length: 4096 }, (_, i) => chunk({ content: piece(i) }, null)).join("")}${chunk({}, "stop")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
    const said = next
      ? chunk({ role: "assistant", content: "" }, null) + chunk({ tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: next.name, arguments: JSON.stringify(next.args) } }] }, null) + chunk({}, "tool_calls")
      : chunk({ role: "assistant", content: "finished" }, null) + chunk({}, "stop");
    return new Response(`${said}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
  },
});

/** Has omp, whose home folder is `home`, use the model, and nothing else. */
export function useModel(home: string): void {
  const agent = join(home, ".omp", "agent");
  mkdirSync(agent, { recursive: true });
  writeFileSync(join(agent, "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
  writeFileSync(join(agent, "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");
}

type Ask = (method: string, path: string, body?: unknown) => Promise<Response>;
/** Sends `text` and answers every card. */
export async function say(ask: Ask, text: string, answer: Answer, more: object = {}): Promise<Turn> {
  const r = await ask("POST", "/api/chat", { text, ...more });
  let all = "", seen = 0;
  const events = (): Event[] => all.slice(0, all.lastIndexOf("\n") + 1).split("\n").filter(Boolean).map((l) => JSON.parse(l) as Event);
  const cards = (): Event[] => events().filter((e) => e.type === "permission");
  for await (const piece of r.body!) {
    all += new TextDecoder().decode(piece);
    for (const card of cards().slice(seen)) await ask("POST", "/api/chat/permission", { id: card.id, optionId: answer(card, seen++) });
  }
  return { cards: cards(), events: events() };
}
/** The option of this kind, or the last one, which is a no. */
export const option = (kind: RegExp): Answer => (card) => card.options?.find((o) => kind.test(`${o.optionId} ${o.kind}`))?.optionId ?? card.options?.at(-1)?.optionId ?? "none";
export const yes = option(/once/), no = option(/deny|reject/);
