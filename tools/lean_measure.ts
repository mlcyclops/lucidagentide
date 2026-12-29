// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/lean_measure.ts: what the Rust app costs beside the released Electron app, measured the same way
// every time. Linux only (PSS from /proc). Run it after a larger merge:
//
//   bun tools/lean_measure.ts --payload <released>/opt/LucidAgentIDE      Rust, old numbers from the JSON
//   bun tools/lean_measure.ts --released <released>/opt/LucidAgentIDE     also measures the released app now
//
// A package of the Rust app against the released app (<released> is the unpacked deb, <package> the unpacked
// archive of package-rust.yml; nothing is built and the package is only read):
//
//   bun tools/lean_measure.ts --released <released>/opt/LucidAgentIDE --app <package>/lucid-app
//
//   --payload <dir>   unpacked released app; the Rust app gets its runtimes and whisper-server
//   --whisper-model <file>  the model whisper-server loads (downloaded once into ~/.cache/lucid-lean)
//   --released <dir>  unpacked released app to measure as the old side (also the payload, unless given)
//   --app <file>      lucid-app of a package, started as it is: no build, no layout of this script, and
//                     nothing named for it (no LUCID_OMP_BIN, no SCANNER_PYTHON, no bun on PATH). Its size
//                     on disk is that of the folder it lies in. Not together with --payload.
//   --only <side>     electron or rust: measures that side alone and writes the raw numbers to --json,
//                     no table. For the two sides at different times or on different hosts.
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
//
// A run of a side is two launches from an empty profile. The first sends one chat, takes the times, rests
// 60 s and reads memory and processes: the rows "after one chat turn". The second sends nothing and reads
// at rest. The two sides do not run the same things at rest (the released app starts omp, whisper-server
// and the scanner by itself, a package starts omp with the first chat), so compare memory in the rows
// after the chat turn.

import { constants, copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, renameSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { homedir, hostname, loadavg } from "node:os";
import { dirname, join, resolve } from "node:path";
import { parseArgs } from "node:util";
import { engineFilesDir } from "../desktop/engine_discovery.ts";
import { requireProgram } from "../desktop/exe_path.ts";
import { DEFAULT_WHISPER_TIER, WHISPER_MODELS } from "../desktop/whisper_install.ts";
import { startFakeModel } from "../harness/omp/gate_probe/fake_model.ts";
import { checkInventory } from "./parity_inventory_check.ts";

export const MAX_LOAD = 48;
/** The part of the app that omp is (a name in the table, not a program to start). */
const OMP_ROLE = "omp";
/** Seconds between the answer of the chat and the reading after it. */
export const AFTER_TURN_S = 60;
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
  if (/__omp_|pi-coding-agent|(^|\/)omp(\s|$)|\sacp(\s|$)/.test(line)) return OMP_ROLE;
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
  ["processes", "processes at rest", "count"],
  ["turnPssMB", `after one chat turn and ${AFTER_TURN_S} s of rest: PSS total`, "MB"],
  ["turnProcesses", `after one chat turn and ${AFTER_TURN_S} s of rest: processes`, "count"],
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
  /** Folder put first on PATH: the bundled bun's, "" for this bun's, null for none (a package finds its own). */
  bunDir: string | null;
  /** What Electron names at launch and the app under test does not find by itself yet. */
  env: Record<string, string>;
  /** Put where the app looks for it, so whisper-server can start without a network. */
  whisperModel: string;
}

interface Result {
  graphics: string;
  values: Values;
  /** Every process of the app at the memory reading. */
  processes?: Process[];
  /** Every process of the app at the reading after the chat turn. */
  afterTurn?: Process[];
  /** The host's 1-minute load before the run. */
  load?: number;
}

interface Process { role: string; pssMB: number; command: string }

/** What the app is started with. Nothing of the caller's environment: no LUCID_*, no session bus, no display
 *  of the owner. PATH is fixed (the caller's may hold shims that need the caller's HOME). */
export function appEnv(spec: Pick<Spec, "bunDir" | "env">, home: string, rt: string, ownBun = dirname(process.execPath)): Record<string, string> {
  return {
    PATH: [...(spec.bunDir === null ? [] : [spec.bunDir || ownBun]), "/usr/local/bin", "/usr/bin", "/bin"].join(":"),
    HOME: home,
    XDG_CONFIG_HOME: join(home, ".config"),
    XDG_DATA_HOME: join(home, ".local", "share"),
    XDG_CACHE_HOME: join(home, ".cache"),
    XDG_STATE_HOME: join(home, ".local", "state"),
    XDG_RUNTIME_DIR: rt,
    LANG: "C.UTF-8",
    ...spec.env,
  };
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

/** MB on disk of all the folders together: the `total` line of `du -c`. */
export const duMb = (...args: string[]): number => {
  const out = Bun.spawnSync(["du", "-skc", ...args], { stderr: "ignore" }).stdout.toString();
  return Number(/^(\d+)\ttotal$/m.exec(out)?.[1] ?? 0) / 1024;
};

/** Times from `started` to the first window and to an engine that answers, waited for side by side: the released
 *  app opens its window only once its engine answers, the Rust app while its engine starts. `onEngine` runs as soon
 *  as the engine answers, also while the window is not there yet. */
export async function startTimes<E, R = undefined>(
  started: number,
  windowAt: () => number,
  engineUp: () => Promise<E | null>,
  alive: () => void = () => {},
  onEngine?: (engine: E) => Promise<R>,
): Promise<{ windowMs: number; readyMs: number; engine: E; after: R | undefined }> {
  let readyMs = 0;
  const [, [engine, after]] = await Promise.all([
    waitFor("window", 60_000, () => (alive(), windowAt())),
    waitFor("engine", 120_000, async () => (alive(), engineUp())).then(async (e) => {
      readyMs = performance.now() - started;
      return [e, await onEngine?.(e)] as const;
    }),
  ]);
  return { windowMs: windowAt() - started, readyMs, engine, after };
}

/** `resources/parts.json` as `cargo xtask package` writes it, for the files of `needs` that are there. Without it
 *  lucid-app takes a `resources/repo` for an incomplete package (`native/crates/lucid-app/src/packaged.rs`). */
export function writeParts(resources: string, needs: Record<string, string>): void {
  const list: Record<string, { what: string; size: number; sha256: string }> = {};
  for (const [path, what] of Object.entries(needs)) {
    const at = join(resources, path);
    if (!existsSync(at)) continue;
    const bytes = readFileSync(at);
    list[path] = { what, size: bytes.length, sha256: new Bun.CryptoHasher("sha256").update(bytes).digest("hex") };
  }
  writeFileSync(join(resources, "parts.json"), JSON.stringify({ needs: list }));
}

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

  const env = appEnv(spec, home, rt);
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
  // The engine tells local clients its port and token in a file in ~/.lucid-engine (ADR-0419, ADR-R014).
  const config = engineFilesDir(home);
  const times = await startTimes(started, () => windowAt, async () => {
    if (!existsSync(config)) return null;
    for (const path of new Bun.Glob("*/engine-discovery-*.json").scanSync({ cwd: config, absolute: true })) {
      const found = JSON.parse(read(path) || "null") as { port: number; token: string } | null;
      if (!found) continue;
      const base = `http://127.0.0.1:${found.port}`;
      const ok = await fetch(`${base}/api/health`, { headers: { "x-lucid-token": found.token }, signal: AbortSignal.timeout(2000) }).then((r) => r.ok, () => false);
      if (ok) return { base, token: found.token };
    }
    return null;
  }, alive, async (engine) => {
    if (spec.phase !== "start") return undefined;
    // The chat goes out when the engine answers, not when the window is there.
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
    return { answerMs: performance.now() - started, sendAnswerMs: performance.now() - sent };
  });
  const values: Values = { windowMs: times.windowMs, readyMs: times.readyMs, ...times.after };

  const graphics = () => graphicsOf(tree().flatMap((p) => list(`/proc/${p.pid}/fdinfo`).map((fd) => parseDrmFdinfo(read(`/proc/${p.pid}/fdinfo/${fd}`))).filter((c) => c !== null)));

  /** Memory and writes of every process of the app, now. */
  const reading = () => {
    const pss: Values = {};
    const found: Process[] = [];
    let written = 0;
    for (const p of tree()) {
      const role = roleOf(p.argv);
      written += Number(/^write_bytes: (\d+)$/m.exec(read(`/proc/${p.pid}/io`))?.[1] ?? 0);
      const kb = parsePssKb(read(`/proc/${p.pid}/smaps_rollup`));
      if (kb === null) continue;
      pss[`pss:${role}`] = (pss[`pss:${role}`] ?? 0) + kb / 1024;
      found.push({ role, pssMB: Math.round(kb / 102.4) / 10, command: p.argv.join(" ").slice(0, 200) });
    }
    return { pss, found, written };
  };

  if (spec.phase === "start") {
    // The same launch rests and is read: here both sides have run a chat and have their agent up.
    await Bun.sleep(AFTER_TURN_S * 1000);
    alive();
    const turn = reading();
    values.turnPssMB = Object.values(turn.pss).reduce((n, v) => n + v, 0);
    values.turnProcesses = turn.found.length;
    return { graphics: graphics(), values, afterTurn: turn.found };
  }

  await Bun.sleep(Math.max(0, spec.rest * 1000 - (performance.now() - started)));
  alive();
  values.dataMB = duMb(home) - seeded;
  const ticks = () => new Map(tree().map((p) => [p.pid, { role: roleOf(p.argv), ticks: parseTicks(read(`/proc/${p.pid}/stat`) || ") ") || 0 }]));
  const { pss, found, written } = reading();
  Object.assign(values, pss);
  values.processes = found.length;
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
    { cwd: repo, stdout: "pipe", stderr: "inherit" },
  );
  const limit = setTimeout(() => child.kill("SIGKILL"), (spec.rest + spec.idle + AFTER_TURN_S + 420) * 1000);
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
  // With parts.json the layout is a package: lucid-app names its own bun, omp and Python for the engine
  // (`Package::env`). Without the release's runtimes this script's bun and the host's Python stand in.
  const runtimes = join(resources, "runtimes");
  const python = join(runtimes, `python-linux-${process.arch}`, "bin", "python3");
  const hostPython = Bun.which("python3");
  if (!existsSync(runtimes)) {
    mkdirSync(dirname(python), { recursive: true });
    symlinkSync(process.execPath, join(runtimes, "bun"));
    if (hostPython) symlinkSync(hostPython, python);
  }
  const parts = JSON.parse(readFileSync(join(repo, "native", "packaging", "parts.json"), "utf8")) as { needs: Record<string, string> };
  writeParts(resources, Object.fromEntries(Object.entries(parts.needs).map(([p, what]) => [p.replace("{exe}", ""), what])));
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

export interface Flags {
  inner?: string;
  released?: string;
  payload?: string;
  app?: string;
  only?: "electron" | "rust";
  whisperModel?: string;
  runs: number;
  rest: number;
  idle: number;
  build: boolean;
  json?: string;
  keep: boolean;
}

/** The command line. Paths come back absolute; what cannot be measured is refused before anything starts. */
export function readFlags(argv: string[]): Flags {
  const { values: f } = parseArgs({
    args: argv,
    options: {
      inner: { type: "string" },
      payload: { type: "string" },
      released: { type: "string" },
      app: { type: "string" },
      only: { type: "string" },
      "whisper-model": { type: "string" },
      runs: { type: "string", default: "3" },
      rest: { type: "string", default: "105" },
      idle: { type: "string", default: "60" },
      "no-build": { type: "boolean" },
      json: { type: "string" },
      keep: { type: "boolean" },
    },
  });
  const abs = (p: string | undefined) => (p === undefined ? undefined : resolve(p));
  const only = f.only;
  if (only !== undefined && only !== "electron" && only !== "rust") throw new Error(`--only takes electron or rust, not ${only}`);
  if (only === "electron" && !f.released) throw new Error("--only electron needs --released");
  if (only && !f.json) throw new Error("--only prints no table: name the file for the raw numbers with --json");
  if (f.app && f.payload) throw new Error("--app starts a package as it is, with its own runtimes: --payload does not apply");
  const [runs, rest, idle] = [Number(f.runs), Number(f.rest), Number(f.idle)];
  if (!(runs >= 1 && rest >= 0 && idle > 0)) throw new Error("--runs, --rest and --idle take positive numbers");
  const released = abs(f.released);
  return {
    inner: f.inner,
    released,
    // A package never gets the release's runtimes, also not when the release is measured beside it.
    payload: f.app ? undefined : (abs(f.payload) ?? released),
    app: abs(f.app),
    only,
    whisperModel: abs(f["whisper-model"]),
    runs,
    rest,
    idle,
    build: !f["no-build"] && !f.app && only !== "electron",
    json: f.json,
    keep: !!f.keep,
  };
}

/** The opening lines: when, where and how each side was measured. */
export function header(o: { tool: boolean; commit: string; date: string; host: string; runs: number; rest: number; idle: number; measuredOld: boolean; old: OldFile; graphics: [string, string] }): string[] {
  return [
    `${o.tool ? "Tool at commit" : "Commit"} ${o.commit}, ${o.date}, host ${o.host}, ${o.runs} run(s) ${o.measuredOld ? "per side" : "of the Rust app"}, memory read ${o.rest} s after start, idle CPU over the next ${o.idle} s.`,
    `Graphics: old ${o.graphics[0]}; new ${o.graphics[1]}.${o.measuredOld ? "" : ` Old numbers: ${o.old.source} (${o.old.date}, ${o.old.host}), not measured in this run.`}`,
  ];
}

/** The closing sentences: what the Rust side was and what it cannot do yet. */
export function limits(o: { packageDir?: string; payload: boolean; sized: boolean; appMb: number; parity: string }): string[] {
  const side = o.packageDir
    ? [
        `- The Rust side is the package in ${o.packageDir}, started as it is: its own runtimes, and nothing named for it by this script.`,
        `- Its size on disk is that of this folder (du); lucid-app itself is ${fmt(o.appMb)} MB of it. The parity table is this checkout's, not the package's.`,
      ]
    : [
        `- No Rust package was measured. It ran from a packaged layout made by this script${o.payload ? " with the release's runtimes and whisper-server" : " without the release's runtimes and whisper-server"}. Measure a package with --app.`,
        `- The layout has a list of parts, so lucid-app starts it as a package with its own runtimes: ${o.payload ? "those of the release" : "this script's bun and the host's Python"}, and the checkout's omp.`,
        o.sized ? `- Its size on disk is that of this layout; lucid-app itself is ${fmt(o.appMb)} MB of it.` : `- Without the release's runtimes (--payload) its size on disk cannot be compared; lucid-app itself is ${fmt(o.appMb)} MB.`,
      ];
  return [
    "What the Rust app cannot do yet, so the two sides are not equal:",
    `- Parity table (docs/parity/inventory.md) at this commit: ${o.parity}`,
    "- The engine is still the TypeScript engine.",
    ...side,
    `- At rest the sides do not run the same things: read the processes in --json. The rows after one chat turn are read ${AFTER_TURN_S} s after the answer, in the launch that sent the chat.`,
    "- The chat is sent to the engine directly, not typed into the window, and answered by a stand-in model on loopback.",
    "- The launches have no network: nothing is fetched at start. The speech model was put in place before each launch.",
  ];
}

async function main(): Promise<void> {
  const flags = readFlags(Bun.argv.slice(2));
  if (flags.inner) {
    const result = await inner(JSON.parse(flags.inner) as Spec);
    console.log(MARK + JSON.stringify(result));
    process.exit(0); // ends the namespace and with it every process of the launch
  }
  if (process.platform !== "linux") throw new Error("lean_measure reads /proc and runs on Linux only");
  for (const tool of ["unshare", "ip", "sway", "swaymsg", "du"]) if (!Bun.which(tool)) throw new Error(`${tool} is not on PATH`);
  const { released, payload, runs, rest, idle } = flags;
  const measuresRust = flags.only !== "electron";

  const native = join(repo, "native");
  if (flags.build) {
    console.error("building lucid-app (release) and the engine");
    sh(["cargo", "build", "--release", "--locked", "-p", "lucid-app"], native);
    sh([process.execPath, "run", "compile-lucid"], join(repo, "desktop"));
    sh([process.execPath, "run", "compile-engine"], join(repo, "desktop"));
    // The holder's script looks for its binary in the crate's own target folder.
    sh([process.execPath, "run", "build-holder"], join(repo, "desktop"), { ...process.env, CARGO_TARGET_DIR: undefined });
  }
  const app = !measuresRust ? "" : (flags.app ?? join(JSON.parse(sh(["cargo", "metadata", "--no-deps", "--format-version", "1"], native)).target_directory as string, "release", "lucid-app"));
  if (measuresRust && !existsSync(app)) throw new Error(flags.app ? `no lucid-app at ${app}` : `no release build at ${app}`);

  // On a real disk, not a tmpfs: bytes written are counted there.
  const base = join(homedir(), ".cache", "lucid-lean");
  mkdirSync(base, { recursive: true });
  const work = mkdtempSync(join(base, "run-"));
  // The layout goes when the script ends, however it ends; a failed launch's folder stays for its logs.
  if (!flags.keep) process.on("exit", () => rmSync(join(work, "layout"), { recursive: true, force: true }));
  const model = flags.whisperModel ?? (await whisperModel());
  const layout = measuresRust && !flags.app;

  const sides = [
    ...(released && flags.only !== "rust" ? [{ kind: "electron" as const, exe: join(released, "lucidagentide-desktop"), bunDir: "", env: {} }] : []),
    // A package, the layout too, is started as it is: nothing named for it, no bun on PATH.
    ...(measuresRust ? [{ kind: "rust" as const, exe: layout ? rustLayout(join(work, "layout"), app, payload) : app, bunDir: null, env: {} }] : []),
  ];
  const results = new Map<string, Result[]>();
  // Sides take turns, so a change of the host's load hits both.
  for (let run = 1; run <= runs; run++) {
    for (const side of sides) {
      const got: Result[] = [];
      for (const phase of ["start", "rest"] as const) {
        const load = loadavg()[0]!;
        console.error(`run ${run}/${runs}: ${side.kind}, ${phase} (load ${load.toFixed(1)})`);
        const dir = join(work, `${side.kind}-${run}-${phase}`);
        got.push({ ...(await launch({ ...side, phase, dir, rest, idle, whisperModel: model })), load });
        if (!flags.keep) rmSync(dir, { recursive: true, force: true });
      }
      const [start, resting] = got as [Result, Result];
      // The window and ready times of the first launch count; both launches start from an empty profile.
      const values = addSums({ ...resting.values, ...start.values });
      (results.get(side.kind) ?? results.set(side.kind, []).get(side.kind)!).push({ graphics: resting.graphics, values, processes: resting.processes, afterTurn: start.afterTurn, load: start.load });
      console.error(`  ${side.kind}: ${resting.graphics}, PSS ${values["pss:total"]?.toFixed(0)} MB at rest, ${values.turnPssMB?.toFixed(0)} MB after a chat turn`);
    }
  }

  const git = requireProgram("git"); // P-SEC.SPAWNPATH1 (ADR-0833): by absolute path, never the bare name
  const commit = sh([git, "rev-parse", "--short=10", "HEAD"], repo) + (sh([git, "status", "--porcelain", "--untracked-files=no"], repo) ? " with local changes" : "");
  if (flags.only) {
    writeFileSync(flags.json!, JSON.stringify({ commit, host: hostname(), app: flags.app, released, runs: Object.fromEntries(results) }, null, 2) + "\n");
    if (!flags.keep) rmSync(work, { recursive: true, force: true });
    return;
  }

  // A package's size is its folder's. Without one it is that of the layout this script built, with the
  // release's runtimes, which the layout only links to.
  const appMb = duMb(app);
  const packageDir = flags.app ? dirname(app) : undefined;
  const parts = payload ? ["runtimes", "whisper", "whistle", "addons"].map((p) => join(payload, "resources", p)).filter((p) => existsSync(p)) : [];
  const oldFile = JSON.parse(readFileSync(join(import.meta.dir, "lean_measure_old.json"), "utf8")) as OldFile;
  const version = released ? (JSON.parse(readFileSync(join(released, "resources", "repo", "desktop", "package.json"), "utf8")) as { version: string }).version : "";
  const older = released ? fold(`v${version} released app, measured now`, results.get("electron")!) : oldSide(oldFile);
  if (released) older.values.unpackedMB = spread([duMb(released)]);
  const newer = fold(packageDir ? "Rust app, package" : "Rust app", results.get("rust")!);
  // Without the runtimes the layout is not what a user would install, so no size is put beside the release's.
  if (packageDir) newer.values.unpackedMB = spread([duMb(packageDir)]);
  else if (parts.length) newer.values.unpackedMB = spread([duMb(join(work, "layout")) + duMb(...parts)]);

  const parity = checkInventory(readFileSync(join(repo, "docs", "parity", "inventory.md"), "utf8"), repo).totals;
  const report = [
    ...header({ tool: !!packageDir, commit, date: new Date().toISOString().slice(0, 10), host: hostname(), runs, rest, idle, measuredOld: !!released, old: oldFile, graphics: [older.graphics, newer.graphics] }),
    "Middle of the runs, the spread in brackets. MB is 1024 * 1024 bytes.",
    "",
    renderTable(older, newer),
    "",
    ...limits({ packageDir, payload: !!payload, sized: parts.length > 0, appMb, parity }),
  ].join("\n");
  console.log(report);
  if (flags.json) writeFileSync(flags.json, JSON.stringify({ commit, host: hostname(), app: flags.app, released, older, newer, runs: Object.fromEntries(results) }, null, 2) + "\n");
  if (!flags.keep) rmSync(work, { recursive: true, force: true });
}

if (import.meta.main) await main();
