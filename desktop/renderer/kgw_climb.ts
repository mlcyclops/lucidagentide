// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_climb.ts - P-WORLDS.KG11 (ADR-0716): the pure climbing model of the Knowledge World's grove.
// No DOM, no three; the scene steps it every frame with the held arrow keys.
//
// climbGraph turns one tree of the forest into a climbing graph: "base:<tree>" (where the trunk meets the ground) to
// "top:<tree>" (the trunk top; a palm's curved trunk top), then every leaf of that tree under its parent leaf (the
// crown root, whose parent is null, hangs from the top; on a palm that is its heart, and the frond tips, leaflets,
// coconuts and the links to the grove's other palms follow the forest's parents). A node's children run left to right
// as the climber sees them: by their angle around the trunk seen from the tree's base, measured from the direction the
// climber faces at that node (outward from the trunk; on the trunk itself, outward from the cabin to the tree).
//
// The state is a point on a segment: `from` is the upper end's parent, `to` the child, `t` 0..1 between them. At rest
// on a node `t` is 0, `from` is the node and `to` the child ↑ would climb next (the node itself when it has none).
// ↑ held climbs toward `to` (1.2 m/s on the trunk, 0.9 m/s on limbs, by distance); arriving stops on the node. At a
// fork reached while climbing up the climber waits (`wait`) until ↑ is let go or ← / → picks a branch, so a held ↑
// never runs past a fork. ↓ held climbs back toward the parent, from a node or mid-segment, down to the base ("ground").
//
// tackleCaches hides one tackle cache per tree on a deterministic leaf (a deep one when the tree has one): a rod on
// trees 0, 3, 6 (every third by index), a lure pack of 3 to 5 elsewhere, built from the leaf id with hash01 and named
// for the grove ("Mossy Branch Spinner", "Canopy Cane Rod").

import { hash01, type KgwForest, type KgwLeaf, type Vec3 } from "./kgw_model.ts";
import {
  LURE_SWATCHES, NAME_MAX, ROD_LENGTH_MAX, ROD_LENGTH_MIN,
  type LureBuild, type LureDesign, type LureFinish, type LureHooks, type LureKind, type LurePattern, type LureSize,
  type RodAction, type RodBlank, type RodBuild, type RodDesign, type RodHandle, type RodPower, type RodReel,
} from "./kgw_tackle.ts";

// ------------------------------------------------------------------------------------------------ the graph

export interface ClimbNode { id: string; pos: Vec3; parent: string | null; children: readonly string[]; leaf: string | null }
export interface ClimbGraph { tree: number; root: string; nodes: ReadonlyMap<string, ClimbNode> }

/** The unit direction (x, z) the climber faces at `at`: outward from the trunk, or from the cabin when on the trunk. */
function facing(base: Vec3, at: Vec3): [number, number] {
  let x = at[0] - base[0], z = at[2] - base[2];
  if (Math.hypot(x, z) < 0.5) { x = base[0]; z = base[2]; }
  const n = Math.hypot(x, z);
  return n < 1e-6 ? [0, 1] : [x / n, z / n];
}

/** The signed angle of `p` around the trunk seen from `base`, from the facing `d`: negative left, positive right
 *  (y up: facing (dx, dz), the right hand points at (-dz, dx)). */
function sideAngle(base: Vec3, d: [number, number], p: Vec3): number {
  const x = p[0] - base[0], z = p[2] - base[2];
  if (Math.hypot(x, z) < 1e-6) return 0;
  return Math.atan2(-x * d[1] + z * d[0], x * d[0] + z * d[1]);
}

/** One tree as a climbing graph (an unknown tree: the base alone, nothing to climb). */
export function climbGraph(f: KgwForest, tree: number): ClimbGraph {
  const root = `base:${tree}`, top = `top:${tree}`;
  const nodes = new Map<string, ClimbNode>();
  const t = f.trees.find((x) => x.index === tree);
  if (!t) {
    nodes.set(root, { id: root, pos: [0, 0, 0], parent: null, children: [], leaf: null });
    return { tree, root, nodes };
  }
  const kids = new Map<string, string[]>();
  for (const l of f.leaves.values()) {
    if (l.tree !== tree || l.id === root || l.id === top) continue;
    const p = l.parent !== null && f.leaves.get(l.parent)?.tree === tree ? l.parent : top;
    const list = kids.get(p);
    if (list) list.push(l.id); else kids.set(p, [l.id]);
  }
  const pos = new Map<string, Vec3>([[root, t.base], [top, t.top]]);
  const parentOf = new Map<string, string | null>([[root, null], [top, root]]);
  const ordered = new Map<string, string[]>([[root, [top]]]);
  // Breadth first from the top: only leaves that hang (through their parents) from the top join, each once.
  const order = [top];
  for (let i = 0; i < order.length; i++) {
    const id = order[i]!;
    const list = (kids.get(id) ?? []).filter((k) => !parentOf.has(k));
    for (const k of list) {
      parentOf.set(k, id);
      pos.set(k, f.leaves.get(k)!.pos);
      order.push(k);
    }
    const d = facing(t.base, pos.get(id)!);
    const ang = new Map(list.map((k) => [k, sideAngle(t.base, d, pos.get(k)!)] as const));
    ordered.set(id, list.sort((a, b) => ang.get(a)! - ang.get(b)! || (a < b ? -1 : a > b ? 1 : 0)));
  }
  for (const id of [root, ...order]) {
    nodes.set(id, {
      id, pos: pos.get(id)!, parent: parentOf.get(id) ?? null, children: ordered.get(id) ?? [],
      leaf: id === root || id === top ? null : id,
    });
  }
  return { tree, root, nodes };
}

// ------------------------------------------------------------------------------------------------ climbing

/** `wait` (P-WORLDS.KG11 addition): resting at a fork reached with ↑ held; ↑ climbs on once let go or after ← / →. */
export interface ClimbState { tree: number; from: string; to: string; t: number; choice: number; moving: boolean; wait?: boolean }
export interface ClimbInput { up: boolean; down: boolean; left: boolean; right: boolean }
export type ClimbEvent = "arrive" | "fork" | "top" | "leaf" | "ground";

/** Meters a second on the trunk and on the limbs. */
export const CLIMB_TRUNK_SPEED = 1.2, CLIMB_LIMB_SPEED = 0.9;

const childrenOf = (g: ClimbGraph, id: string): readonly string[] => g.nodes.get(id)?.children ?? [];

/** Resting on node `id` facing its child number `choice` (wrapped). */
function rest(g: ClimbGraph, id: string, choice: number, wait: boolean, moving: boolean): ClimbState {
  const kids = childrenOf(g, id);
  const n = kids.length;
  const c = n ? ((Math.round(choice) % n) + n) % n : 0;
  return { tree: g.tree, from: id, to: kids[c] ?? id, t: 0, choice: c, moving, wait };
}

/** What arriving at a node says: arrive, then ground (the base), top (the trunk top), fork (several children), leaf. */
function arrival(g: ClimbGraph, id: string): ClimbEvent[] {
  const node = g.nodes.get(id);
  const ev: ClimbEvent[] = ["arrive"];
  if (!node) return ev;
  if (id === g.root) ev.push("ground");
  else if (node.leaf === null) ev.push("top");
  if (node.children.length > 1) ev.push("fork");
  if (node.leaf !== null) ev.push("leaf");
  return ev;
}

/** At the base, facing the trunk. */
export function startClimb(g: ClimbGraph): ClimbState {
  return rest(g, g.root, 0, false, false);
}

/** Move along the segment `s` (from parent to child) by `dir` (+1 up, -1 down) for `dt` seconds at `k` x speed. */
function move(g: ClimbGraph, s: ClimbState, dir: 1 | -1, dt: number, k: number): { state: ClimbState; ev: ClimbEvent[]; at: string | null } {
  const a = g.nodes.get(s.from)!, b = g.nodes.get(s.to)!;
  const len = Math.hypot(b.pos[0] - a.pos[0], b.pos[1] - a.pos[1], b.pos[2] - a.pos[2]);
  const v = (s.from === g.root ? CLIMB_TRUNK_SPEED : CLIMB_LIMB_SPEED) * k;
  const t = len < 1e-6 ? (dir > 0 ? 1 : 0) : s.t + (dir * v * dt) / len;
  if (dir > 0 && t >= 1) {
    const n = b.children.length;
    return { state: rest(g, s.to, 0, n > 1, n === 1), ev: arrival(g, s.to), at: s.to };
  }
  if (dir < 0 && t <= 0) {
    return { state: rest(g, s.from, s.choice, false, s.from !== g.root), ev: arrival(g, s.from), at: s.from };
  }
  return { state: { tree: g.tree, from: s.from, to: s.to, t: Math.min(1, Math.max(0, t)), choice: s.choice, moving: true, wait: false }, ev: [], at: null };
}

/** One frame: ↑ / ↓ held, ← / → as presses this frame. `speed` scales both climbing speeds (default 1). `at`: the
 *  node the climber rests on after the step (null mid-segment). A state that does not fit the graph restarts at the
 *  base. */
export function climbStep(g: ClimbGraph, s: ClimbState, i: ClimbInput, dt: number, speed = 1): { state: ClimbState; ev: ClimbEvent[]; at: string | null } {
  const step = Number.isFinite(dt) && dt > 0 ? dt : 0;
  const k = Number.isFinite(speed) && speed > 0 ? speed : 1;
  const node = g.nodes.get(s.from);
  const atNode = !(s.t > 0);
  if (!node || s.tree !== g.tree || (!atNode && !(g.nodes.get(s.to)?.parent === s.from && s.t <= 1))) {
    const st = startClimb(g);
    return { state: st, ev: [], at: st.from };
  }
  const up = i.up && !i.down, down = i.down && !i.up;
  if (atNode) {
    const turn = (i.right ? 1 : 0) - (i.left ? 1 : 0);
    const turned = turn !== 0 && node.children.length > 1;
    const st = rest(g, s.from, s.choice + (turned ? turn : 0), s.wait === true && i.up && !turned, false);
    if (down) {
      if (s.from === g.root || node.parent === null) return { state: st, ev: ["ground"], at: st.from };
      const p = node.parent;
      const back = Math.max(0, childrenOf(g, p).indexOf(s.from));
      return move(g, { tree: g.tree, from: p, to: s.from, t: 1, choice: back, moving: true, wait: false }, -1, step, k);
    }
    if (up && !st.wait && st.to !== st.from) return move(g, st, 1, step, k);
    return { state: st, ev: [], at: st.from };
  }
  if (up) return move(g, s, 1, step, k);
  if (down) return move(g, s, -1, step, k);
  return { state: { ...s, moving: false, wait: false }, ev: [], at: null };
}

/** Where the climber is: between `from` and `to` at `t` (the base of an unknown state). */
export function climbPos(g: ClimbGraph, s: ClimbState): Vec3 {
  const a: Vec3 = g.nodes.get(s.from)?.pos ?? g.nodes.get(g.root)?.pos ?? [0, 0, 0];
  const b: Vec3 = g.nodes.get(s.to)?.pos ?? a;
  const t = Number.isFinite(s.t) ? Math.min(1, Math.max(0, s.t)) : 0;
  return [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
}

/** Where ↑ can go next from the node the climber rests on, left to right (none mid-segment). */
export function climbChoices(g: ClimbGraph, s: ClimbState): readonly string[] {
  return s.t > 0 ? [] : childrenOf(g, s.from);
}

/** Meters above the tree's base. */
export function climbHeight(g: ClimbGraph, s: ClimbState): number {
  const base: Vec3 = g.nodes.get(g.root)?.pos ?? [0, 0, 0];
  return climbPos(g, s)[1] - base[1];
}

// ------------------------------------------------------------------------------------------------ tackle caches

export type TackleCache =
  | { leaf: string; tree: number; kind: "lure"; design: LureDesign; count: number }
  | { leaf: string; tree: number; kind: "rod"; design: RodDesign; count: 1 };

const pickAt = <T>(list: readonly T[], x: number): T => list[Math.min(list.length - 1, Math.max(0, Math.floor(x * list.length)))]!;

const CACHE_KINDS: readonly LureKind[] = ["spinner", "crankbait", "spoon", "jig", "popper", "soft-worm", "fly"];
const PATTERNS: readonly LurePattern[] = ["solid", "stripe", "spots", "scale", "tiger", "glitter"];
const SIZES: readonly LureSize[] = ["small", "medium", "large"];
const HOOKS: readonly LureHooks[] = ["single", "treble", "weedless"];
const FINISHES: readonly LureFinish[] = ["matte", "metal", "glow"];
const BLANKS: readonly RodBlank[] = ["bamboo", "fiberglass", "graphite", "carbon", "driftwood"];
const POWERS: readonly RodPower[] = ["light", "medium", "heavy", "x-heavy"];
const ACTIONS: readonly RodAction[] = ["slow", "moderate", "fast"];
const HANDLES: readonly RodHandle[] = ["cork", "foam", "wood", "wrap"];
const REELS: readonly RodReel[] = ["spincast", "spinning", "baitcast", "fly", "big-game"];

const GROVE_ADJ = ["Mossy", "Leafy", "Twiggy", "Breezy", "Sunny", "Dewy", "Nutty", "Shady", "Cozy", "Whistling", "Bouncy", "Sleepy"] as const;
const GROVE_WORDS = ["Branch", "Canopy", "Acorn", "Treetop", "Sap", "Bark", "Hollow", "Nest", "Twig", "Root", "Bough", "Pinecone"] as const;
const LURE_NOUNS: Readonly<Record<LureKind, string>> = {
  spinner: "Spinner", crankbait: "Crankbait", spoon: "Spoon", jig: "Jig", popper: "Popper", "soft-worm": "Worm", fly: "Fly", leviathan: "Leviathan",
};
const ROD_WORDS = ["Canopy", "Branch", "Treetop", "Willow", "Acorn", "Bough", "Mossy", "Leafy"] as const;
const BLANK_NOUNS: Readonly<Record<RodBlank, string>> = { bamboo: "Cane", fiberglass: "Glass", graphite: "Graphite", carbon: "Carbon", driftwood: "Driftwood" };

/** Words joined, dropping the first while too long for a name. */
function named(words: readonly string[]): string {
  let w = [...words];
  while (w.length > 1 && w.join(" ").length > NAME_MAX) w = w.slice(1);
  return w.join(" ").slice(0, NAME_MAX);
}

const hex8 = (leaf: string, salt: number): string => Math.floor(hash01(leaf, salt) * 4294967296).toString(16).padStart(8, "0");

/** Two different paint colors from the workshop's swatches. */
function paints(leaf: string, salt: number): [number, number] {
  const n = LURE_SWATCHES.length;
  const a = Math.min(n - 1, Math.floor(hash01(leaf, salt) * n));
  const b = (a + 1 + Math.min(n - 2, Math.floor(hash01(leaf, salt + 1) * (n - 1)))) % n;
  return [LURE_SWATCHES[a]!.hex, LURE_SWATCHES[b]!.hex];
}

function cacheLure(leaf: string): { design: LureDesign; count: number } {
  const h = (salt: number): number => hash01(leaf, salt);
  const [body, accent] = paints(leaf, 510);
  const build: LureBuild = {
    kind: pickAt(CACHE_KINDS, h(501)), body, accent, pattern: pickAt(PATTERNS, h(502)), size: pickAt(SIZES, h(503)),
    hooks: pickAt(HOOKS, h(504)), finish: pickAt(FINISHES, h(505)),
  };
  const name = named([pickAt(GROVE_ADJ, h(506)), pickAt(GROVE_WORDS, h(507)), LURE_NOUNS[build.kind]]);
  const quality = Math.round((0.6 + h(508) * 0.35) * 100) / 100;
  return { design: { id: `lure:cache-${hex8(leaf, 500)}`, name, build, quality, made: 0 }, count: 3 + Math.min(2, Math.floor(h(509) * 3)) };
}

function cacheRod(leaf: string): RodDesign {
  const h = (salt: number): number => hash01(leaf, salt);
  const [color, wrap] = paints(leaf, 610);
  const build: RodBuild = {
    blank: pickAt(BLANKS, h(601)),
    lengthM: Math.round((ROD_LENGTH_MIN + h(602) * (ROD_LENGTH_MAX - ROD_LENGTH_MIN)) * 10) / 10,
    power: pickAt(POWERS, h(603)), action: pickAt(ACTIONS, h(604)), handle: pickAt(HANDLES, h(605)), reel: pickAt(REELS, h(606)), color, wrap,
  };
  const name = named([pickAt(ROD_WORDS, h(607)), BLANK_NOUNS[build.blank], "Rod"]);
  return { id: `rod:cache-${hex8(leaf, 600)}`, name, build, made: 0 };
}

/** One tackle cache per tree, keyed by its leaf id: on a climbable leaf (a trusted one when the tree has one, then
 *  depth >= 2 when there is one, then the lowest hash01 of its id); a rod on trees 0, 3, 6, a lure pack elsewhere. */
export function tackleCaches(f: KgwForest): ReadonlyMap<string, TackleCache> {
  const out = new Map<string, TackleCache>();
  for (const t of f.trees) {
    const g = climbGraph(f, t.index);
    const leaves: KgwLeaf[] = [];
    for (const n of g.nodes.values()) {
      const l = n.leaf === null ? undefined : f.leaves.get(n.leaf);
      if (l) leaves.push(l);
    }
    const safe = leaves.filter((l) => l.trust !== "suspicious" && l.trust !== "quarantined");
    const pool0 = safe.length ? safe : leaves;
    const deep = pool0.filter((l) => l.depth >= 2);
    const pool = deep.length ? deep : pool0;
    let best: KgwLeaf | null = null;
    let bestScore = 2;
    for (const l of pool) {
      const sc = hash01(l.id, 499);
      if (sc < bestScore || (sc === bestScore && best !== null && l.id < best.id)) { best = l; bestScore = sc; }
    }
    if (!best) continue;
    if (t.index % 3 === 0) out.set(best.id, { leaf: best.id, tree: t.index, kind: "rod", design: cacheRod(best.id), count: 1 });
    else {
      const { design, count } = cacheLure(best.id);
      out.set(best.id, { leaf: best.id, tree: t.index, kind: "lure", design, count });
    }
  }
  return out;
}
