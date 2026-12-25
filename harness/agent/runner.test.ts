// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/agent/runner.test.ts — P-AGENT.4a (ADR-0133): materialize a bundle + produce omp launch inputs.

import { test, expect, describe } from "bun:test";
import { mkdtempSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { materializeBundle } from "./runner.ts";
import { buildAgent } from "./compiler.ts";
import { newSpecId, SPEC_VERSION, type AgentSpec } from "./spec.ts";

function spec(over: Partial<AgentSpec> = {}): AgentSpec {
  const now = 1_700_000_000_000;
  return {
    spec_id: newSpecId(),
    spec_version: SPEC_VERSION,
    name: "researcher",
    mode: "built-agent",
    tools: ["web_search"],
    egress: ["*.example.com"],
    selfEdit: "individual",
    nodes: [
      { id: "a", kind: "prompt", label: "Plan", prompt: "Plan" },
      { id: "b", kind: "tool", label: "Search", tool: "web_search" },
    ],
    edges: [{ id: "e1", from: "a", to: "b" }],
    created_at: now,
    updated_at: now,
    ...over,
  };
}

describe("materializeBundle (P-AGENT.4a)", () => {
  test("writes the bundle's text files and returns the omp launch inputs", () => {
    const dir = mkdtempSync(join(tmpdir(), "agent-run-"));
    try {
      const run = materializeBundle(buildAgent(spec()), join(dir, "run1"));
      // text only: the run's folder has no program file, the tool list is an argument of omp (agent_tools_extension.ts)
      expect(readdirSync(run.runDir).sort()).toEqual(["SYSTEM_PROMPT.md", "manifest.json", "spec.json"]);
      // the system prompt is TAIL content to be appended, and egress is surfaced for the caller
      expect(run.systemPrompt).toContain('You are "researcher"');
      expect(run.egress).toEqual(["*.example.com"]);
    } finally {
      rmSync(dir, { recursive: true, force: true });
    }
  });
});
