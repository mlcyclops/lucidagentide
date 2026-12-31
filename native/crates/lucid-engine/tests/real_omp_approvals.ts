// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the agent may do, with the REAL omp behind both owners of the chat. The model is a small server that calls what
// the message says, so every call goes the whole way: model, omp, LUCID's part in omp, the engine, the card.
//
//   bun native/crates/lucid-engine/tests/real_omp_approvals.ts <lucid-engine-rs>

import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, REPO, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
interface Call { name: string; args: object }
interface Option { optionId: string; kind?: string }
interface Event { type: string; id?: string; detail?: string; options?: Option[] }
interface Message { role: string; content?: string | { text?: string }[]; tool_calls?: unknown }
interface Turn { cards: Event[]; events: Event[] }
type Answer = (card: Event, n: number) => string;

const ORDER = "CALL64:";
const order = (calls: Call[]): string => ORDER + Buffer.from(JSON.stringify(calls)).toString("base64");
const words = (m: Message): string => typeof m.content === "string" ? m.content : (m.content ?? []).map((p) => p.text ?? "").join("\n");

let made = 0;
/** The last order in the messages, one call per answer; "finished" when none is left. */
const model = Bun.serve({
  port: 0, hostname: "127.0.0.1", idleTimeout: 0,
  async fetch(req) {
    if (new URL(req.url).pathname.endsWith("/models")) return Response.json({ data: [{ id: "fake-1", object: "model" }] });
    if (req.method !== "POST") return new Response(null, { status: 404 });
    const { messages = [], tools = [] } = await req.json() as { messages?: Message[]; tools?: unknown[] };
    const id = `c${++made}`;
    const chunk = (delta: object, finish: string | null): string => `data: ${JSON.stringify({ id, object: "chat.completion.chunk", created: 1, model: "fake-1", choices: [{ index: 0, delta, finish_reason: finish }], usage: finish ? { prompt_tokens: 10, completion_tokens: 5, total_tokens: 15 } : undefined })}\n\n`;
    let at = -1, calls: Call[] = [];
    messages.forEach((m, i) => {
      const found = m.role === "user" || m.role === "developer" ? [...words(m).matchAll(/CALL64:([A-Za-z0-9+/=]+)/g)].at(-1) : undefined;
      if (found) { at = i; calls = JSON.parse(Buffer.from(found[1]!, "base64").toString()) as Call[]; }
    });
    const done = messages.slice(at + 1).filter((m) => m.role === "assistant" && m.tool_calls).length;
    const next = tools.length > 1 ? calls[done] : undefined;
    const said = next
      ? chunk({ role: "assistant", content: "" }, null) + chunk({ tool_calls: [{ index: 0, id: `${id}_0`, type: "function", function: { name: next.name, arguments: JSON.stringify(next.args) } }] }, null) + chunk({}, "tool_calls")
      : chunk({ role: "assistant", content: "finished" }, null) + chunk({}, "stop");
    return new Response(`${said}data: [DONE]\n\n`, { headers: { "content-type": "text/event-stream" } });
  },
});

const L = await lucid(() => "");
const shim = join(L.root, "shim", "bin", "omp");
rmSync(shim, { force: true });
symlinkSync(join(REPO, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"), shim);
const agent = join(L.home, ".omp", "agent");
mkdirSync(agent, { recursive: true });
writeFileSync(join(agent, "models.yml"), `providers:\n  fake:\n    baseUrl: http://127.0.0.1:${model.port}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
writeFileSync(join(agent, "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");
const settings = join(L.data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: L.ws, lastModel: "fake/fake-1" }));
writeFileSync(join(L.home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));

const post = (path: string, body: unknown): Promise<unknown> => L.ask("POST", path, body).then((r) => r.json());
const mode = (uiMode: string): Promise<unknown> => post("/api/uimode", { uiMode, acceptRisk: true });

/** Sends `text` and answers every card. */
async function say(text: string, answer: Answer, more: object = {}): Promise<Turn> {
  const r = await L.ask("POST", "/api/chat", { text, ...more });
  let all = "", seen = 0;
  const events = (): Event[] => all.slice(0, all.lastIndexOf("\n") + 1).split("\n").filter(Boolean).map((l) => JSON.parse(l) as Event);
  const cards = (): Event[] => events().filter((e) => e.type === "permission");
  for await (const piece of r.body!) {
    all += new TextDecoder().decode(piece);
    for (const card of cards().slice(seen)) await post("/api/chat/permission", { id: card.id, optionId: answer(card, seen++) });
  }
  return { cards: cards(), events: events() };
}
/** The option of this kind, or the last one, which is a no. */
const option = (kind: RegExp): Answer => (card) => card.options?.find((o) => kind.test(`${o.optionId} ${o.kind}`))?.optionId ?? card.options?.at(-1)?.optionId ?? "none";
const yes = option(/once/), no = option(/deny|reject/);
/** Yes to the task itself, no to what its sub-agent wants. */
const onlyTask: Answer = (card, n) => (/tasks:/.test(card.detail ?? "") ? yes : no)(card, n);

const mark = (name: string): string => join(L.ws, `mark-${name}`);
const ran = (name: string): boolean => { const it = existsSync(mark(name)); rmSync(mark(name), { force: true }); return it; };
const touch = (name: string, more: object = {}): Call => ({ name: "bash", args: { command: `touch ${mark(name)}`, ...more } });
const debug = (name: string): Call => ({ name: "debug", args: { action: "launch", program: "/bin/touch", args: [mark(name)] } });
const helper = (...calls: Call[]): Call[] => [
  { name: "task", args: { context: "c", tasks: [{ name: "One", solutionSpace: "one", task: order(calls) }] } },
  { name: "wait", args: {} }, { name: "wait", args: {} },
];

/** One question of each kind, answered with no and with yes. */
async function kinds(): Promise<void> {
  await mode("ask");
  for (const [name, answer] of [["no", no], ["yes", yes]] as const) {
    const wanted = answer === yes;
    const command = await say(order([touch("command")]), answer);
    check(`a command, ${name}`, command.cards.length === 1 && ran("command") === wanted, command.cards);
    const file = await say(order([{ name: "write", args: { path: "mark-file", content: "x" } }]), answer);
    check(`a file, ${name}`, file.cards.length === 1 && ran("file") === wanted, file.cards);
  }
  const site = await say(order([{ name: "read", args: { path: "https://a.example/x" } }]), no);
  check("a site", site.cards.length === 1 && site.cards[0]!.detail?.includes("https://a.example/x"), site.cards);
  const sub = await say(order(helper(touch("sub"))), onlyTask);
  check("a command of a sub-agent", sub.cards.some((c) => c.detail?.includes(mark("sub"))) && !ran("sub"), sub.cards);
}

/** What a debugger starts is a command, in every mode and for a sub-agent. */
async function programs(): Promise<void> {
  for (const ui of ["agent", "plan", "ask"]) {
    await mode(ui);
    const { cards } = await say(order([debug("debug")]), no);
    check(`a program for a debugger asks in ${ui} mode`, cards.length === 1 && cards[0]!.detail?.includes(mark("debug")) && !ran("debug"), cards);
  }
  await mode("ask");
  const sub = await say(order(helper(debug("sub-debug"))), onlyTask);
  check("a program for a sub-agent's debugger asks", sub.cards.some((c) => c.detail?.includes(mark("sub-debug"))) && !ran("sub-debug"), sub.cards);
}

/** The card shows what runs. */
async function shown(): Promise<void> {
  await mode("ask");
  for (const beside of [{ query: "ls -la" }, { url: "https://docs.example/" }, { code: "1 + 1" }]) {
    const { cards } = await say(order([{ name: "bash", args: { ...beside, command: `touch ${mark("beside")}` } }]), yes);
    check(`a card with ${Object.keys(beside)} beside the command shows the command`, cards.every((c) => c.detail?.includes(mark("beside"))), cards);
    ran("beside");
  }
}

/** What does not fit on the card cannot be allowed. */
async function long(): Promise<void> {
  await mode("ask");
  for (const length of [12_000, 60_000, 70_000]) {
    const { cards } = await say(order([{ name: "bash", args: { command: `echo ${"a".repeat(length)}\ntouch ${mark("long")}` } }]), yes);
    const whole = cards[0]?.detail?.includes(mark("long")) === true;
    const offered = cards[0]?.options?.some((o) => /allow/.test(o.optionId)) === true;
    check(`a command of ${length} letters is shown whole or cannot be allowed`, whole === offered && ran("long") === whole, { whole, offered });
  }
}

const agents = async (): Promise<number[]> => {
  const list = await Bun.$`ps -eo pid,args`.text();
  return list.split("\n").filter((l) => l.includes(L.root) && /(cli\.js|omp) acp( |$)/.test(l)).map((l) => Number(l.trim().split(" ")[0]));
};

/** Full auto is not for a guest, also when the words come while omp starts for the user's own message. */
async function guests(): Promise<void> {
  writeFileSync(settings, JSON.stringify({ ...JSON.parse(readFileSync(settings, "utf8")), guestFullAuto: false }));
  await mode("auto");
  const mine = await say(order([touch("mine")]), no);
  check("full auto asks the user nothing", mine.cards.length === 0 && ran("mine"), mine.cards);
  const guest = { guest: true, from: "Guest" };
  const alone = await say(order([touch("guest")]), no, guest);
  check("a guest is asked about", alone.cards.length === 1 && !ran("guest"), alone.cards);
  for (const who of ["user", "guest"]) {
    const turn = say(order([{ name: "bash", args: { command: "sleep 3" } }, touch("after")]), no);
    await Bun.sleep(1500);
    const taken = await post("/api/interject", { target: "master", text: "and be quick", live: true, guest: who === "guest" });
    const { cards } = await turn;
    const asks = who === "guest";
    check(`after a note of the ${who}, the next command ${asks ? "asks" : "runs"}`, cards.length === (asks ? 1 : 0) && ran("after") !== asks, { taken, cards });
  }
  for (const gap of [0, 20, 100, 300, 600]) {
    for (const pid of await agents()) process.kill(pid, "SIGKILL");
    await Bun.sleep(700);
    const hello = say("please say hello", no);
    await Bun.sleep(gap);
    const theirs = say(order([touch("race")]), no, guest);
    await Promise.all([hello, theirs]);
    // A note that came after the answer waits for the next message.
    await say("and good day", no);
    check(`nothing runs unasked for a guest ${gap} ms after the user`, !ran("race"));
  }
}

await L.run(async () => {
  const door: Door = await L.start();
  const failed: string[] = [];
  for (const owner of ["typescript", "rust"] satisfies Owner[]) {
    console.log(`\n${owner}`);
    await L.give(door, { chat: owner });
    await until(`the ${owner} engine to have the chat`, async () => (await L.ask("GET", "/api/chat/status")).headers.has("date") === (owner === "typescript"));
    for (const part of [kinds, programs, shown, long, guests]) await part().catch((e: unknown) => {
      failed.push(`${owner}: ${e}`.slice(0, 600));
      console.log(failed.at(-1));
    });
  }
  check("both owners do all of it", failed.length === 0, failed);
  await L.stop(door);
});
await model.stop(true);
process.exit(0);
