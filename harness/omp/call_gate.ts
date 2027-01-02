// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/call_gate.ts - P-AUTO.FULL2 (ADR-0865): LUCID decides the calls omp cannot ask about.
//
// omp asks its client before a command, `eval`, the browser. A sub-agent has no client, so omp refused it each of these
// calls, in full auto too. The desktop turns those questions off for the main session and its lanes (acp_desktop.yml):
// omp still asks for the main agent, by its approval mode, and this part of the security gate asks the engine for a
// sub-agent. A web search is only reading to omp, so it is asked about here for every agent.

import { refusal } from "../../desktop/bash_rules.ts";
import { askEngine, type Block, engineRoute, type Env } from "./engine_answer.ts";
import { CHANGES_SETTINGS, changesSettings, inItsFolder, namesSettings } from "./own_settings.ts";
import { isRuled } from "./web_targets.ts";

/** P-GOAL.DIAL2 (ADR-0866): what else a /goal's dial decides about. omp lets a sub-agent do these unasked. Only the main
 *  session runs a goal, so only its sub-agents ask. */
const DIALED: ReadonlySet<string> = new Set(["write", "edit", "ast_edit", "task", "lsp"]);

/** The engine's route. The engine passes acp_desktop.yml only together with it (acp_backend.ts askingArgs). */
export const TOOL_APPROVAL_ENV = "LUCID_TOOL_APPROVAL_URL";

type Agent = { agent?: { kind?: string; id?: string } };

/** A call that no answer lets through (bash_rules.ts): a rule of the user or the project denies it, for every agent and
 *  in every kind of session, or omp would refuse it a sub-agent of a session that has an engine to ask. Said at once,
 *  before this gate or the web gate shows a person a card. */
export async function ruledOut(tool: string, input: unknown, ctx?: Agent, env: Env = process.env): Promise<Block | undefined> {
  try {
    const reason = await refusal(process.cwd(), tool, input, ctx?.agent?.kind === "sub" && !!engineRoute(TOOL_APPROVAL_ENV, env));
    return reason ? { block: true, reason: `Blocked by LUCID: ${reason}.` } : undefined;
  } catch (e) {
    return { block: true, reason: `Blocked by LUCID: the rules of you and of this project could not be read (${e instanceof Error ? e.message : String(e)}).` };
  }
}

export async function callGate(tool: string, input: unknown, ctx?: Agent, env: Env = process.env): Promise<Block | undefined> {
  const url = engineRoute(TOOL_APPROVAL_ENV, env);
  // A folder grant is for the main agent only: acp_desktop.yml leaves omp's question on, so omp refuses a sub-agent.
  const dialed = DIALED.has(tool) && env.LUCID_INTERJECT_TARGET?.trim() === "master";
  const settings = (DIALED.has(tool) || tool.startsWith("mcp__")) && changesSettings(tool, input, process.cwd(), env);
  if (tool === "sandbox_grant_dir") return undefined;
  // A built agent, `lucid acp`, `lucid tui`: there is no engine that could show the question.
  if (!url) return settings ? { block: true, reason: `Blocked by LUCID: ${CHANGES_SETTINGS}, and this session has nobody to ask. Change it yourself: in LUCID's Settings, or in the file.` } : undefined;
  // omp asks about the main agent's calls, and its question takes no reason back. So a change of the settings that
  // would be refused unasked is refused here, where the agent learns why.
  const precheck = tool !== "web_search" && ctx?.agent?.kind === "main";
  if (precheck) {
    const { command, code } = (input ?? {}) as { command?: unknown; code?: unknown };
    const text = tool === "bash" ? command : tool === "eval" ? code : undefined;
    if (!settings && !(typeof text === "string" && namesSettings(inItsFolder(input, text), process.cwd(), env) === "points")) return undefined;
  } else if (!(dialed || settings || isRuled(tool, input))) return undefined;
  try {
    // Which agent asks: what a person allows one of them for the turn is not another's.
    const agent = ctx?.agent?.kind === "sub" ? ctx.agent.id : undefined;
    const answer = await askEngine(url, { tool, input, ...(precheck ? { precheck } : {}), ...(agent ? { agent } : {}) }, env);
    return answer.allow ? undefined : { block: true, reason: `Blocked by LUCID: ${answer.reason || "not allowed"}.` };
  } catch (e) {
    return { block: true, reason: `Blocked by LUCID: its rules could not be asked (${e instanceof Error ? e.message : String(e)}).` };
  }
}
