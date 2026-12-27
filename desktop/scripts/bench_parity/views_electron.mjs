// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The heavy-view catalog for the Electron driver (desktop/scripts/bench_parity/driver_electron.mjs).
//
// Every entry is declarative where the page cannot run our code: the renderer's CSP has no unsafe-eval, so the
// readiness test is data (`ready`), not a function string. Shape:
//   { id, label, evidence,
//     prepare(s)   unmeasured setup: demo flag, preferences, navigation to the place the opening control lives
//     trigger(s)   ONE real input on the control that opens the view; its pointerdown is t0 of openMs
//     ready        { sel, canvas?, gone?, min? } main-document test, checked on every animation frame
//     frame        { iframe } when the view lives in an iframe: openMs ends at that document's first contentful paint
//                  and frames are sampled in that document
//     open(s)      = s.timedOpen(this), resolves { openMs }
//     close(s) }
// `s` is the driver session (see driver_electron.mjs: click, clickText, pressKey, setSearch, sleep, page).
// Evidence cites the source that draws the view (path:line, at the commit this catalog was written against); the
// ranking measurement is in DRIVER.md.

const arcade = (id, name, evidence) => ({
  id: `arcade-${id}`,
  label: `Arcade: ${name}`,
  evidence,
  async prepare(s) {
    await s.click('[data-rail="preview"]');
    await s.sleep(600);
    await s.click("#prevMoreBtn");
    await s.click("#prevGames");
  },
  trigger: (s) => s.click(`[data-arcade="${id}"][data-where="preview"]`),
  frame: { iframe: "#prevFrame", match: `${id}.html` },
  async close(s) {
    await s.click("#prevClose");
    await s.sleep(300);
    await s.click('[data-rail="chat"]');
  },
});

// The app remembers the last Visualize view and style, so every Visualize spec sets both explicitly in prepare and
// the driver checks them on the opened view (vizStateError) before anything is measured.
const viz = (id, label, evidence, view, style) => ({
  id,
  label,
  evidence,
  viz: { view, style },
  async prepare(s) {
    await s.setSearch("?vizDemo=1");
    await s.click('[data-rail="chat"]');
    await s.click("#ctViz"); // open once to set view and style, the measured open follows
    await s.waitSel("#vizView.open");
    await s.click('[data-viz-view="3d"]'); // the style toggle is set in 3D, then the target view
    await s.sleep(300);
    await s.click(`[data-viz-style="${style}"]`);
    await s.sleep(300);
    await s.click(`[data-viz-view="${view}"]`);
    await s.sleep(500);
    await s.click('[aria-label="Close Visualize"]');
    await s.sleep(500);
  },
  trigger: (s) => s.click("#ctViz"),
  ready: { sel: "#vizView.open", canvas: ".viz-cv" },
  async close(s) {
    await s.click('[aria-label="Close Visualize"]');
    await s.setSearch("");
  },
});

/** Reported = the pressed [data-viz-view] and [data-viz-style] buttons of the open view. Null when it matches. */
export function vizStateError(spec, reported) {
  const want = spec.viz;
  if (!want) return null;
  const bad = ["view", "style"].filter((k) => reported?.[k] !== want[k]);
  if (!bad.length) return null;
  return `${spec.id}: Visualize opened in ` + bad.map((k) => `${k} ${reported?.[k] ?? "none"}, expected ${want[k]}`).join("; ");
}

export const VIEWS = [
  viz("viz-3d-anime", "Visualize, 3D, Anime style (demo feed)",
    "desktop/renderer/viz_scene.ts three.js scene; render loop requestAnimationFrame at desktop/renderer/viz_view.ts:2398; feed desktop/renderer/viz_view.ts:914 (?vizDemo=1)",
    "3d", "anime"),
  viz("viz-3d-professional", "Visualize, 3D, Professional style (demo feed)",
    "desktop/renderer/viz_scene.ts (same scene, Professional look); loop desktop/renderer/viz_view.ts:2398",
    "3d", "professional"),
  viz("viz-2d", "Visualize, 2D map (demo feed)",
    "desktop/renderer/viz_view.ts:1103 (2D toggle), canvas loop desktop/renderer/viz_view.ts:2398",
    "2d", "anime"),
  {
    id: "knowledge-world",
    label: "Knowledge World, 3D grove (demo feed)",
    evidence: "desktop/renderer/kgw_scene.ts three.js scene, desktop/renderer/kgw_view.ts:1775 (?kgwDemo=1); canvas .kgw-canvas",
    async prepare(s) {
      await s.setSearch("?kgwDemo=1");
      await s.click('[data-rail="knowledge"]');
      await s.waitSel("#kgWorld");
    },
    trigger: (s) => s.click("#kgWorld"),
    ready: { sel: ".kgw-canvas", canvas: ".kgw-canvas", gone: "[data-kgw-loading]" },
    async close(s) {
      await s.click("[data-kgw-close]");
      await s.setSearch("");
      await s.click('[data-rail="chat"]');
    },
  },
  {
    id: "fleet-orbit",
    label: "Fleet Orbit (hub and spokes, no agents)",
    evidence: "desktop/renderer/orbit_canvas.ts (canvas .orbit-cv), desktop/renderer/fleet_orbit.ts:212 rAF loop; opened by #ctFleet when localStorage lucid.fleetHome.v1 is orbit (fleet_orbit.ts:108)",
    async prepare(s) {
      await s.page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "orbit"));
      await s.click('[data-rail="chat"]');
    },
    trigger: (s) => s.click("#ctFleet"),
    ready: { sel: "#orbitView.open", canvas: ".orbit-cv" },
    async close(s) {
      await s.pressKey("Escape");
    },
  },
  {
    id: "fleet-grid",
    label: "Fleet grid (DOM lane cards, no agents)",
    evidence: "desktop/renderer/fleet_grid.ts (DOM, no canvas; the lane cards repaint on a poll); opened by #ctFleet when lucid.fleetHome.v1 is grid",
    async prepare(s) {
      await s.page.evaluate(() => localStorage.setItem("lucid.fleetHome.v1", "grid"));
      await s.click('[data-rail="chat"]');
    },
    trigger: (s) => s.click("#ctFleet"),
    ready: { sel: ".fleet-grid" },
    async close(s) {
      await s.click("#ctFleet");
    },
  },
  arcade("skyhook", "Skyhook", "desktop/arcade_games.ts:16, desktop/renderer/games/skyhook.html canvas game inside the sandboxed Preview iframe #prevFrame"),
  arcade("nebula-fusion", "Nebula Fusion", "desktop/arcade_games.ts:7, desktop/renderer/games/nebula-fusion.html canvas game inside the Preview iframe #prevFrame"),
  arcade("chroma-cadence", "Chroma Cadence", "desktop/arcade_games.ts:13, desktop/renderer/games/chroma-cadence.html canvas game inside the Preview iframe #prevFrame"),
  {
    id: "chat-transcript",
    label: "Long chat transcript (400 rendered messages, at rest)",
    evidence: "desktop/renderer/app.ts #chat list, tail page of 400 messages (desktop/dev.ts:5897 /api/session); the scroll phase of the bench drives this same view",
    async prepare(s) {
      await s.ensureSeeded();
      await s.reloadMain(); // a loaded session is not unloaded by New session, a fresh document starts empty
      await s.click('[data-rail="chat"]');
    },
    trigger: (s) => s.openSeededSession(),
    ready: { sel: "#chat .msg", min: 400 },
    async close(s) {
      await s.reloadMain();
    },
  },
];

// Candidates that cannot be opened offline on the release build (also written in DRIVER.md):
export const UNAVAILABLE = [
  { id: "agent-worlds", why: "Visualize, Worlds lists installed Lucid Agent Worlds; none ship in the build and getting one needs the signed store (network, account). The menu reads 'No worlds installed yet.'" },
  { id: "creator-studio", why: "#railStudio stays hidden unless the build flavor is Creator (desktop/renderer/app.ts:23195, info.creatorBuild); the standard release is the Agent flavor." },
  { id: "fleet-with-agents", why: "A lane spawns the agent inside bwrap and the sandbox has no bun, so 'Spawn' fails with 'env: bun: No such file or directory' (exit 127) when bun is not under /usr. Fleet is therefore measured empty." },
];

for (const v of VIEWS) {
  v.open = (s) => s.timedOpen(v);
}
