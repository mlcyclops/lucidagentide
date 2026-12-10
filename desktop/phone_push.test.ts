// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/phone_push.test.ts - P-PWAPUSH.1 (ADR-0793): the engine's paired phones and what reaches them.
//   - the payload is the kind, the lane name and the lane's opaque id only (P-PUSHOPEN.1, ADR-0797; decrypted from
//     what the fake push service received);
//   - the master switch, Phone push and the per-kind switches filter (the P-ATTN.1 preferences);
//   - subscriptions are validated, bounded per guest and in guests, kept in the store, and pruned on 404/410, on
//     unsubscribe and on revoke;
//   - the VAPID key pair is created once and kept; a store that refuses means no phone push, never a plaintext key;
//   - /api/phone-push is UI-token only and never shows an endpoint.

import { afterEach, describe, expect, it } from "bun:test";
import { DEFAULT_ATTENTION_PREFS, wantsPhonePush, type AttentionEvent, type AttentionPrefs } from "./attention.ts";
import { memoryPhonePushStore, parsePairedPhones, PHONE_PUSH_MAX_DEVICES, PHONE_PUSH_MAX_GUESTS, phonePushPayload, PhonePush, PUSH_SUBS_REF, PUSH_VAPID_REF } from "./phone_push.ts";
import { handlePhonePushRoutes } from "./phone_push_routes.ts";
import { _allowPushOriginForTest, b64uEncode, decryptPushPayload, generateEcdhKeyPair, generateVapidKeys, sendWebPush, type EcdhKeyPair } from "./web_push.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import type { FeatureVerdict } from "./regulated_policy.ts";

/** An allowing policy, names shown, audit discarded: results never depend on this machine's FIPS, lockdown or managed config. */
const OPEN = { policy: (): FeatureVerdict => ({ allowed: true, by: null, reason: "" }), agentName: (n: string) => n, audit: () => {} };
const ORIGIN = "http://127.0.0.1:7843";
const dec = new TextDecoder();
afterEach(() => _allowPushOriginForTest(null));

const ev = (kind: AttentionEvent["kind"], extra: Partial<AttentionEvent> = {}): AttentionEvent => ({ lane_id: "lane-1", lane_name: "Refactor auth", kind, at: 1, notify: true, ...extra });
const prefs = (p: Partial<AttentionPrefs> = {}): AttentionPrefs => ({ ...DEFAULT_ATTENTION_PREFS, kinds: { ...DEFAULT_ATTENTION_PREFS.kinds }, ...p });

interface Phone { keys: EcdhKeyPair; auth: Uint8Array; sub: { endpoint: string; keys: { p256dh: string; auth: string } } }
async function phone(endpoint: string): Promise<Phone> {
  const keys = await generateEcdhKeyPair();
  const auth = crypto.getRandomValues(new Uint8Array(16));
  return { keys, auth, sub: { endpoint, keys: { p256dh: b64uEncode(keys.publicRaw), auth: b64uEncode(auth) } } };
}

/** A fake push service: records every POST, answers with `status(url)`. */
function fakeService(status: (url: string) => number = () => 201) {
  const posts: { url: string; body: Uint8Array; headers: Record<string, string> }[] = [];
  const fetchImpl = (async (url: string, init: RequestInit) => {
    posts.push({ url, body: init.body as Uint8Array, headers: init.headers as Record<string, string> });
    return new Response(null, { status: status(url) });
  }) as unknown as typeof fetch;
  return { posts, fetchImpl };
}

describe("payload policy", () => {
  it("is the kind, the lane name and the lane's opaque id, nothing else", () => {
    const withExtras = { ...ev("needs-input"), transcript: "SECRET", cwd: "C:/work" } as AttentionEvent;
    expect(JSON.parse(phonePushPayload(withExtras))).toEqual({ kind: "needs-input", lane: "Refactor auth", laneId: "lane-1" });
    expect(JSON.parse(phonePushPayload(ev("done", { lane_name: "a\u0007b\n  c".padEnd(200, "x") }))).lane).toBe(`a b c${"x".repeat(75)}`);
  });

  it("leaves out an id that is not a plain opaque id (P-PUSHOPEN.1)", () => {
    for (const lane_id of ["", "lane 1", "lane#key", "../lane", "lane?x=1", "x".repeat(65)]) {
      expect(JSON.parse(phonePushPayload(ev("stuck", { lane_id })))).toEqual({ kind: "stuck", lane: "Refactor auth" });
    }
  });
});

describe("wantsPhonePush (P-ATTN.1 preferences)", () => {
  it("follows the master switch, Phone push, the per-kind switches and the event", () => {
    expect(wantsPhonePush(ev("needs-input"), prefs())).toBe(true);
    expect(wantsPhonePush(ev("needs-input"), prefs({ enabled: false }))).toBe(false);
    expect(wantsPhonePush(ev("needs-input"), prefs({ phone: false }))).toBe(false);
    const p = prefs();
    p.kinds.done = false;
    expect(wantsPhonePush(ev("done"), p)).toBe(false);
    expect(wantsPhonePush(ev("needs-approval"), p)).toBe(true);
    expect(wantsPhonePush(ev("needs-input", { notify: false }), prefs())).toBe(false); // a canceled turn: unread mark only
    expect(wantsPhonePush(ev("failed", { notify: true }), prefs())).toBe(false);
  });
});

describe("PhonePush subscriptions", () => {
  it("validates, keeps in the store and reloads", async () => {
    const store = memoryPhonePushStore();
    const push = new PhonePush({ ...OPEN, store, prefs: () => prefs(), now: () => 5 });
    const p = await phone("https://fcm.googleapis.com/fcm/send/one");
    expect(await push.subscribe("rick@example.com", p.sub, "iPhone")).toEqual({ ok: true });
    expect(push.has("rick@example.com", p.sub.endpoint)).toBe(true);
    expect(push.has("someone@example.com", p.sub.endpoint)).toBe(false);
    expect(push.phones()).toEqual([{ guest: "rick@example.com", devices: [{ device: "iPhone", addedAt: 5 }] }]);
    expect(store.values.get(PUSH_SUBS_REF)).toContain(p.sub.endpoint);
    const reloaded = new PhonePush({ ...OPEN, store, prefs: () => prefs() });
    expect(reloaded.has("rick@example.com", p.sub.endpoint)).toBe(true);
    // refused: not a known push service, unusable keys, not a subscription
    expect((await push.subscribe("rick@example.com", { ...p.sub, endpoint: "https://evil.example/push" }, "x")).ok).toBe(false);
    expect((await push.subscribe("rick@example.com", { endpoint: "https://fcm.googleapis.com/fcm/send/two", keys: { p256dh: "AAAA", auth: p.sub.keys.auth } }, "x")).ok).toBe(false);
    expect((await push.subscribe("rick@example.com", "nope", "x")).ok).toBe(false);
    expect((await push.subscribe("", p.sub, "x")).ok).toBe(false);
    expect(push.phones()[0]!.devices).toHaveLength(1);
  });

  it("is bounded per guest (newest kept) and in guests (a new guest is refused when full)", async () => {
    const push = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => prefs() });
    const subs: Phone[] = [];
    for (let i = 0; i < PHONE_PUSH_MAX_DEVICES + 2; i++) {
      subs.push(await phone(`https://fcm.googleapis.com/fcm/send/d${i}`));
      expect((await push.subscribe("rick@example.com", subs[i]!.sub, `Device ${i}`)).ok).toBe(true);
    }
    expect(push.phones()[0]!.devices.map((d) => d.device)).toEqual(["Device 2", "Device 3", "Device 4", "Device 5"]);
    expect(push.has("rick@example.com", subs[0]!.sub.endpoint)).toBe(false);
    for (let g = 1; g < PHONE_PUSH_MAX_GUESTS; g++) expect((await push.subscribe(`guest${g}@example.com`, (await phone(`https://fcm.googleapis.com/fcm/send/g${g}`)).sub, "x")).ok).toBe(true);
    const full = await push.subscribe("one-too-many@example.com", (await phone("https://fcm.googleapis.com/fcm/send/late")).sub, "x");
    expect(full.ok).toBe(false);
    expect(push.phones()).toHaveLength(PHONE_PUSH_MAX_GUESTS);
    // an existing guest can still add a device
    expect((await push.subscribe("guest1@example.com", (await phone("https://fcm.googleapis.com/fcm/send/g1b")).sub, "x")).ok).toBe(true);
  });

  it("moves an endpoint to the guest that hands it over, and drops it on unsubscribe and on revoke", async () => {
    const store = memoryPhonePushStore();
    const push = new PhonePush({ ...OPEN, store, prefs: () => prefs() });
    const p = await phone("https://web.push.apple.com/abc");
    await push.subscribe("a@example.com", p.sub, "iPhone");
    await push.subscribe("b@example.com", p.sub, "iPhone");
    expect(push.has("a@example.com", p.sub.endpoint)).toBe(false);
    expect(push.has("b@example.com", p.sub.endpoint)).toBe(true);
    expect(push.unsubscribe("a@example.com", p.sub.endpoint)).toBe(false); // not a's to drop
    expect(push.unsubscribe("b@example.com", p.sub.endpoint)).toBe(true);
    expect(push.phones()).toEqual([]);
    expect(store.values.has(PUSH_SUBS_REF)).toBe(false);
    await push.subscribe("b@example.com", p.sub, "iPhone");
    expect(push.revoke("b@example.com")).toBe(true);
    expect(push.revoke("b@example.com")).toBe(false);
    expect(push.phones()).toEqual([]);
  });

  it("refuses when the store refuses, and holds nothing it could not keep", async () => {
    const store = memoryPhonePushStore();
    const refusing = { ...store, write: () => { throw new Error("vault unavailable"); } };
    const push = new PhonePush({ ...OPEN, store: refusing, prefs: () => prefs() });
    const r = await push.subscribe("rick@example.com", (await phone("https://fcm.googleapis.com/fcm/send/x")).sub, "iPhone");
    expect(r.ok).toBe(false);
    expect(push.phones()).toEqual([]);
  });

  it("reads a stored list leniently and bounded", () => {
    expect(parsePairedPhones("not json")).toEqual([]);
    expect(parsePairedPhones(JSON.stringify([{ guest: "x", subs: [{ endpoint: "https://evil.example/p", p256dh: "a", auth: "b" }] }]))).toEqual([]);
  });
});

describe("PhonePush VAPID key", () => {
  it("is created once and kept", async () => {
    const store = memoryPhonePushStore();
    const a = await new PhonePush({ ...OPEN, store, prefs: () => prefs() }).vapidKeys();
    expect(a).not.toBeNull();
    const kept = store.values.get(PUSH_VAPID_REF);
    const b = await new PhonePush({ ...OPEN, store, prefs: () => prefs() }).vapidKeys();
    expect(b?.publicKey).toBe(a!.publicKey);
    expect(store.values.get(PUSH_VAPID_REF)).toBe(kept!);
  });

  it("is null (no phone push) when the store refuses or holds something unreadable, which is never replaced", async () => {
    const store = memoryPhonePushStore();
    const refusing = { ...store, write: () => { throw new Error("vault unavailable"); } };
    expect(await new PhonePush({ ...OPEN, store: refusing, prefs: () => prefs(), log: () => {} }).vapidKeys()).toBeNull();
    store.values.set(PUSH_VAPID_REF, "garbage");
    expect(await new PhonePush({ ...OPEN, store, prefs: () => prefs(), log: () => {} }).vapidKeys()).toBeNull();
    expect(store.values.get(PUSH_VAPID_REF)).toBe("garbage");
  });
});

describe("PhonePush.notify", () => {
  it("sends { kind, lane, laneId } encrypted for each phone, filters by preferences, and prunes 404/410", async () => {
    _allowPushOriginForTest(ORIGIN);
    const a = await phone(`${ORIGIN}/push/alive`);
    const g = await phone(`${ORIGIN}/push/gone`);
    const m = await phone(`${ORIGIN}/push/missing`);
    const e = await phone(`${ORIGIN}/push/error`);
    const svc = fakeService((url) => (url.endsWith("/gone") ? 410 : url.endsWith("/missing") ? 404 : url.endsWith("/error") ? 500 : 201));
    let current = prefs();
    const push = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => current, fetchImpl: svc.fetchImpl, log: () => {} });
    await push.subscribe("rick@example.com", a.sub, "iPhone");
    await push.subscribe("rick@example.com", g.sub, "iPad");
    await push.subscribe("other@example.com", m.sub, "Android phone");
    await push.subscribe("other@example.com", e.sub, "Browser");

    const round = await push.notify(ev("needs-approval"));
    expect(round).toEqual({ sent: 1, pruned: 2, failed: 1 });
    const alive = svc.posts.find((x) => x.url.endsWith("/alive"))!;
    expect(alive.headers["content-encoding"]).toBe("aes128gcm");
    const plain = JSON.parse(dec.decode(await decryptPushPayload(alive.body, { ...a.keys, auth: a.auth })));
    expect(plain).toEqual({ kind: "needs-approval", lane: "Refactor auth", laneId: "lane-1" });
    expect(push.has("rick@example.com", g.sub.endpoint)).toBe(false);
    expect(push.has("other@example.com", m.sub.endpoint)).toBe(false);
    expect(push.has("other@example.com", e.sub.endpoint)).toBe(true); // a 500 is kept: the next event tries again

    svc.posts.length = 0;
    current = prefs();
    current.kinds.done = false;
    expect(await push.notify(ev("done"))).toEqual({ sent: 0, pruned: 0, failed: 0 });
    current = prefs({ phone: false });
    expect(await push.notify(ev("needs-input"))).toEqual({ sent: 0, pruned: 0, failed: 0 });
    current = prefs({ enabled: false });
    expect(await push.notify(ev("needs-input"))).toEqual({ sent: 0, pruned: 0, failed: 0 });
    expect(svc.posts).toHaveLength(0);
  });
});

describe("PhonePush under policy (ADR-0804)", () => {
  const allow = (): FeatureVerdict => ({ allowed: true, by: null, reason: "" });
  const refuse = (): FeatureVerdict => ({ allowed: false, by: "lockdown", reason: "REFUSED-REASON" });

  it("a refused policy stores no subscription, makes no VAPID key and sends nothing", async () => {
    _allowPushOriginForTest(ORIGIN);
    const store = memoryPhonePushStore();
    const svc = fakeService();
    let verdict = allow;
    const push = new PhonePush({ ...OPEN, store, prefs: () => prefs(), fetchImpl: svc.fetchImpl, policy: () => verdict(), audit: () => {}, log: () => {} });
    verdict = refuse;
    const a = await phone(`${ORIGIN}/push/a`);
    expect(await push.subscribe("rick@example.com", a.sub, "iPhone")).toEqual({ ok: false, message: "REFUSED-REASON" });
    expect(store.values.has(PUSH_SUBS_REF)).toBe(false);
    expect(push.sink().blocked?.()).toBe("REFUSED-REASON");
    expect(await push.sink().vapidKey()).toBeNull();
    expect(store.values.has(PUSH_VAPID_REF)).toBe(false);

    verdict = allow;
    expect((await push.subscribe("rick@example.com", a.sub, "iPhone")).ok).toBe(true);
    store.values.delete(PUSH_VAPID_REF);
    verdict = refuse;
    expect(await push.notify(ev("needs-approval"))).toEqual({ sent: 0, pruned: 0, failed: 0 });
    expect(svc.posts).toHaveLength(0);
    expect(store.values.has(PUSH_VAPID_REF)).toBe(false);
  });

  it("a host the policy refuses is skipped and kept", async () => {
    _allowPushOriginForTest(ORIGIN);
    const svc = fakeService();
    // subscribe asks with the host too: let it in, then refuse that host for sends
    let open = true;
    const gated = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => prefs(), fetchImpl: svc.fetchImpl, audit: () => {}, log: () => {}, policy: (_f, _t, target) => (target && !open ? refuse() : allow()) });
    const a = await phone(`${ORIGIN}/push/a`);
    expect((await gated.subscribe("rick@example.com", a.sub, "iPhone")).ok).toBe(true);
    open = false;
    expect(await gated.notify(ev("needs-approval"))).toEqual({ sent: 0, pruned: 0, failed: 1 });
    expect(svc.posts).toHaveLength(0);
    expect(gated.has("rick@example.com", a.sub.endpoint)).toBe(true);
  });

  it("an allowed send emits exactly one egress allow event naming the host, and hidden names read An agent", async () => {
    _allowPushOriginForTest(ORIGIN);
    const svc = fakeService();
    const events: SecurityEventInput[] = [];
    const push = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => prefs(), fetchImpl: svc.fetchImpl, policy: allow, agentName: () => "An agent", audit: (e) => { events.push(e); }, log: () => {} });
    const a = await phone(`${ORIGIN}/push/a`);
    await push.subscribe("rick@example.com", a.sub, "iPhone");
    expect((await push.notify(ev("needs-approval"))).sent).toBe(1);
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ category: "egress", type: "egress_decision", decision: "allow", severity: "info", tool: "phone-push", reason: "127.0.0.1" });
    const plain = JSON.parse(dec.decode(await decryptPushPayload(svc.posts[0]!.body, { ...a.keys, auth: a.auth })));
    expect(plain).toEqual({ kind: "needs-approval", lane: "An agent", laneId: "lane-1" });
  });

  it("a send outside the push service allow list emits one block event with the host", async () => {
    const events: SecurityEventInput[] = [];
    const svc = fakeService();
    const vapid = (await generateVapidKeys()).keys;
    const r = await sendWebPush({ endpoint: "https://evil.example.com/x", p256dh: "", auth: "" }, "{}", vapid, { subject: "https://x", ttl: 1, urgency: "normal", fetchImpl: svc.fetchImpl, audit: (e) => { events.push(e); } });
    expect(r.outcome).toBe("refused");
    expect(svc.posts).toHaveLength(0);
    expect(events).toHaveLength(1);
    expect(events[0]).toMatchObject({ category: "egress", type: "egress_decision", decision: "block" });
    expect(events[0]!.reason).toContain("evil.example.com");
  });
});

describe("/api/phone-push", () => {
  it("answers why policy keeps phone push off", async () => {
    const push = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => prefs() });
    const r = await handlePhonePushRoutes(new Request("http://127.0.0.1/api/phone-push", { headers: { "x-lucid-token": "ui-token" } }), "/api/phone-push", { uiToken: "ui-token", push, blocked: () => "REFUSED-REASON" });
    expect((await r!.json()).data.blocked).toBe("REFUSED-REASON");
  });
});

describe("/api/phone-push", () => {
  const req = (path: string, init: { token?: string; method?: string; body?: string } = {}): Request =>
    new Request(`http://127.0.0.1${path}`, { method: init.method ?? "GET", headers: { "x-lucid-token": init.token ?? "ui-token", "content-type": "application/json" }, ...(init.body ? { body: init.body } : {}) });

  it("is UI-token only, lists guests and devices but never an endpoint, and revokes", async () => {
    const push = new PhonePush({ ...OPEN, store: memoryPhonePushStore(), prefs: () => prefs() });
    const p = await phone("https://fcm.googleapis.com/fcm/send/secret-endpoint");
    await push.subscribe("rick@example.com", p.sub, "iPhone");
    const ctx = { uiToken: "ui-token", push, blocked: () => null };
    expect((await handlePhonePushRoutes(req("/api/phone-push", { token: "agent-token" }), "/api/phone-push", ctx))!.status).toBe(403);
    expect(await handlePhonePushRoutes(req("/api/other"), "/api/other", ctx)).toBeNull();
    const list = await handlePhonePushRoutes(req("/api/phone-push"), "/api/phone-push", ctx);
    const text = await list!.text();
    expect(text).not.toContain("secret-endpoint");
    expect(text).not.toContain(p.sub.keys.auth);
    expect(JSON.parse(text).data.phones[0].guest).toBe("rick@example.com");
    expect((await handlePhonePushRoutes(req("/api/phone-push/revoke", { method: "POST", body: "{}" }), "/api/phone-push/revoke", ctx))!.status).toBe(400);
    const r = await handlePhonePushRoutes(req("/api/phone-push/revoke", { method: "POST", body: JSON.stringify({ guest: "rick@example.com" }) }), "/api/phone-push/revoke", ctx);
    expect((await r!.json()).data).toEqual({ revoked: true, phones: [] });
  });
});
