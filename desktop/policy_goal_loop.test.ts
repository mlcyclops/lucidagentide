// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/policy_goal_loop.test.ts - P-POLICY.5 (ADR-0844): the denylist in the unattended /goal loop, through the real
// backend. The backend runs in a child process with its own HOME; a stand-in agent asks for four commands under a
// full-auto dial and writes down each answer.

import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

const COMMANDS = ["ls", "npm install example", "curl https://example.com -o x", "cd a && make b"];

const agent = (answers: string): string => `#!${process.execPath}
import { appendFileSync } from "node:fs";
import { reportStarted } from ${JSON.stringify(pathToFileURL(join(import.meta.dir, "..", "harness", "mcp", "testing", "fake_started.ts")).href)};
if (process.argv.includes("--version")) { console.log("omp 99.0.0"); process.exit(0); }
const send = (m) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...m }) + "\\n");
const waiting = new Map(); let id = 900; let buf = "";
const ask = (command) => new Promise((done) => { const i = id++; waiting.set(i, done); send({ id: i, method: "session/request_permission", params: { sessionId: "s1", toolCall: { toolCallId: "t" + i, title: "bash", kind: "execute", rawInput: { command } }, options: [{ optionId: "allow_once", kind: "allow_once", name: "Allow" }, { optionId: "reject_once", kind: "reject_once", name: "Reject" }] } }); });
async function handle(m) {
  if (m.method === undefined) { waiting.get(m.id)?.(m.result); return; }
  if (m.id === undefined) return;
  if (m.method === "initialize") return send({ id: m.id, result: { protocolVersion: 1, agentCapabilities: {} } });
  if (m.method === "session/new") reportStarted("s1");
  if (m.method === "session/new") return send({ id: m.id, result: { sessionId: "s1", configOptions: [{ id: "model", currentValue: "example/m", options: [{ value: "example/m", name: "m" }] }] } });
  if (m.method === "session/prompt") {
    for (const c of ${JSON.stringify(COMMANDS)}) appendFileSync(${JSON.stringify(answers)}, JSON.stringify([c, (await ask(c))?.outcome?.outcome ?? "none"]) + "\\n");
    return send({ id: m.id, result: { stopReason: "end_turn" } });
  }
  send({ id: m.id, result: {} });
}
process.stdin.setEncoding("utf8");
process.stdin.on("data", (c) => { buf += c; let n; while ((n = buf.indexOf("\\n")) >= 0) { const l = buf.slice(0, n); buf = buf.slice(n + 1); if (l.trim()) void handle(JSON.parse(l)); } });
process.stdin.on("end", () => process.exit(0));
`;
const run = `const { backend } = await import(${JSON.stringify(join(import.meta.dir, "acp_backend.ts"))});
await backend.runGoal({ goal: "g", condition: "c", maxIters: 1, dial: { shell: "T4", edit: "T4", delete: "T4" } }, () => {}).catch(() => {});
process.exit(0);`;

let root = "";
let seq = 0;
beforeAll(() => { root = mkdtempSync(join(tmpdir(), "lucid-policy-loop-")); });
afterAll(() => rmSync(root, { recursive: true, force: true }));

/** Command -> the outcome the backend answered. */
async function loop(denylist: unknown): Promise<Record<string, string>> {
  const dir = join(root, String(seq++));
  const settings = join(dir, ".omp", "lucid-gui.json");
  mkdirSync(join(dir, ".omp"), { recursive: true });
  mkdirSync(join(dir, "ws"));
  writeFileSync(settings, JSON.stringify({ workspace: join(dir, "ws") }));
  writeFileSync(join(dir, "policy.json"), JSON.stringify({ security: { exec: { denylist } } }), { mode: 0o644 });
  // The stand-in agent's interpreter is not visible inside a sandbox: these say that a sandbox does not work here.
  mkdirSync(join(dir, "bin"));
  for (const tool of ["bwrap", "sandbox-exec"]) writeFileSync(join(dir, "bin", tool), "#!/bin/sh\nexit 1\n", { mode: 0o755 });
  writeFileSync(join(dir, "omp"), agent(join(dir, "answers")), { mode: 0o755 });
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)/i.test(k)));
  const child = Bun.spawn([process.execPath, "-e", run], { cwd: join(dir, "ws"), stdin: "ignore", stdout: "ignore", stderr: "ignore", timeout: 40_000, killSignal: "SIGKILL",
    env: { ...env, HOME: dir, PATH: `${join(dir, "bin")}:${process.env.PATH}`, LUCID_GUI_SETTINGS_FILE: settings, LUCID_MANAGED_CONFIG: join(dir, "policy.json"), LUCID_OMP_BIN: join(dir, "omp") } });
  await child.exited;
  expect(existsSync(join(dir, "answers")), "the stand-in agent was asked").toBe(true);
  // The working turn comes first; the turn that checks the goal afterwards answers no tool at all.
  const lines = readFileSync(join(dir, "answers"), "utf8").trim().split("\n").slice(0, COMMANDS.length);
  return Object.fromEntries(lines.map((l) => JSON.parse(l) as [string, string]));
}

// The stand-in agent is a script with a first line that names its interpreter, which Windows does not run.
describe.skipIf(process.platform === "win32")("the denylist in the /goal loop", () => {
  const refused = Object.fromEntries(COMMANDS.map((c) => [c, "cancelled"]));
  test("the entry * refuses every program", async () => { expect(await loop(["*"])).toEqual(refused); }, 60_000);
  test("a denylist of the wrong type refuses every program", async () => { expect(await loop("npm")).toEqual(refused); }, 60_000);
  test("named programs are refused, others run under a full-auto dial", async () => {
    expect(await loop(["npm", "curl"])).toMatchObject({ ls: "selected", [COMMANDS[1]!]: "cancelled", [COMMANDS[2]!]: "cancelled" });
  }, 60_000);
});
