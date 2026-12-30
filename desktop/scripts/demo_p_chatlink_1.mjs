// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_chatlink_1.mjs
//
// P-CHATLINK.1 (ADR-0869): a link to a workspace file in an answer opens that file in the app. Against an isolated QA
// engine (scripted agent) it asks for an answer with links and clicks them with the real mouse, wide and dark, then
// narrow and light:
//   1. a document opens in Preview, source opens in the editor with the file's text, and the page stays where it is;
//   2. a file that is gone and one outside the workspace open nothing and say why;
//   3. with unsaved text in the editor a click says so and keeps the text;
//   4. a web address still goes the way of the OS browser, and never through the file route;
//   5. an agent's answer in the composer opens the agent's own copy, not Main's;
//   6. no page error.
//
// Run (QA engine: bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7843, and Edge or Chrome with a CDP port):
//   LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> LUCID_DEMO_URL=http://127.0.0.1:7843/ node desktop/scripts/demo_p_chatlink_1.mjs
// LUCID_DEMO_SHOTS=<folder> keeps a picture of each step.

import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import { auditBoxes } from "./demo_p_spacing_1.mjs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (c, m) => { if (!c) throw new Error(m); };
const slash = (p) => String(p ?? "").replaceAll("\\", "/").toLowerCase();

async function until(fn, what, ms = 30_000) {
  for (const end = Date.now() + ms; ;) {
    const v = await fn();
    if (v) return v;
    assert(Date.now() < end, `not reached: ${what}`);
    await pause(150);
  }
}

export async function verifyChatLinks(page, base, shots) {
  const token = /<meta name="lucid-token" content="([^"]+)"/.exec(await (await fetch(base)).text())?.[1];
  assert(token, "no lucid-token meta on the engine page");
  const api = async (path, body) => {
    const r = await fetch(new URL(path, base), { method: body === undefined ? "GET" : "POST", headers: { "x-lucid-token": token, "content-type": "application/json" }, ...(body === undefined ? {} : { body: JSON.stringify(body) }) });
    const j = await r.json().catch(() => null);
    return j?.data ?? j;
  };
  const { workspace, root } = JSON.parse(readFileSync(join(tmpdir(), `lucid-qa-fleet-${new URL(base).port}`, "fleet.json"), "utf8"));
  const project = join(root, "home", "project"); // the editor opens files of the home folder only (desktop/editor.ts)
  cpSync(workspace, project, { recursive: true, filter: (src) => src !== join(workspace, ".git") });
  const movie = join(project, "cut.mp4");
  execFileSync("ffmpeg", ["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=320x180:rate=12:duration=3", "-c:v", "libx264", "-preset", "ultrafast", movie]);
  const exported = join(root, "home", "city film.mp4");
  cpSync(movie, exported);
  await api("/api/workspace", { path: project });
  const other = join(root, "home", "agent-folder"); // the agent's own copy says something else
  mkdirSync(join(other, "src"), { recursive: true });
  writeFileSync(join(other, "src", "server.ts"), "// the agent's own server\n");
  const errors = [], asked = [], web = [];
  let streams = 0;
  page.on("pageerror", (e) => errors.push(String(e?.message ?? e)));
  page.on("request", (r) => {
    if (new URL(r.url()).pathname === "/api/chat/media") streams++;
    if (r.url().endsWith("/api/chat/file-link")) asked.push(JSON.parse(r.postData() ?? "{}"));
    if (/open-external|open-url|auth\/open/.test(r.url())) web.push(r.postData() ?? "");
  });
  const shot = async (name) => { if (shots) await page.screenshot({ path: join(shots, `${name}.png`) }); };
  await page.evaluateOnNewDocument(() => { window.__opened = []; window.open = (u) => { window.__opened.push(String(u)); return null; }; });
  await page.setViewport({ width: 1500, height: 950 });
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#input", { timeout: 30_000 });

  const at = (sel, text) => page.evaluate((q, t) => {
    const all = [...document.querySelectorAll(q)].filter((n) => n.getBoundingClientRect().width > 0 && (!t || n.textContent.trim() === t));
    const n = all.at(-1);
    if (!n) return null;
    n.scrollIntoView({ block: "center" });
    const r = n.getClientRects()[0];
    const x = r.left + r.width / 2, y = r.top + r.height / 2;
    const hit = document.elementFromPoint(x, y);
    return { x, y, top: !!hit && n.contains(hit) };
  }, sel, text);
  const click = async (sel, text) => { const p = await at(sel, text); if (p) await page.mouse.click(p.x, p.y); return !!p; };
  const onboarding = "#roleGateSkip, #emailGateSkip, #govGate [data-gov=no], #provChoice [data-prov=later], .coach-card [data-coach-skip]";
  await pause(1500);
  for (let quiet = 0, tries = 0; quiet < 24; await pause(350)) { // the work e-mail question comes some seconds late
    assert(++tries < 60, "a first-run question does not close");
    quiet = await click(`${onboarding}, #toasts .toast .h button`) ? 0 : quiet + 1;
  }
  const seen = () => page.evaluate(() => ({
    preview: document.querySelector("#prevPath")?.getBoundingClientRect().width > 0 ? document.querySelector("#prevPath").value : "",
    ide: document.querySelector("#idePanel, .ide-panel")?.classList.contains("open") === true,
    code: window.monaco?.editor.getEditors()[0]?.getValue() ?? "",
    toasts: [...document.querySelectorAll("#toasts .toast")].map((t) => t.textContent.trim()).join(" | "),
    where: location.href, opened: window.__opened,
  }));
  const LINK = "#thread .msg .text a";
  const link = async (text) => {
    let p = await at(LINK, text);
    assert(p, `no link "${text}" in the answer`);
    for (let was = null; !was || was.x !== p.x || was.y !== p.y;) { was = p; await pause(250); p = await at(LINK, text); } // a panel slides in
    if (!p.top && await click(onboarding)) {
      await until(async () => {
        if ((await at(LINK, text))?.top) return true;
        await click(onboarding);
        return false;
      }, "late first-run questions close");
      p = await at(LINK, text);
    }
    assert(p.top, `the link "${text}" is covered`);
    await page.mouse.click(p.x, p.y);
  };
  const ask = async () => {
    const before = await page.evaluate((q) => document.querySelectorAll(q).length, LINK);
    await until(async () => {
      const p = await at("#input");
      if (!p?.top) return false;
      await page.mouse.click(p.x, p.y);
      return page.evaluate(() => document.activeElement?.id === "input");
    }, "composer focus after resize");
    await page.keyboard.type("[script file-links]");
    await page.keyboard.press("Enter");
    await until(() => page.evaluate((q, n) => document.querySelectorAll(q).length >= n + 9, LINK, before), "the answer with its links", 60_000);
    await pause(800);
  };
  const quiet = () => page.evaluate(() => document.querySelectorAll("#toasts .toast").forEach((t) => t.remove()));

  for (const [look, theme, size] of [["wide-dark", "lucid-dark", { width: 1500, height: 950 }], ["narrow-light", "lucid-light", { width: 1000, height: 720 }]]) {
    await page.setViewport(size);
    await page.evaluate((t) => document.documentElement.setAttribute("data-theme", t), theme);
    await ask();
    const action = async (selector, label) => {
      await until(async () => (await at(selector, label))?.top, `uncovered ${label}`);
      await pause(350);
      const p = await at(selector, label);
      assert(p?.top, `${label} is covered`);
      await page.mouse.click(p.x, p.y);
    };
    const playing = async (title) => {
      await until(() => page.evaluate((name) => {
        const v = document.querySelector(".chat-media video");
        return document.querySelector("#chatMediaTitle")?.textContent === name && v?.videoWidth === 320 && v.currentTime > 0;
      }, title), `decoded frames of ${title}`, 8000);
      const issues = await page.evaluate(auditBoxes, ".chat-media", 4);
      assert(!issues.length, issues.join(" | "));
      await shot(`${look}-${title}`);
      await action(".chat-media button", "Close");
      await until(() => page.evaluate(() => !document.querySelector(".chat-media")), "player closes");
    };
    await link("the local cut");
    await playing("cut.mp4");
    const before = streams;
    for (const label of ["Cancel", "Play once"]) {
      await link("the exported film");
      await until(async () => slash((await seen()).toasts).includes(slash(exported)), "outside file named before playback", 5000);
      assert(streams === before, "read outside the workspace before approval");
      const issues = await page.evaluate(auditBoxes, "#toasts .toast .acts", 4);
      assert(!issues.length, issues.join(" | "));
      await action("#toasts .toast .acts button", label);
      await until(async () => !slash((await seen()).toasts).includes(slash(exported)), "confirmation closes");
    }
    await playing("city film.mp4");
    await link("the controls");
    await until(async () => slash((await seen()).preview).endsWith("docs/compliance/soc2-controls.md"), "the document in Preview");
    await shot(`${look}-1-preview`);
    await link("the server");
    await until(async () => { const s = await seen(); return s.ide && s.code.includes("Bun.serve"); }, "the source in the editor", 60_000);
    await shot(`${look}-2-editor`);

    const { code } = await seen();
    assert(await click("#ideEdit"), "no Edit button");
    await pause(300);
    await page.keyboard.type("// mine ");
    await pause(400);
    await quiet();
    await link("the policy");
    await until(async () => (await seen()).toasts.includes("Save or discard your editor changes first"), "the note about unsaved text");
    assert((await seen()).code.includes("// mine "), "the unsaved text is gone");
    await shot(`${look}-3-unsaved`);
    await page.evaluate((was) => window.monaco.editor.getEditors()[0].setValue(was), code); // the edit is taken back
    await click("#ideClose");
    await until(async () => !(await seen()).ide, "the editor closes");

    for (const [text, why] of [["A gone file", "File not found"], ["one outside", "inside this chat's workspace"]]) {
      await quiet();
      const was = await seen();
      await link(text);
      await until(async () => (await seen()).toasts.includes(why), `why "${text}" does not open`);
      const now = await seen();
      assert(!now.ide && now.preview === was.preview, `"${text}" opened something`);
    }
    await shot(`${look}-4-refused`);
    const files = asked.length;
    await quiet();
    await link("on the web");
    await pause(1000);
    assert(asked.length === files, "a web address went through the file route");
    assert((await seen()).where === base, `the page left the app: ${(await seen()).where}`);
  }
  assert(asked.length > 0 && asked.every((a) => a.laneId === undefined), "Main's links must name no agent");

  const id = (await api("/api/fleet/spawn", { cwd: other, name: "agent-a" })).lane.id;
  try {
    await until(async () => (await api("/api/fleet/status")).lanes.find((l) => l.id === id).status === "awaiting-input", "agent-a is ready", 60_000);
    await page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "orbit"));
    await page.reload({ waitUntil: "domcontentloaded" });
    await page.waitForSelector("#input", { timeout: 30_000 });
    await pause(1500);
    assert(await click("#ctFleet"), "no Fleet button");
    await until(() => page.evaluate((lane) => document.querySelector(`.orbit-node[data-lane-id="${lane}"]`)?.getBoundingClientRect().width > 0, id), "agent-a in the Orbit");
    await pause(1300);
    await click(`.orbit-node[data-lane-id="${id}"] .orbit-name`);
    await until(() => page.evaluate(() => (document.querySelector(".composer-target-label")?.textContent ?? "").startsWith("agent-a")), "the composer is on agent-a");
    await pause(700);
    await ask();
    await link("the server");
    await until(async () => (await seen()).code.includes("the agent's own server"), "the agent's own copy in the editor", 60_000);
    assert(asked.at(-1).laneId === id, "the agent's link does not name the agent");
    await shot("agent-editor");
  } finally {
    await api("/api/fleet/remove", { laneId: id }).catch(() => {});
  }
  assert(errors.length === 0, `page errors: ${errors.join(" | ")}`);
  console.log("demo-P-CHATLINK.1: every check passed");
}

if (process.argv[1]?.endsWith("demo_p_chatlink_1.mjs")) {
  const { default: puppeteer } = await import("puppeteer-core");
  const base = process.env.LUCID_DEMO_URL;
  const browser = process.env.LUCID_DEMO_CDP_URL
    ? await puppeteer.connect({ browserWSEndpoint: process.env.LUCID_DEMO_CDP_URL })
    : await puppeteer.connect({ browserURL: process.env.LUCID_DEMO_BROWSER_URL });
  const page = await browser.newPage();
  try { await verifyChatLinks(page, base, process.env.LUCID_DEMO_SHOTS); } catch (e) { if (process.env.LUCID_DEMO_SHOTS) await page.screenshot({ path: join(process.env.LUCID_DEMO_SHOTS, "failed.png") }).catch(() => {}); throw e; } finally { await page.close(); await browser.disconnect(); }
}
