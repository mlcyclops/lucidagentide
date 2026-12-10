// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_remotechg_1.ts - P-REMOTECHG.1 (ADR-0799): Review changes, commit help and worktree setup
// for a REMOTE agent, with a hub and a spoke on one machine.
//
// THE SPOKE is an engine in this process: the REAL controller routes (handleController) and ControllerChanges, the
// REAL lane manager running the fake ACP agent as a lane subprocess, real git, a real review worktree and the real
// worktree setup runner. THE HUB is the real /api/remote-changes (and /api/remote-spokes) route code. Between them,
// controller/testing/fake_spoke_plugin.ts stands in for the add-on (hub plugin, sealed relay and spoke agent) and
// does exactly what docs/addon-patches/p-remotechg-1.patch makes the add-on do. The add-on is not in this repository,
// so no relay runs here: that is the one hop this demo does not cover (see the ADR).
//
// Harness steps (always):
//   1. the repository's .lucid/worktree-setup.json is not approved on the spoke: spawning the lane parks ONE ask
//      listing the command, the first prompt waits, an allow runs the command and then the turn;
//   2. the hub's review is exactly the spoke's own LaneReviewResult, joined from several parts;
//   3. line notes reach the spoke's lane as one fenced follow-up;
//   4. status, Draft with AI and Commit put the user's commit on the lane's review branch;
//   5. a pre-commit hook makes the commit park: a deny commits nothing, an allow runs the hook, whose refusal becomes
//      one Fix with AI turn on the lane.
// The allow in steps 1 and 5 is fleet.answerAsk, standing in for the decision a hub signs and the engine verifies
// (`decide`, ADR-0531, proven in controller/remote_approval.test.ts).
//
// Real-UI steps (when LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL are set): an isolated QA engine is the hub's UI;
// the page's /api/remote-spokes* and /api/remote-changes/* requests are answered by the hub route code above (the QA
// engine has no hub plugin). Wide (1600x1000) and narrow (1100x800): the remote card's Changes button is topmost at its
// center and opens Review changes, which says where the agent runs and lists the spoke's files; Commit opens the
// panel in front of it, says "Runs on <spoke>", and commits a typed message onto the review branch on the spoke;
// auditBoxes passes on the dialog and the panel; Esc closes the panel (focus on Commit), then the dialog (focus on
// the card's Changes button). Against a build without P-REMOTECHG.1 the remote card has no Changes button.
//
// Setup: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7856, a disposable Chrome or Edge with
// --remote-debugging-port=9366 --user-data-dir=<fresh temp dir>, the QA page open.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9366 LUCID_DEMO_URL=http://127.0.0.1:7856/ bun desktop/scripts/demo_p_remotechg_1.ts

import { generateKeyPairSync } from "node:crypto";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import type { GateDecision } from "../../harness/security/gate.ts";
import { gitExe } from "../../harness/runs/sandbox_exec.ts";
import { ControllerChanges } from "../controller/changes.ts";
import { ControllerLaneStore } from "../controller/lane_store.ts";
import { handleController, type ControllerDeps } from "../controller/routes.ts";
import { PairingStore, type Pairing } from "../controller/store.ts";
import { fakeSpokePlugin } from "../controller/testing/fake_spoke_plugin.ts";
import { FleetLaneManager } from "../fleet_lanes.ts";
import { realGitAiIo } from "../git_ai.ts";
import { readLaneReview } from "../lane_review.ts";
import { handleRemoteChanges, type RemoteChangesDeps } from "../remote_changes.ts";
import { handleRemoteSpokes, type RemoteSpokesDeps } from "../remote_spokes.ts";
import type { SystemSnapshot } from "../system_profile.ts";
import { WorktreeSetupStore } from "../worktree_setup.ts";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const OUT = "out/demo-p-remotechg-1";
const NODE = `n_${"5".repeat(32)}`;
const TASK = "t_000000000000c0de";
const SPOKE = "gpu-box";
const TASK_NAME = "Greeting cleanup";
const SETUP_TAG = "remotechg-setup";
const HOOK_LINE = "lint: src/b.ts:1 missing semicolon";
const FAKE = join(import.meta.dir, "..", "..", "harness", "mcp", "testing", "fake_acp_agent.ts");
const CLEAN: GateDecision = { block: false, reason: "clean", trustLabel: "trusted", findings: [], failClosed: false };
const ROOT = generateKeyPairSync("ec", { namedCurve: "prime256v1" }).publicKey.export({ type: "spki", format: "der" }).toString("base64url");
const healthy: SystemSnapshot = { cpuModel: "demo", cores: 8, speedMHz: 4000, cpuBusyPct: 10, memTotalMB: 16_000, memFreeMB: 12_000 };
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];

const assert = (c: unknown, m: string): void => { if (!c) throw new Error(m); };
const pause = (ms: number): Promise<void> => { const { promise, resolve } = Promise.withResolvers<void>(); setTimeout(resolve, ms); return promise; };
async function until<T>(read: () => T | Promise<T>, what: string, ms = 30_000): Promise<NonNullable<T>> {
  for (const end = Date.now() + ms; ; await pause(100)) {
    const v = await read();
    if (v) return v as NonNullable<T>;
    assert(Date.now() < end, `timed out: ${what}`);
  }
}
const say = (step: string, detail: unknown) => console.log(`[remotechg] ${step}: ${typeof detail === "string" ? detail : JSON.stringify(detail)}`);

function git(dir: string, ...args: string[]): { ok: boolean; out: string } {
  const p = Bun.spawnSync([gitExe(), "-c", "safe.directory=*", "-C", dir, ...args], { stdout: "pipe", stderr: "pipe" });
  return { ok: p.exitCode === 0, out: p.stdout.toString().trim() };
}

/** The spoke's repository: one commit, and a setup list the spoke has not approved. */
function makeRepo(root: string): string {
  const repo = join(root, "repo");
  mkdirSync(join(repo, "src"), { recursive: true });
  writeFileSync(join(repo, "src", "greet.ts"), "export const greet = (name: string) => `Hello, ${name}`;\n");
  git(repo, "init", "-q", "-b", "main");
  // No core.hooksPath here: the review and the commit refuse a repository whose config could make git run a program.
  for (const [k, v] of [["user.name", "Lucid QA"], ["user.email", "qa@example.invalid"], ["commit.gpgsign", "false"]]) git(repo, "config", k!, v!);
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "-m", "greet");
  mkdirSync(join(repo, ".lucid"));
  writeFileSync(join(repo, ".lucid", "worktree-setup.json"), JSON.stringify({ commands: [`git tag ${SETUP_TAG}`] }));
  return realpathSync.native(repo);
}

async function main(): Promise<void> {
  const root = mkdtempSync(join(tmpdir(), "lucid-remotechg-demo-"));
  // A machine-wide git config (a global core.hooksPath above all) must not change which hooks the demo repository has.
  process.env.GIT_CONFIG_GLOBAL = join(root, "empty.gitconfig");
  writeFileSync(process.env.GIT_CONFIG_GLOBAL, "");
  process.env.GIT_CONFIG_NOSYSTEM = "1";
  const fleet = new FleetLaneManager({ argv: () => ({ cmd: "bun", args: [FAKE] }), masterModel: () => "m", sample: async () => healthy, env: () => ({ LUCID_INTERJECT_TARGET: "lane-remotechg" }) });
  try {
    const repo = makeRepo(root);
    // ── THE SPOKE ────────────────────────────────────────────────────────────────────────────────────────
    const store = new PairingStore(join(root, "controller-pairings.json"));
    const changes = new ControllerChanges({
      git: realGitAiIo.git, hookExists: realGitAiIo.hookExists,
      complete: async () => "Trim the name in greet and add b",
      scan: async (text) => ({ block: text.includes("PLANTED-BLOCK"), reason: "planted" }),
      laneCwd: async (id) => (await fleet.status()).lanes.find((l) => l.id === id)?.cwd ?? null,
      parkAsk: (laneId, a) => fleet.parkEngineAsk(laneId, a),
      setup: { store: new WorktreeSetupStore(join(root, "worktree-setup.json")), env: () => ({}), scan: async () => ({ block: false, reason: "" }) },
      partBytes: 16 * 1024, // so a demo-sized review arrives in several parts (the real part is 96 KiB)
    });
    const spoke: ControllerDeps = { store, lanes: new ControllerLaneStore(join(root, "controller-lanes.json")), fleet, scan: async () => CLEAN, sink: () => {}, changes };
    const ctl = async (route: string, pairing: Pairing | null, body?: unknown, query = "") => {
      const res = await handleController(new Request(`http://127.0.0.1/api/controller/${route}${query}`, body === undefined ? {} : { method: "POST", body: JSON.stringify(body) }), `/api/controller/${route}`, pairing, spoke);
      return { status: res.status, json: await res.json() as { ok: boolean; data?: Record<string, unknown>; error?: string } };
    };
    const paired = await ctl("pair", null, { name: "hub", workspace: repo, approverRoot: ROOT, approvalHours: "1", offTask: "off" });
    const pairing = (await store.verify(String(paired.json.data!.token)))!;

    // 1. Worktree setup: one ask on the hub's side, the first prompt waits, an allow runs it.
    const spawned = await ctl("spawn", pairing, { name: "remote" });
    const laneId = String((spawned.json.data!.lane as { id: string }).id);
    const cwd = (await fleet.status()).lanes.find((l) => l.id === laneId)!.cwd;
    const setupAsk = await until(() => fleet.pendingAsk(laneId), "the setup ask");
    assert(JSON.parse(setupAsk.input).commands[0] === `git tag ${SETUP_TAG}`, "the setup ask does not list the repository's command");
    assert((await ctl("prompt", pairing, { laneId, text: "Trim the name in greet." })).status === 202, "the first prompt was refused");
    assert(fleet.laneTranscript(laneId).length === 0 && !git(repo, "rev-parse", "-q", "--verify", `refs/tags/${SETUP_TAG}`).ok, "something ran before the setup was decided");
    fleet.answerAsk(laneId, setupAsk.id, true);
    await until(() => fleet.laneTranscript(laneId).some((t) => t.role === "assistant"), "the deferred first turn");
    assert(git(repo, "rev-parse", "-q", "--verify", `refs/tags/${SETUP_TAG}`).ok, "the allowed setup did not run");
    await until(() => fleet.laneRunning(laneId) !== true && !spoke.lanes.get(laneId)?.inFlight, "the first turn to end");
    say("1 setup", { ask: setupAsk.title, ran: `git tag ${SETUP_TAG}`, firstTurnWaited: true });

    // ── THE HUB ──────────────────────────────────────────────────────────────────────────────────────────
    const calls: string[] = [];
    const plugin = fakeSpokePlugin({ deps: spoke, pairing, node: NODE, label: SPOKE, scopes: ["recall", "drive", "approve"], tasks: new Map([[TASK, laneId]]), taskName: TASK_NAME, calls });
    const hub: RemoteChangesDeps = { endpoint: () => ({ url: "http://plugin.invalid", token: "t" }), installed: () => true, fetch: plugin, scan: async () => ({ block: false, reason: "" }), record: () => {} };
    const spokesDeps: RemoteSpokesDeps = { endpoint: hub.endpoint, installed: hub.installed, fetch: plugin, scan: async () => CLEAN, record: () => {} };
    const post = async (op: string, body: Record<string, unknown>) =>
      (await (await handleRemoteChanges(new Request(`http://127.0.0.1/api/remote-changes/${op}`, { method: "POST", body: JSON.stringify(body) }), `/api/remote-changes/${op}`, hub))!.json()) as { ok: boolean; data?: Record<string, unknown>; error?: string };

    // 2. Review: the spoke's own result, in parts.
    writeFileSync(join(cwd, "src", "greet.ts"), "export const greet = (name: string) => `Hello, ${name.trim()}`;\n");
    writeFileSync(join(cwd, "src", "b.ts"), `${Array.from({ length: 400 }, (_, i) => `export const b${i} = "${"x".repeat(20)}"`).join("\n")}\n`);
    const review = await post("review", { node: NODE, task: TASK });
    assert(review.ok && Bun.deepEquals(review.data, await readLaneReview(cwd)), "the hub's review is not the spoke's own");
    const parts = calls.filter((c) => c.endsWith("/review")).length;
    assert(parts > 1, "the review did not arrive in parts");
    say("2 review", { files: ((review.data!.review as { files: { path: string }[] }).files).map((f) => f.path), parts });

    // 3. Notes: one fenced follow-up on the spoke's lane.
    const notes = await post("notes", { node: NODE, task: TASK, notes: [{ path: "src/greet.ts", rows: [{ kind: "add", old: null, new: 1, text: "export const greet = (name: string) => `Hello, ${name.trim()}`;" }], text: "Also handle an empty name." }] });
    assert(notes.ok, `notes: ${notes.error}`);
    const noteTurn = await until(() => fleet.laneTranscript(laneId).find((t) => t.role === "user" && t.text.includes("Also handle an empty name.")), "the notes turn");
    assert(noteTurn.text.includes("UNTRUSTED_CONTENT_START"), "the quoted rows are not fenced");
    await until(() => fleet.laneRunning(laneId) !== true && !spoke.lanes.get(laneId)?.inFlight, "the notes turn to end");
    say("3 notes", "one follow-up, the quote fenced as untrusted");

    // 4. Status, draft, commit.
    const status = await post("status", { node: NODE, task: TASK });
    assert(status.ok && (status.data!.files as string[]).length === 2, `status: ${JSON.stringify(status)}`);
    const draft = await post("draft", { node: NODE, task: TASK });
    assert(draft.ok, `draft: ${draft.error}`);
    const committed = await post("commit", { node: NODE, task: TASK, message: String(draft.data!.message) });
    assert(committed.ok && typeof committed.data!.head === "string", `commit: ${JSON.stringify(committed)}`);
    assert(git(repo, "log", "-1", "--format=%s", `remote/${laneId}`).out === draft.data!.message, "the commit is not on the review branch");
    say("4 commit", { branch: `remote/${laneId}`, head: committed.data!.head, message: draft.data!.message });

    // 5. A hook: the commit parks; a deny commits nothing; an allow runs the hook; Fix with AI is one turn.
    const hook = join(repo, ".git", "hooks", "pre-commit");
    mkdirSync(join(repo, ".git", "hooks"), { recursive: true });
    writeFileSync(hook, `#!/bin/sh\necho '${HOOK_LINE}' >&2\nexit 1\n`, { mode: 0o755 });
    writeFileSync(join(cwd, "src", "c.ts"), "export const c = 1\n");
    const head = git(repo, "rev-parse", `remote/${laneId}`).out;
    const parked = await post("commit", { node: NODE, task: TASK, message: "Add c" });
    assert(parked.ok && typeof parked.data!.waiting === "string", `the hooked commit did not park: ${JSON.stringify(parked)}`);
    fleet.answerAsk(laneId, String(parked.data!.waiting), false);
    const denied = await until(async () => { const s = await post("status", { node: NODE, task: TASK }); const c = s.data?.commit as { waiting: unknown; last: { refused?: string } | null }; return c && !c.waiting && c.last ? c.last : null; }, "the denied commit");
    assert(denied.refused === "not-approved" && git(repo, "rev-parse", `remote/${laneId}`).out === head, "a denied commit changed the branch");
    const again = await post("commit", { node: NODE, task: TASK, message: "Add c" });
    fleet.answerAsk(laneId, String(again.data!.waiting), true);
    const hooked = await until(async () => { const s = await post("status", { node: NODE, task: TASK }); const c = s.data?.commit as { waiting: unknown; last: { refused?: string } | null }; return c && !c.waiting && c.last ? { last: c.last, failure: s.data!.failure as { output: string } | null } : null; }, "the allowed commit");
    assert(hooked.last.refused === "hook" && hooked.failure?.output.includes(HOOK_LINE) && git(repo, "rev-parse", `remote/${laneId}`).out === head, "the hook did not run or its refusal was lost");
    const fix = await post("fix", { node: NODE, task: TASK });
    assert(fix.ok, `fix: ${fix.error}`);
    await until(() => fleet.laneTranscript(laneId).some((t) => t.role === "user" && t.text.includes(HOOK_LINE)), "the repair turn");
    await until(() => fleet.laneRunning(laneId) !== true && !spoke.lanes.get(laneId)?.inFlight, "the repair turn to end");
    rmSync(hook);
    git(cwd, "reset", "-q"); // what the denied and refused commits staged stays as work for the UI pass
    say("5 hook", { denied: denied.refused, allowed: hooked.last.refused, hook: HOOK_LINE, fix: "one repair turn" });

    // ── THE UI ───────────────────────────────────────────────────────────────────────────────────────────
    const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
    const url = process.env.LUCID_DEMO_URL;
    if (!browserURL || !url) { console.log("[remotechg] UI: set LUCID_DEMO_BROWSER_URL and LUCID_DEMO_URL to run the real-UI proof"); return; }
    assert(new URL(url).hostname === "127.0.0.1", "LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
    await ui({ browserURL, url, hubCall: async (path, method, body) => {
      const req = new Request(`http://127.0.0.1${path}`, method === "GET" ? {} : { method, body });
      const p = new URL(req.url).pathname;
      const res = p.startsWith("/api/remote-changes/") ? await handleRemoteChanges(req, p, hub) : await handleRemoteSpokes(req, p, spokesDeps);
      return res ? { status: res.status, body: await res.text() } : { status: 404, body: "{}" };
    }, repo, cwd, laneId });
  } finally {
    fleet.stopAll();
    try { rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 }); } catch (e) { console.error(`cleanup: ${root} not removed (${(e as Error).message})`); }
  }
}

interface UiCtx {
  browserURL: string;
  url: string;
  hubCall: (path: string, method: string, body: string | undefined) => Promise<{ status: number; body: string }>;
  repo: string;
  cwd: string;
  laneId: string;
}

async function ui(c: UiCtx): Promise<void> {
  mkdirSync(OUT, { recursive: true });
  // Loaded only for the UI pass, as every real-UI demo does: the harness steps run where puppeteer-core is absent.
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ browserURL: c.browserURL, defaultViewport: null, protocolTimeout: 180_000 });
  const page = (await browser.pages()).find((p) => p.url().startsWith(c.url)) ?? await browser.newPage();
  const errors: string[] = [];
  page.on("pageerror", (e) => errors.push(String((e as Error)?.message ?? e)));
  await page.setRequestInterception(true);
  page.on("request", (req) => {
    const u = new URL(req.url());
    if (u.origin !== new URL(c.url).origin || !(u.pathname === "/api/remote-spokes" || u.pathname.startsWith("/api/remote-spokes/") || u.pathname.startsWith("/api/remote-changes/"))) { void req.continue(); return; }
    void c.hubCall(`${u.pathname}${u.search}`, req.method(), req.postData()).then((r) => req.respond({ status: r.status, contentType: "application/json", body: r.body }));
  });
  const cdp = await page.target().createCDPSession();
  const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 4; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll<HTMLButtonElement>(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(250); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  const press = async (label: string, sel: string) => {
    const at = await until(() => page.evaluate((s) => {
      const el = document.querySelector<HTMLButtonElement>(s);
      if (!el || el.closest("[hidden]") || el.disabled) return null;
      el.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = el.getBoundingClientRect();
      if (!r.width || !r.height) return null;
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      const hit = document.elementFromPoint(x, y);
      return { x, y, top: !!hit && el.contains(hit), under: hit ? `${hit.tagName.toLowerCase()}.${String((hit as HTMLElement).className ?? "").split(" ")[0]}` : "none" };
    }, sel), `${label}: ${sel} never showed`);
    assert(at.top, `${label}: ${sel} is covered by ${at.under}`);
    await page.mouse.click(at.x, at.y);
  };
  const text = (sel: string) => page.evaluate((s) => { const n = document.querySelector(s); return n && !n.closest("[hidden]") ? (n.textContent || "").trim() : ""; }, sel);
  const audit = async (label: string, stage: string) => {
    for (const [root, what] of [[".fleet-card.rs-lane .rs-lane-head", "the remote card's header"], [".dnr-panel", "the Review changes dialog"], [".popover .gitai", "the commit panel"]] as const) {
      if (!(await page.$(root))) continue;
      const boxes = await page.evaluate(auditBoxes, root, MIN_GAP) as string[];
      assert(boxes.length === 0, `${label} ${stage}: auditBoxes on ${what}:\n${boxes.join("\n")}`);
    }
  };
  const focused = (sel: string) => page.evaluate((s) => { const e = document.querySelector(s); return !!e && document.activeElement === e; }, sel);
  try {
    await page.goto(c.url, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 60_000 });
    await clearGates();
    for (const size of SIZES) {
      const label = size.name;
      // Work for this pass to commit, written on the spoke.
      writeFileSync(join(c.cwd, "src", `${label}.ts`), `export const ${label} = "${label}";\n`);
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await clearGates();
      if (!(await page.evaluate(() => (document.querySelector("#fleetGrid")?.getBoundingClientRect().width ?? 0) > 0))) await press(label, "#ctFleet");
      const changes = ".fleet-card.rs-lane [data-rs-lane-changes]";
      await press(label, changes);
      await until(() => page.$(".dnr-panel"), `${label}: the remote card's Changes button did not open Review changes`, 5000);
      assert((await text(".dnr-panel [data-dnr-where]")) === `runs on ${SPOKE}`, `${label}: the dialog does not say where the agent runs`);
      await until(() => page.evaluate((f) => [...document.querySelectorAll(".dnr-path")].some((p) => p.textContent === f), `src/${label}.ts`), `${label}: the spoke's files never showed`, 30_000);
      await audit(label, "review");
      await page.screenshot({ path: `${OUT}/${label}-1-review.png` });
      await press(label, ".dnr-panel [data-dnr-commit]");
      await until(() => page.$(".popover .gitai"), `${label}: Commit did not open the commit panel`, 5000);
      await until(async () => (await text(".gitai [data-gitai-where]")).startsWith(`Runs on ${SPOKE}`), `${label}: the panel does not say where the commit runs`);
      await until(async () => /changed file/.test(await text(".gitai [data-gitai-staged]")), `${label}: the panel lists no changed files`);
      await audit(label, "commit panel");
      const message = `Commit from the hub (${label})`;
      await page.$eval(".gitai [data-gitai-msg]", (m) => (m as HTMLTextAreaElement).focus());
      await page.keyboard.type(message);
      await press(label, ".gitai [data-gitai-commit]");
      await until(async () => /^Committed [0-9a-f]+\.$/.test(await text(".gitai [data-gitai-note]")), `${label}: the commit was not reported`, 60_000);
      assert(git(c.repo, "log", "-1", "--format=%s", `remote/${c.laneId}`).out === message, `${label}: the commit is not on the spoke's review branch`);
      await audit(label, "committed");
      await page.screenshot({ path: `${OUT}/${label}-2-committed.png` });
      await page.$eval(".gitai [data-gitai-msg]", (m) => (m as HTMLTextAreaElement).focus());
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover .gitai")), `${label}: Escape did not close the panel`, 3000);
      assert(await page.$(".dnr-panel"), `${label}: the first Escape closed the dialog too`);
      assert(await focused(".dnr-panel [data-dnr-commit]"), `${label}: closing the panel did not return focus to Commit`);
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".dnr-panel")), `${label}: the second Escape did not close the dialog`, 3000);
      assert(await focused(changes), `${label}: closing the dialog did not return focus to the Changes button`);
      say(`UI ${label}`, { changesTopmost: true, where: `runs on ${SPOKE}`, committed: message });
    }
    assert(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await page.setRequestInterception(false).catch(() => {});
    await browser.disconnect();
  }
}

await main();
console.log("[remotechg] OK");
