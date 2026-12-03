// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_model.ts - P-WORLDS.KG1 (ADR-0705): the pure half of the Knowledge World. No DOM, no three.
//
// growForest turns the knowledge graph the Knowledge panel shows (PersonalGraphData: the personal graph, the compiled
// KB or the code graph) into banyan trees around the cabin: one tree per connected component (the largest first, the
// smallest grafted onto the trees as side limbs), a BFS spanning tree per component as the limbs, every node a glowing
// leaf, every KG edge a vein (along a limb, a vine between limbs of one tree, or a ground root between two trees).
// Hubs (many connections) and loners (one or none) may hide a treasure: eggsFor picks them deterministically from the
// node id, so the same graph always hides the same things. The collection (what was found, where it was placed) is a
// small versioned record kept as one engine-kept UI preference (lucid.kgw.v1, ADR-0697). It names eggs by a hash of
// the node id, never the node's id or text, and holds no positions of the graph (ADR-0084).

import type { GraphNode, PersonalGraphData } from "./bridge.ts";
import { hash32 } from "./kg_orbit_layout.ts";
import { isKgwTime, type KgwTime } from "./kgw_daylight.ts"; // P-WORLDS.KG17 (ADR-0732)
import type { KgwBox, KgwCabinStyle, KgwRarity, KgwSurfaceKind } from "./kgw_parts.ts";
import type { CastPin } from "./viz_cast_prefs.ts";
import type { WorldRole } from "./viz_world_api.ts";

export type Vec3 = [number, number, number];

/** Where the lake lies (world x/z): in front of the cabin, past the porch. */
export const LAKE = Object.freeze({ cx: 0, cz: 21, rx: 13, rz: 8.5 });
/** No tree stands within this angle (radians) of +Z, the lake's side of the cabin. */
export const LAKE_ARC = (58 * Math.PI) / 180;
/** The first ring of trees starts this far from the cabin. */
export const RING_START = 13;
export const MAX_TREES = 9;

// ------------------------------------------------------------------------------------------------ the forest

export interface KgwLeaf {
  readonly id: string;
  readonly name: string;
  readonly kind: string;
  readonly trust: string;
  /** Distinct neighbors in the KG. */
  readonly degree: number;
  readonly tree: number;
  /** Steps from the tree's crown (0: the crown root). */
  readonly depth: number;
  /** The leaf it hangs from (null: the crown root of its tree). */
  readonly parent: string | null;
  readonly pos: Vec3;
  /** 0..1 how connected it is next to the busiest leaf. */
  readonly weight: number;
}

export interface KgwTree {
  readonly index: number;
  readonly root: string;
  /** Where the trunk meets the ground, and where it meets the crown. */
  readonly base: Vec3;
  readonly top: Vec3;
  readonly crown: number;
  readonly size: number;
}

/** P-WORLDS.KG6: what a palm limb is (palmForest): the crown root's heart on its trunk, a frond from a crown's heart to
 *  the leaf at its tip, a short stem to a leaflet along a frond, a coconut's stalk (drawn from its palm's heart), or a
 *  hanging link from a palm's heart to the next palm's heart. */
export type KgwLimbShape = "crown" | "frond" | "stem" | "nut" | "link";

/** A limb: from a leaf (or the trunk top) to the leaf it carries. `load`: leaves it carries, itself included. */
export interface KgwLimb {
  readonly from: Vec3; readonly to: Vec3; readonly load: number; readonly tree: number; readonly child: string;
  /** Set by palmForest only. */
  readonly shape?: KgwLimbShape;
}

export type KgwVeinKind = "limb" | "vine" | "root";
export interface KgwVein { readonly a: string; readonly b: string; readonly kind: KgwVeinKind }

/** An aerial prop root hanging from a well connected leaf to the ground (the banyan's signature). */
export interface KgwPropRoot { readonly from: Vec3; readonly to: Vec3; readonly leaf: string }

export interface KgwForest {
  readonly trees: readonly KgwTree[];
  readonly leaves: ReadonlyMap<string, KgwLeaf>;
  readonly limbs: readonly KgwLimb[];
  readonly veins: readonly KgwVein[];
  readonly roots: readonly KgwPropRoot[];
  readonly maxDegree: number;
  /** P-WORLDS.KG6: the palms the forest stands on (palmForest only). */
  readonly palms?: readonly KgwPalm[];
}

/** P-WORLDS.KG6: one palm of the Island style. Its trunk rises from `base` and curves up to `top`; the crown's heart
 *  (`heart`, where its head leaf glows) sits just above; every frond runs from the heart to a tip (some tips carry a
 *  leaf, the rest fill the crown). */
export interface KgwPalm {
  readonly tree: number;
  readonly head: string;
  readonly base: Vec3;
  readonly top: Vec3;
  readonly heart: Vec3;
  readonly fronds: readonly Vec3[];
}

const TAU = Math.PI * 2;
const clamp = (x: number, lo: number, hi: number): number => (x < lo ? lo : x > hi ? hi : x);
/** A deterministic 0..1 per (id, salt). */
export function hash01(id: string, salt: number): number {
  let t = (hash32(id) ^ Math.imul(salt + 0x9e37, 0x85ebca6b)) >>> 0;
  t = Math.imul(t ^ (t >>> 16), 0x7feb352d);
  t = Math.imul(t ^ (t >>> 15), 0x846ca68b);
  return ((t ^ (t >>> 16)) >>> 0) / 4294967296;
}

interface Clean { nodes: GraphNode[]; adj: Map<string, string[]>; edges: [string, string][] }

/** Unique nodes, edges between known distinct nodes, once per pair. */
function clean(data: Pick<PersonalGraphData, "nodes" | "edges">): Clean {
  const nodes: GraphNode[] = [];
  const seen = new Set<string>();
  for (const n of data.nodes) if (n && typeof n.id === "string" && !seen.has(n.id)) { seen.add(n.id); nodes.push(n); }
  const adj = new Map<string, string[]>(nodes.map((n) => [n.id, []]));
  const pairs = new Set<string>();
  const edges: [string, string][] = [];
  for (const e of data.edges) {
    if (!e || e.from === e.to || !adj.has(e.from) || !adj.has(e.to)) continue;
    const k = e.from < e.to ? `${e.from}\u0000${e.to}` : `${e.to}\u0000${e.from}`;
    if (pairs.has(k)) continue;
    pairs.add(k);
    edges.push([e.from, e.to]);
    adj.get(e.from)!.push(e.to);
    adj.get(e.to)!.push(e.from);
  }
  return { nodes, adj, edges };
}

/** Connected components, largest first (ties: the smaller id hash first, so the order is stable). */
function components(c: Clean): string[][] {
  const seen = new Set<string>();
  const out: string[][] = [];
  for (const n of c.nodes) {
    if (seen.has(n.id)) continue;
    const comp: string[] = [];
    const q = [n.id];
    seen.add(n.id);
    while (q.length) {
      const id = q.pop()!;
      comp.push(id);
      for (const m of c.adj.get(id)!) if (!seen.has(m)) { seen.add(m); q.push(m); }
    }
    out.push(comp);
  }
  const key = (comp: string[]): number => Math.min(...comp.map(hash32));
  return out.sort((a, b) => b.length - a.length || key(a) - key(b));
}

/** The banyan's proportions for a tree of `size` leaves. */
export function treeShape(size: number): { crown: number; trunk: number; lift: number } {
  const s = Math.sqrt(Math.max(1, size));
  return { crown: clamp(2.4 + s * 1.05, 3, 11.5), trunk: clamp(4.2 + s * 0.55, 4.5, 9), lift: clamp(1.2 + s * 0.35, 1.5, 4.5) };
}

/** Tree bases on rings around the cabin, skipping the lake's arc: the biggest straight behind, then alternating
 *  sides; a ring that is full opens the next one further out. */
export function placeTrees(crowns: readonly number[]): Vec3[] {
  const out: Vec3[] = [];
  let ring = 0;
  let radius = RING_START + (crowns[0] ?? 4);
  let left = Math.PI, right = Math.PI; // angles measured from +Z, clockwise seen from above
  let firstInRing = true;
  const limit = TAU - LAKE_ARC; // the far edge of the arc on the left side
  for (let i = 0; i < crowns.length; i++) {
    const r = crowns[i]!;
    const need = 2 * Math.asin(clamp((r + 1.2) / radius, 0, 1));
    let angle: number;
    if (firstInRing) {
      angle = Math.PI + (ring % 2 ? need / 2 : 0);
      left = angle + need / 2;
      right = angle - need / 2;
      firstInRing = false;
    } else if (i % 2 === 1 && right - need >= LAKE_ARC) {
      angle = right - need / 2;
      right -= need;
    } else if (left + need <= limit) {
      angle = left + need / 2;
      left += need;
    } else if (right - need >= LAKE_ARC) {
      angle = right - need / 2;
      right -= need;
    } else {
      ring++;
      radius += 2 * Math.max(...crowns.slice(0, i + 1)) + 4;
      firstInRing = true;
      i--;
      continue;
    }
    out.push([Math.sin(angle) * radius, 0, Math.cos(angle) * radius]);
  }
  return out;
}

/** The knowledge graph as banyan trees around the cabin. Deterministic for a graph. */
export function growForest(data: Pick<PersonalGraphData, "nodes" | "edges">, maxTrees = MAX_TREES): KgwForest {
  const c = clean(data);
  const byId = new Map(c.nodes.map((n) => [n.id, n]));
  const degree = (id: string): number => c.adj.get(id)!.length;
  let maxDegree = 0;
  for (const n of c.nodes) maxDegree = Math.max(maxDegree, degree(n.id));
  const byDegree = (a: string, b: string): number => degree(b) - degree(a) || hash32(a) - hash32(b);
  const comps = components(c);
  // Trees grow from hubs: about one per 26 leaves (at most maxTrees), shared among the components by size, each hub at
  // least 3 hops from the others of its component. Every leaf joins its nearest hub (a multi-source BFS), so one giant
  // component still grows several trees, and the edges between two trees become ground roots.
  const total = c.nodes.length;
  const want = clamp(Math.ceil(total / 26), 1, Math.max(1, maxTrees));
  const centers: string[][] = [];
  let left = want;
  comps.forEach((comp, i) => {
    const quota = left <= 0 ? 0 : i === 0 ? Math.max(1, Math.round((want * comp.length) / Math.max(1, total))) : comp.length >= 4 ? Math.max(1, Math.round((want * comp.length) / total)) : 0;
    const take = Math.min(quota, left);
    left -= take;
    const picked: string[] = [];
    const near = new Set<string>();
    for (const id of [...comp].sort(byDegree)) {
      if (picked.length >= take) break;
      if (near.has(id)) continue;
      picked.push(id);
      for (const m of c.adj.get(id)!) { near.add(m); for (const k of c.adj.get(m)!) near.add(k); }
    }
    centers.push(picked);
  });
  const treeOf = new Map<string, number>();
  const parentOf = new Map<string, string | null>();
  const depthOf = new Map<string, number>();
  const children = new Map<string, string[]>();
  const orders: string[][] = [];
  const treeRoots: string[] = [];
  const link = (child: string, parent: string): void => {
    parentOf.set(child, parent);
    depthOf.set(child, depthOf.get(parent)! + 1);
    children.set(parent, [...(children.get(parent) ?? []), child]);
  };
  const bfs = (queue: string[]): void => {
    while (queue.length) {
      const id = queue.shift()!;
      orders[treeOf.get(id)!]!.push(id);
      for (const m of c.adj.get(id)!.filter((k) => !depthOf.has(k)).sort(byDegree)) {
        treeOf.set(m, treeOf.get(id)!);
        link(m, id);
        queue.push(m);
      }
    }
  };
  comps.forEach((_, ci) => {
    const seeds = centers[ci]!;
    if (!seeds.length) return;
    for (const s of seeds) {
      treeOf.set(s, orders.length);
      parentOf.set(s, null);
      depthOf.set(s, 0);
      treeRoots.push(s);
      orders.push([]);
    }
    bfs([...seeds]);
  });
  // A component with no hub of its own grafts onto the tree its first id hashes to: a side limb of that crown.
  comps.forEach((comp, ci) => {
    if (centers[ci]!.length) return;
    const ti = hash32(comp[0]!) % treeRoots.length;
    const g = [...comp].sort(byDegree)[0]!;
    treeOf.set(g, ti);
    link(g, treeRoots[ti]!);
    bfs([g]);
  });
  const shapes = orders.map((o) => treeShape(o.length));
  // The biggest tree takes the spot straight behind the cabin, the rest fan out by size.
  const rank = orders.map((_, i) => i).sort((a, b) => orders[b]!.length - orders[a]!.length || a - b);
  const spots = placeTrees(rank.map((i) => shapes[i]!.crown));
  const bases: Vec3[] = [];
  rank.forEach((ti, k) => { bases[ti] = spots[k]!; });

  const leaves = new Map<string, KgwLeaf>();
  const limbs: KgwLimb[] = [];
  const roots: KgwPropRoot[] = [];
  const outTrees: KgwTree[] = [];

  orders.forEach((order, ti) => {
    const root = treeRoots[ti]!;
    // Leaves under each node (itself included), for the angle each subtree takes and the limb thickness. BFS order
    // puts every child after its parent, so one backward pass sums them.
    const load = new Map<string, number>();
    for (let i = order.length - 1; i >= 0; i--) {
      const id = order[i]!;
      load.set(id, 1 + (children.get(id) ?? []).reduce((s, k) => s + load.get(k)!, 0));
    }
    let maxDepth = 1;
    for (const id of order) maxDepth = Math.max(maxDepth, depthOf.get(id)!);
    const shape = shapes[ti]!;
    const base = bases[ti]!;
    const top: Vec3 = [base[0], shape.trunk, base[2]];
    outTrees.push({ index: ti, root, base, top, crown: shape.crown, size: order.length });
    // Radial layout: each child takes a slice of its parent's angle in proportion to its load.
    const range = new Map<string, [number, number]>([[root, [hash01(root, 3) * TAU, hash01(root, 3) * TAU + TAU]]]);
    for (const id of order) {
      const [a0, a1] = range.get(id)!;
      const kids = children.get(id) ?? [];
      const total = kids.reduce((s, k) => s + load.get(k)!, 0);
      let a = a0;
      for (const k of kids) {
        const span = ((a1 - a0) * load.get(k)!) / Math.max(1, total);
        range.set(k, [a, a + span]);
        a += span;
      }
      const d = depthOf.get(id)!;
      const [r0, r1] = range.get(id)!;
      const ang = d === 0 ? 0 : (r0 + r1) / 2 + (hash01(id, 5) - 0.5) * Math.min(0.5, (r1 - r0) * 0.4);
      const u = d / maxDepth;
      const radial = d === 0 ? 0 : shape.crown * (0.18 + 0.82 * Math.pow(u, 0.85)) * (0.9 + hash01(id, 7) * 0.2);
      // A banyan crown is wide and flat: the leaves rise from the trunk top, then droop toward the rim.
      const y = shape.trunk + shape.lift * Math.sin(Math.PI * clamp(0.15 + u * 0.75, 0, 1)) + (hash01(id, 11) - 0.5) * 0.9 - (d === 0 ? 0 : 0.2);
      const pos: Vec3 = [base[0] + Math.sin(ang) * radial, d === 0 ? shape.trunk + shape.lift * 0.55 : y, base[2] + Math.cos(ang) * radial];
      const n = byId.get(id)!;
      const deg = degree(id);
      leaves.set(id, {
        id, name: n.name, kind: n.kind, trust: n.trust, degree: deg, tree: ti, depth: d, parent: parentOf.get(id) ?? null, pos,
        weight: maxDegree ? deg / maxDegree : 0,
      });
    }
    for (const id of order) {
      const p = parentOf.get(id);
      const leaf = leaves.get(id)!;
      limbs.push({ from: p ? leaves.get(p)!.pos : top, to: leaf.pos, load: load.get(id)!, tree: ti, child: id });
    }
    // Prop roots from the best connected leaves past the crown center, a dozen per tree at most.
    const droppers = order.filter((id) => depthOf.get(id)! >= 1 && degree(id) >= 3).sort(byDegree).slice(0, 12);
    for (const id of droppers) {
      const p = leaves.get(id)!.pos;
      roots.push({ from: p, to: [p[0] + (hash01(id, 13) - 0.5) * 0.6, 0, p[2] + (hash01(id, 17) - 0.5) * 0.6], leaf: id });
    }
  });

  const veins: KgwVein[] = c.edges.map(([a, b]) => {
    const kind: KgwVeinKind = treeOf.get(a) !== treeOf.get(b) ? "root" : parentOf.get(a) === b || parentOf.get(b) === a ? "limb" : "vine";
    return { a, b, kind };
  });
  return { trees: outTrees, leaves, limbs, veins, roots, maxDegree };
}

// ------------------------------------------------------------------------------------------------ the island (KG6)

/** P-WORLDS.KG6 (ADR-0712): the Island style's land (world x/z). The outer shore is a circle around (cx, cz), wide
 *  enough that placeTrees' outer ring for MAX_TREES of the biggest crowns still leaves `beachWidth` of sand past its
 *  crowns. The lake's arc in front of the house is a round bay open to the sea, its near shore at z 12.5 on x 0. The
 *  sea lies at `seaY`; the pier runs from the beach into the bay along x = `pier.x`, its deck at `pier.y`. */
export const ISLAND = Object.freeze({
  cx: 0, cz: -10, radius: 78,
  beachWidth: 9,
  bay: Object.freeze({ cx: 0, cz: 46.5, r: 34 }),
  seaY: -0.15,
  pier: Object.freeze({ x: 0, z0: 9, z1: 26, y: 0.55 }),
});

/** Signed metres from the island's waterline at (x, z): positive on land, negative at sea. The shore wobbles by up to
 *  1.7 m (a few sines, so it never reads as a compass circle); kgw_island's shaders mirror this formula. */
export function islandShore(x: number, z: number): number {
  const outer = ISLAND.radius - Math.hypot(x - ISLAND.cx, z - ISLAND.cz);
  const bay = Math.hypot(x - ISLAND.bay.cx, z - ISLAND.bay.cz) - ISLAND.bay.r;
  return Math.min(outer, bay) + 1.1 * Math.sin(x * 0.11 + 0.7) * Math.cos(z * 0.09 - 0.3) + 0.55 * Math.sin(x * 0.23 - z * 0.17 + 1.1);
}

/** A point on a palm frond's midrib, u 0..1 from `from` (the crown's heart) to `tip`: a quadratic arch that rises out
 *  of the crown and droops to the tip. kgw_palms draws fronds and their veins on it. */
export function frondAt(from: Vec3, tip: Vec3, u: number): Vec3 {
  const dx = tip[0] - from[0], dz = tip[2] - from[2];
  const cy = from[1] + 0.45 + Math.hypot(dx, dz) * 0.16;
  const a = (1 - u) * (1 - u), b = 2 * u * (1 - u), d = u * u;
  return [a * from[0] + b * (from[0] + dx * 0.45) + d * tip[0], a * from[1] + b * cy + d * tip[1], a * from[2] + b * (from[2] + dz * 0.45) + d * tip[2]];
}

/** The head leaf glows this far above its palm's trunk top. */
const PALM_HEART = 0.3;
/** Leaves stay this far apart, between these heights, this far inside the waterline; palm feet further inside. */
const LEAF_GAP = 0.36;
const LEAF_LO = 2.6, LEAF_HI = 13.8;
const LEAF_SHORE = 2;
const FOOT_SHORE = 4.5;
/** Coconut spots under a crown: rings around the trunk top. */
const NUT_RINGS: readonly { r: number; dy: number; n: number }[] = [{ r: 0.55, dy: -0.6, n: 8 }, { r: 0.95, dy: -1.0, n: 12 }];

interface PalmPlan { tree: number; head: string; base: Vec3; top: Vec3; heart: Vec3; kids: string[]; main: boolean }

/** The forest re-laid on palms for the Island style (pure, deterministic): the same trees, leaves (ids, tree, depth,
 *  parent, weight, name, kind, trust), limbs and veins, no prop roots. Each tree is a palm grove: its crown root glows
 *  at the heart of a tall, gently curved palm at the tree's base; each big child subtree of the crown root (3 leaves or
 *  more, up to 6) gets its own palm nearby, away from the house. On a palm the head's children tip its fronds, and
 *  their descendants hang as leaflets along those fronds and as coconut clusters under the crown. Every leaf ends up
 *  at least 0.36 m from every other, 2.6..13.8 m up and over the island. */
export function palmForest(f: KgwForest): KgwForest {
  const byId = (a: string, b: string): number => (a < b ? -1 : a > b ? 1 : 0);
  const kidsOf = new Map<string, string[]>();
  for (const l of f.leaves.values()) {
    if (l.parent === null) continue;
    const k = kidsOf.get(l.parent);
    if (k) k.push(l.id); else kidsOf.set(l.parent, [l.id]);
  }
  const load = new Map<string, number>();
  for (const l of [...f.leaves.values()].sort((a, b) => b.depth - a.depth)) {
    load.set(l.id, 1 + (kidsOf.get(l.id) ?? []).reduce((s, k) => s + (load.get(k) ?? 1), 0));
  }
  const loadOf = (id: string): number => load.get(id) ?? 1;
  const kids = (id: string): string[] => [...(kidsOf.get(id) ?? [])].sort((a, b) => loadOf(b) - loadOf(a) || byId(a, b));

  const want = new Map<string, Vec3>();
  const shape = new Map<string, KgwLimbShape>();
  /** The foot of the palm a leaf hangs on: a leaf over the sea is pulled back toward it. */
  const footOf = new Map<string, Vec3>();
  const tops = new Map<number, Vec3>();
  const laid: { plan: PalmPlan; tips: (string | Vec3)[] }[] = [];

  const plan = (tree: number, head: string, base: Vec3, h: number, leanA: number, lean: number, list: string[], main: boolean): PalmPlan => {
    const top: Vec3 = [base[0] + Math.sin(leanA) * lean, h, base[2] + Math.cos(leanA) * lean];
    return { tree, head, base, top, heart: [top[0], top[1] + PALM_HEART, top[2]], kids: list, main };
  };

  /** Lay one palm's leaves out; returns its frond tips (a leaf id where a leaf tips the frond). */
  const layout = (p: PalmPlan): (string | Vec3)[] => {
    const { head, heart, top } = p;
    want.set(head, heart);
    shape.set(head, p.main ? "crown" : "link");
    footOf.set(head, p.base);
    const c1 = p.kids.length;
    const n = p.kids.reduce((s, k) => s + loadOf(k), 0);
    const F = clamp(c1, 7, 18);
    const nutCap = NUT_RINGS.reduce((s, r) => s + r.n, 0);
    // leaflet spots per frond: enough for every leaf past the tips and the coconuts, the fronds longer to hold them
    const per = clamp(Math.ceil(Math.max(0, n - Math.min(c1, F) - nutCap) / F) + 3, 4, 24);
    const len = clamp(2.8 + per * 0.17, 3, 7) * (p.main ? 1.08 : 1);
    const a0 = hash01(head, 70) * TAU;
    const tips: (string | Vec3)[] = [];
    const slots: Vec3[][] = [];
    for (let k = 0; k < F; k++) {
      const ang = a0 + (k * TAU) / F + (hash01(head, 80 + k) - 0.5) * 0.16;
      const lk = len * (0.86 + hash01(head, 120 + k) * 0.22);
      const reach = lk * 0.82;
      // upper and lower fronds alternate, the lower ones drooping further
      const tip: Vec3 = [heart[0] + Math.sin(ang) * reach, heart[1] - (k % 2 ? 0.42 : 0.24) * lk - hash01(head, 160 + k) * 0.3, heart[2] + Math.cos(ang) * reach];
      tips.push(tip);
      const sx = Math.cos(ang), sz = -Math.sin(ang);
      const row: Vec3[] = [];
      for (let j = 0; j < per; j++) {
        const u = 0.92 - (0.52 * j) / Math.max(1, per - 1);
        const q = frondAt(heart, tip, u);
        const side = (j % 2 ? 0.44 : -0.44) * (1 - 0.25 * u);
        row.push([q[0] + sx * side, q[1] - 0.1, q[2] + sz * side]);
      }
      slots.push(row);
    }
    const nuts: Vec3[] = [];
    NUT_RINGS.forEach((r, ri) => {
      for (let i = 0; i < r.n; i++) {
        const a = a0 + 0.3 + ri * 0.2 + (i * TAU) / r.n;
        nuts.push([top[0] + Math.sin(a) * r.r, top[1] + r.dy, top[2] + Math.cos(a) * r.r]);
      }
    });
    const used = slots.map(() => 0);
    const aff = new Map<string, number>();
    let nutAt = 0, extra = 0;
    const room = (k: number): number => per - (used[k] ?? per);
    const roomiest = (): number => {
      let best = -1, most = 0;
      for (let k = 0; k < F; k++) if (room(k) > most) { most = room(k); best = k; }
      return best;
    };
    const leaflet = (id: string, k: number): void => {
      const spot = slots[k]?.[used[k] ?? 0];
      if (spot) { want.set(id, spot); used[k] = (used[k] ?? 0) + 1; } else fallback(id);
      aff.set(id, k);
    };
    // past every spot (not reached for a grown forest's sizes): a loose spiral under the crown
    const fallback = (id: string): void => {
      const a = a0 + extra * 2.39996, r = 1.2 + 0.12 * Math.sqrt(extra);
      want.set(id, [heart[0] + Math.sin(a) * r, heart[1] - 1.4 - (extra % 5) * 0.4, heart[2] + Math.cos(a) * r]);
      extra++;
    };
    // The first children tip the fronds, spread evenly over the crown; any more hang as leaflets.
    p.kids.forEach((id, i) => {
      footOf.set(id, p.base);
      if (i < F) {
        const k = c1 >= F ? i : Math.floor((i * F) / c1);
        want.set(id, tips[k] as Vec3);
        tips[k] = id;
        aff.set(id, k);
        shape.set(id, "frond");
      } else {
        const k = roomiest();
        if (k >= 0) leaflet(id, k); else { fallback(id); aff.set(id, 0); }
        shape.set(id, "stem");
      }
    });
    // Deeper leaves: three leaflets on their frond, then the coconuts, then the frond's other spots, then any frond's.
    const queue = [...p.kids];
    for (let qi = 0; qi < queue.length; qi++) {
      const parent = queue[qi]!;
      const k = aff.get(parent) ?? 0;
      for (const id of kids(parent)) {
        queue.push(id);
        footOf.set(id, p.base);
        if ((used[k] ?? per) < 3 && room(k) > 0) { leaflet(id, k); shape.set(id, "stem"); }
        else if (nutAt < nuts.length) { want.set(id, nuts[nutAt++]!); aff.set(id, k); shape.set(id, "nut"); }
        else {
          const r = room(k) > 0 ? k : roomiest();
          if (r >= 0) leaflet(id, r); else { fallback(id); aff.set(id, k); }
          shape.set(id, "stem");
        }
      }
    }
    return tips;
  };

  for (const t of f.trees) {
    if (!f.leaves.has(t.root)) continue;
    const out = Math.atan2(t.base[0], t.base[2]); // away from the house
    const rk = kids(t.root);
    const subs = rk.filter((k) => loadOf(k) >= 3).slice(0, Math.min(6, Math.floor((t.size - 1) / 6)));
    const subSet = new Set(subs);
    const main = plan(
      t.index, t.root, t.base, clamp(8 + Math.sqrt(t.size) * 0.3 + hash01(t.root, 61) * 1.2, 8, 11.5),
      out + (hash01(t.root, 62) - 0.5) * 1.6, 0.5 + hash01(t.root, 63), rk.filter((k) => !subSet.has(k)), true,
    );
    const plans = [main];
    subs.forEach((s, i) => {
      // fanned over the outward side, alternately near and far, pulled inland when they would stand on the beach
      const a = out + (subs.length > 1 ? -0.95 + (1.9 * i) / (subs.length - 1) : (hash01(s, 64) - 0.5) * 1.2) + (hash01(s, 65) - 0.5) * 0.25;
      let rd = Math.max(2.6, t.crown * (0.5 + hash01(s, 66) * 0.25)) * (i % 2 ? 1.2 : 0.92);
      let foot: Vec3 = [t.base[0] + Math.sin(a) * rd, 0, t.base[2] + Math.cos(a) * rd];
      for (let k = 0; k < 10 && islandShore(foot[0], foot[2]) < FOOT_SHORE; k++) {
        rd *= 0.75;
        foot = [t.base[0] + Math.sin(a) * rd, 0, t.base[2] + Math.cos(a) * rd];
      }
      const h = clamp(5.8 + Math.sqrt(loadOf(s)) * 0.4 + hash01(s, 67) * 1.6, 5.8, 9.5);
      plans.push(plan(t.index, s, foot, h, a + (hash01(s, 68) - 0.5) * 0.6, 0.7 + hash01(s, 69) * 1.1, kids(s), false));
    });
    tops.set(t.index, main.top);
    for (const p of plans) laid.push({ plan: p, tips: layout(p) });
  }
  for (const l of f.leaves.values()) if (!want.has(l.id)) want.set(l.id, l.pos);

  // Settle every leaf in a fixed order: back over the island, then the nearest free spot on a small spiral.
  const grid = new Map<string, Vec3[]>();
  const cell = (q: Vec3): [number, number, number] => [Math.floor(q[0] / LEAF_GAP), Math.floor(q[1] / LEAF_GAP), Math.floor(q[2] / LEAF_GAP)];
  const crowded = (q: Vec3): boolean => {
    const [cx, cy, cz] = cell(q);
    for (let dx = -1; dx <= 1; dx++) for (let dy = -1; dy <= 1; dy++) for (let dz = -1; dz <= 1; dz++) {
      for (const o of grid.get(`${cx + dx},${cy + dy},${cz + dz}`) ?? []) {
        if (Math.hypot(o[0] - q[0], o[1] - q[1], o[2] - q[2]) < LEAF_GAP) return true;
      }
    }
    return false;
  };
  const fits = (q: Vec3): boolean => q[1] >= LEAF_LO && q[1] <= LEAF_HI && islandShore(q[0], q[2]) >= LEAF_SHORE / 2 && !crowded(q);
  const ashore = (q: Vec3, foot: Vec3 | undefined): Vec3 => {
    if (!foot || islandShore(q[0], q[2]) >= LEAF_SHORE) return q;
    let lo = 0, hi = 1;
    for (let i = 0; i < 14; i++) {
      const m = (lo + hi) / 2;
      if (islandShore(foot[0] + (q[0] - foot[0]) * m, foot[2] + (q[2] - foot[2]) * m) >= LEAF_SHORE) lo = m; else hi = m;
    }
    return [foot[0] + (q[0] - foot[0]) * lo, q[1], foot[2] + (q[2] - foot[2]) * lo];
  };
  const final = new Map<string, Vec3>();
  for (const l of [...f.leaves.values()].sort((a, b) => a.tree - b.tree || a.depth - b.depth || byId(a.id, b.id))) {
    const w = want.get(l.id) ?? l.pos;
    const p0 = ashore([w[0], clamp(w[1], LEAF_LO, LEAF_HI), w[2]], footOf.get(l.id));
    let p = p0;
    if (!fits(p)) {
      for (let k = 1; k <= 90; k++) {
        const a = k * 2.39996, r = 0.2 * Math.sqrt(k);
        const q: Vec3 = [p0[0] + Math.cos(a) * r, clamp(p0[1] + ((k % 5) - 2) * 0.09, LEAF_LO, LEAF_HI), p0[2] + Math.sin(a) * r];
        if (fits(q)) { p = q; break; }
      }
    }
    final.set(l.id, p);
    const key = cell(p).join(",");
    const list = grid.get(key);
    if (list) list.push(p); else grid.set(key, [p]);
  }

  const leaves = new Map<string, KgwLeaf>([...f.leaves].map(([id, l]) => [id, { ...l, pos: final.get(id) ?? l.pos }]));
  const limbs: KgwLimb[] = f.limbs.map((l) => {
    const leaf = leaves.get(l.child);
    const parent = leaf?.parent ? leaves.get(leaf.parent) : undefined;
    return { from: parent ? parent.pos : tops.get(l.tree) ?? l.from, to: leaf ? leaf.pos : l.to, load: l.load, tree: l.tree, child: l.child, shape: shape.get(l.child) ?? "stem" };
  });
  const palms: KgwPalm[] = laid.map(({ plan: p, tips }) => ({
    tree: p.tree, head: p.head, base: p.base, top: p.top, heart: final.get(p.head) ?? p.heart,
    fronds: tips.map((t) => (typeof t === "string" ? final.get(t) ?? p.heart : t)),
  }));
  return {
    trees: f.trees.map((t) => ({ ...t, top: tops.get(t.index) ?? t.top })), leaves, limbs, veins: f.veins, roots: [], maxDegree: f.maxDegree, palms,
  };
}

// ------------------------------------------------------------------------------------------------ treasures

/** An item id: a built-in prop ("p:<id>") or a throwable from an installed world ("w:<world key>:<kind>"). */
export const ITEM_RE = /^(?:p:[a-z0-9][a-z0-9-]{0,40}|w:[a-z0-9][a-z0-9-]{0,40}:[a-z0-9][a-z0-9-]{0,40})$/;
export const EGG_RE = /^e[0-9a-z]{1,14}$/;

export interface KgwPoolItem { readonly id: string; readonly rarity: KgwRarity }

export interface KgwEgg {
  /** Stable per node id: a hash, so the saved collection never holds the node's id. */
  readonly id: string;
  readonly leaf: string;
  readonly item: string;
  readonly rarity: KgwRarity;
  /** "hub": many connections; "loner": one or none. */
  readonly why: "hub" | "loner";
  /** Nestled between the leaf and the limb it hangs from. */
  readonly pos: Vec3;
}

export function eggId(nodeId: string): string {
  return `e${hash32(nodeId).toString(36)}${hash32(`${nodeId}\u0001kgw`).toString(36)}`;
}

const RARITY_ORDER: readonly KgwRarity[] = ["common", "uncommon", "rare", "legendary"];

/** The rarity a treasure gets: the busiest hubs hold the legendary and rare ones, loners the common ones. */
export function rarityFor(why: "hub" | "loner", weight: number, roll: number): KgwRarity {
  if (why === "loner") return roll < 0.7 ? "common" : roll < 0.95 ? "uncommon" : "rare";
  if (weight >= 0.85) return roll < 0.45 ? "legendary" : "rare";
  if (weight >= 0.6) return roll < 0.15 ? "legendary" : roll < 0.6 ? "rare" : "uncommon";
  return roll < 0.25 ? "rare" : roll < 0.75 ? "uncommon" : "common";
}

/** Pick from the pool's items of `rarity` (stepping down, then up, when that rarity is empty). */
function pick(pool: readonly KgwPoolItem[], rarity: KgwRarity, roll: number): KgwPoolItem | null {
  const at = RARITY_ORDER.indexOf(rarity);
  const tries = [at, at - 1, at - 2, at - 3, at + 1, at + 2, at + 3].filter((i) => i >= 0 && i < RARITY_ORDER.length);
  for (const i of tries) {
    const bucket = pool.filter((p) => p.rarity === RARITY_ORDER[i]);
    if (bucket.length) return bucket[Math.floor(roll * bucket.length) % bucket.length]!;
  }
  return null;
}

/** The treasures this forest hides. Hubs (the top 15% by connections, at least 3) and loners (at most one
 *  connection) are the candidates; suspicious and quarantined leaves never hold one. `worldPool`: throwables of the
 *  installed worlds; a third of the treasures come from it when it is not empty (installing a world adds finds). */
export function eggsFor(forest: KgwForest, builtin: readonly KgwPoolItem[], worldPool: readonly KgwPoolItem[]): KgwEgg[] {
  const all = [...forest.leaves.values()];
  if (!all.length || !builtin.length) return [];
  const degrees = all.map((l) => l.degree).sort((a, b) => a - b);
  const q85 = degrees[Math.floor(degrees.length * 0.85)] ?? 0;
  const hubAt = Math.max(3, q85);
  const out: KgwEgg[] = [];
  const add = (l: KgwLeaf, why: "hub" | "loner"): void => {
    const weight = forest.maxDegree ? l.degree / forest.maxDegree : 0;
    const rarity = rarityFor(why, weight, hash01(l.id, 29));
    const fromWorld = worldPool.length > 0 && hash01(l.id, 31) < 0.34;
    const item = pick(fromWorld ? worldPool : builtin, rarity, hash01(l.id, 37)) ?? pick(builtin, rarity, hash01(l.id, 37))!;
    out.push({ id: eggId(l.id), leaf: l.id, item: item.id, rarity: item.rarity, why, pos: eggSpot(forest, l) });
  };
  for (const l of all) {
    if (l.trust === "suspicious" || l.trust === "quarantined") continue;
    if (l.degree >= hubAt) { if (hash01(l.id, 19) < 0.65) add(l, "hub"); }
    else if (l.degree <= 1 && hash01(l.id, 23) < 0.4) add(l, "loner");
  }
  if (!out.length && all.length >= 6) {
    const best = all.filter((l) => l.trust !== "suspicious" && l.trust !== "quarantined").sort((a, b) => b.degree - a.degree || hash32(a.id) - hash32(b.id))[0];
    if (best) add(best, "hub");
  }
  return out;
}

/** A spot between the leaf and its limb: a third of the way back toward the parent, tucked a little below. */
function eggSpot(forest: KgwForest, l: KgwLeaf): Vec3 {
  const from = l.parent ? forest.leaves.get(l.parent)!.pos : forest.trees[l.tree]!.top;
  const t = l.parent ? 0.32 : 0.5;
  const side = (hash01(l.id, 41) - 0.5) * 0.5;
  return [l.pos[0] + (from[0] - l.pos[0]) * t + side, l.pos[1] + (from[1] - l.pos[1]) * t - 0.35, l.pos[2] + (from[2] - l.pos[2]) * t - side];
}

// ------------------------------------------------------------------------------------------------ the save

export const SAVE_KEY = "lucid.kgw.v1";
/** Kept items at most (a little over 40 KB of JSON, under UI_PREF_MAX). */
export const OWNED_MAX = 600;

export type KgwFlow = "gentle" | "lively" | "still";

/** Where a found item stands in the cabin (cabin-local), or null: in the Chest of Wonders. */
export interface KgwPlace { readonly x: number; readonly y: number; readonly z: number; readonly r: number; readonly s: KgwSurfaceKind }
export interface KgwOwned { readonly item: string; readonly at: number; readonly place: KgwPlace | null }

export interface KgwSave {
  readonly v: 1;
  /** The leaves' glow, #rrggbb. */
  readonly hue: string;
  /** Tint each leaf by its kind around the hue. */
  readonly byKind: boolean;
  readonly style: KgwCabinStyle;
  readonly flow: KgwFlow;
  readonly fireflies: boolean;
  readonly gators: boolean;
  /** A faint twinkle over leaves that still hide something. */
  readonly hints: boolean;
  /** P-WORLDS.KG16 (ADR-0721): name the leaves the camera sees (off by default). */
  readonly labels: boolean;
  /** An avatar id (avatarRoster). */
  readonly avatar: string;
  /** The avatar's look over its balanced cast (viz_cast.applyCastPrefs). */
  readonly look: Readonly<CastPin>;
  /** Found treasures by egg id. */
  readonly owned: Readonly<Record<string, KgwOwned>>;
  /** P-WORLDS.KG5 (ADR-0711): the pictures hung in the cabin's frames, by frame id (asset ids; a picture frame holds
   *  one, the digital frame a playlist of up to FRAME_PLAYLIST_MAX). */
  readonly frames: Readonly<Record<string, readonly string[]>>;
  /** The digital frame's seconds per picture (one of FRAME_SECONDS). */
  readonly digitalSec: number;
  /** P-WORLDS.KG17 (ADR-0732): the time of day (kgw_daylight): night (the default), day, or auto by the local clock. */
  readonly time: KgwTime;
}

/** P-WORLDS.KG5: the frames a save may hang pictures in, how many the digital frame cycles, its paces. */
export const FRAME_IDS: readonly string[] = ["frame-1", "frame-2", "frame-3", "digital"];
export const FRAME_PLAYLIST_MAX = 40;
export const FRAME_SECONDS: readonly number[] = [8, 15, 30, 60];
/** An asset id as the engine's store mints them (desktop/kgw_assets.ts), images only. */
const IMAGE_ASSET_RE = /^[a-f0-9]{24}\.(png|jpg|webp|gif)$/;

export const HUES: readonly { readonly value: string; readonly label: string }[] = Object.freeze([
  { value: "#29d8ff", label: "Neon blue" },
  { value: "#36ffb0", label: "Swamp green" },
  { value: "#b27bff", label: "Violet" },
  { value: "#ffb83d", label: "Lantern amber" },
  { value: "#ff5fa8", label: "Rose" },
  { value: "#e8f7ff", label: "Moon white" },
]);

export const DEFAULT_SAVE: KgwSave = Object.freeze({
  v: 1, hue: HUES[0]!.value, byKind: false, style: "florida", flow: "gentle", fireflies: true, gators: true, hints: true, labels: false,
  avatar: "lucid", look: Object.freeze({}), owned: Object.freeze({}), frames: Object.freeze({}), digitalSec: 15, time: "night",
});

const HEX_RE = /^#[0-9a-f]{6}$/;
const SURFACES: readonly KgwSurfaceKind[] = ["floor", "table", "shelf", "mantle", "sill", "counter", "bench"];
const AVATAR_RE = /^(?:lucid|w:[a-z0-9][a-z0-9-]{0,40}:(?:hub|agent|sub-hub|sub-agent))$/;
const fin = (x: unknown, lim: number): x is number => typeof x === "number" && Number.isFinite(x) && Math.abs(x) <= lim;

function parsePlace(v: unknown): KgwPlace | null {
  if (!v || typeof v !== "object") return null;
  const p = v as Record<string, unknown>;
  if (!fin(p.x, 10) || !fin(p.y, 10) || !fin(p.z, 10) || !fin(p.r, 7) || !SURFACES.includes(p.s as KgwSurfaceKind)) return null;
  return { x: p.x, y: p.y, z: p.z, r: p.r, s: p.s as KgwSurfaceKind };
}

function parseLook(v: unknown): CastPin {
  if (!v || typeof v !== "object") return {};
  const p = v as Record<string, unknown>;
  const out: { -readonly [K in keyof CastPin]: CastPin[K] } = {};
  if (p.presentation === "feminine" || p.presentation === "masculine" || p.presentation === "neutral") out.presentation = p.presentation;
  if (typeof p.skin === "number" && Number.isInteger(p.skin) && p.skin >= 0 && p.skin <= 9) out.skin = p.skin;
  if (p.undertone === "warm" || p.undertone === "neutral" || p.undertone === "cool") out.undertone = p.undertone;
  if (typeof p.hair === "string" && /^[a-z]{2,12}$/.test(p.hair)) out.hair = p.hair as CastPin["hair"];
  if (typeof p.hairColor === "string" && HEX_RE.test(p.hairColor)) out.hairColor = p.hairColor;
  return out;
}

/** A stored save, or the defaults for anything missing or malformed (never throws). */
export function parseSave(raw: string | null | undefined): KgwSave {
  let o: Record<string, unknown> = {};
  try { const j: unknown = raw ? JSON.parse(raw) : null; if (j && typeof j === "object" && !Array.isArray(j)) o = j as Record<string, unknown>; } catch { /* defaults */ }
  const d = DEFAULT_SAVE;
  const owned: Record<string, KgwOwned> = {};
  const src = o.owned && typeof o.owned === "object" ? (o.owned as Record<string, unknown>) : {};
  for (const [k, v] of Object.entries(src)) {
    if (!EGG_RE.test(k) || !v || typeof v !== "object") continue;
    const r = v as Record<string, unknown>;
    if (typeof r.item !== "string" || !ITEM_RE.test(r.item) || !fin(r.at, 1e15)) continue;
    owned[k] = { item: r.item, at: r.at, place: parsePlace(r.place) };
  }
  return {
    v: 1,
    hue: typeof o.hue === "string" && HEX_RE.test(o.hue) ? o.hue : d.hue,
    byKind: typeof o.byKind === "boolean" ? o.byKind : d.byKind,
    style: o.style === "ozarks" || o.style === "florida" || o.style === "island" ? o.style : d.style,
    flow: o.flow === "lively" || o.flow === "still" || o.flow === "gentle" ? o.flow : d.flow,
    fireflies: typeof o.fireflies === "boolean" ? o.fireflies : d.fireflies,
    gators: typeof o.gators === "boolean" ? o.gators : d.gators,
    hints: typeof o.hints === "boolean" ? o.hints : d.hints,
    labels: typeof o.labels === "boolean" ? o.labels : d.labels,
    avatar: typeof o.avatar === "string" && AVATAR_RE.test(o.avatar) ? o.avatar : d.avatar,
    look: parseLook(o.look),
    owned: trimOwned(owned),
    frames: parseFrames(o.frames),
    digitalSec: typeof o.digitalSec === "number" && FRAME_SECONDS.includes(o.digitalSec) ? o.digitalSec : d.digitalSec,
    time: isKgwTime(o.time) ? o.time : d.time, // KG17: a save from before it has none (night, as it was)
  };
}

/** Known frames only, image asset ids only, no repeats; a picture frame keeps its first picture. */
function parseFrames(v: unknown): Record<string, readonly string[]> {
  const out: Record<string, readonly string[]> = {};
  if (!v || typeof v !== "object" || Array.isArray(v)) return out;
  for (const id of FRAME_IDS) {
    const list = (v as Record<string, unknown>)[id];
    if (!Array.isArray(list)) continue;
    const ok = [...new Set(list.filter((x): x is string => typeof x === "string" && IMAGE_ASSET_RE.test(x)))].slice(0, id === "digital" ? FRAME_PLAYLIST_MAX : 1);
    if (ok.length) out[id] = ok;
  }
  return out;
}

/** Hang pictures in a frame (an empty list takes them down); ids are filtered the way parseSave filters them. */
export function hang(s: KgwSave, frame: string, assetIds: readonly string[]): KgwSave {
  if (!FRAME_IDS.includes(frame)) return s;
  const next = { ...s.frames };
  const ok = parseFrames({ [frame]: assetIds })[frame];
  if (ok) next[frame] = ok; else delete next[frame];
  return { ...s, frames: next };
}

/** The newest OWNED_MAX finds (a placed item is kept before a chest one of the same age). */
function trimOwned(owned: Record<string, KgwOwned>): Record<string, KgwOwned> {
  const ids = Object.keys(owned);
  if (ids.length <= OWNED_MAX) return owned;
  const keep = ids.sort((a, b) => owned[b]!.at - owned[a]!.at || Number(!!owned[b]!.place) - Number(!!owned[a]!.place)).slice(0, OWNED_MAX);
  return Object.fromEntries(keep.map((k) => [k, owned[k]!]));
}

/** The treasure is found (a second find of the same egg changes nothing). */
export function collect(s: KgwSave, egg: KgwEgg, now: number): KgwSave {
  if (Object.prototype.hasOwnProperty.call(s.owned, egg.id)) return s;
  return { ...s, owned: trimOwned({ ...s.owned, [egg.id]: { item: egg.item, at: now, place: null } }) };
}

/** P-WORLDS.KG4 (ADR-0710): a reward lands in the chest (a crafting commit, a forged piece): its id is the egg id of
 *  `key`, so the same reward is never granted twice. */
export function grant(s: KgwSave, key: string, item: string, now: number): { save: KgwSave; id: string } {
  const id = eggId(key);
  if (Object.prototype.hasOwnProperty.call(s.owned, id)) return { save: s, id };
  return { save: { ...s, owned: trimOwned({ ...s.owned, [id]: { item, at: now, place: null } }) }, id };
}

/** Set a found item in the cabin, or back in the chest (null). */
export function place(s: KgwSave, id: string, where: KgwPlace | null): KgwSave {
  const o = s.owned[id];
  if (!o) return s;
  return { ...s, owned: { ...s.owned, [id]: { ...o, place: where } } };
}

export const inChest = (s: KgwSave): string[] => Object.keys(s.owned).filter((k) => !s.owned[k]!.place).sort((a, b) => s.owned[b]!.at - s.owned[a]!.at);
export const placed = (s: KgwSave): string[] => Object.keys(s.owned).filter((k) => !!s.owned[k]!.place);

// ------------------------------------------------------------------------------------------------ avatars

export interface KgwAvatar {
  /** "lucid" (the built-in mini Lucid) or "w:<world key>:<hub|agent|sub-hub|sub-agent>". */
  readonly id: string;
  readonly label: string;
  /** The world key, or null for the built-in figure. */
  readonly world: string | null;
  readonly role: WorldRole;
  readonly parentRole: WorldRole | null;
}

const ROLES: readonly { suffix: string; role: WorldRole; parentRole: WorldRole | null; name: string }[] = [
  { suffix: "hub", role: "hub", parentRole: null, name: "lead" },
  { suffix: "agent", role: "agent", parentRole: null, name: "crew" },
  { suffix: "sub-hub", role: "subagent", parentRole: "hub", name: "sidekick" },
  { suffix: "sub-agent", role: "subagent", parentRole: "agent", name: "helper" },
];

/** Every figure the user can walk the cabin as: the mini Lucid, then each usable world's lead, crew, sidekick and
 *  helper (the cast the world draws in Visualize, with its own moves). */
export function avatarRoster(worlds: readonly { key: string; label: string }[]): KgwAvatar[] {
  const out: KgwAvatar[] = [{ id: "lucid", label: "Mini Lucid", world: null, role: "agent", parentRole: null }];
  for (const w of worlds) for (const r of ROLES) out.push({ id: `w:${w.key}:${r.suffix}`, label: `${w.label} ${r.name}`, world: w.key, role: r.role, parentRole: r.parentRole });
  return out;
}

// ------------------------------------------------------------------------------------------------ walking

export const BODY_R = 0.24;

/** Push a body of radius `r` at (x, z) out of every box, then into `bounds`. */
export function resolveBody(x: number, z: number, r: number, bounds: KgwBox, boxes: readonly KgwBox[]): [number, number] {
  for (let pass = 0; pass < 2; pass++) {
    for (const b of boxes) {
      const cx = clamp(x, b.minX, b.maxX), cz = clamp(z, b.minZ, b.maxZ);
      const dx = x - cx, dz = z - cz;
      const d2 = dx * dx + dz * dz;
      if (d2 >= r * r) continue;
      if (d2 > 1e-9) {
        const d = Math.sqrt(d2);
        x = cx + (dx / d) * r;
        z = cz + (dz / d) * r;
      } else {
        // the center is inside the box: leave by the nearest side
        const out = [x - b.minX, b.maxX - x, z - b.minZ, b.maxZ - z];
        const m = Math.min(...out);
        if (m === out[0]) x = b.minX - r; else if (m === out[1]) x = b.maxX + r; else if (m === out[2]) z = b.minZ - r; else z = b.maxZ + r;
      }
    }
    x = clamp(x, bounds.minX, bounds.maxX);
    z = clamp(z, bounds.minZ, bounds.maxZ);
  }
  return [x, z];
}

/** One step toward a target at `speed` units a second; true in `arrived` when it got there. */
export function stepToward(x: number, z: number, tx: number, tz: number, speed: number, dt: number): { x: number; z: number; arrived: boolean; heading: number | null } {
  const dx = tx - x, dz = tz - z;
  const d = Math.hypot(dx, dz);
  const step = speed * dt;
  if (d <= Math.max(step, 0.02)) return { x: tx, z: tz, arrived: true, heading: d > 1e-4 ? Math.atan2(dx, dz) : null };
  return { x: x + (dx / d) * step, z: z + (dz / d) * step, arrived: false, heading: Math.atan2(dx, dz) };
}

/** Whether an item may stand at (x, z) on a surface: clear of the other items on it and, on the floor, of furniture. */
export function canPlace(p: { x: number; y: number; z: number; s: KgwSurfaceKind }, others: readonly KgwPlace[], colliders: readonly KgwBox[], gap = 0.32): boolean {
  for (const o of others) if (Math.abs(o.y - p.y) < 0.2 && Math.hypot(o.x - p.x, o.z - p.z) < gap) return false;
  if (p.s === "floor") for (const b of colliders) if (p.x > b.minX - 0.12 && p.x < b.maxX + 0.12 && p.z > b.minZ - 0.12 && p.z < b.maxZ + 0.12) return false;
  return true;
}

// ------------------------------------------------------------------------------------------------ the demo graph

const DEMO_TOPICS = [
  "TypeScript", "Bun", "three.js", "Electron", "Security gate", "Unicode scanner", "Prompt cache", "DuckDB", "Fleet lanes", "Visualize",
  "Agent Worlds", "World Forge", "Knowledge graph", "Compiled KB", "Code graph", "Preview panel", "Ask Lucid", "Provider Hub", "Plugins", "Release cut",
  "Windows sandbox", "AppContainer", "Entitlements", "Stripe", "Firebase", "Cloud Run", "Signing keys", "Ed25519", "Perf tiers", "Bloom pass",
  "Cast book", "Hair kit", "Throwables", "Storms", "Mini games", "Build sites", "Scaffolds", "Recordings", "Auto camera", "Approvals",
];
const DEMO_KINDS = ["user:topic", "user:project", "user:decision", "user:tool", "user:person", "user:preference"];

/** A deterministic sample graph for the ?kgwDemo=1 URL flag only (the demo script and screenshots). */
export function demoGraph(n = 140): PersonalGraphData {
  const nodes: GraphNode[] = [];
  const edges: PersonalGraphData["edges"] = [];
  for (let i = 0; i < n; i++) {
    const name = i < DEMO_TOPICS.length ? DEMO_TOPICS[i]! : `${DEMO_TOPICS[i % DEMO_TOPICS.length]} note ${Math.floor(i / DEMO_TOPICS.length)}`;
    nodes.push({ id: `demo-${i}`, name, kind: DEMO_KINDS[hash32(`k${i}`) % DEMO_KINDS.length]!, trust: i % 37 === 36 ? "suspicious" : "trusted", count: 1 + (hash32(`c${i}`) % 6) });
  }
  // Five communities with a few hubs each, some bridges between them, and a handful of loners.
  // Nodes 0..4 are the community hubs; node i joins community i % 5 under a hub or an earlier member.
  for (let i = 5; i < n; i++) {
    if (i % 23 === 22) continue; // a loner
    const community = i % 5;
    const members: number[] = [];
    for (let j = community + 5; j < i; j += 5) members.push(j);
    const parent = !members.length || hash32(`p${i}`) % 4 === 0 ? community : members[hash32(`q${i}`) % members.length]!;
    edges.push({ from: `demo-${i}`, to: `demo-${parent}`, relation: "part of" });
    if (hash32(`x${i}`) % 9 === 0) edges.push({ from: `demo-${i}`, to: `demo-${hash32(`y${i}`) % i}`, relation: "uses" });
  }
  edges.push({ from: "demo-1", to: "demo-0", relation: "relates to" }); // two communities share one tree
  return { nodes, edges, facts: [] };
}
