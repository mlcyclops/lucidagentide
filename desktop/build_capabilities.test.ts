// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import pkg from "./package.json";
import creator from "./build/electron-builder.creator.cjs";
import { AGENT_FLAVOR, buildInfoView } from "./build_flavor.ts";
import {
  BUILD_CAPABILITIES_ENV, BUILD_CAPABILITIES_PACKAGE_KEY, BUILD_CAPABILITY_NAMES, buildCapabilities,
  engineBuildCapabilitiesEnv, fixBuildCapabilities, hasBuildCapability, isBuildCapability,
  normalizeBuildCapabilities, packageJsonFromAsar, packagedBuildCapabilities, parseBuildCapabilitiesList,
  resolveBuildCapabilities, resolveEngineBuildCapabilities, stampedPackageJson, type ReadRange,
} from "./build_capabilities.ts";

const stamped = (caps: unknown): string => JSON.stringify({ name: "lucidagentide", lucidBuildFlavor: "agent", [BUILD_CAPABILITIES_PACKAGE_KEY]: caps });

describe("build capability names (P-CAPS.1, ADR-0829)", () => {
  test("the set is closed and exactly the ten names of the review on #851", () => {
    expect([...BUILD_CAPABILITY_NAMES]).toEqual([
      "github", "linear", "phonePush", "gitPush", "coordinator", "worktreeSetup", "jobPrecheck", "externalAgents", "terminal", "remoteChanges",
    ]);
    expect(isBuildCapability("terminal")).toBe(true);
    expect(isBuildCapability("Terminal")).toBe(false);
    expect(isBuildCapability("shell")).toBe(false);
    expect(isBuildCapability(1)).toBe(false);
  });

  test("normalize keeps known names once, in canonical order, and drops everything else", () => {
    expect(normalizeBuildCapabilities(["terminal", "github", " terminal ", "github"])).toEqual(["github", "terminal"]);
    expect(normalizeBuildCapabilities(["github", "bogus", "GITHUB", 7, null, { github: true }])).toEqual(["github"]);
    expect(normalizeBuildCapabilities("github")).toEqual([]);
    expect(normalizeBuildCapabilities({ github: true })).toEqual([]);
    expect(normalizeBuildCapabilities(null)).toEqual([]);
    expect(normalizeBuildCapabilities(undefined)).toEqual([]);
  });

  test("the comma list (env form) parses the same way", () => {
    expect(parseBuildCapabilitiesList("terminal, github,,bogus,terminal")).toEqual(["github", "terminal"]);
    expect(parseBuildCapabilitiesList("")).toEqual([]);
    expect(parseBuildCapabilitiesList(undefined)).toEqual([]);
    expect(parseBuildCapabilitiesList(["github"])).toEqual([]);
  });
});

describe("packaged resolution reads only the stamped key", () => {
  test("absent key, unreadable file, malformed JSON, non-object and non-array mean none", () => {
    expect(packagedBuildCapabilities(JSON.stringify({ name: "lucidagentide", lucidBuildFlavor: "agent" }))).toEqual([]);
    expect(packagedBuildCapabilities(null)).toEqual([]);
    expect(packagedBuildCapabilities(undefined)).toEqual([]);
    expect(packagedBuildCapabilities("{ not json")).toEqual([]);
    expect(packagedBuildCapabilities("")).toEqual([]);
    expect(packagedBuildCapabilities("null")).toEqual([]);
    expect(packagedBuildCapabilities(JSON.stringify(["github"]))).toEqual([]);
    expect(packagedBuildCapabilities(stamped("github,terminal"))).toEqual([]);
    expect(packagedBuildCapabilities(stamped({ github: true }))).toEqual([]);
    expect(packagedBuildCapabilities(stamped(null))).toEqual([]);
  });

  test("a stamped array yields its known names; unknown names are dropped, duplicates collapse", () => {
    expect(packagedBuildCapabilities(stamped(["externalAgents"]))).toEqual(["externalAgents"]);
    expect(packagedBuildCapabilities(stamped(["terminal", "bogus", "terminal", "github"]))).toEqual(["github", "terminal"]);
    expect(packagedBuildCapabilities(stamped([]))).toEqual([]);
  });

  test("a packaged build ignores LUCID_BUILD_CAPABILITIES entirely", () => {
    const env = { [BUILD_CAPABILITIES_ENV]: "terminal,github" };
    expect(resolveBuildCapabilities({ packaged: true, packageJson: stamped(["linear"]), env })).toEqual(["linear"]);
    expect(resolveBuildCapabilities({ packaged: true, packageJson: JSON.stringify({ name: "x" }), env })).toEqual([]);
    expect(resolveBuildCapabilities({ packaged: true, packageJson: null, env })).toEqual([]);
    expect(resolveBuildCapabilities({ packaged: true, env })).toEqual([]);
  });

  test("a dev run honors LUCID_BUILD_CAPABILITIES and ignores the package key", () => {
    expect(resolveBuildCapabilities({ packaged: false, env: { [BUILD_CAPABILITIES_ENV]: "terminal,github" } })).toEqual(["github", "terminal"]);
    expect(resolveBuildCapabilities({ packaged: false, packageJson: stamped(["linear"]), env: {} })).toEqual([]);
    expect(resolveBuildCapabilities({ packaged: false, env: null })).toEqual([]);
  });
});

/** An Electron asar archive (the layout `@electron/asar` writes) holding `files`, as bytes. */
function asar(files: Record<string, string>, o: { unpacked?: string } = {}): Uint8Array {
  const table: Record<string, { size: number; offset: string; unpacked?: boolean }> = {};
  const bodies: Uint8Array[] = [];
  let at = 0;
  for (const [name, text] of Object.entries(files)) {
    const b = new TextEncoder().encode(text);
    table[name] = { size: b.byteLength, offset: String(at), ...(o.unpacked === name ? { unpacked: true } : {}) };
    bodies.push(b);
    at += b.byteLength;
  }
  const json = new TextEncoder().encode(JSON.stringify({ files: table }));
  const padded = (json.byteLength + 3) & ~3;
  const headerSize = 8 + padded; // header pickle: payload size, string length, string, pad
  const out = new Uint8Array(8 + headerSize + at);
  const dv = new DataView(out.buffer);
  dv.setUint32(0, 4, true);
  dv.setUint32(4, headerSize, true);
  dv.setUint32(8, headerSize - 4, true);
  dv.setUint32(12, json.byteLength, true);
  out.set(json, 16);
  let p = 8 + headerSize;
  for (const b of bodies) { out.set(b, p); p += b.byteLength; }
  return out;
}

/** A ReadRange over an in-memory file system. */
const memRead = (fs: Record<string, Uint8Array>): ReadRange => (path, offset, length) => {
  const f = fs[path];
  return f ? f.subarray(offset, Math.min(f.byteLength, offset + length)) : null;
};

describe("the engine reads the build's own stamp and env can only narrow it (PR #868 review item 2)", () => {
  const R = "/opt/Lucid/resources";
  const packagedWith = (caps: unknown): string | null => stampedPackageJson(R, memRead({ [`${R}/app.asar`]: asar({ "package.json": stamped(caps), "dist/main.js": "x" }) }));

  test("the stamped package.json is read out of app.asar, else app/package.json; anything else is null", () => {
    expect(packagedBuildCapabilities(packagedWith(["github", "terminal"]))).toEqual(["github", "terminal"]);
    expect(stampedPackageJson(R, memRead({ [`${R}/app/package.json`]: new TextEncoder().encode(stamped(["linear"])) }))).toBe(stamped(["linear"]));
    expect(stampedPackageJson(R, memRead({}))).toBeNull();
    expect(stampedPackageJson(R, memRead({ [`${R}/app.asar`]: new TextEncoder().encode("not an asar at all") }))).toBeNull();
    expect(packageJsonFromAsar("/a", memRead({ "/a": asar({ "dist/main.js": "x" }) }))).toBeNull();
    expect(packageJsonFromAsar("/a", memRead({ "/a": asar({ "package.json": stamped(["github"]) }, { unpacked: "package.json" }) }))).toBeNull();
    expect(packageJsonFromAsar("/a", memRead({ "/a": asar({ "package.json": stamped(["github"]) }).subarray(0, 40) }))).toBeNull(); // truncated
  });

  test("a packaged engine handed a wider list than its stamp (LUCID_MAIN_TOKEN and LUCID_BUILD_CAPABILITIES set by hand) gets the stamp, never more", () => {
    const wide = { LUCID_MAIN_TOKEN: "x", [BUILD_CAPABILITIES_ENV]: "terminal,coordinator,github" };
    expect(resolveEngineBuildCapabilities(wide, { packaged: true, stamped: packagedWith([]) })).toEqual([]);
    expect(resolveEngineBuildCapabilities(wide, { packaged: true, stamped: packagedWith(["github"]) })).toEqual(["github"]);
    expect(resolveEngineBuildCapabilities(wide, { packaged: true, stamped: JSON.stringify({ name: "lucidagentide" }) })).toEqual([]);
    expect(resolveEngineBuildCapabilities(wide, { packaged: true, stamped: null })).toEqual([]);
  });

  test("packaged: main's handoff and the engine's own read of the same stamp agree; a narrower handoff narrows", () => {
    const inherited = { PATH: "/usr/bin", [BUILD_CAPABILITIES_ENV]: "terminal,coordinator,github" };
    const pkgText = packagedWith(["github", "linear"]);
    const mainCaps = resolveBuildCapabilities({ packaged: true, packageJson: pkgText, env: inherited });
    expect(mainCaps).toEqual(["github", "linear"]);
    const engineEnv = { ...inherited, ...engineBuildCapabilitiesEnv(mainCaps) };
    expect(resolveEngineBuildCapabilities(engineEnv, { packaged: true, stamped: pkgText })).toEqual(["github", "linear"]);
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "linear" }, { packaged: true, stamped: pkgText })).toEqual(["linear"]);
    expect(resolveEngineBuildCapabilities({}, { packaged: true, stamped: pkgText })).toEqual([]); // no handoff: none
  });

  test("a dev engine reads the variable (main's handoff, or a standalone run's own)", () => {
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "terminal" }, { packaged: false })).toEqual(["terminal"]);
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "terminal" }, { packaged: false, stamped: stamped([]) })).toEqual(["terminal"]);
    expect(resolveEngineBuildCapabilities({}, { packaged: false })).toEqual([]);
  });

  test("the handoff carries only canonical known names", () => {
    expect(engineBuildCapabilitiesEnv(["terminal", "github", "terminal"])).toEqual({ LUCID_BUILD_CAPABILITIES: "github,terminal" });
    expect(engineBuildCapabilitiesEnv([])).toEqual({ LUCID_BUILD_CAPABILITIES: "" });
  });
});

describe("the per-process accessor", () => {
  test("none until fixed; the first fix wins and cannot be widened later", () => {
    expect(buildCapabilities()).toEqual([]);
    expect(hasBuildCapability("github")).toBe(false);
    expect(fixBuildCapabilities(["github"])).toEqual(["github"]);
    expect(hasBuildCapability("github")).toBe(true);
    expect(hasBuildCapability("terminal")).toBe(false);
    expect(fixBuildCapabilities(["terminal", "github"])).toEqual(["github"]);
    expect(hasBuildCapability("terminal")).toBe(false);
    expect(buildCapabilities()).toEqual(["github"]);
    expect(Object.isFrozen(buildCapabilities())).toBe(true);
  });
});

describe("the renderer sees the list in /api/build-info", () => {
  const runtime = { version: "2.8.2", port: 5319, dataRoot: "/data", settingsFile: "/data/lucid-gui.json", personalDir: "/data/personal", platform: "win32" };

  test("empty by default, the resolved list when given", () => {
    expect(buildInfoView(AGENT_FLAVOR, runtime).capabilities).toEqual([]);
    expect(buildInfoView(AGENT_FLAVOR, { ...runtime, capabilities: ["github", "terminal"] }).capabilities).toEqual(["github", "terminal"]);
  });
});

describe("packaging stamps nothing by default", () => {
  test("neither the standard build nor the Creator overlay names a capability", () => {
    const base = pkg.build as unknown as { extraMetadata?: Record<string, unknown> };
    expect(Object.keys(base.extraMetadata ?? {})).not.toContain(BUILD_CAPABILITIES_PACKAGE_KEY);
    expect(Object.keys(pkg)).not.toContain(BUILD_CAPABILITIES_PACKAGE_KEY);
    const cfg = creator as { extraMetadata?: Record<string, unknown> };
    expect(Object.keys(cfg.extraMetadata ?? {})).not.toContain(BUILD_CAPABILITIES_PACKAGE_KEY);
  });
});
