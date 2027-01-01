// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Two LUCIDs of one user on one workspace, before the REAL engine (desktop/dev.ts): one whose chat is this program's and
// one whose chat is the TypeScript engine's, and then two of this program. Each has a data folder of its own; the home
// folder with the sessions, the allowances and the logs is one. Nothing of one may get lost in the other or end up
// there. Run by hand like real_chat.ts (about a minute):
//
//   unshare -rn sh -c 'ip link set lo up && timeout 400 bun native/crates/lucid-engine/tests/real_chat_two.ts BINARY'

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { asPackage, check, lucid, until, type Door } from "./real_common.ts";

type Owner = "rust" | "typescript";
interface Event { type: string; text?: string; [k: string]: unknown }

const programs = Array.from({ length: 12 }, (_, i) => `tool${i}`);
const L = await lucid((root) => {
  const steps = join(root, "home", "steps.json");
  const asks = (toolCallId: string, name: string, kind: string, rawInput: object): object[] => [
    { update: { sessionUpdate: "tool_call", toolCallId, name, title: name, kind, status: "pending", rawInput } },
    { permission: { toolCallId, name, title: name, kind, rawInput } },
  ];
  writeFileSync(steps, JSON.stringify({
    chat: true,
    agent: { new: "own_id" },
    models: { offered: ["p/one", "p/two", "p/claude-haiku-5"] },
    modes: { offered: ["default", "plan"] },
    prompts: {
      hello: [{ chunk: "good " }, { chunk: "day" }],
      long: [{ chunk: "it begins" }, { hang: true }],
      ...Object.fromEntries(programs.map((p) => [`run ${p}`, [...asks(p, "bash", "execute", { command: `${p} x` }), { chunk: "asked" }]])),
      ...Object.fromEntries(programs.map((p) => [`open ${p}`, [...asks(p, "fetch", "fetch", { url: `https://${p}.example/x` }), { chunk: "asked" }]])),
      "(it records what's done across iterations).": [{ chunk: "a round" }, { hang: true }],
    },
  }));
  return `Object.assign(process.env, ${JSON.stringify({ FAKE_ACP_MODE: "steps", FAKE_ACP_STEPS: steps, FAKE_ACP_TRACE: join(root, "home", "trace") })});`;
});
asPackage(L.root);
type One = Pick<typeof L, "ask" | "start" | "stop" | "crash" | "port">;
const other: One = await L.beside();

const events = (text: string): Event[] => text.split("\n").filter(Boolean).map((line) => JSON.parse(line));
async function data<T>(at: One, method: string, path: string, body?: unknown): Promise<T> {
  const answer = await at.ask(method, path, body).then((r) => r.json()) as { ok: boolean; data: T };
  if (!answer.ok) throw new Error(`FAIL: ${method} ${path} ${JSON.stringify(answer)}`);
  return answer.data;
}
const session = async (at: One): Promise<string | null> => (await data<{ sessionId: string | null }>(at, "GET", "/api/session/busy")).sessionId;
const busy = async (at: One): Promise<string | null> => (await data<{ busy: string | null }>(at, "GET", "/api/session/busy")).busy;

/** One message to its end; `answer` is given to each of its cards. */
async function turn(at: One, text: string, answer = "nope"): Promise<{ cards: number; all: Event[] }> {
  const r = await at.ask("POST", "/api/chat", { text });
  if (!r.body) throw new Error("no body");
  let all = "", cards = 0;
  for await (const piece of r.body) {
    all += new TextDecoder().decode(piece);
    for (const card of events(all.slice(0, all.lastIndexOf("\n") + 1)).filter((e) => e.type === "permission").slice(cards)) {
      cards++;
      await data(at, "POST", "/api/chat/permission", { id: card.id, optionId: answer });
    }
  }
  return { cards, all: events(all) };
}
const said = (all: Event[]): string => all.filter((e) => e.type === "token").map((e) => e.text).join("");
/** A turn or a goal that does not end by itself: its stream so far. */
async function open(at: One, path: string, body: object, sign: string): Promise<{ text: () => string; over: Promise<void> }> {
  const r = await at.ask("POST", path, body);
  let text = "", ended = false;
  const over = (async () => { try { if (r.body) for await (const piece of r.body) text += new TextDecoder().decode(piece); } catch { /* its engine crashed */ } ended = true; })();
  await until(sign, async () => { if (ended && !text.includes(sign)) throw new Error(`FAIL: ${text}`); return text.includes(sign); });
  return { text: () => text, over };
}
const omp = join(L.home, ".omp");
const kept = (name: string): string => (existsSync(join(omp, name)) ? readFileSync(join(omp, name), "utf8") : "");
const last = (at: One): { sessionId: string } => JSON.parse(kept(`lucid-last-session-${at.port}.json`));

async function pair(a: [One, Owner], b: [One, Owner], clean: () => void): Promise<void> {
  const name = `${a[1]} and ${b[1]}`;
  const [A, B] = [a[0], b[0]];
  let doorA: Door = await A.start({ chat: a[1] }), doorB: Door = await B.start({ chat: b[1] });
  clean();

  const both = await Promise.all([turn(A, "hello"), turn(B, "hello")]);
  check(`${name}: both answer at once`, both.every((t) => said(t.all) === "good day"), both);
  const [sa, sb] = [await session(A), await session(B)];
  check(`${name}: each has a session of its own`, sa && sb && sa !== sb, [sa, sb]);
  check(`${name}: and its own file of the last one`, last(A).sessionId === sa && last(B).sessionId === sb, [last(A), last(B), sa, sb]);

  // The live list goes by the clock (LIVE_HEARTBEAT_MS). The other's session is not deleted or moved.
  for (const [at, theirs] of [[A, sb], [B, sa]] as const) {
    let answer: { ok?: boolean; error?: string } = {};
    for (let i = 0; i < 80 && !/another LUCID window/.test(answer.error ?? ""); i++) {
      if (i) await Bun.sleep(500);
      answer = await data(at, "POST", "/api/session/archive", { id: theirs });
    }
    check(`${name}: it does not move the other's session away`, /another LUCID window/.test(answer.error ?? ""), answer);
  }

  // What is allowed for good, in both at the same time.
  for (const [i, p] of programs.entries()) {
    const q = programs[(i + 1) % programs.length];
    if (i % 2) await Promise.all([turn(A, `run ${p}`, "exec:allow-program"), turn(B, `open ${q}`, "egress:allow-site")]);
    else await Promise.all([turn(A, `open ${q}`, "egress:allow-site"), turn(B, `run ${p}`, "exec:allow-program")]);
  }
  for (const at of [A, B]) {
    const asked: string[] = [];
    for (const p of programs) {
      for (const text of [`run ${p}`, `open ${p}`]) if ((await turn(at, text)).cards) asked.push(text);
    }
    check(`${name}: what one was allowed, both may, and nothing is lost`, asked.filter((t) => t.startsWith("run")).length === 0, asked);
    check(`${name}: the sites as well`, asked.length === 0, asked);
  }

  // A goal in one, the chat in the other.
  for (const [goal, chat] of [[A, B], [B, A]] as const) {
    const g = await open(goal, "/api/goal", { goal: "make the file", maxIters: 2, command: "false" }, "a round");
    check(`${name}: the goal of one does not hold up the other`, (await busy(chat)) === null && said((await turn(chat, "hello")).all) === "good day");
    await data(chat, "POST", "/api/chat/cancel", {});
    await Bun.sleep(300);
    check(`${name}: and Stop in the other does not end it`, (await busy(goal)) !== null, g.text());
    await data(goal, "POST", "/api/chat/cancel", {});
    await g.over;
    await until("the goal to end", async () => (await busy(goal)) === null);
  }

  // One crashes in the middle of a turn.
  for (const [crashes, stays, owner] of [[A, B, a[1]], [B, A, b[1]]] as const) {
    const lost = await open(crashes, "/api/chat", { text: "long" }, "it begins");
    const going = await open(stays, "/api/chat", { text: "long" }, "it begins");
    const [mine, theirs] = [await session(crashes), await session(stays)];
    await crashes.crash(crashes === A ? doorA : doorB);
    await lost.over;
    check(`${name}: the turn of the other goes on`, (await busy(stays)) !== null && (await session(stays)) === theirs, going.text());
    const door = await crashes.start({ chat: owner });
    if (crashes === A) doorA = door; else doorB = door;
    const status = await (await crashes.ask("GET", "/api/chat/status")).text();
    // TypeScript tells of the session before only, not of the turn.
    check(`${name}: it starts again and knows its own session`, last(crashes).sessionId === mine && (owner === "typescript" || status.includes(String(mine))) && !status.includes(String(theirs)), { status, mine, theirs });
    await Bun.sleep(1500); // what it puts away after a crash is not the other's
    check(`${name}: and leaves the other's turn and agent alone`, (await busy(stays)) !== null && !/"type":"(health|error|done)"/.test(going.text()), going.text());
    await data(stays, "POST", "/api/chat/cancel", {});
    await going.over;
    check(`${name}: the other goes on in its session`, said((await turn(stays, "hello")).all) === "good day" && (await session(stays)) === theirs, [theirs, await session(stays)]);
    check(`${name}: the one that crashed answers again`, said((await turn(crashes, "hello")).all) === "good day");
    check(`${name}: and is in no session of the other`, (await session(crashes)) !== theirs, [mine, theirs, await session(crashes)]);
  }
  const lines = kept("lucid-turns.jsonl").split("\n").filter(Boolean);
  check(`${name}: every line of the common logs is whole`, lines.every((l) => { try { JSON.parse(l); return true; } catch { return false; } }), lines.length);
  await Promise.all([A.stop(doorA), B.stop(doorB)]);
}

await L.run(async () => {
  const clean = (): void => {
    for (const name of ["lucid-exec.json", "lucid-egress.json"]) writeFileSync(join(omp, name), "{}");
    writeFileSync(join(omp, "lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));
  };
  const pairs: [Owner, Owner][] = [["rust", "typescript"], ["rust", "rust"]];
  if (process.argv.includes("--typescript")) pairs.unshift(["typescript", "typescript"]);
  for (const [one, two] of pairs) await pair([L, one], [other, two], clean);
});
// Bun can wait for ever on a request that ended long ago.
process.exit(0);
