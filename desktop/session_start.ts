// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/session_start.ts - a session starts when its extensions have reported.
//
// ACPClient makes one SessionStart for each omp it starts with LUCID's extensions. omp gets a random value in its
// environment; session_guard_extension.ts, bound last, answers with one line on stderr for each main session:
//
//   [LUCID] started {"start":"<value>","session":"<id>","parts":["security_extension", ...]}
//
// A session gets a prompt only after a line with this start's value, the session's id and every needed part.
// The line is taken out of omp's stderr, so the value is in no log and no error text.
// Also bundled into the VS Code extension: no Bun import here.

import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { GUARD, partsGiven, START_ENV, STARTED } from "../harness/omp/loaded_marks.ts";
import { protectionRefusal } from "../harness/omp/protection_refusal.ts";
import { ompFolders } from "./start_folder.ts";

/** From the request for a session to its line. The guard inside omp gives up 25 s after omp loaded it and names what is
 *  missing; the rest is for omp to come that far on a busy computer. */
export const SESSION_START_MS = 38_000;
/** A line longer than this is not one of the guard's. */
const LINE_MAX = 16_384;

export class SessionStart {
  readonly #value = randomBytes(32).toString("hex");
  /** What omp's environment gets for this start. */
  readonly env: Record<string, string> = { [START_ENV]: this.#value };
  #held = "";
  #midLine = false;
  #reported = new Map<string, string[]>();
  #open = new Set<string>();
  #wake = new Set<() => void>();
  #ended = false;

  constructor(readonly needed: readonly string[]) {}

  /** For omp's arguments; null when they name none of LUCID's protecting extensions (`lucid acp`, a test's program). */
  static of(args: readonly string[]): SessionStart | null {
    const given = partsGiven(args);
    return given.length > 0 ? new SessionStart([...new Set(["security_extension", ...given])]) : null;
  }

  /** Take a piece of omp's stderr; returns it without the start lines. */
  read(chunk: string): string {
    let out = "";
    let text = this.#held + chunk;
    this.#held = "";
    while (text) {
      const nl = text.indexOf("\n");
      const line = nl < 0 ? text : text.slice(0, nl + 1);
      const ours = !this.#midLine && (line.startsWith(STARTED) || (nl < 0 && STARTED.startsWith(line)));
      if (ours && nl < 0) { this.#held = line.slice(0, LINE_MAX); break; }
      if (ours) { if (line.length <= LINE_MAX) this.#take(line.slice(STARTED.length)); }
      else { out += line; this.#midLine = nl < 0; }
      text = text.slice(line.length);
    }
    return out;
  }

  #take(json: string): void {
    let x: { start?: unknown; session?: unknown; parts?: unknown };
    try { x = JSON.parse(json) as typeof x; } catch { return; }
    if (x?.start !== this.#value || typeof x.session !== "string" || !Array.isArray(x.parts) || this.#open.has(x.session)) return;
    this.#reported.set(x.session, x.parts.map(String));
    for (const wake of [...this.#wake]) wake();
  }

  isOpen(session: string): boolean { return this.#open.has(session); }
  /** A session an engine before this one opened, on an omp that kept running. */
  adopt(session: string): void { this.#open.add(session); }
  close(session: string): void { this.#open.delete(session); this.#reported.delete(session); }

  /** omp ended: nothing more to wait for. */
  end(): void {
    this.#ended = true;
    for (const wake of [...this.#wake]) wake();
  }

  /** Wait for the line of `session`; null for the one session of an omp that has no other. Resolves to null when every
   *  part reported, else to the text for the user. A wait belongs to the request that opens the session: once
   *  `dropped` is aborted it takes no line and opens nothing, and what it resolves to counts for nothing. */
  async confirm(session: string | null, until: number, dropped?: AbortSignal): Promise<string | null> {
    for (;;) {
      if (dropped?.aborted) return protectionRefusal([GUARD], "silent");
      const id = session === null ? this.#reported.keys().next().value : [session, movedTo(session)].find((s) => s !== null && this.#reported.has(s));
      if (id) {
        const parts = this.#reported.get(id)!;
        this.#reported.delete(id);
        const missing = this.needed.filter((n) => !parts.includes(n));
        if (missing.length > 0) return protectionRefusal(missing);
        this.#open.add(session ?? id);
        return null;
      }
      const left = until - Date.now();
      if (left <= 0 || this.#ended) return protectionRefusal([GUARD], "silent");
      // Classic executor: the VS Code extension typechecks this file under a pre-ES2024 lib.
      await new Promise<void>((resolve) => {
        const wake = (): void => { clearTimeout(timer); this.#wake.delete(wake); dropped?.removeEventListener("abort", wake); resolve(); };
        const timer = setTimeout(wake, left);
        this.#wake.add(wake);
        dropped?.addEventListener("abort", wake);
      });
    }
  }
}

/** omp keeps a session's id for its client when a command replaces the session behind it, and notes the new one here. */
function movedTo(session: string): string | null {
  try {
    const dir = ompFolders().agentDir;
    const moved: unknown = JSON.parse(readFileSync(join(dir, "acp-session-handles.json"), "utf8"))?.[session];
    return typeof moved === "string" ? moved : null;
  } catch { return null; }
}
