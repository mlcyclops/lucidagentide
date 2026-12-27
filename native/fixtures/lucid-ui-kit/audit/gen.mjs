// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// Golden fixtures for the Rust box audit (lucid-ui-kit src/audit.rs).
// Runs the real `auditBoxes` from desktop/scripts/demo_p_spacing_1.mjs over a tiny fake DOM, so the
// expected violations come from the TS spec itself, not a re-port.
// Run from the repo root: bun native/fixtures/lucid-ui-kit/audit/gen.mjs > native/fixtures/lucid-ui-kit/audit/cases.json

import { auditBoxes, MIN_GAP } from "../../../../desktop/scripts/demo_p_spacing_1.mjs";

// spec: { tag, id, rect: [l, t, r, b], kind: "field" | "control" | "card" | "group", parent?, collapsed?, header? }
function run(specs) {
  const body = { tagName: "BODY", parentElement: null };
  const all = [];
  const root = mk({ tag: "div", id: "root", rect: [0, 0, 2000, 2000], kind: "group" }, body);
  const byId = new Map();
  function mk(s, parent) {
    const [l, t, r, b] = s.rect;
    const e = {
      spec: s, tagName: s.tag.toUpperCase(), id: s.id, classList: [], textContent: "", parentElement: parent,
      getAttribute: () => null,
      getBoundingClientRect: () => ({ left: l, top: t, right: r, bottom: b, width: r - l, height: b - t }),
      contains(o) { for (let a = o; a; a = a.parentElement) if (a === e) return true; return false; },
      closest(sel) {
        if (sel !== "button") return null;
        for (let a = e; a && a !== body; a = a.parentElement) if (a.tagName === "BUTTON") return a;
        return null;
      },
      matches(sel) {
        if (sel.startsWith("input:not")) return ["INPUT", "SELECT", "TEXTAREA"].includes(e.tagName);
        if (sel === "input, textarea") return ["INPUT", "TEXTAREA"].includes(e.tagName);
        if (sel === ".set-coll, .set-sec, .set-tile") return s.kind === "card";
        if (sel === ".set-coll:not(.open)") return s.kind === "card" && s.collapsed === true;
        throw new Error(`unhandled selector ${sel}`);
      },
      querySelector(sel) {
        if (sel !== ":scope > .set-coll-h") throw new Error(`unhandled selector ${sel}`);
        return s.header === undefined ? null : { getBoundingClientRect: () => ({ height: s.header }) };
      },
      get children() { return all.filter((c) => c.parentElement === e); },
    };
    return e;
  }
  for (const s of specs) {
    const e = mk(s, s.parent ? byId.get(s.parent) : root);
    byId.set(s.id, e);
    all.push(e);
  }
  root.querySelectorAll = (sel) => (sel === "*" ? all : all.filter((e) => e.matches(sel)));
  const line = { w: "1px", st: "solid", c: "rgb(1, 2, 3)" }, none = { w: "0px", st: "none", c: "rgba(0, 0, 0, 0)" };
  globalThis.document = { body, querySelector: (sel) => (sel === "#x" ? root : null) };
  globalThis.getComputedStyle = (e) => {
    const k = e.spec?.kind;
    const b = k === "card" || e.tagName === "BUTTON" ? line : none;
    const st = { overflowX: "visible", overflowY: "visible", visibility: "visible", opacity: "1", display: "block",
      backgroundColor: e.tagName === "BUTTON" ? "rgb(1, 2, 3)" : "rgba(0, 0, 0, 0)" };
    for (const side of ["Top", "Bottom", "Left", "Right"]) {
      st[`border${side}Width`] = b.w; st[`border${side}Style`] = b.st; st[`border${side}Color`] = b.c;
    }
    return st;
  };
  const out = auditBoxes("#x", MIN_GAP);
  const boxes = specs.filter((s) => s.kind !== "group").map((s) => ({
    name: `${s.tag}#${s.id}`,
    rect: s.rect,
    kind: s.kind,
    parent: ((p) => (p && p.kind !== "group" ? `${p.tag}#${p.id}` : null))(specs.find((p) => p.id === s.parent)),
    group: s.kind === "card" ? `div#${s.parent}` : null,
    header: s.kind === "card" && s.collapsed ? s.header : null,
  }));
  return { boxes, expected: out };
}

const g = (id) => ({ tag: "div", id, rect: [0, 0, 1000, 1000], kind: "group" });
const cases = {
  good: [
    { tag: "input", id: "name", rect: [10, 10, 310, 40], kind: "field" },
    { tag: "input", id: "email", rect: [10, 50, 310, 80], kind: "field" },
    { tag: "button", id: "save", rect: [320, 50, 400, 80], kind: "control" },
    g("list"),
    { tag: "section", id: "c1", rect: [10, 100, 400, 150], kind: "card", parent: "list", collapsed: true, header: 50 },
    { tag: "section", id: "c2", rect: [10, 162, 400, 212], kind: "card", parent: "list", collapsed: true, header: 50 },
    { tag: "button", id: "inner", rect: [20, 110, 100, 140], kind: "control", parent: "c1" },
  ],
  touch_h: [
    { tag: "button", id: "a", rect: [10, 10, 90, 40], kind: "control" },
    { tag: "button", id: "b", rect: [91, 10, 170, 40], kind: "control" },
    { tag: "button", id: "c", rect: [176, 10, 250, 40], kind: "control" },
  ],
  touch_v_and_overlap: [
    { tag: "input", id: "a", rect: [10, 10, 200, 40], kind: "field" },
    { tag: "select", id: "b", rect: [10, 44, 200, 74], kind: "control" },
    { tag: "button", id: "c", rect: [150, 60, 260, 90], kind: "control" },
    { tag: "button", id: "tiny", rect: [0, 0, 7, 7], kind: "control" },
    { tag: "button", id: "edge", rect: [198, 0, 260, 30], kind: "control" },
  ],
  width: [
    { tag: "input", id: "name", rect: [10, 10, 330, 40], kind: "field" },
    { tag: "textarea", id: "bio", rect: [11, 50, 310, 120], kind: "field" },
    { tag: "input", id: "far", rect: [10, 200, 100, 230], kind: "field" },
    { tag: "input", id: "near", rect: [10, 240, 102, 270], kind: "field" },
    { tag: "select", id: "sel", rect: [10, 280, 50, 310], kind: "control" },
  ],
  rhythm: [
    g("list"),
    { tag: "section", id: "c1", rect: [10, 10, 400, 64], kind: "card", parent: "list", collapsed: true, header: 54 },
    { tag: "section", id: "c2", rect: [10, 76, 400, 111], kind: "card", parent: "list", collapsed: true, header: 35 },
    { tag: "section", id: "c3", rect: [10, 131, 400, 300], kind: "card", parent: "list", header: 40 },
    { tag: "section", id: "c4", rect: [10, 312.4, 400, 360], kind: "card", parent: "list" },
    g("other"),
    { tag: "section", id: "o1", rect: [500, 10, 700, 60], kind: "card", parent: "other" },
    { tag: "section", id: "o2", rect: [500, 72, 700, 120], kind: "card", parent: "other" },
    { tag: "section", id: "o3", rect: [500, 132.6, 700, 180], kind: "card", parent: "other" },
  ],
};

const result = Object.fromEntries(Object.entries(cases).map(([k, v]) => [k, run(v)]));
console.log(JSON.stringify({ min_gap: MIN_GAP, cases: result }, null, 2));
