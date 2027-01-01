// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/call_gate.ts - P-AUTO.FULL2 (ADR-0865): LUCID decides the calls omp cannot ask about.
//
// omp asks its client before a command, `eval`, the browser. A sub-agent has no client, so omp refused it each of these
// calls, in full auto too. The desktop turns those questions off for the main session and its lanes (acp_desktop.yml):
// omp still asks for the main agent, by its approval mode, and this part of the security gate asks the engine for a
// sub-agent. A web search is only reading to omp, so it is asked about here for every agent.

import { askEngine, type Block, engineRoute, type Env } from "./engine_answer.ts";
import { changesSettings } from "./own_settings.ts";
import { isRuled } from "./web_targets.ts";

/** P-GOAL.DIAL2 (ADR-0866): what else a /goal's dial decides about. omp lets a sub-agent do these unasked. Only the main
 *  session runs a goal, so only its sub-agents ask. */
const DIALED: ReadonlySet<string> = new Set(["write", "edit", "ast_edit", "task", "lsp"]);

/** The engine's route. The engine passes acp_desktop.yml only together with it (acp_backend.ts askingArgs). */
export const TOOL_APPROVAL_ENV = "LUCID_TOOL_APPROVAL_URL";

export async function callGate(tool: string, input: unknown, ctx?: { agent?: { kind?: string } }, env: Env = process.env): Promise<Block | undefined> {
  const url = engineRoute(TOOL_APPROVAL_ENV, env);
  // A folder grant is for the main agent only: acp_desktop.yml leaves omp's question on, so omp refuses a sub-agent.
  const dialed = DIALED.has(tool) && env.LUCID_INTERJECT_TARGET?.trim() === "master";
  const settings = (DIALED.has(tool) || tool.startsWith("mcp__")) && changesSettings(input, process.cwd());
  if (!url || !(dialed || settings || isRuled(tool, input)) || tool === "sandbox_grant_dir") return undefined;
  if (tool !== "web_search" && ctx?.agent?.kind === "main") return undefined; // omp asks
  try {
    const answer = await askEngine(url, { tool, input }, env);
    return answer.allow ? undefined : { block: true, reason: `Blocked by LUCID: ${answer.reason || "not allowed"}.` };
  } catch (e) {
    return { block: true, reason: `Blocked by LUCID: its rules could not be asked (${e instanceof Error ? e.message : String(e)}).` };
  }
}
