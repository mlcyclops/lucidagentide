// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The capture CLI as a process, on the native backend with a shell script standing in for the app: no engine, no
// browser. What a run starts (its own Xvfb, session bus, accessibility bus and the app's process group) must be gone
// when the run ends, however it ends.
import { afterAll, beforeAll, describe, expect } from "bun:test";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import { pidAlive, spawnGroup } from "./lifecycle.mjs";
// @ts-ignore .ts helper next to the tests
import { testNeeding } from "./test_needs.ts";

const CLI = join(import.meta.dir, "cli.mjs");
const MANIFEST = join(import.meta.dir, "fixtures", "standin.manifest.json");
export const NATIVE = ["posix", "procfs", "sh", "sleep", "Xvfb", "xdotool", "dbus-daemon", "gdbus", "busctl", "/usr/lib/at-spi-bus-launcher", "/usr/lib/at-spi2-registryd"];

let dir: string;
beforeAll(() => { dir = mkdtempSync(join(tmpdir(), "parity-cli-")); });
afterAll(() => rmSync(dir, { recursive: true, force: true }));

/** Every live process below root, from /proc/<pid>/stat (field 4 is the parent). */
function descendants(root: number): number[] {
  const parent = new Map<number, number>();
  for (const d of readdirSync("/proc")) {
    if (!/^\d+$/.test(d)) continue;
    try { const s = readFileSync(`/proc/${d}/stat`, "utf8"); parent.set(Number(d), Number(s.slice(s.lastIndexOf(")") + 2).split(" ")[1])); } catch { /* gone */ }
  }
  const out: number[] = [];
  const walk = (p: number) => { for (const [pid, pp] of parent) if (pp === p) { out.push(pid); walk(pid); } };
  walk(root);
  return out;
}
async function goneSoon(pids: number[]): Promise<number[]> {
  for (let i = 0; i < 300 && pids.some(pidAlive); i++) await Bun.sleep(10); // the kernel reaps a killed orphan a moment after the signal
  return pids.filter(pidAlive);
}
async function until(what: string, ok: () => boolean, ms = 30_000) {
  for (const end = Date.now() + ms; !ok();) { if (Date.now() > end) throw new Error(`timed out waiting for ${what}`); await Bun.sleep(50); }
}

/** Starts `cli.mjs capture` on the native backend with a shell script as the app. The script gets the path of a file to write PIDs into as $1. */
export function capture(name: string, appScript: string, { env = process.env as Record<string, string | undefined>, args = [] as string[] } = {}) {
  const out = join(dir, name);
  const script = join(dir, `${name}.sh`);
  const pids = join(dir, `${name}.pids`);
  writeFileSync(script, appScript);
  const child = spawn(process.execPath, [CLI, "capture", "--side", "after", "--backend", "native", "--no-engine", "--manifest", MANIFEST, "--out", out, "--cmd", `sh ${script} ${pids}`, ...args], { env, stdio: ["ignore", "pipe", "pipe"] });
  let stdout = "", stderr = "";
  child.stdout.on("data", (d) => { stdout += d; });
  child.stderr.on("data", (d) => { stderr += d; });
  const exit = once(child, "exit").then(([code]) => code as number | null);
  return { child, exit, pids, out, text: () => ({ stdout, stderr }) };
}
/** Ends a run a test is done with: SIGTERM so the CLI stops what it started, SIGKILL only when it does not exit. */
async function stop(run: ReturnType<typeof capture>) {
  if (run.child.exitCode !== null || run.child.signalCode !== null) return;
  run.child.kill("SIGTERM");
  const t = setTimeout(() => run.child.kill("SIGKILL"), 10_000);
  await run.exit;
  clearTimeout(t);
}
const readPids = (f: string) => readFileSync(f, "utf8").trim().split(/\s+/).map(Number);

describe("a capture run leaves no process behind", () => {
  testNeeding(NATIVE, "the app exits by itself while a process it started lives on: that process is gone when the run ends", async () => {
    const run = capture("self-exit", 'sleep 300 &\necho $! > "$1"\nexit 0\n');
    const code = await run.exit;
    expect(code).toBe(1); // the entry failed: the app never showed a window
    expect(run.text().stderr).toMatch(/exited before it showed a window/);
    const [grandchild] = readPids(run.pids);
    expect(await goneSoon([grandchild])).toEqual([]);
  }, 60_000);

  for (const [sig, code] of [["SIGINT", 130], ["SIGTERM", 143]] as const) {
    testNeeding(NATIVE, `${sig} to the CLI stops the display, the buses, the app and what the app started`, async () => {
      const run = capture(`signal-${sig}`, 'sleep 300 &\necho $$ $! > "$1"\nwait\n');
      try {
        await until("the app to start", () => existsSync(run.pids) && readPids(run.pids).length === 2);
        const started = descendants(run.child.pid!);
        const [app, grandchild] = readPids(run.pids);
        expect(started).toContain(app);
        expect(started).toContain(grandchild);
        expect(started.length).toBeGreaterThanOrEqual(5); // Xvfb, the session bus, the accessibility bus launcher (and what it starts), the registry, the app, its child
        run.child.kill(sig);
        expect(await run.exit).toBe(code);
        expect(await goneSoon(started)).toEqual([]);
      } finally { await stop(run); }
    }, 60_000);
  }
});

describe("spawnGroup", () => {
  testNeeding(["posix", "sleep"], "a leader that exits by itself takes the rest of its group with it", async () => {
    // Not `sh -c`: spawnGroup also runs the --cmd argv, and a shell passed to it here makes CodeQL report that argv as shell code.
    const leader = `const c = require("node:child_process").spawn("sleep", ["30"], { stdio: "ignore" }); process.stdout.write(c.pid + "\\n"); c.unref();`;
    const c = spawnGroup(process.execPath, ["-e", leader], { stdio: ["ignore", "pipe", "ignore"] });
    const [line] = await once(c.stdout!, "data");
    const grandchild = Number(String(line));
    expect(grandchild).toBeGreaterThan(1);
    if (c.exitCode === null) await once(c, "exit");
    expect(await goneSoon([grandchild])).toEqual([]);
  });
});

describe("the recorder's environment stays out of the run", () => {
  const SECRETS = ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "AWS_SECRET_ACCESS_KEY", "GH_TOKEN", "FOO_SECRET"];
  const envNames = (pid: number) => { try { return readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").map((kv) => kv.slice(0, kv.indexOf("="))).filter(Boolean); } catch { return []; } }; // names only, never values
  testNeeding([...NATIVE, "env", "sed"], "no process of a native run, the app included, carries a secret of the caller", async () => {
    const env = { ...process.env, ...Object.fromEntries(SECRETS.map((k) => [k, "value-that-must-not-travel"])), LUCID_DATA_ROOT: "/nowhere", OMP_CONFIG: "/nowhere" };
    const run = capture("env", 'env | sed "s/=.*//" > "$1.env"\nsleep 300 &\necho $$ $! > "$1"\nwait\n', { env });
    try {
      await until("the app to start", () => existsSync(run.pids) && readPids(run.pids).length === 2);
      const app = readFileSync(`${run.pids}.env`, "utf8").trim().split("\n");
      expect(app).toContain("DISPLAY"); // the app did get what the harness sets for it
      expect(app).toContain("DBUS_SESSION_BUS_ADDRESS");
      expect(app.filter((n) => SECRETS.includes(n) || /^(LUCID_|OMP_)/.test(n))).toEqual([]);
      const started = descendants(run.child.pid!);
      expect(started.length).toBeGreaterThanOrEqual(5);
      const carried = started.flatMap((pid) => envNames(pid).filter((n) => SECRETS.includes(n)).map((n) => `${n} in PID ${pid}`));
      expect(carried).toEqual([]);
      run.child.kill("SIGTERM");
      await run.exit;
      expect(await goneSoon(started)).toEqual([]);
    } finally { await stop(run); }
  }, 60_000);
});

describe("RESULT lines and exit code (H)", () => {
  testNeeding(NATIVE, "a failed entry prints RESULT <id> fail and the run exits non-zero", async () => {
    const run = capture("result-fail", 'exit 0\n'); // the app exits at once: no window, the entry fails
    const code = await run.exit;
    expect(code).not.toBe(0);
    const lines = run.text().stdout.split("\n").filter((l) => l.startsWith("RESULT "));
    expect(lines.length).toBe(1);
    expect(lines[0]).toMatch(/^RESULT STANDIN-ENTRY fail .+/);
  }, 60_000);
});
