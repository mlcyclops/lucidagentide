// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/lane_runtime.ts:
//   bun native/crates/lucid-workspace/diff/cases_lane_runtime.ts
// The install is built under a temp dir and named by a RELATIVE path, so the key (a digest of that
// path and of file sizes and times) is the same on every run. Generated on POSIX.

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { desktop, emit, rec } from "./lib.ts";

const { LaneRuntime } = await import(desktop("lane_runtime"));

const top = mkdtempSync(join(tmpdir(), "lwdiff-lane-"));
process.chdir(top);
const R = "Apps/Lucid/resources";

// Nanoseconds that round differently when summed in f64 than in integers.
type Install = { version: string | null; files: Record<string, number>; mtime: number; nanos: number };
const base = ["repo/package.json", "repo/bin/lucid-holder.exe", "repo/bin/lucid-holder", "repo/bin/lucid.exe", "repo/bin/lucid-appcontainer.exe", "repo/bin/lucid-appcontainer", "repo/bin/sub/deep.bin", "repo/binx/kept.txt", "repo/node_modules/.bin/omp.exe", "repo/node_modules/.bin/omp", "repo/harness/omp/security_extension.ts", "repo/a b/c.txt", "mxc/win32-x64/wxc-exec.exe", "mxc/win32-x64/other.exe", "runtimes/bun.exe", "runtimes/bun", "runtimes/uv", "runtimes/python-win32-x64/python.exe", "runtimes/python-linux-x64/bin/python3.12", "runtimes/python-linux-x64/bin/python"];
const installs: Install[] = [
  { version: "2.5.4-beta.4", files: Object.fromEntries(base.map((f, i) => [f, i + 1])), mtime: 1_700_000_000, nanos: 499_999 },
  { version: "1.0 \u00e9\u{1F642}/x+y", files: Object.fromEntries(base.map((f, i) => [f, 100 - i])), mtime: 1_712_345_678, nanos: 123_456_789 },
  { version: null, files: { "repo/bin/lucid.exe": 3, "runtimes/bun": 0 }, mtime: 1, nanos: 999_999_999 },
];

function build(i: Install) {
  rmSync("Apps", { recursive: true, force: true });
  rmSync("data", { recursive: true, force: true });
  for (const [rel, size] of Object.entries(i.files)) {
    mkdirSync(dirname(join(R, rel)), { recursive: true });
    writeFileSync(join(R, rel), "x".repeat(size));
    execFileSync("touch", ["-d", `@${i.mtime}.${String(i.nanos).padStart(9, "0")}`, join(R, rel)]);
  }
  if (i.version !== null) {
    mkdirSync(join(R, "repo/desktop"), { recursive: true });
    writeFileSync(join(R, "repo/desktop/package.json"), JSON.stringify({ version: i.version }));
  }
  mkdirSync(join(R, "runtimes"), { recursive: true });
}

const tree = (dir: string): string[] => readdirSync(dir, { withFileTypes: true }).flatMap((e) => (e.isDirectory() ? tree(join(dir, e.name)).map((c) => `${e.name}/${c}`) : [e.name])).sort();

const venv = (at: string, home: string | null) => {
  mkdirSync(join(at, "bin"), { recursive: true });
  mkdirSync(join(at, "Scripts"), { recursive: true });
  writeFileSync(join(at, "bin/python"), "");
  writeFileSync(join(at, "Scripts/python.exe"), "");
  if (home !== null) writeFileSync(join(at, "pyvenv.cfg"), home);
};
const venvCases = [null, `home = ${R}/runtimes\n`, `home=/usr/bin\r\nx = 1\r\n`, `x\n  home   =   ${R}/runtimes/python   \n`, "nothome = /x\n", `home =\n\n${R}/runtimes\n`, `HOME = ${R}/runtimes\n`];

const cases = [];
for (const [n, install] of installs.entries()) {
  for (const platform of ["win32", "linux"]) {
    build(install);
    const rt = new LaneRuntime({ resources: R, root: "data/lane-runtime", platform, arch: "x64", log: () => {} });
    const dir = await rt.prepare();
    const overlay = dir && tree(dir).includes("lane-python.yml") ? readFileSync(join(dir, "lane-python.yml"), "utf8") : null;
    const maps = [];
    const paths = [`${R}/repo/node_modules/.bin/omp.exe`, `${R.toUpperCase()}/repo/a b/c.txt`, `${R}/repo/bin/lucid.exe`, `${R}//runtimes/`, `${R}/`, R, `${R}x/runtimes`, `${R}/repo/../runtimes`, "/usr/bin", "", "."];
    for (const p of paths) maps.push({ path: p, mapped: rt.mapPath(p, dir) });
    const ownVenv = [];
    for (const [k, home] of venvCases.entries()) {
      const cwd = `data/cwd${k}`;
      mkdirSync(cwd, { recursive: true });
      venv(join(cwd, k % 2 ? "venv" : ".venv"), home);
      const env = { PATH: `${R}/runtimes:/bin::`, PI_CONFIG_FILES: k % 3 === 0 ? "" : "a.yml", CONDA_PREFIX: "", X: `${R}/runtimes/bun` };
      ownVenv.push({ cfg: home, dirName: k % 2 ? "venv" : ".venv", out: rt.map(dir, `${R}/runtimes/bun`, ["-e", `${R}/repo/harness/omp/security_extension.ts`], env, cwd).env });
    }
    cases.push(rec({ install, platform }, { key: rt.key, dir, files: dir ? tree(dir).filter((f) => f !== ".complete") : [], overlay, maps, ownVenv }));
  }
}
process.chdir(tmpdir());
rmSync(top, { recursive: true, force: true });

emit("lane_runtime", { cases });
