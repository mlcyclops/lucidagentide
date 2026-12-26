// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/hosting_relay_policy_shape.test.ts: hosting a share under a policy whose collab settings have the
// wrong type, or a policy that is present and cannot be read. Cases: desktop/fixtures/policy_cases/hosting_relay.json.

import { describe, expect, it } from "bun:test";
import { hostingRelayAuthz, type RelayTarget } from "./manager.ts";
import type { ManagedConfig } from "../managed_config.ts";
import cases from "../fixtures/policy_cases/hosting_relay.json";

interface Case { id: string; policy: unknown; damaged: boolean; relay: { wsBase: string; source: string }; ok: boolean; reasonContains?: string }

describe("hosting relay check, policy shape", () => {
  for (const c of cases as Case[]) {
    it(c.id, () => {
      const relay: RelayTarget = { wsBase: c.relay.wsBase, httpBase: c.relay.wsBase.replace(/^ws/, "http"), label: c.relay.wsBase, source: c.relay.source };
      const got = hostingRelayAuthz(relay, c.policy as ManagedConfig | null, c.damaged ? "/etc/lucid/managed.json" : null);
      expect(got.ok).toBe(c.ok);
      if (c.reasonContains) expect(got.reason ?? "").toContain(c.reasonContains);
      if (!c.ok) expect(got.reason ?? "").not.toBe("");
    });
  }
});
