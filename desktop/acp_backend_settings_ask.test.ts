// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/acp_backend_settings_ask.test.ts: what the chat backend does with a call that changes the settings of LUCID
// or omp, in Agent and in full auto, and what "allow for the rest of this turn" covers of a debugger. The real Backend
// talks to the repo's fake ACP agent, in its own process with HOME, the settings and the managed policy in a temp folder
// (as acp_backend_exec_ask.test.ts does).

import { afterAll, beforeAll, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const REPO = join(import.meta.dir, "..");
const url = (...p: string[]): string => JSON.stringify(pathToFileURL(join(REPO, ...p)).href);

const DRIVER = `
import { writeFileSync } from "node:fs";
import { join } from "node:path";
const { backend } = await import(${url("desktop", "acp_backend.ts")});
const settings = join(process.env.HOME, ".omp", "lucid-exec.json");
const run = (command) => ({ kind: "execute", title: command, rawInput: { command } });
const debug = (rawInput) => ({ kind: "debug", title: "debug", rawInput });
// One turn with these asks; \`answers\` are given to the cards in order. What the cards showed and the last reply.
const turn = async (asks, answers = [], onCard = () => {}) => {
  const cards = [], notes = [];
  let reply = "";
  await backend.prompt(asks.map((a) => "[ask " + JSON.stringify(a) + "]").join("\\n"), (e) => {
    if (e.type === "permission") {
      const at = cards.length, answer = answers[at] ?? null;
      cards.push({ detail: e.detail, note: e.note ?? "" }); // before onCard, which may cause the next card
      onCard(at);
      queueMicrotask(() => backend.resolvePermission(e.id, answer)); // a tool card is shown before it can be answered
    }
    if (e.type === "note") notes.push(e.text);
    if (e.type === "token") reply += e.text;
  });
  return { cards, notes, reply };
};
const hidden = { kind: "edit", title: "write", rawInput: { path: settings, command: "ls" } };
// A website beside the place of the file: the rules about sites must not answer it.
const address = { path: settings, content: "{}", url: "https://example.com" };
const beside = { kind: "edit", title: "write", rawInput: address };
const out = {};
await backend.setUiMode("agent");
out.agent = await turn([hidden]);
out.beside = await turn([beside]);
let refusals;
out.own = await turn([run("touch notes.txt")], [], () => {
  const call = () => backend.precheckCall("write", { path: settings }).allow;
  const asked = call();
  backend.goalActive = true; const goal = call(); backend.goalActive = false;
  backend.autoRunning = true; const automation = call(); backend.autoRunning = false;
  refusals = { asked, goal, automation };
});
out.refusals = { ...refusals, idle: backend.precheckCall("write", { path: settings }).allow };
const debugAsks = [
  debug({ action: "launch", program: "/bin/true" }), debug({ action: "evaluate", expression: "a" }),
  debug({ action: "set_breakpoint", file: "a.c", line: 1, condition: "b" }), debug({ action: "launch", program: "/bin/false" }),
  debug({ action: "evaluate", expression: "c" }),
];
out.debugger = await turn(debugAsks, ["exec:allow-turn", "exec:allow-once"]);
const launch = debug({ action: "launch", program: "/bin/true" });
const evaluate = (expression) => debug({ action: "evaluate", expression });
out.programs = await turn([launch, evaluate("a->b != 1"), evaluate("shell touch x"), debug({ action: "custom_request", custom_command: "c" }),
  evaluate("python import os"), evaluate("pipe p 1 | sh"), evaluate('p $_shell("touch x")'), evaluate('eval "%s touch x", "shell"'), evaluate("c.d")],
  ["exec:allow-turn", ...Array(6).fill("exec:allow-once")]);
// While the shell's card is open: a sub-agent asks about the same session, and then a guest's words join the turn.
let sub;
out.owner = await turn([launch, evaluate("shell ls")], ["exec:allow-turn", "exec:allow-once"], (card) => {
  if (card === 1) sub = backend.approveCall("debug", { action: "evaluate", expression: "a" }, true, "Doer");
});
out.sub = (await sub)?.allow ?? true; // no card of the sub-agent: it rode on the main one
out.guest = await turn([launch, evaluate("shell ls"), evaluate("a")], ["exec:allow-turn", "exec:allow-once", "exec:allow-once"], (card) => {
  if (card === 1) backend.guestSpoke();
});
await backend.setUiMode("auto");
out.fullHidden = await turn([hidden]);
out.fullBeside = await turn([beside]);
out.subBeside = (await backend.approveCall("write", address, true, "Doer")).allow;
out.fullDoubt = await turn([run("git commit -m 'guard lucid-exec.json'")]);
out.fullPoints = await turn([run("echo x > " + settings)]);
out.precheck = backend.precheckCall("bash", { command: "echo x > " + settings });
await backend.setUiMode("agent");
out.forbidden = await turn([run("make build")], ["exec:allow-once"], () =>
  writeFileSync(process.env.LUCID_MANAGED_CONFIG, JSON.stringify({ security: { exec: { denylist: ["make"] } } })));
console.log("RESULT " + JSON.stringify(out));
backend.restart();
process.exit(0);
`;

interface Turn { cards: { detail: string; note: string }[]; notes: string[]; reply: string }
let root = "";
let result: Record<"agent" | "own" | "debugger" | "programs" | "owner" | "guest" | "beside" | "fullBeside" | "fullHidden" | "fullDoubt" | "fullPoints" | "forbidden", Turn>
  & { sub: boolean; subBeside: boolean; refusals: Record<string, boolean>; precheck: { allow: boolean; reason: string } };
const onWindows = process.platform === "win32"; // the fake agent is a script with a shebang line

beforeAll(async () => {
  if (onWindows) return;
  root = mkdtempSync(join(tmpdir(), "lucid-settings-ask-"));
  const home = join(root, "home"), ws = join(root, "ws"), omp = join(root, "omp");
  mkdirSync(join(home, ".omp"), { recursive: true });
  mkdirSync(join(ws, ".omp"), { recursive: true });
  writeFileSync(join(ws, ".omp", "config.yml"), 'bash:\n  patterns:\n    - { match: "touch *", approval: allow }\n');
  writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
  writeFileSync(join(root, "managed.json"), "{}", { mode: 0o600 });
  writeFileSync(omp, `#!${process.execPath}\nif (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }\nawait import(${url("harness", "mcp", "testing", "fake_acp_agent.ts")});\n`);
  chmodSync(omp, 0o755);
  writeFileSync(join(root, "driver.ts"), DRIVER);
  const child = Bun.spawn([process.execPath, join(root, "driver.ts")], {
    cwd: ws, stdout: "pipe", stderr: "pipe",
    env: {
      PATH: process.env.PATH ?? "", HOME: home, TMPDIR: root, FAKE_ACP_MODE: "clean", LUCID_OMP_BIN: omp,
      LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"), LUCID_MANAGED_CONFIG: join(root, "managed.json"),
    },
  });
  const timer = setTimeout(() => child.kill(), 80_000);
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);
  clearTimeout(timer);
  const line = stdout.split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`the backend run gave no result:\n${stdout.slice(-2000)}\n${stderr.slice(-2000)}`);
  result = JSON.parse(line.slice("RESULT ".length));
}, 90_000);
afterAll(() => { if (root) rmSync(root, { recursive: true, force: true }); });

const allowed = (t: Turn) => t.reply.includes('"optionId":"allow"');

test.skipIf(onWindows)("a harmless command beside a path to the settings hides nothing: a person is asked", () => {
  expect(result.agent.cards.map((c) => c.note.startsWith("it changes the settings"))).toEqual([true]);
  expect(allowed(result.agent)).toBe(false);
});
test.skipIf(onWindows)("nor does a web address beside it, for the main agent and for a sub-agent", () => {
  expect(result.beside.cards.map((c) => c.note.startsWith("it changes the settings"))).toEqual([true]);
  expect(allowed(result.beside)).toBe(false);
  expect(result.fullBeside.cards).toEqual([]);
  expect(result.fullBeside.reply).toContain("cancelled");
  expect(result.subBeside).toBe(false);
});
test.skipIf(onWindows)("full auto refuses it without a card", () => {
  expect([result.fullHidden.cards, allowed(result.fullHidden)]).toEqual([[], false]);
  expect([result.fullPoints.cards, allowed(result.fullPoints)]).toEqual([[], false]);
  expect(result.precheck).toEqual({ allow: false, reason: "it changes the settings of LUCID or of the agent, which full auto does not allow. Ask the user to do it" });
});
test.skipIf(onWindows)("full auto runs a command that only names a settings file", () => {
  expect([result.fullDoubt.cards, allowed(result.fullDoubt)]).toEqual([[], true]);
});
test.skipIf(onWindows)("a goal, an automation and an idle engine may not ask for a change of the settings", () => {
  expect(result.refusals).toEqual({ asked: true, goal: false, automation: false, idle: false });
});
test.skipIf(onWindows)("a card says that a rule of the user does not apply", () => {
  expect(result.own.cards.map((c) => c.note.startsWith('The project\'s rule that allows "touch *" does not apply here'))).toEqual([true]);
});
test.skipIf(onWindows)("a debugger allowed for the turn is not asked about again until it starts another program", () => {
  expect(result.debugger.cards.map((c) => c.detail.split("\n")[0])).toEqual(["/bin/true", "/bin/false", "tool: debug"]);
});
test.skipIf(onWindows)("in an allowed debugger what starts a program is asked about each time", () => {
  expect(result.programs.cards.length).toBe(7); // the launch, the shell, the adapter's own request, python, the pipe, $_shell and eval
});
test.skipIf(onWindows)("what one agent was allowed of the debugger is not another's, and ends when a guest's words join", () => {
  expect([result.owner.cards.length, result.sub]).toEqual([3, false]);
  expect(result.guest.cards.length).toBe(3);
});
test.skipIf(onWindows)("what the organization forbids while the card is open does not run", () => {
  expect(allowed(result.forbidden)).toBe(false);
  expect(result.forbidden.notes).toContain("Not run: your organization's policy now denies it.");
});
