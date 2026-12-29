// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Increment P-TUI.1 (ADR-0868), named P-CLI.1 since ADR-R012: lucid in a terminal attaches to the engine.
//
// Boots the REAL headless desktop/dev.ts engine with a scratch data root, then runs the REAL launcher
// (`bun harness/launcher/lucid_acp.ts tui -p ...`, gate + scanner preflight included; with LUCID_LAUNCHER_BIN set,
// that program in its place, for example the Rust `lucid` at <repo>/bin/lucid). omp is a scripted stand-in
// (LUCID_OMP_BIN) that loads the extensions the session names: it imports fleet_extension and lets it register its tools, then
// its one "turn" calls fleet_status. The extension calls the engine on the TUI's channel (engineFetch, MAC + proof),
// so the printed answer can only come from the engine. Then:
//   [1] the launcher attached (no spawn), gate first, sandbox_grant and the GUI-window tools absent, one notice line
//   [2] the turn's fleet_status answer came from the engine, signed on the channel
//   [3] the env the agent got holds no UI token and no agent token (every LUCID_* URL has an empty t)
//   [4] after the TUI exits its channel key is refused: the registration is gone
//   [5] the engine stops cleanly
//
// Run with: bun run desktop/scripts/demo_p_cli_1.ts
//           LUCID_LAUNCHER_BIN=<repo>/bin/lucid bun run desktop/scripts/demo_p_cli_1.ts

import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { ChannelProofError, engineFetch } from "../../harness/omp/engine_channel.ts";
import { discoveryDir, listDiscoveries } from "../engine_discovery.ts";

function assert(cond: unknown, msg: string): void {
  if (!cond) { console.error("  \u2717 " + msg); throw new Error(msg); }
  console.log("  \u2713 " + msg);
}

console.log("== #ADR-0868 P-CLI.1: lucid in a terminal attaches to the engine ==\n");
if (process.platform === "win32") { console.log("  (POSIX demo: the scripted omp is a #! script)"); process.exit(0); }

const repo = join(import.meta.dir, "..", "..");
// The launcher under test: the program LUCID_LAUNCHER_BIN names, else the TypeScript launcher on Bun.
const launcherBin = process.env.LUCID_LAUNCHER_BIN?.trim();
const launcher = launcherBin ? [launcherBin] : ["bun", join(repo, "harness", "launcher", "lucid_acp.ts")];
console.log(`  launcher: ${launcher.join(" ")}\n`);
const dataRoot = mkdtempSync(join(tmpdir(), "lucid-tui1-"));
const home = mkdtempSync(join(tmpdir(), "lucid-tui1-home-"));
const workspace = mkdtempSync(join(tmpdir(), "lucid-tui1-ws-"));
// In the workspace: under bwrap /tmp is the sandbox's own, so a report written beside the data root would not reach this script.
const out = join(workspace, "agent-report.json");

// The scripted omp: load every extension the session names (omp_start.ts sessionArgs: --trusted-extension paths, then --lucid-extensions names), run one turn that calls fleet_status.
const ompBin = join(dataRoot, "bin", "omp");
mkdirSync(join(dataRoot, "bin"), { recursive: true });
writeFileSync(ompBin, `#!/usr/bin/env bun
const argv = process.argv.slice(2);
if (argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }
const exts = []; for (let i = 0; i < argv.length; i++) { if (argv[i] === "--trusted-extension") exts.push(argv[i + 1]); else if (argv[i] === "--lucid-extensions") exts.push(...argv[i + 1].split(",").map((n) => n + ".ts")); }
const tools = new Map();
const api = { registerTool: (d) => tools.set(d.name, d), on: () => {}, registerCommand: () => {}, registerProvider: () => {}, registerMessageRenderer: () => {}, typebox: { Type: { Object: (p) => ({ type: "object", properties: p }), String: (o) => ({ type: "string", ...o }), Array: (i, o) => ({ type: "array", items: i, ...o }), Optional: (s) => s, Number: (o) => ({ type: "number", ...o }), Boolean: (o) => ({ type: "boolean", ...o }) } }, logger: { warn() {}, error() {}, info() {}, debug() {} } };
for (const e of exts) if (/fleet_extension\\.ts$/.test(e)) { const m = await import(${JSON.stringify(pathToFileURL(join(repo, "harness", "omp")).href)} + "/fleet_extension.ts"); m.default(api); }
const tool = tools.get("fleet_status");
const res = tool ? await tool.execute("call-1", {}) : { content: [{ type: "text", text: "fleet_status not registered" }], isError: true };
const text = res.content.map((c) => c.text).join("\\n");
console.log("[agent] fleet_status -> " + text.split("\\n")[0]);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => k.startsWith("LUCID_")));
await Bun.write(${JSON.stringify(out)}, JSON.stringify({ exts: exts.map((e) => e.split("/").pop()), text, isError: !!res.isError, env }));
`);
chmodSync(ompBin, 0o755);

const probe = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") });
const enginePort = probe.port!;
probe.stop(true);
const baseEnv: Record<string, string | undefined> = { ...process.env, LUCID_DATA_ROOT: dataRoot, HOME: home, USERPROFILE: home, LUCID_WORKSPACE: workspace };
delete baseEnv.LUCID_MAIN_TOKEN; // headless: no Electron main
const engine = Bun.spawn(["bun", join(repo, "desktop", "dev.ts")], { cwd: repo, env: { ...baseEnv, PORT: String(enginePort) }, stdout: "ignore", stderr: "ignore" });

const published = discoveryDir({ LUCID_DATA_ROOT: dataRoot }, home);
let code = 1;
try {
  const deadline = Date.now() + 45_000;
  while (listDiscoveries(published).length === 0 && Date.now() < deadline) await Bun.sleep(200);
  const disc = listDiscoveries(published)[0]?.discovery;
  assert(disc && disc.pid === engine.pid, `the headless engine is up on ${enginePort} and published its discovery file`);

  console.log("\n[1] the real launcher attaches");
  // A launcher that is not a Bun program has no Bun of its own to start the scripted omp on: it is told this one.
  const tui = Bun.spawn([...launcher, "tui", "-p", "what is my fleet doing?"], {
    cwd: workspace, env: { ...baseEnv, LUCID_OMP_BIN: ompBin, LUCID_WELCOME: "off", LUCID_BUN_BIN: process.env.LUCID_BUN_BIN ?? process.execPath }, stdout: "pipe", stderr: "pipe",
  });
  const [stdout, stderr, exit] = await Promise.all([new Response(tui.stdout).text(), new Response(tui.stderr).text(), tui.exited]);
  process.stdout.write(stdout.split("\n").map((l) => (l ? "    | " + l : l)).join("\n"));
  process.stderr.write(stderr.split("\n").filter((l) => l.startsWith("[lucid tui]") || l.startsWith("[lucid]")).map((l) => "    | " + l + "\n").join(""));
  assert(exit === 0, `lucid exited 0`);
  assert(existsSync(out), "the agent ran and wrote its report");
  const rep = JSON.parse(readFileSync(out, "utf8")) as { exts: string[]; text: string; isError: boolean; env: Record<string, string> };
  assert(rep.exts[0] === "security_extension.ts", `the gate is the first extension (${rep.exts[0]})`);
  assert(rep.exts.includes("fleet_extension.ts") && rep.exts.includes("knowledge_extension.ts"), "the engine-backed extensions are on the TUI's argv");
  assert(!rep.exts.includes("sandbox_grant_extension.ts"), "sandbox_grant is not (it changes the master's sandbox)");
  assert(!rep.exts.includes("browser_extension.ts") && !rep.exts.includes("secret_intake_extension.ts"), "browser and request_secret are off on a headless engine");
  assert(stderr.split("\n").filter((l) => /headless/i.test(l)).length === 1, "exactly one stderr line says so");

  console.log("\n[2] the turn's tool answer came from the engine");
  assert(!rep.isError && /lane/.test(rep.text), `fleet_status answered: "${rep.text.split("\n")[0]}"`);
  assert(/^cli-[0-9a-f]+$/.test(rep.env.LUCID_INTERJECT_TARGET ?? ""), `the agent speaks as ${rep.env.LUCID_INTERJECT_TARGET}`);

  console.log("\n[3] no engine token reached the agent");
  const vals = Object.values(rep.env);
  assert(!vals.some((v) => v.includes(disc!.token)), "no LUCID_* value holds the UI token");
  const urls = Object.entries(rep.env).filter(([, v]) => /^https?:\/\//.test(v)).map(([, v]) => new URL(v));
  assert(urls.length > 5 && urls.every((u) => !u.searchParams.get("t")), `every one of ${urls.length} engine URLs has an empty t`);
  assert(!rep.env.LUCID_STREAM_BEAT_URL, "no beat URL (the engine runs no session for the TUI)");

  console.log("\n[4] the registration is gone after exit");
  const key = rep.env.LUCID_LANE_CHANNEL!;
  let refused = false;
  try { const r = await engineFetch(rep.env.LUCID_FLEET_STATUS_URL!, {}, { LUCID_LANE_CHANNEL: key }); refused = r.status === 403; }
  catch (e) { refused = e instanceof ChannelProofError; }
  assert(refused, "a request signed with the TUI's key is refused (no proof, 403)");
  code = 0;
} finally {
  console.log("\n[5] the engine stops");
  engine.kill("SIGTERM");
  const stopped = await Promise.race([engine.exited.then(() => true), Bun.sleep(15_000).then(() => false)]);
  if (!stopped) engine.kill("SIGKILL");
  if (code === 0) assert(stopped && listDiscoveries(published).length === 0, "engine exited and removed its discovery file");
  for (const d of [dataRoot, workspace]) rmSync(d, { recursive: true, force: true });
}
if (code === 0) {
  console.log("\n[6] an engine lucid started stops itself once its last client is gone (a killed launcher too)");
  const root = mkdtempSync(join(tmpdir(), "lucid-tui1-own-"));
  const own = Bun.spawn(["bun", join(repo, "desktop", "dev.ts")], { cwd: repo, env: { ...baseEnv, LUCID_DATA_ROOT: root, PORT: String(enginePort), LUCID_TUI_SPAWNED: "1" }, stdout: "ignore", stderr: "ignore" });
  const clientA = Bun.spawn(["sleep", "300"]);
  const clientB = Bun.spawn(["sleep", "300"]);
  const ownFiles = discoveryDir({ LUCID_DATA_ROOT: root }, home);
  try {
    const deadline = Date.now() + 45_000;
    while (listDiscoveries(ownFiles).length === 0 && Date.now() < deadline) await Bun.sleep(200);
    const d = listDiscoveries(ownFiles)[0]!.discovery;
    const at = (pid: number) => fetch(`http://127.0.0.1:${d.port}/api/tui/attach`, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": d.token }, body: JSON.stringify({ pid }) }).then((r) => r.json() as Promise<{ clientId: string }>);
    const a = await at(clientA.pid);
    await at(clientB.pid);
    const del = await fetch(`http://127.0.0.1:${d.port}/api/tui/attach`, { method: "DELETE", headers: { "content-type": "application/json", "x-lucid-token": d.token }, body: JSON.stringify({ clientId: a.clientId }) }).then((r) => r.json() as Promise<{ remaining: number }>);
    assert(del.remaining === 1, "the first TUI detaches; the reply says one client remains");
    await Bun.sleep(1_000);
    assert(own.exitCode === null, "the engine keeps running for the other TUI");
    clientB.kill("SIGKILL"); // the other launcher is killed, it never detaches
    const exited = await Promise.race([own.exited.then(() => true), Bun.sleep(25_000).then(() => false)]);
    assert(exited, "the engine noticed the client process was gone and stopped itself");
  } finally {
    for (const p of [own, clientA, clientB]) try { p.kill("SIGKILL"); } catch { /* gone */ }
    rmSync(root, { recursive: true, force: true });
  }
  console.log("\nP-CLI.1 demo passed.");
}
rmSync(home, { recursive: true, force: true });
process.exit(code);
