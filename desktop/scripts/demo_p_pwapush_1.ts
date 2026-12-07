// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_pwapush_1.ts - P-PWAPUSH.1 (ADR-0793): "ping my phone when an agent needs me", end to end with
// the real modules and a local fake push service.
//
//   1. A fake push service listens on 127.0.0.1 (http; the allow list admits it through its test-only seam, which the
//      engine never sets).
//   2. A "phone" makes what pushManager.subscribe makes: a P-256 key pair, a 16-byte auth secret, an endpoint.
//   3. It pairs over the collab channel: a real CollabGuest (full link) and a real CollabHost, every frame SEALED with
//      the room key on the way (crypto.ts), the host's sink the engine's real PhonePush. The guest asks for the VAPID
//      key, hands over the subscription, and the wire is checked for the endpoint and auth secret in clear (none).
//   4. A seeded lane, carrying transcript text, comes up into awaiting-input in the engine's real AttentionCenter.
//      The center publishes a needs-input event; the PhonePush listener (what attach() installs) sends Web Push.
//   5. The fake service received one POST: aes128gcm, TTL, Urgency, a VAPID JWT whose signature verifies with the key
//      the phone subscribed with. The demo DECRYPTS the body with the phone's private key and asserts the payload is
//      exactly { kind, lane, laneId } (laneId: the opaque id a tap opens, P-PUSHOPEN.1): no transcript, no path.
//   6. The per-kind switch: with "Finished" off, the lane finishing sends nothing.
//   7. Pruning: the push service answers 410 for the next notice (needs-approval), and the engine drops the
//      subscription; the phone's next status shows it is no longer held.
//
// Run: bun run desktop/scripts/demo_p_pwapush_1.ts

import { AttentionCenter } from "../attention_center.ts";
import { DEFAULT_ATTENTION_PREFS, onAttention, type AttentionPrefs } from "../attention.ts";
import { CollabHost, type HostTransport } from "../collab/host.ts";
import { CollabGuest, type GuestTransport } from "../collab/guest.ts";
import { generateRoomKey, generateWriteToken, importRoomKey, open, seal } from "../collab/crypto.ts";
import type { LucidCollabFrame, PushInfoFrame, WelcomeFrame } from "../collab/frames.ts";
import { memoryPhonePushStore, PhonePush, type PushRound } from "../phone_push.ts";
import { _allowPushOriginForTest, b64uDecode, b64uEncode, decryptPushPayload, generateEcdhKeyPair } from "../web_push.ts";

const SECRET = "SECRET-TRANSCRIPT: the database password is hunter2";
const LANE = "Refactor auth";
const dec = new TextDecoder();
const enc = new TextEncoder();
const assert = (cond: unknown, what: string): void => { if (!cond) throw new Error(`FAILED: ${what}`); };
const step = (n: number, line: string): void => console.log(`[${n}] ${line}`);

// ── 1. the fake push service ──────────────────────────────────────────────────────────────────────────────
interface Received { path: string; headers: Record<string, string>; body: Uint8Array }
const received: Received[] = [];
let answerWith = 201;
let arrived = Promise.withResolvers<Received>();
const service = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const got: Received = { path: new URL(req.url).pathname, headers: Object.fromEntries(req.headers), body: new Uint8Array(await req.arrayBuffer()) };
    received.push(got);
    arrived.resolve(got);
    return new Response(null, { status: answerWith });
  },
});
const origin = `http://127.0.0.1:${service.port}`;
_allowPushOriginForTest(origin);
step(1, `fake push service at ${origin} (admitted by the test-only allow list seam)`);

try {
  // ── 2. the phone's subscription ─────────────────────────────────────────────────────────────────────────
  const phoneKeys = await generateEcdhKeyPair();
  const phoneAuth = crypto.getRandomValues(new Uint8Array(16));
  const endpoint = `${origin}/push/${b64uEncode(crypto.getRandomValues(new Uint8Array(12)))}`;
  const subscription = { endpoint, keys: { p256dh: b64uEncode(phoneKeys.publicRaw), auth: b64uEncode(phoneAuth) } };
  step(2, `phone subscription: P-256 key + 16-byte auth secret, endpoint ${endpoint}`);

  // ── 3. pairing over the sealed collab channel ───────────────────────────────────────────────────────────
  let prefs: AttentionPrefs = { ...DEFAULT_ATTENTION_PREFS, kinds: { ...DEFAULT_ATTENTION_PREFS.kinds } };
  const engine = new PhonePush({ store: memoryPhonePushStore(), prefs: () => prefs, log: (l) => console.log(`    ${l}`) });
  const rounds: Promise<PushRound>[] = [];
  // What engine.attach() installs, keeping each round's promise so the demo can await it.
  const detach = onAttention((ev) => { rounds.push(engine.notify(ev)); });

  const key = await importRoomKey(generateRoomKey());
  const wire: Uint8Array[] = [];
  let chain: Promise<void> = Promise.resolve();
  const carry = (frame: LucidCollabFrame, to: (f: LucidCollabFrame) => void): void => {
    chain = chain.then(async () => { const sealed = await seal(key, frame); wire.push(sealed); to(await open(key, sealed)); });
  };
  const hostT: HostTransport = { connect() {}, close() {}, send: (frame) => carry(frame, (f) => guestT.onFrame?.(f, 0)) };
  const guestT: GuestTransport = { connect() { guestT.onOpen?.(); }, close() {}, send: (frame) => carry(frame, (f) => hostT.onFrame?.(f, 3)) };
  const token = generateWriteToken();
  const host = new CollabHost(hostT, { header: { sessionId: "demo", title: "Demo", model: "m", hostName: "desk", startedAt: Date.now() }, writeToken: token, allowGuestWrite: true, push: engine.sink() });
  host.start();
  let info = Promise.withResolvers<PushInfoFrame>();
  const welcome = Promise.withResolvers<WelcomeFrame>();
  const guest = new CollabGuest(guestT, { name: "rick@example.com", writeToken: token }, {
    onWelcome: welcome.resolve,
    onPushInfo: (i) => { info.resolve(i); },
  });
  guest.start();
  assert((await welcome.promise).readOnly === false, "the full link gives the phone EDIT access");
  const ask = async (send: () => boolean): Promise<PushInfoFrame> => { info = Promise.withResolvers<PushInfoFrame>(); assert(send(), "the guest sent the push frame"); return info.promise; };
  const status = await ask(() => guest.pushStatus());
  assert(status.available && status.vapidKey && !status.subscribed, "status: available, a VAPID key, not yet subscribed");
  const subscribed = await ask(() => guest.pushSubscribe(subscription, "iPhone"));
  assert(subscribed.subscribed, "the desktop holds the subscription");
  const onWire = wire.map((b) => Buffer.from(b).toString("latin1")).join("\n");
  assert(!onWire.includes(endpoint) && !onWire.includes(subscription.keys.auth), "the subscription never crossed the relay in clear");
  step(3, `paired over ${wire.length} sealed frames: VAPID key ${status.vapidKey!.slice(0, 16)}..., subscribed; the wire never carried the endpoint or the auth secret in clear`);
  step(3, `Settings lists: ${JSON.stringify(engine.phones())}`);

  // ── 4. a seeded lane enters awaiting-input ──────────────────────────────────────────────────────────────
  const center = new AttentionCenter();
  const createdAt = Date.now() + 1; // after the center started: news, not a restart baseline
  const lane = (status: string) => ({ id: "lane-demo-0001", name: LANE, status, turns: 0, createdAt, lastAnswer: SECRET, cwd: "C:/work/secret-project" });
  center.observe([lane("starting")]);
  const events = center.observe([lane("awaiting-input")]);
  assert(events.length === 1 && events[0]!.kind === "needs-input" && events[0]!.notify, "the lane raised one needs-input event");
  const first = await rounds[0]!;
  assert(first.sent === 1 && first.pruned === 0, `one push sent (got ${JSON.stringify(first)})`);
  step(4, `lane "${LANE}" entered awaiting-input: the center raised needs-input, the engine sent ${first.sent} push`);

  // ── 5. what the push service got, opened with the phone's private key ──────────────────────────────────
  const got = await arrived.promise;
  assert(got.path === new URL(endpoint).pathname, "the push went to the subscription's endpoint");
  assert(got.headers["content-encoding"] === "aes128gcm", "Content-Encoding: aes128gcm");
  assert(got.headers.ttl === "3600" && got.headers.urgency === "high", "TTL 3600 and Urgency high");
  const m = /^vapid t=([\w-]+)\.([\w-]+)\.([\w-]+), k=([\w-]+)$/.exec(got.headers.authorization ?? "");
  assert(m, "Authorization: vapid t=<jwt>, k=<key>");
  const [, h, c, s, k] = m!;
  assert(k === status.vapidKey, "the VAPID key is the one the phone subscribed with");
  const claims = JSON.parse(dec.decode(b64uDecode(c!)));
  assert(claims.aud === origin && claims.sub === "https://lucid-agents.com" && claims.exp > Date.now() / 1000, "JWT claims aud, sub, exp");
  const vapidPub = await crypto.subtle.importKey("raw", b64uDecode(k!), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
  assert(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, vapidPub, b64uDecode(s!), enc.encode(`${h}.${c}`)), "the VAPID JWT signature verifies");
  assert(!Buffer.from(got.body).toString("latin1").includes(LANE), "the body on the wire is ciphertext");
  const plaintext = dec.decode(await decryptPushPayload(got.body, { ...phoneKeys, auth: phoneAuth }));
  const payload = JSON.parse(plaintext);
  assert(JSON.stringify(Object.keys(payload).sort()) === JSON.stringify(["kind", "lane", "laneId"]), `the payload has only kind, lane and laneId (got ${plaintext})`);
  assert(payload.kind === "needs-input" && payload.lane === LANE && payload.laneId === "lane-demo-0001", "kind needs-input, lane named, its opaque id (P-PUSHOPEN.1)");
  assert(!plaintext.includes("SECRET") && !plaintext.includes("secret-project"), "no transcript or path in the payload");
  step(5, `push service got ${got.body.byteLength} bytes (aes128gcm, VAPID verified); decrypted with the phone's key: ${plaintext}`);

  // ── 6. the per-kind switch ──────────────────────────────────────────────────────────────────────────────
  prefs = { ...prefs, kinds: { ...prefs.kinds, done: false } };
  const before = received.length;
  const doneEvents = center.observe([{ ...lane("done"), turns: 1 }]);
  assert(doneEvents.length === 1 && doneEvents[0]!.kind === "done", "the lane finished (a done event)");
  const quiet = await rounds[1]!;
  assert(quiet.sent === 0 && received.length === before, "with Finished off, nothing was sent");
  step(6, `"Finished" switched off: the done event sent nothing (${received.length - before} posts)`);

  // ── 7. 410 Gone prunes the subscription ─────────────────────────────────────────────────────────────────
  answerWith = 410;
  arrived = Promise.withResolvers<Received>();
  const askEvents = center.observe([{ ...lane("needs-approval"), turns: 1 }]);
  assert(askEvents.length === 1 && askEvents[0]!.kind === "needs-approval", "the lane asks for approval");
  const gone = await rounds[2]!;
  await arrived.promise;
  assert(gone.pruned === 1 && engine.phones().length === 0, `410 pruned the subscription (got ${JSON.stringify(gone)})`);
  const after = await ask(() => guest.pushStatus(endpoint));
  assert(after.available && !after.subscribed, "the phone's next status shows it is no longer held");
  step(7, "the push service answered 410 Gone: the engine dropped the subscription, the phone sees Notify me again");

  detach();
  host.stop();
  console.log("P-PWAPUSH.1 passed: a phone paired over the sealed collab channel gets an encrypted Web Push ({ kind, lane, laneId } only, VAPID signed) when a lane enters awaiting-input; the per-kind switch holds a notice back; 410 Gone prunes the subscription.");
} finally {
  _allowPushOriginForTest(null);
  service.stop(true);
}
