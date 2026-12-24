// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_bench.ts - P-WORLDS.KG8 (ADR-0714): the cabin workbench's flows, one guide step at a time.
//
// The menu offers the forge and the chat history import, and carries a reminder for every export the user asked a
// vendor for and has not brought in yet (kept in localStorage under EXPORTS_KEY with its request time).
// - Forge: a world dialog (the frame dialog's shell) lists the chest's finds with thumbs and rarity; pick exactly
//   FORGE_INPUTS, see the rarity they make (kgw_forge.ts forgeRarity), Forge hands the ids to the view (deps.forge).
// - Forge lures (P-WORLDS.KG10, ADR-0715): the bench's card closes and deps.lures() opens the lure workshop
//   (kgw_lure_bench.ts), so the two never stack.
// - Chat history: pick ChatGPT, Claude, Gemini or Grok (each with its typical wait), then either the walkthrough (the
//   vendor's steps one at a time with Open the page and Copy link, then "I asked for it" records the request time) or
//   a Fleet agent (desktop only: it drives LUCID's agent browser to the vendor's data page and presses the export
//   control; approvals and sign-in stops show here; anything short of a requested export falls back to the
//   walkthrough at the same vendor). When the file arrives: pick it (the desktop's own dialog, or an upload in the
//   browser build), pick or name the target graph, and the batch ingest starts. Its progress shows in the ingest HUD
//   (kgw_ingest_hud.ts), which keeps polling while the user plays and after the bench closes; at the end the reminder
//   for that vendor is cleared and deps.onIngestDone rings the bell.
//
// Every async step checks a generation so a closed or restarted flow drops late answers. Two things land even after a
// close: an ingest the engine accepted (the HUD watches it) and a lane spawned meanwhile (it is stopped at once).

import type { ImportVendor } from "../../harness/personal/import_adapters.ts";
import { pickFiles } from "./attach_ui.ts";
import { bridge, type KbIngestJobView, type KgListItemView, type LaneEvent, type LaneStatus, type PendingApproval } from "./bridge.ts";
import { ASK_CHANGED } from "../collab/fleet_status.ts";
import { askPress } from "../collab/ask_press.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { CHAT_EXPORT_GUIDES, CHAT_EXPORT_ORDER, WAIT_NOTE, pendingReminder, type ChatExportGuide } from "./kgw_exports.ts";
import { FORGE_INPUTS, forgeRarity } from "./kgw_forge.ts";
import type { KgwGuideHandle, KgwGuideStep, KgwGuideValues } from "./kgw_guide.ts";
import { createIngestHud } from "./kgw_ingest_hud.ts";
import type { KgwRarity } from "./kgw_parts.ts";

/** A find in the Chest of Wonders, as the forge lists it. */
export interface KgwBenchFind { id: string; item: string; label: string; rarity: KgwRarity; thumb: string | null }
export interface KgwIngestDone { kgId: string; kgName: string; pages: number; quarantined: number }
export type KgwGraphEngine = "flat" | "orbit";

export interface KgwBenchDeps {
  guide: KgwGuideHandle;
  /** The Knowledge World stage: the forge dialog, the ingest HUD and the ready card mount inside it. */
  stage: HTMLElement;
  /** The guide's name, for the reminder line. */
  avatarName(): string;
  /** The finds in the chest (not set in the cabin). */
  chest(): KgwBenchFind[];
  /** Forge these ids (kgw_forge.ts forge, then save); a refusal says why in words. */
  forge(ids: string[]): { id: string; item: string; label: string; rarity: KgwRarity } | { error: string };
  /** A forge landed: the view shows the found card and plays the anvil. */
  onForged(id: string): void;
  /** Open the lure workshop (kgw_lure_bench.ts); the bench's card closes first so the two never stack. */
  lures(): void;
  /** An import finished: the view rings the wall bell and offers showVisualize. While the bench is open on the import
   *  step it offers the same choice itself (probe().step === "imported"), so the popup may be skipped then. */
  onIngestDone(job: KgwIngestDone): void;
  /** Leave the world for the graph in the flat or orbit canvas. */
  openGraph(kgId: string, engine: KgwGraphEngine): void;
}

export interface KgwBenchProbe {
  open: boolean;
  step: string | null;
  forge: { open: boolean; picks: string[]; makes: KgwRarity | null };
  vendor: ImportVendor | null;
  /** Vendors asked for an export that is not imported yet. */
  pending: ImportVendor[];
  job: { id: string; state: KbIngestJobView["state"]; documents: number; total: number } | null;
  lane: { id: string; status: LaneStatus | "spawning" } | null;
}

export interface KgwBench {
  open(): void;
  close(): void;
  isOpen(): boolean;
  /** Esc: closes the forge dialog back to the menu (true), else false. */
  escape(): boolean;
  probe(): KgwBenchProbe;
  /** The world opened: re-attach the HUD to an import that is still running (or report one that ended meanwhile), and
   *  return the pending-export reminders (also shown in the bench menu). */
  resume(): string[];
  /** The world closed: stop the HUD's poll (the import keeps running; resume() picks it up again). */
  detach(): void;
}

const TITLE = "Workbench";
export const EXPORTS_KEY = "lucid.kgw.exports.v1";
/** The most the browser build can upload (KGW_CHAT_FILE_MAX_BYTES in desktop/dev.ts). */
const CHAT_FILE_MAX = 120 * 1024 * 1024;
const FORGE_RULE = "Three of the same rarity forge one a tier rarer; a mix forges one as rare as the best of them. The three are used up.";
const RARITY_WORD: Readonly<Record<KgwRarity, string>> = { common: "Common", uncommon: "Uncommon", rare: "Rare", legendary: "Legendary" };
const AGENT_TEXT_MAX = 4000;
const plural = (n: number, one: string, many: string): string => `${n} ${n === 1 ? one : many}`;

// ------------------------------------------------------------------------------------------------ remembered exports

/** What the bench remembers across visits: when each vendor was asked, and the import it started. */
export interface KgwExportsState {
  asked: Partial<Record<ImportVendor, number>>;
  job: { jobId: string; vendor: ImportVendor } | null;
}

const isVendor = (v: unknown): v is ImportVendor => typeof v === "string" && (CHAT_EXPORT_ORDER as readonly string[]).includes(v);

/** PURE: the stored state, tolerant of anything (a bad entry is dropped, never thrown). */
export function parseExports(raw: string | null): KgwExportsState {
  const out: KgwExportsState = { asked: {}, job: null };
  if (!raw) return out;
  let v: unknown;
  try { v = JSON.parse(raw); } catch { return out; }
  if (!v || typeof v !== "object") return out;
  const o = v as { asked?: unknown; job?: unknown };
  if (o.asked && typeof o.asked === "object") {
    const asked = o.asked as Record<string, unknown>;
    for (const k of CHAT_EXPORT_ORDER) {
      const t = asked[k];
      if (typeof t === "number" && Number.isFinite(t) && t > 0) out.asked[k] = t;
    }
  }
  if (o.job && typeof o.job === "object") {
    const j = o.job as { jobId?: unknown; vendor?: unknown };
    if (typeof j.jobId === "string" && j.jobId && isVendor(j.vendor)) out.job = { jobId: j.jobId, vendor: j.vendor };
  }
  return out;
}

function loadExports(): KgwExportsState {
  try { return parseExports(localStorage.getItem(EXPORTS_KEY)); } catch { return { asked: {}, job: null }; }
}

function saveExports(s: KgwExportsState): void {
  try { localStorage.setItem(EXPORTS_KEY, JSON.stringify(s)); } catch { /* storage full or off: the reminder is lost, nothing else */ }
}

/** PURE: the reminders for every vendor asked and not imported yet, in picker order. */
export function reminders(s: KgwExportsState, now: number): { vendor: ImportVendor; text: string }[] {
  const out: { vendor: ImportVendor; text: string }[] = [];
  for (const v of CHAT_EXPORT_ORDER) {
    const t = s.asked[v];
    if (t !== undefined) out.push({ vendor: v, text: pendingReminder(t, now, v) });
  }
  return out;
}

// ------------------------------------------------------------------------------------------------ words

function minutesShort(m: number): string {
  if (m < 60) return `${m} min`;
  if (m < 24 * 60) return `${Math.round(m / 60)} h`;
  const d = Math.round(m / (24 * 60));
  return `${d} day${d === 1 ? "" : "s"}`;
}

/** PURE: a vendor's typical wait as a short range ("2 min to 4 h"), for one-line labels. */
export function waitShort(g: ChatExportGuide): string {
  return `${minutesShort(g.waitMinutes.min)} to ${minutesShort(g.waitMinutes.max)}`;
}

function hostOf(url: string): string {
  try { return new URL(url).host; } catch { return url; }
}

/** PURE: the guide steps that lead up to the request (the rest are about the email and the download). */
export function requestSteps(g: ChatExportGuide): string[] {
  const out: string[] = [];
  for (const s of g.steps) {
    if (/^(Wait for|When the email|The link|Give LUCID)/.test(s)) break;
    out.push(s);
  }
  return out;
}

/** PURE: the prompt a Fleet agent gets to request `g`'s export in LUCID's agent browser. */
export function fleetExportPrompt(g: ChatExportGuide): string {
  return [
    `Request an export of the user's ${g.label} chat history. Work only in LUCID's agent browser with the browser tools (browser_open, browser_screenshot, browser_click, browser_type, browser_run). Do not read, write or run anything on this computer.`,
    "",
    `1. Call browser_open with ${g.url}. LUCID asks the user to approve the site first; wait for that answer.`,
    `2. If a sign-in or log-in page shows, stop there. Never type an email, password or code. Tell the user to sign in to ${g.label} inside the LUCID agent browser window while you wait, and end your answer with the line RESULT: signin`,
    "3. Otherwise request the export on the page. The usual steps are:",
    ...requestSteps(g).map((s, i) => `   ${i + 1}. ${s}`),
    "   Find and press the control that requests the export (it is called something like Export data, Download account data or Create export), then press the confirm button if one appears.",
    "4. Change nothing else: no other settings, no deleting, never a button that removes data or the account. Do not open any email and do not download anything.",
    "5. Stop as soon as the page says the export was requested or that an email is on its way.",
    "",
    "Answer in one or two plain sentences saying what happened, then end with a last line that is exactly one of:",
    "RESULT: requested",
    "RESULT: signin",
    "RESULT: failed",
  ].join("\n");
}

/** PURE: the follow-up once the user signed in inside the agent browser. */
export function fleetContinuePrompt(g: ChatExportGuide): string {
  return `The user says they are signed in to ${g.label} now. Carry on from where you stopped (call browser_open with ${g.url} again if that page is not showing) and request the export the same way, under the same rules. Answer in one or two plain sentences, then end with the RESULT line as before.`;
}

/** PURE: the agent's answer split into its RESULT verdict and the sentences before it. */
export function parseAgentReport(text: string): { result: "requested" | "signin" | "failed" | null; report: string } {
  let result: "requested" | "signin" | "failed" | null = null;
  const keep: string[] = [];
  for (const line of text.split(/\r?\n/)) {
    const m = /^\s*\**\s*RESULT:\s*(requested|signin|failed)\b/i.exec(line);
    if (m) { result = (m[1] ?? "").toLowerCase() as "requested" | "signin" | "failed"; continue; }
    keep.push(line);
  }
  const report = keep.join(" ").replace(/[*_`#>]/g, "").replace(/\s+/g, " ").trim();
  return { result, report: report.length > 300 ? `${report.slice(0, 297).trimEnd()}...` : report };
}

/** A tool call as one progress line (the agent's own intent when it gave one). */
function toolLine(e: { name: string; intent?: string }): string {
  const intent = e.intent?.trim().replace(/\.+$/, "");
  if (intent) return intent.length > 90 ? `${intent.slice(0, 87).trimEnd()}...` : intent;
  const n = e.name.toLowerCase();
  if (n.includes("open")) return "Opening the page";
  if (n.includes("click")) return "Pressing a button";
  if (n.includes("type") || n.includes("keys")) return "Filling in a field";
  if (n.includes("screenshot") || n.includes("snapshot") || n.includes("capture")) return "Looking at the page";
  if (n.includes("scroll")) return "Scrolling the page";
  return "Working through the page";
}

// ------------------------------------------------------------------------------------------------ the ready card

/** The card the view shows when an import finished: "Your chat history is ready", N ideas in the graph, and See it
 *  flat / See it in orbit / Later. A second call replaces the first. Esc inside it closes it. */
export function showVisualize(stage: HTMLElement, job: { kgName: string; pages: number; quarantined?: number }, onPick: (engine: KgwGraphEngine) => void): { close(): void } {
  stage.querySelector("[data-kgw-ready]")?.remove();
  const card = document.createElement("section");
  card.className = "kgw-found kgw-ready";
  card.dataset.kgwReady = "";
  card.setAttribute("role", "dialog");
  card.setAttribute("aria-modal", "false");
  card.setAttribute("aria-label", "Your chat history is ready");
  const held = job.quarantined ? ` ${plural(job.quarantined, "idea", "ideas")} stayed out after the security scan.` : "";
  card.innerHTML = `
    <span class="kgw-thumb kgw-thumb-none" aria-hidden="true">${icon("graph", 26)}</span>
    <div class="kgw-found-t">
      <span class="kgw-found-k">Import done</span>
      <b title="Your chat history is ready">Your chat history is ready</b>
      <p>${esc(`${plural(job.pages, "idea", "ideas")} in ${job.kgName}.${held}`)}</p>
      <div class="kgw-found-acts">
        <button type="button" class="btn-mini ok primary" data-ready="flat">See it flat</button>
        <button type="button" class="btn-mini" data-ready="orbit">See it in orbit</button>
        <button type="button" class="btn-mini" data-ready="later">Later</button>
      </div>
    </div>`;
  const close = (): void => { card.remove(); };
  card.addEventListener("click", (e) => {
    const pick = e.target instanceof Element ? e.target.closest<HTMLElement>("[data-ready]")?.dataset.ready : undefined;
    if (!pick) return;
    close();
    if (pick === "flat" || pick === "orbit") onPick(pick);
  });
  card.addEventListener("keydown", (e) => {
    if (e.key === "Escape") { e.preventDefault(); close(); }
    e.stopPropagation(); // keys pressed on its buttons never walk the avatar
  });
  stage.appendChild(card);
  return { close };
}

// ------------------------------------------------------------------------------------------------ the bench

interface ForgePanel { el: HTMLElement; finds: KgwBenchFind[]; picks: string[] }
interface Lane { id: string; status: LaneStatus | "spawning" }
interface IngestInput { path: string; name?: string; kgId?: string }

export function createBench(deps: KgwBenchDeps): KgwBench {
  const { guide } = deps;
  const fleetOk = bridge.isElectron; // the agent browser is a desktop window
  let opened = false;
  let gen = 0;
  let step: string | null = null;
  let vendor: ImportVendor | null = null;
  let panel: ForgePanel | null = null;
  let lane: Lane | null = null;
  let agentText = "";
  let progress = "";
  let approval: PendingApproval | null = null;
  let file: { path: string; name: string } | null = null;
  let kgs: KgListItemView[] = [];
  let done: KgwIngestDone | null = null;
  /** The import this bench started in this session, with its vendor (the stored one survives a reload). */
  let mine: { jobId: string; vendor: ImportVendor } | null = null;

  const hud = createIngestHud({ stage: deps.stage, onEnd: jobEnded });

  /** The answer of an async step still belongs to this run, and the guide card still shows the flow. */
  const alive = (g: number): boolean => g === gen && isOpen();
  const guideOf = (v: ImportVendor): ChatExportGuide => CHAT_EXPORT_GUIDES[v];

  function show(s: KgwGuideStep): void {
    step = s.id;
    guide.show(TITLE, [s], onAction);
  }

  function busy(id: string, text: string, note?: string): void {
    show({ id, text, actions: [], busy: true, ...(note ? { note } : {}) });
  }

  // ---------------------------------------------------------------------------------------------- menu

  function showMenu(note?: string): void {
    vendor = null;
    const due = reminders(loadExports(), Date.now());
    const lines = [note, ...due.map((r) => r.text)].filter((x): x is string => !!x).join(" ");
    show({
      id: "menu",
      text: "Welcome to the workbench. What shall we make today?",
      ...(lines ? { note: lines } : {}),
      chips: due.map((r) => ({ id: `have:${r.vendor}`, label: `My ${guideOf(r.vendor).label} file arrived` })),
      actions: [
        { id: "forge", label: "Forge something", primary: true },
        { id: "lures", label: "Forge lures" },
        { id: "chats", label: "Bring in my chat history" },
        { id: "close", label: "Close" },
      ],
    });
  }

  // ---------------------------------------------------------------------------------------------- forge

  function startForge(): void {
    const finds = deps.chest();
    if (finds.length < FORGE_INPUTS) {
      show({
        id: "forge-empty",
        text: `The forge needs ${FORGE_INPUTS} finds from your chest, and you have ${finds.length}. Explore, collect a few more treasures, then come back.`,
        actions: [{ id: "menu", label: "Back to the bench", primary: true }],
      });
      return;
    }
    show({ id: "forge", text: `Pick ${FORGE_INPUTS} finds to forge into one.`, note: FORGE_RULE, actions: [{ id: "menu", label: "Back to the bench", primary: true }] });
    openPanel(finds);
  }

  function makes(p: ForgePanel): KgwRarity | null {
    if (p.picks.length !== FORGE_INPUTS) return null;
    const rar = p.picks.map((id) => p.finds.find((f) => f.id === id)?.rarity).filter((r): r is KgwRarity => !!r);
    return rar.length === FORGE_INPUTS ? forgeRarity(rar) : null;
  }

  function openPanel(finds: KgwBenchFind[]): void {
    closePanel();
    const el = document.createElement("section");
    el.className = "kgw-frame kgw-bench-forge";
    el.tabIndex = -1;
    el.setAttribute("role", "dialog");
    el.setAttribute("aria-modal", "true");
    el.setAttribute("aria-label", "Forge");
    el.innerHTML = `
      <header class="kgw-frame-h">
        <span class="kgw-bench-ic" aria-hidden="true">${icon("sparkle", 16)}</span>
        <b class="kgw-frame-title" title="Forge">Forge</b>
        <span class="kgw-frame-ratio" data-forge-count></span>
        <button type="button" class="viz-panel-btn" data-forge-close aria-label="Close" title="Close (Esc)">${icon("close", 12)}</button>
      </header>
      <div class="kgw-frame-body kgw-bench-body">
        <p class="kgw-frame-hint">${esc(FORGE_RULE)}</p>
        <div class="kgw-grid" data-forge-grid></div>
      </div>
      <footer class="kgw-frame-f">
        <p class="kgw-frame-err" data-forge-err role="alert" hidden></p>
        <span class="kgw-bench-make" data-forge-make hidden></span>
        <span class="kgw-frame-acts">
          <button type="button" class="btn-mini" data-forge-cancel><span>Cancel</span></button>
          <button type="button" class="btn-mini ok primary" data-forge-go disabled>${icon("sparkle", 12)}<span>Forge</span></button>
        </span>
      </footer>`;
    const p: ForgePanel = { el, finds, picks: [] };
    panel = p;
    el.addEventListener("click", (e) => onPanelClick(p, e));
    // keys typed in the dialog stay in it; Esc goes on to the world's handler (which calls escape())
    el.addEventListener("keydown", (e) => { if (e.key !== "Escape") e.stopPropagation(); });
    deps.stage.appendChild(el);
    paintPanel(p, "");
    el.focus({ preventScroll: true });
  }

  function paintPanel(p: ForgePanel, err: string): void {
    const q = <T extends HTMLElement>(sel: string): T | null => p.el.querySelector<T>(sel);
    const count = q("[data-forge-count]");
    if (count) count.textContent = `${p.picks.length} of ${FORGE_INPUTS} picked`;
    const grid = q("[data-forge-grid]");
    if (grid) {
      grid.innerHTML = p.finds.map((f) => {
        const at = p.picks.indexOf(f.id);
        return `<button type="button" class="kgw-card kgw-bench-find${at >= 0 ? " on" : ""}" data-forge-pick="${esc(f.id)}" aria-pressed="${at >= 0}" title="${esc(f.label)}">
          ${f.thumb ? `<img class="kgw-thumb" alt="" src="${esc(f.thumb)}">` : `<span class="kgw-thumb kgw-thumb-none" aria-hidden="true">${icon("chest", 22)}</span>`}
          <span class="kgw-card-t"><b>${esc(f.label)}</b><span class="kgw-card-s"><span class="kgw-rar ${f.rarity}">${RARITY_WORD[f.rarity]}</span></span></span>
          ${at >= 0 ? `<b class="kgw-frame-n">${at + 1}</b>` : ""}
        </button>`;
      }).join("");
    }
    const out = makes(p);
    const make = q("[data-forge-make]");
    if (make) {
      make.hidden = !out;
      make.innerHTML = out ? `<span>Makes</span><span class="kgw-rar ${out}">${RARITY_WORD[out]}</span>` : "";
    }
    const e = q("[data-forge-err]");
    if (e) { e.textContent = err; e.title = err; e.hidden = !err; }
    const go = q<HTMLButtonElement>("[data-forge-go]");
    if (go) go.disabled = !out;
  }

  function onPanelClick(p: ForgePanel, e: MouseEvent): void {
    const t = e.target instanceof Element ? e.target : null;
    if (!t || panel !== p) return;
    if (t.closest("[data-forge-close]") || t.closest("[data-forge-cancel]")) { closePanel(); showMenu(); return; }
    const pick = t.closest<HTMLElement>("[data-forge-pick]")?.dataset.forgePick;
    if (pick !== undefined) {
      const at = p.picks.indexOf(pick);
      if (at >= 0) { p.picks.splice(at, 1); paintPanel(p, ""); return; }
      if (p.picks.length >= FORGE_INPUTS) { paintPanel(p, `That is ${FORGE_INPUTS} already. Click a picked one to put it back.`); return; }
      p.picks.push(pick);
      paintPanel(p, "");
      return;
    }
    if (!t.closest("[data-forge-go]") || !makes(p)) return;
    const r = deps.forge([...p.picks]);
    if ("error" in r) { paintPanel(p, r.error); return; }
    closePanel();
    deps.onForged(r.id);
    const again = deps.chest().length >= FORGE_INPUTS;
    show({
      id: "forged",
      text: `Clang! You forged ${r.rarity === "uncommon" ? "an" : "a"} ${RARITY_WORD[r.rarity].toLowerCase()} find: ${r.label}. It is in your chest.`,
      actions: [
        ...(again ? [{ id: "again", label: "Forge again" }] : []),
        { id: "menu", label: "Back to the bench", primary: true },
      ],
    });
  }

  function closePanel(): void {
    const p = panel;
    if (!p) return;
    panel = null;
    p.el.remove();
  }

  // ---------------------------------------------------------------------------------------------- chat history

  function showVendors(): void {
    vendor = null;
    show({
      id: "vendor",
      text: "Whose chat history shall we bring in? Each one emails you a link to your chats.",
      note: WAIT_NOTE,
      actions: [
        ...CHAT_EXPORT_ORDER.map((v, i) => ({ id: `v:${v}`, label: `${guideOf(v).label} (${waitShort(guideOf(v))})`, primary: i === 0 })),
        { id: "back", label: "Back" },
      ],
    });
  }

  function showHow(note?: string): void {
    const v = vendor;
    if (!v) { showVendors(); return; }
    const g = guideOf(v);
    show({
      id: "how",
      text: `${g.label} sends your chats as a .zip by email. ${g.wait}`,
      note: note ?? (fleetOk
        ? "I can walk you through it, or a Fleet agent can do the clicks in LUCID's agent browser while you watch."
        : "I will walk you through it. A Fleet agent can do the clicks only in the LUCID desktop app."),
      actions: [
        { id: "walk", label: "Walk me through it", primary: true },
        ...(fleetOk ? [{ id: "fleet", label: "Let a Fleet agent do it" }] : []),
        { id: "have", label: "I already have the file" },
        { id: "back", label: "Back" },
      ],
    });
  }

  function showWalk(i: number, note?: string): void {
    const v = vendor;
    if (!v) { showVendors(); return; }
    const g = guideOf(v);
    const n = g.steps.length;
    const at = Math.max(0, Math.min(n - 1, i));
    const last = at >= n - 1;
    show({
      id: `walk-${at}`,
      text: `Step ${at + 1} of ${n}. ${g.steps[at] ?? ""}`,
      note: note ?? `The page: ${g.url}`,
      actions: [
        last ? { id: "asked", label: "I asked for it", primary: true } : { id: "next", label: "Next", primary: true },
        { id: "open", label: "Open the page" },
        { id: "copy", label: "Copy link" },
        { id: "back", label: "Back" },
      ],
    });
  }

  function openPage(url: string): void {
    // the browser build has no shell: open the tab now, inside the click, so no popup blocker stops it
    if (!bridge.isElectron) { window.open(url, "_blank", "noopener"); return; }
    void bridge.openExternal(url).then((ok) => { if (!ok) window.open(url, "_blank", "noopener"); }, () => { window.open(url, "_blank", "noopener"); });
  }

  async function copyLink(at: number): Promise<void> {
    const v = vendor;
    if (!v) return;
    const url = guideOf(v).url;
    const g = gen;
    let ok = true;
    try { await navigator.clipboard.writeText(url); } catch { ok = false; }
    if (!alive(g) || step !== `walk-${at}`) return;
    showWalk(at, ok ? "Copied the link." : `I could not copy it. The page is ${url}`);
  }

  function recordAsked(v: ImportVendor): void {
    const s = loadExports();
    s.asked[v] = Date.now();
    saveExports(s);
  }

  function showAsked(note?: string): void {
    const v = vendor;
    if (!v) { showMenu(); return; }
    const g = guideOf(v);
    const keep = `${deps.avatarName().trim() || "I"} will keep a reminder here at the workbench until you bring the file in.`;
    show({
      id: "asked",
      text: `${g.label} is on it. Watch for ${g.arrives.charAt(0).toLowerCase()}${g.arrives.slice(1)} ${g.wait}`,
      note: note ? `${note} ${keep}` : keep,
      actions: [
        { id: "menu", label: "Back to the bench", primary: true },
        { id: "have", label: "I have the file now" },
      ],
    });
  }

  // ---------------------------------------------------------------------------------------------- fleet agent

  function showFleetPlan(): void {
    const v = vendor;
    if (!v) { showVendors(); return; }
    const g = guideOf(v);
    show({
      id: "fleet-plan",
      text: `A Fleet agent will open ${g.label}'s data page (${hostOf(g.url)}) in LUCID's agent browser, press the export button and confirm it.`,
      note: "You stay signed in there yourself: the agent asks before it opens the site and never sees your passwords. If a sign-in page shows, it stops and waits for you.",
      actions: [{ id: "start", label: "Start", primary: true }, { id: "cancel", label: "Cancel" }],
    });
  }

  function showRun(): void {
    busy("fleet-run", `The agent is working in the agent browser. ${progress}.`, "Close this card to stop it.");
  }

  function stopLane(): void {
    const l = lane;
    lane = null;
    if (l?.id) void bridge.fleetStop(l.id).catch(() => null);
  }

  /** Anything short of a requested export: stop the lane and walk the user through the same vendor. */
  function fleetFallback(why: string): void {
    stopLane();
    showWalk(0, `${why} Here are the steps to do it yourself.`);
  }

  async function fleetCwd(): Promise<string | null> {
    const w = await bridge.workspace().catch(() => null);
    if (w?.current) return w.current;
    const home = await bridge.listDir().catch(() => null);
    return home?.home || null;
  }

  async function startFleet(): Promise<void> {
    const v = vendor;
    if (!v) { showVendors(); return; }
    const g = ++gen;
    const label = guideOf(v).label;
    stopLane();
    lane = { id: "", status: "spawning" };
    busy("fleet-run", `Starting a Fleet agent for ${label}.`, "Close this card to stop it.");
    const cwd = await fleetCwd();
    if (!alive(g)) return;
    if (!cwd) { fleetFallback("I could not find a folder for the agent to start in."); return; }
    const r = await bridge.fleetSpawn({ cwd, name: `${label} export` }).catch(() => null);
    const id = r?.ok ? r.lane?.id : undefined;
    if (!alive(g)) { if (id) void bridge.fleetStop(id).catch(() => null); return; }
    if (!id) { lane = null; fleetFallback(r?.reason ? `The Fleet agent did not start: ${r.reason}.` : "The Fleet agent did not start."); return; }
    lane = { id, status: r?.lane?.status ?? "starting" };
    void runAgent(g, id, fleetExportPrompt(guideOf(v)));
  }

  async function runAgent(g: number, id: string, text: string): Promise<void> {
    agentText = "";
    approval = null;
    progress = "Opening the page";
    let ended = false;
    showRun();
    const onEvent = (e: LaneEvent): void => {
      const l = lane;
      if (ended || !l || l.id !== id || !alive(g)) return;
      if (e.type === "token") { agentText = (agentText + e.text).slice(-AGENT_TEXT_MAX); return; }
      if (e.type === "tool") {
        if (e.status && e.status !== "open") return;
        const line = toolLine(e);
        if (line === progress) return;
        progress = line;
        if (step === "fleet-run") showRun();
        return;
      }
      // the ask comes as status needs-approval, then the permission event with its summary: shown once, with it
      if (e.type === "permission") { approval = e; showApprove(); return; }
      if (e.type === "status") {
        l.status = e.status;
        if (e.status === "awaiting-input") showWaiting();
        else if (e.status === "working" && step !== "fleet-run") showRun();
        return;
      }
      if (e.type === "done") { ended = true; turnEnded(); return; }
      if (e.type === "error") { ended = true; fleetFallback(`The agent stopped: ${e.message.replace(/\.$/, "")}.`); }
    };
    try {
      await bridge.fleetPrompt(id, text, onEvent);
    } catch (err) {
      if (!ended && alive(g) && lane?.id === id) { ended = true; fleetFallback(`The agent stopped: ${err instanceof Error ? err.message.replace(/\.$/, "") : "the connection dropped"}.`); }
      return;
    }
    if (!ended && alive(g) && lane?.id === id) { ended = true; turnEnded(); }
  }

  async function allowAsk(laneId: string): Promise<void> {
    const g = gen;
    const askId = approval?.id ?? "";
    showRun();
    const r = await bridge.fleetAnswer(laneId, askId, true, "once").catch(() => null);
    if (!r?.changed || !r.pendingApproval || !alive(g) || lane?.id !== laneId) return;
    approval = r.pendingApproval;
    askPress.changed();
    showApprove(ASK_CHANGED);
  }

  function showApprove(text = "The agent is waiting for your OK. Approve it in the agent browser or the Fleet panel, or allow it here."): void {
    show({
      id: "fleet-ask",
      text,
      ...(approval ? { note: approval.summary } : {}),
      actions: [{ id: "allow", label: "Allow", primary: true }, { id: "cancel", label: "Cancel" }],
    });
  }

  function showWaiting(): void {
    const { report } = parseAgentReport(agentText);
    show({
      id: "fleet-wait",
      text: "The agent is waiting for you. Look at the LUCID agent browser window.",
      ...(report ? { note: `The agent says: ${report}` } : {}),
      actions: [{ id: "cancel", label: "Cancel", primary: true }],
    });
  }

  function turnEnded(): void {
    const v = vendor;
    const l = lane;
    if (!v || !l) return;
    const { result, report } = parseAgentReport(agentText);
    const says = report ? `The agent says: ${report}` : "";
    if (l.status !== "done") { fleetFallback(says || "The agent stopped before it finished."); return; }
    if (result === "requested") {
      stopLane();
      recordAsked(v);
      showAsked(says || undefined);
      return;
    }
    if (result === "signin") {
      const g = guideOf(v);
      show({
        id: "fleet-signin",
        text: `Sign in to ${g.label} in the LUCID agent browser window, then press Go on.`,
        note: says || "The agent stopped at a sign-in page. Your password stays with you.",
        actions: [{ id: "go", label: "Go on", primary: true }, { id: "cancel", label: "Cancel" }],
      });
      return;
    }
    fleetFallback(says || "The agent could not request the export.");
  }

  // ---------------------------------------------------------------------------------------------- the file

  function showHave(note?: string): void {
    const v = vendor;
    if (!v) { showMenu(); return; }
    const g = guideOf(v);
    show({
      id: "have",
      text: `Pick the .zip ${g.label} sent you, exactly as it downloaded.`,
      note: note ?? g.needs,
      actions: [{ id: "pick", label: "Pick the file", primary: true }, { id: "back", label: "Back" }],
    });
  }

  async function pickExport(): Promise<void> {
    const v = vendor;
    if (!v) { showMenu(); return; }
    const gd = guideOf(v);
    const g = ++gen;
    if (bridge.isElectron) {
      const path = await bridge.pickFile({ title: `Choose your ${gd.label} export`, filters: [{ name: "Chat export (.zip or .json)", extensions: ["zip", "json"] }] }).catch(() => null);
      if (!alive(g)) return;
      if (!path) { showHave(); return; }
      file = { path, name: path.split(/[\\/]/).pop() || path };
      void loadTargets();
      return;
    }
    const f = (await pickFiles())[0];
    if (!alive(g)) return;
    if (!f) { showHave(); return; }
    const ext = f.name.toLowerCase().split(".").pop() ?? "";
    if (ext !== "zip" && ext !== "json") { showHave(`${f.name} is not a .zip or .json file. Pick the .zip ${gd.label} sent you.`); return; }
    if (f.size > CHAT_FILE_MAX) { showHave(`${f.name} is over the 120 MB the browser can send. Open it from the LUCID desktop app instead.`); return; }
    busy("upload", `Uploading ${f.name} (${(f.size / (1024 * 1024)).toFixed(1)} MB).`, "A big export takes a moment.");
    const r = await bridge.kgwChatFile(f, f.name).catch(() => null);
    if (!alive(g)) return;
    if (!r) { showHave("The upload did not finish. Try again in a moment."); return; }
    if (!r.ok) { showHave(r.error); return; }
    file = { path: r.data.path, name: f.name };
    void loadTargets();
  }

  async function loadTargets(): Promise<void> {
    const g = ++gen;
    busy("loading", "Getting your knowledge graphs ready.");
    const l = await bridge.kbList().catch(() => null);
    if (!alive(g)) return;
    kgs = (l?.kgs ?? []).filter((k) => !k.read_only);
    showTarget();
  }

  function showTarget(note?: string, value?: string): void {
    const v = vendor;
    const f = file;
    if (!v || !f) { showHave(); return; }
    const label = guideOf(v).label;
    show({
      id: "target",
      text: `Where should your ${label} chats go? I can start a new knowledge graph for them.`,
      note: note ?? `The file: ${f.name}`,
      input: { id: "name", placeholder: "New graph name", value: value ?? `${label} history` },
      actions: [
        { id: "new", label: "Start the new graph", primary: true },
        ...(kgs.length ? [{ id: "existing", label: "Add to one I have" }] : []),
        { id: "back", label: "Back" },
      ],
    });
  }

  function showExisting(): void {
    show({
      id: "existing",
      text: "Which knowledge graph should the chats join?",
      actions: [...kgs.map((k, i) => ({ id: `kg:${k.kg_id}`, label: k.name, primary: i === 0 })), { id: "back", label: "Back" }],
    });
  }

  /** Remember the started job and let the HUD watch it. */
  function track(jobId: string, v: ImportVendor, input: IngestInput): void {
    mine = { jobId, vendor: v };
    const s = loadExports();
    s.job = mine;
    saveExports(s);
    const label = guideOf(v).label;
    hud.watch(jobId, label, () => void startIngest(input, v, true));
  }

  /** Start the batch ingest. From the HUD's Try again (`again`) the guide is left alone and a refusal shows in the
   *  HUD. A start the engine accepted is tracked even when the bench closed meanwhile: the job runs either way. */
  async function startIngest(input: IngestInput, v: ImportVendor, again: boolean): Promise<void> {
    const g = again ? gen : ++gen;
    if (!again) busy("starting", "Starting the import.");
    const r = await bridge.kbIngestBatch(input).catch(() => null);
    if (r?.ok && r.jobId) {
      track(r.jobId, v, input);
      if (!again && alive(g)) showStarted(r.kgName || input.name || "your graph");
      return;
    }
    const err = r?.error || "The engine did not answer. Try again in a moment.";
    const other = /already running/i.test(err);
    if (again) { hud.failed(guideOf(v).label, other ? "Another import is running. Try again when it is done." : err, other ? () => void startIngest(input, v, true) : null); return; }
    if (!alive(g)) return;
    if (other) {
      show({
        id: "import-busy",
        text: "Another knowledge graph import is already running, and they go one at a time.",
        note: "You can watch that one, then start yours when it is done.",
        actions: [{ id: "watch", label: "Watch that one", primary: true }, { id: "back", label: "Back" }],
      });
      return;
    }
    showTarget(err, input.name);
  }

  async function watchOther(): Promise<void> {
    const g = ++gen;
    busy("import-busy", "Finding the import that is running.");
    const j = await bridge.kbIngestStatus().catch(() => null);
    if (!alive(g)) return;
    if (!j || j.state !== "running") { showTarget("That import just finished. Try yours now."); return; }
    if (hud.probe()?.jobId !== j.jobId) hud.watch(j.jobId, j.kgName || "Another import", null);
    showMenu("That import's progress shows at the bottom right.");
  }

  function showStarted(kgName: string): void {
    const v = vendor;
    show({
      id: "started",
      text: `Your ${v ? guideOf(v).label : "chat"} chats are on their way into ${kgName}. Keep playing: the progress shows at the bottom right, and the bell rings when they are in.`,
      actions: [{ id: "menu", label: "Back to the bench", primary: true }, { id: "close", label: "Keep playing" }],
    });
  }

  function showImported(d: KgwIngestDone): void {
    show({
      id: "imported",
      text: `Your chats are in ${d.kgName}: ${plural(d.pages, "new idea", "new ideas")}.`,
      ...(d.quarantined ? { note: `${plural(d.quarantined, "idea", "ideas")} stayed out after the security scan.` } : {}),
      actions: [
        { id: "flat", label: "See it flat", primary: true },
        { id: "orbit", label: "See it in orbit" },
        { id: "menu", label: "Back to the bench" },
      ],
    });
  }

  /** The HUD saw the job end (null: it vanished). A string is shown in the HUD as the failure line. */
  function jobEnded(job: KbIngestJobView | null, jobId: string): string | void {
    const s = loadExports();
    const v = s.job?.jobId === jobId ? s.job.vendor : mine?.jobId === jobId ? mine.vendor : null;
    if (s.job?.jobId === jobId) s.job = null;
    if (mine?.jobId === jobId) mine = null;
    if (!job || job.state !== "done") { saveExports(s); return; } // a failure is the state; the HUD shows job.error
    if (job.documents === 0) { saveExports(s); return "I found no chats in that file. Check it is the export .zip."; }
    if (v) delete s.asked[v];
    saveExports(s);
    const d: KgwIngestDone = { kgId: job.kgId, kgName: job.kgName, pages: job.pagesCompiled, quarantined: job.pagesQuarantined };
    done = d;
    deps.onIngestDone(d);
    if (isOpen() && step === "started") showImported(d);
  }

  async function reattach(): Promise<void> {
    if (hud.probe()) return;
    const stored = loadExports().job;
    const j = await bridge.kbIngestStatus(stored?.jobId).catch(() => null);
    if (hud.probe()) return;
    if (stored && !j) {
      const s = loadExports();
      if (s.job?.jobId === stored.jobId) { s.job = null; saveExports(s); }
      return;
    }
    if (!j) return;
    // ours: watch it to its end, even one that ended while the world was closed (the HUD's first poll reports it)
    if (stored?.jobId === j.jobId) { hud.watch(j.jobId, guideOf(stored.vendor).label, null); return; }
    if (j.state === "running") hud.watch(j.jobId, j.kgName || "Another import", null);
  }

  // ---------------------------------------------------------------------------------------------- actions

  function onAction(stepId: string, actionId: string, values: KgwGuideValues): void {
    if (!opened) return;
    if (actionId === "close") { close(); return; }
    if (actionId === "menu") { closePanel(); showMenu(); return; }
    switch (stepId) {
      case "menu": {
        if (actionId === "forge") { startForge(); return; }
        if (actionId === "lures") { close(); deps.lures(); return; }
        if (actionId === "chats") { showVendors(); return; }
        const v = actionId.startsWith("chip:have:") ? actionId.slice("chip:have:".length) : "";
        if (isVendor(v)) { vendor = v; showHave(); }
        return;
      }
      case "forged":
        if (actionId === "again") startForge();
        return;
      case "vendor": {
        if (actionId === "back") { showMenu(); return; }
        const v = actionId.startsWith("v:") ? actionId.slice(2) : "";
        if (isVendor(v)) { vendor = v; showHow(); }
        return;
      }
      case "how":
        if (actionId === "walk") showWalk(0);
        else if (actionId === "fleet" && fleetOk) showFleetPlan();
        else if (actionId === "have") showHave();
        else if (actionId === "back") showVendors();
        return;
      case "asked":
        if (actionId === "have") showHave();
        return;
      case "fleet-plan":
        if (actionId === "start") void startFleet();
        else if (actionId === "cancel") showHow();
        return;
      case "fleet-ask": {
        const id = lane?.id;
        if (actionId === "allow" && id) { if (!askPress.clickHeld()) void allowAsk(id); return; }
        if (actionId === "cancel") fleetFallback("You stopped the agent.");
        return;
      }
      case "fleet-wait":
        if (actionId === "cancel") fleetFallback("You stopped the agent.");
        return;
      case "fleet-signin": {
        const id = lane?.id;
        if (actionId === "go" && id && vendor) { const g = ++gen; void runAgent(g, id, fleetContinuePrompt(guideOf(vendor))); return; }
        if (actionId === "cancel") fleetFallback("You stopped the agent.");
        return;
      }
      case "have":
        if (actionId === "pick") void pickExport();
        else if (actionId === "back") showHow();
        return;
      case "target": {
        const name = typeof values.name === "string" ? values.name.replace(/\s+/g, " ").trim() : "";
        if (actionId === "back") { showHave(); return; }
        if (actionId === "existing") { showExisting(); return; }
        if (actionId !== "new") return;
        if (!name) { showTarget("Give the new graph a name first.", ""); return; }
        if (file && vendor) void startIngest({ path: file.path, name }, vendor, false);
        return;
      }
      case "existing": {
        if (actionId === "back") { showTarget(); return; }
        const k = actionId.startsWith("kg:") ? kgs.find((x) => `kg:${x.kg_id}` === actionId) : undefined;
        if (k && file && vendor) void startIngest({ path: file.path, kgId: k.kg_id }, vendor, false);
        return;
      }
      case "import-busy":
        if (actionId === "watch") void watchOther();
        else if (actionId === "back") showTarget();
        return;
      case "started":
        return;
      case "imported":
        if ((actionId === "flat" || actionId === "orbit") && done) { const kgId = done.kgId; close(); deps.openGraph(kgId, actionId); }
        return;
      case "forge":
      case "forge-empty":
        return;
    }
    if (!stepId.startsWith("walk-")) return;
    const at = Number(stepId.slice(5));
    const v = vendor;
    if (!v || !Number.isInteger(at)) return;
    if (actionId === "next") showWalk(at + 1);
    else if (actionId === "back") { if (at > 0) showWalk(at - 1); else showHow(); }
    else if (actionId === "open") openPage(guideOf(v).url);
    else if (actionId === "copy") void copyLink(at);
    else if (actionId === "asked") { recordAsked(v); showAsked(); }
  }

  // ---------------------------------------------------------------------------------------------- lifecycle

  /** End the flow: drop late answers, close the forge dialog, stop a running agent. The HUD keeps going. */
  function teardown(): void {
    opened = false;
    gen++;
    closePanel();
    stopLane();
  }

  function isOpen(): boolean {
    if (!opened) return false;
    if (panel || guide.current() === step) return true;
    // The guide card was closed from outside (its X, Esc in it) or another flow took it: the bench ends with it.
    teardown();
    step = null;
    return false;
  }

  function escape(): boolean {
    if (!panel) return false;
    closePanel();
    if (opened) showMenu();
    return true;
  }

  function close(): void {
    if (!opened) return;
    teardown();
    if (step && guide.current() === step) guide.close();
    step = null;
  }

  return {
    open() {
      if (isOpen()) return;
      opened = true;
      done = null;
      showMenu();
    },
    close,
    isOpen,
    escape,
    probe: () => {
      const h = hud.probe();
      const s = loadExports();
      return {
        open: isOpen(),
        step,
        forge: { open: panel !== null, picks: panel ? [...panel.picks] : [], makes: panel ? makes(panel) : null },
        vendor,
        pending: CHAT_EXPORT_ORDER.filter((v) => s.asked[v] !== undefined),
        job: h ? { id: h.jobId, state: h.state, documents: h.documents, total: h.total } : null,
        lane: lane ? { id: lane.id, status: lane.status } : null,
      };
    },
    resume() {
      void reattach();
      return reminders(loadExports(), Date.now()).map((r) => r.text);
    },
    detach() {
      hud.stop();
    },
  };
}
