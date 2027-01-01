// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// A profile of the app as it was before its front door: the TypeScript engine alone, with the real omp, makes a session,
// an agreed command and an agreed site, and is ended in the middle of a turn, as an upgrade does. Then LUCID opens the
// profile, once with the chat in this program and once in the TypeScript engine. Both must find the same, the chat goes
// back to the TypeScript engine, and in the end the app of before opens it again.
//
//   unshare -rn sh -c 'ip link set lo up && timeout 400 bun native/crates/lucid-engine/tests/real_chat_profile.ts BINARY [RELEASED]'
//
// RELEASED is a checkout of a released version with its packages; without it the app of before is this checkout.

import { cpSync, existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { listProcesses, stopProcesses, strictDescendants } from "../../../../desktop/leftover_reaper.ts";
import { check, lucid, REPO, UI, until } from "./real_common.ts";
import { heard, model, no, option, order, say as talk, useModel, yes, type Answer, type Call, type Turn } from "./real_model.ts";

type Owner = "rust" | "typescript";
const RELEASED = process.argv[3] ?? REPO;
const L = await lucid("real omp");
useModel(L.home);
writeFileSync(join(L.home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));

const say = (text: string, answer: Answer = no): Promise<Turn> => talk(L.ask, text, answer);
const mark = (name: string): string => join(L.ws, `mark-${name}`);
const touch = (name: string): Call => ({ name: "bash", args: { command: `install -D /dev/null mark-${name}` } });
const site: Call = { name: "read", args: { path: "https://docs.example/x" } };
const made = (name: string): boolean => { const it = existsSync(mark(name)); rmSync(mark(name), { force: true }); return it; };
async function data<T>(method: string, path: string, body?: unknown): Promise<T> {
  const answer = await L.ask(method, path, body).then((r) => r.json()) as { ok: boolean; data: T };
  if (!answer.ok) throw new Error(`FAIL: ${method} ${path} ${JSON.stringify(answer)}`);
  return answer.data;
}
const session = async (): Promise<string | null> => (await data<{ sessionId: string | null }>("GET", "/api/session/busy")).sessionId;

/** The engine alone on the port, as the released app starts it. */
async function before(): Promise<Bun.Subprocess> {
  const env: Record<string, string> = { ...L.env, PORT: String(L.port), LUCID_MAIN_TOKEN: UI, LUCID_OMP_BIN: L.env.LUCID_OMP_BIN!.replace(REPO, RELEASED) };
  delete env.LUCID_ENGINE_HANDOFF;
  if (RELEASED !== REPO) { // its sandbox does not run inside another namespace
    const bin = join(L.root, "released-bin");
    mkdirSync(bin, { recursive: true });
    writeFileSync(join(bin, "bwrap"), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
    env.PATH = `${bin}:${env.PATH}`;
  }
  const log = Bun.file(join(L.root, "before.log"));
  const engine = Bun.spawn([process.execPath, join(RELEASED, "desktop", "dev.ts")], { cwd: L.root, env, stdin: "ignore", stdout: log, stderr: log });
  await until("the app of before", async () => (await L.ask("GET", "/api/health")).ok);
  return engine;
}

/** Ends it with everything under it, as the app does when it quits (`stopCurrentEngine` of desktop/main.ts): an agent
 *  that outlives its engine would write its end into the session later. */
async function end(engine: Bun.Subprocess): Promise<void> {
  const rows = await listProcesses();
  const root = rows.find((r) => r.pid === engine.pid);
  if (!root) throw new Error("the app of before is gone");
  const fate = await stopProcesses([root, ...strictDescendants(rows, root, process.platform)]);
  check("the app of before ends with its agent", [...fate.values()].every((f) => f === "stopped"), [...fate]);
}

/** What a person finds who goes on with `id`. */
async function found(id: string): Promise<Record<string, unknown>> {
  const state = await data<{ previous: { sessionId: string } | null }>("GET", "/api/recovery/state");
  const resumed = await data<{ ok: boolean }>("POST", "/api/recovery/resume", { sessionId: id });
  const modes = await data<{ ui: string }>("GET", "/api/modes");
  const turn = await say("go on");
  const config = await data<{ id: string; currentValue?: string }[]>("GET", "/api/config");
  const history = ["the first words", "before the upgrade", "go on"].map((words) => heard.some((m) => m.includes(words)));
  const agreed = await say(order([touch("agreed"), site]));
  const asked = await say(order([{ name: "bash", args: { command: "npm install left-pad" } }]));
  return {
    previous: state.previous?.sessionId === id, resumed: resumed.ok, mode: modes.ui, answered: turn.events.some((e) => e.type === "done"),
    "the same session": (await session()) === id, model: config.find((c) => c.id === "model")?.currentValue, history,
    "cards for what was agreed": agreed.cards.length, "the command ran": made("agreed"), "cards for another": asked.cards.length,
    "last model": await data("GET", "/api/model/last"),
  };
}

const copy = join(L.root, "copy");
const parts = [["home", L.home], ["data", L.data]] as const;
function back(): void {
  for (const [name, folder] of parts) {
    rmSync(folder, { recursive: true, force: true });
    cpSync(join(copy, name), folder, { recursive: true, verbatimSymlinks: true, filter: (from) => !from.endsWith(".sock") && !from.endsWith(".lock") });
  }
}

await L.run(async () => {
  let old = await before();
  await data("POST", "/api/uimode", { uiMode: "ask" });
  await say("the first words");
  const agreed = await say(order([touch("first"), site]), (card, n) => (n ? option(/allow-site/) : option(/allow-program/))(card, n));
  check("the command and the site are agreed", agreed.cards.length === 2 && made("first"), agreed);
  const id = await session();
  if (!id) throw new Error("no session");
  const running = say(`before the upgrade ${order([{ name: "bash", args: { command: `install -D /dev/null mark-begun; sleep 30` } }])}`, yes).catch(() => null);
  await until("the turn to run", async () => existsSync(mark("begun")));
  made("begun");
  await Bun.sleep(500); // the last model is written a moment later
  await end(old);
  await running;
  mkdirSync(copy);
  for (const [name, folder] of parts) cpSync(folder, join(copy, name), { recursive: true, verbatimSymlinks: true, filter: (from) => !from.endsWith(".sock") && !from.endsWith(".lock") });

  const all: Partial<Record<Owner, Record<string, unknown>>> = {};
  for (const owner of ["typescript", "rust"] satisfies Owner[]) {
    back();
    const door = await L.start({ chat: owner });
    all[owner] = await found(id);
    if (owner === "rust") {
      await data("POST", "/api/uimode", { uiMode: "ask" });
      await L.give(door, { chat: "typescript" });
      await until("the TypeScript engine to have the chat", async () => (await L.ask("GET", "/api/chat/status")).headers.has("date"));
      check("back in TypeScript: the session and the mode", (await session()) === id && (await data<{ ui: string }>("GET", "/api/modes")).ui === "ask");
      await say("and back again");
      check("back in TypeScript: it goes on with the conversation", ["the first words", "go on", "and back again"].every((w) => heard.some((m) => m.includes(w))), [all.typescript, all.rust, heard.slice(1).map((m) => m.slice(-160))]);
      const turn = await say(order([touch("back"), site]));
      check("back in TypeScript: what was agreed stands", turn.cards.length === 0 && made("back"), turn);
    }
    await L.stop(door);
  }
  // The TypeScript engine has no list of models after such a start until omp is started anew.
  check("the model is the one of before", all.rust!.model === "fake/fake-1", all.rust);
  all.typescript!.model ??= all.rust!.model;
  for (const what of Object.keys(all.typescript!)) check(`both find the same: ${what}`, Bun.deepEquals(all.typescript![what], all.rust![what]), [all.typescript![what], all.rust![what]]);
  check("the session goes on", all.rust!["the same session"] === true && all.rust!["cards for what was agreed"] === 0 && all.rust!["the command ran"] === true && all.rust!["cards for another"] === 1, all.rust);

  old = await before();
  const again = await found(id);
  check("the app of before finds it all again", again["the same session"] === true && again["cards for what was agreed"] === 0 && (again.history as boolean[]).every(Boolean), again);
  await end(old);
});
await model.stop(true);
process.exit(0);
