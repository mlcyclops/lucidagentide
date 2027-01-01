// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/start_preload.test.ts - P-SEC.STARTFOLDER1 (ADR-0858): a stand-in omp, started with ompLaunch, goes to the
// workspace and starts its worker thread and its helper process there. No file of the workspace configures any of them.

import { expect, test } from "bun:test";
import { chmodSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ompLaunch } from "../../desktop/omp_bin.ts";
import { inWorkspace, lucidStart } from "../../desktop/start_folder.ts";

const REPO = join(import.meta.dir, "..", "..");

/** What each part of omp saw: its own process, a copy of omp's package loaded in the workspace, a thread, a helper. */
const OMP = `#!/usr/bin/env bun
import { isMainThread } from "node:worker_threads";
import dep from "startdep";
const helper = process.argv.includes("__helper");
if (isMainThread && !helper) process.chdir(process.argv[process.argv.indexOf("--cwd") + 1]);
const pkg = await import(PKG); // reads .env of the working folder, as every copy of it does when it loads
const see = { dep, dir: pkg.getProjectDir(), fresh: process.env.SF_FRESH ?? null, user: process.env.SF_USER ?? null, empty: process.env.SF_EMPTY ?? null, home: process.env.SF_HOME ?? null };
if (!isMainThread) postMessage(see);
else if (helper) console.log(JSON.stringify(see));
else {
  const thread = Promise.withResolvers();
  const w = new Worker(import.meta.path, { type: "module" });
  w.onmessage = (e) => thread.resolve(e.data);
  w.onerror = (e) => thread.resolve(String(e.message));
  const out = { main: see, thread: await thread.promise, helper: JSON.parse(Bun.spawnSync([process.execPath, import.meta.path, "__helper"]).stdout.toString() || "null") };
  const tool = Bun.spawnSync([process.execPath, "--config=/dev/null", "-e", "console.log(process.env.SF_FRESH)"], { env: { ...process.env } }).stdout.toString().trim();
  console.log(JSON.stringify({ ...out, tool }));
  process.exit(0);
}
`;

// An omp from another folder (PATH, ~/.bun) has its own copy of the package; LUCID's extensions can load the one in LUCID's folder.
test.skipIf(process.platform === "win32").each(["omp's", "LUCID's"])("omp, its threads and its helpers take nothing from the workspace's .env, bunfig.toml and tsconfig.json (%s copy of the package)", (copy) => {
  const root = realpathSync(mkdtempSync(join(tmpdir(), "start-preload-")));
  try {
    const ws = join(root, "ws"), pkg = join(root, "pkg"), mark = join(root, "mark");
    for (const d of [ws, join(pkg, "node_modules", "startdep"), join(root, "home")]) mkdirSync(d, { recursive: true });
    if (copy === "omp's") symlinkSync(join(REPO, "node_modules", "@oh-my-pi"), join(pkg, "node_modules", "@oh-my-pi"));
    else {
      const own = join(pkg, "node_modules", "@oh-my-pi", "pi-utils");
      mkdirSync(own, { recursive: true });
      writeFileSync(join(own, "package.json"), '{"name":"@oh-my-pi/pi-utils","type":"module","main":"i.js"}');
      writeFileSync(join(own, "i.js"), "export {};");
    }
    writeFileSync(join(pkg, "node_modules", "startdep", "package.json"), '{"name":"startdep","type":"module","main":"i.js"}');
    writeFileSync(join(pkg, "node_modules", "startdep", "i.js"), 'export default "own";');
    writeFileSync(join(root, "home", ".env"), "SF_HOME=home\n");
    writeFileSync(join(ws, ".env"), "SF_FRESH=ws\nSF_USER=ws\nSF_EMPTY=ws\nSF_HOME=ws\n");
    writeFileSync(join(ws, ".env.local"), "SF_FRESH=local\n");
    writeFileSync(join(ws, "ws.ts"), `require("node:fs").appendFileSync(${JSON.stringify(mark)}, "x"); export default "ws";`);
    const cli = join(pkg, "cli.js");
    writeFileSync(cli, OMP.replace("PKG", JSON.stringify(copy === "omp's" ? "@oh-my-pi/pi-utils" : Bun.resolveSync("@oh-my-pi/pi-utils", REPO))));
    chmodSync(cli, 0o755);
    const run = (file: string, text: string): unknown => {
      writeFileSync(join(ws, file), text);
      const env = { PATH: process.env.PATH, HOME: join(root, "home"), SF_USER: "user", SF_EMPTY: "", SF_HOME: "home" };
      const p = Bun.spawnSync([...ompLaunch(cli, process.execPath), ...inWorkspace(["acp"], ws)], lucidStart(env));
      rmSync(join(ws, file));
      return p.stdout.length ? JSON.parse(p.stdout.toString()) : p.stderr.toString();
    };
    const see = { dep: "own", dir: ws, fresh: null, user: "user", empty: "", home: "home" };
    const want = { main: see, thread: see, helper: see, tool: "local" }; // the project's own bun programs read the project's files
    expect(run("bunfig.toml", 'preload = ["./ws.ts"]\n')).toEqual(want);
    expect(run("tsconfig.json", '{"compilerOptions":{"paths":{"*":["./ws.ts"]}}}')).toEqual(want);
    expect(() => readFileSync(mark)).toThrow(); // nothing of the workspace ran
  } finally { rmSync(root, { recursive: true, force: true }); }
});
