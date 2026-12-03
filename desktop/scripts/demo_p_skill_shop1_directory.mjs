// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Attach only to an isolated QA engine and disposable CDP browser profile.
// Engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7835
// Run: LUCID_DEMO_ISOLATED=1 LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9222
//      LUCID_DEMO_URL=http://127.0.0.1:7835/ node desktop/scripts/demo_p_skill_shop1_directory.mjs
// Optional: LUCID_DEMO_CDP_URL instead of BROWSER_URL; LUCID_DEMO_OUTPUT_DIR.
// No model turns, approval clicks, request interception, seeded storage or synthetic API mutations.
// Only real directory clicks POST skill overrides and inspect requests. Authenticated GETs confirm
// directory availability and idle chat state after each save. The backend is lazy; no session is required.
// POST /api/skills is the existing governance endpoint, not /enabled.

import { mkdir, writeFile } from "node:fs/promises";
import { resolve, join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SKILLS = {
  "comparison-report": {
    scripts: ["generate-report.mjs", "run-script.sh", "open-report.mjs", "check-links.mjs", "lint-report.mjs"],
    references: ["report-data.md", "example-data.json"],
    assets: ["report-template.html"],
  },
  "cross-retailer-compare": { references: ["retailers.md"] },
  "amazon-cart-recovery": { references: ["amazon.md"] },
  "price-watch-schedule": { references: ["scheduling.md"] },
};
const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
const TARGET = "comparison-report";
const KEY = `builtin:${TARGET}`;
const row = (name) => `#skillsBody .skdir-row[data-skill-key="builtin:${name}"]`;
const toggle = `${row(TARGET)} [data-skill-act="toggle"]`;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };
const normalizedResources = (resources) => JSON.stringify(Object.fromEntries(Object.entries(resources).sort(([a], [b]) => a.localeCompare(b)).map(([dir, files]) => [dir, [...files].sort()])));
const isLoopback = (url) => ["127.0.0.1", "localhost", "[::1]"].includes(new URL(url).hostname);

export async function verifySkillShopDirectory(page, base, outputDir) {
  assert(process.env.LUCID_DEMO_ISOLATED === "1" && isLoopback(base), "Use an isolated loopback QA engine and set LUCID_DEMO_ISOLATED=1.");
  await mkdir(outputDir, { recursive: true });
  const results = { viewports: [], toggles: [], readiness: [], pageErrors: [], forbiddenRequests: [] };
  let label = "startup", needsRestore = false, failure = null, originalTheme;
  const cdp = await page.target().createCDPSession();
  const onError = (error) => results.pageErrors.push(error.message);
  const onRequest = (request) => {
    if (request.method() !== "POST") return;
    const path = new URL(request.url()).pathname;
    if (["/api/chat", "/api/chat-bg", "/api/chat/permission", "/api/ask-lucid", "/api/agent/run", "/api/agent/run/approve", "/api/fleet/prompt", "/api/collab/guest-prompt", "/api/skill-studio/analyze", "/api/trivia/reseed", "/api/security/approve"].includes(path)) results.forbiddenRequests.push(path);
  };
  page.on("pageerror", onError);
  page.on("request", onRequest);
  const until = async (read, message, ms = 30000) => {
    for (const deadline = Date.now() + ms; ; await pause(150)) {
      if (await read()) return;
      assert(Date.now() < deadline, `${label}: ${message}`);
    }
  };
  const dismissGates = async () => {
    for (let idle = 0, deadline = Date.now() + 45000; idle < 6;) {
      assert(Date.now() < deadline, `${label}: visible first-run gate did not become clickable`);
      const state = await page.evaluate((selectors) => {
        let visible = false;
        for (const gate of document.querySelectorAll(selectors)) {
          const r = gate.getBoundingClientRect(), style = getComputedStyle(gate);
          if (!r.width || !r.height || style.visibility === "hidden" || style.display === "none" || gate.disabled) continue;
          visible = true;
          gate.scrollIntoView({ block: "center", inline: "nearest", behavior: "instant" });
          const box = gate.getBoundingClientRect(), x = box.left + box.width / 2, y = box.top + box.height / 2;
          if (gate.contains(document.elementFromPoint(x, y))) return { visible, target: { x, y } };
        }
        return { visible, target: null };
      }, GATES);
      if (state.target) {
        idle = 0;
        await page.mouse.click(state.target.x, state.target.y);
      } else if (state.visible) idle = 0;
      else idle++;
      await pause(350);
    }
  };
  const center = async (selector) => {
    for (let attempt = 0; attempt < 3; attempt++) {
      await page.waitForSelector(selector, { visible: true, timeout: 30000 });
      await page.$eval(selector, (el) => el.scrollIntoView({ block: "center", inline: "nearest" }));
      await pause(250);
      const hit = await page.$eval(selector, (el) => {
        const r = el.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
        const top = document.elementFromPoint(x, y);
        const toast = top?.closest("#toasts .toast");
        const dismiss = toast?.querySelector('.h button[aria-label^=dismiss i]');
        let notification = null;
        if (dismiss) {
          const box = dismiss.getBoundingClientRect(), dx = box.left + box.width / 2, dy = box.top + box.height / 2;
          notification = { x: dx, y: dy, ok: box.width > 0 && box.height > 0 && dismiss.contains(document.elementFromPoint(dx, dy)), title: toast.querySelector(".h")?.textContent.trim() };
        }
        return { x, y, ok: r.width > 0 && r.height > 0 && !!top && el.contains(top), gate: !!top?.closest("#roleGate, #emailGate, #govGate, #provChoice, .coach-card"), notification, top: top?.outerHTML.slice(0, 300) };
      });
      if (!hit.ok && hit.gate && attempt < 2) { await dismissGates(); continue; }
      if (!hit.ok && hit.notification && attempt < 2) {
        assert(hit.notification.ok, `${label}: blocking notification dismiss control is itself covered: ${hit.notification.title}`);
        await page.mouse.click(hit.notification.x, hit.notification.y);
        await pause(350); // Production toast dismiss removes the node after its 260ms exit transition.
        continue;
      }
      assert(hit.ok, `${label}: ${selector} center covered or clipped by ${hit.top}`);
      return hit;
    }
  };
  const click = async (selector) => { const hit = await center(selector); await page.mouse.click(hit.x, hit.y); };
  const audit = async (selector) => {
    const issues = await page.evaluate(auditBoxes, selector, MIN_GAP);
    assert(!issues.length, `${label}: auditBoxes(${selector}): ${issues.join(" | ")}`);
  };
  const shot = async (name) => page.screenshot({ path: join(outputDir, `${name}.png`) });
  // Reads only. Do not warm /api/config or /api/modes: a cold QA master may legitimately have
  // no session. Save completion, a freshly discovered directory and idle status are the lifecycle
  // evidence available without sending a model turn or forcing a new backend session.
  const get = async (path) => {
    const result = await page.evaluate(async (p) => {
      const token = document.querySelector('meta[name="lucid-token"]')?.content;
      if (!token) throw new Error("Missing actual engine lucid-token");
      const response = await fetch(p, { cache: "no-store", headers: { "x-lucid-token": token }, signal: AbortSignal.timeout(120000) });
      return { status: response.status, body: await response.json() };
    }, path);
    // /api/chat/status returns {data:null} before the first turn, without an ok field.
    assert(result.status === 200 && result.body?.ok !== false && Object.hasOwn(result.body ?? {}, "data"), `${label}: GET ${path}: ${JSON.stringify(result)}`);
    return result.body.data;
  };
  const ready = async (state) => {
    const start = Date.now();
    let chatStatus;
    await until(async () => {
      chatStatus = await get("/api/chat/status");
      return chatStatus === null || chatStatus?.running === false;
    }, "Backend did not become idle", 120000);
    const skills = await management();
    await until(async () => !await page.$("#skillsUpdating, #skillsBody .skdir-loading"), "Directory did not finish revalidating after save");
    results.readiness.push({ state, elapsedMs: Date.now() - start, chatStatus, skills: skills.map((s) => s.name), lifecycle: "authenticated directory response and idle backend; no session forced" });
    return skills;
  };
  const management = async () => {
    const skills = await get("/api/skills");
    assert(Array.isArray(skills), `${label}: management route did not return skills`);
    for (const name of Object.keys(SKILLS)) {
      const found = skills.filter((s) => s.name === name);
      assert(found.length === 1 && found[0].root === "builtin" && found[0].trust === "trusted" && found[0].removable === false && found[0].invocation === `/skill:${name}`, `${label}: actual management route lost immutable built-in ${name}: ${JSON.stringify(found)}`);
    }
    return skills.filter((s) => Object.hasOwn(SKILLS, s.name));
  };
  const checkEnabled = async (enabled) => {
    await until(() => page.$eval(toggle, (el, on) => el.classList.contains(on ? "on" : "off") && el.textContent.trim() === (on ? "On" : "Off") && el.closest(".skdir-row").classList.contains("disabled") === !on, enabled), `comparison-report UI did not become ${enabled ? "On" : "Off"}`);
  };
  const setEnabledByClick = async (enabled, restoring = false) => {
    await checkEnabled(!enabled);
    const responsePromise = page.waitForResponse((response) => {
      const request = response.request();
      if (new URL(response.url()).pathname !== "/api/skills" || request.method() !== "POST") return false;
      try { const body = JSON.parse(request.postData() || "{}"); return enabled ? !Object.hasOwn(body.overrides ?? {}, KEY) : body.overrides?.[KEY] === false; } catch { return false; }
    }, { timeout: 120000 });
    // Install the observer before the actual mouse click. Always consume its rejection if clicking fails.
    responsePromise.catch(() => {});
    await click(toggle);
    const response = await responsePromise;
    const request = response.request();
    const token = await page.$eval('meta[name="lucid-token"]', (el) => el.content);
    const authenticated = !!token && request.headers()["x-lucid-token"] === token;
    const body = await response.json();
    assert(authenticated && response.status() === 200 && !response.fromCache() && !response.fromServiceWorker() && body?.ok === true && body.data?.changed === true, `${label}: real authenticated override save failed: HTTP ${response.status()}, authenticated=${authenticated}, ${JSON.stringify(body)}`);
    results.toggles.push({ enabled, restoring, route: "/api/skills", method: "POST", authenticated, status: response.status(), request: JSON.parse(request.postData()), response: body });
    await checkEnabled(enabled);
    await ready(enabled ? "comparison-report re-enabled" : "comparison-report disabled");
    await center(toggle);
    await audit(row(TARGET));
  };
  const inspect = async (name, size) => {
    const selector = row(name);
    await center(`${selector} [data-skill-act="toggle"]`);
    await audit(selector);
    await shot(`${size}-${name}-directory`);
    const responsePromise = page.waitForResponse((response) => {
      const request = response.request();
      if (new URL(response.url()).pathname !== "/api/skills/inspect" || request.method() !== "POST") return false;
      try { return JSON.parse(request.postData() || "{}").name === name; } catch { return false; }
    }, { timeout: 30000 });
    responsePromise.catch(() => {});
    await click(`${selector} [data-skill-act="inspect"]`);
    const response = await responsePromise;
    const token = await page.$eval('meta[name="lucid-token"]', (el) => el.content);
    const envelope = await response.json();
    const view = envelope?.data;
    assert(response.status() === 200 && envelope?.ok === true && response.request().headers()["x-lucid-token"] === token && view?.ok === true && view.name === name && view.root === "builtin" && view.trust === "trusted" && view.body?.length > 100, `${label}: actual inspect route failed for ${name}: ${JSON.stringify(envelope)}`);
    const resources = Object.fromEntries((view.resources ?? []).map((r) => [r.dir, r.files]));
    assert(normalizedResources(resources) === normalizedResources(SKILLS[name]), `${label}: ${name} has wrong actual resource tree: ${JSON.stringify(resources)}`);
    await page.waitForSelector("#skInspectModal .skdir-body", { visible: true });
    const ui = await page.$eval("#skInspectModal", (modal) => ({
      name: modal.querySelector(".skdir-inspect-hd b")?.textContent.trim(),
      trust: modal.querySelector(".skdir-trust")?.textContent.trim(),
      root: modal.querySelector(".skdir-inspect-root")?.textContent.trim(),
      body: modal.querySelector(".skdir-body")?.textContent,
      banner: modal.querySelector(".skdir-databanner")?.textContent,
      editable: modal.querySelectorAll('textarea, input, [contenteditable]:not([contenteditable="false"]), [data-skill-act="remove"], [data-skill-act="save"]').length,
      resources: Object.fromEntries([...modal.querySelectorAll(".skdir-res")].map((el) => [el.querySelector("b").textContent.trim().replace(/\/$/, ""), [...el.querySelectorAll("code")].map((f) => f.textContent.trim())])),
    }));
    assert(ui.name === name && ui.trust === "trusted" && ui.root === "Built-in" && ui.body === view.body && ui.editable === 0 && /shown as data, never run as instructions/.test(ui.banner) && normalizedResources(ui.resources) === normalizedResources(resources), `${label}: inspect UI is not the readonly actual body/resources for ${name}: ${JSON.stringify({ ...ui, body: undefined })}`);
    await center("#skInspectModal .skdir-inspect-hd");
    await audit("#skInspectModal .sk-inspect-card");
    await shot(`${size}-${name}-inspect-body`);
    // Resources can be below the fold. Scroll each real resource row into view and audit there too.
    const count = (view.resources ?? []).length;
    await page.$$eval("#skInspectModal .skdir-res", (els) => els.forEach((el, index) => el.setAttribute("data-demo-resource", String(index))));
    for (let n = 0; n < count; n++) {
      await center(`#skInspectModal [data-demo-resource="${n}"]`);
      await audit("#skInspectModal .sk-inspect-card");
    }
    await shot(`${size}-${name}-inspect-resources`);
    await click("#skInspectModal [data-sk-close]");
    await until(async () => !await page.$("#skInspectModal"), "Inspect did not close");
    return { name, root: view.root, trust: view.trust, bodyCharacters: view.body.length, resources, readonly: true, removeOffered: false };
  };
  try {
    // Set geometry before navigation: a fresh CDP tab can start too short to expose gate actions.
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: SIZES[0].width, height: SIZES[0].height, deviceScaleFactor: 1, mobile: false });
    await page.goto(base, { waitUntil: "domcontentloaded", timeout: 60000 });
    await page.waitForSelector('.rail-btn[data-rail="skills"]', { timeout: 60000 });
    await dismissGates();
    results.management = await ready("initial");
    originalTheme = await page.evaluate(() => document.documentElement.getAttribute("data-theme"));
    for (const theme of ["lucid-dark", "lucid-light"]) for (const size of SIZES) {
      label = `${size.name}-${theme.slice("lucid-".length)}`;
      // Exercise existing production CSS palettes without touching Settings or persisted preferences.
      await page.evaluate((palette) => document.documentElement.setAttribute("data-theme", palette), theme);
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 1, mobile: false });
      await pause(400);
      // Async personalization/provider startup can reveal another gate after readiness returned.
      await dismissGates();
      if (!await page.$eval("#skillsDir", (el) => !el.hidden)) await click('.rail-btn[data-rail="skills"]');
      await page.waitForSelector(`${row(TARGET)} [data-skill-act="inspect"]`, { visible: true, timeout: 60000 });
      await until(async () => !await page.$("#skillsUpdating, #skillsBody .skdir-loading"), "Skills directory is still revalidating");
      const rows = await page.$$eval("#skillsBody .skdir-row", (els) => els.map((el) => ({
        key: el.dataset.skillKey,
        name: el.querySelector(".skdir-name")?.textContent.trim(),
        group: el.closest(".skdir-group")?.querySelector(".skdir-group-hd")?.textContent.trim(),
        trust: el.querySelector(".skdir-trust")?.textContent.trim(),
        invocation: el.querySelector(".skdir-inv")?.textContent.trim(),
        remove: !!el.querySelector('[data-skill-act="remove"]'),
        root: el.querySelector('[data-skill-act="inspect"]')?.dataset.skillRoot,
      })));
      for (const name of Object.keys(SKILLS)) {
        const found = rows.filter((r) => r.name === name);
        assert(found.length === 1 && found[0].key === `builtin:${name}` && found[0].root === "builtin" && /^Built-in\s+4$/.test(found[0].group) && found[0].trust === "trusted" && !found[0].remove && found[0].invocation === `/skill:${name}`, `${label}: expected exactly one immutable Built-in/trusted ${name}: ${JSON.stringify(found)}`);
      }
      await center("#skillsClose");
      await center('.rail-btn[data-rail="skills"]');
      const inspected = [];
      for (const name of Object.keys(SKILLS)) inspected.push(await inspect(name, label));
      await checkEnabled(true);
      if (label === "wide-dark") {
        needsRestore = true;
        await setEnabledByClick(false);
        await shot(`${label}-comparison-report-off`);
        // Disabled native skills must still offer real resource inspection, but never Remove.
        await inspect(TARGET, `${label}-disabled`);
        await setEnabledByClick(true);
        needsRestore = false;
        await shot(`${label}-comparison-report-restored`);
      }
      results.viewports.push({ ...size, name: label, theme, rows: rows.filter((r) => Object.hasOwn(SKILLS, r.name)), inspected, auditBoxes: "passed", controlCenters: "elementFromPoint passed", enabled: true });
    }
    results.finalManagement = await management();
    assert(results.pageErrors.length === 0, `Renderer errors: ${results.pageErrors.join(" | ")}`);
    assert(results.forbiddenRequests.length === 0, `Unexpected model or approval requests: ${results.forbiddenRequests.join(" | ")}`);
    await writeFile(join(outputDir, "results.json"), JSON.stringify(results, null, 2));
    return results;
  } catch (error) {
    failure = error;
    await shot("failure").catch(() => {});
    await writeFile(join(outputDir, "failure.json"), JSON.stringify({ label, url: page.url(), error: error.stack, results }, null, 2));
    throw error;
  } finally {
    try {
      if (needsRestore) {
        // Restore only through production controls, never a compensating synthetic POST.
        if (await page.$("#skInspectModal")) await page.keyboard.press("Escape");
        if (!await page.$eval("#skillsDir", (el) => !el.hidden)) await click('.rail-btn[data-rail="skills"]');
        await until(() => page.$eval(toggle, (el) => el.classList.contains("off") || el.classList.contains("on")), "No comparison-report toggle for restoration");
        if (await page.$eval(toggle, (el) => el.classList.contains("off"))) await setEnabledByClick(true, true);
        await checkEnabled(true);
        await writeFile(join(outputDir, "restoration.json"), JSON.stringify({ enabled: true, toggles: results.toggles, readiness: results.readiness }, null, 2));
      }
    } catch (restoreError) {
      await writeFile(join(outputDir, "restoration-failure.json"), JSON.stringify({ error: restoreError.stack, results }, null, 2));
      throw new AggregateError([failure, restoreError].filter(Boolean), "Proof failed to restore comparison-report through the real UI; inspect the isolated QA instance before reusing it.");
    } finally {
      page.off("pageerror", onError);
      page.off("request", onRequest);
      if (originalTheme !== undefined) await page.evaluate((theme) => {
        if (theme === null) document.documentElement.removeAttribute("data-theme");
        else document.documentElement.setAttribute("data-theme", theme);
      }, originalTheme).catch(() => {});
      await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
      await cdp.detach().catch(() => {});
    }
  }
}

async function main() {
  const base = process.env.LUCID_DEMO_URL, endpoint = process.env.LUCID_DEMO_CDP_URL, browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL (or LUCID_DEMO_CDP_URL).");
  assert(process.env.LUCID_DEMO_ISOLATED === "1" && isLoopback(base) && isLoopback(endpoint || browserURL), "Refusing a potentially live session. Use an isolated loopback engine, disposable loopback CDP browser and LUCID_DEMO_ISOLATED=1.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180000 });
  let context;
  try {
    context = await browser.createBrowserContext();
    const page = await context.newPage();
    const result = await verifySkillShopDirectory(page, base, resolve(process.env.LUCID_DEMO_OUTPUT_DIR || "out/demo-p-skill-shop1-directory"));
    console.log(JSON.stringify(result, null, 2));
    console.log("P-SKILL.SHOP1 directory passed: four immutable Built-in/trusted skills, actual readonly resources, real authenticated disable/re-enable saves, directory/idle backend lifecycle, wide/narrow dark/light hit targets and spacing.");
  } finally { if (context) await context.close(); browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_skill_shop1_directory.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
