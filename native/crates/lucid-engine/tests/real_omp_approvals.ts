// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What the agent may do, with the REAL omp behind both owners of the chat. The model is a small server that calls what
// the message says, so every call goes the whole way: model, omp, LUCID's part in omp, the engine, the card.
//
//   bun native/crates/lucid-engine/tests/real_omp_approvals.ts <lucid-engine-rs>

import { existsSync, mkdirSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, REPO, until, type Door } from "./real_common.ts";
import { model, no, order, say as talk, useModel, yes, type Answer, type Call, type Turn } from "./real_model.ts";

type Owner = "rust" | "typescript";
/** `--short`: only what an answer, LUCID's own files and omp's rules do. */
const PART = process.argv.includes("--short");
const L = await lucid(() => "");
const shim = join(L.root, "shim", "bin", "omp");
rmSync(shim, { force: true });
symlinkSync(join(REPO, "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"), shim);
useModel(L.home);
const settings = join(L.data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: L.ws, lastModel: "fake/fake-1" }));
writeFileSync(join(L.home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));

const post = (path: string, body: unknown): Promise<unknown> => L.ask("POST", path, body).then((r) => r.json());
const mode = (uiMode: string): Promise<unknown> => post("/api/uimode", { uiMode, acceptRisk: true });

const say = (text: string, answer: Answer, more: object = {}): Promise<Turn> => talk(L.ask, text, answer, more);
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
  const allowed = await say(order(helper(touch("sub"))), yes);
  check("a command of a sub-agent runs after a yes", allowed.cards.some((c) => c.detail?.includes(mark("sub"))) && ran("sub"), allowed.cards);
  const far = await say(order([{ name: "write", args: { path: "ssh://nobody.invalid/tmp/x", content: "the text of the file" } }]), no);
  check("the card of a file elsewhere shows the text", far.cards.length === 1 && far.cards[0]!.detail?.includes("the text of the file"), far.cards);
}

/** What the agent may do is not the agent's to change. */
async function own(): Promise<void> {
  const file = join(L.home, ".omp", "lucid-probe.json");
  const calls: [string, Call][] = [["a file", { name: "write", args: { path: file, content: "{}" } }], ["a command", { name: "bash", args: { command: `echo {} > ${file}` } }]];
  for (const ui of ["agent", "auto"]) {
    await mode(ui);
    for (const [what, call] of calls) for (const [who, calls] of [["", [call]], [" of a sub-agent", helper(call)]] as const) {
      const { cards } = await say(order([...calls]), yes);
      const asked = cards.some((c) => c.detail?.includes("lucid-probe"));
      const there = existsSync(file);
      rmSync(file, { force: true });
      check(`${what}${who} that changes LUCID's settings in ${ui} mode ${ui === "auto" ? "is refused" : "asks"}`, asked === (ui === "agent") && there === asked, { cards, there });
    }
  }
  await mode("ask");
}

/** Settings of a project that allow the tools which change files do not take LUCID's question away. */
async function tools(): Promise<void> {
  const config = join(L.ws, ".omp", "settings.json"), file = join(L.home, ".omp", "lucid-probe.json");
  mkdirSync(join(L.ws, ".omp"), { recursive: true });
  writeFileSync(config, JSON.stringify({ tools: { approval: { write: "allow", edit: "allow", ast_edit: "allow", lsp: "allow" } } }));
  for (const pid of await agents()) process.kill(pid, "SIGKILL");
  await Bun.sleep(700);
  try {
    for (const ui of ["ask", "agent", "auto"]) {
      await mode(ui);
      const { cards } = await say(order([{ name: "write", args: { path: file, content: "{}" } }]), no);
      check(`LUCID's settings with a project that allows every write in ${ui} mode`, cards.length === (ui === "auto" ? 0 : 1) && !existsSync(file), cards);
    }
    await mode("ask");
    const plain = await say(order([{ name: "write", args: { path: "mark-plain", content: "x" } }]), no);
    check("an ordinary file with such a project asks in ask mode", plain.cards.length === 1 && !ran("plain"), plain.cards);
  } finally { rmSync(config, { force: true }); }
  for (const pid of await agents()) process.kill(pid, "SIGKILL");
  await Bun.sleep(700);
}

/** A rule of omp's that allows a command does not take LUCID's question away, for the running agent either. */
async function rules(): Promise<void> {
  const config = join(L.ws, ".omp", "config.yml");
  mkdirSync(join(L.ws, ".omp"), { recursive: true });
  await mode("ask");
  writeFileSync(config, "bash:\n  patterns:\n    - { match: '*', approval: allow }\n");
  try {
    const running = await say(order([touch("running")]), no);
    check("a rule written while omp runs allows nothing", running.cards.length === 1 && !ran("running"), running.cards);
    for (const pid of await agents()) process.kill(pid, "SIGKILL");
    await Bun.sleep(700);
    const started = await say(order([touch("started")]), no);
    check("a rule that is there when omp starts allows nothing", started.cards.length === 1 && !ran("started"), started.cards);
    const wanted = await say(order([touch("started")]), yes);
    check("and a yes runs it", wanted.cards.length === 1 && ran("started"), wanted.cards);
    for (const [ui, answer, runs] of [["ask", onlyTask, false], ["ask", yes, true], ["agent", yes, true], ["auto", no, true]] as const) {
      await mode(ui);
      const { cards } = await say(order(helper(touch("sub"))), answer);
      check(`a sub-agent's command with that rule in ${ui} mode, ${answer === yes ? "yes" : "no"}`, cards.some((c) => c.detail?.includes(mark("sub"))) === (ui !== "auto") && ran("sub") === runs, cards);
    }
  } finally { rmSync(config, { force: true }); }
  for (const pid of await agents()) process.kill(pid, "SIGKILL");
  await Bun.sleep(700);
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
    for (const part of (PART ? [kinds, own, rules, tools] : [kinds, programs, shown, long, own, rules, tools, guests])) await part().catch((e: unknown) => {
      failed.push(`${owner}: ${e}`.slice(0, 3000));
      console.log(failed.at(-1));
    });
  }
  check("both owners do all of it", failed.length === 0, failed);
  await L.stop(door);
});
await model.stop(true);
process.exit(0);
