// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/spec.ts - the LUCID Sketch diagram spec. The model authors a small structured spec (nodes, edges,
// zones), never drawings; normalizeSpec() turns whatever JSON it wrote into a clean, bounded, safe SketchSpec plus
// a list of human-readable warnings. Labels come from untrusted repos and pages, so text is stripped of control
// and bidi characters here and escaped again at every render site.

export const LIMITS = {
  nodes: 200,
  edges: 400,
  zones: 40,
  diagrams: 24,
  /** Node title, node subtitle, zone label. */
  label: 80,
  edgeLabel: 32,
  title: 120,
  description: 600,
  id: 40,
  /** At most this many nodes keep a hachure or cross-hatch fill: it is for hero nodes only. */
  hero: 2,
} as const;

export type Shape = "rect" | "ellipse" | "diamond" | "cylinder" | "note";
export type Dash = "solid" | "dashed" | "dotted";
export type Route = "curved" | "elbow" | "straight";
export type Direction = "auto" | "LR" | "TB";
export type Theme = "light" | "dark" | "auto";
export type FillStyle = "soft" | "hachure" | "cross";
export type ArrowMode = "end" | "both" | "none";

export interface PaletteEntry { readonly name: string; readonly hex: string; readonly role: string }

/** The semantic palette: a color says what a node IS, so a diagram reads at a glance. */
export const PALETTE: readonly PaletteEntry[] = [
  { name: "blue", hex: "#0070f3", role: "Client / API" },
  { name: "purple", hex: "#7928ca", role: "Orchestrator / LLM" },
  { name: "emerald", hex: "#10b981", role: "Compute / service" },
  { name: "cyan", hex: "#06b6d4", role: "Cache / data" },
  { name: "amber", hex: "#f59e0b", role: "Queue / eval" },
  { name: "rose", hex: "#ef4444", role: "Alert / risk" },
  { name: "carbon", hex: "#171717", role: "Neutral" },
];

export interface SketchNode {
  id: string;
  title: string;
  subtitle: string;
  shape: Shape;
  /** `#rrggbb`. */
  color: string;
  fill: FillStyle;
  /** 1 to 99 for a numbered step badge, else null. */
  step: number | null;
}

export interface SketchEdge {
  id: string;
  from: string;
  to: string;
  label: string;
  dash: Dash;
  route: Route;
  arrow: ArrowMode;
  /** `#rrggbb` or null for the neutral edge color. */
  color: string | null;
  step: number | null;
}

export interface SketchZone { id: string; label: string; color: string; nodes: string[] }
export interface LegendEntry { color: string; label: string }

export interface SketchSpec {
  title: string;
  subtitle: string;
  direction: Direction;
  seed: number;
  nodes: SketchNode[];
  edges: SketchEdge[];
  zones: SketchZone[];
  legend: LegendEntry[];
}

export interface SketchDiagram { id: string; heading: string; description: string; spec: SketchSpec }
export interface SketchDoc { title: string; subtitle: string; diagrams: SketchDiagram[] }

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);

// Control characters (except tab and newline, handled separately), C1, bidi overrides and isolates, non-characters.
const UNSAFE_CHARS = /[\u0000-\u0008\u000B\u000C\u000E-\u001F\u007F-\u009F\u202A-\u202E\u2066-\u2069\uFFFE\uFFFF]/g;

function cleanText(v: unknown): string {
  if (typeof v === "number" && Number.isFinite(v)) return String(v);
  if (typeof v !== "string") return "";
  return v.replace(/\r\n?/g, "\n").replace(UNSAFE_CHARS, "").replace(/[ \t]+/g, " ").trim();
}

function clip(s: string, max: number, what: string, warnings: string[]): string {
  const chars = Array.from(s);
  if (chars.length <= max) return s;
  warnings.push(`${what} clipped to ${max} characters`);
  return `${chars.slice(0, max - 1).join("").trimEnd()}\u2026`;
}

/** Letters, digits, `_` and `-` only, at most LIMITS.id long; `fallback` when nothing survives. */
export function sanitizeId(v: unknown, fallback: string): string {
  const s = cleanText(v).replace(/[^A-Za-z0-9_-]+/g, "_").replace(/^_+|_+$/g, "").slice(0, LIMITS.id);
  return s || fallback;
}

function uniqueId(base: string, used: Set<string>): string {
  let id = base;
  for (let n = 2; used.has(id); n++) id = `${base.slice(0, LIMITS.id - 4)}_${n}`;
  used.add(id);
  return id;
}

/** Own-property lookup: a label like "constructor" must not resolve to Object.prototype members. */
const own = <T>(table: Record<string, T>, k: string): T | undefined => (Object.hasOwn(table, k) ? table[k] : undefined);

const first = (o: Obj, keys: readonly string[]): unknown => {
  for (const k of keys) if (o[k] !== undefined && o[k] !== null) return o[k];
  return undefined;
};

// ---- colors ----

const ROLE_WORDS: Record<string, string> = {
  blue: "blue", client: "blue", api: "blue", web: "blue", ui: "blue", frontend: "blue", user: "blue", browser: "blue",
  purple: "purple", orchestrator: "purple", llm: "purple", ai: "purple", agent: "purple", model: "purple", brain: "purple",
  emerald: "emerald", compute: "emerald", service: "emerald", worker: "emerald", backend: "emerald", server: "emerald", engine: "emerald",
  cyan: "cyan", cache: "cyan", data: "cyan", database: "cyan", db: "cyan", store: "cyan", storage: "cyan", teal: "cyan",
  amber: "amber", queue: "amber", eval: "amber", evaluation: "amber", event: "amber", stream: "amber", async: "amber",
  rose: "rose", alert: "rose", error: "rose", risk: "rose", danger: "rose", security: "rose", warning: "rose",
  carbon: "carbon", neutral: "carbon", default: "carbon", external: "carbon",
};

// Approximate RGB of common CSS color names; anything not a role word maps to the nearest palette color.
const CSS_RGB: Record<string, readonly [number, number, number]> = {
  red: [255, 0, 0], green: [0, 128, 0], lime: [0, 255, 0], navy: [0, 0, 128], aqua: [0, 255, 255], orange: [255, 165, 0],
  yellow: [255, 255, 0], gold: [255, 215, 0], pink: [255, 105, 180], magenta: [255, 0, 255], fuchsia: [255, 0, 255],
  violet: [138, 43, 226], indigo: [75, 0, 130], lavender: [180, 140, 230], brown: [165, 42, 42], maroon: [128, 0, 0],
  olive: [128, 128, 0], coral: [255, 127, 80], salmon: [250, 128, 114], crimson: [220, 20, 60], turquoise: [64, 224, 208],
  skyblue: [135, 206, 235], mint: [60, 200, 140], orchid: [218, 112, 214], tomato: [255, 99, 71], lightblue: [100, 170, 255],
};

const GRAYS = new Set(["gray", "grey", "black", "white", "silver", "slate", "charcoal", "dark", "light"]);

function nearestPalette(r: number, g: number, b: number): string {
  if (Math.max(r, g, b) - Math.min(r, g, b) < 28) return PALETTE[PALETTE.length - 1]!.hex;
  let best = PALETTE[0]!.hex;
  let bestD = Infinity;
  for (const p of PALETTE) {
    if (p.name === "carbon") continue;
    const pr = parseInt(p.hex.slice(1, 3), 16);
    const pg = parseInt(p.hex.slice(3, 5), 16);
    const pb = parseInt(p.hex.slice(5, 7), 16);
    const d = (pr - r) ** 2 + (pg - g) ** 2 + (pb - b) ** 2;
    if (d < bestD) {
      bestD = d;
      best = p.hex;
    }
  }
  return best;
}

/** A palette name, role word, CSS color name or `#rgb`/`#rrggbb` to `#rrggbb`; null when unrecognized. */
export function resolveColor(v: unknown): string | null {
  const s = cleanText(v).toLowerCase();
  if (!s) return null;
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/.exec(s);
  if (hex) {
    const h = hex[1]!;
    return `#${h.length === 3 ? h.split("").map((c) => c + c).join("") : h}`;
  }
  const role = own(ROLE_WORDS, s);
  if (role) return PALETTE.find((p) => p.name === role)!.hex;
  if (GRAYS.has(s)) return PALETTE[PALETTE.length - 1]!.hex;
  const rgb = own(CSS_RGB, s);
  return rgb ? nearestPalette(rgb[0], rgb[1], rgb[2]) : null;
}

const SHAPE_WORDS: Record<string, Shape> = {
  rect: "rect", rectangle: "rect", box: "rect", square: "rect", service: "rect", process: "rect", component: "rect", node: "rect",
  ellipse: "ellipse", circle: "ellipse", oval: "ellipse", actor: "ellipse", entry: "ellipse", start: "ellipse", end: "ellipse", user: "ellipse", store: "ellipse",
  diamond: "diamond", decision: "diamond", router: "diamond", rhombus: "diamond", gateway: "diamond", choice: "diamond", condition: "diamond",
  cylinder: "cylinder", database: "cylinder", db: "cylinder", datastore: "cylinder", storage: "cylinder", can: "cylinder",
  note: "note", sticky: "note", comment: "note", annotation: "note", text: "note",
};

const DEFAULT_COLOR: Record<Shape, string> = { ellipse: "blue", diamond: "purple", rect: "emerald", cylinder: "cyan", note: "amber" };
const hexOf = (name: string): string => PALETTE.find((p) => p.name === name)!.hex;

const DASH_WORDS: Record<string, Dash> = {
  solid: "solid", dashed: "dashed", dash: "dashed", async: "dashed", asynchronous: "dashed", dotted: "dotted", dot: "dotted", optional: "dotted",
};
const ROUTE_WORDS: Record<string, Route> = {
  curved: "curved", curve: "curved", bezier: "curved", smooth: "curved", elbow: "elbow", orthogonal: "elbow", step: "elbow", angled: "elbow",
  straight: "straight", line: "straight", direct: "straight",
};

function direction(v: unknown): Direction {
  const s = cleanText(v).toLowerCase().replace(/[^a-z]/g, "");
  if (["lr", "horizontal", "lefttoright", "rl"].includes(s)) return "LR";
  if (["tb", "td", "vertical", "toptobottom", "topdown", "bt"].includes(s)) return "TB";
  return "auto";
}

function stepNumber(v: unknown): number | null {
  const n = typeof v === "string" ? Number(v.trim()) : v;
  return typeof n === "number" && Number.isFinite(n) && n >= 1 ? Math.min(99, Math.round(n)) : null;
}

const key = (s: string): string => s.toLowerCase();

/** Normalize any JSON a model might write into a SketchSpec. Never throws; problems become warnings. */
export function normalizeSpec(raw: unknown): { spec: SketchSpec; warnings: string[] } {
  const warnings: string[] = [];
  const o: Obj = isObj(raw) ? raw : {};
  if (!isObj(raw)) warnings.push("spec is not an object; drawing an empty diagram");

  const spec: SketchSpec = {
    title: clip(cleanText(o.title), LIMITS.title, "title", warnings).replace(/\n+/g, " "),
    subtitle: clip(cleanText(first(o, ["subtitle", "description"])), LIMITS.title, "subtitle", warnings).replace(/\n+/g, " "),
    direction: direction(first(o, ["direction", "layout", "rankdir", "orientation"])),
    seed: typeof o.seed === "number" && Number.isFinite(o.seed) ? Math.trunc(o.seed) : 0,
    nodes: [],
    edges: [],
    zones: [],
    legend: [],
  };

  // ---- nodes ----
  const rawNodes = Array.isArray(o.nodes) ? o.nodes : [];
  if (rawNodes.length > LIMITS.nodes) warnings.push(`only the first ${LIMITS.nodes} of ${rawNodes.length} nodes are drawn`);
  const usedIds = new Set<string>();
  const ref = new Map<string, string>();
  const register = (k: string, id: string): void => {
    if (k && !ref.has(k)) ref.set(k, id);
  };
  const nodeZone = new Map<string, string>();
  let heroes = 0;

  rawNodes.slice(0, LIMITS.nodes).forEach((item, i) => {
    const r: Obj = isObj(item) ? item : { title: item };
    const rawId = cleanText(first(r, ["id", "key", "name"]));
    const labelRaw = cleanText(first(r, ["title", "label", "text", "name"]));
    let titleText = labelRaw;
    let subText = cleanText(first(r, ["subtitle", "sub", "description", "detail", "caption", "body"]));
    if (!subText && titleText.includes("\n")) {
      const [head, ...rest] = titleText.split("\n");
      titleText = (head ?? "").trim();
      subText = rest.join(" ").trim();
    }
    titleText = titleText.replace(/\n+/g, " ");
    subText = subText.replace(/\n+/g, " ");
    const id = uniqueId(sanitizeId(rawId || labelRaw, `n${i + 1}`), usedIds);
    if (id !== sanitizeId(rawId || labelRaw, `n${i + 1}`)) warnings.push(`duplicate node id "${rawId || labelRaw}" renamed to "${id}"`);
    register(key(rawId), id);
    register(key(sanitizeId(rawId, "")), id);
    const shapeRaw = cleanText(first(r, ["shape", "kind", "type"])).toLowerCase();
    const shape = own(SHAPE_WORDS, shapeRaw) ?? "rect";
    if (shapeRaw && !own(SHAPE_WORDS, shapeRaw)) warnings.push(`node "${id}": unknown shape "${shapeRaw}", using rect`);
    const colorRaw = first(r, ["color", "colour", "role", "tone"]);
    let color = resolveColor(colorRaw);
    if (colorRaw !== undefined && !color) warnings.push(`node "${id}": unknown color "${cleanText(colorRaw)}", using the default for ${shape}`);
    color ??= hexOf(DEFAULT_COLOR[shape]);
    const fillRaw = cleanText(first(r, ["fill", "hatch", "emphasis"])).toLowerCase();
    let fill: FillStyle = fillRaw === "hachure" || fillRaw === "hatch" ? "hachure"
      : fillRaw === "cross" || fillRaw === "cross-hatch" || fillRaw === "crosshatch" ? "cross" : "soft";
    if (r.hero === true && fill === "soft") fill = "hachure";
    if (fill !== "soft") {
      if (heroes >= LIMITS.hero) {
        warnings.push(`node "${id}": hachure is limited to ${LIMITS.hero} hero nodes, using a soft fill`);
        fill = "soft";
      } else heroes++;
    }
    const zoneRef = cleanText(r.zone);
    if (zoneRef) nodeZone.set(id, zoneRef);
    spec.nodes.push({
      id,
      title: clip(titleText || id, LIMITS.label, `node "${id}" title`, warnings),
      subtitle: clip(subText, LIMITS.label, `node "${id}" subtitle`, warnings),
      shape,
      color,
      fill,
      step: stepNumber(first(r, ["step", "n", "order", "badge"])),
    });
  });
  // titles resolve edge endpoints too, after every id has had its chance
  for (const n of spec.nodes) register(key(n.title), n.id);
  for (const n of spec.nodes) register(key(n.id), n.id);
  const lookup = (v: unknown): string | undefined => {
    const s = cleanText(v);
    return ref.get(key(s)) ?? ref.get(key(sanitizeId(s, "")));
  };

  // ---- edges ----
  const rawEdges = Array.isArray(o.edges) ? o.edges : Array.isArray(o.links) ? o.links : Array.isArray(o.connections) ? o.connections : [];
  if (rawEdges.length > LIMITS.edges) warnings.push(`only the first ${LIMITS.edges} of ${rawEdges.length} edges are drawn`);
  const seen = new Set<string>();
  for (const item of rawEdges.slice(0, LIMITS.edges)) {
    const r: Obj = Array.isArray(item) ? { from: item[0], to: item[1], label: item[2] } : isObj(item) ? item : {};
    const fromRaw = first(r, ["from", "source", "src", "a"]);
    const toRaw = first(r, ["to", "target", "dst", "b"]);
    const from = lookup(fromRaw);
    const to = lookup(toRaw);
    if (!from || !to) {
      warnings.push(`edge ${cleanText(fromRaw) || "?"} -> ${cleanText(toRaw) || "?"} dropped: unknown node`);
      continue;
    }
    if (from === to) {
      warnings.push(`edge ${from} -> ${to} dropped: self loops are not drawn`);
      continue;
    }
    if (seen.has(`${from}>${to}`)) {
      warnings.push(`duplicate edge ${from} -> ${to} dropped`);
      continue;
    }
    seen.add(`${from}>${to}`);
    let dash: Dash = "solid";
    let route: Route = "curved";
    for (const t of [r.style, r.dash, r.line, r.route, r.routing, r.type, r.curve]) {
      const w = cleanText(t).toLowerCase();
      const dw = own(DASH_WORDS, w);
      const rw = own(ROUTE_WORDS, w);
      if (dw) dash = dw;
      else if (rw) route = rw;
    }
    if (r.async === true || r.dashed === true) dash = "dashed";
    if (r.dotted === true) dash = "dotted";
    const arrowRaw = cleanText(r.arrow).toLowerCase();
    const arrow: ArrowMode = r.bidirectional === true || arrowRaw === "both" ? "both" : arrowRaw === "none" ? "none" : "end";
    const colorRaw = r.color;
    const color = colorRaw === undefined ? null : resolveColor(colorRaw);
    spec.edges.push({
      id: `e${spec.edges.length + 1}`,
      from,
      to,
      label: clip(cleanText(first(r, ["label", "text", "title", "name"])).replace(/\n+/g, " "), LIMITS.edgeLabel, `edge ${from} -> ${to} label`, warnings),
      dash,
      route,
      arrow,
      color,
      step: stepNumber(first(r, ["step", "n", "order", "badge"])),
    });
  }

  // ---- zones ----
  const rawZones = Array.isArray(o.zones) ? o.zones : [];
  if (rawZones.length > LIMITS.zones) warnings.push(`only the first ${LIMITS.zones} of ${rawZones.length} zones are drawn`);
  const usedZoneIds = new Set<string>();
  const zoneByRef = new Map<string, SketchZone>();
  const owner = new Map<string, string>();
  const addMember = (z: SketchZone, nodeId: string): void => {
    const prev = owner.get(nodeId);
    if (prev !== undefined) {
      if (prev !== z.id) warnings.push(`node "${nodeId}" is in zones "${prev}" and "${z.id}"; keeping "${prev}"`);
      return;
    }
    owner.set(nodeId, z.id);
    z.nodes.push(nodeId);
  };
  const newZone = (rawId: string, label: string, colorRaw: unknown): SketchZone => {
    const id = uniqueId(sanitizeId(rawId || label, `z${spec.zones.length + 1}`), usedZoneIds);
    const z: SketchZone = {
      id,
      label: clip(label || id, LIMITS.label, `zone "${id}" label`, warnings).replace(/\n+/g, " "),
      color: resolveColor(colorRaw) ?? "",
      nodes: [],
    };
    spec.zones.push(z);
    zoneByRef.set(key(rawId), z);
    zoneByRef.set(key(id), z);
    zoneByRef.set(key(label), z);
    return z;
  };
  for (const item of rawZones.slice(0, LIMITS.zones)) {
    const r: Obj = isObj(item) ? item : {};
    const rawId = cleanText(r.id);
    const z = newZone(rawId, cleanText(first(r, ["label", "title", "name"])), first(r, ["color", "colour"]));
    const members = first(r, ["nodes", "members", "contains", "children"]);
    for (const m of Array.isArray(members) ? members : []) {
      const nodeId = lookup(m);
      if (nodeId) addMember(z, nodeId);
      else warnings.push(`zone "${z.id}": unknown member "${cleanText(m)}"`);
    }
  }
  for (const n of spec.nodes) {
    const zr = nodeZone.get(n.id);
    if (!zr) continue;
    let z = zoneByRef.get(key(zr)) ?? zoneByRef.get(key(sanitizeId(zr, "")));
    if (!z) {
      if (spec.zones.length >= LIMITS.zones) continue;
      z = newZone(zr, zr, undefined);
    }
    addMember(z, n.id);
  }
  spec.zones = spec.zones.filter((z) => {
    if (z.nodes.length > 0) return true;
    warnings.push(`zone "${z.id}" dropped: it has no nodes`);
    return false;
  });
  // keep each zone's members in node order; default a zone's color to its most common member color
  const order = new Map(spec.nodes.map((n, i) => [n.id, i]));
  for (const z of spec.zones) {
    z.nodes.sort((a, b) => order.get(a)! - order.get(b)!);
    if (!z.color) {
      const tally = new Map<string, number>();
      for (const id of z.nodes) {
        const c = spec.nodes[order.get(id)!]!.color;
        tally.set(c, (tally.get(c) ?? 0) + 1);
      }
      z.color = [...tally.entries()].sort((a, b) => b[1] - a[1])[0]?.[0] ?? hexOf("carbon");
    }
  }

  // ---- legend ----
  const lg = o.legend;
  if (lg === true) {
    const used = new Set(spec.nodes.map((n) => n.color));
    spec.legend = PALETTE.filter((p) => used.has(p.hex)).map((p) => ({ color: p.hex, label: p.role }));
  } else if (Array.isArray(lg)) {
    for (const item of lg.slice(0, 8)) {
      const r: Obj = isObj(item) ? item : {};
      const color = resolveColor(first(r, ["color", "colour"]));
      const label = clip(cleanText(r.label), LIMITS.label, "legend label", warnings);
      if (color && label) spec.legend.push({ color, label });
    }
  }

  if (spec.nodes.length === 0) warnings.push("the diagram has no nodes");
  return { spec, warnings };
}

/**
 * Normalize a document: either one diagram spec or `{ title, subtitle?, diagrams: [{ id, heading, description, spec }] }`.
 * A single spec becomes a one-diagram document whose page title is the spec title.
 */
export function normalizeDoc(raw: unknown): { doc: SketchDoc; warnings: string[] } {
  const warnings: string[] = [];
  const o: Obj = isObj(raw) ? raw : {};
  if (!Array.isArray(o.diagrams)) {
    const { spec, warnings: w } = normalizeSpec(raw);
    return {
      doc: { title: spec.title, subtitle: spec.subtitle, diagrams: [{ id: "diagram", heading: "", description: "", spec }] },
      warnings: w,
    };
  }
  const diagrams: SketchDiagram[] = [];
  const used = new Set<string>();
  if (o.diagrams.length > LIMITS.diagrams) warnings.push(`only the first ${LIMITS.diagrams} of ${o.diagrams.length} diagrams are drawn`);
  o.diagrams.slice(0, LIMITS.diagrams).forEach((item, i) => {
    const d: Obj = isObj(item) ? item : {};
    const specRaw = isObj(d.spec) ? d.spec : isObj(d.diagram) ? d.diagram : d;
    const { spec, warnings: w } = normalizeSpec(specRaw);
    const heading = clip(cleanText(first(d, ["heading", "title", "name"])), LIMITS.title, "heading", warnings).replace(/\n+/g, " ") || spec.title;
    const id = uniqueId(sanitizeId(d.id ?? heading, `diagram-${i + 1}`), used);
    if (!spec.title) spec.title = heading;
    const description = clip(cleanText(first(d, ["description", "summary", "text", "body"])), LIMITS.description, "description", warnings);
    for (const m of w) warnings.push(`${id}: ${m}`);
    diagrams.push({ id, heading, description, spec });
  });
  if (diagrams.length === 0) warnings.push("the document has no diagrams");
  return {
    doc: {
      title: clip(cleanText(o.title), LIMITS.title, "title", warnings).replace(/\n+/g, " "),
      subtitle: clip(cleanText(first(o, ["subtitle", "description"])), LIMITS.title, "subtitle", warnings).replace(/\n+/g, " "),
      diagrams,
    },
    warnings,
  };
}
