// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The old side: drives the Electron renderer through the capture harness (desktop/scripts/parity_capture) and, at the
// state a screen names, takes a screenshot, dumps the named elements with their computed styles, and records every
// /api answer the page got, so the Rust side can be shown the same data.
import { spawn } from "node:child_process";
import { closeSync, mkdirSync, openSync, readdirSync, symlinkSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { runSteps } from "../../desktop/scripts/parity_capture/driver.mjs";
import { childEnv } from "../../desktop/scripts/parity_capture/env.mjs";
import { assertPortFree, engineState, signalStarted, track, untrack } from "../../desktop/scripts/parity_capture/lifecycle.mjs";
import { loadManifest, manifestDefaults } from "../../desktop/scripts/parity_capture/manifest.mjs";
import type { Dump, Measured, Screen, Shot } from "./types.ts";

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** Wraps `fetch` before the app runs, so partial (still streaming) answers are kept too. */
const RECORD_NET = `(() => {
  const rec = (window.__vcNet = []);
  const real = window.fetch;
  window.fetch = async function (input, init) {
    const res = await real.apply(this, arguments);
    try {
      const url = new URL(typeof input === "string" ? input : (input.url ?? String(input)), location.href);
      if (url.pathname.startsWith("/api/")) {
        const e = { method: String(init?.method ?? input.method ?? "GET").toUpperCase(), path: url.pathname + url.search, status: res.status, body: "" };
        rec.push(e);
        const reader = res.clone().body?.getReader();
        const text = new TextDecoder();
        if (reader) (async () => { for (;;) { const { done, value } = await reader.read(); if (done) break; e.body += text.decode(value, { stream: true }); } })().catch(() => {});
      }
    } catch {}
    return res;
  };
})();`;

/** Runs in the page. For each element: its box, the style of its first text, the colour painted behind it. */
export function dumpPage(wanted: { name: string; old: { css: string; nth?: number; text?: string } }[]) {
  const canvas = document.createElement("canvas");
  canvas.width = canvas.height = 1;
  const g = canvas.getContext("2d", { willReadFrequently: true })!;
  const rgba = (css: string): [number, number, number, number] => {
    g.clearRect(0, 0, 1, 1);
    g.fillStyle = "#000";
    g.fillStyle = css;
    g.fillRect(0, 0, 1, 1);
    const [r, gr, b, a] = g.getImageData(0, 0, 1, 1).data;
    return [r, gr, b, a / 255];
  };
  const over = (top: number[], under: number[]): number[] => {
    const a = top[3] + under[3] * (1 - top[3]);
    if (!a) return [0, 0, 0, 0];
    return [0, 1, 2].map((i) => (top[i] * top[3] + under[i] * under[3] * (1 - top[3])) / a).concat(a);
  };
  const behind = (el: Element) => {
    let acc: number[] = [0, 0, 0, 0];
    for (let n: Element | null = el; n && acc[3] < 0.999; n = n.parentElement) acc = over(acc, rgba(getComputedStyle(n).backgroundColor));
    return over(acc, [255, 255, 255, 1]).map((v, i) => (i < 3 ? Math.round(v) : 1));
  };
  const shown = (el: Element) => {
    const r = el.getBoundingClientRect(), cs = getComputedStyle(el);
    return r.width > 0 && r.height > 0 && cs.visibility !== "hidden" && cs.display !== "none" && r.right > 0 && r.bottom > 0 && r.left < innerWidth && r.top < innerHeight;
  };
  const px = (v: string) => Math.round((parseFloat(v) || 0) * 10) / 10;
  const textOwner = (el: Element): { owner: Element; rect: DOMRect | null; text: string } => {
    if (el instanceof HTMLInputElement || el instanceof HTMLTextAreaElement) return { owner: el, rect: null, text: el.value || el.placeholder };
    const walker = document.createTreeWalker(el, NodeFilter.SHOW_TEXT);
    for (let n = walker.nextNode(); n; n = walker.nextNode()) {
      const t = n.textContent!.trim();
      if (!t || !n.parentElement || !shown(n.parentElement)) continue;
      const range = document.createRange();
      range.selectNodeContents(n);
      const rect = range.getClientRects()[0];
      if (rect && rect.width > 0) return { owner: n.parentElement, rect, text: t };
    }
    return { owner: el, rect: null, text: "" };
  };
  const out: Record<string, unknown> = {};
  document.querySelectorAll("[data-vc]").forEach((e) => e.removeAttribute("data-vc"));
  wanted.forEach(({ name, old }, i) => {
    let hits: Element[] = [];
    try { hits = [...document.querySelectorAll(old.css)]; } catch { out[name] = { error: "bad selector " + old.css }; return; }
    hits = hits.filter((e) => shown(e) && (!old.text || e.textContent!.toLowerCase().includes(old.text.toLowerCase())));
    const el = hits[old.nth ?? 0];
    if (!el) { out[name] = null; return; }
    const r = el.getBoundingClientRect(), cs = getComputedStyle(el), t = textOwner(el);
    const ts = getComputedStyle(t.owner, el instanceof HTMLTextAreaElement && !el.value ? "::placeholder" : null);
    const own = getComputedStyle(t.owner);
    if (t.text) t.owner.setAttribute("data-vc", String(i));
    const bw = px(cs.borderTopWidth) || px(cs.borderBottomWidth) || px(cs.borderLeftWidth) || px(cs.borderRightWidth);
    const side = px(cs.borderTopWidth) ? cs.borderTopColor : px(cs.borderBottomWidth) ? cs.borderBottomColor : px(cs.borderLeftWidth) ? cs.borderLeftColor : cs.borderRightColor;
    const bg = behind(el);
    out[name] = {
      x: r.x, y: r.y, w: r.width, h: r.height,
      background: bg,
      gradient: cs.backgroundImage !== "none",
      radius: px(cs.borderTopLeftRadius),
      border: bw && rgba(side)[3] ? { width: bw, color: over(rgba(side), bg) } : null,
      shadow: cs.boxShadow !== "none" && !/^inset/.test(cs.boxShadow),
      padding: [px(cs.paddingTop), px(cs.paddingRight), px(cs.paddingBottom), px(cs.paddingLeft)],
      text: t.text
        ? {
            sample: t.text.slice(0, 40),
            size: px(own.fontSize),
            weight: Number(own.fontWeight),
            family: own.fontFamily,
            lineHeight: own.lineHeight === "normal" ? null : px(own.lineHeight),
            color: over(rgba(ts.color), bg),
            inset: t.rect ? [t.rect.x - r.x, t.rect.y - r.y] : null,
          }
        : null,
    };
  });
  return out;
}

/** The fonts Chromium really drew each marked element with (CSS.getPlatformFontsForNode). */
export async function usedFonts(cdp: any, wanted: { name: string }[], els: Record<string, Measured | null>) {
  await cdp.send("DOM.enable");
  await cdp.send("CSS.enable");
  const { root } = await cdp.send("DOM.getDocument", { depth: -1, pierce: true });
  for (let i = 0; i < wanted.length; i++) {
    const m = els[wanted[i].name];
    if (!m?.text) continue;
    const { nodeId } = await cdp.send("DOM.querySelector", { nodeId: root.nodeId, selector: `[data-vc="${i}"]` });
    if (!nodeId) continue;
    const { fonts } = await cdp.send("CSS.getPlatformFontsForNode", { nodeId });
    const top = fonts.sort((a: any, b: any) => b.glyphCount - a.glyphCount)[0];
    m.text.used = top ? top.familyName : null;
  }
}

async function startEngine(repo: string, port: number, work: string) {
  const farm = join(work, "path");
  mkdirSync(farm, { recursive: true });
  // Every tool on PATH but bwrap: inside the sandbox the scripted agent cannot read the repo (see the harness cli).
  const seen = new Set(["bwrap"]);
  for (const d of (process.env.PATH ?? "").split(":")) {
    let names: string[] = [];
    try { names = readdirSync(d); } catch { continue; }
    for (const n of names) if (!seen.has(n)) { seen.add(n); try { symlinkSync(join(d, n), join(farm, n)); } catch {} }
  }
  const state = engineState(join(tmpdir(), `lucid-qa-fleet-${port}`), work, port);
  const url = `http://127.0.0.1:${port}/`;
  const bun = process.execPath;
  let child: any = null;
  await assertPortFree(port, "QA engine");
  async function start(keep: boolean) {
    const log = openSync(join(work, "engine.log"), "a");
    child = track(spawn(bun, [join(repo, "desktop", "scripts", "fleet_demo", "start_qa_fleet.mjs"), String(port), ...(keep ? ["--keep"] : [])], { cwd: repo, env: childEnv({ PATH: `${farm}:${dirname(bun)}` }), stdio: ["ignore", log, log], detached: true }), { group: true });
    closeSync(log);
    for (let i = 0; i < 480; i++) {
      if (child.exitCode !== null) break;
      try { if (/<meta name="lucid-token"/.test(await (await fetch(url)).text())) return; } catch {}
      await sleep(500);
    }
    throw new Error(`QA engine did not serve ${url}; see ${join(work, "engine.log")}`);
  }
  async function stop() {
    const c = child;
    if (!c) return;
    child = null;
    c.kill("SIGTERM");
    for (let i = 0; i < 40 && c.exitCode === null; i++) await sleep(250);
    signalStarted(c, "SIGKILL");
    untrack(c);
    await sleep(500);
  }
  await start(false);
  return {
    url,
    close: stop,
    async snapshot() { await stop(); state.save(); await start(true); },
    async restore() { await stop(); state.load(); await start(true); },
  };
}

/** The manifest entry that walks the old app to a screen's state. */
export function oldEntry(repo: string, screen: Screen) {
  const file = join(repo, "docs", "parity", "captures", "areas", `${screen.old!.manifest}.manifest.json`);
  const manifest = loadManifest(file);
  const entry = manifest.entries.find((e: any) => e.id === screen.old!.entry);
  if (!entry) throw new Error(`${screen.id}: no entry ${screen.old!.entry} in ${file}`);
  const stillAt = typeof entry.still_at === "number" ? entry.still_at + 1 : entry.steps.length;
  const steps = [...entry.steps.slice(0, screen.old!.upto ?? stillAt), ...(screen.old!.extra ?? [])];
  return { entry: { ...entry, steps }, defaults: manifestDefaults(manifest), dir: dirname(file) };
}

/** Captures every screen at one theme and size. A state the harness cannot reach is returned as that screen's error. */
export async function captureOld(repo: string, screens: Screen[], shot: Shot, port: number, work: string, out: string): Promise<Map<string, string>> {
  const failed = new Map<string, string>();
  const dir = join(work, `${shot.theme}-${shot.width}x${shot.height}`);
  mkdirSync(dir, { recursive: true });
  // Dynamic: the module reads LUCID_PARITY_CHROMIUM when it loads, and the caller sets it first.
  const { createElectronBackend } = await import("../../desktop/scripts/parity_capture/electron_backend.mjs");
  const engine = await startEngine(repo, port, dir);
  const backend = createElectronBackend();
  let browser: any;
  try {
    const first = oldEntry(repo, screens[0]);
    await backend.open({
      workDir: join(dir, "browser"), width: shot.width, height: shot.height, fps: first.defaults.fps, theme: shot.theme === "lucid-light" ? "light" : "dark",
      fixedTime: first.defaults.fixed_time, port, engineUrl: engine.url, engine, side: "before", repoRoot: repo, log: () => {},
    });
    const puppeteer = createRequire(join(repo, "package.json"))("puppeteer-core");
    browser = await puppeteer.connect({ browserURL: `http://127.0.0.1:${port + 1500}`, defaultViewport: null });
    const page = (await browser.pages())[0];
    const cdp = await page.createCDPSession();
    await page.evaluateOnNewDocument(RECORD_NET);
    for (const screen of screens) {
      const stem = join(out, `${screen.id}-${shot.theme}-${shot.width}x${shot.height}`);
      try {
        const { entry, defaults, dir: fixtureDir } = oldEntry(repo, screen);
        await backend.reset(entry);
        const setup = [...(defaults.setup ?? []), ...(entry.setup ?? [])];
        if (setup.length) await backend.runSetup(setup, { fixtureDir });
        let stepError = "";
        await backend.walk({ fps: defaults.fps, live: !!entry.live }, async (stage: any) => {
          await stage.settle(0.5);
          try { await runSteps(stage, entry.steps, undefined, () => {}, { fixtureDir }); }
          catch (e) { stepError = String(e instanceof Error ? e.message : e).split("\n")[0]; }
          await stage.settle(1);
          // The app takes its theme from the engine's settings, which the harness leaves unset: the harness's own
          // `theme` option does not reach the page, so the palette is chosen here.
          await page.evaluate((id: string) => { document.documentElement.dataset.theme = id; }, shot.theme);
          await stage.settle(0.5);
          await stage.still(`${stem}.png`);
          const elements = (await page.evaluate(dumpPage, screen.elements.filter((e) => e.old))) as Record<string, Measured | null>;
          await usedFonts(cdp, screen.elements.filter((e) => e.old), elements);
          const dump: Dump = { side: "old", screen: screen.id, ...shot, elements, problems: stepError ? [`state not reached: ${stepError}`] : [] };
          writeFileSync(`${stem}.json`, JSON.stringify(dump, null, 1));
          writeFileSync(`${stem}.net.json`, JSON.stringify(await page.evaluate("window.__vcNet ?? []")));
        });
        if (stepError) failed.set(screen.id, stepError);
      } catch (e) {
        failed.set(screen.id, String(e instanceof Error ? e.message : e).split("\n")[0]);
      }
    }
  } finally {
    browser?.disconnect();
    await backend.close().catch(() => {});
    await engine.close();
  }
  return failed;
}
