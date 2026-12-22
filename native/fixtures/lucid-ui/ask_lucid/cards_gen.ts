// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// Golden fixtures for the Rust Ask Lucid action cards (native/crates/lucid-ui/src/areas/ask_lucid/cards.rs).
// Reply bodies come from the real `answerAskLucid` (desktop/ask_lucid_service.ts) inside the real `ndjsonStream`;
// labels, detail rows, the dropped note and the image card states from the pure modules the renderer bundles.
// Run from the repo root: bun native/fixtures/lucid-ui/ask_lucid/cards_gen.ts > native/fixtures/lucid-ui/ask_lucid/cards_golden.json

import { answerAskLucid, type AskDeps } from "../../../../desktop/ask_lucid_service.ts";
import { ndjsonStream } from "../../../../desktop/chat_stream.ts";
import { ASK_KIND_LABEL, ASK_RISK_LABEL, actionDetails, type AskAction } from "../../../../desktop/ask_lucid_actions.ts";
import { droppedLine } from "../../../../desktop/renderer/ask_lucid_panel.ts";
import { imageCardState, imageForAction, NO_IMAGE_MODEL_LINE, IMAGE_MODELS_UNREAD_LINE } from "../../../../desktop/renderer/ask_image_card.ts";

const PNG = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==";

function deps(answer: string, emit: (e: unknown) => void): AskDeps {
  let t = 1_000;
  return {
    fleetStatus: async () => ({ lanes: [{ id: "l1", name: "api", state: "running" }, { id: "l2", name: "ui", state: "idle" }] }),
    orbit: () => ({ goal: { id: "g1", status: "active", tasks: [{ id: "t1", title: "Lint" }] } }),
    knowledge: async () => [],
    scan: async (text: string) => ({ block: text.includes("rm -rf"), reason: "dangerous" }),
    pinModel: () => ({ ok: true, model: "anthropic/claude-haiku-4-5" }),
    onPhase: (p, model) => emit({ type: "phase", phase: p, ...(model ? { model } : {}) }),
    complete: async () => answer,
    now: () => (t += 1_250),
  } as AskDeps;
}

async function streamed(answer: string, extras: Record<string, unknown> = {}): Promise<{ body: string; reply: unknown }> {
  let reply: unknown = null;
  const res = ndjsonStream("ask-lucid", async (emit) => {
    reply = await answerAskLucid("Set things up", [], deps(answer, emit), extras);
    emit({ type: "reply", data: reply });
  });
  return { body: await res.text(), reply };
}

const block = (actions: unknown[]): string => "```lucid-actions\n" + JSON.stringify(actions) + "\n```";
const ALL = [
  { kind: "spawn_lane", label: "Start a docs agent", why: "Nobody is on the docs.", params: { name: "docs", prompt: "Write the README.\nKeep it short." } },
  { kind: "add_orbit_task", label: "", why: "The goal needs tests.", params: { title: "Add tests", prompt: "Cover the parser.", outputContract: "A green test run", checks: ["tests pass", "$ cargo test"], assignee: "l1", dependsOn: ["t1"] } },
  { kind: "open_view", why: "", params: { view: "fleet" } },
  { kind: "prompt_lane", params: { laneId: "nope", text: "hi" } },
];

const out: Record<string, unknown> = {};
const with_actions = await streamed("I can start an agent and add a task.\n\n" + block(ALL));
out.with_actions = with_actions;
out.actions_only = await streamed(block([
  { kind: "prompt_lane", label: "Nudge ui", why: "It is idle.", params: { laneId: "l2", text: "Run the tests." } },
  { kind: "set_setting", why: "You asked.", params: { key: "sessions.autoArchive", value: true } },
  { kind: "set_setting", params: { key: "toolOutput.window", value: "8" } },
]));
out.edit_image = await streamed("I can make it blue.\n\n" + block([{ kind: "edit_image", why: "You asked for blue.", params: { image: 1, instruction: "Make the sky blue" } }]), { images: [PNG] });
out.scanned_out = await streamed("Cleanup.\n\n" + block([{ kind: "spawn_lane", params: { name: "x", prompt: "rm -rf /" } }]));

const actions = [with_actions, out.actions_only, out.edit_image].flatMap((s) => ((s as { reply: { actions?: AskAction[] } }).reply.actions ?? []));
out.details = actions.map((a) => ({ action: a, rows: actionDetails(a) }));
out.kind_labels = ASK_KIND_LABEL;
out.risk_labels = ASK_RISK_LABEL;
out.dropped = [0, 1, 2, 5].map((n) => ({ n, line: droppedLine(n) }));
const opt = (id: string, recommended: boolean) => ({ id, label: `Model ${id}`, provider: "openai", why: `Why ${id}`, recommended });
out.image_states = [
  { view: null, saved: null },
  { view: { options: [], blocked: "CUI lockdown is on, so images cannot be sent to a cloud image model." }, saved: null },
  { view: { options: [] }, saved: null },
  { view: { options: [opt("a", true)] }, saved: null },
  { view: { options: [opt("a", true), opt("b", false)] }, saved: "b" },
  { view: { options: [opt("a", true), opt("b", false)] }, saved: "gone" },
].map((c) => ({ ...c, state: imageCardState(c.view as never, c.saved) }));
out.no_model_line = NO_IMAGE_MODEL_LINE;
out.unread_line = IMAGE_MODELS_UNREAD_LINE;
out.image_for_action = [
  { urls: [PNG], n: 1 },
  { urls: [PNG], n: 2 },
  { urls: ["data:image/JPG;base64,AAAA"], n: 1 },
  { urls: ["not a url"], n: 1 },
].map((c) => ({ ...c, out: imageForAction(c.urls, c.n) }));
console.log(JSON.stringify(out, null, 2));
