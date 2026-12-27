// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/convenience_extensions.ts - loads LUCID's extensions a session can do without (P-GATE.2, ADR-0853).
//
// omp ends a session when a trusted extension does not load. That is the rule for the extensions that protect a
// session, which omp gets one by one. The others (tools, meters, sign-ins, looks) come through this one file: one that
// does not load is left out, a line on stderr names it, and the session goes on. The start names the ones it wants
// (`--lucid-extensions a,b`, harness/launcher/omp_start.ts); a name that is not in the list below is not loaded.

import { markLoaded } from "./loaded_marks.ts";
import { leftOutLine } from "./protection_refusal.ts";
import { writeStderrNotice } from "./stderr_notice.ts";

type Factory = (pi: unknown) => unknown;
type Load = () => Promise<{ default: unknown }>;

/** The part of omp this one uses can be read once per process. */
const ONCE = ["judgment_extension"];
/** omp reads this file again for each main session; `load` runs for the first one only. */
function oncePerProcess(name: string, load: Load): ReturnType<Load> {
  const key = Symbol.for(`lucid.loaded.${name}`), g = globalThis as { [k: symbol]: ReturnType<Load> | undefined };
  return g[key] ??= load();
}

// Each import is written out so omp finds it when it reads this file and resolves omp's own packages in it.
const EXTENSIONS: Record<string, Load> = {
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
  token_speed_extension: () => import("./token_speed_extension.ts"),
  lucid_theme_extension: () => import("./lucid_theme_extension.ts"),
  lucid_welcome_extension: () => import("./lucid_welcome_extension.ts"),
};

export const CONVENIENCE_FLAG = "lucid-extensions";

/** PURE: the names after `--lucid-extensions` in omp's arguments. */
export function wantedExtensions(argv: readonly string[]): string[] {
  const at = argv.indexOf(`--${CONVENIENCE_FLAG}`);
  return at < 0 ? [] : (argv[at + 1] ?? "").split(",").filter(Boolean);
}

/** omp's API with every registration held back until `commit`, so an extension that fails half way leaves nothing. */
export function heldBack(pi: object): { api: object; commit: () => void } {
  const held: (() => void)[] = [];
  const api = new Proxy(pi, {
    get(target, key) {
      const value: unknown = Reflect.get(target, key, target);
      if (typeof value !== "function" || typeof key !== "string" || !/^(on|setLabel|register[A-Z]\w*)$/.test(key)) return value;
      return (...args: unknown[]) => { held.push(() => void Reflect.apply(value, target, args)); };
    },
  });
  return { api, commit: () => { for (const run of held) run(); } };
}

/** How long the whole list may take, in ms: the app waits 30 s for a session. One that never finishes is left out. */
const LIMIT_MS = 12_000;
/** At least this much for each factory, when the imports used up the time. */
const LAST_MS = 500;

async function within<T>(work: Promise<T>, ms: number): Promise<T> {
  const { promise, reject } = Promise.withResolvers<never>();
  const timer = setTimeout(() => reject(new Error("it did not finish loading in time")), ms);
  try { return await Promise.race([work, promise]); } finally { clearTimeout(timer); }
}

/** Load `names` in order. Returns the ones left out, with the reason. */
export async function loadConvenience(pi: object, names: readonly string[], table: Record<string, Load> = EXTENSIONS, limitMs = LIMIT_MS): Promise<{ name: string; reason: string }[]> {
  const leftOut: { name: string; reason: string }[] = [];
  const end = performance.now() + limitMs;
  const modules = await Promise.allSettled(names.map(async (n) => {
    if (!Object.hasOwn(table, n)) throw new Error("not an extension of LUCID");
    return (await within(ONCE.includes(n) ? oncePerProcess(n, table[n]!) : table[n]!(), limitMs)).default;
  }));
  for (const [i, m] of modules.entries()) {
    const name = names[i]!;
    try {
      if (m.status === "rejected") throw m.reason;
      if (typeof m.value !== "function") throw new Error("it exports no extension");
      const { api, commit } = heldBack(pi);
      await within(Promise.resolve((m.value as Factory)(api)), Math.max(LAST_MS, end - performance.now()));
      commit();
    } catch (e) {
      leftOut.push({ name, reason: (e instanceof Error ? e.message : String(e)).slice(0, 200) });
    }
  }
  return leftOut;
}

export default async function convenienceExtensions(pi: { registerFlag(name: string, o: { type: "string"; description: string }): void }): Promise<void> {
  pi.registerFlag(CONVENIENCE_FLAG, { type: "string", description: "LUCID's extensions beyond the ones that protect a session" });
  for (const x of await loadConvenience(pi, wantedExtensions(process.argv))) writeStderrNotice(leftOutLine(x));
  markLoaded(pi, "convenience_extensions");
}
