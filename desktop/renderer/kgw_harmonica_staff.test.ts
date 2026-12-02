// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG12 amended: the sheet music under the harmonica (staffRow in kgw_harmonica_ui.ts).

import { describe, expect, test } from "bun:test";
import { staffRow } from "./kgw_harmonica_ui.ts";

const noteYs = (html: string): number[] => [...html.matchAll(/<ellipse cx="[\d.]+" cy="([\d.-]+)"/g)].map((m) => Number(m[1]));

describe("staffRow", () => {
  test("notes climb the staff by pitch, middle C on a ledger line below it", () => {
    const { html } = staffRow([{ midi: 60, beats: 1 }, { midi: 64, beats: 1 }, { midi: 67, beats: 1 }, { midi: 72, beats: 1 }]);
    const ys = noteYs(html);
    expect(ys).toEqual([61, 54, 47, 36.5]); // C4 below the bottom line, E4 on it, G4 on the second line, C5 in the third space
    expect(html.split('class="kgw-harp-ledger"').length - 1).toBe(1); // only middle C needs one
  });

  test("a step's x grows with the beats before it, rests keep their place, and each note knows its breath", () => {
    const { html, xs } = staffRow([{ midi: 60, beats: 0.5 }, { midi: 0, beats: 1 }, { midi: 62, beats: 2 }]);
    expect(xs[1]! - xs[0]!).toBe(22);
    expect(xs[2]! - xs[1]!).toBe(27);
    expect(html).toContain('class="kgw-harp-sn rest" data-staff-i="1"');
    expect(html).toContain('data-staff-i="0" data-breath="blow"'); // C4: hole 1 blow
    expect(html).toContain('class="kgw-harp-sn hollow" data-staff-i="2" data-breath="draw"'); // D4: hole 1 draw, a half note
    expect(html).toContain('class="kgw-harp-flag"'); // the eighth note's flag
  });

  test("notes past two ledger lines up are drawn an octave down and marked 8va; sharps carry their sign", () => {
    const { html } = staffRow([{ midi: 96, beats: 1 }, { midi: 61, beats: 1 }]);
    expect(html).toContain(">8va<");
    expect(noteYs(html)[0]).toBe(12); // C7 drawn as C6
    expect(html).toContain("\u266F");
  });

  test("the row starts where it is told (the free-play trail moving on)", () => {
    expect(staffRow([{ midi: 60, beats: 1 }], 100).xs[0]).toBe(100);
  });
});
