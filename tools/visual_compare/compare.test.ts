// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import { compare, deltaE } from "./compare.ts";
import type { Dump, Measured } from "./types.ts";

const box = (over: Partial<Measured> = {}): Measured => ({
  x: 20, y: 40, w: 120, h: 32, background: [48, 96, 192, 1], radius: 8,
  text: { sample: "Send", size: 14, weight: 400, family: "Inter", color: [255, 255, 255, 1] }, ...over,
});
const dump = (elements: Dump["elements"]): Dump => ({ side: "old", screen: "t", theme: "lucid-dark", width: 1440, height: 900, elements, problems: [] });
const whats = (a: Dump, b: Dump) => compare(a, b).map((d) => d.what.replace(/ \(.*/, ""));

describe("visual compare", () => {
  test("identical input reports nothing", () => {
    expect(compare(dump({ send: box() }), dump({ send: box() }))).toEqual([]);
  });

  test("a 6 px shift and a colour step are reported; 4 px and an invisible step are not", () => {
    expect(whats(dump({ send: box() }), dump({ send: box({ x: 26, background: [72, 120, 216, 1] }) }))).toEqual(["x", "background"]);
    expect(whats(dump({ send: box() }), dump({ send: box({ x: 24, background: [49, 97, 193, 1] }) }))).toEqual([]);
  });

  test("text size over half a px, weight and family are reported", () => {
    const text = { ...box().text!, size: 15, weight: 300, family: "Ubuntu-Light" };
    expect(whats(dump({ send: box() }), dump({ send: box({ text }) }))).toEqual(["text size", "font weight", "font family"]);
  });

  test("an element missing on either side or both is a finding", () => {
    expect(whats(dump({ a: box(), b: null, c: null }), dump({ a: null, b: box(), c: null }))).toEqual(["missing", "missing", "missing"]);
  });

  test("deltaE is zero for equal colours and 100 from black to white", () => {
    expect(deltaE([10, 20, 30, 1], [10, 20, 30, 1])).toBe(0);
    expect(Math.round(deltaE([0, 0, 0, 1], [255, 255, 255, 1]))).toBe(100);
  });
});
