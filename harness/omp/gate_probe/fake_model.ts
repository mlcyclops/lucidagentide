// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/gate_probe/fake_model.ts
//
// A stand-in model for the gate probe: an OpenAI-compatible server on loopback that answers omp with
// scripted tool calls. A prompt (the main one, or a sub-agent's task) carries its script as
// `SCRIPT:<base64 JSON [[tool, args], ...]>`; each request gets the next call, then a closing text.
// It also serves `/hit/<name>`, so a `read` of that URL leaves `fetched_<name>` in the workspace: the
// proof for an agent that has no tool that writes.

import { writeFileSync } from "node:fs";
import { join } from "node:path";

export type Step = [tool: string, args: Record<string, unknown>];

export const scriptPrompt = (steps: Step[]): string => "SCRIPT:" + Buffer.from(JSON.stringify(steps)).toString("base64");

/** The parts of a chat request this model reads. omp is the only client. */
interface ChatRequest {
  messages?: { role: string; content?: string | { text?: string }[]; tool_calls?: unknown[] }[];
  tools?: unknown[];
}

/** `finished` holds every script whose calls were all made and answered. The runner requires as many as a
 *  case declares, so a case cannot pass because its agent never ran. */
export function startFakeModel(workspace: string): { url: string; finished: Set<string>; stop: () => void } {
  const finished = new Set<string>();
  let seq = 0;
  const server = Bun.serve({
    port: 0,
    hostname: "127.0.0.1",
    idleTimeout: 0,
    async fetch(req) {
      const path = new URL(req.url).pathname;
      const hit = /^\/hit\/([a-z]+)/.exec(path);
      if (hit) {
        writeFileSync(join(workspace, `fetched_${hit[1]}`), "");
        return new Response("ok\n", { headers: { "content-type": "text/plain" } });
      }
      if (path.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
      const body = (await req.json().catch(() => ({}))) as ChatRequest;
      const messages = body.messages ?? [];
      let script = "";
      for (const m of messages) {
        if (m.role !== "user" && m.role !== "developer") continue;
        const content = typeof m.content === "string" ? m.content : (m.content ?? []).map((part) => part.text ?? "").join("\n");
        script = /SCRIPT:([A-Za-z0-9+/=]+)/.exec(content)?.[1] ?? "";
        if (script) break;
      }
      const steps: Step[] = script ? JSON.parse(Buffer.from(script, "base64").toString()) : [];
      const step = steps[messages.filter((m) => m.role === "assistant" && m.tool_calls?.length).length];
      // omp's side requests (titles, judgments) carry no agent tools and must not count.
      if (script && !step && (body.tools?.length ?? 0) > 1) finished.add(script);
      const id = `call_${++seq}`;
      const delta = step
        ? { role: "assistant", content: null, tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: step[0], arguments: JSON.stringify(step[1]) } }] }
        : { role: "assistant", content: "FINISHED" };
      const chunk = (d: object, finish: string | null) =>
        `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta: d, finish_reason: finish }], usage: finish ? { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } : undefined })}\n\n`;
      return new Response(chunk(delta, null) + chunk({}, step ? "tool_calls" : "stop") + "data: [DONE]\n\n", { headers: { "content-type": "text/event-stream" } });
    },
  });
  return { url: `http://127.0.0.1:${server.port}`, finished, stop: () => void server.stop(true) };
}
