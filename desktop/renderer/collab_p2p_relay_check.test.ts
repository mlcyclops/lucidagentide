// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/collab_p2p_relay_check.test.ts: a direct peer-to-peer share asks the engine's hosting relay
// check before every dial of its signalling socket, dials only after a yes, and ends when the answer is no.

import { afterEach, describe, expect, it, jest } from "bun:test";
import { p2pHostActive, startP2PHost, stopP2PHost } from "./collab_p2p.ts";
import type { WebSocketLike } from "../collab/relay_client.ts";

class FakeWs implements WebSocketLike {
  binaryType = "arraybuffer";
  readyState = 0;
  onopen: ((ev?: unknown) => void) | null = null;
  onmessage: ((ev: { data: unknown }) => void) | null = null;
  onerror: ((ev?: unknown) => void) | null = null;
  onclose: ((ev: { code: number; reason: string }) => void) | null = null;
  send(): void {}
  close(): void { this.readyState = 3; }
  open(): void { this.readyState = 1; this.onopen?.(); }
  drop(): void { this.readyState = 3; this.onclose?.({ code: 1006, reason: "dropped" }); }
}

async function host(allow: { ok: boolean }) {
  const sockets: FakeWs[] = [];
  const asked: Promise<{ ok: boolean; error?: string }>[] = [];
  const refused: string[] = [];
  await startP2PHost({
    relayWsBase: "wss://relay.example.org", relayHttpBase: "https://relay.example.org", relayLabel: "relay.example.org", relaySource: "self-hosted",
    header: { sessionId: "s", title: "t", model: "m", hostName: "h" }, allowEdit: false, ice: null,
    wsFactory: () => { const ws = new FakeWs(); sockets.push(ws); return ws; },
    authorizeRelay: () => { const answer = Promise.resolve(allow.ok ? { ok: true } : { ok: false, error: "relay relay.example.org is not in the approved relay list (Acme)" }); asked.push(answer); return answer; },
    onRelayRefused: (r) => refused.push(r),
  });
  await settle();
  sockets[0]?.open();
  return { sockets, asked, refused };
}

// The share acts some turns after an answer resolves.
const settle = async () => { for (let i = 0; i < 30; i++) await Promise.resolve(); };

afterEach(() => stopP2PHost());

describe("direct share relay check before each dial", () => {
  it("asks before the first dial and dials after the yes", async () => {
    const { asked, sockets } = await host({ ok: true });
    expect(asked.length).toBe(1);
    expect(sockets.length).toBe(1);
    expect(p2pHostActive()).toBe(true);
  });

  it("a refused first dial opens no socket and ends the share with the reason", async () => {
    const { asked, sockets, refused } = await host({ ok: false });
    expect(asked.length).toBe(1);
    expect(sockets.length).toBe(0);
    expect(p2pHostActive()).toBe(false);
    expect(refused).toEqual(["relay relay.example.org is not in the approved relay list (Acme)"]);
  });

  it("a refused reconnect dials no socket and ends the share with the reason", async () => {
    jest.useFakeTimers();
    try {
      const allow = { ok: true };
      const { sockets, asked, refused } = await host(allow);
      allow.ok = false;
      sockets[0]!.drop();
      jest.advanceTimersByTime(60_000); // the socket's backoff retry asks before it dials
      await settle();
      sockets[1]?.open();
      await settle();
      expect(asked.length).toBe(2);
      expect(sockets.length).toBe(1);
      expect(p2pHostActive()).toBe(false);
      expect(refused).toEqual(["relay relay.example.org is not in the approved relay list (Acme)"]);
    } finally { jest.useRealTimers(); }
  });

  it("keeps the share through a reconnect while approved", async () => {
    jest.useFakeTimers();
    try {
      const { sockets, asked, refused } = await host({ ok: true });
      sockets[0]!.drop();
      jest.advanceTimersByTime(60_000);
      await settle();
      expect(asked.length).toBe(2);
      expect(sockets.length).toBe(2);
      expect(p2pHostActive()).toBe(true);
      expect(refused).toEqual([]);
    } finally { jest.useRealTimers(); }
  });
});

describe("direct share relay re-check when the engine does not answer", () => {
  async function run(answers: { ok: boolean; error?: string; unreachable?: boolean }[], managed: boolean) {
    const sockets: FakeWs[] = [];
    const ended: [string, string][] = [];
    let n = 0;
    await startP2PHost({
      relayWsBase: "wss://relay.example.org", relayHttpBase: "https://relay.example.org", relayLabel: "relay.example.org", relaySource: "self-hosted",
      header: { sessionId: "s", title: "t", model: "m", hostName: "h" }, allowEdit: false, ice: null,
      wsFactory: () => { const ws = new FakeWs(); sockets.push(ws); return ws; },
      authorizeRelay: async () => (n++ ? answers[Math.min(n - 2, answers.length - 1)]! : { ok: true }), // the first dial is approved
      managed: () => managed,
      onRelayRefused: (reason, kind) => ended.push([reason, kind]),
    });
    await settle();
    sockets[0]!.open();
    sockets[0]!.drop();
    // Each retry waits on a timer; step the clock and let the answers settle, a turn at a time.
    for (let i = 0; i < 10; i++) { await Promise.resolve(); await Promise.resolve(); jest.advanceTimersByTime(5_000); }
    for (let i = 0; i < 5; i++) await Promise.resolve();
    return { ended, asked: () => n - 1, sockets };
  }
  const NO_ANSWER = { ok: false, error: "backend unreachable", unreachable: true };

  it("an unmanaged machine keeps the share when the engine never answers", async () => {
    jest.useFakeTimers();
    try {
      const { ended, asked } = await run([NO_ANSWER], false);
      expect(asked()).toBeGreaterThan(1);
      expect(ended).toEqual([]);
      expect(p2pHostActive()).toBe(true);
    } finally { jest.useRealTimers(); }
  });

  it("a managed machine ends the share when the engine never answers", async () => {
    jest.useFakeTimers();
    try {
      const { ended, asked, sockets } = await run([NO_ANSWER], true);
      expect(sockets.length).toBe(1);
      expect(asked()).toBeGreaterThan(1);
      expect(ended.map((e) => e[1])).toEqual(["relay_unreachable"]);
      expect(p2pHostActive()).toBe(false);
    } finally { jest.useRealTimers(); }
  });

  it("a late answer that approves keeps the share", async () => {
    jest.useFakeTimers();
    try {
      const { ended, sockets } = await run([NO_ANSWER, { ok: true }], true);
      expect(sockets.length).toBe(2);
      expect(ended).toEqual([]);
      expect(p2pHostActive()).toBe(true);
    } finally { jest.useRealTimers(); }
  });

  it("a refusal after a missed answer ends the share as not approved", async () => {
    jest.useFakeTimers();
    try {
      const { ended } = await run([NO_ANSWER, { ok: false, error: "relay relay.example.org is not in the approved relay list (Acme)" }], false);
      expect(ended).toEqual([["relay relay.example.org is not in the approved relay list (Acme)", "relay_not_approved"]]);
      expect(p2pHostActive()).toBe(false);
    } finally { jest.useRealTimers(); }
  });
});

describe("direct share relay re-check when the engine accepts and stays silent", () => {
  it("each question has a time limit, so a managed machine still ends the share", async () => {
    jest.useFakeTimers();
    try {
      const sockets: FakeWs[] = [];
      const ended: string[] = [];
      let asked = 0;
      await startP2PHost({
        relayWsBase: "wss://relay.example.org", relayHttpBase: "https://relay.example.org", relayLabel: "relay.example.org", relaySource: "self-hosted",
        header: { sessionId: "s", title: "t", model: "m", hostName: "h" }, allowEdit: false, ice: null,
        wsFactory: () => { const ws = new FakeWs(); sockets.push(ws); return ws; },
        authorizeRelay: () => (asked++ ? new Promise(() => {}) : Promise.resolve({ ok: true })), // after the first dial it never settles
        managed: () => true,
        onRelayRefused: (_reason, kind) => ended.push(kind),
      });
      await settle();
      sockets[0]!.open();
      sockets[0]!.drop();
      for (let i = 0; i < 20; i++) { await Promise.resolve(); await Promise.resolve(); jest.advanceTimersByTime(5_000); }
      for (let i = 0; i < 5; i++) await Promise.resolve();
      expect(asked).toBe(4);
      expect(sockets.length).toBe(1);
      expect(ended).toEqual(["relay_unreachable"]);
      expect(p2pHostActive()).toBe(false);
    } finally { jest.useRealTimers(); }
  });
});

describe("the dock remembers whether the LUCID relay is approved, per refusal reason", () => {
  it("keeps an answer and forgets a missing one", async () => {
    const m = await import("./collab_p2p.ts");
    const keep = (m as Record<string, unknown>).hostedAnswerToKeep as ((reason: string, a: { ok: boolean; unreachable?: boolean }) => { reason: string; ok: boolean } | null) | undefined;
    expect(typeof keep).toBe("function");
    expect(keep!("r", { ok: true })).toEqual({ reason: "r", ok: true });
    expect(keep!("r", { ok: false })).toEqual({ reason: "r", ok: false });
    expect(keep!("r", { ok: false, unreachable: true })).toBeNull();
  });
});

describe("direct share whose first dial failed", () => {
  it("the open that follows is checked, and a refusal ends the share", async () => {
    jest.useFakeTimers();
    try {
      const sockets: FakeWs[] = [];
      const asked: Promise<{ ok: boolean; error?: string }>[] = [];
      let ok = true;
      await startP2PHost({
        relayWsBase: "wss://relay.example.org", relayHttpBase: "https://relay.example.org", relayLabel: "relay.example.org", relaySource: "self-hosted",
        header: { sessionId: "s", title: "t", model: "m", hostName: "h" }, allowEdit: false, ice: null,
        wsFactory: () => { const ws = new FakeWs(); sockets.push(ws); return ws; },
        authorizeRelay: () => { const a = Promise.resolve(ok ? { ok: true } : { ok: false, error: "relay relay.example.org is not in the approved relay list (Acme)" }); asked.push(a); return a; },
        onRelayRefused: () => {},
      });
      await settle();
      sockets[0]!.drop(); // the first dial never opened
      ok = false;
      jest.advanceTimersByTime(60_000);
      await settle();
      expect(asked.length).toBe(2);
      expect(sockets.length).toBe(1);
      expect(p2pHostActive()).toBe(false);
    } finally { jest.useRealTimers(); }
  });
});
