// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_a11y_774.mjs
//
// Issue #774: inputs, selects and time inputs named only by their placeholder, or not at all. A screen reader
// reads no name, and a sighted user loses the field's meaning once they type. This opens every view the issue
// lists in a running LUCID engine and proves, in the page the user sees:
//   A1  every listed control has a name that does not come from its placeholder: a <label for>/wrapping label,
//       aria-label, or aria-labelledby that resolves to text;
//   A2  every other visible input, select and textarea in those views has one too;
//   A4  the Scheduled jobs "When" select and time input are tied to the "When" label;
//   hit document.elementFromPoint at each visible control's center hits that control (nothing sits on top);
//   A5  auditBoxes (demo_p_spacing_1.mjs) passes on every card of Settings Workspace, Knowledge and Security.
// The email gate is checked when the engine shows it (it appears only while work attribution is undecided).
//
// Run against an isolated QA engine, never a user's working session:
//   node desktop/scripts/demo_p_a11y_774.mjs http://127.0.0.1:<port>/            (launches headless Chromium)
//   LUCID_DEMO_CDP_URL=ws://... node desktop/scripts/demo_p_a11y_774.mjs <url>    (uses an open QA page at <url>)

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const url = process.argv[2] ?? process.env.LUCID_DEMO_URL;
if (!url) throw new Error("Pass the engine URL, e.g. node desktop/scripts/demo_p_a11y_774.mjs http://127.0.0.1:8002/");
const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const failures = [];
const check = (ok, what) => { console.log(`  ${ok ? "ok" : "x "} ${what}`); if (!ok) failures.push(what); };

/** Runs in the page: name and hit-test findings for controls under `rootSel`. `listed` are the issue's selectors. */
function sweep(rootSel, listed) {
  const root = document.querySelector(rootSel);
  if (!root) return { missing: [`no element matches ${rootSel}`], unnamed: [], covered: [], seen: 0, listedSeen: [] };
  const text = (e) => (e?.textContent ?? "").replace(/\s+/g, " ").trim();
  const nameOf = (e) => {
    const al = (e.getAttribute("aria-label") ?? "").trim();
    if (al) return al;
    const lb = (e.getAttribute("aria-labelledby") ?? "").trim();
    if (lb) { const t = lb.split(/\s+/).map((id) => text(document.getElementById(id))).join(" ").trim(); if (t) return t; }
    const l = [...(e.labels ?? [])].map((x) => text(x)).join(" ").trim();
    return l || "";
  };
  const shown = (e) => {
    if (e.type === "hidden") return false;
    const r = e.getBoundingClientRect();
    if (r.width < 4 || r.height < 4) return false;
    for (let a = e; a; a = a.parentElement) { const s = getComputedStyle(a); if (s.display === "none" || s.visibility === "hidden") return false; }
    if (e.closest("details:not([open])") && !e.closest("summary")) return false;
    return true;
  };
  const tag = (e) => `${e.tagName.toLowerCase()}${e.id ? `#${e.id}` : ""}${e.name ? `[name=${e.name}]` : ""}${e.className && typeof e.className === "string" ? `.${e.className.trim().split(/\s+/).slice(0, 2).join(".")}` : ""}${e.placeholder ? ` "${e.placeholder.slice(0, 32)}"` : ""}`;
  const all = [...root.querySelectorAll("input, select, textarea")].filter(shown);
  const unnamed = [], covered = [], listedSeen = [];
  for (const e of all) {
    // a checkbox or radio inside its own label is named by that label (spec A2 exclusion)
    if (!nameOf(e)) unnamed.push(tag(e));
    e.scrollIntoView({ block: "nearest", inline: "nearest" });
    const r = e.getBoundingClientRect();
    if (r.bottom > 0 && r.top < innerHeight && r.right > 0 && r.left < innerWidth) {
      const x = Math.min(Math.max(r.left + r.width / 2, 0), innerWidth - 1), y = Math.min(Math.max(r.top + r.height / 2, 0), innerHeight - 1);
      const hit = document.elementFromPoint(x, y);
      // a notification toast floats over everything for a few seconds: transient, not a layout overlap
      const ok = hit && (hit === e || e.contains(hit) || !!hit.closest("#toasts") || (hit.tagName === "LABEL" && hit.control === e) || [...(e.labels ?? [])].some((l) => l.contains(hit) && l.contains(e)));
      if (!ok) covered.push(`${tag(e)} under ${hit ? `${hit.tagName.toLowerCase()}${hit.id ? `#${hit.id}` : ""}.${String(hit.className).split(" ")[0]}` : "nothing"}`);
    }
  }
  for (const sel of listed) for (const e of root.querySelectorAll(sel)) if (shown(e)) listedSeen.push(`${sel} => "${nameOf(e)}"`);
  const missing = listed.filter((sel) => ![...root.querySelectorAll(sel)].some(shown));
  return { missing, unnamed, covered, seen: all.length, listedSeen };
}

async function audit(page, view, rootSel, listed, { requireListed = true } = {}) {
  if (view !== "Email gate") await clearGates(page);
  const r = await page.evaluate(sweep, rootSel, listed);
  console.log(`${view}: ${r.seen} visible controls`);
  for (const s of r.listedSeen) console.log(`    ${s}`);
  if (requireListed) check(r.missing.length === 0, `${view}: listed controls present (${r.missing.join(", ") || "all"})`);
  check(r.unnamed.length === 0, `${view}: every visible control has a non-placeholder name${r.unnamed.length ? `; unnamed: ${r.unnamed.join("; ")}` : ""}`);
  check(r.covered.length === 0, `${view}: elementFromPoint hits every visible control${r.covered.length ? `; covered: ${r.covered.join("; ")}` : ""}`);
  return r;
}

const closeAll = async (page) => { for (let i = 0; i < 3; i++) { await page.keyboard.press("Escape"); await pause(150); } };
let sawEmail = false;
/** Takes the default on any first-run gate or coach tour that appeared over the view (never the email gate's audit). */
async function clearGates(page) {
  const hit = await page.evaluate(() => {
    const on = (e) => !!e && e.getClientRects().length > 0;
    const b = [...document.querySelectorAll("[data-coach-skip], .modal-ov #emailGateSkip, .modal-ov [data-gov=\"no\"], .modal-ov [data-prov=\"later\"], .modal-ov [id$=\"Skip\"]")].find(on);
    b?.click();
    return !!b;
  });
  if (hit) await pause(600);
}
const isShown = (page, sel) => page.evaluate((s) => { const e = document.querySelector(s); return !!e && e.getClientRects().length > 0 && getComputedStyle(e).display !== "none"; }, sel);

const SETTINGS_LISTED = {
  workspace: ["#wsPath", "#wsCloneUrl", "#wsGitPat", "#setUsername", "#setEmail"],
  models: ["select.prov-key", "input[id^=acctKey-]"],
  connectors: ["#mcpName", "#agentPerm"],
  knowledge: ["#embBaseUrl", "#embModel", "#embKey", "#embAuth"],
  security: ["#wlKind", "#wlZone", "#wlScope", "#wlAuthKind"],
};
const SPACING_CATS = new Set(["workspace", "knowledge", "security"]);

async function settings(page) {
  if (!(await page.evaluate(() => document.body.classList.contains("set-open")))) await page.click('.rail-btn[data-rail="settings"]');
  await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 });
  const cats = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.map((b) => b.dataset.setCat));
  const spacing = [];
  for (const cat of cats) {
    await page.click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
    await pause(450);
    const keys = await page.$$eval("#settings .set-body .set-coll[data-sec]", (cs) => cs.filter((c) => c.getClientRects().length > 0).map((c) => c.dataset.sec));
    // open every card and every disclosure in it, so dynamically rendered rows exist for the sweep
    for (const key of keys) {
      await page.$eval(`#settings .set-body .set-coll[data-sec="${key}"] > .set-coll-h`, (h) => { h.scrollIntoView({ block: "start" }); if (!h.parentElement.classList.contains("open")) h.click(); });
      await pause(450);
      await page.$eval(`#settings .set-body .set-coll[data-sec="${key}"]`, (c) => c.querySelectorAll("details:not([open])").forEach((d) => { d.open = true; }));
      await pause(150);
      if (SPACING_CATS.has(cat)) {
        const steps = await page.$eval(`#settings .set-body .set-coll[data-sec="${key}"]`, (c) => Math.max(1, Math.ceil(c.getBoundingClientRect().height / (document.querySelector("#settings .set-body").clientHeight * 0.8))));
        for (let s = 0; s < steps; s++) {
          await page.$eval("#settings .set-body", (b, s, key) => {
            const c = b.querySelector(`.set-coll[data-sec="${key}"]`);
            if (c) b.scrollTop += c.getBoundingClientRect().top - b.getBoundingClientRect().top + s * b.clientHeight * 0.8 - 8;
          }, s, key);
          await pause(120);
          for (const f of await page.evaluate(auditBoxes, "#settings .set-body", MIN_GAP)) spacing.push(`${cat} / ${key}: ${f}`);
        }
      }
    }
    await audit(page, `Settings ${cat}`, `#settings .set-cat[data-cat="${cat}"]`, SETTINGS_LISTED[cat] ?? [], { requireListed: false });
    const missing = await page.evaluate((cat, sels) => sels.filter((s) => !document.querySelector(`#settings .set-cat[data-cat="${cat}"] ${s}`)), cat, SETTINGS_LISTED[cat] ?? []);
    if ((SETTINGS_LISTED[cat] ?? []).length) check(missing.length === 0, `Settings ${cat}: listed controls rendered (${missing.join(", ") || "all"})`);
    // collapse again so the next category starts clean
    await page.$$eval("#settings .set-body .set-coll.open > .set-coll-h", (hs) => hs.forEach((h) => h.click()));
    await pause(200);
  }
  const uniq = [...new Set(spacing)];
  for (const s of uniq) console.log(`    spacing: ${s}`);
  check(uniq.length === 0, `auditBoxes on Settings ${[...SPACING_CATS].join(", ")}: ${uniq.length} problems`);
  await closeAll(page);
}

const { default: puppeteer } = await import("puppeteer-core");
const endpoint = process.env.LUCID_DEMO_CDP_URL;
const browser = endpoint
  ? await puppeteer.connect({ browserWSEndpoint: endpoint, defaultViewport: null })
  : await puppeteer.launch({ executablePath: process.env.CHROME_PATH ?? "/Applications/Chromium.app/Contents/MacOS/Chromium", headless: true, defaultViewport: { width: 1440, height: 900 } });
try {
  let page = endpoint ? (await browser.pages()).find((p) => p.url().startsWith(url)) : null;
  if (!page) { page = await browser.newPage(); await page.goto(url, { waitUntil: "networkidle2" }); await pause(2500); }
  // first-run role gate: take the default
  await page.evaluate(() => [...document.querySelectorAll("#roleGate button")].find((b) => /^Skip/.test(b.textContent.trim()))?.click());
  await pause(800);

  // first-run gates and the coach tour in whatever order the engine shows them: audit the email gate on the way
  for (let i = 0; i < 8; i++) {
    await pause(700);
    if (!(await isShown(page, ".modal-ov")) && !(await isShown(page, ".coach-catch"))) { if (i >= 2) break; continue; }
    if (await isShown(page, "#emailGate")) { sawEmail = true; await audit(page, "Email gate", "#emailGate", ["#emailGateInput"]); }
    await clearGates(page);
  }
  if (!sawEmail) console.log("Email gate: not shown by this engine (attribution already decided), skipped");

  await audit(page, "Composer", "#app", ["textarea#input"], { requireListed: true }).then(() => {});

  await page.click("#modelBadge"); await page.waitForSelector("#cfgModelSearch", { visible: true, timeout: 5000 }); await pause(300);
  await audit(page, "Model picker", ".popover.show", ["#cfgModelSearch"]); await closeAll(page);

  await settings(page);

  await page.click("#railCmd"); await pause(300); await page.keyboard.type("Scheduled jobs"); await pause(300); await page.keyboard.press("Enter");
  await page.waitForSelector("#jobsModal .job-form", { visible: true, timeout: 5000 }); await pause(300);
  await audit(page, "Scheduled jobs", "#jobsModal", ['select[name="kind"]', 'input[name="hhmm"]']);
  const when = await page.evaluate(() => {
    const f = document.querySelector("#jobsModal [data-job-form]");
    const row = [...f.querySelectorAll(".job-f")].find((r) => r.querySelector(":scope > span, :scope > label")?.textContent.trim().startsWith("When"));
    const lbl = row?.querySelector(":scope > span, :scope > label");
    const tied = (e) => !!e && ((lbl?.id && (e.getAttribute("aria-labelledby") ?? "").split(/\s+/).includes(lbl.id)) || [...(e.labels ?? [])].some((l) => l.textContent.trim().startsWith("When")));
    return { select: tied(f.querySelector('select[name="kind"]')), time: tied(f.querySelector('input[name="hhmm"]')) };
  });
  check(when.select && when.time, `Scheduled jobs: "When" label tied to select (${when.select}) and time input (${when.time})`);
  await closeAll(page);

  for (const [view, rail, root, listed] of [["Knowledge graph", "knowledge", "#app", ["#kgSearch"]], ["Meetings", "meetings", "#app", ["#meetSearch"]], ["Preview", "preview", "#app", ["#prevPath"]]]) {
    await page.click(`.rail-btn[data-rail="${rail}"]`); await pause(900);
    await audit(page, view, root, listed);
  }
  await page.click('.rail-btn[data-rail="chat"]'); await pause(500);

  await page.click("#ctTimeline"); await page.waitForSelector("#timelineDock", { visible: true, timeout: 5000 }); await pause(500);
  await audit(page, "Timeline", "#timelineDock", ["#tlSearch"]);
  await page.click("#timelineDock [data-tl-close]");
} finally {
  if (endpoint) await browser.disconnect(); else await browser.close();
}
if (failures.length) { console.error(`#774 FAILED: ${failures.length} checks.`); process.exitCode = 1; }
else console.log("#774 passed: every listed control and every visible field in the listed views has a non-placeholder name, is hittable, and Settings spacing holds.");
