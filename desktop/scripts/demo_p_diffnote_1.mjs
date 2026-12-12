// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_diffnote_1.mjs
//
// P-DIFFNOTE.1 (ADR-0782): real-UI proof of Review changes on a Fleet lane, driven with real mouse and keyboard input
// against an isolated QA engine:
//   1. a lane spawned in its OWN git worktree (P-FLEET.WT1) gets a real change: a tracked file edited and a new
//      untracked file; its card's one Changes button is topmost at its center and a real click opens the dialog,
//      which lists both files as hunks;
//   2. note 1 by the gutter: hovering a row shows its "+" (topmost at its center); a drag from it over three rows
//      opens the note box; Shift+Enter adds a line, Enter saves;
//   3. note 2 by the keyboard: a Shift-drag selects two rows of the untracked file, `c` opens the box, Enter saves;
//      a third draft is typed and Esc cancels it; Edit changes note 2 in the list;
//   4. a Shift-drag that runs into the next file stays inside its own hunk;
//   5. auditBoxes is clean on the dialog in a wide (1600x1000) and a narrow (900x760) window, and the Commit and Send
//      buttons are topmost at their centers in both;
//   6. "Send 2 notes to agent" is clicked: the dialog closes, and EXACTLY ONE new user turn reaches the lane, holding
//      both notes (file, range, the fenced quote, the note text). Reopening the dialog shows no notes left, and Esc
//      closes it with focus back on the Changes button.
// The lane is stopped and removed at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7832, then a Chrome or Edge
// started with --remote-debugging-port=9342 --user-data-dir=<a fresh temp dir> open on http://127.0.0.1:7832/.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9342 LUCID_DEMO_URL=http://127.0.0.1:7832/ node desktop/scripts/demo_p_diffnote_1.mjs

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 900, height: 760 }];
const HOME_KEY = "lucid.fleetHome.v1";
const DOCK_KEY = "lucid.fleetDock.v1";
const NOTE_1 = "Compare session ids in constant time.";
const NOTE_1B = "Also log the rotation.";
const NOTE_2 = "Document the retention window.";
const NOTE_2_EDIT = " Thanks.";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

export async function verifyDiffNotes(page) {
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
      assert(Date.now() < end, what);
    }
  };
  const shown = (sel) => page.evaluate((s) => { const v = document.querySelector(s); if (!v || v.closest("[hidden]")) return false; const r = v.getBoundingClientRect(); return r.width > 0 && r.height > 0; }, sel);
  /** The center of `sel` and whether the topmost element there is (inside) it. */
  const hitAt = (sel) => page.evaluate((s) => {
    const e = document.querySelector(s);
    if (!e) return { found: false };
    const r = e.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const top = document.elementFromPoint(x, y);
    return { found: true, x, y, hit: !!top && (top === e || e.contains(top)), top: top ? `${top.tagName.toLowerCase()}.${[...top.classList].join(".")}` : "nothing" };
  }, sel);
  const expectHit = async (sel, label) => {
    const h = await hitAt(sel);
    assert(h.found, `${label}: ${sel} is not on the page`);
    assert(h.hit, `${label}: elementFromPoint at its center hits ${h.top}, not the control`);
    return h;
  };
  const rowSel = (file, hunk, row) => `.dnr-hunk[data-f="${file}"][data-h="${hunk}"] > .dnr-row[data-r="${row}"]`;
  const codeCenter = (sel) => page.$eval(`${sel} .dnr-code`, (e) => { e.scrollIntoView({ block: "center" }); const r = e.getBoundingClientRect(); return { x: r.left + Math.min(40, r.width / 2), y: r.top + r.height / 2 }; });
  const selected = () => page.$$eval(".dnr-row.sel", (rs) => rs.map((r) => `${r.parentElement.dataset.f}/${r.parentElement.dataset.h}/${r.dataset.r}`));
  const notesList = () => page.$$eval(".dnr-note", (ns) => ns.map((n) => ({ loc: n.querySelector(".dnr-note-loc")?.textContent ?? "", text: n.querySelector(".dnr-note-text")?.textContent ?? "" })));
  const fileIndex = (suffix) => page.$$eval(".dnr-file", (fs, s) => { const f = fs.find((x) => (x.querySelector(".dnr-path")?.textContent ?? "").endsWith(s)); return f ? Number(f.dataset.f) : -1; }, suffix);
  const firstRowOf = (file, kind) => page.$$eval(`.dnr-hunk[data-f="${file}"] > .dnr-row`, (rs, k) => { const r = rs.find((x) => x.dataset.kind === k); return r ? { hunk: Number(r.parentElement.dataset.h), row: Number(r.dataset.r) } : null; }, kind);
  const transcriptUsers = async (laneId) => ((await api(`/api/fleet/transcript?laneId=${encodeURIComponent(laneId)}`))?.turns ?? []).filter((t) => t.role === "user");
  const openGrid = async () => {
    await page.evaluate((k) => localStorage.setItem(k, "grid"), HOME_KEY);
    if (!(await shown("#fleetGrid"))) await page.$eval("#ctFleet", (b) => b.click());
    await until(() => shown("#fleetGrid"), "the Fleet button did not open the grid", 5000);
    await pause(400);
  };

  const cdp = await page.target().createCDPSession();
  const saved = await page.evaluate((d, h) => ({ dock: localStorage.getItem(d), home: localStorage.getItem(h) }), DOCK_KEY, HOME_KEY);
  const lanes = [];
  const results = [];
  try {
    await page.evaluate((d) => localStorage.removeItem(d), DOCK_KEY);
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 60_000 });
    // A QA engine with no model provider asks for one on every load; that is not what this proof is about.
    for (let i = 0; i < 12; i++) {
      await pause(500);
      const later = await page.$$eval(".modal-ov button", (bs) => { const b = bs.find((x) => /^I.ll do it later/.test((x.textContent || "").trim())); if (b) b.click(); return !!b; }).catch(() => false);
      if (later) break;
    }
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 0, mobile: false });
    await pause(500);

    // 1. a lane in its own worktree, with a real change on disk
    const ws = (await api("/api/workspace"))?.current;
    assert(ws, "the QA engine reports no workspace");
    let sp = null;
    for (const end = Date.now() + 180_000; ;) {
      sp = await api("/api/fleet/spawn", { cwd: ws, name: "Review QA", worktree: true });
      if (sp?.ok !== false || !/has been at \d+%/.test(sp?.reason ?? "") || Date.now() > end) break;
      await pause(5000);
    }
    const laneId = sp?.lane?.id;
    const wt = sp?.worktree?.path;
    assert(laneId && wt, `the QA lane did not spawn in a worktree (${JSON.stringify(sp).slice(0, 240)})`);
    lanes.push(laneId);
    const session = join(wt, "src", "auth", "session.ts");
    writeFileSync(session, readFileSync(session, "utf8")
      .replace("const id = randomUUID();", "const id = randomUUID();\n  rotateIfStale(userId);")
      .replace("sessions.set(id, { userId, createdAt: Date.now() });", "sessions.set(id, { userId, createdAt: Date.now(), rotatedAt: null });"));
    const retention = join(wt, "src", "audit", "retention.ts");
    mkdirSync(dirname(retention), { recursive: true });
    writeFileSync(retention, "export const RETENTION_DAYS = 90;\nexport function expired(at: number): boolean { return Date.now() - at > RETENTION_DAYS * 864e5; }\n");

    await openGrid();
    const cardSel = `#fleetGrid .fleet-card[data-lane="${laneId}"]`;
    await page.waitForSelector(cardSel, { timeout: 60_000 });
    await until(async () => {
      const l = ((await api("/api/fleet/status"))?.lanes ?? []).find((x) => x.id === laneId);
      return !!l && !["working", "needs-approval", "starting"].includes(l.status);
    }, "the QA lane never went idle", 120_000);
    const usersBefore = (await transcriptUsers(laneId)).length;

    const reviewBtn = `${cardSel} [data-fleet-changes]`;
    await page.$eval(cardSel, (c) => c.scrollIntoView({ block: "nearest" }));
    await pause(300);
    let h = await expectHit(reviewBtn, "the card's Changes button");
    await page.mouse.click(h.x, h.y);
    await page.waitForSelector(".dnr-panel .dnr-file", { visible: true, timeout: 20_000 });
    const sFile = await fileIndex("src/auth/session.ts");
    const rFile = await fileIndex("src/audit/retention.ts");
    assert(sFile >= 0 && rFile >= 0, "the review does not list both changed files");
    results.push({ opened: "Changes button topmost, dialog lists session.ts (tracked) and retention.ts (untracked)" });

    // 2. note 1 by the gutter "+": hover, drag over three rows, Shift+Enter, Enter
    const first = await firstRowOf(sFile, "del");
    assert(first, "session.ts shows no removed row");
    const r0 = rowSel(sFile, first.hunk, first.row);
    const c0 = await codeCenter(r0);
    await page.mouse.move(c0.x, c0.y);
    await pause(350);
    h = await expectHit(`${r0} [data-dnr-plus]`, "the hovered row's +");
    const plusOpacity = await page.$eval(`${r0} [data-dnr-plus]`, (b) => Number(getComputedStyle(b).opacity));
    assert(plusOpacity > 0.9, `the hovered row's + is not shown (opacity ${plusOpacity})`);
    await page.mouse.move(h.x, h.y);
    await page.mouse.down();
    const c2 = await page.$eval(rowSel(sFile, first.hunk, first.row + 2), (e) => { const r = e.getBoundingClientRect(); return { x: r.left + 120, y: r.top + r.height / 2 }; });
    await page.mouse.move(c2.x, c2.y, { steps: 6 });
    await page.mouse.up();
    await page.waitForSelector("[data-dnr-box] [data-dnr-input]", { visible: true, timeout: 5000 });
    assert((await selected()).length === 3, `the gutter drag did not select three rows (${(await selected()).join(", ")})`);
    await page.keyboard.type(NOTE_1);
    await page.keyboard.down("Shift"); await page.keyboard.press("Enter"); await page.keyboard.up("Shift");
    await page.keyboard.type(NOTE_1B);
    await page.keyboard.press("Enter");
    await until(async () => (await notesList()).length === 1 && !(await page.$("[data-dnr-box]")), "Enter did not save note 1");
    let notes = await notesList();
    assert(notes[0].text === `${NOTE_1}\n${NOTE_1B}`, `note 1 lost its second line: ${JSON.stringify(notes[0].text)}`);
    assert(/src\/auth\/session\.ts:\d+(-\d+)?$/.test(notes[0].loc), `note 1's place is not file:line (${notes[0].loc})`);
    results.push({ note1: `${notes[0].loc} by the gutter drag, two lines` });

    // 3. note 2 by Shift-drag and `c`; a third draft cancelled by Esc; note 2 edited in the list
    const ra = rowSel(rFile, 0, 0), rb = rowSel(rFile, 0, 1);
    const ca = await codeCenter(ra);
    await page.keyboard.down("Shift");
    await page.mouse.move(ca.x, ca.y);
    await page.mouse.down();
    const cb = await page.$eval(`${rb} .dnr-code`, (e) => { const r = e.getBoundingClientRect(); return { x: r.left + 40, y: r.top + r.height / 2 }; });
    await page.mouse.move(cb.x, cb.y, { steps: 4 });
    await page.mouse.up();
    await page.keyboard.up("Shift");
    assert(JSON.stringify(await selected()) === JSON.stringify([`${rFile}/0/0`, `${rFile}/0/1`]), `the Shift-drag selected ${(await selected()).join(", ")}`);
    assert(!(await page.$("[data-dnr-box]")), "a Shift-drag opened a box before c was pressed");
    await page.keyboard.press("c");
    await page.waitForSelector("[data-dnr-box] [data-dnr-input]", { visible: true, timeout: 5000 });
    await page.keyboard.type(NOTE_2);
    await page.keyboard.press("Enter");
    await until(async () => (await notesList()).length === 2, "Enter did not save note 2");
    // a draft cancelled with Esc leaves nothing behind, and the dialog stays open
    const cs = await codeCenter(rowSel(sFile, first.hunk, first.row));
    await page.keyboard.down("Shift"); await page.mouse.click(cs.x, cs.y); await page.keyboard.up("Shift");
    await page.keyboard.press("c");
    await page.waitForSelector("[data-dnr-box] [data-dnr-input]", { visible: true, timeout: 5000 });
    await page.keyboard.type("discard me");
    await page.keyboard.press("Escape");
    await until(async () => !(await page.$("[data-dnr-box]")), "Esc did not cancel the note box");
    assert((await notesList()).length === 2 && (await shown(".dnr-panel")), "Esc on the box removed a note or closed the dialog");
    await page.keyboard.press("Escape"); // clears the selection, keeps the dialog
    assert((await selected()).length === 0 && (await shown(".dnr-panel")), "Esc with a selection closed the dialog");
    const edit = await page.$$(".dnr-note [data-dnr-edit]");
    await edit[1].click();
    await page.waitForSelector(".dnr-note [data-dnr-input]", { visible: true, timeout: 5000 });
    await page.keyboard.type(NOTE_2_EDIT);
    await page.keyboard.press("Enter");
    await until(async () => (await notesList())[1]?.text === `${NOTE_2}${NOTE_2_EDIT}`, "Edit did not save note 2's new text");
    notes = await notesList();
    results.push({ note2: `${notes[1].loc} by Shift-drag and c, edited; an Esc draft left nothing` });

    // 4. a Shift-drag into the next file stays inside its hunk
    const lastHunk = await page.$$eval(`.dnr-hunk[data-f="${sFile}"]`, (hs) => hs.length - 1);
    const hunkLen = await page.$$eval(`.dnr-hunk[data-f="${sFile}"][data-h="${lastHunk}"] > .dnr-row`, (rs) => rs.length);
    const cl = await codeCenter(rowSel(sFile, lastHunk, 0));
    await page.keyboard.down("Shift");
    await page.mouse.move(cl.x, cl.y);
    await page.mouse.down();
    const far = await page.$eval(`.dnr-file[data-f="${rFile}"] .dnr-file-h`, (e) => { const r = e.getBoundingClientRect(); return { x: r.left + 60, y: r.top + r.height / 2 }; });
    await page.mouse.move(far.x, far.y, { steps: 6 });
    await page.mouse.up();
    await page.keyboard.up("Shift");
    const sel = await selected();
    assert(sel.length === hunkLen && sel.every((s) => s.startsWith(`${sFile}/${lastHunk}/`)), `a drag into the next file left its hunk: ${sel.join(", ")}`);
    await page.keyboard.press("Escape");
    results.push({ limit: `a drag into the next file stopped at its own hunk's last row (${hunkLen} rows)` });

    // 5. the dialog's spacing, wide and narrow, and the Send button topmost
    for (const size of SIZES) {
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(500);
      await page.mouse.move(2, 2); // no row hovered: the audit sees the dialog at rest
      await page.$eval(".dnr-diff", (d) => { d.scrollTop = 0; });
      await pause(250);
      const boxes = await page.evaluate(auditBoxes, ".dnr-panel", MIN_GAP);
      assert(boxes.length === 0, `${size.name}: auditBoxes on the review dialog: ${boxes.join(" | ")}`);
      await expectHit("[data-dnr-commit]", `${size.name}: the Commit button`);
      await expectHit("[data-dnr-send]", `${size.name}: the Send button`);
      results.push({ size: size.name, audit: "clean", commit: "topmost", send: "topmost" });
    }
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 0, mobile: false });
    await pause(400);

    // 6. one send, one prompt, both notes
    const label = await page.$eval("[data-dnr-send]", (b) => b.textContent.trim());
    assert(label === "Send 2 notes to agent", `the Send button reads "${label}"`);
    h = await expectHit("[data-dnr-send]", "the Send button");
    await page.mouse.click(h.x, h.y);
    await until(async () => !(await shown(".dnr-panel")), "the dialog did not close after the lane took the notes (see its footer line)", 40_000);
    const mine = (t) => t.text.includes("Review notes on your changes");
    const users = await until(async () => { const u = await transcriptUsers(laneId); return u.some(mine) ? u : null; }, "the notes never reached the lane as a turn", 90_000);
    await pause(4000); // a second, duplicate turn would land by now
    const after = await transcriptUsers(laneId);
    const turns = after.filter(mine);
    assert(turns.length === 1, `${turns.length} review prompts reached the lane, not exactly one`);
    assert(after.length === usersBefore + 1, `the lane got ${after.length - usersBefore} new user turns, not one`);
    const p = turns[0].text;
    for (const want of [NOTE_1, NOTE_1B, `${NOTE_2}${NOTE_2_EDIT}`, "src/auth/session.ts", "src/audit/retention.ts", "2 notes on 2 files", "export const RETENTION_DAYS = 90;", "rotateIfStale(userId);"]) {
      assert(p.includes(want), `the prompt is missing ${JSON.stringify(want)}`);
    }
    assert(p.split("UNTRUSTED_CONTENT_END").length === 4, "the prompt does not fence each quote exactly once");
    assert(!p.includes("discard me"), "the cancelled draft reached the lane");
    void users;
    // the notes were cleared only now: reopening shows none
    await page.$eval(cardSel, (c) => c.scrollIntoView({ block: "nearest" }));
    h = await expectHit(reviewBtn, "the card's Changes button (again)");
    await page.mouse.click(h.x, h.y);
    await page.waitForSelector(".dnr-panel", { visible: true, timeout: 10_000 });
    assert((await notesList()).length === 0, "notes were left after the lane took them");
    await page.keyboard.press("Escape");
    await until(async () => !(await shown(".dnr-panel")), "Esc did not close the dialog", 3000);
    assert(await page.$eval(reviewBtn, (b) => document.activeElement === b), "closing the dialog did not return focus to the Changes button");
    results.push({ sent: "one click, one user turn on the lane with both notes fenced; the list is empty after; Esc returns focus to Changes" });
  } finally {
    if (await shown(".dnr-panel").catch(() => false)) await page.keyboard.press("Escape").catch(() => {});
    for (const id of lanes) { await api("/api/fleet/stop", { laneId: id }).catch(() => {}); await api("/api/fleet/remove", { laneId: id }).catch(() => {}); }
    if (await shown("#fleetGrid").catch(() => false)) await page.$eval("#ctFleet", (b) => b.click()).catch(() => {});
    await page.evaluate((d, hk, s) => {
      if (s.dock === null) localStorage.removeItem(d); else localStorage.setItem(d, s.dock);
      if (s.home === null) localStorage.removeItem(hk); else localStorage.setItem(hk, s.home);
    }, DOCK_KEY, HOME_KEY, saved).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_diffnote_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyDiffNotes(page), null, 2));
    console.log("P-DIFFNOTE.1 passed: a lane's Review changes dialog lists its worktree diff as hunks; a gutter drag and a Shift-drag plus c each add a note (Enter saves, Shift+Enter adds a line, Esc cancels, Edit works); a drag never leaves its hunk; auditBoxes is clean wide and narrow; Send puts exactly one prompt with both notes on the lane and clears the notes only then.");
  } finally { await browser.disconnect(); }
}
