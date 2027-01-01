// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups "assist", "model-choice", "ask" and "image-edit" before the REAL engine (desktop/dev.ts): the same
// requests through the public port with the TypeScript engine owning them and with this program owning them. Both
// must give the window the same answers. Home, data root and workspace are temporary folders and the agent is the
// house fake one, which answers a question with the question, so an equal answer is an equal prompt. Run by hand like
// real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_side.ts BINARY'

import { readdirSync, readFileSync } from "node:fs";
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

/** The agent processes of this program's short questions: they alone have its data root. */
function shortAnswerAgents(): string[] {
  // A process that has ended has no command line any more.
  const command = (pid: string) => { try { return readFileSync(`/proc/${pid}/cmdline`, "utf8").split("\0"); } catch { return []; } };
  return readdirSync("/proc").filter((pid) => /^\d+$/.test(pid) && command(pid).includes("acp") && command(pid).some((arg) => arg.includes("/engine-side/")));
}

/** A change in the TypeScript engine that its own short-answer process does not outlive. */
async function endsTheProcess(what: string, path: string, body?: unknown): Promise<void> {
  await seen("POST", "/api/ask-lucid", { text: "Still there?" });
  const before = shortAnswerAgents();
  check(`${what}: a process is there before`, before.length > 0, before);
  await seen("POST", path, body);
  await seen("POST", "/api/ask-lucid", { text: "And now?" });
  const after = shortAnswerAgents();
  check(`${what}: the next question has a new process`, after.length > 0 && !after.some((pid) => before.includes(pid)), { before, after });
}

async function run(by: Owner): Promise<Map<string, Seen>> {
  const door: Door = await L.start(Object.fromEntries(GROUPS.map((g) => [g, by])));
  const out = new Map<string, Seen>();
  for (const [what, method, path, body] of REQUESTS) {
    const answer = await seen(method, path, body);
    check(`${what}: answered by ${by}`, answer.by === by, answer);
    out.set(what, answer);
  }
  // A question about a file: the prompt holds its block, under an id and a path of its own each run.
  const staged = await L.ask("POST", "/api/attachments", { name: "notes.txt", dataBase64: Buffer.from("The launch is on Tuesday.").toString("base64") });
  const { data } = await staged.json() as { data: { attachment: { id: string } } }; // the route's own answer
  for (const [what, attachments] of [["a question about a file", [data.attachment.id]], ["a file that is not there", ["att_0000000000000000"]]] as const) {
    const answer = await seen("POST", "/api/ask-lucid", { text: "What is in this file?", attachments });
    check(`${what}: answered by ${by}`, answer.by === by, answer);
    const own = JSON.stringify(answer.body).replaceAll(data.attachment.id, "ID").replace(/\d{4}-\d{2}-\d{2}(?=\/)/g, "DAY");
    out.set(what, { ...answer, body: JSON.parse(own) });
  }
  check("the file's words reach the model", JSON.stringify(out.get("a question about a file")!.body).includes("The launch is on Tuesday."), out.get("a question about a file"));
  if (by === "rust") {
    for (const path of ["/api/explain", "/api/ask-lucid", "/api/model/chosen"]) {
      const r = await fetch(`http://127.0.0.1:${L.port}${path}`, { method: "POST", body: "{}", signal: AbortSignal.timeout(60_000) });
      check(`${path} needs the token`, r.status === 401 || r.status === 403, r.status);
    }
    if (process.platform === "linux") {
      await endsTheProcess("the agent is restarted", "/api/config/refresh");
      await endsTheProcess("the chat's folder is about to change", "/api/agents/folder", { mode: "none" });
    }
  }
  await L.stop(door);
  return out;
}

await L.run(async () => {
  const before = await run("typescript");
  const after = await run("rust");
  for (const what of before.keys()) {
    const [a, b] = [before.get(what)!, after.get(what)!];
    // How long a step took is not the same twice.
    const [was, is] = [a, b].map((seen) => JSON.stringify([seen.status, seen.body], (key, value) => key.endsWith("Ms") ? 0 : value));
    check(`${what}: the same answer`, was === is, { typescript: was, rust: is });
  }
});
