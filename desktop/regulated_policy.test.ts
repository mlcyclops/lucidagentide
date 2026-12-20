// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0804: the regulated feature gate. Behavior only: which posture turns which feature off, and that nothing a
// regulated control refuses can be allowed by another switch.

import { describe, expect, test } from "bun:test";
import { scrubChildEnv } from "./child_env.ts";
import { parseRegistryPolicy, type ManagedConfig } from "./managed_config.ts";
import { externalAgentPolicy } from "./external_agents.ts";
import { FEATURES, featureVerdict, regulatedPosture, type PolicyContext, type RegulatedFeature } from "./regulated_policy.ts";
import { terminalPolicy } from "./terminal_policy.ts";

const ALL = Object.keys(FEATURES) as RegulatedFeature[];
const ctx = (over: Partial<PolicyContext> = {}): PolicyContext => ({ managed: null, lockdown: false, enclaveHosts: new Set(), fips: false, ...over });
const allowed = (f: RegulatedFeature, c: PolicyContext, host?: string | null) => featureVerdict(f, c, host === undefined ? undefined : { host }).allowed;

describe("regulated feature gate", () => {
  test("unmanaged and unlocked: every feature is on", () => {
    for (const f of ALL) expect(allowed(f, ctx())).toBe(true);
  });

  test("a managed false turns a feature off under any config, and says which switch", () => {
    for (const f of ALL) {
      const v = featureVerdict(f, ctx({ managed: { orgName: "Acme", features: { [f]: false } } }));
      expect([v.allowed, v.by]).toEqual([false, "managed"]);
      expect(v.reason).toContain(FEATURES[f].gpo);
    }
  });

  test("a regulated posture keeps Linear, phone push, push, agent names and worktree setup off until an admin turns them on", () => {
    const postures: ManagedConfig[] = [{ asksageOnly: true }, { models: { asksageOnly: true } }, { security: { crypto: { requireFips: true } } }, { security: { exec: { requireIsolation: true } } }];
    for (const managed of postures) {
      expect(regulatedPosture(managed)).toBe(true);
      for (const f of ["linear", "phonePush", "gitPush", "agentNames", "worktreeSetup"] as const) {
        expect(featureVerdict(f, ctx({ managed })).by).toBe("regulated");
      }
      expect(allowed("coordinator", ctx({ managed }))).toBe(true);
    }
    expect(regulatedPosture({ orgName: "Acme", security: { egress: { lock: true } } })).toBe(false);
    expect(allowed("linear", ctx({ managed: { security: { exec: { requireIsolation: true } }, features: { linear: true } } }))).toBe(true);
  });

  // S6 (#885): a damaged policy file (managed_config marks it) is a regulated posture: what it required is unknown.
  test("a damaged policy file keeps the regulated defaults, says the file cannot be read, and blocks the terminal and outside agents", () => {
    const managed: ManagedConfig = { policyDamaged: "C:\\ProgramData\\LucidAgentIDE\\managed-config.json" };
    expect(regulatedPosture(managed)).toBe(true);
    for (const f of ["linear", "phonePush", "gitPush", "agentNames", "worktreeSetup"] as const) {
      const v = featureVerdict(f, ctx({ managed }));
      expect([v.allowed, v.by]).toEqual([false, "regulated"]);
      expect(v.reason).toContain("cannot be read");
    }
    expect(terminalPolicy(managed)).toMatchObject({ allowed: false, managed: true, reason: expect.stringContaining("cannot be read") });
    expect(terminalPolicy({ ...managed, terminal: { allow: true } }).allowed).toBe(true); // a valid file's explicit allow
    const outside = externalAgentPolicy({ userEnabled: true, userLockdown: false, managed: { ...managed, externalAgents: { allow: true } }, fipsBy: [] });
    expect(outside).toMatchObject({ allowed: false, managed: true, reason: expect.stringContaining("cannot be read") });
  });

  test("CUI lockdown turns off what reaches a service that is not CUI-authorized; an admin switch cannot undo it", () => {
    const managed: ManagedConfig = { features: { github: true, linear: true, phonePush: true, gitPush: true, agentNames: true } };
    for (const f of ["github", "linear", "phonePush", "agentNames"] as const) expect(featureVerdict(f, ctx({ managed, lockdown: true })).by).toBe("lockdown");
    expect(allowed("coordinator", ctx({ lockdown: true }))).toBe(true);
  });

  test("under lockdown a push goes only to this machine, an enclave host or a host the org allows", () => {
    const locked = ctx({ lockdown: true, enclaveHosts: new Set(["dgx.lab"]) });
    expect(allowed("gitPush", locked, null)).toBe(true); // a folder on this machine
    expect(allowed("gitPush", locked, "127.0.0.1")).toBe(true);
    expect(allowed("gitPush", locked, "DGX.lab")).toBe(true);
    expect(featureVerdict("gitPush", locked, { host: "github.com" }).by).toBe("lockdown");
    expect(allowed("gitPush", ctx({ lockdown: true, managed: { security: { egress: { allowedHosts: ["git.corp.mil"] } } } }), "git.corp.mil")).toBe(true);
  });

  test("FIPS turns phone push, GitHub and Linear off; the egress host lists bound every feature that names a host", () => {
    expect(featureVerdict("phonePush", ctx({ fips: true })).by).toBe("fips");
    // S2 (#885): FIPS required by any source (here no managed config at all) keeps gh and the Linear request off.
    expect(featureVerdict("github", ctx({ fips: true }), { host: "api.github.com" }).by).toBe("fips");
    expect(featureVerdict("linear", ctx({ fips: true }), { host: "api.linear.app" }).by).toBe("fips");
    expect(allowed("gitPush", ctx({ fips: true }), "git.corp.mil")).toBe(true);
    expect(allowed("github", ctx())).toBe(true);
    const deny = ctx({ managed: { security: { egress: { deniedHosts: ["api.linear.app"] } } } });
    expect(featureVerdict("linear", deny, { host: "api.linear.app" }).by).toBe("egress");
    const only = ctx({ managed: { security: { egress: { allowedHosts: ["git.corp.mil"] } } } });
    expect(featureVerdict("gitPush", only, { host: "github.com" }).by).toBe("egress");
    expect(allowed("gitPush", only, "git.corp.mil")).toBe(true);
  });

  test("the GPO channel carries each switch", () => {
    const reg = ["HKLM\\SOFTWARE\\Policies\\LucidAgentIDE", "    FeatureGitPush    REG_DWORD    0x0", "    FeatureLinear    REG_DWORD    0x1", "    NotificationAgentNames    REG_DWORD    0x0", "    FeatureWorktreeSetup    REG_DWORD    0x1"].join("\r\n");
    expect(parseRegistryPolicy(reg)?.features).toEqual({ gitPush: false, linear: true, agentNames: false, worktreeSetup: true });
  });
});

describe("child process environment", () => {
  test("LUCID's tokens, provider keys and engine switches are dropped; the user's own variables and kept names stay", () => {
    const env = scrubChildEnv(
      { PATH: "/bin", HOME: "/h", LUCID_TOKEN: "t", OMP_X: "1", ASKSAGE_API_KEY: "k", OPENAI_API_KEY: "k", MyProviderSecret: "s", ELECTRON_RUN_AS_NODE: "1", LUCID_WORKTREE: "/w" },
      ["myprovidersecret"], ["LUCID_WORKTREE"],
    );
    expect(env).toEqual({ PATH: "/bin", HOME: "/h", LUCID_WORKTREE: "/w" });
  });
});
