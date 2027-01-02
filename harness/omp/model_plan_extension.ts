// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/model_plan_extension.ts - P-MODEL.14 (ADR-0875): the `model_plan` tool.
//
// An orchestrating agent names its subagent tasks and gets back a model for each, what the plan should cost against
// leaving everything on the session's model, and what the user ought to hear first. The engine holds what that takes
// (the scorecard, the picker's models, prices, the user's setting), so this only asks it, at LUCID_MODEL_PLAN_URL.
//
// The guidance lives in this tool's description and answer, not in the system prompt: the delegation policy is part
// of the frozen prefix (AGENTS.md #6). It advises. Whether a subagent may be given a model at all stays the user's
// setting (ADR-0602), and omp refuses a model that setting does not cover.
//
// NEVER THROWS, and registers nothing outside LUCID.

import { engineFetch } from "./engine_channel.ts";
import { writeStderrNotice } from "./stderr_notice.ts";

/** Longer than the engine waits for a fresh scorecard (desktop/model_scorecard.ts WAIT_MS). */
const TIMEOUT_MS = 30_000;

interface ToolResult { content: { type: "text"; text: string }[]; isError?: boolean }
interface PluginApi {
  registerTool?: (def: {
    name: string; label: string; description: string; approval: string; parameters: unknown;
    execute: (toolCallId: string, params: unknown) => Promise<ToolResult>;
  }) => void;
}

// A JSON Schema literal: the shape omp's TypeBox shim emits, without depending on the shim being whole.
const PARAMETERS = {
  type: "object",
  properties: {
    tasks: {
      type: "array",
      description: "The subagent tasks you are about to spawn.",
      items: {
        type: "object",
        properties: {
          name: { type: "string", description: "Short name, as you will give it to the task tool." },
          kind: {
            type: "string", enum: ["explore", "build", "review", "design"],
            description: "explore: read, search and answer, no edits. build: edits files. review: judges someone's work. design: architecture or open-ended planning, or a build where a wrong answer is expensive.",
          },
          model: { type: "string", description: "Only when the user asked for a model by name: one exact provider/model id, to price it." },
        },
        required: ["name", "kind"],
      },
    },
  },
  required: ["tasks"],
};

const DESCRIPTION =
  "Pick a model for each subagent you are about to spawn, from how the models on offer actually did on this machine: " +
  "their own tool mistakes, how often tests passed after their edits, provider failures and cost. Returns a model per " +
  "task, the estimated cost against leaving every task on your own model, and any concern to raise. Call it before you " +
  "spawn two or more subagents, before any large delegated job, and when the user asks for a cheaper or better model. " +
  "Skip it for one small subagent. It spawns nothing. Tell the user the models and the cost before you act on it, and " +
  "wait for their answer when it says to.";

export default function modelPlanExtension(piRaw: unknown): void {
  try {
    const pi = piRaw as PluginApi; // omp's plugin API is not exported to us: the minimal surface, guarded below
    const url = (process.env.LUCID_MODEL_PLAN_URL ?? "").trim(), target = (process.env.LUCID_INTERJECT_TARGET ?? "").trim();
    if (typeof pi?.registerTool !== "function" || !url || !target) return;
    pi.registerTool({
      name: "model_plan", label: "Plan subagent models", description: DESCRIPTION, approval: "read", parameters: PARAMETERS,
      async execute(_id, params) {
        const text = (t: string, isError = false): ToolResult => ({ content: [{ type: "text", text: t }], ...(isError ? { isError } : {}) });
        try {
          const tasks = params && typeof params === "object" && "tasks" in params ? params.tasks : undefined;
          const r = await engineFetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ target, tasks }), signal: AbortSignal.timeout(TIMEOUT_MS) });
          const body = (await r.json().catch(() => null)) as { ok?: unknown; error?: unknown; data?: { text?: unknown } } | null; // an older engine answers in plain text
          if (r.ok && body?.ok === true && typeof body.data?.text === "string") return text(body.data.text);
          return text(`model_plan: ${typeof body?.error === "string" ? body.error : `the engine responded ${r.status}`}`, true);
        } catch (e) {
          return text(`model_plan is unavailable (${e instanceof Error ? e.message : String(e)}). Spawn without a \`model\`.`, true);
        }
      },
    });
  } catch (e) {
    writeStderrNotice(`\n[LucidAgentIDE] model_plan not registered: ${e instanceof Error ? e.message : String(e)}\n`);
  }
}
