// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/collab/push_frames.test.ts - P-PWAPUSH.1 (ADR-0793): the phone's push subscription over the collab channel.
//
// A real CollabGuest and a real CollabHost talk through a pipe that SEALS every frame with the room key (crypto.ts), the
// way the relay carries them, and the host's sink is the engine's real PhonePush (memory store). Proves:
//   - the frame round trip: status -> push-info (VAPID key, not subscribed), subscribe -> held, unsubscribe -> dropped;
//   - the subscription never crosses in clear: no sealed frame on the wire contains the endpoint or the auth secret;
//   - fail-closed: a view guest's core refuses to send, and a raw `push` frame from a view peer is answered with
//     available false and reaches no sink; a host without a sink answers available false;
//   - `push` is a guest frame and `push-info` a host frame (an older peer simply ignores them).

import { describe, expect, it } from "bun:test";
import { CollabHost, type CollabPushSink, type HostTransport } from "./host.ts";
import { CollabGuest, type GuestTransport } from "./guest.ts";
import { generateRoomKey, generateWriteToken, importRoomKey, open, seal } from "./crypto.ts";
import { COLLAB_PROTOCOL_VERSION, isGuestFrame, isHostFrame, type LucidCollabFrame, type PushInfoFrame, type WelcomeFrame } from "./frames.ts";
import { DEFAULT_ATTENTION_PREFS } from "../attention.ts";
import { memoryPhonePushStore, PhonePush } from "../phone_push.ts";
import { b64uEncode, generateEcdhKeyPair } from "../web_push.ts";
import type { FeatureVerdict } from "../regulated_policy.ts";

const HEADER = { sessionId: "s1", title: "Push", model: "m", hostName: "desk", startedAt: 1 };
const GUEST_PEER = 7;
/** An allowing policy, names shown, audit discarded: results never depend on this machine's FIPS, lockdown or managed config. */
const OPEN = { policy: (): FeatureVerdict => ({ allowed: true, by: null, reason: "" }), agentName: (n: string) => n, audit: () => {} };

/** Host and guest transports joined by a sealing pipe; `wire` holds every sealed frame, as the relay would see it. */
async function pipe() {
  const key = await importRoomKey(generateRoomKey());
  const wire: Uint8Array[] = [];
  let chain: Promise<void> = Promise.resolve(); // one queue: frames arrive in the order they were sent
  const carry = (frame: LucidCollabFrame, to: (f: LucidCollabFrame) => void): void => {
    chain = chain.then(async () => { const sealed = await seal(key, frame); wire.push(sealed); to(await open(key, sealed)); });
  };
  const host: HostTransport = { connect() {}, close() {}, send: (frame) => carry(frame, (f) => guest.onFrame?.(f, 0)) };
  const guest: GuestTransport = { connect() { guest.onOpen?.(); }, close() {}, send: (frame) => carry(frame, (f) => host.onFrame?.(f, GUEST_PEER)) };
  return { host, guest, wire };
}

/** The push-info answers a guest receives, in order: `next()` resolves with the next one. */
function answers() {
  const got: PushInfoFrame[] = [];
  const waiting: ((i: PushInfoFrame) => void)[] = [];
  return {
    take: (i: PushInfoFrame): void => { const w = waiting.shift(); if (w) w(i); else got.push(i); },
    next: (): Promise<PushInfoFrame> => {
      const i = got.shift();
      if (i) return Promise.resolve(i);
      const { promise, resolve } = Promise.withResolvers<PushInfoFrame>();
      waiting.push(resolve);
      return promise;
    },
  };
}

/** A guest on the pipe, and the promise of its welcome. */
function join(t: GuestTransport, name: string, writeToken: Uint8Array | null, onInfo: (i: PushInfoFrame) => void) {
  const { promise: welcomed, resolve } = Promise.withResolvers<WelcomeFrame>();
  const guest = new CollabGuest(t, { name, writeToken }, { onWelcome: resolve, onPushInfo: onInfo });
  guest.start();
  return { guest, welcomed };
}

async function phoneSub(endpoint: string) {
  const keys = await generateEcdhKeyPair();
  return { endpoint, keys: { p256dh: b64uEncode(keys.publicRaw), auth: b64uEncode(crypto.getRandomValues(new Uint8Array(16))) } };
}

describe("push frames (P-PWAPUSH.1)", () => {
  it("are a guest frame and a host frame", () => {
    expect(isGuestFrame({ t: "push", op: "status" })).toBe(true);
    expect(isHostFrame({ t: "push-info", available: false, subscribed: false })).toBe(true);
  });

  it("round-trip status, subscribe and unsubscribe between a real guest and host, sealed on the wire", async () => {
    const p = await pipe();
    const token = generateWriteToken();
    const engine = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => DEFAULT_ATTENTION_PREFS });
    new CollabHost(p.host, { header: HEADER, writeToken: token, allowGuestWrite: true, push: engine.sink() }).start();
    const infos = answers();
    const { guest, welcomed } = join(p.guest, "rick@example.com", token, infos.take);
    expect((await welcomed).readOnly).toBe(false);

    expect(guest.pushStatus()).toBe(true);
    const first = await infos.next();
    expect(first.available).toBe(true);
    expect(first.subscribed).toBe(false);
    expect(first.vapidKey).toBe((await engine.vapidKeys())!.publicKey);

    const sub = await phoneSub("https://fcm.googleapis.com/fcm/send/phone-endpoint-123");
    expect(guest.pushSubscribe(sub, "iPhone")).toBe(true);
    expect(await infos.next()).toMatchObject({ available: true, subscribed: true });
    expect(engine.has("rick@example.com", sub.endpoint)).toBe(true);
    expect(engine.phones()).toEqual([{ guest: "rick@example.com", devices: [{ device: "iPhone", addedAt: expect.any(Number) }] }]);

    expect(guest.pushStatus(sub.endpoint)).toBe(true);
    expect((await infos.next()).subscribed).toBe(true);

    expect(guest.pushUnsubscribe(sub.endpoint)).toBe(true);
    expect((await infos.next()).subscribed).toBe(false);
    expect(engine.phones()).toEqual([]);

    // the relay only ever carried ciphertext: neither the endpoint nor the auth secret is on the wire in clear
    const seen = p.wire.map((b) => Buffer.from(b).toString("latin1")).join("\n");
    expect(p.wire.length).toBeGreaterThan(4);
    expect(seen).not.toContain("phone-endpoint-123");
    expect(seen).not.toContain(sub.keys.auth);
  });

  it("refuses a view guest (core and host), and a host without a sink answers available false", async () => {
    const p = await pipe();
    const engine = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => DEFAULT_ATTENTION_PREFS });
    const real = engine.sink();
    const sinkCalls: string[] = [];
    const sink: CollabPushSink = { ...real, subscribe: (guest, sub, device) => { sinkCalls.push("subscribe"); return real.subscribe(guest, sub, device); } };
    new CollabHost(p.host, { header: HEADER, writeToken: generateWriteToken(), allowGuestWrite: true, push: sink }).start();
    const infos = answers();
    const { guest: viewer, welcomed } = join(p.guest, "viewer@example.com", null, infos.take);
    expect((await welcomed).readOnly).toBe(true);
    expect(viewer.pushStatus()).toBe(false);
    expect(viewer.pushSubscribe(await phoneSub("https://fcm.googleapis.com/fcm/send/v"), "x")).toBe(false);
    // a hostile view peer sends the frame anyway
    p.host.onFrame?.({ t: "push", op: "subscribe", subscription: await phoneSub("https://fcm.googleapis.com/fcm/send/v") }, GUEST_PEER);
    const refused = await infos.next();
    expect(refused).toMatchObject({ available: false, subscribed: false });
    expect(refused.vapidKey).toBeUndefined();
    expect(sinkCalls).toEqual([]);
    expect(engine.phones()).toEqual([]);

    const q = await pipe();
    const token = generateWriteToken();
    new CollabHost(q.host, { header: HEADER, writeToken: token, allowGuestWrite: true }).start();
    const got = answers();
    const { guest: editor, welcomed: edited } = join(q.guest, "rick@example.com", token, got.take);
    expect((await edited).readOnly).toBe(false);
    expect(editor.pushStatus()).toBe(true);
    expect(await got.next()).toMatchObject({ available: false, subscribed: false });
  });

  it("answers the policy's reason when phone push is refused, and makes no VAPID key", async () => {
    const p = await pipe();
    const token = generateWriteToken();
    const store = memoryPhonePushStore();
    const engine = new PhonePush({ store, prefs: () => DEFAULT_ATTENTION_PREFS, policy: () => ({ allowed: false, by: "fips", reason: "POLICY-REASON" }) });
    new CollabHost(p.host, { header: HEADER, writeToken: token, allowGuestWrite: true, push: engine.sink() }).start();
    const infos = answers();
    const { guest, welcomed } = join(p.guest, "rick@example.com", token, infos.take);
    await welcomed;
    expect(guest.pushSubscribe(await phoneSub("https://fcm.googleapis.com/fcm/send/x"), "iPhone")).toBe(true);
    const info = await infos.next();
    expect(info).toMatchObject({ available: false, subscribed: false, message: "POLICY-REASON" });
    expect(engine.phones()).toEqual([]);
    expect(store.values.size).toBe(0);
  });

  it("an unregistered peer (no hello) is refused", () => {
    const sent: { frame: LucidCollabFrame; to: number }[] = [];
    const t: HostTransport = { connect() {}, close() {}, send: (frame, to = 0) => { sent.push({ frame, to }); } };
    const engine = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => DEFAULT_ATTENTION_PREFS });
    new CollabHost(t, { header: HEADER, allowGuestWrite: true, push: engine.sink() }).start();
    t.onFrame?.({ t: "push", op: "status" }, 9);
    expect(sent).toEqual([{ frame: { t: "push-info", available: false, subscribed: false, message: expect.any(String) }, to: 9 }]);
    expect(COLLAB_PROTOCOL_VERSION).toBe(1); // the additions are additive: the protocol version did not move
  });
});
