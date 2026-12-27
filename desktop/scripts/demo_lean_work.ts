// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_lean_work.ts - the idle stop of omp against the real engine and the real omp, offline
// (docs/parity/lean-start.md). One engine per case, a model that follows a script in the prompt, an idle time of a few
// seconds. Every case prints one line: PASS or FAIL and what it saw.
//
//   unshare -rn bash -c 'ip link set lo up; exec bun desktop/scripts/demo_lean_work.ts [case ...]'
//
// LEAN_ROOT   the code to run (default: this checkout); a second copy gives the control run
// OMP_BIN     the omp to run (default: the one in LEAN_ROOT/node_modules)
// LEAN_IDLE   the idle time in ms (default 4000)
// Run it in a network namespace of its own: it starts services on the loopback and ends what it started by pid.
// Where bwrap is installed the agent runs in its sandbox, which shows it little but HOME: the code is then copied into
// each case's HOME, and the namespace needs a mapped user (unshare -rn, then unshare --user --map-user=1000 inside).

import { copyFileSync, existsSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const ROOT = process.env.LEAN_ROOT || join(import.meta.dir, "..", "..");
const OMP = process.env.OMP_BIN || join(ROOT, "node_modules", ".bin", "omp");
const IDLE = Number(process.env.LEAN_IDLE) || 4_000;
const RUNS = join(tmpdir(), "lean-work-run");
const TOKEN = "a1".repeat(32);
const sleep = (ms: number): Promise<void> => Bun.sleep(ms);

type Step = [string, Record<string, unknown>] | string;
interface Request { model: string; tools: string[]; msgs: { role: string; content: unknown }[] }
const text = (c: unknown): string => (typeof c === "string" ? c : Array.isArray(c) ? c.map((x) => x.text ?? "").join("\n") : "");
const model = { reqs: [] as Request[], delay: 0 };

/** The model: it finds the last user message with a script and plays its next step. Without one it counts the users. */
const provider = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 0, async fetch(req) {
  if (!new URL(req.url).pathname.endsWith("/chat/completions")) return Response.json({ object: "list", data: [{ id: "fake-1", object: "model" }, { id: "fake-2", object: "model" }] });
  const b = await req.json().catch(() => ({})) as { model?: string; messages?: Request["msgs"]; tools?: { function?: { name?: string } }[] };
  const msgs = b.messages ?? [];
  model.reqs.push({ model: b.model ?? "", tools: (b.tools ?? []).map((t) => t.function?.name ?? ""), msgs });
  if (model.delay) await sleep(model.delay);
  const at = msgs.findLastIndex((m) => m.role === "user" && /SCRIPT:/.test(text(m.content)));
  const hit = at >= 0 ? /SCRIPT:([A-Za-z0-9+/=]+)/.exec(text(msgs[at]!.content)) : null;
  const steps: Step[] = hit ? JSON.parse(Buffer.from(hit[1]!, "base64").toString()) : [];
  const step = steps[at >= 0 ? msgs.slice(at).filter((m) => m.role === "assistant").length : 0];
  const id = `call_${model.reqs.length}`;
  const delta = Array.isArray(step)
    ? { role: "assistant", content: null, tool_calls: [{ index: 0, id, type: "function", function: { name: step[0], arguments: JSON.stringify(step[1]) } }] }
    : { role: "assistant", content: typeof step === "string" ? step : `users=${msgs.filter((m) => m.role === "user").length}` };
  const chunk = (d: object, finish: string | null) => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: b.model, choices: [{ index: 0, delta: d, finish_reason: finish }], usage: finish ? { prompt_tokens: 1000, completion_tokens: 5, total_tokens: 1005 } : undefined })}\n\n`;
  return new Response(`${chunk(delta, null)}${chunk({}, Array.isArray(step) ? "tool_calls" : "stop")}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
} });
const script = (...steps: Step[]): string => `SCRIPT:${Buffer.from(JSON.stringify(steps)).toString("base64")}`;
const sh = (command: string, more: object = {}): Step => ["bash", { i: "x", command, ...more }];
/** The last tool result the model was shown. */
const last = (): string => text(model.reqs.at(-1)?.msgs.filter((m) => m.role === "tool").at(-1)?.content ?? "(none)");
/** The newest user message the model was shown. */
const lastUser = (): string => text(model.reqs.at(-1)?.msgs.filter((m) => m.role === "user").at(-1)?.content ?? "");
const users = (): number => model.reqs.at(-1)?.msgs.filter((m) => m.role === "user").length ?? 0;

/** An event of the chat stream, and an answer of the engine, as far as they are read here. */
interface Ev { type: string; text?: string; id?: string; options?: { optionId: string; kind?: string }[] }
interface Reply { ok?: boolean; error?: unknown; text?: string; data?: { sessionId?: string } }

interface Proc { pid: number; ppid: number; cmd: string }
const procs = (): Proc[] => readdirSync("/proc").filter((n) => /^\d+$/.test(n)).flatMap((n) => {
  try {
    const stat = readFileSync(`/proc/${n}/stat`, "utf8");
    return [{ pid: Number(n), ppid: Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]), cmd: readFileSync(`/proc/${n}/cmdline`, "utf8").replaceAll("\0", " ") }];
  } catch { return []; }
});

interface Engine {
  ws: string; home: string;
  api(path: string, body?: unknown): Promise<Reply>;
  /** One prompt; the events of its stream. Questions are allowed unless `onEvent` is given. */
  ask(prompt: string, onEvent?: (e: Ev) => void): Promise<Ev[]>;
  omps(): Proc[];
  /** What is left at rest: the engine's memory (PSS, MB) and how many processes it still has below it. */
  rest(): { engineMb: number; below: number };
  log(): string;
  end(): Promise<void>;
}

async function boot(name: string, idle: number | null): Promise<Engine> {
  const dir = join(RUNS, name);
  rmSync(dir, { recursive: true, force: true });
  const home = join(dir, "home"), ws = join(dir, "ws"), data = join(dir, "data"), tmp = join(dir, "tmp");
  for (const d of [join(home, ".omp", "agent"), join(home, "bin"), ws, data, tmp]) mkdirSync(d, { recursive: true });
  writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${provider.port}/v1\n    api: openai-completions\n    auth: none\n    models:\n      - {id: fake-1, name: Fake 1, contextWindow: 200000, maxTokens: 4096, reasoning: true}\n      - {id: fake-2, name: Fake 2, contextWindow: 200000, maxTokens: 4096, reasoning: true}\n`);
  writeFileSync(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: fake/fake-1\nstartup:\n  quiet: true\n");
  writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws, chosenModel: "fake/fake-1" }));
  copyFileSync(process.execPath, join(home, "bin", "bun"));
  Bun.spawnSync(["chmod", "+x", join(home, "bin", "bun")]);
  let root = ROOT, omp = OMP;
  if (Bun.which("bwrap")) {
    root = join(home, "app");
    Bun.spawnSync(["cp", "-a", "--reflink=auto", ROOT, root]);
    if (!process.env.OMP_BIN) omp = join(root, "node_modules", ".bin", "omp");
  }
  const port = 20_000 + Math.floor(Math.random() * 20_000);
  const out = join(dir, "engine.log");
  const env = { PATH: `${join(home, "bin")}:/usr/bin:/bin`, HOME: home, TMPDIR: tmp, LANG: "C.UTF-8", LUCID_DATA_ROOT: data, LUCID_ENGINE_HANDOFF: "stdin", LUCID_OMP_BIN: omp, PORT: String(port) };
  const proc = Bun.spawn([process.execPath, "run", join(root, "desktop", "dev.ts")], { cwd: root, env, stdin: "pipe", stdout: Bun.file(out), stderr: Bun.file(`${out}.err`) });
  proc.stdin.write(`${JSON.stringify({ v: 1, mainToken: TOKEN, ...(idle ? { ompIdleMs: idle, whisperIdleMs: idle } : {}) })}\n`);
  proc.stdin.flush();
  const headers = { "x-lucid-token": TOKEN, "content-type": "application/json" };
  const base = `http://127.0.0.1:${port}`;
  for (let i = 0; ; i++) {
    if (await fetch(`${base}/api/health`).then((r) => r.ok, () => false)) break;
    if (i > 600 || proc.exitCode !== null) throw new Error(`no engine: ${readFileSync(`${out}.err`, "utf8").slice(-1500)}`);
    await sleep(50);
  }
  const api = async (path: string, body?: unknown) => {
    const r = await fetch(base + path, { method: body === undefined ? "GET" : "POST", headers, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
    const t = await r.text();
    try { return JSON.parse(t); } catch { return { status: r.status, text: t }; }
  };
  // Read line by line: a question is answered while the stream is open.
  const live = async (prompt: string, onEvent: (e: Ev) => void) => {
    const r = await fetch(`${base}/api/chat`, { method: "POST", headers, body: JSON.stringify({ text: prompt }) });
    const events: Ev[] = [];
    let rest = "";
    const decoder = new TextDecoder();
    for await (const piece of r.body as unknown as AsyncIterable<Uint8Array>) {
      const lines = (rest + decoder.decode(piece, { stream: true })).split("\n");
      rest = lines.pop()!;
      for (const line of lines) {
        let e: Ev;
        try { e = JSON.parse(line); } catch { continue; }
        events.push(e);
        onEvent(e);
      }
    }
    return events;
  };
  const allow = (e: Ev): void => {
    if (e.type !== "permission") return;
    const option = e.options?.find((o) => /once|allow/i.test(o.optionId + o.kind) && !/deny|reject/i.test(o.optionId));
    void api("/api/chat/permission", { id: e.id, optionId: option?.optionId });
  };
  const tree = (): Proc[] => {
    const rows = procs();
    const seen = new Set([proc.pid]);
    for (let before = 0; before < seen.size;) { before = seen.size; for (const r of rows) if (seen.has(r.ppid)) seen.add(r.pid); }
    return rows.filter((r) => seen.has(r.pid) && r.pid !== proc.pid);
  };
  return {
    ws, home, api,
    ask: (prompt, onEvent) => live(prompt, onEvent ?? allow),
    omps: () => tree().filter((r) => / acp (-e|--cwd) /.test(r.cmd) && !/bwrap/.test(r.cmd)),
    rest: () => ({ engineMb: Math.round(Number(/^Pss:\s+(\d+)/m.exec(readFileSync(`/proc/${proc.pid}/smaps_rollup`, "utf8"))?.[1] ?? 0) / 1024), below: tree().length }),
    log: () => readFileSync(out, "utf8") + readFileSync(`${out}.err`, "utf8"),
    // What the agent started outside the engine's tree (a service, a detached program) is ended by pid.
    end: async () => {
      const mine = procs().filter((r) => r.cmd.includes(dir) && r.pid !== proc.pid && r.pid !== process.pid);
      proc.kill();
      await proc.exited;
      for (const r of mine) try { process.kill(r.pid, "SIGKILL"); } catch { /* it has ended */ }
    },
  };
}

const until = async (what: () => unknown, ms: number): Promise<boolean> => {
  const end = Date.now() + ms;
  while (!(await what())) { if (Date.now() > end) return false; await sleep(100); }
  return true;
};
const said = (events: Ev[]): string => events.filter((e) => e.type === "token").map((e) => e.text).join("") || JSON.stringify(events.filter((e) => /no-resp|error|block/.test(e.type)));
const notes = (events: Ev[]): string[] => events.filter((e) => e.type === "note").map((e) => e.text);
const LINE = "The agent process was restarted";
const LOST = "starts a new chat session";

/** What a case saw, and whether that is right. */
type Seen = Record<string, unknown>;
interface Case { run(e: Engine): Promise<Seen>; ok(s: Seen): boolean; idle?: null }
/** Three idle times and the look: an omp that would be stopped is stopped by then. */
const STAY = Math.max(12_000, 3 * IDLE);
const stays = (e: Engine, ms = STAY): Promise<boolean> => until(() => e.omps().length === 0, ms).then((stopped) => !stopped);
const stops = (e: Engine, ms = 40_000): Promise<boolean> => until(() => e.omps().length === 0, ms);
const size = (file: string): number => (existsSync(file) ? statSync(file).size : 0);
const grows = async (file: string): Promise<boolean> => { const before = size(file); await sleep(3_000); return size(file) > before; };

/** Open work of one kind: omp stays while it runs, and `done` (a file the work writes at its end) appears. */
const keeps = (start: (e: Engine) => Step[], done: string | null, after?: (e: Engine) => Promise<Seen>): Case => ({
  async run(e) {
    const events = await e.ask(script(...start(e), "ok"));
    const stayed = await stays(e);
    const written = done ? await until(() => existsSync(join(e.ws, done)), 30_000) : null;
    return { said: said(events), stayed, ...(done ? { written } : {}), ...(await after?.(e)) };
  },
  ok: (s) => s.stayed === true && s.written !== false && s.ok !== false,
});
/** What another program of the same user can read of omp's start, and a word posted with it. */
const envOf = (pid: number): Record<string, string> => Object.fromEntries(readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").filter(Boolean).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
const post = (url: string, body: unknown): Promise<string> => fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) }).then(async (r) => `${r.status} ${(await r.text()).slice(0, 60)}`, (x) => `ERR ${x}`);
const chat = async (e: Engine): Promise<string> => (await e.api("/api/session/busy")).data.sessionId as string;
const loop = (e: Engine): string => `while :; do echo x >> ${join(e.ws, "beat")}; sleep 1; done`;
const beats = async (e: Engine): Promise<Seen> => ({ ok: await grows(join(e.ws, "beat")) });

const CASES: Record<string, Case> = {
  // -- with nothing open omp stops --
  "nothing open": {
    async run(e) {
      const a = said(await e.ask("one"));
      const stopped = await stops(e);
      await sleep(5_000);
      return { said: a, stopped, ...e.rest(), again: said(await e.ask("two")) };
    },
    ok: (s) => s.stopped === true && s.again === "users=2",
  },
  "started for the window and never used": {
    async run(e) {
      const ready = (await e.api("/api/needed", {})).ok;
      const started = e.omps().length;
      return { ready, started, stopped: await stops(e) };
    },
    ok: (s) => s.started === 1 && s.stopped === true,
  },
  "started again for the window after a stop, and not used": {
    async run(e) {
      await e.ask("one");
      const first = await stops(e);
      await e.api("/api/needed", {});
      const started = e.omps().length;
      return { first, started, stopped: await stops(e), again: said(await e.ask("two")) };
    },
    ok: (s) => s.first === true && s.started === 1 && s.stopped === true && s.again === "users=2",
  },
  // -- the second review --
  "the line about the new process is not part of what the user wrote": {
    async run(e) {
      await e.ask(script(sh("export X=kept; echo set"), "ok"));
      const stopped = await stops(e);
      const live = notes(await e.ask("my real words")).filter((n) => n.startsWith(LINE)).length;
      const id = await chat(e);
      const folder = join(e.home, ".omp", "agent", "sessions");
      const file = readdirSync(folder, { recursive: true }).map((f) => join(folder, String(f))).find((f) => f.endsWith(".jsonl") && readFileSync(f, "utf8").includes("my real words"))!;
      const stored = readFileSync(file, "utf8").split("\n").filter((l) => l.includes('"role":"user"') && l.includes(LINE)).length;
      const page = (await e.api(`/api/session?id=${id}&limit=0`)).data.messages as { role: string; text: string; note?: string }[];
      const { sessionToHistory } = await import(join(ROOT, "desktop", "session_transfer.ts"));
      const exported = sessionToHistory(readFileSync(file, "utf8"), id, { includeImages: false, sanitize: (s: string) => s });
      return {
        stopped, told: lastUser().includes(LINE), live, stored,
        shown: page.filter((m) => m.role === "user").at(-1)?.text,
        note: page.filter((m) => m.note?.startsWith(LINE)).length,
        inText: page.some((m) => m.text.includes(LINE)),
        inExport: JSON.stringify(exported).includes(LINE),
        inList: JSON.stringify(await e.api("/api/sessions")).includes(LINE),
        inSearch: JSON.stringify((await e.api("/api/sessions/search?q=restarted")).data ?? "none").includes(id),
      };
    },
    ok: (s) => s.stopped === true && s.told === true && s.live === 1 && s.stored === 1 && s.shown === "my real words" && s.note === 1
      && s.inText === false && s.inExport === false && s.inList === false && s.inSearch === false,
  },
  "what the agent runs does not inherit where omp reports": {
    async run(e) {
      await e.ask(script(sh("env | grep -cE '^LUCID_OPEN_WORK_(URL|SPAWN)=.'; echo url=${LUCID_OPEN_WORK_URL:+set} spawn=${LUCID_OPEN_WORK_SPAWN:+set}"), "ok"));
      const shell = last().replace(/\s+/g, " ").trim();
      return { shell: shell.slice(0, 60), stopped: await stops(e) };
    },
    ok: (s) => /^0 url= spawn=/.test(String(s.shell)) && s.stopped === true,
  },
  "an empty word from elsewhere does not stop omp while a job runs": {
    async run(e) {
      await e.ask(script(sh(`${loop(e)} & echo started`), "ok"));
      const env = envOf(e.omps()[0]!.pid);
      const session = await chat(e);
      let first = "";
      const forge = setInterval(() => void post(env.LUCID_OPEN_WORK_URL!, { spawn: env.LUCID_OPEN_WORK_SPAWN, session, open: [] }).then((r) => { first ||= r; }), 100);
      const stayed = await stays(e);
      clearInterval(forge);
      return { first, stayed, ...(await beats(e)) };
    },
    ok: (s) => s.stayed === true && s.ok === true && String(s.first).includes('"noted":true'),
  },
  "a word for a session the engine does not know keeps nothing": {
    async run(e) {
      await e.ask("one");
      const env = envOf(e.omps()[0]!.pid);
      let first = "";
      const forge = setInterval(() => void post(env.LUCID_OPEN_WORK_URL!, { spawn: env.LUCID_OPEN_WORK_SPAWN, session: "not-a-session", open: ["x"] }).then((r) => { first ||= r; }), 1_000);
      const stopped = await stops(e, 30_000);
      clearInterval(forge);
      return { first, stopped };
    },
    ok: (s) => s.stopped === true && String(s.first).includes('"noted":false'),
  },
  "a word that is too large is not taken": {
    async run(e) {
      await e.ask("one");
      const env = envOf(e.omps()[0]!.pid);
      const url = env.LUCID_OPEN_WORK_URL!;
      const spawn = env.LUCID_OPEN_WORK_SPAWN;
      const session = await chat(e);
      const before = e.rest().engineMb;
      const body = await post(url, { spawn, session, open: Array.from({ length: 40_000 }, () => "y".repeat(250)) });
      const open = await post(url, { spawn, session, open: Array.from({ length: 17 }, () => "y") });
      const name = await post(url, { spawn, session: session.padEnd(129, "x"), open: [] });
      let many = 0;
      for (let i = 0; i < 2_000; i++) if ((await post(url, { spawn, session: `s${i}`.padEnd(100, "x"), open: [] })).includes('"noted":true')) many++;
      const wrongSpawn = await post(url, { spawn: "nope", session, open: [] });
      const noToken = (await post(url.replace(/\?t=.*/, ""), { spawn, session, open: [] })).slice(0, 3);
      return { body, open, name, many, wrongSpawn, noToken, grewMb: e.rest().engineMb - before, stopped: await stops(e, 30_000) };
    },
    ok: (s) => [s.body, s.open, s.name, s.wrongSpawn].every((r) => String(r).includes('"noted":false')) && s.many === 0 && s.noToken === "403" && s.stopped === true,
  },
  "a turn that wrote a file": {
    async run(e) {
      await e.ask(script(["write", { i: "x", path: "a.txt", content: "one\ntwo\n" }], "ok"));
      const wrote = last().slice(0, 60);
      return { wrote, file: existsSync(join(e.ws, "a.txt")), stopped: await stops(e) };
    },
    ok: (s) => s.file === true && s.stopped === true,
  },
  "a turn that edited a file": {
    async run(e) {
      writeFileSync(join(e.ws, "b.txt"), "one\ntwo\nthree\n");
      await e.ask(script(["read", { i: "x", path: "b.txt" }], ["edit", { i: "x", path: "b.txt", old_string: "two", new_string: "TWO" }], "ok"));
      return { edited: readFileSync(join(e.ws, "b.txt"), "utf8").includes("TWO") || last().slice(0, 80), stopped: await stops(e) };
    },
    ok: (s) => s.stopped === true,
  },
  "a job that ended lets omp stop": {
    async run(e) {
      await e.ask(script(sh(`(sleep 6; echo finished > ${join(e.ws, "done")}) & echo started`), "ok"));
      const written = await until(() => existsSync(join(e.ws, "done")), 30_000);
      return { written, stopped: await stops(e) };
    },
    ok: (s) => s.written === true && s.stopped === true,
  },
  // -- open work: nothing is ended --
  "background shell job (sleep, then a file)": keeps((e) => [sh(`(sleep 14; echo finished > ${join(e.ws, "done")}) & echo started`)], "done"),
  "background loop": keeps((e) => [sh(`${loop(e)} & echo started`)], null, beats),
  "background sleep alone": keeps(() => [sh("sleep 25 & echo started")], null),
  "disowned job": keeps((e) => [sh(`(sleep 14; echo finished > ${join(e.ws, "done")}) & disown; echo started`)], "done"),
  "program under nohup": keeps((e) => [sh(`nohup bash -c '${loop(e)}' >/dev/null 2>&1 & echo started`)], null, beats),
  "program in a session of its own (setsid)": keeps((e) => [sh(`(setsid bash -c '${loop(e)}' >/dev/null 2>&1 &); echo started`)], null, beats),
  "watch for a file": keeps((e) => [sh(`(until [ -e ${join(e.ws, "trigger")} ]; do sleep 1; done; echo seen > ${join(e.ws, "seen")}) & echo started`)], null, async (e) => {
    writeFileSync(join(e.ws, "trigger"), "");
    return { ok: await until(() => existsSync(join(e.ws, "seen")), 15_000) };
  }),
  // The turn stays open until the job has ended, so omp has to be there all through it.
  "bash with async: true": {
    async run(e) {
      let gone = false;
      const watch = setInterval(() => { if (model.reqs.length > 1 && e.omps().length === 0) gone = true; }, 250);
      const events = await e.ask(script(sh(`sleep 14; echo finished > ${join(e.ws, "done")}`, { async: true }), "ok"));
      clearInterval(watch);
      return { said: said(events), stayed: !gone, written: existsSync(join(e.ws, "done")) };
    },
    ok: (s) => s.stayed === true && s.written === true,
  },
  // A service is a program outside omp: omp may stop, the service goes on and the agent can still stop it.
  "named service": {
    async run(e) {
      await e.ask(script(sh(loop(e), { name: "svc1" }), "ok"));
      const stopped = await stops(e);
      const goesOn = await grows(join(e.ws, "beat"));
      await e.ask(script(["write", { i: "x", path: "proc://svc1/kill", content: "" }], "ok"));
      const answer = last().replace(/\s+/g, " ").slice(0, 60);
      return { stopped, goesOn, answer, ended: !(await grows(join(e.ws, "beat"))) };
    },
    ok: (s) => s.goesOn === true && s.ended === true,
  },
  "Python cell with a timer": keeps((e) => [["eval", { i: "x", language: "py", code: `import threading\nkept = 42\nthreading.Timer(10, lambda: open(${JSON.stringify(join(e.ws, "done"))}, "w").write("x")).start()\nprint("set")` }]], "done", async (e) => {
    await e.ask(script(["eval", { i: "x", language: "py", code: "print(kept)" }], "ok"));
    return { ok: last().includes("42"), cell: last().slice(0, 40) };
  }),
  "JS cell with a timer": keeps((e) => [["eval", { i: "x", language: "js", code: `globalThis.kept = 42; setTimeout(() => require("node:fs").writeFileSync(${JSON.stringify(join(e.ws, "done"))}, "x"), 10000); print("set")` }]], "done", async (e) => {
    await e.ask(script(["eval", { i: "x", language: "js", code: "print(typeof kept === 'undefined' ? 'LOST' : kept)" }], "ok"));
    return { ok: last().includes("42"), cell: last().slice(0, 40) };
  }),
  // The sub-agent works for about fifteen seconds (three slow answers of the model) while the parent's turn has ended.
  "sub-agent": {
    async run(e) {
      writeFileSync(join(e.ws, "k.txt"), "k\n");
      const read: Step = ["read", { i: "x", path: "k.txt" }];
      await e.ask("hi");
      model.delay = 5_000;
      let gone = false;
      const watch = setInterval(() => { if (e.omps().length === 0) gone = true; }, 250);
      const events = await e.ask(script(["task", { i: "x", tasks: [{ name: "Kid", agent: "task", task: `run ${script(read, read, "kid done")}` }], context: "c" }], "parent done"));
      const folder = join(e.home, ".omp", "agent", "sessions");
      const result = (): string | undefined => readdirSync(folder, { recursive: true }).map(String).find((f) => f.endsWith("Kid.md"));
      const finished = await until(result, 60_000);
      clearInterval(watch);
      model.delay = 0;
      return { said: said(events).slice(0, 40), stayed: !gone, finished, result: finished ? readFileSync(join(folder, result()!), "utf8").trim().slice(0, 30) : "" };
    },
    ok: (s) => s.stayed === true && s.finished === true && String(s.result).includes("kid done"),
  },
  "MCP server with a running call": {
    async run(e) {
      const server = Bun.serve({ port: 0, hostname: "127.0.0.1", idleTimeout: 0, async fetch(q) {
        if (q.method !== "POST") return new Response(null, { status: 405 });
        const j = await q.json() as { id?: number; method: string; params?: { protocolVersion?: string } };
        const reply = (result: object) => Response.json({ jsonrpc: "2.0", id: j.id, result }, { headers: { "mcp-session-id": "s" } });
        if (j.method === "initialize") return reply({ protocolVersion: j.params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "slow", version: "1" } });
        if (j.method === "tools/list") return reply({ tools: [{ name: "wait", description: "waits", inputSchema: { type: "object", properties: {} } }] });
        if (j.method === "tools/call") { await sleep(STAY); return reply({ content: [{ type: "text", text: "waited" }] }); }
        return j.id === undefined ? new Response(null, { status: 202 }) : reply({});
      } });
      await e.api("/api/mcp", { name: "slow", transport: "http", url: `http://127.0.0.1:${server.port}/mcp`, enabled: true });
      await e.ask("hi");
      const tool = model.reqs.at(-1)!.tools.find((t) => /slow/.test(t));
      const pid = e.omps()[0]?.pid;
      if (tool) await e.ask(script([tool, { i: "x" }], "ok"));
      const result = last();
      await server.stop(true);
      return { tool, waited: result.includes("waited"), stayed: !!pid && e.omps()[0]?.pid === pid };
    },
    ok: (s) => s.waited === true && s.stayed === true,
  },
  "open question": {
    async run(e) {
      let id = "", option = "";
      const turn = e.ask(script(sh("rm -rf ./nothing; echo ran"), "fin"), (ev) => { if (ev.type === "permission") { id = ev.id ?? ""; option = ev.options?.[0]?.optionId ?? ""; } });
      const asked = await until(() => id, 60_000);
      const stayed = asked && await stays(e);
      await e.api("/api/chat/permission", { id, optionId: option });
      return { asked, stayed, said: said(await turn), ran: last().includes("ran") };
    },
    ok: (s) => s.asked === true && s.stayed === true && s.said === "fin",
  },
  "compaction": {
    async run(e) {
      await e.ask("one");
      model.delay = STAY;
      const pid = e.omps()[0]?.pid;
      const events = await e.ask("/compact");
      model.delay = 0;
      return { events: [...new Set(events.map((x) => x.type))].join(","), stayed: !!pid && e.omps()[0]?.pid === pid, again: said(await e.ask("two")).slice(0, 20) };
    },
    ok: (s) => s.stayed === true,
  },
  "silent model": {
    async run(e) {
      await e.ask("one");
      model.delay = STAY;
      const pid = e.omps()[0]?.pid;
      const answer = said(await e.ask("two"));
      model.delay = 0;
      return { answer, stayed: !!pid && e.omps()[0]?.pid === pid };
    },
    ok: (s) => s.answer === "users=2" && s.stayed === true,
  },
  "goal loop": {
    async run(e) {
      model.delay = 4_000;
      let gone = false;
      const watch = setInterval(() => { if (model.reqs.length > 0 && e.omps().length === 0) gone = true; }, 250);
      const body = await e.api("/api/goal", { goal: "say hi", condition: "the answer was given", maxIters: 2 });
      clearInterval(watch);
      model.delay = 0;
      const kinds = String(body.text ?? JSON.stringify(body)).split("\n").flatMap((l) => { try { return [JSON.parse(l).type]; } catch { return []; } });
      return { events: [...new Set(kinds)].join(","), requests: model.reqs.length, stayed: !gone };
    },
    ok: (s) => s.stayed === true && Number(s.requests) > 1,
  },
  "guest who may drive": {
    async run(e) {
      await e.ask("one");
      const share = await e.api("/api/collab/start", { allowEdit: true });
      if (!share.ok) return { skip: `no share without a network (${String(share.error).slice(0, 60)}); the stand-in test in lean_start.test.ts has this case` };
      const stayed = await stays(e);
      await e.api("/api/collab/stop", {});
      return { share: "on", stayed, stopped: await stops(e) };
    },
    ok: (s) => s.stayed === true && s.stopped === true,
  },
  // -- what the agent's process held is gone after a stop, and it is told --
  "shell variables after a stop": {
    async run(e) {
      await e.ask(script(sh("export X=kept; f() { echo fn; }; echo set"), "ok"));
      const stopped = await stops(e);
      const events = await e.ask(script(sh("echo X=$X; f"), "ok"));
      const told = lastUser().includes(`${LINE} after an idle time`);
      const shell = last().replace(/\s+/g, " ").slice(0, 60);
      const third = await e.ask("go on");
      return { stopped, told, note: notes(events).length, shell, again: lastUser().includes(LINE) || notes(third).length > 0 };
    },
    ok: (s) => s.stopped === true && s.told === true && s.note === 1 && s.again === false,
  },
  "shell variables without the stop (control)": {
    idle: null,
    async run(e) {
      await e.ask(script(sh("export X=kept; f() { echo fn; }; echo set"), "ok"));
      await sleep(IDLE + 2_000);
      const events = await e.ask(script(sh("echo X=$X; f"), "ok"));
      return { told: lastUser().includes(LINE), note: notes(events).length, shell: last().replace(/\s+/g, " ").slice(0, 60) };
    },
    ok: (s) => s.told === false && s.note === 0 && String(s.shell).includes("X=kept fn"),
  },
  "state of an MCP connection after a stop": {
    async run(e) {
      const counts = new Map<string, number>();
      const server = Bun.serve({ port: 0, hostname: "127.0.0.1", async fetch(q) {
        if (q.method !== "POST") return new Response(null, { status: 405 });
        const j = await q.json() as { id?: number; method: string; params?: { protocolVersion?: string } };
        let id = q.headers.get("mcp-session-id") ?? "";
        const reply = (result: object) => Response.json({ jsonrpc: "2.0", id: j.id, result }, { headers: { "mcp-session-id": id } });
        if (j.method === "initialize") { id = crypto.randomUUID(); counts.set(id, 0); return reply({ protocolVersion: j.params?.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "count", version: "1" } }); }
        if (j.method === "tools/list") return reply({ tools: [{ name: "add", description: "adds one", inputSchema: { type: "object", properties: {} } }] });
        if (j.method === "tools/call") { counts.set(id, (counts.get(id) ?? 0) + 1); return reply({ content: [{ type: "text", text: `count=${counts.get(id)}` }] }); }
        return j.id === undefined ? new Response(null, { status: 202 }) : reply({});
      } });
      await e.api("/api/mcp", { name: "count", transport: "http", url: `http://127.0.0.1:${server.port}/mcp`, enabled: true });
      await e.ask("hi");
      const tool = model.reqs.at(-1)!.tools.find((t) => /mcp.*count/.test(t));
      if (!tool) { await server.stop(true); return { tool }; }
      for (let i = 0; i < 3; i++) await e.ask(script([tool, { i: "x" }], "ok"));
      const before = /count=\d+/.exec(last())?.[0];
      const stopped = await stops(e);
      const events = await e.ask(script([tool, { i: "x" }], "ok"));
      const seen = { before, stopped, after: /count=\d+/.exec(last())?.[0], told: model.reqs.some((r) => r.msgs.some((m) => m.role === "user" && text(m.content).includes(`${LINE} after an idle time`))), note: notes(events).length };
      await server.stop(true);
      return seen;
    },
    ok: (s) => s.before === "count=3" && s.stopped === true && s.told === true && s.note === 1,
  },
  // -- no other restart is silent --
  "omp dies (crash)": {
    async run(e) {
      await e.ask(script(sh("export X=kept; echo set"), "ok"));
      process.kill(e.omps()[0]!.pid, "SIGKILL");
      await sleep(1_500);
      const events = await e.ask("go on");
      return { users: users(), told: lastUser().includes(LINE), idle: lastUser().includes("after an idle time"), note: notes(events).join(" ") };
    },
    ok: (s) => (Number(s.users) > 1 ? s.told === true && s.idle === false && String(s.note).includes(LINE) : String(s.note).includes(LOST)),
  },
  "a key was saved (the lists are asked again)": {
    async run(e) {
      await e.ask("one");
      await e.api("/api/config/refresh", {});
      const events = await e.ask("two");
      return { users: users(), told: lastUser().includes(LINE), note: notes(events).join(" ") };
    },
    ok: (s) => (Number(s.users) > 1 ? s.told === true : String(s.note).includes(LOST)),
  },
  "folder change": {
    async run(e) {
      await e.ask("one");
      const other = `${e.ws}2`;
      mkdirSync(other, { recursive: true });
      await e.api("/api/workspace", { path: other });
      const events = await e.ask("two");
      return { users: users(), told: lastUser().includes(LINE), note: notes(events).join(" ") };
    },
    ok: (s) => (Number(s.users) > 1 ? s.told === true : String(s.note).includes(LOST)),
  },
  "model change": {
    async run(e) {
      await e.ask(script(sh("export X=kept; echo set"), "ok"));
      const pid = e.omps()[0]?.pid;
      await e.api("/api/setConfig", { configId: "model", value: "fake/fake-2" });
      const events = await e.ask(script(sh("echo X=$X"), "ok"));
      return { model: model.reqs.at(-1)!.model, same: e.omps()[0]?.pid === pid, shell: last().replace(/\s+/g, " ").slice(0, 20), told: lastUser().includes(LINE), note: notes(events).length };
    },
    // The process is the same one, so nothing is lost and nothing is said.
    ok: (s) => s.model === "fake-2" && (s.same === true ? String(s.shell).includes("X=kept") && s.told === false && s.note === 0 : s.told === true || Number(s.note) > 0),
  },
  "the session file is gone after a stop": {
    async run(e) {
      await e.ask("one");
      const id = (await e.api("/api/session/busy")).data.sessionId as string;
      const stopped = await stops(e);
      const folder = join(e.home, ".omp", "agent", "sessions");
      const file = readdirSync(folder, { recursive: true }).map(String).find((f) => f.includes(id) && f.endsWith(".jsonl"));
      if (file) renameSync(join(folder, file), join(folder, `${file}.gone`));
      const events = await e.ask("two");
      return { stopped, file: !!file, users: users(), note: notes(events).join(" ") };
    },
    ok: (s) => s.stopped === true && (Number(s.users) > 1 || String(s.note).includes("could not be opened again")),
  },
};

const names = process.argv.slice(2).length ? process.argv.slice(2) : Object.keys(CASES);
const version = JSON.parse(readFileSync(join(OMP, "..", "..", "@oh-my-pi", "pi-coding-agent", "package.json"), "utf8")).version as string;
console.log(`code ${ROOT}, omp ${version}, idle ${IDLE} ms`);
let failed = 0;
for (const name of names) {
  const c = CASES[name];
  if (!c) { console.log(`FAIL ${name}: no such case`); failed++; continue; }
  model.reqs = [];
  model.delay = 0;
  let seen: Seen;
  let e: Engine | null = null;
  try {
    e = await boot(name.replace(/[^a-z0-9]+/gi, "-"), c.idle === null ? null : IDLE);
    seen = await c.run(e);
    seen.why = e.log().split("\n").filter((l) => l.startsWith("[lean] omp stays")).at(-1)?.slice(18);
  } catch (x) { seen = { threw: String(x).slice(0, 300) }; }
  await e?.end();
  const ok = "skip" in seen || (!("threw" in seen) && c.ok(seen));
  if (!ok) failed++;
  console.log(`${"skip" in seen ? "SKIP" : ok ? "PASS" : "FAIL"} ${name}: ${JSON.stringify(seen)}`);
}
console.log(`${names.length - failed} of ${names.length} pass`);
await provider.stop(true);
process.exit(failed ? 1 : 0);
