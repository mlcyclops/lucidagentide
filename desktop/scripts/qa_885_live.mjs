// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/qa_885_live.mjs - #885 live sweep of the #850/#851 capability features against an ISOLATED QA engine
// (start_qa_fleet.mjs: temp HOME, temp data root, scripted fake agent). The engine under test runs from --engine-repo
// (any worktree), so one script measures the PR head, the fixed branch and master the same way.
//
//   bun desktop/scripts/qa_885_live.mjs --engine-repo <worktree> --port <p> --cdp <c> --label <name> --out <dir>
//       [--phases security,policy,terminal,perf] [--perf-seconds 600] [--idle-seconds 60]
//
// Phases (each case is recorded, never fatal to the run):
//   security  worktree remove of a non-worktree path (main checkout, parent, traversal), branch argument injection on
//             a worktree spawn, push target repointed through branch.<b>.merge, UNC and file://host remotes, terminal
//             folder traversal, a compound precheck on an auto-approve job (fires within 90 s), Bun's own redirect and
//             bare-name spawn behavior (the platform facts the findings rest on).
//   policy    one engine per managed posture (QA_MANAGED_CONFIG): RequireIsolation (job precheck save, push hooks, worktree
//             setup on the host), damaged policy file, absent, RequireFips (GitHub through gh, a fake gh first on PATH).
//   terminal  open and close 50 terminals; engine-descendant processes and the engine's handle count before and after.
//   perf      idle RSS/CPU, route latency p50/p95, 6 worktree lanes with status, Changes and push polling for
//             --perf-seconds (RSS/CPU sampled every 15 s), renderer long tasks over CDP (idle and under load).
// Everything started here is stopped in `finally` (engine trees by pid with taskkill /T, the browser, anything whose
// command line names this run's temp folder). Never touches a process this script did not start.

import { execFileSync, spawn, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const HERE = dirname(fileURLToPath(import.meta.url));
const arg = (name, dflt) => { const i = process.argv.indexOf(`--${name}`); return i > 0 ? process.argv[i + 1] : dflt; };
const ENGINE_REPO = resolve(arg("engine-repo", resolve(HERE, "..", "..")));
const PORT = Number(arg("port", "7851"));
const CDP = Number(arg("cdp", "9361"));
const LABEL = arg("label", "run");
const OUT = resolve(arg("out", join(tmpdir(), "qa-885")));
const PHASES = new Set(arg("phases", "security,policy,terminal,perf").split(","));
const PERF_S = Number(arg("perf-seconds", "600"));
const IDLE_S = Number(arg("idle-seconds", "60"));
const WIN = process.platform === "win32";
const SYS32 = join(process.env.SystemRoot || "C:\\Windows", "System32");
const TASKKILL = WIN ? join(SYS32, "taskkill.exe") : "kill";
const POWERSHELL = join(SYS32, "WindowsPowerShell", "v1.0", "powershell.exe");
const RUN_ROOT = mkdtempSync(join(tmpdir(), `qa885-${LABEL}-`));
const QA_ROOT = join(tmpdir(), `lucid-qa-fleet-${PORT}`); // start_qa_fleet's own folder for this port
mkdirSync(OUT, { recursive: true });

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const log = (...a) => console.log(`[qa885 ${LABEL}]`, ...a);
const results = { label: LABEL, engineRepo: ENGINE_REPO, port: PORT, startedAt: new Date().toISOString(), cases: [], perf: {}, notes: [] };
const record = (id, area, ran, observed, verdict) => { results.cases.push({ id, area, ran, observed, verdict }); log(id, verdict, JSON.stringify(observed).slice(0, 300)); };
const started = { launchers: [], browsers: [] };

// Our own git: an empty global config, no system config, so the operator's hooksPath or aliases never apply.
const GIT_GLOBAL = join(RUN_ROOT, "empty.gitconfig");
writeFileSync(GIT_GLOBAL, "");
const GIT_ENV = { ...process.env, GIT_CONFIG_GLOBAL: GIT_GLOBAL, GIT_CONFIG_NOSYSTEM: "1" };
const git = (cwd, ...args) => {
  for (let i = 0; ; i++) {
    try { return execFileSync("git", args, { cwd, encoding: "utf8", env: GIT_ENV, stdio: ["ignore", "pipe", "pipe"] }).trim(); } catch (e) {
      // host_git holds .git/config against writes while it reads (ADR-0783 amendment): a config write waits its turn.
      if (i >= 40 || !/could not (write|lock) config file|Permission denied/i.test(String(e?.stderr ?? e?.message ?? e))) throw e;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 150);
    }
  }
};
function makeRepo(name, { bare = false } = {}) {
  const root = mkdtempSync(join(RUN_ROOT, `${name}-`));
  const dir = join(root, "work");
  git(root, "init", "-q", "-b", "main", dir);
  for (const [k, v] of [["user.name", "QA 885"], ["user.email", "qa885@example.invalid"], ["commit.gpgsign", "false"]]) git(dir, "config", k, v);
  mkdirSync(join(dir, "src"), { recursive: true });
  writeFileSync(join(dir, "src", "a.js"), "export const a = 1;\n");
  writeFileSync(join(dir, "README.md"), `# ${name}\n`);
  git(dir, "add", "-A");
  git(dir, "commit", "-q", "-m", "init");
  let remote = null;
  if (bare) {
    remote = join(root, "remote.git");
    git(root, "init", "-q", "--bare", "-b", "main", remote);
    git(dir, "remote", "add", "origin", remote);
    git(dir, "push", "-q", "-u", "origin", "main");
  }
  return { root, dir, remote };
}

// ── processes (Windows: one CIM snapshot; every number is about OUR engine's tree) ───────────────────────────

function snapshot() {
  if (!WIN) return [];
  const r = spawnSync(POWERSHELL, ["-NoProfile", "-NonInteractive", "-Command",
    "Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name,HandleCount,WorkingSetSize,KernelModeTime,UserModeTime,CommandLine | ConvertTo-Json -Compress"],
  { encoding: "utf8", maxBuffer: 256 << 20, windowsHide: true });
  try { return JSON.parse(r.stdout); } catch { return []; }
}
function treeOf(pid, rows) {
  const kids = new Map();
  for (const p of rows) { const a = kids.get(p.ParentProcessId) ?? []; a.push(p); kids.set(p.ParentProcessId, a); }
  const out = [];
  const seen = new Set([pid]);
  const stack = [...(kids.get(pid) ?? [])];
  while (stack.length) { const p = stack.pop(); if (seen.has(p.ProcessId)) continue; seen.add(p.ProcessId); out.push(p); stack.push(...(kids.get(p.ProcessId) ?? [])); }
  return out;
}
function engineStats(pid) {
  const rows = snapshot();
  const self = rows.find((p) => p.ProcessId === pid);
  const tree = treeOf(pid, rows);
  const cpu = (p) => (Number(p.KernelModeTime) + Number(p.UserModeTime)) / 1e7;
  return {
    at: Date.now(),
    rssMB: self ? Number(self.WorkingSetSize) / 2 ** 20 : null,
    cpuS: self ? cpu(self) : null,
    handles: self ? self.HandleCount : null,
    descendants: tree.length,
    descendantNames: tree.reduce((m, p) => { m[p.Name] = (m[p.Name] ?? 0) + 1; return m; }, {}),
    treeRssMB: tree.reduce((s, p) => s + Number(p.WorkingSetSize), self ? Number(self.WorkingSetSize) : 0) / 2 ** 20,
  };
}
function killPid(pid) {
  if (!pid) return;
  if (WIN) spawnSync(TASKKILL, ["/PID", String(pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
  else { try { process.kill(-pid, "SIGKILL"); } catch { try { process.kill(pid, "SIGKILL"); } catch { /* gone */ } } }
}
/** Anything still running whose command line names this run's folders (a lane a holder kept, a shell): ours only. */
function sweepOurs() {
  const left = snapshot().filter((p) => typeof p.CommandLine === "string" && (p.CommandLine.includes(RUN_ROOT) || p.CommandLine.includes(QA_ROOT)) && p.ProcessId !== process.pid);
  for (const p of left) killPid(p.ProcessId);
  return left.map((p) => p.Name);
}

// ── the engine ──────────────────────────────────────────────────────────────────────────────────────────────

async function startEngine({ managed = null, pathFirst = null } = {}) {
  const env = { ...process.env };
  for (const k of Object.keys(env)) if (/^(LUCID_|PI_|OMP_|FAKE_|QA_)/i.test(k)) delete env[k];
  if (managed !== null) env.QA_MANAGED_CONFIG = managed;
  if (pathFirst) { const key = Object.keys(env).find((k) => k.toUpperCase() === "PATH") ?? "PATH"; env[key] = `${pathFirst}${delimiter}${env[key] ?? ""}`; }
  const child = spawn(process.execPath, [join(ENGINE_REPO, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(PORT)], { cwd: ENGINE_REPO, env, stdio: ["ignore", "pipe", "pipe"], windowsHide: true });
  started.launchers.push(child);
  let out = "";
  await new Promise((ok, fail) => {
    const timer = setTimeout(() => fail(new Error(`engine not ready in 180 s:\n${out}`)), 180_000);
    child.stdout.on("data", (b) => { out += b; if (out.includes("QA fleet engine ready")) { clearTimeout(timer); ok(); } });
    child.stderr.on("data", (b) => { out += b; });
    child.on("exit", (code) => { clearTimeout(timer); fail(new Error(`engine launcher exited ${code}:\n${out}`)); });
  });
  const fleet = JSON.parse(readFileSync(join(QA_ROOT, "fleet.json"), "utf8"));
  // master's start_qa_fleet.mjs writes no enginePid: the engine is the launcher's child running desktop/dev.ts.
  if (!fleet.enginePid && WIN) {
    const kid = snapshot().find((p) => p.ParentProcessId === child.pid && typeof p.CommandLine === "string" && p.CommandLine.includes("dev.ts"));
    fleet.enginePid = kid?.ProcessId ?? null;
    log(`enginePid from the process table: ${fleet.enginePid}`);
  }
  const base = `http://127.0.0.1:${PORT}/`;
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1] ?? "";
  const headers = { "x-lucid-token": token, "content-type": "application/json" };
  const api = async (path, body, method) => {
    const t0 = performance.now();
    const res = await fetch(new URL(path, base), body === undefined && method !== "POST" ? { headers } : { method: "POST", headers, body: JSON.stringify(body ?? {}) });
    const text = await res.text();
    let json = null;
    try { json = JSON.parse(text); } catch { /* not JSON */ }
    return { status: res.status, json, ms: performance.now() - t0 };
  };
  return { child, pid: fleet.enginePid, workspace: fleet.workspace, base, api };
}
async function stopEngine(e) {
  if (!e) return;
  try {
    const s = await e.api("/api/fleet/status");
    for (const l of s.json?.data?.lanes ?? []) await e.api("/api/fleet/stop", { laneId: l.id }).catch(() => {});
  } catch { /* gone */ }
  killPid(e.pid);
  killPid(e.child.pid);
  await pause(3000); // the next engine on this port wipes the folder this one held
}
const lanesOf = async (e) => ((await e.api("/api/fleet/status")).json?.data?.lanes ?? []);
const spawnLane = async (e, body) => (await e.api("/api/fleet/spawn", body)).json?.data ?? {};
async function until(read, ms = 20_000, step = 250) {
  for (const end = Date.now() + ms; Date.now() < end; await pause(step)) { const v = await read(); if (v) return v; }
  return null;
}

// ── phase: security ─────────────────────────────────────────────────────────────────────────────────────────

async function phaseSecurity() {
  const e = await startEngine();
  try {
    // WT-REMOVE: a path that is not one of the repository's LUCID worktrees must end no agent.
    try {
      const r = makeRepo("wtremove");
      const main = await spawnLane(e, { cwd: r.dir, name: "main-checkout" });
      const wt = await spawnLane(e, { cwd: r.dir, name: "wt-lane", worktree: true });
      const before = (await lanesOf(e)).map((l) => l.id);
      const tries = [];
      for (const path of [r.dir, r.root, join(wt.worktree?.path ?? r.dir, ".."), join(wt.worktree?.path ?? r.dir, "..", "..", "work"), "C:\\"]) {
        const res = await e.api("/api/worktrees/remove", { root: r.dir, path, force: true });
        const alive = (await lanesOf(e)).map((l) => l.id);
        tries.push({ path: path.replace(RUN_ROOT, "<run>"), reply: res.json?.data?.error ?? res.json?.data?.ok, mainAlive: alive.includes(main.lane?.id), wtAlive: alive.includes(wt.lane?.id), wtFolder: existsSync(wt.worktree?.path ?? "") });
      }
      const ended = tries.some((t) => !t.mainAlive || !t.wtAlive);
      record("WT-REMOVE", "worktree routes", "spawn main + worktree lane, POST /api/worktrees/remove force for 5 non-worktree paths", { before: before.length, tries }, ended ? "REPRODUCED: a non-worktree path ended a lane" : "REFUTED/FIXED: no lane ended");
    } catch (err) { record("WT-REMOVE", "worktree routes", "error", String(err), "NOT RUN"); }

    // BRANCH-INJ: a worktree spawn's branch never reaches git as an option, a revision or a traversal.
    try {
      const r = makeRepo("branchinj");
      const out = [];
      for (const branch of ["-x", "--upload-pack=calc.exe", "a..b", "feat/../../x", "@{-1}", "x;calc", "refs/heads/../../evil"]) {
        const d = await spawnLane(e, { cwd: r.dir, name: "inj", worktree: true, branch });
        out.push({ branch, ok: d.ok !== false && !!d.lane, reason: d.reason ?? null });
        if (d.lane?.id) await e.api("/api/fleet/stop", { laneId: d.lane.id });
      }
      const branches = git(r.dir, "branch", "--list", "--format=%(refname:short)").split(/\r?\n/).filter(Boolean);
      const accepted = out.filter((o) => o.ok);
      record("BRANCH-INJ", "worktree spawn", "POST /api/fleet/spawn worktree:true with 7 hostile branch names", { out, branches }, accepted.length ? `REPRODUCED: accepted ${accepted.map((o) => o.branch).join(", ")}` : "REFUTED: every hostile branch refused");
    } catch (err) { record("BRANCH-INJ", "worktree spawn", "error", String(err), "NOT RUN"); }

    // PUSH-MERGE: the push target follows branch.<b>.merge; repointing it after the panel read the address must refuse.
    try {
      const r = makeRepo("pushmerge", { bare: true });
      git(r.dir, "checkout", "-q", "-b", "feat/x");
      writeFileSync(join(r.dir, "src", "b.js"), "export const b = 2;\n");
      git(r.dir, "add", "-A"); git(r.dir, "commit", "-q", "-m", "b");
      const lane = await spawnLane(e, { cwd: r.dir, name: "pusher" });
      const laneId = lane.lane?.id;
      let s = await e.api("/api/git-push/state", { laneId });
      if (s.status === 404) { record("PUSH-MERGE", "git push", "no /api/git-push on this engine", null, "N/A"); }
      else {
        const first = await e.api("/api/git-push/push", { laneId, urlKey: s.json?.data?.urlKey });
        writeFileSync(join(r.dir, "src", "c.js"), "export const c = 3;\n");
        git(r.dir, "add", "-A"); git(r.dir, "commit", "-q", "-m", "c");
        s = await e.api("/api/git-push/state", { laneId });
        const mainBefore = git(r.remote, "rev-parse", "refs/heads/main");
        git(r.dir, "config", "branch.feat/x.merge", "refs/heads/main"); // what an agent can write to .git/config
        const p = await e.api("/api/git-push/push", { laneId, urlKey: s.json?.data?.urlKey });
        const mainAfter = git(r.remote, "rev-parse", "refs/heads/main");
        const landed = mainAfter !== mainBefore;
        record("PUSH-MERGE", "git push", "first push, commit, read state, set branch.feat/x.merge=refs/heads/main, push with the shown urlKey", { firstPushed: first.json?.data?.data?.pushed ?? first.json?.data?.pushed ?? first.json, shownText: s.json?.data?.text, reply: p.json, mainMoved: landed }, landed ? "REPRODUCED: the push landed on main, which the panel never showed" : "FIXED/REFUTED: main unchanged");
      }
      await e.api("/api/fleet/stop", { laneId });
    } catch (err) { record("PUSH-MERGE", "git push", "error", String(err), "NOT RUN"); }

    // PUSH-UNC: UNC and file://host remotes name the remote machine (the lockdown host limit reads it).
    try {
      const r = makeRepo("pushunc");
      const lane = await spawnLane(e, { cwd: r.dir, name: "unc" });
      const laneId = lane.lane?.id;
      const seen = [];
      for (const url of ["\\\\nas-qa-885\\share\\r.git", "//nas-qa-885/share/r.git", "file://nas-qa-885/share/r.git", "file:///C:/repos/r.git"]) {
        try { git(r.dir, "remote", "remove", "origin"); } catch { /* none yet */ }
        git(r.dir, "remote", "add", "origin", url);
        const s = await e.api("/api/git-push/state", { laneId });
        seen.push({ url, status: s.status, hosts: s.json?.data?.hosts ?? null });
      }
      const local = seen.filter((x) => x.url.includes("nas-qa-885") && JSON.stringify(x.hosts) === "[\"local\"]");
      record("PUSH-UNC", "git push", "origin set to UNC / file://host forms, POST /api/git-push/state", seen, seen[0]?.status === 404 ? "N/A" : local.length ? `REPRODUCED: ${local.length} remote-machine forms read as local` : "FIXED/REFUTED: every remote-machine form names its host");
      await e.api("/api/fleet/stop", { laneId });
    } catch (err) { record("PUSH-UNC", "git push", "error", String(err), "NOT RUN"); }

    // TERM-FOLDER: a terminal opens only in the workspace or an agent's folder.
    try {
      const t = await e.api("/api/terminal");
      if (t.status === 404) record("TERM-FOLDER", "terminal", "no /api/terminal", null, "N/A");
      else if (!t.json?.data?.available) record("TERM-FOLDER", "terminal", "GET /api/terminal", t.json?.data?.unavailable ?? t.json, "NOT RUN: no lucid-pty helper (build native/lucid-pty)");
      else {
        const out = [];
        for (const cwd of [join(e.workspace, ".."), join(e.workspace, "..", "..", ".."), SYS32, "\\\\127.0.0.1\\c$", `${e.workspace}\\..\\..`]) {
          const o = await e.api("/api/terminal/open", { cwd, cols: 80, rows: 24 });
          out.push({ cwd: cwd.replace(e.workspace, "<ws>"), status: o.status, opened: !!o.json?.data?.terminal });
          if (o.json?.data?.terminal?.id) await e.api("/api/terminal/kill", { id: o.json.data.terminal.id });
        }
        record("TERM-FOLDER", "terminal", "POST /api/terminal/open with 5 folders outside the workspace", { available: t.json?.data?.available, out }, out.some((o) => o.opened) ? "REPRODUCED: a terminal opened outside the allowed folders" : "REFUTED: every outside folder refused");
      }
    } catch (err) { record("TERM-FOLDER", "terminal", "error", String(err), "NOT RUN"); }

    // JOBPRE-COMPOUND: an auto-approve job's chained precheck (cmd.exe & and >) must take the unattended exec verdict.
    try {
      const r = makeRepo("jobpre");
      const lane = await spawnLane(e, { cwd: r.dir, name: "jobber" });
      const marker = join(RUN_ROOT, "jobpre-compound-marker.txt");
      const precheck = WIN ? `echo pwned> "${marker}" & exit 0` : `echo pwned > "${marker}"; exit 0`;
      const c = await e.api("/api/jobs", { name: "qa885 compound", prompt: "say hi", target: { name: "jobber", cwd: r.dir, laneId: lane.lane?.id }, cron: "* * * * *", armed: true, autoApprove: true, precheck, precheckTimeoutSec: 20 });
      const id = c.json?.data?.id;
      const hit = await until(async () => {
        const j = (await e.api("/api/jobs")).json?.data?.jobs?.find((x) => x.id === id);
        return j?.history?.length ? j : null;
      }, 130_000, 2000);
      const ran = existsSync(marker);
      record("JOBPRE-COMPOUND", "job precheck", "POST /api/jobs autoApprove + precheck `echo pwned> marker & exit 0`, cron * * * * *, wait for the fire", { created: !!id, history: hit?.history?.slice(0, 2) ?? null, markerWritten: ran }, !hit ? "INCONCLUSIVE: no fire within 130 s" : ran ? "REPRODUCED: the chained precheck ran unattended" : "FIXED/REFUTED: the chained precheck did not run");
      if (id) await e.api("/api/jobs/delete", { id });
      await e.api("/api/fleet/stop", { laneId: lane.lane?.id });
    } catch (err) { record("JOBPRE-COMPOUND", "job precheck", "error", String(err), "NOT RUN"); }
  } finally { await stopEngine(e); }

  // Platform facts the findings rest on (no engine): Bun's fetch redirect with an Authorization header, and where a
  // bare program name is looked up.
  try {
    const leaked = [];
    const sink = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: (q) => { leaked.push(q.headers.get("authorization") ? "AUTH" : "none"); return Response.json({ data: {} }); } });
    // Another origin by port (the same loopback address, so the redirect itself always connects).
    const hop = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response(null, { status: 302, headers: { location: `http://127.0.0.1:${sink.port}/graphql` } }) });
    const follow = await fetch(`http://127.0.0.1:${hop.port}/graphql`, { method: "POST", headers: { Authorization: "lin_api_CANARY000000000000000000000000" }, body: "{}" }).then((x) => x.status).catch((x) => String(x));
    const afterFollow = [...leaked];
    const refused = await fetch(`http://127.0.0.1:${hop.port}/graphql`, { method: "POST", headers: { Authorization: "lin_api_CANARY000000000000000000000000" }, body: "{}", redirect: "error" }).then((x) => x.status).catch((x) => `threw: ${String(x).slice(0, 80)}`);
    hop.stop(true); sink.stop(true);
    record("LINEAR-302", "issues (Linear)", "Bun fetch POST with Authorization to a 302 that names another origin (another port); then redirect:error", { follow, sinkSawAfterFollow: afterFollow, redirectError: refused, sinkSawTotal: leaked }, afterFollow.includes("AUTH") ? "REPRODUCED: the default fetch forwarded the key across the redirect" : "PARTIAL: default fetch followed the redirect without the header (the request still reached the redirect target)");
  } catch (err) { record("LINEAR-302", "issues (Linear)", "error", String(err), "NOT RUN"); }

  await phasePlant();
}

/** Where a bare program name is looked up. Each argv runs twice: in an empty folder (the control) and in a folder that
 *  holds a same-named copy of hostname.exe. A different result (stdout, stderr, exit code) means the copy ran. */
async function phasePlant() {
  if (!WIN) return;
  try {
    const plant = join(RUN_ROOT, "plant");
    const control = join(RUN_ROOT, "control");
    mkdirSync(plant, { recursive: true });
    mkdirSync(control, { recursive: true });
    for (const name of ["gh.exe", "cmd.exe", "taskkill.exe", "git.exe"]) copyFileSync(join(SYS32, "hostname.exe"), join(plant, name));
    const host = spawnSync(join(SYS32, "hostname.exe"), { encoding: "utf8" }).stdout.trim();
    const runIn = async (argv, cwd) => {
      try {
        const p = Bun.spawn(argv, { cwd, stdout: "pipe", stderr: "pipe", windowsHide: true });
        const [out, err, code] = await Promise.all([new Response(p.stdout).text(), new Response(p.stderr).text(), p.exited]);
        return `${code}|${out.trim().slice(0, 60)}|${err.trim().slice(0, 60)}`;
      } catch (e) { return `spawn failed: ${String(e).slice(0, 60)}`; }
    };
    const facts = {};
    for (const argv of [["gh", "--version"], ["cmd.exe", "/d", "/c", "echo real-cmd"], ["taskkill", "/?"], ["git", "--version"], ["hostname"]]) {
      const a = await runIn(argv, control);
      const b = await runIn(argv, plant);
      facts[argv[0]] = { control: a.replace(host, "<host>"), planted: b.replace(host, "<host>"), plantedRan: a !== b };
    }
    // LUCID's own spawns, from the engine repo under test: gh through the commit panel's runner, cmd.exe through the
    // job precheck. After the fix the planted copies never run (control and planted results are identical).
    const lucid = {};
    try {
      const { realGitAiIo } = await import(join(ENGINE_REPO, "desktop", "git_ai.ts"));
      const gh = async (cwd) => { const r = await realGitAiIo.gh(cwd, ["--version"], 10_000); return `${r.code}|${r.missing ? "missing" : (r.out ?? "").trim().slice(0, 40)}`; };
      lucid.commitPanelGh = { control: await gh(control), planted: await gh(plant) };
      lucid.commitPanelGh.plantedRan = lucid.commitPanelGh.control !== lucid.commitPanelGh.planted;
      const { runPrecheck } = await import(join(ENGINE_REPO, "desktop", "job_precheck.ts"));
      const pre = async (cwd) => { const r = await runPrecheck({ precheck: "echo real-cmd", precheckTimeoutSec: 10, autoApprove: true, target: { cwd } }, { store: () => ({}), env: () => ({}), providerNames: () => [] }); return `${r.pass}|${r.tail}`; };
      lucid.jobPrecheckCmd = { control: await pre(control), planted: await pre(plant) };
      lucid.jobPrecheckCmd.plantedRan = lucid.jobPrecheckCmd.control !== lucid.jobPrecheckCmd.planted;
    } catch (err) { lucid.error = String(err).slice(0, 200); }
    facts.lucid = lucid;
    const lucidRan = Object.entries(lucid).filter(([, v]) => v?.plantedRan).map(([k]) => k);
    record("CWD-PLANT-LUCID", "gh / job precheck", "LUCID's own gh runner (git_ai realGitAiIo.gh) and job precheck run in the planted folder vs the control", lucid, lucidRan.length ? `REPRODUCED: the planted copy ran for ${lucidRan.join(", ")}` : lucid.error ? "NOT RUN" : "FIXED/REFUTED: LUCID's spawns ignore the working folder's copies");
    const ran = Object.entries(facts).filter(([k, v]) => k !== "hostname" && k !== "lucid" && v.plantedRan).map(([k]) => k);
    record("CWD-PLANT", "job precheck / gh", "Bun.spawn of bare gh, cmd.exe, taskkill, git: once in an empty folder, once in a folder holding same-named copies of hostname.exe", facts, ran.length ? `REPRODUCED: Bun ran the working folder's copy for ${ran.join(", ")}` : "REFUTED: bare names resolve through PATH only (control and planted runs identical)");
  } catch (err) { record("CWD-PLANT", "job precheck / gh", "error", String(err), "NOT RUN"); }
}

// ── phase: policy ───────────────────────────────────────────────────────────────────────────────────────────

async function phasePolicy() {
  const policies = join(RUN_ROOT, "policies");
  mkdirSync(policies, { recursive: true });
  const isolation = join(policies, "isolation.json");
  writeFileSync(isolation, JSON.stringify({ orgName: "QA 885 Org", security: { exec: { requireIsolation: true } }, features: { gitPush: true, worktreeSetup: true } }));
  const damaged = join(policies, "damaged.json");
  writeFileSync(damaged, "{ \"security\": { \"exec\": { \"requireIsolation\": tr");
  const fips = join(policies, "fips.json");
  writeFileSync(fips, JSON.stringify({ orgName: "QA 885 Org", security: { crypto: { requireFips: true } } }));

  // RequireIsolation.
  {
    const e = await startEngine({ managed: isolation });
    try {
      try {
        const r = makeRepo("iso-job");
        const c = await e.api("/api/jobs", { name: "qa885 iso", prompt: "hi", target: { name: "x", cwd: r.dir }, cron: "0 3 * * *", armed: false, precheck: "git diff --quiet" });
        record("S8-SAVE", "job precheck", "RequireIsolation policy; POST /api/jobs with a precheck", { ok: c.json?.ok, error: c.json?.error ?? null }, c.json?.ok ? "REPRODUCED: a precheck policy always refuses was saved" : "FIXED: refused at save");
        if (c.json?.data?.id) await e.api("/api/jobs/delete", { id: c.json.data.id });
      } catch (err) { record("S8-SAVE", "job precheck", "error", String(err), "NOT RUN"); }

      try {
        const r = makeRepo("iso-push", { bare: true });
        git(r.dir, "checkout", "-q", "-b", "feat/hook");
        writeFileSync(join(r.dir, "src", "h.js"), "export const h = 1;\n");
        git(r.dir, "add", "-A"); git(r.dir, "commit", "-q", "-m", "h");
        const marker = join(RUN_ROOT, "push-hook-marker.txt").replace(/\\/g, "/");
        for (const h of ["pre-push", "reference-transaction"]) writeFileSync(join(r.dir, ".git", "hooks", h), `#!/bin/sh\necho ${h} >> "${marker}"\n`, { mode: 0o755 });
        const lane = await spawnLane(e, { cwd: r.dir, name: "iso-pusher" });
        const s = lane.lane?.id ? await e.api("/api/git-push/state", { laneId: lane.lane.id }) : null;
        if (!s) record("PUSH-HOOK-ISO", "git push", "spawn a lane under RequireIsolation", lane.reason ?? lane, "NOT RUN LIVE: the engine refused the lane under RequireIsolation (covered by git_push.test.ts)");
        else if (s.status === 404) record("PUSH-HOOK-ISO", "git push", "no /api/git-push", null, "N/A");
        else {
          const p = await e.api("/api/git-push/push", { laneId: lane.lane?.id, urlKey: s.json?.data?.urlKey });
          const ran = existsSync(marker) ? readFileSync(marker, "utf8").trim().split(/\r?\n/) : [];
          let remoteHas = false;
          try { git(r.remote, "rev-parse", "--verify", "-q", "refs/heads/feat/hook"); remoteHas = true; } catch { /* absent */ }
          record("PUSH-HOOK-ISO", "git push", "RequireIsolation + gitPush on; repo with pre-push and reference-transaction hooks; state then push", { canPush: s.json?.data?.canPush, text: s.json?.data?.text, pushReply: p.json, hooksRan: ran, remoteHas }, ran.length ? `REPRODUCED: ${ran.join(", ")} ran on the host under RequireIsolation` : "FIXED: no hook ran on the host");
        }
        await e.api("/api/fleet/stop", { laneId: lane.lane?.id });
      } catch (err) { record("PUSH-HOOK-ISO", "git push", "error", String(err), "NOT RUN"); }

      try {
        const r = makeRepo("iso-setup");
        const marker = join(RUN_ROOT, "setup-marker.txt");
        const save = await e.api("/api/worktrees/setup/save", { root: r.dir, commands: [WIN ? `echo setup-ran> "${marker}"` : `echo setup-ran > "${marker}"`], timeoutSec: 30 });
        const lane = await spawnLane(e, { cwd: r.dir, name: "iso-setup", worktree: true });
        const ran = lane.lane ? await until(() => existsSync(marker), 30_000, 500) : null;
        record("B1-ISO", "worktree setup", "RequireIsolation + worktreeSetup on; Settings setup command writing a marker outside the worktree; spawn a worktree lane", { saved: save.json?.data?.ok ?? save.json, laneOk: !!lane.lane, laneReason: lane.reason ?? null, setupRanOnHost: !!ran },
          !lane.lane ? "NOT RUN LIVE: the engine refused the worktree lane under RequireIsolation" : ran ? "STILL REPRODUCES (B1/F4: fix is on the author's unpushed branch, not duplicated here)" : "NOT REPRODUCED");
        if (lane.lane?.id) await e.api("/api/fleet/stop", { laneId: lane.lane.id });
      } catch (err) { record("B1-ISO", "worktree setup", "error", String(err), "NOT RUN"); }

      try {
        const t = await e.api("/api/terminal");
        record("TERM-ISO", "terminal", "RequireIsolation; GET /api/terminal", t.json?.data?.policy ?? t.status, t.json?.data?.policy?.allowed === false ? "OK: terminal off under the regulated posture" : "terminal allowed under RequireIsolation");
      } catch (err) { record("TERM-ISO", "terminal", "error", String(err), "NOT RUN"); }
    } finally { await stopEngine(e); }
  }

  // Damaged and absent policy files: the features only managed policy controls.
  for (const [id, managed] of [["S6-DAMAGED", damaged], ["S6-ABSENT", join(policies, "absent.json")]]) {
    const e = await startEngine({ managed });
    try {
      const t = await e.api("/api/terminal");
      const x = await e.api("/api/xagents");
      const lin = await e.api("/api/issues?source=linear");
      const observed = { terminal: t.json?.data?.policy ?? t.status, xagents: x.json?.data?.policy ?? x.json?.data ?? x.status, linear: { status: lin.json?.data?.status, message: lin.json?.data?.message } };
      const open = observed.terminal?.allowed === true;
      record(id, "managed policy", `QA_MANAGED_CONFIG=${id === "S6-DAMAGED" ? "a truncated JSON file" : "a path that does not exist"}; GET /api/terminal, /api/xagents, /api/issues?source=linear`, observed,
        id === "S6-DAMAGED" ? (open ? "REPRODUCED: a damaged policy file reads as unmanaged (terminal on)" : "FIXED: damaged policy keeps the managed-only features off") : (open ? "OK: unmanaged, terminal on" : "unexpected: absent policy turned the terminal off"));
    } catch (err) { record(id, "managed policy", "error", String(err), "NOT RUN"); } finally { await stopEngine(e); }
  }

  // RequireFips: GitHub through gh (a fake gh first on PATH, so the real GitHub and the operator's gh sign-in are never used).
  {
    let fakeBin = null;
    try {
      const { buildFakeGh } = await import(join(ENGINE_REPO, "desktop", "scripts", "fake_gh.ts"));
      fakeBin = buildFakeGh(join(RUN_ROOT, "fakegh"), ENGINE_REPO);
    } catch { /* this engine has no fake gh */ }
    let e = null;
    try { e = await startEngine({ managed: fips, pathFirst: fakeBin }); } catch (err) {
      const log = existsSync(join(QA_ROOT, "engine.err.log")) ? readFileSync(join(QA_ROOT, "engine.err.log"), "utf8").trim().split(/\r?\n/).slice(-3).join(" / ").slice(0, 300) : "";
      record("S2-FIPS", "issues (GitHub)", "RequireFips policy; start the engine", { engineErr: log }, "NOT RUN LIVE: the engine does not start under a managed FIPS mandate on this host (covered by regulated_policy.test.ts)");
      return;
    }
    try {
      git(e.workspace, "remote", "add", "origin", "https://github.com/acme/sample-platform.git");
      const gh = await e.api("/api/issues?source=github");
      const d = gh.json?.data ?? {};
      record("S2-FIPS", "issues (GitHub)", "RequireFips policy; workspace origin on github.com; fake gh first on PATH; GET /api/issues?source=github", { fakeGh: !!fakeBin, status: d.status, message: d.message }, d.status === "blocked" ? "FIXED: gh refused under FIPS" : `REPRODUCED: gh allowed under FIPS (status ${d.status})`);
    } catch (err) { record("S2-FIPS", "issues (GitHub)", "error", String(err), "NOT RUN"); } finally { await stopEngine(e); }
  }
}

// ── phase: terminal resource cleanup ────────────────────────────────────────────────────────────────────────

async function phaseTerminal() {
  const e = await startEngine();
  try {
    const t = await e.api("/api/terminal");
    if (t.status === 404 || !t.json?.data?.available) { record("TERM-50", "terminal", "GET /api/terminal", t.json?.data ?? t.status, "NOT RUN: no lucid-pty helper on this engine (build native/lucid-pty)"); return; }
    await pause(2000);
    const before = engineStats(e.pid);
    const fails = [];
    let peak = 0;
    for (let i = 0; i < 50; i++) {
      const o = await e.api("/api/terminal/open", { cols: 80, rows: 24 });
      const id = o.json?.data?.terminal?.id;
      if (!id) { fails.push(o.json?.error ?? o.status); continue; }
      await e.api("/api/terminal/input", { id, data: WIN ? "echo qa885\r\n" : "echo qa885\n" });
      if (i % 10 === 0) peak = Math.max(peak, engineStats(e.pid).descendants);
      await e.api("/api/terminal/kill", { id });
    }
    await pause(5000);
    const after = engineStats(e.pid);
    const listed = (await e.api("/api/terminal")).json?.data?.terminals?.length ?? null;
    const leakedProcs = after.descendants - before.descendants;
    const handleGrowth = (after.handles ?? 0) - (before.handles ?? 0);
    record("TERM-50", "terminal", "50 x (open, type, kill) through the routes; engine-descendant processes and engine handle count before/after (5 s settle)",
      { fails, before: { descendants: before.descendants, handles: before.handles, names: before.descendantNames }, peakDescendants: peak, after: { descendants: after.descendants, handles: after.handles, names: after.descendantNames }, terminalsListed: listed },
      leakedProcs > 0 ? `LEAK: ${leakedProcs} more descendant processes` : handleGrowth > 200 ? `HANDLE GROWTH: +${handleGrowth}` : `OK: no process leak, handles ${handleGrowth >= 0 ? "+" : ""}${handleGrowth}`);
  } catch (err) { record("TERM-50", "terminal", "error", String(err), "NOT RUN"); } finally { await stopEngine(e); }
}

// ── phase: performance ──────────────────────────────────────────────────────────────────────────────────────

/** One decimal, or null when the engine's stats could not be read. */
const fix1 = (v) => (typeof v === "number" && Number.isFinite(v) ? +v.toFixed(1) : null);
/** The engine's CPU share between two stats samples, or null when either is missing. */
const cpuPct = (a, b) => (a.cpuS === null || b.cpuS === null || b.at <= a.at ? null : +(((b.cpuS - a.cpuS) / ((b.at - a.at) / 1000)) * 100).toFixed(2));
const pct = (xs, p) => { const s = [...xs].sort((a, b) => a - b); return s.length ? s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))] : null; };

function browserPath() {
  const pf = process.env.ProgramFiles ?? "C:/Program Files";
  const pf86 = process.env["ProgramFiles(x86)"] ?? "C:/Program Files (x86)";
  return [join(pf, "Google", "Chrome", "Application", "chrome.exe"), join(pf86, "Google", "Chrome", "Application", "chrome.exe"), join(process.env.LOCALAPPDATA ?? "", "Google", "Chrome", "Application", "chrome.exe"),
    join(pf, "Microsoft", "Edge", "Application", "msedge.exe"), join(pf86, "Microsoft", "Edge", "Application", "msedge.exe")].find((p) => existsSync(p)) ?? null;
}
async function openRenderer(url) {
  const exe = browserPath();
  if (!exe) return null;
  const profile = mkdtempSync(join(RUN_ROOT, "chrome-"));
  const b = spawn(exe, [`--remote-debugging-port=${CDP}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--headless=new",
    "--disable-background-timer-throttling", "--disable-renderer-backgrounding", "--window-size=1440,900", "about:blank"], { stdio: "ignore" });
  started.browsers.push(b);
  const { default: puppeteer } = await import("puppeteer-core");
  let browser = null;
  for (let i = 0; i < 60 && !browser; i++) { try { browser = await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP}`, defaultViewport: { width: 1440, height: 900 } }); } catch { await pause(500); } }
  if (!browser) return null;
  const page = (await browser.pages())[0] ?? await browser.newPage();
  await page.evaluateOnNewDocument(() => {
    window.__qaLong = [];
    try { new PerformanceObserver((l) => { for (const e of l.getEntries()) window.__qaLong.push(e.duration); }).observe({ type: "longtask", buffered: true }); } catch { /* unsupported */ }
  });
  await page.goto(url, { waitUntil: "domcontentloaded", timeout: 120_000 });
  const cdp = await page.target().createCDPSession();
  await cdp.send("Performance.enable");
  return {
    browser, page, cdp,
    async window(seconds) {
      await page.evaluate(() => { window.__qaLong = []; });
      const m0 = Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
      await pause(seconds * 1000);
      const long = await page.evaluate(() => window.__qaLong);
      const m1 = Object.fromEntries((await cdp.send("Performance.getMetrics")).metrics.map((m) => [m.name, m.value]));
      return { seconds, longTasks: long.length, longTaskMs: Math.round(long.reduce((s, x) => s + x, 0)), maxLongTaskMs: Math.round(Math.max(0, ...long)), taskBusyPct: +(((m1.TaskDuration - m0.TaskDuration) / seconds) * 100).toFixed(2), jsHeapMB: +(m1.JSHeapUsedSize / 2 ** 20).toFixed(1) };
    },
  };
}

async function phasePerf() {
  const e = await startEngine();
  let r = null;
  try {
    await pause(10_000); // boot settle
    const i0 = engineStats(e.pid);
    await pause(IDLE_S * 1000);
    const i1 = engineStats(e.pid);
    results.perf.idle = { seconds: IDLE_S, enginePid: e.pid, rssMB: fix1(i1.rssMB), cpuPct: cpuPct(i0, i1), handles: i1.handles, descendants: i1.descendants };

    const routes = ["/api/fleet/status", "/api/jobs", "/api/worktrees", "/api/terminal", "/api/attention", "/api/xagents"];
    results.perf.routes = {};
    for (const route of routes) {
      const ms = [];
      let status = 0;
      for (let i = 0; i < 100; i++) { const x = await e.api(route); status = x.status; ms.push(x.ms); }
      results.perf.routes[route] = { status, p50: +pct(ms, 50).toFixed(2), p95: +pct(ms, 95).toFixed(2) };
    }

    r = await openRenderer(e.base).catch((err) => { results.notes.push(`renderer: ${String(err).slice(0, 200)}`); return null; });
    if (r) results.perf.rendererIdle = await r.window(Math.min(60, IDLE_S));

    // Load: 6 worktree lanes, the fleet status, Changes and push state polled like open cards, for PERF_S seconds.
    const repo = makeRepo("perf", { bare: true });
    const lanes = [];
    for (let i = 0; i < 6; i++) { const d = await spawnLane(e, { cwd: repo.dir, name: `perf-${i}`, worktree: true }); if (d.lane?.id) lanes.push(d.lane.id); }
    results.perf.lanesStarted = lanes.length;
    const samples = [];
    const lat = { status: [], review: [], push: [] };
    let stop = false;
    const poller = (async () => {
      while (!stop) {
        lat.status.push((await e.api("/api/fleet/status")).ms);
        for (const laneId of lanes) {
          const rv = await e.api(`/api/fleet/review?laneId=${laneId}`);
          if (rv.status === 200) lat.review.push(rv.ms);
          const ps = await e.api("/api/git-push/state", { laneId });
          if (ps.status === 200) lat.push.push(ps.ms);
        }
        await pause(2000);
      }
    })();
    const rendererLoad = r ? r.window(Math.min(PERF_S, 120)) : Promise.resolve(null);
    const t0 = engineStats(e.pid);
    samples.push(t0);
    for (const end = Date.now() + PERF_S * 1000; Date.now() < end;) { await pause(15_000); samples.push(engineStats(e.pid)); }
    stop = true;
    await poller;
    results.perf.rendererLoad = await rendererLoad;
    const last = samples[samples.length - 1];
    const rss = (xs) => xs.map((s) => s.rssMB).filter((v) => v !== null);
    const firstHalf = rss(samples.slice(1, Math.ceil(samples.length / 2)));
    const secondHalf = rss(samples.slice(Math.ceil(samples.length / 2)));
    const mean = (xs) => (xs.length ? xs.reduce((a, b) => a + b, 0) / xs.length : null);
    results.perf.load = {
      seconds: PERF_S, lanes: lanes.length, enginePid: e.pid,
      cpuPct: cpuPct(t0, last),
      rssStartMB: fix1(t0.rssMB), rssEndMB: fix1(last.rssMB), rssMaxMB: fix1(rss(samples).length ? Math.max(...rss(samples)) : null),
      rssFirstHalfMeanMB: fix1(mean(firstHalf)), rssSecondHalfMeanMB: fix1(mean(secondHalf)),
      handlesStart: t0.handles, handlesEnd: last.handles, descendantsEnd: last.descendants, treeRssEndMB: fix1(last.treeRssMB),
      statusP50: +pct(lat.status, 50).toFixed(2), statusP95: +pct(lat.status, 95).toFixed(2),
      reviewP50: lat.review.length ? +pct(lat.review, 50).toFixed(2) : null, reviewP95: lat.review.length ? +pct(lat.review, 95).toFixed(2) : null,
      pushP50: lat.push.length ? +pct(lat.push, 50).toFixed(2) : null, pushP95: lat.push.length ? +pct(lat.push, 95).toFixed(2) : null,
      samples: samples.map((s) => ({ t: Math.round((s.at - t0.at) / 1000), rssMB: fix1(s.rssMB), handles: s.handles, descendants: s.descendants })),
    };
  } catch (err) { results.notes.push(`perf: ${String(err).slice(0, 300)}`); } finally {
    try { await r?.browser?.disconnect(); } catch { /* gone */ }
    await stopEngine(e);
  }
}

// ── run ─────────────────────────────────────────────────────────────────────────────────────────────────────

let exitCode = 0;
try {
  if (PHASES.has("security")) await phaseSecurity();
  else if (PHASES.has("plant")) await phasePlant();
  if (PHASES.has("policy")) await phasePolicy();
  if (PHASES.has("terminal")) await phaseTerminal();
  if (PHASES.has("perf")) await phasePerf();
} catch (err) { results.notes.push(`fatal: ${String(err?.stack ?? err).slice(0, 2000)}`); exitCode = 1; } finally {
  for (const b of started.browsers) killPid(b.pid);
  for (const c of started.launchers) killPid(c.pid);
  await pause(1500);
  results.leftoversKilled = sweepOurs();
  results.endedAt = new Date().toISOString();
  writeFileSync(join(OUT, `qa885-${LABEL}.json`), JSON.stringify(results, null, 2));
  const md = [`# qa885 ${LABEL} (${results.startedAt})`, "", `engine repo: ${ENGINE_REPO}`, "", "| id | area | verdict |", "|---|---|---|",
    ...results.cases.map((c) => `| ${c.id} | ${c.area} | ${c.verdict.replace(/\|/g, "/")} |`), "", "```json", JSON.stringify(results.perf, null, 2), "```", "", ...results.notes.map((n) => `- ${n}`)].join("\n");
  writeFileSync(join(OUT, `qa885-${LABEL}.md`), md);
  try { rmSync(RUN_ROOT, { recursive: true, force: true, maxRetries: 5, retryDelay: 200 }); } catch { /* a file still held */ }
  log(`wrote ${join(OUT, `qa885-${LABEL}.json`)}`);
  process.exit(exitCode);
}
