// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1 Addendum 2 (ADR-0868): the `lucid tui` Seatbelt profile lets the agent list processes with /bin/ps, and
// nothing more: signalling another user's process and task_for_pid on it stay refused, and the desktop's profile
// (no processList) is unchanged. Runs the real sandbox-exec on macOS; elsewhere only the profile text is checked.

import { describe, expect, test } from "bun:test";
import { caps } from "./profiles.ts";
import { seatbeltProfile } from "./sandbox_exec.ts";

const RULE = '(allow process-exec (literal "/bin/ps") (with no-sandbox))';
const proxy = { host: "127.0.0.1", httpPort: 1, httpProxyUrl: "http://127.0.0.1:1" };
const tui = seatbeltProfile(caps("trusted-local"), { workspace: "/tmp", proxy, processList: true });
const desktop = seatbeltProfile(caps("trusted-local"), { workspace: "/tmp", proxy });

test("the rule is on the tui profile only, exactly once", () => {
  expect(tui.split("\n").filter((l) => l === RULE)).toHaveLength(1);
  expect(desktop).not.toContain("process-exec");
  expect(tui.replace(`\n${RULE}`, "")).toBe(desktop);
});

describe.skipIf(process.platform !== "darwin")("macOS sandbox-exec", () => {
  const run = (profile: string, sh: string) => Bun.spawnSync(["sandbox-exec", "-p", profile, "/bin/sh", "-c", sh], { stdout: "pipe", stderr: "pipe" });

  test("ps -axo pid exits 0 inside the tui profile, and not inside the desktop one", () => {
    const r = run(tui, "/bin/ps -axo pid");
    expect(r.exitCode).toBe(0);
    expect(r.stdout.toString()).toMatch(/^\s*PID\n\s*1\n/);
    expect(run(desktop, "/bin/ps -axo pid").exitCode).not.toBe(0);
  });

  test("a foreign process can still not be signalled or inspected (task_for_pid)", () => {
    if (process.getuid?.() === 0) return; // root may do both anywhere
    expect(run(tui, "kill -0 1").exitCode).not.toBe(0);
    expect(run(tui, "/usr/bin/vmmap 1 >/dev/null 2>&1").exitCode).not.toBe(0);
  });

  test("no other set-uid binary is opened by the rule", () => {
    expect(run(tui, "/usr/bin/top -l 1 -n 1 >/dev/null 2>&1").exitCode).not.toBe(0);
  });
});
