// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_desk_polish_1.mjs
//
// Real-browser proof for ADR-0860 (scheduled runs: model, history, report) and ADR-0861 (Fleet restore, the mic inside the
// prompt box, plugin apps in Preview and in the browser, the preview mute), with real mouse and keyboard input in a wide
// (1600x1000) and a narrow (1100x800) window:
//   1. Fleet, Side by side: three agents, one edge dragged so the shares differ; Minimize pours the dock into its pill,
//      a click on the pill brings it back, and every card has the size and place it had;
//   2. a lane's mic: inside the prompt box, Send's size, topmost; gone once there is text; Ctrl+D dictates into a box with
//      text, the waveform is inside the box and does not cover the text;
//   3. the Agent module: Change folder sits under Activate; the schedule form's Model starts on the main composer's
//      model; a schedule with a picked model and a report saves both, runs, and its folded history opens to a row that
//      says Succeeded with the path of a report that exists and holds the agent's own findings;
//   4. Preview: a plugin app is laid out at desktop width inside the panel, its Browser button opens the running app in
//      a browser tab, and so does Open in browser in the Plugins drawer;
//   5. Preview: Mute silences a page's media element and Web Audio while the page still reads its own values, survives a
//      reload of the page, and gives the sound back.
// Each changed surface passes auditBoxes. Every lane, job and plugin it makes is removed at the end.
//
// Setup (never a user's session): QA_AGENT_MODEL=anthropic/claude-opus-5-5,anthropic/claude-haiku-5-5 bun
// desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811 (two models to pick from), and a Chrome with a CDP port and a
// fake microphone (--use-fake-ui-for-media-stream --use-fake-device-for-media-stream).
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_desk_polish_1.mjs
// LUCID_DEMO_SHOTS=<dir> also saves a screenshot of each surface.

import { createHash } from "node:crypto";
import { mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const norm = (p) => { const s = String(p).trim().replace(/[\\/]+/g, "/"); return (s.length > 1 ? s.replace(/\/$/, "") : s).toLowerCase(); };
const PLUGIN = "demo-desk-app";

/** A page that plays an endless tone through Web Audio and a looping media element, and keeps what the mute touches. */
const SOUND_PAGE = `<!doctype html><html><head><title>Sound</title></head><body><h1>Sound page</h1><audio id="a" loop></audio><script>
var pcm=new Uint8Array(8044),v=new DataView(pcm.buffer);"RIFF".split("").forEach(function(c,i){pcm[i]=c.charCodeAt(0)});v.setUint32(4,8036,true);"WAVEfmt ".split("").forEach(function(c,i){pcm[8+i]=c.charCodeAt(0)});v.setUint32(16,16,true);v.setUint16(20,1,true);v.setUint16(22,1,true);v.setUint32(24,8000,true);v.setUint32(28,8000,true);v.setUint16(32,1,true);v.setUint16(34,8,true);"data".split("").forEach(function(c,i){pcm[36+i]=c.charCodeAt(0)});v.setUint32(40,8000,true);for(var i=44;i<8044;i++)pcm[i]=128+60*Math.sin(i/4);
var a=document.getElementById("a");a.src=URL.createObjectURL(new Blob([pcm],{type:"audio/wav"}));
var ctx=new AudioContext(),gains=[],make=ctx.createGain.bind(ctx);ctx.createGain=function(){var g=make();gains.push(g);return g};
var o=ctx.createOscillator();o.connect(ctx.destination);o.start();document.body.addEventListener("click",function(){a.play();ctx.resume()});
</script></body></html>`;

/** Install a small web plugin straight into the QA engine's own data folder (the store and the installer are not what
 *  this checks). Its page reports the width it is laid out at. */
function writePlugin(root) {
  const dir = join(root, "data", "plugins", PLUGIN, "1.0.0");
  const files = {
    LICENSE: "test fixture\n",
    "app/index.html": `<!doctype html><html><head><title>Desk app</title><link rel="stylesheet" href="app.css"></head><body><main id="m"></main><script src="app.js"></script></body></html>`,
    "app/app.css": "body{margin:0;font:16px sans-serif;background:#123;color:#fff}main{padding:24px}",
    "app/app.js": `const p=()=>{document.getElementById("m").textContent="Desk app at "+innerWidth+" px"};addEventListener("resize",p);p();`,
  };
  for (const [rel, body] of Object.entries(files)) { mkdirSync(join(dir, rel, ".."), { recursive: true }); writeFileSync(join(dir, rel), body); }
  writeFileSync(join(dir, "lucid-plugin.json"), JSON.stringify({
    schema: 1, id: PLUGIN, name: "Desk App", version: "1.0.0", publisher: "QA", license: "test", tier: "premium", section: "civilian", kind: "web",
    entry: { root: "app", index: "index.html" }, permissions: ["network:loopback"],
    files: Object.fromEntries(Object.entries(files).map(([k, b]) => [k, createHash("sha256").update(b).digest("hex")])),
  }));
  writeFileSync(join(root, "data", "plugins", PLUGIN, "current.json"), JSON.stringify({ id: PLUGIN, version: "1.0.0", installedAt: new Date().toISOString(), signed: false, source: "private" }));
}

export async function verifyDeskPolish(page) {
  const browser = page.browser();
  const base = new URL(page.url()).origin;
  const port = new URL(base).port;
  const fleet = JSON.parse(readFileSync(join(process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null, token);
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const until = async (read, what, ms = 15_000) => {
    for (const end = Date.now() + ms; ; await pause(120)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const clearGates = async () => {
    for (let i = 0, idle = 0; i < 40 && idle < 5; i++) { // gates can appear late on a cold engine
      const skip = await page.$("#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]");
      if (!skip) { idle++; await pause(300); continue; }
      idle = 0;
      await skip.click().catch(() => {});
      await pause(300);
    }
    await dismissToasts();
  };
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    n.scrollIntoView({ block: "nearest" });
    const r = n.getBoundingClientRect();
    if (r.width === 0) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2, at = document.elementFromPoint(x, y);
    return { x, y, top: !!at && (at === n || n.contains(at)), by: at ? `${at.tagName}.${at.className}` : "nothing" };
  }, sel);
  const clickReal = async (sel, what) => {
    let c = await until(() => center(sel), `${what}: not on screen (${sel})`);
    if (!c.top) { await dismissToasts(); await pause(400); c = await center(sel); }
    assert(c?.top, `${what}: covered at its center by ${c?.by} (${sel})`);
    await page.mouse.click(c.x, c.y);
    await pause(250);
  };
  const audit = async (sel, what) => { const v = await page.evaluate(auditBoxes, sel, MIN_GAP); assert(v.length === 0, `${what}: auditBoxes:\n${v.join("\n")}`); };
  const shot = async (name) => { const dir = process.env.LUCID_DEMO_SHOTS; if (dir) { mkdirSync(dir, { recursive: true }); await page.screenshot({ path: join(dir, `${name}.png`) }); } };

  const agents = join(fleet.root, "workspace", "agents");
  const folder = join(agents, "report-alpha");
  mkdirSync(folder, { recursive: true });
  const soundPage = join(fleet.workspace, "sound.html");
  writeFileSync(soundPage, SOUND_PAGE);
  writePlugin(fleet.root);
  const id = norm(folder);
  const lanesBefore = new Set(((await api("/api/fleet/status"))?.lanes ?? []).map((l) => l.id));
  const cdp = await page.createCDPSession();
  const results = [];
  try {
    await page.evaluate((d) => {
      localStorage.setItem("lucid.agents.v1", JSON.stringify(d)); localStorage.setItem("lucid.rail.view", "agents");
      localStorage.setItem("lucid.fleetHome.v1", "grid"); localStorage.setItem("lucid.previewMuted", "0");
    }, { v: 1, agents: [{ id, path: folder, name: "Report Alpha", theme: "lucid", hue: 145, saved: true }], hidden: [], manual: false, main: null });
    const lanes = [];
    for (let i = 0; i < 3; i++) lanes.push((await api("/api/fleet/spawn", { name: `polish-${i + 1}`, cwd: fleet.workspace })).lane.id);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 60_000 });
    await clearGates();
    const theme = process.env.LUCID_DEMO_THEME; // a data-theme id, to look at the shots in another theme
    if (theme) await page.evaluate((t) => { const r = document.documentElement; new MutationObserver(() => { if (r.dataset.theme !== t) r.dataset.theme = t; }).observe(r, { attributes: true }); r.dataset.theme = t; }, theme);

    for (const size of SIZES) {
      const label = size.name;
      const out = { size: label };
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(600);

      // ── 1. minimize and restore ──
      await clickReal("#ctFleet", `${label}: Fleet`);
      const card = (l) => `#fleetDock .fleet-card[data-lane="${l}"]`;
      await until(() => page.$(card(lanes[2])), `${label}: the third agent's card`);
      await pause(900);
      const rects = () => page.evaluate((ids) => ids.map((l) => { const r = document.querySelector(`#fleetDock .fleet-card[data-lane="${l}"]`).getBoundingClientRect(); return [r.left, r.top, r.width, r.height].map(Math.round); }), lanes);
      const edge = await page.$eval(`${card(lanes[0])} [data-card-rz="s"]`, (n) => { const r = n.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; });
      await page.mouse.move(edge.x, edge.y); await page.mouse.down(); await page.mouse.move(edge.x, edge.y + 40, { steps: 6 }); await page.mouse.up();
      await pause(400);
      const before = await rects();
      assert(before.every((r) => r[2] >= 250), `${label}: the cards were narrow before minimizing (${JSON.stringify(before)})`);
      await clickReal("#fleetDock [data-dock-min]", `${label}: Minimize`);
      await until(() => page.evaluate(() => document.getElementById("fleetDock").hidden), `${label}: the dock did not minimize`);
      await pause(500);
      await clickReal("#fleetDockPill", `${label}: the pill`);
      await until(() => page.evaluate(() => { const d = document.getElementById("fleetDock"); return !d.hidden && !d.classList.contains("genie-anim"); }), `${label}: the dock did not come back`);
      await pause(3200); // and it stays put through a status poll
      const after = await rects();
      assert(after.every((r, i) => r.every((v, k) => Math.abs(v - before[i][k]) <= 1)), `${label}: the cards moved: ${JSON.stringify(before)} became ${JSON.stringify(after)}`);
      out.restore = `3 cards back at ${after.map((r) => `${r[2]}x${r[3]}`).join(", ")}`;

      // ── 2. the mic inside the prompt box ──
      const box = `${card(lanes[0])} .fleet-prompt`, mic = `${box} [data-fleet-mic]`, input = `${box} [data-fleet-input]`;
      await page.$eval(input, (t) => { t.value = ""; });
      const geo = () => page.evaluate((c) => {
        const q = (s) => { const n = document.querySelector(`${c} ${s}`); const r = n.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height }; };
        return { box: q(".fleet-prompt"), mic: q("[data-fleet-mic]"), send: q("[data-fleet-send]"), input: q("[data-fleet-input]"), wave: q("[data-fleet-wave]") };
      }, card(lanes[0]));
      const within = (a, b) => a.l >= b.l - 0.5 && a.r <= b.r + 0.5 && a.t >= b.t - 0.5 && a.b <= b.b + 0.5;
      let g = await geo();
      assert(g.mic.w === g.send.w && g.mic.h === g.send.h && g.mic.w >= 28, `${label}: the mic is ${g.mic.w}x${g.mic.h}, Send ${g.send.w}x${g.send.h}`);
      assert(within(g.mic, g.box), `${label}: the mic is not inside the prompt box`);
      assert((await center(mic))?.top, `${label}: the mic is covered`);
      await audit(`${card(lanes[0])} .fleet-compose`, `${label}: the lane's bar`);
      await shot(`${label}-1-fleet`);
      await clickReal(input, `${label}: the prompt box`);
      await page.keyboard.type("Check the login flow");
      g = await geo();
      assert(g.mic.w === 0, `${label}: the mic is still there over typed text`);
      await page.keyboard.down("Control"); await page.keyboard.press("d"); await page.keyboard.up("Control");
      await until(() => page.$(`${mic}.recording`), `${label}: Ctrl+D did not start dictation`);
      await pause(500);
      g = await geo();
      assert(g.wave.w > 60 && within(g.wave, g.box) && within(g.mic, g.box), `${label}: the waveform is not inside the prompt box (${JSON.stringify(g)})`);
      assert(g.wave.t >= g.input.b - 0.5, `${label}: the waveform covers the text`);
      await shot(`${label}-2-dictating`);
      await clickReal(mic, `${label}: stop dictation`);
      await until(() => page.evaluate((s) => !document.querySelector(s).classList.contains("recording"), mic), `${label}: dictation did not stop`);
      await page.$eval(input, (t) => { t.value = ""; });
      out.mic = `${g.send.w}px, inside, hidden while typing, waveform inside`;
      await clickReal("#fleetDock [data-dock-min]", `${label}: Minimize`);
      await until(() => page.evaluate(() => document.getElementById("fleetDock").hidden), `${label}: the dock did not minimize`);

      // ── 3. the Agent module: order, model, report, history ──
      await dismissToasts();
      await clickReal(`.agr-list .agr-tile[data-agent="${id}"]`, `${label}: the Agent's box`);
      await until(() => page.$(".agr-pop.show .agr-sub.open"), `${label}: the module did not open`);
      const order = await page.$$eval(".agr-pop.show .agr-acts [data-act]", (ns) => ns.map((n) => n.dataset.act));
      assert(order.join() === "rename,activate,schedule,folder,remove", `${label}: the module's order is ${order.join()}`);
      await shot(`${label}-3-module`);
      await clickReal('.agr-pop.show [data-act="schedule"]', `${label}: Schedule this Agent`);
      await until(() => page.$(".agr-pop.show [data-sched-model]"), `${label}: no Model field`);
      const models = await page.$eval("[data-sched-model]", (s) => ({ value: s.value, all: [...s.options].map((o) => o.value) }));
      const composer = await page.$eval(".titlebar .model-badge", (n) => n.textContent.trim());
      assert(models.all.length > 1, `${label}: the model list is ${JSON.stringify(models)}`);
      assert(composer.includes(models.value.split("/").pop()), `${label}: Model starts on ${models.value}, the main composer uses ${composer}`);
      const other = models.all.find((m) => m !== models.value);
      await page.select("[data-sched-model]", other);
      await clickReal("[data-sched-report]", `${label}: the report option`);
      await clickReal("[data-sched-prompt]", `${label}: the instructions`);
      await page.keyboard.type(`Check the repositories (${label})`);
      await audit(".agr-pop.show", `${label}: the schedule form`);
      await clickReal('.agr-pop.show [data-act="sched-save"]', `${label}: Save schedule`);
      const job = await until(async () => ((await api("/api/jobs"))?.jobs ?? []).find((j) => norm(j.target.cwd) === id), `${label}: the engine has no job`);
      assert(job.model === other && job.report === true, `${label}: saved ${job.model} / ${job.report}`);
      await api("/api/jobs/run", { id: job.id });
      const run = await until(async () => { const j = (await api("/api/jobs")).jobs.find((x) => x.id === job.id); return j?.history[0]?.endedAt ? j.history[0] : null; }, `${label}: the run did not end`, 60_000);
      assert(run.outcome === "ok" && run.report, `${label}: the run is ${JSON.stringify(run)}`);
      const html = readFileSync(run.report, "utf8");
      for (const s of ["Two repositories checked, one fix is ready for your OK", "Upgrade the parser to 3.0?", "How the check runs", 'class="bars"']) assert(html.includes(s), `${label}: the report lacks "${s}"`);
      // the list is read when the form opens: leave and come back, as a person would the next morning
      await clickReal('.agr-pop.show [data-act="sched-back"]', `${label}: Back`);
      await clickReal('.agr-pop.show [data-act="schedule"]', `${label}: Schedule this Agent (again)`);
      const fold = `.agr-pop.show [data-sj-runs="${job.id}"]`;
      await until(() => page.$(fold), `${label}: no run history under the schedule`);
      assert(await page.$eval(fold, (n) => n.getAttribute("aria-expanded")) === "false" && !(await page.$(".agr-sj-hist")), `${label}: the history is not folded at first`);
      await clickReal(fold, `${label}: the run history`);
      const row = await page.$eval(".agr-pop.show .agr-sj-hist .job-run", (n) => ({ text: n.textContent, path: n.querySelector("[data-run-copy]")?.dataset.runCopy }));
      assert(row.text.includes("Succeeded") && row.path === run.report, `${label}: the history row is ${JSON.stringify(row)}`);
      assert((await center(".agr-pop.show .agr-sj-hist [data-run-copy]"))?.top, `${label}: Copy path is covered`);
      await audit(".agr-pop.show", `${label}: the unfolded history`);
      await shot(`${label}-4-history`);
      await api("/api/jobs/delete", { id: job.id });
      out.schedule = `starts on the composer's ${models.value}, ran on ${other}, report ${run.report}`;
      await page.keyboard.press("Escape");

      // ── 4. a plugin app in Preview and in the browser ──
      await dismissToasts();
      await clickReal('[data-rail="preview"]', `${label}: Preview`);
      await until(() => page.evaluate(() => !document.getElementById("preview").hidden), `${label}: Preview did not open`);
      await clickReal("#prevPlugins", `${label}: Plugins`);
      await clickReal('[data-plg-tier="installed"]', `${label}: Installed`);
      const opened = async (act, what) => {
        const seen = new Set(browser.targets());
        await act();
        const t = await until(() => browser.targets().find((x) => !seen.has(x) && x.type() === "page"), `${label}: ${what} opened no browser tab`);
        const p = await t.page();
        const text = await until(() => p.evaluate(() => document.getElementById("m")?.textContent ?? "").catch(() => ""), `${label}: ${what}: the app is not in the tab`);
        await p.close();
        await page.bringToFront();
        return text;
      };
      await until(() => page.$(`[data-plg-browser="${PLUGIN}"]`), `${label}: no Open in browser on the installed app`);
      await shot(`${label}-5-drawer`);
      await opened(() => clickReal(`[data-plg-browser="${PLUGIN}"]`, `${label}: Open in browser`), "Open in browser");
      await dismissToasts();
      await clickReal(`[data-plg-iopen="${PLUGIN}"]`, `${label}: Open`);
      const frame = await until(() => page.frames().find((f) => /^http:\/\/(127\.0\.0\.1|localhost):47\d{3}\//.test(f.url())), `${label}: the app's frame`);
      let laidNow = 0;
      const laid = await until(async () => { const w = await frame.evaluate(() => innerWidth).catch(() => 0); laidNow = w; return w >= 1023 ? w : 0; }, `${label}: the app is laid out narrower than a desktop`).catch((e) => { throw new Error(`${e.message} (${laidNow} px)`); });
      const fits = await page.evaluate(() => { const s = document.getElementById("prevStage").getBoundingClientRect(), v = document.getElementById("prevViewport").getBoundingClientRect(); return s.width <= v.width + 1; });
      assert(fits, `${label}: the app is wider than the panel`);
      assert(!(await page.$eval("#prevExternal", (b) => b.hidden || b.disabled)), `${label}: Browser is not offered on a plugin tab`);
      await dismissToasts();
      await audit("#preview .set-head", `${label}: the Preview header`);
      const title = await page.$eval("#preview .set-title", (n) => ({ room: n.clientWidth, word: n.firstElementChild.getBoundingClientRect().left - n.getBoundingClientRect().left }));
      assert(title.word >= -0.5 && title.room >= 60, `${label}: the header's buttons squeeze its title (${JSON.stringify(title)})`);
      await shot(`${label}-6-plugin`);
      await opened(() => clickReal("#prevExternal", `${label}: Browser`), "Browser");
      out.plugin = `laid out at ${laid} px, opens in the browser from the drawer and from Preview`;
      await dismissToasts();
      await clickReal(`#prevTabs [data-close="plugin:${PLUGIN}"]`, `${label}: close the app's tab`);

      // ── 5. mute ──
      await page.$eval("#prevPath", (n) => { n.value = ""; });
      await clickReal("#prevPath", `${label}: the path field`);
      await page.keyboard.type(soundPage);
      await page.keyboard.press("Enter");
      const sound = await until(async () => { for (const f of page.frames()) if (f.url().includes("/api/preview/serve") && await f.$("#a").catch(() => null)) return f; return null; }, `${label}: the sound page did not load`);
      await sound.click("h1");
      await until(() => sound.evaluate(() => !document.getElementById("a").paused), `${label}: the page's audio does not play`);
      // the real flag, past the page's own view of it: an isolated world has the browser's untouched accessors
      const real = () => sound.isolatedRealm().evaluate(() => document.getElementById("a").muted);
      const state = async () => ({ real: await real(), page: await sound.evaluate(() => document.getElementById("a").muted), gain: await sound.evaluate(() => gains[0].gain.value) });
      const is = async (want, what) => { let s; await until(async () => { s = await state(); return JSON.stringify(s) === JSON.stringify(want); }, `${label}: ${what}: wanted ${JSON.stringify(want)}`, 5000).catch((e) => { throw new Error(`${e.message}, got ${JSON.stringify(s)}`); }); };
      await is({ real: false, page: false, gain: 1 }, "before Mute");
      await clickReal("#prevMute", `${label}: Mute`);
      await is({ real: true, page: false, gain: 0 }, "muted");
      await sound.evaluate(() => { document.getElementById("a").muted = false; });
      await is({ real: true, page: false, gain: 0 }, "the page unmuting itself");
      assert(await page.$eval("#prevMute", (b) => b.getAttribute("aria-pressed")) === "true", `${label}: the button does not say Muted`);
      await shot(`${label}-7-muted`);
      await clickReal("#prevReload", `${label}: Reload`);
      await until(() => sound.evaluate(() => typeof gains !== "undefined" && gains[0]?.gain.value === 0).catch(() => false), `${label}: a reloaded page is not muted`);
      await sound.click("h1");
      await is({ real: true, page: false, gain: 0 }, "muted after a reload");
      await clickReal("#prevMute", `${label}: unmute`);
      await is({ real: false, page: false, gain: 1 }, "unmuted");
      out.mute = "media and Web Audio silent, page unaware, kept over a reload, given back";
      await clickReal("#prevClose", `${label}: close Preview`);
      results.push(out);
    }
    assert(errors.length === 0, `page errors: ${errors.join(" | ")}`);
  } finally {
    for (const j of ((await api("/api/jobs").catch(() => null))?.jobs ?? []).filter((x) => norm(x.target.cwd) === id)) await api("/api/jobs/delete", { id: j.id }).catch(() => {});
    for (const l of ((await api("/api/fleet/status").catch(() => null))?.lanes ?? []).filter((x) => !lanesBefore.has(x.id))) {
      await api("/api/fleet/stop", { laneId: l.id }).catch(() => {});
      await api("/api/fleet/remove", { laneId: l.id }).catch(() => {});
    }
    await api("/api/plugins/stop", { id: PLUGIN }).catch(() => {});
    rmSync(join(fleet.root, "data", "plugins", PLUGIN), { recursive: true, force: true });
    rmSync(soundPage, { force: true });
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_desk_polish_1.mjs"))) {
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL, endpoint = process.env.LUCID_DEMO_CDP_URL, url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyDeskPolish(page), null, 2));
    console.log("ADR-0860 and ADR-0861 passed, wide and narrow.");
  } finally { await browser.disconnect(); }
}
