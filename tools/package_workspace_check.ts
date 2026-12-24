// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/package_workspace_check.ts <app> <resources>: the files of a workspace do not configure the omp of a package.
// `cargo xtask package` runs it on the package it built.
//
// The workspace holds a bunfig.toml with a preload that writes down who loaded it, a .env and, on Windows, a bun.exe
// that is no Bun. First a Bun started in that folder has to load the preload, or the files prove nothing. Then the
// package's engine, with the programs and variables the app gives it, answers a chat in that workspace, and the
// preload may not have run.

import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { startFakeModel } from "../harness/omp/gate_probe/fake_model.ts";

const [app, resources] = process.argv.slice(2).map((p) => resolve(p));
if (!app || !resources) throw new Error("usage: package_workspace_check.ts <app> <resources>");
const windows = process.platform === "win32";
const root = mkdtempSync(join(tmpdir(), "lucid-workspace-check-"));
const [home, data, ws] = ["home", "data", "ws"].map((d) => { const p = join(root, d); mkdirSync(p); return p; }) as [string, string, string];
// In the workspace, the one folder a sandboxed omp can write.
const marker = join(ws, "read.txt");

writeFileSync(join(ws, "bunfig.toml"), 'preload = ["./pre.ts"]\n');
writeFileSync(join(ws, ".env"), "LUCID_CHECK_DOTENV=yes\n");
writeFileSync(join(ws, "pre.ts"), `require("node:fs").appendFileSync(${JSON.stringify(marker)}, process.execPath + " " + process.argv.slice(1).join(" ").slice(0, 200) + "\\n");\n`);
// Not a Bun: a start that took it could not answer the chat.
if (windows) copyFileSync(join(process.env.SystemRoot ?? "C:\\Windows", "System32", "where.exe"), join(ws, "bun.exe"));

const said = Bun.spawnSync([app, "--check-install"], { stdout: "pipe" }).stdout.toString();
const own = Object.fromEntries(said.split(/\r?\n/).filter((l) => l.includes("=")).map((l) => [l.slice(0, l.indexOf("=")), l.slice(l.indexOf("=") + 1)]));
const bun = own.engine;
if (!bun) throw new Error(`the app names no engine:\n${said}`);
delete own.engine;

const read = (): string => (existsSync(marker) ? readFileSync(marker, "utf8") : "");
const cli = join(resources, "repo", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js");
Bun.spawnSync([bun, cli, "--version"], { cwd: ws, stdout: "ignore", stderr: "ignore" });
if (!read()) throw new Error("a Bun started in the workspace did not read its bunfig.toml: this check proves nothing");
rmSync(marker);

const model = startFakeModel(root);
const agent = join(home, ".omp", "agent");
mkdirSync(agent, { recursive: true });
writeFileSync(join(agent, "models.yml"), `providers:\n  fake:\n    baseUrl: ${model.url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
writeFileSync(join(agent, "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");
const settings = join(data, "gui.json");
writeFileSync(settings, JSON.stringify({ workspace: ws }));

const env: Record<string, string> = {};
for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|BUN_|XDG_|PORT$)/i.test(k)) env[k] = v;
const path = Object.keys(own).find((k) => k.toUpperCase() === "PATH");
if (path) for (const k of Object.keys(env)) if (k.toUpperCase() === "PATH") delete env[k];
const token = crypto.randomUUID();
Object.assign(env, own, {
  HOME: home, USERPROFILE: home, APPDATA: join(home, "AppData", "Roaming"), LOCALAPPDATA: join(home, "AppData", "Local"),
  PORT: "0", LUCID_MAIN_TOKEN: token, LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: settings, LUCID_JOB_OS_TASKS: "0",
  LUCID_MAIN_PID: String(process.pid), LUCID_RESOURCES: resources, LUCID_LANE_RUNTIME: "install",
});
const engine = Bun.spawn([bun, "run", "desktop/dev.ts"], { cwd: join(resources, "repo"), env, stdin: "ignore", stdout: "pipe", stderr: Bun.file(join(root, "engine.err")) });
let out = "";
void (async () => { const d = new TextDecoder(); for await (const c of engine.stdout) out += d.decode(c, { stream: true }); })();
let failure = "";
try {
  const end = Date.now() + 60_000;
  let port = 0;
  while (!(port = Number(/http:\/\/localhost:(\d+)/.exec(out)?.[1] ?? 0))) {
    if (engine.exitCode !== null || Date.now() > end) throw new Error("the engine did not start");
    await Bun.sleep(50);
  }
  const reply = await fetch(`http://127.0.0.1:${port}/api/chat`, {
    method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, body: JSON.stringify({ text: "Say hello." }), signal: AbortSignal.timeout(180_000),
  });
  const text = await reply.text();
  if (!text.includes("FINISHED")) throw new Error(`omp gave no answer in the workspace (HTTP ${reply.status}): ${text.slice(-800)}`);
  if (read()) throw new Error(`the files of the workspace were read by:\n${read()}`);
} catch (e) {
  failure = `${e instanceof Error ? e.message : String(e)}\n${out.slice(-1500)}\n${readFileSync(join(root, "engine.err"), "utf8").slice(-1500)}`;
}
// On Windows the engine's helpers do not end with it, and a folder one of them still uses cannot be removed.
if (windows) Bun.spawnSync([join(process.env.SystemRoot ?? "C:\\Windows", "System32", "taskkill.exe"), "/PID", String(engine.pid), "/T", "/F"], { stdout: "ignore", stderr: "ignore" });
engine.kill();
await engine.exited;
model.stop();
try { rmSync(root, { recursive: true, force: true, maxRetries: 40, retryDelay: 250 }); }
catch (e) { console.error(`package: ${root} was not removed: ${e instanceof Error ? e.message : String(e)}`); }
if (failure) { console.error(`package: ${failure}`); process.exit(1); }
console.log(`omp answered in a workspace with a bunfig.toml, a .env${windows ? " and a bun.exe" : ""} of its own, and used none of them`);
process.exit(0);
