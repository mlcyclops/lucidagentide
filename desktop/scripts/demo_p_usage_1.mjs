// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_usage_1.mjs
//
// P-USAGE.1 (ADR-0790): real-UI proof of the status-bar usage meter. Recorded provider response headers
// (desktop/scripts/fixtures/usage_headers.json) go through the REAL capture seam: a bun child loads
// harness/omp/usage_capture_extension.ts with an omp-shaped hook API, fires its after_provider_response handler
// once per recorded response (reset times shifted to now), and the extension POSTs to the QA engine exactly as it
// does from inside omp. Then, wide (1600x1000) and narrow (1100x800):
//   1. the engine view names Claude (82%, subscription) and Codex (40%) and nothing for the response that carried
//      no rate-limit header;
//   2. the status bar reads "Claude 82% · Codex 40%" in the warning state (data-level="warn", amber), and
//      document.elementFromPoint at the segment's center hits it;
//   3. a real click opens the popover in front of everything: the 5-hour window at "82% used" with its reset time,
//      "Near limit", "Subscription", the account "not reported by the headers"; every provider card is topmost;
//   4. auditBoxes is clean on the popover and on the status bar; Escape closes the popover.
// On a fresh engine it first proves the meter is absent before any provider reported. Against the build before
// P-USAGE.1 step 1 fails (no /api/usage/limits route) and step 2 finds no #usageSeg.
// Stills: out/demo-p-usage-1/<size>-*.png.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7840, a disposable Chrome/Edge
// with --remote-debugging-port=9350 --user-data-dir=<fresh temp dir>, the QA page open. `bun` must be on PATH (or
// set BUN to its path) for the capture child.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9350 LUCID_DEMO_URL=http://127.0.0.1:7840/ node desktop/scripts/demo_p_usage_1.mjs

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const HERE = dirname(fileURLToPath(import.meta.url));
const EXT = join(HERE, "..", "..", "harness", "omp", "usage_capture_extension.ts");
const FIXTURES = JSON.parse(readFileSync(join(HERE, "fixtures", "usage_headers.json"), "utf8"));
const FEED = ["codex_subscription", "anthropic_subscription_warn", "no_rate_limit_headers"];
const EXPECT_TEXT = "Claude 82% \u00b7 Codex 40%";
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const OUT = "out/demo-p-usage-1";
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], .toast .h button[aria-label^=dismiss i]";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

/** Recorded absolute reset values moved forward by `deltaMs` (epoch seconds and RFC 3339); durations stay. */
export function shiftHeaders(headers, deltaMs) {
  const out = {};
  for (const [k, v] of Object.entries(headers)) {
    if (/-reset(-at)?$/.test(k) && /^\d{9,11}$/.test(v)) out[k] = String(Number(v) + Math.round(deltaMs / 1000));
    else if (/-reset$/.test(k) && /^\d{4}-\d\d-\d\dT/.test(v)) out[k] = new Date(Date.parse(v) + deltaMs).toISOString();
    else out[k] = v;
  }
  return out;
}

/** Fire the recorded responses through the real usage_capture_extension in a bun child, as omp would. */
export function feedThroughCapture(base, token, names = FEED) {
  const delta = Date.now() - FIXTURES.recordedAt;
  const feeds = names.map((n) => { const r = FIXTURES.responses[n]; return { ...r, headers: shiftHeaders(r.headers, delta) }; });
  const dir = mkdtempSync(join(tmpdir(), "lucid-usage-feed-"));
  try {
    const data = join(dir, "feeds.json");
    const script = join(dir, "feed.ts");
    writeFileSync(data, JSON.stringify(feeds));
    writeFileSync(script, `import ext from ${JSON.stringify(pathToFileURL(EXT).href)};
const feeds = JSON.parse(await Bun.file(process.argv[2]!).text());
const hook: { on?: (e: unknown, c: unknown) => void } = {};
ext({ on: (e: string, h: (e: unknown, c: unknown) => void) => { if (e === "after_provider_response") hook.on = h; } });
if (!hook.on) { console.error("usage_capture_extension did not register after_provider_response"); process.exit(1); }
for (const f of feeds) hook.on({ type: "after_provider_response", status: f.status, headers: f.headers, requestId: null }, { model: { provider: f.provider, id: f.model } });
`);
    const env = { ...process.env, LUCID_USAGE_REPORT_URL: `${base}api/usage/limits/report?t=${token}` };
    delete env.LUCID_LANE_CHANNEL;
    const r = spawnSync(process.env.BUN || "bun", [script, data], { env, encoding: "utf8", timeout: 60_000 });
    assert(r.status === 0, `the capture child failed (${r.status}): ${r.error ?? ""}${r.stderr ?? ""}`);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

export async function verifyUsageMeter(page, base) {
  mkdirSync(OUT, { recursive: true });
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())?.[1];
  assert(token, `${base} served no lucid-token`);
  const engineView = async () => {
    const res = await fetch(`${base}api/usage/limits`, { headers: { "x-lucid-token": token } });
    const body = await res.json().catch(() => null);
    assert(res.ok && body?.ok, `GET /api/usage/limits failed (${res.status}): the engine has no usage meter route`);
    return body.data;
  };
  const until = async (read, what, ms = 20_000) => {
    for (const end = Date.now() + ms; ; await pause(200)) {
      const v = await read();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const clearGates = async () => {
    for (let n = 0, idle = 0; n < 50 && idle < 6; n++) {
      const t = await page.evaluate((s) => {
        for (const g of document.querySelectorAll(s)) { const r = g.getBoundingClientRect(); if (!r.width || !r.height || g.disabled) continue; const x = r.left + r.width / 2, y = r.top + r.height / 2; if (g.contains(document.elementFromPoint(x, y))) return { x, y }; }
        return null;
      }, GATES);
      if (!t) { idle++; await pause(250); continue; }
      idle = 0; await page.mouse.click(t.x, t.y); await pause(350);
    }
  };
  const reload = async () => {
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#statusbar", { timeout: 60_000 });
    await clearGates();
  };
  const seg = () => page.evaluate(() => {
    const n = document.getElementById("usageSeg");
    if (!n || !n.isConnected) return null;
    const r = n.getBoundingClientRect();
    if (!r.width) return null;
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const at = document.elementFromPoint(x, y);
    const txt = n.querySelector(".usage-txt");
    const probe = document.createElement("span");
    probe.style.color = "var(--amber-txt)";
    document.body.append(probe);
    const amber = getComputedStyle(probe).color;
    probe.remove();
    return { x, y, hit: !!at && n.contains(at), atCenter: at ? `${at.tagName}.${at.className}` : "none", text: txt?.textContent ?? "", level: n.dataset.level, color: txt ? getComputedStyle(txt).color : "", amber, inBar: !!n.closest("#statusbar") };
  });

  const results = [];
  const cdp = await page.target().createCDPSession();
  try {
    // 0. a fresh engine has nothing to show, so the meter is absent (not a guessed 0%)
    const before = await engineView();
    if (!before.providers.length) {
      await reload();
      await pause(1500);
      assert(!(await seg()), "the usage meter shows before any provider reported");
    }
    // 1. the recorded responses go through the real capture extension into the engine
    feedThroughCapture(base, token);
    const view = await until(async () => { const v = await engineView(); return v.providers.length >= 2 ? v : null; }, "the engine never recorded the captured headers", 10_000);
    const keys = view.providers.map((p) => `${p.key}:${p.peak?.percent ?? "none"}`);
    assert(keys.includes("anthropic|subscription:82") && keys.includes("openai-codex|subscription:40"), `engine view is ${keys.join(", ")}`);
    assert(!view.providers.some((p) => p.provider === "google"), "a response without rate-limit headers was recorded");
    assert(view.level === "warn", `engine level is ${view.level}, not warn`);
    await reload();
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await clearGates();
      // 2. the status bar text and the 80% warning state
      const s = await until(seg, `${label}: no usage meter in the status bar`);
      assert(s.inBar, `${label}: the meter is not in the status bar`);
      assert(s.text === EXPECT_TEXT, `${label}: status bar reads "${s.text}", not "${EXPECT_TEXT}"`);
      assert(s.level === "warn", `${label}: the meter is not in the warning state (data-level=${s.level})`);
      assert(s.color === s.amber, `${label}: the warning text is ${s.color}, not amber ${s.amber}`);
      assert(s.hit, `${label}: elementFromPoint at the meter's center hits ${s.atCenter}`);
      const bar = await page.evaluate(auditBoxes, "#statusbar", MIN_GAP);
      assert(bar.length === 0, `${label}: auditBoxes on the status bar:\n${bar.join("\n")}`);
      await page.screenshot({ path: `${OUT}/${label}-1-bar.png` });
      // 3. a real click opens the detail popover, in front of everything
      await page.mouse.click(s.x, s.y);
      await page.mouse.move(s.x, s.y - 300); // off the meter, so its hover tooltip cannot stand in for a covering panel
      const pop = await until(() => page.evaluate(() => {
        const box = document.querySelector(".popover.show .usage-pop");
        if (!box) return null;
        const cards = [...box.querySelectorAll(".usage-prov")].map((c) => {
          const r = c.getBoundingClientRect();
          const at = document.elementFromPoint(r.left + r.width / 2, r.top + Math.min(12, r.height / 2));
          return { key: c.getAttribute("data-provider"), level: c.getAttribute("data-level"), top: !!at && c.contains(at), text: c.textContent.replace(/\s+/g, " ") };
        });
        const r = box.getBoundingClientRect();
        return { cards, inView: r.top >= 0 && r.bottom <= innerHeight && r.left >= 0 && r.right <= innerWidth, head: box.querySelector(".usage-head")?.textContent ?? "" };
      }), `${label}: clicking the meter opened no usage popover`, 5000);
      await pause(300);
      assert(pop.inView, `${label}: the popover is not inside the window`);
      const claude = pop.cards.find((c) => c.key === "anthropic|subscription");
      assert(claude, `${label}: no Claude card in the popover`);
      assert(pop.cards.every((c) => c.top), `${label}: a provider card is covered: ${JSON.stringify(pop.cards.map((c) => [c.key, c.top]))}`);
      assert(claude.level === "warn", `${label}: Claude's card is ${claude.level}, not warn`);
      for (const want of ["Subscription", "Near limit", "5-hour", "82% used", "7-day", "41% used", "Account", "not reported by the headers", "claude-sonnet-4-5"]) {
        assert(claude.text.includes(want), `${label}: Claude's card lacks "${want}": ${claude.text}`);
      }
      assert(/Resets in 2h \d+m/.test(claude.text), `${label}: Claude's 5-hour reset time is missing: ${claude.text}`);
      assert(/near its limit/.test(pop.head), `${label}: popover headline is "${pop.head}"`);
      const boxes = await page.evaluate(auditBoxes, ".popover.show .usage-pop", MIN_GAP);
      assert(boxes.length === 0, `${label}: auditBoxes on the popover:\n${boxes.join("\n")}`);
      await page.screenshot({ path: `${OUT}/${label}-2-popover.png` });
      // 4. Escape closes it
      await page.keyboard.press("Escape");
      await until(async () => !(await page.$(".popover.show .usage-pop")), `${label}: Escape did not close the popover`, 3000);
      results.push({ size: label, bar: s.text, level: s.level, popover: pop.cards.map((c) => `${c.key}:${c.level}`).join(", ") });
    }
    assert(errors.length === 0, `page errors:\n${errors.join("\n")}`);
  } finally {
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_usage_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const base = url.endsWith("/") ? url : `${url}/`;
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120_000 });
  try {
    let page = (await browser.pages()).find((p) => p.url().startsWith(base));
    if (!page) {
      page = await browser.newPage();
      await page.goto(base, { waitUntil: "domcontentloaded" });
    }
    console.log(JSON.stringify(await verifyUsageMeter(page, base), null, 2));
    console.log("P-USAGE.1 passed: recorded rate-limit headers fed through the capture extension show as \"Claude 82% \u00b7 Codex 40%\" in the status bar in the 80% warning state; the popover gives each window's percent, reset time and auth kind, the account as not reported; hit tests and spacing clean, wide and narrow.");
  } finally { await browser.disconnect(); }
}
