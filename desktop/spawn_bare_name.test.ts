// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-SEC.SPAWNPATH1 (ADR-0833): no first-party desktop/ or harness/ source spawns a deny-listed program by its bare
// name. On Windows a bare name is looked up in the child's working folder first, and those folders are ones an
// agent can write, so the planted copy would run outside the sandbox. Every one of these goes through
// desktop/exe_path.ts (system32Exe, powershellExe, systemShell, requireProgram) or gitExe().
//
// Out of scope, by design: tests (they spawn what they assert on), renderer/ (browser code, no process API), and
// build/ + scripts/ (developer tooling run from the repo checkout, never with an agent-writable working folder).

import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const REPO = join(import.meta.dir, "..");
const DENY = String.raw`git|gh|cmd|cmd\.exe|taskkill|taskkill\.exe|powershell|powershell\.exe|reg|reg\.exe|where|where\.exe|wsl|wsl\.exe`;
/** argv[0] positions: a spawn-family call, a Bun.spawn argv/cmd array, a `cmd:` spec field, an argv literal opening
 *  a line or a ternary branch, and a Bun shell template. The name must be the WHOLE string literal. */
const BARE = new RegExp(
  String.raw`(?:(?:\b(?:spawn|spawnSync|execFile|execFileSync|exec|execSync|run|sh|runToText|runChild|runStdout)\(\s*\[?\s*)|(?:Bun\.spawn(?:Sync)?\(\s*(?:\{\s*cmd:\s*)?\[\s*)|(?:\bcmd:\s*\[?\s*)|(?:^\s*\[\s*)|(?:\?\s*\[\s*))["'\x60](?:${DENY})["'\x60]|\$\x60\s*(?:${DENY})\b`,
  "m",
);
const SKIP_DIRS: Record<string, true> = { node_modules: true, renderer: true, build: true, scripts: true, dist: true };

function sources(dir: string, out: string[] = []): string[] {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (e.isDirectory()) { if (!SKIP_DIRS[e.name] && !e.name.startsWith(".")) sources(join(dir, e.name), out); }
    else if (/\.(ts|mts|mjs)$/.test(e.name) && !/\.test\.ts$/.test(e.name)) out.push(join(dir, e.name));
  }
  return out;
}

describe("no bare deny-listed program name at a spawn", () => {
  test("the pattern catches every shape the sweep found (not a vacuous green)", () => {
    for (const line of [
      `const p = Bun.spawn(["gh", ...args], { cwd: repo });`,
      `Bun.spawnSync(["taskkill", "/PID", pid, "/F"]);`,
      `execFileSync("reg", ["query", GPO_KEY, "/s"]);`,
      `spawnSync("reg", ["query", key]);`,
      `const r = Bun.spawnSync({ cmd: ["powershell.exe", "-NoProfile"] });`,
      `return { cmd: "taskkill.exe", args: ["/PID"] };`,
      `const out = exec(["powershell", "-NoProfile"]);`,
      `sh(["netstat", "-ano"]); sh(["powershell", "-NoProfile"]);`,
      `    ["powershell.exe", "-NoProfile", "-Sta"],`,
      `const argv = win ? ["cmd.exe", "/d", "/c", "az"] : ["az"];`,
      `await run("taskkill.exe", args);`,
      "await $`git clone ${url}`;",
    ]) expect(BARE.test(line)).toBe(true);
    for (const line of [
      `Bun.spawn([gitExe(), "status"], { cwd });`,
      `execFileSync(system32Exe("reg.exe"), ["query"]);`,
      `return { cmd: powershellExe(), args };`,
      `d.sweepGate(["git", ...req.args].join(" "), cwd);`, // a display string, not a spawn
      `if (prog === "git") return;`,
      `Bun.spawn(["github-cli-wrapper"]);`,
    ]) expect(BARE.test(line)).toBe(false);
  });

  test("desktop/ and harness/ sources route every one through exe_path", () => {
    const files = [...sources(join(REPO, "desktop")), ...sources(join(REPO, "harness"))];
    expect(files.length).toBeGreaterThan(200);
    const hits: string[] = [];
    for (const f of files) {
      const lines = readFileSync(f, "utf8").split("\n");
      lines.forEach((l, i) => { if (!/^\s*(\/\/|\*)/.test(l) && BARE.test(l)) hits.push(`${relative(REPO, f)}:${i + 1}: ${l.trim()}`); });
    }
    expect(hits).toEqual([]);
  });
});
