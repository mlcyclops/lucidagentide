// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_vault_env_2.mjs
//
// P-VAULT-ENV.2 (ADR-0849): real-browser proof of the vault card's question about workspace secrets saved
// under names that are not usual names for a secret. Starts its own engine (temp HOME, own port, a stand-in
// `secret-tool` on PATH that keeps the master key in the temp folder) and its own headless Chromium with its own
// profile. For each of wide and narrow, in Lucid Dark and Lucid Light, it saves four secrets in a fresh
// workspace folder (two unusual names, one credential-shaped, one reserved) and, with real input:
//   1. the card shows ONE question naming both unusual names, with both answers topmost at their centers;
//   2. the rows say "waiting for your answer" for the unusual names and "reserved name" for the reserved one;
//   3. clicking "Keep using" (dark) or "Not for sessions" (light) removes the question and the rows say so;
//   4. the card passes auditBoxes (ADR-0633) before and after.
// Every check runs and is reported; it fails at the end if any did. Stops only the engine and browser it started.
//
// Run: LUCID_DEMO_CHROME=/path/to/chrome-headless-shell bun desktop/scripts/demo_p_vault_env_2.mjs
// Stills: LUCID_DEMO_SHOTS=<dir> writes vaultenv2-<layout>-<theme>-{asked,answered}.png.

import { chmodSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dir, "..", "..");
const CHROME = process.env.LUCID_DEMO_CHROME;
if (!CHROME) throw new Error("Set LUCID_DEMO_CHROME to a Chromium or chrome-headless-shell binary (not your everyday browser).");
const LAYOUTS = [{ name: "wide", width: 1440, height: 900 }, { name: "narrow", width: 1000, height: 760 }];
const THEMES = [{ id: "lucid-dark", name: "dark", answer: "sessions" }, { id: "lucid-light", name: "light", answer: "not-sessions" }];
const GATES = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button";
const CARD = '#settings .set-coll[data-sec="vault"]';

const root = mkdtempSync(join(tmpdir(), "lucid-demo-vaultenv2-"));
// A stand-in for the Secret Service: the master key lives in this temp folder, never in the user's keyring.
const bin = join(root, "bin");
mkdirSync(bin);
mkdirSync(join(root, "keyring"));
writeFileSync(join(bin, "secret-tool"), `#!/bin/sh
k="${join(root, "keyring")}/$(printf '%s' "$*" | sed 's/.*account //; s/[^A-Za-z0-9_-]//g')"
case "$1" in
  lookup) [ -s "$k" ] || exit 1; cat "$k"; exit 0 ;;
  search) [ -s "$k" ] && cat "$k"; exit 0 ;;
  store) cat > "$k"; exit 0 ;;
esac
exit 2
`);
chmodSync(join(bin, "secret-tool"), 0o755);
// A stand-in agent (harness/mcp/testing/fake_acp_agent.ts) so a chat turn runs without a real omp or a model.
writeFileSync(join(bin, "omp"), `#!/usr/bin/env bun\nif (process.argv.includes("--version")) { console.log("fake-omp 0.0.0"); process.exit(0); }\nawait import(${JSON.stringify(join(REPO, "harness", "mcp", "testing", "fake_acp_agent.ts"))});\n`);
chmodSync(join(bin, "omp"), 0o755);
const free = () => { const s = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") }); const p = s.port; s.stop(true); return p; };
const port = free();
let token = "";
const base = `http://127.0.0.1:${port}`;

const failures = [];
const check = (cond, msg) => { console.log(`  ${cond ? "PASS" : "FAIL"}  ${msg}`); if (!cond) failures.push(msg); return !!cond; };
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, body) => (await fetch(base + path, { method: body === undefined ? "GET" : "POST", headers: { "content-type": "application/json", "x-lucid-token": token }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) })).json();

const engine = Bun.spawn([process.execPath, join(REPO, "desktop", "dev.ts")], {
  cwd: REPO,
  env: { ...Object.fromEntries(Object.entries(process.env).filter(([k]) => !k.startsWith("LUCID_"))), PATH: `${bin}:${process.env.PATH}`, HOME: join(root, "home"), USERPROFILE: join(root, "home"), PORT: String(port), LUCID_DATA_ROOT: join(root, "data"), LUCID_OMP_BIN: join(bin, "omp"), FAKE_ACP_MODE: "clean" },
  stdout: "ignore",
  stderr: "ignore",
});
let browser = null;
try {
  for (let i = 0; i < 240 && !token; i++) { try { token = /name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base + "/")).text())?.[1] ?? ""; } catch { /* not up yet */ } if (!token) await pause(250); }
  if (!token) throw new Error("the engine did not come up with a page token");

  const { default: puppeteer } = await import("puppeteer-core");
  browser = await puppeteer.launch({ executablePath: CHROME, headless: true, userDataDir: join(root, "profile"), args: ["--no-sandbox", "--no-first-run"] });
  const page = await browser.newPage();
  const errors = [];
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));

  const passGates = async () => {
    for (let i = 0; i < 6; i++) {
      const box = await page.evaluate((sel) => {
        const b = [...document.querySelectorAll(sel)].find((x) => x.getBoundingClientRect().width > 0);
        if (!b) return null;
        const r = b.getBoundingClientRect();
        return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
      }, GATES);
      if (!box) return i > 0;
      await page.mouse.click(box.x, box.y);
      await pause(300);
    }
    return true;
  };
  // Scroll `sel` into view; its center, and whether it is what a click there hits.
  const center = (sel) => page.evaluate((s) => {
    const b = [...document.querySelectorAll(s)].find((x) => x.getBoundingClientRect().width > 0);
    if (!b) return { found: false };
    b.scrollIntoView({ block: "center" });
    const r = b.getBoundingClientRect();
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { found: true, x, y, onTop: !!hit && b.contains(hit) };
  }, sel);
  const click = async (sel) => { const c = await center(sel); if (c.found) { await page.mouse.click(c.x, c.y); await pause(400); } return c; };
  const text = (sel) => page.evaluate((s) => document.querySelector(s)?.textContent.replace(/\s+/g, " ").trim() ?? "", sel);
  const shot = async (name) => { if (process.env.LUCID_DEMO_SHOTS) { await (await page.$(CARD))?.scrollIntoView(); await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, `vaultenv2-${name}.png`) }); } };
  // Next to a still: the box of the part it shows (for the annotated copy in the PR).
  const mark = async (name, sel, text = "") => {
    if (!process.env.LUCID_DEMO_SHOTS) return;
    const r = await page.evaluate((s, t) => { const n = [...document.querySelectorAll(s)].find((x) => x.getBoundingClientRect().width > 0 && x.textContent.includes(t)); if (!n) return null; const b = n.getBoundingClientRect(); return { x: b.left, y: b.top, w: b.width, h: b.height }; }, sel, text);
    if (r) writeFileSync(join(process.env.LUCID_DEMO_SHOTS, `vaultenv2-${name}.box.json`), JSON.stringify(r));
  };
  const openVaultCard = async (card = CARD, inner = ".vault-list") => {
    for (let i = 0; i < 4 && !(await page.$("#settings .set-nav-it")); i++) {
      await passGates();
      await click('.rail-btn[data-rail="settings"]');
      await page.waitForSelector("#settings .set-nav-it", { visible: true, timeout: 5000 }).catch(() => null);
    }
    // A first-run gate can arrive late and cover Settings, and the card re-renders when its list arrives:
    // clear gates, find the card's category, open it, until the inner part shows.
    for (let i = 0; i < 10; i++) {
      await passGates();
      const visible = await page.evaluate((s) => (document.querySelector(s)?.getClientRects().length ?? 0) > 0, card);
      if (!visible) {
        const cats = await page.$$eval("#settings .set-nav-it[data-set-cat]", (bs) => bs.map((b) => b.dataset.setCat));
        for (const cat of cats) {
          await click(`#settings .set-nav-it[data-set-cat="${cat}"]`);
          if (await page.evaluate((s) => (document.querySelector(s)?.getClientRects().length ?? 0) > 0, card)) break;
        }
      }
      if (!(await page.$eval(card, (c) => c.classList.contains("open")).catch(() => true))) await click(`${card} .set-coll-h`);
      if (await page.waitForSelector(`${card} ${inner}`, { visible: true, timeout: 3000 }).catch(() => null)) return;
    }
    throw new Error(`${card} did not show ${inner}: ${(await text(card)).slice(0, 300) || "(no card)"}`);
  };

  // The bytes the engine serves carry this change (AGENTS.md: the prebuilt bundle, never the source).
  const served = await (await fetch(base + "/app.js")).text();
  check(served.includes("data-envnames-answer") && served.includes("is not a usual name for a secret"), "the served /app.js carries the question and the name line");

  let n = 0;
  for (const lay of LAYOUTS) {
    for (const theme of THEMES) {
      const tag = `${lay.name}-${theme.name}`;
      console.log(`\n[${tag} ${lay.width}x${lay.height}]`);
      const ws = join(root, `shop-${++n}`);
      mkdirSync(ws);
      const names = [`ORDERS_DB_${n}`, `METRICS_HOOK_${n}`];
      for (const [envName, value] of [[names[0], "postgres://db.example.com/orders"], [names[1], "https://metrics.example.org/1"], [`SHOP_${n}_API_KEY`, "value-not-shown-0001"], ["JAVA_TOOL_OPTIONS", "-Dexample=1"]]) {
        const r = await api("/api/vault/put", { value, kind: "apikey", envName, workspace: ws });
        if (!r.ok) throw new Error(`seeding ${envName} failed: ${r.error}`);
      }
      await api("/api/settings", { theme: theme.id });
      await page.setViewport({ width: lay.width, height: lay.height });
      await page.goto(base + "/", { waitUntil: "domcontentloaded" });
      await page.waitForSelector('.rail-btn[data-rail="settings"]', { timeout: 30_000 });
      for (let quiet = 0; quiet < 3;) { quiet = (await passGates()) ? 0 : quiet + 1; await pause(600); }
      await openVaultCard();

      const q = `${CARD} .vault-names[data-envnames-workspace$="shop-${n}"]`;
      const qText = await text(q);
      check(names.every((nm) => qText.includes(nm)) && !qText.includes(`SHOP_${n}_API_KEY`) && !qText.includes("JAVA_TOOL_OPTIONS"), `${tag}: one question names both unusual names and nothing else`);
      check((await page.$$(q)).length === 1, `${tag}: one question for the workspace`);
      const keep = await center(`${q} [data-envnames-answer="sessions"]`);
      const no = await center(`${q} [data-envnames-answer="not-sessions"]`);
      check(keep.found && keep.onTop && no.found && no.onTop, `${tag}: "Keep using" and "Not for sessions" are topmost at their centers`);
      const rows = await text(`${CARD} .vault-list`);
      check(names.every((nm) => rows.includes(`${nm} (waiting for your answer, not put into sessions)`)), `${tag}: the rows say the names wait for an answer`);
      check(rows.includes("JAVA_TOOL_OPTIONS (reserved name, not put into sessions)"), `${tag}: the reserved name says so`);
      const audit1 = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      check(audit1.length === 0, `${tag}: auditBoxes with the question${audit1.length ? `: ${audit1.slice(0, 3).join("; ")}` : ""}`);
      await shot(`${tag}-asked`);
      await mark(`${tag}-asked`, q);

      await click(`${q} [data-envnames-answer="${theme.answer}"]`);
      await page.waitForFunction((s) => !document.querySelector(s), { timeout: 15_000 }, q).catch(() => {});
      check(!(await page.$(q)), `${tag}: the question is gone after the answer`);
      const after = await text(`${CARD} .vault-list`);
      check(theme.answer === "sessions"
        ? names.every((nm) => after.includes(`\u00b7 ${nm}`) && !after.includes(`${nm} (`))
        : names.every((nm) => after.includes(`${nm} (not for sessions)`)), `${tag}: the rows follow the answer (${theme.answer})`);
      const audit2 = await page.evaluate(auditBoxes, CARD, MIN_GAP);
      check(audit2.length === 0, `${tag}: auditBoxes after the answer${audit2.length ? `: ${audit2.slice(0, 3).join("; ")}` : ""}`);
      await shot(`${tag}-answered`);
    }
  }
  // The .env import: an unusual name is marked and unticked, a credential-shaped one ticked. Then the main
  // session's first turn after a start that left a name out asks once, as a toast with both answers.
  let m = 0;
  for (const lay of LAYOUTS) for (const theme of THEMES) {
    const tag = `${lay.name}-${theme.name}`;
    const first = ++m === 1;
    console.log(`\n[import row and session toast, ${tag}]`);
    const ws = join(root, `shop-imp-${m}`);
    mkdirSync(ws);
    writeFileSync(join(ws, ".env"), "ORDERS_DB=postgres://db.example.com/orders\nSHOP_API_KEY=value-not-shown-0002\n");
    const put = await api("/api/vault/put", { value: "https://hooks.example.org/1", kind: "apikey", envName: `DATA_HOOK_${m}`, workspace: ws });
    if (!put.ok) throw new Error(`seeding DATA_HOOK failed: ${put.error}`);
    await api("/api/workspace", { path: ws });
    await api("/api/settings", { theme: theme.id });
    await page.setViewport({ width: lay.width, height: lay.height });
    await page.goto(base + "/", { waitUntil: "domcontentloaded" });
    await page.waitForSelector('.rail-btn[data-rail="settings"]', { timeout: 30_000 });
    for (let quiet = 0; quiet < 3;) { quiet = (await passGates()) ? 0 : quiet + 1; await pause(600); }
    const ENV_CARD = '#settings .set-coll[data-sec="vaultEnv"]';
    await openVaultCard(ENV_CARD, '[data-venv="scan"]');
    await click(`${ENV_CARD} [data-venv="scan"]`);
    await page.waitForSelector(`${ENV_CARD} [data-venv-name="ORDERS_DB"]`, { timeout: 20_000 }).catch(() => {});
    const ticked = (name) => page.$eval(`${ENV_CARD} [data-venv-name="${name}"]`, (i) => i.checked).catch(() => null);
    check(await ticked("ORDERS_DB") === false && await ticked("SHOP_API_KEY") === true, `${tag} import: ORDERS_DB starts unticked, SHOP_API_KEY ticked`);
    check((await text(`${ENV_CARD} [data-venv-unusual]`)).includes("ORDERS_DB is not a usual name for a secret"), `${tag} import: the row says ORDERS_DB is not a usual name`);
    const audit = await page.evaluate(auditBoxes, ENV_CARD, MIN_GAP);
    check(audit.length === 0, `${tag} import: auditBoxes on the whole card${audit.length ? `: ${audit.slice(0, 3).join("; ")}` : ""}`);
    if (process.env.LUCID_DEMO_SHOTS) { await (await page.$(`${ENV_CARD} [data-venv-unusual]`))?.scrollIntoView(); await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, first ? "vaultenv2-import-row.png" : `vaultenv2-import-row-${tag}.png`) }); }
    if (first) await mark("import-row", `${ENV_CARD} .prov:has([data-venv-unusual])`);

    await page.goto(base + "/", { waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 30_000 });
    for (let quiet = 0; quiet < 3;) { quiet = (await passGates()) ? 0 : quiet + 1; await pause(600); }
    await click("#input");
    await page.keyboard.type("hello");
    await page.keyboard.press("Enter");
    const toastSel = "#toasts .toast";
    await page.waitForFunction((s) => [...document.querySelectorAll(s)].some((t) => t.textContent.includes("Secrets waiting for your answer")), { timeout: 60_000 }, toastSel).catch(() => {});
    const toast = await page.$$eval(toastSel, (ts) => ts.map((t) => t.textContent.replace(/\s+/g, " ").trim()).find((t) => t.includes("Secrets waiting for your answer")) ?? "");
    check(toast.includes(`DATA_HOOK_${m}`) && toast.includes("Keep using") && toast.includes("Not for sessions"), `${tag} toast: the first turn asks about DATA_HOOK_${m} with both answers`);
    await pause(1200); // the toast slides in
    if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, first ? "vaultenv2-toast.png" : `vaultenv2-toast-${tag}.png`) });
    if (first) await mark("toast", "#toasts .toast", "Secrets waiting for your answer");
    const keepBtn = await page.evaluateHandle(() => [...document.querySelectorAll("#toasts .toast button")].find((b) => b.textContent.trim() === "Keep using"));
    const box = await keepBtn.asElement()?.boundingBox();
    const onTop = box ? await page.evaluate((x, y) => document.elementFromPoint(x, y)?.textContent?.trim() === "Keep using", box.x + box.width / 2, box.y + box.height / 2) : false;
    check(onTop, `${tag} toast: Keep using is topmost at its center`);
    if (box) await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
    await pause(1500);
    const list = await api("/api/vault/list");
    check(list.data?.entries?.some((e) => e.envName === `DATA_HOOK_${m}` && e.nameAnswer === "sessions"), `${tag} toast: Keep using stores the answer`);
  }
  check(errors.length === 0, `no page errors${errors.length ? `: ${errors.slice(0, 2).join("; ")}` : ""}`);
} catch (e) {
  check(false, `demo error: ${e?.message ?? e}`);
} finally {
  await browser?.close().catch(() => {});
  engine.kill();
  await engine.exited;
  rmSync(root, { recursive: true, force: true });
}

if (failures.length) { console.error(`\nP-VAULT-ENV.2 UI demo: ${failures.length} check(s) failed.`); process.exit(1); }
console.log("\nP-VAULT-ENV.2 UI demo passed: one question per workspace for unusual secret names, answered with real clicks, wide and narrow, dark and light.");
