// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The names a vault secret may take, read from the case file both engines share.

import { describe, expect, test } from "bun:test";
import cases from "./fixtures/policy_cases/env_names.json";
import { mayHoldGlobalEnv, mayHoldWorkspaceEnv, providerConfigEnvs } from "./env_name_policy.ts";
import { envNameGroup } from "./env_name_reserved.ts";

// group: "reserved" (never set), "credential" (no question) or "ask" (the user confirms the name once, ADR-0849);
// workspace / global: may the name be held in that slot at all (after the user's yes, for "ask").
type Case = { name: string; group: string; workspace: boolean; global: boolean };

describe("env_names.json", () => {
  for (const c of cases as Case[]) {
    test(`${c.name}: ${c.group}, workspace ${c.workspace}, global ${c.global}`, () => {
      expect({ name: c.name, group: envNameGroup(c.name), workspace: mayHoldWorkspaceEnv(c.name), global: mayHoldGlobalEnv(c.name) }).toEqual(c);
    });
  }
});

test("every name Settings > Providers configures keeps its global slot", () => {
  expect([...providerConfigEnvs()].filter((n) => !mayHoldGlobalEnv(n))).toEqual([]);
});
