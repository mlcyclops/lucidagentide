// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_gate_2.mjs
//
// P-GATE.2 (ADR-0853): the two things a user sees of how a session starts, driven with real input against the real omp.
// It starts its own engines, each with a temp home, so it never touches a running LUCID.
//   1. A project with program code for omp: one note names it, the Skills view lists it, a reload does not repeat the note.
//   2. A LUCID install without one of its protecting extensions: the chat shows a card that names the file and the repair.
//   3. An install whose session does not report its extensions: the same card, after 30 s, and no prompt goes out.
// 1 and 2 in a wide and a narrow window, in a dark and a light theme, with the box audit of P-SPACING.1.
//
// Run: bun desktop/scripts/demo_p_gate_2.mjs     (CHROME_PATH names the browser; LUCID_DEMO_SHOTS=<dir> keeps stills)

import { cpSync, existsSync, mkdirSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, sep } from "node:path";
import puppeteer from "puppeteer-core";
import { firstRun } from "./demo_803.mjs";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const REPO = join(import.meta.dir, "..", "..");
const ROOT = mkdtempSync(join(tmpdir(), "lucid-p-gate-2-"));
const SHOTS = process.env.LUCID_DEMO_SHOTS;
const chrome = process.env.CHROME_PATH ?? (process.platform === "darwin" ? "/Applications/Chromium.app/Contents/MacOS/Chromium" : "/usr/lib/chromium/chromium");
const fails = [];
const check = (ok, what) => { console.log(`${ok ? "ok  " : "FAIL"} ${what}`); if (!ok) fails.push(what); };
const put = (p, s) => { mkdirSync(dirname(p), { recursive: true }); writeFileSync(p, s); };
const engines = [];

/** A copy of the sources with one extension file taken away, or another text in it, like a damaged install. */
function damaged(name, file, text) {
  const to = join(ROOT, name, "install");
  const skip = ["node_modules", "__pycache__", ".venv", "release", "dist", "runtimes"];
  const keep = (p) => !p.slice(REPO.length + 1).split(sep).some((s) => skip.includes(s)) && !/\.(mp4|webp|png|zip)$/.test(p);
  for (const d of ["desktop", "harness", "tools", "scanner-sidecar", "skills", "package.json", "tsconfig.json"]) if (existsSync(join(REPO, d))) cpSync(join(REPO, d), join(to, d), { recursive: true, filter: keep });
  symlinkSync(join(REPO, "node_modules"), join(to, "node_modules"));
  if (existsSync(join(REPO, "desktop", "node_modules"))) symlinkSync(join(REPO, "desktop", "node_modules"), join(to, "desktop", "node_modules"));
  if (text) writeFileSync(join(to, "harness", "omp", file), text); else rmSync(join(to, "harness", "omp", file));
  return to;
}

async function engine(name, repo) {
  const home = join(ROOT, name, "home"), ws = join(ROOT, name, "sample-project");
  put(join(ws, "README.md"), "# sample-project\n");
  put(join(home, ".omp", "lucid-gui.json"), JSON.stringify({ workspace: ws }));
  put(join(home, ".omp", "agent", "models.yml"), "providers:\n  sample:\n    baseUrl: http://127.0.0.1:9/v1\n    api: openai-completions\n    apiKey: none\n    models:\n      - id: sample-1\n        name: Sample\n        contextWindow: 200000\n        maxTokens: 8000\n");
  put(join(home, ".omp", "agent", "config.yml"), "modelRoles:\n  default: sample/sample-1\n");
  put(join(ws, ".omp", "extensions", "house-style.ts"), "export default function () {}\n");
  put(join(ws, ".omp", "commands", "release-notes", "index.ts"), "export default () => ({ name: \"release-notes\", description: \"notes\", execute: async () => \"\" });\n");
  put(join(ws, ".omp", "commands", "standup.md"), "Write a standup note.\n");
  put(join(home, ".omp", "agent", "tools", "ticket.ts"), "export default () => ({});\n");
  const env = Object.fromEntries(Object.entries(process.env).filter(([k]) => !/^(LUCID_|PI_|OMP_|ANTHROPIC_|OPENAI_|CLAUDE)/i.test(k)));
  const port = 20_000 + Math.floor(Math.random() * 20_000);
  const child = Bun.spawn([process.execPath, join(repo, "desktop", "dev.ts")], { cwd: repo, stdin: "ignore", stdout: "ignore", stderr: Bun.file(join(ROOT, name, "engine.log")), env: { ...env, HOME: home, USERPROFILE: home, PORT: String(port), LUCID_DATA_ROOT: join(ROOT, name, "data"), LUCID_GUI_SETTINGS_FILE: join(home, ".omp", "lucid-gui.json"), LUCID_JOB_OS_TASKS: "0" } });
  engines.push(child);
  const url = `http://127.0.0.1:${port}/`;
  for (const end = Date.now() + 90_000; Date.now() < end; await Bun.sleep(300)) { try { if ((await fetch(url)).ok) return url; } catch { /* not listening yet */ } }
  throw new Error(`the engine did not answer; see ${join(ROOT, name, "engine.log")}`);
}

const VIEWS = [["lucid-dark", 1440, 900], ["lucid-light", 1440, 900], ["lucid-dark", 760, 900], ["lucid-light", 760, 900]];
const theme = (page, t) => page.evaluate((x) => { document.documentElement.dataset.theme = x; }, t);
const shot = async (page, name) => { if (SHOTS) { mkdirSync(SHOTS, { recursive: true }); await page.screenshot({ path: join(SHOTS, `${name}.png`) }); } };
/** Is the element on top at its own center, and inside the window? */
const onTop = (page, sel) => page.evaluate((s) => {
  const e = document.querySelector(s); if (!e) return `no ${s}`;
  const r = e.getBoundingClientRect();
  if (r.width < 20 || r.left < 0 || r.right > innerWidth + 1) return `${s} is outside the window (${r.left} to ${r.right})`;
  const hit = document.elementFromPoint(r.left + r.width / 2, Math.min(r.top + r.height / 2, innerHeight - 2));
  return hit && (e.contains(hit) || hit.contains(e)) ? "" : `${s} is under ${hit?.className}`;
}, sel);

const browser = await puppeteer.launch({ executablePath: chrome, headless: true, userDataDir: join(ROOT, "chrome"), args: ["--force-color-profile=srgb", "--hide-scrollbars", "--no-first-run"] });
try {
  const page = await browser.newPage();
  await page.setViewport({ width: 1440, height: 900 });

  // 1. Program code for omp in the project.
  await page.goto(await engine("project", REPO), { waitUntil: "domcontentloaded" });
  await firstRun(page);
  const NOTE = ".toast.warn";
  await page.waitForFunction((s) => [...document.querySelectorAll(s)].some((t) => t.textContent.includes("Not used in LUCID")), { timeout: 20_000 }, NOTE).catch(() => {});
  const note = await page.evaluate((s) => [...document.querySelectorAll(s)].find((t) => t.textContent.includes("Not used in LUCID"))?.textContent ?? "", NOTE);
  check(["house-style.ts", "release-notes", "ticket.ts", "In omp itself they work as before"].every((x) => note.includes(x)) && !note.includes("standup"), "the note names the three program files, not the text command, and says they work in omp");
  for (const [t, width, height] of VIEWS) {
    await page.setViewport({ width, height }); await theme(page, t); await Bun.sleep(400);
    const covered = await onTop(page, NOTE);
    check(covered === "", `note on top, ${t} ${width}: ${covered || "yes"}`);
    await shot(page, `note-${t}-${width}`);
  }
  await page.setViewport({ width: 1440, height: 900 }); await Bun.sleep(300);
  for (const b of await page.$$(`${NOTE} button`)) if ((await b.evaluate((n) => n.textContent.trim())) === "Show the list") { await b.click(); break; }
  await page.waitForSelector("#leftOut", { timeout: 15_000 }).catch(() => {});
  const rows = await page.$$eval("#leftOut .leftout-row", (r) => r.map((x) => x.textContent.trim()));
  check(rows.length === 3, `the Skills view lists them: ${rows.map((r) => r).join(", ")}`);
  for (const [t, width, height] of VIEWS) {
    await page.setViewport({ width, height }); await theme(page, t);
    await page.evaluate(() => document.querySelector("#leftOut")?.scrollIntoView({ block: "end" })); await Bun.sleep(400);
    const boxes = await page.evaluate(auditBoxes, "#leftOut", MIN_GAP);
    const wrapped = await page.$$eval("#leftOut .leftout-path, #leftOut .leftout-name", (n) => n.filter((x) => x.getClientRects().length > 1 || x.getBoundingClientRect().height > 24).length);
    const covered = await onTop(page, "#leftOut .leftout-row");
    check(boxes.length === 0 && wrapped === 0 && covered === "", `list layout, ${t} ${width}: ${[...boxes, wrapped ? `${wrapped} paths wrap` : "", covered].filter(Boolean).join("; ") || "clean"}`);
    await shot(page, `list-${t}-${width}`);
  }
  await page.setViewport({ width: 1440, height: 900 });
  await page.reload({ waitUntil: "domcontentloaded" }); await Bun.sleep(5000);
  check(!(await page.evaluate(() => [...document.querySelectorAll(".toast")].some((t) => t.textContent.includes("Not used in LUCID")))), "a reload does not repeat the note");

  /** Open the engine's page, answer the note about the project files as a user does, and send a prompt: the card's text. */
  const ask = async (url) => {
    await page.setViewport({ width: 1440, height: 900 });
    await page.goto(url, { waitUntil: "domcontentloaded" });
    await firstRun(page);
    await page.waitForSelector(NOTE, { timeout: 20_000 });
    await Bun.sleep(600); // the note slides in
    for (const b of await page.$$(`${NOTE} button`)) if ((await b.evaluate((n) => n.textContent.trim())) === "OK") { await b.click(); break; }
    await page.click("#input"); await page.keyboard.type("What does this project do?"); await page.keyboard.press("Enter");
    await page.waitForSelector("[data-start-refused]", { timeout: 90_000 }).catch(() => {});
    return page.evaluate(() => document.querySelector("[data-start-refused]")?.textContent ?? "");
  };

  // 2. An install without the check-in extension.
  const card = await ask(await engine("damaged", damaged("damaged", "checkin_extension.ts")));
  check(card.includes("checkin_extension") && /repair|reinstall/i.test(card), `the chat says why the agent did not start: "${card}"`);
  await Bun.sleep(1500);
  check(await page.evaluate(() => !document.querySelector("#turnReconnect") && !document.body.textContent.includes("turn status unknown")), "the turn has ended: the composer is free again");
  for (const [t, width, height] of VIEWS) {
    await page.setViewport({ width, height }); await theme(page, t);
    await page.evaluate(() => document.querySelector("[data-start-refused]")?.scrollIntoView({ block: "center" })); await Bun.sleep(400);
    const boxes = await page.evaluate(auditBoxes, "[data-start-refused]", MIN_GAP);
    const covered = await onTop(page, "[data-start-refused]");
    check(boxes.length === 0 && covered === "", `card layout, ${t} ${width}: ${[...boxes, covered].filter(Boolean).join("; ") || "clean"}`);
    await shot(page, `card-${t}-${width}`);
  }

  // 3. An install whose session guard reports nothing.
  const silent = await ask(await engine("silent", damaged("silent", "session_guard_extension.ts", "export default () => {};\n")));
  check(silent.includes("session_guard_extension") && /repair|reinstall/i.test(silent), `a session that does not report is not used: "${silent}"`);
} finally {
  await browser.close();
  for (const e of engines) { e.kill(); await e.exited; }
  rmSync(ROOT, { recursive: true, force: true });
}
if (fails.length) { console.error(`P-GATE.2 FAILED: ${fails.length} problems.`); process.exit(1); }
console.log("P-GATE.2 passed.");
process.exit(0);
