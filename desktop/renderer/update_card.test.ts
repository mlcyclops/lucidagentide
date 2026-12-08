// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-UPDATE.1 (ADR-0741): renderUpdateCard in a real headless Chrome (bundled with Bun.build, driven over CDP).
// S1: a progress repaint patches the card in place (same node, so the toastIn entrance never replays).
// S4: a manual Ready card never takes focus from a field being typed in, and a choice returns focus.

import { afterAll, beforeAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const CHROME = ["/Applications/Google Chrome.app/Contents/MacOS/Google Chrome", "/usr/bin/google-chrome", "/usr/bin/chromium"].find(existsSync);
const dir = mkdtempSync(join(tmpdir(), "upd-card-"));
let proc: ReturnType<typeof Bun.spawn> | undefined;
let ws: WebSocket;
let seq = 0;
const waiting = new Map<number, (r: { result?: { result?: { value?: unknown } }; error?: unknown }) => void>();

async function evaluate<T>(expression: string): Promise<T> {
  const id = ++seq;
  const r = await new Promise<{ result?: { result?: { value?: unknown }; exceptionDetails?: unknown } }>((resolve) => {
    waiting.set(id, resolve as never);
    ws.send(JSON.stringify({ id, method: "Runtime.evaluate", params: { expression, awaitPromise: true, returnByValue: true } }));
  });
  if (r.result?.exceptionDetails) throw new Error(JSON.stringify(r.result.exceptionDetails));
  return r.result?.result?.value as T;
}

beforeAll(async () => {
  if (!CHROME) return;
  const entry = join(dir, "entry.ts");
  await Bun.write(entry, `import { renderUpdateCard } from ${JSON.stringify(join(import.meta.dir, "update_card.ts"))};\n(window as never as Record<string, unknown>).__lucidUpdateCardTest = renderUpdateCard;\n`);
  const built = await Bun.build({ entrypoints: [entry], format: "iife", target: "browser" });
  proc = Bun.spawn([CHROME, "--headless=new", "--remote-debugging-port=0", `--user-data-dir=${dir}`, "--no-first-run", "--window-size=1200,800", "about:blank"], { stderr: "ignore", stdout: "ignore" });
  const portFile = join(dir, "DevToolsActivePort");
  for (let i = 0; i < 100 && !existsSync(portFile); i++) await Bun.sleep(100);
  const port = readFileSync(portFile, "utf8").split("\n")[0];
  const pages = (await (await fetch(`http://127.0.0.1:${port}/json/list`)).json()) as { type: string; webSocketDebuggerUrl: string }[];
  ws = new WebSocket(pages.find((p) => p.type === "page")!.webSocketDebuggerUrl);
  const open = Promise.withResolvers<unknown>();
  ws.addEventListener("open", open.resolve, { once: true });
  await open.promise;
  ws.addEventListener("message", (e) => { const m = JSON.parse(String(e.data)); waiting.get(m.id)?.(m); waiting.delete(m.id); });
  await evaluate(`${await built.outputs[0]!.text()}; document.head.insertAdjacentHTML("beforeend", "<style>.upd-card{position:fixed;width:320px}.upd-card[hidden]{display:none}</style>"); void 0`);
}, 20_000);

afterAll(() => { ws?.close(); proc?.kill(); rmSync(dir, { recursive: true, force: true }); });

const READY = { phase: "ready", version: "2.9.0", fraction: 1, eta: null, choices: [{ label: "Restart now" }, { label: "Later" }] };

test.skipIf(!CHROME)("S1: download repaints patch the same card node", async () => {
  const r = await evaluate<{ same: boolean; width: string; now: string | null; title: string }>(`(async () => {
    const show = window.__lucidUpdateCardTest;
    show(null);
    show({ phase: "download", version: "2.9.0", fraction: 0.1, eta: "about 3 min", choices: [] });
    const first = document.querySelector("#updateCard");
    show({ phase: "download", version: "2.9.0", fraction: 0.5, eta: "about 1 min", choices: [] });
    const card = document.querySelector("#updateCard");
    return { same: first === card, width: card.querySelector(".upd-bar i").style.width, now: card.querySelector(".upd-bar").getAttribute("aria-valuenow"), title: card.querySelector("#updTitle").textContent };
  })()`);
  expect(r.same).toBe(true);
  expect(r.width).toBe("50%");
  expect(r.now).toBe("50");
});

test.skipIf(!CHROME)("S4: a manual Ready card leaves a focused text field alone; a choice returns focus", async () => {
  const r = await evaluate<{ typing: string; back: string }>(`(async () => {
    const show = window.__lucidUpdateCardTest;
    show(null);
    document.body.insertAdjacentHTML("beforeend", '<textarea id="t"></textarea><button id="prior">x</button>');
    document.querySelector("#t").focus();
    show(${JSON.stringify({ ...READY, manual: true })});
    await new Promise((r) => requestAnimationFrame(() => r()));
    const typing = document.activeElement.id;
    show(null);
    document.querySelector("#prior").focus();
    show(${JSON.stringify({ ...READY, manual: true })});
    document.querySelector("#updateCard [data-choice='1']").click();
    return { typing, back: document.activeElement.id };
  })()`);
  expect(r.typing).toBe("t");
  expect(r.back).toBe("prior");
});
