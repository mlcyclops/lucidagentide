// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// What a test of the capture harness needs from the machine besides bun: external tools it (or the code it calls)
// shells out to, and operating system features. A test whose needs are not met is skipped, and its name says which
// need is missing, so the suite is green on Windows, macOS and a bare CI image and still runs everything on a capture host.
//   testNeeding(["ffmpeg", "fc-match"], "draws the box", async () => { ... });
// A need is a tool name looked up on the PATH, an absolute path that must exist, or one of the features below.
import { test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const features: Record<string, () => boolean> = {
  // Windows refuses symlinks without a privilege; the index lock and Chromium's profile lock are symlinks.
  symlinks: () => {
    const d = mkdtempSync(join(tmpdir(), "parity-needs-"));
    try { symlinkSync("target", join(d, "link")); return true; } catch { return false; } finally { rmSync(d, { recursive: true, force: true }); }
  },
  // /proc/<pid>/cmdline and /proc/<pid>/stat: Linux only.
  procfs: () => existsSync("/proc/self/cmdline"),
  // kill(-pgid), detached process groups, POSIX signals and "#!" scripts.
  posix: () => process.platform !== "win32",
};

const known = new Map<string, boolean>();
function met(need: string): boolean {
  let ok = known.get(need);
  if (ok === undefined) {
    ok = features[need] ? features[need]() : /[\\/]/.test(need) ? existsSync(need) : !!Bun.which(need);
    known.set(need, ok);
  }
  return ok;
}

/** The needs that are not met on this machine, by name. */
export function missing(needs: string[]): string[] {
  return needs.filter((n) => !met(n));
}

/** bun's test(), skipped with the missing needs in its name when any is not met. */
export function testNeeding(needs: string[], name: string, fn: () => void | Promise<unknown>, timeout?: number): void {
  const m = missing(needs);
  if (m.length) {
    console.warn(`skipped, needs ${m.join(", ")}: ${name}`); // bun hides the names of skipped tests in its short output
    test.skip(`${name} [skipped: needs ${m.join(", ")}]`, fn);
  }
  else test(name, fn, timeout);
}
