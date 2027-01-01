// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The differences between an old and a new dump that exceed the limits.
import type { Dump, Measured, Rgba } from "./types.ts";

/** Position, size, line height, text inset and corner radius, in px. */
export const PX_LIMIT = 4;
/** Text size in px. */
export const TEXT_LIMIT = 0.5;
/** CIE76 distance (Euclidean in CIELAB, D65); about 2.3 is one just noticeable difference. */
export const DELTA_E_LIMIT = 2.3;

export interface Difference {
  element: string;
  what: string;
  old: string;
  new: string;
}

function lab(c: Rgba): [number, number, number] {
  const lin = [0, 1, 2].map((i) => {
    const v = c[i] / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  const xyz = [
    (0.4124 * lin[0] + 0.3576 * lin[1] + 0.1805 * lin[2]) / 0.95047,
    0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2],
    (0.0193 * lin[0] + 0.1192 * lin[1] + 0.9505 * lin[2]) / 1.08883,
  ].map((t) => (t > 216 / 24389 ? Math.cbrt(t) : (24389 / 27 * t + 16) / 116));
  return [116 * xyz[1] - 16, 500 * (xyz[0] - xyz[1]), 200 * (xyz[1] - xyz[2])];
}

export function deltaE(a: Rgba, b: Rgba): number {
  const x = lab(a), y = lab(b);
  return Math.hypot(x[0] - y[0], x[1] - y[1], x[2] - y[2]);
}

const hex = (c: Rgba) => "#" + c.slice(0, 3).map((v) => Math.round(v).toString(16).padStart(2, "0")).join("");
const n = (v: number) => String(Math.round(v * 10) / 10);
/** "Inter SemiBold", "Ubuntu-Light" and "Inter" name their family the same way. */
const family = (f: string) => f.split(",")[0].replace(/["']/g, "").replace(/[- ](Thin|ExtraLight|Light|Regular|Medium|SemiBold|Bold|ExtraBold|Black)$/i, "").trim().toLowerCase();

function element(name: string, a: Measured, b: Measured): Difference[] {
  const out: Difference[] = [];
  const add = (what: string, old: string, neu: string) => out.push({ element: name, what, old, new: neu });
  const px = (what: string, x: number | null | undefined, y: number | null | undefined) => {
    if (x != null && y != null && Math.abs(x - y) > PX_LIMIT) add(what, n(x), n(y));
  };
  const colour = (what: string, x: Rgba | null | undefined, y: Rgba | null | undefined) => {
    if (x && y && deltaE(x, y) > DELTA_E_LIMIT) add(`${what} (dE ${n(deltaE(x, y))})`, hex(x), hex(y));
  };
  for (const k of ["x", "y", "w", "h"] as const) px(k, a[k], b[k]);
  px("corner radius", a.radius, b.radius);
  colour("background", a.background, b.background);
  if (!!a.border !== !!b.border) add("border", a.border ? `${n(a.border.width)}px ${hex(a.border.color)}` : "none", b.border ? `${n(b.border.width)}px ${hex(b.border.color)}` : "none");
  else colour("border colour", a.border?.color, b.border?.color);
  if (!!a.shadow !== !!b.shadow) add("shadow", a.shadow ? "yes" : "none", b.shadow ? "yes" : "none");
  if (a.text && b.text) {
    if (Math.abs(a.text.size - b.text.size) > TEXT_LIMIT) add("text size", n(a.text.size), n(b.text.size));
    if (a.text.weight !== b.text.weight) add("font weight", String(a.text.weight), String(b.text.weight));
    const x = family(a.text.used ?? a.text.family), y = family(b.text.used ?? b.text.family);
    if (x !== y) add("font family", x, y);
    px("line height", a.text.lineHeight, b.text.lineHeight);
    px("text inset x", a.text.inset?.[0], b.text.inset?.[0]);
    px("text inset y", a.text.inset?.[1], b.text.inset?.[1]);
    colour("text colour", a.text.color, b.text.color);
  } else if (a.text || b.text) add("text", a.text ? `"${a.text.sample}"` : "none", b.text ? `"${b.text.sample}"` : "none");
  return out;
}

/** An element missing on one side, or on both, is a difference, never a skip. */
export function compare(oldDump: Dump, newDump: Dump): Difference[] {
  const names = new Set([...Object.keys(oldDump.elements), ...Object.keys(newDump.elements)]);
  const out: Difference[] = [];
  for (const name of names) {
    const a = oldDump.elements[name], b = newDump.elements[name];
    if (a?.error || b?.error) out.push({ element: name, what: "manifest error", old: a?.error ?? "", new: b?.error ?? "" });
    else if (!a || !b) out.push({ element: name, what: "missing", old: a ? "present" : "missing", new: b ? "present" : "missing" });
    else out.push(...element(name, a, b));
  }
  return out;
}
