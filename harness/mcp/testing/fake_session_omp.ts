// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/testing/fake_session_omp.ts - an `omp acp` stand-in that keeps its sessions on disk the way omp does, so a
// test can stop the process and see what a new one finds. Everything it does goes to $LEAN_LOG, one JSON object a line.
//
// Words in a prompt: "[tool 300]" runs a tool for 300 ms, "[child]" leaves a program running, "[late 300]" writes to the
// session 300 ms after the turn, "[open]" ends the turn with a tool call that has no result, "[die]" ends the process,
// "[job 300]" leaves a background job that is no process for 300 ms, "[export]" sets a variable that lives in this
// process and "[echo]" answers with it.
//
// It says what it has open through LUCID's own part in omp (harness/omp/open_work_extension.ts), fed with the jobs and
// turns of this stand-in. FAKE_SILENT=1: an omp that cannot say. FAKE_REFUSES: a model, thinking level or mode it does not take.

import { spawn } from "node:child_process";
import { appendFileSync, existsSync, mkdirSync, readFileSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import openWorkExtension from "../../omp/open_work_extension.ts";
import { reportStarted } from "./fake_started.ts";

const log = (event: string, more: object = {}): void => appendFileSync(process.env.LEAN_LOG!, `${JSON.stringify({ pid: process.pid, event, ...more })}\n`);
if (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }
log("start");
process.on("SIGTERM", () => { log("stopped"); process.exit(0); });

interface Session { model: string; thinking: string; mode: string; users: string[] }
interface Message { id?: number; method?: string; params?: { sessionId?: string; modeId?: string; configId?: string; value?: string; prompt?: { text?: string }[] } }

const folder = join(homedir(), ".omp", "agent", "sessions", "ws");
const fileOf = (id: string): string => join(folder, `0_${id}.jsonl`);
const open = new Map<string, Session>();
const jobs = new Set<number>();
let turns = 0;
let current = "";
let exported = "";
const heard: ((event: unknown, ctx: unknown) => void)[] = [];
openWorkExtension({ on: (_event: string, handler: (event: unknown, ctx: unknown) => void) => heard.push(handler) });
const ctx = {
  ...(process.env.FAKE_SILENT === "1" ? {} : { getAsyncJobSnapshot: () => ({ running: [...jobs].map((id) => ({ id, type: "bash" })), recent: [], delivery: { queued: 0, delivering: false, pendingJobIds: [] } }) }),
  isIdle: () => turns === 0,
  hasPendingMessages: () => false,
  sessionManager: { getSessionId: () => current },
};
const opened = (id: string): void => { current = id; heard[0]?.({}, ctx); };
const send = (message: object): void => { process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...message })}\n`); };
const save = (id: string, entry: object): void => appendFileSync(fileOf(id), `${JSON.stringify(entry)}\n`);
const say = (id: string, role: string, content: object[]): void => save(id, { type: "message", message: { role, content } });
const option = (id: string, currentValue: string, values: string[]) => ({ id, name: id, type: "select", currentValue, options: values.map((value) => ({ value, name: value })) });
const view = (s: Session) => ({
  configOptions: [option("mode", s.mode, ["default", "plan"]), option("model", s.model, ["fake/one", "fake/two"]), option("thinking", s.thinking, ["low", "high"])],
  modes: { currentModeId: s.mode, availableModes: [{ id: "default" }, { id: "plan" }] },
});

/** As omp does, every session is opened in the default mode. */
function read(id: string): Session {
  const s: Session = { model: "fake/one", thinking: "low", mode: "default", users: [] };
  for (const line of readFileSync(fileOf(id), "utf8").trim().split("\n")) {
    const e = JSON.parse(line);
    if (e.type === "model" || e.type === "thinking") s[e.type as "model" | "thinking"] = e.value;
    if (e.message?.role === "user") s.users.push(e.message.content[0].text);
  }
  return s;
}

async function answer(method: string, p: NonNullable<Message["params"]>): Promise<object> {
  const id = p.sessionId ?? "";
  // omp needs far longer than this between its start and its first prompt.
  if (method === "initialize") { await Bun.sleep(Number(process.env.FAKE_START_MS ?? 100)); return { protocolVersion: 1, agentCapabilities: { loadSession: true } }; }
  if (method === "session/new") {
    await Bun.sleep(Number(process.env.FAKE_NEW_MS ?? 0));
    const fresh = crypto.randomUUID();
    mkdirSync(folder, { recursive: true });
    save(fresh, { type: "session", id: fresh });
    open.set(fresh, read(fresh));
    opened(fresh);
    reportStarted(fresh);
    return { sessionId: fresh, ...view(open.get(fresh)!) };
  }
  if (method === "session/resume" || method === "session/load") {
    if (process.env.FAKE_RESUME === "refuse") throw new Error("the disk is busy");
    if (!existsSync(fileOf(id))) throw new Error(`ACP session not found: ${id}`);
    open.set(id, read(id));
    opened(id);
    if (process.env.FAKE_REPORT !== "none") reportStarted(id);
    return view(open.get(id)!);
  }
  const s = open.get(id);
  if (!s) throw new Error(`ACP session not found: ${id}`);
  if (method === "session/close") { open.delete(id); return {}; }
  if (method === "session/set_mode") { if (process.env.FAKE_REFUSES === p.modeId) throw new Error(`unknown mode: ${p.modeId}`); s.mode = p.modeId!; return {}; }
  if (method === "session/set_config_option") {
    await Bun.sleep(Number(process.env.FAKE_CONFIG_MS ?? 0));
    const what = p.configId as "model" | "thinking";
    if (process.env.FAKE_REFUSES === p.value) throw new Error(`unknown ${what}: ${p.value}`);
    s[what] = p.value!;
    if (process.env.FAKE_FORGETS !== "1") save(id, { type: what, value: p.value });
    return view(s);
  }
  if (method !== "session/prompt") throw new Error(`unknown method ${method}`);
  const text = p.prompt?.[0]?.text ?? "";
  if (text.includes("[die]")) process.exit(1);
  turns++;
  try { return await turn(id, s, text); } finally { turns--; }
}

async function turn(id: string, s: Session, text: string): Promise<object> {
  s.users.push(text);
  if (text.includes("[export]")) exported = "kept";
  const job = Number(/\[job (\d+)\]/.exec(text)?.[1] ?? 0);
  if (job) {
    const n = jobs.size + 1;
    jobs.add(n);
    log("job");
    setTimeout(() => { jobs.delete(n); log("job ended"); }, job);
  }
  say(id, "user", [{ type: "text", text }]);
  if (text.includes("[child]")) {
    const child = spawn(process.execPath, ["-e", "setTimeout(() => {}, 60000)"], { stdio: "ignore", windowsHide: true });
    log("child", { child: child.pid });
  }
  const tool = Number(/\[tool (\d+)\]/.exec(text)?.[1] ?? 0);
  if (tool) {
    say(id, "assistant", [{ type: "toolCall", id: "t1", name: "bash" }]);
    log("tool", { text });
    await Bun.sleep(tool);
    log("tool ended", { text });
    say(id, "toolResult", [{ type: "text", text: "ok" }]);
  }
  const reply = text.includes("[echo]") ? `X=${exported}` : `${s.model} ${s.thinking} ${s.mode}: ${s.users.length} prompts`;
  if (text.includes("[open]")) say(id, "assistant", [{ type: "toolCall", id: "t2", name: "bash" }]);
  else say(id, "assistant", [{ type: "text", text: reply }]);
  const late = Number(/\[late (\d+)\]/.exec(text)?.[1] ?? 0);
  if (late) setTimeout(() => { say(id, "user", [{ type: "text", text: "from omp itself" }]); say(id, "assistant", [{ type: "text", text: "done" }]); log("late"); }, late);
  log("answered", { session: id, text, reply });
  send({ method: "session/update", params: { sessionId: id, update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: reply } } } });
  return { stopReason: "end_turn" };
}

let rest = "";
process.stdin.setEncoding("utf8");
process.stdin.on("end", () => process.exit(0));
process.stdin.on("data", (piece: string) => {
  const lines = (rest + piece).split("\n");
  rest = lines.pop()!;
  for (const line of lines) {
    const m: Message = JSON.parse(line);
    if (m.id === undefined || !m.method) continue;
    log(m.method, { session: m.params?.sessionId });
    answer(m.method, m.params ?? {}).then((result) => send({ id: m.id, result }), (e: Error) => send({ id: m.id, error: { code: -32603, message: e.message } }));
  }
});
