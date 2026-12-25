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

describe("CollabSocket waits for a relay check that answers later", () => {
  const turns = async (): Promise<void> => { for (let i = 0; i < 20; i++) await Promise.resolve(); };
  const sealed = (): Promise<void> => new Promise((r) => setTimeout(r, 20)); // sealing a frame takes real time
  async function socket() {
    const key = await importRoomKey(generateRoomKey());
    const sockets: FakeWs[] = [];
    const answers: ((refused: string | null) => void)[] = [];
    const sock = new CollabSocket({
      wsUrl: "wss://relay.example.org/r/a", role: "host", key,
      wsFactory: () => { const w = new FakeWs(); sockets.push(w); return w; },
      authorizeDial: () => new Promise<string | null>((r) => answers.push(r)),
    } as ConstructorParameters<typeof CollabSocket>[0]);
    const closes: [string, boolean][] = [];
    sock.onClose = (r, w) => closes.push([r, w]);
    return { sock, sockets, answers, closes };
  }

  it("no socket is dialed before the answer, and a yes dials and sends the waiting frames", async () => {
    const { sock, sockets, answers } = await socket();
    sock.connect();
    sock.send({ t: "bye", reason: "x" });
    await sealed();
    expect(sockets.length).toBe(0);
    sock.connect(); // a second connect while the check runs asks nothing new
    expect(answers.length).toBe(1);
    answers[0]!(null);
    await sealed();
    expect(sockets.length).toBe(1);
    expect(sockets[0]!.sent.length).toBe(0);
    sockets[0]!.open();
    await sealed();
    expect(sockets[0]!.sent.length).toBe(1);
  });

  it("a refusal dials no socket, drops the waiting frames and closes with the reason", async () => {
    const { sock, sockets, answers, closes } = await socket();
    sock.connect();
    sock.send({ t: "bye", reason: "x" });
    await sealed();
    answers[0]!(REFUSED);
    await sealed();
    expect(sockets.length).toBe(0);
    expect(closes).toEqual([[REFUSED, false]]);
    expect(sock.isClosed).toBe(true);
    sock.connect(); // a fresh connect that is approved starts with nothing waiting
    answers[1]!(null);
    await sealed();
    sockets[0]!.open();
    await sealed();
    expect(sockets[0]!.sent.length).toBe(0);
  });

  it("a reconnect that is refused sends nothing more: the frames of the gap are dropped", async () => {
    jest.useFakeTimers();
    try {
      const { sock, sockets, answers, closes } = await socket();
      sock.connect();
      answers[0]!(null);
      await turns();
      sockets[0]!.open();
      sockets[0]!.drop();
      sock.send({ t: "bye", reason: "x" });
      await turns();
      jest.advanceTimersByTime(60_000); // the backoff retry asks before it dials
      expect(answers.length).toBe(2);
      expect(sockets.length).toBe(1);
      answers[1]!(REFUSED);
      await turns();
      expect(sockets.length).toBe(1);
      expect(sockets[0]!.sent.length).toBe(0);
      expect(closes.at(-1)).toEqual([REFUSED, false]);
    } finally { jest.useRealTimers(); }
  });

  it("a check that fails to answer is a refusal, and close() while it runs dials nothing", async () => {
    const key = await importRoomKey(generateRoomKey());
    const sockets: FakeWs[] = [];
    const failing = new CollabSocket({ wsUrl: "wss://relay.example.org/r/a", role: "host", key, wsFactory: () => { const w = new FakeWs(); sockets.push(w); return w; }, authorizeDial: () => Promise.reject(new Error("x")) } as ConstructorParameters<typeof CollabSocket>[0]);
    const closes: [string, boolean][] = [];
    failing.onClose = (r, w) => closes.push([r, w]);
    failing.connect();
    await turns();
    expect(sockets.length).toBe(0);
    expect(closes).toEqual([["the relay check gave no answer", false]]);

    const s = await socket();
    s.sock.connect();
    s.sock.close();
    s.answers[0]!(null);
    await turns();
    expect(s.sockets.length).toBe(0);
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
