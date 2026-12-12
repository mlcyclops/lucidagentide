// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build_capabilities.ts - P-CAPS.1 (ADR-0809): the build-time capability list.
//
// Some features change the product's security posture (a host shell, a GitHub or Linear client, push to a
// phone, a cross-lane coordinator, ...). Lucid Tahiti pins a core tag and needs those features ABSENT by
// build, not disabled by a runtime policy file that can be missing or damaged. So each such feature is
// named here, and a build carries it only when its packaging names it. The default is EMPTY.
//
// Rules (mirroring build_flavor.ts / main.ts `packagedBuildFlavor`, ADR-0458):
// - A packaged build reads ONLY its own package.json key `lucidBuildCapabilities` (electron-builder
//   `extraMetadata`), an array of names. Absent, unreadable, malformed, or unknown names mean none; an
//   unknown name is dropped, never an error that opens anything. No env override in a packaged build.
// - A dev run (not packaged) may name capabilities in `LUCID_BUILD_CAPABILITIES` (comma list), so
//   developers and the QA fleet can turn features on.
// - Main resolves the list once and hands it to its engine in `LUCID_BUILD_CAPABILITIES`, written over
//   anything inherited (the same way it hands down LUCID_BUILD_FLAVOR). A packaged engine honors that
//   variable only when its main spawned it, so a packaged engine cannot be widened by env either.
// - Each process fixes its list once (`fixBuildCapabilities`); everything else asks `hasBuildCapability`.
//
// regulated_policy.ts stays the runtime, tighten-only layer on top: it can switch a built-in capability
// off, it can never add one a build does not carry.
//
// Pure module apart from the one per-process list: no electron, no fs.

/** Closed set. A new name is a deliberate contract change (an ADR-0809 amendment), not a new string. */
export type BuildCapability =
  | "github"
  | "linear"
  | "phonePush"
  | "gitPush"
  | "coordinator"
  | "worktreeSetup"
  | "jobPrecheck"
  | "externalAgents"
  | "terminal"
  | "remoteChanges";

/** Every capability name, in the canonical order every resolved list is returned in. */
export const BUILD_CAPABILITY_NAMES: readonly BuildCapability[] = [
  "github",
  "linear",
  "phonePush",
  "gitPush",
  "coordinator",
  "worktreeSetup",
  "jobPrecheck",
  "externalAgents",
  "terminal",
  "remoteChanges",
] as const;

/** The packaged package.json key a build stamps through electron-builder `extraMetadata`. */
export const BUILD_CAPABILITIES_PACKAGE_KEY = "lucidBuildCapabilities";
/** The dev-run override, and main's handoff to its engine. Comma-separated names. */
export const BUILD_CAPABILITIES_ENV = "LUCID_BUILD_CAPABILITIES";

type Env = Readonly<Record<string, string | undefined>> | null | undefined;

const KNOWN: ReadonlySet<string> = new Set(BUILD_CAPABILITY_NAMES);

export function isBuildCapability(raw: unknown): raw is BuildCapability {
  return typeof raw === "string" && KNOWN.has(raw);
}

/** An array of names to the canonical list: known names only (exact, case-sensitive, trimmed), each once,
 *  in BUILD_CAPABILITY_NAMES order. Anything that is not an array is none. */
export function normalizeBuildCapabilities(raw: unknown): readonly BuildCapability[] {
  if (!Array.isArray(raw)) return [];
  const named = new Set<string>();
  for (const v of raw) if (typeof v === "string") named.add(v.trim());
  return BUILD_CAPABILITY_NAMES.filter((n) => named.has(n));
}

/** A comma list (the env form) to the canonical list. */
export function parseBuildCapabilitiesList(raw: unknown): readonly BuildCapability[] {
  return typeof raw === "string" ? normalizeBuildCapabilities(raw.split(",")) : [];
}

/** The packaged package.json text to its stamped list. Unreadable (null), malformed JSON, a non-object,
 *  or a key that is not an array all mean none. */
export function packagedBuildCapabilities(packageJsonText: string | null | undefined): readonly BuildCapability[] {
  if (typeof packageJsonText !== "string") return [];
  let meta: unknown;
  try { meta = JSON.parse(packageJsonText); } catch { return []; }
  if (!meta || typeof meta !== "object" || Array.isArray(meta)) return [];
  return normalizeBuildCapabilities((meta as Record<string, unknown>)[BUILD_CAPABILITIES_PACKAGE_KEY]);
}

export interface BuildCapabilitySource {
  /** Electron's `app.isPackaged`. */
  readonly packaged: boolean;
  /** The packaged app's own package.json text, or null when it could not be read. Read only when packaged. */
  readonly packageJson?: string | null;
  /** The process env. Read only when NOT packaged. */
  readonly env?: Env;
}

/** Main's resolution: packaged reads only the stamped key, a dev run reads only the env var. */
export function resolveBuildCapabilities(src: BuildCapabilitySource): readonly BuildCapability[] {
  return src.packaged ? packagedBuildCapabilities(src.packageJson) : parseBuildCapabilitiesList(src.env?.[BUILD_CAPABILITIES_ENV]);
}

/** Main's handoff to its engine. Spread AFTER the inherited env so the resolved list always wins; an
 *  empty list is written as "" (none), never left out. */
export function engineBuildCapabilitiesEnv(caps: readonly BuildCapability[]): { LUCID_BUILD_CAPABILITIES: string } {
  return { LUCID_BUILD_CAPABILITIES: normalizeBuildCapabilities(caps).join(",") };
}

/** The engine's resolution. `fromMain`: a LUCID main spawned this engine (it overwrote the variable with
 *  its own resolved list). `packaged`: this engine runs from a packaged app (compiled binary or
 *  LUCID_RESOURCES set). A packaged engine without its main reads none: env alone never widens it. */
export function resolveEngineBuildCapabilities(env: Env, o: { readonly packaged: boolean; readonly fromMain: boolean }): readonly BuildCapability[] {
  if (o.packaged && !o.fromMain) return [];
  return parseBuildCapabilitiesList(env?.[BUILD_CAPABILITIES_ENV]);
}

// The one list this process runs with. Null until fixed, and read as none until then, so a module that
// asks before startup fixed the list sees no capability (fail closed).
let fixed: readonly BuildCapability[] | null = null;

/** Fix this process's list. The FIRST call wins; later calls cannot widen or narrow it and get the fixed
 *  list back. main.ts and dev.ts each call it once at startup. */
export function fixBuildCapabilities(caps: readonly BuildCapability[]): readonly BuildCapability[] {
  if (fixed === null) fixed = Object.freeze([...normalizeBuildCapabilities(caps)]);
  return fixed;
}

/** This process's capabilities (empty until fixed). /api/build-info reports it to the renderer. */
export function buildCapabilities(): readonly BuildCapability[] {
  return fixed ?? [];
}

/** THE accessor every gate uses: is this capability built into this process? */
export function hasBuildCapability(name: BuildCapability): boolean {
  return fixed !== null && fixed.includes(name);
}
