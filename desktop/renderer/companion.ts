// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/companion.ts - this window as a second window beside the Rust app (ADR-R010). The Rust app opens it
// at one place and closes it again; the Rust window is the one that stays. `window.lucid.companion` is set by its web
// view only. In Electron and in a browser it is absent and every function here gives the answer that changes nothing.

export interface Companion {
  /** Where to open: a key of PLACES. */
  readonly openAt: string;
  /** Registers a random ticket for an address of the engine and returns it (desktop/frame_tickets.ts). */
  frameTicket(address: string): string;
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
};

export const companion = (): Companion | null => (typeof window === "undefined" ? null : window.lucid?.companion ?? null);

/** An address a frame, an image or a link loads by itself: with a ticket here, with the token as before elsewhere. */
export function frameAddress(address: string, token: string, c: Companion | null = companion()): string {
  if (c) return `${address}&k=${c.frameTicket(address)}`;
  return token ? `${address}&t=${encodeURIComponent(token)}` : address;
}

/** What this window does about the engine's turn: "follow" one that runs, "show" one that has ended and was never on
 *  screen here (the other window started it, and it was over before this window asked), or nothing. `shown` is the
 *  last turn this window has shown; undefined until it has looked once, because what ended before is in the session. */
export function turnToShow(status: { turnId: string; running: boolean } | null, shown: string | null | undefined): "follow" | "show" | null {
  if (!status) return null;
  if (status.running) return "follow";
  return shown !== undefined && status.turnId !== shown ? "show" : null;
}

/** Press the controls of `place`, each once it is there and not hidden by the build (Creator Studio shows late). */
export async function openPlace(place: string, find: (sel: string) => HTMLElement | null, pause: (ms: number) => Promise<void>): Promise<boolean> {
  for (const sel of Object.hasOwn(PLACES, place) ? PLACES[place]! : []) {
    let control = find(sel);
    for (let i = 0; (!control || control.hidden) && i < 100; i++) { await pause(50); control = find(sel); }
    if (!control || control.hidden) return false;
    control.click();
  }
  return Object.hasOwn(PLACES, place);
}
