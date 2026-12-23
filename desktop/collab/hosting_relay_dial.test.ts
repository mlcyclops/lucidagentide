// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/hosting_relay_dial.test.ts: every dial of a hosting socket (the first, a retry, a rotation) asks the
// relay check first, and a share whose first dial failed is checked when its retry opens.

import { describe, expect, it, jest } from "bun:test";
import { CollabSocket, type WebSocketLike } from "./relay_client.ts";
import { CollabManager, type RelayTarget } from "./manager.ts";
import { generateRoomKey, importRoomKey } from "./crypto.ts";
import type { HostTransport } from "./host.ts";

class FakeWs implements WebSocketLike {
  binaryType = "arraybuffer";
  readyState = 0;
  sent: unknown[] = [];
  onopen: ((ev?: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onerror: ((ev?: unknown) => void) | null = null;
  onclose: ((ev: { code: number; reason: string }) => void) | null = null;
  send(d: unknown): void { this.sent.push(d); }
  close(): void { this.readyState = 3; }
  open(): void { this.readyState = 1; this.onopen?.(); }
  drop(): void { this.readyState = 3; this.onclose?.({ code: 1006, reason: "dropped" }); }
}

const REFUSED = "relay relay.example.org is not in the approved relay list (Example Corp)";

describe("CollabSocket asks the relay check before each dial", () => {
  it("a refused first dial opens no socket and ends with the reason", async () => {
    const key = await importRoomKey(generateRoomKey());
    const sockets: FakeWs[] = [];
    const sock = new CollabSocket({ wsUrl: "wss://relay.example.org/r/a", role: "host", key, wsFactory: () => { const w = new FakeWs(); sockets.push(w); return w; }, authorizeDial: () => REFUSED } as ConstructorParameters<typeof CollabSocket>[0]);
    const closes: [string, boolean][] = [];
    sock.onClose = (r, w) => closes.push([r, w]);
    sock.connect();
    expect(sockets.length).toBe(0);
    expect(closes).toEqual([[REFUSED, false]]);
  });

  it("a retry is not dialed once the relay is refused, and no token is sent", async () => {
    jest.useFakeTimers();
    try {
      const key = await importRoomKey(generateRoomKey());
      const sockets: FakeWs[] = [];
      let allow = true;
      let tokens = 0;
      const sock = new CollabSocket({
        wsUrl: "wss://relay.example.org/r/a", role: "host", key,
        wsFactory: () => { const w = new FakeWs(); sockets.push(w); return w; },
        authToken: () => { tokens++; return "t"; },
        authorizeDial: () => (allow ? null : REFUSED),
      } as ConstructorParameters<typeof CollabSocket>[0]);
      const closes: [string, boolean][] = [];
      sock.onClose = (r, w) => closes.push([r, w]);
      sock.connect();
      expect(sockets.length).toBe(1);
      sockets[0]!.drop();
      allow = false;
      jest.advanceTimersByTime(60_000);
      expect(sockets.length).toBe(1);
      expect(tokens).toBe(0);
      expect(closes.at(-1)).toEqual([REFUSED, false]);
    } finally { jest.useRealTimers(); }
  });
});

class MockTransport implements HostTransport {
  onOpen?: () => void;
  onFrame?: () => void;
  onControl?: () => void;
  onClose?: (reason: string, willReconnect: boolean) => void;
  closed = false;
  connect(): void { /* the first dial fails: no open */ }
  send(): void {}
  close(): void { this.closed = true; }
}

describe("CollabManager after a failed first dial", () => {
  it("the open that follows a failed first dial is checked", async () => {
    const relay: RelayTarget = { wsBase: "wss://relay.example.org", httpBase: "https://relay.example.org", label: "r", source: "self-hosted" };
    let allow = true;
    const ended: string[] = [];
    const transports: MockTransport[] = [];
    const mgr = new CollabManager({
      resolveRelay: () => relay,
      authorizeRelay: () => (allow ? { ok: true } : { ok: false, reason: REFUSED }),
      sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
      makeTransport: () => { const t = new MockTransport(); transports.push(t); return t; },
      now: () => 0,
      onRelayEnded: (r) => ended.push(r),
    });
    await mgr.start();
    const t = transports[0]!;
    t.onClose?.("first dial failed", true);
    allow = false;
    t.onOpen?.(); // the retry opened
    expect(mgr.active).toBe(false);
    expect(ended).toEqual([REFUSED]);
  });

  it("a dial the socket refused ends the share with the reason", async () => {
    const relay: RelayTarget = { wsBase: "wss://relay.example.org", httpBase: "https://relay.example.org", label: "r", source: "self-hosted" };
    let allow = true;
    const ended: string[] = [];
    let dialCheck: (() => string | null) | undefined;
    const transports: MockTransport[] = [];
    const mgr = new CollabManager({
      resolveRelay: () => relay,
      authorizeRelay: () => (allow ? { ok: true } : { ok: false, reason: REFUSED }),
      sessionInfo: () => ({ sessionId: "s", title: "t", model: "m", hostName: "h" }),
      makeTransport: (o: { authorizeDial?: () => string | null }) => { dialCheck = o.authorizeDial; const t = new MockTransport(); transports.push(t); return t; },
      now: () => 0,
      onRelayEnded: (r) => ended.push(r),
    });
    await mgr.start();
    expect(typeof dialCheck).toBe("function");
    expect(dialCheck!()).toBeNull();
    allow = false;
    expect(dialCheck!()).toBe(REFUSED);
    transports[0]!.onClose?.(REFUSED, false); // the socket's terminal close after the refused dial
    expect(mgr.active).toBe(false);
    expect(ended).toEqual([REFUSED]);
  });
});
