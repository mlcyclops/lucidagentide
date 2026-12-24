// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/protection_refusal.ts - what the user reads when a session does not start because one of LUCID's
// protecting extensions is missing or did not load (P-GATE.2, ADR-0853). PURE. Shared by the engine, the launcher and
// session_guard_extension.ts, which runs inside omp, so every surface says the same words.

/** Every refusal to start an agent begins with "LUCID did not start" and has this sentence. */
export const REPAIR = "Reinstall LUCID to repair it: your settings and sessions stay.";

/** What each part is for, in the reader's words; its file name follows in brackets. */
const LABELS: Record<string, string> = {
  security_extension: "the security gate",
  mcp_result_gate: "the check of what MCP servers send",
  checkin_extension: "the check-in with other agents",
  commit_gate_extension: "the commit check",
  agent_tools_extension: "the agent's tool list",
  convenience_extensions: "the loader of LUCID's tools",
  vault_redact_extension: "the redaction of secrets",
  session_guard_extension: "the start check",
  "session_config.yml": "LUCID's omp settings",
  preview_extension: "the preview tools",
  codegraph_extension: "the code graph",
  knowledge_extension: "the knowledge graph tools",
  asksage_extension: "the AskSage sign-in",
  azure_entra_extension: "the Azure sign-in",
  artifact_tools_extension: "the tools for long results",
  agent_builder_extension: "the Agent Builder tools",
  slash_command_extension: "the tool that makes slash commands",
  fleet_extension: "the agent fleet status",
  sandbox_grant_extension: "the folder requests of the sandbox",
  interject_extension: "notes to a working agent",
  browser_extension: "the browser tools",
  secret_intake_extension: "the secret dialog",
  design_extension: "the design tools",
  drift_extension: "the video editing tools",
  openfilm_extension: "the film tools",
  img2threejs_extension: "the 3D model tools",
  tool_meta_extension: "the tool names in the activity list",
  judgment_extension: "the second opinion on answers",
  stream_beat_extension: "the sign of life during long calls",
  usage_capture_extension: "the usage meter",
  open_work_extension: "stopping the agent process while it is idle",
  token_speed_extension: "the token speed meter",
  lucid_theme_extension: "LUCID's terminal look",
  lucid_welcome_extension: "LUCID's terminal welcome",
};
export const partLabel = (name: string): string => LABELS[name] ? `${LABELS[name]} (${name})` : name.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, "?");

/** `names`: extension names, a file name with or without `.ts`. "foreign": files that are not LUCID's. "one of":
 *  one of them did not finish, and nobody can say which. "silent": the session did not report in time. */
export function protectionRefusal(names: readonly string[], why: "absent" | "foreign" | "one of" | "silent" = "absent"): string {
  if (names.length === 0) return `LUCID did not start this session: a part that protects it did not load. ${REPAIR}`;
  const list = names.map((n) => partLabel(n.replace(/\.ts$/, ""))).join(", ");
  if (why === "foreign") return `LUCID did not start this session: omp was given program code that is not LUCID's: ${list}. Start it without that option. ${REPAIR}`;
  if (why === "silent") return `LUCID did not start this session: it did not report in time: ${list}. Try again: on a busy computer a start can take too long. If that does not help: ${REPAIR}`;
  if (why === "one of" && names.length > 1) return `LUCID did not start this session: one of the parts that protect it did not finish loading: ${list}. ${REPAIR}`;
  return `LUCID did not start this session: ${names.length === 1 ? "a part that protects" : "parts that protect"} it did not load: ${list}. ${REPAIR}`;
}

/** The refusal inside an error omp reported, without omp's own words around it; null when the error is about
 *  something else. */
export function refusalIn(message: string): string | null {
  const at = message.indexOf("LUCID did not start ");
  const end = message.indexOf(REPAIR, at);
  if (at >= 0 && end >= 0) return message.slice(at, end + REPAIR.length);
  // A file that went away after the start: omp names its path.
  const gone = /Trusted extension must be (?:an existing module file|a module file, not a directory): .*?([^\\/\s"]+)\.ts/.exec(message);
  if (gone) return protectionRefusal([gone[1]!]);
  return /Trusted extension failed to load/.test(message) ? `LUCID did not start this session: one of its extensions did not load. ${REPAIR} (${message.slice(0, 300)})` : null;
}

const LEFT_OUT = "[LUCID_EXTENSION_LEFT_OUT] ";
/** The stderr line of convenience_extensions.ts for an extension that did not load, and its reader. */
export const leftOutLine = (x: { name: string; reason: string }): string => `\n${LEFT_OUT}${JSON.stringify(x)}\n`;
export function extensionLeftOut(line: string): { name: string; reason: string } | null {
  if (!line.startsWith(LEFT_OUT)) return null;
  try {
    const x: unknown = JSON.parse(line.slice(LEFT_OUT.length));
    return x && typeof x === "object" && "name" in x && "reason" in x ? { name: String(x.name), reason: String(x.reason) } : null;
  } catch { return null; }
}
