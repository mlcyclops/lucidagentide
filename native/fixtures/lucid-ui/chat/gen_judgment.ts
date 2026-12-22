// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Golden pairs for native/crates/lucid-ui/src/areas/chat/judgment.rs, from the real TS modules.
import { failureNote } from "../../../../desktop/renderer/judgment_trace_view.ts";
import { answerSummary, backendLabel, judgmentPurpose, type TraceAnswer, type TraceQuestion } from "../../../../harness/judgment/trace.ts";

const choiceQ: TraceQuestion = { type: "choice", instructions: "pick", criteria: { low: "cheap", high: null, mid: "m" } };
const scoreQ: TraceQuestion = { type: "score", instructions: "rate", criteria: ["none", "some", "lots"] };
const noulQ: TraceQuestion = { type: "noul", instructions: "stopped?" };
const summaries: [TraceQuestion, TraceAnswer | undefined][] = [
  [choiceQ, undefined],
  [choiceQ, { type: "choice", choice: "high", probabilities: { high: 0.7, low: 0.2, extra: 0.1 }, confidence: 0.64 }],
  [noulQ, { type: "choice", choice: "b", probabilities: { a: 0.25, b: 0.75 }, confidence: 0.5 }],
  [noulQ, { type: "noul", noul: 0.125 }],
  [noulQ, { type: "noul", noul: 0.005 }],
  [noulQ, { type: "noul", noul: 0.994999 }],
  [scoreQ, { type: "score", score: 1.125, probabilities: { "0": 0.1, "1": 0.6, "2": 0.3 }, confidence: 0.9 }],
  [scoreQ, { type: "score", score: 1.5, probabilities: { "1": 0.5, "2": 0.5, "7": 0.0 }, confidence: 0.5 }],
  [scoreQ, { type: "score", score: 2.6, probabilities: { "": 0.4, x: 0.6 }, confidence: 0.1 }],
  [scoreQ, { type: "score", score: 0.015, probabilities: {}, confidence: 1 }],
  [choiceQ, { type: "score", score: 0.4999, probabilities: { "0": 1 }, confidence: 1 }],
];
const reports = [
  { backend: "typesafe", label: "typesafe/jev-latest", model: "jev-2" },
  { backend: "typesafe", label: "typesafe/jev-latest" },
  { backend: "typesafe", label: "typesafe/jev-latest", model: "" },
  { backend: "text", label: "anthropic/claude", provider: "anthropic", model: "opus" },
  { backend: "text", label: "anthropic/claude", provider: "", model: "opus" },
  { backend: "text", label: "anthropic/claude", provider: "anthropic", model: "" },
  { backend: "text", label: "local", provider: "ollama" },
] as const;
const ids = [["bucket"], ["level"], ["stopped"], ["bucket", "level"], ["file0", "matches"], ["file12"], ["matches"], ["file"], ["filex"], ["file1", "other"], []];
const errors = ["boom", "The operation was aborted", "Request timed out", "timeout after 5s", "TIMED OUT", "timedout", "time out", "times out"];
const out = {
  // Records travel as entry lists so the Rust side sees JS key order.
  summaries: summaries.map(([q, a]) => ({
    q: q.type === "choice" ? { ...q, criteria: Object.entries(q.criteria) } : q,
    a: a && a.type !== "noul" ? { ...a, probabilities: Object.entries(a.probabilities) } : a ?? null,
    out: answerSummary(q, a),
  })),
  labels: reports.map((r) => ({ r, out: backendLabel(r) })),
  purposes: ids.map((i) => ({ ids: i, out: judgmentPurpose({ questions: Object.fromEntries(i.map((id) => [id, noulQ])) }) })),
  failures: errors.map((e) => ({ error: e, out: failureNote(e, /abort|timed? ?out/i.test(e)) })),
};
await Bun.write(new URL("./judgment.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
