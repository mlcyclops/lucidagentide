// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/preview_pick.test.ts - P-PICK.1 (ADR-0786): Pick element. The in-frame code runs here on a small DOM model
// (no DOM library is a dependency), and every generated selector is checked by an INDEPENDENT matcher written in this
// file, so a selector that only the generator's own counter believes is unique still fails.

import { describe, expect, test } from "bun:test";
import { Script, createContext, runInContext, runInNewContext } from "node:vm";
import { PREVIEW_BRIDGE_JS } from "./preview_bridge.ts";
import {
  PICK_CORE_JS, PICK_FRAME_JS, PICK_HTML_MAX, intersectRect, isPickShortcut, mapFrameRect, parsePickRect, parsePickResult, pickContextDoc,
  pickFileName, pickShotName, toLayerRect, type PickedElement,
} from "./preview_pick.ts";

// ── a small DOM model ───────────────────────────────────────────────────────────────────────────────

interface Box { left: number; top: number; width: number; height: number }
interface El {
  nodeType: 1;
  tagName: string;
  localName: string;
  attrs: Record<string, string>;
  children: El[];
  parentElement: El | null;
  parentNode: El | null;
  textContent: string;
  outerHTML: string;
  box: Box;
  getAttribute(name: string): string | null;
  getBoundingClientRect(): Box;
}

function h(tag: string, attrs: Record<string, string> = {}, ...kids: (El | string)[]): El {
  const children = kids.filter((k): k is El => typeof k !== "string");
  const text = kids.map((k) => (typeof k === "string" ? k : k.textContent)).join("");
  const n: El = {
    nodeType: 1, tagName: tag.toUpperCase(), localName: tag, attrs, children, parentElement: null, parentNode: null, textContent: text,
    outerHTML: `<${tag}>${text}</${tag}>`, box: { left: 10, top: 20, width: 120, height: 32 },
    getAttribute: (name) => (Object.hasOwn(attrs, name) ? attrs[name]! : null),
    getBoundingClientRect: () => n.box,
  };
  for (const c of children) { c.parentElement = n; c.parentNode = n; }
  return n;
}
const doc = (root: El) => ({ documentElement: root });
function all(root: El): El[] {
  const out: El[] = [];
  const walk = (e: El): void => { out.push(e); e.children.forEach(walk); };
  walk(root);
  return out;
}

// ── an independent matcher for the selector grammar the generator emits ─────────────────────────────

interface Step { id?: string; tag?: string; attr?: [string, string]; cls?: string; nth?: number }

function readIdent(s: string, i: number): [string, number] {
  let out = "";
  while (i < s.length) {
    const c = s[i]!;
    if (c === "\\") {
      const hex = /^[0-9a-fA-F]{1,6}/.exec(s.slice(i + 1));
      if (hex) { out += String.fromCodePoint(parseInt(hex[0], 16)); i += 1 + hex[0].length; if (s[i] === " ") i++; continue; }
      out += s[i + 1] ?? ""; i += 2; continue;
    }
    if (/[.#[:\s]/.test(c)) break;
    out += c; i++;
  }
  return [out, i];
}
function parseCompound(s: string): Step {
  const st: Step = {};
  let i = 0;
  if (s[0] === "#") { [st.id, i] = readIdent(s, 1); return st; }
  [st.tag, i] = readIdent(s, 0);
  while (i < s.length) {
    if (s[i] === "[") {
      const m = /^\[([a-z-]+)="((?:[^"\\]|\\.)*)"\]/.exec(s.slice(i));
      if (!m) throw new Error(`bad attribute in ${s}`);
      st.attr = [m[1]!, m[2]!.replace(/\\(.)/g, "$1")]; i += m[0].length;
    } else if (s[i] === ".") { [st.cls, i] = readIdent(s, i + 1); }
    else if (s.startsWith(":nth-of-type(", i)) { const m = /^:nth-of-type\((\d+)\)/.exec(s.slice(i))!; st.nth = Number(m[1]); i += m[0].length; }
    else throw new Error(`unexpected "${s.slice(i)}" in ${s}`);
  }
  return st;
}
function nthOfType(e: El): number {
  const p = e.parentElement;
  if (!p) return 1;
  return p.children.filter((k) => k.localName === e.localName).indexOf(e) + 1;
}
function stepHit(e: El, st: Step): boolean {
  if (st.id !== undefined) return e.getAttribute("id") === st.id;
  if (e.localName !== st.tag) return false;
  if (st.attr && e.getAttribute(st.attr[0]) !== st.attr[1]) return false;
  if (st.cls && !(e.getAttribute("class") ?? "").split(/\s+/).includes(st.cls)) return false;
  if (st.nth && nthOfType(e) !== st.nth) return false;
  return true;
}
function query(root: El, selector: string): El[] {
  const steps = selector.split(" > ").map(parseCompound);
  return all(root).filter((e) => {
    let cur: El | null = e;
    for (let i = steps.length - 1; i >= 0; i--) { if (!cur || !stepHit(cur, steps[i]!)) return false; cur = cur.parentElement; }
    return true;
  });
}

// ── the core, evaluated as the frame runs it ────────────────────────────────────────────────────────

interface Core {
  pickSelector(el: El, d: { documentElement: El }): unknown[];
  pickRender(steps: unknown[]): string;
  pickCapHtml(html: string, max: number): { html: string; truncated: boolean };
  pickStyles(cs: { getPropertyValue(p: string): string }): Record<string, Record<string, string>>;
  pickLabel(el: El): string;
}
const core = runInNewContext(`${PICK_CORE_JS}\n;({ pickSelector, pickRender, pickCapHtml, pickStyles, pickLabel })`, {}) as Core;
const plain = <T>(v: T): T => JSON.parse(JSON.stringify(v)) as T;
const selectorOf = (el: El, root: El): string => core.pickRender(core.pickSelector(el, doc(root)));

function pricingPage(): { root: El; buy: El; secondLi: El; basicH2: El; top: El } {
  const top = h("header", { id: "top" }, h("h1", {}, "Plans"));
  const basicH2 = h("h2", {}, "Basic");
  const buy = h("button", { class: "cta buy-now" }, "Choose");
  const secondLi = h("li", {}, "Two");
  const root = h("html", {},
    h("head", {}, h("title", {}, "Pick fixture")),
    h("body", {},
      top,
      h("main", {},
        h("section", { class: "card" }, basicH2, h("p", {}, "For one person."), h("button", { class: "cta" }, "Choose")),
        h("section", { class: "card featured" }, h("h2", {}, "Team"), h("p", {}, "For small teams."), buy),
        h("ul", {}, h("li", {}, "One"), secondLi, h("li", {}, "Three")),
      ),
      h("script", {}, "")));
  return { root, buy, secondLi, basicH2, top };
}

describe("selector generation (P-PICK.1)", () => {
  const fixtures: Record<string, () => El> = {
    pricing: () => pricingPage().root,
    "duplicate ids and repeated cards": () => h("html", {}, h("body", {},
      h("div", { id: "dup", class: "row" }, h("span", { class: "x" }, "a"), h("span", { class: "x" }, "b")),
      h("div", { id: "dup", class: "row" }, h("span", { class: "x" }, "c"), h("span", { class: "x y" }, "d")),
      h("div", { class: "row" }, h("p", {}, "e"), h("span", {}, "f"), h("p", {}, "g"), h("span", {}, "h")))),
    "a table of identical rows": () => h("html", {}, h("body", {}, h("table", {}, h("tbody", {},
      ...[1, 2, 3, 4].map((r) => h("tr", {}, h("td", {}, `r${r}c1`), h("td", {}, `r${r}c2`), h("td", {}, h("a", { class: "edit" }, "Edit")))))))),
    "awkward ids, test ids and generated classes": () => h("html", {}, h("body", {},
      h("div", { id: "a:b" }, h("i", {}, "1")), h("div", { id: "1st" }, h("i", {}, "2")), h("div", { id: "has space" }, h("i", {}, "3")),
      h("button", { "data-testid": "save \"now\"" }, "Save"), h("button", { "data-testid": "save \"now\"" }, "Save again"),
      h("button", { class: "css-1x2y3z" }, "One"), h("button", { class: "sc-abcdef btn" }, "Two"),
      h("svg", {}, h("foreignObject", {}, h("p", {}, "inside"))))),
  };
  for (const [name, make] of Object.entries(fixtures)) {
    test(`every element of "${name}" gets a selector that matches it and nothing else`, () => {
      const root = make();
      for (const el of all(root)) {
        const sel = selectorOf(el, root);
        const hits = query(root, sel);
        expect({ sel, hits: hits.length, self: hits[0] === el }).toEqual({ sel, hits: 1, self: true });
      }
    });
  }

  test("prefers a unique id, then a test id, then a unique class, then the shortest unique path", () => {
    const { root, buy, secondLi, basicH2, top } = pricingPage();
    expect(selectorOf(top, root)).toBe("#top");
    expect(selectorOf(buy, root)).toBe("button.buy-now");
    expect(selectorOf(secondLi, root)).toBe("li:nth-of-type(2)");
    expect(selectorOf(basicH2, root)).toBe("section:nth-of-type(1) > h2");
    const saver = h("button", { "data-testid": "save" }, "Save");
    const page = h("html", {}, h("body", {}, saver, h("button", {}, "Other")));
    expect(selectorOf(saver, page)).toBe('button[data-testid="save"]');
  });

  test("a duplicated id is never used bare, and an ancestor's unique id anchors the path", () => {
    const a = h("span", {}, "a");
    const b = h("span", {}, "b");
    // The same list shape twice, so only the nav's id tells them apart.
    const root = h("html", {}, h("body", {}, h("div", { id: "dup" }, a), h("div", { id: "dup" }, h("span", {}, "x")),
      h("ul", {}, h("li", {}, h("span", {}, "z"))),
      h("nav", { id: "menu" }, h("ul", {}, h("li", {}, b), h("li", {}, h("span", {}, "y"))))));
    expect(selectorOf(a, root)).not.toContain("#dup");
    expect(selectorOf(b, root)).toBe("#menu > ul > li:nth-of-type(1) > span");
  });

  test("generated class names (css-, sc-, long digit runs) are not used as anchors", () => {
    const gen = h("button", { class: "css-1x2y3z" }, "One");
    const root = h("html", {}, h("body", {}, gen, h("button", { class: "btn-20240101" }, "Two")));
    expect(selectorOf(gen, root)).toBe("button:nth-of-type(1)");
  });

  test("identifiers are CSS-escaped", () => {
    const root = h("html", {}, h("body", {}, h("p", { id: "a:b" }), h("p", { id: "1st" }), h("p", { id: "has space" })));
    const [p1, p2, p3] = root.children[0]!.children;
    expect(selectorOf(p1!, root)).toBe("#a\\:b");
    expect(selectorOf(p2!, root)).toBe("#\\31 st");
    expect(selectorOf(p3!, root)).toBe("#has\\ space");
  });

  test("the hover label is tag, id and two classes, clipped", () => {
    expect(core.pickLabel(h("button", { id: "go", class: "a b c" }))).toBe("button#go.a.b");
    expect(core.pickLabel(h("div", { class: "x".repeat(80) })).length).toBe(61);
  });
});

describe("outerHTML cap (P-PICK.1)", () => {
  test("short HTML passes through untouched", () => {
    expect(plain(core.pickCapHtml("<b>hi</b>", 100))).toEqual({ html: "<b>hi</b>", truncated: false });
  });
  test("long HTML is cut at the cap, never inside a tag", () => {
    const html = `<div>${"<span class=\"x\">word</span>".repeat(400)}</div>`;
    const r = plain(core.pickCapHtml(html, PICK_HTML_MAX));
    expect(r.truncated).toBe(true);
    expect(r.html.length).toBeLessThanOrEqual(PICK_HTML_MAX);
    expect(r.html.lastIndexOf("<")).toBeLessThan(r.html.lastIndexOf(">"));
    expect(html.startsWith(r.html)).toBe(true);
  });
  test("a surrogate pair at the cut is not split", () => {
    const r = plain(core.pickCapHtml(`${"a".repeat(9)}\u{1F600}tail`, 10));
    expect(r.html).toBe("a".repeat(9));
  });
});

describe("computed-style subset (P-PICK.1)", () => {
  const cs = (m: Record<string, string>) => ({ getPropertyValue: (p: string) => m[p] ?? "" });
  const sides = (prefix: string, suffix: string, v: [string, string, string, string]) =>
    Object.fromEntries(["top", "right", "bottom", "left"].map((s, i) => [`${prefix}-${s}${suffix}`, v[i]!]));

  test("keeps layout, box model, typography and colors; drops defaults; collapses sides", () => {
    const out = plain(core.pickStyles(cs({
      display: "flex", position: "static", "justify-content": "center", "z-index": "auto", transform: "none", "flex-shrink": "1",
      width: "120px", height: "32px", "min-width": "0px", ...sides("margin", "", ["0px", "0px", "0px", "0px"]), ...sides("padding", "", ["8px", "14px", "8px", "14px"]),
      ...sides("border", "-width", ["0px", "0px", "0px", "0px"]), ...sides("border", "-color", ["rgb(1, 2, 3)", "rgb(1, 2, 3)", "rgb(1, 2, 3)", "rgb(1, 2, 3)"]),
      "border-top-left-radius": "6px", "border-top-right-radius": "6px", "border-bottom-right-radius": "6px", "border-bottom-left-radius": "6px",
      "font-family": "Inter, sans-serif", "font-size": "14px", "font-weight": "600", "line-height": "20px", "font-style": "normal", "text-align": "center",
      color: "rgb(255, 255, 255)", "background-color": "rgb(36, 87, 255)", opacity: "1", "box-shadow": "none",
    })));
    expect(out).toEqual({
      layout: { display: "flex", position: "static", "justify-content": "center" },
      box: { width: "120px", height: "32px", padding: "8px 14px", "border-radius": "6px" },
      typography: { "font-family": "Inter, sans-serif", "font-size": "14px", "font-weight": "600", "line-height": "20px", "text-align": "center" },
      colors: { color: "rgb(255, 255, 255)", "background-color": "rgb(36, 87, 255)" },
    });
  });
  test("a visible border reports its color; long values are clipped; empty groups are left out", () => {
    const out = plain(core.pickStyles(cs({
      ...sides("border", "-width", ["1px", "1px", "1px", "1px"]), ...sides("border", "-style", ["solid", "solid", "solid", "solid"]),
      ...sides("border", "-color", ["red", "blue", "red", "blue"]), "font-family": "x".repeat(300),
    })));
    expect(out.box).toEqual({ "border-width": "1px", "border-style": "solid", "border-color": "red blue" });
    expect(out.typography!["font-family"]!.length).toBe(161);
    expect(out.layout).toBeUndefined();
    expect(out.colors).toBeUndefined();
  });
});

describe("pick mode inside the frame (P-PICK.1)", () => {
  function frame() {
    const { root, buy } = pricingPage();
    buy.box = { left: 300, top: 220, width: 90, height: 34 };
    const listeners: Record<string, ((e: unknown) => void)[]> = {};
    const posted: Record<string, unknown>[] = [];
    const win = {
      addEventListener: (t: string, fn: (e: unknown) => void) => { (listeners[t] ??= []).push(fn); },
      parent: { postMessage: (m: Record<string, unknown>) => { posted.push(JSON.parse(JSON.stringify(m))); } },
      getComputedStyle: () => ({ getPropertyValue: (p: string) => (p === "display" ? "inline-block" : "") }),
      scrollX: 0, scrollY: 40, innerWidth: 800, innerHeight: 600, location: { hash: "#plans" },
    };
    const ctx = createContext({ window: win, document: { documentElement: root, querySelectorAll: (s: string) => query(root, s) } });
    runInContext(PICK_FRAME_JS, ctx);
    const fire = (type: string, target: El) => {
      const calls: string[] = [];
      const ev = { type, target, cancelable: true, key: "", preventDefault: () => calls.push("preventDefault"), stopPropagation: () => calls.push("stopPropagation"), stopImmediatePropagation: () => calls.push("stopImmediatePropagation") };
      for (const fn of listeners[type] ?? []) fn(ev);
      return calls;
    };
    return { ctx, root, buy, posted, fire, listeners };
  }

  test("off by default: the page's own clicks and hovers pass untouched", () => {
    const f = frame();
    expect(f.fire("click", f.buy)).toEqual([]);
    f.fire("mousemove", f.buy);
    expect(f.posted).toEqual([]);
  });

  test("armed: hover reports box and label, a click is swallowed and reported as a pick, Esc reports exit", () => {
    const f = frame();
    expect(plain(runInContext("pick({ pick: 'start' })", f.ctx))).toEqual({ ok: true, picking: true });
    f.fire("mousemove", f.buy);
    expect(f.posted.at(-1)).toEqual({ __lucid: "pick-hover", rect: { x: 300, y: 220, w: 90, h: 34 }, label: "button.cta.buy-now" });
    expect(f.fire("mousedown", f.buy)).toEqual(["preventDefault", "stopPropagation", "stopImmediatePropagation"]);
    expect(f.fire("click", f.buy)).toEqual(["preventDefault", "stopPropagation", "stopImmediatePropagation"]);
    const sel = f.posted.at(-1) as { __lucid: string; detail: Record<string, unknown> };
    expect(sel.__lucid).toBe("pick-select");
    expect(sel.detail).toMatchObject({ selector: "button.buy-now", unique: true, tag: "button", rect: { x: 300, y: 220, w: 90, h: 34 }, scroll: { x: 0, y: 40 }, hash: "#plans", htmlTruncated: false });
    expect(sel.detail.styles).toEqual({ layout: { display: "inline-block" } });
    const esc = { type: "keydown", key: "Escape", cancelable: true, preventDefault() {}, stopPropagation() {}, stopImmediatePropagation() {} };
    for (const fn of f.listeners.keydown ?? []) fn(esc);
    expect(f.posted.at(-1)).toEqual({ __lucid: "pick-exit" });
    expect(plain(runInContext("pick({ pick: 'stop' })", f.ctx))).toEqual({ ok: true, picking: false });
    expect(f.fire("click", f.buy)).toEqual([]);
  });

  // S12 (review of #868): a pick is not click-only.
  test("keyboard: arrows move the highlight (document order, parent, child), Enter picks; the renderer's move and choose do the same", () => {
    const { root, buy } = pricingPage();
    const body = root.children[1]!;
    for (const e of all(root)) {
      Object.assign(e, { firstElementChild: e.children[0] ?? null });
      e.children.forEach((k, i) => Object.assign(k, { nextElementSibling: e.children[i + 1] ?? null }));
    }
    body.children.at(-1)!.box = { left: 0, top: 0, width: 0, height: 0 }; // the script: not visible, never highlighted
    buy.box = { left: 300, top: 220, width: 90, height: 34 };
    const listeners: Record<string, ((e: unknown) => void)[]> = {};
    const posted: Record<string, unknown>[] = [];
    const win = {
      addEventListener: (t: string, fn: (e: unknown) => void) => { (listeners[t] ??= []).push(fn); },
      parent: { postMessage: (m: Record<string, unknown>) => { posted.push(JSON.parse(JSON.stringify(m))); } },
      getComputedStyle: () => ({ getPropertyValue: () => "" }),
      scrollX: 0, scrollY: 0, innerWidth: 800, innerHeight: 600, location: { hash: "" },
    };
    const ctx = createContext({ window: win, document: { documentElement: root, querySelectorAll: (s: string) => (s === "body *" ? all(body).slice(1) : query(root, s)) } });
    runInContext(PICK_FRAME_JS, ctx);
    const key = (k: string, mods: { ctrlKey?: boolean } = {}): string[] => {
      const calls: string[] = [];
      const ev = { type: "keydown", key: k, cancelable: true, ctrlKey: false, metaKey: false, altKey: false, ...mods,
        preventDefault: () => calls.push("preventDefault"), stopPropagation: () => calls.push("stopPropagation"), stopImmediatePropagation: () => calls.push("stopImmediatePropagation") };
      for (const fn of listeners.keydown ?? []) fn(ev);
      return calls;
    };
    const label = (): unknown => posted.at(-1)?.label;
    const swallowed = ["preventDefault", "stopPropagation", "stopImmediatePropagation"];

    expect(key("ArrowDown")).toEqual([]); // off: the page keeps its keys
    expect(posted).toEqual([]);
    runInContext("pick({ pick: 'start' })", ctx);
    expect(key("Enter")).toEqual([]); // nothing highlighted yet: Enter is the page's
    expect(key("ArrowDown")).toEqual(swallowed);
    expect(label()).toBe("header#top");
    key("ArrowRight");
    expect(label()).toBe("h1");
    key("ArrowLeft");
    expect(label()).toBe("header#top");
    key("ArrowUp"); // wraps to the last visible element; the hidden script is skipped
    expect(label()).toBe("li");
    expect(key("ArrowDown", { ctrlKey: true })).toEqual([]);
    expect(key("toString")).toEqual([]);
    for (let i = 0; i < 20 && label() !== "button.cta.buy-now"; i++) runInContext("pick({ pick: 'move', dir: 'next' })", ctx);
    expect(label()).toBe("button.cta.buy-now");
    expect(key("Enter")).toEqual(swallowed);
    expect(posted.at(-1)).toMatchObject({ __lucid: "pick-select", detail: { selector: "button.buy-now", unique: true, rect: { x: 300, y: 220, w: 90, h: 34 } } });
    posted.length = 0;
    expect(plain(runInContext("pick({ pick: 'choose' })", ctx))).toEqual({ ok: true });
    expect(posted.at(-1)).toMatchObject({ __lucid: "pick-select", detail: { selector: "button.buy-now" } });
    runInContext("pick({ pick: 'stop' })", ctx);
    expect(plain(runInContext("pick({ pick: 'move', dir: 'next' })", ctx))).toEqual({ error: "not picking" });
    expect(key("ArrowDown")).toEqual([]);
  });

  test("the bridge carries pick mode, routes it first, and still parses as one script", () => {
    expect(PREVIEW_BRIDGE_JS).toContain(PICK_FRAME_JS);
    expect(PREVIEW_BRIDGE_JS).toContain("cmd.pick ? pick(cmd) : cmd.capture ? capture(cmd) : cmd.action ? act(cmd) : inspect(cmd)");
    expect(() => new Script(PREVIEW_BRIDGE_JS)).not.toThrow();
    // read-only: pick mode adds no markup-writing, attribute-writing or dynamic-code primitive
    expect(/innerHTML\s*=|outerHTML\s*=|insertAdjacentHTML|setAttribute\s*\(|appendChild|\.style\.|document\.write|\beval\s*\(|new\s+Function/.test(PICK_FRAME_JS)).toBe(false);
  });
});

describe("the renderer side (P-PICK.1)", () => {
  const detail = (over: Record<string, unknown> = {}) => ({
    selector: "button.buy-now", unique: true, tag: "button", label: "button.cta.buy-now", text: "Choose", html: "<button class=\"cta buy-now\">Choose</button>",
    htmlChars: 40, htmlTruncated: false, styles: { layout: { display: "flex" }, box: { width: "90px" } }, rect: { x: 300.4, y: 220, w: 90, h: 34 },
    scroll: { x: 0, y: 40 }, viewport: { w: 800, h: 600 }, hash: "", ...over,
  });

  test("parsePickResult narrows what the frame sends", () => {
    expect(parsePickResult(null)).toBeNull();
    expect(parsePickResult({ error: "boom", selector: "x" })).toBeNull();
    expect(parsePickResult(detail({ selector: "  " }))).toBeNull();
    const p = parsePickResult(detail({ html: "x".repeat(PICK_HTML_MAX + 500), htmlChars: 12, styles: { layout: { display: "flex", "Bad Prop": "x", width: 5 }, evil: { color: "red" } } }))!;
    expect(p.html.length).toBe(PICK_HTML_MAX);
    expect(p.htmlChars).toBe(PICK_HTML_MAX);
    expect(p.styles).toEqual({ layout: { display: "flex" } });
    expect(p.rect).toEqual({ x: 300, y: 220, w: 90, h: 34 });
    expect(parsePickRect({ x: "1", y: Number.NaN, w: -4, h: 9.6 })).toEqual({ x: 0, y: 0, w: 0, h: 10 });
  });

  test("the context document carries every part, with a fence the page HTML cannot close", () => {
    const p = parsePickResult(detail({ html: "<pre>````code````</pre>", htmlChars: 9000, htmlTruncated: true }))! as PickedElement;
    const doc = pickContextDoc(p, { page: "C:/work/site/index.html", note: "  make it bigger  ", shot: "attached as an image (picked-element-1.png)" });
    expect(doc).toContain("Page: C:/work/site/index.html");
    expect(doc).toContain("Selector: `button.buy-now`");
    expect(doc).toContain("Bounding box: x 300, y 220, 90 x 34 px (viewport 800 x 600, scrolled 0, 40)");
    expect(doc).toContain("Screenshot: attached as an image (picked-element-1.png)");
    expect(doc).toContain("Note from the user:\nmake it bigger");
    expect(doc).toContain("Layout:\n- display: flex");
    expect(doc).toContain("Box model:\n- width: 90px");
    expect(doc).toContain("## HTML (first 23 of 9,000 characters)");
    expect(doc).toContain("`````html\n<pre>````code````</pre>\n`````");
    const bare = pickContextDoc(parsePickResult(detail({ unique: false }))!, { page: "", note: " ", shot: "not captured" });
    expect(bare).not.toContain("Note from the user");
    expect(bare).toContain("(could not be confirmed unique on the page)");
  });

  test("file names are LUCID's own words, never page text", () => {
    expect(pickFileName(3)).toBe("picked-element-3.md");
    expect(pickShotName(3)).toBe("picked-element-3.png");
  });

  test("frame rects map through the preview's scale and border, and clip to what is visible", () => {
    expect(mapFrameRect({ x: 200, y: 100, w: 100, h: 40 }, { left: 100, top: 50, width: 400, offsetWidth: 800, clientLeft: 0, clientTop: 0 })).toEqual({ x: 200, y: 100, width: 50, height: 20 });
    expect(mapFrameRect({ x: 10, y: 10, w: 10, h: 10 }, { left: 0, top: 0, width: 300, offsetWidth: 300, clientLeft: 1, clientTop: 1 })).toEqual({ x: 11, y: 11, width: 10, height: 10 });
    expect(intersectRect({ x: 0, y: 0, width: 100, height: 100 }, { x: 50, y: 80, width: 100, height: 100 })).toEqual({ x: 50, y: 80, width: 50, height: 20 });
    expect(intersectRect({ x: 0, y: 0, width: 10, height: 10 }, { x: 20, y: 20, width: 5, height: 5 }).width).toBe(0);
  });

  // The browser build CSS-zooms #app (bridge.setZoom). The overlay's style px are then scaled by that zoom, so a window
  // rect written as-is landed 1.08x too big and shifted down-right (the first real-UI run of demo_p_pick_1 caught it).
  test("window rects convert into a CSS-zoomed overlay layer's own px", () => {
    const layer = { left: 800, top: 130, width: 864, offsetWidth: 800 }; // zoom 1.08
    const win = { x: 824.4, y: 546.9, width: 83.16, height: 33.48 };
    const r = toLayerRect(win, layer);
    // written back through the zoom, it lands exactly on the window rect
    expect(layer.left + r.x * 1.08).toBeCloseTo(win.x, 6);
    expect(layer.top + r.y * 1.08).toBeCloseTo(win.y, 6);
    expect(r.width * 1.08).toBeCloseTo(win.width, 6);
    expect(r.height * 1.08).toBeCloseTo(win.height, 6);
    const flat = toLayerRect(win, { left: 800, top: 130, width: 800, offsetWidth: 800 }); // no zoom: only the origin moves
    expect([flat.x, flat.y, flat.width, flat.height].map((v) => Math.round(v * 100) / 100)).toEqual([24.4, 416.9, 83.16, 33.48]);
  });

  test("Ctrl+Shift+C or Cmd+Shift+C toggles Pick; plain Ctrl+C does not", () => {
    const k = (o: { key?: string; ctrlKey?: boolean; metaKey?: boolean; altKey?: boolean; shiftKey?: boolean }) => ({ key: "C", ctrlKey: false, metaKey: false, altKey: false, shiftKey: false, ...o });
    expect(isPickShortcut(k({ ctrlKey: true, shiftKey: true }))).toBe(true);
    expect(isPickShortcut(k({ metaKey: true, shiftKey: true, key: "c" }))).toBe(true);
    expect(isPickShortcut(k({ ctrlKey: true, key: "c" }))).toBe(false);
    expect(isPickShortcut(k({ ctrlKey: true, shiftKey: true, altKey: true }))).toBe(false);
  });
});
