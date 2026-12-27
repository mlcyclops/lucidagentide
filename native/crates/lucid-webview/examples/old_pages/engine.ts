// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Old-pages trial: the existing engine over a home folder of its own, with the switch the Rust app sets.

import { copyFileSync, mkdirSync, openSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { buildFakeOmp } from "../../../../../desktop/scripts/demo_fake_omp.ts";

export const HERE = import.meta.dir;
export const REPO = join(HERE, "..", "..", "..", "..", "..");
export const GAME = "deck-guard";
export const GUIDE = "choosing";

/** First-run questions already answered, as for a user who has the app since a while. */
export function seedHome(home: string, extra: Record<string, unknown> = {}): void {
  mkdirSync(join(home, ".omp"), { recursive: true });
  writeFileSync(join(home, ".omp", "lucid-gui.json"), JSON.stringify({
    username: "Trial", email: "trial@example.invalid", userRole: "developer", tourSeen: true, govconCui: false, whatsNewSeen: "99.0.0", theme: "lucid-dark",
    uiPrefs: { "lucid.personalNudged": "1", "lucid.provPromptLater": "1", "lucid.kgw.tour.v1": JSON.stringify({ v: 1, seen: "99.0.0", opens: 1 }), "lucid.suggest.enabled": "0" },
    ...extra,
  }));
}

export function cleanEnv(home: string): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) if (v !== undefined && !/^(LUCID_|PI_|OMP_|FAKE_|XDG_(CONFIG|DATA|CACHE|STATE)_HOME)/i.test(k)) env[k] = v;
  return { ...env, HOME: home, USERPROFILE: home };
}

export interface Engine { url: string; token: string; stop: () => Promise<void> }

export async function startEngine(root: string, port: number, extraEnv: Record<string, string> = {}): Promise<Engine> {
  const home = join(root, "engine-home"), data = join(root, "engine-data"), ws = join(root, "workspace");
  for (const d of [data, ws]) mkdirSync(d, { recursive: true });
  seedHome(home, { workspace: ws });
  const token = Buffer.from(crypto.getRandomValues(new Uint8Array(32))).toString("hex"), nonce = crypto.randomUUID();
  const omp = buildFakeOmp(join(root, "shim"), REPO);
  // The engine's sandbox shows the agent its own folder and the workspace, not the user's bun nor this repository. So
  // the fake agent becomes one file, with a copy of bun beside it. It asks once per session; here in every turn.
  const built = await Bun.build({ entrypoints: [join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts")], target: "bun" });
  const agent = `if (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }\n${(await built.outputs[0]!.text()).replace(/^#!.*\n/, "").replace(/if \(session\.asked\)\s*return true;/, "")}`;
  if (process.platform === "win32") writeFileSync(join(root, "shim", "node_modules", "@oh-my-pi", "pi-coding-agent", "dist", "cli.js"), agent);
  else {
    const bun = join(dirname(omp), "bun");
    copyFileSync(process.execPath, bun);
    writeFileSync(omp, `#!${bun}\n${agent}`);
  }
  // The engine asks git with a limit of 5 seconds. On a Mac `git` is a shim that looks for its real program first, which
  // takes longer in a home it has not seen, so it is asked once here.
  if (process.platform === "darwin") {
    const asked = Date.now();
    const git = Bun.spawnSync(["git", "--version"], { env: cleanEnv(home) as Record<string, string>, stdout: "pipe", stderr: "pipe" });
    console.log(`     first git: ${Date.now() - asked} ms, ${String(git.stdout).trim()} ${String(git.stderr).trim()}`);
  }
  const log = openSync(join(root, "engine.log"), "w");
  const child = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
    cwd: REPO, stdin: "ignore", stdout: log, stderr: log, windowsHide: true,
    env: {
      ...cleanEnv(home), PORT: String(port), LUCID_DATA_ROOT: data, LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"),
      LUCID_OMP_BIN: omp, LUCID_JOB_OS_TASKS: "0", LUCID_BUILD_FLAVOR: "creator", LUCID_COMPANION: "1", ...extraEnv,
      LUCID_MAIN_TOKEN: token, LUCID_ENGINE_NONCE: nonce,
    },
  });
  const url = `http://127.0.0.1:${port}`;
  // An engine that does not answer for two seconds is held by a call that waits: its child processes say which.
  let stalls = 0;
  const watch = setInterval(() => {
    const asked = Date.now();
    const late = setTimeout(() => {
      if (stalls++ >= 3 || process.platform === "win32") return;
      const all = String(Bun.spawnSync(["ps", "-axo", "pid=,ppid=,etime=,command="]).stdout).split("\n").map((l) => /^\s*(\d+)\s+(\d+)\s+(\S+)\s+(.*)$/.exec(l)).filter((m) => m !== null);
      const under = new Set([String(child.pid)]);
      for (let grew = true; grew;) { grew = false; for (const m of all) if (under.has(m[2]!) && !under.has(m[1]!)) { under.add(m[1]!); grew = true; } }
      console.log(`     the engine has not answered for 2 s; below it: ${all.filter((m) => under.has(m[1]!) && m[1] !== String(child.pid)).map((m) => `[${m[3]} ${m[4]!.slice(0, 160)}]`).join(" ") || "nothing"}`);
    }, 2000);
    void fetch(`${url}/api/health`).catch(() => null).then(() => { clearTimeout(late); if (Date.now() - asked > 2000) console.log(`     the engine answered after ${Date.now() - asked} ms`); });
  }, 1000);
  const stop = async (): Promise<void> => { clearInterval(watch); child.kill(); await child.exited; };
  for (const end = Date.now() + 120_000; ; await Bun.sleep(300)) {
    if (child.exitCode !== null || Date.now() > end) { await stop(); throw new Error(`the engine did not start, see ${join(root, "engine.log")}`); }
    const health = await fetch(`${url}/api/health`).then((r) => r.json() as Promise<{ nonce?: string }>).catch(() => null);
    if (health?.nonce === nonce) break;
  }
  return { url, token, stop };
}
