// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-TUI.1: the ONE ordered table of the master omp session's `-e` extensions. The GUI master
// (acp_backend start()) and an engine-attached `lucid tui` both build their argv from it, so the two
// cannot drift. Pure: no dev.ts / acp_backend imports. Per-extension rationale lives with each extension
// in harness/omp/; the rules here are only "who gets it".
//
// The gate is a required string and always first: a caller with no gate path REFUSES the spawn
// (invariant 3, fail-closed, ADR-0356) instead of calling this. Every other entry is fail-soft.
import { existsSync } from "node:fs";

export type ExtSurface = "gui" | "tui";
export type ExtId = "gate" | "mcp_result_gate" | "asksage" | "azure_entra" | "preview" | "codegraph" | "knowledge"
  | "artifact_tools" | "agent_builder" | "slash_command" | "fleet" | "sandbox_grant" | "interject" | "checkin"
  | "commit_gate" | "browser" | "secret_intake" | "design" | "drift" | "openfilm" | "img2threejs" | "tool_meta"
  | "judgment" | "stream_beat" | "usage_capture" | "vault_redact";

export interface MasterExtOpts {
  gate: string;
  surface: ExtSurface;
  hasMain: boolean;
  creator: boolean;
  codeGraphAgent: boolean;
  asset: (file: string) => string | null;
  exists?: (p: string) => boolean;
}
export interface MasterExtPlan { args: string[]; ids: ExtId[]; omitted: { id: ExtId; reason: string }[] }

/** Never loaded by a TUI master:
 *  - sandbox_grant: sandbox_grant_dir widens the GUI master's OWN sandbox through the engine's grant dialog
 *    (acp_backend askSandboxGrant); a TUI omp is not that sandboxed child, so the grant would land nowhere.
 *  - secret_intake: request_secret's dialog rides the master turn's event stream (acp_backend
 *    requestSecretDialog, fed by secret_routes `emit`), and its URL + master-only token ride only the GUI
 *    master's spawn env (secret_routes masterSecretRequestEnv). The engine runs no session for a TUI. */
export const TUI_EXCLUDED: readonly ExtId[] = ["sandbox_grant", "secret_intake"];

type Need = "codegraph" | "main" | "creator";
// Order is the master argv order (gate first, vault_redact last: it rewrites what every hook produced).
const TABLE: readonly { id: ExtId; file: string; needs?: readonly Need[] }[] = [
  { id: "gate", file: "" },
  { id: "mcp_result_gate", file: "mcp_result_gate.ts" },
  { id: "asksage", file: "asksage_extension.ts" },
  { id: "azure_entra", file: "azure_entra_extension.ts" },
  { id: "preview", file: "preview_extension.ts" },
  { id: "codegraph", file: "codegraph_extension.ts", needs: ["codegraph"] },
  { id: "knowledge", file: "knowledge_extension.ts" },
  { id: "artifact_tools", file: "artifact_tools_extension.ts" },
  { id: "agent_builder", file: "agent_builder_extension.ts" },
  { id: "slash_command", file: "slash_command_extension.ts" },
  { id: "fleet", file: "fleet_extension.ts" },
  { id: "sandbox_grant", file: "sandbox_grant_extension.ts" },
  { id: "interject", file: "interject_extension.ts" },
  { id: "checkin", file: "checkin_extension.ts" },
  { id: "commit_gate", file: "commit_gate_extension.ts" },
  { id: "browser", file: "browser_extension.ts", needs: ["main"] },
  { id: "secret_intake", file: "secret_intake_extension.ts", needs: ["main"] },
  { id: "design", file: "design_extension.ts", needs: ["creator"] },
  { id: "drift", file: "drift_extension.ts", needs: ["creator"] },
  { id: "openfilm", file: "openfilm_extension.ts", needs: ["creator"] },
  { id: "img2threejs", file: "img2threejs_extension.ts", needs: ["creator"] },
  { id: "tool_meta", file: "tool_meta_extension.ts" },
  { id: "judgment", file: "judgment_extension.ts" },
  { id: "stream_beat", file: "stream_beat_extension.ts" },
  { id: "usage_capture", file: "usage_capture_extension.ts" },
  { id: "vault_redact", file: "vault_redact_extension.ts" },
];

const TUI_WHY: Partial<Record<ExtId, string>> = {
  sandbox_grant: "tui: grants widen the GUI master's own sandbox",
  secret_intake: "tui: the dialog rides the GUI master turn's event stream",
};

export function masterExtensionArgs(o: MasterExtOpts): MasterExtPlan {
  const exists = o.exists ?? existsSync;
  const args = ["-e", o.gate];
  const ids: ExtId[] = ["gate"];
  const omitted: { id: ExtId; reason: string }[] = [];
  for (const e of TABLE.slice(1)) {
    let reason: string | null = null;
    if (e.needs?.includes("codegraph") && !o.codeGraphAgent) reason = "codegraph agent off";
    else if (e.needs?.includes("main") && !o.hasMain) reason = "headless engine (no GUI window)";
    else if (e.needs?.includes("creator") && !o.creator) reason = "not a Creator build";
    else if (o.surface === "tui" && TUI_EXCLUDED.includes(e.id)) reason = TUI_WHY[e.id]!;
    const p = reason ? null : o.asset(e.file);
    if (!reason && (!p || !exists(p))) reason = "missing file";
    if (reason) { omitted.push({ id: e.id, reason }); continue; }
    args.push("-e", p!);
    ids.push(e.id);
  }
  return { args, ids, omitted };
}

const URL_VALUE = /^https?:\/\//i;
/** The engine env a master child inherits: every LUCID_* var whose value is an http(s) URL (dev.ts sets
 *  each extension's token'd loopback URL, LUCID_DEV_URL included, this way) plus the LUCID_IMG2THREEJS flag. */
export function masterEngineEnv(env: Readonly<Record<string, string | undefined>>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [k, v] of Object.entries(env)) {
    if (!k.startsWith("LUCID_") || typeof v !== "string") continue;
    if (URL_VALUE.test(v) || k === "LUCID_IMG2THREEJS") out[k] = v;
  }
  return out;
}
