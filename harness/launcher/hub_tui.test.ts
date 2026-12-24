// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1 (part): the hub's pure keystones. fitBlock must hold exact geometry (one sheared row breaks
// every pane to its right), and deck rows must survive hostile engine strings. The pane tree's own
// keystones (no lost or duplicated leaf, stable ids) live in hub_spaces.test.ts (P-TUI.3).

import { describe, expect, test } from "bun:test";
import { tmpdir } from "node:os";
import { ASK_CHANGED } from "../../desktop/collab/fleet_status.ts";
import { join } from "node:path";
import { agentTableLines, clickTarget, deckLines, deckStrip, deckStripEntries, fmtElapsed, HubComponent, kgPages, modelCatalog, fitBlock, fitHint, paneRects, railLine, railRows, spaceTableLines, type HubData, type HubGeometry, type HubHostLanes, type HubSpace } from "./hub_tui.ts";
import { Spaces } from "./hub_spaces.ts";

describe("fitBlock", () => {
  test("pads and clips to exact geometry, including overlong and missing rows", () => {
    const out = fitBlock(["abc", "this row is far too long for the pane"], 10, 4);
    expect(out).toHaveLength(4);
    for (const row of out) expect(Bun.stringWidth(row)).toBe(10);
    expect(out[0]).toBe("abc       ");
    expect(out[3]).toBe(" ".repeat(10));
  });
});

describe("deck rows", () => {
  const WL_HOST = "glm-box.tailnet-test.ts.net";
  const data: HubData = {
    build: { productName: "LucidAgentIDE", version: "9.9", flavor: "agent", port: 5319 },
    security: { live: { quarantined: [{ id: "b1", tool: "write", severity: "high", findings: "zero-width×2", at: "2026-09-28T10:00:00Z" }], dismissed: [] } },
    fleet: { lanes: [{ name: "lane-1", status: "running", turns: 2, model: "haiku" }] },
    sessions: [{ title: "line one\nline two\ttabbed", updatedAt: "2026-09-28T10:00" }],
    audit: { events: [] },
    usage: { models: [] },
    whitelist: [{ id: "wl_1", kind: "domain", pattern: WL_HOST, zone: "internal", scope: "always" }],
    posture: { allowAll: true, allowWebSearch: true },
    kg: { kgs: [{ kg_id: "kg1", name: "My Knowledge", source_kind: "manual", provenance: "default" }, { kg_id: "kg2", name: "Research", source_kind: "pack", provenance: "ArXiv pack", read_only: true }], activeId: "kg1" },
    kgGraph: { kgId: "kg1", totalPages: 2, totalLinks: 1, pages: [{ page_id: "p1", title: "Fail-closed gate", slug: "gate", degree: 1, trust_label: "trusted" }, { page_id: "p2", title: "Prompt prefix", slug: "prefix", degree: 1, trust_label: "untrusted" }], links: [{ from_page_id: "p1", to_page_id: "p2", relation: "links" }] },
    config: [{ id: "model", value: "glm-5.3-flash", options: [{ value: "glm-5.3-flash", name: "GLM 5.3 Flash" }, { value: "claude-haiku-4-5", name: "Claude Haiku 4.5" }] }],
  };

  test("a hostile title (newline, tab) still renders as ONE physical row", () => {
    const rows = deckLines("sessions", data, 60, -1);
    expect(rows).toHaveLength(1);
    expect(rows[0]).not.toMatch(/[\n\t]/);
    expect(rows[0]).toContain("line one line two tabbed");
  });

  test("security rows carry the selection cursor and never raw content", () => {
    const rows = deckLines("security", data, 60, 0);
    expect(rows[0]).toStartWith("▸");
    expect(rows[0]).toContain("write");
    expect(rows[0]).toContain("zero-width×2");
  });

  test("the network deck lists posture and the whitelist entry with a cursor", () => {
    const rows = deckLines("network", data, 90, 0);
    expect(rows.some((r) => r.includes("allow-all ON"))).toBe(true);
    const entry = rows.find((r) => r.includes(WL_HOST))!;
    expect(entry).toStartWith("▸");
    expect(entry).toContain("internal");
    expect(entry).toContain("always");
  });

  test("an off-shape engine answer degrades to '?' rows, never a crash", () => {
    const weird = { ...data, fleet: { lanes: [{}] }, build: {} } as HubData;
    expect(deckLines("overview", weird, 40, -1)[1]).toContain("?");
    expect(deckLines("fleet", weird, 40, -1)).toHaveLength(1);
    expect(deckLines("overview", null, 40, -1)).toEqual(["loading from the engine…"]);
  });
});

describe("modelCatalog", () => {
  test("finds the model entry, maps options, reports the current pick; off-shape is empty", () => {
    const cfg = [
      { id: "thinking", options: [{ value: "high" }] },
      { id: "model", value: "glm-5.3-flash", options: [{ value: "glm-5.3-flash", name: "GLM 5.3 Flash" }, { value: "haiku" }] },
    ];
    const { models, current } = modelCatalog(cfg);
    expect(models.map((m) => m.value)).toEqual(["glm-5.3-flash", "haiku"]);
    expect(models[1]!.name).toBe("haiku"); // name falls back to the value
    expect(current).toBe("glm-5.3-flash");
    expect(modelCatalog([])).toEqual({ models: [], current: "" });
    expect(modelCatalog([null, 4, "x"])).toEqual({ models: [], current: "" });
  });
});

describe("knowledge deck", () => {
  const kgData = {
    build: {}, security: {}, fleet: { lanes: [] }, sessions: [], audit: {}, usage: {},
    whitelist: [], posture: {}, config: [],
    kg: { kgs: [{ kg_id: "kg1", name: "My Knowledge", source_kind: "manual", provenance: "default" }, { kg_id: "kg2", name: "Research", source_kind: "pack", provenance: "ArXiv pack", read_only: true }], activeId: "kg1" },
    kgGraph: {
      kgId: "kg1", totalPages: 2, totalLinks: 1,
      pages: [{ page_id: "p1", title: "Fail-closed gate", slug: "gate", degree: 1, trust_label: "trusted" }, { page_id: "p2", title: "Prompt prefix", slug: "prefix", degree: 1, trust_label: "untrusted" }],
      links: [{ from_page_id: "p1", to_page_id: "p2", relation: "links" }],
    },
  } as unknown as HubData; // fixture: only the kg slices matter here

  test("lists KGs with the active marker, pages with outgoing links, and filters live", () => {
    const rows = deckLines("kg", kgData, 100, 0);
    expect(rows.some((l) => l.includes("● My Knowledge") && l.includes("written by you"))).toBe(true);
    expect(rows.some((l) => l.includes("Research") && l.includes("installed pack · ArXiv pack · read-only"))).toBe(true);
    expect(rows.some((l) => l.includes("2 pages · 1 link"))).toBe(true);
    const sel = rows.find((l) => l.startsWith("▸"))!;
    expect(sel).toContain("[trusted] Fail-closed gate (1)");
    expect(sel).toContain("→  Prompt prefix");
    const filtered = deckLines("kg", kgData, 100, 0, "prefix");
    expect(filtered.some((l) => l.includes("Prompt prefix"))).toBe(true);
    expect(filtered.some((l) => l.includes("Fail-closed gate ("))).toBe(false);
    expect(kgPages(kgData, "gate").map((p) => p.page_id)).toEqual(["p1"]);
  });
});

// P-TUI.4: the herdr-parity decks' pure row builders. One lane / one space is ONE physical row
// (invariant 11: cells truncate, never wrap), the LaneStatus vocabulary passes through verbatim,
// and off-shape or hostile engine strings degrade to "?" rows, never a crash.
describe("agents deck (P-TUI.4)", () => {
  const NOW = 1_700_000_000_000;
  const lane = (over: Record<string, unknown> = {}): Record<string, unknown> => ({
    id: "lane_1", name: "scout", status: "working", model: "claude-haiku-4-5",
    createdAt: NOW - 125_000, turns: 3, ...over,
  });

  test("a full lane renders name, verbatim status, elapsed, model and repo#branch", () => {
    const repo = { repo: { name: "lucidagentide", branch: "feat/p-tui.4-decks", worktree: true } };
    const rows = agentTableLines([lane({ repo })], 0, NOW);
    const row = rows.find((l) => l.startsWith("▸"))!;
    expect(row).toContain("scout");
    expect(row).toContain("working");
    expect(row).toContain("2m");
    expect(row).toContain("claude-haiku-4-5");
    expect(row).toContain("lucidagentide#feat/p-tui.4-decks ·wt");
  });

  test("status vocabulary passes through verbatim; a parked ask is flagged", () => {
    const rows = agentTableLines([lane({ status: "needs-approval", pendingApproval: { summary: "run rm", kind: "exec" } })], -1, NOW);
    expect(rows.at(-1)).toContain("needs-approval");
    expect(rows.at(-1)).toContain("WAITING ON YOU");
  });

  test("no repo probe yet means an empty repo cell, never '?' debris", () => {
    const row = agentTableLines([lane()], 0, NOW).find((l) => l.startsWith("▸"))!;
    expect(row).not.toContain("undefined");
    expect(row.trimEnd().endsWith("claude-haiku-4-5")).toBe(true);
  });

  test("a hostile lane name (newline, tab) still renders as ONE physical row via deckLines", () => {
    const data = { fleet: { lanes: [lane({ name: "evil\nname\ttab" })] }, build: {}, security: {}, sessions: [], audit: {}, usage: {}, whitelist: [], posture: {}, config: [], kg: {}, kgGraph: null } as unknown as HubData;
    const rows = deckLines("agents", data, 60, 0);
    expect(rows.every((l) => !l.includes("\n") && !l.includes("\t"))).toBe(true);
  });

  test("no lanes teaches the spawn and attach keys", () => {
    const rows = agentTableLines([], 0, NOW);
    expect(rows.join("\n")).toContain("n  spawn");
    expect(rows.join("\n")).toContain("attach the selected agent");
  });

  test("an off-shape lane degrades to '?' cells, never a crash", () => {
    const rows = agentTableLines([{ bogus: true }], 0, NOW);
    expect(rows.find((l) => l.startsWith("▸"))).toContain("?");
  });
});

describe("fmtElapsed (P-TUI.4)", () => {
  const NOW = 1_700_000_000_000;
  test("buckets: seconds, minutes, hours+minutes, days; bad input is '?'", () => {
    expect(fmtElapsed(NOW - 42_000, NOW)).toBe("42s");
    expect(fmtElapsed(NOW - 5 * 60_000, NOW)).toBe("5m");
    expect(fmtElapsed(NOW - (2 * 3600_000 + 13 * 60_000), NOW)).toBe("2h13m");
    expect(fmtElapsed(NOW - 3 * 86_400_000, NOW)).toBe("3d");
    expect(fmtElapsed(Number.NaN, NOW)).toBe("?");
    expect(fmtElapsed(0, NOW)).toBe("?");
    expect(fmtElapsed(NOW + 1000, NOW)).toBe("?"); // a clock from the future stays honest
  });
});

describe("spaces deck (P-TUI.4)", () => {
  const spaces: HubSpace[] = [
    { id: "sp1", name: "main", panes: 3, focused: true },
    { id: "sp2", name: "review", panes: 1, focused: false },
  ];

  test("rows carry the focus marker, the cursor and the pane count (singular/plural)", () => {
    const rows = spaceTableLines(spaces, 1);
    expect(rows.some((l) => l.includes("●") && l.includes("main") && l.includes("3 panes"))).toBe(true);
    const sel = rows.find((l) => l.startsWith("▸"))!;
    expect(sel).toContain("review");
    expect(sel).toContain("1 pane");
    expect(sel).not.toContain("1 panes");
  });

  test("no spaces teaches the create key; a hostile name stays one row via deckLines", () => {
    expect(spaceTableLines([], 0).join("\n")).toContain("n creates one");
    const data = { fleet: { lanes: [] }, build: {}, security: {}, sessions: [], audit: {}, usage: {}, whitelist: [], posture: {}, config: [], kg: {}, kgGraph: null } as unknown as HubData;
    const rows = deckLines("spaces", data, 60, 0, "", [{ id: "s", name: "two\nline", panes: 2, focused: false }]);
    expect(rows.every((l) => !l.includes("\n"))).toBe(true);
    expect(rows.some((l) => l.includes("two line"))).toBe(true);
  });
});

// P-TUI.5: the rail and click routing. Headless runs cannot send a real mouse event, so the meaning of
// a click is a pure function of the rendered geometry and is pinned here.
describe("rail (P-TUI.5)", () => {
  const model = () => {
    const h = new Spaces();
    h.createTab(undefined, "agents");
    h.split(undefined, "right");
    h.rebind("s1:p2", "agent", { id: "lane-a", name: "a" });
    h.rebind("s1:p3", "agent", { id: "lane-a", name: "a" }); // the same lane twice is ONE lane
    h.create("a-very-long-space-name-that-cannot-fit");
    h.focusTab("s1:t2");
    return h;
  };

  test("rows: SPACES header, each space with its tabs beneath, then the AGENTS seam header", () => {
    const rows = railRows(model());
    expect(rows.map((r) => (r.kind === "space" || r.kind === "tab" ? `${r.kind}:${r.id}` : r.kind))).toEqual([
      "gap", "spaces-head", "space:s1", "tab:s1:t1", "tab:s1:t2", "space:s2", "tab:s2:t1", "gap", "agents-head",
    ]);
    const t2 = rows[4]!;
    expect(t2.kind === "tab" && [t2.focused, t2.lanes, t2.panes, t2.last]).toEqual([true, ["lane-a"], 2, true]);
    const s2 = rows[5]!;
    expect(s2.kind === "space" && s2.focused).toBe(false);
    expect(rows.at(-1)).toEqual({ kind: "agents-head", count: null });
    expect(railRows(model(), 4).at(-1)).toEqual({ kind: "agents-head", count: 4 });
  });

  test("lines are exactly the rail width; a long name ellipsizes instead of wrapping", () => {
    const rows = railRows(model());
    const lines = rows.map((r) => railLine(r, 27));
    for (const l of lines) expect(Bun.stringWidth(l)).toBe(27);
    expect(lines[2]).toContain("▎◆ main");
    expect(lines[4]).toMatch(/└ agents\s+◎1 2▣ $/);
    expect(lines[5]).toContain(" ◇ a-very-long");
    expect(lines[5]).toContain("…");
    expect(lines[5]).toMatch(/1▣ $/);
    expect(lines[8]).toContain("◎ AGENTS");
  });

  test("pane rectangles split with the renderer's floor arithmetic", () => {
    const h = new Spaces();
    h.split(undefined, "right");
    h.resize("s1:p1", "R", 10); // ratio 0.6
    h.split("s1:p2", "down");
    expect(paneRects(h.tab.tree, 101, 30)).toEqual([
      { index: 0, x: 0, y: 0, w: 60, h: 30 },
      { index: 1, x: 60, y: 0, w: 41, h: 15 },
      { index: 2, x: 60, y: 15, w: 41, h: 15 },
    ]);
  });

  test("click routing: rail rows act on their space/tab, the rest falls through to the pane below", () => {
    const h = model();
    const rail = railRows(h);
    const g: HubGeometry = { left: 28, rail, top: 1, height: 38, panes: paneRects(h.tab.tree, 112, 38) };
    expect(clickTarget(g, 5, 1 + 2)).toEqual({ kind: "space", id: "s1", row: 2 });
    expect(clickTarget(g, 20, 1 + 3)).toEqual({ kind: "tab", id: "s1:t1", row: 3 });
    expect(clickTarget(g, 0, 1 + 6)).toEqual({ kind: "tab", id: "s2:t1", row: 6 });
    expect(clickTarget(g, 3, 1 + 1)).toEqual({ kind: "spaces-head", row: 1 });
    expect(clickTarget(g, 3, 1 + 0)).toBeNull(); // a gap row
    expect(clickTarget(g, 3, 1 + 8)).toBeNull(); // the AGENTS header (E2 adds its rows below it)
    expect(clickTarget(g, 3, 1 + 20)).toBeNull(); // empty rail space
    expect(clickTarget(g, 28, 5)).toEqual({ kind: "pane", index: 0 }); // first column right of the rail
    expect(clickTarget(g, 28 + 56, 5)).toEqual({ kind: "pane", index: 1 });
    expect(clickTarget(g, 50, 0)).toBeNull(); // the top bar
    expect(clickTarget(g, 50, 39)).toBeNull(); // the status bar
    // Rail closed: the deck list column takes no clicks; panes still do.
    const closed: HubGeometry = { ...g, left: 20, rail: null };
    expect(clickTarget(closed, 5, 3)).toBeNull();
    expect(clickTarget(closed, 20, 3)).toEqual({ kind: "pane", index: 0 });
  });

  // P-TUI.5 E2: the AGENTS panel's rows ride under the header; clicks map to their lane id.
  test("agent rows: the panel's rows sit under the AGENTS header (which counts them) and take clicks", () => {
    const agents = [
      { id: "lane-a", name: "a", location: "main:t1", status: "working", priority: 5, model: "sonnet", elapsed: "4m" },
      { id: "lane-b", name: "b", location: "", status: "needs-approval", priority: 0, model: "opus", elapsed: "1h2m" },
    ];
    const rows = railRows(model(), agents);
    expect(rows.at(-3)).toEqual({ kind: "agents-head", count: 2 });
    expect(rows.slice(-2).map((r) => (r.kind === "agent" ? r.row.id : r.kind))).toEqual(["lane-a", "lane-b"]);
    const lines = rows.map((r) => railLine(r, 27));
    for (const l of lines) expect(Bun.stringWidth(l)).toBe(27);
    expect(lines.at(-2)).toContain("● a");
    expect(lines.at(-2)).toContain("4m p5 ");
    expect(lines.at(-1)).toContain("◉ b"); // blocked-on-a-human glyph, no badge when unset
    expect(lines.at(-1)).not.toContain("p0");
    const g: HubGeometry = { left: 28, rail: rows, top: 1, height: 38, panes: paneRects(model().tab.tree, 112, 38) };
    expect(clickTarget(g, 5, 1 + 9)).toEqual({ kind: "agent", id: "lane-a", row: 9 });
    expect(clickTarget(g, 5, 1 + 10)).toEqual({ kind: "agent", id: "lane-b", row: 10 });
  });
});

// P-TUI.6: the deck strip. Entries carry the SAME live counts the sidebar badges show; layout is
// pure column geometry (the click seam reads the cells), and narrowing drops names first, then
// glyphs, then counts - the digits that rebind panes are the last thing standing (invariant 11:
// cells drop whole, nothing shears or wraps).
describe("deck strip (P-TUI.6)", () => {
  const data: HubData = {
    build: {}, audit: {}, usage: {}, whitelist: [], posture: {}, config: [], kg: {}, kgGraph: null,
    security: { live: { quarantined: [{ id: "b1" }, { id: "b2" }] } },
    fleet: { lanes: [{ name: "a" }, { name: "b" }, { name: "c" }] },
    sessions: [{ id: "s1" }],
  };

  test("entries mirror the deck badges: quarantined (alert), lanes, sessions, spaces", () => {
    const by = Object.fromEntries(deckStripEntries(data, 4).map((e) => [e.id, e]));
    expect(by.security).toMatchObject({ key: "2", count: "2", alert: true });
    expect(by.fleet!.count).toBe("3");
    expect(by.agents!.count).toBe("3");
    expect(by.sessions!.count).toBe("1");
    expect(by.spaces).toMatchObject({ count: "4", alert: false });
    expect(by.overview!.count).toBeNull();
  });

  test("before the first engine answer only the client-side Spaces count shows", () => {
    const entries = deckStripEntries(null, 2);
    expect(entries.find((e) => e.id === "spaces")!.count).toBe("2");
    expect(entries.filter((e) => e.count !== null)).toHaveLength(1);
  });

  test("wide: digit glyph name count, cells at exact non-overlapping columns", () => {
    const entries = deckStripEntries(data, 4);
    const { level, cells } = deckStrip(entries, 200);
    expect(level).toBe(0);
    expect(cells).toHaveLength(10);
    expect(cells[0]!.text).toBe("1 ◆ Overview");
    expect(cells[1]!.text).toBe("2 ⛨ Security 2");
    expect(cells[0]!.x).toBe(1); // one leading space
    for (let i = 1; i < cells.length; i++) expect(cells[i]!.x).toBe(cells[i - 1]!.x + cells[i - 1]!.w + 2);
    const last = cells.at(-1)!;
    expect(last.x + last.w).toBeLessThanOrEqual(200);
  });

  test("narrowing drops names, then glyphs, then counts - digits never leave", () => {
    const entries = deckStripEntries(data, 4);
    const at = (w: number) => deckStrip(entries, w);
    expect(at(90).level).toBe(1); // names gone, glyphs + counts stay
    expect(at(90).cells[1]!.text).toBe("2 ⛨ 2");
    expect(at(50).level).toBe(2); // glyphs gone, counts stay
    expect(at(50).cells[1]!.text).toBe("2 2");
    expect(at(30).level).toBe(3); // counts gone, digits stand
    expect(at(30).cells.map((c) => c.text)).toEqual(["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"]);
  });

  test("cells that still overflow drop WHOLE from the tail, never sheared", () => {
    const entries = deckStripEntries(data, 4);
    const { cells } = deckStrip(entries, 12); // narrower than ten level-3 cells
    expect(cells.length).toBeLessThan(10);
    expect(cells.length).toBeGreaterThan(0);
    for (const c of cells) expect(c.x + c.w).toBeLessThanOrEqual(12);
  });

  test("a click on a strip cell is that deck; the separator and the status row are nothing", () => {
    const entries = deckStripEntries(data, 4);
    const { cells } = deckStrip(entries, 200);
    const g: HubGeometry = { left: 0, rail: null, top: 1, height: 37, panes: [], strip: { row: 38, cells } };
    expect(clickTarget(g, cells[1]!.x, 38)).toEqual({ kind: "deck", id: "security" });
    expect(clickTarget(g, cells[1]!.x + cells[1]!.w - 1, 38)).toEqual({ kind: "deck", id: "security" });
    expect(clickTarget(g, cells[1]!.x + cells[1]!.w, 38)).toBeNull(); // the gap between cells
    expect(clickTarget(g, cells[0]!.x, 39)).toBeNull(); // the status line is not the strip
  });
});

// ADR-0559: the host-lanes seam is inert unless a host passes one AND a pane shows a lane it owns.
// Nothing here reaches an engine: no key below refreshes, spawns or sends.
describe("host lanes (ADR-0559)", () => {
  const engine = { v: 1 as const, pid: 1, port: 1, nonce: "n", token: "t", version: "9.9", flavor: "agent", startedAt: "2026-11-11T00:00:00.000Z" };
  const make = (hostLanes?: HubHostLanes) => {
    const spaces = new Spaces();
    spaces.split(undefined, "right");
    spaces.rebind(undefined, "agent", { id: "lane_1", name: "scout" });
    const ui = { requestRender() { /* headless */ }, terminal: { rows: 30 } };
    const hub = new HubComponent(ui, engine, { spaces, prioritiesPath: join(tmpdir(), "hub-host-lanes-none.json"), ...(hostLanes ? { hostLanes } : {}) });
    return { spaces, hub, frame: () => hub.render(120).join("\n") };
  };

  test("with no hostLanes, or one that owns no lane on screen, the pane tree, keys and frames are the classic hub's", () => {
    const calls: string[] = [];
    const idle: HubHostLanes = {
      owns: (lane) => lane.startsWith("elsewhere/"),
      pane: () => { calls.push("pane"); return []; },
      modal: () => false,
      input: () => { calls.push("input"); return true; },
      hint: () => { calls.push("hint"); return ""; },
    };
    const classic = make();
    const seamed = make(idle);
    expect(seamed.frame()).toBe(classic.frame());
    for (const key of ["\r", "hi", "\u001b", "k", "j", "|", "\t", "m", "-"]) {
      classic.hub.handleInput(key);
      seamed.hub.handleInput(key);
      expect(seamed.frame()).toBe(classic.frame());
      expect(JSON.stringify(seamed.spaces)).toBe(JSON.stringify(classic.spaces));
    }
    expect(calls).toEqual([]);
  });

  test("an agent pane on a lane the host owns is drawn, hinted and keyed by the host first", () => {
    const keys: string[] = [];
    const host: HubHostLanes = {
      owns: (lane) => lane.startsWith("elsewhere/"),
      pane: (lane, w, h) => fitBlock([`host draws ${lane}`], w, h),
      modal: () => false,
      input: (lane, data) => { keys.push(`${lane} ${JSON.stringify(data)}`); return data === "\r"; },
      hint: (lane) => `host hint ${lane}`,
    };
    const { spaces, hub, frame } = make(host);
    spaces.rebind(undefined, "agent", { id: "elsewhere/x", name: "x" });
    expect(Bun.stripANSI(frame())).toContain("host draws elsewhere/x");
    expect(Bun.stripANSI(frame())).toContain("host hint elsewhere/x");
    hub.handleInput("\r"); // the host's: no hub composer opens over it
    expect(Bun.stripANSI(frame())).toContain("host hint elsewhere/x");
    hub.handleInput("|"); // not the host's: the hub keymap splits
    expect(keys).toEqual(['elsewhere/x "\\r"', 'elsewhere/x "|"']);
    expect(spaces.paneList({}).length).toBe(3);
  });
});

// #809: the sidebar (or rail) and the pane box share ONE vertical rule, never two side by side.
describe("sidebar divider (#809)", () => {
  const engine = { v: 1 as const, pid: 1, port: 1, nonce: "n", token: "t", version: "9.9", flavor: "agent", startedAt: "2026-11-11T00:00:00.000Z" };
  const plain = (s: string) => s.replace(/\u001b\[[0-9;]*m/g, "");
  for (const [width, height] of [[80, 24], [120, 40], [200, 50]] as const) {
    test(`at ${width}x${height}, rail and deck list, no row draws a double rule`, () => {
      const ui = { requestRender() { /* headless */ }, terminal: { rows: height } };
      const hub = new HubComponent(ui, engine, { spaces: new Spaces(), prioritiesPath: join(tmpdir(), "hub-809-none.json") });
      for (const key of ["", "b"]) {
        if (key) hub.handleInput(key);
        const rows = hub.render(width).map(plain);
        expect(rows.filter((r) => /││|│╭|│╰/.test(r))).toEqual([]);
        expect(rows.every((r) => Bun.stringWidth(r) === width)).toBe(true);
      }
      hub.handleInput("?"); // help replaces the pane boxes: the deck list (20 cols) keeps its own rule in its last cell
      expect(hub.render(width).map(plain).slice(1, 6).every((r) => [...r][19] === "│")).toBe(true);
    });
  }
});

describe("fitHint (#811)", () => {
  const hint = " j/k select · ⏎ open · n new · x kill · ⌃k palette · ? help";
  test("returns the hint unchanged when it fits", () => {
    expect(fitHint(hint, 200)).toBe(hint);
  });
  test("drops whole items before the last, keeping ? help last", () => {
    const out = fitHint(hint, 45);
    expect(out).not.toContain("…");
    expect(Bun.stringWidth(out)).toBeLessThanOrEqual(45);
    expect(out).toBe(" j/k select · ⏎ open · n new · ? help");
  });
  test("keeps the last item alone when first and last do not fit", () => {
    expect(fitHint(hint, 12)).toBe(" ? help");
  });
  test("falls back to char truncation when the last item alone does not fit", () => {
    const out = fitHint(hint, 6);
    expect(out).toBe(" ? he…");
    expect(Bun.stringWidth(out)).toBeLessThanOrEqual(6);
  });
  test("measures wide chars and keeps the first item, not the last", () => {
    expect(fitHint(" 漢字 · 漢字漢字漢字 · 字", 12)).toBe(" 漢字 · 字");
  });
  test("keeps a long host notice truncated instead of dropping it", () => {
    const notice = " prompt failed: engine unreachable while sending the ask to the main lane";
    const out = fitHint(`${notice} · ⌃k palette · ? help`, 40);
    expect(out.startsWith(" prompt failed:")).toBe(true);
    expect(out).toContain("…");
    expect(out.endsWith(" · ? help")).toBe(true);
    expect(Bun.stringWidth(out)).toBeLessThanOrEqual(40);
  });
  test("skips a middle item that does not fit and keeps later ones", () => {
    const out = fitHint(" rail: j/k select · a middle item that is far too long to fit · esc back · ? help", 40);
    expect(out).toBe(" rail: j/k select · esc back · ? help");
  });
  test("the status bar never exceeds the terminal width just past the right segment", () => {
    const cols = Bun.stringWidth("agent engine · lucid hub ") + 1;
    expect(Bun.stringWidth(bottom(cols))).toBeLessThanOrEqual(cols);
  });
  const bottom = (cols: number) => {
    const engine = { v: 1 as const, pid: 1, port: 1, nonce: "n", token: "t", version: "9.9", flavor: "agent", startedAt: "2026-11-11T00:00:00.000Z" };
    const ui = { requestRender() { /* headless */ }, terminal: { rows: 24 } };
    const hub = new HubComponent(ui, engine, { spaces: new Spaces(), prioritiesPath: join(tmpdir(), "hub-811-none.json") });
    return Bun.stripANSI(hub.render(cols).at(-1)!);
  };
  for (const cols of [80, 120]) {
    test(`the rendered status bar at ${cols} cols keeps whole items and a 2-space gap`, () => {
      const line = bottom(cols);
      expect(Bun.stringWidth(line)).toBeLessThanOrEqual(cols);
      const m = /^(.*?\S)( {2,})(\S.*)$/.exec(line.trimEnd());
      expect(m).not.toBeNull();
      const [, left, , right] = m!;
      expect(left).not.toContain("…");
      expect(right).toBe("agent engine · lucid hub");
      expect(left!.endsWith(cols === 120 ? "⌃k palette · ? help" : "? help")).toBe(true);
      if (cols === 80) expect(left).not.toContain("⌃k palette");
    });
  }
});

describe("answering an agent's request", () => {
  test("y sends the id of the request on screen; a changed one is said, and the new one is what the next key answers", async () => {
    const posts: unknown[] = [];
    let open = { id: "ask-1", summary: "run make", kind: "execute" };
    const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(req) {
      const path = new URL(req.url).pathname;
      if (path === "/api/fleet/answer") {
        const body = await req.json() as { askId?: string };
        posts.push(body);
        open = { id: "ask-2", summary: "run make install", kind: "execute" };
        return Response.json({ ok: true, data: body.askId === open.id ? { ok: true } : { ok: false, changed: true, pendingApproval: open } });
      }
      return Response.json({ ok: true, data: path === "/api/fleet/status" ? { lanes: [{ id: "lane_1", name: "scout", status: "needs-approval", pendingApproval: open }] } : {} });
    } });
    try {
      const spaces = new Spaces();
      spaces.rebind(undefined, "agent", { id: "lane_1", name: "scout" });
      const engine = { v: 1 as const, pid: 1, port: server.port!, nonce: "n", token: "t", version: "9.9", flavor: "agent", startedAt: "2026-11-11T00:00:00.000Z" };
      let painted = Promise.withResolvers<void>();
      const frame = () => Bun.stripANSI(hub.render(200).join("\n"));
      const ui = { requestRender() { painted.resolve(); painted = Promise.withResolvers<void>(); }, terminal: { rows: 30 } };
      const hub = new HubComponent(ui, engine, { spaces, prioritiesPath: join(tmpdir(), "hub-answer-none.json") });
      const until = async (text: string) => { while (!frame().includes(text)) await painted.promise; };
      await hub.refresh();
      expect(frame()).toContain("run make");
      hub.handleInput("y");
      await until(ASK_CHANGED);
      expect(frame()).toContain("run make install");
      hub.handleInput("d");
      await until("denied the tool call");
      expect(posts).toEqual([{ laneId: "lane_1", askId: "ask-1", allow: true, scope: "once" }, { laneId: "lane_1", askId: "ask-2", allow: false }]);
    } finally { await server.stop(true); }
  });

  test("the hub names the request that is on screen, also while a newer status waits for the next paint", async () => {
    const posts: { askId?: string }[] = [];
    let open = { id: "ask-1", summary: "run make", kind: "execute" };
    let gate: Promise<void> | null = null;
    const held = Promise.withResolvers<void>();
    const server = Bun.serve({ hostname: "127.0.0.1", port: 0, async fetch(req) {
      const path = new URL(req.url).pathname;
      if (path === "/api/fleet/answer") { posts.push(await req.json() as { askId?: string }); return Response.json({ ok: true, data: { ok: true } }); }
      if (path === "/api/fleet/transcript" && gate) { held.resolve(); await gate; }
      return Response.json({ ok: true, data: path === "/api/fleet/status" ? { lanes: [{ id: "lane_1", name: "scout", status: "needs-approval", pendingApproval: open }] } : {} });
    } });
    try {
      const spaces = new Spaces();
      spaces.rebind(undefined, "agent", { id: "lane_1", name: "scout" });
      const engine = { v: 1 as const, pid: 1, port: server.port!, nonce: "n", token: "t", version: "9.9", flavor: "agent", startedAt: "2026-11-11T00:00:00.000Z" };
      let screen = "";
      const ui = { requestRender() { screen = Bun.stripANSI(hub.render(200).join("\n")); }, terminal: { rows: 30 } };
      const hub = new HubComponent(ui, engine, { spaces, prioritiesPath: join(tmpdir(), "hub-painted-none.json") });
      await hub.refresh();
      open = { id: "ask-2", summary: "run make install", kind: "execute" };
      const transcript = Promise.withResolvers<void>();
      gate = transcript.promise;
      const refresh = hub.refresh();
      await held.promise;
      expect(screen).not.toContain("run make install");
      hub.handleInput("y");
      while (!posts.length) await Bun.sleep(5);
      gate = null;
      transcript.resolve();
      await refresh;
      expect(posts[0]!.askId).toBe("ask-1");
    } finally { await server.stop(true); }
  });
});
