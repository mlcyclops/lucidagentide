// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/agent_tools_extension.ts - a built agent may only call the tools on its list (P-GATE.2, ADR-0853).
//
// The start passes the list (`--lucid-agent-tools=write,task`, harness/launcher/omp_start.ts); an empty list allows no
// tool. It protects the session: without the list in omp's arguments it does not register, and no session starts.

import { markLoaded } from "./loaded_marks.ts";

export const AGENT_TOOLS_FLAG = "lucid-agent-tools";

/** PURE: the list in omp's arguments, or null when there is none. */
export function agentTools(argv: readonly string[]): string[] | null {
  const flag = `--${AGENT_TOOLS_FLAG}=`;
  const value = argv.find((a) => a.startsWith(flag))?.slice(flag.length);
  return value === undefined ? null : value.split(",").filter(Boolean);
}

interface Pi {
  on(event: "tool_call", handler: (e: { toolName?: string }) => { block: true; reason: string } | undefined): void;
  registerFlag(name: string, o: { type: "string"; description: string }): void;
}

export default function agentToolsExtension(pi: Pi): void {
  const list = agentTools(process.argv);
  if (!list) throw new Error(`omp was started without --${AGENT_TOOLS_FLAG}`);
  const allowed = new Set(list);
  pi.registerFlag(AGENT_TOOLS_FLAG, { type: "string", description: "The tools this LUCID agent may call" });
  pi.on("tool_call", (e) => allowed.has(e.toolName ?? "") ? undefined
    : { block: true, reason: `This agent may only use the tools on its list; "${e.toolName ?? ""}" is not one of them.` });
  markLoaded(pi, "agent_tools_extension");
}
