// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// Golden fixtures for the Rust Ask Lucid panel (native/crates/lucid-ui/src/areas/ask_lucid/wire.rs, panel.rs).
// Each body is captured from the real route pieces: `answerAskLucid` (desktop/ask_lucid_service.ts) with stub
// deps, wrapped in the real `ndjsonStream` (desktop/chat_stream.ts) the way dev.ts POST /api/ask-lucid does with
// `stream: true`. `meta` is the renderer's own `seenLine` and `request` the bridge's JSON.stringify of the body.
// Run from the repo root: bun native/fixtures/lucid-ui/ask_lucid/panel_gen.ts > native/fixtures/lucid-ui/ask_lucid/panel_golden.json

import { answerAskLucid, NOTHING_SEEN, type AskDeps, type AskReply } from "../../../../desktop/ask_lucid_service.ts";
import { parseQuestion } from "../../../../desktop/ask_lucid.ts";
import { ndjsonStream } from "../../../../desktop/chat_stream.ts";
import { BRIEF_QUESTION } from "../../../../desktop/ask_lucid_briefing.ts";
import * as panel from "../../../../desktop/renderer/ask_lucid_panel.ts";

const MODEL = "anthropic/claude-haiku-4-5";

function deps(answer: string, emit: (e: unknown) => void): AskDeps {
  let t = 1_000;
  return {
    fleetStatus: async () => ({ lanes: [{ id: "l1", name: "api", state: "running", task: "run the tests" }, { id: "l2", name: "ui", state: "idle" }] }),
    orbit: () => null,
    knowledge: async () => [],
    scan: async () => ({ block: false, reason: "" }),
    pinModel: () => ({ ok: true, model: MODEL }),
    onPhase: (p, model) => emit({ type: "phase", phase: p, ...(model ? { model } : {}) }),
    complete: async () => {
      emit({ type: "phase", phase: "starting" });
      emit({ type: "phase", phase: "writing" });
      return answer;
    },
    now: () => (t += 1_250),
  };
}

async function streamed(answer: string): Promise<{ body: string; reply: AskReply }> {
  let reply: AskReply | null = null;
  const res = ndjsonStream("ask-lucid", async (emit) => {
    reply = await answerAskLucid("What are my fleet agents doing right now?", [], deps(answer, emit));
    emit({ type: "reply", data: reply });
  });
  const body = await res.text();
  if (!reply) throw new Error("no reply");
  return { body, reply };
}

async function failed(): Promise<string> {
  const res = ndjsonStream("ask-lucid", async (emit) => {
    emit({ type: "phase", phase: "reading" });
    throw new Error("boom");
  });
  return res.text();
}

const out: Record<string, unknown> = {};
for (const [name, answer] of [
  ["answered", "**Two agents** are on the fleet.\n\n- `api` is running the tests\n- `ui` is idle\n\nNothing is waiting on you."],
  ["model_unavailable", ""],
  ["provider_http", 'Bedrock HTTP 403: {"message":"The security token included in the request is invalid."}'],
  ["provider_rate", "OpenAI HTTP 429: Too Many Requests"],
] as const) {
  const { body, reply } = await streamed(answer);
  out[name] = { body, ok: reply.ok, reply: reply.reply ?? null, error: reply.error ?? null, meta: panel.seenLine(reply) };
}
out.stream_failed = { body: await failed(), ok: false, reply: null, error: null, meta: "" };
// dev.ts: a refused question is answered as plain JSON, never streamed.
const q = parseQuestion("   ");
if (q.ok) throw new Error("blank question passed");
const refused: AskReply = { ok: false, error: q.error, seen: { ...NOTHING_SEEN }, withheld: [], actions: [], actionsDropped: 0 };
out.blank_question = { body: JSON.stringify({ ok: false, error: q.error, data: refused }), ok: false, reply: null, error: q.error, meta: panel.seenLine(refused) };
// seenLine on a fuller reply than the stub route makes: screen, picture, activity, sessions, withheld, timing ties.
out.seen_lines = [
  { seen: { lanes: 1, tasks: 1, hits: 1 }, withheld: [] },
  { seen: { lanes: 3, tasks: 0, hits: 2, screen: 4, activity: 2, sessions: 5 }, withheld: ["screen", "history", "other"], model: "claude-haiku-4-5", picture: "sent", timing: { readMs: 0, scanMs: 0, modelMs: 0, totalMs: 1250 } },
  { seen: { lanes: 0, tasks: 2, hits: 0, screen: 1, activity: 1, sessions: 1 }, withheld: ["fleet"], model: "m", picture: "too-big", timing: { readMs: 0, scanMs: 0, modelMs: 0, totalMs: 1450 } },
  { seen: { lanes: 2, tasks: 2, hits: 2 }, withheld: [], model: "m", timing: { readMs: 0, scanMs: 0, modelMs: 0, totalMs: 0 } },
  { seen: { lanes: 2, tasks: 2, hits: 2 }, withheld: [], model: "m", timing: { readMs: 0, scanMs: 0, modelMs: 0, totalMs: 2750 } },
].map((r) => ({ reply: r, line: panel.seenLine(r) }));
out.phase_lines = ["reading", "scanning", "queued", "starting", "writing", "asking", "other"].flatMap((p) => [
  { phase: p, model: "", line: panel.phaseLine(p, "") },
  { phase: p, model: "claude-haiku-4-5", line: panel.phaseLine(p, "claude-haiku-4-5") },
]);
out.wait_clock = [0, 999, 7_000, 72_500, 600_000].map((ms) => ({ ms, line: panel.waitClock(ms) }));
const turns = Array.from({ length: 14 }, (_, i) => ({ role: i % 2 ? "lucid" : "user", text: `turn "${i}"\n\\é` }));
out.requests = [
  { text: "Is anything waiting on me?", turns: [], brief: false },
  { text: "And now?", turns, brief: false },
  { text: BRIEF_QUESTION, turns: turns.slice(0, 2), brief: true },
].map((c) => ({ ...c, body: JSON.stringify({ text: c.text, history: panel.historyToSend(c.turns as never), ...(c.brief ? { brief: true } : {}), stream: true }) }));
out.suggestions = panel.ASK_SUGGESTIONS;
out.brief_question = BRIEF_QUESTION;
console.log(JSON.stringify(out, null, 2));
