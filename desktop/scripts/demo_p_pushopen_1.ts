// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_pushopen_1.ts - P-PUSHOPEN.1 (ADR-0797): a tap on a phone push opens THAT agent in LUCID
// Remote, end to end with the real modules, a local fake push service and the real sw.js in a fake worker scope.
//
//   1. A fake push service on 127.0.0.1 (admitted by web_push.ts's test-only seam, which the engine never sets) and a
//      "phone" subscription (P-256 key pair, 16-byte auth secret), paired over a real CollabHost and CollabGuest with
//      every frame SEALED with the room key. The host can replay the lane's conversation (laneTranscript).
//   2. A seeded lane carrying transcript text enters awaiting-input in the real AttentionCenter; the engine's real
//      PhonePush sends one Web Push. The demo DECRYPTS it with the phone's private key: exactly { kind, lane, laneId },
//      laneId the lane's opaque id, no transcript, no path, no room key.
//   3. The real sw.js shows the notification from that payload; a tap with no LUCID Remote window opens the start page
//      with `?lane=<id>` in the query: no fragment, no room key, no write token.
//   4. The PWA's routing (push_open.ts, as app.ts drives it) on that URL: no invite yet, so the lane is kept (the stored
//      form round-trips); the user then opens the invite, the guest connects, and nothing is selected until the host's
//      fleet snapshot lists the lane; then the reducer selects it, the guest watches it, and the host answers with that
//      lane's replay (lane-sync), which is what the phone now shows.
//   5. A tap while the session window is open (its URL holds the invite fragment) focuses that window and posts it the
//      lane id; the window is never navigated, no second window opens.
//
// Run: bun run desktop/scripts/demo_p_pushopen_1.ts

import { AttentionCenter } from "../attention_center.ts";
import { DEFAULT_ATTENTION_PREFS, onAttention } from "../attention.ts";
import { CollabHost, type HostTransport } from "../collab/host.ts";
import { CollabGuest, type GuestTransport } from "../collab/guest.ts";
import { generateRoomKey, generateWriteToken, importRoomKey, open, seal } from "../collab/crypto.ts";
import type { CollabTranscriptTurn, LucidCollabFrame, PushInfoFrame, WelcomeFrame } from "../collab/frames.ts";
import { formatShareLink } from "../collab/link.ts";
import { laneFromMessage, laneFromSearch, openLaneStep, parsePendingLane, serializePendingLane, type OpenLaneState } from "../collab/push_open.ts";
import { foldEvent, type ViewItem } from "../collab/pwa_view.ts";
import { memoryPhonePushStore, PhonePush, type PushRound } from "../phone_push.ts";
import { _allowPushOriginForTest, b64uEncode, decryptPushPayload, generateEcdhKeyPair } from "../web_push.ts";
import { fakeWindow, loadServiceWorker } from "../../tools/remote-pwa/sw_harness.ts";

const SECRET = "SECRET-TRANSCRIPT: the database password is hunter2";
const LANE_NAME = "Refactor auth";
const LANE_ID = "lane-0a1b2c3d";
const SW_URL = "https://lucid-agent.web.app/remote/sw.js";
const START = "https://lucid-agent.web.app/remote/";
const REPLAY: CollabTranscriptTurn[] = [{ role: "user", text: "Refactor the auth module" }, { role: "assistant", text: "Which session store should I keep?" }];
const dec = new TextDecoder();
const assert = (cond: unknown, what: string): void => { if (!cond) throw new Error(`FAILED: ${what}`); };
const step = (n: number, line: string): void => console.log(`[${n}] ${line}`);

// ── 1. the fake push service, the phone, the sealed pairing ─────────────────────────────────────────────────
const bodies: Uint8Array[] = [];
const arrived = Promise.withResolvers<Uint8Array>();
const service = Bun.serve({
  hostname: "127.0.0.1",
  port: 0,
  async fetch(req) {
    const body = new Uint8Array(await req.arrayBuffer());
    bodies.push(body);
    arrived.resolve(body);
    return new Response(null, { status: 201 });
  },
});
const origin = `http://127.0.0.1:${service.port}`;
_allowPushOriginForTest(origin);

try {
  const phoneKeys = await generateEcdhKeyPair();
  const phoneAuth = crypto.getRandomValues(new Uint8Array(16));
  const endpoint = `${origin}/push/${b64uEncode(crypto.getRandomValues(new Uint8Array(12)))}`;
  const subscription = { endpoint, keys: { p256dh: b64uEncode(phoneKeys.publicRaw), auth: b64uEncode(phoneAuth) } };

  const engine = new PhonePush({ store: memoryPhonePushStore(), prefs: () => DEFAULT_ATTENTION_PREFS, log: (l) => console.log(`    ${l}`) });
  const rounds: Promise<PushRound>[] = [];
  const detach = onAttention((ev) => { rounds.push(engine.notify(ev)); });

  const rawKey = generateRoomKey();
  const key = await importRoomKey(rawKey);
  const token = generateWriteToken();
  const invite = formatShareLink("room-demo", rawKey, token); // what the phone's invite fragment holds
  // The fragment's secret part (base64url of key || write token) and the key's own leading 40 characters.
  const secrets = [invite.slice(invite.indexOf(".") + 1), b64uEncode(rawKey).slice(0, 40)];
  let chain: Promise<void> = Promise.resolve();
  const carry = (frame: LucidCollabFrame, to: (f: LucidCollabFrame) => void): void => {
    chain = chain.then(async () => { to(await open(key, await seal(key, frame))); });
  };
  const hostT: HostTransport = { connect() {}, close() {}, send: (frame) => carry(frame, (f) => guestT.onFrame?.(f, 0)) };
  const guestT: GuestTransport = { connect() { guestT.onOpen?.(); }, close() {}, send: (frame) => carry(frame, (f) => hostT.onFrame?.(f, 3)) };
  const host = new CollabHost(hostT, {
    header: { sessionId: "demo", title: "Demo", model: "m", hostName: "desk", startedAt: Date.now() },
    writeToken: token, allowGuestWrite: true, push: engine.sink(),
    laneTranscript: (id) => (id === LANE_ID ? REPLAY : []),
  });
  host.start();

  // The phone's session, as app.ts keeps it: the master items (where fleet snapshots fold), the lane replays.
  let items: ViewItem[] = [];
  const snapshot = Promise.withResolvers<void>();
  const synced = Promise.withResolvers<{ laneId: string; transcript: CollabTranscriptTurn[] }>();
  let info = Promise.withResolvers<PushInfoFrame>();
  const welcome = Promise.withResolvers<WelcomeFrame>();
  const guest = new CollabGuest(guestT, { name: "rick@example.com", writeToken: token }, {
    onWelcome: welcome.resolve,
    onPushInfo: (i) => { info.resolve(i); },
    onEvent: (e, seq) => { items = foldEvent(items, e, seq); if (e.type === "fleet-status") snapshot.resolve(); },
    onLaneSync: (laneId, transcript) => { synced.resolve({ laneId, transcript }); },
  });
  guest.start();
  await welcome.promise;
  const ask = async (send: () => boolean): Promise<PushInfoFrame> => { info = Promise.withResolvers<PushInfoFrame>(); assert(send(), "the guest sent the push frame"); return info.promise; };
  assert((await ask(() => guest.pushStatus())).available, "the desktop offers phone push");
  assert((await ask(() => guest.pushSubscribe(subscription, "iPhone"))).subscribed, "the desktop holds the subscription");
  step(1, `fake push service at ${origin}; the phone paired over sealed frames and subscribed`);

  // ── 2. a lane needs the user: the push, decrypted ──────────────────────────────────────────────────────────
  const center = new AttentionCenter();
  const createdAt = Date.now() + 1;
  const lane = (status: string) => ({ id: LANE_ID, name: LANE_NAME, status, turns: 0, createdAt, lastAnswer: SECRET, cwd: "C:/work/secret-project" });
  center.observe([lane("starting")]);
  const events = center.observe([lane("awaiting-input")]);
  assert(events.length === 1 && events[0]!.kind === "needs-input", "the lane raised one needs-input event");
  assert((await rounds[0]!).sent === 1, "one push sent");
  const plaintext = dec.decode(await decryptPushPayload(await arrived.promise, { ...phoneKeys, auth: phoneAuth }));
  const payload = JSON.parse(plaintext);
  assert(JSON.stringify(Object.keys(payload).sort()) === JSON.stringify(["kind", "lane", "laneId"]), `the payload is kind, lane and laneId only (got ${plaintext})`);
  assert(payload.kind === "needs-input" && payload.lane === LANE_NAME && payload.laneId === LANE_ID, "the payload names the kind, the lane and its opaque id");
  assert(!plaintext.includes("SECRET") && !plaintext.includes("secret-project") && !secrets.some((s) => plaintext.includes(s)), "no transcript, path or room key in the payload");
  step(2, `decrypted with the phone's key: ${plaintext}`);

  // ── 3. the real sw.js: notification, then a tap with no window open ────────────────────────────────────────
  const closed = await loadServiceWorker(SW_URL);
  await closed.push(payload);
  assert(closed.shown.length === 1 && closed.shown[0]!.options.data?.laneId === LANE_ID, "the notification keeps the lane id");
  await closed.tap(closed.shown[0]!);
  assert(closed.opened.length === 1, "the tap opened one window");
  const clickUrl = closed.opened[0]!;
  const u = new URL(clickUrl);
  assert(u.origin + u.pathname === START && JSON.stringify([...u.searchParams.entries()]) === JSON.stringify([["lane", LANE_ID]]), `the click URL is the start page with ?lane=<id> only (got ${clickUrl})`);
  assert(!clickUrl.includes("#") && !secrets.some((s) => clickUrl.includes(s)), "the click URL carries no fragment, room key or write token");
  step(3, `"${closed.shown[0]!.title}"; tap with no window open -> ${clickUrl}`);

  // ── 4. the PWA: kept without an invite, applied once connected and listed ──────────────────────────────────
  let state: OpenLaneState = { pending: null };
  const fromUrl = laneFromSearch(u.search);
  assert(fromUrl === LANE_ID, "the start page reads the lane id from the query");
  state = openLaneStep(state, { type: "requested", lane: fromUrl!, at: Date.now() }).state;
  const stored = serializePendingLane(state.pending!); // the start page has no invite: kept in localStorage
  assert(!secrets.some((s) => stored.includes(s)), "the stored pending lane holds no secret");
  state = { pending: parsePendingLane(stored, Date.now()) }; // the user opens the invite: a fresh page reads it back
  assert(state.pending?.lane === LANE_ID, "the pending lane survives until the invite is opened");
  const early = openLaneStep(state, { type: "lanes", ids: [], now: Date.now() });
  assert(early.select === null && early.state.pending?.lane === LANE_ID, "connected but no fleet snapshot yet: nothing selected, still pending");
  host.pushEvent({ type: "fleet-status", lanes: [
    { id: "lane-other01", name: "Docs pass", status: "working", cwd: "docs", turns: 2, lastActivityAt: Date.now() },
    { id: LANE_ID, name: LANE_NAME, status: "awaiting-input", cwd: "secret-project", turns: 0, lastActivityAt: Date.now() },
  ] });
  await snapshot.promise;
  const snap = items.find((i) => i.kind === "fleet-lanes");
  const ids = snap?.kind === "fleet-lanes" ? snap.lanes.map((l) => l.id) : [];
  const picked = openLaneStep(early.state, { type: "lanes", ids, now: Date.now() });
  assert(picked.select === LANE_ID, "the fleet snapshot lists the lane: the reducer selects it");
  assert(guest.watch(picked.select!), "the guest switches its view to the lane");
  const sync = await synced.promise;
  assert(sync.laneId === LANE_ID && host.laneWatched(LANE_ID) && sync.transcript.length === REPLAY.length, "the host streams that lane and replays its conversation");
  state = openLaneStep(picked.state, { type: "focused" }).state;
  assert(state.pending === null, "the switch settled the pending lane");
  step(4, `no invite: kept ${stored}; after the invite and the fleet snapshot the phone shows "${LANE_NAME}" (${sync.transcript.length} replayed turns)`);

  // ── 5. a tap while the session window is open ──────────────────────────────────────────────────────────────
  const win = fakeWindow(`${START}#${invite}`);
  const live = await loadServiceWorker(SW_URL, [win]);
  await live.push(payload);
  await live.tap(live.shown[0]!);
  assert(live.opened.length === 0 && win.focused === 1 && win.url === `${START}#${invite}`, "the open window is focused, not navigated, and no second window opens");
  assert(win.messages.length === 1 && laneFromMessage(win.messages[0]) === LANE_ID, "the open window is told the lane id");
  assert(!secrets.some((s) => JSON.stringify(win.messages).includes(s)), "the message carries no secret");
  step(5, `tap with the session open: focused it and posted ${JSON.stringify(win.messages[0])}`);

  detach();
  host.stop();
  console.log("P-PUSHOPEN.1 passed: the encrypted push carries the lane's opaque id; a tap opens the start page with ?lane=<id> (never the room key) or focuses the open session and tells it the lane; the PWA keeps the lane until the invite is opened and selects it once the connected guest's fleet lists it.");
} finally {
  _allowPushOriginForTest(null);
  service.stop(true);
}
