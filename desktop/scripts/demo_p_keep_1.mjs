// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_keep_1.mjs
//
// P-KEEP.1: real-browser regression for two refusals that keep the user's files. This script starts this checkout's
// engine against a stand-in model and uses real mouse and key input.
// Opening a file that is not UTF-8 from a chat link, narrow and wide, dark and light:
//   1. the editor stays shut;
//   2. a toast says why, is the topmost element at its own center and passes auditBoxes;
//   3. the file's bytes are unchanged.
// Cloning into a folder that holds the user's own file, at 940x600:
//   4. the message is shown whole, to its last words, inside the window and topmost;
//   5. the file is still there.
//
// Run: LUCID_DEMO_CHROME=<a Chromium or chrome-headless-shell program> bun desktop/scripts/demo_p_keep_1.mjs
// It uses its own HOME and browser profile under the temp folder and removes both.

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import puppeteer from "puppeteer-core";
import { MIN_GAP, auditBoxes } from "./demo_p_spacing_1.mjs";

const chrome = process.env.LUCID_DEMO_CHROME;
if (!chrome) throw new Error("set LUCID_DEMO_CHROME to a Chromium program");
const checkout = join(import.meta.dir, "../..");
const root = mkdtempSync(join(tmpdir(), "lucid-keep-demo-"));
const home = join(root, "home");
const ws = join(home, "ws");
mkdirSync(join(home, ".omp", "agent"), { recursive: true });
mkdirSync(ws);
const file = join(ws, "menu.py");
const latin1 = Buffer.from("Caf\xe9 orders\ncr\xe8me br\xfbl\xe9e  3\n", "latin1");
writeFileSync(file, latin1);

// A git remote over plain files, and the user's own file where its clone would go.
const source = join(root, "source");
const git = (...args) => {
  const run = Bun.spawnSync(["git", "-c", "user.name=demo", "-c", "user.email=demo@example.invalid", ...args], { env: { ...process.env, HOME: home } });
  assert(run.exitCode === 0, run.stderr.toString());
};
const assert = (condition, message) => { if (!condition) throw new Error(message); };
git("init", "-q", "-b", "main", source);
writeFileSync(join(source, "README.md"), "recipes\n");
git("-C", source, "add", "-A");
git("-C", source, "commit", "-qm", "first");
git("clone", "-q", "--bare", source, join(root, "remote", "recipes.git"));
git("-C", join(root, "remote", "recipes.git"), "update-server-info");
const mine = join(home, ".omp", "lucid-workspaces", "recipes", "my-notes.txt");
mkdirSync(join(mine, ".."), { recursive: true });
writeFileSync(mine, "not in any repository\n");

const model = Bun.serve({
  port: 0,
  hostname: "127.0.0.1",
  async fetch(req) {
    const path = new URL(req.url).pathname;
    if (path.startsWith("/remote/")) {
      const served = Bun.file(join(root, path));
      return (await served.exists()) ? new Response(served) : new Response("", { status: 404 });
    }
    if (req.method === "GET") return Response.json({ object: "list", data: [{ id: "grok-4.3", object: "model" }] });
    const chunk = (delta, finish) => `data: ${JSON.stringify({ id: "c", object: "chat.completion.chunk", created: 1, model: "grok-4.3", choices: [{ index: 0, delta, finish_reason: finish }] })}\n\n`;
    const body = chunk({ role: "assistant", content: "Your notes are in [menu.py](menu.py)." }, null) + chunk({}, "stop") + "data: [DONE]\n\n";
    return new Response(body, { headers: { "content-type": "text/event-stream" } });
  },
});
const base = `http://127.0.0.1:${model.port}`;
writeFileSync(join(home, ".omp", "agent", "models.yml"), `providers:\n  xai:\n    baseUrl: ${base}/v1\n    api: openai-completions\n    apiKey: XAI_API_KEY\n    models:\n      - { id: grok-4.3, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n      - { id: grok-3-mini, name: Stand-in, contextWindow: 200000, maxTokens: 8000 }\n`);
writeFileSync(join(home, ".omp", "lucid-whitelist.json"), JSON.stringify({ version: 1, entries: [], posture: { allowAll: false, allowWebSearch: false } }));
const settings = join(home, ".omp", "lucid-gui.json");
writeFileSync(settings, JSON.stringify({ workspace: ws, lastModel: "xai/grok-4.3", onboarded: true }));

const free = Bun.serve({ port: 0, hostname: "127.0.0.1", fetch: () => new Response("") });
const port = free.port;
await free.stop(true);
const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_)|_API_KEY$/i.test(k)));
const engine = Bun.spawn([process.execPath, join(checkout, "desktop/dev.ts")], {
  cwd: ws,
  stdin: "ignore",
  stdout: "ignore",
  stderr: "ignore",
  // The network probe asks the stand-in, so that an offline machine does not hold the warning back.
  env: { ...env, PORT: String(port), HOME: home, XAI_API_KEY: "stand-in", LUCID_GUI_SETTINGS_FILE: settings, LUCID_NET_PROBE_URL: `${base}/`, LUCID_LANE_HOLDERS: "0" },
});

const pause = (ms) => Bun.sleep(ms);
let browser;
try {
  const url = `http://127.0.0.1:${port}/`;
  for (let i = 0; ; i++) {
    try { if ((await fetch(url)).ok) break; } catch { assert(i < 200, "the engine did not start"); }
    await pause(300);
  }
  browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(root, "chrome"), args: ["--no-sandbox"] });
  const page = await browser.newPage();
  await page.setViewport({ width: 1280, height: 820 });
  await page.goto(url, { waitUntil: "load", timeout: 90000 });
  await pause(6000);
  // The first-run questions, answered as a user would.
  for (let asked = 0; asked < 6; asked++) {
    let pressed = false;
    for (const button of await page.$$("button")) {
      if (!(await button.evaluate((n) => /^(Skip|Later$|No - standard)/.test(n.textContent.trim()) && n.getBoundingClientRect().height > 0))) continue;
      await button.click();
      await pause(900);
      pressed = true;
      break;
    }
    if (!pressed) break;
  }
  await page.click("#input");
  await page.keyboard.type("Where are my notes?");
  await page.keyboard.press("Enter");
  const link = '#thread a[href="menu.py"]';
  await page.waitForSelector(link, { visible: true, timeout: 60000 });
  await pause(800);

  for (const [width, height] of [[940, 600], [1920, 1080]]) {
    for (const theme of ["lucid-dark", "lucid-light"]) {
      const where = `${width}x${height} ${theme}`;
      await page.setViewport({ width, height });
      await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);
      await pause(500);
      await page.click(link);
      const toast = await page.waitForFunction(() => [...document.querySelectorAll("#toasts .toast")].find((n) => n.textContent.includes("not UTF-8")), { timeout: 10000 }).catch(() => null);
      assert(toast, `${where}: no message about the file`);
      await pause(600);
      const topmost = await toast.evaluate((n) => { const r = n.getBoundingClientRect(); return n.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)); });
      assert(topmost, `${where}: the message is covered`);
      assert(await page.evaluate(() => !document.querySelector('#idePanel[aria-hidden="false"]')), `${where}: the editor opened the file`);
      const boxes = await page.evaluate(auditBoxes, "#toasts", MIN_GAP);
      assert(boxes.length === 0, `${where}: ${boxes.join("; ")}`);
      await toast.evaluate((n) => n.querySelector('[aria-label="Dismiss notification"]').click());
      await pause(600);
      console.log(`ok ${where}`);
    }
  }
  assert(readFileSync(file).equals(latin1), "the file changed on disk");

  await page.setViewport({ width: 940, height: 600 });
  await pause(500);
  const press = async (selector) => {
    for (const element of await page.$$(selector)) if (await element.isVisible()) return element.click();
    throw new Error(`nothing visible to press: ${selector}`);
  };
  await press('[data-rail="settings"]');
  await pause(1500);
  const section = await page.evaluateHandle(() => [...document.querySelectorAll("button, [role=tab]")].find((n) => /^Workspace/.test(n.textContent.trim()) && n.getBoundingClientRect().height > 0));
  await section.asElement()?.click();
  await pause(1200);
  await press('#setBody [data-sec="workspace"] .set-lbl');
  await page.waitForSelector("#wsCloneUrl", { visible: true, timeout: 20000 });
  await page.type("#wsCloneUrl", `${base}/remote/recipes.git`);
  await press("#wsClone");
  const refused = await page.waitForFunction(() => [...document.querySelectorAll("#toasts .toast")].find((n) => n.textContent.includes("Clone failed")), { timeout: 30000 }).catch(() => null);
  assert(refused, "clone: no message");
  await pause(900);
  const seen = await refused.evaluate((n) => {
    n.id = "cloneToast";
    const text = n.querySelector(".d");
    const r = n.getBoundingClientRect();
    return {
      whole: text.textContent.trim().endsWith("then clone again.") && text.scrollHeight <= text.clientHeight + 1,
      inside: r.left >= 0 && r.top >= 0 && r.right <= innerWidth && r.bottom <= innerHeight,
      topmost: n.contains(document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2)),
      words: text.textContent.trim(),
    };
  });
  assert(seen.whole, `clone: the message is cut: ${seen.words}`);
  assert(seen.inside && seen.topmost, `clone: the message is off the window or covered ${JSON.stringify(seen)}`);
  const clipped = await page.evaluate(auditBoxes, "#cloneToast", MIN_GAP);
  assert(clipped.length === 0, `clone: ${clipped.join("; ")}`);
  assert(existsSync(mine), "clone: the user's file is gone");
  console.log("ok 940x600 clone refusal, whole");
  console.log("PASS P-KEEP.1");
} finally {
  await browser?.close();
  engine.kill();
  await engine.exited;
  await model.stop(true);
  rmSync(root, { recursive: true, force: true });
}
