// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/side_gate.ts - what a side completion may call. LUCID asks a model for one text beside the chat (the
// check of a goal, an explanation, a draft). Nobody sees what it does meanwhile and nobody can be asked, so it may look
// and run the command a goal is checked with, which omp asks about, and change nothing.

import type { Block } from "./engine_answer.ts";

/** "1" in the omp of the side completions (acp_backend.ts startUtil). */
export const SIDE_ENV = "LUCID_SIDE_COMPLETION";

const ALLOWED: ReadonlySet<string> = new Set(["bash", "read", "grep", "glob", "find"]);

export function sideGate(tool: string, env: Record<string, string | undefined> = process.env): Block | undefined {
  if (env[SIDE_ENV] !== "1" || ALLOWED.has(tool)) return undefined;
  return { block: true, reason: `Blocked by LUCID: this request is for a text answer only, so ${tool} is not available. Answer with what you have.` };
}
