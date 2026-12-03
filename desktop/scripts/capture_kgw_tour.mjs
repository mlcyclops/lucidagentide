// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/scripts/capture_kgw_tour.mjs - P-WORLDS.KG20 (ADR-0735): captures the Knowledge World tour's pictures from
// the running app, staged like a user through the real UI and the sample grove's probes.
//
// Attach only to an isolated QA engine and a disposable browser (it lands monsters, roasts, collects treasures and
// changes the world's options in that profile).
//   Engine:  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7881
//   Browser: chrome --remote-debugging-port=9381 --user-data-dir=<temp dir> --autoplay-policy=no-user-gesture-required
//   Run:     LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7881/
//            [LUCID_DEMO_WORLDS=<dir with world-*.lplugin.zip>] [LUCID_DEMO_WORLD_KEYS=<key,key>]
//            [LUCID_TOUR_OUT=desktop/renderer/assets/kgw-tour] [LUCID_DEMO_OUTPUT_DIR=out/capture-kgw-tour]
//            [LUCID_TOUR_ONLY=<slide,slide>] node desktop/scripts/capture_kgw_tour.mjs
//
// LUCID_TOUR_ONLY recaptures just those slides (their scenes only) and merges them into the manifest; asking for
// "catches" redraws the collage from the monster cells an earlier run kept in the evidence folder (same
// LUCID_DEMO_OUTPUT_DIR), landing only the monsters whose cell is missing. Each scene has a fixed avatar slot, so a
// recaptured slide keeps the avatar a full run gives it.
//
// With LUCID_DEMO_WORLDS the signed Agent World packages in that folder are imported first (the newest version of each
// key, exactly as demo_p_worlds_kg13 does), so their casts are in the Avatar menu; the slides then cycle through those
// avatars (picked in the real Avatar menu), one per scene, the mini Lucid when there are none. On the sample grove
// (?kgwDemo=1) at 1600x1000 it stages each slide: the cabin style from the View menu (Florida cracker, Ozarks log,
// Island beach house), the time of day from the View menu, the dock, the fire, the hunting stand, a tree, the cabin and
// the chest through clicks and keys; each Leviathan-class monster is landed at the dock through fishing's own landing
// path (the probe landFish) so it surfaces beside the dock; the Sasquatch's beats are forced by its probe. The controls
// hint is hidden for every picture (the probe shotMode; the collage's cells also hide the fishing panel and card).
//
// Each picture is the stage only, captured at 1280 px wide, encoded to WEBP in the page (quality stepped down until it
// fits its share of the 1.2 MB total, at most 90 KB) with a 192x108 filmstrip thumbnail. The collage "The ultimate
// catches" is drawn in the page on a 2D canvas from the four monster captures (2x2, a caption plate on each, a title
// band). manifest.json next to the pictures names, for each, the slide, the avatar, the cabin style, the time of day
// and when it was captured, so every slide traces to a real capture. Full-size PNGs of every capture go to the
// evidence folder. A slide that fails is reported (and the run exits 1) after the others are captured.

import { mkdir, readFile, writeFile } from "node:fs/promises";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const VIEW = { width: 1600, height: 1000 };
const OUT_W = 1280;
const SHOT_MAX = 90 * 1024;
const TOTAL_MAX = Math.round(1.2 * 1024 * 1024);
const THUMB = { w: 192, h: 108, q: 0.6, est: 6 * 1024 };
const QUALITIES = [0.82, 0.76, 0.7, 0.64, 0.58, 0.52, 0.46, 0.4];
const COLLAGE = { w: 1280, h: 800 };
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const MARKERS = ["kgw-tour", "landFish", "shotMode", "collectEggs", "lucid.kgw.tour.v1"];
/** kgw_tour_model.ts TOUR_SLIDES, in tour order: one picture per id (assets/kgw-tour/<id>.webp and <id>-t.webp). */
const SLIDES = ["catches", "dock", "surfacing", "harmonica", "climb", "hunt", "roast", "eat", "sq-peek", "sq-drink", "sq-fire", "day", "night", "avatars", "workshop", "chest"];
const COLLAGE_ID = "catches";
/** The scenes with an avatar of their own (slots 0..10), the one the mini Lucid takes, and the cast roles in the order
 *  the slots try them (kgw_model avatarRoster: w:<world>:<role>). */
const AVATAR_SLOTS = 11;
const LUCID_SLOT = 9;
const ROLE_SUFFIXES = ["hub", "agent", "sub-hub", "sub-agent"];
/** The Leviathan-class monsters (kgw_fishing_model MONSTERS), where they live and where they are caught. */
const MONSTERS = [
  { id: "king-gator", name: "Old Bonesnap", style: "florida", place: "Cypress lake", lb: 980 },
  { id: "loch-ness", name: "The Loch Ness Monster", style: "ozarks", place: "Spring hollow", lb: 3600 },
  { id: "goliath-grouper", name: "Goliath grouper", style: "island", place: "The reef", lb: 620 },
  { id: "tiger-shark", name: "Tiger shark", style: "island", place: "The reef", lb: 1050 },
];
const FIRE = { x: -5.6, z: 8.4 }; // the fire pit's middle (kgw_scene FIRE_AT, every style)
const OVERVIEW = [[14, 11, 44], [0, 3.5, 0]]; // demo_p_worlds_kg17's overview still
const CABIN_VIEW = [[5.5, 3, 12.5], [0, 2.4, 1]]; // demo_p_worlds_kg17's cabin still
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };

/** Every world key with a package in `dir` (world-<key>-<semver>.lplugin.zip). */
const allKeys = (dir) => [...new Set(readdirSync(dir).map((f) => /^world-(.+)-\d+\.\d+\.\d+\.lplugin\.zip$/.exec(f)?.[1]).filter(Boolean))].sort();

/** The newest package of each wanted key in `dir` (as demo_p_worlds_kg13). */
function worldFiles(dir, keys) {
  const files = readdirSync(dir).filter((f) => /^world-.+-\d+\.\d+\.\d+\.lplugin\.zip$/.test(f));
  const ver = (f) => /-(\d+)\.(\d+)\.(\d+)\.lplugin\.zip$/.exec(f).slice(1).map(Number);
  const newer = (a, b) => { const x = ver(a), y = ver(b); for (let i = 0; i < 3; i++) if (x[i] !== y[i]) return x[i] > y[i]; return false; };
  const out = [];
  for (const k of keys) {
    const mine = files.filter((f) => f.startsWith(`world-${k}-`) && /^\d/.test(f.slice(`world-${k}-`.length)));
    if (!mine.length) continue;
    out.push(join(dir, mine.reduce((a, b) => (newer(b, a) ? b : a))));
  }
  return out;
}

/** Import the given world packages (signed) into the loopback QA engine; answer the installed world ids. */
async function importWorlds(base, files) {
  assert(["127.0.0.1", "localhost", "[::1]"].includes(new URL(base).hostname), `${base} is not a loopback QA engine; refusing to upload world packages`);
  const html = await (await fetch(base)).text();
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(html)?.[1];
  assert(token, "no lucid-token meta on the engine page");
  for (const file of files) {
    const r = await fetch(new URL("/api/worlds/import", base), {
      method: "POST", headers: { "x-lucid-token": token, "content-type": "application/json", "x-lucid-filename": encodeURIComponent(basename(file)) }, body: readFileSync(file),
    });
    const j = await r.json().catch(() => null);
    assert(j?.ok && j.data?.world, `importing ${basename(file)} failed: HTTP ${r.status} ${JSON.stringify(j).slice(0, 300)}`);
  }
  const list = await (await fetch(new URL("/api/worlds", base), { headers: { "x-lucid-token": token } })).json();
  return (list?.data?.worlds ?? []).map((w) => w.id);
}

// ------------------------------------------------------------------------------------------------ in the page

/** Runs in the page: a PNG (base64) to WEBP at the first quality that fits `budget` bytes, and a cover-cropped
 *  thumbnail. */
async function encodeInPage(png, budget, qualities, tw, th, tq) {
  const img = new Image();
  img.src = `data:image/png;base64,${png}`;
  await img.decode();
  const c = document.createElement("canvas");
  c.width = img.naturalWidth;
  c.height = img.naturalHeight;
  c.getContext("2d").drawImage(img, 0, 0);
  const body = (u) => u.slice(u.indexOf(",") + 1);
  const bytes = (u) => Math.floor((body(u).length * 3) / 4);
  let url = "", q = qualities[0];
  for (q of qualities) {
    url = c.toDataURL("image/webp", q);
    if (!url.startsWith("data:image/webp")) throw new Error("this browser cannot encode WEBP from a canvas");
    if (bytes(url) <= budget) break;
  }
  const t = document.createElement("canvas");
  t.width = tw;
  t.height = th;
  const s = Math.max(tw / c.width, th / c.height), sw = tw / s, sh = th / s;
  const g = t.getContext("2d");
  g.imageSmoothingQuality = "high";
  g.drawImage(c, (c.width - sw) / 2, (c.height - sh) / 2, sw, sh, 0, 0, tw, th);
  return { webp: body(url), quality: q, w: c.width, h: c.height, thumb: body(t.toDataURL("image/webp", tq)) };
}

/** Runs in the page: the collage of the ultimate catches (a title band, then the four monster captures 2x2, each with
 *  a caption plate in the Knowledge World's palette), as a PNG (base64). */
async function collageInPage(cells, W, H) {
  const imgs = await Promise.all(cells.map(async (c) => { const i = new Image(); i.src = `data:image/png;base64,${c.png}`; await i.decode(); return i; }));
  const cv = document.createElement("canvas");
  cv.width = W;
  cv.height = H;
  const g = cv.getContext("2d");
  const font = getComputedStyle(document.body).fontFamily || "system-ui, sans-serif";
  const BAND = 86, PAD = 12, GAP = 10;
  g.fillStyle = "#060c1a";
  g.fillRect(0, 0, W, H);
  const band = g.createLinearGradient(0, 0, W, 0);
  band.addColorStop(0, "#0b1630");
  band.addColorStop(1, "#16264f");
  g.fillStyle = band;
  g.fillRect(0, 0, W, BAND);
  g.fillStyle = "rgba(255, 201, 74, 0.55)";
  g.fillRect(0, BAND - 2, W, 2);
  g.textBaseline = "middle";
  g.fillStyle = "#ffc94a";
  g.font = `800 36px ${font}`;
  g.fillText("The ultimate catches", PAD + 16, BAND / 2 - 11, W - 2 * PAD - 32);
  g.fillStyle = "#c9d4ea";
  g.font = `500 17px ${font}`;
  g.fillText("Leviathan-class monsters of the Knowledge World, woken by the Leviathan lure", PAD + 16, BAND / 2 + 21, W - 2 * PAD - 32);
  const cw = (W - PAD * 2 - GAP) / 2, ch = (H - BAND - PAD * 2 - GAP) / 2;
  cells.forEach((c, k) => {
    const x = PAD + (k % 2) * (cw + GAP), y = BAND + PAD + Math.floor(k / 2) * (ch + GAP);
    const im = imgs[k];
    const s = Math.max(cw / im.naturalWidth, ch / im.naturalHeight), sw = cw / s, sh = ch / s;
    g.save();
    g.beginPath();
    g.roundRect(x, y, cw, ch, 12);
    g.clip();
    g.drawImage(im, (im.naturalWidth - sw) / 2, (im.naturalHeight - sh) / 2, sw, sh, x, y, cw, ch);
    g.restore();
    g.strokeStyle = "rgba(255, 255, 255, 0.12)";
    g.lineWidth = 1;
    g.beginPath();
    g.roundRect(x + 0.5, y + 0.5, cw - 1, ch - 1, 12);
    g.stroke();
    // the plate: the monster's name, then where it lives and its weight
    const sub = `${c.place}, ${c.lb.toLocaleString("en-US")} lb`;
    g.font = `800 21px ${font}`;
    const nw = g.measureText(c.name).width;
    g.font = `600 14px ${font}`;
    const swd = g.measureText(sub).width;
    const pw = Math.min(cw - 24, Math.max(nw, swd) + 30), ph = 60, px = x + 12, py = y + ch - ph - 12;
    g.fillStyle = "rgba(10, 20, 40, 0.86)";
    g.beginPath();
    g.roundRect(px, py, pw, ph, 10);
    g.fill();
    g.strokeStyle = "rgba(255, 201, 74, 0.5)";
    g.stroke();
    g.fillStyle = "#ffffff";
    g.font = `800 21px ${font}`;
    g.fillText(c.name, px + 15, py + 21, pw - 30);
    g.fillStyle = "#ffc94a";
    g.font = `600 14px ${font}`;
    g.fillText(sub, px + 15, py + 43, pw - 30);
  });
  const u = cv.toDataURL("image/png");
  return u.slice(u.indexOf(",") + 1);
}

// ------------------------------------------------------------------------------------------------ the capture

/** `only`: the slide ids to recapture (LUCID_TOUR_ONLY), null for all of them. */
export async function captureTour(page, base, out, evidence, worldIds, only = null) {
  await mkdir(out, { recursive: true });
  await mkdir(evidence, { recursive: true });
  const errors = [];
  const onError = (e) => errors.push(e.message);
  const onConsole = (m) => { if (m.type() === "error" && /WebGLProgram|Shader Error|THREE\./.test(m.text())) errors.push(m.text().slice(0, 600)); };
  page.on("pageerror", onError);
  page.on("console", onConsole);
  const cdp = await page.target().createCDPSession();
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
  const canvasAt = (x, y) => page.evaluate((px, py) => document.elementFromPoint(px, py)?.classList.contains("kgw-canvas") ?? false, x, y);
  const spotPoint = async (which, ms = 20000) => until(async () => {
    const a = (await probe("scene")).spots[which];
    if (!a?.on) return null;
    await pause(150);
    const b = (await probe("scene")).spots[which];
    return b.on && Math.hypot(a.x - b.x, a.y - b.y) < 2 && await canvasAt(b.x, b.y) ? b : null;
  }, `the ${which} spot is not on screen`, ms);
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
  /** Walk (the probe's roamTo, the route a click on the ground takes) to (x, z) and wait until it stands. */
  const walk = async (x, z) => {
    if (await probe("walkTo", x, z)) {
      // the walk starts on the next frames: wait for it to begin before waiting for it to end
      await until(async () => (await av())?.moving, "", 1500).catch(() => {});
      await until(async () => { const a = await av(); return a && !a.moving; }, `the avatar did not walk to ${x.toFixed(1)}, ${z.toFixed(1)}`, 40000);
    }
    await pause(400);
  };
  const escUntil = async (done, message) => {
    for (let i = 0; i < 8 && !(await done()); i++) { await page.keyboard.press("Escape"); await pause(350); }
    await until(done, message);
  };
  const standing = async () => (await probe("outside")) === null && (await probe("scene")).outdoor === null && !(await probe("fish"))?.open;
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
  /** A tier-up card or a reveal over the world goes (Esc reaches them before any activity). */
  const clearCards = async () => {
    for (let i = 0; i < 8; i++) {
      const g = await probe("groom"), t = await probe("tiers");
      if (!g?.reveal && !g?.review?.open && !g?.offer && !t?.open) return;
      await page.keyboard.press("Escape");
      await pause(400);
    }
  };
  const closeMenu = async (sel, btn) => {
    if (await page.$(sel)) await click(btn);
    await until(async () => !await page.$(sel), `the menu ${sel} did not close`);
  };
  const setTime = async (mode) => {
    if ((await probe("time"))?.mode === mode) return;
    await click("[data-kgw-viewmenu]");
    await click(`[data-kgw-opt="time"][data-value="${mode}"]`);
    await until(async () => (await probe("time"))?.mode === mode, `the time of day did not change to ${mode}`);
    await closeMenu("[data-kgw-vroot]", "[data-kgw-viewmenu]");
    await pause(800);
  };
  const pickStyle = async (style) => {
    if ((await probe("save"))?.style === style) return;
    await click("[data-kgw-viewmenu]");
    await click(`[data-kgw-opt="style"][data-value="${style}"]`);
    await until(async () => (await probe("save"))?.style === style, `the style did not change to ${style}`);
    await closeMenu("[data-kgw-vroot]", "[data-kgw-viewmenu]");
    await until(async () => { const s = await probe("scene"); return s && s.frames > 10 && s.island === (style === "island") ? s : null; }, `the world was not rebuilt as ${style}`, 30000);
    await pause(1500);
  };
  const openWorld = async () => {
    await clearGates();
    if (!await page.$("#knowledge:not([hidden])")) await click("[data-rail=knowledge]");
    await click("#kgWorld");
    await page.waitForSelector("#kgwView.open", { visible: true, timeout: 40000 });
    await until(async () => (await probe("scene"))?.frames > 10, "the world never drew 10 frames", 40000);
    // the sample grove never opens the tour by itself (no kgwTour=1 here), so nothing covers the stage
    await probe("shotMode", "hint");
  };

  // ---- the avatars: the Avatar menu's list (labels as the menu shows them), spread over the scenes: each scene has its
  // own slot (AVATAR_SLOT), so a recapture of some slides keeps their avatars; the slots walk the menu's worlds evenly
  // (every Nth world, not the alphabet's head) with a different role each time, and the mini Lucid takes one slot
  let labels = new Map();
  let rows = [];
  const avatarFor = (slot) => {
    const worlds = [...new Set(rows.map((r) => /^w:(.+):[^:]+$/.exec(r.id)?.[1]).filter(Boolean))];
    if (!worlds.length || slot === LUCID_SLOT) return "lucid";
    const j = slot > LUCID_SLOT ? slot - 1 : slot, n = AVATAR_SLOTS - 1;
    const key = worlds[Math.floor((j * worlds.length) / n) % worlds.length];
    const ids = new Set(rows.map((r) => r.id));
    const order = [...ROLE_SUFFIXES.slice(j % ROLE_SUFFIXES.length), ...ROLE_SUFFIXES.slice(0, j % ROLE_SUFFIXES.length)];
    const suffix = order.find((s) => ids.has(`w:${key}:${s}`));
    return suffix ? `w:${key}:${suffix}` : "lucid";
  };
  const readAvatars = async () => {
    await until(async () => (await probe("avatars"))?.length > 1 || !worldIds.length, "the installed worlds never reached the avatar menu", 30000);
    await click("[data-kgw-avatar]");
    await page.waitForSelector("[data-kgw-avroot] [data-kgw-av]", { visible: true, timeout: 10000 });
    rows = await page.$$eval("[data-kgw-avroot] [data-kgw-av]", (bs) => bs.map((b) => ({ id: b.dataset.kgwAv, label: (b.textContent ?? "").trim() })));
    await closeMenu("[data-kgw-avroot]", "[data-kgw-avatar]");
    labels = new Map(rows.map((r) => [r.id, r.label]));
  };
  const pickAvatar = async (id) => {
    if ((await probe("save")).avatar === id) return;
    await click("[data-kgw-avatar]");
    await click(`[data-kgw-av="${id}"]`);
    await until(async () => (await probe("save"))?.avatar === id, `${id}: the avatar menu did not switch`);
    await closeMenu("[data-kgw-avroot]", "[data-kgw-avatar]");
    await pause(900);
  };
  /** This scene's avatar, picked in the Avatar menu (the avatar stands: no activity is on). */
  const avatarAt = async (slot) => { const id = avatarFor(slot); await pickAvatar(id); return id; };

  // ---- the pictures
  const shots = new Map();
  const cells = new Map();
  const clip = async () => {
    const c = await page.$eval("[data-kgw-stage]", (e) => { const r = e.getBoundingClientRect(); return { x: r.x, y: r.y, width: r.width, height: r.height }; });
    return { ...c, scale: OUT_W / c.width };
  };
  const meta = async () => {
    const s = await probe("save"), t = await probe("time");
    return { avatar: { id: s.avatar, label: labels.get(s.avatar) ?? s.avatar }, style: s.style, time: t?.day ? "day" : "night", captured: new Date().toISOString() };
  };
  /** The stage as a PNG (base64) at 1280 px wide, with what it shows; kept full size in the evidence folder. */
  const grab = async (name, moveAway = true) => {
    if (moveAway) await page.mouse.move(2, 2); // no leaf tip under the pointer
    await pause(120);
    const m = await meta();
    const png = await page.screenshot({ type: "png", encoding: "base64", clip: await clip() });
    await writeFile(join(evidence, `${name}.png`), Buffer.from(png, "base64"));
    return { png, ...m };
  };
  const snap = async (id, note, moveAway = true) => { shots.set(id, { ...(await grab(id, moveAway)), note }); };
  /** At the dock like a user: near it, look at it, click it, until fishing is open. */
  const toDock = async () => {
    const dock = (await probe("scene")).roam.dockEnd;
    for (let attempt = 0; attempt < 3; attempt++) {
      // in sight of the dock (as demo_p_worlds_kg15): walk toward it, then the camera over the avatar's shoulder looks at
      // the dock's end the way a user would orbit to it (the follow camera can end up under the porch roof)
      await walk(dock.x + 3, dock.z - 6);
      const near = await av();
      await probe("shot", [near.x + 1.5, (near.y ?? 0) + 4.5, near.z - 6], [dock.x, 0.3, dock.z]);
      await pause(800);
      const p = await spotPoint("fish", 6000).catch(async () => { await lookToward(dock.x, dock.z); return spotPoint("fish"); });
      await page.mouse.click(p.x, p.y);
      if (await until(async () => (await probe("fish"))?.open, "", 30000).then(() => true, () => false)) { await pause(1800); return; }
      await escUntil(standing, "Esc did not clear the way to the dock");
    }
    throw new Error(`${label}: the avatar did not get to fish off the dock`);
  };
  const offDock = () => escUntil(async () => !(await probe("fish"))?.open && (await probe("outside")) === null, "Esc did not stop fishing");
  /** Land a monster at the open dock and keep its cell for the collage (the fishing panel and card hidden). */
  const monsterCell = async (m) => {
    assert(await probe("landFish", m.id, m.lb), `${label}: ${m.id} could not be landed here`);
    await pause(1300); // up from the deep in about a second
    await clearCards();
    await probe("shotMode", "clean");
    const c = await grab(`cell-${m.id}`);
    cells.set(m.id, c);
    // kept beside its PNG, so a later LUCID_TOUR_ONLY=catches run can draw the collage without landing it again
    await writeFile(join(evidence, `cell-${m.id}.json`), JSON.stringify({ avatar: c.avatar, style: c.style, time: c.time, captured: c.captured }));
    await probe("shotMode", "hint");
  };
  const toFire = async () => {
    for (let attempt = 0; attempt < 3; attempt++) {
      const at = (await probe("scene")).roam.fire;
      await pause(1200);
      await walk(at.x + 2, at.z - 1.5);
      await lookToward(FIRE.x, FIRE.z);
      const p = await spotPoint("fire");
      await page.mouse.click(p.x, p.y);
      if (await until(async () => (await probe("outside")) === "fire", "", 30000).then(() => true, () => false)) { await pause(1600); return; }
      await escUntil(async () => (await probe("outside")) === null && !(await probe("guide")).open, "Esc did not clear the way to the fire");
    }
    throw new Error(`${label}: the avatar did not sit by the fire`);
  };
  const lightFire = async () => {
    if (!(await probe("scene")).fire.lit) await click(".kgw-guide [data-kgw-guide-act=light]");
    await until(async () => (await probe("scene")).fire.lit, "the fire did not light");
  };
  const sq = () => probe("sasquatch");
  const onStage = async () => { const s = await sq(); return s && s.state !== "hidden" && s.screen.on && await canvasAt(s.screen.x, s.screen.y) ? s : null; };
  const busy = async () => {
    const camp = await probe("camp"), harp = await probe("harp"), guide = await probe("guide");
    return !!((await probe("fish"))?.open || (await probe("outside")) !== null || camp?.cook?.open || camp?.hunt?.open || harp?.ui?.open
      || (await probe("climb")) || guide?.open || (await probe("tour"))?.open || await page.$("[data-kgw-avroot], [data-kgw-vroot]"));
  };
  /** After a failed slide: everything put away (never the world itself), the Grove, the Sasquatch hidden. */
  const recover = async () => {
    for (let i = 0; i < 10 && await page.$("#kgwView.open") && await busy(); i++) { await page.keyboard.press("Escape"); await pause(400); }
    if (!await page.$("#kgwView.open")) await openWorld();
    if ((await probe("scene"))?.mode === "cabin") { await click("[data-kgw-mode=grove]"); await pause(1500); }
    await page.mouse.up({ button: "left" }).catch(() => {});
    await page.keyboard.up("ArrowUp").catch(() => {});
    await probe("sasquatchDo", "hide");
    await probe("shotMode", "hint");
  };

  /** A scene: its cabin style and time of day (set from the View menu before it runs), the slides it captures, the
   *  monster cells it lands for the collage, and its avatar slot (none: the avatar stays as it is). */
  const steps = [];
  const step = (name, o, fn) => steps.push({ name, ...o, cells: o.cells ?? [], fn });

  // ---- Florida cracker, at night: the dock and Old Bonesnap, the hunt, a banyan, the fire, the roast, the Sasquatch
  step("dock", { style: "florida", time: "night", slides: ["dock"], cells: ["king-gator"], slot: 0 }, async () => {
    await toDock();
    await page.keyboard.down("Space"); await pause(700); await page.keyboard.up("Space"); // cast
    await until(async () => ["waiting", "nibble", "bite"].includes((await probe("fish")).phase), "Space did not cast");
    await pause(1800); // the bobber lands, its ripples spread
    await clearCards();
    await snap("dock", "Fishing panel shown; line out on the lake.");
    await monsterCell(MONSTERS[0]);
    await offDock();
  });
  step("hunt", { style: "florida", time: "night", slides: ["hunt"], slot: 1 }, async () => {
    await walk(2.5, -3.4);
    await lookToward(2.2, -6.2);
    const stand = await spotPoint("hunt");
    await page.mouse.click(stand.x, stand.y);
    await until(async () => (await probe("guide")).open, "a click on the hunting stand showed no card", 20000);
    await click(".kgw-guide [data-kgw-guide-act=go]");
    await until(async () => (await probe("camp")).hunt?.open && (await probe("camp")).scene?.hunt.bow, "Go hunting did not take the bow");
    await pause(800);
    let drawn = false;
    for (let tries = 0; tries < 10 && !drawn; tries++) {
      const h = (await probe("camp")).hunt, me = await av();
      const live = h.animals.filter((a) => a.state !== "down" && a.state !== "gone").sort((a, b) => Math.hypot(a.x - me.x, a.z - me.z) - Math.hypot(b.x - me.x, b.z - me.z));
      const target = live[0];
      if (!target) { await pause(1500); continue; }
      await lookToward(target.x, target.z);
      const at = await probe("animalAt", target.id);
      if (!at?.on || !await canvasAt(at.x, at.y)) continue;
      await page.mouse.move(at.x, at.y - 10);
      await pause(200);
      await page.mouse.down({ button: "left" });
      for (let k = 0; k < 9; k++) { const p2 = await probe("animalAt", target.id); if (p2?.on) await page.mouse.move(p2.x, p2.y - 10); await pause(100); }
      await snap("hunt", "Bow drawn at an animal; the hunt panel shown.", false);
      await page.mouse.up({ button: "left" });
      drawn = true;
    }
    assert(drawn, `${label}: no animal came on screen to draw the bow at`);
    await pause(1200);
    await escUntil(async () => !(await probe("camp")).hunt?.open, "Esc did not end the hunt");
  });
  step("climb", { style: "florida", time: "night", slides: ["climb"], slot: 2 }, async () => {
    const leaf = await until(async () => {
      const s = await probe("scene");
      for (const l of s.leaves.filter((x) => x.on).slice(0, 40)) if (await canvasAt(l.x, l.y)) return l;
      return null;
    }, "no leaf is on screen to pick");
    await page.mouse.click(leaf.x, leaf.y);
    await click("[data-kgw-leaf] [data-kgw-climb]");
    await until(async () => (await probe("climb")) !== null, "Climb this tree did not start a climb", 40000);
    await until(async () => (await probe("guide")).step === "climb", "the climbing guidance did not show");
    await click('.kgw-guide [data-kgw-guide-act="ok"]');
    await page.keyboard.down("ArrowUp");
    await until(async () => { const c = await probe("climb"); return c && (/^top:/.test(c.from) || !/^base:/.test(c.from)) && c.height > 1.5 ? c : null; }, "holding up never reached the trunk top", 40000);
    await pause(2500);
    await page.keyboard.up("ArrowUp");
    await pause(800);
    await clearCards();
    await snap("climb", "High in a banyan, the climb guidance put away.");
    await page.keyboard.press("Escape");
    await until(async () => (await probe("climb")) === null, "Esc did not jump down from the tree");
    await pause(1500);
  });
  step("harmonica", { style: "florida", time: "night", slides: ["harmonica"], slot: 3 }, async () => {
    await toFire();
    await lightFire();
    await click('.kgw-guide [data-kgw-guide-act="harp"]');
    await until(async () => (await probe("harp"))?.ui?.open, "Play harmonica did not open the harmonica");
    await until(async () => { const s = (await probe("harp")).scene; return s?.on && s.cam === "face" && !s.flying; }, "the face close-up never landed");
    await pause(900);
    await page.keyboard.down("4"); await pause(350);
    await snap("harmonica", "Face close-up, hole 4 blown; the harmonica panel shown.");
    await page.keyboard.up("4");
    for (let i = 0; i < 4 && (await probe("harp")).ui?.open; i++) { await page.keyboard.press("Escape"); await pause(300); }
    await until(async () => { const h = await probe("harp"); return !h.ui?.open && !h.scene?.on; }, "Esc did not put the harmonica away");
    await escUntil(standing, "Esc did not stand the avatar up from the fire");
    await pause(1200);
  });
  step("roast-eat-friend", { style: "florida", time: "night", slides: ["roast", "eat", "sq-fire"], slot: 4 }, async () => {
    await probe("emptyBasket");
    const meal = await probe("stock", "fish", "old-moss", 14.2); // a legendary bass, its find certain
    assert(meal, `${label}: could not stock a fish for the spit`);
    await toFire();
    await lightFire();
    await click(".kgw-guide [data-kgw-guide-act=cook]");
    await until(async () => (await probe("camp")).cook?.open, "Cook did not open the cook panel");
    await pause(1200);
    await click(`.kgw-cook [data-cook-id="${meal}"]`);
    await click(".kgw-cook [data-cook-act=put]");
    await until(async () => (await probe("camp")).scene?.spit?.food, "the spit shows no food");
    await pause(2500);
    await click(".kgw-cook [data-cook-act=leave]");
    await until(async () => !(await probe("camp")).cook?.open, "Leave it roasting did not close the cook panel");
    await pause(1600);
    await until(async () => (await probe("roast"))?.label?.shown, "the label over the spit does not show");
    await clearCards();
    await snap("roast", "Left roasting: the label over the spit; the fire card shown.");
    // Old Bonesnap landed at the dock made the Sasquatch a friend: with food on the spit it comes to the fire
    if (!(await sq())?.save?.friend) await probe("sasquatchDo", "leviathan");
    if ((await sq()).state !== "sit") await probe("sasquatchDo", "campfire");
    await until(async () => (await sq()).state === "sit", "the Sasquatch never sat down at the fire", 45000);
    await page.keyboard.press("e"); // check the roast: the cook panel opens at it
    await until(async () => (await probe("camp")).cook?.open, "E by the fire did not open the cook panel at the roast");
    await until(async () => ["done", "perfect"].includes((await probe("camp")).cook?.grade), "the roast never got done", 120000);
    await click(".kgw-cook [data-cook-act=off]");
    await until(async () => (await probe("camp")).cook?.phase === "ready", "Take it off did not end the roast");
    await click(".kgw-cook [data-cook-act=eat]");
    await until(async () => (await probe("camp")).scene?.eating !== null, "the avatar does not eat");
    await pause(1500);
    shots.set("eat", { ...(await grab("eat")), note: "Eating from the hands, the face close-up; the cook panel shown." });
    await until(async () => (await probe("camp")).cook?.phase === "result", "the meal never ended", 20000);
    await until(async () => (await sq()).face === "beam", "the shared meal did not make it beam", 8000);
    await click(".kgw-cook [data-cook-act=done]");
    await until(async () => !(await probe("camp")).cook?.open, "Done did not close the cook panel");
    await pause(1400); // the camera back at the fire seat
    await clearCards();
    // the payoff: the Fire pit card put away with its X (the avatar stays seated), the friend beaming after the shared
    // meal (it stays SHARE_STAY_S, at least 30 s), a camera from across the fire framing the two of them
    if (await page.$(".kgw-guide [data-kgw-guide-close]")) await click(".kgw-guide [data-kgw-guide-close]");
    await until(async () => !(await probe("guide")).open, "the Fire pit card did not close");
    const f = await until(async () => { const v = await sq(); return v.state === "sit" && v.face === "beam" && v.blueEyes ? v : null; }, "the Sasquatch is not beaming at the fire", 5000);
    // where its face points (kgw_sasquatch_model faceTo: yaw = atan2(dx, dz), so forward is (sin yaw, cos yaw)); seated it
    // faces the fire, so the camera stands across the fire from it, turned ~30 degrees toward the avatar's side, 4 m
    // out and 1.75 m up, looking between its head and the fire: its face large, the fire in front, the avatar at the edge
    const me = await av();
    const fx = Math.sin(f.yaw), fz = Math.cos(f.yaw), dist = 4;
    const camAt = (deg) => { const a = (deg * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a); return { x: f.x + (fx * c - fz * s) * dist, z: f.z + (fx * s + fz * c) * dist, deg }; };
    const toAv = (p) => Math.hypot(p.x - me.x, p.z - me.z);
    const pick = [30, -30, 35, -35, 25, -25, 40, -40].map(camAt)
      .sort((a, b) => (Math.abs(a.deg) - Math.abs(b.deg)) * 10 + (toAv(a) - toAv(b))) // the avatar's side first at each angle
      .find((p) => toAv(p) >= 1.3); // never inside the avatar
    assert(pick, `${label}: no camera spot across the fire clear of the avatar`);
    await probe("shot", [pick.x, 1.75, pick.z], [f.x + fx * 0.9, 1.3, f.z + fz * 0.9]);
    await pause(900);
    const faced = await sq();
    const vx = pick.x - faced.x, vz = pick.z - faced.z, vl = Math.hypot(vx, vz) || 1;
    const dot = (Math.sin(faced.yaw) * vx + Math.cos(faced.yaw) * vz) / vl;
    assert(dot > 0.6, `${label}: the Sasquatch does not face the camera (facing . to-camera = ${dot.toFixed(2)})`);
    await until(async () => { const v = await onStage(); return v && v.head.on && await canvasAt(v.head.x, v.head.y) ? v : null; }, "the beaming Sasquatch is not in the shot", 5000);
    await probe("shotMode", "clean");
    await snap("sq-fire", "The friend Sasquatch beaming across the fire after the shared meal (face beam, blue eyes); the Fire pit card closed; camera from across the fire framing both (the probe's shot).");
    await probe("shotMode", "hint");
    await escUntil(standing, "Esc did not stand the avatar up from the fire");
    await pause(1200);
  });

  // ---- Ozarks log: the Loch Ness Monster by day, day and night from above, the Sasquatch in the trees and at the shore,
  // the porch with the Avatar menu, the cabin and the chest
  step("surfacing", { style: "ozarks", time: "day", slides: ["surfacing"], cells: ["loch-ness"], slot: 5 }, async () => {
    await toDock();
    await monsterCell(MONSTERS[1]);
    await pause(300);
    await clearCards();
    await snap("surfacing", "Landed through the catch path: the monster surfacing beside the dock, its catch card shown.");
    await offDock();
  });
  step("day-night", { style: "ozarks", time: "day", slides: ["day", "night"] }, async () => {
    await probe("shot", ...OVERVIEW);
    await pause(1400);
    await snap("day", "Overview still (demo_p_worlds_kg17's camera), Day chosen in the View menu.");
    await setTime("night");
    await probe("shot", ...OVERVIEW);
    await pause(1400);
    await snap("night", "The same overview still, Night chosen in the View menu.");
  });
  step("sq-peek", { style: "ozarks", time: "night", slides: ["sq-peek"], slot: 6 }, async () => {
    let peeked = false;
    for (const [x, z] of [[2, -9], [9, 1], [-11, -2], [0, 10]]) {
      await walk(x, z);
      if (!(await probe("sasquatchDo", "peek"))) continue;
      const p = await sq();
      await lookToward(p.x, p.z);
      const v = await until(async () => { const s = await onStage(); return s && s.peek > 0.9 ? s : null; }, "", 9000).catch(() => null);
      if (!v) { await probe("sasquatchDo", "hide"); continue; }
      await snap("sq-peek", "A peek from cover, forced by the sample grove's probe (sasquatchDo peek).");
      peeked = true;
      break;
    }
    assert(peeked, `${label}: no peek from cover came on screen`);
    await probe("sasquatchDo", "hide");
  });
  step("sq-drink", { style: "ozarks", time: "night", slides: ["sq-drink"], slot: 7 }, async () => {
    await walk(-2, 10.5);
    assert(await probe("sasquatchDo", "drink"), `${label}: no drinking spot on the shore`);
    const d = await sq();
    await lookToward(d.x, d.z);
    await until(onStage, "the drinking Sasquatch is not on screen", 8000);
    await until(async () => { const v = await sq(); const c = (v.t % 3.2) / 3.2; return v.state === "drink" && c > 0.5 && c < 0.7 ? v : null; }, "no sip", 8000);
    await snap("sq-drink", "Drinking at the shore, forced by the sample grove's probe (sasquatchDo drink).");
    await probe("sasquatchDo", "hide");
  });
  step("avatars", { style: "ozarks", time: "night", slides: ["avatars"], slot: 8 }, async () => {
    await walk(0.9, 7);
    await probe("shot", ...CABIN_VIEW);
    await pause(1200);
    await click("[data-kgw-avatar]");
    await page.waitForSelector("[data-kgw-avroot] [data-kgw-av]", { visible: true, timeout: 10000 });
    await pause(500);
    await snap("avatars", "In front of the porch with the Avatar menu open (the menu overlaps the stage).");
    await closeMenu("[data-kgw-avroot]", "[data-kgw-avatar]");
  });
  step("workshop-chest", { style: "ozarks", time: "night", slides: ["workshop", "chest"], slot: LUCID_SLOT }, async () => {
    await click("[data-kgw-mode=cabin]");
    await until(async () => (await probe("scene")).mode === "cabin", "the Cabin button did not go in");
    await pause(2200);
    await clearCards();
    await snap("workshop", "The Cabin view (the roof cut away).");
    await click("[data-kgw-chest]");
    await page.waitForSelector("[data-kgw-chestpanel]:not([hidden])", { visible: true, timeout: 10000 });
    await pause(800);
    await snap("chest", "The Chest of Wonders open in the Cabin.");
    await click("[data-kgw-chest]");
    await click("[data-kgw-mode=grove]");
    await until(async () => (await probe("scene")).mode === "grove", "the Grove button did not go out");
    await pause(1500);
  });

  // ---- Island beach house, by day: the Goliath grouper and the tiger shark
  step("reef", { style: "island", time: "day", slides: [], cells: ["goliath-grouper", "tiger-shark"], slot: 10 }, async () => {
    await toDock();
    await monsterCell(MONSTERS[2]);
    await monsterCell(MONSTERS[3]);
    await offDock();
  });

  const failed = [];
  const manifest = { generated: new Date().toISOString(), engine: base, viewport: `${VIEW.width}x${VIEW.height}`, width: OUT_W, worlds: worldIds, avatars: [], slides: [] };
  try {
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: VIEW.width, height: VIEW.height, deviceScaleFactor: 1, mobile: false });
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
    manifest.bundle = bundle.url;
    await openWorld();
    await readAvatars();
    manifest.avatars = steps.filter((s) => s.slot !== undefined).map((s) => { const id = avatarFor(s.slot); return { step: s.name, id, label: labels.get(id) ?? id }; });
    // a clean stage for every picture: no clue cards (every old note found), no tier-up cards (the top tier reached),
    // treasures in the chest, an empty basket, a stranger in the woods
    await probe("findAllNotes");
    for (let i = 0; i < 60 && (await probe("points"))?.tier !== "leviathan-master"; i++) { await probe("addPoints", 100); await pause(30); }
    await pause(600);
    await clearCards();
    await probe("collectEggs", 6);
    await pause(3500);
    if (await page.$("[data-kgw-found-close]")) await click("[data-kgw-found-close]");
    await clearCards();
    await probe("emptyBasket");
    await probe("sasquatchReset");
    // LUCID_TOUR_ONLY: only the scenes behind the slides asked for; the collage needs its four cells, so the scenes that
    // land them run too unless an earlier run left the cell (PNG and its note) in the evidence folder
    const cellKept = (id) => existsSync(join(evidence, `cell-${id}.png`)) && existsSync(join(evidence, `cell-${id}.json`));
    const runs = (s) => !only || s.slides.some((id) => only.has(id)) || (only.has(COLLAGE_ID) && s.cells.some((id) => !cellKept(id)));
    for (const s of steps.filter(runs)) {
      label = s.name;
      try {
        await escUntil(standing, "the avatar is not standing");
        await probe("sasquatchDo", "hide");
        await pickStyle(s.style);
        await setTime(s.time);
        if (s.slot !== undefined) await avatarAt(s.slot);
        await s.fn();
      } catch (error) {
        failed.push({ step: s.name, error: error.message });
        await page.screenshot({ path: join(evidence, `failure-${s.name}.png`) }).catch(() => {});
        await recover().catch((e) => failed.push({ step: `${s.name} (recover)`, error: e.message }));
      }
    }

    // ---- the collage, drawn in the page from the four monster cells (this run's, else an earlier run's kept cells)
    label = "collage";
    for (const m of MONSTERS) {
      if (cells.has(m.id) || !cellKept(m.id)) continue;
      const png = (await readFile(join(evidence, `cell-${m.id}.png`))).toString("base64");
      cells.set(m.id, { png, ...JSON.parse(await readFile(join(evidence, `cell-${m.id}.json`), "utf8")) });
    }
    const missingCells = MONSTERS.filter((m) => !cells.has(m.id)).map((m) => m.id);
    if (only && !only.has(COLLAGE_ID)) { /* not asked for: the collage already shipped stays */ }
    else if (missingCells.length) failed.push({ step: "collage", error: `monster cells missing: ${missingCells.join(", ")}` });
    else {
      const png = await page.evaluate(collageInPage, MONSTERS.map((m) => ({ png: cells.get(m.id).png, name: m.name, place: m.place, lb: m.lb })), COLLAGE.w, COLLAGE.h);
      await writeFile(join(evidence, "catches.png"), Buffer.from(png, "base64"));
      shots.set("catches", {
        png, avatar: null, style: "florida, ozarks, island", time: MONSTERS.map((m) => cells.get(m.id).time).join(", "), captured: new Date().toISOString(),
        note: "Collage drawn in the page (2D canvas) from the four monster captures below.",
        sources: MONSTERS.map((m) => { const c = cells.get(m.id); return { monster: m.id, name: m.name, avatar: c.avatar, style: c.style, time: c.time, captured: c.captured }; }),
      });
    }

    // ---- WEBP within the budget: every picture's share of the total, at most SHOT_MAX
    label = "encode";
    // a partial run (LUCID_TOUR_ONLY) replaces only its slides in the manifest; the rest stay as captured before
    const before = only && existsSync(join(out, "manifest.json")) ? JSON.parse(await readFile(join(out, "manifest.json"), "utf8")) : null;
    const kept = new Map((before?.slides ?? []).map((s) => [s.slide, s]));
    const got = SLIDES.filter((id) => shots.has(id) && (!only || only.has(id)));
    const budget = Math.min(SHOT_MAX, Math.floor((TOTAL_MAX - 8 * 1024 - SLIDES.length * THUMB.est) / SLIDES.length));
    for (const id of got) {
      const s = shots.get(id);
      const enc = await page.evaluate(encodeInPage, s.png, budget, QUALITIES, THUMB.w, THUMB.h, THUMB.q);
      const file = `${id}.webp`, thumb = `${id}-t.webp`;
      const a = Buffer.from(enc.webp, "base64"), b = Buffer.from(enc.thumb, "base64");
      await writeFile(join(out, file), a);
      await writeFile(join(out, thumb), b);
      kept.set(id, {
        slide: id, file, thumb, bytes: a.length, thumbBytes: b.length, quality: enc.quality, size: [enc.w, enc.h], overBudget: a.length > budget,
        avatar: s.avatar, style: s.style, time: s.time, captured: s.captured, note: s.note, ...(s.sources ? { sources: s.sources } : {}),
      });
    }
    manifest.slides = SLIDES.filter((id) => kept.has(id)).map((id) => kept.get(id));
    if (only) manifest.recaptured = got;
    let total = manifest.slides.reduce((n, s) => n + s.bytes + s.thumbBytes, 0);
    const missing = SLIDES.filter((id) => !kept.has(id));
    manifest.missing = missing;
    manifest.totalBytes = total;
    const mjson = JSON.stringify(manifest, null, 2);
    await writeFile(join(out, "manifest.json"), mjson);
    total += Buffer.byteLength(mjson);
    if (total > TOTAL_MAX) failed.push({ step: "budget", error: `the pictures total ${total} bytes, over ${TOTAL_MAX}` });
    if (errors.length) failed.push({ step: "page", error: errors.join(" | ").slice(0, 2000) });
    const summary = { out, evidence, totalBytes: total, budgetPerPicture: budget, slides: manifest.slides.map((s) => ({ slide: s.slide, bytes: s.bytes, quality: s.quality, avatar: s.avatar?.label ?? null, style: s.style, time: s.time })), missing, failed };
    await writeFile(join(evidence, "results.json"), JSON.stringify(summary, null, 2));
    return summary;
  } catch (error) {
    await page.screenshot({ path: join(evidence, "failure.png") }).catch(() => {});
    await writeFile(join(evidence, "failure.json"), JSON.stringify({ label, error: error.stack, errors, failed }, null, 2)).catch(() => {});
    throw new Error(`${label}: ${error.message}. Evidence: ${evidence}`, { cause: error });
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
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Set LUCID_DEMO_ISOLATED=1: the capture lands monsters, roasts, collects treasures and changes the world's options. Never run it against a real profile.");
  const out = resolve(process.env.LUCID_TOUR_OUT || fileURLToPath(new URL("../renderer/assets/kgw-tour", import.meta.url)));
  const evidence = resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/capture-kgw-tour");
  const only = process.env.LUCID_TOUR_ONLY ? new Set(process.env.LUCID_TOUR_ONLY.split(",").map((s) => s.trim()).filter(Boolean)) : null;
  const unknown = only ? [...only].filter((id) => !SLIDES.includes(id)) : [];
  assert(!unknown.length, `LUCID_TOUR_ONLY names unknown slides: ${unknown.join(", ")} (slides: ${SLIDES.join(", ")})`);
  let worldIds = [];
  if (process.env.LUCID_DEMO_WORLDS) {
    const dir = resolve(process.env.LUCID_DEMO_WORLDS);
    const keys = process.env.LUCID_DEMO_WORLD_KEYS ? process.env.LUCID_DEMO_WORLD_KEYS.split(",") : allKeys(dir);
    const files = worldFiles(dir, keys);
    assert(files.length, `no world packages found in ${dir}`);
    worldIds = await importWorlds(base, files);
  }
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect(endpoint ? { browserWSEndpoint: endpoint, defaultViewport: null } : { browserURL, defaultViewport: null });
  const page = await browser.newPage();
  try {
    const r = await captureTour(page, base, out, evidence, worldIds, only);
    console.log(JSON.stringify(r, null, 2));
    if (r.failed.length || r.missing.length) process.exitCode = 1;
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("capture_kgw_tour.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
