// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_draft_popup.ts - P-WORLDS.KG4 (ADR-0710): the crafting table's draft window. A large panel
// INSIDE the Knowledge World's stage (inset 12.5% on every side): the target KG on the flat canvas with the draft laid
// over it (draft nodes and links in gold dashes), and a side panel to find, inspect, edit, delete, connect and add
// ideas, or ask the guide to refine the whole draft. The footer adds the draft to the KG (the panel fades out fast)
// or discards it. Every edit goes through kgw_draft_edit.ts, so the draft stays one the engine accepts.
//
// Esc: inside a field it leaves the field (focus goes to the side panel); otherwise the Knowledge World's Esc handler
// asks the crafting flow to close the window (craft.escape()). All text goes in escaped.

import type { KgDraft } from "../kgw_draft.ts";
import type { PersonalGraphData } from "./bridge.ts";
import { esc } from "./format.ts";
import { kindLabel, mountGraph, type GraphHandle } from "./graph.ts";
import { icon } from "./icons.ts";
import { rankNodes } from "./kg_search.ts";
import {
  addLink, addPage, connectionsOf, deletePage, DRAFT_KINDS, DRAFT_NODE_PREFIX, draftNodeId, draftPageOf, mergeForCanvas, removeLink, setPage, type DraftKind, type NodeConnection,
} from "./kgw_draft_edit.ts";

export interface DraftPopupDeps {
  host: HTMLElement;
  kgName: string;
  /** The target KG as it is (kbToGraphData). */
  base: PersonalGraphData;
  draft: KgDraft;
  refine(instruction: string): Promise<KgDraft | { error: string }>;
  /** null when the draft was added, else the error line. */
  commit(draft: KgDraft): Promise<string | null>;
  discard(): void;
  /** The guide's name in "Ask <name> to change the draft" (default "Mini Lucid"). */
  avatarName?: string;
  /** Every edit, with the edited draft (so the caller's copy stays current). */
  onChange?: (draft: KgDraft) => void;
  /** The X was pressed, or Esc reached the window: the caller closes it and carries on. */
  onClose?: () => void;
  /** The commit landed and the fade-out finished; the window is gone. */
  onCommitted?: () => void;
}

export interface DraftPopup {
  update(draft: KgDraft): void;
  close(): void;
  probe(): { draftNodes: number; draftLinks: number; selected: string | null; relating: boolean };
}

/** How long the window takes to fade out after a commit. */
export const DRAFT_FADE_MS = 200;
const RESULTS_MAX = 8;
const CONNECTIONS_MAX = 40;
const KIND_NAME: Record<DraftKind, string> = { summary: "Summary", concept: "Concept", entity: "Person, group or product" };
const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

function kindOptions(cur: DraftKind): string {
  return DRAFT_KINDS.map((k) => `<option value="${k}"${k === cur ? " selected" : ""}>${esc(KIND_NAME[k])}</option>`).join("");
}

function asKind(v: string): DraftKind {
  return DRAFT_KINDS.find((k) => k === v) ?? "concept";
}

export function openDraftPopup(d: DraftPopupDeps): DraftPopup {
  const avatar = d.avatarName?.trim() || "Mini Lucid";
  const returnTo = document.activeElement instanceof HTMLElement ? document.activeElement : null;
  let draft = d.draft;
  let merged = mergeForCanvas(d.base, draft);
  const existingIds = new Set(d.base.nodes.map((n) => n.id));
  let selected: string | null = null;
  let relating = false;
  let busy: "refine" | "commit" | null = null;
  let closed = false;
  /** The connections listed in the inspector, in order (the x buttons point into it). */
  let shownConns: NodeConnection[] = [];

  const panel = document.createElement("section");
  panel.className = "kgw-draft";
  panel.setAttribute("role", "dialog");
  panel.setAttribute("aria-modal", "true");
  panel.setAttribute("aria-label", `Draft for ${d.kgName}`);
  panel.innerHTML = `
    <header class="kgw-draft-h">
      <b class="kgw-draft-title" title="${esc(`Draft for ${d.kgName}`)}">${esc(`Draft for ${d.kgName}`)}</b>
      <span class="kgw-draft-counts"><span class="viz-chip" data-draft-np></span><span class="viz-chip" data-draft-nl></span></span>
      <button type="button" class="viz-panel-btn" data-draft-close aria-label="Close the draft">${icon("close", 12)}</button>
    </header>
    <div class="kgw-draft-body">
      <div class="kgw-draft-canvas" data-draft-canvas></div>
      <aside class="kgw-draft-side" data-draft-side tabindex="-1" aria-label="Draft tools">
        <div class="kgw-draft-sec">
          <label class="kgw-draft-field"><span>Find</span><input type="search" class="kgw-draft-in" data-draft-find placeholder="Find an idea" autocomplete="off"></label>
          <div class="kgw-draft-hits" data-draft-hits></div>
        </div>
        <div class="kgw-draft-sec" data-draft-node></div>
        <div class="kgw-draft-sec">
          <div class="kgw-draft-row">
            <button type="button" class="btn-mini" data-draft-connect aria-pressed="false">${icon("link", 12)}<span>Connect</span></button>
          </div>
          <p class="kgw-draft-note" data-draft-cnote hidden></p>
        </div>
        <details class="kgw-draft-sec kgw-draft-add">
          <summary><span>Add idea</span></summary>
          <label class="kgw-draft-field"><span>Title</span><input type="text" class="kgw-draft-in" data-draft-add-title maxlength="200"></label>
          <label class="kgw-draft-field"><span>Kind</span><select class="kgw-draft-in" data-draft-add-kind>${kindOptions("concept")}</select></label>
          <label class="kgw-draft-field"><span>Text</span><textarea class="kgw-draft-in" rows="3" data-draft-add-body></textarea></label>
          <p class="kgw-draft-note" data-draft-anote hidden></p>
          <div class="kgw-draft-row"><button type="button" class="btn-mini ok" data-draft-add>${icon("plus", 12)}<span>Add idea</span></button></div>
        </details>
        <div class="kgw-draft-sec">
          <label class="kgw-draft-field"><span title="${esc(`Ask ${avatar} to change the draft`)}">${esc(`Ask ${avatar} to change the draft`)}</span><textarea class="kgw-draft-in" rows="3" data-draft-refine placeholder="For example: add an idea about costs"></textarea></label>
          <div class="kgw-draft-row">
            <button type="button" class="btn-mini" data-draft-ask>${icon("sparkle", 12)}<span>Ask</span></button>
            <span class="kgw-draft-spin" data-draft-spin aria-hidden="true" hidden></span>
          </div>
          <p class="kgw-draft-note" data-draft-rnote role="status" hidden></p>
        </div>
      </aside>
    </div>
    <footer class="kgw-draft-f">
      <p class="kgw-draft-err" data-draft-err role="alert" hidden></p>
      <button type="button" class="btn-mini" data-draft-discard>Discard</button>
      <button type="button" class="btn-mini ok primary" data-draft-commit></button>
    </footer>`;
  d.host.appendChild(panel);

  const $ = <T extends HTMLElement = HTMLElement>(sel: string): T => panel.querySelector<T>(sel)!;
  const canvasHost = $("[data-draft-canvas]");
  const nodeSec = $("[data-draft-node]");

  function note(sel: string, text: string): void {
    const p = $(sel);
    p.textContent = text;
    p.hidden = !text;
  }

  function paintCounts(): void {
    const n = draft.pages.length;
    $("[data-draft-np]").textContent = plural(n, "new idea", "new ideas");
    $("[data-draft-nl]").textContent = plural(draft.links.length, "new connection", "new connections");
    const commitBtn = $<HTMLButtonElement>("[data-draft-commit]");
    const label = `Add ${plural(n, "idea", "ideas")} to ${d.kgName}`;
    commitBtn.textContent = label;
    commitBtn.title = label;
    commitBtn.disabled = busy !== null || n === 0;
  }

  /** Disable every control while a refine or a commit runs (the X stays live). */
  function lock(): void {
    for (const el of panel.querySelectorAll<HTMLButtonElement | HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>(".kgw-draft-side button, .kgw-draft-side input, .kgw-draft-side textarea, .kgw-draft-side select, .kgw-draft-f button")) {
      el.disabled = busy !== null;
    }
    $("[data-draft-spin]").hidden = busy !== "refine";
    panel.classList.toggle("busy", busy !== null);
    paintCounts();
  }

  function nameOf(id: string): string {
    return merged.data.nodes.find((n) => n.id === id)?.name ?? id;
  }

  function paintNode(): void {
    const id = selected;
    const node = id ? merged.data.nodes.find((n) => n.id === id) : undefined;
    if (!id || !node) {
      nodeSec.innerHTML = `<p class="kgw-draft-hint">Pick an idea on the canvas to see it here. New ideas have a gold dashed ring.</p>`;
      return;
    }
    const page = draftPageOf(draft, id);
    const conns = connectionsOf(d.base, draft, id);
    const shown = conns.slice(0, CONNECTIONS_MAX);
    const links = shown.length
      ? `<ul class="kgw-draft-links">${shown.map((c, i) => `<li class="${c.draft ? "draft" : ""}">
          <span class="kgw-draft-link-n" title="${esc(nameOf(c.otherId))}">${esc(nameOf(c.otherId))}</span>
          <span class="kgw-draft-link-r" title="${esc(c.relation)}">${esc(c.relation)}</span>
          ${c.draft ? `<button type="button" class="viz-panel-btn" data-draft-unlink="${i}" aria-label="${esc(`Remove the connection to ${nameOf(c.otherId)}`)}">${icon("close", 10)}</button>` : ""}
        </li>`).join("")}</ul>${conns.length > shown.length ? `<p class="kgw-draft-hint">And ${conns.length - shown.length} more.</p>` : ""}`
      : `<p class="kgw-draft-hint">No connections yet. Use Connect to draw one.</p>`;
    const head = page
      ? `<span class="kgw-draft-tag">New idea</span>
         <label class="kgw-draft-field"><span>Title</span><input type="text" class="kgw-draft-in" data-draft-title maxlength="200" value="${esc(page.title)}"></label>
         <label class="kgw-draft-field"><span>Kind</span><select class="kgw-draft-in" data-draft-kind>${kindOptions(page.kind)}</select></label>
         <label class="kgw-draft-field"><span>Text</span><textarea class="kgw-draft-in" rows="5" data-draft-body>${esc(page.body_md)}</textarea></label>
         <p class="kgw-draft-note" data-draft-pnote hidden></p>
         <div class="kgw-draft-row"><button type="button" class="btn-mini" data-draft-del>${icon("trash", 12)}<span>Delete idea</span></button></div>`
      : `<div class="kgw-draft-id"><b title="${esc(node.name)}">${esc(node.name)}</b><span title="${esc(kindLabel(node.kind))}">${esc(kindLabel(node.kind))}</span></div>
         <p class="kgw-draft-hint">${esc(`Already in ${d.kgName}.`)}</p>`;
    nodeSec.innerHTML = `${head}<b class="kgw-draft-sub">Connections</b>${links}`;
    shownConns = shown;
    if (busy) lock();
  }

  function paintHits(): void {
    const q = $<HTMLInputElement>("[data-draft-find]").value;
    const hits = rankNodes(merged.data.nodes, q, RESULTS_MAX);
    const box = $("[data-draft-hits]");
    box.innerHTML = !q.trim() ? "" : hits.length
      ? hits.map((h) => `<button type="button" class="kgw-draft-hit${merged.draftIds.has(h.id) ? " draft" : ""}" data-draft-hit="${esc(h.id)}" title="${esc(h.name)}"><span class="kgw-draft-hit-n">${esc(h.name)}</span><span class="kgw-draft-hit-k">${esc(merged.draftIds.has(h.id) ? "new" : kindLabel(h.kind))}</span></button>`).join("")
      : `<p class="kgw-draft-hint">No idea matches that.</p>`;
    graph.setSearch(q.trim() && hits.length ? new Set(hits.map((h) => h.id)) : null);
  }

  /** Take an edited draft: tell the caller, and repaint the canvas when its nodes or links changed. */
  function apply(next: KgDraft, canvas: boolean): void {
    draft = next;
    d.onChange?.(next);
    if (canvas) {
      merged = mergeForCanvas(d.base, draft);
      graph.update(merged.data);
      graph.setDraft(merged.draftIds);
    }
    paintCounts();
  }

  function onSelect(id: string | null): void {
    if (closed) return;
    selected = id;
    paintNode();
  }

  function onRelate(from: string, to: string): void {
    if (closed || busy) return;
    const r = addLink(draft, from, to, existingIds);
    if (!r.ok) { note("[data-draft-cnote]", r.error); return; }
    note("[data-draft-cnote]", `Connected ${nameOf(from)} to ${nameOf(to)}.`);
    apply(r.draft, true);
    paintNode();
  }

  const graph: GraphHandle = mountGraph(canvasHost, merged.data, onSelect, { onRelate });
  graph.setDraft(merged.draftIds);
  requestAnimationFrame(() => { if (!closed) graph.fit(); });

  function setRelating(on: boolean): void {
    relating = on;
    graph.setRelateMode(on);
    const b = $("[data-draft-connect]");
    b.setAttribute("aria-pressed", String(on));
    b.classList.toggle("on", on);
    note("[data-draft-cnote]", on ? "Drag from one idea to another to connect them. At least one of them must be a new idea." : "");
  }

  function addIdea(): void {
    const t = $<HTMLInputElement>("[data-draft-add-title]"), k = $<HTMLSelectElement>("[data-draft-add-kind]"), b = $<HTMLTextAreaElement>("[data-draft-add-body]");
    const r = addPage(draft, { title: t.value, kind: asKind(k.value), body: b.value });
    if (!r.ok) { note("[data-draft-anote]", r.error); return; }
    t.value = ""; b.value = "";
    note("[data-draft-anote]", "");
    apply(r.draft, true);
    graph.select(draftNodeId(r.slug));
  }

  function deleteSelected(): void {
    const page = selected ? draftPageOf(draft, selected) : null;
    if (!page) return;
    selected = null;
    graph.select(null);
    apply(deletePage(draft, page.slug), true);
    paintNode();
    paintHits();
  }

  async function ask(): Promise<void> {
    const box = $<HTMLTextAreaElement>("[data-draft-refine]");
    const instruction = box.value.trim();
    if (!instruction) { note("[data-draft-rnote]", "Say how the draft should change first."); return; }
    busy = "refine";
    note("[data-draft-rnote]", `${avatar} is reshaping the draft.`);
    lock();
    const r = await d.refine(instruction);
    if (closed) return;
    busy = null;
    lock();
    if ("error" in r) { note("[data-draft-rnote]", r.error); return; }
    box.value = "";
    note("[data-draft-rnote]", "");
    update(r);
  }

  async function commit(): Promise<void> {
    if (!draft.pages.length) return;
    busy = "commit";
    note("[data-draft-err]", "");
    lock();
    const err = await d.commit(draft);
    if (closed) return;
    if (err) { busy = null; lock(); note("[data-draft-err]", err); return; }
    panel.classList.add("kgw-draft-out");
    setTimeout(() => { close(); d.onCommitted?.(); }, DRAFT_FADE_MS);
  }

  function update(next: KgDraft): void {
    if (closed) return;
    apply(next, true);
    if (selected && selected.startsWith(DRAFT_NODE_PREFIX) && !draftPageOf(draft, selected)) { selected = null; graph.select(null); }
    paintNode();
    paintHits();
  }

  function close(): void {
    if (closed) return;
    closed = true;
    const hadFocus = panel.contains(document.activeElement);
    graph.destroy();
    panel.remove();
    if (hadFocus && returnTo?.isConnected) returnTo.focus({ preventScroll: true });
  }

  panel.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || closed) return;
    if (t.closest("[data-draft-close]")) { d.onClose?.(); return; }
    if (busy) return;
    const hit = t.closest<HTMLElement>("[data-draft-hit]");
    if (hit) { graph.select(hit.dataset.draftHit ?? null); return; }
    const unlink = t.closest<HTMLElement>("[data-draft-unlink]");
    if (unlink) {
      const c = shownConns[Number(unlink.dataset.draftUnlink)];
      if (c?.draft) { apply(removeLink(draft, c.from, c.to), true); paintNode(); }
      return;
    }
    if (t.closest("[data-draft-del]")) { deleteSelected(); return; }
    if (t.closest("[data-draft-connect]")) { setRelating(!relating); return; }
    if (t.closest("[data-draft-add]")) { addIdea(); return; }
    if (t.closest("[data-draft-ask]")) { void ask(); return; }
    if (t.closest("[data-draft-discard]")) { close(); d.discard(); return; }
    if (t.closest("[data-draft-commit]")) void commit();
  });

  panel.addEventListener("input", (e) => {
    const t = e.target;
    if (closed || busy) return;
    if (t instanceof HTMLInputElement && t.matches("[data-draft-find]")) { paintHits(); return; }
    if (t instanceof HTMLTextAreaElement && t.matches("[data-draft-body]")) {
      const page = selected ? draftPageOf(draft, selected) : null;
      if (!page) return;
      const r = setPage(draft, page.slug, { body_md: t.value });
      note("[data-draft-pnote]", r.ok ? "" : r.error);
      if (r.ok) apply(r.draft, false);
    }
  });

  panel.addEventListener("change", (e) => {
    const t = e.target;
    if (closed || busy) return;
    const page = selected ? draftPageOf(draft, selected) : null;
    if (!page) return;
    if (t instanceof HTMLInputElement && t.matches("[data-draft-title]")) {
      const r = setPage(draft, page.slug, { title: t.value });
      note("[data-draft-pnote]", r.ok ? "" : r.error);
      if (r.ok) { apply(r.draft, true); paintHits(); } else t.value = page.title;
      return;
    }
    if (t instanceof HTMLSelectElement && t.matches("[data-draft-kind]")) {
      const r = setPage(draft, page.slug, { kind: asKind(t.value) });
      if (r.ok) apply(r.draft, true);
    }
  });

  panel.addEventListener("keydown", (e) => {
    const t = e.target;
    if (e.key === "Enter" && !e.isComposing && t instanceof HTMLInputElement && t.matches("[data-draft-add-title]")) { e.preventDefault(); addIdea(); return; }
    if (e.key === "Enter" && (e.ctrlKey || e.metaKey) && t instanceof HTMLTextAreaElement && t.matches("[data-draft-refine]")) { e.preventDefault(); if (!busy) void ask(); return; }
    if (e.key !== "Escape") return;
    e.preventDefault();
    e.stopPropagation();
    if (t instanceof HTMLElement && t.matches("input, textarea, select")) { $("[data-draft-side]").focus({ preventScroll: true }); return; }
    if (relating) { setRelating(false); return; }
    d.onClose?.();
  });

  paintCounts();
  paintNode();
  $("[data-draft-find]").focus({ preventScroll: true });

  return {
    update,
    close,
    probe: () => ({ draftNodes: draft.pages.length, draftLinks: draft.links.length, selected, relating }),
  };
}
