// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/runs/sandbox_seatbelt_ps.test.ts - P-TUI.1 Addendum 2 U5: inside the Seatbelt profile `lucid tui` runs its
// omp under (trusted-local caps, harness/launcher/lucid_acp.ts execGated), listing the user's processes works
// (`ps -axo pid` exited 126 before), while signalling a process the user does not own stays refused. Real
// sandbox-exec, so macOS only, and only where a Seatbelt profile can be applied (not from inside another sandbox).

import { describe, expect, test } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { caps } from "./profiles.ts";
import { SeatbeltBackend, wrapForProfile } from "./sandbox_exec.ts";

const backend = new SeatbeltBackend();
const usable = process.platform === "darwin" && backend.available();

/** Run `argv` inside the profile `lucid tui` uses; its exit code. */
function inProfile(argv: string[]): { code: number; out: string } {
  const ws = mkdtempSync(join(tmpdir(), "lucid-sb-ps-"));
  try {
    const d = wrapForProfile({ argv, caps: caps("trusted-local"), ctx: { workspace: ws }, resolution: { ok: true, backend, disclosed: false } });
    if (d.action === "refuse") throw new Error(`profile refused: ${d.reason}`);
    const r = Bun.spawnSync([d.plan.cmd, ...d.plan.args], { cwd: ws, env: { ...process.env, ...d.plan.env }, stdout: "pipe", stderr: "pipe" });
    return { code: r.exitCode ?? -1, out: r.stdout.toString() + r.stderr.toString() };
  } finally {
    rmSync(ws, { recursive: true, force: true });
  }
}

describe.skipIf(!usable)("U5: lucid tui Seatbelt profile (macOS)", () => {
  test("ps -axo pid exits 0 and lists this test's own process", () => {
    const r = inProfile(["/bin/ps", "-axo", "pid"]);
    expect(r.code, r.out).toBe(0);
    expect(r.out.split("\n").map((l) => l.trim())).toContain(String(process.pid));
  });

  test("kill of a process another user owns is still refused", () => {
    const ps = Bun.spawnSync(["ps", "-axo", "pid=,uid="]).stdout.toString();
    const foreign = ps.split("\n").map((l) => l.trim().split(/\s+/).map(Number)).find(([p, u]) => p! > 1 && u === 0)?.[0];
    expect(foreign).toBeGreaterThan(1);
    expect(inProfile(["/bin/kill", "-0", String(foreign)]).code).not.toBe(0);
  });
});
