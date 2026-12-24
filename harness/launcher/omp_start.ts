// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/launcher/omp_start.ts - the one place that says which extensions an omp session of LUCID has (P-GATE.2,
// ADR-0853). Chat, side completions, fleet lanes, scheduled jobs, built agents and the `lucid` launcher all take their
// extension and settings arguments from sessionArgs().
//
//   - omp gets the files as `--trusted-extension`: exactly these load, nothing from the user's omp folder, the project
//     folder or omp plugins, and a file that does not load ends the session.
//   - The extensions that protect a session go in one by one. The others go in by name through
//     convenience_extensions.ts, which leaves out one that does not load.
//   - The order is fixed: the security gate first, the vault redaction after every extension that can write into a tool
//     result, the session guard last.
//   - session_config.yml is the last settings file, so no other settings file wins over it. Right before it comes the
//     file with the session's rules for bash commands (bash_rules.ts), made at each start.
//   - No file outside LUCID's own folder is program code of a session. A built agent's tool list is an argument.

import { existsSync } from "node:fs";
import { basename, join } from "node:path";
import { protectionRefusal, REPAIR } from "../omp/protection_refusal.ts";
import { installFolders } from "../runs/sandbox_exec.ts";
import { bashRulesFile } from "./bash_rules.ts";

/** The extensions that protect a session, in the order they register around the convenience ones. */
const BEFORE = ["security_extension", "mcp_result_gate", "checkin_extension", "commit_gate_extension", "agent_tools_extension"] as const;
export type Protecting = (typeof BEFORE)[number] | "vault_redact_extension";

export interface SessionStart {
  /** The folder that holds `harness/omp`. */
  repo: string;
  /** The folder the session works in: its settings can bring rules for bash commands. */
  workspace: string;
  /** Who asks about a bash command. "always": omp asks LUCID (or the editor) about each one. "as set": a terminal or a
   *  run without a person, where omp asks only when the user's own settings say so. */
  asks: "always" | "as set";
  /** The protecting extensions of this kind of session, beside the security gate, which every session has. */
  protects: readonly Exclude<Protecting, "security_extension">[];
  /** Names from the table in convenience_extensions.ts, in the order they register. */
  convenience: readonly string[];
  /** A built agent's tool list, with `agent_tools_extension` among `protects`. */
  agentTools?: readonly string[];
  /** Settings files (`--config`) in order; the session's own follow them. */
  configs?: readonly string[];
  /** The approval mode the user names for this start (`lucid --yolo`): it goes before the one in the settings. */
  mode?: string;
  /** Settings files the user names after LUCID's arguments (`lucid --config x`): read for rules, not passed. */
  userConfigs?: readonly string[];
}

const configArgs = (files: readonly string[]): string[] => files.flatMap((p) => ["--config", p]);

/** The settings files that go after every other one. */
export function lastConfigs(s: Pick<SessionStart, "repo" | "workspace" | "asks" | "mode" | "configs" | "userConfigs">): string[] {
  const rules = bashRulesFile({ workspace: s.workspace, asks: s.asks, mode: s.mode, configs: [...(s.configs ?? []), ...(s.userConfigs ?? [])] });
  return configArgs([...(rules ? [rules] : []), join(s.repo, "harness", "omp", "session_config.yml")]);
}

/** The omp arguments for a session's extensions and settings. Throws, with the text for the user, when a file the
 *  session needs is not on disk. */
export function sessionArgs(s: SessionStart, exists: (p: string) => boolean = existsSync): string[] {
  const own = (name: string): string => join(s.repo, "harness", "omp", `${name}.ts`);
  const trusted = [
    ...BEFORE.filter((n) => n === "security_extension" || s.protects.includes(n)).map(own),
    own("convenience_extensions"),
    ...(s.protects.includes("vault_redact_extension") ? [own("vault_redact_extension")] : []),
    own("session_guard_extension"),
  ];
  const settings = join(s.repo, "harness", "omp", "session_config.yml");
  const absent = [...trusted, settings].filter((p) => !exists(p));
  // Without the gate LUCID may not have found its folder, and then every file is absent.
  if (absent.length > 0) throw new Error(protectionRefusal((absent[0] === trusted[0] ? absent.slice(0, 1) : absent).map((p) => basename(p))));
  const tools = s.protects.includes("agent_tools_extension") ? s.agentTools : undefined;
  if (s.protects.includes("agent_tools_extension") && (!tools || tools.some((t) => t === "" || t.includes(",")))) {
    throw new Error("LUCID did not start this agent: its tool list is missing or has a name omp cannot have. Open the agent in the Agent Builder and save it again.");
  }
  return [
    ...trusted.flatMap((p) => ["--trusted-extension", p]),
    ...(tools ? [`--${AGENT_TOOLS_FLAG}=${tools.join(",")}`] : []),
    ...(s.convenience.length > 0 ? ["--lucid-extensions", s.convenience.join(",")] : []),
    ...configArgs(s.configs ?? []),
    ...lastConfigs(s),
  ];
}

/** The flag agent_tools_extension.ts reads. Not imported from there: a start names that file when it is missing. */
const AGENT_TOOLS_FLAG = "lucid-agent-tools";

type Kind = Pick<SessionStart, "protects" | "convenience" | "asks">;
const ALL: Kind["protects"] = ["mcp_result_gate", "checkin_extension", "commit_gate_extension", "vault_redact_extension"];
/** AskSage (ADR-0007) and Azure sign-in (ADR-0504): each does nothing until its own settings ask for it. */
const PROVIDERS = ["asksage_extension", "azure_entra_extension"];
/** Reports a session sends its engine: the real tool names, a sign of life during long calls, rate limits. After every
 *  extension that registers a tool. */
const LANE_REPORTS = ["stream_beat_extension", "usage_capture_extension"];

/** The chat. interject_extension comes after the gates, so the operator's notes stay outside the untrusted envelope.
 *  Only the chat has the tools that need the app's window or a single owner: preview, agent builder, slash commands,
 *  fleet status, folder grants, the browser, the secret dialog and the Creator editors. The last ones do nothing
 *  without the URL their feature sets. */
export function chatSession(o: { codeGraph: boolean }): Kind {
  return {
    protects: ALL,
    asks: "always",
    convenience: [
      ...PROVIDERS, "preview_extension", ...(o.codeGraph ? ["codegraph_extension"] : []), "knowledge_extension", "artifact_tools_extension",
      "agent_builder_extension", "slash_command_extension", "fleet_extension", "sandbox_grant_extension", "interject_extension",
      "browser_extension", "secret_intake_extension", "design_extension", "drift_extension", "openfilm_extension", "img2threejs_extension",
      "tool_meta_extension", "judgment_extension", ...LANE_REPORTS,
    ],
  };
}

/** A fleet lane, and a scheduled job, which runs in one. */
export const LANE_SESSION: Kind = { protects: ALL, asks: "always", convenience: [...PROVIDERS, "artifact_tools_extension", "interject_extension", ...LANE_REPORTS] };

/** A side completion: text only, on its own omp. None of these registers a tool. It inherits the engine's environment,
 *  so it has the redaction. */
export const SIDE_SESSION: Kind = { protects: ["vault_redact_extension"], asks: "always", convenience: PROVIDERS };

/** `lucid acp` and the browser panel's session; `lucid tui` asks as the user's omp settings say. */
export const TERMINAL_SESSION: Kind = { protects: ["mcp_result_gate"], asks: "always", convenience: PROVIDERS };

/** One run of a built agent (omp's RPC mode without a person), with nobody to answer a question. */
export const AGENT_SESSION: Kind = { protects: ["agent_tools_extension", "mcp_result_gate", "vault_redact_extension"], asks: "as set", convenience: ["azure_entra_extension"] };

/** installFolders for a start. Throws, with the text for the user, when one of them is not on disk. */
export function installedFolders(repoRoot: string, bunBin: string | undefined, copy?: string): string[] {
  const folders = installFolders(repoRoot, bunBin, copy);
  const gone = folders.find((p) => !existsSync(p));
  if (gone) throw new Error(`LUCID did not start this session: its own folder ${gone} is not there. ${REPAIR}`);
  return folders;
}
