// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/demo_p_worlds_kg15.mjs - P-WORLDS.KG15 (ADR-0720): every avatar walks well and roams the whole
// Knowledge World, driven like a user in the real UI.
//
// Attach only to an isolated QA engine and a disposable browser.
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir>
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_WORLDS=<dir with world-*.lplugin.zip>] [LUCID_DEMO_WORLD_KEYS=<key,key>] [LUCID_DEMO_SWEEP=0] [LUCID_DEMO_TOUR=0]
//            [LUCID_DEMO_OUTPUT_DIR=out/demo-p-worlds-kg15] node desktop/scripts/demo_p_worlds_kg15.mjs
//
// Proves on the sample grove (?kgwDemo=1): the mini Lucid walks off the porch with the keys (no glide: its gait has
// legs and a planted foot, slip under 0.25), runs with Shift, walks to the fire when it is clicked (in steps, not a
// teleport) and sits, stands up with W, walks to the dock's end when the dock is clicked and fishes, stands up, walks
// to the door and enters the cabin, walks out through the door to the porch. Then, unless LUCID_DEMO_SWEEP=0, every
// avatar in the menu (worlds imported from a folder) walks and runs a short way with stills at two gait phases:
// every figure with legs reads slip under 0.25, stays on the ground (y within 0.08 m of the ground's height), and
// none is left in the dash pose. Wide and narrow for the mini Lucid part; no page error.

import { mkdir, writeFile } from "node:fs/promises";
import { readdirSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["roamTo", "applyGait"];
const MAX_SLIP = 0.25;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

const allKeys = (dir) => [...new Set(readdirSync(dir).map((f) => /^world-(.+)-\d+\.\d+\.\d+\.lplugin\.zip$/.exec(f)?.[1]).filter(Boolean))].sort();
function worldFiles(dir, keys) {
  const files = readdirSync(dir).filter((f) => /^world-.+-\d+\.\d+\.\d+\.lplugin\.zip$/.test(f));
  const ver = (f) => /-(\d+)\.(\d+)\.(\d+)\.lplugin\.zip$/.exec(f).slice(1).map(Number);
  const newer = (a, b) => { const x = ver(a), y = ver(b); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i]; return false; };
  const out = [];
  for (const k of keys) {
    const mine = files.filter((f) => f.startsWith(`world-${k}-`) && /^\d/.test(f.slice(`world-${k}-`.length)));
    if (mine.length) out.push(join(dir, mine.reduce((a, b) => (newer(b, a) ? b : a))));
  }
  return out;
}
async function importWorlds(base, files) {
  // The world packages are uploaded only to a QA engine on this machine, never to a remote host.
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to upload world packages`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  for (const file of files) {
    const r = await fetch(new URL("/api/worlds/import", base), { method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-filename": encodeURIComponent(basename(file)) }, body: readFileSync(file) });
    const j = await r.json().catch(() => null);
    assert(j?.ok && j.data?.world, `importing ${basename(file)} failed: HTTP ${r.status} ${JSON.stringify(j).slice(0, 300)}`);
  }
}

export async function verifyKg15(page, base, outputDir, sweep, tour = true) {
  await mkdir(outputDir, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
  const results = { tour: [], sweep: [] };
  let label = "startup";
  const until = async (read, message, ms = 20000) => {
    for (const deadline = Date.now() + ms; ; await pause(100)) {
      const v = await read();
      if (v) return v;
      if (Date.now() > deadline) throw new Error(`${label}: ${message}`);
    }
  };
  const probe = (key, ...a) => page.evaluate((k, args) => { const p = window.__kgwProbe; return p ? p[k](...args) : null; }, key, a);
  const av = async () => (await probe("scene"))?.avatar ?? null;
  const shot = (name) => page.screenshot({ path: join(outputDir, `${label}-${name}.png`) });
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a?.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 2 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`);
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 10; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(350); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  /** Watch the avatar for `ms` (or, with `done`, until it holds and 800 ms more, up to `ms`): its drawn path (to tell a
   *  walk from a teleport), the most slip and the ground offset seen. */
  const watch = async (ms, done = null) => {
    const path = []; let slip = 0, off = 0, kind = null, dash = false;
    // the slip is a one-second mean: read it once the start, a turn on the spot or a walk-to-run change has left it
    const settled = Date.now() + Math.max(900, ms - 700);
    let end = Date.now() + ms;
    for (; Date.now() < end; await pause(done ? 60 : 120)) {
      if (done && end - Date.now() > 800 && (await done())) end = Date.now() + 800;
      const a = await av();
      if (!a) continue;
      path.push([a.x, a.z]);
      if (Date.now() >= settled && a.moving && a.gait?.weight > 0.9 && typeof a.gait.slip === "number") slip = Math.max(slip, a.gait.slip);
      if (typeof a.groundY === "number") off = Math.max(off, Math.abs(a.y - a.groundY - (a.gait?.bob ?? 0)));
      kind = a.gait?.kind ?? kind;
      if (a.activity === "dash") dash = true;
    }
    let maxStep = 0;
    for (let i = 1; i < path.length; i++) maxStep = Math.max(maxStep, Math.hypot(path[i][0] - path[i - 1][0], path[i][1] - path[i - 1][1]));
    return { path, slip, off, kind, dash, maxStep, moved: path.length > 1 ? Math.hypot(path.at(-1)[0] - path[0][0], path.at(-1)[1] - path[0][1]) : 0 };
  };
  const hold = async (key, ms, shift = false) => {
    if (shift) await page.keyboard.down("Shift");
    await page.keyboard.down(key);
    const w = await watch(ms);
    await page.keyboard.up(key);
    if (shift) await page.keyboard.up("Shift");
    await pause(400);
    return w;
  };
  const openWorld = async () => {
    await clearGates();
    if (!await page.$("#knowledge:not([hidden])")) await page.evaluate(() => document.querySelector("[data-rail=knowledge]")?.click());
    await pause(500);
    await page.evaluate(() => document.querySelector("#kgWorld")?.click());
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
    await pause(1500);
    for (let i = 0; i < 4; i++) { const g = await probe("groom"); const t = await probe("tiers"); if (!g?.reveal && !g?.review?.open && !t?.open) break; await page.keyboard.press("Escape"); await pause(400); }
  };
  const closeWorld = async () => {
    for (let i = 0; i < 6 && await page.$("#kgwView.open"); i++) { await page.keyboard.press("Escape"); await pause(400); }
  };

  try {
    const url = new URL(base);
    url.searchParams.set("kgwDemo", "1");
    await page.goto(url.href, { waitUntil: "domcontentloaded" });
    await page.waitForSelector("[data-rail=knowledge]", { timeout: 60000 });
    await clearGates();
    const bundle = await page.evaluate(async () => {
      const src = [...document.scripts].map((s) => s.src).find((s) => /\/app\.js(?:[?#]|$)/.test(s));
      return src ? { url: src, text: await (await fetch(src, { cache: "no-store" })).text() } : null;
    });
    assert(bundle, "no served app.js");
    for (const m of MARKERS) assert(bundle.text.includes(m), `stale served bundle ${bundle.url}: missing ${m}. Rebuild the renderer (cd desktop && bun run build-renderer).`);

    for (const size of tour ? SIZES : []) {
      label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      await openWorld();
      if ((await probe("save")).avatar !== "lucid") {
        await page.evaluate(() => document.querySelector("[data-kgw-avatar]")?.click()); await pause(300);
        await page.evaluate(() => document.querySelector('[data-kgw-av="lucid"]')?.click()); await pause(300);
        await page.evaluate(() => { if (document.querySelector("[data-kgw-avroot]")) document.querySelector("[data-kgw-avatar]")?.click(); }); await pause(900); // the menu shut (it would keep the keys)
        await until(async () => (await probe("save")).avatar === "lucid", "could not walk as the mini Lucid");
      }
      const a0 = await until(av, "no avatar in the probe");
      assert(a0.mode === "grove", `${label}: the world opened in ${a0.mode}`);

      // off the porch with the keys, then a run
      const walk = await hold("s", 1800);
      assert(walk.moved > 1, `${label}: S did not walk the avatar in the grove (moved ${walk.moved.toFixed(2)} m)`);
      assert(walk.kind && walk.kind !== "none", `${label}: the mini Lucid has no legs in its gait (${walk.kind})`);
      assert(walk.slip < MAX_SLIP, `${label}: the feet slide (slip ${walk.slip.toFixed(2)})`);
      assert(!walk.dash, `${label}: walking still uses the dash pose`);
      await page.keyboard.down("a"); await pause(500); await shot("walk"); await page.keyboard.up("a"); await pause(300);
      const run = await hold("d", 2400, true);
      assert(run.slip < MAX_SLIP, `${label}: the feet slide at a run (slip ${run.slip.toFixed(2)})`);
      results.tour.push({ viewport: label, walk: { moved: walk.moved, slip: walk.slip, kind: walk.kind }, run: { moved: run.moved, slip: run.slip } });

      // the follow camera: the avatar in the middle of the view; either button dragged turns it around the avatar
      // (which stays put), the wheel zooms within its limits, and W then walks away from the camera
      const camNow = async () => (await probe("scene")).cam;
      const bearing = (c) => Math.atan2(c.pos[0] - c.target[0], c.pos[2] - c.target[2]);
      const turned = (a, b) => Math.abs(((bearing(b) - bearing(a) + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI);
      const box = await page.evaluate(() => { const r = document.querySelector(".kgw-canvas").getBoundingClientRect(); return { x: r.x + r.width / 2, y: r.y + r.height / 2, h: r.height }; });
      const drag = async (button, dx, dy = 0) => {
        await page.mouse.move(box.x, box.y);
        await page.mouse.down({ button });
        for (let i = 1; i <= 8; i++) { await page.mouse.move(box.x + (dx * i) / 8, box.y + (dy * i) / 8); await pause(30); }
        await page.mouse.up({ button });
        await pause(700);
      };
      /** Turn the follow camera (a right drag, as a user would) to look past the avatar toward (x, z). */
      const aimAt = async (x, z) => {
        const c = await camNow(), a = await av();
        const want = Math.atan2(a.x - x, a.z - z), d = want - bearing(c);
        const dTheta = ((d + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI;
        await drag("right", (-dTheta * box.h) / (2 * Math.PI), 40);
      };
      const onHead = async () => { const c = await camNow(), a = await av(); return c.follow && Math.hypot(c.target[0] - a.x, c.target[2] - a.z) < 0.05 ? c : null; };
      await until(onHead, "the camera does not follow the walking avatar", 4000);
      const still = await av();
      for (const button of ["right", "left"]) {
        const before = await camNow();
        await drag(button, 220);
        const after = await until(onHead, `after a ${button} drag the view left the avatar`, 3000);
        assert(turned(before, after) > 0.4, `${label}: a ${button} drag did not turn the camera (${turned(before, after).toFixed(2)} rad)`);
        const a = await av();
        assert(Math.hypot(a.x - still.x, a.z - still.z) < 0.05 && (await probe("outside")) === null, `${label}: a ${button} drag moved the avatar`);
      }
      await page.mouse.move(box.x, box.y);
      await page.evaluate(() => { window.__kgwWheel = 0; document.querySelector(".kgw-canvas").addEventListener("wheel", () => window.__kgwWheel++, { capture: true }); });
      const zin0 = (await camNow()).dist;
      for (let i = 0; i < 6; i++) { await page.mouse.wheel({ deltaY: -240 }); await pause(60); }
      await pause(600);
      const zin = (await camNow()).dist;
      assert(zin < zin0 - 0.5 && zin >= 2.5 - 0.01, `${label}: the wheel did not zoom in within its limit (${zin0.toFixed(2)} to ${zin.toFixed(2)}; ${await page.evaluate(() => window.__kgwWheel)} wheel events on the canvas, under the pointer ${await page.evaluate((x, y) => { const e = document.elementFromPoint(x, y); return e?.tagName + "." + e?.className; }, box.x, box.y)}; ${JSON.stringify(await camNow())})`);
      await shot("camera-close");
      for (let i = 0; i < 40; i++) { await page.mouse.wheel({ deltaY: 400 }); await pause(25); }
      await pause(900);
      const zout = (await camNow()).dist;
      assert(zout > zin + 3 && zout <= 30.01, `${label}: the wheel did not zoom out within its limit (${zout.toFixed(2)})`);
      for (let i = 0; i < 24; i++) { await page.mouse.wheel({ deltaY: -400 }); await pause(25); }
      await pause(700);
      const cw = await camNow(), from = await av();
      await hold("w", 1000);
      const to = await av();
      const mx = to.x - from.x, mz = to.z - from.z, ml = Math.hypot(mx, mz) || 1;
      const bx = cw.target[0] - cw.pos[0], bz = cw.target[2] - cw.pos[2], bl = Math.hypot(bx, bz) || 1;
      assert((mx * bx + mz * bz) / (ml * bl) > 0.9, `${label}: W did not walk away from the camera`);
      results.tour.at(-1).camera = { turnedRight: true, zoom: { from: +zin0.toFixed(2), in: +zin.toFixed(2), out: +zout.toFixed(2) } };

      // to the fire by a click: a walk in steps, then the seat (first in sight of it: the camera follows the avatar)
      const roam0 = (await probe("scene")).roam;
      assert(roam0?.fire && roam0?.dockEnd && roam0?.door, `${label}: the probe has no roam points`);
      if (await probe("walkTo", roam0.fire.x + 4, roam0.fire.z - 2)) { await until(async () => (await av())?.moving, "the walk never began", 1500).catch(() => {}); await until(async () => !(await av())?.moving, "the walk toward the fire never ended", 30000); }
      await pause(800);
      await aimAt(roam0.fire.x, roam0.fire.z); // the follow camera looks where the user wants to go
      const fire = await spotPoint("fire");
      await page.mouse.click(fire.x, fire.y);
      // the whole way, into the seat: no step between two looks longer than a run covers
      const toFire = await watch(40000, async () => (await probe("outside")) === "fire");
      assert((await probe("outside")) === "fire", `${label}: the avatar never sat by the fire`);
      assert(toFire.maxStep < 0.6, `${label}: the avatar jumped to the fire (a ${toFire.maxStep.toFixed(2)} m step)`);
      await pause(1200);
      await shot("fire");
      // W stands up where it is and walks
      const seat = await av();
      const up = await hold("w", 900);
      assert((await probe("outside")) === null, `${label}: W did not stand the avatar up`);
      assert(Math.hypot(up.path[0][0] - seat.x, up.path[0][1] - seat.z) < 1.5, `${label}: standing up teleported the avatar`);

      // to the dock's end by a click, fish, stand up (first in sight of the dock)
      if (await probe("walkTo", roam0.dockEnd.x + 3, roam0.dockEnd.z - 6)) { await until(async () => (await av())?.moving, "the walk never began", 1500).catch(() => {}); await until(async () => !(await av())?.moving, "the walk toward the dock never ended", 30000); }
      const near = await av();
      await probe("shot", [near.x + 1.5, near.y + 4.5, near.z - 6], [roam0.dockEnd.x, 0.3, roam0.dockEnd.z]); // a user would orbit to look at it
      await pause(800);
      const fish = await spotPoint("fish");
      await page.mouse.click(fish.x, fish.y);
      const toDock = await watch(1500);
      assert(toDock.maxStep < 0.6, `${label}: the avatar jumped to the dock`);
      await until(async () => (await probe("outside")) === "fish", "the avatar never reached the dock's end", 60000);
      await pause(1000);
      await shot("dock");
      await hold("s", 700);

      // up the steps and in through the door, then out again
      const roam = (await probe("scene")).roam;
      assert(roam?.door, `${label}: the probe has no door point`);
      assert(await probe("walkTo", roam.door.x, roam.door.z), `${label}: the door is unreachable`);
      await until(async () => (await av())?.mode === "cabin", "walking into the doorway did not enter the cabin", 60000);
      await pause(1600);
      await shot("inside");
      const out = await until(async () => {
        await page.keyboard.down("s"); await pause(500); await page.keyboard.up("s");
        return (await av())?.mode === "grove" ? await av() : null;
      }, "walking out through the door did not reach the porch", 30000);
      results.tour.at(-1).doorOut = { x: out.x, z: out.z };
      await pause(1200);
      await shot("porch");
      // the camera turned round behind the house: the wall between pulls it in, in front of the wall (beside the
      // doorway, which a camera may look through)
      if (await probe("walkTo", 1.2, 3.9)) { await until(async () => (await av())?.moving, "the walk never began", 1500).catch(() => {}); await until(async () => !(await av())?.moving, "the walk along the porch never ended", 20000); }
      await pause(500);
      const cp = await until(async () => { const c = await camNow(); return c.follow ? c : null; }, "the camera does not follow on the porch", 4000);
      const want = Math.PI - bearing(cp), dTheta = ((want + Math.PI) % (2 * Math.PI) + 2 * Math.PI) % (2 * Math.PI) - Math.PI;
      await drag("right", (-dTheta * box.h) / (2 * Math.PI));
      await pause(600);
      const cb = await camNow();
      assert(Math.abs(Math.cos(bearing(cb)) + 1) < 0.2, `${label}: the camera did not turn behind the house (bearing ${bearing(cb).toFixed(2)})`);
      assert(cb.shown < cb.dist - 0.5 && cb.pos[2] > 2.7, `${label}: the house wall did not pull the camera in front of it (${JSON.stringify(cb)})`);
      results.tour.at(-1).wall = { dist: +cb.dist.toFixed(2), shown: +cb.shown.toFixed(2) };
      await shot("camera-wall");
      await closeWorld();
    }

    // every avatar: a walk and a run, two stills
    if (sweep) {
      label = "sweep";
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1000, deviceScaleFactor: 1, mobile: false });
      await openWorld();
      await until(async () => (await probe("avatars"))?.length > 1, "no installed worlds reached the avatar menu", 30000);
      // LUCID_DEMO_ONLY=<key,key>: only those worlds' figures (and the mini Lucid), for a re-check after a fix
      const only = process.env.LUCID_DEMO_ONLY ? new Set(process.env.LUCID_DEMO_ONLY.split(",")) : null;
      for (const id of await probe("avatars")) {
        if (only && id !== "lucid" && !only.has(id.split(":")[1])) continue;
        if ((await probe("save")).avatar !== id) {
          await page.evaluate(() => document.querySelector("[data-kgw-avatar]")?.click()); await pause(300);
          await page.evaluate((v) => document.querySelector(`[data-kgw-av="${v}"]`)?.click(), id); await pause(300);
          await page.evaluate(() => { if (document.querySelector("[data-kgw-avroot]")) document.querySelector("[data-kgw-avatar]")?.click(); }); await pause(900); // the menu shut (it would keep the keys)
        }
        // the same open start each time, a camera close behind and beside it, then a straight walk and a straight run
        // on (no turn mixed into the one-second slip mean); the follow keeps the camera's offset as it goes
        if (await probe("walkTo", -16, 8)) {
          await until(async () => (await av())?.moving, "the walk to the start never began", 1500).catch(() => {}); // it starts on the next frame
          await until(async () => !(await av())?.moving, "the walk to the start never ended", 40000).catch(() => {});
        }
        await pause(300);
        const at = await av();
        if (at) await probe("shot", [at.x + 2.0, at.y + 1.3, at.z + 3.2], [at.x, at.y + 0.55, at.z]);
        await pause(300);
        await page.keyboard.down("w");
        const w = await watch(2200);
        await page.screenshot({ path: join(outputDir, `sweep-${id.replace(/[^a-z0-9]+/gi, "-")}-a.png`) });
        await pause(240);
        await page.screenshot({ path: join(outputDir, `sweep-${id.replace(/[^a-z0-9]+/gi, "-")}-b.png`) });
        await page.keyboard.down("Shift");
        const r = await watch(2400);
        await page.keyboard.up("Shift");
        await page.keyboard.up("w");
        await pause(300);
        results.sweep.push({ avatar: id, kind: w.kind, moved: Math.round(w.moved * 100) / 100, slip: Math.round(Math.max(w.slip, r.slip) * 100) / 100, off: Math.round(Math.max(w.off, r.off) * 1000) / 1000, dash: w.dash || r.dash });
      }
      const bad = results.sweep.filter((s) => s.moved < 0.8 || s.dash || (s.kind !== "none" && s.slip >= MAX_SLIP) || s.off > 0.08);
      await writeFile(join(outputDir, "results.json"), JSON.stringify(results, null, 2));
      assert(!bad.length, `figures that walk badly: ${JSON.stringify(bad)}`);
    }
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify(results, null, 2));
    return { tour: results.tour, sweep: results.sweep.length };
  } catch (error) {
    await page.screenshot({ path: join(outputDir, "failure.png") }).catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, error: error.stack, errors, results, avatar: await av().catch(() => null) }, null, 2)).catch(() => {});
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: this demo installs worlds and writes the world's saves. Never run it against a real profile.");
  const sweep = process.env.LUCID_DEMO_SWEEP !== "0";
  if (sweep) {
    const dir = resolve(process.env.LUCID_DEMO_WORLDS || "../lucidagentIDEaddon/worlds/dist");
    const keys = process.env.LUCID_DEMO_WORLD_KEYS ? process.env.LUCID_DEMO_WORLD_KEYS.split(",") : allKeys(dir);
    await importWorlds(base, worldFiles(dir, keys));
  }
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    console.log(JSON.stringify(await verifyKg15(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-worlds-kg15"), sweep, process.env.LUCID_DEMO_TOUR !== "0"), null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_kg15.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
