// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-TUI.1: the GUI master's -e argv from the shared table is the argv acp_backend built by hand before it, and the
// engine env list matches the variables dev.ts sets.

import { expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { MASTER_ENGINE_ENV, masterExtensionArgs } from "./master_extensions.ts";

const GATE = "/r/harness/omp/security_extension.ts";
const asset = (f: string): string => `/r/harness/omp/${f}`;

/** acp_backend.ts start() before P-TUI.1: every entry present when its file exists, codegraph when opted in. */
function oldArgv(exists: (p: string) => boolean, codegraph: boolean): string[] {
  const e = (f: string, on = true): string[] => (on && exists(asset(f)) ? ["-e", asset(f)] : []);
  return [
    "-e", GATE, ...e("mcp_result_gate.ts"), "-e", asset("asksage_extension.ts"), "-e", asset("azure_entra_extension.ts"),
    ...e("preview_extension.ts"), ...e("codegraph_extension.ts", codegraph), ...e("knowledge_extension.ts"), ...e("artifact_tools_extension.ts"),
    ...e("agent_builder_extension.ts"), ...e("slash_command_extension.ts"), ...e("fleet_extension.ts"), ...e("sandbox_grant_extension.ts"),
    ...e("interject_extension.ts"), ...e("checkin_extension.ts"), ...e("commit_gate_extension.ts"), ...e("browser_extension.ts"),
    ...e("secret_intake_extension.ts"), ...e("design_extension.ts"), ...e("drift_extension.ts"), ...e("openfilm_extension.ts"),
    ...e("img2threejs_extension.ts"), ...e("tool_meta_extension.ts"), ...e("judgment_extension.ts"), ...e("stream_beat_extension.ts"),
    ...e("usage_capture_extension.ts"), ...e("vault_redact_extension.ts"),
  ];
}

test("the GUI master argv (as acp_backend calls it) is byte-identical to the hand-built argv it replaced", () => {
  for (const codegraph of [true, false]) {
    for (const missing of [null, "knowledge_extension.ts", "browser_extension.ts", "design_extension.ts", "asksage_extension.ts"]) {
      const exists = (p: string): boolean => missing === null || !p.endsWith(missing);
      const now = masterExtensionArgs({ gate: GATE, surface: "gui", hasMain: true, creator: true, codeGraphAgent: codegraph, asset, exists }).args;
      expect(now).toEqual(oldArgv(exists, codegraph));
    }
  }
});

test("acp_backend passes hasMain and creator as true (the GUI argv does not depend on them)", () => {
  const src = readFileSync(join(import.meta.dir, "acp_backend.ts"), "utf8");
  expect(src).toMatch(/masterExtensionArgs\(\{ gate: GATE, surface: "gui", hasMain: true, creator: true,/);
});

test("MASTER_ENGINE_ENV is exactly the LUCID_* variables dev.ts sets for the master child", () => {
  const dev = readFileSync(join(import.meta.dir, "dev.ts"), "utf8");
  const set = new Set([...dev.matchAll(/process\.env\.(LUCID_[A-Z0-9_]+) = /g)].map((m) => m[1]!));
  set.delete("LUCID_ENGINE_NONCE"); // the engine's own handshake nonce, not a child's
  expect([...MASTER_ENGINE_ENV].sort()).toEqual([...set].sort());
});
