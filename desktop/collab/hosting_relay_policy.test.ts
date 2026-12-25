// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/hosting_relay_policy.test.ts: hosting a share goes through the managed relay policy.
//
// - hostingRelayAuthz(relay, policy): the rule for every hosted share (cases in hosting_relay_cases.json).
//   A relay must be in allowedRelays; this device's own embedded relay is governed by allowServe and
//   allowedBinds instead.
// - CollabManager runs its injected authorizeRelay on the resolved relay before any room, key or link is
//   made, offers the same answer to the direct peer-to-peer host (authorizedRelay()), and checks again when
//   a running share reconnects.

import { describe, expect, it } from "bun:test";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import * as manager from "./manager.ts";
import { CollabManager, type CollabManagerDeps, type RelayTarget } from "./manager.ts";
import type { HostTransport } from "./host.ts";
import type { LucidCollabFrame } from "./frames.ts";
import type { RelayControlMessage } from "@oh-my-pi/pi-wire";
import type { ManagedConfig, RelayAuthz } from "../managed_config.ts";
import cases from "./hosting_relay_cases.json";

interface Case { name: string; policy: ManagedConfig | null; relay: { wsBase: string; source: string }; ok: boolean; reason?: string }

type HostingRelayAuthz = (relay: RelayTarget, mc: ManagedConfig | null) => RelayAuthz;
// Looked up by name so a missing export fails the assertions below, not the module load.
const exported: Record<string, unknown> = { ...manager };
const hostingRelayAuthz = typeof exported.hostingRelayAuthz === "function" ? (exported.hostingRelayAuthz as HostingRelayAuthz) : undefined;

type AuthorizedRelay = () => RelayAuthz & { relay?: RelayTarget };
function authorizedRelayOf(mgr: CollabManager): AuthorizedRelay | undefined {
  return "authorizedRelay" in mgr && typeof mgr.authorizedRelay === "function" ? (mgr.authorizedRelay as AuthorizedRelay).bind(mgr) : undefined;
}

function target(r: { wsBase: string; source: string }): RelayTarget {
  return { wsBase: r.wsBase, httpBase: r.wsBase.replace(/^ws/, "http"), label: r.wsBase, source: r.source };
}

describe("hostingRelayAuthz", () => {
  it("is exported by manager.ts", () => {
    expect(typeof hostingRelayAuthz).toBe("function");
  });

  for (const c of (cases as { cases: Case[] }).cases) {
    it(c.name, () => {
      expect(typeof hostingRelayAuthz).toBe("function");
      const got = hostingRelayAuthz!(target(c.relay), c.policy);
      expect(got.ok).toBe(c.ok);
      if (c.reason) expect(got.reason).toBe(c.reason);
      if (!c.ok) expect(got.reason ?? "").not.toBe("");
    });
  }
});

class MockTransport implements HostTransport {
  onOpen?: () => void;
  onFrame?: (frame: LucidCollabFrame, fromPeer: number) => void;
  onControl?: (msg: RelayControlMessage) => void;
  onClose?: (reason: string, willReconnect: boolean) => void;
  closed = false;
  connect(): void { this.onOpen?.(); }
  send(): void {}
  close(): void { this.closed = true; }
}

const RELAY: RelayTarget = { wsBase: "wss://relay.example.org", httpBase: "https://relay.example.org", label: "relay.example.org", source: "self-hosted" };
const REFUSED = "relay relay.example.org is not in the approved relay list (Acme)";

function setup(relay: RelayTarget | null, allow: { ok: boolean }) {
  const transports: MockTransport[] = [];
  const checked: string[] = [];
  const d: CollabManagerDeps & { authorizeRelay(r: RelayTarget): RelayAuthz } = {
    resolveRelay: () => relay,
    authorizeRelay: (r) => { checked.push(r.wsBase); return allow.ok ? { ok: true } : { ok: false, reason: REFUSED }; },
    sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
    makeTransport: () => { const t = new MockTransport(); transports.push(t); return t; },
    now: () => 1_720_000_000_000,
  };
  return { mgr: new CollabManager(d), transports, checked };
}

describe("dev.ts wiring", () => {
  const src = readFileSync(join(import.meta.dir, "..", "dev.ts"), "utf8");

  it("injects the hosting relay check into the one CollabManager", () => {
    const at = src.indexOf("const collabManager = new CollabManager({");
    expect(at).toBeGreaterThan(0);
    const block = src.slice(at, src.indexOf("\n});", at));
    expect(block).toContain("authorizeRelay");
    expect(block).toContain("hostingRelayAuthz");
  });

  it("hands the direct host only the checked relay from /api/collab/status", () => {
    const at = src.indexOf(`p === "/api/collab/status"`);
    expect(at).toBeGreaterThan(0);
    const line = src.slice(at, src.indexOf("\n", at));
    expect(line).toContain("authorizedRelay()");
    expect(line).not.toContain("relay: effectiveRelay()");
  });
});

describe("CollabManager hosting relay check", () => {
  it("refuses to start with the join path's reason, before any transport, room or link", async () => {
    const { mgr, transports, checked } = setup(RELAY, { ok: false });
    let err: unknown = null;
    try { await mgr.start(); } catch (e) { err = e; }
    expect(checked).toEqual(["wss://relay.example.org"]);
    expect((err as Error | null)?.message).toBe(REFUSED);
    expect(transports.length).toBe(0);
    expect(mgr.active).toBe(false);
    expect(mgr.status().roomId).toBeUndefined();
    expect(mgr.status().viewLink).toBeUndefined();
  });

  it("starts as before when the relay is approved", async () => {
    const { mgr, transports, checked } = setup(RELAY, { ok: true });
    const st = await mgr.start();
    expect(checked).toEqual(["wss://relay.example.org"]);
    expect(st.active).toBe(true);
    expect(transports.length).toBe(1);
  });

  it("gives the direct peer-to-peer host the same answer for its signalling relay", () => {
    const refused = authorizedRelayOf(setup(RELAY, { ok: false }).mgr);
    expect(typeof refused).toBe("function");
    const no = refused!();
    expect(no.ok).toBe(false);
    expect(no.reason).toBe(REFUSED);
    expect(no.relay).toBeUndefined();

    const yes = authorizedRelayOf(setup(RELAY, { ok: true }).mgr)!();
    expect(yes.ok).toBe(true);
    expect(yes.relay?.wsBase).toBe("wss://relay.example.org");
  });

  it("checks again when a running share reconnects, and ends it once the relay is no longer approved", async () => {
    const allow = { ok: true };
    const { mgr, transports, checked } = setup(RELAY, allow);
    await mgr.start();
    const t = transports[0];
    allow.ok = false;
    t.onClose?.("connection dropped", true);
    t.onOpen?.();
    expect(checked.length).toBeGreaterThanOrEqual(2);
    expect(t.closed).toBe(true);
    expect(mgr.active).toBe(false);
  });

  it("checks again after a planned rotation (a new open with no close), and ends the share once refused", async () => {
    const allow = { ok: true };
    const { mgr, transports, checked } = setup(RELAY, allow);
    await mgr.start();
    const t = transports[0];
    const before = checked.length;
    allow.ok = false;
    t.onOpen?.();
    expect(checked.length).toBeGreaterThan(before);
    expect(t.closed).toBe(true);
    expect(mgr.active).toBe(false);
  });

  it("keeps a running share through a reconnect while the relay stays approved", async () => {
    const { mgr, transports, checked } = setup(RELAY, { ok: true });
    await mgr.start();
    const t = transports[0];
    t.onClose?.("connection dropped", true);
    t.onOpen?.();
    expect(checked.length).toBeGreaterThanOrEqual(2);
    expect(t.closed).toBe(false);
    expect(mgr.active).toBe(true);
  });
});
