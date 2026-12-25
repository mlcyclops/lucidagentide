// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/agent/runner.ts — P-AGENT.4a (ADR-0133): materialize a compiled AgentBundle onto disk and produce
// the omp launch inputs to run it INSIDE LUCID. This is the seam P-AGENT.4b uses to actually spawn omp; it is
// kept PURE-of-omp (just fs + arg assembly) so it's unit-testable without a live model.
//
// A built agent runs with the mandatory security gate loaded FIRST (invariant #4), its tool list as an argument of
// LUCID's agent_tools_extension (P-GATE.2, ADR-0853; harness/launcher/omp_start.ts puts both in omp's arguments), and the
// agent's system prompt appended via `--append-system-prompt` (TAIL content, never the frozen prefix). The run's folder
// is the agent's to write in, so the bundle's own program file (for an exported agent) is not written there.
// The agent's requested egress patterns are surfaced for the caller to register with the network whitelist
// under the managed ceiling (fail-closed); the runner does not widen egress itself.

import { mkdirSync, writeFileSync } from "node:fs";
import { join, dirname } from "node:path";
import type { AgentBundle, AgentManifest } from "./compiler.ts";

export interface MaterializedRun {
  runDir: string;
  systemPromptPath: string;
  systemPrompt: string; // to append via omp `--append-system-prompt` (TAIL content)
  egress: string[]; // whitelist patterns the agent requests (caller registers under the managed ceiling)
  manifest: AgentManifest;
}

/** Write the bundle's text files under `runDir` and return the omp launch inputs. Directories are created as needed;
 *  nested file paths in the bundle are honored. Pure of omp — no process is spawned here. */
export function materializeBundle(bundle: AgentBundle, runDir: string): MaterializedRun {
  mkdirSync(runDir, { recursive: true });
  for (const f of bundle.files) {
    if (f.path === bundle.manifest.extension) continue;
    const p = join(runDir, f.path);
    mkdirSync(dirname(p), { recursive: true });
    writeFileSync(p, f.content);
  }
  return {
    runDir,
    systemPromptPath: join(runDir, "SYSTEM_PROMPT.md"),
    systemPrompt: bundle.systemPrompt,
    egress: bundle.manifest.egress,
    manifest: bundle.manifest,
  };
}
