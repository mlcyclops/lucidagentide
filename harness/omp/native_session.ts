// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/native_session.ts - the one extension the Rust engine gives omp (native/crates/lucid-models/src/omp_start).
// omp gets it as `--trusted-extension`, so it loads this file and no other extension, and this file loads LUCID's own:
//
//   --lucid-parts=security_extension!,asksage_extension,vault_redact_extension!
//
// in that order. A name with `!` is needed: when that part does not load, does not register or does not finish, there
// is no session, and the error names the part. In a sub-agent, where omp goes on without an extension that failed, every
// tool call is refused instead. A part without `!` is left out and named on stderr.

import * as fs from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { writeStderrNotice } from "./stderr_notice.ts";

type Load = () => Promise<{ default: unknown }>;
interface Pi {
  registerFlag(name: string, options: { type: "string"; description: string }): void;
  on(event: "tool_call", handler: () => { block: true; reason: string }): void;
  pi?: { getAgentDir?: () => string };
}

// Written out, so that omp finds each file when it reads this one.
const PARTS: Record<string, Load> = {
  security_extension: () => import("./security_extension.ts"),
  mcp_result_gate: () => import("./mcp_result_gate.ts"),
  checkin_extension: () => import("./checkin_extension.ts"),
  commit_gate_extension: () => import("./commit_gate_extension.ts"),
  vault_redact_extension: () => import("./vault_redact_extension.ts"),
  refuse_tools_extension: () => import("./refuse_tools_extension.ts"),
  asksage_extension: () => import("./asksage_extension.ts"),
  azure_entra_extension: () => import("./azure_entra_extension.ts"),
  preview_extension: () => import("./preview_extension.ts"),
  codegraph_extension: () => import("./codegraph_extension.ts"),
  knowledge_extension: () => import("./knowledge_extension.ts"),
  artifact_tools_extension: () => import("./artifact_tools_extension.ts"),
  agent_builder_extension: () => import("./agent_builder_extension.ts"),
  slash_command_extension: () => import("./slash_command_extension.ts"),
  fleet_extension: () => import("./fleet_extension.ts"),
  sandbox_grant_extension: () => import("./sandbox_grant_extension.ts"),
  interject_extension: () => import("./interject_extension.ts"),
  browser_extension: () => import("./browser_extension.ts"),
  secret_intake_extension: () => import("./secret_intake_extension.ts"),
  design_extension: () => import("./design_extension.ts"),
  drift_extension: () => import("./drift_extension.ts"),
  openfilm_extension: () => import("./openfilm_extension.ts"),
  img2threejs_extension: () => import("./img2threejs_extension.ts"),
  tool_meta_extension: () => import("./tool_meta_extension.ts"),
  judgment_extension: () => import("./judgment_extension.ts"),
  stream_beat_extension: () => import("./stream_beat_extension.ts"),
  usage_capture_extension: () => import("./usage_capture_extension.ts"),
};

const FLAG = "lucid-parts";
/** The engine waits 30 s for a session. */
const IMPORT_MS = 12_000, NEEDED_MS = 6_000, OPTIONAL_MS = 1_500;

/** PURE: the parts omp's arguments name, in order. */
export function partsIn(argv: readonly string[]): { name: string; needed: boolean }[] {
  const list = argv.find((a) => a.startsWith(`--${FLAG}=`))?.slice(FLAG.length + 3) ?? "";
  return list.split(",").filter(Boolean).map((p) => ({ name: p.replace(/!$/, ""), needed: p.endsWith("!") }));
}

async function within<T>(work: Promise<T> | T, ms: number): Promise<T> {
  const late = Promise.withResolvers<never>();
  const timer = setTimeout(() => late.reject(new Error("it did not finish in time")), ms);
  try { return await Promise.race([work, late.promise]); } finally { clearTimeout(timer); }
}

/** Load `parts` in order. Returns why the session must not work, or null. */
export async function loadParts(pi: object, parts: readonly { name: string; needed: boolean }[], table: Record<string, Load> = PARTS): Promise<string | null> {
  if (parts[0]?.name !== "security_extension" || !parts[0].needed) return "security_extension.ts was not asked for first";
  const modules = await Promise.allSettled(parts.map(({ name }) => Object.hasOwn(table, name) ? within(table[name]!(), IMPORT_MS) : Promise.reject(new Error("not a part of LUCID"))));
  const failed: string[] = [];
  for (const [i, { name, needed }] of parts.entries()) {
    try {
      const module = modules[i]!;
      if (module.status === "rejected") throw module.reason;
      const register = module.value.default;
      if (typeof register !== "function") throw new Error("it exports no extension");
      await within(register(pi), needed ? NEEDED_MS : OPTIONAL_MS);
    } catch (e) {
      const why = `${name}.ts did not load (${(e instanceof Error ? e.message : String(e)).slice(0, 200)})`;
      if (needed) failed.push(why);
      else writeStderrNotice(`\n[LUCID] left out: ${why}\n`);
    }
  }
  return failed.length > 0 ? failed.join("; ") : null;
}

const COMMANDS = Symbol.for("lucid.native.commandFolders");

/** omp imports `commands/<name>/index.ts` of the project and of the user's omp folder. In LUCID a slash command is a
 *  text file, so the listing of these two folders has plain files only. omp lists them again for each sub-agent. */
function textCommandsOnly(agentDir: string): void {
  const g = globalThis as { [COMMANDS]?: string };
  const installed = g[COMMANDS] !== undefined;
  g[COMMANDS] = resolve(agentDir);
  if (installed) return;
  const list = fs.promises.readdir as (...args: unknown[]) => Promise<unknown[]>;
  Object.assign(fs.promises, {
    readdir: async (...args: unknown[]): Promise<unknown[]> => {
      const entries = await list.apply(fs.promises, args);
      if (typeof args[0] !== "string" || basename(args[0]) !== "commands") return entries;
      const owner = dirname(resolve(args[0]));
      if (basename(owner) !== ".omp" && owner !== g[COMMANDS]) return entries;
      return entries.filter((e) => !(e instanceof fs.Dirent) || e.isFile());
    },
  });
}

// omp evaluates this file for a main session and calls the function again for each of its sub-agents.
let started = false;

export default async function nativeSession(pi: Pi): Promise<void> {
  pi.registerFlag(FLAG, { type: "string", description: "The parts of LUCID in this session" });
  const agentDir = pi.pi?.getAgentDir?.();
  if (agentDir) textCommandsOnly(agentDir);
  const problem = agentDir ? await loadParts(pi, partsIn(process.argv)) : "omp does not name its folder";
  if (problem === null) { started = true; return; }
  const reason = `LUCID did not start this session: ${problem}. Install LUCID again: your settings and sessions stay.`;
  pi.on("tool_call", () => ({ block: true, reason }));
  if (!started) throw new Error(reason);
}
