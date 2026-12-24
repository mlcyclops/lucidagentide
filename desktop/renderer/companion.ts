// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/companion.ts - this window as a second window beside the Rust app (ADR-R010). The Rust app opens it
// at one place and closes it again; the Rust window is the one that stays. `window.lucid.companion` is set by its web
// view only. In Electron and in a browser it is absent and every function here gives the answer that changes nothing.

export interface Companion {
  /** Where to open: a key of PLACES. */
  readonly openAt: string;
  /** Called when the app wants another place (`open`), and for what is lost when it closes the window (`leave`). */
  on(what: "open", tell: (place: string) => void): void;
  on(what: "leave", tell: () => Leaving): void;
  /** Registers a random ticket for an address of the engine and returns it (desktop/frame_tickets.ts). */
  frameTicket(address: string): string;
}

/** A picture of a prompt, and a prompt that waits behind a running turn with its pictures and the files the engine
 *  holds for it. */
export interface UnsentPicture { readonly dataUrl: string; readonly name?: string }
export interface UnsentPrompt { readonly text: string; readonly pictures: readonly UnsentPicture[]; readonly files: readonly unknown[] }
/** What closing the window would lose (empty: nothing), and what was not sent, which the app takes over: the text of
 *  the message box with its pictures and the ids of its files, and the prompts that wait. */
export interface Leaving {
  readonly lost: string; readonly draft: string;
  readonly pictures?: readonly UnsentPicture[]; readonly files?: readonly string[]; readonly staged?: readonly UnsentPrompt[];
}

/** The prompts that wait for the running turn to end, as the app takes them over. One that went into the turn already
 *  ("push"), or that is on its way to an agent of its own (`busy`), stays behind. */
export function unsentPrompts<Q extends { text: string; mode: "hold" | "push"; atts?: readonly UnsentPicture[] }>(queued: readonly Q[], filesOf: (q: Q) => readonly unknown[], busy: (q: Q) => boolean): UnsentPrompt[] {
  return queued.filter((q) => q.mode === "hold" && !busy(q)).map((q) => ({ text: q.text, pictures: (q.atts ?? []).map(({ dataUrl, name }) => ({ dataUrl, name })), files: filesOf(q) }));
}

/** The control each place opens with, pressed as the user would. */
const PLACES: Readonly<Record<string, readonly string[]>> = {
  world: ["#kgWorld"],
  viz: ["#ctViz"],
  reports: ["#railReports"],
  creator: ["#railStudio"],
  design: ["#railStudio", '[data-studio-tab="design"]'],
  trainer: ['[data-rail="trainer"]'],
  preview: ['[data-rail="preview"]'],
  games: ['[data-rail="preview"]', "#prevGames"],
  meetings: ['[data-rail="meetings"]'],
  skills: ['[data-rail="skills"]'],
  knowledge: ['[data-rail="knowledge"]'],
  settings: ['[data-rail="settings"]'],
  plugins: ["#railMarket"],
  agentBuilder: ['[data-rail="agentBuilder"]'],
  chat: ['[data-rail="chat"]'],
  memory: ['[data-rail="memory"]'],
  remote: ["#railRemote"],
  security: ['[data-rail="security"]'],
  share: ["#railShare"],
};

export const companion = (): Companion | null => (typeof window === "undefined" ? null : window.lucid?.companion ?? null);

/** An address a frame, an image or a link loads by itself: with a ticket here, with the token as before elsewhere. */
export function frameAddress(address: string, token: string, c: Companion | null = companion()): string {
  if (c) return `${address}&k=${c.frameTicket(address)}`;
  return token ? `${address}&t=${encodeURIComponent(token)}` : address;
}

/** What closing the window would lose, the first that holds: an unsaved file, a running dictation, PDF markup that is
 *  not saved, a document with edits in the Design editor, then `typed` (typedWork). Empty: nothing. */
export function lostWork(has: { file: boolean; dictating: boolean; markup: boolean; design: boolean }, typed: () => string): string {
  if (has.file) return "The open file has changes that are not saved.";
  if (has.dictating) return "A dictation is running.";
  if (has.markup) return "The PDF markup has changes that are not saved.";
  if (has.design) return "The Design editor has a document with edits. It is kept in this window only.";
  return typed();
}

/** Fields the app shows its own state in, or that hold a search: nothing typed there is work. */
const NO_WORK = '#input, #prevPath, [type="search"], [type="checkbox"], [type="radio"], [type="range"], [type="hidden"], [role="combobox"], [readonly], [data-palette]';

/** What the user typed into a form and did not send. `shown`: whether the field is on screen. */
export function typedWork(fields: Iterable<HTMLInputElement | HTMLTextAreaElement>, shown: (f: HTMLElement) => boolean = (f) => f.offsetParent !== null): string {
  for (const f of fields) {
    if (!f.matches(NO_WORK) && f.value.trim() && f.value !== f.defaultValue && shown(f)) return "Text you typed into a form is not saved yet.";
  }
  return "";
}

/** What this window does about the engine's turn: "follow" one that runs, "show" one that has ended and was never on
 *  screen here (the other window started it, and it was over before this window asked), or nothing. `shown` is the
 *  last turn this window has shown; undefined until it has looked once, because what ended before is in the session. */
export function turnToShow(status: { turnId: string; running: boolean } | null, shown: string | null | undefined): "follow" | "show" | null {
  if (!status) return null;
  if (status.running) return "follow";
  return shown !== undefined && status.turnId !== shown ? "show" : null;
}

/** Open `place`: `name` or `name/rest` with an opener of `direct`, else press its controls, each once it is there and
 *  not hidden by the build (Creator Studio shows late). */
export async function openPlace(place: string, find: (sel: string) => HTMLElement | null, pause: (ms: number) => Promise<void>, direct: Readonly<Record<string, (rest: string) => void>> = {}): Promise<boolean> {
  const [, name = "", rest = ""] = /^([^/]*)\/?(.*)$/s.exec(place)!;
  if (Object.hasOwn(direct, name) && (rest || !Object.hasOwn(PLACES, name))) { direct[name]!(rest); return true; }
  for (const sel of Object.hasOwn(PLACES, place) ? PLACES[place]! : []) {
    let control = find(sel);
    for (let i = 0; (!control || control.hidden) && i < 100; i++) { await pause(50); control = find(sel); }
    if (!control || control.hidden) return false;
    control.click();
  }
  return Object.hasOwn(PLACES, place);
}
