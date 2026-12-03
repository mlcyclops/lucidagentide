// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_groom_offer.ts - P-WORLDS.KG11 (ADR-0716): the grooming offer. When a lure or rod is forged the
// forge closes and this world dialog opens on the frame dialog's shell (.kgw-frame, `data-groom-*` hooks): "Your <name>
// is cooling on the anvil. While it cools, Lucid can groom your knowledge." The user picks what Lucid reads:
// - Last source: the one remembered from the previous groom (only when there is one).
// - Chat history folder or repo: the desktop app's folder picker (bridge.pickFolder). The browser build has no paths,
//   so it picks a folder (pickFiles({ folder: true })) and uploads the chat export inside it (.zip or .json, the
//   largest when there are several) through /api/kgw/chat-file, which only takes chat exports; the source is then
//   { kind: "upload", path }.
// - Pick files: pdf, docx, md, markdown, txt, html (at most GROOM_FILES_MAX) by their paths in the desktop app; the
//   browser build uploads a chat export the same way as the folder choice and refuses anything else in one line.
// - A web page: one public http(s) address (the engine fetches it, text only).
// - One of my graphs: a knowledge graph groomed against itself.
// Then the target graph (writable ones only) and Groom while it cools (deps.start, then deps.onStarted) or Just show me
// my <lure|rod> (deps.revealNow). The X and Esc count as Just show me, so the forged item is always presented. A
// refusal from the engine shows as one line in the footer. Every async step checks a generation, so a closed dialog
// drops late picks; a start the engine accepted still reaches onStarted (the job runs, so the HUD must watch it).

import { pickFiles } from "./attach_ui.ts";
import { bridge, type KgwGroomDepth, type KgwGroomSource, type KgwGroomStart } from "./bridge.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";

/** The forged lure or rod; `svg` is lureSvg / rodSvg output (generated markup, inserted as is). */
export interface KgwForged { kind: "lure" | "rod"; id: string; name: string; svg: string }

export interface KgwGroomOfferDeps {
  stage: HTMLElement;
  /** bridge.kbList, writable first. */
  kgs(): Promise<{ id: string; name: string; readOnly: boolean }[]>;
  lastSource(): KgwGroomSource | null;
  rememberSource(s: KgwGroomSource): void;
  /** "deep" when the player's tier allows it. */
  depth(): KgwGroomDepth;
  start(req: KgwGroomStart): Promise<{ jobId: string } | { error: string }>;
  /** "Just show me my lure": the reveal right away. */
  revealNow(item: KgwForged): void;
  onStarted(item: KgwForged, jobId: string): void;
}

export interface KgwGroomOffer {
  close(): void;
  isOpen(): boolean;
  /** Esc: Just show me (true); while a start or an upload is on its way it waits (true); false when closed. */
  escape(): boolean;
}

type Choice = "last" | "folder" | "files" | "url" | "kg";
interface Picked { src: KgwGroomSource; label: string }
interface Graph { id: string; name: string; readOnly: boolean }

/** The file kinds a groom reads (the crafting table's attachment rules). */
export const GROOM_FILE_EXT: readonly string[] = ["pdf", "docx", "md", "markdown", "txt", "html", "htm"];
export const GROOM_FILES_MAX = 40;
/** The most the browser build can upload (KGW_CHAT_FILE_MAX_BYTES in desktop/kgw_assets.ts). */
const CHAT_FILE_MAX = 120 * 1024 * 1024;
const NO_ANSWER = "The engine did not answer. Try again in a moment.";

const baseName = (p: string): string => p.split(/[\\/]/).filter(Boolean).pop() || p;
const extOf = (name: string): string => name.toLowerCase().split(".").pop() ?? "";

/** PURE: a source as a short label ("notes", "3 files", "example.com/post", the graph's name). */
export function groomSourceLabel(s: KgwGroomSource, graphs: readonly { id: string; name: string }[] = []): string {
  switch (s.kind) {
    case "folder": return baseName(s.path);
    case "files": return s.paths.length === 1 ? baseName(s.paths[0] ?? "") : `${s.paths.length} files`;
    case "upload": return "an uploaded chat export";
    case "url": {
      try { const u = new URL(s.url); return `${u.host}${u.pathname === "/" ? "" : u.pathname}`; } catch { return s.url; }
    }
    case "kg": return graphs.find((g) => g.id === s.kgId)?.name ?? "one of your graphs";
  }
}

/** PURE: a typed web address as a groom source, or the one-line reason it is not one. */
export function groomUrl(text: string): { url: string } | { error: string } {
  const t = text.trim();
  if (!t) return { error: "Type the address of a web page first." };
  let u: URL;
  try { u = new URL(t); } catch { return { error: "That is not a web address. It starts with https:// or http://." }; }
  if (u.protocol !== "https:" && u.protocol !== "http:") return { error: "Only web pages (https:// or http://) can be groomed." };
  return { url: u.href };
}

let current: KgwGroomOffer | null = null;

export function openGroomOffer(d: KgwGroomOfferDeps, item: KgwForged): KgwGroomOffer {
  current?.close();
  const last = d.lastSource();
  const kindWord = item.kind === "lure" ? "lure" : "rod";
  const deep = d.depth() === "deep";
  let choice: Choice = last ? "last" : "folder";
  const picked: { folder: Picked | null; files: Picked | null } = { folder: null, files: null };
  let url = "";
  let srcKg = "";
  let target = "";
  let targetTouched = false;
  let graphs: Graph[] | null = null;
  let busy = "";
  let gen = 0;

  const me = document.createElement("section");
  me.className = "kgw-frame kgw-groom-offer";
  me.tabIndex = -1;
  me.dataset.groomOffer = item.id;
  me.setAttribute("role", "dialog");
  me.setAttribute("aria-modal", "true");
  me.setAttribute("aria-label", "Groom your knowledge");
  const lead = `Your ${item.name} is cooling on the anvil. While it cools, Lucid can groom your knowledge.`;
  me.innerHTML = `
    <header class="kgw-frame-h">
      <span class="kgw-groom-pic" aria-hidden="true">${item.svg}</span>
      <b class="kgw-frame-title" title="Groom your knowledge">Groom your knowledge</b>
      <span class="kgw-frame-ratio">${deep ? "Deep groom, up to 120 documents" : "Up to 40 documents"}</span>
      <button type="button" class="viz-panel-btn" data-groom-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
    </header>
    <div class="kgw-frame-body kgw-groom-body">
      <p class="kgw-groom-lead" data-groom-lead>${esc(lead)}</p>
      <p class="kgw-frame-hint">Lucid reads what you pick and looks for connections you missed and facts about you. You keep playing, and nothing is added until you say so.</p>
      <ul class="kgw-groom-choices" data-groom-choices role="radiogroup" aria-label="What Lucid reads"></ul>
      <label class="kgw-frame-field kgw-groom-target">
        <span>Add the finds to</span>
        <select class="kgw-frame-in" data-groom-target aria-label="The graph the finds go to"></select>
      </label>
    </div>
    <footer class="kgw-frame-f">
      <span class="kgw-frame-spin" data-groom-spin hidden></span>
      <p class="kgw-frame-err kgw-groom-status" data-groom-status hidden></p>
      <p class="kgw-frame-err" data-groom-err role="alert" hidden></p>
      <span class="kgw-frame-acts">
        <button type="button" class="btn-mini" data-groom-show><span>${esc(`Just show me my ${kindWord}`)}</span></button>
        <button type="button" class="btn-mini ok primary" data-groom-go>${icon("sparkle", 12)}<span>Groom while it cools</span></button>
      </span>
    </footer>`;

  const q = <T extends HTMLElement>(sel: string): T | null => me.querySelector<T>(sel);

  function err(text: string): void {
    const e = q("[data-groom-err]");
    if (e) { e.textContent = text; e.title = text; e.hidden = !text; }
    const s = q("[data-groom-status]");
    if (s && text) s.hidden = true;
  }

  function setBusy(text: string): void {
    busy = text;
    me.classList.toggle("busy", !!text);
    const spin = q("[data-groom-spin]");
    if (spin) spin.hidden = !text;
    const s = q("[data-groom-status]");
    if (s) { s.textContent = text; s.title = text; s.hidden = !text; }
    if (text) err("");
    for (const b of me.querySelectorAll<HTMLButtonElement>("[data-groom-go], [data-groom-show]")) b.disabled = !!text;
  }

  function choiceHtml(id: Choice, ic: string, title: string, sub: string, detail: string): string {
    const on = choice === id;
    return `<li class="kgw-groom-choice${on ? " on" : ""}">
        <label class="kgw-groom-opt">
          <input type="radio" name="kgw-groom-src-${esc(item.id)}" value="${id}" data-groom-choice="${id}"${on ? " checked" : ""}>
          <span class="kgw-groom-opt-ic" aria-hidden="true">${icon(ic, 15)}</span>
          <span class="kgw-groom-opt-text"><b title="${esc(title)}">${esc(title)}</b><span title="${esc(sub)}">${esc(sub)}</span></span>
        </label>
        ${on && detail ? `<div class="kgw-groom-detail">${detail}</div>` : ""}
      </li>`;
  }

  function pickDetail(kind: "folder" | "files", label: string): string {
    const p = picked[kind];
    const shown = p ? `Picked: ${p.label}` : "Nothing picked yet.";
    return `<div class="kgw-groom-pickrow">
        <button type="button" class="btn-mini" data-groom-pick="${kind}">${icon(kind === "folder" ? "folder" : "report", 12)}<span>${esc(p ? "Choose another" : label)}</span></button>
        <p class="kgw-groom-picked" data-groom-picked="${kind}" title="${esc(shown)}">${esc(shown)}</p>
      </div>`;
  }

  function paintChoices(): void {
    const list = q("[data-groom-choices]");
    if (!list) return;
    const all = graphs ?? [];
    const rows: string[] = [];
    if (last) rows.push(choiceHtml("last", "refresh", "Last source", `Again: ${groomSourceLabel(last, all)}`, ""));
    rows.push(choiceHtml("folder", "folder", "Chat history folder or repo",
      bridge.isElectron ? "A chat export, a code repo or a folder of notes" : "Pick a folder; Lucid sends the chat export (.zip or .json) inside it",
      pickDetail("folder", "Choose a folder")));
    rows.push(choiceHtml("files", "report", "Pick files",
      bridge.isElectron ? `PDF, Word, Markdown, text or web pages, up to ${GROOM_FILES_MAX}` : "A chat export (.zip or .json); other files open in the desktop app",
      pickDetail("files", "Choose files")));
    rows.push(choiceHtml("url", "link", "A web page", "One public page, read as text",
      `<input type="url" class="kgw-frame-in" data-groom-url placeholder="https://example.com/article" spellcheck="false" autocomplete="off" aria-label="Web page address" value="${esc(url)}">
       <p class="kgw-frame-hint">Lucid fetches that one page (text only, up to 2 MB). Addresses on your own network are refused.</p>`));
    const kgOpts = graphs === null
      ? `<option value="">Loading your graphs</option>`
      : all.length
        ? all.map((g) => `<option value="${esc(g.id)}"${g.id === srcKg ? " selected" : ""}>${esc(g.readOnly ? `${g.name} (read-only)` : g.name)}</option>`).join("")
        : `<option value="">You have no graphs yet</option>`;
    rows.push(choiceHtml("kg", "graph", "One of my graphs", "Lucid looks for links a graph is missing among its own pages",
      `<select class="kgw-frame-in" data-groom-kg aria-label="The graph to groom"${graphs?.length ? "" : " disabled"}>${kgOpts}</select>`));
    list.innerHTML = rows.join("");
  }

  function paintTarget(): void {
    const sel = q<HTMLSelectElement>("[data-groom-target]");
    if (!sel) return;
    const writable = (graphs ?? []).filter((g) => !g.readOnly);
    sel.disabled = !writable.length;
    sel.innerHTML = graphs === null
      ? `<option value="">Loading your graphs</option>`
      : writable.length
        ? writable.map((g) => `<option value="${esc(g.id)}"${g.id === target ? " selected" : ""}>${esc(g.name)}</option>`).join("")
        : `<option value="">No graph Lucid can write to</option>`;
  }

  function paint(): void {
    paintChoices();
    paintTarget();
  }

  async function loadGraphs(): Promise<void> {
    const list = await d.kgs().catch(() => []);
    if (!me.isConnected) return; // picks bump gen, so only a close drops the list
    graphs = list;
    const writable = list.filter((k) => !k.readOnly);
    target = writable[0]?.id ?? "";
    srcKg = list[0]?.id ?? "";
    paint();
    if (!writable.length) err("You have no graph Lucid can write to. Make one in Knowledge first.");
  }

  /** The browser build: send the chat export among `files` (the largest), as an upload source. */
  async function uploadExport(files: File[], slot: "folder" | "files", g: number): Promise<void> {
    const exports = files.filter((f) => { const x = extOf(f.name); return x === "zip" || x === "json"; });
    if (!exports.length) {
      err(slot === "folder"
        ? "No chat export (.zip or .json) is in that folder. Folders and repos open in the LUCID desktop app."
        : "The browser can send a chat export (.zip or .json) only. Other files open in the LUCID desktop app.");
      return;
    }
    const f = exports.reduce((a, b) => (b.size > a.size ? b : a));
    if (f.size > CHAT_FILE_MAX) { err(`${f.name} is over the 120 MB the browser can send. Open it from the LUCID desktop app.`); return; }
    setBusy(`Uploading ${f.name} (${(f.size / (1024 * 1024)).toFixed(1)} MB).`);
    const r = await bridge.kgwChatFile(f, f.name).catch(() => null);
    if (g !== gen) return;
    setBusy("");
    if (!r) { err("The upload did not finish. Try again in a moment."); return; }
    if (!r.ok) { err(r.error); return; }
    picked[slot] = { src: { kind: "upload", path: r.data.path }, label: exports.length > 1 ? `${f.name}, the largest export there` : f.name };
    err("");
    paint();
  }

  async function pickFolder(): Promise<void> {
    const g = ++gen;
    if (bridge.isElectron) {
      const path = await bridge.pickFolder({ title: "Choose a chat history folder or repo", buttonLabel: "Groom this folder" }).catch(() => null);
      if (g !== gen || !path) return;
      picked.folder = { src: { kind: "folder", path }, label: baseName(path) };
      err("");
      paint();
      return;
    }
    const files = await pickFiles({ folder: true });
    if (g !== gen || !files.length) return;
    await uploadExport(files, "folder", g);
  }

  async function pickSomeFiles(): Promise<void> {
    const g = ++gen;
    const files = await pickFiles();
    if (g !== gen || !files.length) return;
    const withPaths = files.map((f) => ({ f, path: bridge.pathForFile(f) ?? "" })).filter((x) => x.path);
    if (!withPaths.length) { await uploadExport(files, "files", g); return; }
    const usable = withPaths.filter((x) => GROOM_FILE_EXT.includes(extOf(x.f.name)));
    if (!usable.length) { err("None of those can be groomed. Pick PDF, Word, Markdown, text or web page files."); return; }
    const paths = usable.slice(0, GROOM_FILES_MAX).map((x) => x.path);
    picked.files = { src: { kind: "files", paths }, label: paths.length === 1 ? usable[0]?.f.name ?? "1 file" : `${paths.length} files` };
    paint();
    const otherKind = files.length - usable.length;
    const overCap = usable.length - paths.length;
    const parts = [
      ...(otherKind > 0 ? [`${otherKind} not PDF, Word, Markdown, text or a web page`] : []),
      ...(overCap > 0 ? [`${overCap} over the ${GROOM_FILES_MAX} file limit`] : []),
    ];
    err(parts.length ? `Left out: ${parts.join(", ")}.` : "");
  }

  /** The chosen source, or the one-line reason there is none yet. */
  function source(): KgwGroomSource | { error: string } {
    switch (choice) {
      case "last": return last ?? { error: "There is no last source. Pick one below." };
      case "folder": return picked.folder?.src ?? { error: "Choose a folder first." };
      case "files": return picked.files?.src ?? { error: "Choose some files first." };
      case "url": { const u = groomUrl(url); return "error" in u ? u : { kind: "url", url: u.url }; }
      case "kg": return srcKg ? { kind: "kg", kgId: srcKg } : { error: "Pick one of your graphs." };
    }
  }

  async function go(): Promise<void> {
    if (busy) return;
    const src = source();
    if ("error" in src) { err(src.error); return; }
    if (!target) { err("Pick a graph Lucid can write to."); return; }
    const g = ++gen;
    setBusy("Asking Lucid to start.");
    const r = await d.start({ source: src, kgId: target, depth: d.depth(), reason: item.kind }).catch(() => ({ error: NO_ANSWER }));
    if ("error" in r) {
      if (g !== gen || !me.isConnected) return;
      setBusy("");
      err(r.error || NO_ANSWER);
      return;
    }
    d.rememberSource(src);
    close();
    d.onStarted(item, r.jobId);
  }

  function justShow(): void {
    if (busy) return;
    close();
    d.revealNow(item);
  }

  function close(): void {
    gen++;
    if (current === handle) current = null;
    me.remove();
  }

  me.addEventListener("click", (e) => {
    const t = e.target instanceof Element ? e.target : null;
    if (!t) return;
    if (t.closest("[data-groom-close], [data-groom-show]")) { justShow(); return; }
    if (t.closest("[data-groom-go]")) { void go(); return; }
    const pick = t.closest<HTMLElement>("[data-groom-pick]")?.dataset.groomPick;
    if (pick === "folder") void pickFolder();
    else if (pick === "files") void pickSomeFiles();
  });
  me.addEventListener("change", (e) => {
    const t = e.target;
    if (t instanceof HTMLInputElement && t.matches("[data-groom-choice]") && t.checked) {
      choice = t.value as Choice;
      err("");
      paintChoices();
      q<HTMLElement>(choice === "url" ? "[data-groom-url]" : choice === "kg" ? "[data-groom-kg]" : `[data-groom-choice="${choice}"]`)?.focus({ preventScroll: true });
      return;
    }
    if (t instanceof HTMLSelectElement && t.matches("[data-groom-kg]")) {
      srcKg = t.value;
      if (!targetTouched && graphs?.some((g) => g.id === srcKg && !g.readOnly)) { target = srcKg; paintTarget(); }
      return;
    }
    if (t instanceof HTMLSelectElement && t.matches("[data-groom-target]")) { target = t.value; targetTouched = true; err(""); }
  });
  me.addEventListener("input", (e) => {
    if (e.target instanceof HTMLInputElement && e.target.matches("[data-groom-url]")) { url = e.target.value; err(""); }
  });
  // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
  me.addEventListener("keydown", (e) => {
    if (e.key === "Escape") return;
    e.stopPropagation();
    if (e.key === "Enter" && e.target instanceof HTMLInputElement && e.target.matches("[data-groom-url]")) { e.preventDefault(); void go(); }
  });

  const handle: KgwGroomOffer = {
    close,
    isOpen: () => me.isConnected,
    escape() {
      if (!me.isConnected) return false;
      justShow();
      return true;
    },
  };

  paint();
  d.stage.appendChild(me);
  current = handle;
  q<HTMLElement>("[data-groom-go]")?.focus({ preventScroll: true });
  void loadGraphs();
  return handle;
}
