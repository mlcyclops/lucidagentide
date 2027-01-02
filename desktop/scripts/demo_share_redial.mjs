// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_share_redial.mjs
//
// Real-UI proof of the two states the Rust engine adds to the window, with real mouse and keyboard input against an
// ISOLATED QA engine (start_qa_fleet.mjs; never a user's session):
//   1. the Join panel when the link to the host drops and comes back. Real frames are proven by
//      native/crates/lucid-engine/tests/real_share.ts; here the page gets the same frames from a stand-in stream:
//      Watching, then Reconnecting with the reason (a typed prompt stays, the live dot is off, Leave and Send are on
//      top), then Watching again, then the notice that only watching is left, then Escape to the pill;
//   2. a scheduled job whose last run ended "interrupted": its pill, and the run in History.
// Each state is checked in light and dark at 940x600, 1320x860, 1920x1080 and 2560x1440, the panel also at its
// narrowest width: auditBoxes, no text cut, every button topmost at its center.
//
// Run: bun desktop/scripts/demo_share_redial.mjs
// Env: LUCID_DEMO_PORT (engine, default 7861), LUCID_DEMO_CDP_PORT (browser, default 9371), LUCID_DEMO_CHROME,
// LUCID_DEMO_HEADLESS=1, LUCID_DEMO_SHOTS=<folder> (a picture of each state).

import { spawn, spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import puppeteer from "puppeteer-core";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const DESKTOP = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const ENGINE_PORT = Number(process.env.LUCID_DEMO_PORT ?? 7861);
const CDP_PORT = Number(process.env.LUCID_DEMO_CDP_PORT ?? 9371);
const SHOTS = process.env.LUCID_DEMO_SHOTS;
const SIZES = [[1320, 860], [940, 600], [1920, 1080], [2560, 1440]];
const LOST = "connection lost - retrying (the relay closed the connection: 1006 abnormal closure)";
/** WATCHING_ONLY of native/crates/lucid-relay-client/src/guest.rs. */
const WATCH_ONLY = "the host's room was closed and opened again: you are watching only. To drive the session again, join once more with your invite link";
const DRAFT = "please also run the slow tests";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const log = (...a) => console.log("[share-redial]", ...a);

function killTree(child) {
  if (!child || child.exitCode !== null) return;
  if (process.platform === "win32") spawnSync("taskkill", ["/pid", String(child.pid), "/T", "/F"], { stdio: "ignore", windowsHide: true });
  else { try { process.kill(-child.pid, "SIGTERM"); } catch { child.kill("SIGTERM"); } }
}

function startEngine() {
  return new Promise((ok, fail) => {
    const child = spawn(process.execPath, [join(DESKTOP, "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(ENGINE_PORT)], {
      cwd: resolve(DESKTOP, ".."), stdio: ["ignore", "pipe", "pipe"], detached: process.platform !== "win32", windowsHide: true,
    });
    let out = "";
    const timer = setTimeout(() => { killTree(child); fail(new Error(`the QA engine was not ready in 180 s:\n${out}`)); }, 180_000);
    child.stdout.on("data", (b) => { out += b.toString(); if (out.includes("QA fleet engine ready")) { clearTimeout(timer); ok(child); } });
    child.stderr.on("data", (b) => { out += b.toString(); });
    child.on("exit", (code) => { clearTimeout(timer); fail(new Error(`the QA engine exited (${code}):\n${out}`)); });
  });
}

function browserPath() {
  const list = [
    process.env.LUCID_DEMO_CHROME, "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe", "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium", "/usr/bin/chromium-browser",
  ];
  const hit = list.find((p) => p && existsSync(p));
  assert(hit, "no Chrome or Edge found: set LUCID_DEMO_CHROME");
  return hit;
}

/** In the page, before its own scripts: /api/collab/join answers with a stream the demo writes, and the list of jobs
 *  says that the last run of each was interrupted. Everything else goes to the engine. */
function standIns(note) {
  const real = window.fetch.bind(window);
  window.fetch = async (input, init) => {
    const path = new URL(typeof input === "string" ? input : (input.url ?? String(input)), location.href).pathname;
    if (path === "/api/collab/join") {
      const body = new ReadableStream({ start(c) { window.__guest = (f) => c.enqueue(new TextEncoder().encode(`${JSON.stringify(f)}\n`)); } });
      return new Response(body, { headers: { "content-type": "application/x-ndjson" } });
    }
    const res = await real(input, init);
    if (path !== "/api/jobs" || (init?.method ?? "GET") !== "GET") return res;
    const json = await res.json();
    for (const j of (json.data ?? json).jobs ?? []) {
      const startedAt = new Date(2026, 11, 31, 3, 0).getTime();
      Object.assign(j, { lastOutcome: "interrupted", lastRunAt: startedAt, history: [{ startedAt, endedAt: startedAt + 7 * 60_000, outcome: "interrupted", note }] });
    }
    return Response.json(json, { status: res.status });
  };
}

async function passGates(page) {
  const sels = ["#roleGateSkip", "#emailGateSkip", "#govGate [data-gov='no']", "#provChoice [data-prov='later']", "[data-coach-skip]"];
  await page.waitForSelector(sels[0], { visible: true, timeout: 60_000 }); // a fresh home always asks for the role first
  for (let i = 0, quiet = 0; i < 80 && quiet < 6; i++) {
    let hit = false;
    for (const s of sels) {
      const h = await page.$(s);
      if (h && (await h.evaluate((n) => n.getClientRects().length > 0).catch(() => false))) { await h.click().catch(() => {}); hit = true; await pause(500); }
    }
    quiet = hit ? 0 : quiet + 1;
    await pause(400);
  }
}

async function run(page, fleet) {
  const until = async (read, what, ms = 10_000) => {
    for (const end = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    n.scrollIntoView({ block: "nearest" });
    const r = n.getBoundingClientRect();
    if (r.width === 0) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const at = document.elementFromPoint(x, y);
    return { x, y, top: !!at && (at === n || n.contains(at)) };
  }, sel);
  const onTop = async (sel) => {
    const c = await until(() => center(sel), `not on screen: ${sel}`);
    assert(c.top, `covered at its center: ${sel}`);
    return c;
  };
  const click = async (sel) => { const c = await onTop(sel); await page.mouse.click(c.x, c.y); await pause(150); };
  const say = (frame) => page.evaluate((f) => window.__guest(f), frame);
  const text = (sel) => page.$eval(sel, (n) => n.textContent.replace(/\s+/g, " ").trim());

  /** `check` in both themes at every size. */
  const everywhere = async (label, root, whole, check) => {
    const themes = new Set();
    for (const scheme of ["dark", "light"]) {
      await page.evaluate((id) => { document.documentElement.dataset.theme = id; }, `lucid-${scheme}`);
      for (const [width, height] of SIZES) {
        await page.setViewport({ width, height });
        await pause(250);
        await dismissToasts();
        const where = `${label}, ${scheme}, ${width}x${height}`;
        themes.add(await page.$eval(root, (n) => getComputedStyle(n).backgroundColor));
        const bad = await page.evaluate(auditBoxes, root, MIN_GAP);
        assert(bad.length === 0, `auditBoxes (${where}):\n  ${bad.join("\n  ")}`);
        const cut = await page.$$eval(whole, (ns) => ns.filter((n) => n.scrollWidth > n.clientWidth + 1).map((n) => n.textContent.trim()));
        assert(cut.length === 0, `text is cut (${where}): ${cut.join(" | ")}`);
        const squeezed = await page.$$eval(whole, (ns) => ns.flatMap((n) => [...n.querySelectorAll(":scope > .ic")]).filter((i) => i.getBoundingClientRect().width < 12.5).length);
        assert(squeezed === 0, `an icon is squeezed by the text beside it (${where})`);
        await check(where);
        if (SHOTS) await page.screenshot({ path: join(SHOTS, `${label.replaceAll(" ", "-")}-${scheme}-${width}.png`) });
      }
    }
    assert(themes.size === 2, `${label}: light and dark look the same`);
    await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
    await pause(250);
    log(`clean in both themes at ${SIZES.length} sizes: ${label}`);
  };

  // 1. The Join panel.
  await dismissToasts();
  await click("#railShare");
  await click("[data-open-join]");
  await click("#joinLink");
  await page.keyboard.type("wss://relay.example/r/room.secret");
  await click("[data-join-connect]");
  await until(() => page.evaluate(() => !!window.__guest), "Connect did not ask the engine");
  const participants = [{ name: "Ada", role: "host" }, { name: "Grace", role: "guest" }];
  await say({ kind: "welcome", header: { title: "Release checks", hostName: "Ada", model: "claude-sonnet" }, readOnly: false, participants, transcript: [{ role: "user", text: "Run the checks" }, { role: "assistant", text: "All of them pass." }] });
  await until(async () => (await text("#joinModal .join-head")).startsWith("Watching"), "the panel does not watch");
  const live = () => page.$eval("#joinDockDot", (n) => n.classList.contains("on"));
  assert(await live(), "the live dot is off while watching");

  await click("#joinPrompt");
  await page.keyboard.type(DRAFT);
  await say({ kind: "notice", message: LOST, redialing: true });
  await until(async () => (await text("#joinModal .join-head")).startsWith("Reconnecting"), "a lost link is not shown");
  const lost = async () => {
    assert((await text("#joinDockTitle")) === "Reconnecting \u00b7 Release checks", "the title does not say Reconnecting");
    assert((await text("#joinModal .join-ended")) === LOST, "the reason is not shown");
    assert(!(await live()), "the live dot is on without a link");
    assert((await page.$eval("#joinPrompt", (n) => n.value)) === DRAFT, "the typed prompt is gone");
    await onTop("[data-join-leave]");
    await onTop("[data-join-send]");
  };
  const whole = "#joinModal .join-ended, #joinModal .join-head";
  await everywhere("reconnecting", "#joinModal", whole, lost);

  // The narrowest panel: its right edge dragged far to the left.
  const edge = await page.$eval("#joinModal", (n) => { const r = n.getBoundingClientRect(); return { x: r.right - 2, y: r.top + r.height / 2, left: r.left }; });
  await page.mouse.move(edge.x, edge.y);
  await page.mouse.down();
  await page.mouse.move(edge.left + 40, edge.y, { steps: 8 });
  await page.mouse.up();
  const narrow = await page.$eval("#joinModal", (n) => n.getBoundingClientRect().width);
  assert(narrow < edge.x - edge.left, "the panel did not get narrower");
  await everywhere(`reconnecting narrow`, "#joinModal", whole, lost);
  log(`the narrowest panel is ${Math.round(narrow)} px`);

  await say({ kind: "state", participants, model: "claude-sonnet", contextPct: null });
  await until(async () => (await text("#joinModal .join-head")).startsWith("Watching"), "the panel does not watch again");
  assert(!(await page.$("#joinModal .join-ended")) && await live(), "the notice stays after the link is back");
  log("back: Watching, no notice, live dot on");

  await say({ kind: "welcome", header: { title: "Release checks", hostName: "Ada", model: "claude-sonnet" }, readOnly: true, participants, transcript: [{ role: "user", text: "Run the checks" }] });
  await say({ kind: "notice", message: WATCH_ONLY, redialing: false });
  await until(async () => (await page.$("#joinModal .join-ended")) && (await text("#joinModal .join-ended")) === WATCH_ONLY, "the notice that only watching is left is not shown");
  await everywhere("watching only", "#joinModal", whole, async () => {
    assert((await text("#joinModal .join-head")).startsWith("Watching") && await live(), "a join that only watches counts as lost");
    assert(!(await page.$("#joinPrompt")), "a join that only watches has a prompt box");
  });

  await say({ kind: "notice", message: LOST, redialing: true });
  await click("#joinDockTitle");
  await page.focus("[data-join-leave]");
  await page.keyboard.press("Escape");
  await until(() => page.$("#joinDockPill"), "Escape did not minimize the panel");
  assert(await page.$eval("#joinModal", (n) => n.hidden), "the panel is still open");
  await click("#joinDockPill");
  assert((await text("#joinModal .join-head")).startsWith("Reconnecting"), "the restored panel lost its state");
  await click("[data-join-close]");
  assert(!(await page.$("#joinModal")), "the panel did not close");
  log("Escape minimizes, the pill restores, Close closes");

  // 2. The interrupted run.
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: "POST", headers: { "content-type": "application/json", "x-lucid-token": t }, body: JSON.stringify(b) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body, token);
  const spawned = await api("/api/fleet/spawn", { cwd: fleet.workspace, name: "nightly-agent" });
  const laneId = (spawned?.lane ?? spawned)?.id;
  assert(laneId, `could not start the QA agent: ${JSON.stringify(spawned)}`);
  let job = null;
  try {
    job = await api("/api/jobs", { name: "Nightly summary", prompt: "Summarize the new commits", cron: "0 3 * * *", armed: true, autoApprove: false, maxMinutes: 30, missed: "skip", target: { laneId, name: "nightly-agent", cwd: fleet.workspace } });
    assert(job?.id, `could not save the QA job: ${JSON.stringify(job)}`);
    await page.keyboard.down("Control"); await page.keyboard.press("KeyK"); await page.keyboard.up("Control");
    await until(() => page.$('.palette.show input[name="command-search"]'), "Ctrl+K did not open the command palette");
    await page.keyboard.type("Scheduled jobs");
    await until(() => page.evaluate(() => {
      const it = [...document.querySelectorAll(".palette.show .pal-item")].find((n) => n.querySelector(".t")?.textContent?.trim() === "Scheduled jobs");
      it?.setAttribute("data-demo-jobs-item", "");
      return !!it;
    }), "the palette has no Scheduled jobs command");
    await click(".palette.show [data-demo-jobs-item]");
    const row = `#jobsModal .job-row[data-job="${job.id}"]`;
    await until(() => page.$(row), "the job is not in the sheet");
    await dismissToasts();
    await click(`${row} [data-job-hist]`);
    await everywhere("interrupted job", "#jobsModal .jobs-card", `${row} .job-run-h`, async () => {
      assert((await text(`${row} .job-head .pill`)) === "interrupted", "the row does not say that the run was interrupted");
      const run = await text(`${row} .job-run`);
      assert(run.includes("Interrupted") && run.includes("7 min"), `History reads "${run}"`);
      await onTop(`${row} .job-run`);
    });
    await page.keyboard.press("Escape");
    await until(async () => !(await page.$("#jobsModal")), "Escape did not close the sheet");
  } finally {
    if (job?.id) await api("/api/jobs/delete", { id: job.id }).catch(() => {});
    await api("/api/fleet/stop", { laneId }).catch(() => {});
    await api("/api/fleet/remove", { laneId }).catch(() => {});
  }
}

const profile = mkdtempSync(join(tmpdir(), `lucid-qa-redial-browser-${CDP_PORT}-`));
let engine = null, chrome = null, browser = null, failed = false;
try {
  if (SHOTS) mkdirSync(SHOTS, { recursive: true });
  const built = spawnSync(process.execPath, ["run", "build-renderer"], { cwd: DESKTOP, stdio: "ignore", windowsHide: true });
  assert(built.status === 0, "bun run build-renderer failed");
  engine = await startEngine();
  const fleet = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${ENGINE_PORT}`, "fleet.json"), "utf8"));
  const served = await (await fetch(new URL("/app.js", fleet.url))).text();
  assert(served.includes("Reconnecting"), "the served app.js has no Reconnecting: a stale bundle");
  log("the served app.js is this tree's");
  // puppeteer.launch reads the browser's output for its address, which does not arrive under Bun: start it and attach.
  chrome = spawn(browserPath(), [
    `--remote-debugging-port=${CDP_PORT}`, `--user-data-dir=${profile}`, "--no-first-run", "--no-default-browser-check", "--disable-background-timer-throttling",
    "--disable-renderer-backgrounding", ...(process.env.LUCID_DEMO_HEADLESS === "1" ? ["--headless=new"] : []), "about:blank",
  ], { stdio: "ignore", detached: process.platform !== "win32" });
  for (const end = Date.now() + 60_000; !browser; await pause(500)) {
    browser = await puppeteer.connect({ browserURL: `http://127.0.0.1:${CDP_PORT}`, defaultViewport: null, protocolTimeout: 300_000 }).catch(() => null);
    assert(browser || Date.now() < end, "could not attach to the browser");
  }
  const page = (await browser.pages())[0] ?? await browser.newPage();
  const errors = [];
  page.on("pageerror", (err) => errors.push(String(err?.message ?? err)));
  await page.evaluateOnNewDocument(standIns, "the run's end was not recorded: LUCID was restarted or the job changed hands while it ran");
  await page.setViewport({ width: SIZES[0][0], height: SIZES[0][1] });
  await page.goto(fleet.url, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#ctFleet", { timeout: 60_000 });
  await passGates(page);
  await run(page, fleet);
  assert(errors.length === 0, `page errors:\n  ${errors.join("\n  ")}`);
  log("PASS");
} catch (e) {
  failed = true;
  console.error("[share-redial] FAIL:", e instanceof Error ? e.message : e);
  if (SHOTS) await (await browser?.pages())?.[0]?.screenshot({ path: join(SHOTS, "failed.png") }).catch(() => {});
} finally {
  await browser?.close().catch(() => {});
  killTree(chrome);
  killTree(engine);
  await pause(1000);
  try { rmSync(profile, { recursive: true, force: true, maxRetries: 5, retryDelay: 300 }); } catch { /* a browser file still held */ }
}
process.exit(failed ? 1 : 0);
