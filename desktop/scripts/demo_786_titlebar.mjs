// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_786_titlebar.mjs
//
// Issue #786: real-browser check of the title bar chips. For each theme (default, light, contrast) and window
// size (1440x900, 960x640, 940x600) it asserts what the user sees:
//   A1 the repo name (#tbRepo .rc-name) is never ellipsized while branch/hash or remote still take room;
//   A2 at 1440 wide the whole chip (name, branch, remote) shows untruncated;
//   A3 the model chip, the repo chip, Ask Lucid and every other visible .tb-chip share one height;
//   A4 the title bar does not overflow, elementFromPoint at the repo chip's center hits #tbRepo, and
//      auditBoxes (demo_p_spacing_1.mjs) finds no touching boxes in the title bar;
//   A5 a branch/hash or remote piece is either hidden whole or shows about 6 characters (never a 1-3 char
//      stub), and the arrow icon shows exactly when the remote slug shows. Run with the fixture's names, then
//      with long and short names written into the chip (the layout is what is under test, not the data).
// Needs an isolated engine whose workspace is a git repo (dev-from-source defaults to the checkout itself).
//
// Run: LUCID_DEMO_URL=http://127.0.0.1:<port>/ [LUCID_DEMO_SHOTS=/dir] [CHROME=/path/to/chromium] \
//      node desktop/scripts/demo_786_titlebar.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[1440, 900], [1200, 750], [1100, 700], [1000, 650], [960, 640], [940, 600]];
export const THEMES = { default: null, light: "lucid-light", contrast: "contrast" };

export const NAMES = {
  fixture: null,
  long: { ".rc-name": "lucid-agent-ide-enterprise-monorepo", ".rc-branch": "feature/786-very-long-branch-name-here", ".rc-slug": "TechLead187/lucidagentIDEaddon-enterprise" },
  short: { ".rc-name": "ab", ".rc-branch": "main", ".rc-slug": "a/b" },
};

export async function verifyTitlebar(page, { shots } = {}) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const problems = [];
  const rows = [];
  await page.waitForFunction(() => { const r = document.querySelector("#tbRepo"); return r && !r.hidden && r.querySelector(".rc-name"); }, { timeout: 30000 })
    .catch(() => { throw new Error("#tbRepo never showed a repo (is the workspace a git repo?)"); });
  // A fresh profile opens the role gate (then maybe What's new) over everything; close them the way a user would.
  const modalUp = () => page.evaluate(() => [...document.querySelectorAll(".modal-ov, .coach-catch")].some((o) => o.getBoundingClientRect().width > 0 && getComputedStyle(o).display !== "none"));
  await page.waitForFunction(() => [...document.querySelectorAll(".modal-ov")].some((o) => o.getBoundingClientRect().width > 0), { timeout: 8000 }).catch(() => {});
  for (let i = 0; i < 10 && await modalUp(); i++) {
    let skip = null;
    for (const b of await page.$$(".modal-ov button[id$='GateSkip'], .modal-ov button[data-gov='no'], .modal-ov button[data-prov='later'], [data-coach-skip]")) if (await b.boundingBox()) { skip = b; break; }
    if (skip) await skip.click(); else await page.keyboard.press("Escape");
    await pause(700);
  }
  if (await modalUp()) throw new Error(`a modal still covers the window: ${await page.evaluate(() => [...document.querySelectorAll(".modal-ov")].filter((o) => o.getBoundingClientRect().width > 0).map((o) => o.innerText.slice(0, 80)).join(" | "))}`);
  for (const [theme, attr] of Object.entries(THEMES)) {
    await page.evaluate((a) => { if (a) document.documentElement.dataset.theme = a; else delete document.documentElement.dataset.theme; }, attr);
    for (const [w, h] of SIZES) for (const [names, text] of Object.entries(NAMES)) {
      await page.setViewport({ width: w, height: h });
      await page.evaluate((t) => {
        const repo = document.querySelector("#tbRepo");
        repo.dataset.demoOrig ??= repo.innerHTML;
        repo.innerHTML = repo.dataset.demoOrig;
        if (t) for (const [sel, v] of Object.entries(t)) repo.querySelector(sel).textContent = v;
      }, text);
      await pause(600); // the title bar re-fits on resize
      const where = `${theme} ${w}x${h} ${names}`;
      const m = await page.evaluate(() => {
        const repoEl = document.querySelector("#tbRepo"), rs = getComputedStyle(repoEl), rb = repoEl.getBoundingClientRect();
        // the chip's content box: a piece wrapped below it is clipped away (overflow-clip-margin:content-box)
        const repoBox = { top: rb.top + parseFloat(rs.borderTopWidth) + parseFloat(rs.paddingTop), bottom: rb.bottom - parseFloat(rs.borderBottomWidth) - parseFloat(rs.paddingBottom) };
        // Shown means laid out AND inside the chip's one clipped line (a piece wrapped to the clipped 2nd line is hidden).
        const vis = (e) => { if (!e || e.hidden || getComputedStyle(e).display === "none") return false; const q = e.getBoundingClientRect(); return q.width > 0 && q.top < repoBox.bottom - 1 && q.bottom > repoBox.top + 1; };
        const ctx = document.createElement("canvas").getContext("2d");
        const sixCh = (e) => { ctx.font = getComputedStyle(e).font; return ctx.measureText("000000").width; };
        const inner = (e) => { const s = getComputedStyle(e); return e.getBoundingClientRect().width - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight) - parseFloat(s.borderLeftWidth) - parseFloat(s.borderRightWidth); };
        // scrollWidth rounds to whole pixels, so a 0.2px overflow ellipsizes the text yet reads as "fits": compare
        // the text's real width (a Range) to the element's content box instead.
        const cut = (e) => {
          if (!vis(e)) return false;
          const s = getComputedStyle(e), rg = document.createRange();
          rg.selectNodeContents(e);
          return rg.getBoundingClientRect().width > e.getBoundingClientRect().width - parseFloat(s.paddingLeft) - parseFloat(s.paddingRight) - parseFloat(s.borderLeftWidth) - parseFloat(s.borderRightWidth) + 0.01;
        };
        const repo = document.querySelector("#tbRepo");
        const part = (s) => { const e = repo?.querySelector(s); return { shown: vis(e), cut: cut(e), w: e ? Math.round(e.getBoundingClientRect().width) : 0, text: e?.textContent ?? "", stub: !!e && vis(e) && cut(e) && inner(e) < sixCh(e) - 0.5 }; };
        const bar = document.querySelector(".titlebar");
        const chips = [...new Set([document.querySelector("#modelBadge"), repo, ...document.querySelectorAll(".titlebar .tb-chip")])]
          .filter(vis).map((e) => ({ id: e.id || e.className, h: Math.round(e.getBoundingClientRect().height * 100) / 100 }));
        const r = repo.getBoundingClientRect();
        const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
        const offscreen = [...bar.querySelectorAll("button")].filter(vis).filter((b) => { const q = b.getBoundingClientRect(); return q.right > innerWidth + 0.5 || q.left < -0.5; }).map((b) => b.id || b.className);
        return {
          repoShown: vis(repo), name: part(".rc-name"), branch: part(".rc-branch"), slug: part(".rc-slug"), arrow: vis(repo.querySelector(".rc-push>.ic, .rc-slug ~ .ic, .ic:nth-of-type(2)")), chips,
          tail: (() => { // blank pill tail: right gap after the last shown piece vs the left gap before the first
            const kids = [...repo.children].filter(vis).map((k) => k.getBoundingClientRect());
            return kids.length ? { left: Math.min(...kids.map((k) => k.left)) - r.left, right: r.right - Math.max(...kids.map((k) => k.right)) } : null;
          })(),
          hitRepo: !!hit && repo.contains(hit), hitWhat: hit ? `${hit.tagName}.${hit.className}` : "nothing",
          barOverflow: bar.scrollWidth > bar.clientWidth + 0.5, offscreen,
          clip: { x: 0, y: bar.getBoundingClientRect().top, width: innerWidth, height: bar.getBoundingClientRect().height },
        };
      });
      const bad = (cond, msg) => { if (cond) problems.push(`${where}: ${msg}`); };
      if (m.repoShown) {
        bad(m.name.cut && (m.branch.shown || m.slug.shown), `A1 repo name "${m.name.text}" ellipsized (${m.name.w}px) while branch ${m.branch.shown ? `${m.branch.w}px` : "hidden"} / remote ${m.slug.shown ? `${m.slug.w}px` : "hidden"} still show`);
        // A2: wide window keeps the whole chip readable: name whole, branch and remote still shown with real room
        // (base a602f06a showed 115px / 117px for the fixture; a long fixture may ellipsize them inside the chip cap).
        if (w >= 1440) bad(m.name.cut || !m.branch.shown || !m.slug.shown || (names === "fixture" && (m.branch.w < 60 || m.slug.w < 60)) || (names === "short" && (m.branch.cut || m.slug.cut)), `A2 wide layout lost chip content (name cut ${m.name.cut}, branch ${m.branch.shown ? `${m.branch.w}px` : "hidden"}, remote ${m.slug.shown ? `${m.slug.w}px` : "hidden"})`);
        bad(m.branch.stub, `A5 branch is a stub: "${m.branch.text}" in ${m.branch.w}px`);
        bad(m.slug.stub, `A5 remote is a stub: "${m.slug.text}" in ${m.slug.w}px`);
        bad(m.tail && m.tail.right > m.tail.left + 2, `A7 blank chip tail: right gap ${m.tail?.right.toFixed(1)}px vs left ${m.tail?.left.toFixed(1)}px`);
        bad(m.arrow !== m.slug.shown, `A5 arrow ${m.arrow ? "shown" : "hidden"} but remote ${m.slug.shown ? "shown" : "hidden"}`);
        bad(!m.hitRepo, `A4 elementFromPoint at #tbRepo center hits ${m.hitWhat}`);
      } else bad(true, "A1 repo chip hidden");
      const hs = [...new Set(m.chips.map((c) => c.h))];
      bad(hs.length > 1, `A3 chip heights differ: ${m.chips.map((c) => `${c.id}=${c.h}`).join(", ")}`);
      bad(m.barOverflow, "A4 title bar overflows");
      bad(m.offscreen.length > 0, `A4 off screen: ${m.offscreen.join(", ")}`);
      for (const f of await page.evaluate(auditBoxes, ".titlebar", MIN_GAP)) problems.push(`${where}: A4 auditBoxes ${f}`);
      if (shots) await page.screenshot({ path: `${shots}/titlebar-${theme}-${w}x${h}-${names}.png`, clip: m.clip });
      rows.push({ where, name: `${m.name.text}${m.name.cut ? " (cut)" : ""}`, branch: m.branch.shown ? `${m.branch.w}px${m.branch.cut ? " cut" : ""}` : "hidden", remote: m.slug.shown ? `${m.slug.w}px${m.slug.cut ? " cut" : ""}` : "hidden", heights: hs.join("/") });
    }
  }
  return { rows, problems };
}

if (process.argv[1]?.endsWith("demo_786_titlebar.mjs")) {
  const url = process.env.LUCID_DEMO_URL;
  if (!url) throw new Error("Set LUCID_DEMO_URL to an isolated QA engine (HOME=$(mktemp -d) PORT=<port> bun run desktop/dev.ts).");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath: process.env.CHROME ?? "/Applications/Chromium.app/Contents/MacOS/Chromium", headless: true, args: ["--no-first-run"] });
  try {
    const page = await browser.newPage();
    await page.setViewport({ width: 1440, height: 900 });
    await page.goto(url, { waitUntil: "domcontentloaded" });
    const r = await verifyTitlebar(page, { shots: process.env.LUCID_DEMO_SHOTS });
    console.table(r.rows);
    for (const p of r.problems) console.log(`  x ${p}`);
    if (r.problems.length) { console.error(`#786 FAILED: ${r.problems.length} title bar problems.`); process.exitCode = 1; }
    else console.log("#786 passed: repo name never cut while branch/remote show, one chip height, title bar fits, repo chip on top, no touching boxes.");
  } finally { await browser.close(); }
}
