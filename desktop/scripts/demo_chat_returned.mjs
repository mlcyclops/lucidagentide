// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_chat_returned.mjs
//
// What the chat shows when the engine did not take something, with real input at every size and in both themes:
//   1. a message with an image that the engine gives back (`{ type: "note", returned: true }`): its text and its image are
//      in the message box again, the note says why, and Enter sends both again;
//   2. a model the engine refuses: a toast says so, and the picker keeps its models. Before, the refusal was read as an
//      empty answer: no word, and a picker without the real models.
// The page is the real one; the answers of /api/chat, /api/config and /api/setConfig are given here.
//
// Run: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7851, then
//   LUCID_DEMO_URL=http://127.0.0.1:7851/ LUCID_DEMO_CHROME=<chrome> [LUCID_DEMO_SHOTS=<dir>] node desktop/scripts/demo_chat_returned.mjs

import { fileURLToPath } from "node:url";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

export const SIZES = [[940, 600], [1440, 900], [1920, 1080], [2560, 1440]];
export const THEMES = ["lucid-dark", "lucid-light"];
const TEXT = "What is wrong in this picture?";
/** The words of lucid-engine's `IMAGES_NOT_ADDED`. */
const NOTE = "Your message was not added to the running turn: it takes text only. The message is back in the box with its images; send it when the turn is over.";
const IMAGE = fileURLToPath(new URL("../../.github/assets/remote-pwa-session.png", import.meta.url));
const MODELS = [{ id: "model", name: "Model", currentValue: "anthropic/claude-opus-5-5", options: [{ value: "anthropic/claude-opus-5-5", name: "Claude Opus 5.5" }, { value: "anthropic/claude-sonnet-5-6", name: "Claude Sonnet 5.6" }] }];

/** What follows the note: the running turn, as the engine shows it to every window. */
const RUNNING = [
  { type: "turn-snapshot", snapshot: { turnId: "qa-turn", sessionId: "qa", startedAt: Date.now(), running: true, prompt: "Write the release notes.", text: "", pending: [] } },
  { type: "token", text: "The notes are ready." }, { type: "done", text: "The notes are ready." },
];

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };

/** The engine of this check, for `page`. `sent` gets the body of every message. */
async function answer(page, sent) {
  await page.setRequestInterception(true);
  page.on("request", (r) => {
    const path = new URL(r.url()).pathname;
    const json = (body, status = 200) => r.respond({ status, contentType: "application/json", body: JSON.stringify(body) });
    if (path === "/api/chat" && r.method() === "POST") {
      sent.push(JSON.parse(r.postData() ?? "{}"));
      const lines = sent.length === 1 ? [{ type: "note", text: NOTE, returned: true }, ...RUNNING] : [{ type: "token", text: "The button is cut off." }, { type: "done", text: "The button is cut off." }];
      return void r.respond({ status: 200, contentType: "application/x-ndjson", body: lines.map((l) => `${JSON.stringify(l)}\n`).join("") });
    }
    if (path === "/api/config") return void json({ ok: true, data: MODELS });
    if (path === "/api/setConfig") return void json({ ok: false, error: "The agent did not take the model." }, 409);
    void r.continue();
  });
}

async function topmost(page, selector) {
  const at = await page.$eval(selector, (e) => {
    const r = e.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2, hit = document.elementFromPoint(x, y);
    return { x, y, ok: !!hit && (hit === e || e.contains(hit)), by: hit?.outerHTML.slice(0, 120) };
  });
  assert(at.ok, `${selector} is covered by ${at.by}`);
  return at;
}

const images = (page) => page.$$eval("#composerThumbs img", (all) => all.length);

export async function verifyReturned(page, base, { theme, size, shot }) {
  const sent = [];
  await answer(page, sent);
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input", { timeout: 30_000 });
  for (let i = 0, idle = 0; i < 40 && idle < 6; i++) { // first-run questions can come late
    const skipped = await page.evaluate((gates) => {
      const b = [...document.querySelectorAll(gates)].find((e) => e.offsetWidth);
      b?.click();
      return !!b;
    }, "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip], #toasts .toast .h button");
    idle = skipped ? 0 : idle + 1;
    await pause(300);
  }
  await page.evaluate((t) => { document.documentElement.dataset.theme = t; }, theme);

  const plus = await topmost(page, "#ctPlus");
  await page.mouse.click(plus.x, plus.y);
  await page.waitForSelector(".att-menu-opt[data-att-menu]", { visible: true, timeout: 5000 });
  const rows = await page.$$(".att-menu-opt[data-att-menu]");
  const names = await Promise.all(rows.map((r) => r.evaluate((e) => e.textContent ?? "")));
  const [chooser] = await Promise.all([page.waitForFileChooser({ timeout: 5000 }), rows[names.findIndex((n) => n.includes("Add files or photos"))].click()]);
  await chooser.accept([IMAGE]);
  await page.waitForSelector("#composerThumbs img", { visible: true, timeout: 10_000 });
  await page.click("#input");
  await page.keyboard.type(TEXT);
  await page.keyboard.press("Enter");
  await page.waitForFunction((n) => document.body.innerText.includes(n), { timeout: 10_000 }, NOTE);
  await page.waitForFunction(() => document.body.innerText.includes("The notes are ready."), { timeout: 10_000 });
  await pause(1500);
  assert(await page.evaluate((n) => document.body.innerText.includes(n), NOTE), "the note did not stay");
  if (shot) await page.screenshot({ path: `${shot}/web-message-${theme}.png` });
  assert(await page.$eval("#input", (e) => e.value) === TEXT, "the text is not in the box again");
  assert(await images(page) === 1, "the image is not in the box again");
  await topmost(page, "#composerThumbs img");
  const gaps = await page.evaluate(auditBoxes, ".composer-wrap", MIN_GAP);
  assert(gaps.length === 0, `spacing: ${gaps.join("; ")}`);
  await page.click("#input");
  await page.keyboard.press("Enter");
  await page.waitForFunction(() => document.body.innerText.includes("The button is cut off."), { timeout: 10_000 });
  assert(sent.length === 2 && sent[1].text === TEXT && sent[1].images?.length === 1, "Enter did not send both again");
  assert(await images(page) === 0, "the image stayed in the box");

  const model = await topmost(page, "#modelName");
  await page.mouse.click(model.x, model.y);
  const other = '[data-val="anthropic/claude-sonnet-5-6"]';
  await page.waitForSelector(other, { visible: true, timeout: 5000 });
  const row = await topmost(page, other);
  await page.mouse.click(row.x, row.y);
  await pause(900);
  if (shot) await page.screenshot({ path: `${shot}/web-model-${theme}.png` });
  const toasts = await page.$$eval("#toasts .toast", (all) => all.map((t) => t.textContent));
  assert(toasts.some((t) => t.includes("Couldn't confirm Model")), `no word about the refused model: ${JSON.stringify(toasts)}`);
  return `${theme} ${size.join("x")}`;
}

async function main() {
  const { LUCID_DEMO_URL: base, LUCID_DEMO_CHROME: executablePath, LUCID_DEMO_SHOTS: shots } = process.env;
  if (!base || !executablePath) return void console.log("demo_chat_returned: set LUCID_DEMO_URL to an isolated QA engine and LUCID_DEMO_CHROME.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.launch({ executablePath, headless: true, args: ["--no-sandbox"] });
  try {
    for (const theme of THEMES) for (const size of SIZES) {
      const page = await browser.newPage();
      await page.setViewport({ width: size[0], height: size[1] });
      console.log(`ok ${await verifyReturned(page, base, { theme, size, shot: size[0] === 1440 ? shots : undefined })}`);
      await page.close();
    }
  } finally { await browser.close(); }
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) main().catch((e) => { console.error(e?.stack ?? e); process.exit(1); });
