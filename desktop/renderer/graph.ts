// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/graph.ts - a tiny, dependency-free force-directed SVG graph for the
// personalization Knowledge view (ADR-0010 P9.3). Nodes = entities, edges = links; click
// a node to drill in. Hand-rolled simulation (O(n^2) - personal KGs are small). Supports
// drag, pan, wheel-zoom, and a kind/trust color lens.
//
// P9.3+ polish (ideas ported from vasturiano's force-graph, kept ZERO-DEP per ADR-0010):
//   - curved links (quadratic bezier) instead of straight lines
//   - animated directional particle-flow along each edge (conveys link direction)
//   - tuned d3-style forces (charge / spring / light collision) for cleaner spacing
//   - smooth zoom-to-fit on first layout + double-click to re-fit
//
// P-KGVIZ.1 (ADR-0183): FORM IN PLACE. The settle no longer happens on screen - mounts pre-settle
// off-screen (kg_ops.presettle, time-boxed), open snapped to the final center, and stay PARKED.
// Live merges settle silently too, and resizes re-fit without reheating. The sim only runs visibly
// while the user is actually dragging a node.

import type { GraphNode, PersonalGraphData } from "./bridge.ts";
import { type FitBox, fitTransform, frameWork, hubIds, nodeAtPoint, presettle, robustBox, seedOrder, settleDone, settleStart, spiralPoint, stepForces, togglePick, zoomLod } from "./kg_ops.ts";

export const KIND_COLOR: Record<string, string> = {
  preference: "#46c8dc", interest: "#7ef0a8", decision: "#5e8df2", behavior: "#e8b23c",
  personality: "#e07bf0", skill: "#9bd2e0", goal: "#f3b8ff", relationship: "#84e3a6", link: "#aeb4c6",
};
export const TRUST_COLOR: Record<string, string> = { trusted: "#46d27e", untrusted: "#5e8df2", suspicious: "#e8b23c", quarantined: "#ef5f5f" };
export const kindLabel = (k: string): string => k.replace(/^user:/, "");
// P-KG-ORBIT.1 (ADR-0470): a stable hue for kinds outside KIND_COLOR (code-graph directories and symbol
// kinds), so the orbit view and the search dropdown can tell kinds apart. The flat view keeps its gray.
const KIND_PALETTE = ["#46c8dc", "#7ef0a8", "#5e8df2", "#e8b23c", "#e07bf0", "#f3b8ff", "#84e3a6", "#f08a5d", "#9bd2e0", "#c3e86b", "#ff9db0", "#b39cff"];
export function kindColor(kind: string): string {
  const k = kindLabel(kind);
  const known = KIND_COLOR[k];
  if (known) return known;
  let h = 0;
  for (let i = 0; i < k.length; i++) h = (Math.imul(h, 31) + k.charCodeAt(i)) >>> 0;
  return KIND_PALETTE[h % KIND_PALETTE.length]!;
}

interface SimNode extends GraphNode { x: number; y: number; vx: number; vy: number; r: number }
// P-KG-REL.1 (ADR-0075): callbacks for user-authored relationships. onRelate fires on a drag from one
// node onto another; onRelatePick fires as the multi-select pick set changes (for the "Relate" action).
export interface GraphHooks { onRelate?: (fromId: string, toId: string) => void; onRelatePick?: (ids: string[]) => void }
export interface GraphHandle {
  destroy: () => void; setLens: (l: "kind" | "trust") => void; fit: () => void; update: (data: PersonalGraphData) => void;
  setRelateMode: (on: boolean) => void; clearRelatePicks: () => void;
  setSearch: (ids: Set<string> | null) => void; // P-KG-SEARCH.1: highlight + center matching nodes
  setCalm: (on: boolean) => void; // P-PERF.2: live calm toggle (plug/unplug) - no remount, layout preserved
  select: (id: string | null) => void; // P-KG-ORBIT.1: select + bring a node into view, firing onSelect (search dropdown)
  /** P-WORLDS.KG4: mark DRAFT nodes (not yet in the graph): a gold dashed ring, and every link touching one draws as
   *  moving gold dashes. null clears it. */
  setDraft: (ids: ReadonlySet<string> | null) => void;
}
// P-PERF.2 (ADR-0129): per-mount fidelity knobs from the power/spec tier (see perf_tier.ts graphOpts).
// P-PERF.3 (ADR-0130): layout continuity - `positions` seeds nodes from a previous mount (a fully seeded
// mount is a STATIC paint, no settle explosion); `onPositions` harvests the layout back on destroy.
export interface GraphPerfOpts {
  forceCalm?: boolean;
  staticLayout?: boolean; // bounded pack previews: deterministic placement, no force simulation or particles
  settleFrames?: number;
  positions?: ReadonlyMap<string, { x: number; y: number }>;
  onPositions?: (pos: Map<string, { x: number; y: number }>) => void;
}

const NS = "http://www.w3.org/2000/svg";
const make = <K extends keyof SVGElementTagNameMap>(t: K): SVGElementTagNameMap[K] => document.createElementNS(NS, t);

const reducedMotion = (): boolean =>
  typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;

export function mountGraph(host: HTMLElement, data: PersonalGraphData, onSelect: (id: string | null) => void, hooks: GraphHooks = {}, perf: GraphPerfOpts = {}): GraphHandle {
  host.innerHTML = "";
  // calm: no particle flow, instant fit, loop parks when idle. From the OS reduced-motion preference OR
  // forced by the power tier (P-PERF.2) - mutable so plugging in / unplugging adapts a LIVE graph.
  const staticLayout = !!perf.staticLayout;
  let calm = staticLayout || !!perf.forceCalm || reducedMotion();
  // Mutable so the layout re-fits when the canvas resizes (side panel toggles, KG resizer, window).
  let W = host.clientWidth || 600, H = host.clientHeight || 420;
  let cx = W / 2, cy = H / 2;
  let lens: "kind" | "trust" = "kind";
  let scale = 1, tx = 0, ty = 0;
  let sel: string | null = null;
  let stopped = false;
  let userMoved = false; // suppresses the one-time auto-fit once the user interacts
  // P-KG-REL.1: manual relationship authoring. In relate mode a drag from one node onto another draws an
  // edge; clicking nodes builds an ordered pick set for the "Relate" action. Normal mode is unchanged.
  let relateMode = false;
  let relatePicks: string[] = [];
  let linkDrag: { from: SimNode; x: number; y: number } | null = null;
  let searchIds: Set<string> | null = null; // P-KG-SEARCH.1: matching nodes (null = no active search)
  let draftIds: ReadonlySet<string> | null = null; // P-WORLDS.KG4: nodes of a draft not yet committed

  // P-PERF.3: seed from the previous layout when we have it - a returning node lands where the user
  // last saw it; only genuinely NEW nodes take the spiral seeding (and then only they need to settle).
  // P-KG-FLAT.1 (ADR-0471): a cold node starts on a sunflower spiral in BFS order (linked nodes side by
  // side, unlinked ones on the rim) instead of a 130 px ring, which exploded big graphs into dust.
  let seededCount = 0;
  const dataIx = new Map(data.nodes.map((n, i) => [n.id, i]));
  const dataSprings = data.edges.flatMap((e) => { const a = dataIx.get(e.from), b = dataIx.get(e.to); return a === undefined || b === undefined ? [] : [[a, b] as const]; });
  const seedRank = new Array<number>(data.nodes.length);
  seedOrder(data.nodes.length, dataSprings, data.nodes.map((n) => n.count)).forEach((idx, k) => { seedRank[idx] = k; });
  const nodes: SimNode[] = data.nodes.map((n, i) => {
    const r = 7 + Math.min(15, n.count * 2.5);
    const p = perf.positions?.get(n.id);
    if (p) { seededCount++; return { ...n, x: p.x, y: p.y, vx: 0, vy: 0, r }; }
    const s = staticLayout ? spiralPoint(i, cx, cy, 52) : spiralPoint(seedRank[i]!, cx, cy);
    return { ...n, x: s.x, y: s.y, vx: 0, vy: 0, r };
  });
  const byId = new Map(nodes.map((n) => [n.id, n]));
  const edges = data.edges.filter((e) => byId.has(e.from) && byId.has(e.to));
  // P-KGVIZ.1: springs as index pairs so the pure physics step (kg_ops.stepForces) needs no id lookups.
  // Rebuilt whenever nodes/edges mutate (update()) - indices shift on splice.
  const buildSprings = (): Array<readonly [number, number]> => {
    const ix = new Map(nodes.map((n, i) => [n.id, i]));
    return edges.map((e) => [ix.get(e.from)!, ix.get(e.to)!] as const);
  };
  let springs = staticLayout ? [] : buildSprings();

  // P-KG-FLAT.1: unknown kinds (code-graph dirs, symbol kinds, KB page kinds) get the same stable hue as
  // in Orbit instead of one flat gray, so the flat view reads by kind too.
  const colorOf = (n: SimNode): string => (lens === "trust" ? TRUST_COLOR[n.trust] ?? "#888" : kindColor(n.kind));

  const svg = make("svg"); svg.setAttribute("class", "kg-svg"); svg.setAttribute("width", "100%"); svg.setAttribute("height", "100%");

  // ── one reusable, cheap soft-glow filter (a single blur shared by every node) ──
  const defs = make("defs");
  const filt = make("filter");
  filt.setAttribute("id", "kgGlow");
  filt.setAttribute("x", "-60%"); filt.setAttribute("y", "-60%");
  filt.setAttribute("width", "220%"); filt.setAttribute("height", "220%");
  const blur = make("feGaussianBlur");
  blur.setAttribute("in", "SourceGraphic"); blur.setAttribute("stdDeviation", "2.4"); blur.setAttribute("result", "b");
  const merge = make("feMerge");
  const m1 = make("feMergeNode"); m1.setAttribute("in", "b");
  const m2 = make("feMergeNode"); m2.setAttribute("in", "SourceGraphic");
  merge.append(m1, m2); filt.append(blur, merge); defs.append(filt); svg.append(defs);

  const vp = make("g");
  const edgeG = make("g"); const partG = make("g"); const nodeG = make("g");
  nodeG.setAttribute("class", "kg-nodes"); // hosts the shared glow filter via CSS
  vp.append(edgeG, partG, nodeG); svg.append(vp); host.append(svg);
  if (calm) partG.style.display = "none"; // reduced-motion: hide the flow particles entirely
  // P-KG-REL.1: a single ghost edge that follows the cursor while dragging to relate two nodes.
  const ghost = make("path"); ghost.setAttribute("class", "kg-ghost"); ghost.style.display = "none"; vp.insertBefore(ghost, nodeG);
  const drawGhost = () => {
    if (!linkDrag) { ghost.style.display = "none"; return; }
    ghost.style.display = "";
    ghost.setAttribute("d", `M${linkDrag.from.x.toFixed(1)} ${linkDrag.from.y.toFixed(1)} L${linkDrag.x.toFixed(1)} ${linkDrag.y.toFixed(1)}`);
  };

  // ── edges as curved paths + a few flow particles each (cap for perf on bigger graphs) ──
  const PPE = staticLayout ? 0 : edges.length > 36 ? 1 : edges.length > 14 ? 2 : 3; // particles per edge
  interface EdgeGeom { ax: number; ay: number; ccx: number; ccy: number; bx: number; by: number; col: string }
  interface EdgeEl { e: (typeof edges)[number]; path: SVGPathElement; parts: SVGCircleElement[]; geom?: EdgeGeom }
  const edgeEls: EdgeEl[] = edges.map((e) => {
    const path = make("path"); path.setAttribute("class", "kg-edge"); edgeG.append(path);
    const parts: SVGCircleElement[] = [];
    for (let i = 0; i < PPE; i++) { const c = make("circle"); c.setAttribute("class", "kg-part"); c.setAttribute("r", "1.7"); partG.append(c); parts.push(c); }
    return { e, path, parts };
  });

  const elFor = new Map<string, { g: SVGGElement; c: SVGCircleElement; t: SVGTextElement }>();
  const mkNodeEl = (n: SimNode) => {
    const g = make("g"); g.setAttribute("class", "kg-node"); (g as SVGGElement & { dataset: DOMStringMap }).dataset.id = n.id;
    const c = make("circle");
    const t = make("text"); t.setAttribute("class", "kg-label");
    t.textContent = n.name.length > 22 ? n.name.slice(0, 21) + "…" : n.name;
    g.append(c, t); nodeG.append(g); elFor.set(n.id, { g, c, t });
  };
  for (const n of nodes) mkNodeEl(n);

  // P-KG-FLAT.1 (ADR-0471): zoom level of detail. Zoomed out, every label used to render as an
  // unreadable smear and dots shrank to specks; now dots keep a tappable size, label text grows against
  // the zoom-out, and only hubs (plus hovered / selected / matched / picked nodes, via CSS) keep a label.
  let hubs = hubIds(nodes);
  let lodScale = -1;
  const sizeNodes = (force = false) => {
    if (!force && lodScale > 0 && Math.abs(scale - lodScale) < lodScale * 0.04) return; // ignore tiny zoom jitter
    lodScale = scale;
    const lod = zoomLod(scale);
    svg.classList.toggle("kg-lod", !lod.allLabels);
    svg.style.setProperty("--kg-ls", lod.labelScale.toFixed(2));
    for (const n of nodes) {
      const e = elFor.get(n.id); if (!e) continue;
      const rr = n.r * lod.nodeGrow;
      e.c.setAttribute("r", rr.toFixed(1));
      e.t.setAttribute("y", (-rr - 5 * lod.labelScale).toFixed(1));
      e.g.classList.toggle("hub", hubs.has(n.id));
    }
  };

  // quadratic-bezier helpers (a gentle, consistent curve per edge)
  const ctrl = (a: SimNode, b: SimNode): [number, number] => {
    const mx = (a.x + b.x) / 2, my = (a.y + b.y) / 2;
    let dx = b.x - a.x, dy = b.y - a.y; const len = Math.hypot(dx, dy) || 1;
    const k = Math.min(46, len * 0.16); // curvature scales with length, capped
    return [mx + (-dy / len) * k, my + (dx / len) * k];
  };
  const bez = (a: number, c: number, b: number, t: number): number => { const u = 1 - t; return u * u * a + 2 * u * t * c + t * t * b; };

  let phase = 0; // advances every (animating) frame to drive particle flow
  // The EXPENSIVE pass: edge paths, node transforms, viewport transform. Only run when geometry actually
  // changed (sim stepping / fit easing / drag / pan / selection / lens) - see #114. It also caches each
  // edge's endpoints + control point so the cheap particle pass below needs no recompute while idle.
  const paintLayout = () => {
    for (const ed of edgeEls) {
      const a = byId.get(ed.e.from)!, b = byId.get(ed.e.to)!;
      const [ccx, ccy] = ctrl(a, b);
      ed.path.setAttribute("d", `M${a.x.toFixed(1)} ${a.y.toFixed(1)} Q${ccx.toFixed(1)} ${ccy.toFixed(1)} ${b.x.toFixed(1)} ${b.y.toFixed(1)}`);
      ed.geom = { ax: a.x, ay: a.y, ccx, ccy, bx: b.x, by: b.y, col: colorOf(a) }; // source node → flow color
      ed.path.classList.toggle("draft", !!draftIds && (draftIds.has(ed.e.from) || draftIds.has(ed.e.to))); // P-WORLDS.KG4
    }
    for (const n of nodes) {
      const e = elFor.get(n.id)!;
      e.g.setAttribute("transform", `translate(${n.x.toFixed(1)},${n.y.toFixed(1)})`);
      e.c.setAttribute("fill", colorOf(n));
      e.g.classList.toggle("sel", n.id === sel);
      e.g.classList.toggle("rel", relatePicks.includes(n.id)); // P-KG-REL.1 multi-select pick highlight
      e.g.classList.toggle("match", !!searchIds && searchIds.has(n.id)); // P-KG-SEARCH.1 highlight
      e.g.classList.toggle("dim", !!searchIds && !searchIds.has(n.id)); // ...and dim the rest
      e.g.classList.toggle("draft", !!draftIds && draftIds.has(n.id)); // P-WORLDS.KG4: not yet in the graph
    }
    vp.setAttribute("transform", `translate(${tx.toFixed(1)},${ty.toFixed(1)}) scale(${scale.toFixed(3)})`);
    sizeNodes();
  };
  // The CHEAP pass: move the flow particles along each edge's cached curve. Keeps the graph looking alive
  // without re-deriving any geometry. Skipped entirely under reduced-motion (particles are hidden).
  const paintParticles = () => {
    if (calm) return;
    for (const ed of edgeEls) {
      const g = ed.geom; if (!g) continue;
      for (let i = 0; i < ed.parts.length; i++) {
        const t = ((phase * 0.0045) + i / ed.parts.length) % 1; // calmer travel, source → target
        const c = ed.parts[i]!;
        c.setAttribute("cx", bez(g.ax, g.ccx, g.bx, t).toFixed(1));
        c.setAttribute("cy", bez(g.ay, g.ccy, g.by, t).toFixed(1));
        c.setAttribute("fill", g.col); c.style.color = g.col; // color drives the CSS drop-shadow glow
      }
    }
  };
  const paint = () => { paintLayout(); paintParticles(); }; // full repaint for one-shot callers (mount, setLens, update)

  // ── smooth zoom-to-fit (eased toward a target transform over a few frames) ──
  let fitT: { sc: number; tx: number; ty: number } | null = null;
  const computeFit = (subset?: SimNode[], snap = false) => {
    let box: FitBox | null;
    if (subset && subset.length) { // P-KG-SEARCH.1: fit exactly to the matches
      box = { minX: Infinity, minY: Infinity, maxX: -Infinity, maxY: -Infinity };
      for (const n of subset) { box.minX = Math.min(box.minX, n.x - n.r); box.minY = Math.min(box.minY, n.y - n.r); box.maxX = Math.max(box.maxX, n.x + n.r); box.maxY = Math.max(box.maxY, n.y + n.r); }
    } else box = robustBox(nodes); // P-KG-FLAT.1: a few stragglers no longer shrink the whole graph
    if (!box) return;
    const t = fitTransform(box, W, H); // low min-scale floor → big graphs actually fit (#112)
    if (!t) return;
    // P-KGVIZ.1: a snapped fit opens the view AT the final center - no camera glide on a formed mount.
    if (snap) { scale = t.sc; tx = t.tx; ty = t.ty; fitT = null; return; }
    fitT = t; kick(); // a fit needs the loop running to ease toward it
  };

  let drag: SimNode | null = null;
  // P-PERF.2: the settle budget is tier-scaled - fewer O(n^2) frames on battery/weak machines.
  const SETTLE = Math.max(60, Math.min(1200, Math.round(perf.settleFrames ?? 480)));
  // P-PERF.3: a seeded mount skips some or ALL of the settle (static paint / short nestle).
  const startPlan = settleStart(seededCount, nodes.length, SETTLE);
  let frames = staticLayout ? SETTLE : startPlan.frames, raf = 0, idleParity = 0;
  // P-KGVIZ.1 (ADR-0183): FORM IN PLACE. With hundreds of nodes the old on-screen settle meant seconds
  // of shaking while the camera chased checkpoints - disorienting and un-grabbable. Any settle a mount
  // still needs now runs here, OFF-SCREEN and time-boxed, before the first paint; the sim is then
  // PARKED (a stable, slightly-imperfect layout beats a wobbling perfect one). The user opens onto the
  // final layout at its final center and can pan/drag immediately.
  let formed = false;
  if (frames < SETTLE && nodes.length > 0) {
    frames = presettle(nodes, springs, cx, cy, { settle: SETTLE, frames, deadlineMs: calm ? 220 : 420 });
    frames = SETTLE;
    formed = true;
  }
  // Restart the rAF loop if it parked itself while idle (reduced-motion). No-op if already running.
  const kick = () => { if (!stopped && raf === 0) raf = requestAnimationFrame(tick); };
  const tick = () => {
    if (stopped) return;
    const simActive = !staticLayout && (frames < SETTLE || !!drag);
    if (simActive) {
      // P-KGVIZ.1: the physics lives in kg_ops.stepForces - ONE source for this live tick and the
      // off-screen pre-settle, so "form in place" lands on the same layout the old visible settle did.
      const kinetic = stepForces(nodes, springs, cx, cy, frames, drag ? nodes.indexOf(drag) : -1);
      frames++;
      // P-PERF.3 (ADR-0130): stop the O(n^2) sim as soon as motion visibly dies instead of burning the
      // whole budget - most graphs converge in 100-150 frames. Ends with the final fit the frame-
      // checkpoint fits would have delivered.
      if (!drag && settleDone(kinetic, nodes.length, frames) && frames < SETTLE) {
        frames = SETTLE;
        if (!userMoved) computeFit();
      }
      // Re-fit at a few checkpoints (not just frame 90) so a LARGE graph that's still spreading gets a
      // corrected fit as it settles (#112). Each eases smoothly, so it reads as one continuous settle.
      if (!userMoved && (frames === 90 || frames === 240 || frames === SETTLE - 2)) computeFit();
    }
    if (fitT) { // ease current transform toward the fit target (snap instantly for reduced-motion)
      const k = calm ? 1 : 0.12; // gentler glide than before, less springy
      scale += (fitT.sc - scale) * k; tx += (fitT.tx - tx) * k; ty += (fitT.ty - ty) * k;
      if (calm || (Math.abs(fitT.sc - scale) < 0.002 && Math.abs(fitT.tx - tx) < 0.5 && Math.abs(fitT.ty - ty) < 0.5)) { scale = fitT.sc; tx = fitT.tx; ty = fitT.ty; fitT = null; }
    }
    // #114: only do the expensive layout repaint when something moved; keep particles flowing (throttled
    // when idle); and under reduced-motion, park the loop entirely once nothing is left to animate.
    const work = frameWork({ simActive, easing: !!fitT, calm, parity: idleParity++ });
    if (work.layout) paintLayout();
    if (work.particles) { phase++; paintParticles(); }
    if (work.stop) { raf = 0; return; } // idle + no particles → stop burning CPU; kick() resumes it
    raf = requestAnimationFrame(tick);
  };
  raf = requestAnimationFrame(tick);
  const reheat = () => { if (!staticLayout && !stopped && frames > SETTLE - 160) { frames = SETTLE - 160; kick(); } };

  let pan: { x: number; y: number } | null = null, moved = false;
  // Pointer offset in layout px: the bounding rect is visual px, which differ under an ancestor CSS `zoom`
  // (the browser build's app zoom), so a dragged node or the wheel anchor drifted off the cursor.
  const svgPoint = (ev: MouseEvent): [number, number] => {
    const r = svg.getBoundingClientRect(), k = r.width ? svg.clientWidth / r.width : 1;
    return [(ev.clientX - r.left) * k, (ev.clientY - r.top) * k];
  };
  const toGraph = (ev: MouseEvent): [number, number] => { const [mx, my] = svgPoint(ev); return [(mx - tx) / scale, (my - ty) / scale]; };
  const onDown = (ev: MouseEvent) => {
    moved = false; fitT = null;
    const t = (ev.target as Element).closest(".kg-node") as (SVGGElement & { dataset: DOMStringMap }) | null;
    const node = t ? byId.get(t.dataset.id!) ?? null : null;
    // Relate mode: a press on a node starts an edge-draw (not a reposition); empty space still pans.
    if (relateMode && node) { linkDrag = { from: node, x: node.x, y: node.y }; kick(); }
    else if (node) drag = node;
    else pan = { x: ev.clientX - tx, y: ev.clientY - ty };
    if (drag) kick(); // resume the loop if it parked while idle (reduced-motion)
  };
  const onMove = (ev: MouseEvent) => {
    if (linkDrag) { [linkDrag.x, linkDrag.y] = toGraph(ev); moved = true; drawGhost(); }
    else if (drag) { const [gx, gy] = toGraph(ev); drag.x = gx; drag.y = gy; moved = true; userMoved = true; reheat(); paint(); }
    else if (pan) { tx = ev.clientX - pan.x; ty = ev.clientY - pan.y; moved = true; userMoved = true; paint(); }
  };
  const onUp = () => {
    if (linkDrag) {
      const from = linkDrag.from;
      const target = moved ? nodeAtPoint(nodes, linkDrag.x, linkDrag.y, from.id) : null;
      if (target) hooks.onRelate?.(from.id, target); // dragged onto another node → author an edge
      else if (!moved) { relatePicks = togglePick(relatePicks, from.id); hooks.onRelatePick?.([...relatePicks]); } // a click = multi-pick
      linkDrag = null; drawGhost(); paint();
    } else if (drag && !moved) { sel = sel === drag.id ? null : drag.id; onSelect(sel); paint(); }
    else if (pan && !moved) { if (sel) { sel = null; onSelect(null); paint(); } }
    drag = null; pan = null;
  };
  const onWheel = (ev: WheelEvent) => {
    ev.preventDefault(); fitT = null; userMoved = true;
    const [mx, my] = svgPoint(ev);
    const ns = Math.max(0.3, Math.min(3, scale * Math.exp(-ev.deltaY * 0.0015)));
    tx = mx - (mx - tx) * (ns / scale); ty = my - (my - ty) * (ns / scale); scale = ns; paint();
  };
  const onDbl = (ev: MouseEvent) => { if (!(ev.target as Element).closest(".kg-node")) computeFit(); };
  svg.addEventListener("mousedown", onDown);
  window.addEventListener("mousemove", onMove);
  window.addEventListener("mouseup", onUp);
  svg.addEventListener("wheel", onWheel, { passive: false });
  svg.addEventListener("dblclick", onDbl);

  // Re-fit when the canvas changes size (the facts side-panel showing/hiding, the KG resizer, or the
  // window). Only auto-refits when the user hasn't manually panned/zoomed, so their view is preserved.
  const ro = new ResizeObserver(() => {
    const nw = host.clientWidth, nh = host.clientHeight;
    if (!nw || !nh || (nw === W && nh === H)) return;
    W = nw; H = nh; cx = W / 2; cy = H / 2;
    // P-KGVIZ.1: a resize re-FITS but no longer reheats the sim - toggling the side panel used to
    // shake the whole layout for 160 frames. The layout is fine; only the camera needs to adjust.
    if (!userMoved) computeFit();
  });
  ro.observe(host);

  // P-KGVIZ.1: every mount is static now (pre-settled or fully seeded) - snap the one-time fit so the
  // view OPENS at the settled center (no camera glide), then paint once. A short opacity fade reveals
  // the formed graph; motion-free, and skipped entirely under calm/reduced-motion.
  if ((staticLayout || formed || startPlan.needsFit) && !userMoved) computeFit(undefined, true);
  paint();
  if (formed && !calm) svg.classList.add("kg-form");

  // Position-preserving merge of fresh data into the LIVE simulation (issue #54 follow-up): keep
  // existing nodes AND their x/y (so the layout doesn't jump), add new nodes near the center so they
  // animate in, drop removed ones, then rebuild the cheap edge layer. Reheats so new nodes settle.
  const update = (next: PersonalGraphData) => {
    const incoming = new Map(next.nodes.map((n) => [n.id, n]));
    for (let i = nodes.length - 1; i >= 0; i--) { // drop removed nodes
      const n = nodes[i]!;
      if (!incoming.has(n.id)) { elFor.get(n.id)?.g.remove(); elFor.delete(n.id); byId.delete(n.id); nodes.splice(i, 1); }
    }
    for (const nd of next.nodes) { // add new + refresh existing (KEEP position)
      const r = 7 + Math.min(15, nd.count * 2.5);
      const ex = byId.get(nd.id);
      if (ex) {
        ex.name = nd.name; ex.kind = nd.kind; ex.trust = nd.trust; ex.count = nd.count; ex.r = r;
        const el = elFor.get(nd.id);
        if (el) el.t.textContent = nd.name.length > 22 ? nd.name.slice(0, 21) + "…" : nd.name; // radius + label offset: sizeNodes below
      } else {
        const sn: SimNode = { ...nd, x: cx + (Math.random() - 0.5) * 60, y: cy + (Math.random() - 0.5) * 60, vx: 0, vy: 0, r };
        nodes.push(sn); byId.set(sn.id, sn); mkNodeEl(sn);
      }
    }
    for (const ed of edgeEls) { ed.path.remove(); for (const p of ed.parts) p.remove(); } // rebuild edges (cheap)
    edgeEls.length = 0; edges.length = 0;
    for (const e of next.edges.filter((e) => byId.has(e.from) && byId.has(e.to))) {
      edges.push(e);
      const path = make("path"); path.setAttribute("class", "kg-edge"); edgeG.append(path);
      const parts: SVGCircleElement[] = [];
      for (let i = 0; i < PPE; i++) { const c = make("circle"); c.setAttribute("class", "kg-part"); c.setAttribute("r", "1.7"); partG.append(c); parts.push(c); }
      edgeEls.push({ e, path, parts });
    }
    if (!staticLayout) springs = buildSprings(); // only force layouts need spring indices
    // P-KGVIZ.1: live merges settle OFF-SCREEN too (the old reheat meant every incoming fact shook the
    // whole graph for 160 visible frames). Newcomers nestle among inertia-pinned neighbors silently.
    if (!staticLayout && !drag) { presettle(nodes, springs, cx, cy, { settle: SETTLE, frames: Math.max(0, SETTLE - 160), deadlineMs: 200 }); frames = SETTLE; }
    else reheat(); // mid-drag: keep the live sim (the hold must stay under the cursor)
    hubs = hubIds(nodes); sizeNodes(true); // new radii, labels and hub set at the current zoom
    paint();
  };

  return {
    destroy() {
      stopped = true; cancelAnimationFrame(raf); ro.disconnect(); window.removeEventListener("mousemove", onMove); window.removeEventListener("mouseup", onUp); host.innerHTML = "";
      perf.onPositions?.(new Map(nodes.map((n) => [n.id, { x: n.x, y: n.y }]))); // P-PERF.3: harvest the layout for the next mount
    },
    setLens(l) { lens = l; paint(); },
    fit() { userMoved = true; computeFit(); },
    update,
    setRelateMode(on) {
      relateMode = on;
      host.classList.toggle("kg-relating", on); // CSS swaps the cursor to a crosshair
      if (!on) { relatePicks = []; linkDrag = null; drawGhost(); hooks.onRelatePick?.([]); } // leaving the mode clears picks
      paint();
    },
    clearRelatePicks() { relatePicks = []; linkDrag = null; drawGhost(); hooks.onRelatePick?.([]); paint(); },
    setSearch(ids) {
      searchIds = ids && ids.size ? ids : null;
      if (searchIds) { userMoved = true; computeFit(nodes.filter((n) => searchIds!.has(n.id))); } // center on the matches
      paint(); // apply / clear the dim+match classes
    },
    setCalm(on) { // P-PERF.2: unplugging calms a live graph in place; plugging in resumes the flow
      on = staticLayout || on;
      if (calm === on) return;
      calm = on;
      partG.style.display = on ? "none" : "";
      if (!on) kick(); // particles need the loop running again (it may have parked while calm)
      paint();
    },
    setDraft(ids) { draftIds = ids && ids.size ? ids : null; paint(); },
    select(id) { // P-KG-ORBIT.1: the search dropdown's pick - select, glide the node to the center, open its panel
      if (!id) { if (sel) { sel = null; onSelect(null); paint(); } return; }
      const n = byId.get(id);
      if (!n) { onSelect(id); return; } // not drawn (capped out): the side panel still opens
      sel = id; userMoved = true;
      const sc = Math.max(scale, 1);
      fitT = { sc, tx: W / 2 - n.x * sc, ty: H / 2 - n.y * sc }; kick();
      onSelect(id); paint();
    },
  };
}
