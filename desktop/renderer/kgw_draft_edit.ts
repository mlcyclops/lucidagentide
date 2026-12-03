// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_draft_edit.ts - P-WORLDS.KG4 (ADR-0710): the draft popup's editing rules, pure and DOM-free so
// they are unit-tested. Every edit returns a NEW KgDraft that the engine's parseClientDraft (desktop/kgw_draft.ts)
// accepts unchanged: slugs lower-kebab and unique, kinds summary/concept/entity, a title and a body on every page,
// links deduped (either direction), no self links, never two existing pages linked to each other, at most 24 pages
// and 100 links.
//
// Two id spaces meet here. The draft speaks in ENDPOINTS: a draft page's slug, or "page:<page_id>" for a page already
// in the target KG. The canvas speaks in GRAPH IDS: "draft:<slug>" for a draft page, the bare page id for an existing
// one. mergeForCanvas maps the first into the second; addLink maps back.

import type { DraftLink, DraftPage, KgDraft } from "../kgw_draft.ts";
import type { GraphEdge, GraphNode, PersonalGraphData } from "./bridge.ts";

export const DRAFT_PAGE_CAP = 24;
export const DRAFT_LINK_CAP = 100;
export const DRAFT_TITLE_MAX = 200;
export const DRAFT_BODY_MAX = 8000;
export const DRAFT_RELATION_MAX = 40;
export const DRAFT_SLUG_MAX = 64;
export const DRAFT_SLUG_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
/** The canvas id prefix of a draft page. */
export const DRAFT_NODE_PREFIX = "draft:";
/** The draft endpoint prefix of a page already in the target KG. */
export const EXISTING_PREFIX = "page:";

export type DraftKind = DraftPage["kind"];
export const DRAFT_KINDS: readonly DraftKind[] = ["summary", "concept", "entity"];

export type EditResult = { ok: true; draft: KgDraft } | { ok: false; error: string };

export const EDIT_NEEDS_TITLE = "An idea needs a title.";
export const EDIT_NEEDS_BODY = "An idea needs some text.";
export const EDIT_PAGE_CAP = `A draft holds at most ${DRAFT_PAGE_CAP} ideas.`;
export const EDIT_LINK_CAP = `A draft holds at most ${DRAFT_LINK_CAP} connections.`;
export const EDIT_SELF_LINK = "An idea cannot connect to itself.";
export const EDIT_EXISTING_PAIR = "Links between two existing ideas are not changed here.";
export const EDIT_DUPLICATE_LINK = "Those ideas are already connected.";
export const EDIT_UNKNOWN_NODE = "That idea is not in the draft or the graph.";
export const EDIT_NO_PAGE = "That idea is no longer in the draft.";

/** Lower-kebab a string; "" when nothing usable remains (the engine's rule, harness/kb/compiler.ts slugify). */
export function slugify(s: string): string {
  return s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, "").slice(0, DRAFT_SLUG_MAX);
}

/** The canvas id of a draft page. */
export function draftNodeId(slug: string): string {
  return `${DRAFT_NODE_PREFIX}${slug}`;
}

/** The canvas id for a draft link endpoint: "page:<id>" -> "<id>", "<slug>" -> "draft:<slug>". */
export function endpointToNodeId(endpoint: string): string {
  return endpoint.startsWith(EXISTING_PREFIX) ? endpoint.slice(EXISTING_PREFIX.length) : draftNodeId(endpoint);
}

/** The draft endpoint for a canvas id, or null when the id names neither a draft page nor an existing page. */
export function nodeIdToEndpoint(draft: KgDraft, nodeId: string, existingIds: ReadonlySet<string>): string | null {
  if (nodeId.startsWith(DRAFT_NODE_PREFIX)) {
    const slug = nodeId.slice(DRAFT_NODE_PREFIX.length);
    return draft.pages.some((p) => p.slug === slug) ? slug : null;
  }
  return existingIds.has(nodeId) ? `${EXISTING_PREFIX}${nodeId}` : null;
}

/** The draft page behind a canvas id, if it is one. */
export function draftPageOf(draft: KgDraft, nodeId: string): DraftPage | null {
  if (!nodeId.startsWith(DRAFT_NODE_PREFIX)) return null;
  const slug = nodeId.slice(DRAFT_NODE_PREFIX.length);
  return draft.pages.find((p) => p.slug === slug) ?? null;
}

const isExisting = (endpoint: string): boolean => endpoint.startsWith(EXISTING_PREFIX);
const oneLine = (s: string, max: number): string => s.replace(/\s+/g, " ").trim().slice(0, max);
const sameLink = (l: DraftLink, from: string, to: string): boolean => (l.from === from && l.to === to) || (l.from === to && l.to === from);

/** The target KG with the draft laid over it: draft pages become nodes "draft:<slug>" (their page kind, trust
 *  "untrusted"), draft links become edges in canvas ids. A link to an existing page the base does not hold is left
 *  out of the canvas (it stays in the draft). Node counts include the draft links, so linked ideas grow. */
export function mergeForCanvas(base: PersonalGraphData, draft: KgDraft): { data: PersonalGraphData; draftIds: Set<string> } {
  const degree = new Map<string, number>();
  const edges: GraphEdge[] = [];
  const baseIds = new Set(base.nodes.map((n) => n.id));
  const draftIds = new Set(draft.pages.map((p) => draftNodeId(p.slug)));
  for (const l of draft.links) {
    const from = endpointToNodeId(l.from), to = endpointToNodeId(l.to);
    if (!(baseIds.has(from) || draftIds.has(from)) || !(baseIds.has(to) || draftIds.has(to))) continue;
    edges.push({ from, to, relation: l.relation });
    degree.set(from, (degree.get(from) ?? 0) + 1);
    degree.set(to, (degree.get(to) ?? 0) + 1);
  }
  const nodes: GraphNode[] = base.nodes.map((n) => ({ ...n, count: n.count + (degree.get(n.id) ?? 0) }));
  for (const p of draft.pages) {
    const id = draftNodeId(p.slug);
    nodes.push({ id, name: p.title, kind: p.kind, trust: "untrusted", count: degree.get(id) ?? 0 });
  }
  return { data: { nodes, edges: [...base.edges, ...edges], facts: base.facts }, draftIds };
}

/** A slug for `title` that is not in `taken`: the kebab title ("idea" when it has no letters or digits), then "-2",
 *  "-3"... trimmed so the whole slug stays within 64 characters. */
export function uniqueSlug(title: string, taken: ReadonlySet<string>): string {
  const root = slugify(title) || "idea";
  if (!taken.has(root)) return root;
  for (let n = 2; ; n++) {
    const tail = `-${n}`;
    const head = root.slice(0, DRAFT_SLUG_MAX - tail.length).replace(/-+$/g, "") || "idea";
    const slug = `${head}${tail}`;
    if (!taken.has(slug)) return slug;
  }
}

/** Add a new draft page. The title is required; an empty body takes the title (the engine stores no empty page). */
export function addPage(draft: KgDraft, input: { title: string; kind: DraftKind; body: string }): { ok: true; draft: KgDraft; slug: string } | { ok: false; error: string } {
  const title = oneLine(input.title, DRAFT_TITLE_MAX);
  if (!title) return { ok: false, error: EDIT_NEEDS_TITLE };
  if (draft.pages.length >= DRAFT_PAGE_CAP) return { ok: false, error: EDIT_PAGE_CAP };
  const body = input.body.trim() ? input.body.slice(0, DRAFT_BODY_MAX) : title;
  const kind: DraftKind = DRAFT_KINDS.includes(input.kind) ? input.kind : "concept";
  const slug = uniqueSlug(title, new Set([...draft.pages.map((p) => p.slug), ...draft.withheld]));
  return { ok: true, slug, draft: { ...draft, pages: [...draft.pages, { slug, kind, title, body_md: body }] } };
}

/** Remove a draft page and every link that touches it. Unknown slugs leave the draft as it is. */
export function deletePage(draft: KgDraft, slug: string): KgDraft {
  if (!draft.pages.some((p) => p.slug === slug)) return draft;
  return { ...draft, pages: draft.pages.filter((p) => p.slug !== slug), links: draft.links.filter((l) => l.from !== slug && l.to !== slug) };
}

/** Change a draft page's title, kind or body. The slug stays put (links and the selection follow it). */
export function setPage(draft: KgDraft, slug: string, patch: { title?: string; kind?: DraftKind; body_md?: string }): EditResult {
  const at = draft.pages.findIndex((p) => p.slug === slug);
  const cur = draft.pages[at];
  if (!cur) return { ok: false, error: EDIT_NO_PAGE };
  const next: DraftPage = { ...cur };
  if (patch.title !== undefined) {
    const title = oneLine(patch.title, DRAFT_TITLE_MAX);
    if (!title) return { ok: false, error: EDIT_NEEDS_TITLE };
    next.title = title;
  }
  if (patch.kind !== undefined && DRAFT_KINDS.includes(patch.kind)) next.kind = patch.kind;
  if (patch.body_md !== undefined) {
    if (!patch.body_md.trim()) return { ok: false, error: EDIT_NEEDS_BODY };
    next.body_md = patch.body_md.slice(0, DRAFT_BODY_MAX);
  }
  const pages = draft.pages.slice();
  pages[at] = next;
  return { ok: true, draft: { ...draft, pages } };
}

/** Connect two canvas nodes. At least one end must be a draft page; self links, repeats (either direction) and links
 *  past the cap are refused with a line for the user. */
export function addLink(draft: KgDraft, fromGraphId: string, toGraphId: string, existingIds: ReadonlySet<string>, relation = "related"): EditResult {
  const from = nodeIdToEndpoint(draft, fromGraphId, existingIds);
  const to = nodeIdToEndpoint(draft, toGraphId, existingIds);
  if (!from || !to) return { ok: false, error: EDIT_UNKNOWN_NODE };
  if (from === to) return { ok: false, error: EDIT_SELF_LINK };
  if (isExisting(from) && isExisting(to)) return { ok: false, error: EDIT_EXISTING_PAIR };
  if (draft.links.some((l) => sameLink(l, from, to))) return { ok: false, error: EDIT_DUPLICATE_LINK };
  if (draft.links.length >= DRAFT_LINK_CAP) return { ok: false, error: EDIT_LINK_CAP };
  const rel = oneLine(relation, DRAFT_RELATION_MAX) || "related";
  return { ok: true, draft: { ...draft, links: [...draft.links, { from, to, relation: rel }] } };
}

/** Remove the draft link between two ENDPOINTS (either direction). */
export function removeLink(draft: KgDraft, from: string, to: string): KgDraft {
  const links = draft.links.filter((l) => !sameLink(l, from, to));
  return links.length === draft.links.length ? draft : { ...draft, links };
}

/** A draft brought back inside the rules: pages past the cap, bad slugs and repeats dropped; links to missing pages,
 *  self links, existing-to-existing links, repeats (either direction) and links past the cap dropped. */
export function applyCaps(draft: KgDraft, existingIds: ReadonlySet<string>): KgDraft {
  const pages: DraftPage[] = [];
  const slugs = new Set<string>();
  for (const p of draft.pages) {
    if (pages.length >= DRAFT_PAGE_CAP) break;
    if (!DRAFT_SLUG_RE.test(p.slug) || slugs.has(p.slug)) continue;
    slugs.add(p.slug);
    pages.push(p);
  }
  const ok = (e: string): boolean => (isExisting(e) ? existingIds.has(e.slice(EXISTING_PREFIX.length)) : slugs.has(e));
  const links: DraftLink[] = [];
  for (const l of draft.links) {
    if (links.length >= DRAFT_LINK_CAP) break;
    if (!ok(l.from) || !ok(l.to) || l.from === l.to) continue;
    if (isExisting(l.from) && isExisting(l.to)) continue;
    if (links.some((k) => sameLink(k, l.from, l.to))) continue;
    links.push(l);
  }
  return { ...draft, pages, links };
}

/** One connection of a canvas node, for the inspector. `draft` links can be removed (by their endpoints). */
export interface NodeConnection { otherId: string; relation: string; draft: boolean; from: string; to: string }

/** The connections of a canvas node: the draft's links (removable) first, then the base graph's own edges. */
export function connectionsOf(base: PersonalGraphData, draft: KgDraft, nodeId: string): NodeConnection[] {
  const out: NodeConnection[] = [];
  for (const l of draft.links) {
    const a = endpointToNodeId(l.from), b = endpointToNodeId(l.to);
    if (a === nodeId) out.push({ otherId: b, relation: l.relation, draft: true, from: l.from, to: l.to });
    else if (b === nodeId) out.push({ otherId: a, relation: l.relation, draft: true, from: l.from, to: l.to });
  }
  for (const e of base.edges) {
    if (e.from === nodeId) out.push({ otherId: e.to, relation: e.relation, draft: false, from: e.from, to: e.to });
    else if (e.to === nodeId) out.push({ otherId: e.from, relation: e.relation, draft: false, from: e.from, to: e.to });
  }
  return out;
}
