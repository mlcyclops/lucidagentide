// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/lucid_acp.test.ts
//
// P-EXT.1 (ADR-0038) — over-tests the security-bearing guarantees of the `lucid acp` launcher:
// it reproduces the EXACT gated command, and it FAIL-CLOSES (never spawns omp) when the gate is
// missing or the scanner sidecar is unreachable. Uses injected probe/spawn so no live sidecar/omp
// is needed — the launcher is structured so the gate can't be bypassed.

import { afterEach, beforeEach, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import {
  APPENDED_POLICY,
  assets,
  buildAcpArgs,
  buildRpcArgs,
  buildTuiArgs,
  main,
  preflight,
  repoRoot,
  resolveOmp,
  resolveScannerEnv,
  runAcp,
  runRelayHost,
  runRpc,
  runTui,
  type SpawnFn,
} from "./lucid_acp.ts";
import { BUILD_POLICY, DELEGATION_POLICY } from "../prompt/assembler.ts";
import { BwrapBackend, NoopBackend, type BackendResolution } from "../runs/sandbox_exec.ts";
import { _resetKbStoreForTest, kbStore, stopKb } from "../../desktop/kb_store.ts";

const okProbe = async () => ({ ok: true });
const deadProbe = async () => ({ ok: false, reason: "scanner sidecar unavailable: exited code=1" });
// P-SANDBOX.1 (ADR-0157): hermetic sandbox resolutions so spawn-shape assertions never depend on the
// HOST platform/PATH (a Linux machine with bwrap installed would otherwise wrap the argv).
const NOOP_SANDBOX: BackendResolution = { ok: true, backend: new NoopBackend(), disclosed: true };
const BWRAP_SANDBOX: BackendResolution = { ok: true, backend: new BwrapBackend(() => true), disclosed: false };
const REFUSED_SANDBOX: BackendResolution = { ok: false, reason: "managed policy requires runtime isolation, but no sandbox backend exists for win32 yet (P-SANDBOX.4)" };

/** A spawn spy that records the call and drives a fake child to the given exit code (or error). */
function spawnSpy(opts: { exit?: number; error?: Error } = {}) {
  const calls: { cmd: string; args: string[]; cwd: string }[] = [];
  const fn: SpawnFn = (cmd, args, o) => {
    calls.push({ cmd, args, cwd: o.cwd });
    return {
      on(ev: "exit" | "error", cb: (a: any) => void) {
        if (ev === "exit" && !opts.error) queueMicrotask(() => cb(opts.exit ?? 0));
        if (ev === "error" && opts.error) queueMicrotask(() => cb(opts.error));
      },
    };
  };
  return { fn, calls };
}

// ── command assembly ────────────────────────────────────────────────────────
test("buildAcpArgs reproduces the exact gated command (gate first, policy last)", () => {
  const a = assets("/repo");
  const args = buildAcpArgs({ gate: a.gate, asksage: a.asksage, acpConfig: a.acpConfig });
  expect(args[0]).toBe("acp");
  expect(args[1]).toBe("-e");
  expect(args[2]).toBe(a.gate); // the security gate is the FIRST -e (mandatory)
  expect(args).toContain(a.asksage);
  expect(args[args.length - 2]).toBe("--append-system-prompt");
  expect(args[args.length - 1]).toBe(APPENDED_POLICY);
  // the ACP overlay (ask off, approval prompts) loads like the desktop's; --isolate omitted by default
  expect(args[args.indexOf("--config") + 1]).toBe(a.acpConfig);
  expect(args).not.toContain("--isolate");
});

test("--isolate adds the isolation overlay; omitted otherwise", () => {
  const a = assets("/repo");
  const withIso = buildAcpArgs({ gate: a.gate, acpConfig: a.acpConfig, isolate: true });
  expect(withIso[withIso.indexOf("--isolate") + 1]).toBe(a.acpConfig);
  const noAsksage = buildAcpArgs({ gate: a.gate });
  expect(noAsksage.filter((x) => x === "-e").length).toBe(1); // gate only when asksage absent
});

test("the Azure Entra ID extension (ADR-0504) rides after asksage in both the ACP and the TUI command", () => {
  const a = assets("/repo");
  expect(a.azureEntra.replace(/\\/g, "/")).toBe("/repo/harness/omp/azure_entra_extension.ts");
  expect(existsSync(join(repoRoot(), "harness", "omp", "azure_entra_extension.ts"))).toBe(true);
  for (const args of [buildAcpArgs({ gate: a.gate, asksage: a.asksage, azureEntra: a.azureEntra }), buildTuiArgs({ gate: a.gate, asksage: a.asksage, azureEntra: a.azureEntra })]) {
    const i = args.indexOf(a.azureEntra);
    expect(args[i - 1]).toBe("-e");
    expect(i).toBeGreaterThan(args.indexOf(a.asksage));
    expect(args.indexOf(a.gate)).toBeLessThan(i); // the gate stays the first -e
  }
});

test("APPENDED_POLICY is byte-identical to acp_backend's DELEGATION+BUILD order (invariant #6)", () => {
  expect(APPENDED_POLICY).toBe(`${DELEGATION_POLICY}\n\n${BUILD_POLICY}`);
  expect(APPENDED_POLICY.indexOf("<delegation>")).toBeLessThan(APPENDED_POLICY.indexOf("<build>"));
});

test("assets resolve under the repo root", () => {
  const a = assets("/repo");
  expect(a.gate.replace(/\\/g, "/")).toBe("/repo/harness/omp/security_extension.ts");
  expect(a.asksage.replace(/\\/g, "/")).toBe("/repo/harness/omp/asksage_extension.ts");
  // host-independent: repoRoot() must point at a real repo (the gate file lives under it). NOT a string
  // match on the folder name — the CI checkout dir is lowercase `lucidagentide`, case-sensitive on Linux.
  expect(existsSync(join(repoRoot(), "harness", "omp", "security_extension.ts"))).toBe(true);
});

test("resolveOmp prefers an existing LUCID_OMP_BIN and never uses a bogus one", () => {
  const dir = mkdtempSync(join(tmpdir(), "omp-"));
  try {
    const fakeOmp = join(dir, "omp");
    writeFileSync(fakeOmp, "#!/bin/sh\n");
    // an existing explicit binary wins over every fallback
    expect(resolveOmp({ LUCID_OMP_BIN: fakeOmp }, dir)).toBe(fakeOmp);
    // a NON-existent LUCID_OMP_BIN is never returned blindly — it falls through to repo/bun/PATH
    // (resolves to a real omp or the bare name, machine-dependent, but never the bogus path)
    const r = resolveOmp({ LUCID_OMP_BIN: join(dir, "nope") }, join(dir, "empty"));
    expect(r).not.toBe(join(dir, "nope"));
    expect(r.length).toBeGreaterThan(0);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("resolveScannerEnv points the scanner at the repo's on-disk sidecar (compiled-launch path)", () => {
  const env: Record<string, string | undefined> = {};
  resolveScannerEnv(env, "/repo");
  expect(env.LUCID_SCANNER_DIR!.replace(/\\/g, "/")).toBe("/repo/scanner-sidecar");
  // an already-valid SCANNER_PYTHON is left as-is (the existing file wins)
  const withPy: Record<string, string | undefined> = { SCANNER_PYTHON: __filename };
  resolveScannerEnv(withPy, "/repo");
  expect(withPy.SCANNER_PYTHON).toBe(__filename);
});

// P-SCANPY.1 (ADR-0366): the standalone launcher had NO bundled-interpreter branch, so a packaged
// install fell through scanner_client.resolvePython() to the bare name `python`. On a box with no
// global `python` (Ubuntu 24.04 ships only python3) the scanner child died on spawn and `lucid check`
// reported "scanner sidecar unreachable: scanner stdin not writable" while a perfectly good bundled
// CPython sat one directory away. Found by running a real packaged arm64 AppImage on a DGX Spark.
test("resolveScannerEnv finds the BUNDLED interpreter in a packaged tree (ADR-0225 air-gap promise)", () => {
  const root = mkdtempSync(join(tmpdir(), "scanpy-"));
  try {
    // The packaged layout: resources/repo and resources/runtimes are SIBLINGS.
    const repo = join(root, "repo");
    const leaf = `python-${process.platform}-${process.arch}`;
    const rel = process.platform === "win32" ? ["python.exe"] : ["bin", "python3"];
    const bundled = join(root, "runtimes", leaf, ...rel);
    mkdirSync(dirname(bundled), { recursive: true });
    writeFileSync(bundled, "");
    mkdirSync(join(repo, "scanner-sidecar"), { recursive: true });

    const env: Record<string, string | undefined> = {};
    resolveScannerEnv(env, repo);
    expect(env.SCANNER_PYTHON).toBe(bundled);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("resolveScannerEnv prefers the bundled interpreter OVER a project venv", () => {
  // Order matters: ADR-0225 bundles CPython so a packaged install never needs a venv, and runtime.ts
  // already resolves bundled-first (findScannerPython). If the venv won here, an air-gapped install
  // with a stale venv would use the stale one, and the two launch paths would disagree.
  const root = mkdtempSync(join(tmpdir(), "scanpy-order-"));
  try {
    const repo = join(root, "repo");
    const leaf = `python-${process.platform}-${process.arch}`;
    const rel = process.platform === "win32" ? ["python.exe"] : ["bin", "python3"];
    const venvRel = process.platform === "win32" ? ["Scripts", "python.exe"] : ["bin", "python"];
    const bundled = join(root, "runtimes", leaf, ...rel);
    const venv = join(repo, "scanner-sidecar", ".venv", ...venvRel);
    for (const p of [bundled, venv]) {
      mkdirSync(dirname(p), { recursive: true });
      writeFileSync(p, "");
    }
    const env: Record<string, string | undefined> = {};
    resolveScannerEnv(env, repo);
    expect(env.SCANNER_PYTHON).toBe(bundled);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

test("resolveScannerEnv still finds a project venv when nothing is bundled (dev checkout)", () => {
  const root = mkdtempSync(join(tmpdir(), "scanpy-venv-"));
  try {
    const venvRel = process.platform === "win32" ? ["Scripts", "python.exe"] : ["bin", "python"];
    const venv = join(root, "scanner-sidecar", ".venv", ...venvRel);
    mkdirSync(dirname(venv), { recursive: true });
    writeFileSync(venv, "");
    const env: Record<string, string | undefined> = {};
    resolveScannerEnv(env, root);
    expect(env.SCANNER_PYTHON).toBe(venv);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});

// ── fail-closed preflight ─────────────────────────────────────────────────────
test("preflight fails closed when the gate extension is missing", async () => {
  const r = await preflight({ gate: "/does/not/exist/security_extension.ts", scannerProbe: okProbe });
  expect(r.ok).toBe(false);
  expect(r.reason).toMatch(/gate extension missing/);
});

test("preflight fails closed when the scanner is unreachable (kill-the-sidecar)", async () => {
  // real gate path exists in this repo; only the scanner is down
  const r = await preflight({ gate: assets().gate, scannerProbe: deadProbe });
  expect(r.ok).toBe(false);
  expect(r.reason).toMatch(/scanner sidecar unreachable/);
});

test("preflight passes when gate present AND scanner reachable", async () => {
  const r = await preflight({ gate: assets().gate, scannerProbe: okProbe });
  expect(r.ok).toBe(true);
});

// ── runAcp: the gate cannot be bypassed ───────────────────────────────────────
test("runAcp NEVER spawns omp when the scanner is down — returns 1, no ungated agent", async () => {
  const spy = spawnSpy({ exit: 0 });
  let errOut = "";
  const code = await runAcp({ scannerProbe: deadProbe, spawnFn: spy.fn, stderr: (s) => (errOut += s) });
  expect(code).toBe(1);
  expect(spy.calls.length).toBe(0); // omp was NOT launched
  expect(errOut).toMatch(/FAIL-CLOSED/);
});

// ── ADR-0724: the browser relay's native host and the side panel's gated RPC session ─────────────────
test("buildRpcArgs is the ACP session's gated argv without `acp`, with the native host's args last", () => {
  const args = buildRpcArgs({ gate: "/r/gate.ts", mcpResultGate: "/r/mcp.ts", acpConfig: "/r/acp.yml", passthru: ["--mode", "rpc", "--resume", "s1"] });
  expect(args.slice(0, 2)).toEqual(["-e", "/r/gate.ts"]); // the gate is first
  expect(args).not.toContain("acp");
  expect(args).toContain("/r/mcp.ts");
  expect(args[args.indexOf("--config") + 1]).toBe("/r/acp.yml");
  expect(args).toContain(APPENDED_POLICY);
  expect(args.slice(-4)).toEqual(["--mode", "rpc", "--resume", "s1"]);
});

test("runRpc FAIL-CLOSED: a dead scanner refuses and never spawns omp", async () => {
  const spy = spawnSpy();
  let errOut = "";
  const code = await runRpc({ passthru: ["--mode", "rpc"], scannerProbe: deadProbe, spawnFn: spy.fn, stderr: (s) => (errOut += s) });
  expect(code).toBe(1);
  expect(spy.calls).toEqual([]);
  expect(errOut).toContain("FAIL-CLOSED");
});

test("runRpc spawns the gated omp in RPC mode in the directory the panel chose", async () => {
  const spy = spawnSpy({ exit: 0 });
  const code = await runRpc({ passthru: ["--mode", "rpc"], scannerProbe: okProbe, spawnFn: spy.fn, cwd: "/panel/dir", env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(code).toBe(0);
  const call = spy.calls[0]!;
  expect(call.args[0]).toBe("-e");
  expect(call.args.some((a) => a.endsWith("security_extension.ts"))).toBe(true);
  expect(call.args.some((a) => a.endsWith("lucid_welcome_extension.ts") || a.endsWith("lucid_theme_extension.ts"))).toBe(false);
  expect(call.args.slice(-2)).toEqual(["--mode", "rpc"]);
  expect(call.cwd).toBe("/panel/dir");
});

test("runRelayHost FAIL-CLOSED: no gate or scanner means Chrome is not served at all", async () => {
  const seen: string[] = [];
  const modules = { declareWorkerHostEntry: () => void seen.push("declare"), runNativeHost: async () => void seen.push("serve") };
  expect(await runRelayHost({ scannerProbe: deadProbe, modules, stderr: () => {} })).toBe(1);
  expect(seen).toEqual([]);
  expect(await runRelayHost({ scannerProbe: okProbe, modules, stderr: () => {} })).toBe(0);
  expect(seen).toEqual(["declare", "serve"]); // the launcher is the worker host BEFORE the host can start a session
});

test("main routes the native host and the panel's RPC session; nothing else changes", async () => {
  const boom = async () => { throw new Error("wrong route"); };
  const rpcCalls: string[][] = [];
  const rpc = async (o: { passthru: string[] }) => { rpcCalls.push(o.passthru); return 5; };
  expect(await main(["browser-relay", "native-host"], {}, { tui: boom, acp: boom, rpc: boom, relayHost: async () => 6 })).toBe(6);
  expect(await main(["--mode", "rpc", "--resume", "s1"], {}, { tui: boom, acp: boom, rpc, relayHost: boom })).toBe(5);
  expect(rpcCalls).toEqual([["--mode", "rpc", "--resume", "s1"]]);
  const tuiArgs: (string[] | undefined)[] = [];
  const tui = async (o?: { passthru?: string[] }) => { tuiArgs.push(o?.passthru); return 0; };
  expect(await main(["--mode", "json", "-p", "hi"], {}, { tui, acp: boom, rpc: boom, relayHost: boom })).toBe(0); // other modes stay the TUI passthru
  expect(await main(["browser-relay", "install"], {}, { tui, acp: boom, rpc: boom, relayHost: boom })).toBe(0);
  expect(tuiArgs).toEqual([["--mode", "json", "-p", "hi"], ["browser-relay", "install"]]);
});

test("runAcp spawns the gated omp when preflight passes, and threads the workspace as cwd", async () => {
  const spy = spawnSpy({ exit: 0 });
  const code = await runAcp({ scannerProbe: okProbe, spawnFn: spy.fn, cwd: "/work/dir", env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(code).toBe(0);
  expect(spy.calls.length).toBe(1);
  const call = spy.calls[0]!;
  expect(call.args[0]).toBe("acp");
  expect(call.args).toContain("-e");
  expect(call.args.some((a) => a.endsWith("security_extension.ts"))).toBe(true); // gate loaded
  expect(call.args[call.args.length - 1]).toBe(APPENDED_POLICY);
  expect(call.cwd).toBe("/work/dir");
});

test("runAcp returns the child's exit code, and 127 on spawn error", async () => {
  const exited = await runAcp({ scannerProbe: okProbe, spawnFn: spawnSpy({ exit: 42 }).fn, env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(exited).toBe(42);
  const errored = await runAcp({ scannerProbe: okProbe, spawnFn: spawnSpy({ error: new Error("ENOENT") }).fn, stderr: () => {}, env: {}, sandbox: NOOP_SANDBOX });
  expect(errored).toBe(127);
});

// -- P-SANDBOX.1 (ADR-0157): the runtime execution boundary at THE spawn --
test("managed require-isolation with no backend FAIL-CLOSES the launch - never an unisolated spawn", async () => {
  const spy = spawnSpy({ exit: 0 });
  let errOut = "";
  const code = await runAcp({ scannerProbe: okProbe, spawnFn: spy.fn, env: {}, sandbox: REFUSED_SANDBOX, stderr: (s) => (errOut += s) });
  expect(code).toBe(1);
  expect(spy.calls.length).toBe(0); // omp was NOT launched
  expect(errOut).toMatch(/FAIL-CLOSED/);
  expect(errOut).toMatch(/runtime isolation/);
});

test("the disclosed passthrough spawns the UNCHANGED argv and prints the loud disclosure line", async () => {
  const spy = spawnSpy({ exit: 0 });
  let errOut = "";
  const code = await runAcp({ scannerProbe: okProbe, spawnFn: spy.fn, cwd: "/work/dir", env: {}, sandbox: NOOP_SANDBOX, stderr: (s) => (errOut += s) });
  expect(code).toBe(0);
  expect(spy.calls[0]!.args[0]).toBe("acp"); // argv identical to the ungated-of-sandbox shape
  expect(errOut).toMatch(/NOT runtime-isolated/);
  expect(errOut).toMatch(/ADR-0157/);
});

test("an isolating backend WRAPS the spawn: cmd becomes bwrap, the omp argv preserved after --", async () => {
  const spy = spawnSpy({ exit: 0 });
  const code = await runAcp({ scannerProbe: okProbe, spawnFn: spy.fn, cwd: "/work/dir", env: {}, sandbox: BWRAP_SANDBOX, stderr: () => {} });
  expect(code).toBe(0);
  const call = spy.calls[0]!;
  expect(call.cmd).toBe("bwrap");
  const sep = call.args.indexOf("--");
  expect(sep).toBeGreaterThan(0);
  expect(call.args[sep + 2]).toBe("acp"); // [omp, "acp", ...] preserved verbatim
  expect(call.args).not.toContain("--unshare-net"); // trusted-local session keeps network (proxy = P-SANDBOX.2)
});

// ── CLI surface ───────────────────────────────────────────────────────────────
test("main: help flags print usage and exit 0 without starting anything", async () => {
  const boom = (async () => {
    throw new Error("must not run");
  }) as never;
  for (const flag of ["-h", "--help", "help"]) {
    expect(await main([flag], {}, { tui: boom, acp: boom })).toBe(0);
  }
});

test("main: bare `lucid` and non-subcommand args default to the gated TUI (ADR-0161)", async () => {
  const seen: (string[] | undefined)[] = [];
  const fakeTui = (async (o?: { passthru?: string[] }) => {
    seen.push(o?.passthru);
    return 0;
  }) as never;
  expect(await main([], {}, { tui: fakeTui })).toBe(0);
  expect(await main(["--model", "haiku", "-p", "hi"], {}, { tui: fakeTui })).toBe(0);
  expect(await main(["explain src/auth.ts"], {}, { tui: fakeTui })).toBe(0); // an initial prompt, not an unknown subcommand
  expect(await main(["tui", "--continue"], {}, { tui: fakeTui })).toBe(0); // explicit alias strips the subcommand
  expect(seen).toEqual([[], ["--model", "haiku", "-p", "hi"], ["explain src/auth.ts"], ["--continue"]]);
});

test("main: `acp` still routes to the ACP runner, never the TUI", async () => {
  const boom = (async () => {
    throw new Error("tui must not run");
  }) as never;
  const fakeAcp = (async (o?: { isolate?: boolean }) => (o?.isolate ? 3 : 4)) as never;
  expect(await main(["acp"], {}, { tui: boom, acp: fakeAcp })).toBe(4);
  expect(await main(["acp", "--isolate"], {}, { tui: boom, acp: fakeAcp })).toBe(3);
});

test("main: `init` scaffolds the .agents framework, never overwrites, and rejects bad input (ADR-0741)", async () => {
  const boom = (async () => {
    throw new Error("no agent may start");
  }) as never;
  const d = mkdtempSync(join(tmpdir(), "lucid-init-"));
  try {
    writeFileSync(join(d, "AGENTS.md"), "mine\n");
    expect(await main(["init", d, "--purpose", "docs"], {}, { tui: boom, acp: boom })).toBe(0);
    expect(existsSync(join(d, ".agents", "skills", "SOURCES.md"))).toBe(true);
    expect(readFileSync(join(d, "AGENTS.md"), "utf8")).toBe("mine\n"); // the user's file survives
    expect(await main(["init", d, "--purpose", "nope"], {}, { tui: boom, acp: boom })).toBe(2);
    expect(await main(["init", d, "--purpose"], {}, { tui: boom, acp: boom })).toBe(2);
    expect(await main(["init", join(d, "missing")], {}, { tui: boom, acp: boom })).toBe(2);
    expect(existsSync(join(d, "missing"))).toBe(false); // a typo never creates a folder
  } finally {
    rmSync(d, { recursive: true, force: true });
  }
});

// ── lucid tui: the gated native terminal UI ──────────────────────────────────
test("buildTuiArgs reproduces the gated command WITHOUT the acp subcommand (gate first, passthru last)", () => {
  const a = assets("/repo");
  const args = buildTuiArgs({ gate: a.gate, asksage: a.asksage, passthru: ["--model", "haiku", "-p", "hi"] });
  expect(args).not.toContain("acp"); // native TUI, not the ACP stdio passthrough
  expect(args[0]).toBe("-e");
  expect(args[1]).toBe(a.gate); // the security gate is the FIRST -e (mandatory)
  expect(args).toContain(a.asksage);
  const p = args.indexOf("--append-system-prompt");
  expect(args[p + 1]).toBe(APPENDED_POLICY);
  expect(args.slice(-4)).toEqual(["--model", "haiku", "-p", "hi"]); // passthru appended verbatim, last
  expect(p + 1).toBeLessThan(args.length - 4); // policy comes BEFORE the passthru
});

test("buildTuiArgs omits asksage when absent and needs no passthru", () => {
  expect(buildTuiArgs({ gate: "/g/gate.ts" })).toEqual(["-e", "/g/gate.ts", "--append-system-prompt", APPENDED_POLICY]);
});

test("runTui NEVER spawns omp when the scanner is down — returns 1, no ungated terminal agent", async () => {
  const spy = spawnSpy({ exit: 0 });
  let errOut = "";
  const code = await runTui({ scannerProbe: deadProbe, spawnFn: spy.fn, stderr: (s) => (errOut += s) });
  expect(code).toBe(1);
  expect(spy.calls.length).toBe(0); // omp was NOT launched
  expect(errOut).toMatch(/FAIL-CLOSED/);
});

test("runTui fail-closes identically under managed require-isolation with no backend", async () => {
  const spy = spawnSpy({ exit: 0 });
  let errOut = "";
  const code = await runTui({ scannerProbe: okProbe, spawnFn: spy.fn, env: {}, sandbox: REFUSED_SANDBOX, stderr: (s) => (errOut += s) });
  expect(code).toBe(1);
  expect(spy.calls.length).toBe(0);
  expect(errOut).toMatch(/FAIL-CLOSED/);
});

test("runTui spawns the gated omp (native TUI, no acp) with passthru + workspace cwd", async () => {
  const spy = spawnSpy({ exit: 0 });
  const code = await runTui({ scannerProbe: okProbe, spawnFn: spy.fn, cwd: "/work/dir", passthru: ["--model", "haiku"], env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(code).toBe(0);
  expect(spy.calls.length).toBe(1);
  const call = spy.calls[0]!;
  expect(call.args).not.toContain("acp");
  expect(call.args[0]).toBe("-e");
  expect(call.args.some((a) => a.endsWith("security_extension.ts"))).toBe(true); // gate loaded
  expect(call.args.some((a) => a.endsWith("mcp_result_gate.ts"))).toBe(true); // MCP result gate loaded too (parity with acp)
  expect(call.args).toContain("--append-system-prompt");
  expect(call.args.slice(-2)).toEqual(["--model", "haiku"]); // passthru threaded through
  expect(call.cwd).toBe("/work/dir");
});

test("runTui returns the child's exit code, and 127 on spawn error", async () => {
  const exited = await runTui({ scannerProbe: okProbe, spawnFn: spawnSpy({ exit: 7 }).fn, env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(exited).toBe(7);
  const errored = await runTui({ scannerProbe: okProbe, spawnFn: spawnSpy({ error: new Error("ENOENT") }).fn, stderr: () => {}, env: {}, sandbox: NOOP_SANDBOX });
  expect(errored).toBe(127);
});

// ── lucid theme: the cosmetic skin -e (P-THEME.1, ADR-0160) ──────────────────
test("buildTuiArgs threads the theme -e AFTER the gate (gate first, policy after the -e block, passthru last)", () => {
  const a = assets("/repo");
  const args = buildTuiArgs({ gate: a.gate, mcpResultGate: a.mcpResultGate, asksage: a.asksage, lucidTheme: a.lucidTheme, passthru: ["-p", "hi"] });
  expect(args[0]).toBe("-e");
  expect(args[1]).toBe(a.gate); // the skin NEVER displaces the mandatory first -e
  const themeIdx = args.indexOf(a.lucidTheme);
  expect(args[themeIdx - 1]).toBe("-e");
  expect(themeIdx).toBeGreaterThan(args.indexOf(a.gate));
  expect(themeIdx).toBeGreaterThan(args.indexOf(a.mcpResultGate));
  expect(themeIdx).toBeLessThan(args.indexOf("--append-system-prompt"));
  expect(args.slice(-2)).toEqual(["-p", "hi"]);
});

test("buildTuiArgs without lucidTheme carries no theme extension (cosmetic = optional, never load-bearing)", () => {
  const a = assets("/repo");
  const args = buildTuiArgs({ gate: a.gate, asksage: a.asksage });
  expect(args.some((x) => x.endsWith("lucid_theme_extension.ts"))).toBe(false);
});

test("assets exposes the theme extension beside the gates", () => {
  // join() emits host separators; the asset path feeds a spawn argv where either form works,
  // so the assertion is separator-agnostic instead of failing on every Windows checkout.
  expect(assets("/repo").lucidTheme.replace(/\\/g, "/")).toBe("/repo/harness/omp/lucid_theme_extension.ts");
});

test("runTui loads the skin -e in the spawned argv (repo asset exists), gate still first", async () => {
  expect(existsSync(assets().lucidTheme)).toBe(true); // the bundled asset ships with the repo
  const spy = spawnSpy({ exit: 0 });
  const code = await runTui({ scannerProbe: okProbe, spawnFn: spy.fn, env: {}, sandbox: NOOP_SANDBOX, stderr: () => {} });
  expect(code).toBe(0);
  const call = spy.calls[0]!;
  expect(call.args[0]).toBe("-e");
  expect(call.args.some((x) => x.endsWith("security_extension.ts"))).toBe(true);
  expect(call.args.some((x) => x.endsWith("lucid_theme_extension.ts"))).toBe(true); // the skin rides along
  expect(call.args.indexOf(call.args.find((x) => x.endsWith("lucid_theme_extension.ts"))!)).toBeGreaterThan(call.args.indexOf(call.args.find((x) => x.endsWith("security_extension.ts"))!));
});

// ── lucid kb: read-only KG viewer routing (P-NVIM.6) ─────────────────────────
test("main: kb list --json routes to the kb handler, never tui/acp", async () => {
  const dir = mkdtempSync(join(tmpdir(), "kb-main-"));
  process.env.LUCID_KB_DB_PATH = join(dir, "kb_graph.duckdb");
  process.env.LUCID_KG_REGISTRY_PATH = join(dir, "kg_registry.json");
  _resetKbStoreForTest();
  const store = await kbStore();
  await store.addPage({ kind: "concept", slug: "probe", title: "Probe page", bodyMd: "x", trustLabel: "untrusted", classification: "U" });

  const origWrite = process.stdout.write;
  const chunks: string[] = [];
  process.stdout.write = (s: string | Uint8Array) => { chunks.push(String(s)); return true; };
  try {
    let tuiCalled = false;
    let acpCalled = false;
    const fakeTui = (async () => { tuiCalled = true; return 0; }) as never;
    const fakeAcp = (async () => { acpCalled = true; return 0; }) as never;
    const code = await main(["kb", "list", "--json"], {}, { tui: fakeTui, acp: fakeAcp });
    expect(code).toBe(0);
    expect(tuiCalled).toBe(false);
    expect(acpCalled).toBe(false);
    const output = chunks.join("");
    let parsed: unknown;
    expect(() => { parsed = JSON.parse(output); }).not.toThrow();
    expect(Array.isArray(parsed)).toBe(true);
  } finally {
    process.stdout.write = origWrite;
    await stopKb();
    delete process.env.LUCID_KB_DB_PATH;
    delete process.env.LUCID_KG_REGISTRY_PATH;
    rmSync(dir, { recursive: true, force: true });
  }
});

// ── lucid welcome: the branded splash -e + startup.quiet overlay (P-BRAND.1, issue #314) ──────────

test("buildTuiArgs threads welcome -e AFTER gate+theme and includes --config quietConfig", () => {
  const a = assets("/repo");
  const args = buildTuiArgs({
    gate: a.gate,
    mcpResultGate: a.mcpResultGate,
    asksage: a.asksage,
    lucidTheme: a.lucidTheme,
    lucidWelcome: a.lucidWelcome,
    quietConfig: a.lucidTuiConfig,
    passthru: ["-p", "hi"],
  });
  // gate is the first -e
  expect(args[1]).toBe(a.gate);
  // welcome index > theme index > gate index (ordering invariant)
  const welcomeIdx = args.indexOf(a.lucidWelcome);
  const themeIdx = args.indexOf(a.lucidTheme);
  const gateIdx = args.indexOf(a.gate);
  expect(welcomeIdx).toBeGreaterThan(themeIdx);
  expect(themeIdx).toBeGreaterThan(gateIdx);
  // --config immediately followed by the quiet overlay
  const configIdx = args.indexOf("--config");
  expect(configIdx).toBeGreaterThan(-1);
  expect(args[configIdx + 1]).toBe(a.lucidTuiConfig);
  // --append-system-prompt present
  expect(args).toContain("--append-system-prompt");
  // passthru comes last
  expect(args.slice(-2)).toEqual(["-p", "hi"]);
});

test("buildTuiArgs WITHOUT lucidWelcome/quietConfig has no --config entry", () => {
  const a = assets("/repo");
  const args = buildTuiArgs({ gate: a.gate, asksage: a.asksage });
  expect(args).not.toContain("--config");
});

test("assets exposes the welcome extension and quiet config", () => {
  const posixy = (p: string): string => p.replace(/\\/g, "/");
  expect(posixy(assets("/repo").lucidWelcome)).toBe("/repo/harness/omp/lucid_welcome_extension.ts");
  expect(posixy(assets("/repo").lucidTuiConfig)).toBe("/repo/harness/omp/lucid_tui.config.yml");
});

test("runTui welcome ON: spawned argv includes welcome -e after theme and --config for quiet overlay", async () => {
  expect(existsSync(assets().lucidWelcome)).toBe(true);
  expect(existsSync(assets().lucidTuiConfig)).toBe(true);
  const spy = spawnSpy({ exit: 0 });
  const code = await runTui({
    scannerProbe: okProbe,
    spawnFn: spy.fn,
    env: {},
    sandbox: NOOP_SANDBOX,
    proxyStart: async () => null,
    stderr: () => {},
  });
  expect(code).toBe(0);
  const spawnArgs = spy.calls[0]!.args;
  // welcome -e present and appears after the theme -e
  const welcomeIdx = spawnArgs.findIndex((x) => x.endsWith("lucid_welcome_extension.ts"));
  const themeIdx = spawnArgs.findIndex((x) => x.endsWith("lucid_theme_extension.ts"));
  expect(welcomeIdx).toBeGreaterThan(-1);
  expect(welcomeIdx).toBeGreaterThan(themeIdx);
  // --config immediately followed by lucid_tui.config.yml
  const configIdx = spawnArgs.indexOf("--config");
  expect(configIdx).toBeGreaterThan(-1);
  expect(spawnArgs[configIdx + 1]).toMatch(/lucid_tui\.config\.yml$/);
});

test("runTui welcome OFF (LUCID_WELCOME=off): no welcome -e, no quiet config, gate still first", async () => {
  const spy = spawnSpy({ exit: 0 });
  const code = await runTui({
    scannerProbe: okProbe,
    spawnFn: spy.fn,
    env: { LUCID_WELCOME: "off" },
    sandbox: NOOP_SANDBOX,
    proxyStart: async () => null,
    stderr: () => {},
  });
  expect(code).toBe(0);
  const spawnArgs = spy.calls[0]!.args;
  // no welcome -e
  expect(spawnArgs.some((x) => x.endsWith("lucid_welcome_extension.ts"))).toBe(false);
  // no --config pointing at the quiet overlay
  const configIdx = spawnArgs.indexOf("--config");
  if (configIdx >= 0) {
    expect(spawnArgs[configIdx + 1]).not.toMatch(/lucid_tui\.config\.yml$/);
  }
  // gate is still the first -e
  expect(spawnArgs[1]).toBe(assets().gate);
});
