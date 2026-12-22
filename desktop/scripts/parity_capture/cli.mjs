// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Parity capture CLI (run with bun or node).
//   validate [--manifest F]
//   capture --side before|after --backend electron|native --out DIR [--only ID,ID] [--manifest F] [--port N]
//           [--cmd "<native app command>"] [--hook-url URL] [--no-engine] [--keep] [--stills | --video]
//   compare --out DIR --id ID [--video]
//   sheet   --out DIR --side before|after
//   inspect --id ENTRY [--manifest F] [--upto N] [--backend electron] [--port N]   (read-only; prints JSON, takes no still)
// Step kinds: navigate, click, hover, drag, type, scroll, wheel, upload, drop, paste, resize, key, key_down, key_up,
// wait_for, settle. Fixture paths (upload/drop/paste, and type {"fixture":"name"}) are relative to the manifest folder.
// Stills are the default (--stills says so explicitly): each entry's steps run, nothing is recorded, and the annotated
// still(s) are written. --video also records a clip per entry; it is off unless asked for.
// Output: <out>/parity/evidence/<ID>-<side>.png, <ID>-<side>-<name>.png, index-<side>.json, contact-sheet-<side>.png,
// <ID>-compare.png (and <ID>-<side>.mp4, <ID>-compare.mp4 with --video).
// Scratch (profiles, raw screenshots, engine logs) lives under <out>/.work/.
import { spawn, execFileSync } from "node:child_process";
import { closeSync, mkdirSync, openSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { tmpdir } from "node:os";
import { cpSync, mkdtempSync, readdirSync, rmSync, symlinkSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { childEnv } from "./env.mjs";
import { DEFAULT_MANIFEST, ID_RE, loadManifest, manifestDefaults } from "./manifest.mjs";
import { runEntry } from "./driver.mjs";
import { assertMemory, assertPortFree, killStarted, portHolder, signalStarted, track, untrack } from "./lifecycle.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..", "..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function parseArgs(argv) {
  const flags = {};
  const bool = new Set(["no-engine", "keep", "stills", "video"]);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (!a.startsWith("--")) { (flags._ ??= []).push(a); continue; }
    const k = a.slice(2);
    flags[k] = bool.has(k) ? true : argv[++i];
    if (flags[k] === undefined) throw new Error(`--${k} needs a value`);
  }
  return flags;
}

function need(f, k) {
  if (!f[k]) throw new Error(`--${k} is required`);
  return f[k];
}

function needSide(f) {
  const side = need(f, "side");
  if (side !== "before" && side !== "after") throw new Error("--side must be before or after");
  return side;
}

function evidenceDir(out) {
  return join(resolve(out), "parity", "evidence");
}

function commit() {
  try { return execFileSync("git", ["rev-parse", "HEAD"], { cwd: REPO, encoding: "utf8", env: childEnv() }).trim(); } catch { return "unknown"; }
}

/** A PATH dir of symlinks to every tool on the current PATH except bwrap. The engine contains the agent in bwrap when it
 *  finds it; inside, HOME is the QA home, so the repo the scripted agent imports is invisible and the agent dies. Without
 *  bwrap it runs as the disclosed passthrough (harness/runs/sandbox_exec.ts resolves the backend with Bun.which). */
function toolFarm(dir) {
  mkdirSync(dir, { recursive: true });
  const seen = new Set(["bwrap"]);
  for (const d of (process.env.PATH ?? "").split(":")) {
    let names = [];
    try { names = readdirSync(d); } catch { continue; }
    for (const n of names) {
      if (seen.has(n)) continue;
      seen.add(n);
      try { symlinkSync(join(d, n), join(dir, n)); } catch { /* exists */ }
    }
  }
}

/** The isolated QA engine (start_qa_fleet.mjs wipes <tmp>/lucid-qa-fleet-<port> on a normal start). Returns
 *  { url, close, detach, snapshot, restore }: snapshot() stores the engine's folder as it is now (remembered prefs, no
 *  chat), restore() puts that folder back and restarts the engine on it (`--keep`), so every entry starts from the same
 *  state. The wrapper is spawned as its own process group: it starts the engine proper (desktop/dev.ts) as a child, and
 *  a wrapper that dies without its SIGTERM handler would otherwise leave that engine on the port. close() ends the run's
 *  engine for good (no restart after it); detach() leaves it running and returns the wrapper's PID. */
async function startEngine(port, workDir) {
  mkdirSync(workDir, { recursive: true });
  const logFile = join(workDir, "engine.log");
  const bunBin = execFileSync("which", ["bun"], { encoding: "utf8", env: childEnv() }).trim();
  const farm = join(workDir, "path");
  toolFarm(farm);
  const env = childEnv({ PATH: `${farm}:${dirname(bunBin)}` }); // allow list only (env.mjs); the PATH also serves the scripted fake agent, which runs `env bun`
  const root = join(tmpdir(), `lucid-qa-fleet-${port}`);
  const snap = join(workDir, "engine-snapshot");
  const url = `http://127.0.0.1:${port}/`;
  let child = null;
  let exited = true;
  let closed = false;
  await assertPortFree(port, "QA engine");

  async function start(keep) {
    if (closed) throw new Error("the capture run is stopping; the QA engine is not restarted");
    const log = openSync(logFile, "a");
    exited = false;
    const c = track(spawn(bunBin, [join(REPO, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port), ...(keep ? ["--keep"] : [])], { cwd: REPO, env, stdio: ["ignore", log, log], detached: true }), { group: true });
    closeSync(log);
    child = c;
    c.on("exit", () => {
      if (child === c) exited = true;
      signalStarted(c, "SIGKILL"); // right away, while the group id cannot have been reused: a wrapper that died on its own leaves its engine in the group
      untrack(c);
    });
    for (let i = 0; i < 480; i++) {
      if (exited) throw new Error(`QA engine exited early; see ${logFile}`);
      try {
        const html = await (await fetch(url)).text();
        if (/<meta name="lucid-token"/.test(html)) return;
      } catch { /* not listening yet */ }
      await sleep(500);
    }
    await stop();
    throw new Error(`QA engine did not serve ${url} in time; see ${logFile}`);
  }
  async function stop() {
    const c = child;
    if (!c) return;
    if (!exited) {
      c.kill("SIGTERM"); // the wrapper stops its engine and waits for it
      for (let j = 0; j < 40 && !exited; j++) await sleep(250);
    }
    signalStarted(c, "SIGKILL"); // a wrapper that ignored SIGTERM, and its group
    untrack(c);
    for (let j = 0; j < 50 && (await portHolder(port)); j++) await sleep(100); // a killed engine frees the port a moment later
    if (child === c) child = null;
  }
  await start(false);
  return {
    url,
    async close() { closed = true; await stop(); },
    detach() { closed = true; const c = child; child = null; untrack(c); c?.unref(); return c?.pid ?? null; },
    async snapshot() { await stop(); rmSync(snap, { recursive: true, force: true }); cpSync(root, snap, { recursive: true, verbatimSymlinks: true }); await start(true); },
    async restore() { await stop(); rmSync(root, { recursive: true, force: true }); cpSync(snap, root, { recursive: true, verbatimSymlinks: true }); await start(true); },
  };
}

function cmdValidate(f) {
  const file = f.manifest ?? DEFAULT_MANIFEST;
  let m;
  try { m = loadManifest(file); } catch (e) { console.error(e.message); return 1; }
  console.log(`${file}: ok, ${m.entries.length} entries`);
  return 0;
}

async function cmdCapture(f) {
  const side = needSide(f);
  const backendName = need(f, "backend");
  if (!["electron", "native"].includes(backendName)) throw new Error("--backend must be electron or native");
  if (backendName === "native" && !f.cmd) throw new Error("--backend native needs --cmd");
  if (f.video && f.stills) throw new Error("--stills and --video exclude each other");
  const video = !!f.video;
  if (!video) assertMemory(8); // stills runs take no record slot, so several may run at once: this is their only brake
  const out = resolve(need(f, "out"));
  const manifestFile = resolve(f.manifest ?? DEFAULT_MANIFEST);
  const m = loadManifest(manifestFile);
  const fixtureDir = dirname(manifestFile); // fixture paths in the manifest are relative to its own folder
  const defaults = manifestDefaults(m);
  const only = f.only ? new Set(f.only.split(",").map((s) => s.trim()).filter(Boolean)) : null;
  const entries = m.entries.filter((e) => !only || only.has(e.id));
  if (only) for (const id of only) if (!entries.some((e) => e.id === id)) throw new Error(`--only: no entry ${id}`);
  if (!entries.length) throw new Error("no entries to capture");

  const work = join(out, ".work");
  const evid = evidenceDir(out);
  mkdirSync(evid, { recursive: true });
  const port = Number(f.port ?? 7841);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new Error(`--port must be an integer from 1024 to 65535 (got ${f.port})`);
  let engine = null;
  let backend = null;
  const index = {};
  const sha = commit();
  const failed = [];
  const results = []; // one machine-readable "RESULT <id> ok|fail|skip <detail>" line per entry, printed at the end
  // Everything the run started goes down with it: gracefully on a signal, and by SIGKILL of what is still tracked on any exit.
  let stopping = null;
  process.on("exit", killStarted);
  for (const [sig, code] of [["SIGINT", 130], ["SIGTERM", 143], ["SIGHUP", 129]]) {
    process.on(sig, () => {
      if (stopping) process.exit(code); // a second signal does not wait for a wedged browser; the exit handler kills what is left
      stopping = (async () => {
        console.error(`\n${sig}: stopping the engine and browser this run started`);
        await Promise.all([backend?.close().catch(() => {}), engine?.close().catch(() => {})]);
        process.exit(code);
      })();
    });
  }
  try {
    if (backendName === "electron" || !f["no-engine"]) engine = await startEngine(port, work);
    if (backendName === "electron") backend = (await import("./electron_backend.mjs")).createElectronBackend();
    else backend = (await import("./native_backend.mjs")).createNativeBackend({ cmd: f.cmd, hookUrl: f["hook-url"] });
    await backend.open({
      workDir: join(work, `${backendName}-${port}`), width: defaults.width, height: defaults.height, fps: defaults.fps, theme: defaults.theme,
      fixedTime: defaults.fixed_time, port, engineUrl: engine?.url, engine, cmd: f.cmd, side, repoRoot: REPO, log: (s) => console.error(s),
    });
    for (const e of entries) {
      if (stopping) break;
      const skip = e.skip?.[backendName];
      if (skip) { console.log(`skip ${e.id}: ${skip}`); results.push(`RESULT ${e.id} skip ${skip}`); continue; }
      process.stdout.write(`capture ${e.id} (${backendName}, ${side}) ... `);
      try {
        index[e.id] = { ...(await runEntry(backend, e, { outDir: evid, workDir: join(work, `${backendName}-${port}`, "raw"), side, defaults, video, fixtureDir })), commit: sha };
        console.log(video ? `${index[e.id].frames} frames, ${index[e.id].bytes} bytes` : `${index[e.id].stills.length} still(s)`);
        results.push(`RESULT ${e.id} ok`);
      } catch (err) {
        failed.push(e.id);
        console.log("FAILED");
        console.error(`  ${e.id}: ${err.stack ?? err}`);
        results.push(`RESULT ${e.id} fail ${String(err?.message ?? err).split("\n")[0]}`);
      }
    }
  } finally {
    if (stopping) await stopping; // never resolves: the signal handler exits
    await backend?.close().catch((e) => console.error(`close: ${e.message}`));
    if (f.keep && engine) {
      const pid = engine.detach();
      console.log(pid ? `--keep: QA engine left running at ${engine.url} (PID ${pid}); stop it with kill ${pid} before the next run on port ${port}` : "--keep: the QA engine had already exited, nothing is left running");
    }
    else await engine?.close();
  }
  if (Object.keys(index).length) {
    const post = await import("./post.mjs");
    await post.writeIndex(evid, { side, backend: backendName, mode: video ? "video" : "stills", commit: sha, frameStepped: !!backend?.frameStepped && Object.values(index).every((e) => e.frame_stepped), entries: index });
  }
  for (const line of results) console.log(line); // a caller can list failures without reading the logs
  if (failed.length) { console.error(`failed: ${failed.join(", ")}`); return 1; }
  return 0;
}

async function cmdCompare(f) {
  const evid = evidenceDir(need(f, "out"));
  const id = need(f, "id");
  if (!ID_RE.test(id)) throw new Error(`--id ${id} is not a manifest id (${ID_RE})`);
  const post = await import("./post.mjs");
  console.log(await post.compare(evid, id, { video: !!f.video }));
  return 0;
}

async function cmdSheet(f) {
  const side = needSide(f);
  const post = await import("./post.mjs");
  console.log(await post.contactSheet(evidenceDir(need(f, "out")), side));
  return 0;
}

async function cmdInspect(f) {
  const backendName = f.backend ?? "electron";
  if (backendName !== "electron") throw new Error("inspect is electron-only for now (the native app has no routes yet)");
  const manifestFile = resolve(f.manifest ?? DEFAULT_MANIFEST);
  const m = loadManifest(manifestFile);
  const fixtureDir = dirname(manifestFile);
  const defaults = manifestDefaults(m);
  const id = need(f, "id");
  const entry = m.entries.find((e) => e.id === id);
  if (!entry) throw new Error(`inspect: no entry ${id} in ${manifestFile}`);
  const upto = f.upto !== undefined ? Number(f.upto) : undefined;
  if (upto !== undefined && (!Number.isInteger(upto) || upto < 0)) throw new Error(`--upto must be a non-negative integer (got ${f.upto})`);
  const port = Number(f.port ?? 7841);
  if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new Error(`--port must be an integer from 1024 to 65535 (got ${f.port})`);
  const work = mkdtempSync(join(tmpdir(), "parity-inspect-"));
  const { reduceTree, nearestNames } = await import("./inspect.mjs");
  let engine = null, backend = null;
  process.on("exit", killStarted);
  for (const [sig, code] of [["SIGINT", 130], ["SIGTERM", 143]]) process.on(sig, () => { Promise.all([backend?.close().catch(() => {}), engine?.close().catch(() => {})]).finally(() => process.exit(code)); });
  try {
    engine = await startEngine(port, work);
    backend = (await import("./electron_backend.mjs")).createElectronBackend();
    await backend.open({ workDir: join(work, `${backendName}-${port}`), width: defaults.width, height: defaults.height, fps: defaults.fps, theme: defaults.theme, fixedTime: defaults.fixed_time, port, engineUrl: engine.url, engine, side: "before", repoRoot: REPO, log: (s) => console.error(s) });
    await backend.reset(entry);
    const setup = [...(defaults.setup ?? []), ...(entry.setup ?? [])];
    if (setup.length) await backend.runSetup(setup, { fixtureDir });
    const { failed, tree } = await backend.inspectEntry({ steps: entry.steps, upto, fixtureDir });
    const report = { id, backend: backendName, steps: entry.steps.length, ran_upto: failed ? failed.index : (upto ?? entry.steps.length), failed, nodes: reduceTree(tree) };
    if (failed?.step?.target) report.nearest = nearestNames(tree, failed.step.target);
    console.log(JSON.stringify(report, null, 2));
  } finally {
    await backend?.close().catch(() => {});
    await engine?.close().catch(() => {});
    rmSync(work, { recursive: true, force: true });
  }
  return 0;
}

const commands = { validate: cmdValidate, capture: cmdCapture, compare: cmdCompare, sheet: cmdSheet, inspect: cmdInspect };
const [cmd, ...rest] = process.argv.slice(2);
if (!commands[cmd]) {
  console.error("usage: cli.mjs validate|capture|compare|sheet|inspect [flags] (see the header of this file)");
  process.exit(2);
}
try {
  process.exit(await commands[cmd](parseArgs(rest)));
} catch (e) {
  console.error(`parity_capture ${cmd}: ${e.message}`);
  process.exit(1);
}
