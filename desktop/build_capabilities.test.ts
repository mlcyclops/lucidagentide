// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { describe, expect, test } from "bun:test";
import pkg from "./package.json";
import creator from "./build/electron-builder.creator.cjs";
import { AGENT_FLAVOR, buildInfoView } from "./build_flavor.ts";
import {
  BUILD_CAPABILITIES_ENV, BUILD_CAPABILITIES_PACKAGE_KEY, BUILD_CAPABILITY_NAMES, buildCapabilities,
  engineBuildCapabilitiesEnv, fixBuildCapabilities, hasBuildCapability, isBuildCapability,
  normalizeBuildCapabilities, packagedBuildCapabilities, parseBuildCapabilitiesList,
  resolveBuildCapabilities, resolveEngineBuildCapabilities,
} from "./build_capabilities.ts";

const stamped = (caps: unknown): string => JSON.stringify({ name: "lucidagentide", lucidBuildFlavor: "agent", [BUILD_CAPABILITIES_PACKAGE_KEY]: caps });

describe("build capability names (P-CAPS.1, ADR-0809)", () => {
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

describe("the engine gets main's list and cannot be widened by env", () => {
  test("packaged: main's handoff overwrites an inherited LUCID_BUILD_CAPABILITIES, and the engine reads main's list", () => {
    const inherited = { PATH: "/usr/bin", [BUILD_CAPABILITIES_ENV]: "terminal,coordinator,github" };
    // main.ts: packaged, nothing stamped, the inherited variable is ignored.
    const mainCaps = resolveBuildCapabilities({ packaged: true, packageJson: JSON.stringify({ name: "lucidagentide" }), env: inherited });
    expect(mainCaps).toEqual([]);
    // main.ts startDevServer: `{ ...process.env, ..., ...flavorEnv }` with the handoff inside flavorEnv.
    const engineEnv = { ...inherited, ...engineBuildCapabilitiesEnv(mainCaps) };
    expect(engineEnv[BUILD_CAPABILITIES_ENV]).toBe("");
    expect(resolveEngineBuildCapabilities(engineEnv, { packaged: true, fromMain: true })).toEqual([]);
    // A stamped build hands exactly its stamp down, never more.
    const stampedCaps = resolveBuildCapabilities({ packaged: true, packageJson: stamped(["github"]), env: inherited });
    const stampedEnv = { ...inherited, ...engineBuildCapabilitiesEnv(stampedCaps) };
    expect(resolveEngineBuildCapabilities(stampedEnv, { packaged: true, fromMain: true })).toEqual(["github"]);
  });

  test("a packaged engine started without its main reads none, whatever the env says", () => {
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "terminal" }, { packaged: true, fromMain: false })).toEqual([]);
  });

  test("a dev engine reads the variable (main's handoff, or a standalone run's own)", () => {
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "terminal" }, { packaged: false, fromMain: false })).toEqual(["terminal"]);
    expect(resolveEngineBuildCapabilities({ [BUILD_CAPABILITIES_ENV]: "terminal" }, { packaged: false, fromMain: true })).toEqual(["terminal"]);
    expect(resolveEngineBuildCapabilities({}, { packaged: false, fromMain: false })).toEqual([]);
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
