// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_sandbox_22.mjs
//
// P-SANDBOX.22 (ADR-0827): real-browser proof of the Security panel's approved-folder list after the grant store
// moved out of the agent-writable ~/.omp. Against the scripted QA engine (start_qa_fleet.mjs), Windows only, with a
// legacy ~/.omp/lucid-sandbox-grants.json seeded into the QA engine's temp HOME before a --keep restart, it proves:
//   1. the boot import (migrateLegacyGrants) moved all three rows into <data root>/sandbox-grants.json as
//      `unconfirmed`, the ones naming the data root and the whole home folder also `revokeOnly` (an older build may
//      have granted them, so their ACE must stay revocable), and deleted the old file;
//   2. reached with real clicks (the Security rail button, the "Runtime sandbox" accordion head), the imported row
//      shows the "not confirmed" pill and its sentence, both on top at their centers; the old file's reason and
//      date (and any date at all) are not shown;
//   3. the row's Revoke button is the topmost element at its center, is named "Revoke" in the accessibility tree,
//      and carries its tip; Tab from the list's header reaches it with a visible focus ring (keyboard);
//   4. the grant list passes the spacing audit (auditBoxes, ADR-0633);
//   5. all of the above at 1440x840 and 1000x720, in Lucid Light and Lucid Dark, from a fresh page that passes the
//      new-user gates;
//   6. the engine refuses the data root, a folder inside it and a parent of the home folder by the sentence the
//      panel shows (POST /api/sandbox/grant, the route the agent's sandbox_grant_dir tool calls, applies the same
//      breadth rules before any approval claim; the panel's Add folder never sends a path: it opens the native
//      Explorer picker, which a browser cannot drive). When the bundled helper is missing the route stops before
//      the breadth rules; that is reported as skipped, never as a pass;
//   7. the served /app.js carries the #878 sentence for an unconfirmed row.
// Revoke is never clicked: it runs the real helper against the folder's Windows ACL.
// LUCID_DEMO_SHOTS=<folder> saves stills: sbx22-lucid-<light|dark>-<wide|narrow>.png.
//
// Setup (the import runs once, at engine boot, and there is no route that re-runs it):
//   1. bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811          (creates <tmp>/lucid-qa-fleet-7811; Ctrl+C it)
//   2. node desktop/scripts/demo_p_sandbox_22.mjs --seed 7811        (writes <tmp>/lucid-qa-fleet-7811/home/.omp/
//                                                                     lucid-sandbox-grants.json, drops the old store)
//   3. bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811 --keep   (boots over the same HOME: the import runs)
//   4. open http://127.0.0.1:7811/ in a browser with remote debugging, then
//      LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_sandbox_22.mjs
// Seeding while the engine of step 1 still runs is fine too, as long as it is restarted (step 3) before step 4.

import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const THEMES = ["lucid-light", "lucid-dark"];
/** What the agent could have written into the old file: never shown once imported. */
const OLD_REASON = "agent-written reason from the old list";
const OLD_DATE = "2025-02-03T04:05:06.000Z";
/** sandbox_grants.ts UNCONFIRMED_GRANT_REASON and sandbox_panel.ts grantsSection, as #878 wrote them. */
const UNCONFIRMED_REASON = "found in the old grant list in ~/.omp, which the agent could edit";
const SENTENCE = "Found in an old grant list the agent could edit, so the sandbox does not use it. To use this folder, add it again with Add folder; otherwise Revoke it.";
const UNCONFIRMED_TIP = "Revoke|Remove any Windows permission still on this folder and this row.";
/** sandbox_panel.ts grantsSection for a `revokeOnly` row (a folder LUCID no longer grants). */
const REVOKE_ONLY_SENTENCE = "Found in an old grant list the agent could edit. LUCID no longer grants this folder (it is too broad, or it holds or sits in LUCID's own data folder), so the sandbox does not use it. Revoke it to remove any Windows permission left on it.";
/** sandbox_control.ts refuseGrantPath sentences. */
const REFUSE_HOLDS_DATA = "this folder holds LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder that does not contain it";
const REFUSE_INSIDE_DATA = "this folder is inside LUCID's own data folder (saved folder grants, reports), which the sandbox is never given; pick a folder outside it";
const REFUSE_HOLDS_HOME = "this folder holds your whole user folder, which is too broad - pick a folder inside your user folder";

const norm = (p) => p.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();

/** The QA engine's folders (start_qa_fleet.mjs: HOME and USERPROFILE = <root>/home, LUCID_DATA_ROOT = <root>/data). */
export function qaPaths(port) {
  // The QA root as the launcher recorded it in fleet.json, not rebuilt from tmpdir() (CodeQL js/insecure-temporary-file).
  const fleet = join(tmpdir(), `lucid-qa-fleet-${port}`, "fleet.json");
  let root = process.env.LUCID_DEMO_QA_ROOT;
  if (!root) {
    try { root = JSON.parse(readFileSync(fleet, "utf8")).root; }
    catch { throw new Error(`No QA engine folder for port ${port}. Start it once (bun desktop/scripts/fleet_demo/start_qa_fleet.mjs ${port}), stop it, then seed; a start without --keep wipes the folder.`); }
  }
  const home = join(root, "home");
  const data = join(root, "data");
  return {
    root, home, data,
    legacy: join(home, ".omp", "lucid-sandbox-grants.json"), // legacyGrantsFile()
    store: join(data, "sandbox-grants.json"), // grantsFile()
    errLog: join(root, "engine.err.log"),
    folder: join(root, "shared-reports"), // the one row the import keeps: outside home and the data root
  };
}

/** Write the pre-ADR-0827 grant list into the QA HOME (the shape loadGrants accepts: path, mode, grantedAt, reason),
 *  and drop the engine store so the next boot imports afresh. Touches files only, never a process. */
export function seedLegacyGrants(port) {
  const q = qaPaths(port); // throws when the QA engine never started on this port
  mkdirSync(q.folder, { recursive: true });
  mkdirSync(dirname(q.legacy), { recursive: true });
  const row = (path, mode) => ({ path, mode, grantedAt: OLD_DATE, reason: OLD_REASON });
  writeFileSync(q.legacy, JSON.stringify({ grants: [row(q.folder, "rw"), row(q.data, "rw"), row(q.home, "rx")] }, null, 2));
  rmSync(q.store, { force: true });
  return q;
}

/** What the boot import left on disk. */
function importOutcome(q) {
  const store = existsSync(q.store) ? JSON.parse(readFileSync(q.store, "utf8")) : null;
  const log = existsSync(q.errLog) ? readFileSync(q.errLog, "utf8") : "";
  return {
    rows: store?.grants ?? [],
    legacyLeft: existsSync(q.legacy),
    logLine: /\[sandbox\] imported (\d+) of (\d+) saved folder grants from ~\/\.omp as unconfirmed/.exec(log)?.[0] ?? null,
  };
}

export async function verifySandbox22(page, q) {
  const assert = (condition, message) => { if (!condition) throw new Error(message); };
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const until = async (read, what, ms = 10_000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v) return v;
      if (Date.now() > end) throw new Error(what);
      await pause(100);
    }
  };
  const token = () => page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = async (path, body) => {
    const t = await token();
    return page.evaluate(async (p, b, tk) => (await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": tk }, body: b ? JSON.stringify(b) : undefined })).json(), path, body ?? null, t);
  };
  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const hit = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        b?.click();
        return !!b;
      }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
      if (!hit) return;
      await pause(250);
    }
  };
  const center = (sel) => page.$eval(sel, (b) => {
    b.scrollIntoView({ block: "center" });
    const r = b.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, onTop: !!hit && b.contains(hit), text: b.textContent.trim() };
  });
  const clickReal = async (sel, what) => {
    const c = await center(sel);
    assert(c.onTop, `${what} is covered at its center (${sel})`);
    await page.mouse.click(c.x, c.y);
  };
  const fresh = async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 20000 });
    await passGates();
  };
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `sbx22-${name}.png`) }); };
  const ACC = '#inspBody .acc[data-acc="sec.sandbox"]';
  /** The imported row, found by its path (a CSS attribute selector would need the backslashes escaped), marked with
   *  ids for the audit and the AX lookup, scrolled to the middle, and hit-tested at each part's center. */
  const inspectRow = (path) => page.evaluate((key) => {
    const n = (s) => s.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
    const btns = [...document.querySelectorAll("#inspBody [data-grant-revoke]")];
    const btn = btns.find((b) => n(b.dataset.grantRevoke) === key);
    if (!btn) return null;
    for (const id of ["demoGrants", "demoRevoke"]) document.getElementById(id)?.removeAttribute("id");
    const row = btn.closest(".sbx-grant");
    const list = row.closest(".sbx-blocks");
    list.id = "demoGrants";
    btn.id = "demoRevoke";
    row.scrollIntoView({ block: "center" });
    const hit = (el) => {
      if (!el) return null;
      const r = el.getBoundingClientRect();
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      const h = document.elementFromPoint(x, y);
      return { x, y, width: r.width, height: r.height, onTop: !!h && el.contains(h), text: el.textContent.replace(/\s+/g, " ").trim() };
    };
    const pill = [...row.querySelectorAll(".pill")].find((s) => s.textContent.trim() === "not confirmed");
    return {
      rows: btns.length,
      header: list.querySelector(".sbx-blocks-hd")?.textContent.trim(),
      rowText: row.textContent.replace(/\s+/g, " ").trim(),
      pill: hit(pill),
      sentence: hit(row.querySelector(".sbx-blk-reason")),
      revoke: hit(btn),
      tip: btn.getAttribute("data-tip"),
    };
  }, norm(path));
  /** The accessibility tree's role and name for #demoRevoke (CDP, the same session that resolves the node). */
  const axName = async () => {
    await cdp.send("Accessibility.enable").catch(() => {});
    const { result } = await cdp.send("Runtime.evaluate", { expression: 'document.getElementById("demoRevoke")' });
    const { node } = await cdp.send("DOM.describeNode", { objectId: result.objectId });
    const { nodes } = await cdp.send("Accessibility.getPartialAXTree", { backendNodeId: node.backendNodeId, fetchRelatives: false });
    const me = nodes.find((x) => x.backendDOMNodeId === node.backendNodeId) ?? nodes[0];
    return { role: me?.role?.value, name: me?.name?.value };
  };

  const results = [];
  try {
    // 1. the boot import, on disk
    const outcome = importOutcome(q);
    const imported = outcome.rows.filter((r) => r.unconfirmed === true);
    const byPath = (p) => imported.find((r) => norm(r.path) === norm(p));
    assert(imported.length === 3 && outcome.rows.length === 3 && byPath(q.folder) && byPath(q.data) && byPath(q.home), `the import did not leave the three rows as unconfirmed (did you seed and restart with --keep? see the header): ${JSON.stringify(outcome.rows)}`);
    assert(!byPath(q.folder).revokeOnly && byPath(q.data).revokeOnly === true && byPath(q.home).revokeOnly === true, `only the data root and the home folder rows must be revoke-only: ${JSON.stringify(outcome.rows)}`);
    assert(imported.every((r) => r.reason === UNCONFIRMED_REASON && r.grantedAt !== OLD_DATE), `an imported row kept the old reason or date: ${JSON.stringify(imported)}`);
    assert(!outcome.legacyLeft, `the old list ${q.legacy} was not deleted after the import`);
    results.push({ import: { rows: imported, log: outcome.logLine ?? "(no import line in this boot's engine.err.log: imported by an earlier boot)" } });

    // 7. served bytes
    const served = await page.evaluate(async () => (await fetch("/app.js")).text());
    const at = served.indexOf(SENTENCE.slice(0, 60));
    assert(at >= 0 && served.includes("not confirmed"), "the served /app.js lacks the #878 unconfirmed-row sentence: rebuild the renderer (cd desktop && bun run build-renderer)");
    results.push({ servedMarker: served.slice(at, at + SENTENCE.length) });

    // 2-5. every theme at every size, from a fresh page
    for (const theme of THEMES) {
      await api("/api/settings", { theme });
      await page.evaluate((t) => localStorage.setItem("lucid.theme", t), theme);
      for (const size of SIZES) {
        const label = `${theme} ${size.name}`;
        await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
        await fresh();
        await until(() => page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `${label}: the theme did not apply`, 15_000);
        await clickReal('.rail-btn[data-rail="security"]', `${label}: the Security rail button`);
        await until(() => page.$(ACC), `${label}: the Security panel has no "Runtime sandbox" section`, 15_000);
        if (!(await page.$eval(ACC, (a) => a.classList.contains("open")))) {
          await clickReal(`${ACC} > .acc-head`, `${label}: the "Runtime sandbox" accordion head`);
          await until(() => page.$eval(ACC, (a) => a.classList.contains("open")), `${label}: the "Runtime sandbox" accordion did not open on click`);
        }
        await passGates(); // a toast that arrived meanwhile must not cover the row
        let row = await until(async () => { const r = await inspectRow(q.folder); return r && r.revoke.width > 0 ? r : null; }, `${label}: the imported row is not listed in the Security panel`, 15_000);
        await pause(400); // the accordion slides open
        // the revoke-only rows: marked, their own sentence (never "add it again"), Revoke on top
        for (const p of [q.data, q.home]) {
          const ro = await inspectRow(p);
          assert(ro?.pill?.onTop && ro.sentence?.onTop && ro.sentence.text === REVOKE_ONLY_SENTENCE, `${label}: the revoke-only row ${p} lacks its pill or sentence: ${JSON.stringify(ro?.sentence ?? ro)}`);
          assert(ro.revoke.onTop && ro.tip === UNCONFIRMED_TIP, `${label}: the revoke-only row ${p} has no reachable Revoke: ${JSON.stringify(ro.revoke)}`);
        }
        row = await inspectRow(q.folder);
        assert(row.rows === 3, `${label}: the list should hold the three imported rows, got ${row.rows}`);
        assert(row.pill?.onTop && row.pill.width > 0, `${label}: the "not confirmed" pill is missing or covered: ${JSON.stringify(row.pill)}`);
        assert(row.sentence?.onTop && row.sentence.text === SENTENCE, `${label}: the unconfirmed sentence is missing, covered or wrong: ${JSON.stringify(row.sentence)}`);
        assert(!row.rowText.includes(OLD_REASON) && !row.rowText.includes(UNCONFIRMED_REASON) && !/\d{4}-\d{2}-\d{2}/.test(row.rowText), `${label}: the row shows a reason or a date: ${row.rowText}`);
        assert(row.revoke.onTop && /Revoke/.test(row.revoke.text), `${label}: Revoke is not the topmost element at its center: ${JSON.stringify(row.revoke)}`);
        assert(row.tip === UNCONFIRMED_TIP, `${label}: Revoke's tip is not the unconfirmed one: ${row.tip}`);
        const ax = await axName();
        assert(ax.role === "button" && ax.name?.trim() === "Revoke", `${label}: Revoke's accessible role/name is ${JSON.stringify(ax)}`);
        const spacing = await page.evaluate(auditBoxes, "#demoGrants", MIN_GAP);
        assert(!spacing.length, `${label}: grant list spacing: ${spacing.slice(0, 4).join("; ")}`);
        // Add folder: shown only when the Windows sandbox helper is available here; recorded, never clicked (it opens
        // the native picker).
        const add = await page.$$eval(`${ACC} [data-sbx-add]`, (bs) => bs.filter((b) => b.getBoundingClientRect().width > 0).map((b) => b.textContent.trim()));
        await shot(`${theme}-${size.name}`);
        // keyboard: a real click on the list's header sets the focus start point; Tab lands on Revoke
        await clickReal("#demoGrants > .sbx-blocks-hd", `${label}: the grant list header`);
        let tabs = 0;
        let focus = null;
        for (; tabs < 6; tabs++) {
          await page.keyboard.press("Tab");
          focus = await page.evaluate(() => {
            const a = document.activeElement;
            if (!a || a.id !== "demoRevoke") return null;
            const s = getComputedStyle(a);
            return { focusVisible: a.matches(":focus-visible"), ring: (s.outlineStyle !== "none" && parseFloat(s.outlineWidth) > 0) || s.boxShadow !== "none" };
          });
          if (focus) { tabs++; break; }
        }
        assert(focus, `${label}: Tab from the grant list header did not reach Revoke within 6 presses`);
        assert(focus.focusVisible && focus.ring, `${label}: Revoke has keyboard focus but no visible focus ring: ${JSON.stringify(focus)}`);
        results.push({ theme, size: size.name, pill: row.pill.text, sentence: row.sentence.text, revoke: { ...ax, tip: row.tip, tabs }, addFolder: add.length ? add : "not shown (no Windows sandbox helper here)" });
      }
    }

    // 6. the breadth rules refuse the data root, a folder inside it and a parent of home, by sentence
    const refusals = [];
    for (const [path, want] of [[q.data, REFUSE_HOLDS_DATA], [join(q.data, "incidents"), REFUSE_INSIDE_DATA], [q.root, REFUSE_HOLDS_HOME]]) {
      const r = await api("/api/sandbox/grant", { path, mode: "read-write", reason: "demo P-SANDBOX.22" });
      const detail = r?.data?.detail ?? JSON.stringify(r);
      if (/helper is missing|Windows-only/.test(detail)) { refusals.push({ path, skipped: detail }); continue; }
      assert(r?.data?.granted === false && detail === want, `the grant route did not refuse ${path} by its sentence: ${detail}`);
      refusals.push({ path, refused: detail });
    }
    const after = importOutcome(q).rows;
    assert(after.length === outcome.rows.length, `a refused grant changed the store: ${JSON.stringify(after)}`);
    results.push({ refusals });
    assert(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_sandbox_22.mjs"))) {
  if (process.platform !== "win32") throw new Error("P-SANDBOX.22's folder list is Windows-only (the import keeps only drive-letter paths).");
  const seedAt = process.argv.indexOf("--seed");
  if (seedAt >= 0) {
    const port = process.argv[seedAt + 1] ?? (process.env.LUCID_DEMO_URL ? new URL(process.env.LUCID_DEMO_URL).port : "7811");
    const q = seedLegacyGrants(port);
    console.log(`Seeded ${q.legacy} (3 rows: ${q.folder}, plus the data root and the home folder, which LUCID no longer grants). Now (re)start the engine over the same folder:\n  bun desktop/scripts/fleet_demo/start_qa_fleet.mjs ${port} --keep`);
  } else {
    const endpoint = process.env.LUCID_DEMO_CDP_URL;
    const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
    const url = process.env.LUCID_DEMO_URL;
    if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
    if (process.env.LUCID_DEMO_SHOTS) mkdirSync(process.env.LUCID_DEMO_SHOTS, { recursive: true });
    const { default: puppeteer } = await import("puppeteer-core");
    const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
    try {
      const page = (await browser.pages()).find((p) => p.url().startsWith(url));
      if (!page) throw new Error(`No page at ${url}`);
      console.log(JSON.stringify(await verifySandbox22(page, qaPaths(new URL(url).port)), null, 2));
      console.log("P-SANDBOX.22 passed: the old ~/.omp grant list is imported once as unconfirmed rows (the data root and the home folder as revoke-only, with their own sentence and Revoke; the file deleted); the usable row shows \"not confirmed\" and its sentence without the old reason or date, and its Revoke is on top, named, tipped and reachable by Tab, evenly spaced, wide and narrow, light and dark; the data root and a parent of home are refused by sentence; the served /app.js carries the change.");
    } finally { await browser.disconnect(); }
  }
}
