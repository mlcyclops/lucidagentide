// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/hosting_relay_policy_file.test.ts: the hosting relay check reads the administrator's policy
// file at every check, so a share that is running follows the file as it is now.

import { afterAll, beforeAll, describe, expect, it } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import * as manager from "./manager.ts";
import { CollabManager, type RelayTarget } from "./manager.ts";
import { __resetManagedCache, managedConfig, type RelayAuthz } from "../managed_config.ts";
import type { HostTransport } from "./host.ts";

const authzNow = (manager as Record<string, unknown>).hostingRelayAuthzNow as ((relay: RelayTarget, serving: string | null) => RelayAuthz) | undefined;

class MockTransport implements HostTransport {
  onOpen?: () => void;
  onFrame?: () => void;
  onControl?: () => void;
  onClose?: (reason: string, willReconnect: boolean) => void;
  connect(): void {}
  send(): void {}
  close(): void {}
}

const RELAY: RelayTarget = { wsBase: "wss://relay.corp.example", httpBase: "https://relay.corp.example", label: "relay.corp.example", source: "self-hosted" };
const NOT_LISTED = "relay relay.corp.example is not in the approved relay list (Example Corp)";
const dir = mkdtempSync(join(tmpdir(), "lucid-hosting-policy-"));
const file = join(dir, "managed-config.json");
const write = (policy: unknown): void => writeFileSync(file, typeof policy === "string" ? policy : JSON.stringify(policy));
const listing = (...relays: string[]) => ({ orgName: "Example Corp", collab: { allowedRelays: relays } });
const before = process.env.LUCID_MANAGED_CONFIG;

beforeAll(() => { process.env.LUCID_MANAGED_CONFIG = file; });
afterAll(() => {
  if (before === undefined) delete process.env.LUCID_MANAGED_CONFIG; else process.env.LUCID_MANAGED_CONFIG = before;
  __resetManagedCache();
  rmSync(dir, { recursive: true, force: true });
});

function share() {
  const ended: string[] = [];
  let dialCheck: (() => string | null) | undefined;
  const transports: MockTransport[] = [];
  const mgr = new CollabManager({
    resolveRelay: () => RELAY,
    authorizeRelay: (relay) => authzNow!(relay, null),
    sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
    makeTransport: (o: { authorizeDial?: () => string | null }) => { dialCheck = o.authorizeDial; const t = new MockTransport(); transports.push(t); return t; },
    now: () => 0,
    onRelayEnded: (r) => ended.push(r),
  });
  return { mgr, ended, transports, dialCheck: () => dialCheck!() };
}

describe("the hosting relay check follows the policy file as it is at each check", () => {
  it("is exported", () => { expect(typeof authzNow).toBe("function"); });

  it("a running share ends at its next check once the file no longer lists its relay", async () => {
    write(listing("relay.corp.example"));
    __resetManagedCache();
    expect(managedConfig().config?.collab?.allowedRelays).toEqual(["relay.corp.example"]); // the policy this process started with
    const s = share();
    expect((await s.mgr.start()).active).toBe(true);
    expect(s.dialCheck()).toBeNull();

    write(listing("relay2.corp.example")); // the file changes on disk while the share runs
    expect(s.dialCheck()).toBe(NOT_LISTED);
    s.transports[0]!.onClose?.("dropped", true);
    expect(s.mgr.active).toBe(false);
    expect(s.ended).toEqual([NOT_LISTED]);
    await expect(s.mgr.start()).rejects.toThrow(NOT_LISTED);
  });

  it("a relay added to the file hosts without a restart", async () => {
    write(listing("relay2.corp.example"));
    const s = share();
    await expect(s.mgr.start()).rejects.toThrow(NOT_LISTED);
    write(listing("relay2.corp.example", "relay.corp.example"));
    expect((await s.mgr.start()).active).toBe(true);
    s.mgr.stop();
  });

  for (const [name, changed, reason] of [
    ["is no longer JSON", "{ not json", /cannot be read/],
    ["holds a list", "[]", /cannot be read/],
    ["has allowedRelays as text", { orgName: "Example Corp", collab: { allowedRelays: "relay.corp.example" } }, /allowedRelays/],
    ["has allowServe as text", { orgName: "Example Corp", collab: { allowServe: "false" } }, /allowServe/],
    ["has collab as text", { orgName: "Example Corp", collab: "off" }, /collab/],
  ] as const) {
    it(`a running share ends at its next check once the file ${name}`, async () => {
      write(listing("relay.corp.example"));
      const s = share();
      expect((await s.mgr.start()).active).toBe(true);
      write(changed);
      s.transports[0]!.onClose?.("dropped", true);
      expect(s.mgr.active).toBe(false);
      expect(s.ended.length).toBe(1);
      expect(s.ended[0]).toMatch(reason);
    });
  }

  it("a share goes on through a reconnect while the file lists its relay", async () => {
    write(listing("relay.corp.example"));
    const s = share();
    await s.mgr.start();
    s.transports[0]!.onClose?.("dropped", true);
    s.transports[0]!.onOpen?.();
    expect(s.mgr.active).toBe(true);
    expect(s.ended).toEqual([]);
    s.mgr.stop();
  });
});
