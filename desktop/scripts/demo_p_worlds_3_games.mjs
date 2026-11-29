// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Attach-only real input proof for the ten signed state worlds. Run after filming stops.
// Required: LUCID_DEMO_ISOLATED=1, LUCID_DEMO_URL=http://127.0.0.1:<engine>/?vizDemo=1,
// LUCID_DEMO_BROWSER_URL=http://127.0.0.1:<cdp> (or LUCID_DEMO_CDP_URL=ws://...),
// LUCID_DEMO_WORLDS="<world-new-york-1.0.0.lplugin.zip>;...;<world-washington-1.0.0.lplugin.zip>".
// Optional: LUCID_DEMO_OUT, LUCID_DEMO_GAME_KEYS="georgia,north-carolina" for an explicit partial batch.
// node desktop/scripts/demo_p_worlds_3_games.mjs
// No films, option sweeps, engine mocks, gate bypasses or game-state writes. A dedicated tab is closed on exit.
// Canvas-only games keep their state private. A bounded passive observer records actual fillText calls while
// forwarding the original call, receiver, arguments and result unchanged. Assertions use rendered text, not source.

import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { basename, join, resolve } from "node:path";

const GAMES = {
  "new-york": "crosstown-cab",
  pennsylvania: "keystone-griddle",
  illinois: "river-bridge-tender",
  ohio: "biplane-banner",
  georgia: "peach-pickin",
  "north-carolina": "glider-lift",
  michigan: "motor-town-final-check",
  "new-jersey": "boardwalk-roll",
  virginia: "crab-pots",
  washington: "salmon-run",
};
const ART = ".popover.viz-art-pop";
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const assert = (ok, message) => { if (!ok) throw new Error(message); };
const probe = (page, name) => page.evaluate((n) => window.__vizProbe?.[n]?.(), name);

async function until(read, message, timeout = 15000) {
  const end = Date.now() + timeout;
  let value;
  do {
    value = await read();
    if (value) return value;
    await pause(100);
  } while (Date.now() < end);
  throw new Error(`${message}; last value: ${JSON.stringify(value)}`);
}

// This observes drawing only. Never replace the game HTML, call its functions or edit its state.
function observeCanvasText() {
  const original = CanvasRenderingContext2D.prototype.fillText;
  const events = new Array(1024);
  let count = 0;
  CanvasRenderingContext2D.prototype.fillText = function (...args) {
    const result = Reflect.apply(original, this, args);
    events[count++ % events.length] = { text: String(args[0]), x: Number(args[1]), y: Number(args[2]), at: performance.now() };
    return result;
  };
  Object.defineProperty(window, "__worldsGameDrawing", {
    value: () => {
      const since = performance.now() - 150;
      const latest = new Map();
      for (let i = Math.max(0, count - events.length); i < count; i++) {
        const event = events[i % events.length];
        if (event.at >= since) latest.set(`${event.x}:${event.y}`, event);
      }
      return [...latest.values()].map(({ text, x, y }) => ({ text, x, y }));
    },
  });
}

async function click(scope, selector) {
  await scope.waitForSelector(selector, { visible: true, timeout: 10000 });
  const handle = await scope.$(selector);
  assert(handle, `Missing ${selector}`);
  try { await handle.click(); } finally { await handle.dispose(); }
}

async function closeOverlays(page) {
  // Focus must return to the host before Escape; games can consume keyboard input.
  if (await page.$(`${ART} [data-viz-art-close]`)) await click(page, `${ART} [data-viz-art-close]`);
  for (let i = 0; i < 3; i++) {
    if (!(await page.$(".popover.show, #vizView [data-viz-panel]:not([hidden])"))) break;
    await page.keyboard.press("Escape");
    await pause(250);
  }
  if (!(await page.$("#vizView:not([hidden]) [data-viz-ledger]"))) await click(page, "#ctViz");
}

async function prepare(page, base) {
  await page.setViewport({ width: 1600, height: 938, deviceScaleFactor: 1 });
  await page.goto(base, { waitUntil: "domcontentloaded" });
  await page.waitForSelector("#ctViz", { timeout: 30000 });
  for (let i = 0, quiet = 0; i < 80 && quiet < 6; i++) {
    let hit = false;
    for (const selector of ["#roleGateSkip", "#emailGateSkip", "#govGate [data-gov='no']", "#provChoice [data-prov='later']", "[data-coach-skip]"]) {
      const handle = await page.$(selector);
      if (handle) {
        if (await handle.evaluate((n) => n.getClientRects().length > 0)) { await handle.click(); hit = true; }
        await handle.dispose();
      }
    }
    quiet = hit ? 0 : quiet + 1;
    await pause(200);
  }
  await closeOverlays(page);
  await page.waitForSelector("#vizView [data-viz-worlds]", { visible: true });
}

async function importAndPick(page, key, packagePath) {
  await closeOverlays(page);
  for (const toast of await page.$$("#toasts .toast .h button")) { await toast.click(); await toast.dispose(); }
  await click(page, "#vizView [data-viz-worlds]");
  await page.waitForSelector("[data-viz-worlds-menu]", { visible: true });
  // Same real file input and installed-world probe as verifyWorld, but match this ID rather than the first
  // allowed world. This attach batch deliberately keeps the other installed signed packages intact.
  const input = await page.$("[data-viz-world-file]");
  assert(input, "Worlds import file input is missing");
  const [response] = await Promise.all([
    page.waitForResponse((r) => new URL(r.url()).pathname === "/api/worlds/import" && r.request().method() === "POST", { timeout: 30000 }),
    input.uploadFile(packagePath),
  ]);
  await input.dispose();
  const accepted = await response.json();
  assert(response.ok() && accepted.ok === true && accepted.data?.world?.id === `world-${key}`, `${key} real signed import was rejected: ${JSON.stringify(accepted)}`);
  const world = await until(async () => ((await probe(page, "worlds")) ?? []).find((w) => w.id === `world-${key}` && !w.error && w.access === "allowed"), `Signed ${key} import was not allowed`, 30000);
  for (let i = 0; i < 3; i++) {
    const selector = `[data-viz-world-pick="${world.style}"]`;
    if (!(await page.$(selector))) await click(page, "#vizView [data-viz-worlds]");
    await click(page, selector);
    await pause(1200);
    const label = await page.$eval("#vizView [data-viz-worlds-label]", (n) => n.textContent.trim());
    if (label === world.label) break;
    assert(i < 2, `${key} was not picked: ${label}`);
  }
  await closeOverlays(page);
  const armed = await page.$("#vizView [data-viz-throw][aria-pressed='true']");
  if (armed) { await armed.click(); await armed.dispose(); }
  await click(page, "#vizView [data-viz-fit]");
  await pause(1200);
  return { id: world.id, style: world.style, label: world.label, package: packagePath };
}

async function openSample(page, id) {
  let found = false;
  for (let attempt = 0; attempt < 15 && !found; attempt++) {
    const nodes = ((await probe(page, "nodes")) ?? []).filter((n) => n.kind !== "subagent" && n.box);
    nodes.sort((a, b) => Number(b.kind === "agent") - Number(a.kind === "agent"));
    for (const node of nodes) {
      const top = await page.evaluate((x, y) => !!document.elementFromPoint(x, y)?.closest("#vizView canvas"), node.box.x, node.box.y);
      if (!top) continue;
      await page.mouse.click(node.box.x, node.box.y);
      await pause(350);
      if (await page.$(`#vizView [data-viz-panel]:not([hidden]) [data-viz-game-sample="${id}"]`)) { found = true; break; }
      if (await page.$("#vizView [data-viz-panel]:not([hidden])")) { await page.keyboard.press("Escape"); await pause(200); }
    }
    if (!found) await pause(400);
  }
  assert(found, `No real node panel offered Play sample for ${id}`);
  await click(page, `#vizView [data-viz-panel] [data-viz-game-sample="${id}"]`);
  await page.waitForSelector(`${ART} [data-viz-art]`, { visible: true });
  const gate = await until(async () => {
    const state = await probe(page, "artifact");
    return state?.verdict && state.verdict !== "pending" ? state : null;
  }, `${id} security gate never answered`);
  assert(gate.open && gate.verdict === "pass", `${id} security gate did not pass: ${JSON.stringify(gate)}`);
  await click(page, `${ART} [data-viz-art-play]`);
  return { gate, frame: await gameFrame(page) };
}

async function gameFrame(page) {
  await page.waitForSelector(`${ART} iframe[data-viz-art-frame]`);
  const host = await page.$(`${ART} iframe[data-viz-art-frame]`);
  assert(await host.evaluate((n) => n.getAttribute("sandbox") === "allow-scripts"), "Outer artifact sandbox was weakened");
  const shell = await until(() => host.contentFrame(), "Artifact shell has no Puppeteer frame");
  await host.dispose();
  await shell.waitForSelector("iframe[srcdoc]", { timeout: 10000 });
  const inner = await shell.$("iframe[srcdoc]");
  assert(await inner.evaluate((n) => n.getAttribute("sandbox") === "allow-scripts"), "Inner artifact sandbox was weakened");
  const frame = await until(() => inner.contentFrame(), "Sandbox child has no Puppeteer frame");
  await inner.dispose();
  await frame.waitForSelector("canvas, #queue, .wheel", { visible: true, timeout: 10000 });
  await until(() => frame.evaluate(() => typeof window.__worldsGameDrawing === "function"), "Passive canvas observer is missing");
  await until(async () => (await probe(page, "artifact"))?.playing === true, "Host Play sample did not enter playing state");
  return frame;
}

const drawing = (frame) => frame.evaluate(() => window.__worldsGameDrawing());
const domText = (frame, selector) => frame.$eval(selector, (n) => n.textContent.trim());
async function hasDrawing(frame, pattern) { return (await drawing(frame)).some((line) => pattern.test(line.text)); }
async function renderedNumber(frame, pattern, clock = false) {
  const lines = await drawing(frame);
  for (let i = lines.length - 1; i >= 0; i--) {
    const match = lines[i].text.match(pattern);
    if (match) return clock ? Number(match[1]) * 60 + Number(match[2]) : Number(match[1]);
  }
  return null;
}
async function hold(page, key, ms = 350) {
  await page.keyboard.down(key);
  try { await pause(ms); } finally { await page.keyboard.up(key); }
}
async function canvasPoint(frame, x = 0.5, y = 0.5) {
  const canvas = await frame.$("canvas");
  assert(canvas, "Game canvas missing");
  const box = await canvas.boundingBox();
  await canvas.dispose();
  assert(box && box.width > 100 && box.height > 100, "Game canvas is not on screen");
  return { x: box.x + box.width * x, y: box.y + box.height * y };
}
async function tapCanvas(page, frame, x = 0.5, y = 0.5) {
  const point = await canvasPoint(frame, x, y);
  await page.mouse.click(point.x, point.y);
}
async function dragCanvas(page, frame) {
  const a = await canvasPoint(frame, 0.45, 0.55), b = await canvasPoint(frame, 0.65, 0.55);
  await page.mouse.move(a.x, a.y);
  await page.mouse.down();
  try { await page.mouse.move(b.x, b.y, { steps: 12 }); await pause(200); } finally { await page.mouse.up(); }
}
async function timerAdvances(read, message, direction = -1) {
  const before = await until(async () => { const n = await read(); return n === null ? false : { n }; }, `${message}: missing rendered counter`);
  const after = await until(async () => { const n = await read(); return n !== null && (n - before.n) * direction > 0 ? { n } : false; }, message, 12000);
  return [before.n, after.n];
}

async function pausedTimer(page, frame, read) {
  await page.keyboard.press("p");
  await until(() => hasDrawing(frame, /^PAUSED$/), "P did not render PAUSED");
  await pause(250);
  const before = await read();
  assert(before !== null, "Paused HUD timer missing");
  await pause(1250);
  const after = await read();
  assert(after === before, `Timer advanced while paused: ${before} to ${after}`);
  await page.keyboard.press("p");
  await until(async () => !(await hasDrawing(frame, /^PAUSED$/)), "P did not remove pause overlay");
  const resumed = await timerAdvances(read, "Timer did not resume after P");
  return { before, after, resumed };
}

async function exerciseDom(page, frame, key) {
  if (key === "illinois") {
    const read = () => frame.$eval("#clock", (n) => n.value);
    const active = await timerAdvances(read, "Bridge arrival clock did not run", 1);
    assert(/Arrival \d+\/12:/.test(await domText(frame, "#next")), "Bridge arrival announcement missing");
    await click(frame, "#toggle");
    assert(/^Lower bridge/.test(await domText(frame, "#toggle")), "Mouse did not raise the bridge");
    await tapCanvas(page, frame);
    await page.keyboard.press("Space");
    assert(/^Raise bridge/.test(await domText(frame, "#toggle")), "Space did not lower the bridge");
    await until(async () => /Cleared 0 of [1-9]/.test(await domText(frame, "#status")), "Real bridge arrival did not resolve");
    const resolved = await domText(frame, "#status");
    await click(frame, "#restart");
    assert(/Arrival 1\/12:/.test(await domText(frame, "#next")) && /Cleared 0 of 0/.test(await domText(frame, "#status")), "Bridge restart did not reset shift");
    return { active, resolved, restart: await domText(frame, "#status"), pause: "not exposed; arrival game starts on load" };
  }
  const start = key === "michigan" ? "#restart" : "#start";
  assert(/Start shift/.test(await domText(frame, start)), `${key} did not expose its internal start control`);
  await click(frame, start);
  assert(/Restart shift/.test(await domText(frame, start)), `${key} internal start did not transition`);
  if (key === "michigan") {
    assert(await frame.$(".wheel.active[data-wheel='0']:not([disabled])"), "First wheel was not enabled/highlighted");
    await page.keyboard.press("1");
    assert(await frame.$(".wheel.done[data-wheel='0']") && await frame.$(".wheel.active[data-wheel='3']"), "Keyboard torque did not advance the highlighted wheel");
    await click(frame, "[data-wheel='3']");
    assert(await frame.$(".wheel.active[data-wheel='1']"), "Mouse torque did not advance the wheel sequence");
    const active = await timerAdvances(async () => Number((await domText(frame, "#readout")).match(/Time: ([\d.]+)/)?.[1] ?? NaN), "Assembly shift timer did not run", 1);
    await click(frame, start);
    assert(await frame.$(".wheel.active[data-wheel='0']") && !(await frame.$(".wheel.done")), "Assembly restart did not reset wheel progress");
    return { active, restart: await domText(frame, "#readout"), pause: "not exposed" };
  }
  const read = async () => Number((await domText(frame, "#hud")).match(/(?:\| )(\d+)s/)?.[1] ?? NaN);
  const active = await timerAdvances(read, `${key} shift countdown did not run`);
  if (key === "pennsylvania") {
    const serve = async (keyboard) => {
      const food = await domText(frame, "#queue .order:first-child strong");
      const index = ["Soft pretzel", "Cheesesteak", "Whoopie pie"].indexOf(food);
      assert(index >= 0, `Unknown real order ${food}`);
      if (keyboard) await page.keyboard.press(String(index + 1));
      else await click(frame, `[data-food="${index}"]`);
    };
    assert(await frame.$$eval("#queue .order", (nodes) => nodes.length === 3), "Griddle did not create the live order queue");
    await serve(true);
    assert(/\| 1 served \|/.test(await domText(frame, "#hud")), "Keyboard did not serve the real first order");
    await serve(false);
    assert(/\| 2 served \|/.test(await domText(frame, "#hud")), "Mouse did not serve the real next order");
    const played = await domText(frame, "#hud");
    await click(frame, start);
    assert(/^\$0 \| 0 served \| 0 walked off/.test(await domText(frame, "#hud")), "Griddle restart did not reset score/orders");
    return { active, played, restart: await domText(frame, "#hud"), pause: "not exposed" };
  }
  await until(async () => !(await hasDrawing(frame, /^Ready for the avenue\?$/)), "Cab start menu remained over gameplay");
  // The source draws the yellow cab body at (90 + lane * 120, 445). Read real rendered pixels,
  // not the private lane variable, so the keyboard and touch-button steering have observable proof.
  const cabLane = () => frame.$eval("canvas", (canvas) => {
    const g = canvas.getContext("2d");
    return [90, 210, 330].findIndex((x) => {
      const pixel = g.getImageData(x, 445, 1, 1).data;
      return pixel[0] === 245 && pixel[1] === 197 && pixel[2] === 24;
    });
  });
  await tapCanvas(page, frame);
  await page.keyboard.press("ArrowLeft");
  await until(async () => (await cabLane()) === 0, "ArrowLeft did not move the drawn cab to the left lane");
  await click(frame, "#right");
  await until(async () => (await cabLane()) === 1, "Right button did not move the drawn cab to the center lane");
  const played = await domText(frame, "#hud");
  await click(frame, start);
  assert(/^Fares 0 \| \$0 \| 60s \| Available$/.test(await domText(frame, "#hud")), "Cab restart did not reset fare/time state");
  return { active, played, restart: await domText(frame, "#hud"), pause: "not exposed", inputs: ["ArrowLeft", "Right button"] };
}

async function exerciseCanvas(page, frame, key) {
  const configs = {
    georgia: { title: /Click or press Space to start picking/, timer: /^(\d+)s$/, initial: 45 },
    "north-carolina": { title: /Click or press Space to launch/, timer: /^(\d+):(\d\d)$/, initial: 90, clock: true },
    ohio: { title: /Press any key or tap to take off/, timer: /^(\d+):(\d\d)$/, initial: 60, clock: true },
    virginia: { title: /^Start \(Space\)$/, timer: /^Time (\d+)$/, initial: 90 },
    washington: { timer: /^(\d+) m$/, initial: 0, direction: 1 },
    "new-jersey": { title: /Click or press Space to play/ },
  };
  const config = configs[key];
  if (config.title) await until(() => hasDrawing(frame, config.title), `${key} internal title was not rendered`);
  // Washington starts swimming on load. R is the actual exposed restart/start action, not a synthetic state write.
  if (key === "washington") { await tapCanvas(page, frame); await page.keyboard.press("r"); }
  else await tapCanvas(page, frame);
  if (config.title) await until(async () => !(await hasDrawing(frame, config.title)), `${key} title remained after real click`);
  if (key === "new-jersey") {
    assert(await hasDrawing(frame, /^POWER$/), "Boardwalk internal start did not expose aiming/power HUD");
    await hold(page, "ArrowRight", 160);
    await hold(page, "Space", 600);
    await until(() => hasDrawing(frame, /^2\/9$/), "Real keyboard charge/release did not complete ball one", 10000);
    const point = await canvasPoint(frame, 0.48, 0.65);
    await page.mouse.move(point.x, point.y);
    await page.mouse.down();
    try { await pause(600); } finally { await page.mouse.up(); }
    await until(() => hasDrawing(frame, /^3\/9$/), "Real mouse charge/release did not complete ball two", 10000);
    await page.keyboard.press("r");
    await until(() => hasDrawing(frame, /^1\/9$/), "Boardwalk R did not reset the ball counter");
    assert(!(await hasDrawing(frame, config.title)) && await hasDrawing(frame, /^POWER$/), "Boardwalk restart did not return to playable aim mode");
    return { ballsAfterKeyboard: "2/9", ballsAfterMouse: "3/9", restarted: "1/9", pause: "not exposed" };
  }
  const read = () => renderedNumber(frame, config.timer, config.clock);
  const active = await timerAdvances(read, `${key} rendered gameplay counter did not advance`, config.direction ?? -1);
  await hold(page, key === "ohio" || key === "north-carolina" ? "ArrowUp" : "ArrowRight", 300);
  if (key === "ohio" || key === "north-carolina") {
    const point = await canvasPoint(frame, 0.55, 0.45);
    await page.mouse.move(point.x, point.y);
    await page.mouse.down();
    try { await pause(250); } finally { await page.mouse.up(); }
  } else await dragCanvas(page, frame);
  let action;
  if (key === "washington") {
    await page.keyboard.press("Space");
    await until(async () => !(await hasDrawing(frame, /^Steer with arrows, A\/D or drag\./)), "Salmon leap input did not dismiss the gameplay hint");
    action = "Space leaped and dismissed the steering hint";
    assert(/Salmon Run started/.test(await domText(frame, "#live")), "Salmon start announcement missing");
  } else if (key === "virginia") {
    await page.keyboard.press("Space");
    await until(async () => (await hasDrawing(frame, /^No buoy here$/)) || /Hauled /.test(await domText(frame, "#live")), "Crab Space did not attempt a real haul", 10000);
    action = await domText(frame, "#live");
  }
  const pauseProof = key === "georgia" || key === "north-carolina" ? await pausedTimer(page, frame, read) : "not exposed";
  // Ensure a whole second has elapsed before comparing reset values, even on a fast attached browser.
  const spent = await until(async () => { const n = await read(); return n !== null && (config.direction === 1 ? n >= 2 : n <= config.initial - 2) ? { n } : false; }, `${key} did not reach a noninitial gameplay counter`);
  await page.keyboard.press("r");
  const restarted = await until(async () => {
    const n = await read();
    return n !== null && (config.direction === 1 ? n < spent.n : n > spent.n) ? { n } : false;
  }, `${key} R did not reset the rendered gameplay counter`);
  if (config.title) assert(!(await hasDrawing(frame, config.title)), `${key} R returned to title instead of gameplay`);
  const afterRestart = await timerAdvances(read, `${key} did not continue playing after restart`, config.direction ?? -1);
  return { active, action, pause: pauseProof, beforeRestart: spent.n, restarted: restarted.n, afterRestart };
}

export async function verifyWorlds3Games(page, packages, keys, base, out) {
  mkdirSync(out, { recursive: true });
  const errors = [], results = [];
  const onPageError = (error) => errors.push({ type: "page/frame", message: String(error?.stack ?? error) });
  const onCrash = (error) => errors.push({ type: "crash", message: String(error) });
  const onConsole = (message) => { if (message.type() === "error") errors.push({ type: "console", message: message.text() }); };
  page.on("pageerror", onPageError);
  page.on("error", onCrash);
  page.on("console", onConsole);
  const observer = await page.evaluateOnNewDocument(observeCanvasText);
  const report = { url: base, keys, results, errors, passed: false };
  let current = "startup";
  try {
    await prepare(page, base);
    for (const key of keys) {
      current = key;
      const worldOut = join(out, key);
      mkdirSync(worldOut, { recursive: true });
      const imported = await importAndPick(page, key, packages.get(key));
      const { gate, frame } = await openSample(page, GAMES[key]);
      const proof = ["new-york", "pennsylvania", "illinois", "michigan"].includes(key)
        ? await exerciseDom(page, frame, key) : await exerciseCanvas(page, frame, key);
      const screenshot = join(worldOut, "game-started.png");
      await page.screenshot({ path: screenshot, type: "png" });
      const drawingAtScreenshot = await drawing(frame);
      // The host also exposes Restart. It must create a fresh sandbox, not leave the old game's state behind.
      const oldFrame = frame;
      await click(page, `${ART} [data-viz-art-play]`);
      const freshFrame = await gameFrame(page);
      assert(freshFrame !== oldFrame, `${key} host Restart did not replace the sandbox frame`);
      if (key === "michigan") assert(/Start shift/.test(await domText(freshFrame, "#restart")), "Host Restart did not restore assembly start state");
      else if (["new-york", "pennsylvania"].includes(key)) assert(/Start shift/.test(await domText(freshFrame, "#start")), "Host Restart did not restore shift start state");
      else if (key === "georgia") await until(() => hasDrawing(freshFrame, /Click or press Space to start picking/), "Host Restart did not restore orchard title");
      else if (key === "north-carolina") await until(() => hasDrawing(freshFrame, /Click or press Space to launch/), "Host Restart did not restore glider title");
      else if (key === "new-jersey") await until(() => hasDrawing(freshFrame, /Click or press Space to play/), "Host Restart did not restore roll title");
      else if (key === "ohio") await until(() => hasDrawing(freshFrame, /Press any key or tap to take off/), "Host Restart did not restore biplane title");
      else if (key === "virginia") await until(() => hasDrawing(freshFrame, /^Start \(Space\)$/), "Host Restart did not restore crab title");
      else if (key === "illinois") assert(/Arrival 1\/12/.test(await domText(freshFrame, "#next")), "Host Restart did not reset bridge arrivals");
      else assert(/Salmon Run started/.test(await domText(freshFrame, "#live")), "Host Restart did not start a fresh salmon run");
      await click(page, `${ART} [data-viz-art-close]`);
      await pause(250);
      assert(errors.length === 0, `${key} page/frame errors: ${JSON.stringify(errors)}`);
      const result = { key, sample: GAMES[key], imported, gate, proof, screenshot, drawingAtScreenshot, hostRestart: true, errors: [] };
      results.push(result);
      writeFileSync(join(worldOut, "result.json"), JSON.stringify(result, null, 2));
      writeFileSync(join(out, "result.json"), JSON.stringify(report, null, 2));
      console.log(`[worlds-3-games] ${key}: actual gameplay, real input and restart passed`);
    }
    report.passed = true;
    return report;
  } catch (error) {
    report.failure = { key: current, message: String(error?.stack ?? error) };
    await page.screenshot({ path: join(out, `${current}-failed.png`), type: "png" }).catch(() => {});
    throw error;
  } finally {
    writeFileSync(join(out, "result.json"), JSON.stringify(report, null, 2));
    await page.removeScriptToEvaluateOnNewDocument(observer.identifier);
    page.off("pageerror", onPageError);
    page.off("error", onCrash);
    page.off("console", onConsole);
  }
}

async function main() {
  assert(process.env.LUCID_DEMO_ISOLATED === "1", "Use only a disposable browser profile and isolated QA engine; set LUCID_DEMO_ISOLATED=1");
  const base = process.env.LUCID_DEMO_URL;
  const endpoint = process.env.LUCID_DEMO_CDP_URL, browserURL = process.env.LUCID_DEMO_BROWSER_URL;
  assert(base && (endpoint || browserURL), "Set LUCID_DEMO_URL and LUCID_DEMO_BROWSER_URL or LUCID_DEMO_CDP_URL");
  const url = new URL(base);
  assert(["127.0.0.1", "localhost", "[::1]"].includes(url.hostname), "QA URL must be loopback");
  assert(url.searchParams.get("vizDemo") === "1", "Use the existing real ?vizDemo=1 feed");
  const keys = process.env.LUCID_DEMO_GAME_KEYS?.split(",").map((s) => s.trim()).filter(Boolean) ?? Object.keys(GAMES);
  assert(keys.length > 0 && new Set(keys).size === keys.length && keys.every((key) => Object.hasOwn(GAMES, key)), "GAME_KEYS must contain unique supported state keys");
  const packages = new Map();
  for (const path of (process.env.LUCID_DEMO_WORLDS ?? "").split(";").map((p) => p.trim()).filter(Boolean)) {
    const match = basename(path).match(/^world-(.+)-1\.0\.0\.lplugin\.zip$/);
    assert(match && Object.hasOwn(GAMES, match[1]), `Unexpected signed state package ${path}`);
    assert(existsSync(path), `Signed package does not exist: ${path}`);
    assert(!packages.has(match[1]), `Duplicate signed package for ${match[1]}`);
    packages.set(match[1], resolve(path));
  }
  assert(keys.every((key) => packages.has(key)), `LUCID_DEMO_WORLDS must supply signed zips for ${keys.join(", ")}`);
  const out = resolve(process.env.LUCID_DEMO_OUT || `out/demo-p-worlds-3-games-${Date.now()}`);
  const { default: puppeteer } = await import("puppeteer-core");
  const browser = await puppeteer.connect({ ...(endpoint ? { browserWSEndpoint: endpoint } : { browserURL }), defaultViewport: null, protocolTimeout: 120000 });
  const page = await browser.newPage();
  try {
    await page.bringToFront();
    const result = await verifyWorlds3Games(page, packages, keys, url.href, out);
    console.log(JSON.stringify({ passed: result.passed, worlds: result.results.length, out }, null, 2));
  } finally { await page.close(); await browser.disconnect(); }
}
if (process.argv[1]?.endsWith("demo_p_worlds_3_games.mjs")) main().catch((error) => { console.error(error.stack); process.exitCode = 1; });
