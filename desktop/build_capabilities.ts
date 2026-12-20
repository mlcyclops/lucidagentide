// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/build_capabilities.ts - P-CAPS.1 (ADR-0829): the build-time capability list.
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
//   anything inherited (the same way it hands down LUCID_BUILD_FLAVOR). A packaged engine reads the same
//   stamped package.json itself (inside `<resources>/app.asar`, the resources folder derived from its own
//   executable, not from env) and keeps the intersection of that stamp and the variable, so env can narrow
//   a packaged engine but never widen it, whoever sets it (PR #868 review item 2).
// - Each process fixes its list once (`fixBuildCapabilities`); everything else asks `hasBuildCapability`.
//
// regulated_policy.ts stays the runtime, tighten-only layer on top: it can switch a built-in capability
// off, it can never add one a build does not carry.
//
// Pure module apart from the one per-process list: no electron, no fs (file reads are injected).

/** Closed set. A new name is a deliberate contract change (an ADR-0829 amendment), not a new string. */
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

/** Reads `length` bytes of `path` from `offset` (fewer at the end of the file), or null when it cannot. */
export type ReadRange = (path: string, offset: number, length: number) => Uint8Array | null;

/** The largest asar header or loose package.json read (bytes). */
const STAMP_READ_MAX = 64 * 1024 * 1024;

/** PURE over `read`: the top-level package.json text inside an Electron asar archive (Electron's own layout:
 *  a size pickle, a header pickle holding the JSON file table, then the file bytes at 8 + header size + offset).
 *  Null for a file that is not an asar, a missing or unpacked package.json, or any out-of-range entry. */
export function packageJsonFromAsar(asarPath: string, read: ReadRange): string | null {
  try {
    const size = read(asarPath, 0, 8);
    if (!size || size.byteLength < 8) return null;
    const sv = new DataView(size.buffer, size.byteOffset, 8);
    const headerSize = sv.getUint32(4, true);
    if (sv.getUint32(0, true) !== 4 || headerSize < 8 || headerSize > STAMP_READ_MAX) return null;
    const head = read(asarPath, 8, headerSize);
    if (!head || head.byteLength < headerSize) return null;
    const strLen = new DataView(head.buffer, head.byteOffset, 8).getUint32(4, true);
    if (8 + strLen > headerSize) return null;
    const table: unknown = JSON.parse(new TextDecoder().decode(head.subarray(8, 8 + strLen)));
    const entry = (table as { files?: Record<string, { size?: unknown; offset?: unknown; unpacked?: unknown }> } | null)?.files?.["package.json"];
    if (!entry || entry.unpacked || typeof entry.size !== "number" || typeof entry.offset !== "string") return null;
    const start = 8 + headerSize + Number(entry.offset);
    if (!Number.isSafeInteger(start) || entry.size < 0 || entry.size > STAMP_READ_MAX) return null;
    const body = read(asarPath, start, entry.size);
    return body && body.byteLength === entry.size ? new TextDecoder().decode(body) : null;
  } catch { return null; }
}

/** PURE over `read`: the packaged app's own package.json (the build artifact electron-builder stamps through
 *  `extraMetadata`) under the resources folder `resourcesDir`: `app.asar`, else an unpacked `app/package.json`.
 *  Null when neither can be read. */
export function stampedPackageJson(resourcesDir: string, read: ReadRange): string | null {
  const fromAsar = packageJsonFromAsar(`${resourcesDir}/app.asar`, read);
  if (fromAsar !== null) return fromAsar;
  const loose = read(`${resourcesDir}/app/package.json`, 0, STAMP_READ_MAX);
  return loose ? new TextDecoder().decode(loose) : null;
}

/** The engine's resolution (PR #868 review item 2). A dev engine reads the variable (main's handoff, or a
 *  standalone run's own). A packaged engine reads the build's own stamp (`stamped`: the packaged package.json
 *  text the engine read itself, from a path derived from its own executable, never from env) and keeps only
 *  the names main's handoff also names: the variable can narrow a packaged engine, never widen it, whoever set
 *  it. Unreadable or unstamped means none. */
export function resolveEngineBuildCapabilities(env: Env, o: { readonly packaged: boolean; readonly stamped?: string | null }): readonly BuildCapability[] {
  const handed = parseBuildCapabilitiesList(env?.[BUILD_CAPABILITIES_ENV]);
  if (!o.packaged) return handed;
  const built = packagedBuildCapabilities(o.stamped);
  return built.filter((c) => handed.includes(c));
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
