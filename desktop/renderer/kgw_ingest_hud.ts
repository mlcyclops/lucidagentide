// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_ingest_hud.ts - P-WORLDS.KG8 (ADR-0714): the Knowledge World's ingest HUD. A compact pill at the
// stage's lower right (the guide card sits lower left) while a chat history import runs: the source, a bar of documents
// read out of all of them, the time left from the rate so far (only once 3 documents are in), and Cancel. It polls the
// batch job every HUD_POLL_MS while the user keeps playing, whether or not the workbench guide is open, and stops on
// the job's end: done and cancelled hide it, failed keeps it with the error and Try again (when the owner can start the
// same import again). Every poll answer checks a generation so a stopped HUD drops late answers.
//
// The owner learns of the end through onEnd (null: the job vanished, for example the engine restarted); a string it
// returns is shown as the failure line instead of hiding the pill (a "done" import that read nothing).

import { bridge, type KbIngestJobView } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";

export const HUD_POLL_MS = 1500;
/** Polls in a row without an answer before the job counts as gone. */
const LOST_AFTER = 3;
/** Documents read before the HUD guesses the time left. */
export const ETA_AFTER_DOCS = 3;

/** PURE: the time left from the rate so far, in words ("" until ETA_AFTER_DOCS documents are in, or when the end is
 *  unknown). Server times on both sides, so the renderer's clock does not skew it. */
export function etaText(j: Pick<KbIngestJobView, "documents" | "totalDocuments" | "startedAt" | "updatedAt">): string {
  if (j.documents < ETA_AFTER_DOCS || j.totalDocuments <= j.documents) return "";
  const perDoc = Math.max(0, j.updatedAt - j.startedAt) / j.documents;
  const left = perDoc * (j.totalDocuments - j.documents);
  if (left < 60_000) return "less than a minute left";
  const min = Math.round(left / 60_000);
  if (min < 90) return `about ${min} minute${min === 1 ? "" : "s"} left`;
  const hours = Math.round(min / 60);
  return `about ${hours} hours left`;
}

/** PURE: the HUD's progress line ("12 of 340 chats read, about 6 minutes left"). */
export function progressText(j: Pick<KbIngestJobView, "documents" | "totalDocuments" | "startedAt" | "updatedAt">): string {
  if (j.totalDocuments <= 0) return "Opening the export";
  const eta = etaText(j);
  return `${j.documents} of ${j.totalDocuments} chats read${eta ? `, ${eta}` : ""}`;
}

export interface KgwIngestHudProbe {
  jobId: string;
  state: KbIngestJobView["state"];
  documents: number;
  total: number;
  error: string | null;
}

export interface KgwIngestHud {
  /** Show the pill for `jobId` and poll it to its end. `label` names the source (ChatGPT, or the graph's name);
   *  `retry` (null: none) starts the same import again from the failure line. */
  watch(jobId: string, label: string, retry: (() => void) | null): void;
  /** Show a failure line without a job (a Try again whose start was refused). */
  failed(label: string, message: string, retry: (() => void) | null): void;
  /** Stop polling and remove the pill. The job itself keeps running. */
  stop(): void;
  /** null when no pill shows. */
  probe(): KgwIngestHudProbe | null;
}

interface Watched {
  jobId: string;
  label: string;
  retry: (() => void) | null;
  view: KbIngestJobView | null;
  misses: number;
  stopping: boolean;
  error: string | null;
}

export function createIngestHud(o: { stage: HTMLElement; onEnd(job: KbIngestJobView | null, jobId: string): string | void }): KgwIngestHud {
  let el: HTMLElement | null = null;
  let cur: Watched | null = null;
  let timer = 0;
  let gen = 0;

  function halt(): void {
    gen++;
    if (timer) { window.clearTimeout(timer); timer = 0; }
  }

  function mount(): HTMLElement {
    if (el?.isConnected) return el;
    const pill = document.createElement("section");
    pill.className = "import-pill kgw-hud";
    pill.setAttribute("role", "region");
    pill.setAttribute("aria-label", "Chat history import");
    pill.innerHTML = `
      <div class="import-pill-head">${icon("download", 13)}<b>Bringing in your chats</b><span class="import-pill-vendor" data-hud-vendor></span></div>
      <div class="import-pill-bar" role="progressbar" aria-label="Import progress" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0"><div class="import-pill-fill" data-hud-fill></div></div>
      <div class="import-pill-row"><span class="import-pill-text" data-hud-text aria-live="polite"></span><span class="kgw-hud-acts" data-hud-acts></span></div>`;
    pill.addEventListener("click", onClick);
    // keys pressed on its buttons stay with it (the world walks on letters); Esc goes on to the world
    pill.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
    o.stage.appendChild(pill);
    el = pill;
    return pill;
  }

  function q(sel: string): HTMLElement | null {
    return el?.querySelector<HTMLElement>(sel) ?? null;
  }

  function paint(): void {
    const c = cur;
    if (!c) return;
    const pill = mount();
    const v = c.view;
    pill.classList.toggle("failed", c.error !== null);
    const vendor = q("[data-hud-vendor]");
    if (vendor) { vendor.textContent = c.label; vendor.title = c.label; }
    const fill = q("[data-hud-fill]");
    const pct = v && v.totalDocuments > 0 ? Math.min(100, Math.round((v.documents / v.totalDocuments) * 100)) : 0;
    if (fill) fill.style.width = `${pct}%`;
    q(".import-pill-bar")?.setAttribute("aria-valuenow", String(pct));
    const line = c.error ?? (v ? progressText(v) : "Starting");
    const text = q("[data-hud-text]");
    if (text) { text.textContent = line; text.title = line; }
    const acts = q("[data-hud-acts]");
    if (!acts) return;
    acts.innerHTML = c.error !== null
      ? `${c.retry ? `<button type="button" class="btn-mini ok" data-hud-retry>Try again</button>` : ""}<button type="button" class="btn-mini" data-hud-close>Close</button>`
      : `<button type="button" class="btn-mini" data-hud-cancel${c.stopping ? " disabled" : ""}>${esc(c.stopping ? "Stopping" : "Cancel")}</button>`;
  }

  function onClick(e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    const c = cur;
    if (!t || !c) return;
    if (t.closest("[data-hud-cancel]")) {
      if (c.stopping || !c.jobId) return;
      c.stopping = true;
      paint();
      void bridge.kbIngestCancel(c.jobId).catch(() => null);
      return;
    }
    if (t.closest("[data-hud-retry]")) {
      const again = c.retry;
      stop();
      again?.();
      return;
    }
    if (t.closest("[data-hud-close]")) stop();
  }

  function end(c: Watched, job: KbIngestJobView | null): void {
    halt();
    const msg = o.onEnd(job, c.jobId);
    if (cur !== c) return; // the owner started something else from onEnd
    if (typeof msg === "string" && msg) { c.error = msg; c.retry = null; paint(); return; }
    if (job?.state === "failed") { c.error = job.error || "The import stopped with an error."; paint(); return; }
    stop();
  }

  async function poll(g: number): Promise<void> {
    timer = 0;
    const c = cur;
    if (!c || g !== gen) return;
    const v = await bridge.kbIngestStatus(c.jobId).catch(() => null);
    if (g !== gen || cur !== c) return;
    if (!v) {
      c.misses++;
      if (c.misses >= LOST_AFTER) { end(c, null); return; }
    } else {
      c.misses = 0;
      c.view = v;
      if (v.state !== "running") { paint(); end(c, v); return; }
    }
    paint();
    timer = window.setTimeout(() => void poll(g), HUD_POLL_MS);
  }

  function stop(): void {
    halt();
    cur = null;
    el?.remove();
    el = null;
  }

  return {
    watch(jobId, label, retry) {
      halt();
      cur = { jobId, label, retry, view: null, misses: 0, stopping: false, error: null };
      paint();
      void poll(gen);
    },
    failed(label, message, retry) {
      halt();
      cur = { jobId: "", label, retry, view: null, misses: 0, stopping: false, error: message };
      paint();
    },
    stop,
    probe() {
      const c = cur;
      if (!c) return null;
      return {
        jobId: c.jobId,
        state: c.error !== null ? "failed" : c.view?.state ?? "running",
        documents: c.view?.documents ?? 0,
        total: c.view?.totalDocuments ?? 0,
        error: c.error,
      };
    },
  };
}
