// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/browser_snapshot.ts.
// - scripts: the fixed page scripts, byte for byte (the TS tests check they parse).
// - built: in = an action; out = the three scripts built from it and its freshness reference against PAGE.
// - is_action, is_page: the runtime narrowing.
import { BROWSER_POLICY_WORLD, MARKER_JS, MAX_ACTIONS, SNAPSHOT_JS, freshnessJs, freshnessOf, isBrowserAction, isBrowserPageShape, settleJs, targetJs, type BrowserAction, type BrowserPage } from "../../../../desktop/browser_snapshot.ts";
import { prng } from "./prng.ts";

const TEXTS = ["", "Go", "she said \"hi\" 'bye' `t` </script> \u2028\u2029 \\ ${x}", "a\u0000\u0001\b\t\n\f\r\u001f\u007f\u0085é🦀\ufeff"];
export const PAGE = {
  url: "https://one.test/", title: "One", w: 1180, h: 800, text: "hello", scroll: { y: 0.5, height: 2000 }, actions: [], marker: ["m", 1.5, null, "\u2028"], page_key: ["k", 2],
  guards: { "7": { tag: "BUTTON" }, "9": null, "-1": [1] }, omitted_actions: 0, fingerprint: "abc",
};

function actions(): BrowserAction[] {
  const r = prng(29);
  return Array.from({ length: 80 }, () => {
    const kind = r.pick(["click", "fill", "select", "scroll", "wait"] as const);
    const a: BrowserAction = { id: "e1", kind, label: r.pick(TEXTS) };
    if (kind !== "scroll" && kind !== "wait") a.node = r.pick([0, 1, 7, 9, -1, 42, 9_007_199_254_740_991]);
    if (kind === "scroll") a.delta = r.pick([560, -560, 1.5]);
    if (r.below(2)) a.value = r.pick(TEXTS);
    return a;
  });
}

const SHAPES: unknown[] = (() => {
  const r = prng(31);
  const values: unknown[] = [undefined, null, 0, 1, 1.5, -3, "1", "click", "fill", "scroll", "wait", "select", "navigate", "", true, [], {}, ["click"]];
  const out: unknown[] = [null, 3, "x", []];
  for (let i = 0; i < 300; i++) {
    const good: Record<string, unknown> = { id: "e1", kind: r.pick(["click", "fill", "select", "scroll", "wait"]), label: "L", node: 3, delta: 560 };
    for (let n = r.below(3); n > 0; n--) good[r.pick(["id", "kind", "label", "node", "delta"])] = r.pick(values);
    out.push(JSON.parse(JSON.stringify(good)));
  }
  return out;
})();

const PAGES: unknown[] = (() => {
  const r = prng(37);
  const values: unknown[] = [undefined, null, 0, "x", [], {}, false, ""];
  const out: unknown[] = [null, 3, "x", [], PAGE];
  for (let i = 0; i < 200; i++) {
    const good: Record<string, unknown> = structuredClone(PAGE);
    for (let n = 1 + r.below(2); n > 0; n--) good[r.pick(Object.keys(PAGE))] = r.pick(values);
    out.push(JSON.parse(JSON.stringify(good)));
  }
  return out;
})();

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  return {
    scripts: [{ in: null, out: { snapshot: SNAPSHOT_JS, marker: MARKER_JS, none: freshnessJs(null), world: BROWSER_POLICY_WORLD, max: MAX_ACTIONS } }],
    built: actions().map((a) => ({ in: { action: a, page: PAGE }, out: { fresh: freshnessJs(a) === MARKER_JS ? "marker" : freshnessJs(a), target: targetJs(a), settle: settleJs(a), of: freshnessOf(PAGE as unknown as BrowserPage, a) } })),
    is_action: SHAPES.map((v) => ({ in: v, out: isBrowserAction(v) })),
    is_page: PAGES.map((v) => ({ in: v, out: isBrowserPageShape(v) })),
  };
}
