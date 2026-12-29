// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// 50 turns of a real omp, played to the ORIGINAL desktop/acp_backend.ts and to `turn_life`, which must tell a window the
// same. In every fifth turn the window goes and comes back in the middle; every tenth is stopped.
//
//   bun diff/turn_life.ts record <omp's dist/cli.js>...   record: what omp wrote, line by line, one version after the
//                                                         other, with the offline model below
//   bun diff/turn_life.ts                                 play the recording to the original and keep its events
//
// Both write tests/fixtures/turn_life.json; tests/turn_life.rs plays it to the Rust code. Run in the crate's folder.
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import type { Step } from "../../../../harness/mcp/testing/fake_acp_steps.ts";

type Event = { type: string; [k: string]: unknown };
interface Recording { say: string; omp: string; middle?: "leave" | "stop"; steps: Step[]; events?: Event[] }
interface Reply { think?: string; text?: string[]; calls?: [tool: string, args: object][]; fail?: true }

const REPO = join(import.meta.dir, "..", "..", "..", "..");
const FIXTURE = join(import.meta.dir, "..", "tests", "fixtures", "turn_life.json");
const TURNS = 50;
/** A piece of text no turn has by itself: here the window goes, or the person presses Stop. */
const MIDDLE = "\u00a6";

// ---- what the model does in turn n -----------------------------------------------------------------------------

const WORDS = ["Read ", "the file", ".\n", "caf\u00e9 ", "\u{1f600}", " **bold** ", "\n\n- one\n- two\n", "`x`", "\u4e16\u754c ", "ok"];
const CALLS: [string, object][] = [
  ["bash", { command: "ls", i: "Listing the folder" }],
  ["bash", { command: "cat a.txt" }],
  ["bash", { command: "cat missing.txt", i: "Reading what is not there" }],
  ["read", { path: "a.txt" }],
  ["read", { path: "nothing.txt", i: "Reading" }],
  ["write", { path: "out.txt", content: "one\ntwo\n", i: "Writing two lines" }],
  ["edit", { path: "a.txt", edits: [{ old_text: "alpha", new_text: "alpha\nbeta" }] }],
  ["edit", { path: "a.txt", edits: [{ old_text: "not in there", new_text: "x" }] }],
  ["grep", { pattern: "alpha", path: "." }],
  ["glob", { path: "*.txt" }],
  ["no_such_tool", { a: 1 }],
];

function replies(n: number): Reply[] {
  if (n % 17 === 11) return [{ fail: true }];
  if (n % 17 === 13) return [{}];
  let seed = n * 7919 + 17;
  const dice = (max: number): number => { seed = (seed * 48271) % 2147483647; return seed % max; };
  const text = (): string[] => Array.from({ length: 1 + dice(5) }, () => WORDS[dice(WORDS.length)]!);
  const out: Reply[] = [];
  for (let step = 1 + dice(3); step > 0; step--) {
    out.push({
      ...(dice(3) === 0 ? { think: `Thinking about step ${step}. ` } : {}),
      ...(dice(3) > 0 ? { text: text() } : {}),
      calls: Array.from({ length: 1 + dice(2) }, () => CALLS[dice(CALLS.length)]!),
    });
  }
  return [...out, { text: text() }];
}

function model(): { url: string; stop: () => void } {
  let made = 0;
  const server = Bun.serve({
    port: 0, hostname: "127.0.0.1", idleTimeout: 0,
    async fetch(req) {
      if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
      const body = await req.json().catch(() => ({ messages: [] })) as { tools?: unknown[]; messages: { role: string; content?: unknown; tool_calls?: unknown[] }[] };
      const at = body.messages.findLastIndex((m) => m.role === "user" && /turn \d\d/.test(JSON.stringify(m.content)));
      const n = at < 0 ? 0 : Number(/turn (\d\d)/.exec(JSON.stringify(body.messages[at]!.content))![1]);
      const done = body.messages.slice(at).filter((m) => m.role === "assistant" && m.tool_calls?.length).length;
      const reply = at < 0 || (body.tools?.length ?? 0) < 2 ? { text: ["ok"] } : replies(n)[done] ?? { text: ["end"] };
      if (reply.fail) return Response.json({ error: { message: "the model is away", type: "invalid_request_error" } }, { status: 400 });
      const id = `c${++made}`;
      const chunk = (delta: object, finish: string | null): string => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }], usage: finish ? { prompt_tokens: 100 * made, completion_tokens: 5, total_tokens: 100 * made + 5 } : undefined })}\n\n`;
      const calls = (reply.calls ?? []).map(([name, args], index) => ({ index, id: `${id}_${index}`, type: "function", function: { name, arguments: JSON.stringify(args) } }));
      const parts = [chunk({ role: "assistant", content: "" }, null)];
      if (reply.think) parts.push(chunk({ reasoning_content: reply.think }, null));
      for (const t of reply.text ?? []) parts.push(chunk({ content: t }, null));
      if (calls.length) parts.push(chunk({ tool_calls: calls }, null));
      parts.push(chunk({}, calls.length ? "tool_calls" : "stop"), "data: [DONE]\n\n");
      return new Response(parts.join(""), { headers: { "content-type": "text/event-stream" } });
    },
  });
  return { url: `http://127.0.0.1:${server.port}`, stop: () => void server.stop(true) };
}

// ---- record ----------------------------------------------------------------------------------------------------

/** What tells a turn nothing, or only this machine. */
const LEFT_OUT = new Set(["available_commands_update", "config_option_update", "session_info_update", "current_mode_update"]);

async function record(cli: string, from: number, to: number): Promise<Recording[]> {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-record-")));
  const away = model();
  const agent = join(root, "home", ".omp", "agent");
  for (const d of [agent, join(root, "ws")]) mkdirSync(d, { recursive: true });
  writeFileSync(join(root, "ws", "a.txt"), "alpha\n");
  const models = { providers: { fake: { baseUrl: `${away.url}/v1`, api: "openai-completions", apiKey: "none", models: [{ id: "fake-1", name: "Fake", contextWindow: 200000, maxTokens: 8000, reasoning: true }] } } };
  writeFileSync(join(agent, "models.yml"), JSON.stringify(models));
  writeFileSync(join(agent, "config.yml"), JSON.stringify({ modelRoles: { default: "fake/fake-1", smol: "fake/fake-1" } }));
  const omp = JSON.parse(readFileSync(join(cli, "..", "..", "package.json"), "utf8")).version as string;
  const child = Bun.spawn([process.execPath, cli, "acp", "--no-title", "--no-lsp", "--model", "fake/fake-1", "--config", join(REPO, "harness", "omp", "acp_config.yml")], {
    cwd: join(root, "ws"), stdin: "pipe", stdout: "pipe", stderr: "ignore",
    env: { PATH: process.env.PATH!, HOME: join(root, "home"), TMPDIR: root, NO_PROXY: "127.0.0.1,localhost", OMP_DAEMON_IDLE_GRACE_MS: "500" },
  });
  const out: Recording[] = [];
  let steps: Step[] = [];
  const waiting = new Map<number, (m: { result?: { sessionId?: string; stopReason?: string }; error?: { message: string } }) => void>();
  const send = (o: object): void => { child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", ...o })}\n`); child.stdin.flush(); };
  let id = 0;
  let session = "";
  const call = (method: string, params: object): Promise<{ result?: { sessionId?: string; stopReason?: string }; error?: { message: string } }> => {
    const { promise, resolve } = Promise.withResolvers<{ result?: { sessionId?: string; stopReason?: string }; error?: { message: string } }>();
    waiting.set(++id, resolve);
    send({ id, method, params });
    return promise;
  };
  void (async () => {
    let rest = "";
    const decoder = new TextDecoder();
    for await (const bytes of child.stdout) {
      rest += decoder.decode(bytes, { stream: true });
      for (let nl = rest.indexOf("\n"); nl >= 0; nl = rest.indexOf("\n")) {
        const line = rest.slice(0, nl);
        rest = rest.slice(nl + 1);
        const m = JSON.parse(line);
        const kept = line.replaceAll(session || "\0", "s1").replaceAll(root, "/recorded");
        if (m.method && m.id !== undefined) {
          steps.push({ line: kept }, { until: `reply ${m.id}` });
          send({ id: m.id, result: { outcome: { outcome: "selected", optionId: "allow_once" } } });
        } else if (m.method) {
          if (m.method === "session/update" && !LEFT_OUT.has(m.params.update.sessionUpdate)) steps.push({ line: kept });
        } else {
          waiting.get(m.id)?.(m);
          waiting.delete(m.id);
        }
      }
    }
  })();
  await call("initialize", { protocolVersion: 1, clientCapabilities: { elicitation: { form: {} } } });
  session = (await call("session/new", { cwd: join(root, "ws"), mcpServers: [] })).result!.sessionId!;
  for (let n = from; n < to; n++) {
    steps = [];
    const say = `turn ${String(n).padStart(2, "0")}`;
    const end = await call("session/prompt", { sessionId: session, prompt: [{ type: "text", text: say }] });
    steps.push(end.error ? { error: end.error.message } : { stop: end.result!.stopReason! });
    const middle = n % 10 === 4 ? "stop" : n % 5 === 2 ? "leave" : undefined;
    if (middle) {
      const at = Math.floor(steps.length / 2);
      // Not between a question and its answer.
      const cut = steps[at] && "until" in steps[at] ? at + 1 : at;
      const text = { line: JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "agent_message_chunk", content: { type: "text", text: MIDDLE } } } }) };
      steps = middle === "stop" ? [...steps.slice(0, cut), text, { hang: true }] : [...steps.slice(0, cut), text, { file: say }, ...steps.slice(cut)];
    }
    out.push({ say, omp, ...(middle ? { middle } : {}), steps });
  }
  child.kill();
  await child.exited;
  away.stop();
  rmSync(root, { recursive: true, force: true });
  return out;
}

// ---- play to the original --------------------------------------------------------------------------------------

/** Without what a clock or a random number decides, and without what the port leaves out. */
function tidy(events: Event[]): Event[] {
  const out: Event[] = [];
  for (const e of events) {
    if (["progress", "preview-available", "preview-activity", "design-available", "tool-image"].includes(e.type)) continue;
    const { elapsedMs: _elapsed, window: _window, ...rest } = e;
    if (rest.type === "turn-snapshot") {
      const { prompt, text, running, pending, sessionId } = rest.snapshot as Record<string, unknown>;
      rest.snapshot = { prompt, text, running, sessionId, pending: (pending as { label: string }[]).map((p) => p.label) };
    }
    out.push(rest as Event);
  }
  return out;
}

async function play(recordings: Recording[]): Promise<Event[][]> {
  const { backend } = await import("../../../../desktop/acp_backend.ts");
  Object.assign(backend, { configOptions: [{ id: "model", currentValue: "p/chat", options: [{ value: "p/chat" }] }], permissionMode: "auto" });
  const all: Event[][] = [];
  for (const r of recordings) {
    const events: Event[] = [];
    const window = new AbortController();
    let back: ReturnType<typeof backend.attachTurn> | undefined;
    await backend.prompt(r.say, (raw) => {
      const e = raw as Event;
      events.push(e);
      if (e.type === "permission") throw new Error(`${r.say}: a question: ${JSON.stringify(e)}`);
      if (e.type !== "token" || !String(e.text).endsWith(MIDDLE)) return;
      if (r.middle === "stop") backend.cancel();
      else setTimeout(() => {
        window.abort();
        back = backend.attachTurn((e2) => { events.push(e2 as Event); });
        writeFileSync(join(process.env.FAKE_ACP_DIR!, r.say), "");
      }, 0);
    }, undefined, { signal: window.signal });
    await back?.ended;
    all.push(tidy(events));
  }
  return JSON.parse(JSON.stringify(all).replaceAll(realpathSync(process.cwd()), "<ws>"));
}

// ---- main ------------------------------------------------------------------------------------------------------

const [what, ...clis] = process.argv.slice(2);
if (what === "record") {
  const each = TURNS / clis.length;
  const all: Recording[] = [];
  for (const [i, cli] of clis.entries()) all.push(...await record(cli, i * each, (i + 1) * each));
  writeFileSync(FIXTURE, `[\n${all.map((r) => JSON.stringify(r)).join(",\n")}\n]\n`);
  console.log(`${all.length} turns recorded`);
} else if (what === "play") {
  const recordings = JSON.parse(readFileSync(FIXTURE, "utf8")) as Recording[];
  writeFileSync(join(process.env.LUCID_CASE_ROOT!, "out.json"), JSON.stringify(await play(recordings)));
  process.exit(0);
} else {
  const recordings = JSON.parse(readFileSync(FIXTURE, "utf8")) as Recording[];
  const root = realpathSync(mkdtempSync(join(tmpdir(), "lucid-life-")));
  for (const d of ["home/.omp", "ws", "signals", "bin"]) mkdirSync(join(root, d), { recursive: true });
  const settings = join(root, "home", ".omp", "lucid-gui.json");
  writeFileSync(settings, JSON.stringify({ workspace: join(root, "ws"), lastModel: "p/chat" }));
  writeFileSync(join(root, "steps.json"), JSON.stringify({ chat: true, prompts: Object.fromEntries(recordings.map((r) => [r.say, r.steps])) }));
  const omp = join(root, "omp");
  writeFileSync(omp, `#!/bin/sh\n[ "$1" = --version ] && exit 0\nexec "${process.execPath}" "${join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts")}" "$@"\n`);
  chmodSync(omp, 0o755);
  const p = Bun.spawn([process.execPath, import.meta.path, "play"], {
    cwd: join(root, "ws"), stdin: "ignore", stdout: "ignore", stderr: "pipe", timeout: 120_000,
    env: { PATH: join(root, "bin"), HOME: join(root, "home"), LUCID_GUI_SETTINGS_FILE: settings, LUCID_OMP_BIN: omp, LUCID_CASE_ROOT: root, FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: join(root, "steps.json"), FAKE_ACP_TRACE: join(root, "trace"), FAKE_ACP_DIR: join(root, "signals") },
  });
  const err = await new Response(p.stderr).text();
  if (await p.exited !== 0 || !existsSync(join(root, "out.json"))) throw new Error(err.slice(-3000));
  const events = JSON.parse(readFileSync(join(root, "out.json"), "utf8")) as Event[][];
  writeFileSync(FIXTURE, `[\n${recordings.map((r, i) => JSON.stringify({ ...r, events: events[i] })).join(",\n")}\n]\n`);
  rmSync(root, { recursive: true, force: true });
  console.log(`${events.length} turns, ${events.flat().length} events`);
}
