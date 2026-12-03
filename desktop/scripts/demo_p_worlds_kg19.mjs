// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg19.mjs - P-WORLDS.KG19 (ADR-0734): the Sasquatch of the Knowledge World, driven like a
// user in the real UI on the sample grove (?kgwDemo=1), wide and narrow.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7844
//   Browser: chrome --remote-debugging-port=9344 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9344 LUCID_DEMO_URL=http://127.0.0.1:7844/
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg19] node desktop/scripts/demo_p_worlds_kg19.mjs
//
// Proves, with a still of every beat: the old trail of big footprints by the house (visible, counted once the avatar
// walks onto it) with its broken branch and rock stack; a peek from behind cover (leaning out, then ducked back); the
// run past in front of the avatar (mid-stride, at 1.1x the avatar's run); drinking at the shore; a thud on the house
// seen from outside (fists on the wall, the avatar startled, the camera shaking) and from inside the cabin; the hunt:
// Go hunting, the bow drawn at it and loosed, the arrow caught or glancing off or dodged (never a hit), the hunt's cue
// saying so; then, the avatar away, a theft from the house (food from the basket into its stash), the LEAVE ME BE sign
// by the porch steps and the notice; a Leviathan-class catch (the same path a landed monster takes) makes it a friend;
// at the lit fire, food on the spit, it walks out of the woods, sits on the far bench, hands back what it borrowed,
// and the meal eaten beside it makes it beam (big smile, big blue eyes); the points for it. auditBoxes on the hunt HUD
// and the hint line; no page or shader error.

import { mkdir, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label=dismiss]";
const MARKERS = ["kgw-sasquatch-prints", "LEAVE ME BE", "sasquatchDo", "sasquatch-friend", "sasquatchView"];
const TRACE_MAX = 400;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

export async function verifyKg19(page, base, outputDir) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = [];
  /** The viewport's results so far (in failure.json when it fails part way). */
  let current = null;
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, ...a) => page.evaluate((k, args) => { const p = window.__kgwProbe; return p ? p[k](...args) : null; }, key, a);
  // every read of the Sasquatch (each poll of a wait too) goes into the trace, the last TRACE_MAX of them written to
  // results.json and failure.json: its state, bounds on the stage, the render camera, the avatar and the staged aim
  const trace = [];
  let beat = "startup";
  const sq = async () => {
    const v = await probe("sasquatchView");
    if (v) {
      const { save, hint, larder, ...rest } = v;
      trace.push({ at: Date.now(), label, beat, ...rest, stash: save?.stash?.length ?? 0, hint: String(hint).slice(0, 80) });
      if (trace.length > TRACE_MAX) trace.shift();
    }
    return v;
  };
  /** The start of a beat: its name in the trace, and a snapshot of the Sasquatch in the viewport's results. */
  const mark = async (name, r) => { beat = name; await drawing(`the ${name} beat`); await clearCards(); const v = await sq(); (r.beats ??= {})[name] = v ? { state: v.state, x: v.x, z: v.z, visible: v.visible, height: v.height, bbox: v.bbox, onScreen: v.onScreen, camera: v.camera, avatar: v.avatar, staged: v.staged } : null; };
  const av = async () => (await probe("scene"))?.avatar ?? null;
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const center = async (selector) => {
    await page.waitForSelector(selector, { visible: true, timeout: 10000 });
    const hit = await page.$eval(selector, (e) => {
      e.scrollIntoView({ block: "nearest", inline: "nearest" });
      const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, top = document.elementFromPoint(x, y);
      return { x, y, ok: r.width > 0 && r.height > 0 && !!top && e.contains(top), top: top?.outerHTML.slice(0, 160) };
    });
    assert(hit.ok, `${label}: ${selector} center is covered by ${hit.top}`);
    return hit;
  };
  const click = async (selector) => { const p = await center(selector); await page.mouse.click(p.x, p.y); };
  const audit = async (selector) => { const issues = await page.evaluate(auditBoxes, selector, MIN_GAP); assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`); };
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const box = async () => page.evaluate(() => { const r = document.querySelector(".kgw-canvas").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, h: r.height }; });
  /** A right drag (the follow camera's turn) so the view looks past the avatar toward (x, z). */
  const lookToward = async (x, z) => {
    const b = await box(), c = (await probe("scene")).cam, a = await av();
    const bearing = Math.atan2(c.pos[0] - c.target[0], c.pos[2] - c.target[2]), want = Math.atan2(a.x - x, a.z - z);
    const d = ((want - bearing + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI, dx = (-d * b.h) / (2 * Math.PI);
    await page.mouse.move(b.x, b.y);
    await page.mouse.down({ button: "right" });
    for (let i = 1; i <= 12; i++) { await page.mouse.move(b.x + (dx * i) / 12, b.y); await pause(25); }
    await page.mouse.up({ button: "right" });
    await pause(700);
  };
  const note = (entry) => { trace.push({ at: Date.now(), label, beat, ...entry }); if (trace.length > TRACE_MAX) trace.shift(); };
  /** The world is drawing (its frame count advances): a hidden or occluded window stops requestAnimationFrame, which
   *  freezes the whole world (the avatar, the Sasquatch) while the probes still answer. Brought to the front once. */
  const drawing = async (where) => {
    for (let attempt = 0; attempt < 2; attempt++) {
      const f0 = (await probe("scene"))?.frames ?? 0;
      await pause(700);
      const f1 = (await probe("scene"))?.frames ?? 0;
      if (f1 > f0) return;
      const vis = await page.evaluate(() => ({ state: document.visibilityState, focus: document.hasFocus() }));
      note({ notDrawing: where, frames: [f0, f1], ...vis });
      await page.bringToFront().catch(() => {});
      await cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true }).catch(() => {});
    }
    const vis = await page.evaluate(() => document.visibilityState);
    throw new Error(`${label}: the world stopped drawing at ${where} (document ${vis}): keep the browser window visible, or launch it with --disable-features=CalculateNativeWinOcclusion --disable-backgrounding-occluded-windows --disable-renderer-backgrounding`);
  };
  /** Walk (the probe's roamTo, the route a click takes) toward (x, z): wait for it to start (or be there already), then
   *  to stand still. Logs where it ended; `need` makes ending more than 1.5 m short of it a failure. */
  const walk = async (x, z, need = false) => {
    await drawing(`the walk to ${x.toFixed(1)}, ${z.toFixed(1)}`);
    const ok = await probe("walkTo", x, z);
    const near = (a) => a && Math.hypot(a.x - x, a.z - z) < 0.8;
    await until(async () => { const a = await av(); return a && (a.moving || near(a)); }, "", 3000).catch(() => null);
    await until(async () => { const a = await av(); return a && !a.moving; }, `the avatar did not stop walking to ${x.toFixed(1)}, ${z.toFixed(1)}`, 40000);
    const a = await av(), d = a ? Math.hypot(a.x - x, a.z - z) : Infinity;
    note({ walk: [x, z], routed: ok, at: a ? [a.x, a.z] : null, short: d });
    if (need) assert(d < 1.5, `${label}: the walk to ${x.toFixed(1)}, ${z.toFixed(1)} ended ${d.toFixed(1)} m short at ${a ? `${a.x.toFixed(1)}, ${a.z.toFixed(1)}` : "nowhere"} (routed: ${ok})`);
    await pause(400);
    return d < 1.5;
  };
  const spotPoint = async (which, ms = 20000) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a?.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 2 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`, ms);
  const escUntil = async (done, message) => {
    for (let i = 0; i < 8 && !(await done()); i++) { await page.keyboard.press("Escape"); await pause(350); }
    await until(done, message);
  };
  /** The Sasquatch is on the stage: drawn, its body's middle in front of the camera on the canvas, at least half of its
   *  screen box inside the view and at least 40 px tall there. */
  const onStage = async () => {
    const s = await sq();
    if (!s) return null;
    const b = s.bbox, failed = [];
    if (s.state === "hidden") failed.push("hidden");
    if (!s.visible) failed.push("visible");
    if (!(s.onScreen >= 0.5)) failed.push(`onScreen ${s.onScreen}`);
    if (!(b.y1 - b.y0 >= 40)) failed.push(`height ${Math.round(b.y1 - b.y0)}px`);
    // the 3D view (not a panel, the hint or a label) under some point of its box: a 3 x 3 grid inside the box
    if (!failed.length) {
      const hit = await page.evaluate((bx) => {
        for (const u of [0.5, 0.25, 0.75]) for (const v of [0.5, 0.3, 0.7]) {
          const x = bx.x0 + (bx.x1 - bx.x0) * u, y = bx.y0 + (bx.y1 - bx.y0) * v;
          if (document.elementFromPoint(x, y)?.classList.contains("kgw-canvas")) return null;
        }
        const e = document.elementFromPoint((bx.x0 + bx.x1) / 2, (bx.y0 + bx.y1) / 2);
        return e ? `${e.tagName.toLowerCase()}.${[...e.classList].join(".")}` : "nothing";
      }, b);
      if (hit) failed.push(`covered by ${hit}`);
    }
    if (failed.length) {
      trace.push({ at: Date.now(), label, beat, onStageFailed: failed });
      if (trace.length > TRACE_MAX) trace.shift();
    }
    return failed.length ? null : s;
  };
  /** A tier-up card or a groom card that came up (the points of a monster catch can cross a tier) is closed first, so it
   *  never covers what the demo clicks; Esc only while one is open (else Esc would leave the world). */
  const clearCards = async () => {
    for (let i = 0; i < 4; i++) {
      const g = await probe("groom"), t = await probe("tiers");
      if (!g?.reveal && !g?.review?.open && !g?.offer && !t?.open) return;
      note({ cleared: { tiers: !!t?.open, groom: g } });
      await page.keyboard.press("Escape");
      await pause(450);
    }
  };
  const FIRE = { x: -5.6, z: 8.4 };
  /** The demo camera (the probe's shot) from across the fire, a little above it, onto the avatar and the Sasquatch on
   *  their benches: both face the fire, so both face the camera; the flames between them. */
  const frameFire = async () => {
    const o = (await probe("scene")).outdoor, v = await sq();
    if (!o || !v) return;
    const mx = (o.x + v.x) / 2, mz = (o.z + v.z) / 2;
    let ux = mx - FIRE.x, uz = mz - FIRE.z;
    const ul = Math.hypot(ux, uz) || 1;
    ux /= ul; uz /= ul;
    await probe("shot", [FIRE.x - ux * 5.2, 2.6, FIRE.z - uz * 5.2], [mx * 0.75 + FIRE.x * 0.25, 1.1, mz * 0.75 + FIRE.z * 0.25]);
    await pause(500);
  };
  const toFire = async () => {
    await clearCards();
    for (let attempt = 0; attempt < 3; attempt++) {
      const at = (await probe("scene")).roam.fire;
      await pause(1200);
      await walk(at.x + 2, at.z - 1.5);
      await lookToward(FIRE.x, FIRE.z);
      const p = await spotPoint("fire");
      await page.mouse.click(p.x, p.y);
      if (await until(async () => (await probe("outside")) === "fire", "", 30000).then(() => true, () => false)) return;
      await escUntil(async () => (await probe("outside")) === null && !(await probe("guide")).open, "Esc did not clear the way to the fire");
    }
    throw new Error(`${label}: the avatar did not sit by the fire`);
  };

  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    // the world only draws while its page is visible: in front, and focused as far as the page can tell
    await page.bringToFront();
    await cdp.send("Emulation.setFocusEmulationEnabled", { enabled: true }).catch(() => {});
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    for (const size of SIZES) {
      label = size.name;
      const r = { viewport: label };
      current = r;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
      await click("#kgWorld");
      await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
      await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
      await pause(1500);
      for (let i = 0; i < 4; i++) { const g = await probe("groom"); const t = await probe("tiers"); if (!g?.reveal && !g?.review?.open && !t?.open) break; await page.keyboard.press("Escape"); await pause(400); }
      if ((await probe("save")).avatar !== "lucid") {
        await page.evaluate(() => document.querySelector("[data-kgw-avatar]")?.click()); await pause(300);
        await page.evaluate(() => document.querySelector('[data-kgw-av="lucid"]')?.click()); await pause(300);
        await page.evaluate(() => { if (document.querySelector("[data-kgw-avroot]")) document.querySelector("[data-kgw-avatar]")?.click(); }); await pause(900);
      }
      await probe("emptyBasket");
      await probe("sasquatchReset"); // a stranger again, the old trail freshly laid
      await pause(500);
      let s = await sq();
      assert(s && !s.save.friend && s.save.stash.length === 0, `${label}: the reset left ${JSON.stringify(s?.save)}`);
      r.tris = s.tris;

      // ---- signs: the old trail of big prints past the house, a broken branch and a rock stack beside it
      await mark("prints", r);
      assert(s.visiblePrints >= 20, `${label}: only ${s.visiblePrints} prints show on the seeded trail`);
      assert(s.signs === 2, `${label}: the branch and the rock stack are not both out (${s.signs})`);
      const [px, pz] = s.printAt;
      await walk(px - 1.5, pz + 4);
      await lookToward(px + 0.5, pz - 4);
      await shot("prints");
      for (const dz of [0, -3, 3, -6]) { // onto the trail (a tree may stand on one of its prints)
        await walk(px, pz + dz);
        if ((await sq()).save.prints >= 1) break;
      }
      s = await until(async () => { const v = await sq(); return v.save.prints >= 1 ? v : null; }, "walking onto the trail did not count it");
      r.prints = { visible: s.visiblePrints, seen: s.save.prints };

      // ---- a peek from behind cover: leaning out, then ducked back
      await mark("peek", r);
      let peeked = false;
      for (const [x, z] of [[2, -9], [9, 1], [-11, -2], [0, 10]]) {
        await walk(x, z);
        await pause(800); // the follow camera settles behind the avatar
        // forced with the camera as it is: the probe picks cover 8..14 m off inside the view
        if (!(await probe("sasquatchDo", "peek"))) continue;
        const out = await until(async () => { const v = await onStage(); return v && v.peek > 0.9 ? v : null; }, "", 9000).catch(() => null);
        if (!out) continue;
        await shot("peek-out");
        await until(async () => { const v = await sq(); return v.state === "peek" && v.peek < 0.05 ? v : null; }, "it never ducked back", 6000);
        await shot("peek-ducked");
        peeked = true;
        break;
      }
      assert(peeked, `${label}: no peek from cover came on screen`);
      await probe("sasquatchDo", "hide");

      // ---- the run past: mid-stride, faster than the avatar
      await walk(1, -5);
      await lookToward(1, -25); // the woods behind the house
      await mark("run", r);
      assert(await probe("sasquatchDo", "run"), `${label}: the run past did not start`);
      let top = 0, run = null;
      for (const end = Date.now() + 25000; Date.now() < end && !run; await pause(60)) {
        const v = await onStage() ?? await sq();
        if (v?.state === "run") top = Math.max(top, v.speed);
        // well into the view (it starts just outside it, on one side), mid-stride
        if (v?.state === "run" && v.onScreen >= 0.5 && v.speed > 3 && Math.abs((v.bbox.x0 + v.bbox.x1) / 2 - size.width / 2) < size.width * 0.3) run = v;
      }
      assert(run, `${label}: the run past never came on screen`);
      await shot("run-stride-a");
      await pause(180);
      await shot("run-stride-b");
      for (const end = Date.now() + 1500; Date.now() < end; await pause(60)) { const v = await sq(); if (v.state === "run") top = Math.max(top, v.speed); }
      r.run = { speed: top, runSpeed: run.runSpeed, avatarRun: run.avatarRun, ratio: top / run.avatarRun };
      assert(Math.abs(top - run.runSpeed) < 0.05, `${label}: it runs at ${top.toFixed(2)} m/s, not its ${run.runSpeed.toFixed(2)}`);
      assert(r.run.ratio >= 1.1 - 1e-6, `${label}: it runs at ${r.run.ratio.toFixed(3)}x the avatar's run, under 1.1x`);
      await probe("sasquatchDo", "hide");

      // ---- drinking at the shore
      // back from the water's edge, looking out over the lake: the staged spot is on the shore 9..15 m off in the view
      await walk(-2, 6);
      await lookToward(0, 21);
      await mark("drink", r);
      assert(await probe("sasquatchDo", "drink"), `${label}: no drinking spot on the shore`);
      let d = await sq();
      assert(d.state === "drink", `${label}: the staged drink did not start (${d.state})`);
      await lookToward(d.x, d.z);
      await until(onStage, "the drinking Sasquatch is not on screen", 10000);
      await until(async () => { const v = await sq(); const c = (v.t % 3.2) / 3.2; return v.state === "drink" && c > 0.05 && c < 0.25 ? v : null; }, "no scoop", 8000);
      await shot("drink-scoop");
      d = await until(async () => { const v = await sq(); const c = (v.t % 3.2) / 3.2; return v.state === "drink" && c > 0.5 && c < 0.7 ? v : null; }, "no sip", 8000);
      await shot("drink-sip");
      await probe("sasquatchDo", "hide");

      // ---- a thud on the house seen from outside: fists on the wall, the avatar startled, the camera shaking
      await walk(3, -11);
      await lookToward(1, -2);
      await mark("thud", r);
      assert(await probe("sasquatchDo", "thud"), `${label}: no wall to pound`);
      const hit = await until(async () => { const v = await sq(); return v.startle > 0.6 ? v : null; }, "no thud startled the avatar", 4000);
      await shot("thud-outside");
      const a1 = await av();
      r.thud = { shake: hit.shake, startle: hit.startle, onStage: !!(await onStage()), avatarY: a1?.y ?? null };
      assert(hit.shake > 0, `${label}: the thud did not shake the camera`);
      await until(async () => (await sq()).state !== "stomp", "the stomp never ended", 8000);
      await probe("sasquatchDo", "hide");
      // and from inside the cabin
      await click("[data-kgw-mode=cabin]");
      await until(async () => (await probe("scene")).mode === "cabin", "the Cabin button did not go in");
      await pause(1500);
      assert(await probe("sasquatchDo", "thud"), `${label}: no wall to pound from inside`);
      await until(async () => (await sq()).startle > 0.6, "no thud startled the avatar inside", 4000);
      await shot("thud-inside");
      await until(async () => (await sq()).state !== "stomp", "the stomp never ended", 8000);
      await probe("sasquatchDo", "hide");
      await click("[data-kgw-mode=grove]");
      await until(async () => (await probe("scene")).mode === "grove", "the Grove button did not go out");
      await pause(1500);

      // ---- hunting: the bow drawn at it, the arrow fails
      await walk(2.5, -3.4);
      await lookToward(2.2, -6.2);
      const stand = await spotPoint("hunt");
      await page.mouse.click(stand.x, stand.y);
      await until(async () => (await probe("guide")).open, "a click on the hunting stand showed no card", 20000);
      await click(".kgw-guide [data-kgw-guide-act=go]");
      await until(async () => (await probe("camp")).hunt?.open && (await probe("camp")).scene?.hunt.bow, "Go hunting did not take the bow");
      await pause(800);
      await mark("hunt", r);
      const shots0 = (await sq()).save.shots;
      let reacted = null;
      for (let tries = 0; tries < 8 && !reacted; tries++) {
        if (!(await probe("sasquatchDo", "peek")) && !(await probe("sasquatchDo", "run"))) continue;
        let v = await sq();
        await lookToward(v.x, v.z);
        v = await until(onStage, "", 6000).catch(() => null);
        if (!v) continue;
        // aim high on its box (the head and chest: the arrow drops on the way)
        const aimAt = (b) => ({ x: (b.x0 + b.x1) / 2, y: b.y0 + (b.y1 - b.y0) * 0.2 });
        await page.mouse.move(aimAt(v.bbox).x, aimAt(v.bbox).y);
        await pause(150);
        await page.mouse.down({ button: "left" });
        for (let k = 0; k < 10; k++) { const p2 = await sq(); if (p2.visible && p2.onScreen > 0) await page.mouse.move(aimAt(p2.bbox).x, aimAt(p2.bbox).y); await pause(100); }
        if (tries === 0) await shot("hunt-draw");
        await page.mouse.up({ button: "left" });
        reacted = await until(async () => { const x = await sq(); return x.state === "react" ? x : null; }, "", 3000).catch(() => null);
      }
      assert(reacted, `${label}: no arrow came near it in eight shots`);
      await pause(450);
      await shot("hunt-react");
      const after = await sq();
      const cue = await page.$eval(".kgw-hunt", (e) => e.textContent ?? "").catch(() => "");
      r.hunt = { react: reacted.save.shots - shots0, last: (await probe("camp")).hunt.last, cue: cue.slice(0, 120), grudge: after.grudge };
      assert(after.save.shots > shots0 && after.grudge > 0, `${label}: being shot at set no grudge (${JSON.stringify(r.hunt)})`);
      assert((await probe("camp")).hunt.last === "sasquatch", `${label}: the hunt did not say what the arrow did`);
      assert(/caught your arrow|bounced off its shaggy hide|ducked your arrow/.test(cue), `${label}: the hunt's cue does not say what happened to the arrow: ${cue}`);
      await audit(".kgw-hunt");
      await until(async () => !["react"].includes((await sq()).state), "it never got over the arrow", 5000);
      await shot("hunt-flee");
      await escUntil(async () => !(await probe("camp")).hunt?.open, "Esc did not end the hunt");
      await probe("sasquatchDo", "hide");

      // ---- the theft while the avatar is away: food from the basket, the warning by the door, the notice
      const f1 = await probe("stock", "fish", "bluegill", 1.1), f2 = await probe("stock", "fish", "channel-catfish", 6.5);
      assert(f1 && f2, `${label}: could not put food in the basket`);
      await walk(2.5, -10);
      await mark("theft", r);
      // the basket as it is now (the hunt may have bagged an animal too: anything in it may go)
      const before = (await sq()).larder;
      assert(before.includes(f1) && before.includes(f2), `${label}: the stocked food is not in the basket`);
      assert(await probe("sasquatchDo", "steal"), `${label}: the theft did not start`);
      s = await until(async () => { const v = await sq(); return v.warnSign && /LEAVE ME BE/.test(v.hint) ? v : null; }, "no warning sign and notice after the theft", 8000);
      const stolen = s.save.stash.filter((l) => l.kind === "food").map((l) => l.item.id);
      assert(stolen.length >= 1 && stolen.length <= 2, `${label}: it took ${stolen.length} things`);
      assert(stolen.every((id) => before.includes(id) && !s.larder.includes(id)), `${label}: the stash ${JSON.stringify(stolen)} is not what left the basket ${JSON.stringify(before)} -> ${JSON.stringify(s.larder)}`);
      assert(s.larder.length === before.length - stolen.length, `${label}: the basket lost ${before.length - s.larder.length}, the stash holds ${stolen.length}`);
      await audit("[data-kgw-hint]");
      await shot("theft-notice");
      await walk(3.2, 9.5);
      await lookToward(1.9, 5.8);
      await shot("warning-sign");
      r.theft = { stolen, hint: s.hint };

      // ---- a Leviathan-class catch makes it a friend; at the fire it shares the meal and beams
      await mark("friend", r);
      assert(await probe("sasquatchDo", "leviathan"), `${label}: the Leviathan-class catch did not make it a friend`);
      assert(!(await sq()).warnSign, `${label}: the warning stayed up for a friend`);
      await probe("sasquatchDo", "hide"); // out of sight in the woods (it may still be running off from the theft)
      const meal = await probe("stock", "fish", "old-moss", 14.2);
      assert(meal, `${label}: could not put the meal in the basket`);
      await toFire();
      await pause(1600);
      await clearCards();
      if (!(await probe("scene")).fire.lit) await click(".kgw-guide [data-kgw-guide-act=light]");
      await until(async () => (await probe("scene")).fire.lit, "the fire did not light");
      await click(".kgw-guide [data-kgw-guide-act=cook]");
      await until(async () => (await probe("camp")).cook?.open, "Cook did not open the cook panel");
      await pause(1200);
      await click(`.kgw-cook [data-cook-id="${meal}"]`);
      await click(".kgw-cook [data-cook-act=put]");
      await until(async () => (await probe("camp")).scene?.spit?.food, "the spit shows no food");
      // it walks out of the woods behind the far bench (about 14 m at a walk); staged straight to the bench if it has
      // not come in time (recorded)
      const walking = await until(async () => { const v = await sq(); return v.state === "walk" || v.state === "sit" ? v : null; }, "", 15000).catch(() => null);
      if (walking?.state === "walk") await shot("friend-walk-in");
      s = await until(async () => { const v = await sq(); return v.state === "sit" ? v : null; }, "", 40000).catch(() => null);
      if (!s) { r.friendStaged = true; assert(await probe("sasquatchDo", "campfire"), `${label}: the friend could not be seated at the fire`); }
      await pause(500);
      s = await sq();
      assert(s.state === "sit" && s.blueEyes && s.face === "friend", `${label}: the friend face is not up at the fire (${s.state}, ${s.face})`);
      assert(s.save.stash.length === 0 && stolen.every((id) => s.larder.includes(id)), `${label}: what it borrowed was not handed back`);
      r.returnNotice = s.hint; // (a roast notice may follow it on the same line)
      await frameFire();
      await shot("friend-sits");
      await until(async () => ["done", "perfect"].includes((await probe("camp")).cook?.grade), "the roast never got done", 90000);
      await click(".kgw-cook [data-cook-act=off]");
      await until(async () => (await probe("camp")).cook?.phase === "ready", "Take it off did not end the roast");
      await click(".kgw-cook [data-cook-act=eat]");
      await until(async () => (await probe("camp")).cook?.phase === "result", "the meal never ended", 20000);
      s = await until(async () => { const v = await sq(); return v.face === "beam" ? v : null; }, "the shared meal did not make it beam", 10000);
      // the payoff with the panel closed: the fire seat's own view, then the camera across the fire onto both of them
      await click(".kgw-cook [data-cook-act=done]");
      await until(async () => !(await probe("camp")).cook?.open, "Done did not close the cook panel");
      await pause(1600); // the camera flies back from the spit to the fire seat's view
      await clearCards(); // the meal's points may cross a tier now that no panel holds its card back
      await shot("friend-beam-fire");
      await frameFire();
      s = await sq();
      assert(s.state === "sit" && s.face === "beam" && s.blueEyes, `${label}: it no longer beams at the fire (${s.state}, ${s.face})`);
      assert(s.onScreen >= 0.5, `${label}: the beaming Sasquatch is not in the shot (on screen ${s.onScreen})`);
      await shot("friend-beam");
      const pts = await probe("points");
      assert(pts.seen.includes("sasquatch-friend"), `${label}: no points for the shared meal`);
      r.friend = { face: s.face, blueEyes: s.blueEyes, meals: s.save.meals, returned: stolen.length };
      results.push(r);

      await escUntil(async () => (await probe("outside")) === null, "Esc did not stand the avatar up");
      await page.keyboard.press("Escape");
      await until(async () => page.$eval("#kgwView", (e) => !e.classList.contains("open")).catch(() => true), "Esc did not close the world");
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify({ bundle: bundle.url, results, trace }, null, 2));
    return results;
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    const last = await probe("sasquatchView").catch(() => null);
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, beat, error: error.stack, errors, completed: results, current, last, trace }, null, 2)).catch(() => {});
    throw new Error(`${label}: ${error.message}. Evidence: ${outputDir}`, { cause: error });
  } finally {
    page.off("pageerror", onError);
    page.off("console", onConsole);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
}

async function main() {
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL). Start the isolated start_qa_fleet.mjs engine first.");
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo saves sightings, thefts, catches and meals. Never run it against a real profile.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg19(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg19")), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg19.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
