// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential fixture for src/preview_pick.rs: the renderer half of desktop/preview_pick.ts over seeded
// inputs, plus the in-frame strings the Rust crate embeds. diff/gen.ts imports this; it also runs alone.

import { join } from "node:path";
import {
  PICK_CORE_JS, PICK_HTML_MAX, PICK_MODE_JS, intersectRect, isPickShortcut, mapFrameRect, parsePickRect, parsePickResult,
  pickContextDoc, pickFileName, pickHoverText, pickShotName, toLayerRect, type PickedElement,
} from "../../../../desktop/preview_pick.ts";

let seed = 0x91c4;
const rand = (n: number): number => {
  seed = (Math.imul(seed, 1103515245) + 12345) >>> 0;
  return (seed >>> 8) % n;
};
const pick = <T>(a: readonly T[]): T => a[rand(a.length)]!;

const numbers = [0, 1, -1, 2.5, -2.5, -0.4, -0.5, 0.49999999999999994, 9.6, 300.4, 1234567.5, 9007199254740993, 1e18, -1e9];
const junk: unknown[] = [null, true, false, "12", "", [], [1], {}, { x: 1 }];
const value = <T>(good: () => T): unknown => (rand(5) === 0 ? pick(junk) : good());
const number = (): unknown => value(() => (rand(3) === 0 ? rand(100000) / 16 : pick(numbers)));
const strings = ["", " ", "a", "button.cta", "#top > li:nth-of-type(2)", "\uFEFF padded \u00a0", "\u0085x\u0085", "é\u{1F600}", "`x`", "``` ```` ```", "line\nbreak", "p".repeat(300)];
const string = (): unknown => value(() => pick(strings));
const record = (fields: Record<string, () => unknown>): unknown => {
  if (rand(8) === 0) return pick(junk);
  const out: Record<string, unknown> = {};
  for (const [k, make] of Object.entries(fields)) if (rand(6) !== 0) out[k] = make();
  return out;
};
const rect = (): unknown => record({ x: number, y: number, w: number, h: number });
const props = ["display", "width", "z-index", "color", "a".repeat(40), "a".repeat(41), "Bad", "-x", "x y", "constructor", "margin"];
const group = (): unknown => {
  if (rand(6) === 0) return pick(junk);
  const out: Record<string, unknown> = {};
  // Sometimes past the 40 property cap.
  const n = rand(60) === 0 ? 60 : rand(5);
  for (let i = 0; i < n; i++) out[n === 60 ? `p-${String.fromCharCode(97 + (i % 26))}${"q".repeat(i / 26)}` : pick(props)] = value(() => pick(strings));
  return out;
};
const detail = (): unknown => record({
  selector: () => (rand(4) === 0 ? string() : (rand(20) === 0 ? "s".repeat(2100) : pick(["button", "#a", "  div  "]))),
  unique: () => pick([true, false, 1, "true"]),
  tag: () => (rand(5) === 0 ? "t".repeat(80) : string()),
  label: () => (rand(5) === 0 ? "l".repeat(90) : string()),
  text: () => (rand(5) === 0 ? "w".repeat(260) : string()),
  html: () => (rand(40) === 0 ? "h".repeat(PICK_HTML_MAX + rand(50)) : string()),
  htmlChars: () => value(() => pick([0, 3, 40, 4000, 9000, 1234567, -5, 2.5])),
  htmlTruncated: () => pick([true, false, "yes"]),
  styles: () => record({ layout: group, box: group, typography: group, colors: group, evil: group }),
  rect,
  scroll: () => record({ x: number, y: number }),
  viewport: () => record({ w: number, h: number }),
  hash: () => (rand(5) === 0 ? "#".repeat(250) : pick(["", "#plans"])),
  error: () => pick(["boom", "", 1, null]),
});

const plain = (p: PickedElement) => ({ ...p, styles: Object.entries(p.styles).map(([g, v]) => [g, Object.entries(v!)]) });
const contexts = [
  { page: "", note: "", shot: "not captured" },
  { page: "C:/site/index.html", note: "  bigger\n  please \uFEFF", shot: "attached as an image (picked-element-1.png)" },
  { page: "http://localhost/x", note: "\u0085", shot: "" },
];
// The Rust crate's one documented difference here: line breaks in one-line fields become a space. So `raw`
// keeps them and the TS is asked about the same message with them collapsed.
const oneLine = (v: unknown): unknown => (typeof v === "string" ? v.replace(/[\n\v\f\r\u0085\u2028\u2029]+/g, " ") : v);
const isRecord = (v: unknown): v is Record<string, unknown> => typeof v === "object" && v !== null && !Array.isArray(v);
const map = (v: unknown, f: (k: string, x: unknown) => unknown): unknown =>
  isRecord(v) ? Object.fromEntries(Object.entries(v).map(([k, x]) => [k, f(k, x)])) : v;
const flat = (raw: unknown): unknown => map(raw, (k, v) =>
  ["selector", "tag", "label", "text", "hash"].includes(k) ? oneLine(v)
    : k === "styles" ? map(v, (_, g) => map(g, (_, x) => oneLine(x))) : v);
const results = Array.from({ length: 300 }, () => {
  const raw = detail();
  // An `error` field that is a string rejects the pick; keep most cases free of it.
  if (raw && typeof raw === "object" && rand(4) !== 0) delete (raw as Record<string, unknown>).error;
  const p = parsePickResult(flat(raw));
  const ctx = pick(contexts);
  return { raw, out: p ? plain(p) : null, ctx, doc: p ? pickContextDoc(p, ctx) : null };
});

const size = (): number => pick([0, 1, -1, 0.5, 100, 300, 400, 800, 864, 1080.25, rand(5000) / 8]);
const winRect = () => ({ x: size(), y: size(), width: size(), height: size() });

await Bun.write(join(import.meta.dir, "..", "tests", "fixtures", "preview_pick.json"), JSON.stringify({
  core: PICK_CORE_JS,
  mode: PICK_MODE_JS,
  results,
  rects: Array.from({ length: 200 }, () => { const raw = rect(); return { raw, out: parsePickRect(raw), hover: pickHoverText("a.b", parsePickRect(raw)) }; }),
  mapped: Array.from({ length: 200 }, () => {
    const r = { x: size(), y: size(), w: size(), h: size() };
    const f = { left: size(), top: size(), width: size(), offsetWidth: size(), clientLeft: size(), clientTop: size() };
    return { r, f, out: mapFrameRect(r, f) };
  }),
  layered: Array.from({ length: 200 }, () => {
    const r = winRect();
    const layer = { left: size(), top: size(), width: size(), offsetWidth: size() };
    return { r, layer, out: toLayerRect(r, layer) };
  }),
  overlaps: Array.from({ length: 200 }, () => { const a = winRect(); const b = winRect(); return { a, b, out: intersectRect(a, b) }; }),
  keys: ["c", "C", "x", "", "cc", "\u0441", "Escape"].flatMap((key) => Array.from({ length: 16 }, (_, m) => {
    const e = { key, ctrlKey: !!(m & 1), metaKey: !!(m & 2), altKey: !!(m & 4), shiftKey: !!(m & 8) };
    return { ...e, out: isPickShortcut(e) };
  })),
  names: [0, 1, 42].map((n) => ({ n, file: pickFileName(n), shot: pickShotName(n) })),
}) + "\n");
