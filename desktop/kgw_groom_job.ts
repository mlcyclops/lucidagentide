// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_groom_job.ts - P-WORLDS.KG11 (ADR-0716): the grooming pass as a tracked background job.
//
// A groom starts when a lure or rod is forged and runs while the user plays, so the start request returns a jobId at
// once and the world polls. ONE groom at a time (its own slot, independent of the batch ingest); a second start is
// refused. Each document is read, scanned fail-closed (a blocked one is skipped and counted as withheld), sent to the
// model once with the frozen GROOM_SYSTEM, and its answer parsed and screened (desktop/kgw_groom.ts). Progress after
// every document, ETA from the mean time per document, cancel at document boundaries (the in-flight model call is
// aborted too). A document that throws is counted and skipped; the job fails only when every document did. Results
// stay in memory until committed or for 24 hours, and nothing is stored before the user accepts it.
//
// resolveGroomSource turns the request's source into lazily read documents; its file system, fetch and KG reads are
// injected (dev.ts wires readKbSources, the attachment extractors, safeFetchText and the KG store).

import { basename, resolve as resolvePath } from "node:path";
import { Snowflake } from "@oh-my-pi/pi-utils";
import { extractPdfText } from "../harness/knowledge/pdf.ts";
import { fenceUntrusted } from "../harness/prompt/untrusted.ts";
import { attachExt } from "./attach_kinds.ts";
import { utf8Text } from "./attachments.ts";
import {
  GROOM_DOC_CHARS,
  GROOM_FILES_BYTES,
  GROOM_FILES_MAX,
  GROOM_READ_EXT,
  GROOM_SYSTEM,
  groomIndexList,
  groomUserTurn,
  mergeGroom,
  newGroomAcc,
  parseGroom,
  screenGroom,
  type GroomAcc,
  type GroomIndexPage,
  type GroomScan,
  type KgwGroomProposals,
  type KgwGroomSource,
  type KgwGroomStatusView,
} from "./kgw_groom.ts";
import { htmlToText, type SafeFetchResult } from "./kgw_url_fetch.ts";
import { extractOoxmlText, OOXML_LIMITS } from "./ooxml_text.ts";
import { pathWithin } from "./path_guard.ts";

// ---- sources ----

/** One document to review: its label (the cite) and a lazy read (throws with a reason). */
export interface GroomDocRef { label: string; read(): Promise<string> }

export interface GroomSourceDeps {
  /** A chat export folder or file, a repo or a markdown folder (dev.ts: readKbSources). */
  readFolder(path: string): { ok: true; docs: { title: string; text: string }[] } | { ok: false; error: string };
  /** A file's size in bytes, or null when it is not a regular file. */
  fileSize(path: string): number | null;
  /** A file's bytes (throws when it cannot be read). */
  readBytes(path: string): Uint8Array;
  /** One public page (dev.ts: safeFetchText). */
  fetchUrl(url: string): Promise<SafeFetchResult>;
  /** A graph's name and pages, or null when there is no such graph. */
  kgPages(kgId: string): Promise<{ name: string; pages: { title: string; body: string }[] } | null>;
  /** Where /api/kgw/chat-file saves the browser build's uploads (kgw_assets.ts kgwImportsRoot). */
  uploadRoot: string;
}

export type GroomSourceResult = { ok: true; label: string; docs: GroomDocRef[]; available: number } | { ok: false; error: string };

const NOTHING = "Lucid found nothing to read there.";

/** The text of one picked file, by its extension (PDF, Word, Markdown, text, web page). Throws with a reason. */
export async function groomFileText(name: string, data: Uint8Array): Promise<string> {
  const ext = attachExt(name);
  if (ext === "pdf") return (await extractPdfText(data)).pages.join("\n\n");
  if (ext === "docx") return extractOoxmlText("docx", data, OOXML_LIMITS).text;
  const t = utf8Text(data);
  if (!t.ok) throw new Error(t.error);
  return ext === "html" || ext === "htm" ? htmlToText(t.text).text : t.text;
}

/** Resolve a groom source into at most `cap` documents. Nothing is read yet except a folder's listing (and a KG's
 *  pages); each document's text is read when the runner reaches it. */
export async function resolveGroomSource(source: KgwGroomSource, cap: number, deps: GroomSourceDeps): Promise<GroomSourceResult> {
  if (source.kind === "folder" || source.kind === "upload") {
    let path = source.path;
    if (source.kind === "upload") {
      const inside = pathWithin(deps.uploadRoot, path);
      if (!inside || inside === resolvePath(deps.uploadRoot)) return { ok: false, error: "That upload is not one LUCID saved. Upload the export again." };
      path = inside;
    }
    const r = deps.readFolder(path);
    if (!r.ok) return { ok: false, error: r.error };
    if (!r.docs.length) return { ok: false, error: NOTHING };
    const docs = r.docs.slice(0, cap).map((d): GroomDocRef => ({ label: d.title, read: async () => d.text }));
    const label = source.kind === "upload" ? "your uploaded chat history" : basename(path.replace(/[\\/]+$/, "")) || path;
    return { ok: true, label, docs, available: r.docs.length };
  }
  if (source.kind === "files") {
    const docs: GroomDocRef[] = [];
    let total = 0;
    for (const path of source.paths) {
      if (docs.length >= Math.min(cap, GROOM_FILES_MAX)) break;
      const name = basename(path);
      if (!GROOM_READ_EXT.has(attachExt(name))) continue;
      const size = deps.fileSize(path);
      if (size === null || total + size > GROOM_FILES_BYTES) continue;
      total += size;
      docs.push({ label: name, read: async () => groomFileText(name, deps.readBytes(path)) });
    }
    if (!docs.length) return { ok: false, error: "None of those files can be read here. Lucid reads PDF, Word (.docx), Markdown, text and web pages, up to 25 MB in all." };
    const label = docs.length === 1 ? docs[0]!.label : `${docs.length} files`;
    return { ok: true, label, docs, available: source.paths.length };
  }
  if (source.kind === "url") {
    let url: URL;
    try { url = new URL(source.url); } catch { return { ok: false, error: "That is not a web address." }; }
    const label = `${url.host}${url.pathname === "/" ? "" : url.pathname}`;
    const read = async (): Promise<string> => {
      const r = await deps.fetchUrl(source.url);
      if (!r.ok) throw new Error(r.reason);
      return r.title && r.title !== label ? `# ${r.title}\n\n${r.text}` : r.text;
    };
    return { ok: true, label, docs: [{ label, read }], available: 1 };
  }
  const kg = await deps.kgPages(source.kgId);
  if (!kg) return { ok: false, error: "Unknown knowledge graph." };
  if (!kg.pages.length) return { ok: false, error: `${kg.name} has no pages to groom yet.` };
  const docs = kg.pages.slice(0, cap).map((p): GroomDocRef => ({ label: p.title, read: async () => `# ${p.title}\n\n${p.body}` }));
  return { ok: true, label: kg.name, docs, available: kg.pages.length };
}

// ---- the runner ----

export interface GroomRunInput {
  docs: readonly GroomDocRef[];
  /** The target graph's pages, the most connected first (at most GROOM_INDEX_MAX are shown). */
  index: readonly GroomIndexPage[];
  /** groomPairKey of every link the target graph already has. */
  existingPairs: ReadonlySet<string>;
  /** The KB scanner over text of any size; a throw is a block. */
  scan: GroomScan;
  /** One model call; `signal` aborts it when the job is cancelled. */
  complete(system: string, user: string, signal: AbortSignal): Promise<string>;
  now(): number;
}
export interface GroomTick {
  phase: KgwGroomStatusView["phase"];
  docs: number; total: number;
  found: KgwGroomStatusView["found"];
  withheld: number;
  etaSec: number | null;
}
export interface GroomRunResult { acc: GroomAcc; docs: number; total: number; errored: number; cancelled: boolean; error: string | null }

async function scanned(scan: GroomScan, text: string): Promise<{ block: boolean; reason: string }> {
  try { return await scan(text); }
  catch (e) { return { block: true, reason: `scan failed: ${e instanceof Error ? e.message : String(e)}` }; }
}

function reason(e: unknown): string {
  return (e instanceof Error ? e.message : String(e)).replace(/\s+/g, " ").trim().slice(0, 200) || "unknown error";
}

/** Review the documents one at a time. Never throws. */
export async function runGroom(input: GroomRunInput, onTick: (t: GroomTick) => void, signal: AbortSignal): Promise<GroomRunResult> {
  const acc = newGroomAcc();
  const total = input.docs.length;
  const started = input.now();
  let done = 0;
  let errored = 0;
  let lastError = "";
  let etaSec: number | null = null;
  const tick = (phase: GroomTick["phase"]): void => {
    try {
      onTick({ phase, docs: done, total, found: { links: acc.links.length, facts: acc.facts.length, pages: acc.pages.length }, withheld: acc.withheld, etaSec });
    } catch { /* a progress listener never stops the pass */ }
  };

  // The page index, scanned once as a whole; a blocked index is withheld with a harness note (outside the envelope).
  tick("reading");
  let indexSection: string;
  if (!input.index.length) indexSection = "None yet: propose new pages and facts only.";
  else {
    const listText = groomIndexList(input.index);
    const d = await scanned(input.scan, listText);
    indexSection = d.block
      ? "[Withheld by LUCID: the page list did not pass the security scan. Propose new pages and facts only.]"
      : fenceUntrusted(listText);
  }
  const pages = new Map(input.index.map((p) => [p.id, p.title] as const));

  let cancelled = false;
  for (let i = 0; i < total; i++) {
    if (signal.aborted) { cancelled = true; break; }
    const doc = input.docs[i]!;
    tick("reading");
    try {
      const text = (await doc.read()).trim();
      if (signal.aborted) { cancelled = true; break; }
      if (text) {
        // Exactly what can reach the prompt: the label and the first GROOM_DOC_CHARS characters.
        const verdict = await scanned(input.scan, `${doc.label}\n${text.slice(0, GROOM_DOC_CHARS)}`);
        if (verdict.block) acc.withheld++;
        else {
          tick("thinking");
          const raw = await input.complete(GROOM_SYSTEM, groomUserTurn(indexSection, { label: doc.label, text }), signal);
          if (signal.aborted) { cancelled = true; break; }
          tick("screening");
          const candidates = parseGroom(raw, { doc: i, cite: doc.label, pages, existingPairs: input.existingPairs, seen: acc.seen });
          const screened = await screenGroom(candidates, input.scan);
          mergeGroom(acc, screened.kept, screened.withheld);
        }
      }
    } catch (e) {
      if (signal.aborted) { cancelled = true; break; }
      errored++;
      lastError = reason(e);
    }
    done++;
    const mean = (input.now() - started) / done;
    etaSec = Math.max(0, Math.ceil((mean * (total - done)) / 1000));
    tick("reading");
  }
  const failed = !cancelled && done > 0 && errored === done;
  const error = failed ? `Lucid could not review any of the ${done === 1 ? "document" : `${done} documents`} (${lastError}).` : null;
  return { acc, docs: done, total, errored, cancelled, error };
}

// ---- the job slot ----

export const GROOM_KEEP_MS = 24 * 60 * 60 * 1000;
const KEEP_MAX = 8;

interface GroomJob {
  view: KgwGroomStatusView;
  kgId: string; kgName: string; source: string;
  acc: GroomAcc | null;
  abort: AbortController;
  finishedAt: number | null;
}

const jobs = new Map<string, GroomJob>();
let clock: () => number = Date.now;

/** Drop finished jobs older than 24 hours, and all but the newest few finished ones. */
function prune(): void {
  const now = clock();
  for (const [id, j] of jobs) if (j.finishedAt !== null && now - j.finishedAt > GROOM_KEEP_MS) jobs.delete(id);
  const finished = [...jobs.values()].filter((j) => j.finishedAt !== null).sort((a, b) => (a.finishedAt ?? 0) - (b.finishedAt ?? 0));
  while (finished.length > KEEP_MAX) { const j = finished.shift(); if (j) jobs.delete(j.view.jobId); }
}

function running(): GroomJob | null {
  for (const j of jobs.values()) if (j.view.state === "running") return j;
  return null;
}

/** True while a groom runs (the route refuses a second one). */
export function groomRunning(): boolean {
  return running() !== null;
}

/** Start a groom in the background. Refused while one runs. `settled` resolves when the run ends (tests). */
export function startGroom(o: { kgId: string; kgName: string; source: string; run: Omit<GroomRunInput, "now"> }):
  { ok: true; jobId: string; settled: Promise<void> } | { ok: false; error: string } {
  prune();
  if (running()) return { ok: false, error: "Lucid is already grooming. Let it finish, or cancel it first." };
  const jobId = String(Snowflake.next());
  const abort = new AbortController();
  const job: GroomJob = {
    view: {
      jobId, state: "running", phase: "reading", docs: 0, total: o.run.docs.length,
      found: { links: 0, facts: 0, pages: 0 }, withheld: 0, startedAt: clock(), etaSec: null, error: null,
    },
    kgId: o.kgId, kgName: o.kgName, source: o.source, acc: null, abort, finishedAt: null,
  };
  jobs.set(jobId, job);
  const onTick = (t: GroomTick): void => {
    job.view = { ...job.view, phase: t.phase, docs: t.docs, total: t.total, found: { ...t.found }, withheld: t.withheld, etaSec: t.etaSec };
  };
  const settled = runGroom({ ...o.run, now: clock }, onTick, abort.signal).then(
    (r) => {
      job.acc = r.acc;
      job.view = {
        ...job.view, state: r.cancelled ? "cancelled" : r.error ? "failed" : "done", phase: "done", docs: r.docs, total: r.total,
        found: { links: r.acc.links.length, facts: r.acc.facts.length, pages: r.acc.pages.length }, withheld: r.acc.withheld,
        etaSec: null, error: r.error,
      };
      job.finishedAt = clock();
    },
    (e: unknown) => {
      job.view = { ...job.view, state: "failed", phase: "done", etaSec: null, error: reason(e) };
      job.finishedAt = clock();
    },
  );
  return { ok: true, jobId, settled };
}

/** A job's status, or null when it is unknown (or expired). */
export function groomStatus(jobId: string): KgwGroomStatusView | null {
  prune();
  const j = jobs.get(jobId);
  return j ? { ...j.view, found: { ...j.view.found } } : null;
}

/** Ask the running job to stop at the next document boundary (its in-flight model call is aborted). */
export function groomCancel(jobId: string): { ok: boolean } {
  const j = jobs.get(jobId);
  if (!j || j.view.state !== "running") return { ok: false };
  j.abort.abort();
  return { ok: true };
}

/** The proposals of a finished job (done, or cancelled with what it found so far), or null. */
export function groomResult(jobId: string): KgwGroomProposals | null {
  prune();
  const j = jobs.get(jobId);
  if (!j || !j.acc || (j.view.state !== "done" && j.view.state !== "cancelled")) return null;
  return {
    jobId, kgId: j.kgId, kgName: j.kgName, source: j.source,
    links: j.acc.links.map((l) => ({ ...l, from: { ...l.from }, to: { ...l.to } })),
    facts: j.acc.facts.map((f) => ({ ...f })),
    pages: j.acc.pages.map((p) => ({ ...p, links: [...p.links] })),
    withheld: j.acc.withheld,
  };
}

/** The running job, else the newest finished one that still holds proposals to review (a world reopen resumes it). */
export function groomActive(): KgwGroomStatusView | null {
  prune();
  const live = running();
  if (live) return groomStatus(live.view.jobId);
  let best: GroomJob | null = null;
  for (const j of jobs.values()) {
    if ((j.view.state !== "done" && j.view.state !== "cancelled") || !j.acc) continue;
    if (!j.acc.links.length && !j.acc.facts.length && !j.acc.pages.length) continue;
    if (!best || (j.finishedAt ?? 0) >= (best.finishedAt ?? 0)) best = j;
  }
  return best ? groomStatus(best.view.jobId) : null;
}

/** Forget a job (after its commit; unaccepted proposals are dropped with it). */
export function dropGroomJob(jobId: string): boolean {
  const j = jobs.get(jobId);
  if (!j || j.view.state === "running") return false;
  return jobs.delete(jobId);
}

/** Test-only: empty the slot and set the clock. */
export function __resetGroomJobs(now: () => number = Date.now): void {
  for (const j of jobs.values()) j.abort.abort();
  jobs.clear();
  clock = now;
}
