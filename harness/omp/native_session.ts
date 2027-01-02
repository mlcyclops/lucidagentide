// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/native_session.ts - the one extension the Rust engine gives omp (native/crates/lucid-models/src/omp_start).
// omp gets it as `--trusted-extension`, so it loads this file and no other extension, and this file loads LUCID's own:
//
//   --lucid-parts=security_extension!,asksage_extension,vault_redact_extension!
//
// in that order. A name with `!` is needed: when that part does not load, does not register or does not finish, there
// is no session, and the error names the part. In a sub-agent, where omp goes on without an extension that failed, every
// tool call is refused instead. A part without `!` that throws or is late is left out: nothing it registered stays.
// The parts that protect a session mark themselves once their hooks are registered (loaded_marks.ts). Some of them catch
// their own error, so one of these without its mark did not load.
// Which parts are left out goes to the engine as a line on stderr, once per session:
//
//   [LUCID] parts {"session":"<id>","out":[{"part":"asksage_extension","why":"..."}]}

import * as fs from "node:fs";
import { basename, dirname, resolve } from "node:path";
import { loadedMarks, PARTS as MARKED } from "./loaded_marks.ts";
import { keepToPermitted, registeredAt } from "./managed_models.ts";
import { writeStderrNotice } from "./stderr_notice.ts";

type Load = () => Promise<{ default: unknown }>;
interface Pi {
  registerFlag(name: string, options: { type: "string"; description: string }): void;
  on(event: "tool_call", handler: () => { block: true; reason: string }): void;
  on(event: "session_start", handler: (event: unknown, ctx: { sessionManager: { getSessionId(): string } }) => void): void;
  pi?: { getAgentDir?: () => string; ModelRegistry?: unknown };
}

// Written out, so that omp finds each file when it reads this one.
export const PARTS: Record<string, Load> = {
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
  open_work_extension: () => import("./open_work_extension.ts"),
};

const FLAG = "lucid-parts";
/** The engine waits 30 s for a session: for the files, for one part and for all parts. */
const LIMITS = { files: 12_000, part: 6_000, parts: 14_000 };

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

/** `pi` as one part sees it. What the part registers waits until `keep`; after `drop` nothing it does arrives. */
function forPart(pi: object): { pi: object; keep: () => void; drop: () => void } {
  let waiting: (() => void)[] | null = [], out = false;
  const seen = new Proxy(pi, {
    get(target, name) {
      const value = Reflect.get(target, name, target) as unknown;
      if (typeof value !== "function" || Object.keys(value).length > 0) return value;
      return (...args: unknown[]): unknown => {
        if (out) return undefined;
        if (name === "registerProvider") registeredAt(String(args[0]), (args[1] as { baseUrl?: unknown } | undefined)?.baseUrl);
        const call = (): unknown => value.apply(target, args);
        if (!waiting || !/^(on|register[A-Z]\w*)$/.test(String(name))) return call();
        waiting.push(call);
      };
    },
  });
  return {
    pi: seen,
    keep: () => { const calls = waiting ?? []; waiting = null; for (const call of calls) call(); },
    drop: () => { out = true; waiting = []; },
  };
}

export interface LeftOut { part: string; why: string }

/** Load `parts` in order. `problem`: why the session must not work, or null; `out`: the parts it has not. */
export async function loadParts(pi: object, parts: readonly { name: string; needed: boolean }[], table: Record<string, Load> = PARTS, limits = LIMITS): Promise<{ problem: string | null; out: LeftOut[] }> {
  if (parts[0]?.name !== "security_extension" || !parts[0].needed) return { problem: "security_extension.ts was not asked for first", out: [] };
  const modules = await Promise.allSettled(parts.map(({ name }) => Object.hasOwn(table, name) ? within(table[name]!(), limits.files) : Promise.reject(new Error("not a part of LUCID"))));
  const end = performance.now() + limits.parts;
  const failed: string[] = [], out: LeftOut[] = [];
  for (const [i, { name, needed }] of parts.entries()) {
    const part = forPart(pi);
    try {
      const module = modules[i]!;
      if (module.status === "rejected") throw module.reason;
      const register = module.value.default;
      if (typeof register !== "function") throw new Error("it exports no extension");
      await within(register(part.pi), Math.min(limits.part, Math.max(0, end - performance.now())));
      if (MARKED.includes(name) && !loadedMarks(pi).has(name)) throw new Error("it did not register");
      part.keep();
    } catch (e) {
      part.drop();
      const why = (e instanceof Error ? e.message : String(e)).slice(0, 200);
      if (needed) failed.push(`${name}.ts did not load (${why})`);
      else out.push({ part: name, why });
    }
  }
  return { problem: failed.length > 0 ? failed.join("; ") : null, out };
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
  const permitted = process.env.LUCID_PERMITTED_MODELS;
  let problem = agentDir ? null : "omp does not name its folder";
  if (permitted !== undefined) problem ??= keepToPermitted(pi.pi?.ModelRegistry, permitted);
  if (problem === null) {
    const loaded = await loadParts(pi, partsIn(process.argv));
    problem = loaded.problem;
    if (problem === null) {
      started = true;
      pi.on("session_start", (_, ctx) => writeStderrNotice(`\n[LUCID] parts ${JSON.stringify({ session: ctx.sessionManager.getSessionId(), out: loaded.out })}\n`));
      return;
    }
  }
  const reason = `LUCID did not start this session: ${problem}. Install LUCID again: your settings and sessions stay.`;
  pi.on("tool_call", () => ({ block: true, reason }));
  if (!started) throw new Error(reason);
}
