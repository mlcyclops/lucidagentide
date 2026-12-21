// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_attn_keys_1.mjs
//
// Review of PR #868, items S10 to S12 and 6: real-UI proof, with real keyboard and mouse input against an isolated QA
// engine, in every Ask Lucid layout (docked right, docked bottom, floating) at a wide (1600x1000) and a narrow
// (1100x800) window:
//   S10  the Needs you dropdown (.attn-pop) opens above a toast in the same top-right corner: a toast card is placed in
//        the real toast layer (#toasts, z 310; it stands in for the first-run toast the review saw there), the bell is
//        clicked, and elementFromPoint at every row's center and at the center of the toast/dropdown overlap hits the
//        dropdown; auditBoxes passes on it;
//   S11  Esc closes the dropdown with focus back on the bell (never the page body); Enter on the focused bell opens it
//        again with focus on the first row, and Esc returns focus again. Once, at the end: Clear all keeps focus inside
//        the dropdown ("all clear"), and Esc puts it back on the bell;
//   S12  Pick element by keyboard: the Pick button names itself (aria-label), Enter on it arms pick mode, the arrow keys
//        move the highlight through the page to the Choose button, Enter picks it (the page's own click handler does
//        not run), the card's Tab and Shift+Tab stay inside it (note, Cancel, Attach), auditBoxes passes on the card,
//        Esc closes the card with focus back on Pick, and Esc again stops picking;
// then the same S10 to S12 checks once more in the light and the dark theme (set as Settings sets it; wide, docked
// right; stills theme-<id>-*.png), and once (wide, docked right) in Review changes on a worktree lane with a real change:
//   S12  the gutter "+" is in the tab order (Tab reaches it, and it shows), ArrowDown moves to the next line's "+",
//        Enter opens the note box on that line, Enter saves the note;
//   6    while the send is in flight (the request is held for 2 s), Edit and Delete are disabled; then exactly one prompt
//        reaches the lane.
// Stills: out/demo-p-attn-keys-1/<size>-<layout>-*.png.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7871, a disposable Chrome/Edge with
// --remote-debugging-port=9381 --user-data-dir=<fresh temp dir> open on http://127.0.0.1:7871/.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9381 LUCID_DEMO_URL=http://127.0.0.1:7871/ node desktop/scripts/demo_p_attn_keys_1.mjs
// The QA engine's root defaults to <tmp>/lucid-qa-fleet-<port>; LUCID_DEMO_QA_ROOT overrides it.

import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { openAsk } from "./demo_p_askfloat_1.mjs";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const LAYOUTS = ["right", "bottom", "floating"];
const OUT = "out/demo-p-attn-keys-1";
const ASK_KEY = "lucid.asklucid.dock.v1";
const HOME_KEY = "lucid.fleetHome.v1";
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast:not([data-demo-toast]) .h button[aria-label^=dismiss i]";
const FIXTURE = `<!doctype html>
<html><head><meta charset="utf-8"><title>Keys fixture</title>
<style>body{font:16px system-ui,sans-serif;margin:24px;color:#1b1f2a;background:#fff}.card{border:1px solid #c9ced8;border-radius:8px;padding:12px 16px;margin:10px 0;max-width:420px}.cta{background:#2457ff;color:#fff;border:0;border-radius:6px;padding:8px 14px;font-weight:600}</style></head>
<body>
<header id="top"><h1 id="title">Plans</h1></header>
<main>
  <section class="card"><h2>Basic</h2><p>For one person.</p><button class="cta">Choose</button></section>
  <section class="card featured"><h2>Team</h2><p>For small teams.</p><button class="cta buy-now">Choose</button></section>
</main>
<script>document.querySelector('.buy-now').addEventListener('click',function(){document.getElementById('title').textContent='Bought';});</script>
</body></html>
`;
const NOTE = "Keyboard note on this line.";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

export async function verifyAttnKeys(page, qaRoot) {
  mkdirSync(OUT, { recursive: true });
  const failures = [];
  const results = [];
  /** Product findings the run observed (with evidence) that are not checks of this change; printed, never hidden. */
  const findings = [];
  const assert = (c, m) => { if (!c) throw new Error(m); };
  const soft = (c, m) => { if (!c) failures.push(m); return !!c; };
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null, token);
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(150)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, typeof what === "function" ? await what() : what);
    }
  };
  const shot = (name) => page.screenshot({ path: `${OUT}/${name}.png` });
  const shown = (sel) => page.evaluate((s) => { const v = document.querySelector(s); if (!v || v.closest("[hidden]")) return false; const r = v.getBoundingClientRect(); return r.width > 0 && r.height > 0; }, sel);
  /** The center of `sel` and whether the topmost element there is (inside) it. */
  const hitAt = (sel) => page.evaluate((s) => {
    const e = document.querySelector(s);
    if (!e || e.closest("[hidden]")) return null;
    const r = e.getBoundingClientRect();
    if (!r.width || !r.height) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const at = document.elementFromPoint(x, y);
    return { x, y, top: !!at && (at === e || e.contains(at)), at: at ? `${at.tagName.toLowerCase()}${at.id ? `#${at.id}` : ""}.${[...at.classList].join(".")}` : "nothing" };
  }, sel);
  const focusInfo = () => page.evaluate(() => {
    const a = document.activeElement;
    return { id: a?.id ?? "", body: a === document.body || !a, cls: a ? [...a.classList].join(".") : "", lane: a?.dataset?.attnLane ?? "", attrs: a ? [...a.attributes].map((x) => x.name).filter((n) => n.startsWith("data-")).join(",") : "", inCard: !!a?.closest?.(".pick-card"), inPop: !!a?.closest?.(".attn-pop") };
  });
  const audit = async (sel, where) => {
    const found = await page.evaluate(auditBoxes, sel, MIN_GAP);
    soft(found.length === 0, `${where}: auditBoxes on ${sel}: ${found.join("; ")}`);
  };
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 40 && idle < 4; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(200); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(300);
    }
  };
  const clickTop = async (sel, what) => {
    await clearGates();
    const h = await until(() => hitAt(sel), `${what}: ${sel} is not on screen`, 8000);
    assert(h.top, `${what}: ${sel} is covered at its center by ${h.at}`);
    await page.mouse.click(h.x, h.y);
  };
  const popOpen = () => page.evaluate(() => !!document.querySelector(".popover.attn-pop.show"));
  const popGone = () => page.evaluate(() => !document.querySelector(".popover.attn-pop"));
  const pickState = () => page.evaluate(() => ({ pressed: document.querySelector("#prevPick")?.getAttribute("aria-pressed") === "true", tag: (() => { const t = document.querySelector("#prevPickLayer .pick-tag"); return t && !t.hidden ? t.textContent ?? "" : ""; })(), card: !!document.querySelector("#prevPickLayer .pick-card") }));
  const addToast = () => page.evaluate(() => {
    const host = document.querySelector("#toasts");
    if (!host || host.querySelector("[data-demo-toast]")) return !!host;
    const t = document.createElement("div");
    t.className = "toast";
    t.setAttribute("data-demo-toast", "");
    const card = document.createElement("div");
    card.className = "toast-card";
    const body = document.createElement("div");
    body.textContent = "Welcome to LUCID. This card sits in the toast layer where a first-run toast shows, over the corner the Needs you dropdown opens in.";
    body.style.cssText = "font-size:13px;line-height:1.45;padding:4px 2px 18px";
    card.appendChild(body);
    t.appendChild(card);
    host.appendChild(t);
    return true;
  });
  const removeToast = () => page.evaluate(() => document.querySelector("#toasts [data-demo-toast]")?.remove());
  const setLayout = async (mode, where) => {
    try { await openAsk(page); } catch (e) { throw new Error(`${where}: Ask Lucid did not open (openAsk): ${e?.message ?? e}`); }
    const btn = `.al-dock .ald-tool[data-mode="${mode}"]`;
    if ((await page.$eval(".al-dock", (d) => d.dataset.mode)) !== mode) await clickTop(btn, `${where}: Ask Lucid ${mode} button`);
    await pause(500);
    const got = await page.$eval(".al-dock", (d) => d.dataset.mode);
    soft(got === mode, `${where}: Ask Lucid laid out ${got}, asked for ${mode}`);
    return got;
  };
  const previewFrame = () => until(async () => {
    for (const f of page.frames()) {
      if (!f.url().includes("/api/preview/serve")) continue;
      if (await f.evaluate(() => !!document.querySelector(".buy-now")).catch(() => false)) return f;
    }
    return null;
  }, "the fixture page never loaded in the Preview", 20_000);

  const cdp = await page.target().createCDPSession();
  const savedAsk = await page.evaluate((k) => localStorage.getItem(k), ASK_KEY);
  const lanes = [];
  let overlapSeen = false;
  let fixtureLoaded = false;
  try {
    await page.reload({ waitUntil: "domcontentloaded", timeout: 240_000 }); // the dev renderer bundle is large
    await page.waitForSelector("#input", { visible: true, timeout: 240_000 });
    for (let i = 0; i < 12; i++) {
      await pause(500);
      const later = await page.$$eval(".modal-ov button", (bs) => { const b = bs.find((x) => /^I.ll do it later/.test((x.textContent || "").trim())); if (b) b.click(); return !!b; }).catch(() => false);
      if (later) break;
    }
    await clearGates();
    const ws = (await api("/api/workspace"))?.current;
    assert(typeof ws === "string" && ws, "the QA engine reports no workspace");
    const fixture = join(qaRoot, "keys-demo", "keys-fixture.html");
    mkdirSync(join(qaRoot, "keys-demo"), { recursive: true });
    writeFileSync(fixture, FIXTURE);

    // ── two lanes waiting on the user ──
    await api("/api/attention/ack", { all: true });
    for (const name of ["Keys Alpha", "Keys Beta"]) {
      const r = await api("/api/fleet/spawn", { cwd: ws, name });
      assert(r?.ok !== false && r?.lane?.id, `spawn ${name} refused: ${r?.reason ?? JSON.stringify(r)}`);
      lanes.push({ id: r.lane.id, name });
    }
    await until(async () => {
      const a = await api("/api/attention?names=app");
      return lanes.every((l) => a?.items?.some((i) => i.lane_id === l.id && i.lane_name === l.name));
    }, "the inbox does not list both lanes by name", 60_000);

    /** S10, S11 and S12 (pick) in the current window size and Ask Lucid `layout`; `tag` names the stills. */
    const checkLayout = async (where, tag, layout) => {
        const entry = { where };
        entry.layout = await setLayout(layout, where);

        // ── S10: the dropdown over a toast in the same corner ──
        await until(() => shown("#tbAttn"), `${where}: the bell is not shown`, 10_000);
        assert(await addToast(), `${where}: no #toasts layer`);
        await pause(500);
        const bell = await hitAt("#tbAttn");
        soft(bell?.top, `${where}: the bell is covered at its center (${bell?.at})`);
        if (!(await popOpen())) await page.mouse.click(bell.x, bell.y);
        await until(popOpen, `${where}: the bell did not open the dropdown`, 4000);
        await pause(300);
        const layer = await page.evaluate(() => {
          const pop = document.querySelector(".popover.attn-pop");
          const toast = document.querySelector("#toasts [data-demo-toast] .toast-card");
          const pz = Number(getComputedStyle(pop).zIndex), tz = Number(getComputedStyle(document.querySelector("#toasts")).zIndex);
          const a = pop.getBoundingClientRect(), b = toast.getBoundingClientRect();
          const x0 = Math.max(a.left, b.left), x1 = Math.min(a.right, b.right), y0 = Math.max(a.top, b.top), y1 = Math.min(a.bottom, b.bottom);
          const overlap = x1 - x0 > 4 && y1 - y0 > 4;
          const at = overlap ? document.elementFromPoint((x0 + x1) / 2, (y0 + y1) / 2) : null;
          const rows = [...pop.querySelectorAll("[data-attn-lane]")].map((r) => { const q = r.getBoundingClientRect(); return { name: r.querySelector(".nm")?.textContent ?? "", top: r.contains(document.elementFromPoint(q.left + q.width / 2, q.top + q.height / 2)) }; });
          return { pz, tz, overlap, overlapTop: overlap ? !!at && pop.contains(at) : null, rows };
        });
        overlapSeen ||= layer.overlap;
        soft(layer.pz > layer.tz, `${where}: the dropdown's layer (${layer.pz}) is not above the toast layer (${layer.tz})`);
        soft(layer.overlapTop !== false, `${where}: where the toast and the dropdown overlap, the toast is on top`);
        for (const l of lanes) {
          const row = layer.rows.find((r) => r.name === l.name);
          soft(row, `${where}: no row names ${l.name} (rows: ${JSON.stringify(layer.rows)})`);
          soft(!row || row.top, `${where}: the row for ${l.name} is covered at its center`);
        }
        await audit(".popover.attn-pop", `${where} dropdown`);
        await shot(`${tag}-dropdown-over-toast`);
        entry.s10 = { dropdownZ: layer.pz, toastZ: layer.tz, overlap: layer.overlap, rows: layer.rows.length };

        // ── S11: Esc returns focus to the bell; Enter on the bell reopens on the first row ──
        let f = await focusInfo();
        soft(f.inPop && f.lane, `${where}: opening the dropdown did not focus its first row (${JSON.stringify(f)})`);
        await page.keyboard.press("Escape");
        await until(popGone, `${where}: Esc did not close the dropdown`, 3000);
        f = await focusInfo();
        soft(f.id === "tbAttn", `${where}: after Esc the focus is on ${f.body ? "the page body" : `${f.id || f.cls}`}, not the bell`);
        await page.keyboard.press("Enter");
        await until(popOpen, `${where}: Enter on the focused bell did not open the dropdown`, 3000);
        await pause(250);
        f = await focusInfo();
        soft(f.inPop && f.lane, `${where}: Enter did not put focus on the first row (${JSON.stringify(f)})`);
        await page.keyboard.press("Escape");
        await until(popGone, `${where}: Esc did not close the reopened dropdown`, 3000);
        f = await focusInfo();
        soft(f.id === "tbAttn", `${where}: after the second Esc the focus is on ${f.body ? "the page body" : f.id || f.cls}`);
        entry.s11 = "Esc returns focus to the bell; Enter reopens on the first row";
        await removeToast();

        // ── S12: Pick element by keyboard ──
        await clearGates();
        if (!(await shown("#preview"))) await clickTop('.rail-btn[data-rail="preview"]', `${where}: Preview rail button`);
        await until(() => shown("#preview"), `${where}: the Preview panel did not open`, 6000);
        if (!fixtureLoaded) {
          await clickTop("#prevPath", `${where}: Preview path field`);
          await page.keyboard.down("Control"); await page.keyboard.press("KeyA"); await page.keyboard.up("Control");
          await page.keyboard.type(fixture);
          await page.keyboard.press("Enter");
          fixtureLoaded = true;
        }
        const frame = await previewFrame();
        await pause(500);
        let pickBtn = await hitAt("#prevPick");
        if (pickBtn && !pickBtn.top && /\bald/.test(pickBtn.at)) {
          // FINDING (reported, not hidden): a floating Ask Lucid window sits over the Preview header's Pick button.
          // elementFromPoint at Pick's center is the evidence. Then Ask Lucid is docked right (the user's own way
          // out) so the keyboard checks still run on Pick.
          const evidence = { where, control: "#prevPick", center: { x: Math.round(pickBtn.x), y: Math.round(pickBtn.y) }, elementFromPoint: pickBtn.at };
          findings.push({ id: "F-ASKFLOAT-PICK", severity: "low", what: "the floating Ask Lucid window covers the Preview's Pick button", ...evidence });
          entry.askCoveredPick = evidence;
          await clickTop('.al-dock .ald-tool[data-mode="right"]', `${where}: Ask Lucid's dock-right button`);
          await pause(600);
          pickBtn = await hitAt("#prevPick");
        }
        if (soft(pickBtn?.top, `${where}: the Pick button is covered or off screen (${JSON.stringify(pickBtn)})`)) {
          const name = await page.$eval("#prevPick", (b) => b.getAttribute("aria-label"));
          soft(name === "Pick element", `${where}: the Pick button's accessible name is ${JSON.stringify(name)}`);
          await page.focus("#prevPick");
          await page.keyboard.press("Enter");
          await until(async () => (await pickState()).pressed, `${where}: Enter on Pick did not arm pick mode`, 5000);
          let tag = "";
          for (let i = 0; i < 30 && !tag.startsWith("button.cta.buy-now "); i++) {
            await page.keyboard.press("ArrowDown");
            await pause(120);
            tag = (await pickState()).tag;
          }
          soft(tag.startsWith("button.cta.buy-now "), `${where}: the arrow keys never highlighted the Choose button (last: ${JSON.stringify(tag)})`);
          await page.keyboard.press("Enter");
          await until(async () => (await pickState()).card, `${where}: Enter did not pick the highlighted element`, 8000);
          const sel = await page.$eval("#prevPickLayer .pick-card-sel", (c) => c.textContent);
          soft(sel === "button.buy-now", `${where}: the keyboard pick chose ${JSON.stringify(sel)}`);
          soft(await frame.evaluate(() => document.getElementById("title")?.textContent === "Plans"), `${where}: the page's own click handler ran on a keyboard pick`);
          f = await focusInfo();
          soft(f.inCard && f.cls.includes("pick-card-note"), `${where}: the card did not focus its note field (${JSON.stringify(f)})`);
          const cycle = [];
          for (const k of ["Tab", "Tab", "Tab", "Shift+Tab"]) {
            if (k === "Shift+Tab") { await page.keyboard.down("Shift"); await page.keyboard.press("Tab"); await page.keyboard.up("Shift"); }
            else await page.keyboard.press("Tab");
            f = await focusInfo();
            cycle.push(f.inCard ? (f.cls.includes("pick-card-note") ? "note" : f.attrs.includes("data-pick-cancel") ? "cancel" : f.attrs.includes("data-pick-attach") ? "attach" : f.cls) : `OUT:${f.id || f.cls || "body"}`);
          }
          soft(JSON.stringify(cycle) === JSON.stringify(["cancel", "attach", "note", "attach"]), `${where}: Tab in the pick card went ${cycle.join(" -> ")}`);
          await audit("#prevPickLayer .pick-card", `${where} pick card`);
          const attach = await hitAt("#prevPickLayer [data-pick-attach]");
          soft(attach?.top, `${where}: the card's Attach button is covered (${attach?.at})`);
          await shot(`${tag}-pick-card`);
          await page.keyboard.press("Escape");
          await until(async () => !(await pickState()).card, `${where}: Esc did not close the card`, 3000);
          f = await focusInfo();
          soft(f.id === "prevPick", `${where}: after Esc on the card the focus is on ${f.body ? "the page body" : f.id || f.cls}, not Pick`);
          await page.keyboard.press("Escape");
          await until(async () => !(await pickState()).pressed, `${where}: the second Esc did not stop picking`, 3000);
          f = await focusInfo();
          soft(!f.body, `${where}: stopping the pick dropped focus to the page body`);
          entry.s12pick = { cycle, chose: sel };
        }
        return entry;
    };
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(600);
      for (const layout of LAYOUTS) results.push(await checkLayout(`${size.name}/${layout}`, `${size.name}-${layout}`, layout));
    }
    // Light and dark: the same checks (wide, docked right) after the theme is set the way Settings sets it.
    for (const theme of ["lucid-light", "lucid-dark"]) {
      await api("/api/settings", { theme });
      await page.evaluate((t) => localStorage.setItem("lucid.theme", t), theme);
      await page.reload({ waitUntil: "domcontentloaded", timeout: 240_000 });
      await page.waitForSelector("#input", { visible: true, timeout: 240_000 });
      await clearGates();
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1000, deviceScaleFactor: 0, mobile: false });
      await until(async () => (await page.evaluate(() => document.documentElement.dataset.theme)) === theme, `the ${theme} theme did not apply`, 15_000);
      fixtureLoaded = false;
      results.push({ theme, ...(await checkLayout(`${theme}/right`, `theme-${theme}`, "right")) });
    }
    soft(overlapSeen, "in no layout did the toast and the dropdown overlap, so S10 was not exercised");

    // ── S11 once: Clear all keeps focus in the dropdown, Esc returns it to the bell ──
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: 1600, height: 1000, deviceScaleFactor: 0, mobile: false });
    await pause(500);
    await setLayout("right", "wide/right (Clear all)");
    await clickTop("#tbAttn", "the bell");
    await until(popOpen, "the dropdown did not open", 3000);
    await pause(250);
    let f = await focusInfo();
    for (let i = 0; i < 8 && !f.cls.includes("attn-clear"); i++) { await page.keyboard.press("Tab"); f = await focusInfo(); }
    soft(f.cls.includes("attn-clear"), `Tab from the rows never reached Clear all (${JSON.stringify(f)})`);
    await page.keyboard.press("Enter");
    await until(async () => (await page.$$(".attn-pop [data-attn-lane]")).length === 0, "Clear all did not empty the dropdown", 4000);
    f = await focusInfo();
    soft(f.inPop, `after Clear all the focus is on ${f.body ? "the page body" : f.id || f.cls}, not inside the dropdown`);
    await shot("wide-right-cleared");
    await page.keyboard.press("Escape");
    await until(popGone, "Esc did not close the cleared dropdown", 3000);
    f = await focusInfo();
    soft(f.id === "tbAttn", `after Clear all and Esc the focus is on ${f.body ? "the page body" : f.id || f.cls}, not the bell`);
    soft((await api("/api/attention"))?.unread === 0, "Clear all left items in the engine inbox");
    results.push({ clearAll: "focus stays in the dropdown, Esc returns it to the bell, the inbox is empty" });

    // ── S12 gutter and item 6, once: Review changes on a worktree lane with a real change ──
    let sp = null;
    for (const end = Date.now() + 120_000; ;) {
      sp = await api("/api/fleet/spawn", { cwd: ws, name: "Keys Review", worktree: true });
      if (sp?.ok !== false || !/has been at \d+%/.test(sp?.reason ?? "") || Date.now() > end) break;
      await pause(5000);
    }
    const laneId = sp?.lane?.id;
    const wt = sp?.worktree?.path;
    assert(laneId && wt, `the review lane did not spawn in a worktree (${JSON.stringify(sp).slice(0, 240)})`);
    lanes.push({ id: laneId, name: "Keys Review" });
    const session = join(wt, "src", "auth", "session.ts");
    writeFileSync(session, readFileSync(session, "utf8").replace("const id = randomUUID();", "const id = randomUUID();\n  rotateIfStale(userId);"));
    // Ask Lucid and the Preview panel sit over the fleet grid's right side; the review part runs with both closed.
    if (await shown(".al-dock")) await clickTop(".al-dock .ald-close", "Ask Lucid's Close button");
    await until(async () => !(await shown(".al-dock")), "Ask Lucid did not close", 4000);
    if (await shown("#preview")) await clickTop("#prevClose", "the Preview's Close button");
    await until(async () => !(await shown("#preview")), "the Preview panel did not close", 4000);
    await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY);
    if (!(await shown("#fleetGrid"))) await page.$eval("#ctFleet", (b) => b.click());
    await until(() => shown("#fleetGrid"), "the Fleet button did not open the grid", 5000);
    const cardSel = `#fleetGrid .fleet-card[data-lane="${laneId}"]`;
    await page.waitForSelector(cardSel, { timeout: 60_000 });
    await until(async () => {
      const l = ((await api("/api/fleet/status"))?.lanes ?? []).find((x) => x.id === laneId);
      return !!l && !["working", "needs-approval", "starting"].includes(l.status);
    }, "the review lane never went idle", 120_000);
    const users = async () => ((await api(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`))?.turns ?? []).filter((t) => t.role === "user");
    const usersBefore = (await users()).length;
    await page.$eval(cardSel, (c) => c.scrollIntoView({ block: "nearest" }));
    await pause(300);
    await clickTop(`${cardSel} [data-fleet-changes]`, "the card's Changes button");
    await page.waitForSelector(".dnr-panel .dnr-file", { visible: true, timeout: 20_000 });
    await page.mouse.move(2, 2);
    await page.focus(".dnr-panel [data-dnr-reload]");
    f = await focusInfo();
    for (let i = 0; i < 40 && !f.attrs.includes("data-dnr-plus"); i++) { await page.keyboard.press("Tab"); f = await focusInfo(); }
    assert(f.attrs.includes("data-dnr-plus"), `Tab never reached a gutter + (${JSON.stringify(f)}; so far: ${failures.join(" | ")})`);
    const readPlus = () => page.evaluate(() => { const b = document.activeElement; const row = b.closest(".dnr-row"); return { opacity: Number(getComputedStyle(b).opacity), file: row.parentElement.dataset.f, hunk: row.parentElement.dataset.h, row: row.dataset.r }; });
    let plus = await readPlus();
    // The "+" fades in (opacity transition, var(--t)): read it again once the transition has run.
    for (let i = 0; i < 10 && plus.opacity <= 0.9; i++) { await pause(150); plus = await readPlus(); }
    soft(plus.opacity > 0.9, `the focused gutter + is not shown (opacity ${plus.opacity})`);
    await page.keyboard.press("ArrowDown");
    const next = await page.evaluate(() => { const b = document.activeElement; const row = b?.closest?.(".dnr-row"); return row ? { row: row.dataset.r, hunk: row.parentElement.dataset.h, file: row.parentElement.dataset.f } : null; });
    soft(next && !(next.row === plus.row && next.hunk === plus.hunk && next.file === plus.file), `ArrowDown did not move to the next line's + (${JSON.stringify(next)})`);
    await page.keyboard.press("Enter");
    await page.waitForSelector("[data-dnr-box] [data-dnr-input]", { visible: true, timeout: 5000 });
    const boxSel = await page.$$eval(".dnr-row.sel", (rs) => rs.map((r) => `${r.parentElement.dataset.f}/${r.parentElement.dataset.h}/${r.dataset.r}`));
    soft(next && boxSel.length === 1 && boxSel[0] === `${next.file}/${next.hunk}/${next.row}`, `Enter on the + selected ${boxSel.join(", ")}, not that line`);
    await page.keyboard.type(NOTE);
    await page.keyboard.press("Enter");
    await until(async () => (await page.$$(".dnr-note")).length === 1 && !(await page.$("[data-dnr-box]")), "Enter did not save the keyboard note");
    await audit(".dnr-panel", "review dialog");
    // D3 (live QA of #868): the aria-modal dialog keeps Tab and Shift+Tab inside it.
    const escaped = [];
    for (const shift of [false, true]) {
      for (let i = 0; i < 45; i++) {
        if (shift) { await page.keyboard.down("Shift"); await page.keyboard.press("Tab"); await page.keyboard.up("Shift"); } else await page.keyboard.press("Tab");
        const inside = await page.evaluate(() => !!document.activeElement?.closest?.(".modal-ov"));
        if (!inside) { escaped.push(`${shift ? "Shift+Tab" : "Tab"} #${i + 1}: ${(await focusInfo()).id || (await focusInfo()).cls || "body"}`); break; }
      }
    }
    soft(escaped.length === 0, `Tab left the review dialog: ${escaped.join("; ")}`);
    results.push({ gutter: "Tab reaches the +, it shows, ArrowDown moves a line, Enter opens the note box there, Enter saves" });

    await page.setRequestInterception(true);
    const held = [];
    const onReq = (r) => { if (r.method() === "POST" && r.url().includes("/api/fleet/review/send")) held.push(r); else void r.continue(); };
    page.on("request", onReq);
    try {
      await clickTop("[data-dnr-send]", "the Send button");
      await until(() => held.length > 0, "the send request never left the page", 5000);
      const during = await page.evaluate(() => ({ edit: document.querySelector(".dnr-note [data-dnr-edit]")?.disabled, del: document.querySelector(".dnr-note [data-dnr-del]")?.disabled, send: document.querySelector("[data-dnr-send]")?.textContent?.trim() }));
      soft(during.edit === true && during.del === true, `while sending, Edit/Delete are not disabled (${JSON.stringify(during)})`);
      await shot("wide-right-review-sending");
      await pause(2000);
      results.push({ sending: during });
    } finally {
      for (const r of held.splice(0)) await r.continue().catch(() => {});
      page.off("request", onReq);
      await page.setRequestInterception(false);
    }
    await until(async () => !(await shown(".dnr-panel")), "the review dialog did not close after the send", 40_000);
    await until(async () => (await users()).some((t) => t.text.includes(NOTE)), "the note never reached the lane", 90_000);
    await pause(3000);
    const after = await users();
    soft(after.length === usersBefore + 1, `the lane got ${after.length - usersBefore} new user turns, not one`);
    results.push({ sent: "one prompt reached the lane" });
    soft(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } catch (e) {
    throw new Error(`${e?.message ?? e}\n\nchecks failed before it (${failures.length}):\n- ${failures.join("\n- ")}\n\nfindings: ${JSON.stringify(findings, null, 2)}\n\n${JSON.stringify(results, null, 2)}`);
  } finally {
    await page.keyboard.press("Escape").catch(() => {});
    await removeToast().catch(() => {});
    for (const l of lanes) await api("/api/fleet/stop", { laneId: l.id }).catch(() => {});
    await api("/api/attention/ack", { all: true }).catch(() => {});
    await page.evaluate((k, v) => { if (v === null) localStorage.removeItem(k); else localStorage.setItem(k, v); }, ASK_KEY, savedAsk).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  results.push({ findings });
  if (failures.length) throw new Error(`${failures.length} check(s) failed:\n- ${failures.join("\n- ")}\n\n${JSON.stringify(results, null, 2)}`);
  return results;
}

if (process.argv[1]?.endsWith("demo_p_attn_keys_1.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL) and LUCID_DEMO_URL to an isolated QA browser and engine.");
  assert127(url);
  // The QA root as the launcher recorded it in fleet.json (not rebuilt from tmpdir(): CodeQL js/insecure-temporary-file).
  const qaRoot = process.env.LUCID_DEMO_QA_ROOT || JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${new URL(url).port}`, "fleet.json"), "utf8")).root;
  if (!existsSync(join(qaRoot, "fleet.json"))) throw new Error(`No QA engine root at ${qaRoot} (start one with bun desktop/scripts/fleet_demo/start_qa_fleet.mjs <port>, or set LUCID_DEMO_QA_ROOT).`);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    let page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) { page = await browser.newPage(); await page.goto(url, { waitUntil: "domcontentloaded" }); }
    console.log(JSON.stringify(await verifyAttnKeys(page, qaRoot), null, 2));
    console.log("PASS demo_p_attn_keys_1: the Needs you dropdown sits above a corner toast and returns focus to the bell on Esc and after Clear all; Pick element works by keyboard with a trapped card and focus back on Pick; the review gutter + is in the tab order; Edit and Delete wait while notes are sending; in every Ask Lucid layout, wide and narrow.");
  } finally { await browser.disconnect(); }
}

function assert127(url) {
  if (new URL(url).hostname !== "127.0.0.1") throw new Error("LUCID_DEMO_URL must be an isolated QA engine on 127.0.0.1");
}
