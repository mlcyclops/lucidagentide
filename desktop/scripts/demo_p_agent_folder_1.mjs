// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_agent_folder_1.mjs
//
// P-AGENT.FOLDER1 (ADR-0806): real-UI proof of "Change folder" on the right rail's Agent module, driven with real mouse
// and keyboard input against an isolated QA engine, in a wide (1600x1000) and a narrow (1100x800) window:
//   1. clicking an Agent's box opens its module; "Change folder" is topmost and turns the module into the form:
//      Point at / Copy / Move, the folder field, Choose a folder, the "update paths" box, Back and the go button; every
//      control is topmost at its center and the form passes auditBoxes;
//   2. a copy into a folder that has files is refused with the reason, and nothing is written;
//   3. (wide) Copy: the copy lands next to the original, its AGENTS.md and skill name the copy while the original's
//      still name the original, README.md is untouched, and the rail shows both Agents;
//      then Move on the copy: the confirm replaces the go row, Move removes the old folder, the files are repointed
//      to the new folder, the Agent's box now holds the new path, its schedule follows it in the engine without the old
//      folder's lane id, and the engine lists no change still running;
//   4. (narrow) Point at a folder made by hand: its CLAUDE.md is repointed, the original folder is left as it is, and
//      the Agent's box now holds the chosen folder.
// Every folder, Agent and job it makes is removed at the end.
//
// Setup (never a user's session): bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7811, the QA page open in a browser
// with remote debugging, past the first-run gates.
// Run: LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7811/ node desktop/scripts/demo_p_agent_folder_1.mjs

import { existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { auditBoxes, MIN_GAP } from "./demo_p_spacing_1.mjs";

const SIZES = [{ name: "wide", width: 1600, height: 1000 }, { name: "narrow", width: 1100, height: 800 }];
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const norm = (p) => { const s = String(p).trim().replace(/[\\/]+/g, "/"); return (s.length > 1 ? s.replace(/\/$/, "") : s).toLowerCase(); };
const fwd = (p) => String(p).replace(/\\/g, "/");
const put = (root, rel, text) => { const abs = join(root, ...rel.split("/")); mkdirSync(join(abs, ".."), { recursive: true }); writeFileSync(abs, text); };
const read = (root, rel) => readFileSync(join(root, ...rel.split("/")), "utf8");

export async function verifyAgentFolder(page) {
  const port = new URL(page.url()).port;
  const fleet = JSON.parse(readFileSync(join(process.env.LUCID_DEMO_QA_ROOT ?? join(tmpdir(), `lucid-qa-fleet-${port}`), "fleet.json"), "utf8"));
  const token = await page.$eval('meta[name="lucid-token"]', (m) => m.content);
  const api = (path, body) => page.evaluate(async (p, b, t) => {
    const r = await fetch(p, { method: b ? "POST" : "GET", headers: { "content-type": "application/json", "x-lucid-token": t }, ...(b ? { body: JSON.stringify(b) } : {}) });
    const j = await r.json();
    return j?.data ?? j;
  }, path, body ?? null, token);
  const until = async (read_, what, ms = 20_000, every = 200) => {
    for (const end = Date.now() + ms; ; await pause(every)) {
      const v = await read_();
      if (v) return v;
      assert(Date.now() < end, what);
    }
  };
  const center = (sel) => page.evaluate((s) => {
    const n = document.querySelector(s);
    if (!n) return null;
    const r = n.getBoundingClientRect();
    if (r.width === 0) return null;
    const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2);
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, top: !!at && (at === n || n.contains(at)) };
  }, sel);
  const dismissToasts = () => page.evaluate(() => document.querySelectorAll("#toasts .toast .h button").forEach((b) => b.click()));
  const clickReal = async (sel, what) => {
    let c = await until(() => center(sel), `${what}: not on screen (${sel})`, 8000);
    if (!c.top) { await dismissToasts(); await pause(400); c = await center(sel); }
    assert(c?.top, `${what}: covered at its center (${sel})`);
    await page.mouse.click(c.x, c.y);
    await pause(250);
  };
  const typeInto = async (sel, text, what) => {
    await clickReal(sel, what);
    await page.$eval(sel, (n) => n.select());
    await page.keyboard.type(text);
  };
  const tileSel = (path) => `.agr-list .agr-tile[data-agent="${norm(path)}"]`;
  const msg = () => page.$eval(".agr-pop.show [data-ap-msg]", (n) => (n.hidden ? null : { text: n.textContent, ok: n.classList.contains("ok") })).catch(() => null);

  const agents = join(fleet.root ?? join(fleet.workspace, "..", ".."), "workspace", "agents");
  const alpha = join(agents, "fold-alpha");
  const made = [alpha];
  const seed = () => {
    rmSync(alpha, { recursive: true, force: true });
    put(alpha, "AGENTS.md", `# Fold Alpha\nWork only in ${fwd(alpha)}.\nScripts live in ${alpha}\\scripts.\n`);
    put(alpha, ".agents/skills/ship/SKILL.md", `---\nname: ship\n---\nRun node ${fwd(alpha)}/scripts/ship.mjs\n`);
    put(alpha, "README.md", `Checked out at ${fwd(alpha)}`);
  };
  const cdp = await page.target().createCDPSession();
  const results = [];
  const jobs = [];
  try {
    seed();
    await page.evaluate((d) => { localStorage.setItem("lucid.agents.v1", JSON.stringify(d)); localStorage.setItem("lucid.rail.view", "agents"); localStorage.setItem("lucid.perfMode", "full"); },
      { v: 1, agents: [{ id: norm(alpha), path: alpha, name: "Fold Alpha", theme: "glacier", hue: 200, saved: true }], hidden: [], manual: false, main: null });
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { visible: true, timeout: 60_000 });
    for (const size of SIZES) {
      const label = size.name;
      await cdp.send("Emulation.setDeviceMetricsOverride", { width: size.width, height: size.height, deviceScaleFactor: 0, mobile: false });
      await pause(700);
      await page.keyboard.press("Escape");
      // 1. the module and the form
      await clickReal(tileSel(alpha), `${label}: the Agent's box`);
      await clickReal('.agr-pop.show [data-act="folder"]', `${label}: Change folder`);
      await until(() => page.$(".agr-pop.show .agr-fold"), `${label}: the Change folder form did not open`, 5000);
      await dismissToasts();
      await pause(400);
      for (const sel of ['[data-fold-mode="point"]', '[data-fold-mode="copy"]', '[data-fold-mode="move"]', "[data-fold-to]", '[data-act="fold-pick"]', "[data-fold-rewrite]", '[data-act="fold-back"]', '[data-act="fold-go"]']) {
        const c = await center(`.agr-pop.show ${sel}`);
        assert(c?.top, `${label}: ${sel} is not topmost in the form`);
      }
      const boxes = await page.evaluate(auditBoxes, ".agr-pop.show", MIN_GAP);
      assert(boxes.length === 0, `${label}: auditBoxes on the Change folder form:\n${boxes.join("\n")}`);
      // 2. a copy into a folder that has files is refused
      const full = join(agents, `fold-full-${label}`);
      made.push(full);
      put(full, "keep.txt", "mine");
      await clickReal('.agr-pop.show [data-fold-mode="copy"]', `${label}: Copy`);
      await typeInto(".agr-pop.show [data-fold-to]", full, `${label}: the folder field`);
      await clickReal('.agr-pop.show [data-act="fold-go"]', `${label}: Copy (refused)`);
      const refused = await until(async () => { const m = await msg(); return m && !m.ok && /already has files/.test(m.text) ? m : null; }, `${label}: no refusal for a folder with files`, 8000);
      assert(read(full, "keep.txt") === "mine" && !existsSync(join(full, "AGENTS.md")), `${label}: the refused copy wrote into the folder`);
      const entry = { size: label, refused: refused.text };

      if (label === "wide") {
        // 3a. Copy
        const copy = join(agents, "fold-alpha-copy");
        made.push(copy);
        await typeInto(".agr-pop.show [data-fold-to]", copy, `${label}: the folder field`);
        await clickReal('.agr-pop.show [data-act="fold-go"]', `${label}: Copy`);
        await until(() => page.$(tileSel(copy)), `${label}: the copy's Agent did not appear on the rail`, 15_000);
        const copied = await until(async () => { const m = await msg(); return m?.ok && /^Copied/.test(m.text) ? m : null; }, `${label}: no "Copied" result on the copy's module`, 8000);
        assert(read(copy, "AGENTS.md").includes(`Work only in ${fwd(copy)}.`) && read(copy, "AGENTS.md").includes(`${copy}\\scripts`), `${label}: the copy's AGENTS.md does not name the copy`);
        assert(read(copy, ".agents/skills/ship/SKILL.md").includes(`${fwd(copy)}/scripts/ship.mjs`), `${label}: the copy's skill does not name the copy`);
        assert(read(alpha, "AGENTS.md").includes(`Work only in ${fwd(alpha)}.`), `${label}: the original's AGENTS.md changed`);
        assert(read(copy, "README.md") === `Checked out at ${fwd(alpha)}`, `${label}: README.md was edited`);
        assert(await page.$(tileSel(alpha)), `${label}: the original Agent left the rail after a copy`);
        entry.copy = copied.text;
        // 3b. Move the copy (with a schedule that must follow it)
        const job = await api("/api/jobs", { name: "fold demo", prompt: "noop", target: { name: "Fold Alpha copy", cwd: copy, laneId: "lane-in-old-folder" }, cron: "0 9 * * 1", armed: false });
        jobs.push(job.id);
        const moved = join(agents, "moved", "fold-alpha");
        made.push(join(agents, "moved"));
        await page.keyboard.press("Escape");
        await clickReal(tileSel(copy), `${label}: the copy's box`);
        await clickReal('.agr-pop.show [data-act="folder"]', `${label}: Change folder (copy)`);
        await clickReal('.agr-pop.show [data-fold-mode="move"]', `${label}: Move`);
        await typeInto(".agr-pop.show [data-fold-to]", moved, `${label}: the folder field (move)`);
        await clickReal('.agr-pop.show [data-act="fold-go"]', `${label}: Move`);
        await clickReal('.agr-pop.show [data-act="fold-yes"]', `${label}: the move's confirm`);
        await until(() => page.$(tileSel(moved)), `${label}: the moved Agent's box did not appear`, 15_000);
        const movedMsg = await until(async () => { const m = await msg(); return m?.ok && /^Moved/.test(m.text) ? m : null; }, `${label}: no "Moved" result`, 8000);
        assert(!existsSync(copy), `${label}: the old folder is still there after the move`);
        assert(!(await page.$(tileSel(copy))), `${label}: the old folder's Agent is still on the rail`);
        assert(read(moved, "AGENTS.md").includes(`Work only in ${fwd(moved)}.`), `${label}: the moved AGENTS.md does not name the new folder`);
        const pathShown = await page.$eval(".agr-pop.show .agr-ph-path", (n) => n.textContent);
        assert(norm(pathShown) === norm(moved), `${label}: the module shows ${pathShown}, not the new folder`);
        const after = ((await api("/api/jobs"))?.jobs ?? []).find((j) => j.id === job.id);
        assert(after && norm(after.target.cwd) === norm(moved), `${label}: the schedule did not follow the move (${after?.target?.cwd})`);
        assert(!after.target.laneId, `${label}: the schedule still names the old folder's lane (${after.target.laneId})`);
        const running = await api("/api/agents/folder/progress");
        assert(Array.isArray(running) && running.length === 0, `${label}: a finished change is still listed as running`);
        entry.move = movedMsg.text;
      } else {
        // 4. Point at a folder made by hand
        const hand = join(agents, "fold-alpha-by-hand");
        made.push(hand);
        put(hand, "CLAUDE.md", `Context: ${fwd(alpha)}/docs`);
        await clickReal('.agr-pop.show [data-fold-mode="point"]', `${label}: Point at`);
        await typeInto(".agr-pop.show [data-fold-to]", hand, `${label}: the folder field (point)`);
        await page.keyboard.press("Enter");
        await until(() => page.$(tileSel(hand)), `${label}: the Agent's box did not move to the chosen folder`, 15_000);
        const pointed = await until(async () => { const m = await msg(); return m?.ok && /now uses this folder/.test(m.text) ? m : null; }, `${label}: no result after Point at`, 8000);
        assert(read(hand, "CLAUDE.md") === `Context: ${fwd(hand)}/docs`, `${label}: the chosen folder's CLAUDE.md was not repointed`);
        assert(existsSync(join(alpha, "AGENTS.md")), `${label}: Point at touched the original folder`);
        assert(!(await page.$(tileSel(alpha))), `${label}: the old folder is still an Agent after Point at`);
        entry.point = pointed.text;
      }
      results.push(entry);
      await page.keyboard.press("Escape");
    }
  } finally {
    for (const id of jobs) await api("/api/jobs/delete", { id }).catch(() => {});
    for (const p of made) rmSync(p, { recursive: true, force: true });
    await page.evaluate(() => localStorage.removeItem("lucid.agents.v1")).catch(() => {});
    await cdp.send("Emulation.clearDeviceMetricsOverride").catch(() => {});
    await cdp.detach().catch(() => {});
  }
  return results;
}

if (import.meta.main || (typeof process !== "undefined" && process.argv[1]?.endsWith("demo_p_agent_folder_1.mjs"))) {
  const endpoint = process.env.LUCID_DEMO_CDP_URL;
  const browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  const url = process.env.LUCID_DEMO_URL;
  if ((!endpoint && !browserURL) || !url) throw new Error("Set LUCID_DEMO_CDP_URL (or LUCID_DEMO_BROWSER_URL) and LUCID_DEMO_URL.");
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 180_000 });
  try {
    const page = (await browser.pages()).find((p) => p.url().startsWith(url));
    if (!page) throw new Error(`No page at ${url}`);
    console.log(JSON.stringify(await verifyAgentFolder(page), null, 2));
    console.log("P-AGENT.FOLDER1 passed: an Agent's module changes its folder: a copy lands as a new Agent with its own paths, a move removes the old folder and carries the Agent, its paths and its schedule, Point at adopts a folder made by hand, and a folder with files is refused, wide and narrow.");
  } finally { await browser.disconnect(); }
}
