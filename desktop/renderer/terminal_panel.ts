// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/terminal_panel.ts - P-TERM.1 (ADR-0800): the built-in Terminal panel. xterm.js over the engine's
// /api/terminal routes (terminal_routes.ts), one tab per terminal. It opens from Fleet > More > New terminal, an
// agent card's "+" menu (Terminal in this agent's folder), the palette (New terminal, Terminal in this agent's
// folder) and Ctrl+`.
//
// Tier: Side panel (z 90, docs/UX-REVIEW.md section 3), docked along the bottom of the window between the rail
// and the right edge, above the Fleet dock (55) and under popovers (95), Settings, the palette, modals, Ask Lucid
// and toasts.
// Keys: every key typed in a terminal goes to its program, Esc and Ctrl+K included (they never reach the app's
// own shortcuts). The panel hides with its Hide button or Ctrl+` (terminals keep running; Ctrl+` brings them
// back), and a terminal ends with the x on its tab. Copy: Ctrl+Shift+C, or Ctrl+C with text selected (Cmd+C on a
// Mac). Paste: Ctrl+Shift+V, Ctrl+V on Windows, Shift+Insert (Cmd+V on a Mac).
// Colors come from the theme variables and follow a theme change.

import { FitAddon } from "@xterm/addon-fit";
import { Terminal, type ITheme } from "@xterm/xterm";
import { mountPlusMenu, type PlusItem } from "./attach_ui.ts";
import { authHeaders } from "./bridge.ts";
import { $, el } from "./dom.ts";
import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { tipValue } from "./tip_text.ts";
import { showToast } from "./ui.ts";

/** The shortcut that shows and hides the panel (also in the tips and the ADR). */
export const TERMINAL_SHORTCUT = "Ctrl+`";

interface Folder { path: string; label: string; kind: "workspace" | "agent"; laneId?: string }
interface EngineTerminal { id: string; label: string; cwd: string; laneId?: string; program: string; status: "running" | "exited"; code: number | null; error: string }
interface Snapshot {
  policy: { allowed: boolean; reason: string; managed: boolean };
  available: boolean;
  unavailable: string;
  shell: string;
  folders: Folder[];
  terminals: EngineTerminal[];
}

interface Tab {
  id: string;
  label: string;
  cwd: string;
  term: Terminal;
  fit: FitAddon;
  pane: HTMLElement;
  opened: boolean;
  /** Bytes of output written so far: a re-follow asks the engine from here. */
  at: number;
  exited: boolean;
  follow: AbortController | null;
  queue: ({ data: string } | { b64: string })[];
  flushing: boolean;
  resizeTimer: ReturnType<typeof setTimeout> | undefined;
}

const HEIGHT_KEY = "lucid.term-h";
const MIN_H = 160;
const isMac = /Mac/i.test(navigator.platform);

let dock: HTMLElement | null = null;
let opener: HTMLElement | null = null;
let snap: Snapshot | null = null;
let active: string | null = null;
let menu: { open(): void; close(): void } | null = null;
const tabs = new Map<string, Tab>();

async function call(path: string, body?: unknown): Promise<{ ok: boolean; data?: unknown; error?: string }> {
  try {
    const init: RequestInit = body === undefined
      ? { cache: "no-store", headers: authHeaders() }
      : { method: "POST", headers: authHeaders({ "content-type": "application/json" }), body: JSON.stringify(body) };
    const r = (await (await fetch(path, init)).json()) as { ok?: boolean; data?: unknown; error?: string } | null;
    return r?.ok === true ? { ok: true, data: r.data } : { ok: false, error: typeof r?.error === "string" ? r.error : "The engine did not answer." };
  } catch {
    return { ok: false, error: "The engine did not answer." };
  }
}

/** xterm colors from the theme variables (the ANSI palette maps onto the theme's state hues). */
function xtermTheme(): ITheme {
  const cs = getComputedStyle(document.documentElement);
  const v = (n: string): string => cs.getPropertyValue(n).trim();
  const accent = v("--accent-rgb").split(/\s+/).join(", ");
  return {
    background: v("--bg-code"), foreground: v("--txt-code"), cursor: v("--accent-2"), cursorAccent: v("--bg-code"),
    selectionBackground: `rgba(${accent}, 0.35)`,
    black: v("--bg-3"), red: v("--red"), green: v("--green"), yellow: v("--amber"), blue: v("--blue"), magenta: v("--accent"), cyan: v("--cyan"), white: v("--txt-2"),
    brightBlack: v("--txt-4"), brightRed: v("--red-txt"), brightGreen: v("--green-txt"), brightYellow: v("--amber-txt"), brightBlue: v("--blue-txt"),
    brightMagenta: v("--accent-2"), brightCyan: v("--cyan-2"), brightWhite: v("--txt"),
  };
}

// ── the panel ──────────────────────────────────────────────────────────────────────────────────────────

/** Installs Ctrl+` (show / hide) and the theme follower. Called once from app.ts. */
export function initTerminalPanel(): void {
  window.addEventListener("keydown", (e) => {
    if (e.code === "Backquote" && e.ctrlKey && !e.shiftKey && !e.altKey && !e.metaKey) {
      e.preventDefault();
      e.stopPropagation();
      toggleTerminalPanel();
      return;
    }
    // Esc in a terminal belongs to its program. The app has many Esc listeners in the capture phase (open menus,
    // the Fleet dock, Settings, Ask Lucid), and a capture listener runs before xterm ever sees the key, so the
    // terminal takes Esc here, at the window, first: it sends ESC to the program itself and no other listener
    // (xterm's included, which would only send the same byte) hears it.
    if (e.key !== "Escape" || e.ctrlKey || e.altKey || e.metaKey) return;
    const pane = (e.target as Element | null)?.closest?.("#termDock .term-pane");
    const tab = pane ? tabs.get((pane as HTMLElement).dataset.termPane ?? "") : undefined;
    if (!tab) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    send(tab, { data: "\x1b" });
  }, true);
  new MutationObserver(() => { const t = xtermTheme(); for (const tab of tabs.values()) tab.term.options.theme = t; })
    .observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
}

export function toggleTerminalPanel(): void {
  if (dock && !dock.hidden) hideTerminalPanel();
  else openTerminalPanel({ reveal: true });
}

/** Show the panel and open a terminal: in an agent's folder (`laneId`), a given folder (`cwd`), or the workspace.
 *  `choose` opens the folder menu instead; `reveal` only shows the panel (a new terminal when there is none). */
export function openTerminalPanel(opts: { laneId?: string; cwd?: string; choose?: boolean; reveal?: boolean; opener?: HTMLElement | null } = {}): void {
  const at = opts.opener ?? (document.activeElement instanceof HTMLElement && document.activeElement !== document.body ? document.activeElement : null);
  if ((!dock || dock.hidden) && at && !dock?.contains(at)) opener = at;
  build();
  dock!.hidden = false;
  place();
  dock!.focus();
  void (async () => {
    await refresh();
    if (!snap?.available || !snap.policy.allowed) return;
    if (opts.choose) { menu?.open(); return; }
    if (opts.reveal && tabs.size > 0) { activate(active ?? [...tabs.keys()][0]!); return; }
    await newTerminal({ ...(opts.laneId ? { laneId: opts.laneId } : {}), ...(opts.cwd ? { cwd: opts.cwd } : {}) });
  })();
}

/** Hide the panel; its terminals keep running. Focus goes back to whatever opened it. */
export function hideTerminalPanel(): void {
  if (!dock || dock.hidden) return;
  menu?.close();
  const hadFocus = dock.contains(document.activeElement);
  dock.hidden = true;
  // The Fleet header can repaint its More button while the panel is up: then the live one takes focus.
  const back = opener?.isConnected ? opener : opener?.matches("[data-fleet-more]") ? document.querySelector<HTMLElement>("[data-fleet-more]") : null;
  opener = null;
  if (hadFocus) back?.focus();
}

function build(): void {
  if (dock) return;
  dock = el(`<div id="termDock" class="share-dock term-dock" role="dialog" aria-label="Terminal" tabindex="-1" hidden>
    <div class="term-rz" data-term-rz aria-hidden="true"></div>
    <div class="share-dock-head term-head">
      <span class="share-dock-grip">${icon("terminal", 14)}</span>
      <div class="term-tabs" role="tablist" aria-label="Terminals" data-term-tabs></div>
      <button class="share-dock-btn" type="button" data-term-new aria-label="New terminal" data-tip="${esc(tipValue("New terminal", "Opens your shell in your workspace or in an agent's folder (the agent's own copy of your project)."))}">${icon("plus", 14)}</button>
      <button class="share-dock-btn" type="button" data-term-hide aria-label="Hide the terminal panel" data-tip="${esc(tipValue(`Hide (${TERMINAL_SHORTCUT})`, `Terminals keep running; ${TERMINAL_SHORTCUT} brings them back. The x on a tab ends that terminal. Esc goes to the program in the terminal.`))}">${icon("close", 13)}</button>
    </div>
    <div class="term-body" data-term-body>
      <div class="set-note warn term-note" data-term-note hidden>${icon("info", 13)}<span data-term-note-text></span></div>
    </div>
  </div>`);
  document.body.appendChild(dock);
  dock.addEventListener("click", onClick);
  // Keys typed into a terminal belong to its program: none of them reaches the app's own shortcuts (Esc closing a
  // panel, Ctrl+K opening the palette). Ctrl+` is taken earlier, at the window, to show and hide the panel.
  dock.addEventListener("keydown", (e) => { if ((e.target as Element | null)?.closest?.(".xterm")) e.stopPropagation(); });
  const plus = $("[data-term-new]", dock) as HTMLElement;
  menu = mountPlusMenu(plus, folderItems, "Open a terminal in", "above");
  // The menu lists the folders as of the last refresh; agents come and go, so refresh when the pointer or focus
  // nears the button.
  plus.addEventListener("pointerenter", () => void refresh());
  plus.addEventListener("focus", () => void refresh());
  wireResize();
  window.addEventListener("resize", () => { if (dock && !dock.hidden) { place(); fitActive(); } });
  new ResizeObserver(() => fitActive()).observe($("[data-term-body]", dock) as HTMLElement);
}

function folderItems(): PlusItem[] {
  const folders = snap?.folders ?? [];
  if (!folders.length) return [{ id: "none", label: "Choose a workspace first", icon: icon("folder", 15), tip: tipValue("No folder", "Pick a workspace folder: a terminal opens in your workspace or in an agent's folder."), run: () => {} }];
  return folders.map((f, i): PlusItem => ({
    id: `f${i}`,
    label: f.kind === "workspace" ? `Workspace: ${f.label}` : `Agent: ${f.label}`,
    icon: icon(f.kind === "workspace" ? "folder" : "terminal", 15),
    tip: tipValue(f.kind === "workspace" ? "Your workspace" : "This agent's folder", f.kind === "workspace" ? f.path : `${f.path} (the agent's own copy of your project)`),
    run: () => void newTerminal(f.laneId ? { laneId: f.laneId } : { cwd: f.path }),
  }));
}

/** Bottom of the window, from the rail's right edge to the right edge, above the status bar. */
function place(): void {
  if (!dock) return;
  const rail = document.querySelector(".rail")?.getBoundingClientRect();
  const bar = document.querySelector("#statusbar")?.getBoundingClientRect();
  const bottom = Math.round(bar && bar.height > 0 ? window.innerHeight - bar.top + 8 : 8);
  const saved = Number(localStorage.getItem(HEIGHT_KEY)) || 300;
  const h = Math.max(MIN_H, Math.min(saved, window.innerHeight - bottom - 60));
  Object.assign(dock.style, { left: `${Math.round((rail?.right ?? 0) + 8)}px`, right: "8px", bottom: `${bottom}px`, top: "auto", width: "auto", height: `${h}px` });
}

function wireResize(): void {
  const edge = dock ? ($("[data-term-rz]", dock) as HTMLElement | null) : null;
  if (!edge) return;
  edge.addEventListener("pointerdown", (e) => {
    if (!dock) return;
    e.preventDefault();
    edge.setPointerCapture(e.pointerId);
    const startY = e.clientY;
    const startH = dock.getBoundingClientRect().height;
    const move = (ev: PointerEvent): void => {
      const h = Math.max(MIN_H, Math.min(startH + (startY - ev.clientY), window.innerHeight - 120));
      dock!.style.height = `${Math.round(h)}px`;
    };
    const up = (): void => {
      edge.removeEventListener("pointermove", move);
      edge.removeEventListener("pointerup", up);
      try { localStorage.setItem(HEIGHT_KEY, String(Math.round(dock!.getBoundingClientRect().height))); } catch { /* storage unavailable */ }
      fitActive();
    };
    edge.addEventListener("pointermove", move);
    edge.addEventListener("pointerup", up);
  });
}

function setNote(text: string): void {
  const note = dock ? ($("[data-term-note]", dock) as HTMLElement | null) : null;
  if (!note) return;
  note.hidden = !text;
  const t = $("[data-term-note-text]", note);
  if (t) t.textContent = text;
}

/** Read the engine's view: availability, policy, folders, and the terminals it runs (a reloaded window adopts them;
 *  a tab whose terminal the engine no longer has is dropped). */
async function refresh(): Promise<void> {
  const r = await call("/api/terminal");
  if (!r.ok) { setNote(r.error ?? "The engine did not answer."); return; }
  snap = r.data as Snapshot;
  setNote(!snap.available ? snap.unavailable : !snap.policy.allowed ? snap.policy.reason : "");
  const live = new Set(snap.terminals.map((t) => t.id));
  for (const id of [...tabs.keys()]) if (!live.has(id)) dropTab(id);
  for (const t of snap.terminals) if (!tabs.has(t.id)) addTab(t);
  paintTabs();
}

async function newTerminal(where: { laneId?: string; cwd?: string }): Promise<void> {
  const size = measure();
  const r = await call("/api/terminal/open", { ...where, ...size });
  if (!r.ok) {
    showToast({ tone: "warn", title: "The terminal did not open", desc: r.error ?? "", timeout: 8000 });
    return;
  }
  // The engine's own reply shape (terminal_routes.ts /api/terminal/open).
  const opened = r.data as { terminal: EngineTerminal };
  const t = opened.terminal;
  addTab(t);
  paintTabs();
  activate(t.id);
}

/** The size a new terminal starts at: what the active one measures, else a guess from the body. */
function measure(): { cols: number; rows: number } {
  const cur = active ? tabs.get(active) : null;
  if (cur?.opened) return { cols: cur.term.cols, rows: cur.term.rows };
  const body = dock ? $("[data-term-body]", dock) : null;
  const r = body?.getBoundingClientRect();
  return r && r.width > 0 ? { cols: Math.max(20, Math.floor((r.width - 24) / 8)), rows: Math.max(5, Math.floor((r.height - 12) / 17)) } : { cols: 100, rows: 24 };
}

function addTab(t: EngineTerminal): void {
  if (!dock || tabs.has(t.id)) return;
  const mono = getComputedStyle(document.documentElement).getPropertyValue("--mono").trim() || "monospace";
  const term = new Terminal({ fontFamily: mono, fontSize: 13, lineHeight: 1.15, cursorBlink: true, scrollback: 5000, theme: xtermTheme(), macOptionIsMeta: true });
  const fit = new FitAddon();
  term.loadAddon(fit);
  const pane = el(`<div class="term-pane" data-term-pane="${esc(t.id)}" hidden></div>`);
  ($("[data-term-body]", dock) as HTMLElement).appendChild(pane);
  const tab: Tab = { id: t.id, label: t.label, cwd: t.cwd, term, fit, pane, opened: false, at: 0, exited: false, follow: null, queue: [], flushing: false, resizeTimer: undefined };
  tabs.set(t.id, tab);
  term.onData((data) => send(tab, { data }));
  term.onBinary((bin) => send(tab, { b64: btoa(bin) }));
  term.onResize(({ cols, rows }) => {
    clearTimeout(tab.resizeTimer);
    tab.resizeTimer = setTimeout(() => { if (!tab.exited) void call("/api/terminal/resize", { id: tab.id, cols, rows }); }, 80);
  });
  term.attachCustomKeyEventHandler((e) => keyFilter(tab, e));
  void follow(tab);
}

/** Copy and paste keys; everything else goes to the program. False = xterm leaves the key to the browser. */
function keyFilter(tab: Tab, e: KeyboardEvent): boolean {
  if (e.type !== "keydown") return true;
  if (e.ctrlKey && e.code === "Backquote") return false;
  const copy = (e.ctrlKey && e.shiftKey && e.code === "KeyC") || (isMac && e.metaKey && e.code === "KeyC")
    || (!isMac && e.ctrlKey && !e.shiftKey && !e.altKey && e.code === "KeyC" && tab.term.hasSelection());
  if (copy) {
    e.preventDefault();
    const text = tab.term.getSelection();
    if (text) {
      navigator.clipboard.writeText(text).catch(() => showToast({ tone: "warn", title: "Not copied", desc: "The clipboard refused the text.", timeout: 4000 }));
      if (!e.shiftKey && !e.metaKey) tab.term.clearSelection();
    }
    return false;
  }
  // The browser's own paste then lands in xterm's input, which sends it to the program as one paste.
  const paste = (e.ctrlKey && e.shiftKey && e.code === "KeyV") || (isMac && e.metaKey && e.code === "KeyV")
    || (!isMac && e.ctrlKey && !e.altKey && e.code === "KeyV") || (e.shiftKey && e.code === "Insert");
  return !paste;
}

function send(tab: Tab, item: { data: string } | { b64: string }): void {
  if (tab.exited) return;
  const last = tab.queue.at(-1);
  if (last && "data" in last && "data" in item && last.data.length + item.data.length <= 16_000) last.data += item.data;
  else tab.queue.push(item);
  if (!tab.flushing) void flush(tab);
}

/** Input leaves in order, one request at a time; keys typed meanwhile ride the next request. */
async function flush(tab: Tab): Promise<void> {
  tab.flushing = true;
  try {
    while (tab.queue.length) {
      const item = tab.queue.shift()!;
      const parts = "data" in item && item.data.length > 16_000 ? item.data.match(/[\s\S]{1,16000}/g) ?? [] : [item];
      for (const p of parts) {
        const r = await call("/api/terminal/input", typeof p === "string" ? { id: tab.id, data: p } : { id: tab.id, ...p });
        if (!r.ok) { tab.queue.length = 0; break; }
      }
    }
  } finally {
    tab.flushing = false;
  }
}

/** Follow the engine's output stream from `tab.at`; a dropped stream (not an exit) is followed again. */
async function follow(tab: Tab): Promise<void> {
  for (let tries = 0; tries < 5 && tabs.has(tab.id) && !tab.exited; tries++) {
    const ac = new AbortController();
    tab.follow = ac;
    try {
      const res = await fetch(`/api/terminal/stream?id=${encodeURIComponent(tab.id)}&from=${tab.at}`, { cache: "no-store", headers: authHeaders(), signal: ac.signal });
      if (res.status === 404) { markExited(tab, null, "This terminal is closed."); return; }
      if (!res.ok || !res.body) throw new Error(`stream ${res.status}`);
      const reader = res.body.getReader();
      const dec = new TextDecoder();
      let buf = "";
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        buf += dec.decode(value, { stream: true });
        for (let nl = buf.indexOf("\n"); nl >= 0; nl = buf.indexOf("\n")) {
          const line = buf.slice(0, nl);
          buf = buf.slice(nl + 1);
          if (line) onLine(tab, line);
        }
      }
    } catch {
      if (ac.signal.aborted) return;
    }
    if (!tab.exited) await new Promise((r) => setTimeout(r, 800));
  }
}

function onLine(tab: Tab, line: string): void {
  let e: { t?: string; at?: number; d?: string; code?: number | null; error?: string };
  try { e = JSON.parse(line) as typeof e; } catch { return; }
  if (e.t === "out" && typeof e.at === "number" && typeof e.d === "string") {
    let bytes = Uint8Array.from(atob(e.d), (c) => c.charCodeAt(0));
    if (e.at + bytes.length <= tab.at) return; // replayed past what is on screen already
    if (e.at < tab.at) bytes = bytes.subarray(tab.at - e.at);
    tab.at = Math.max(tab.at, e.at) + bytes.length;
    tab.term.write(bytes);
  } else if (e.t === "exit") {
    markExited(tab, typeof e.code === "number" ? e.code : null, typeof e.error === "string" ? e.error : "");
  }
}

function markExited(tab: Tab, code: number | null, error: string): void {
  if (tab.exited) return;
  tab.exited = true;
  const why = error || (code === null ? "The program ended." : `The program ended (exit code ${code}).`);
  tab.term.write(`\r\n\x1b[2m[${why} Close this tab with its x.]\x1b[0m\r\n`);
  paintTabs();
}

function paintTabs(): void {
  const host = dock ? $("[data-term-tabs]", dock) : null;
  if (!host) return;
  if (active && !tabs.has(active)) active = null;
  host.innerHTML = [...tabs.values()].map((t) => {
    const on = t.id === active;
    return `<div class="term-tab${on ? " on" : ""}${t.exited ? " ended" : ""}" data-term-tab="${esc(t.id)}">
      <button class="term-tab-btn" type="button" role="tab" aria-selected="${on}" data-term-select="${esc(t.id)}" data-tip="${esc(tipValue(t.label, t.cwd))}"><span class="term-tab-ic">${icon("terminal", 12)}</span><span class="term-tab-nm">${esc(t.label)}</span></button>
      <button class="term-tab-x" type="button" data-term-kill="${esc(t.id)}" aria-label="Close terminal ${esc(t.label)}" data-tip="${esc(tipValue("Close this terminal", "Ends the program running in it."))}">${icon("close", 11)}</button>
    </div>`;
  }).join("");
}

function activate(id: string): void {
  const tab = tabs.get(id);
  if (!tab) return;
  active = id;
  for (const t of tabs.values()) t.pane.hidden = t.id !== id;
  paintTabs();
  if (!tab.opened) { tab.term.open(tab.pane); tab.opened = true; }
  fitActive();
  tab.term.focus();
}

function fitActive(): void {
  const tab = active ? tabs.get(active) : null;
  if (!tab?.opened || !dock || dock.hidden) return;
  try { tab.fit.fit(); } catch { /* not laid out yet */ }
}

function dropTab(id: string): void {
  const tab = tabs.get(id);
  if (!tab) return;
  tabs.delete(id);
  tab.follow?.abort();
  clearTimeout(tab.resizeTimer);
  tab.term.dispose();
  tab.pane.remove();
  if (active === id) active = null;
}

async function closeTab(id: string): Promise<void> {
  dropTab(id);
  paintTabs();
  await call("/api/terminal/kill", { id });
  const next = [...tabs.keys()].at(-1);
  if (next) activate(next);
  else hideTerminalPanel();
}

function onClick(e: Event): void {
  const t = e.target as HTMLElement;
  const kill = t.closest("[data-term-kill]") as HTMLElement | null;
  if (kill) { void closeTab(kill.dataset.termKill ?? ""); return; }
  const sel = t.closest("[data-term-select]") as HTMLElement | null;
  if (sel) { activate(sel.dataset.termSelect ?? ""); return; }
  if (t.closest("[data-term-hide]")) hideTerminalPanel();
}
