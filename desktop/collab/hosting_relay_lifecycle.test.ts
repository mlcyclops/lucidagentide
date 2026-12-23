// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/hosting_relay_lifecycle.test.ts: which relay counts as this device's own, how a hosted share
// starts and ends, and what is recorded when the relay check ends it.

import { describe, expect, it } from "bun:test";
import * as manager from "./manager.ts";
import { CollabManager, type CollabManagerDeps, type RelayTarget } from "./manager.ts";
import { recordCollabAudit, recordCollabShareStopped } from "./collab_audit.ts";
import type { HostTransport } from "./host.ts";
import type { LucidCollabFrame } from "./frames.ts";
import type { RelayControlMessage } from "@oh-my-pi/pi-wire";
import type { ManagedConfig, RelayAuthz } from "../managed_config.ts";

const fns: Record<string, unknown> = { ...manager };
type HostingAuthz = (wsBase: string, serving: string | null, mc: ManagedConfig | null) => RelayAuthz;
const hostingAuthz = fns.hostingAuthz as HostingAuthz | undefined;
const isHostedRelay = fns.isHostedRelay as ((wsBase: string) => boolean) | undefined;
const isRelayWsUrl = fns.isRelayWsUrl as ((url: string) => boolean) | undefined;

const POLICY: ManagedConfig = { orgName: "Acme", collab: { allowedRelays: ["relay.corp.example"] } } as ManagedConfig;

describe("this device's own relay is decided from the relay it serves now", () => {
  it("is exported", () => { expect(typeof hostingAuthz).toBe("function"); });
  it("the relay it serves is its own", () => {
    expect(hostingAuthz!("ws://127.0.0.1:8790", "ws://127.0.0.1:8790", POLICY).ok).toBe(true);
  });
  it("the same address once it stopped serving needs allowedRelays", () => {
    const a = hostingAuthz!("ws://127.0.0.1:8790", null, POLICY);
    expect(a.ok).toBe(false);
    expect(a.reason).toBe("relay 127.0.0.1 is not in the approved relay list (Acme)");
  });
  it("another port on loopback needs allowedRelays", () => {
    expect(hostingAuthz!("ws://127.0.0.1:8791", "ws://127.0.0.1:8790", POLICY).ok).toBe(false);
  });
  it("a listed relay is allowed", () => {
    expect(hostingAuthz!("wss://relay.corp.example", null, POLICY).ok).toBe(true);
  });
});

describe("the hosted relay is recognised by its host name", () => {
  it("is exported", () => { expect(typeof isHostedRelay).toBe("function"); });
  for (const [url, want] of [
    ["wss://relay.aiworkshopapps.com", true],
    ["wss://RELAY.aiworkshopapps.com:443/", true],
    ["ws://relay.aiworkshopapps.com:x@127.0.0.1:9000", false],
    ["wss://relay.aiworkshopapps.com.example.org", false],
    ["https://relay.aiworkshopapps.com", false],
    ["ws://relay.aiworkshopapps.com", false],
  ] as const) it(`${url} -> ${want}`, () => { expect(isHostedRelay!(url)).toBe(want); });
});

describe("a saved relay address is ws or wss", () => {
  it("is exported", () => { expect(typeof isRelayWsUrl).toBe("function"); });
  for (const [url, want] of [
    ["wss://relay.corp.example", true],
    ["ws://127.0.0.1:8790", true],
    ["relay.corp.example", false],
    ["https://relay.corp.example", false],
    ["", false],
  ] as const) it(`${JSON.stringify(url)} -> ${want}`, () => { expect(isRelayWsUrl!(url)).toBe(want); });
});

class MockTransport implements HostTransport {
  onOpen?: () => void;
  onFrame?: (frame: LucidCollabFrame, fromPeer: number) => void;
  onControl?: (msg: RelayControlMessage) => void;
  onClose?: (reason: string, willReconnect: boolean) => void;
  closed = false;
  constructor(private readonly fail = false) {}
  connect(): void { if (this.fail) throw new Error("bad url"); this.onOpen?.(); }
  send(): void {}
  close(): void { this.closed = true; }
}

const RELAY: RelayTarget = { wsBase: "wss://relay.example.org", httpBase: "https://relay.example.org", label: "relay.example.org", source: "self-hosted" };

function setup(opts: { allow?: { ok: boolean }; fail?: boolean } = {}) {
  const allow = opts.allow ?? { ok: true };
  const transports: MockTransport[] = [];
  const dialed: RelayTarget[] = [];
  const ended: string[] = [];
  const d: CollabManagerDeps & { onRelayEnded(reason: string): void } = {
    resolveRelay: () => RELAY,
    authorizeRelay: () => (allow.ok ? { ok: true } : { ok: false, reason: "relay relay.example.org is not in the approved relay list (Acme)" }),
    sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
    makeTransport: (o: { wsUrl: string; key: CryptoKey; relay?: RelayTarget }) => { if (o.relay) dialed.push(o.relay); const t = new MockTransport(opts.fail); transports.push(t); return t; },
    now: () => 1_720_000_000_000,
    onRelayEnded: (r) => ended.push(r),
  };
  return { mgr: new CollabManager(d), transports, dialed, ended, allow };
}

describe("CollabManager start and stop", () => {
  it("two starts at once leave one share, and the other one closed", async () => {
    const { mgr, transports } = setup();
    await Promise.all([mgr.start(), mgr.start()].map((p) => p.catch(() => null)));
    expect(mgr.active).toBe(true);
    expect(transports.filter((t) => !t.closed).length).toBe(1);
    mgr.stop();
    expect(transports.every((t) => t.closed)).toBe(true);
  });

  it("a stop while a start is under way keeps the share down", async () => {
    const { mgr, transports } = setup();
    const p = mgr.start().catch(() => null);
    mgr.stop();
    await p;
    expect(mgr.active).toBe(false);
    expect(transports.filter((t) => !t.closed).length).toBe(0);
  });

  it("a transport that cannot start leaves the manager idle", async () => {
    const { mgr } = setup({ fail: true });
    let err: unknown = null;
    try { await mgr.start(); } catch (e) { err = e; }
    expect(err).not.toBeNull();
    expect(mgr.active).toBe(false);
    expect(mgr.status().active).toBe(false);
  });

  it("the transport is built from the relay that was checked", async () => {
    const { mgr, dialed } = setup();
    await mgr.start();
    expect(dialed.map((r) => r.wsBase)).toEqual(["wss://relay.example.org"]);
  });

  it("a share the relay check ends is reported with the reason", async () => {
    const { mgr, transports, ended, allow } = setup();
    await mgr.start();
    allow.ok = false;
    transports[0]!.onClose?.("dropped", true);
    expect(mgr.active).toBe(false);
    expect(ended).toEqual(["relay relay.example.org is not in the approved relay list (Acme)"]);
  });
});

describe("the audit trail names why a share ended", () => {
  it("an engine-hosted share stopped by the relay check", () => {
    const lines: unknown[] = [];
    recordCollabShareStopped({ transport: "relay", access: "view", roomId: "r", reason: "relay_not_approved" }, (e: unknown) => { lines.push(e); });
    expect(JSON.stringify(lines)).toContain("relay_not_approved");
  });
  it("a direct share reported by the page keeps only a known reason", () => {
    const lines: unknown[] = [];
    const sink = (e: unknown) => { lines.push(e); };
    recordCollabAudit("share_stopped", { transport: "direct-p2p", reason: "relay_not_approved" }, sink);
    recordCollabAudit("share_stopped", { transport: "direct-p2p", reason: "anything else" }, sink);
    expect(JSON.stringify(lines[0])).toContain("relay_not_approved");
    expect(JSON.stringify(lines[1])).not.toContain("anything else");
  });
});

describe("the sign-in token travels over wss, or plain ws only to this machine", () => {
  const tokenTransportOk = fns.tokenTransportOk as ((wsBase: string) => boolean) | undefined;
  it("is exported", () => { expect(typeof tokenTransportOk).toBe("function"); });
  for (const [url, want] of [
    ["wss://relay.corp.example", true],
    ["ws://127.0.0.1:8790", true],
    ["ws://[::1]:8790", true],
    ["ws://localhost:8790", true],
    ["ws://relay.corp.example:8790", false],
    ["ws://10.0.0.5:8790", false],
    ["not a url", false],
  ] as const) it(`${url} -> ${want}`, () => { expect(tokenTransportOk!(url)).toBe(want); });
});

describe("this device's own relay is asked again after the key is ready", () => {
  it("a relay that stopped serving during the start is not dialed", async () => {
    const own: RelayTarget = { wsBase: "ws://127.0.0.1:8790", httpBase: "http://127.0.0.1:8790", label: "this device", source: "embedded" };
    let serving = true;
    const transports: MockTransport[] = [];
    const mgr = new CollabManager({
      resolveRelay: () => own,
      authorizeRelay: () => (serving ? { ok: true } : { ok: false, reason: "relay 127.0.0.1 is not in the approved relay list (Acme)" }),
      sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
      makeTransport: () => { const t = new MockTransport(); transports.push(t); return t; },
      now: () => 0,
    });
    const p = mgr.start();
    serving = false;
    let err: unknown = null;
    try { await p; } catch (e) { err = e; }
    expect((err as Error | null)?.message).toBe("relay 127.0.0.1 is not in the approved relay list (Acme)");
    expect(transports.length).toBe(0);
    expect(mgr.active).toBe(false);
  });
});
