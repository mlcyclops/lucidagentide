// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-SEC.SPAWNPATH1 (ADR-0833): a tripwire, not a proof. No first-party desktop/, harness/, tools/ or plugins/ source
// names a deny-listed program by its bare name at a spawn's argv[0], or hands one back as a resolver's answer
// (`return "omp"`, `?? "bun"`). On Windows a bare name is looked up in the child's working folder first, and those
// folders are ones an agent can write, so the planted copy would run outside the sandbox. Every one of these goes
// through desktop/exe_path.ts (system32Exe, powershellExe, systemShell, systemTool, requireProgram, programPath,
// absoluteProgram) or gitExe().
//
// What it cannot see: a name held in a variable (`cmd: this.helper`, `spawn(exe)`) is not decidable from the text,
// so those sites are pinned by the resolvers' own tests (AppContainerBackend.exe, omp_bin, acp_client).
//
// Out of scope, by design: tests (they spawn what they assert on), renderer/ (browser code, no process API),
// build/ + scripts/ + DEV_TOOLING below (developer tooling run from the repo checkout, never with an
// agent-writable working folder).

import { describe, expect, test } from "bun:test";
import { readdirSync, readFileSync } from "node:fs";
import { join, relative, sep } from "node:path";

const REPO = join(import.meta.dir, "..");
const NAMES = [
  "git", "gh", "cmd", "taskkill", "powershell", "reg", "where", "wsl", "bun", "omp", "tar", "icacls", "netstat",
  "tasklist", "schtasks", "az", "headroom", "clip", "CheckNetIsolation",
];
const DENY = `(?:${NAMES.join("|")})(?:\\.exe)?`;
/** argv[0] positions (a spawn-family call, a Bun.spawn argv/cmd array, a `cmd:` spec field, an argv literal opening
 *  a line or a ternary branch, a Bun shell template) and resolver answers (`return`, `??`, `||`). The name must be
 *  the WHOLE string literal. */
const BARE = new RegExp(
  String.raw`(?:(?:\b(?:spawn|spawnSync|execFile|execFileSync|exec|execSync|run|sh|runToText|runChild|runStdout)\(\s*\[?\s*)|(?:Bun\.spawn(?:Sync)?\(\s*(?:\{\s*cmd:\s*)?\[\s*)|(?:\bcmd:\s*\[?\s*)|(?:^\s*\[\s*)|(?:\?\s*\[\s*)|(?:\breturn\s+)|(?:\?\?\s*)|(?:\|\|\s*))["'\x60]${DENY}["'\x60]|\$\x60\s*${DENY}\b`,
  "m",
);
const SKIP_DIRS: Record<string, true> = { node_modules: true, renderer: true, build: true, scripts: true, dist: true };
/** Developer tooling run from the repo checkout (ADR-0833's out-of-scope list). */
const DEV_TOOLING = ["tools/netwatch.ts", "tools/typecheck.ts", "tools/ux_pr_gate.ts"];
/** Lines that match a resolver shape but return a setting value, not a program name. */
const NOT_A_SPAWN: Record<string, RegExp> = { "desktop/result_window.ts": /if \(v === "omp"\) return "omp";/ };

function sources(dir: string, out: string[] = []): string[] {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    if (e.isDirectory()) { if (!SKIP_DIRS[e.name] && !e.name.startsWith(".")) sources(join(dir, e.name), out); }
    else if (/\.(ts|mts|mjs)$/.test(e.name) && !/\.test\.ts$/.test(e.name)) out.push(join(dir, e.name));
  }
  return out;
}

describe("no bare deny-listed program name at a spawn", () => {
  test("the pattern catches the shapes the sweep and the review found (not a vacuous green)", () => {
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
      `const r = Bun.spawnSync(["CheckNetIsolation.exe", ...args]);`,
      `const r = Bun.spawnSync(["icacls.exe", path]);`,
      `const child = spawn("bun", args, { env });`,
      `  return "omp";`,
      `return resolveBun() ?? "bun";`,
      `const exe = process.env.BUN || "bun";`,
      `const r = run(["tasklist", "/fo", "csv"]);`,
      `Bun.spawnSync({ cmd: [ "schtasks.exe", "/Query" ] });`,
    ]) expect({ line, hit: BARE.test(line) }).toEqual({ line, hit: true });
    for (const line of [
      `Bun.spawn([gitExe(), "status"], { cwd });`,
      `execFileSync(system32Exe("reg.exe"), ["query"]);`,
      `return { cmd: powershellExe(), args };`,
      `d.sweepGate(["git", ...req.args].join(" "), cwd);`, // a display string, not a spawn
      `if (prog === "git") return;`,
      `Bun.spawn(["github-cli-wrapper"]);`,
      `return "agent (omp)";`,
      `const onPath = programPath("omp");`,
      `const bundled = join(repo, "runtimes", "bun.exe");`,
    ]) expect({ line, hit: BARE.test(line) }).toEqual({ line, hit: false });
  });

  test("desktop/, harness/, tools/ and plugins/ sources route every one through exe_path", () => {
    const files = ["desktop", "harness", "tools", "plugins"].flatMap((d) => sources(join(REPO, d)));
    expect(files.length).toBeGreaterThan(300);
    const hits: string[] = [];
    for (const f of files) {
      const rel = relative(REPO, f).split(sep).join("/");
      if (DEV_TOOLING.includes(rel)) continue;
      const lines = readFileSync(f, "utf8").split("\n");
      lines.forEach((l, i) => {
        if (/^\s*(\/\/|\*)/.test(l) || !BARE.test(l)) return;
        if (NOT_A_SPAWN[rel]?.test(l)) return;
        hits.push(`${rel}:${i + 1}: ${l.trim()}`);
      });
    }
    expect(hits).toEqual([]);
  });
});
