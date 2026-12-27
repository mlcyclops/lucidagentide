// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_policy_5.mjs
//
// P-POLICY.5 (ADR-0844): real-browser proof that the window opens and says so when the company policy cannot be read,
// or when the LUCID_MANAGED_CONFIG file is not used because the computer has an administrator's policy. With real mouse
// input, at a wide and a narrow window, in Lucid Dark and Lucid Light, it proves:
//   1. a notice with the path is on screen after the start, no first-run question holds the window, and "Open Settings"
//      in it opens Settings on the Profile card, which shows the same note;
//   2. in both Settings layouts the Overview and the Profile card show the note, with the path, inside its box;
//   3. the changed surface passes the spacing audit (auditBoxes, ADR-0633).
// LUCID_DEMO_SHOTS=<folder> saves stills: policy5-<state>-<size>-<theme>-<view>.png.
//
// Run, state "damaged" (the variable names a file that is not JSON):
//   QA_POLICY_FILE=/tmp/policy.json bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811
// State "ignored" needs a machine file as well. On Linux, without touching the real /etc, run the same command inside
//   unshare -rm sh -c 'mount -t overlay overlay -o lowerdir=/etc,upperdir=$UP,workdir=$WORK /etc && exec <command>'
// with $UP/lucidagentide/managed-config.json in place. Then open the URL in a browser with remote debugging and run
//   LUCID_DEMO_POLICY=damaged|ignored LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ \
//     node desktop/scripts/demo_p_policy_5.mjs

import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1440, height: 840 }, { name: "narrow", width: 1000, height: 720 }];
const THEMES = ["lucid-dark", "lucid-light"];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .dod [data-ok]";
const TITLE = { damaged: "The company policy cannot be read", ignored: "A policy file is not used" };

export async function verifyPolicy5(page, state) {
  const pause = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const failures = [];
  const check = (ok, message) => { if (!ok) failures.push(message); return !!ok; };
  const errors = [];
  const onError = (e) => errors.push(String(e?.message ?? e));
  page.on("pageerror", onError);
  const cdp = await page.createCDPSession();
  const until = async (read, ms = 15_000) => {
    const end = Date.now() + ms;
    for (;;) {
      const v = await read();
      if (v || Date.now() > end) return v;
      await pause(100);
    }
  };
  /** Click what `find` returns in the page, after proving that a click at its center lands on it. */
  const clickFound = async (find, arg, what) => {
    const c = await page.evaluate((src, a) => {
      const b = new Function("a", `return (${src})(a)`)(a);
      if (!b) return null;
      b.scrollIntoView({ block: "center" });
      const r = b.getBoundingClientRect();
      const x = r.left + r.width / 2, y = r.top + r.height / 2;
      const hit = document.elementFromPoint(x, y);
      return { x, y, onTop: !!hit && b.contains(hit) };
    }, find.toString(), arg);
    if (!check(c, `${what}: not found`)) return;
    check(c.onTop, `${what}: the control is covered at its center`);
    await page.mouse.click(c.x, c.y);
    await pause(450);
  };
  const click = (sel, what) => clickFound((s) => document.querySelector(s), sel, what);
  const passGates = async () => {
    for (let i = 0; i < 8; i++) {
      const box = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        if (!b) return null;
        const r = b.getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      }, GATES);
      if (!box) return;
      await page.mouse.click(box.x, box.y);
      await pause(300);
    }
  };
  const notice = () => page.evaluate((title) => {
    const t = [...document.querySelectorAll("#toasts .toast")].find((x) => x.textContent.includes(title));
    if (!t) return null;
    const r = t.getBoundingClientRect();
    const d = t.querySelector(".d");
    const over = d.scrollWidth > d.clientWidth + 1;
    return { text: t.textContent.replace(/\s+/g, " ").trim(), inside: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= 0 && r.bottom <= innerHeight + 1, over };
  }, TITLE[state]);
  const note = (sec) => page.evaluate((s, st) => {
    const n = document.querySelector(`#settings [data-sec="${s}"] [data-policy-note="${st}"]`);
    if (!n || !n.getClientRects().length) return null;
    n.scrollIntoView({ block: "center" });
    const r = n.getBoundingClientRect();
    const hit = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { text: n.textContent.replace(/\s+/g, " ").trim(), path: n.querySelector("code")?.textContent ?? "", over: n.scrollWidth > n.clientWidth + 1, onTop: !!hit && n.contains(hit) };
  }, sec, state);
  /** Close every notice, as a user does before working in Settings: a later one can lie over its controls. */
  const closeNotices = async () => {
    for (let i = 0; i < 8 && await page.$("#toasts .toast:not(.closing)"); i++) {
      // The stack's front notice; a sleeping one below it moves up when it closes.
      const box = await page.evaluate(() => {
        const b = [...document.querySelectorAll("#toasts .toast:not(.closing) .h button")].find((x) => { const r = x.getBoundingClientRect(); return x.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); });
        const r = b?.getBoundingClientRect();
        return r ? { x: r.left + r.width / 2, y: r.top + r.height / 2 } : null;
      });
      if (box) await page.mouse.click(box.x, box.y);
      await pause(400);
    }
    await page.mouse.move(5, 5);
  };
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: `${process.env.LUCID_DEMO_SHOTS}/policy5-${state}-${name}.png` }); };
  const cat = async (c) => click(`#settings .set-nav-it[data-set-cat="${c}"]`, `Settings category ${c}`);
  const catOf = (sec) => page.evaluate((s) => document.querySelector(`#settings [data-sec="${s}"]`)?.closest("[data-cat]")?.dataset.cat ?? "", sec);
  const openCard = async (sec) => {
    await cat(await catOf(sec));
    if (!(await page.$eval(`#settings [data-sec="${sec}"]`, (c) => c.classList.contains("open")))) await click(`#settings [data-sec="${sec}"] .set-coll-h`, `${sec} card header`);
  };
  const results = [];
  try {
    for (const size of SIZES) for (const theme of THEMES) {
      const where = `${size.name} ${theme}`;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await page.reload({ waitUntil: "domcontentloaded" });
      await page.waitForSelector("#input", { visible: true, timeout: 20_000 });

      // 1. the notice at start
      const seen = await until(notice);
      if (!check(seen, `${where}: no "${TITLE[state]}" notice after the start`)) continue;
      check(/\//.test(seen.text) && /administrator/i.test(seen.text), `${where}: the notice does not name the path and the administrator: ${seen.text}`);
      if (state === "damaged") check(/it is not valid JSON/.test(seen.text), `${where}: the notice does not give the reason: ${seen.text}`);
      check(!seen.over, `${where}: text runs out of the notice`);
      await pause(900);
      check((await notice())?.inside, `${where}: the notice is not fully inside the window`);
      if (state === "damaged") check(!(await page.$("#emailGate")), `${where}: the work email question holds the window`);
      await shot(`${size.name}-${await page.evaluate(() => document.documentElement.dataset.theme)}-start`); // still the last run's theme
      await passGates();
      // A later notice lies on top of the stack: the user closes it, and this one is still there.
      const other = (title) => [...document.querySelectorAll("#toasts .toast:not(.closing)")].find((t) => !t.textContent.includes(title))?.querySelector(".h button");
      for (let i = 0; i < 4 && await page.evaluate((src, a) => !!new Function("a", `return (${src})(a)`)(a), other.toString(), TITLE[state]); i++) await clickFound(other, TITLE[state], `${where}: close another notice`);
      if (state === "damaged") check(await notice(), `${where}: the notice left by itself`);
      await clickFound((title) => [...[...document.querySelectorAll("#toasts .toast")].find((t) => t.textContent.includes(title))?.querySelectorAll("button") ?? []].find((b) => /Open Settings/.test(b.textContent)), TITLE[state], `${where}: Open Settings in the notice`);
      check(await until(() => note("profile"), 4000), `${where}: Open Settings did not land on the Profile card with the note`);
      await passGates();
      await closeNotices();

      // 2 and 3. both Settings layouts, painted in this theme
      await openCard("theme");
      await click(`[data-theme-pick="${theme}"]`, `${theme} tile`);
      check(await page.evaluate((t) => document.documentElement.dataset.theme === t, theme), `${where}: the theme did not paint`);
      for (const layout of ["window", "panel"]) {
        await closeNotices();
        if (await page.$eval("#settings", (s) => s.dataset.layout) !== layout) await click("#setLayoutBtn", "Settings layout button");
        if (!check(await page.$eval("#settings", (s) => s.dataset.layout) === layout, `${where}: the ${layout} layout did not open`)) continue;
        for (const sec of ["overview", "profile"]) {
          await closeNotices();
          if (sec === "overview") await cat("overview"); else await openCard("profile");
          const n = await note(sec);
          if (!check(n, `${where} ${layout}: no policy note on ${sec}`)) continue;
          check(n.onTop && !n.over && n.path.startsWith("/"), `${where} ${layout} ${sec}: the note is covered, overflows or has no path: ${JSON.stringify(n)}`);
          const spacing = await page.evaluate(auditBoxes, "#settings .set-body", MIN_GAP);
          check(!spacing.length, `${where} ${layout} ${sec}: spacing: ${spacing.slice(0, 4).join("; ")}`);
          await shot(`${size.name}-${theme}-${layout}-${sec}`);
          results.push({ size: size.name, theme, layout, sec, path: n.path });
        }
      }
      await closeNotices();
      if (await page.$eval("#settings", (s) => s.dataset.layout) !== "window") await click("#setLayoutBtn", "Settings layout button");
    }
    check(!errors.length, `page errors: ${errors.join(" | ")}`);
  } finally {
    page.off("pageerror", onError);
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return { results, failures };
}

if (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_policy_5.mjs")) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  const state = process.env.LUCID_DEMO_POLICY ?? "damaged";
  if ((!endpoint && !browserURL) || !url || !TITLE[state]) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL), LUCID_DEMO_URL and LUCID_DEMO_POLICY=damaged|ignored.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    const { results, failures } = await verifyPolicy5(page, state);
    console.log(JSON.stringify(results));
    if (failures.length) throw new Error(`P-POLICY.5 (${state}) failed:\n- ${failures.join("\n- ")}`);
    console.log(`P-POLICY.5 (${state}) passed: the notice at start and the note on the Overview and Profile cards name the file, in both layouts, sizes and themes.`);
  } finally { await browser.disconnect(); }
}
