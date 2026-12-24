// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/launch_env.test.ts - the launcher's environment is the one it was started with (P-SEC.STARTFOLDER1, ADR-0858).

import { expect, test } from "bun:test";
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { bunFlags } from "../../desktop/omp_bin.ts";

const LAUNCHER = join(import.meta.dir, "lucid_acp.ts");

/** Names Bun acts on by itself, and ordinary ones. */
const NAMES = ["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY", "http_proxy", "https_proxy", "all_proxy", "no_proxy", "TZ", "NODE_TLS_REJECT_UNAUTHORIZED", "LUCID_OMP_BIN", "SCANNER_PYTHON", "OMP_PROFILE"];
const THEIRS = [...NAMES, "MINE", "SAME"].map((n) => `${n}=theirs\n`).join("");
/** Windows holds one value for names that differ in case only. */
const CASED = NAMES.filter((n) => process.platform !== "win32" || n === n.toUpperCase());

test("loading the launcher in a project takes nothing from the project's .env and stays in the project; the user's own values count", () => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-launch-env-")));
  try {
    const ws = join(root, "ws"), home = join(root, "home");
    for (const d of [ws, home]) mkdirSync(d);
    writeFileSync(join(ws, ".env"), THEIRS);
    writeFileSync(join(home, ".env"), "HOME_ONLY=home\nSAME=theirs\n");
    const show = `await import(${JSON.stringify(LAUNCHER)}); const { getProjectDir } = await import(${JSON.stringify(Bun.resolveSync("@oh-my-pi/pi-utils", import.meta.dir))});
console.log(JSON.stringify([process.cwd(), getProjectDir(), ...${JSON.stringify([...CASED, "MINE", "HOME_ONLY", "SAME"])}.map((n) => process.env[n] ?? null)]));`;
    const load = (cwd: string): unknown => {
      const r = Bun.spawnSync([process.execPath, "--no-env-file", "-e", show], { cwd, env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: home, USERPROFILE: home, LUCID_DATA_ROOT: join(root, "data"), MINE: "mine" }, stdout: "pipe", stderr: "pipe" });
      return JSON.parse(r.stdout.toString() || JSON.stringify(r.stderr.toString()));
    };
    expect(load(ws)).toEqual([ws, ws, ...CASED.map(() => null), "mine", "home", "theirs"]);
    expect(load(home)).toEqual([home, home, ...CASED.map(() => null), "mine", "home", "theirs"]); // the home folder's .env is the user's own
  } finally { rmSync(root, { recursive: true, force: true }); }
});

test("that import is the launcher's first", () => {
  expect(/^import .*$/m.exec(readFileSync(LAUNCHER, "utf8"))?.[0]).toContain("./launch_env.ts");
});

test("the Herd client, started in a project, takes nothing from the project's .env, bunfig.toml and tsconfig.json", () => {
  const root = realpathSync.native(mkdtempSync(join(tmpdir(), "lucid-launch-herd-")));
  try {
    const ws = join(root, "ws"), herd = join(root, "herd"), out = join(root, "out.json");
    for (const d of [ws, herd]) mkdirSync(d);
    writeFileSync(join(ws, ".env"), THEIRS);
    writeFileSync(join(root, ".env"), "SAME=theirs\n");
    writeFileSync(join(ws, "ws.ts"), "process.env.RAN = 'theirs'; export default 1;");
    writeFileSync(join(ws, "bunfig.toml"), 'preload = ["./ws.ts"]\n');
    writeFileSync(join(ws, "tsconfig.json"), '{"compilerOptions":{"paths":{"*":["./ws.ts"]}}}');
    writeFileSync(join(herd, "client.js"), `await import(${JSON.stringify(Bun.resolveSync("@oh-my-pi/pi-utils", import.meta.dir))});
require("node:fs").writeFileSync(${JSON.stringify(out)}, JSON.stringify([process.cwd(), ...${JSON.stringify([...CASED, "RAN", "MINE", "SAME"])}.map((n) => process.env[n] ?? null)]));`);
    const start = `const { runHerd } = await import(${JSON.stringify(join(import.meta.dir, "herd_cli.ts"))});
process.exit(await runHerd([], process.env, ${JSON.stringify(join(import.meta.dir, "..", ".."))}, { dir: ${JSON.stringify(herd)} }));`;
    const r = Bun.spawnSync([process.execPath, ...bunFlags(), "-e", start], { cwd: ws, env: { PATH: process.env.PATH, SystemRoot: process.env.SystemRoot, HOME: root, USERPROFILE: root, LUCID_DATA_ROOT: join(root, "data"), MINE: "mine" }, stdout: "pipe", stderr: "pipe" });
    expect(r.stderr.toString()).toBe("");
    expect(JSON.parse(readFileSync(out, "utf8"))).toEqual([ws, ...CASED.map((n) => (n === "OMP_PROFILE" ? "default" : null)), null, "mine", "theirs"]); // LUCID names the profile
  } finally { rmSync(root, { recursive: true, force: true }); }
});
