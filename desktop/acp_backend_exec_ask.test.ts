// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/acp_backend_exec_ask.test.ts: P-POLICY.2 (ADR-0841). The chat backend rates a permission ask by the
// command it carries, never by the words of its title. The real Backend talks to the repo's fake ACP agent
// (harness/mcp/testing/fake_acp_agent.ts), which asks for exactly the tool call the prompt names.
//
// It runs in its own process: the approval settings path is read from HOME when the module loads, so an in-process
// run could read this machine's own settings. HOME, the settings and the managed policy all sit in a temp folder.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const REPO = join(import.meta.dir, "..");
const url = (...p: string[]): string => JSON.stringify(pathToFileURL(join(REPO, ...p)).href);
const run = (command: string, title = command) => ({ kind: "execute", title, rawInput: { command } });

// Standing allows in this run: "eval" and "npm". Anything else that is not read-only asks.
const ASKS = {
  "a command that always asks, with the word eval in its title": run("rm -rf build # eval"),
  "a command that is not allowed yet, titled eval": run("make build", "eval"),
  "an allowed program, with the word eval in its title": run("npm install x # eval"),
  "code with no command": { kind: "execute", title: "eval", rawInput: { code: "1 + 1" } },
};

// One turn with several asks. "Allow for the rest of this turn" is the answer to the first; the others are denied.
const TURN = ["./tool --version", "make build", "./tool --version", "./tool --help"];

// Prints one line: for each ask, the program and the outcome the gate recorded, and whether a person was asked.
const DRIVER = `
import { readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
const { backend } = await import(${url("desktop", "acp_backend.ts")});
const asks = JSON.parse(process.env.TEST_ASKS);
const out = {};
for (const [name, toolCall] of Object.entries(asks)) {
  let asked = false;
  await backend.prompt("go [ask " + JSON.stringify(toolCall) + "]", (e) => {
    if (e.type === "permission") { asked = true; backend.resolvePermission(e.id, null); }
  });
  const gate = backend.gateDiagnostics().filter((d) => d.kind === "exec").at(-1);
  out[name] = { program: gate?.tool, decision: gate?.decision, asked };
}
const turn = JSON.parse(process.env.TEST_TURN);
const shown = [];
await backend.prompt(turn.map((command) => "[ask " + JSON.stringify({ kind: "execute", title: command, rawInput: { command } }) + "]").join("\\n"), (e) => {
  if (e.type === "permission") { backend.resolvePermission(e.id, shown.length ? null : "exec:allow-turn"); shown.push(e.detail); }
});
out.turn = shown;
const ask = (command, cwd) => "[ask " + JSON.stringify({ kind: "execute", title: command, rawInput: { command, ...(cwd ? { cwd } : {}) } }) + "]";
const run = async (prompt, answer) => {
  const cards = [];
  let reply = "";
  await backend.prompt(prompt, (e) => {
    if (e.type === "permission") backend.resolvePermission(e.id, answer(cards.push(e.detail)));
    if (e.type === "token") reply += e.text;
  });
  return { cards, denied: reply.includes('"optionId":"deny"') };
};
out.folders = await run([ask("make a", "/one"), ask("make b", "/one"), ask("make c", "/two"), ask("make d")].join("\\n"), (n) => n === 1 ? "exec:allow-turn" : null);
out.neverOffered = await run("go " + ask("make x"), () => "exec:allow-everything");
const list = join(process.env.HOME, ".omp", "lucid-exec.json"), kept = readFileSync(list, "utf8");
writeFileSync(list, JSON.stringify({ allowPrograms: "npm" }));
out.textForAList = await run("go " + ask("npm install y"), () => null);
writeFileSync(list, kept);
// Last: from here on the policy lock cannot be had, so an answer that would be kept cannot be saved.
const omp = join(process.env.HOME, ".omp");
rmSync(join(omp, "locks"), { recursive: true, force: true });
writeFileSync(join(omp, "locks"), "");
const before = readFileSync(join(omp, "lucid-exec.json"), "utf8");
const said = [];
let reply = "";
await backend.prompt("go [ask " + JSON.stringify({ kind: "execute", title: "make", rawInput: { command: "make build" } }) + "]", (e) => {
  if (e.type === "permission") backend.resolvePermission(e.id, "exec:allow-program");
  if (e.type === "note") said.push(e.text);
  if (e.type === "token") reply += e.text;
});
out.unsaved = { said, denied: reply.includes('"optionId":"deny"'), kept: readFileSync(join(omp, "lucid-exec.json"), "utf8") === before };
console.log("RESULT " + JSON.stringify(out));
backend.restart();
process.exit(0);
`;

let root = "";
type Run = { cards: string[]; denied: boolean };
let result: Record<string, { program: string; decision: string; asked: boolean }> & { folders?: Run; neverOffered?: Run; textForAList?: Run; turn?: string[]; unsaved?: { said: string[]; denied: boolean; kept: boolean } } = {};
const onWindows = process.platform === "win32"; // the fake agent is a script with a shebang line

beforeAll(async () => {
  if (onWindows) return;
  root = mkdtempSync(join(tmpdir(), "lucid-exec-ask-"));
  const home = join(root, "home"), ws = join(root, "ws"), omp = join(root, "omp");
  mkdirSync(join(home, ".omp"), { recursive: true });
  mkdirSync(ws);
  writeFileSync(join(home, ".omp", "lucid-exec.json"), JSON.stringify({ allowPrograms: ["eval", "npm"] }));
  writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
  writeFileSync(join(root, "managed.json"), "{}", { mode: 0o600 });
  writeFileSync(omp, `#!${process.execPath}\nif (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }\nawait import(${url("harness", "mcp", "testing", "fake_acp_agent.ts")});\n`);
  chmodSync(omp, 0o755);
  writeFileSync(join(root, "driver.ts"), DRIVER);
  const child = Bun.spawn([process.execPath, join(root, "driver.ts")], {
    cwd: ws, stdout: "pipe", stderr: "pipe",
    env: {
      PATH: process.env.PATH ?? "", HOME: home, TMPDIR: root, FAKE_ACP_MODE: "clean", LUCID_OMP_BIN: omp, TEST_ASKS: JSON.stringify(ASKS), TEST_TURN: JSON.stringify(TURN),
      LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"), LUCID_MANAGED_CONFIG: join(root, "managed.json"),
    },
  });
  const timer = setTimeout(() => child.kill(), 50_000);
  const [stdout, stderr] = await Promise.all([new Response(child.stdout).text(), new Response(child.stderr).text()]);
  clearTimeout(timer);
  const line = stdout.split("\n").find((l) => l.startsWith("RESULT "));
  if (!line) throw new Error(`the backend run gave no result:\n${stdout.slice(-2000)}\n${stderr.slice(-2000)}`);
  result = JSON.parse(line.slice("RESULT ".length));
}, 60_000);
afterAll(() => { if (root) rmSync(root, { recursive: true, force: true }); });

const expected: Record<keyof typeof ASKS, { program: string; decision: string; asked: boolean }> = {
  "a command that always asks, with the word eval in its title": { program: "rm", decision: "prompt", asked: true },
  "a command that is not allowed yet, titled eval": { program: "make", decision: "prompt", asked: true },
  "an allowed program, with the word eval in its title": { program: "npm", decision: "allow", asked: false },
  "code with no command": { program: "eval", decision: "allow", asked: false },
};
for (const [name, want] of Object.entries(expected)) {
  test.skipIf(onWindows)(name, () => { expect(result[name]).toEqual(want); });
}
test.skipIf(onWindows)("allowing one command without a program key for the turn covers that command only", () => {
  expect(result.turn).toEqual(["./tool --version", "make build", "./tool --help"]);
});
test.skipIf(onWindows)("an answer for the turn holds in the folder it was given for", () => {
  expect(result.folders?.cards).toEqual(["make a", "make c", "make d"]);
});
test.skipIf(onWindows)("an answer nobody was offered is a no", () => { expect(result.neverOffered).toEqual({ cards: ["make x"], denied: true }); });
test.skipIf(onWindows)("a text where the list of allowed programs belongs allows none", () => { expect(result.textForAList).toEqual({ cards: ["npm install y"], denied: true }); });
test.skipIf(onWindows)("an answer that cannot be saved denies the request and says so", () => {
  expect(result.unsaved).toEqual({ said: ["Your answer could not be saved, so nothing was saved and the request was denied. Try again."], denied: true, kept: true });
});
