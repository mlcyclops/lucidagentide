// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/session_start/model.ts - a local stand-in for a model provider.
// The prompt carries SCRIPT:<base64 of [[tool, args], ...]>; each request is answered with the next tool call,
// then with the text FINISHED. A request that does not offer the scripted tool gets the text.

type Block = { text?: string };
type Message = { role: string; content?: string | Block[]; tool_calls?: unknown[] };
type Body = { messages?: Message[]; tools?: { function?: { name?: string } }[] };

const text = (c: Message["content"]): string => (typeof c === "string" ? c : (c ?? []).map((b) => b.text ?? "").join("\n"));

/** The text a prompt carries so the model calls these tools in this order. */
export const script = (calls: [string, Record<string, unknown>][]): string => `SCRIPT:${Buffer.from(JSON.stringify(calls)).toString("base64")}`;

/** `asked` holds the text of every request the model got; a test empties it before a run. */
export function startModel() {
  let seq = 0;
  const asked: string[] = [];
  const server = Bun.serve({
    port: 0, hostname: "127.0.0.1", idleTimeout: 0,
    async fetch(req) {
      if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
      const body = (await req.json().catch(() => ({}))) as Body;
      const messages = body.messages ?? [];
      asked.push(JSON.stringify(body));
      // The newest scripted prompt counts, and the calls since then: a loaded session has the earlier ones too.
      const scripted = (m: Message): RegExpExecArray | null => (m.role === "assistant" || m.role === "tool" ? null : /SCRIPT:([A-Za-z0-9+/=]+)/.exec(text(m.content)));
      const from = messages.findLastIndex(scripted);
      const hit = from < 0 ? null : scripted(messages[from]!);
      const calls = hit ? (JSON.parse(Buffer.from(hit[1]!, "base64").toString()) as [string, unknown][]) : [];
      const step = calls[messages.slice(from + 1).filter((m) => m.role === "assistant" && m.tool_calls?.length).length];
      const call = step && body.tools?.some((t) => t.function?.name === step[0]) ? step : null;
      const id = `call_${++seq}`;
      const delta = call
        ? { role: "assistant", content: null, tool_calls: [{ index: 0, id, type: "function", function: { name: call[0], arguments: JSON.stringify(call[1]) } }] }
        : { role: "assistant", content: "FINISHED" };
      const chunk = (d: unknown, end: string | null) => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta: d, finish_reason: end }], ...(end ? { usage: { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } } : {}) })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, call ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  return { port: server.port, asked, stop: () => server.stop(true) };
}
