// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_groom_review.ts - P-WORLDS.KG11 (ADR-0716): the review of what a groom found, a world dialog on
// the frame dialog's shell (.kgw-frame, `data-review-*` hooks). Three sections, each shown only when it has rows:
// New connections ("A, relation, B" with why and where it came from), About you (statements with why and where) and
// New pages (title, summary, the pages it links to). Every row is a checkbox: connections and pages start checked,
// facts about the user start UNchecked (the user opts in to facts about themselves). Each section has All / None and a
// "2 of 5" count, the footer counts everything chosen, and a line says how many finds the scanner held back. Add the
// chosen ones hands the checked ids to deps.commit; a refusal shows in the footer, success closes and goes to onDone.
// Not now (and Esc) drops the lot. Every proposal text goes in through esc(). A commit already on its way keeps the
// dialog open (Esc waits), and a commit that lands after a close still reaches onDone (it was stored).

import type { KgwGroomProposals } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";

type Counts = { links: number; facts: number; pages: number };

export interface KgwGroomReview {
  close(): void;
  isOpen(): boolean;
  /** Esc: Not now (true); while the commit is on its way it waits (true); false when closed. */
  escape(): boolean;
  probe(): { open: boolean; selected: number; total: number };
}

type Section = "links" | "facts" | "pages";
const SECTIONS: readonly { id: Section; title: string; ic: string }[] = [
  { id: "links", title: "New connections", ic: "link" },
  { id: "facts", title: "About you", ic: "user" },
  { id: "pages", title: "New pages", ic: "report" },
];

const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

/** PURE: the ids checked when the review opens: every connection and page, no fact. */
export function defaultPicks(p: Pick<KgwGroomProposals, "links" | "pages">): Set<string> {
  return new Set([...p.links.map((l) => l.id), ...p.pages.map((g) => g.id)]);
}

/** PURE: the held-back line ("" when nothing was held back). */
export function withheldLine(n: number): string {
  if (n <= 0) return "";
  return n === 1 ? "1 find was held back by the scanner." : `${n} finds were held back by the scanner.`;
}

export function openGroomReview(
  d: { stage: HTMLElement; commit(accept: string[]): Promise<Counts | { error: string }>; onDone(r: Counts): void },
  p: KgwGroomProposals,
): KgwGroomReview {
  const ids: Record<Section, string[]> = {
    links: p.links.map((l) => l.id),
    facts: p.facts.map((f) => f.id),
    pages: p.pages.map((g) => g.id),
  };
  const total = ids.links.length + ids.facts.length + ids.pages.length;
  const picks = defaultPicks(p);
  let busy = false;
  /** Page titles by id, for a new page's links: the connections' ends and the new pages themselves. */
  const titles = new Map<string, string>();
  for (const l of p.links) { titles.set(l.from.id, l.from.title); titles.set(l.to.id, l.to.title); }
  for (const g of p.pages) titles.set(g.id, g.title);

  const me = document.createElement("section");
  me.className = "kgw-frame kgw-review";
  me.tabIndex = -1;
  me.dataset.review = p.jobId;
  me.setAttribute("role", "dialog");
  me.setAttribute("aria-modal", "true");
  me.setAttribute("aria-label", "What Lucid found");
  const where = `${p.kgName}, from ${p.source}`;
  const held = withheldLine(p.withheld);

  function cite(c: string): string {
    const t = `From ${c}`;
    return `<span class="kgw-review-cite" title="${esc(t)}">${esc(t)}</span>`;
  }

  function row(id: string, main: string, mainTitle: string, rest: string): string {
    return `<li class="kgw-review-row">
        <label class="kgw-review-opt">
          <input type="checkbox" data-review-pick="${esc(id)}"${picks.has(id) ? " checked" : ""}>
          <span class="kgw-review-text">
            <span class="kgw-review-main" title="${esc(mainTitle)}">${main}</span>
            ${rest}
          </span>
        </label>
      </li>`;
  }

  function rowsHtml(s: Section): string {
    if (s === "links") {
      return p.links.map((l) => row(l.id,
        `<b>${esc(l.from.title)}</b>, ${esc(l.relation)}, <b>${esc(l.to.title)}</b>`,
        `${l.from.title}, ${l.relation}, ${l.to.title}`,
        `<span class="kgw-review-why">${esc(l.why)}</span>${cite(l.cite)}`)).join("");
    }
    if (s === "facts") {
      return p.facts.map((f) => row(f.id, esc(f.statement), f.statement,
        `<span class="kgw-review-why">${esc(f.why)}</span>${cite(f.cite)}`)).join("");
    }
    return p.pages.map((g) => {
      const named = g.links.map((id) => titles.get(id)).filter((t): t is string => !!t);
      const linkText = g.links.length
        ? `Links to ${named.length === g.links.length ? named.join(", ") : plural(g.links.length, "page", "pages")}`
        : "Links to no page yet";
      return row(g.id, `<b>${esc(g.title)}</b>`, g.title,
        `<span class="kgw-review-sum">${esc(g.summary)}</span>
         <span class="kgw-review-why">${esc(g.why)}</span>
         <span class="kgw-review-links" title="${esc(linkText)}">${esc(linkText)}</span>${cite(g.cite)}`);
    }).join("");
  }

  const sectionsHtml = SECTIONS.filter((s) => ids[s.id].length).map((s) => `
      <section class="kgw-review-sec" data-review-sec="${s.id}">
        <header class="kgw-review-sec-h">
          <span class="kgw-review-sec-ic" aria-hidden="true">${icon(s.ic, 14)}</span>
          <b class="kgw-review-sec-title" title="${esc(s.title)}">${esc(s.title)}</b>
          <span class="kgw-review-sec-n" data-review-n="${s.id}"></span>
          <button type="button" class="btn-mini" data-review-all="${s.id}"><span>All</span></button>
          <button type="button" class="btn-mini" data-review-none="${s.id}"><span>None</span></button>
        </header>
        ${s.id === "facts" ? `<p class="kgw-frame-hint">Facts about you stay unchecked until you pick them. Only the ones you check go into your personal graph.</p>` : ""}
        <ul class="kgw-review-list">${rowsHtml(s.id)}</ul>
      </section>`).join("");

  me.innerHTML = `
    <header class="kgw-frame-h">
      <span class="kgw-review-ic" aria-hidden="true">${icon("sparkle", 16)}</span>
      <b class="kgw-frame-title" title="What Lucid found">What Lucid found</b>
      <span class="kgw-frame-ratio" title="${esc(where)}">${esc(where)}</span>
      <button type="button" class="viz-panel-btn" data-review-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
    </header>
    <div class="kgw-frame-body kgw-review-body">
      ${total ? `<p class="kgw-frame-hint">Check what should go into your knowledge. Nothing is added until you press Add the chosen ones.</p>` : `<p class="kgw-review-empty">Lucid found nothing new this time.</p>`}
      ${held ? `<p class="kgw-review-held" data-review-held>${esc(held)}</p>` : ""}
      ${sectionsHtml}
    </div>
    <footer class="kgw-frame-f">
      <span class="kgw-frame-spin" data-review-spin hidden></span>
      <p class="kgw-frame-err" data-review-err role="alert" hidden></p>
      <span class="kgw-review-count" data-review-count></span>
      <span class="kgw-frame-acts">
        <button type="button" class="btn-mini" data-review-later><span>${total ? "Not now" : "Close"}</span></button>
        ${total ? `<button type="button" class="btn-mini ok primary" data-review-add>${icon("check", 12)}<span>Add the chosen ones</span></button>` : ""}
      </span>
    </footer>`;

  const q = <T extends HTMLElement>(sel: string): T | null => me.querySelector<T>(sel);

  function err(text: string): void {
    const e = q("[data-review-err]");
    if (e) { e.textContent = text; e.title = text; e.hidden = !text; }
  }

  function counts(): void {
    for (const s of SECTIONS) {
      const n = q(`[data-review-n="${s.id}"]`);
      if (n) n.textContent = `${ids[s.id].filter((id) => picks.has(id)).length} of ${ids[s.id].length}`;
    }
    const c = q("[data-review-count]");
    if (c) c.textContent = total ? `${picks.size} of ${total} chosen` : "";
    const add = q<HTMLButtonElement>("[data-review-add]");
    if (add) add.disabled = busy || picks.size === 0;
  }

  function setBusy(on: boolean): void {
    busy = on;
    me.classList.toggle("busy", on);
    const spin = q("[data-review-spin]");
    if (spin) spin.hidden = !on;
    const later = q<HTMLButtonElement>("[data-review-later]");
    if (later) later.disabled = on;
    if (on) err("");
    counts();
  }

  function setSection(s: Section, on: boolean): void {
    for (const id of ids[s]) { if (on) picks.add(id); else picks.delete(id); }
    for (const box of me.querySelectorAll<HTMLInputElement>(`[data-review-sec="${s}"] [data-review-pick]`)) box.checked = on;
    err("");
    counts();
  }

  async function add(): Promise<void> {
    if (busy || picks.size === 0) return;
    setBusy(true);
    const r = await d.commit([...picks]).catch(() => ({ error: "The engine did not answer. Try again in a moment." }));
    if ("error" in r) {
      if (!me.isConnected) return;
      setBusy(false);
      err(r.error);
      return;
    }
    close();
    d.onDone(r);
  }

  function close(): void {
    me.remove();
  }

  me.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || busy) return;
    if (t.closest("[data-review-close], [data-review-later]")) { close(); return; }
    if (t.closest("[data-review-add]")) { void add(); return; }
    const all = t.closest<HTMLElement>("[data-review-all]")?.dataset.reviewAll;
    if (all === "links" || all === "facts" || all === "pages") { setSection(all, true); return; }
    const none = t.closest<HTMLElement>("[data-review-none]")?.dataset.reviewNone;
    if (none === "links" || none === "facts" || none === "pages") setSection(none, false);
  });
  me.addEventListener("change", (e) => {
    const t = e.target;
    if (!(t instanceof HTMLInputElement) || !t.matches("[data-review-pick]")) return;
    const id = t.dataset.reviewPick ?? "";
    if (t.checked) picks.add(id); else picks.delete(id);
    err("");
    counts();
  });
  // keys pressed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
  me.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });

  counts();
  d.stage.appendChild(me);
  (q<HTMLElement>("[data-review-add]") ?? q<HTMLElement>("[data-review-later]"))?.focus({ preventScroll: true });

  return {
    close,
    isOpen: () => me.isConnected,
    escape() {
      if (!me.isConnected) return false;
      if (!busy) close();
      return true;
    },
    probe: () => ({ open: me.isConnected, selected: picks.size, total }),
  };
}
