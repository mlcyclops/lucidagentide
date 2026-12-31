// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group "chat" before the REAL engine (desktop/dev.ts): the same requests through the public port with the
// TypeScript engine owning the chat and with this program owning it. Both must give the window the same answers and omp
// the same prompts. Home, data root and workspace are temporary folders and the agent is the house fake one. Run by hand
// like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 300 bun native/crates/lucid-engine/tests/real_chat.ts BINARY'

import { appendFileSync, mkdirSync, readFileSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
interface Event { type: string; text?: string; [k: string]: unknown }

const PIXEL = { data: "aGk=", mimeType: "image/png" };
const L = await lucid((root) => {
  const steps = join(root, "steps.json");
  const call = { sessionUpdate: "tool_call", toolCallId: "c1", title: "Reading a.txt", kind: "read", status: "pending", rawInput: { path: "a.txt" } };
  const settled = { sessionUpdate: "tool_call_update", toolCallId: "c1", status: "completed", content: [{ type: "content", content: { type: "text", text: "alpha" } }] };
  const start = (toolCallId: string, title: string, kind: string, rawInput: object): object => ({ update: { sessionUpdate: "tool_call", toolCallId, title, kind, status: "pending", rawInput } });
  const end = (toolCallId: string, more: object = {}): object => ({ update: { sessionUpdate: "tool_call_update", toolCallId, status: "completed", ...more } });
  const rest = { pause: 60 }; // a call is open or ended in both when the progress is made
  const spec = { spec_version: 1, spec_id: "reader", name: "Reader", description: "Reads", mode: "built-agent", tools: [], egress: [], selfEdit: "individual", nodes: [{ id: "a", kind: "prompt", label: "Read", prompt: "Read it" }], edges: [], created_at: 1, updated_at: 1 };
  const cut = { details: { meta: { truncation: { totalBytes: 9000, outputBytes: 3000, artifactId: "7" } } } };
  writeFileSync(steps, JSON.stringify({
    chat: true,
    models: { offered: ["p/one", "p/two"], refuse: ["p/gone"] },
    modes: { offered: ["default", "plan"], refuse: ["nope"] },
    commands: [{ name: "init", description: "Writes AGENTS.md" }, { name: "ask", input: { hint: "what" } }],
    prompts: {
      hello: [{ thought: "hm" }, { chunk: "good " }, { chunk: "day" }],
      "with a tool": [{ update: call }, { update: settled }, { chunk: "read it" }],
      "with others": [start("t1", "Two readers", "other", { tasks: [{ agent: "scout", name: "One", task: "## Goal\nRead  a" }, { agent: "scout", name: "Two", task: "Read b" }, { task: "Read c" }] }), rest, end("t1"),
        rest, start("t2", "", "other", { op: "wait" }), rest, end("t2"), { chunk: "all read" }],
      "with files": [start("f1", "Writing the page", "edit", { path: "out/page.html", content: "<p>1</p>" }), rest, end("f1", { rawOutput: cut }),
        rest, start("f2", "Writing the design", "edit", { path: "DESIGN.md", content: "Square." }), rest, end("f2", { kind: "edit", title: "A picture", content: [{ type: "content", content: { type: "image", mimeType: "image/JPG", data: "aGk=" } }, { type: "image", mimeType: "text/html", data: "aGk=" }] }),
        rest, start("f3", "preview_open: notes.md", "other", { path: "notes.md" }), rest, end("f3"), { chunk: "written" }],
      "with drafts": [start("d1", "Opens the builder", "other", { specJson: JSON.stringify(spec) }), rest, end("d1"),
        rest, start("d2", "Makes a command", "other", { commandJson: JSON.stringify({ name: "standup", description: "Today", body: "Say what changed", mode: "send" }) }), rest, end("d2"),
        rest, start("d3", "Makes another", "other", { commandJson: "{" }), rest, end("d3"), { chunk: "drafted" }],
      "with a block": [{ warn: "[BLOCKED tool_call:bash] severity=high findings=zero-width" }, { warn: '[LUCID_EXTENSION_LEFT_OUT] {"name":"viz_extension","reason":"no file"}' }, { pause: 700 }, { chunk: "blocked" }],
      "with reports": [start("m1", "Looks at it", "other", { q: 1 }), { pause: 3000 }, end("m1"), { chunk: "seen" }],
      "a long one": [{ chunk: "it begins" }, { hang: true }],
      "a session that did not start": [{ error: "omp: LUCID did not start this session: a part is missing. Reinstall LUCID to repair it: your settings and sessions stay. (1)" }],
      "a refusal": [{ error: "the model is away" }],
      nothing: [],
    },
  }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "trace") })});`;
});
// The Rust side starts only the script of omp's own package.
const [shim, dist] = [join(L.root, "shim", "bin", "omp"), join(L.root, "omp", "dist")];
mkdirSync(dist, { recursive: true });
writeFileSync(join(L.root, "omp", "package.json"), JSON.stringify({ name: "@oh-my-pi/pi-coding-agent", version: "19.6.0", type: "module" }));
renameSync(shim, join(dist, "cli.js"));
symlinkSync(join(dist, "cli.js"), shim);
const trace = join(L.root, "trace");

/** What differs between two runs of the same thing: ids, times, and how the text was cut. */
function same(events: Event[]): unknown[] {
  const out: Event[] = [];
  for (const raw of events) {
    if (raw.type === "ping" || raw.type === "usage") continue;
    // The one after a call. The others come by the clock.
    if (raw.type === "progress" && out.at(-1)?.type !== "tool-meta") continue;
    const event: Event = JSON.parse(JSON.stringify(raw, (key, value: unknown) => /^(turnId|sessionId|startedAt|elapsedMs|lastSignalMs|ts|at|created_at|updated_at)$/.test(key) ? typeof value : value));
    if (event.type === "block") event.id = typeof event.id;
    // How long earlier turns took is not the same for the second of the two.
    if (raw.progress instanceof Object && "estimate" in raw.progress) event.progress = { ...raw.progress, elapsedMs: 0, lastSignalMs: 0, estimate: Object.keys(raw.progress.estimate as object).sort() };
    const last = out.at(-1);
    if (last?.type === event.type && (event.type === "token" || event.type === "thinking")) last.text = `${last.text}${event.text}`;
    else out.push(event);
  }
  // Where a note stands among the others is not the same: each engine says it when it knows.
  return [...out.filter((e) => e.type === "note"), ...out.filter((e) => e.type !== "note")];
}

const events = (text: string): Event[] => text.split("\n").filter(Boolean).map((line) => JSON.parse(line));

async function answer(path: string, body?: unknown, method = "POST"): Promise<{ status: number; type: string | null; body: unknown }> {
  const r = await L.ask(method, path, body);
  const type = r.headers.get("content-type");
  const text = await r.text();
  const read = type?.includes("ndjson") ? same(events(text)) : JSON.parse(text, (key, value: unknown) => /^(turnId|sessionId|startedAt)$/.test(key) ? typeof value : value);
  return { status: r.status, type, body: read };
}

/** Reads a stream until an event of `type` came. */
async function first(r: Response, type: string): Promise<void> {
  if (!r.body) throw new Error("no body");
  const reader = r.body.getReader();
  for (let text = ""; !text.includes(`"type":"${type}"`);) {
    const { done, value } = await reader.read();
    if (done) throw new Error(`no ${type}: ${text}`);
    text += new TextDecoder().decode(value);
  }
  await reader.cancel();
}

const alive = (pid: number): boolean => { try { process.kill(pid, 0); return true; } catch { return false; } };

/** The lists of omp and what the user chooses of them. Ends as it began, for the other owner. */
async function choices(said: Record<string, unknown>): Promise<void> {
  const get = (path: string): Promise<unknown> => answer(path, undefined, "GET");
  const ui = (uiMode: unknown, more: object = {}): Promise<unknown> => answer("/api/uimode", { uiMode, ...more });
  said["the list of omp"] = await get("/api/config?fresh=1");
  said["the list again"] = await get("/api/config");
  await until("the commands", async () => (await L.ask("GET", "/api/commands").then((r) => r.json())).data?.length === 2);
  said.commands = await get("/api/commands");
  said["the modes"] = await get("/api/modes");
  said["to plan"] = await ui("plan");
  said["to ask"] = await ui(" ASK ");
  said["to creator"] = await ui("creator");
  said["to full auto"] = await ui("auto", { acceptRisk: true });
  said["the modes in full auto"] = await get("/api/modes");
  said["to a number"] = await ui(5);
  said["omp's own mode"] = await answer("/api/modes", { modeId: "plan" });
  said["the modes in plan"] = await get("/api/modes");
  said["no mode"] = await answer("/api/modes", {});
  said["another model"] = await answer("/api/setConfig", { configId: "model", value: "p/two" });
  said["the list with it"] = await get("/api/config");
  await until("the model to be remembered", async () => (await L.ask("GET", "/api/model/last").then((r) => r.json())).data === "p/two");
  said["a model omp refuses"] = await answer("/api/setConfig", { configId: "model", value: "p/gone" });
  said["a number for a model"] = await answer("/api/setConfig", { configId: "model", value: 5 });
  said["a mode omp refuses"] = await answer("/api/modes", { modeId: "nope" });
  said["the model back"] = await answer("/api/setConfig", { configId: "model", value: "p/one" });
  await until("the model to be remembered", async () => (await L.ask("GET", "/api/model/last").then((r) => r.json())).data === "p/one");
  // TypeScript opens another session here, and this program goes on with the same one (chat_launch.rs).
  said["a new omp"] = await answer("/api/config/refresh", {});
}

/** What the agent's tools and extensions tell LUCID while a turn runs. */
async function reports(): Promise<unknown> {
  const turn = await L.ask("POST", "/api/chat", { text: "with reports", requestId: "reports" });
  await Bun.sleep(1000); // the call is open
  const told = {
    name: await answer("/api/tool/meta", { id: "m1", name: "mcp__see" }),
    "no name": await answer("/api/tool/meta", { id: "m1" }),
    preview: await answer("/api/preview/open", { path: "out/none.html" }),
    "another session": await answer("/api/agent/beat", { session: "nope" }),
  };
  return { told, events: same(events(await turn.text())) };
}

/** omp writes down that the provider refused, and gives its words as the answer. */
async function refused(): Promise<unknown> {
  const { data } = await L.ask("GET", "/api/chat/status").then((r) => r.json());
  const folder = join(L.root, "home", ".omp", "agent", "sessions", "real");
  mkdirSync(folder, { recursive: true });
  const file = join(folder, `2026_${data.sessionId}.jsonl`);
  const lines = [{ type: "session", id: data.sessionId, timestamp: new Date().toISOString(), cwd: L.root }, { type: "message", id: "a1", message: { role: "assistant", content: [], stopReason: "error", errorStatus: 429, errorMessage: "You have hit your usage limit", timestamp: Date.now() + 60_000 } }];
  writeFileSync(file, lines.map((line) => `${JSON.stringify(line)}\n`).join(""));
  const said = await answer("/api/chat", { text: "hello" });
  rmSync(file);
  return said;
}

async function scenario(owner: Owner): Promise<{ said: Record<string, unknown>; sent: unknown[] }> {
  writeFileSync(trace, "");
  const said: Record<string, unknown> = {};
  const say = (text: string, more: object = {}): Promise<unknown> => answer("/api/chat", { text, ...more });
  said["status before"] = await answer("/api/chat/status", undefined, "GET");
  await choices(said);
  said.hello = await say("hello", { requestId: "r1", images: [PIXEL, { data: 1 }, null, { data: "", mimeType: "image/png" }] });
  said["status after"] = await answer("/api/chat/status", undefined, "GET");
  said["attach by request"] = await answer("/api/chat/attach", { requestId: "r1" });
  said["attach to another"] = await answer("/api/chat/attach", { turnId: "nope" });
  said["attach to a number"] = await answer("/api/chat/attach", { turnId: 5 });
  said["stop another"] = await answer("/api/chat/cancel", { requestId: "nope" });
  said["stop a number"] = await answer("/api/chat/cancel", { turnId: 5 });
  said["stop nothing"] = await answer("/api/chat/cancel");
  said["a number for an id"] = await say("hello", { requestId: 5 });
  said["null"] = await answer("/api/chat", null);
  said["an answer to nothing"] = await answer("/api/chat/permission", { id: "nope", optionId: "allow_once" });
  said["too many files"] = await say("hello", { attachments: Array.from({ length: 999 }, (_, i) => `f${i}`) });
  said["a file that is gone"] = await say("hello", { attachments: ["gone-1"] });
  said["who watches"] = await say("hello", { share: { view: 1, edit: 1 } });
  said.tool = await say("with a tool");
  said["work for others"] = await say("with others");
  said.files = await say("with files");
  said.drafts = await say("with drafts");
  said["a block of the gate"] = await say("with a block");
  said.reports = await reports();
  said["a provider's refusal"] = await refused();
  said["not started"] = await say("a session that did not start");
  said.refusal = await say("a refusal");
  said.nothing = await say("nothing");

  // A window that goes leaves the turn alone, one that comes gets all of it, a message on the way is a note.
  await first(await L.ask("POST", "/api/chat", { text: "a long one", requestId: "long" }), "token");
  const status = await L.ask("GET", "/api/chat/status").then((r) => r.json());
  check(`${owner}: the turn runs without its window`, status.data?.running === true, status);
  const second = L.ask("POST", "/api/chat", { text: "and this" }).then(async (r) => same(events(await r.text())));
  const long = L.ask("POST", "/api/chat", { text: "x".repeat(5000) }).then(async (r) => same(events(await r.text())));
  // The window takes 45 s of silence for a lost connection.
  await first(await L.ask("POST", "/api/chat/attach", { requestId: "long" }), "progress");
  const attached = await L.ask("POST", "/api/chat/attach", { requestId: "long" });
  await until("omp to have the prompt", async () => readFileSync(trace, "utf8").includes("a long one"));
  await Bun.sleep(300); // the second message is on its way
  said.stop = await answer("/api/chat/cancel", { requestId: "long" });
  said["the window that came"] = same(events(await attached.text()));
  said["the message on the way"] = await second;
  said["a message too long for a running turn"] = await long;
  said["status at the end"] = await answer("/api/chat/status", undefined, "GET");

  const anon = await fetch(new URL(attached.url).origin + "/api/chat/status");
  said["without the token"] = anon.status;
  const lines = readFileSync(trace, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));
  const prompts = lines.filter((l) => !l.side && l.method === "session/prompt").map((l) => l.params.prompt);
  return { said, sent: prompts };
}

await L.run(async () => {
  const door: Door = await L.start();
  // The risk is accepted once for all runs.
  await answer("/api/uimode", { uiMode: "auto", acceptRisk: true });
  await answer("/api/uimode", { uiMode: "agent" });
  const kept: Partial<Record<Owner, { said: Record<string, unknown>; sent: unknown[] }>> = {};
  for (const owner of ["typescript", "rust"] satisfies Owner[]) {
    await L.give(door, { chat: owner });
    // Only an answer of the engine has a date.
    await until(`the ${owner} engine to have the chat`, async () => (await L.ask("GET", "/api/chat/status")).headers.has("date") === (owner === "typescript"));
    kept[owner] = await scenario(owner);
  }
  const [theirs, ours] = [kept.typescript!, kept.rust!];
  appendFileSync(join(L.root, "log"), JSON.stringify(kept));
  const wrong = Object.keys(theirs.said).filter((what) => !Bun.deepEquals(theirs.said[what], ours.said[what]));
  for (const what of wrong) console.log(`${what}\n  typescript ${JSON.stringify(theirs.said[what])}\n  rust       ${JSON.stringify(ours.said[what])}`);
  for (const what of Object.keys(theirs.said).filter((w) => !wrong.includes(w))) console.log(`  ok  ${what}`);
  if (!Bun.deepEquals(theirs.sent, ours.sent)) console.log(`sent\n  typescript ${JSON.stringify(theirs.sent)}\n  rust       ${JSON.stringify(ours.sent)}`);
  const seen = JSON.stringify(theirs.said);
  for (const type of ["progress", "subagent", "tool-image", "preview-available", "preview-activity", "design-available", "agent-builder-open", "slash-command-created", "extension-left-out", "block", "error"]) check(`${type} is compared`, seen.includes(`"type":"${type}"`));
  check("the refusal is compared", seen.includes('"providerStatus":429'));
  check("both say the same", wrong.length === 0, wrong);
  check("omp gets the same prompts", Bun.deepEquals(theirs.sent, ours.sent));
  await L.stop(door);
  const agents = new Set(readFileSync(trace, "utf8").split("\n").filter(Boolean).map((line): number => JSON.parse(line).pid));
  check("an agent ran", agents.size > 0);
  await until("the agents to be gone", async () => ![...agents].some(alive));
});
