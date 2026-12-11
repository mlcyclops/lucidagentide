// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// #791: a clicked control's tooltip stays hidden until the pointer leaves it.
// Minimal fake DOM: initTooltips only needs listeners, closest(), classList and geometry.

import { afterAll, expect, test } from "bun:test";

type L = (e: any) => void;
class FakeEl {
  attrs = new Map<string, string>();
  cls = new Set<string>();
  parent: FakeEl | null = null;
  style = { setProperty() {} } as any;
  dataset: Record<string, string> = {};
  innerHTML = "";
  isConnected = true;
  classList = { add: (c: string) => this.cls.add(c), remove: (c: string) => this.cls.delete(c), contains: (c: string) => this.cls.has(c) };
  constructor(tip?: string) { if (tip) this.attrs.set("data-tip", tip); }
  getAttribute(n: string) { return this.attrs.get(n) ?? null; }
  setAttribute(n: string, v: string) { this.attrs.set(n, v); }
  hasAttribute(n: string) { return this.attrs.has(n); }
  removeAttribute(n: string) { this.attrs.delete(n); }
  closest(sel: string): FakeEl | null {
    if (sel !== "[data-tip]") return null;
    for (let n: FakeEl | null = this; n; n = n.parent) if (n.attrs.has("data-tip")) return n;
    return null;
  }
  contains(o: any) { for (let n = o; n; n = n.parent) if (n === this) return true; return false; }
  matches() { return false; }
  getBoundingClientRect() { return { left: 300, top: 300, right: 400, bottom: 320, width: 100, height: 20 }; }
}

const listeners: Record<string, L[]> = {};
const on = (t: string, f: L) => { (listeners[t] ||= []).push(f); };
const fire = (t: string, target: FakeEl, extra: any = {}) => { for (const f of listeners[t] || []) f({ target, ...extra }); };
const tipEl = new FakeEl();
// Snapshot the real globals: bun test shares one global object across files, so restore them after.
const G = globalThis as any;
const KEYS = ["Element", "MutationObserver", "requestAnimationFrame", "document", "window"] as const;
const saved = KEYS.map((k) => [k, Object.getOwnPropertyDescriptor(G, k)] as const);
afterAll(() => { for (const [k, d] of saved) { if (d) Object.defineProperty(G, k, d); else delete G[k]; } });
// #773's aria naming pass (initTooltips) walks [data-tip] nodes and watches mutations: give it an empty tree.
(globalThis as any).Element = FakeEl;
(globalThis as any).MutationObserver = class { observe() {} };
(globalThis as any).requestAnimationFrame = (f: () => void) => setTimeout(f, 0);
(globalThis as any).document = { addEventListener: on, querySelector: () => tipEl, querySelectorAll: () => [], body: {}, activeElement: null };
(globalThis as any).window = { addEventListener: on, setTimeout, innerWidth: 1440, innerHeight: 900 };
// Dynamic import: the fake document/window globals must exist before ui.ts loads.
const { initTooltips } = await import("./ui.ts");
initTooltips();
// Real timers: the 340ms hover delay is a window.setTimeout on the fake window; a short real wait
// keeps the fake DOM free of a clock shim (about 2s total).
const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

test("tooltip stays hidden after a click, returns after leave and re-enter", async () => {
  const trig = new FakeEl("Knowledge|Docs");
  const child = new FakeEl(); child.parent = trig;
  const outside = new FakeEl();
  fire("mouseover", trig);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(true);
  fire("pointerdown", trig);
  expect(tipEl.cls.has("show")).toBe(false);
  fire("mouseover", child);
  fire("mouseover", trig);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(false);
  // leave, then re-enter: shows again
  fire("mouseout", trig, { relatedTarget: outside });
  fire("mouseover", outside);
  fire("mouseover", trig);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(true);
  fire("mouseout", trig, { relatedTarget: outside });
});

test("a re-rendered trigger under the pointer inherits the dismissal; other triggers still tip", async () => {
  const a = new FakeEl("A");
  fire("mouseover", a);
  fire("pointerdown", a);
  a.isConnected = false; // re-render replaced it
  const a2 = new FakeEl("A");
  fire("mouseover", a2);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(false);
  const b = new FakeEl("B");
  fire("mouseout", a2, { relatedTarget: b });
  fire("mouseover", b);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(true);
});

test("a clicked trigger its own click removes does not swallow the next, unrelated tip", async () => {
  const close = new FakeEl("Close");
  const plain = new FakeEl();
  fire("mouseover", close);
  fire("pointerdown", close);
  close.isConnected = false; // e.g. timeline dock Close removes the dock
  fire("mouseover", plain); // pointer now over plain content
  const other = new FakeEl("Other");
  fire("mouseover", other);
  await wait(380);
  expect(tipEl.cls.has("show")).toBe(true);
  fire("mouseout", other, { relatedTarget: plain });
});
