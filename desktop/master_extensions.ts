// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
//
// P-TUI.1 (ADR-0868): what an engine-attached `lucid tui` shares with the GUI master omp session. Which extensions a
// session has is harness/launcher/omp_start.ts (P-GATE.2, ADR-0853); the GUI master is its chatSession and an attached
// TUI is that same session minus the documented exclusions, so the two cannot drift. Pure: no dev.ts / acp_backend
// imports.
import { DELEGATION_POLICY, AGENT_BUILDER_POLICY, BUILD_POLICY, DATA_INTEGRATION_POLICY, ENGAGEMENT_POLICY, JEV_POLICY, PREVIEW_POLICY, SLASH_COMMAND_POLICY } from "../harness/prompt/assembler.ts";
import { chatSession, type SessionStart } from "../harness/launcher/omp_start.ts";

/** The master session's `--append-system-prompt` text: byte-stable layer-3 policy, no per-session bytes (no time,
 *  folder, session id or agent name), so it caches. The GUI master and an engine-attached `lucid tui` pass this one
 *  constant. It starts with the launcher's APPENDED_POLICY (DELEGATION then BUILD), which an unattached TUI passes. */
export const MASTER_APPENDED_POLICY = `${DELEGATION_POLICY}\n\n${BUILD_POLICY}\n\n${PREVIEW_POLICY}\n\n${ENGAGEMENT_POLICY}\n\n${AGENT_BUILDER_POLICY}\n\n${SLASH_COMMAND_POLICY}\n\n${DATA_INTEGRATION_POLICY}\n\n${JEV_POLICY}`;

/** Never loaded by a TUI master, whatever the engine:
 *  - sandbox_grant: sandbox_grant_dir widens the GUI master's OWN sandbox through the engine's grant dialog
 *    (acp_backend askSandboxGrant); a TUI omp is not that sandboxed child, so the grant would land nowhere.
 *  - secret_intake: request_secret's dialog rides the master turn's event stream (acp_backend
 *    requestSecretDialog, fed by secret_routes `emit`), and its URL + master-only token ride only the GUI
 *    master's spawn env (secret_routes masterSecretRequestEnv). The engine runs no session for a TUI.
 *  - open_work: it tells the engine what the chat's omp still has open, so the engine can stop an idle chat omp
 *    (docs/parity/lean-start.md). A TUI's omp is the terminal's, not the engine's to stop. */
export const TUI_EXCLUDED: Readonly<Record<string, string>> = {
  sandbox_grant_extension: "tui: grants widen the GUI master's own sandbox",
  secret_intake_extension: "tui: the dialog rides the GUI master turn's event stream",
  open_work_extension: "tui: the engine stops only its own chat omp",
};
/** Need the GUI window (Electron main): off on a headless engine. */
const NEEDS_MAIN = ["browser_extension", "secret_intake_extension"];
/** Need a Creator build. */
const NEEDS_CREATOR = ["design_extension", "drift_extension", "openfilm_extension", "img2threejs_extension"];

export interface CliMasterOpts { hasMain: boolean; creator: boolean; codeGraph: boolean }
export interface CliMasterSession {
  protects: SessionStart["protects"];
  convenience: string[];
  /** The chat session's extensions this TUI does not load, each with why. */
  omitted: { name: string; reason: string }[];
}

/** The engine-attached TUI's session: the GUI master's chatSession, minus TUI_EXCLUDED and what the engine lacks. */
export function cliMasterSession(o: CliMasterOpts): CliMasterSession {
  const chat = chatSession({ codeGraph: o.codeGraph });
  const convenience: string[] = [];
  const omitted: { name: string; reason: string }[] = [];
  for (const name of chat.convenience) {
    const reason = NEEDS_MAIN.includes(name) && !o.hasMain ? "headless engine (no GUI window)"
      : NEEDS_CREATOR.includes(name) && !o.creator ? "not a Creator build"
      : TUI_EXCLUDED[name] ?? null;
    if (reason) omitted.push({ name, reason }); else convenience.push(name);
  }
  return { protects: chat.protects, convenience, omitted };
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
  "LUCID_TOOL_APPROVAL_URL", "LUCID_TOOL_META_URL", "LUCID_USAGE_REPORT_URL", "LUCID_WEB_READ_URL",
];

/** The MASTER_ENGINE_ENV entries present in `env`. */
export function masterEngineEnv(env: Readonly<Record<string, string | undefined>>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const k of MASTER_ENGINE_ENV) { const v = env[k]; if (typeof v === "string") out[k] = v; }
  return out;
}
