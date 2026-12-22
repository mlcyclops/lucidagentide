// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Parity capture CLI (run with bun or node).
//   validate [--manifest F]
//   capture --side before|after --backend electron|native --out DIR [--only ID,ID] [--manifest F] [--port N]
//           [--cmd "<native app command>"] [--hook-url URL] [--no-engine]
//   compare --out DIR --id ID
//   sheet   --out DIR --side before|after
// Output: <out>/parity/evidence/<ID>-<side>.mp4|png, index-<side>.json, contact-sheet-<side>.png, <ID>-compare.png.
// Scratch (profiles, raw frames, engine logs) lives under <out>/.work/.
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdirSync, openSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { DEFAULT_MANIFEST, loadManifest, manifestDefaults } from "./manifest.mjs";
import { runEntry } from "./driver.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, "..", "..", "..");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function parseArgs(argv) {
  const flags = {};
  const bool = new Set(["no-engine"]);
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

function evidenceDir(out) {
  return join(resolve(out), "parity", "evidence");
}

function commit() {
  try { return execFileSync("git", ["rev-parse", "HEAD"], { cwd: REPO, encoding: "utf8" }).trim(); } catch { return "unknown"; }
}

/** Boots the isolated QA engine (wipes /tmp/lucid-qa-fleet-<port>). Returns { url, stop }. */
async function startEngine(port, workDir) {
  mkdirSync(workDir, { recursive: true });
  const log = openSync(join(workDir, "engine.log"), "w");
  const bunBin = execFileSync("which", ["bun"], { encoding: "utf8" }).trim();
  const env = { ...process.env, PATH: `${dirname(bunBin)}:${process.env.PATH}` }; // the scripted fake agent runs `env bun`
  const child = spawn(bunBin, [join(REPO, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port)], { cwd: REPO, env, stdio: ["ignore", log, log] });
  let exited = false;
  child.on("exit", () => { exited = true; });
  const url = `http://127.0.0.1:${port}/`;
  for (let i = 0; i < 480; i++) {
    if (exited) throw new Error(`QA engine exited early; see ${join(workDir, "engine.log")}`);
    try {
      const html = await (await fetch(url)).text();
      if (/<meta name="lucid-token"/.test(html)) {
        return { url, stop: async () => { if (!exited) { child.kill("SIGTERM"); for (let j = 0; j < 40 && !exited; j++) await sleep(250); if (!exited) child.kill("SIGKILL"); } } };
      }
    } catch { /* not listening yet */ }
    await sleep(500);
  }
  child.kill("SIGKILL");
  throw new Error(`QA engine did not serve ${url} in time; see ${join(workDir, "engine.log")}`);
}

function cmdValidate(f) {
  const file = f.manifest ?? DEFAULT_MANIFEST;
  let m;
  try { m = loadManifest(file); } catch (e) { console.error(e.message); return 1; }
  console.log(`${file}: ok, ${m.entries.length} entries`);
  return 0;
}

async function cmdCapture(f) {
  const side = need(f, "side");
  const backendName = need(f, "backend");
  if (!["before", "after"].includes(side)) throw new Error("--side must be before or after");
  if (!["electron", "native"].includes(backendName)) throw new Error("--backend must be electron or native");
  if (backendName === "native" && !f.cmd) throw new Error("--backend native needs --cmd");
  const out = resolve(need(f, "out"));
  const m = loadManifest(f.manifest ?? DEFAULT_MANIFEST);
  const defaults = manifestDefaults(m);
  const only = f.only ? new Set(f.only.split(",").map((s) => s.trim()).filter(Boolean)) : null;
  const entries = m.entries.filter((e) => !only || only.has(e.id));
  if (only) for (const id of only) if (!entries.some((e) => e.id === id)) throw new Error(`--only: no entry ${id}`);
  if (!entries.length) throw new Error("no entries to capture");

  const work = join(out, ".work");
  const evid = evidenceDir(out);
  mkdirSync(evid, { recursive: true });
  const port = Number(f.port ?? 7841);
  let engine = null;
  let backend = null;
  const index = {};
  const failed = [];
  try {
    if (backendName === "electron" || !f["no-engine"]) engine = await startEngine(port, work);
    if (backendName === "electron") backend = (await import("./electron_backend.mjs")).createElectronBackend();
    else backend = (await import("./native_backend.mjs")).createNativeBackend({ cmd: f.cmd, hookUrl: f["hook-url"] });
    await backend.open({
      workDir: join(work, backendName), width: defaults.width, height: defaults.height, fps: defaults.fps, theme: defaults.theme,
      fixedTime: defaults.fixed_time, port, engineUrl: engine?.url, cmd: f.cmd, side, repoRoot: REPO, log: (s) => console.error(s),
    });
    for (const e of entries) {
      const skip = backendName === "native" ? e.skip?.native : e.skip?.[backendName];
      if (skip) { console.log(`skip ${e.id}: ${skip}`); continue; }
      process.stdout.write(`capture ${e.id} (${backendName}, ${side}) ... `);
      try {
        index[e.id] = await runEntry(backend, e, { outDir: evid, workDir: join(work, "raw"), side, defaults });
        console.log(`${index[e.id].frames} frames, ${index[e.id].bytes} bytes`);
      } catch (err) {
        failed.push(e.id);
        console.log("FAILED");
        console.error(`  ${e.id}: ${err.stack ?? err}`);
      }
    }
  } finally {
    await backend?.close().catch((e) => console.error(`close: ${e.message}`));
    await engine?.stop();
  }
  if (Object.keys(index).length) {
    const post = await import("./post.mjs");
    await post.writeIndex(evid, { side, backend: backendName, commit: commit(), frameStepped: !!backend?.frameStepped, entries: index });
  }
  if (failed.length) { console.error(`failed: ${failed.join(", ")}`); return 1; }
  return 0;
}

async function cmdCompare(f) {
  const evid = evidenceDir(need(f, "out"));
  const id = need(f, "id");
  const missing = ["before", "after"].filter((s) => !existsSync(join(evid, `${id}-${s}.png`)) && !existsSync(join(evid, `${id}-${s}.mp4`)));
  if (missing.length) { console.error(`compare ${id}: missing side ${missing.join(" and ")} in ${evid}`); return 1; }
  const post = await import("./post.mjs");
  console.log(await post.compare(evid, id));
  return 0;
}

async function cmdSheet(f) {
  const side = need(f, "side");
  const post = await import("./post.mjs");
  console.log(await post.contactSheet(evidenceDir(need(f, "out")), side));
  return 0;
}

const commands = { validate: cmdValidate, capture: cmdCapture, compare: cmdCompare, sheet: cmdSheet };
const [cmd, ...rest] = process.argv.slice(2);
if (!commands[cmd]) {
  console.error("usage: cli.mjs validate|capture|compare|sheet [flags] (see the header of this file)");
  process.exit(2);
}
try {
  process.exit(await commands[cmd](parseArgs(rest)));
} catch (e) {
  console.error(`parity_capture ${cmd}: ${e.message}`);
  process.exit(1);
}
