// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// ADR-0804: the regulated policy for what LUCID shows outside itself (agent names in OS notifications), and the child
// environment scrub. Behavior only: which posture hides names, and that no admin switch undoes CUI lockdown.

import { describe, expect, test } from "bun:test";
import { scrubChildEnv } from "./child_env.ts";
import { parseRegistryPolicy, type ManagedConfig } from "./managed_config.ts";
import { FEATURES, featureVerdict, notificationAgentName, regulatedPosture, type PolicyContext } from "./regulated_policy.ts";

const ctx = (over: Partial<PolicyContext> = {}): PolicyContext => ({ managed: null, lockdown: false, ...over });

describe("agent names in notifications", () => {
  test("only agentNames is governed here", () => {
    expect(Object.keys(FEATURES)).toEqual(["agentNames"]);
  });

  test("unmanaged and unlocked: names show", () => {
    expect(featureVerdict("agentNames", ctx()).allowed).toBe(true);
    expect(notificationAgentName("Fix ACME-42", ctx())).toBe("Fix ACME-42");
  });

  test("a managed false hides names under any config, and says which switch", () => {
    const v = featureVerdict("agentNames", ctx({ managed: { orgName: "Acme", features: { agentNames: false } } }));
    expect([v.allowed, v.by]).toEqual([false, "managed"]);
    expect(v.reason).toContain("NotificationAgentNames");
    expect(v.reason).toContain("Acme");
  });

  test("a regulated posture hides names until an admin turns them on", () => {
    const postures: ManagedConfig[] = [{ asksageOnly: true }, { models: { asksageOnly: true } }, { security: { crypto: { requireFips: true } } }, { security: { exec: { requireIsolation: true } } }];
    for (const managed of postures) {
      expect(regulatedPosture(managed)).toBe(true);
      expect(featureVerdict("agentNames", ctx({ managed })).by).toBe("regulated");
      expect(notificationAgentName("Fix ACME-42", ctx({ managed }))).toBe("An agent");
      expect(featureVerdict("agentNames", ctx({ managed: { ...managed, features: { agentNames: true } } })).allowed).toBe(true);
    }
    expect(regulatedPosture({ orgName: "Acme", security: { egress: { lock: true } } })).toBe(false);
    expect(regulatedPosture(null)).toBe(false);
  });

  test("CUI lockdown hides names; an admin switch cannot undo it", () => {
    const v = featureVerdict("agentNames", ctx({ lockdown: true, managed: { features: { agentNames: true } } }));
    expect(v.by).toBe("lockdown");
    expect(notificationAgentName("Fix ACME-42", ctx({ lockdown: true }))).toBe("An agent");
  });

  test("the GPO channel carries the switch", () => {
    const off = ["HKLM\\SOFTWARE\\Policies\\LucidAgentIDE", "    NotificationAgentNames    REG_DWORD    0x0"].join("\r\n");
    expect(parseRegistryPolicy(off)?.features).toEqual({ agentNames: false });
    const on = ["HKLM\\SOFTWARE\\Policies\\LucidAgentIDE", "    NotificationAgentNames    REG_DWORD    0x1"].join("\r\n");
    expect(parseRegistryPolicy(on)?.features).toEqual({ agentNames: true });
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

  test("review of #868 (N1): tokens, secrets, passwords and cloud access keys of any service are dropped by shape", () => {
    const creds = ["GITHUB_TOKEN", "GH_TOKEN", "HF_TOKEN", "NPM_TOKEN", "AWS_SECRET_ACCESS_KEY", "AWS_SESSION_TOKEN", "AWS_ACCESS_KEY_ID", "AZURE_CLIENT_SECRET", "DB_PASSWORD", "STRIPE_SECRET_KEY", "my_token"];
    const env = scrubChildEnv({ PATH: "/bin", TOKENIZERS_PARALLELISM: "false", GIT_ASKPASS_HINT: "x", ...Object.fromEntries(creds.map((k) => [k, "secret-value"])) }, []);
    expect(env).toEqual({ PATH: "/bin", TOKENIZERS_PARALLELISM: "false", GIT_ASKPASS_HINT: "x" });
  });
});
