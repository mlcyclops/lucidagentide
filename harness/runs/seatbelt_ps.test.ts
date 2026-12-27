// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1 Addendum 2 (ADR-0868, U5 not done): the `lucid tui` Seatbelt profile adds no process rule. /bin/ps is
// set-uid and Seatbelt refuses it inside the profile, signalling another user's process and task_for_pid on it stay
// refused. Runs the real sandbox-exec on macOS; elsewhere only the profile text is checked.

import { describe, expect, test } from "bun:test";
import { caps } from "./profiles.ts";
import { seatbeltProfile } from "./sandbox_exec.ts";

const proxy = { host: "127.0.0.1", httpPort: 1, httpProxyUrl: "http://127.0.0.1:1" };
const profile = seatbeltProfile(caps("trusted-local"), { workspace: "/tmp", proxy });

test("the profile opens no process exec", () => {
  expect(profile).not.toContain("process-exec");
  expect(profile).not.toContain("no-sandbox");
});

describe.skipIf(process.platform !== "darwin")("macOS sandbox-exec", () => {
  const run = (sh: string) => Bun.spawnSync(["sandbox-exec", "-p", profile, "/bin/sh", "-c", sh], { stdout: "pipe", stderr: "pipe" });

  test("ps -axo pid is refused inside the profile", () => {
    expect(run("/bin/ps -axo pid").exitCode).not.toBe(0);
  });

  test("a foreign process can not be signalled or inspected (task_for_pid)", () => {
    if (process.getuid?.() === 0) return; // root may do both anywhere
    expect(run("kill -0 1").exitCode).not.toBe(0);
    expect(run("/usr/bin/vmmap 1 >/dev/null 2>&1").exitCode).not.toBe(0);
  });
});
