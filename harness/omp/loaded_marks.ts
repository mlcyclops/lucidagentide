// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/loaded_marks.ts - which of LUCID's extensions registered themselves in a session (P-GATE.2, ADR-0853).
//
// omp binds a session's extensions one after the other and gives all of them that session's event bus. Each protecting
// extension marks its name on that bus once its hooks are registered; session_guard_extension.ts, bound last, compares
// the marks with the list omp was started with. The state lives on globalThis because omp evaluates each extension's
// modules on their own, so a module-level map would not be shared.

/** The extensions that mark themselves. The first six protect a session, each when omp was started with it. */
export const PARTS: readonly string[] = ["security_extension", "mcp_result_gate", "checkin_extension", "commit_gate_extension", "agent_tools_extension", "vault_redact_extension", "convenience_extensions"];
/** The extension that reports them, bound last. */
export const GUARD = "session_guard_extension";

/** The engine's value for one start of omp, in omp's environment, and the line on stderr that answers it:
 *  `[LUCID] started {"start":"<value>","session":"<omp's session id>","parts":["security_extension", ...]}`. */
export const START_ENV = "LUCID_SESSION_START";
export const STARTED = "[LUCID] started ";

/** PURE: the extension files in omp's arguments, in every form omp reads. */
export function extensionPaths(argv: readonly string[]): string[] {
  const flags = ["--trusted-extension", "--extension", "-e"];
  return argv.flatMap((a, i) => {
    if (flags.includes(argv[i - 1] ?? "")) return [a];
    const flag = flags.find((f) => f.startsWith("--") && a.startsWith(`${f}=`));
    return flag ? [a.slice(flag.length + 1)] : [];
  });
}

/** PURE: the names in `PARTS` that omp was started with. */
export function partsGiven(argv: readonly string[]): string[] {
  const names = extensionPaths(argv).map((p) => p.replace(/^.*[\\/]/, "").replace(/\.ts$/, ""));
  return PARTS.filter((n) => names.includes(n));
}

const KEY = Symbol.for("lucid.loadedExtensions");
interface State { marks: WeakMap<object, Set<string>>; recent: { names: Set<string>; at: number } }
const state = (): State => ((globalThis as { [KEY]?: State })[KEY] ??= { marks: new WeakMap(), recent: { names: new Set(), at: 0 } });

function busOf(pi: unknown): object | null {
  const bus = pi && typeof pi === "object" && "events" in pi ? pi.events : null;
  return bus && typeof bus === "object" ? bus : null;
}

/** Record that the extension `name` (its file name without `.ts`) registered in the session `pi` belongs to. */
export function markLoaded(pi: unknown, name: string): void {
  const bus = busOf(pi);
  if (!bus) return; // a unit test's stand-in for omp
  const { marks, recent } = state();
  const names = marks.get(bus);
  if (names) names.add(name);
  else marks.set(bus, new Set([name]));
  recent.names.add(name);
  recent.at = Date.now();
}

/** The names marked in this session. */
export function loadedMarks(pi: unknown): ReadonlySet<string> {
  const bus = busOf(pi);
  return (bus && state().marks.get(bus)) || new Set();
}

/** The names marked in any session since the last `forgetRecent()`, and when the last one was. For a session that is
 *  still loading, whose bus nobody has yet. */
export const recentMarks = (): State["recent"] => state().recent;
export function forgetRecent(): void { state().recent = { names: new Set(), at: 0 }; }
