// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups "assist", "model-choice", "ask" and "image-edit" before the REAL engine (desktop/dev.ts): the same
// requests through the public port with the TypeScript engine owning them and with this program owning them. Both
// must give the window the same answers. Home, data root and workspace are temporary folders and the agent is the
// house fake one, which answers a question with the question, so an equal answer is an equal prompt. Run by hand like
// real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_side.ts BINARY'

import { asPackage, check, lucid, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
const GROUPS = ["assist", "model-choice", "ask", "image-edit"];
const L = await lucid(() => `process.env.FAKE_ACP_MODEL = "anthropic/fake-haiku,anthropic/fake-1";`);
asPackage(L.root);

interface Seen { status: number; by: Owner; body: unknown }
/** What one request gave, and which program gave it. A stream has no date either way, so it is read line by line. */
async function seen(method: string, path: string, body?: unknown): Promise<Seen> {
  const r = await L.ask(method, path, body);
  const text = await r.text();
  const stream = r.headers.get("content-type")?.includes("ndjson");
  const lines = stream ? text.split("\n").filter(Boolean).map((l) => JSON.parse(l) as { type: string; phase?: string }) : null;
  // A queue, a start and a ping depend on what else runs at that moment.
  const steady = lines?.filter((e) => e.type !== "ping" && e.phase !== "queued" && e.phase !== "starting");
  return { status: r.status, by: r.headers.has("date") ? "typescript" : "rust", body: steady ?? (r.headers.get("content-type")?.includes("json") ? JSON.parse(text) : text) };
}

const REQUESTS: [string, string, string, unknown?][] = [
  ["a command is explained", "POST", "/api/explain", { command: "ls -la /tmp" }],
  ["an empty command", "POST", "/api/explain", { command: "  " }],
  ["a reply is spoken", "POST", "/api/voice/digest", { text: "Done. Three files changed and the tests pass." }],
  ["nothing to speak", "POST", "/api/voice/digest", { text: " " }],
  ["the work is analysed", "POST", "/api/skill-studio/analyze", { window: "week" }],
  ["a model is chosen", "POST", "/api/model/chosen", { value: "anthropic/fake-1" }],
  ["the chosen model", "GET", "/api/model/chosen"],
  ["a question", "POST", "/api/ask-lucid", { text: "What is running?" }],
  ["a question as a stream", "POST", "/api/ask-lucid", { text: "What is running?", stream: true }],
  ["no question", "POST", "/api/ask-lucid", { text: "" }],
  ["the warm up", "POST", "/api/ask-lucid/warm"],
  ["the buddy", "POST", "/api/buddy/suggest", { surface: "main" }],
  ["a buddy of nowhere", "POST", "/api/buddy/suggest", { surface: "moon" }],
  ["the image models", "GET", "/api/image/models"],
  ["a picture that is not there", "GET", "/api/image/edited?path=nothing.png"],
];

async function run(by: Owner): Promise<Map<string, Seen>> {
  const door: Door = await L.start(Object.fromEntries(GROUPS.map((g) => [g, by])));
  const out = new Map<string, Seen>();
  for (const [what, method, path, body] of REQUESTS) {
    const answer = await seen(method, path, body);
    check(`${what}: answered by ${by}`, answer.by === by, answer);
    out.set(what, answer);
  }
  if (by === "rust") {
    const files = await seen("POST", "/api/ask-lucid", { text: "What is in this file?", attachments: ["att_none"] });
    check("a question with files goes on to TypeScript", files.by === "typescript", files);
    for (const path of ["/api/explain", "/api/ask-lucid", "/api/model/chosen"]) {
      const r = await fetch(`http://127.0.0.1:${L.port}${path}`, { method: "POST", body: "{}", signal: AbortSignal.timeout(60_000) });
      check(`${path} needs the token`, r.status === 401 || r.status === 403, r.status);
    }
  }
  await L.stop(door);
  return out;
}

await L.run(async () => {
  const before = await run("typescript");
  const after = await run("rust");
  for (const [what] of REQUESTS) {
    const [a, b] = [before.get(what)!, after.get(what)!];
    // How long a step took is not the same twice.
    const [was, is] = [a, b].map((seen) => JSON.stringify([seen.status, seen.body], (key, value) => key.endsWith("Ms") ? 0 : value));
    check(`${what}: the same answer`, was === is, { typescript: was, rust: is });
  }
});
