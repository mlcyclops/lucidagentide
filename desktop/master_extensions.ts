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
import { AGENT_BUILDER_POLICY, BUILD_POLICY, DATA_INTEGRATION_POLICY, DELEGATION_POLICY, ENGAGEMENT_POLICY, JEV_POLICY, PREVIEW_POLICY, SLASH_COMMAND_POLICY } from "../harness/prompt/assembler.ts";

/** The master session's `--append-system-prompt` text: byte-stable layer-3 policy, no per-session bytes (no time,
 *  folder, session id or agent name), so it caches. The GUI master and an engine-attached `lucid tui` pass this one
 *  constant. It starts with the launcher's APPENDED_POLICY (DELEGATION then BUILD), which an unattached TUI passes. */
export const MASTER_APPENDED_POLICY = `${DELEGATION_POLICY}\n\n${BUILD_POLICY}\n\n${PREVIEW_POLICY}\n\n${ENGAGEMENT_POLICY}\n\n${AGENT_BUILDER_POLICY}\n\n${SLASH_COMMAND_POLICY}\n\n${DATA_INTEGRATION_POLICY}\n\n${JEV_POLICY}`;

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
const TABLE: readonly { id: ExtId; file: string; needs?: readonly Need[]; always?: true }[] = [
  { id: "gate", file: "" },
  { id: "mcp_result_gate", file: "mcp_result_gate.ts" },
  // `always`: the GUI master passed these two without an existence check (fail-soft providers); kept so.
  { id: "asksage", file: "asksage_extension.ts", always: true },
  { id: "azure_entra", file: "azure_entra_extension.ts", always: true },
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
    if (!reason && (!p || (!exists(p) && !(e.always && o.surface === "gui")))) reason = "missing file";
    if (reason) { omitted.push({ id: e.id, reason }); continue; }
    args.push("-e", p!);
    ids.push(e.id);
  }
  return { args, ids, omitted };
}

/** The engine env vars dev.ts sets for the master child after it binds (the extensions' loopback URLs and the
 *  Creator flag). Kept in step with dev.ts by master_extensions.test.ts, which reads dev.ts. */
export const MASTER_ENGINE_ENV: readonly string[] = [
  "LUCID_BROWSER_URL", "LUCID_CHECKIN_PEERS_URL", "LUCID_CHECKIN_REPLY_URL", "LUCID_CHECKIN_SEND_URL",
  "LUCID_CHECKOUT_GATE_URL", "LUCID_CHECKOUT_WRITE_URL", "LUCID_DESIGN_MANIFEST_URL", "LUCID_DESIGN_OPS_URL",
  "LUCID_DESIGN_RESULT_URL", "LUCID_DEV_URL", "LUCID_DRIFT_CALL_URL", "LUCID_DRIFT_LIBRARY_URL", "LUCID_DRIFT_STATUS_URL",
  "LUCID_FLEET_STATUS_URL", "LUCID_GIT_URL", "LUCID_IMG2THREEJS", "LUCID_INTERJECT_URL", "LUCID_JUDGMENT_URL",
  "LUCID_KB_RETRIEVE_URL", "LUCID_KG_RECALL_URL", "LUCID_KG_RETAIN_URL", "LUCID_OPENFILM_JOB_URL",
  "LUCID_OPENFILM_LOOK_URL", "LUCID_OPENFILM_RENDER_URL", "LUCID_PREVIEW_ACT_URL", "LUCID_PREVIEW_INSPECT_URL",
  "LUCID_PREVIEW_OPEN_URL", "LUCID_PREVIEW_SHOT_URL", "LUCID_SANDBOX_GRANT_URL", "LUCID_STREAM_BEAT_URL",
  "LUCID_TOOL_META_URL", "LUCID_USAGE_REPORT_URL", "LUCID_WEB_READ_URL",
];

/** The MASTER_ENGINE_ENV entries present in `env`. */
export function masterEngineEnv(env: Readonly<Record<string, string | undefined>>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const k of MASTER_ENGINE_ENV) { const v = env[k]; if (typeof v === "string") out[k] = v; }
  return out;
}
