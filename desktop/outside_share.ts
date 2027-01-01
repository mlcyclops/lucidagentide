// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/outside_share.ts - the share is hosted by the Rust engine (the group "share-host"): the room, the guests and
// their keys are there. What the guests see is still made here, and only this engine can act on the lanes. So this one
// stands where the CollabManager stands for a running share: it takes the taps and keeps them until the Rust engine,
// which always has one question open for them (SHARE_TAPS in internal_routes.ts), fetches them.

import type { ChatEvent } from "./renderer/chat_events.ts";

/** How long one question for taps stays open. */
export const TAPS_WAIT_MS = 20_000;
/** What may wait to be fetched; beyond it the oldest goes. */
export const TAPS_MAX = 10_000;
/** The JSON of the taps of one answer. A single larger tap goes alone. */
export const ANSWER_MAX_BYTES = 4 * 1024 * 1024;

export type Tap =
  | { kind: "event"; event: ChatEvent; lane?: string }
  | { kind: "turn"; text: string; from?: string }
  | { kind: "options" };

/** How the share of the Rust engine stands: how many guests watch or may drive, whether a guest's prompt waits there, and
 *  the lanes they look at. */
export interface ShareState { active: boolean; allowEdit: boolean; view: number; edit: number; promptWaiting: boolean; watched?: string[] }

/** What a guest of that share asks of this engine. */
export type ShareAct =
  | { action: "interject"; target: string; text: string }
  | { action: "fleet-prompt"; laneId: string; text: string }
  | { action: "fleet-stop"; laneId: string }
  | { action: "fleet-answer"; laneId: string; askId: string; allow: boolean; scope: "once" | "session" | undefined; guest: string };

const NOT_SHARED: ShareState = { active: false, allowEdit: false, view: 0, edit: 0, promptWaiting: false };

const isCount = (v: unknown): v is number => typeof v === "number" && Number.isSafeInteger(v) && v >= 0;
const isName = (v: unknown): v is string => typeof v === "string" && v !== "";
const isWords = (v: unknown): v is string => typeof v === "string" && v.trim() !== "";

/** A state as the Rust engine sends it, or null. */
export function shareStateOf({ active, allowEdit, view, edit, promptWaiting, watched }: Record<string, unknown>): ShareState | null {
  if (typeof active !== "boolean" || typeof allowEdit !== "boolean" || typeof promptWaiting !== "boolean" || !isCount(view) || !isCount(edit)) return null;
  if (watched !== undefined && !(Array.isArray(watched) && watched.every(isName))) return null;
  return { active, allowEdit, view, edit, promptWaiting, ...(watched === undefined ? {} : { watched }) };
}

/** An act as the Rust engine sends it, or null. It asks for the same shapes as the host of this engine (collab/host.ts). */
export function shareActOf({ action, target, laneId, text, askId, allow, scope, guest }: Record<string, unknown>): ShareAct | null {
  if (action === "interject") return isName(target) && isWords(text) ? { action, target, text } : null;
  if (!isName(laneId)) return null;
  if (action === "fleet-prompt") return isWords(text) ? { action, laneId, text } : null;
  if (action === "fleet-stop") return { action, laneId };
  if (action !== "fleet-answer" || typeof askId !== "string" || typeof allow !== "boolean" || typeof guest !== "string") return null;
  if (scope !== undefined && scope !== "once" && scope !== "session") return null;
  return { action, laneId, askId, allow, scope, guest };
}

/** The running share of the Rust engine, as far as this one deals with it. */
export class OutsideShare {
  #state = NOT_SHARED;
  /** The taps that wait, each as its JSON: an event may change after it was tapped. */
  #queue: string[] = [];
  readonly #watched = new Set<string>();
  #wake: (() => void) | null = null;
  /** Counts the questions: only the newest one takes taps. */
  #asked = 0;

  get active(): boolean { return this.#state.active; }
  get promptWaiting(): boolean { return this.#state.promptWaiting; }

  status(): { allowEdit: boolean; participantCount: number; readonly participants: { access: "view" | "edit" }[] } {
    const { allowEdit, view, edit } = this.#state;
    return {
      allowEdit,
      participantCount: view + edit,
      get participants() { return Array.from({ length: view + edit }, (_, i) => ({ access: i < edit ? "edit" as const : "view" as const })); },
    };
  }

  /** What the Rust engine says. The lanes it names are watched, also after this engine started anew. No share: nothing
   *  of the last one stays, and an open question ends, so that it takes nothing of the next share. */
  set(state: ShareState): void {
    this.#state = state.active ? state : NOT_SHARED;
    if (state.active) {
      for (const lane of state.watched ?? []) this.#watched.add(lane);
      return;
    }
    this.#queue = [];
    this.#watched.clear();
    this.#asked++;
    this.#wake?.();
    this.#wake = null;
  }

  tapEvent(event: ChatEvent, lane?: string): void { this.#tap({ kind: "event", event, lane }); }
  tapUserTurn(text: string, from?: string): void { this.#tap({ kind: "turn", text, from }); }
  refreshOptions(): void { this.#tap({ kind: "options" }); }

  laneWatched(laneId: string): boolean { return this.#watched.has(laneId); }
  /** A guest looks at the lane from now on. */
  watch(laneId: string): void { this.#watched.add(laneId); }

  /** The JSON of the taps that wait, in their order, or of the next one; none after `waitMs`. It ends the question
   *  before it, which then gets none. So does `gone`, the signal of a caller that hung up. */
  async taps(gone?: AbortSignal, waitMs = TAPS_WAIT_MS): Promise<string[]> {
    this.#wake?.();
    const mine = ++this.#asked;
    if (!this.#queue.length) {
      const { promise, resolve } = Promise.withResolvers<void>();
      this.#wake = resolve;
      const timer = setTimeout(resolve, waitMs);
      gone?.addEventListener("abort", () => resolve(), { once: true });
      await promise;
      clearTimeout(timer);
      if (mine !== this.#asked) return [];
      this.#wake = null;
    }
    return gone?.aborted ? [] : this.#take();
  }

  #tap(tap: Tap): void {
    if (!this.#state.active) return;
    this.#queue.push(JSON.stringify(tap));
    if (this.#queue.length > TAPS_MAX) this.#queue.shift();
    this.#wake?.();
  }

  #take(): string[] {
    let n = 0;
    for (let bytes = 0; n < this.#queue.length; n++) {
      bytes += Buffer.byteLength(this.#queue[n]!) + 1;
      if (n && bytes > ANSWER_MAX_BYTES) break;
    }
    return this.#queue.splice(0, n);
  }
}
