// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/engine_answer.ts - the security gate asks the engine about one tool call (P-EGRESS.3, ADR-0864, and
// P-AUTO.FULL2, ADR-0865). The engine may show a card and wait for the user.

import { engineFetch } from "./engine_channel.ts";

export type Env = Record<string, string | undefined>;
export interface Answer { allow: boolean; reason: string; anySite: boolean }
export interface Block { block: true; reason: string }

/** Longer than the engine leaves a card open (5 minutes), shorter than omp waits for a hook (acp_config.yml). */
const ANSWER_MS = 320_000;

/** The engine's route in `env[name]`, for a session the engine started: the main one or a lane. Null for any other omp,
 *  one a person starts in LUCID's terminal too: it inherits the address, but the engine has no chat to ask in for it. */
export function engineRoute(name: string, env: Env): string | null {
  return env.LUCID_INTERJECT_TARGET?.trim() ? env[name]?.trim() || null : null;
}

/** `allow` is true only for a clear yes. Throws when no engine of ours answered. */
export async function askEngine(url: string, question: object, env: Env): Promise<Answer> {
  const init: RequestInit & { timeout: false } = {
    method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ target: env.LUCID_INTERJECT_TARGET?.trim(), ...question }),
    signal: AbortSignal.timeout(ANSWER_MS), timeout: false, // Bun ends a silent request after 5 minutes by itself
  };
  const res = await engineFetch(url, init, env);
  if (!res.ok) throw new Error(`the LUCID engine responded ${res.status}`);
  const body = await res.json() as { data?: { allow?: unknown; reason?: unknown; anySite?: unknown } } | null;
  return { allow: body?.data?.allow === true, reason: typeof body?.data?.reason === "string" ? body.data.reason : "", anySite: body?.data?.anySite === true };
}
