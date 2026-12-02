// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG15 (ADR-0720): free roaming over the whole grove. Pure functions over a `RoamWorld` the scene builds from
// what it already has: dry ground (a function, so the lake and the island's sea are whatever the scene says), solid
// boxes and circles, walkways over water (the dock, the pier), raised floors (the porch deck) and ramps (its steps).
// `moveRoam` is the per-frame mover (slides along what is in the way); `routeRoam` is the click-to-walk planner (a
// visibility graph with A*, bounded in nodes and in sampled checks). Nothing here touches three.js or the DOM.

import type { KgwBox } from "./kgw_parts.ts";

export interface RoamCircle { x: number; z: number; r: number }
/** A dock or pier over water: walkable at its height. */
export interface RoamWalkway { minX: number; maxX: number; minZ: number; maxZ: number; y: number }
/** Porch steps: y runs from y0 at the min edge to y1 at the max edge along the axis. */
export interface RoamRamp { minX: number; maxX: number; minZ: number; maxZ: number; axis: "x" | "z"; y0: number; y1: number }
export interface RoamWorld {
  /** Dry ground (the grove's disk minus the lake; the island minus the sea). */
  land(x: number, z: number): boolean;
  /** Solid footprints (the cabin, its wing, benches, the rack...). */
  boxes: readonly KgwBox[];
  /** Trunks, posts, the fire ring, lamps. */
  circles: readonly RoamCircle[];
  /** Walkable over water, at their height. */
  walkways: readonly RoamWalkway[];
  /** Porch steps. */
  ramps: readonly RoamRamp[];
  /** Raised flat floors (the porch deck). */
  floors: readonly RoamWalkway[];
  bounds: { minX: number; maxX: number; minZ: number; maxZ: number };
}

/** At most this many graph nodes (start and goal included) per search: the planner's work is bounded by it. */
const MAX_NODES = 400;
/** Of those, at most this many from obstacle corners and circle points; the rest are the coarse grid. */
const MAX_OBSTACLE_NODES = 200;
/** Segments are checked by sampling `standable` this often (m). */
const SAMPLE_STEP = 0.2;
/** The most `standable` samples one route may spend on segment checks (all searches together); past it: null. */
const SAMPLE_BUDGET = 400_000;
/** The coarse grid that finds the water's edge (m), and how far past the start-goal box each search reaches (m): a
 *  tight area first, then wider ones when the goal is not found (a lake wider than the first area). */
const GRID_STEP = 2;
/** The longest edge the search checks (m): three grid steps, so neighbors and near-neighbors connect and the many
 *  long edges that would mostly fail are never sampled (the path is string-pulled afterwards). */
const MAX_EDGE = 3 * GRID_STEP;
const MARGINS = [6, 16, 40] as const;
/** An unstandable goal is moved to the nearest standable point within this distance (m). */
const GOAL_SNAP = 2;
/** The slack kept between a body and a grown corner or ring point (m). */
const CORNER_SLACK = 0.04;
const RING_SLACK = 0.06;
const RING_POINTS = 8;
/** A start that is itself not standable (a seat in the fire ring) may leave: its first samples are forgiven (m). */
const START_GRACE = 0.6;
/** The ring polygon is circumscribed so its chords clear the circle too: 1 / cos(pi / RING_POINTS). */
const RING_CHORD = 1 / Math.cos(Math.PI / RING_POINTS);

const inRect = (b: { minX: number; maxX: number; minZ: number; maxZ: number }, x: number, z: number): boolean =>
  x >= b.minX && x <= b.maxX && z >= b.minZ && z <= b.maxZ;

/** The ground height under (x, z): ramps first, then floors, then walkways, else 0. */
export function groundY(w: RoamWorld, x: number, z: number): number {
  for (const r of w.ramps) {
    if (!inRect(r, x, z)) continue;
    const lo = r.axis === "x" ? r.minX : r.minZ;
    const span = (r.axis === "x" ? r.maxX : r.maxZ) - lo;
    const t = span > 1e-9 ? ((r.axis === "x" ? x : z) - lo) / span : 1;
    return r.y0 + (r.y1 - r.y0) * (t < 0 ? 0 : t > 1 ? 1 : t);
  }
  for (const f of w.floors) if (inRect(f, x, z)) return f.y;
  for (const k of w.walkways) if (inRect(k, x, z)) return k.y;
  return 0;
}

/** True when a body of radius r can stand at (x, z): on land or a walkway, floor or ramp, inside the bounds, clear of
 *  every box and circle. */
export function standable(w: RoamWorld, x: number, z: number, r: number): boolean {
  const b = w.bounds;
  if (x < b.minX || x > b.maxX || z < b.minZ || z > b.maxZ) return false;
  for (const o of w.boxes) {
    const dx = x < o.minX ? o.minX - x : x > o.maxX ? x - o.maxX : 0;
    const dz = z < o.minZ ? o.minZ - z : z > o.maxZ ? z - o.maxZ : 0;
    if (dx * dx + dz * dz < r * r) return false;
  }
  for (const c of w.circles) {
    const dx = x - c.x, dz = z - c.z, rr = c.r + r;
    if (dx * dx + dz * dz < rr * rr) return false;
  }
  if (w.land(x, z)) return true;
  for (const k of w.walkways) if (inRect(k, x, z)) return true;
  for (const f of w.floors) if (inRect(f, x, z)) return true;
  for (const p of w.ramps) if (inRect(p, x, z)) return true;
  return false;
}

/** Move from (x0, z0) toward (x1, z1) for a body of radius r: the full move when it is standable, else sliding along
 *  what is in the way (x alone, then z alone), else stay. */
export function moveRoam(w: RoamWorld, x0: number, z0: number, x1: number, z1: number, r: number): [number, number] {
  if (standable(w, x1, z1, r)) return [x1, z1];
  if (x1 !== x0 && standable(w, x1, z0, r)) return [x1, z0];
  if (z1 !== z0 && standable(w, x0, z1, r)) return [x0, z1];
  return [x0, z0];
}

const distToSeg = (px: number, pz: number, ax: number, az: number, bx: number, bz: number): number => {
  const dx = bx - ax, dz = bz - az, l2 = dx * dx + dz * dz;
  let t = l2 > 1e-12 ? ((px - ax) * dx + (pz - az) * dz) / l2 : 0;
  t = t < 0 ? 0 : t > 1 ? 1 : t;
  return Math.hypot(px - (ax + dx * t), pz - (az + dz * t));
};

interface Cand { x: number; z: number; d: number }

/** The nearest standable point within GOAL_SNAP of (x, z): rings every 0.1 m, the ring's point closest to the start. */
function snapGoal(w: RoamWorld, x: number, z: number, r: number, fromX: number, fromZ: number): [number, number] | null {
  if (standable(w, x, z, r)) return [x, z];
  for (let rad = 0.1; rad <= GOAL_SNAP + 1e-9; rad += 0.1) {
    const n = Math.max(16, Math.ceil(rad * 40));
    let best: [number, number] | null = null;
    let bd = Infinity;
    for (let i = 0; i < n; i++) {
      const a = (i / n) * Math.PI * 2;
      const px = x + Math.cos(a) * rad, pz = z + Math.sin(a) * rad;
      if (!standable(w, px, pz, r)) continue;
      const d = Math.hypot(px - fromX, pz - fromZ);
      if (d < bd) { bd = d; best = [px, pz]; }
    }
    if (best) return best;
  }
  return null;
}

/**
 * A clear path (x, z pairs, excluding the start, ending at the goal or the nearest standable point to it) around boxes,
 * circles and water: a visibility graph over grown box corners (r + 0.04), 8 points around each grown circle and a
 * coarse 2 m grid of standable points (which finds the water's edge whatever shape `land` has), searched with A*;
 * segments are checked by sampling `standable` every 0.2 m. The search area is the start-goal box grown by 6 m, then
 * 16 m, then 40 m when the goal is not found. Null when the goal cannot be reached. Bounded work: at most 400 nodes per
 * search and 400000 sampled checks in all.
 */
export function routeRoam(w: RoamWorld, x0: number, z0: number, x1: number, z1: number, r: number): number[] | null {
  const goal = snapGoal(w, x1, z1, r, x0, z0);
  if (!goal) return null;
  const gx = goal[0], gz = goal[1];
  if (Math.hypot(gx - x0, gz - z0) < 1e-6) return [];

  let budget = SAMPLE_BUDGET;
  // The world the segment checks use: the whole world first, then only the obstacles that reach the search area.
  let sw: RoamWorld = w;
  /** Is the straight segment a to b walkable? `grace` forgives the first meters (a start that is not standable). */
  const clear = (ax: number, az: number, bx: number, bz: number, grace: number): boolean => {
    const len = Math.hypot(bx - ax, bz - az);
    const n = Math.ceil(len / SAMPLE_STEP);
    for (let i = 1; i < n; i++) {
      if (--budget < 0) return false;
      const t = i / n;
      const px = ax + (bx - ax) * t, pz = az + (bz - az) * t;
      if (!standable(sw, px, pz, r) && (grace <= 0 || t * len > grace)) return false;
    }
    return true;
  };

  const startOk = standable(w, x0, z0, r);
  if (clear(x0, z0, gx, gz, startOk ? 0 : START_GRACE)) return [gx, gz];

  /** One search over the area grown by `margin`: a node list, then A* with lazily checked edges. */
  const search = (margin: number): number[] | null => {
    const minX = Math.min(x0, gx) - margin, maxX = Math.max(x0, gx) + margin;
    const minZ = Math.min(z0, gz) - margin, maxZ = Math.max(z0, gz) + margin;
    const reach = r + 0.2;
    const boxes = w.boxes.filter((b) => b.maxX >= minX - reach && b.minX <= maxX + reach && b.maxZ >= minZ - reach && b.minZ <= maxZ + reach);
    const circles = w.circles.filter((c) => c.x + c.r >= minX - reach && c.x - c.r <= maxX + reach && c.z + c.r >= minZ - reach && c.z - c.r <= maxZ + reach);
    const lw: RoamWorld = { ...w, boxes, circles };
    sw = lw;

    // Candidate nodes: obstacle points and the grid; each keeps only standable points inside the area.
    const obstacle: Cand[] = [];
    const grid: Cand[] = [];
    const consider = (out: Cand[], x: number, z: number): void => {
      if (x < minX || x > maxX || z < minZ || z > maxZ) return;
      if (!standable(lw, x, z, r)) return;
      out.push({ x, z, d: distToSeg(x, z, x0, z0, gx, gz) });
    };
    const g = r + CORNER_SLACK;
    for (const b of boxes) {
      consider(obstacle, b.minX - g, b.minZ - g);
      consider(obstacle, b.maxX + g, b.minZ - g);
      consider(obstacle, b.minX - g, b.maxZ + g);
      consider(obstacle, b.maxX + g, b.maxZ + g);
    }
    for (const c of circles) {
      const rad = (r + c.r) * RING_CHORD + RING_SLACK;
      for (let i = 0; i < RING_POINTS; i++) {
        const a = (i / RING_POINTS) * Math.PI * 2;
        consider(obstacle, c.x + Math.cos(a) * rad, c.z + Math.sin(a) * rad);
      }
    }
    // the grid: a point on an obstacle's edge (a neighbor cell not standable: the water's rim, a wall's side) is where
    // a detour bends, so edge points rank as if four times nearer the line than open ground
    const gx0 = Math.ceil(minX / GRID_STEP), gz0 = Math.ceil(minZ / GRID_STEP);
    const gw = Math.max(0, Math.floor(maxX / GRID_STEP) - gx0 + 1), gh = Math.max(0, Math.floor(maxZ / GRID_STEP) - gz0 + 1);
    const ok = new Uint8Array(gw * gh);
    for (let i = 0; i < gw; i++) for (let j = 0; j < gh; j++) ok[i * gh + j] = standable(lw, (gx0 + i) * GRID_STEP, (gz0 + j) * GRID_STEP, r) ? 1 : 0;
    const at = (i: number, j: number): number => (i < 0 || j < 0 || i >= gw || j >= gh ? 1 : ok[i * gh + j]!);
    for (let i = 0; i < gw; i++) {
      for (let j = 0; j < gh; j++) {
        if (!ok[i * gh + j]) continue;
        const x = (gx0 + i) * GRID_STEP, z = (gz0 + j) * GRID_STEP;
        const edge = !at(i - 1, j) || !at(i + 1, j) || !at(i, j - 1) || !at(i, j + 1);
        const d = distToSeg(x, z, x0, z0, gx, gz);
        grid.push({ x, z, d: edge ? d / 4 : d });
      }
    }
    obstacle.sort((a, b) => a.d - b.d);
    grid.sort((a, b) => a.d - b.d);

    // The nodes nearest the straight line win the cap; spare room goes to whichever kind has more.
    const cap = MAX_NODES - 2;
    const picked = obstacle.slice(0, Math.min(MAX_OBSTACLE_NODES, cap));
    picked.push(...grid.slice(0, cap - picked.length));
    if (picked.length < cap) picked.push(...obstacle.slice(MAX_OBSTACLE_NODES, MAX_OBSTACLE_NODES + cap - picked.length));

    const n = picked.length + 2;
    const nx = new Float64Array(n), nz = new Float64Array(n);
    nx[0] = x0; nz[0] = z0;
    nx[1] = gx; nz[1] = gz;
    for (let i = 0; i < picked.length; i++) { nx[i + 2] = picked[i]!.x; nz[i + 2] = picked[i]!.z; }

    // A* (node 0 the start, node 1 the goal); an edge is checked only when it would improve a node.
    const gs = new Float64Array(n).fill(Infinity);
    const prev = new Int32Array(n).fill(-1);
    const closed = new Uint8Array(n);
    gs[0] = 0;
    for (;;) {
      let u = -1, bf = Infinity;
      for (let i = 0; i < n; i++) {
        if (closed[i] || gs[i] === Infinity) continue;
        const f = gs[i]! + Math.hypot(nx[i]! - gx, nz[i]! - gz);
        if (f < bf) { bf = f; u = i; }
      }
      if (u < 0 || budget < 0) return null;
      if (u === 1) break;
      closed[u] = 1;
      const ux = nx[u]!, uz = nz[u]!, gu = gs[u]!;
      for (let v = 1; v < n; v++) {
        if (closed[v]) continue;
        const len = Math.hypot(nx[v]! - ux, nz[v]! - uz);
        if (len > MAX_EDGE) continue; // long edges cost the most samples; the nodes are dense enough to chain short ones
        const nd = gu + len;
        if (nd >= gs[v]!) continue;
        if (!clear(ux, uz, nx[v]!, nz[v]!, u === 0 && !startOk ? START_GRACE : 0)) continue;
        gs[v] = nd;
        prev[v] = u;
      }
    }
    // Walk back from the goal to the node after the start, then reverse by pairs.
    const back: number[] = [];
    for (let i = 1; i > 0; i = prev[i]!) back.push(nx[i]!, nz[i]!);
    const raw: number[] = [x0, z0];
    for (let k = back.length - 2; k >= 0; k -= 2) raw.push(back[k]!, back[k + 1]!);
    // string-pull: from each kept point, the farthest later point in plain sight (no zigzag along the grid)
    const path: number[] = [];
    for (let i = 0; i < raw.length - 2;) {
      let j = raw.length - 2;
      while (j > i + 2 && !clear(raw[i]!, raw[i + 1]!, raw[j]!, raw[j + 1]!, i === 0 && !startOk ? START_GRACE : 0)) j -= 2;
      path.push(raw[j]!, raw[j + 1]!);
      i = j;
    }
    return path;
  };

  for (const margin of MARGINS) {
    const path = search(margin);
    if (path) return path;
    if (budget < 0) return null;
  }
  return null;
}
