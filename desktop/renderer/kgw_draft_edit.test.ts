// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG4 (ADR-0710): the draft popup's editing rules and the canvas id mapping.

import { describe, expect, test } from "bun:test";
import type { KgDraft } from "../kgw_draft.ts";
import type { PersonalGraphData } from "./bridge.ts";
import {
  addLink, addPage, applyCaps, connectionsOf, deletePage, DRAFT_LINK_CAP, DRAFT_PAGE_CAP, EDIT_DUPLICATE_LINK, EDIT_EXISTING_PAIR,
  EDIT_LINK_CAP, EDIT_NEEDS_BODY, EDIT_NEEDS_TITLE, EDIT_PAGE_CAP, EDIT_SELF_LINK, EDIT_UNKNOWN_NODE, endpointToNodeId, mergeForCanvas,
  nodeIdToEndpoint, removeLink, setPage, uniqueSlug,
} from "./kgw_draft_edit.ts";

const base: PersonalGraphData = {
  nodes: [
    { id: "p1", name: "Solar power", kind: "concept", trust: "trusted", count: 1 },
    { id: "p2", name: "Batteries", kind: "concept", trust: "trusted", count: 1 },
  ],
  edges: [{ from: "p1", to: "p2", relation: "related" }],
  facts: [],
};
const existing = new Set(["p1", "p2"]);

function draft(over: Partial<KgDraft> = {}): KgDraft {
  return {
    kgId: "kg1", kgName: "My Knowledge", goal: "A home microgrid",
    pages: [
      { slug: "microgrid", kind: "summary", title: "Microgrid", body_md: "A small grid." },
      { slug: "inverter", kind: "concept", title: "Inverter", body_md: "Turns DC into AC." },
    ],
    links: [
      { from: "microgrid", to: "inverter", relation: "uses" },
      { from: "microgrid", to: "page:p1", relation: "related" },
    ],
    questions: ["How big is the roof?"], withheld: [],
    ...over,
  };
}

describe("canvas id mapping", () => {
  test("endpoints map to canvas ids and back", () => {
    expect(endpointToNodeId("page:p1")).toBe("p1");
    expect(endpointToNodeId("inverter")).toBe("draft:inverter");
    expect(nodeIdToEndpoint(draft(), "draft:inverter", existing)).toBe("inverter");
    expect(nodeIdToEndpoint(draft(), "p2", existing)).toBe("page:p2");
    expect(nodeIdToEndpoint(draft(), "draft:gone", existing)).toBeNull();
    expect(nodeIdToEndpoint(draft(), "p9", existing)).toBeNull();
  });
});

describe("mergeForCanvas", () => {
  test("lays draft pages and links over the base", () => {
    const { data, draftIds } = mergeForCanvas(base, draft());
    expect([...draftIds].sort()).toEqual(["draft:inverter", "draft:microgrid"]);
    const mg = data.nodes.find((n) => n.id === "draft:microgrid");
    expect(mg).toEqual({ id: "draft:microgrid", name: "Microgrid", kind: "summary", trust: "untrusted", count: 2 });
    expect(data.nodes.find((n) => n.id === "p1")?.count).toBe(2);
    expect(data.edges).toEqual([
      { from: "p1", to: "p2", relation: "related" },
      { from: "draft:microgrid", to: "draft:inverter", relation: "uses" },
      { from: "draft:microgrid", to: "p1", relation: "related" },
    ]);
    expect(base.nodes[0]?.count).toBe(1);
  });

  test("leaves out links to pages the base does not hold", () => {
    const { data } = mergeForCanvas(base, draft({ links: [{ from: "inverter", to: "page:p9", relation: "related" }] }));
    expect(data.edges).toHaveLength(1);
  });
});

describe("uniqueSlug", () => {
  test("kebabs the title and avoids taken slugs", () => {
    expect(uniqueSlug("Heat Pump!", new Set())).toBe("heat-pump");
    expect(uniqueSlug("Heat Pump", new Set(["heat-pump"]))).toBe("heat-pump-2");
    expect(uniqueSlug("Heat Pump", new Set(["heat-pump", "heat-pump-2"]))).toBe("heat-pump-3");
    expect(uniqueSlug("???", new Set())).toBe("idea");
  });

  test("stays within 64 characters", () => {
    const long = "a".repeat(70);
    const first = uniqueSlug(long, new Set());
    expect(first).toHaveLength(64);
    const second = uniqueSlug(long, new Set([first]));
    expect(second.length).toBeLessThanOrEqual(64);
    expect(second.endsWith("-2")).toBe(true);
  });
});

describe("addPage", () => {
  test("adds a page with a unique slug", () => {
    const r = addPage(draft(), { title: "Inverter", kind: "entity", body: "A brand." });
    if (!r.ok) throw new Error(r.error);
    expect(r.slug).toBe("inverter-2");
    expect(r.draft.pages.at(-1)).toEqual({ slug: "inverter-2", kind: "entity", title: "Inverter", body_md: "A brand." });
  });

  test("needs a title, fills an empty body, respects the cap", () => {
    expect(addPage(draft(), { title: "  ", kind: "concept", body: "x" })).toEqual({ ok: false, error: EDIT_NEEDS_TITLE });
    const r = addPage(draft(), { title: "Grid tie", kind: "concept", body: "" });
    expect(r.ok && r.draft.pages.at(-1)?.body_md).toBe("Grid tie");
    const full = draft({ pages: Array.from({ length: DRAFT_PAGE_CAP }, (_, i) => ({ slug: `p-${i}`, kind: "concept" as const, title: `P${i}`, body_md: "b" })) });
    expect(addPage(full, { title: "One more", kind: "concept", body: "b" })).toEqual({ ok: false, error: EDIT_PAGE_CAP });
  });
});

describe("deletePage", () => {
  test("drops the page and its links", () => {
    const d = deletePage(draft(), "microgrid");
    expect(d.pages.map((p) => p.slug)).toEqual(["inverter"]);
    expect(d.links).toEqual([]);
  });

  test("an unknown slug changes nothing", () => {
    const d = draft();
    expect(deletePage(d, "nope")).toBe(d);
  });
});

describe("setPage", () => {
  test("patches title, kind and body, keeps the slug", () => {
    const r = setPage(draft(), "inverter", { title: "Power inverter", kind: "entity", body_md: "New text" });
    if (!r.ok) throw new Error(r.error);
    expect(r.draft.pages[1]).toEqual({ slug: "inverter", kind: "entity", title: "Power inverter", body_md: "New text" });
  });

  test("refuses an empty title or body", () => {
    expect(setPage(draft(), "inverter", { title: " " })).toEqual({ ok: false, error: EDIT_NEEDS_TITLE });
    expect(setPage(draft(), "inverter", { body_md: "\n" })).toEqual({ ok: false, error: EDIT_NEEDS_BODY });
    expect(setPage(draft(), "gone", { title: "x" }).ok).toBe(false);
  });
});

describe("addLink", () => {
  test("maps canvas ids to endpoints", () => {
    const r = addLink(draft(), "draft:inverter", "p2", existing);
    if (!r.ok) throw new Error(r.error);
    expect(r.draft.links.at(-1)).toEqual({ from: "inverter", to: "page:p2", relation: "related" });
  });

  test("refuses existing-to-existing, self, unknown and repeats", () => {
    expect(addLink(draft(), "p1", "p2", existing)).toEqual({ ok: false, error: EDIT_EXISTING_PAIR });
    expect(addLink(draft(), "draft:inverter", "draft:inverter", existing)).toEqual({ ok: false, error: EDIT_SELF_LINK });
    expect(addLink(draft(), "draft:inverter", "p9", existing)).toEqual({ ok: false, error: EDIT_UNKNOWN_NODE });
    expect(addLink(draft(), "draft:inverter", "draft:microgrid", existing)).toEqual({ ok: false, error: EDIT_DUPLICATE_LINK });
    expect(addLink(draft(), "p1", "draft:microgrid", existing)).toEqual({ ok: false, error: EDIT_DUPLICATE_LINK });
  });

  test("respects the link cap", () => {
    const pages = Array.from({ length: 15 }, (_, i) => ({ slug: `n-${i}`, kind: "concept" as const, title: `N${i}`, body_md: "b" }));
    const links: KgDraft["links"] = [];
    for (let i = 0; i < 15 && links.length < DRAFT_LINK_CAP; i++) {
      for (let j = i + 1; j < 15 && links.length < DRAFT_LINK_CAP; j++) links.push({ from: `n-${i}`, to: `n-${j}`, relation: "related" });
    }
    const full = draft({ pages: [...pages, ...draft().pages], links });
    expect(full.links).toHaveLength(DRAFT_LINK_CAP);
    expect(addLink(full, "draft:inverter", "p1", existing)).toEqual({ ok: false, error: EDIT_LINK_CAP });
  });
});

describe("removeLink", () => {
  test("removes in either direction", () => {
    expect(removeLink(draft(), "inverter", "microgrid").links).toEqual([{ from: "microgrid", to: "page:p1", relation: "related" }]);
    const d = draft();
    expect(removeLink(d, "inverter", "page:p1")).toBe(d);
  });
});

describe("applyCaps", () => {
  test("drops bad pages and links", () => {
    const d = applyCaps(draft({
      pages: [...draft().pages, { slug: "Bad Slug", kind: "concept", title: "x", body_md: "y" }, { slug: "inverter", kind: "concept", title: "dup", body_md: "y" }],
      links: [
        { from: "microgrid", to: "inverter", relation: "uses" },
        { from: "inverter", to: "microgrid", relation: "again" },
        { from: "inverter", to: "inverter", relation: "self" },
        { from: "page:p1", to: "page:p2", relation: "both existing" },
        { from: "inverter", to: "page:p9", relation: "unknown" },
        { from: "ghost", to: "inverter", relation: "missing" },
      ],
    }), existing);
    expect(d.pages.map((p) => p.slug)).toEqual(["microgrid", "inverter"]);
    expect(d.links).toEqual([{ from: "microgrid", to: "inverter", relation: "uses" }]);
  });
});

describe("connectionsOf", () => {
  test("lists draft links first, then base edges", () => {
    expect(connectionsOf(base, draft(), "p1")).toEqual([
      { otherId: "draft:microgrid", relation: "related", draft: true, from: "microgrid", to: "page:p1" },
      { otherId: "p2", relation: "related", draft: false, from: "p1", to: "p2" },
    ]);
  });
});
