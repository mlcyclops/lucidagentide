// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_groom_hud.ts - P-WORLDS.KG11 (ADR-0716): the grooming HUD. A small pill at the stage's top left
// (clear of the header, the fishing panel at the bottom center, the guide at the lower left and the ingest HUD at the
// lower right) while a groom runs: the forged item's little drawing, one line ("Grooming: 12 of 40 documents, 7 finds,
// about 2 min left"), a thin bar and Cancel (`data-groom-*` hooks). It follows the ingest HUD's pattern: it polls
// every GROOM_POLL_MS while the user keeps playing (fishing, climbing, dialogs open or not), every answer checks a
// generation so a detached HUD drops late answers, and the job's end goes to onEnd: done and cancelled remove the pill
// (the owner shows the reveal or nothing), failed keeps it with the error and Close. LOST_AFTER polls in a row without
// an answer show "Lost the grooming job" and stop; onEnd then gets the last view seen (or an empty one) marked failed
// with that error, so the owner can let go of the job too.

import type { KgwGroomStatusView } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import type { KgwForged } from "./kgw_groom_offer.ts";

export const GROOM_POLL_MS = 1500;
/** Polls in a row without an answer before the job counts as gone. */
const LOST_AFTER = 3;
export const GROOM_LOST = "Lost the grooming job";

export interface KgwGroomHud {
  /** Show the pill for `jobId` and poll it to its end. `item` (null: a job picked up again after a reopen) gives the
   *  pill its little drawing. A second watch replaces the first. */
  watch(jobId: string, item: KgwForged | null): void;
  /** Stop polling and remove the pill. The job itself keeps running. */
  detach(): void;
  probe(): { jobId: string | null; state: string | null; docs: number; total: number };
}

/** PURE: the time left in words ("" when not known). */
export function groomEta(etaSec: number | null): string {
  if (etaSec === null || !Number.isFinite(etaSec) || etaSec <= 0) return "";
  if (etaSec < 60) return "less than a minute left";
  const min = Math.round(etaSec / 60);
  if (min < 90) return `about ${min} min left`;
  return `about ${Math.round(min / 60)} h left`;
}

/** PURE: the pill's line ("Grooming: 12 of 40 documents, 7 finds, about 2 min left"). */
export function groomLine(v: Pick<KgwGroomStatusView, "phase" | "docs" | "total" | "found" | "etaSec"> | null): string {
  if (!v) return "Grooming: starting";
  const finds = v.found.links + v.found.facts + v.found.pages;
  const findText = `${finds} find${finds === 1 ? "" : "s"}`;
  if (v.total <= 0) return v.phase === "reading" ? "Grooming: opening the source" : `Grooming: ${findText}`;
  if (v.phase === "screening") return `Grooming: checking ${findText}`;
  const eta = groomEta(v.etaSec);
  return `Grooming: ${v.docs} of ${v.total} document${v.total === 1 ? "" : "s"}, ${findText}${eta ? `, ${eta}` : ""}`;
}

interface Watched {
  jobId: string;
  item: KgwForged | null;
  view: KgwGroomStatusView | null;
  misses: number;
  stopping: boolean;
  error: string | null;
}

export function createGroomHud(d: {
  stage: HTMLElement;
  poll(jobId: string): Promise<KgwGroomStatusView | null>;
  cancel(jobId: string): Promise<unknown>;
  onEnd(v: KgwGroomStatusView): void;
}): KgwGroomHud {
  let el: HTMLElement | null = null;
  let cur: Watched | null = null;
  let timer = 0;
  let gen = 0;

  function halt(): void {
    gen++;
    if (timer) { window.clearTimeout(timer); timer = 0; }
  }

  const q = (sel: string): HTMLElement | null => el?.querySelector<HTMLElement>(sel) ?? null;

  function mount(item: KgwForged | null): HTMLElement {
    if (el?.isConnected) return el;
    const pill = document.createElement("section");
    pill.className = "kgw-groom-hud";
    pill.dataset.groomHud = "";
    pill.setAttribute("role", "region");
    pill.setAttribute("aria-label", "Grooming your knowledge");
    pill.innerHTML = `
      <div class="kgw-groom-hud-row">
        <span class="kgw-groom-hud-pic" aria-hidden="true">${item ? item.svg : icon("sparkle", 14)}</span>
        <span class="kgw-groom-hud-text" data-groom-text aria-live="polite"></span>
        <span class="kgw-groom-hud-acts" data-groom-acts></span>
      </div>
      <div class="kgw-groom-hud-bar" role="progressbar" aria-label="Grooming progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0"><i data-groom-fill></i></div>`;
    pill.addEventListener("click", onClick);
    // keys pressed on its buttons stay with it (the world walks on letters); Esc goes on to the world
    pill.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
    d.stage.appendChild(pill);
    el = pill;
    return pill;
  }

  function paint(): void {
    const c = cur;
    if (!c) return;
    const pill = mount(c.item);
    const v = c.view;
    pill.classList.toggle("failed", c.error !== null);
    pill.dataset.groomState = c.error !== null ? "failed" : v?.state ?? "running";
    const pct = v && v.total > 0 ? Math.min(100, Math.round((v.docs / v.total) * 100)) : 0;
    const fill = q("[data-groom-fill]");
    if (fill) fill.style.width = `${pct}%`;
    q(".kgw-groom-hud-bar")?.setAttribute("aria-valuenow", String(pct));
    const line = c.error ?? groomLine(v);
    const text = q("[data-groom-text]");
    if (text) { text.textContent = line; text.title = line; }
    const acts = q("[data-groom-acts]");
    if (!acts) return;
    acts.innerHTML = c.error !== null
      ? `<button type="button" class="btn-mini" data-groom-close><span>Close</span></button>`
      : `<button type="button" class="btn-mini" data-groom-cancel${c.stopping ? " disabled" : ""}><span>${esc(c.stopping ? "Stopping" : "Cancel")}</span></button>`;
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    const c = cur;
    if (!t || !c) return;
    if (t.closest("[data-groom-cancel]")) {
      if (c.stopping) return;
      c.stopping = true;
      paint();
      void d.cancel(c.jobId).catch(() => null);
      return;
    }
    if (t.closest("[data-groom-close]")) detach();
  }

  function end(c: Watched, v: KgwGroomStatusView): void {
    halt();
    if (v.state === "failed") c.error = v.error ? `Grooming stopped: ${v.error}` : "Grooming stopped with an error.";
    d.onEnd(v);
    if (cur !== c) return; // the owner watched something else from onEnd
    if (c.error !== null) { paint(); return; }
    detach();
  }

  async function poll(g: number): Promise<void> {
    timer = 0;
    const c = cur;
    if (!c || g !== gen) return;
    const v = await d.poll(c.jobId).catch(() => null);
    if (g !== gen || cur !== c) return;
    if (!v) {
      c.misses++;
      if (c.misses >= LOST_AFTER) {
        halt();
        c.error = GROOM_LOST;
        paint();
        const last: KgwGroomStatusView = c.view ?? {
          jobId: c.jobId, state: "failed", phase: "done", docs: 0, total: 0, found: { links: 0, facts: 0, pages: 0 },
          withheld: 0, startedAt: 0, etaSec: null, error: null,
        };
        d.onEnd({ ...last, jobId: c.jobId, state: "failed", error: GROOM_LOST });
        return;
      }
    } else {
      c.misses = 0;
      c.view = v;
      if (v.state !== "running") { paint(); end(c, v); return; }
    }
    paint();
    timer = window.setTimeout(() => void poll(g), GROOM_POLL_MS);
  }

  function detach(): void {
    halt();
    cur = null;
    el?.remove();
    el = null;
  }

  return {
    watch(jobId, item) {
      detach();
      cur = { jobId, item, view: null, misses: 0, stopping: false, error: null };
      paint();
      void poll(gen);
    },
    detach,
    probe() {
      const c = cur;
      if (!c) return { jobId: null, state: null, docs: 0, total: 0 };
      return {
        jobId: c.jobId,
        state: c.error !== null ? "failed" : c.view?.state ?? "running",
        docs: c.view?.docs ?? 0,
        total: c.view?.total ?? 0,
      };
    },
  };
}
