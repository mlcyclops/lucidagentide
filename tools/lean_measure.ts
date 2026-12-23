// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/lean_measure.ts: what the Rust app costs beside the released Electron app, measured the same way
// every time. Linux only (PSS from /proc). Run it after a larger merge:
//
//   bun tools/lean_measure.ts --payload <released>/opt/LucidAgentIDE      Rust, old numbers from the JSON
//   bun tools/lean_measure.ts --released <released>/opt/LucidAgentIDE     also measures the released app now
//
//   --payload <dir>   unpacked released app; the Rust app gets its runtimes and whisper-server
//   --whisper-model <file>  the model whisper-server loads (downloaded once into ~/.cache/lucid-lean)
//   --released <dir>  unpacked released app to measure as the old side (also the payload, unless given)
//   --runs 3          runs per side; the middle one counts
//   --rest 105        seconds after start before memory is read
//   --idle 60         seconds of idle CPU after that
//   --no-build        use the release binary and engine that are already there
//   --json <file>     also write the raw numbers, with every process
//   --keep            keep the launch folders and their logs
//
// Each launch runs in its own user, network and process namespace with its own HOME, XDG folders, headless
// compositor (sway) and a stand-in model on loopback. Nothing on the host is reachable from inside, every
// process of the app is found (also the ones that detach), and leaving the namespace ends all of them.

import { constants, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { homedir, hostname, loadavg } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { DEFAULT_WHISPER_TIER, WHISPER_MODELS } from "../desktop/whisper_install.ts";
import { startFakeModel } from "../harness/omp/gate_probe/fake_model.ts";
import { checkInventory } from "./parity_inventory_check.ts";

export const MAX_LOAD = 48;
const MARK = "LEAN_RESULT ";
const repo = resolve(import.meta.dir, "..");

// ---- reading /proc --------------------------------------------------------------------------------

/** `Pss:` of a smaps_rollup, in KiB; null for a process without memory (a zombie). */
export function parsePssKb(text: string): number | null {
  const m = /^Pss:\s+(\d+) kB$/m.exec(text);
  return m ? Number(m[1]) : null;
}

/** CPU ticks of a /proc/<pid>/stat line: its own (utime, stime) and of the children it has reaped. */
export function parseTicks(stat: string): number {
  // The name in parentheses may hold spaces and parentheses; the fields start after the last one.
  const f = stat.slice(stat.lastIndexOf(")") + 2).split(" ");
  return Number(f[11]) + Number(f[12]) + Number(f[13]) + Number(f[14]);
}

export interface DrmClient { driver: string; id: string; busyNs: number }

/** A /proc/<pid>/fdinfo entry of a graphics device, or null for any other file. */
export function parseDrmFdinfo(text: string): DrmClient | null {
  const driver = /^drm-driver:\s+(\S+)$/m.exec(text)?.[1];
  if (!driver) return null;
  let busyNs = 0;
  for (const m of text.matchAll(/^drm-engine-[\w-]+:\s+(\d+) ns$/gm)) busyNs += Number(m[1]);
  return { driver, id: /^drm-client-id:\s+(\d+)$/m.exec(text)?.[1] ?? "", busyNs };
}

export const SOFTWARE = "software";

/** "GPU (<driver>)" when a process of the app has made the GPU work, else "software". */
export function graphicsOf(clients: DrmClient[]): string {
  const busy = clients.filter((c) => c.busyNs > 0);
  return busy.length ? `GPU (${[...new Set(busy.map((c) => c.driver))].sort().join(", ")})` : SOFTWARE;
}

/** Which part of the app a process is, from its command line. */
export function roleOf(argv: string[]): string {
  // Chromium rewrites its command line into one string, so words are matched in the joined line.
  const line = argv.join(" ");
  const exe = (argv[0] ?? "").split(" ")[0]!.split("/").pop() ?? "";
  if (exe === "lucid-app") return "lucid-app";
  if (exe === "lucidagentide-desktop" || exe === "chrome_crashpad_handler" || / --type=/.test(line)) {
    if (/--type=renderer/.test(line)) return "electron page";
    if (/--type=gpu-process/.test(line)) return "electron gpu";
    if (/network\.mojom\.NetworkService/.test(line)) return "electron network";
    if (/--type=zygote/.test(line)) return "electron zygote";
    if (/--type=/.test(line) || exe === "chrome_crashpad_handler") return "electron other";
    return "electron main";
  }
  if (exe === "whisper-server") return "whisper-server";
  if (/__omp_|pi-coding-agent|(^|\/)omp(\s|$)|\sacp(\s|$)/.test(line)) return "omp";
  if (/^python/.test(exe) && /scanner|sidecar|(^|[\s/])server\.py(\s|$)/.test(line)) return "scanner";
  if (exe === "lucid-engine" || /desktop\/dev\.(ts|js)/.test(line)) return "engine";
  return `other: ${exe}`;
}

// ---- numbers and the table ------------------------------------------------------------------------

export interface Spread { median: number; min: number; max: number }

export function spread(values: number[]): Spread {
  const s = [...values].sort((a, b) => a - b);
  const mid = s.length >> 1;
  return { median: s.length % 2 ? s[mid]! : (s[mid - 1]! + s[mid]!) / 2, min: s[0]!, max: s[s.length - 1]! };
}

export function loadRefusal(load1: number): string | null {
  return load1 > MAX_LOAD ? `load is ${load1.toFixed(1)}, over ${MAX_LOAD}: a run now would not count` : null;
}

/** One launch's numbers: `pss:<role>` MB, `cpu:<role>` percent of one core, and the keys of [`ROWS`]. */
export type Values = Record<string, number>;

export interface Side {
  label: string;
  graphics: string;
  /** Number of runs behind the values; 0 for numbers copied from a source. */
  runs: number;
  values: Record<string, Spread>;
}

/** The old side as `lean_measure_old.json` holds it. */
export interface OldFile { label: string; source: string; date: string; host: string; graphics: string; values: Values }

/** Folds the runs of one side. A role that a run did not see counts as 0 in that run. */
export function fold(label: string, runs: { graphics: string; values: Values }[]): Side {
  const keys = new Set(runs.flatMap((r) => Object.keys(r.values)));
  const graphics = [...new Set(runs.map((r) => r.graphics))];
  return {
    label,
    graphics: graphics.length === 1 ? graphics[0]! : `mixed (${graphics.join("; ")})`,
    runs: runs.length,
    values: Object.fromEntries([...keys].map((k) => [k, spread(runs.map((r) => r.values[k] ?? 0))])),
  };
}

export const oldSide = (f: OldFile): Side => ({
  label: f.label,
  graphics: f.graphics,
  runs: 0,
  values: Object.fromEntries(Object.entries(f.values).map(([k, v]) => [k, { median: v, min: v, max: v }])),
});

const ROWS: [key: string, title: string, unit: string][] = [
  ["windowMs", "start to first window", "ms"],
  ["readyMs", "start to engine ready", "ms"],
  ["answerMs", "start to first answer of a chat", "ms"],
  ["sendAnswerMs", "of that: send to first answer", "ms"],
  ["unpackedMB", "on disk, unpacked", "MB"],
  ["dataMB", "data folder after start", "MB"],
  ["writtenMB", "bytes written since start", "MB"],
];

const fmt = (n: number): string => (Math.abs(n) >= 100 || Number.isInteger(n) ? Math.round(n).toLocaleString("en-US") : n.toFixed(1));

function cell(side: Side, key: string): string {
  if (key.startsWith("cpu:") && !side.graphics.startsWith("GPU")) return `not printed (${side.graphics})`;
  const v = side.values[key];
  if (!v) return "-";
  // A spread that the printed digits do not show is left out.
  return fmt(v.min) === fmt(v.max) ? fmt(v.median) : `${fmt(v.median)} (${fmt(v.min)} to ${fmt(v.max)})`;
}

/** The table: old beside new. Parts of a group are listed under it. */
export function renderTable(older: Side, newer: Side): string {
  const sides = [older, newer];
  const roles = new Set(sides.flatMap((s) => Object.keys(s.values).filter((k) => k.startsWith("pss:") && k !== "pss:total" && k !== "pss:window").map((k) => k.slice(4))));
  const isWindow = (r: string) => r === "lucid-app" || r.startsWith("electron ");
  const order = ["engine", "omp", "whisper-server", "scanner"];
  const rank = (r: string) => (order.includes(r) ? order.indexOf(r) : order.length);
  const rest = [...roles].filter((r) => !isWindow(r)).sort((a, b) => rank(a) - rank(b) || a.localeCompare(b));
  const windows = [...roles].filter(isWindow).sort();

  const rows: string[][] = [];
  const row = (title: string, key: string) => rows.push([title, cell(older, key), cell(newer, key)]);
  const group = (prefix: "pss" | "cpu", unit: string) => {
    row(`${unit}: total`, `${prefix}:total`);
    row(`${unit}: window (lucid-app or all of Electron)`, `${prefix}:window`);
    for (const r of windows) row(`${unit}: · ${r}`, `${prefix}:${r}`);
    for (const r of rest) row(`${unit}: ${r}`, `${prefix}:${r}`);
  };
  group("pss", "PSS MB");
  if (sides.some((s) => s.graphics.startsWith("GPU"))) group("cpu", "idle CPU %");
  else row("idle CPU %", "cpu:total");
  for (const [key, title, unit] of ROWS) row(`${title}, ${unit}`, key);

  const head = ["", `old: ${older.label}`, `new: ${newer.label}`];
  const line = (c: string[]) => `| ${c.join(" | ")} |`;
  return [line(head), line(["---", "---:", "---:"]), ...rows.map(line)].join("\n");
}

/** Sums per role plus `window` and `total`, so both sides have the rows the table compares. */
export function addSums(values: Values): Values {
  const out = { ...values };
  for (const prefix of ["pss", "cpu"]) {
    const parts = Object.entries(values).filter(([k]) => k.startsWith(`${prefix}:`) && k !== `${prefix}:total` && k !== `${prefix}:window`);
    if (!parts.length) continue;
    const sum = (list: [string, number][]) => list.reduce((n, [, v]) => n + v, 0);
    out[`${prefix}:total`] ??= sum(parts);
    out[`${prefix}:window`] ??= sum(parts.filter(([k]) => k === `${prefix}:lucid-app` || k.startsWith(`${prefix}:electron `)));
  }
  return out;
}

// ---- one launch, inside its namespace --------------------------------------------------------------

interface Spec {
  kind: "rust" | "electron";
  phase: "start" | "rest";
  exe: string;
  dir: string;
  rest: number;
  idle: number;
  /** Folder of the bundled bun, put first on PATH when there is one. */
  bunDir: string;
  /** What Electron names at launch and the app under test does not find by itself yet. */
  env: Record<string, string>;
  /** Put where the app looks for it, so whisper-server can start without a network. */
  whisperModel: string;
}

interface Result {
  graphics: string;
  values: Values;
  /** Every process of the app at the memory reading. */
  processes?: { role: string; pssMB: number; command: string }[];
}

/** A file of /proc, or nothing when its process has left. */
const read = (path: string): string => {
  try { return readFileSync(path, "utf8"); } catch { return ""; }
};
const list = (path: string): string[] => {
  try { return readdirSync(path); } catch { return []; }
};

async function waitFor<T>(what: string, ms: number, probe: () => T | Promise<T>): Promise<NonNullable<T>> {
  const end = performance.now() + ms;
  for (;;) {
    const got = await probe();
    if (got) return got;
    if (performance.now() > end) throw new Error(`no ${what} after ${ms} ms`);
    await Bun.sleep(20);
  }
}

interface Proc { pid: number; ppid: number; argv: string[] }

/** Every process of the app: all of the namespace but this one and the trees of the harness's helpers. */
export function appProcesses(all: Proc[], self: number, helpers: number[]): Proc[] {
  const ours = new Set([self, ...helpers]);
  const parent = new Map(all.map((p) => [p.pid, p.ppid]));
  return all.filter((p) => {
    for (let at: number | undefined = p.pid; at !== undefined && at !== 0; at = parent.get(at)) {
      if (at === self) return p.pid !== self && !ours.has(p.pid);
      if (ours.has(at)) return false;
    }
    // Its parent left: it was handed to the namespace's first process, or is on the way there.
    return true;
  });
}

function processes(): Proc[] {
  return list("/proc").filter((n) => /^\d+$/.test(n)).map((n) => {
    const stat = read(`/proc/${n}/stat`);
    return { pid: Number(n), ppid: Number(stat.slice(stat.lastIndexOf(")") + 2).split(" ")[1]), argv: read(`/proc/${n}/cmdline`).split("\0").filter(Boolean) };
  }).filter((p) => p.argv.length);
}

const duMb = (...args: string[]): number => {
  const out = Bun.spawnSync(["du", "-sk", ...args], { stderr: "ignore" }).stdout.toString();
  return Number(/^(\d+)/.exec(out)?.[1] ?? 0) / 1024;
};

async function inner(spec: Spec): Promise<Result> {
  if (Bun.spawnSync(["ip", "link", "set", "lo", "up"]).exitCode !== 0) throw new Error("loopback did not come up");
  const home = join(spec.dir, "home");
  const rt = join(spec.dir, "rt");
  const ompDir = join(home, ".omp", "agent");
  mkdirSync(ompDir, { recursive: true });
  mkdirSync(rt, { mode: 0o700 });
  const model = startFakeModel(spec.dir);
  writeFileSync(join(ompDir, "models.yml"), `providers:\n  fake:\n    baseUrl: ${model.url}/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: fake-1\n        name: Fake\n        contextWindow: 200000\n        maxTokens: 8000\n`);
  writeFileSync(join(ompDir, "config.yml"), "modelRoles:\n  default: fake/fake-1\n  smol: fake/fake-1\n  slow: fake/fake-1\n  task: fake/fake-1\n");
  if (spec.whisperModel) {
    const models = join(home, ".omp", "whisper");
    mkdirSync(models, { recursive: true });
    copyFileSync(spec.whisperModel, join(models, WHISPER_MODELS[DEFAULT_WHISPER_TIER].fileName), constants.COPYFILE_FICLONE);
  }
  const seeded = duMb(home);

  // Nothing of the caller's environment: no LUCID_*, no session bus, no display of the owner. PATH is fixed
  // (the caller's may hold shims that need the caller's HOME), with the bundled bun or this one first.
  const env: Record<string, string> = {
    PATH: `${spec.bunDir || dirname(process.execPath)}:/usr/local/bin:/usr/bin:/bin`,
    HOME: home,
    XDG_CONFIG_HOME: join(home, ".config"),
    XDG_DATA_HOME: join(home, ".local", "share"),
    XDG_CACHE_HOME: join(home, ".cache"),
    XDG_STATE_HOME: join(home, ".local", "state"),
    XDG_RUNTIME_DIR: rt,
    LANG: "C.UTF-8",
    ...spec.env,
  };
  writeFileSync(join(spec.dir, "sway.conf"), "xwayland disable\noutput HEADLESS-1 mode 1920x1200\nfor_window [app_id=\".*\"] floating enable\n");
  const sway = Bun.spawn(["sway", "-c", join(spec.dir, "sway.conf")], {
    env: { ...env, WLR_BACKENDS: "headless", WLR_LIBINPUT_NO_DEVICES: "1", WLR_RENDERER: "gles2", WLR_RENDER_DRM_DEVICE: `/dev/dri/${list("/dev/dri").filter((n) => n.startsWith("renderD")).sort()[0] ?? ""}` },
    stdout: "ignore",
    stderr: Bun.file(join(spec.dir, "sway.log")),
  });
  const socket = await waitFor("compositor", 15_000, () => list(rt).find((n) => /^wayland-\d+$/.test(n)));
  const ipc = await waitFor("compositor control socket", 15_000, () => list(rt).find((n) => n.startsWith("sway-ipc.")));
  env.WAYLAND_DISPLAY = socket;

  const events = Bun.spawn(["swaymsg", "-r", "-m", "-s", join(rt, ipc), "-t", "subscribe", '["window"]'], { env, stdout: "pipe", stderr: "ignore" });
  let windowAt = 0;
  void (async () => {
    for await (const chunk of events.stdout) {
      if (!windowAt && /"change":\s*"new"/.test(Buffer.from(chunk).toString())) windowAt = performance.now();
    }
  })();
  await Bun.sleep(300); // the subscription is up before the window can appear

  const started = performance.now();
  const app = Bun.spawn(spec.kind === "electron" ? [spec.exe, "--ozone-platform=wayland"] : [spec.exe], {
    env,
    cwd: home,
    stdout: "ignore",
    stderr: Bun.file(join(spec.dir, "app.log")),
  });
  const tree = () => appProcesses(processes(), process.pid, [sway.pid, events.pid]);
  const alive = () => {
    if (app.exitCode !== null) throw new Error(`the app ended with code ${app.exitCode}: ${read(join(spec.dir, "app.log")).slice(-800)}`);
  };
  await waitFor("window", 60_000, () => (alive(), windowAt));
  const values: Values = { windowMs: windowAt - started };

  // The engine tells local clients its port and token in a file in its data folder (ADR-0419).
  const config = join(home, ".config");
  const engine = await waitFor("engine", 120_000, async () => {
    alive();
    if (!existsSync(config)) return null;
    for (const path of new Bun.Glob("*/engine-discovery-*.json").scanSync({ cwd: config, absolute: true })) {
      const found = JSON.parse(read(path) || "null") as { port: number; token: string } | null;
      if (!found) continue;
      const base = `http://127.0.0.1:${found.port}`;
      const ok = await fetch(`${base}/api/health`, { headers: { "x-lucid-token": found.token }, signal: AbortSignal.timeout(2000) }).then((r) => r.ok, () => false);
      if (ok) return { base, token: found.token };
    }
    return null;
  });
  values.readyMs = performance.now() - started;

  const graphics = () => graphicsOf(tree().flatMap((p) => list(`/proc/${p.pid}/fdinfo`).map((fd) => parseDrmFdinfo(read(`/proc/${p.pid}/fdinfo/${fd}`))).filter((c) => c !== null)));

  if (spec.phase === "start") {
    const sent = performance.now();
    const reply = await fetch(`${engine.base}/api/chat`, {
      method: "POST",
      headers: { "x-lucid-token": engine.token, "content-type": "application/json" },
      body: JSON.stringify({ text: "Say hello." }),
      signal: AbortSignal.timeout(180_000),
    });
    let seen = "";
    for await (const chunk of reply.body ?? []) {
      seen += Buffer.from(chunk).toString();
      if (seen.includes("FINISHED")) break;
    }
    if (!seen.includes("FINISHED")) throw new Error(`the chat gave no answer (HTTP ${reply.status}): ${seen.slice(-600)}`);
    values.answerMs = performance.now() - started;
    values.sendAnswerMs = performance.now() - sent;
    return { graphics: graphics(), values };
  }

  await Bun.sleep(Math.max(0, spec.rest * 1000 - (performance.now() - started)));
  alive();
  values.dataMB = duMb(home) - seeded;
  const ticks = () => new Map(tree().map((p) => [p.pid, { role: roleOf(p.argv), ticks: parseTicks(read(`/proc/${p.pid}/stat`) || ") ") || 0 }]));
  let written = 0;
  const found: NonNullable<Result["processes"]> = [];
  for (const p of tree()) {
    const role = roleOf(p.argv);
    written += Number(/^write_bytes: (\d+)$/m.exec(read(`/proc/${p.pid}/io`))?.[1] ?? 0);
    const pss = parsePssKb(read(`/proc/${p.pid}/smaps_rollup`));
    if (pss === null) continue;
    values[`pss:${role}`] = (values[`pss:${role}`] ?? 0) + pss / 1024;
    found.push({ role, pssMB: Math.round(pss / 102.4) / 10, command: p.argv.join(" ").slice(0, 200) });
  }
  values.writtenMB = written / 1024 / 1024;

  const hz = Number(Bun.spawnSync(["getconf", "CLK_TCK"]).stdout.toString()) || 100;
  const before = ticks();
  const from = performance.now();
  await Bun.sleep(spec.idle * 1000);
  alive();
  const after = ticks();
  const seconds = (performance.now() - from) / 1000;
  for (const [pid, now] of after) {
    const used = ((now.ticks - (before.get(pid)?.ticks ?? 0)) / hz / seconds) * 100;
    values[`cpu:${now.role}`] = (values[`cpu:${now.role}`] ?? 0) + used;
  }
  return { graphics: graphics(), values, processes: found };
}

// ---- the outer run --------------------------------------------------------------------------------

function sh(cmd: string[], cwd: string, env: Record<string, string | undefined> = process.env): string {
  const r = Bun.spawnSync(cmd, { cwd, env, stdout: "pipe", stderr: "inherit" });
  if (r.exitCode !== 0) throw new Error(`${cmd.join(" ")} failed in ${cwd} with code ${r.exitCode}`);
  return r.stdout.toString().trim();
}

async function launch(spec: Spec): Promise<Result> {
  const refused = loadRefusal(loadavg()[0]!);
  if (refused) throw new Error(refused);
  mkdirSync(spec.dir, { recursive: true });
  const child = Bun.spawn(
    ["unshare", "--user", "--map-current-user", "--keep-caps", "--net", "--pid", "--fork", "--mount-proc", "--kill-child", process.execPath, import.meta.path, "--inner", JSON.stringify(spec)],
    { stdout: "pipe", stderr: "inherit" },
  );
  const limit = setTimeout(() => child.kill("SIGKILL"), (spec.rest + spec.idle + 420) * 1000);
  const out = await new Response(child.stdout).text();
  await child.exited;
  clearTimeout(limit);
  const line = out.split("\n").find((l) => l.startsWith(MARK));
  if (!line) throw new Error(`the ${spec.kind} ${spec.phase} launch gave no result (exit ${child.exitCode}); its folder is kept: ${spec.dir}`);
  return JSON.parse(line.slice(MARK.length));
}

/** electron-builder's file rules: of the patterns that match a path, the last one decides. */
export function shipRule(patterns: string[]): (path: string) => boolean {
  const rules = patterns.map((p) => ({ keep: !p.startsWith("!"), glob: new Bun.Glob(p.replace(/^!/, "")) }));
  return (path) => rules.findLast((r) => r.glob.match(path))?.keep ?? false;
}

/** A packaged layout of the Rust app: the binary beside `resources/`, with the files of this checkout that a
 *  release ships beside Electron, and the release's own runtimes. */
function rustLayout(dir: string, app: string, payload: string | undefined): string {
  const resources = join(dir, "resources");
  const to = join(resources, "repo");
  mkdirSync(to, { recursive: true });
  const exe = join(dir, "lucid-app");
  copyFileSync(app, exe); // keeps the mode
  const manifest = JSON.parse(readFileSync(join(repo, "desktop", "package.json"), "utf8")) as { build: { extraResources: { from: string; filter: string[] }[] } };
  const patterns = manifest.build.extraResources.find((r) => r.from === "..")!.filter;
  const ships = shipRule(patterns);
  const roots = new Set(patterns.filter((p) => !p.startsWith("!")).map((p) => p.split("/")[0]!));
  const walk = (rel: string) => {
    for (const e of readdirSync(join(repo, rel), { withFileTypes: true })) {
      const path = rel ? `${rel}/${e.name}` : e.name;
      if (e.isDirectory()) walk(path);
      else if (ships(path)) {
        mkdirSync(join(to, rel), { recursive: true });
        if (e.isSymbolicLink()) symlinkSync(readlinkSync(join(repo, path)), join(to, path));
        else copyFileSync(join(repo, path), join(to, path), constants.COPYFILE_FICLONE);
      }
    }
  };
  for (const root of roots) {
    if (root === "package.json") copyFileSync(join(repo, root), join(to, root));
    else if (existsSync(join(repo, root))) walk(root);
  }
  if (payload) {
    for (const part of ["runtimes", "whisper", "whistle", "addons"]) {
      if (existsSync(join(payload, "resources", part))) symlinkSync(join(payload, "resources", part), join(resources, part));
    }
  }
  return exe;
}

/** The model the app would download at its first start, fetched once and kept. */
async function whisperModel(): Promise<string> {
  const model = WHISPER_MODELS[DEFAULT_WHISPER_TIER];
  const path = join(homedir(), ".cache", "lucid-lean", model.fileName);
  if (existsSync(path)) return path;
  console.error(`fetching ${model.fileName} (about ${model.approxMB} MB), once`);
  const reply = await fetch(model.url);
  if (!reply.ok) throw new Error(`${model.url} answered ${reply.status}`);
  await Bun.write(`${path}.part`, reply);
  renameSync(`${path}.part`, path);
  return path;
}

async function main(): Promise<void> {
  const { values: flags } = parseArgs({
    options: {
      inner: { type: "string" },
      payload: { type: "string" },
      released: { type: "string" },
      "whisper-model": { type: "string" },
      runs: { type: "string", default: "3" },
      rest: { type: "string", default: "105" },
      idle: { type: "string", default: "60" },
      "no-build": { type: "boolean" },
      json: { type: "string" },
      keep: { type: "boolean" },
    },
  });
  if (flags.inner) {
    const result = await inner(JSON.parse(flags.inner) as Spec);
    console.log(MARK + JSON.stringify(result));
    process.exit(0); // ends the namespace and with it every process of the launch
  }
  if (process.platform !== "linux") throw new Error("lean_measure reads /proc and runs on Linux only");
  for (const tool of ["unshare", "ip", "sway", "swaymsg", "du"]) if (!Bun.which(tool)) throw new Error(`${tool} is not on PATH`);
  const released = flags.released ? resolve(flags.released) : undefined;
  const payload = flags.payload ? resolve(flags.payload) : released;
  const runs = Number(flags.runs);
  const rest = Number(flags.rest);
  const idle = Number(flags.idle);
  if (!(runs >= 1 && rest >= 0 && idle > 0)) throw new Error("--runs, --rest and --idle take positive numbers");

  const native = join(repo, "native");
  if (!flags["no-build"]) {
    console.error("building lucid-app (release) and the engine");
    sh(["cargo", "build", "--release", "--locked", "-p", "lucid-app"], native);
    sh([process.execPath, "run", "compile-lucid"], join(repo, "desktop"));
    sh([process.execPath, "run", "compile-engine"], join(repo, "desktop"));
    // The holder's script looks for its binary in the crate's own target folder.
    sh([process.execPath, "run", "build-holder"], join(repo, "desktop"), { ...process.env, CARGO_TARGET_DIR: undefined });
  }
  const target = JSON.parse(sh(["cargo", "metadata", "--no-deps", "--format-version", "1"], native)).target_directory as string;
  const app = join(target, "release", "lucid-app");
  if (!existsSync(app)) throw new Error(`no release build at ${app}`);

  // On a real disk, not a tmpfs: bytes written are counted there.
  const base = join(homedir(), ".cache", "lucid-lean");
  mkdirSync(base, { recursive: true });
  const work = mkdtempSync(join(base, "run-"));
  // The layout goes when the script ends, however it ends; a failed launch's folder stays for its logs.
  if (!flags.keep) process.on("exit", () => rmSync(join(work, "layout"), { recursive: true, force: true }));
  const model = flags["whisper-model"] ? resolve(flags["whisper-model"]) : await whisperModel();
  const exe = rustLayout(join(work, "layout"), app, payload);
  const bunDir = payload && existsSync(join(payload, "resources", "runtimes", "bun")) ? join(payload, "resources", "runtimes") : "";

  const rustEnv: Record<string, string> = { LUCID_OMP_BIN: join(dirname(exe), "resources", "repo", "node_modules", ".bin", "omp") };
  const python = payload ? join(payload, "resources", "runtimes", `python-linux-${process.arch}`, "bin", "python3") : "";
  if (python && existsSync(python)) rustEnv.SCANNER_PYTHON = python;
  const sides = [
    ...(released ? [{ kind: "electron" as const, exe: join(released, "lucidagentide-desktop"), bunDir: "", env: {} }] : []),
    { kind: "rust" as const, exe, bunDir, env: rustEnv },
  ];
  const results = new Map<string, Result[]>();
  // Sides take turns, so a change of the host's load hits both.
  for (let run = 1; run <= runs; run++) {
    for (const side of sides) {
      const got: Result[] = [];
      for (const phase of ["start", "rest"] as const) {
        console.error(`run ${run}/${runs}: ${side.kind}, ${phase} (load ${loadavg()[0]!.toFixed(1)})`);
        const dir = join(work, `${side.kind}-${run}-${phase}`);
        got.push(await launch({ ...side, phase, dir, rest, idle, whisperModel: model }));
        if (!flags.keep) rmSync(dir, { recursive: true, force: true });
      }
      const [start, resting] = got as [Result, Result];
      // The window and ready times of the first launch count; both launches start from an empty profile.
      const values = addSums({ ...resting.values, ...start.values });
      (results.get(side.kind) ?? results.set(side.kind, []).get(side.kind)!).push({ graphics: resting.graphics, values, processes: resting.processes });
      console.error(`  ${side.kind}: ${resting.graphics}, PSS ${values["pss:total"]?.toFixed(0)} MB`);
    }
  }

  // No Rust package exists: its size is that of the layout this script built, with the release's runtimes.
  const appMb = duMb(app);
  const parts = payload ? ["runtimes", "whisper", "whistle", "addons"].map((p) => join(payload, "resources", p)).filter((p) => existsSync(p)) : [];
  const layoutMb = duMb(join(work, "layout")) + (parts.length ? duMb(...parts) : 0);
  const oldFile = JSON.parse(readFileSync(join(import.meta.dir, "lean_measure_old.json"), "utf8")) as OldFile;
  const version = released ? (JSON.parse(readFileSync(join(released, "resources", "repo", "desktop", "package.json"), "utf8")) as { version: string }).version : "";
  const older = released ? fold(`v${version} released app, measured now`, results.get("electron")!) : oldSide(oldFile);
  if (released) older.values.unpackedMB = spread([duMb(released)]);
  const newer = fold("Rust app", results.get("rust")!);
  // Without the runtimes the layout is not what a user would install, so no size is put beside the release's.
  if (parts.length) newer.values.unpackedMB = spread([layoutMb]);

  const commit = sh(["git", "rev-parse", "--short=10", "HEAD"], repo) + (sh(["git", "status", "--porcelain", "--untracked-files=no"], repo) ? " with local changes" : "");
  const parity = checkInventory(readFileSync(join(repo, "docs", "parity", "inventory.md"), "utf8"), repo).totals;
  const report = [
    `Commit ${commit}, ${new Date().toISOString().slice(0, 10)}, host ${hostname()}, ${runs} run(s) per side, memory read ${rest} s after start, idle CPU over the next ${idle} s.`,
    `Graphics: old ${older.graphics}; new ${newer.graphics}.${released ? "" : ` Old numbers: ${oldFile.source} (${oldFile.date}, ${oldFile.host}).`}`,
    "Middle of the runs, the spread in brackets. MB is 1024 * 1024 bytes.",
    "",
    renderTable(older, newer),
    "",
    "What the Rust app cannot do yet, so the two sides are not equal:",
    `- Parity table (docs/parity/inventory.md) at this commit: ${parity}`,
    "- The engine is still the TypeScript engine. Only the Electron window is replaced.",
    `- No Rust package or installer exists. It ran from a packaged layout made by this script${payload ? " with the release's runtimes and whisper-server" : " without the release's runtimes and whisper-server"}.`,
    `- It does not set up its runtimes yet: the script names ${payload ? "the release's omp and Python" : "the checkout's omp"} for the engine, as Electron does for its own.`,
    parts.length ? `- Its size on disk is that of this layout; lucid-app itself is ${fmt(appMb)} MB of it.` : `- Without the release's runtimes (--payload) its size on disk cannot be compared; lucid-app itself is ${fmt(appMb)} MB.`,
    "- The chat is sent to the engine directly, not typed into the window, and answered by a stand-in model on loopback.",
    "- The launches have no network: nothing is fetched at start. The speech model was put in place before each launch.",
  ].join("\n");
  console.log(report);
  if (flags.json) writeFileSync(flags.json, JSON.stringify({ commit, host: hostname(), older, newer, runs: Object.fromEntries(results) }, null, 2) + "\n");
  if (!flags.keep) rmSync(work, { recursive: true, force: true });
}

if (import.meta.main) await main();
