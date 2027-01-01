// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What takes part in the chat beside the window, before the REAL engine (desktop/dev.ts): a guest and a phone over a
// real relay, a goal with a question in the middle, an automation that is due during a turn. The TypeScript engine owns
// the chat first and then this program, and both must show and do the same. Between them, and at the end, the chat
// changes its owner and goes on in the same session. Run by hand like real_chat.ts (about three minutes):
//
//   unshare -rn sh -c 'ip link set lo up && timeout 400 bun native/crates/lucid-engine/tests/real_chat_shared.ts BINARY'

import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { importRoomKey } from "../../../../desktop/collab/crypto.ts";
import { CollabGuest } from "../../../../desktop/collab/guest.ts";
import { parseShareLink } from "../../../../desktop/collab/link.ts";
import { CollabSocket } from "../../../../desktop/collab/relay_client.ts";
import { asPackage, check, freePort, lucid, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
interface Event { type: string; text?: string; [k: string]: unknown }

/** What every round of a goal ends with, and what its checker is asked. */
const ROUND = "(it records what's done across iterations).";
const checks = (command: string): string => `Run this verification command and report whether it passed:\n\n\`\`\`\n${command}\n\`\`\``;
const L = await lucid((root) => {
  const steps = join(root, "home", "steps.json");
  const asks = (toolCallId: string, name: string, kind: string, rawInput: object): object[] => [
    { update: { sessionUpdate: "tool_call", toolCallId, name, title: name, kind, status: "pending", rawInput } },
    { permission: { toolCallId, name, title: name, kind, rawInput } },
  ];
  writeFileSync(steps, JSON.stringify({
    chat: true,
    models: { offered: ["p/one", "p/two", "p/claude-haiku-5"] },
    modes: { offered: ["default", "plan"] },
    prompts: {
      hello: [{ chunk: "good " }, { chunk: "day" }],
      "a long one": [{ chunk: "it begins" }, { hang: true }],
      "a command": [...asks("c1", "bash", "execute", { command: "npm install x" }), { chunk: "asked" }],
      [ROUND]: [...asks("g1", "bash", "execute", { command: "npm install x" }), ...asks("g2", "write", "edit", { path: "a.txt", content: "x" }),
        ...asks("g3", "delete", "delete", { path: "a.txt" }), ...asks("g4", "fetch", "fetch", { url: "https://a.example/x" }),
        { update: { sessionUpdate: "usage_update", used: 10, size: 100, cost: { amount: 1, currency: "USD" } } }, { pause: 500 }, { chunk: "a round" }],
      [checks("true")]: [{ chunk: '{"done": true, "reason": "it passed"}' }],
      [checks("false")]: [{ chunk: '{"done": false, "reason": "it failed"}' }],
    },
  }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "home", "trace") })});`;
});
asPackage(L.root);
const trace = join(L.home, "trace");
writeFileSync(trace, "");
const traced = (): { method?: string; side: boolean; pid: number; params?: { sessionId?: string; value?: string; prompt?: { text?: string }[] } }[] =>
  readFileSync(trace, "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line));

const events = (text: string): Event[] => text.split("\n").filter(Boolean).map((line) => JSON.parse(line));
async function data<T>(method: string, path: string, body?: unknown): Promise<T> {
  const answer = await L.ask(method, path, body).then((r) => r.json()) as { ok: boolean; data: T };
  if (!answer.ok) throw new Error(`FAIL: ${method} ${path} ${JSON.stringify(answer)}`);
  return answer.data;
}
const busy = (): Promise<{ busy: string | null; sessionId: string | null }> => data("GET", "/api/session/busy");

/** What is the same in two runs, without the chatter of the clock. */
function shown(all: Event[]): unknown[] {
  const out: unknown[] = [];
  let text = "";
  const flush = (): void => { if (text) out.push(["token", text]); text = ""; };
  for (const e of all) {
    if (e.type === "token") { text += e.text; continue; }
    if (/^(ping|usage|progress|note|tool-meta|permission-gone|turn-snapshot|goal-memory)$/.test(e.type)) continue;
    flush();
    if (e.type === "goal-report") out.push([e.type, String(e.markdown).split("\n").filter((line) => /dial|budget|blocked|delete|npm/i.test(line))]);
    else if (e.type === "permission") out.push([e.type, e.detail, (e.options as { optionId: string }[]).map((o) => o.optionId)]);
    else out.push([e.type, e.text ?? e.name ?? e.reason ?? null]);
  }
  flush();
  return out;
}

/** Runs a stream and answers its cards, one after the other. */
async function run(path: string, body: object, ...options: string[]): Promise<Event[]> {
  const r = await L.ask("POST", path, body);
  if (!r.body) throw new Error("no body");
  let all = "", seen = 0;
  for await (const piece of r.body) {
    all += new TextDecoder().decode(piece);
    for (const card of events(all.slice(0, all.lastIndexOf("\n") + 1)).filter((e) => e.type === "permission").slice(seen))
      await data("POST", "/api/chat/permission", { id: card.id, optionId: options[seen++] ?? "nope" });
  }
  if (seen !== options.length) throw new Error(`${path}: ${seen} cards, not ${options.length}\n${all}`);
  return events(all);
}

interface Joined { guest: CollabGuest; heard: Event[]; said: [string, string][]; ended: string[] }
/** A guest with this link, as a browser or a phone is one. */
async function join_(name: string, link: string, since = 0): Promise<Joined> {
  const to = parseShareLink(link);
  const socket = new CollabSocket({ wsUrl: `${to.relay}/r/${to.roomId}`, role: "guest", key: await importRoomKey(to.key) });
  const [heard, said, ended]: [Event[], [string, string][], string[]] = [[], [], []];
  const guest = new CollabGuest(socket, { name, writeToken: to.writeToken }, {
    onEvent: (e) => heard.push(e as unknown as Event), onUserTurn: (text, from) => said.push([from, text]), onEnd: (why) => ended.push(why),
  });
  guest.seedSince(since);
  guest.start();
  await until(`${name} to be in`, async () => /live|ended/.test(guest.view().phase));
  // The answer with the link does not wait for the host to be in the room.
  if (guest.view().note === "no such room") { await Bun.sleep(100); return join_(name, link, since); }
  await until(`${name} to be in`, async () => guest.view().phase === "live").catch((e: unknown) => { throw new Error(`${String(e)}: ${link} ${JSON.stringify(guest.view())}`); });
  return { guest, heard, said, ended };
}
const over = (who: Joined, n: number): Promise<unknown> => until("the end of the turn", async () => who.heard.filter((e) => e.type === "done").length >= n);
const talk = (who: Joined): unknown[] => who.guest.view().transcript.map((t) => [t.role, t.text]);

/** The window asks what the guests want and does it, as app.ts. */
async function inbox<T>(what: "prompt" | "abort" | "model"): Promise<T> {
  return await until(`the ${what} of a guest`, async () => (await data<Record<string, unknown>>("GET", "/api/collab/guest-inbox"))[what] || null) as T;
}

const kept = (name: string): string => join(L.root, "home", ".omp", name);

async function shared(said: Record<string, unknown>): Promise<void> {
  const port = await freePort();
  await data("POST", "/api/collab/relay/serve", { port });
  const share = await data<{ fullLink: string; viewLink: string }>("POST", "/api/collab/start", { allowEdit: true, favModels: ["p/one", "p/two"] });
  const at = (link: string): string => (parseShareLink(link).relay ? link : `ws://127.0.0.1:${port}/${link}`);
  const ann = await join_("Ann", at(share.viewLink));
  let phone = await join_("Phone", at(share.fullLink));
  said["a guest who watches does not write"] = [ann.guest.sendPrompt("hello"), ann.guest.view().readOnly, phone.guest.view().readOnly];

  check("the phone writes", phone.guest.sendPrompt("hello"));
  const asked = await inbox<{ text: string; from: string }>("prompt");
  said["what the phone asks"] = asked;
  said["the turn of the phone"] = shown(await run("/api/chat", { text: asked.text, from: asked.from, guest: true }));
  await Promise.all([over(ann, 1), over(phone, 1)]);
  said["a command, in a turn of the window"] = shown(await run("/api/chat", { text: "a command" }, "exec:allow-once"));
  await Promise.all([over(ann, 2), over(phone, 2)]);
  for (const [name, who] of [["Ann", ann], ["the phone", phone]] as const) said[`what ${name} saw`] = [shown(who.heard), who.said];

  // The phone goes in the middle of a turn, comes back, and stops it.
  const long = L.ask("POST", "/api/chat", { text: "a long one", requestId: "long" }).then((r) => r.text());
  await until("the phone to see it", async () => phone.heard.some((e) => e.text === "it begins"));
  check("the phone sends a note", phone.guest.interject("master", "faster"));
  const since = phone.guest.since();
  const held = phone.guest.view().transcript.length;
  phone.guest.leave();
  await until("the phone to be gone", async () => !(await data<{ participants: { name: string }[] }>("GET", "/api/collab/status")).participants.some((p) => p.name === "Phone"));
  phone = await join_("Phone", at(share.fullLink), since);
  said["what the phone finds"] = [held, talk(phone)];
  check("the phone stops the turn", phone.guest.abort());
  await inbox("abort");
  await data("POST", "/api/chat/cancel", { requestId: "long" });
  const note = events(await long);
  said["the turn it stopped"] = shown(note);
  await over(phone, 1);

  // A change of the model is the window's to make, and the guests see it.
  await until("the models", async () => phone.guest.view().options?.models.length === 2);
  check("the phone picks a model", phone.guest.setModel("p/two"));
  await data("POST", "/api/setConfig", { configId: "model", value: (await inbox<{ value: string }>("model")).value });
  await until("the phone to see the model", async () => phone.guest.view().options?.activeModel === "p/two");
  await data("POST", "/api/setConfig", { configId: "model", value: "p/one" });
  await until("the phone to see the other", async () => phone.guest.view().options?.activeModel === "p/one");
  said["the talk as the phone has it"] = talk(phone);

  // The card of a lane the phone may answer, and the audit says who did.
  writeFileSync(kept("lucid-audit.jsonl"), "");
  const spawned = await data<{ id?: string; lane?: { id: string } }>("POST", "/api/fleet/spawn", { cwd: L.ws, name: "Side" });
  const id = spawned.id ?? spawned.lane!.id;
  type Lane = { id: string; status: string; pendingApproval?: { id: string } | null };
  const lane = async (): Promise<Lane | undefined> => (await data<{ lanes: Lane[] }>("GET", "/api/fleet/status")).lanes.find((l) => l.id === id);
  check("the phone asks the lane", phone.guest.fleetPrompt(id, "a command"));
  await until("the card of the lane", async () => (await lane())?.status === "needs-approval");
  const card = (await lane())?.pendingApproval?.id ?? "";
  await Bun.sleep(1500); // a card that has just opened takes no yes
  check("the one who watches does not answer it", !ann.guest.fleetAnswer(id, card, true));
  check("the phone answers it", phone.guest.fleetAnswer(id, card, true));
  await until("the lane to go on", async () => (await lane())?.status !== "needs-approval");
  said["who answered the lane"] = await until("the record", async () => readFileSync(kept("lucid-audit.jsonl"), "utf8").split("\n").filter((l) => l.includes("lane_approval") || l.includes("answered a request")).map((l) => JSON.parse(l)).map((e) => [e.message, (e.observables as { name: string; value: string }[]).find((o) => o.name === "actor")?.value]).at(0));
  check("the audit names the phone", JSON.stringify(said["who answered the lane"]).includes("guest "), said["who answered the lane"]);
  await data("POST", "/api/fleet/stop", { laneId: id });

  await data("POST", "/api/collab/stop", {});
  await until("the guests to be told", async () => ann.ended.length && phone.ended.length);
  // Why is not compared: the word of the host and the closing of its room race to each guest.
  said["the end"] = [ann.ended.length, phone.ended.length];
  await data("POST", "/api/collab/relay/serve", { enabled: false });
}

/** What the audit has now of calls that were decided. */
const audit = (): unknown[] => readFileSync(kept("lucid-audit.jsonl"), "utf8").split("\n").filter(Boolean).map((line) => JSON.parse(line)).map((e) => [e.disposition_id, e.finding_info?.title, e.message]);

async function goals(said: Record<string, unknown>): Promise<void> {
  mkdirSync(join(L.root, "home", ".omp"), { recursive: true });
  writeFileSync(kept("lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));
  writeFileSync(kept("lucid-audit.jsonl"), "");
  const goal = { goal: "make the file", maxIters: 2 };
  said["a goal"] = shown(await run("/api/goal", { ...goal, command: "true" }, "egress:allow-once"));
  said["a goal that does not get there"] = shown(await run("/api/goal", { ...goal, command: "false" }, "egress:deny", "egress:allow-once"));
  // Of the cheaper models that the chat offers, whichever engine has it.
  said["the model that checks"] = [...new Set(traced().filter((l) => l.side && l.method === "session/set_config_option").map((l) => l.params?.value))];
  check("a cheaper model checks", Bun.deepEquals(said["the model that checks"], ["p/claude-haiku-5"]), said["the model that checks"]);
  said["a goal that is too dear"] = shown(await run("/api/goal", { ...goal, command: "false", budgetUsd: 0.5 }, "egress:deny"));
  check("it says that the budget is used up", JSON.stringify(said["a goal that is too dear"]).includes("budget cap $0.50 reached"), said["a goal that is too dear"]);
  await Bun.sleep(300); // the last record is on its way
  said["the audit of the goals"] = audit();

  // Stop means the goal, in the middle of its card.
  const r = await L.ask("POST", "/api/goal", { ...goal, command: "false" });
  const all: string[] = [];
  const end = (async () => { for await (const piece of r.body!) all.push(new TextDecoder().decode(piece)); })();
  await until("its card", async () => all.join("").includes('"permission"'));
  said["busy in a goal"] = (await busy()).busy;
  said["a switch in a goal"] = (await L.ask("POST", "/api/newSession", {})).status;
  await data("POST", "/api/chat/cancel", {});
  await end;
  said["a goal that was stopped"] = shown(events(all.join("")));
  said["after the goal"] = [(await busy()).busy, shown(await run("/api/chat", { text: "hello" }))];
  // Words of a person are no goal's: the command asks again.
  said["a command after the goals"] = shown(await run("/api/chat", { text: "a command" }, "exec:deny"));
}

/** An automation is due while a turn runs, which it leaves alone, and runs when that is over. */
async function automations(said: Record<string, unknown>): Promise<void> {
  type Automation = { id: string; lastResult?: string };
  const { id } = await data<Automation>("POST", "/api/automations", { goal: "tidy up", command: "true", maxIters: 1, cadence: { kind: "interval", everyMin: 1 } });
  writeFileSync(kept("lucid-audit.jsonl"), "");
  const file = join(L.ws, ".omp", "automations.json");
  const list = JSON.parse(readFileSync(file, "utf8")) as (Automation & { lastRunAt?: number; createdAt: number })[];
  for (const a of list) { a.createdAt = 1; a.lastRunAt = 1; }
  writeFileSync(file, JSON.stringify(list));
  const long = L.ask("POST", "/api/chat", { text: "a long one", requestId: "long" }).then((r) => r.text());
  await until("the turn", async () => (await busy()).busy !== null);
  await data("POST", "/api/automations/enable", { id, enabled: true });
  const now = async (): Promise<Automation | undefined> => (await data<Automation[]>("GET", "/api/automations")).find((a) => a.id === id);
  await Bun.sleep(32_000); // the scheduler looks every 30 s
  said["due in a turn"] = [(await busy()).busy, (await now())?.lastResult ?? null];
  await data("POST", "/api/chat/cancel", { requestId: "long" });
  said["the turn before it"] = shown(events(await long));
  // Nobody is there for its question about the site.
  said["what it did"] = (await until("the automation", async () => (await now())?.lastResult)).replace(/\d+(\.\d+)?\s?m?s\b/g, "N s");
  await Bun.sleep(300); // the last record is on its way
  said["the audit of it"] = audit().map((e) => (e as unknown[]).slice(0, 2));
  await data("POST", "/api/automations/delete", { id });
  await until("the end of it", async () => (await busy()).busy === null);
}

/** A guest writes to the agent while nothing runs: it waits for the next turn. */
async function leaveNote(text: string): Promise<void> {
  const port = await freePort();
  await data("POST", "/api/collab/relay/serve", { port });
  const { fullLink } = await data<{ fullLink: string }>("POST", "/api/collab/start", { allowEdit: true });
  const phone = await join_("Phone", parseShareLink(fullLink).relay ? fullLink : `ws://127.0.0.1:${port}/${fullLink}`);
  check("a note is left", phone.guest.interject("master", text));
  await Bun.sleep(1_000); // nothing says when it is there
  await data("POST", "/api/collab/stop", {});
  await data("POST", "/api/collab/relay/serve", { enabled: false });
}

async function give(door: Door, owner: Owner): Promise<void> {
  await L.give(door, { chat: owner });
  // Only an answer of the engine has a date.
  await until(`the ${owner} engine to have the chat`, async () => (await L.ask("GET", "/api/chat/status")).headers.has("date") === (owner === "typescript"));
  await until("the engine", async () => (await L.ask("GET", "/api/health")).ok);
}

const composer = async (): Promise<string> => (await data<{ ui: string }>("GET", "/api/modes")).ui;

/** What the owner that comes cannot read from a turn: there was none, or the session is not there any more. */
async function quiet(door: Door): Promise<void> {
  const { sessionId } = await busy();
  for (const owner of ["typescript", "rust", "typescript", "rust"] satisfies Owner[]) {
    await give(door, owner);
    const now = [(await busy()).sessionId, await composer()];
    check(`${owner}: the session and the composer stay without a turn`, Bun.deepEquals(now, [sessionId, "ask"]), now);
  }
  for (const [from, to] of [["rust", "typescript"], ["typescript", "rust"]] satisfies [Owner, Owner][]) {
    for (const ui of ["ask", "plan"]) {
      await give(door, from);
      await data("POST", "/api/newSession", {});
      await data("POST", "/api/uimode", { uiMode: ui });
      await give(door, to);
      check(`${to}: a new chat without a message stays in ${ui} mode`, (await composer()) === ui, await composer());
      const turn = await run("/api/chat", { text: "hello" });
      check(`${to}: and its first message is answered in it`, turn.at(-1)?.type === "done" && turn.some((e) => e.type === "token") && (await composer()) === ui, turn);
    }
    await give(door, from);
    await data("POST", "/api/uimode", { uiMode: "ask" });
    await run("/api/chat", { text: "hello" });
    const steps = readFileSync(join(L.home, "steps.json"), "utf8");
    writeFileSync(join(L.home, "steps.json"), JSON.stringify({ ...JSON.parse(steps), load: "gone" }));
    await give(door, to);
    const turn = await run("/api/chat", { text: "hello" });
    writeFileSync(join(L.home, "steps.json"), steps);
    check(`${to}: a session that is gone is told`, turn.some((e) => /^(note|health)$/.test(e.type) && /could not be (loaded|opened)/.test(`${e.text ?? e.reason}`)) && turn.some((e) => e.type === "token"), turn);
    check(`${to}: and the mode is no wider`, (await composer()) === "ask", await composer());
  }
}

/** The session goes on with the other owner, in the mode of the composer, and the agent of the one before is gone. */
async function switchTo(door: Door, owner: Owner, waiting = ""): Promise<void> {
  const before = await busy();
  if (waiting) await leaveNote(waiting);
  const agent = traced().filter((l) => l.method === "session/prompt" && !l.side).at(-1)?.pid;
  // omp writes a session down at its first prompt. The fake one does not.
  if (before.sessionId) {
    const folder = join(L.root, "home", ".omp", "agent", "sessions", "real");
    mkdirSync(folder, { recursive: true });
    writeFileSync(join(folder, `2026_${before.sessionId}.jsonl`), `${JSON.stringify({ type: "session", id: before.sessionId, timestamp: new Date().toISOString(), cwd: L.ws })}\n`);
  }
  // The engine that comes has no list of models of its own.
  for (const known of new Bun.Glob("**/omp-catalog.json").scanSync({ cwd: L.root, dot: true })) rmSync(join(L.root, known));
  writeFileSync(trace, "");
  await give(door, owner);
  if (!before.sessionId) return;
  check(`${owner}: the session is the one of before`, (await busy()).sessionId === before.sessionId, [before, await busy()]);
  check(`${owner}: the composer is as before`, (await composer()) === "ask");
  if (agent) await until("the agent of before to be gone", async () => { try { process.kill(agent, 0); return false; } catch { return true; } });
  const turn = await run("/api/chat", { text: "hello" });
  check(`${owner}: the next message is answered`, turn.at(-1)?.type === "done" && turn.some((e) => e.type === "token") && !turn.some((e) => e.type === "error"), turn);
  const main = traced().filter((l) => !l.side && l.method?.startsWith("session/"));
  check(`${owner}: the agent opens that session and no other`, main.some((l) => /resume|load/.test(l.method!) && l.params?.sessionId === before.sessionId) && !main.some((l) => l.method === "session/new"), main.map((l) => l.method));
  if (waiting) check(`${owner}: the note that waited goes along`, main.filter((l) => l.method === "session/prompt").map((l) => l.params?.prompt?.[0]?.text ?? "").join("").split(waiting).length === 2, main);
  check(`${owner}: the next message goes there`, main.filter((l) => l.method === "session/prompt").every((l) => l.params?.sessionId === before.sessionId));
}

await L.run(async () => {
  const door = await L.start();
  const all: Partial<Record<Owner, Record<string, unknown>>> = {};
  for (const owner of ["typescript", "rust"] satisfies Owner[]) {
    await switchTo(door, owner);
    await data("POST", "/api/uimode", { uiMode: "agent" });
    const said: Record<string, unknown> = all[owner] = {};
    // `--switch`: only the change of the owner.
    for (const part of process.argv.includes("--switch") ? [] : [shared, goals, automations]) {
      await part(said);
      check(`${owner}: ${part.name}, to its end`, true);
    }
    await data("POST", "/api/uimode", { uiMode: "ask" });
    await run("/api/chat", { text: "hello" });
  }
  await switchTo(door, "typescript", "keep the old name");
  await switchTo(door, "rust", "and the old color");
  await quiet(door);
  const [theirs, ours] = [all.typescript!, all.rust!];
  if (process.argv.includes("--show")) console.log(JSON.stringify(theirs, null, 1));
  const wrong = Object.keys(theirs).filter((what) => !Bun.deepEquals(theirs[what], ours[what]));
  for (const what of wrong) console.log(`${what}\n  typescript ${JSON.stringify(theirs[what])}\n  rust       ${JSON.stringify(ours[what])}`);
  for (const what of Object.keys(theirs).filter((w) => !wrong.includes(w))) console.log(`  ok  ${what}`);
  check("both say the same", wrong.length === 0, wrong);
  await L.stop(door);
});
// Bun can wait for ever on a request that ended long ago.
process.exit(0);
