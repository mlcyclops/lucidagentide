// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/tui_unattended.test.ts - P-TUI.1 Addendum 2 U1-U4: `lucid tui` is unattended by default.
// Where the tool-level web gate (ADR-0864, harness/omp/web_read_gate.ts) would wait for a person, the omp that
// `lucid tui` starts gets a deny at once, an audit event, and a reason naming the host and how the owner allows it.
// `--attended` / LUCID_ATTENDED=1 bring the wait back; a host in ~/.omp/lucid-egress.json allowHosts passes either
// way; the GUI master's path (no TUI env) still asks.
//
// Black box: the env is the one runTui hands its omp child (a spawn spy captures it), and the gate is called with
// that env and an omp dialog that would answer. HOME and the audit file are temp, set before any LUCID module loads.

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runTui, type SpawnFn } from "./lucid_acp.ts";
import { NoopBackend } from "../runs/sandbox_exec.ts";
import { ompHeadLength } from "../../desktop/omp_bin.ts";

// The gate runs in a child bun with a temp HOME: Bun's homedir() is fixed at process start, and the egress policy
// reads ~/.omp/lucid-egress.json from it, so the operator's own settings (an allow-all, say) never decide a test.
const HOME = mkdtempSync(join(tmpdir(), "lucid-tui-unattended-"));
const AUDIT = join(HOME, "audit.jsonl");
mkdirSync(join(HOME, ".omp"), { recursive: true });
writeFileSync(join(HOME, ".omp", "lucid-egress.json"), JSON.stringify({ allowHosts: ["allowed.example"] }));
// allow-all is the default posture; these tests are about the hosts allow-all leaves to a person, so it is off here.
writeFileSync(join(HOME, ".omp", "lucid-whitelist.json"), JSON.stringify({ posture: { allowAll: false, allowWebSearch: false } }));
afterAll(() => rmSync(HOME, { recursive: true, force: true }));

const BOUND_MS = 3_000;
const RUNNER = join(HOME, "gate_runner.ts");
// argv: url, answer (yes | never). Prints {result, asked, ms}; result "waited" when the gate did not answer in BOUND_MS.
writeFileSync(RUNNER, `
import { webReadGate } from ${JSON.stringify(join(import.meta.dir, "..", "omp", "web_read_gate.ts"))};
const [url, answer] = process.argv.slice(2);
let asked = 0;
const ctx = { hasUI: true, ui: { confirm: () => { asked++; return answer === "never" ? new Promise<boolean>(() => {}) : Promise.resolve(true); } } };
const t0 = performance.now();
const late = new Promise<"waited">((r) => setTimeout(() => r("waited"), ${BOUND_MS}));
const result = await Promise.race([webReadGate("find", { path: url }, ctx, process.env), late]);
console.log(JSON.stringify({ result: result ?? null, asked, ms: performance.now() - t0 }));
process.exit(0);
`);

/** The env and omp argv runTui gives its child, without an engine (hermetic). */
async function launch(env: Record<string, string>, passthru: string[] = []): Promise<{ env: Record<string, string | undefined>; args: string[] }> {
  let got: { env: Record<string, string | undefined>; args: string[] } | null = null;
  const fn: SpawnFn = (_cmd, args, o) => {
    got = { env: o.env, args: args.slice(ompHeadLength(["omp", ...args], process.platform) - 1) };
    return { on(ev: string, cb: (a: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } };
  };
  const code = await runTui({ scannerProbe: async () => ({ ok: true }), spawnFn: fn, env: { LUCID_TUI_ENGINE: "0", HOME, ...env }, passthru, sandbox: { ok: true, backend: new NoopBackend(), disclosed: true }, stderr: () => {} });
  expect(code).toBe(0);
  return got!;
}

interface GateRun { result: "waited" | null | { block: true; reason: string }; asked: number; ms: number }
/** The gate's verdict in an omp-like process with `env` (plus the temp HOME and audit file); the dialog answers yes or never. */
function gate(url: string, env: Record<string, string | undefined>, answer: "yes" | "never"): GateRun {
  // homedir() reads HOME on POSIX and USERPROFILE on Windows, so both point at the scratch home. The rest of the
  // runner's env is ours minus LUCID_* (Windows needs SystemRoot and friends; a LUCID_* here must not decide a case).
  const base = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^LUCID_/i.test(k)));
  const childEnv: Record<string, string | undefined> = { ...base, ...env, HOME, USERPROFILE: HOME, LUCID_AUDIT_PATH: AUDIT };
  const r = Bun.spawnSync([process.execPath, RUNNER, url, answer], { env: childEnv, stdout: "pipe", stderr: "pipe", timeout: BOUND_MS + 10_000 });
  const line = r.stdout.toString().trim().split("\n").at(-1) ?? "";
  if (!line.startsWith("{")) throw new Error(`gate runner failed (${r.exitCode}): ${r.stderr.toString().slice(-1500)}`);
  return JSON.parse(line) as GateRun;
}
const blockReason = (g: GateRun): string => (g.result && g.result !== "waited" ? g.result.reason : "");

describe("U1/U3: unattended by default", () => {
  test("a host nobody allowed is denied at once, without asking, and the reason names the host and how to allow it", async () => {
    const { env } = await launch({});
    const g = gate("https://blocked.example/page", env, "never");
    expect(g.result).not.toBe("waited");
    expect(g.ms).toBeLessThan(BOUND_MS);
    expect(g.asked).toBe(0);
    expect(g.result && g.result !== "waited" && g.result.block).toBe(true);
    expect(blockReason(g)).toContain("blocked.example");
    expect(blockReason(g)).toMatch(/allowHosts|lucid-egress\.json|lucid-whitelist\.json/);
  });

  test("the deny is an audit event naming the host", async () => {
    const { env } = await launch({});
    gate("https://audited.example/x", env, "never");
    expect(existsSync(AUDIT)).toBe(true);
    expect(readFileSync(AUDIT, "utf8").split("\n").some((l) => l.includes("audited.example"))).toBe(true);
  });

  test("a host in allowHosts passes, unattended, without asking", async () => {
    const { env } = await launch({});
    const g = gate("https://allowed.example/x", env, "never");
    expect(g.result).toBeNull();
    expect(g.asked).toBe(0);
  });
});

describe("U2: --attended / LUCID_ATTENDED=1 bring the wait back", () => {
  test("LUCID_ATTENDED=1: the gate asks the person, and their yes lets the call through", async () => {
    const { env } = await launch({ LUCID_ATTENDED: "1" });
    const g = gate("https://ask.example/x", env, "yes");
    expect(g.result).toBeNull();
    expect(g.asked).toBe(1);
  });

  test("--attended: same, and the flag never reaches omp", async () => {
    const { env, args } = await launch({}, ["--attended", "-p", "hi"]);
    expect(args).not.toContain("--attended");
    expect(args.slice(-2)).toEqual(["-p", "hi"]);
    const g = gate("https://ask.example/y", env, "yes");
    expect(g.result).toBeNull();
    expect(g.asked).toBe(1);
  });

  test("attended and nobody answers: the gate waits (no deny inside the bound)", async () => {
    const { env } = await launch({ LUCID_ATTENDED: "1" });
    const g = gate("https://ask.example/z", env, "never");
    expect(g.result).toBe("waited");
    expect(g.asked).toBe(1);
  });
});

describe("U4: the GUI path is unchanged", () => {
  test("an omp without the TUI's env (the GUI master's) still asks the dialog", () => {
    const g = gate("https://gui.example/x", {}, "yes");
    expect(g.result).toBeNull();
    expect(g.asked).toBe(1);
  });
});
