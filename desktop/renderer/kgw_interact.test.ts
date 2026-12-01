// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG3 (ADR-0709): the Knowledge World's interaction core: the stations, which one the avatar is at, and the prompt.

import { describe, expect, test } from "bun:test";
import { KGW_STATIONS, nearestStation, stationDef, stationPrompt, type KgwStationId } from "./kgw_interact.ts";

const ALL: KgwStationId[] = ["craft", "bench", "bell", "frame-1", "frame-2", "frame-3", "digital", "rack"];

describe("nearestStation", () => {
  test("picks the nearest spot within its radius", () => {
    const spots = [
      { id: "craft" as const, x: 0, z: 0 },
      { id: "bench" as const, x: 1, z: 0 },
      { id: "bell" as const, x: 5, z: 5 },
    ];
    expect(nearestStation({ x: 0.2, z: 0 }, spots)).toBe("craft");
    expect(nearestStation({ x: 0.8, z: 0 }, spots)).toBe("bench");
    expect(nearestStation({ x: 5.3, z: 5 }, spots)).toBe("bell");
  });

  test("uses each station's own radius", () => {
    // 1.0 away: inside a table's reach (1.1), outside the bell's (0.9)
    expect(nearestStation({ x: 1, z: 0 }, [{ id: "bell", x: 0, z: 0 }])).toBeNull();
    expect(nearestStation({ x: 1, z: 0 }, [{ id: "craft", x: 0, z: 0 }])).toBe("craft");
  });

  test("null when every spot is out of range, or there are none", () => {
    const spots = [{ id: "craft" as const, x: 0, z: 0 }, { id: "frame-1" as const, x: 3, z: 3 }];
    expect(nearestStation({ x: 10, z: -10 }, spots)).toBeNull();
    expect(nearestStation({ x: 0, z: 0 }, [])).toBeNull();
  });

  test("a tie goes to the lower index", () => {
    const spots = [{ id: "frame-2" as const, x: -0.5, z: 0 }, { id: "frame-1" as const, x: 0.5, z: 0 }];
    expect(nearestStation({ x: 0, z: 0 }, spots)).toBe("frame-2");
    expect(nearestStation({ x: 0, z: 0 }, [...spots].reverse())).toBe("frame-1");
  });

  test("unknown ids are ignored", () => {
    const spots = [
      { id: "nope" as unknown as KgwStationId, x: 0, z: 0 },
      { id: "bench" as const, x: 0.6, z: 0 },
    ];
    expect(nearestStation({ x: 0, z: 0 }, spots)).toBe("bench");
    expect(nearestStation({ x: 0, z: 0 }, [spots[0]!])).toBeNull();
  });
});

describe("stationDef", () => {
  test("known ids resolve, unknown ones are null", () => {
    expect(stationDef("craft")?.label).toBe("Crafting table");
    expect(stationDef("digital")?.verb).toBe("Set up the slideshow");
    expect(stationDef("rack")?.label).toBe("Rod rack");
    expect(stationDef("rack")?.radius).toBe(stationDef("bench")?.radius);
    expect(stationDef("nope")).toBeNull();
    expect(stationDef("")).toBeNull();
  });

  test("every station id has exactly one def", () => {
    expect(KGW_STATIONS.map((d) => d.id).sort()).toEqual([...ALL].sort());
  });
});

describe("stationPrompt", () => {
  test("the key, two spaces, the verb for every station", () => {
    for (const id of ALL) expect(stationPrompt(id)).toBe(`E  ${stationDef(id)!.verb}`);
    expect(stationPrompt("craft")).toBe("E  Craft ideas");
    expect(stationPrompt("bell")).toBe("E  Ring the bell");
    expect(stationPrompt("frame-3")).toBe("E  Hang a picture");
  });
});

describe("copy", () => {
  test("no label, verb or blurb has an em dash", () => {
    for (const d of KGW_STATIONS) {
      for (const s of [d.label, d.verb, d.blurb]) expect(s.includes("\u2014")).toBe(false);
      expect(d.radius).toBeGreaterThan(0);
    }
  });
});
