// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The small DOM model and the independent selector matcher of desktop/preview_pick.test.ts, for running the
// embedded in-frame JavaScript. tests/ts_preview_pick.rs puts PICK_CORE_JS and PICK_FRAME_JS above this file.

const { runInNewContext, createContext, runInContext, Script } = require("node:vm");

function h(tag, attrs = {}, ...kids) {
  const children = kids.filter((k) => typeof k !== "string");
  const text = kids.map((k) => (typeof k === "string" ? k : k.textContent)).join("");
  const n = {
    nodeType: 1, tagName: tag.toUpperCase(), localName: tag, attrs, children, parentElement: null, parentNode: null, textContent: text,
    outerHTML: `<${tag}>${text}</${tag}>`, box: { left: 10, top: 20, width: 120, height: 32 },
    getAttribute: (name) => (Object.hasOwn(attrs, name) ? attrs[name] : null),
    getBoundingClientRect: () => n.box,
  };
  for (const c of children) { c.parentElement = n; c.parentNode = n; }
  return n;
}
const doc = (root) => ({ documentElement: root });
function all(root) {
  const out = [];
  const walk = (e) => { out.push(e); e.children.forEach(walk); };
  walk(root);
  return out;
}

function readIdent(s, i) {
  let out = "";
  while (i < s.length) {
    const c = s[i];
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
function parseCompound(s) {
  const st = {};
  let i = 0;
  if (s[0] === "#") { [st.id, i] = readIdent(s, 1); return st; }
  [st.tag, i] = readIdent(s, 0);
  while (i < s.length) {
    if (s[i] === "[") {
      const m = /^\[([a-z-]+)="((?:[^"\\]|\\.)*)"\]/.exec(s.slice(i));
      if (!m) throw new Error(`bad attribute in ${s}`);
      st.attr = [m[1], m[2].replace(/\\(.)/g, "$1")]; i += m[0].length;
    } else if (s[i] === ".") { [st.cls, i] = readIdent(s, i + 1); }
    else if (s.startsWith(":nth-of-type(", i)) { const m = /^:nth-of-type\((\d+)\)/.exec(s.slice(i)); st.nth = Number(m[1]); i += m[0].length; }
    else throw new Error(`unexpected "${s.slice(i)}" in ${s}`);
  }
  return st;
}
function nthOfType(e) {
  const p = e.parentElement;
  if (!p) return 1;
  return p.children.filter((k) => k.localName === e.localName).indexOf(e) + 1;
}
function stepHit(e, st) {
  if (st.id !== undefined) return e.getAttribute("id") === st.id;
  if (e.localName !== st.tag) return false;
  if (st.attr && e.getAttribute(st.attr[0]) !== st.attr[1]) return false;
  if (st.cls && !(e.getAttribute("class") ?? "").split(/\s+/).includes(st.cls)) return false;
  if (st.nth && nthOfType(e) !== st.nth) return false;
  return true;
}
function query(root, selector) {
  const steps = selector.split(" > ").map(parseCompound);
  return all(root).filter((e) => {
    let cur = e;
    for (let i = steps.length - 1; i >= 0; i--) { if (!cur || !stepHit(cur, steps[i])) return false; cur = cur.parentElement; }
    return true;
  });
}

const core = runInNewContext(`${PICK_CORE_JS}\n;({ pickSelector, pickRender, pickCapHtml, pickStyles, pickLabel })`, {});
const selectorOf = (el, root) => core.pickRender(core.pickSelector(el, doc(root)));

function pricingPage() {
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

// The frame as the bridge runs it: PICK_FRAME_JS in a context with a window that records what it posts.
function frame(root, select = (s) => query(root, s), styles = (p) => (p === "display" ? "inline-block" : ""), scrollY = 40, hash = "#plans") {
  const listeners = {};
  const posted = [];
  const win = {
    addEventListener: (t, fn) => { (listeners[t] ??= []).push(fn); },
    // A real frame structured-clones the message, so the page's `toJSON` plays no part.
    parent: { postMessage: (m) => { posted.push(structuredClone(m)); } },
    getComputedStyle: () => ({ getPropertyValue: styles }),
    scrollX: 0, scrollY, innerWidth: 800, innerHeight: 600, location: { hash },
  };
  const ctx = createContext({ window: win, document: { documentElement: root, querySelectorAll: select } });
  runInContext(PICK_FRAME_JS, ctx);
  const fire = (type, target, extra = {}) => {
    const calls = [];
    const ev = { type, target, cancelable: true, key: "", ...extra, preventDefault: () => calls.push("preventDefault"), stopPropagation: () => calls.push("stopPropagation"), stopImmediatePropagation: () => calls.push("stopImmediatePropagation") };
    for (const fn of listeners[type] ?? []) fn(ev);
    return calls;
  };
  const run = (code) => JSON.parse(JSON.stringify(runInContext(code, ctx) ?? null));
  return { posted, fire, run };
}
