// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_seatbelt_ps.test.ts - P-TUI.1 Addendum 2 U5, withdrawn by Ruling 5: inside the Seatbelt profile
// `lucid tui` runs its omp under (trusted-local caps, harness/launcher/lucid_acp.ts execGated), set-uid /bin/ps stays
// refused (allowing it would mean running it outside the profile), and so does signalling a process the user does
// not own. Real
// sandbox-exec, so macOS only, and only where a Seatbelt profile can be applied (not from inside another sandbox).

import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runTui, type SpawnFn } from "../launcher/lucid_acp.ts";
import { SeatbeltBackend } from "./sandbox_exec.ts";

const backend = new SeatbeltBackend();
const usable = process.platform === "darwin" && backend.available();

/** The Seatbelt profile text `lucid tui` really starts omp under: runTui on the Seatbelt backend, spawn captured. */
async function tuiProfile(ws: string): Promise<string> {
  let args: string[] = [];
  const fn: SpawnFn = (cmd, a) => {
    expect(cmd).toMatch(/sandbox-exec$/);
    args = a;
    return { on(ev: string, cb: (x: unknown) => void) { if (ev === "exit") queueMicrotask(() => cb(0)); } };
  };
  const code = await runTui({ scannerProbe: async () => ({ ok: true }), spawnFn: fn, cwd: ws, env: { LUCID_TUI_ENGINE: "0" }, sandbox: { ok: true, backend, disclosed: false }, proxyStart: async () => null, stderr: () => {} });
  expect(code).toBe(0);
  const at = args.indexOf("-p");
  expect(at).toBeGreaterThanOrEqual(0);
  return args[at + 1]!;
}

/** Run `argv` inside the profile `lucid tui` uses; its exit code. */
async function inProfile(argv: string[]): Promise<{ code: number; out: string }> {
  const ws = mkdtempSync(join(tmpdir(), "lucid-sb-ps-"));
  try {
    const r = Bun.spawnSync(["/usr/bin/sandbox-exec", "-p", await tuiProfile(ws), ...argv], { cwd: ws, stdout: "pipe", stderr: "pipe" });
    return { code: r.exitCode ?? -1, out: r.stdout.toString() + r.stderr.toString() };
  } finally {
    rmSync(ws, { recursive: true, force: true });
  }
}

describe.skipIf(!usable)("U5: lucid tui Seatbelt profile (macOS)", () => {
  test("ps -axo pid is refused (Ruling 5: set-uid /bin/ps could only run outside the profile)", async () => {
    const r = await inProfile(["/bin/ps", "-axo", "pid"]);
    expect(r.code, r.out).not.toBe(0);
    expect(r.out.split("\n").map((l) => l.trim())).not.toContain(String(process.pid));
  });

  test("kill of a process another user owns is still refused", async () => {
    const ps = Bun.spawnSync(["ps", "-axo", "pid=,uid="]).stdout.toString();
    const foreign = ps.split("\n").map((l) => l.trim().split(/\s+/).map(Number)).find(([p, u]) => p! > 1 && u === 0)?.[0];
    expect(foreign).toBeGreaterThan(1);
    expect((await inProfile(["/bin/kill", "-0", String(foreign)])).code).not.toBe(0);
  });
});
