// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for native/crates/lucid-ui-kit/src/widgets: calls the TypeScript originals and dumps
// inputs and outputs as JSON next to this script, plus the generated icon table the Rust crate compiles.
// Run from the repo root: bun native/fixtures/lucid-ui-kit/widgets/gen.ts
// JSON has no Infinity or NaN: Infinity is written as null, NaN as the string "NaN".

import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

import { placePopover, popoverLayer } from "../../../../desktop/renderer/popover_place.ts";
import { parseTip, tipEsc, tipName, tipValue } from "../../../../desktop/renderer/tip_text.ts";
import { advance, closeLife, collapsedSlots, expandedSlots, fraction, overflow, startLife, ticking, touch, type Life } from "../../../../desktop/renderer/toast_stack.ts";
import { longPressMoved, menuItemsFor, readonlyMenuItemsFor, spliceText } from "../../../../desktop/renderer/ctxmenu.ts";
import { iconBody } from "../../../../desktop/renderer/icons.ts";
import { clamp01, esc, fmtNum, fmtUSD, goodColor, loadColor, pct } from "../../../../desktop/renderer/format.ts";
import { anchorTop, belowFold, chatTakesUpScroll, nextFollow, pageDownTarget, pageStep, readingAnchor, shouldShowJump } from "../../../../desktop/renderer/scroll_jump.ts";
import { rankPalette } from "../../../../desktop/renderer/palette_rank.ts";
import { diffStat, lineDiff, patchLineType, patchStat } from "../../../../desktop/renderer/linediff.ts";

const dir = import.meta.dir;
const num = (n: number): number | string | null => (Number.isNaN(n) ? "NaN" : n === Infinity ? null : n);
const save = (name: string, data: unknown): void => writeFileSync(join(dir, `${name}.json`), JSON.stringify(data, null, 1) + "\n");

// popover_place
const anchors = [
  { top: 594, bottom: 634, left: 456 }, { top: 60, bottom: 96, left: 40 }, { top: 300, bottom: 340, left: 10 },
  { top: 820, bottom: 850, left: 1200 }, { top: 5, bottom: 20, left: -30 }, { top: 400, bottom: 440, left: 600 },
];
const cards = [{ width: 236, height: 100 }, { width: 236, height: 900 }, { width: 400, height: 420 }, { width: 2000, height: 10 }];
const place: unknown[] = [];
for (const anchor of anchors) for (const card of cards) for (const prefer of [undefined, "above", "below"] as const) {
  for (const extra of [{}, { gap: 0, margin: 0 }, { gap: 4, margin: 30 }]) {
    const input = { anchor, card, viewport: { width: 1270, height: 860 }, prefer, ...extra };
    place.push({ input, output: placePopover(input) });
  }
}
const layers = [[], [Number.NaN, 3, 250, Number.NaN], [Number.NaN, 55, 5], [95], [5000], [94], [Infinity], [-Infinity, 120]];
save("popover_place", { place, layer: layers.map((z) => ({ input: z.map(num), output: popoverLayer(z) })) });

// tip_text
const raws = ["", "Edit this file", "Ask Lucid|A side conversation", "T|a|b", "a\\|b", "A \\| B|desc", "   |  ", "  Send  ", "|x", "x|", "\\\\|y", "C:\\Users\\me\\repo", "\u00e9t\u00e9|\u{1F600}"];
const pairs: Array<[string, string | undefined]> = [["x|y", "p|q"], ["only|one", undefined], ["Label", ""], ["", undefined], ["a", "b"], ["C:\\path", undefined]];
save("tip_text", {
  parse: raws.map((raw) => ({ raw, ...parseTip(raw), name: tipName(raw), esc: tipEsc(raw) })),
  value: pairs.map(([title, desc]) => ({ title, desc: desc ?? null, value: tipValue(title, desc) })),
});

// toast_stack
const heightSets = [[], [80], [80, 120, 50, 60], [70, 70, 70, 70, 70], [80, 120, 50, 64], [80, 120, 50, 60, 70], [400, 50], [33.5, 90.25, 12]];
const avails = [null, 260, 100, 1000, 0];
const lifeJson = (l: Life) => ({ phase: l.phase, total: num(l.total), left: num(l.left), fade: num(l.fade), fraction: fraction(l), ticking: ticking(l) });
const scripts: Array<{ timeout: number | null; steps: Array<[string, number, boolean]> }> = [
  { timeout: 1000, steps: [["advance", 400, false], ["advance", 600, false], ["advance", 699, false], ["advance", 1, false]] },
  { timeout: 1000, steps: [["advance", 1100, false]] },
  { timeout: 1000, steps: [["advance", 1750, false]] },
  { timeout: 1000, steps: [["advance", 300, false], ["advance", 5000, true], ["advance", 650, false], ["advance", 50, false]] },
  { timeout: null, steps: [["advance", 1e9, false], ["touch", 0, false], ["close", 0, false]] },
  { timeout: 0, steps: [["advance", 1e9, false]] },
  { timeout: -5, steps: [["advance", 10, true]] },
  { timeout: 500, steps: [["advance", 600, false], ["touch", 0, false], ["advance", 1e9, false], ["advance", 1e9, true], ["close", 0, false]] },
  { timeout: 500, steps: [["touch", 0, false], ["advance", 500, false], ["advance", 700, true]] },
  { timeout: 500, steps: [["close", 0, false], ["touch", 0, false], ["advance", 1e9, false]] },
  { timeout: 10, steps: [["advance", 10, false], ["advance", 700, false], ["close", 0, false]] },
];
save("toast_stack", {
  collapsed: heightSets.map((h) => ({ heights: h, slots: collapsedSlots(h) })),
  expanded: heightSets.flatMap((h) => avails.map((a) => ({ heights: h, avail: a, slots: expandedSlots(h, a ?? Infinity) }))),
  overflow: [0, 1, 5, 6, 8, 100].map((n) => ({ alive: n, drop: overflow(n) })),
  lives: scripts.map(({ timeout, steps }) => {
    let l = startLife(timeout ?? undefined);
    const after = [lifeJson(l)];
    for (const [op, dt, held] of steps) {
      l = op === "advance" ? advance(l, dt, held) : op === "touch" ? touch(l) : closeLife(l);
      after.push(lifeJson(l));
    }
    return { timeout, steps, after };
  }),
});

// ctxmenu
const bools = [false, true];
save("ctxmenu", {
  items: bools.flatMap((editable) => bools.flatMap((hasSelection) => bools.map((secret) => ({ state: { editable, hasSelection, secret }, items: menuItemsFor({ editable, hasSelection, secret }) })))),
  readonly: bools.flatMap((inCode) => bools.flatMap((hasSelection) => bools.map((inMessage) => ({ state: { inCode, hasSelection, inMessage }, items: readonlyMenuItemsFor({ inCode, hasSelection, inMessage }) })))),
  splice: ([["hello world", 5, 5, ","], ["hello world", 6, 11, "there"], ["hello world", 5, 11, ""], ["abc", 2, 1, "X"], ["abc", -5, 99, "X"], ["", 0, 0, ""], ["abc", 3, 3, "\u00e9"], ["abc", 0, 3, ""], ["abc", 1, 1, ""]] as const)
    .map(([value, start, end, insert]) => ({ value, start, end, insert, out: spliceText(value, start, end, insert) })),
  longPress: [[0, 0], [6, 8], [7, 8], [0, -11], [10, 0], [-7.1, 7.1]].map(([dx, dy]) => ({ dx, dy, moved: longPressMoved(dx!, dy!) })),
});

// icons: the glyph table straight from icons.ts (RAW is private, so its keys come from the source text).
const names = [...readFileSync(join(dir, "../../../../desktop/renderer/icons.ts"), "utf8").matchAll(/^  ([A-Za-z0-9]+):/gm)].map((m) => m[1]!);
const icons = names.map((name) => ({ name, body: iconBody(name) }));
save("icons", { icons, unknown: iconBody("no-such-glyph") });
const rustStr = (s: string): string => JSON.stringify(s);
writeFileSync(join(dir, "../../../crates/lucid-ui-kit/src/widgets/icons_table.rs"),
  `// Copyright (c) 2026 TechLead 187 LLC\n// SPDX-License-Identifier: BUSL-1.1\n\n// Generated by native/fixtures/lucid-ui-kit/widgets/gen.ts from desktop/renderer/icons.ts. Do not edit.\n\n`
  + `/// Every glyph of \`icons.ts\` \`RAW\`, in source order: name and its 24x24 SVG body markup.\n`
  + `#[rustfmt::skip]
pub(super) const ICONS: &[(&str, &str)] = &[\n${icons.map((i) => `    (${rustStr(i.name)}, ${rustStr(i.body)}),`).join("\n")}\n];\n`);

// format
const nums = [0, 0.4, 0.5, 1.5, 2.5, -0.5, -1.5, 999.4, 999.5, 1000, 1049, 1050, 1250, 999_999, 1_000_000, 1_234_567, -2500, -3_500_000, Number.NaN, Infinity, 0.005, 0.015, 1.005, 12.345, -1.255];
save("format", {
  fmtNum: nums.map((n) => ({ n: num(n), out: fmtNum(n) })),
  fmtUSD: nums.map((n) => ({ n: num(n), out: fmtUSD(n) })),
  ramps: [-1, 0, 0.32, 0.33, 0.5, 0.66, 0.69, 0.7, 0.89, 0.9, 1, 2, Number.NaN].map((f) => ({ f: num(f), clamp01: clamp01(f), pct: pct(f), load: loadColor(f), good: goodColor(f) })),
  esc: ["", "plain", "<a href=\"x\">&amp;</a>", "it's", "\u00e9<"].map((s) => ({ s, out: esc(s) })),
});

// scroll_jump
const metrics = [[1000, 0, 400], [1000, 600, 400], [1000, 900, 400], [0, 0, 0], [Number.NaN, 0, 400], [1000, Number.NaN, 400], [1000, 0, 900], [1000, 0, 800], [1000, 0, 860], [280, 0, 180], [2000, 0, 400], [500, 400, 400], [Number.NaN, Number.NaN, Number.NaN], [1900, 600, 400], [1000, 560, 400], [900, 300, 400], [1000, 580, 400], [2000, 400, 400]];
const m = ([scrollHeight, scrollTop, clientHeight]: number[]) => ({ scrollHeight: scrollHeight!, scrollTop: scrollTop!, clientHeight: clientHeight! });
const mj = (a: number[]) => a.map(num);
const boxes = [{ key: "u:hi", top: 0, height: 100 }, { key: "a:hello", top: 100, height: 300 }, { key: "u:ok", top: 400, height: 50 }, { key: "a:done", top: 450, height: 200 }, { key: "u:ok", top: 650, height: 50 }];
save("scroll_jump", {
  metrics: metrics.map((a) => ({
    m: mj(a), below: belowFold(m(a)),
    show: [undefined, 28, Number.NaN, -50].map((t) => ({ threshold: t === undefined ? null : num(t), out: shouldShowJump(m(a), t) })),
    pageDown: [28, Number.NaN, 0].map((lh) => ({ lineHeight: num(lh), out: pageDownTarget(m(a), lh) })),
    follow: [true, false].flatMap((following) => [600, 300, Number.NaN].flatMap((prevTop) => [true, false].map((user) => ({ following, prevTop: num(prevTop), user, out: nextFollow(following, prevTop, m(a), user) })))),
  })),
  pageStep: [[400, 28, 80], [180, 18, 80], [60, 18, 80], [400, Number.NaN, 80], [Number.NaN, Number.NaN, 80], [100, 10, Number.NaN], [100, 10, 0], [100, 10, -5], [-50, -10, 80]].map(([c, l, s]) => ({ clientHeight: num(c!), lineHeight: num(l!), minStep: num(s!), out: pageStep(c!, l!, s!) })),
  upScroll: [
    { chatTop: 5000, chain: [{ scrollTop: 200, scrollHeight: 600, clientHeight: 120, overflowY: "auto" }] },
    { chatTop: 5000, chain: [] },
    { chatTop: 5000, chain: [{ scrollTop: 200, scrollHeight: 600, clientHeight: 120, overflowY: "visible" }] },
    { chatTop: 5000, chain: [{ scrollTop: 10, scrollHeight: 120, clientHeight: 120, overflowY: "auto" }] },
    { chatTop: 5000, chain: [{ scrollTop: 10, scrollHeight: 122, clientHeight: 120, overflowY: "scroll" }] },
    { chatTop: 5000, chain: [{ scrollTop: 10, scrollHeight: 600, clientHeight: 120, overflowY: "overlay auto" }] },
    { chatTop: 0, chain: [] },
    { chatTop: -3, chain: [] },
  ].map((c) => ({ ...c, out: chatTakesUpScroll(c.chatTop, c.chain) })),
  anchors: {
    boxes,
    reading: [0, 99, 100, 250, 660, 700, 5000, -20].map((top) => ({ scrollTop: top, out: readingAnchor(boxes, top) })),
    tops: [
      { boxes: boxes.slice(1).map((b) => ({ ...b, top: b.top - 100 })), anchor: { key: "a:hello", index: 1, offset: 150 } },
      { boxes, anchor: { key: "u:ok", index: 4, offset: 10 } },
      { boxes, anchor: { key: "u:ok", index: 3, offset: 0 } },
      { boxes, anchor: { key: "u:ok", index: 0, offset: -500 } },
      { boxes: boxes.slice(2), anchor: { key: "a:hello", index: 1, offset: 10 } },
    ].map((c) => ({ ...c, out: anchorTop(c.boxes, c.anchor) })),
  },
});

// palette_rank
const items = [
  { title: "Open Security panel", hint: "panel" },
  { title: "Settings: Theme", hint: "Appearance", keywords: "light and dark/theme/dark/light/color" },
  { title: "Security", hint: "view", keywords: "Findings, quarantine & approvals" },
  { title: "New session" },
  { title: "Settings: Workspace", hint: "Workspace & profile", keywords: "folder/repo/git" },
  { title: "Reset theater" },
  { title: "Settings: Vault destinations (Enterprise)" },
  { title: "Settings: Credential vault" },
  { title: "Help with local logs", hint: "command" },
  { title: "Settings: Personalization", hint: "Appearance", keywords: "accent color/wallpaper/background image/display name/avatar/greeting/windows hello" },
  { title: "openSecurityPanel", hint: "camel_case-id" },
  { title: "Zo\u00eb \u00c9t\u00e9 caf\u00e9", keywords: "unicode" },
];
const queries = ["", "  ", "secur", "osp", "pso", "quarantine", "repo", "dark theme", "dark zebra", "set the", "vault", "zzzq", "hello", "SECURITY", "  New  ", "panel", "s", "se th", "case", "id", "caf\u00e9", "\u00e9t\u00e9", "o s p", "the", "ap"];
save("palette_rank", { items, cases: queries.map((q) => ({ query: q, titles: rankPalette(items, q).map((i) => i.title) })) });

// linediff
const diffs: Array<[string, string]> = [["a\nb\nc", "a\nB\nc"], ["a\nb", "a\nb\nc\nd"], ["a\nb\nc", "a"], ["x\ny", "x\ny"], ["a\n", "a\n"], ["", "a\nb"], ["a\nb", ""], ["a\nc", "a\nb\nc"], ["", ""], ["\n", "\n\n"], ["a\nb\na\nb", "b\na\nb\na"], ["one\r\ntwo", "one\ntwo"], ["x\n\ny\n", "x\ny"]];
const patches = ["+<h1>Hi</h1>", "-<h1>Old</h1>", "\u2212removed", "[C:/x.html#1B0F]", "SWAP 5.=5:", "  unchanged", "", "@@ -1 +1 @@", "KEEPER", "+-", "INSERT", "ins"];
save("linediff", {
  diffs: diffs.map(([a, b]) => { const rows = lineDiff(a, b); return { old: a, new: b, rows, stat: diffStat(rows) }; }),
  lines: patches.map((line) => ({ line, type: patchLineType(line) })),
  patches: ["[file#ab]\nSWAP 5.=5:\n-old line\n+new line\n+extra", "", "+a\n\u2212b\n-c\nctx"].map((p) => ({ patch: p, stat: patchStat(p) })),
});
