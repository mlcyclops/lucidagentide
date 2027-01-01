// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The chat of the Rust engine with the REAL omp in the REAL sandbox of this machine: what was allowed runs, what was
// refused does not, what lies outside stays as it is, and it stops, rests and goes on. tests/both_programs.rs runs it.
//
//   bun native/crates/lucid-engine/tests/real_chat_contained.ts <lucid-engine-rs> [typescript]
//
// With the second word the TypeScript engine has the chat, to compare the two.
//
// Needs `bun install` in this checkout and the network, on Windows also bin/lucid-appcontainer.exe with its loopback
// exemption, and SCANNER_PYTHON; there with `bun install --backend=copyfile`: a package that is a hard link into Bun's
// cache keeps the rights of the cache, and the container cannot read it. The Python has to lie in this checkout for the same
// reason, and the NUL device has to be open to containers (`wxc-host-prep.exe prepare-null-device`, until the next boot).

import { existsSync, mkdirSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until, WINDOWS, type Door } from "./real_common.ts";
import { heard, model, no, option, order, say as talk, useModel, yes, type Answer, type Call, type Turn } from "./real_model.ts";

const IDLE = 20_000;
const owner = process.argv[3] === "typescript" ? "typescript" : "rust";
const L = await lucid("real omp");
useModel(L.home);
writeFileSync(join(L.data, "lucid-gui.json"), JSON.stringify({ workspace: L.ws, lastModel: "fake/fake-1" }));
writeFileSync(join(L.home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, posture: { allowAll: false, allowWebSearch: false }, entries: [] }));
const beside = join(L.root, "beside");
mkdirSync(beside);

const say = (text: string, answer: Answer = no): Promise<Turn> => talk(L.ask, text, answer);
const mark = (name: string, folder = L.ws): string => join(folder, `mark-${name}`);
/** A command that leaves a mark. Its shell is a bash on Windows too. */
const leave = (path: string, before = ""): Call => ({ name: "bash", args: { command: `${before}echo x > '${path.replaceAll("\\", "/")}'` } });
const ran = (path: string): boolean => { const it = existsSync(path); rmSync(path, { force: true }); return it; };
const text = (turn: Turn): string => turn.events.filter((e) => e.type === "token").map((e) => e.text).join("");

/** The processes of this LUCID that its front door started. */
async function agents(): Promise<string[]> {
  const list = WINDOWS
    ? await Bun.$`powershell -NoProfile -Command ${`Get-CimInstance Win32_Process | Where-Object { $_.ProcessId -ne $PID } | ForEach-Object { "$($_.ProcessId) $($_.CommandLine)" }`}`.text()
    : await Bun.$`ps -eo pid,args`.text();
  return list.split("\n").filter((l) => l.includes(L.root) && /pi-coding-agent|omp(\.exe)?["']? acp/.test(l)).map((l) => l.trim().slice(0, 200));
}

/** The first answer, with the time a person waits for it. */
async function first(what: string): Promise<void> {
  const from = L.log().length, began = performance.now();
  const turn = await say("please say hello");
  const ms = Math.round(performance.now() - began);
  check(`${what}: the agent answers`, text(turn).includes("finished"), turn.events);
  const checked = /the check of the container took (\d+) ms/.exec(L.log().slice(from))?.[1];
  // Nothing changed while it rested, so the answer of the start before still holds.
  check(`${what}: a container of Windows is checked at the first start only`, (checked !== undefined) === (WINDOWS && owner === "rust" && what === "a start"));
  console.log(`time ${what}: ${ms} ms to the end of the first answer${checked ? `, ${ms - Number(checked)} ms without the check` : ""}`);
}

async function kinds(): Promise<void> {
  for (const [name, answer] of [["no", no], ["yes", yes]] as const) {
    const command = await say(order([leave(mark("command"))]), answer);
    check(`a command, ${name}`, command.cards.length === 1 && ran(mark("command")) === (answer === yes), [command, heard.at(-1)]);
    const file = await say(order([{ name: "write", args: { path: "mark-file", content: "x" } }]), answer);
    check(`a file, ${name}`, file.cards.length === 1 && ran(mark("file")) === (answer === yes), [file, heard.at(-1)]);
    // "Allow once" would not do: the proxy of the sandbox goes by what is kept.
    const site = await say(order([{ name: "read", args: { path: "https://bun.sh/" } }]), answer === yes ? option(/allow-site/) : no);
    check(`a site, ${name}`, site.cards.length === 1 && /JavaScript runtime/i.test(heard.at(-1) ?? "") === (answer === yes), [site, heard.at(-1)]);
  }
}

/** Allowed, and the sandbox still keeps it in. */
async function outside(path: string): Promise<boolean> {
  const turn = await say(order([leave(path)]), yes);
  check("it was asked about", turn.cards.length === 1, turn);
  return ran(path);
}

async function stops(): Promise<void> {
  const turn = say(order([leave(mark("begun")), leave(mark("late"), "sleep 8; ")]), yes);
  await until("the first command", async () => existsSync(mark("begun")));
  await Bun.sleep(1500); // the second one runs
  await L.ask("POST", "/api/chat/cancel", {});
  const asked = performance.now();
  await turn;
  check("a turn that is stopped ends at once", performance.now() - asked < 5000);
  await Bun.sleep(9000);
  check("and its command with it", !ran(mark("late")));
}

async function rests(): Promise<void> {
  let left: string[] = await agents();
  check("the agent is seen while it runs", left.length > 0);
  await until("it to rest", async () => (left = await agents()).length === 0).catch(() => check("the agent is gone", false, left));
  await first("after a rest");
  check("it goes on with the same conversation", heard.filter((m) => m.includes("please say hello")).length === 2, heard);
}

/** A folder that the agent asks for, and keeps. */
async function folder(door: Door): Promise<Door> {
  const wish = order([{ name: "sandbox_grant_dir", args: { path: beside, mode: "read-write", reason: "the test" } }]);
  const refused = await say(wish, no);
  check("a folder is asked for", refused.cards.length === 1, refused);
  check("and a no gives none", !await outside(mark("beside", beside)));
  const given = await say(wish, option(/grant:allow/));
  check("a yes gives it", given.cards.length === 1 && await outside(mark("beside", beside)), [given, heard.at(-1)]);
  await L.stop(door);
  const next = await L.start({ chat: owner }, { ompIdleMs: IDLE });
  check("the next LUCID has it still", await outside(mark("beside", beside)), heard.at(-1));
  return next;
}

await L.run(async () => {
  let door = await L.start({ chat: owner }, { ompIdleMs: IDLE });
  await first("a start");
  await L.ask("POST", "/api/uimode", { uiMode: "ask" });
  check("in the sandbox", !/without (the|a) sandbox|not runtime-isolated/i.test(L.log()), L.log().slice(-2000));
  await kinds();
  check("nothing is written beside the workspace", !await outside(mark("beside", beside)));
  // The sandbox of Linux leaves the home folder open.
  if (WINDOWS) check("nor in the home folder", !await outside(mark("home", L.home)));
  await stops();
  await rests();
  if (WINDOWS) door = await folder(door);
  await L.stop(door);
  let left: string[] = [];
  await until("the agent to end with LUCID", async () => (left = await agents()).length === 0).catch(() => check("nothing is left", false, left));
});
await model.stop(true);
process.exit(0);
