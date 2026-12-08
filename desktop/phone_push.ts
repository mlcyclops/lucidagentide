// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/phone_push.ts - P-PWAPUSH.1 (ADR-0793): "ping my phone when an agent needs me".
//
// The engine keeps:
//   - ONE VAPID key pair (web_push.ts), created the first time a phone asks for it and kept in the engine vault
//     (`push:vapid`). No vault, no key, no phone push: fail-closed, never a plaintext key on disk.
//   - the paired phones: per guest (the LUCID Remote participant name, the Google account the phone signed in with),
//     at most PHONE_PUSH_MAX_DEVICES subscriptions, and at most PHONE_PUSH_MAX_GUESTS guests. Also in the vault
//     (`push:subscriptions`): an endpoint plus its keys lets anyone make that phone show a notification.
//
// A subscription arrives only through CollabHost (a sealed `push` frame from an EDIT guest) and leaves when the phone
// turns it off, when the user removes the guest in Settings -> Notifications, or when its push service answers 404 or
// 410 (gone). attach() listens on attention.ts's onAttention: an event the user's switches allow (wantsPhonePush: the
// master switch, Phone push, the per-kind switches) is sent to every held subscription as `{ kind, lane, laneId }` and
// nothing else, encrypted for the phone (laneId, P-PUSHOPEN.1 ADR-0797: the opaque id a tap opens). Never transcript
// text, never a path, never the room key.

import { onAttention, wantsPhonePush, type AttentionEvent, type AttentionKind, type AttentionPrefs } from "./attention.ts";
import type { SecurityEventInput } from "./audit_export.ts";
import type { CollabPushSink } from "./collab/host.ts";
import { pushLaneId } from "./collab/push_open.ts";
import { featureAllowed, notificationAgentName, type FeatureTarget, type FeatureVerdict, type RegulatedFeature } from "./regulated_policy.ts";
import { generateVapidKeys, importVapidKeys, isAllowedPushEndpoint, sendWebPush, subscriptionKeysUsable, subscriptionKeysShaped, type PushOutcome, type VapidKeys } from "./web_push.ts";

export const PUSH_VAPID_REF = "push:vapid";
export const PUSH_SUBS_REF = "push:subscriptions";
export const PHONE_PUSH_MAX_GUESTS = 8;
export const PHONE_PUSH_MAX_DEVICES = 4;
/** VAPID `sub`: the contact a push service operator can reach (RFC 8292 section 2.1). */
export const PUSH_SUBJECT = "https://lucid-agents.com";
/** An undelivered push is stale after an hour: the phone was off, the news moved on. */
export const PUSH_TTL_S = 3600;
const MAX_LANE_NAME = 80;
const MAX_DEVICE_LABEL = 40;
const MAX_GUEST_NAME = 48;

/** One subscription a phone handed over (keys base64url). */
export interface PhoneSub { endpoint: string; p256dh: string; auth: string; device: string; addedAt: number }
/** One paired guest and its phones. */
export interface PairedPhone { guest: string; subs: PhoneSub[] }
/** What Settings shows: who and which devices, never an endpoint or a key. */
export interface PairedPhoneView { guest: string; devices: { device: string; addedAt: number }[] }

/** Where the key pair and the subscriptions live (dev.ts: the engine vault; tests and the demo: memory). `write`
 *  throws when the store refuses, and nothing is then held in memory either. */
export interface PhonePushStore {
  read(ref: string): string | undefined;
  write(ref: string, value: string, label: string): void;
  remove(ref: string): void;
}

/** Strip control characters, collapse whitespace, cap the length. */
function clean(s: unknown, max: number): string {
  return typeof s === "string" ? s.replace(/[\u0000-\u001f\u007f]/g, " ").replace(/\s+/g, " ").trim().slice(0, max) : "";
}

/** The whole payload a phone receives: the kind, the lane's name and (P-PUSHOPEN.1, ADR-0797) its opaque id so a tap
 *  opens that agent; nothing else (the PAYLOAD POLICY). An id that is not a plain opaque id is left out. */
export function phonePushPayload(ev: Pick<AttentionEvent, "kind" | "lane_name" | "lane_id">): string {
  const laneId = pushLaneId(ev.lane_id);
  return JSON.stringify({ kind: ev.kind, lane: clean(ev.lane_name, MAX_LANE_NAME) || "agent", ...(laneId ? { laneId } : {}) });
}

const URGENCY: Readonly<Record<AttentionKind, "high" | "normal">> = { "needs-approval": "high", "needs-input": "high", stuck: "high", done: "normal", failed: "normal" };

/** A stored subscription, re-validated (shape, allowed push service), or null. */
function subOf(raw: unknown): PhoneSub | null {
  if (!raw || typeof raw !== "object" || !("endpoint" in raw) || !("p256dh" in raw) || !("auth" in raw)) return null;
  const { endpoint, p256dh, auth } = raw;
  if (!isAllowedPushEndpoint(endpoint) || typeof p256dh !== "string" || typeof auth !== "string" || !subscriptionKeysShaped(p256dh, auth)) return null;
  const addedAt = "addedAt" in raw ? raw.addedAt : undefined;
  return {
    endpoint, p256dh, auth,
    device: clean("device" in raw ? raw.device : undefined, MAX_DEVICE_LABEL) || "Phone",
    addedAt: typeof addedAt === "number" && Number.isFinite(addedAt) ? addedAt : 0,
  };
}

/** The stored JSON, read leniently and bounded: a malformed entry is dropped, an endpoint is held once, each guest keeps
 *  its newest PHONE_PUSH_MAX_DEVICES and at most PHONE_PUSH_MAX_GUESTS guests are read. */
export function parsePairedPhones(raw: string | undefined): PairedPhone[] {
  let o: unknown = [];
  try { if (raw) o = JSON.parse(raw); } catch { return []; }
  if (!Array.isArray(o)) return [];
  const seen = new Set<string>();
  const out: PairedPhone[] = [];
  for (const g of o) {
    if (out.length >= PHONE_PUSH_MAX_GUESTS) break;
    if (!g || typeof g !== "object" || !("guest" in g) || !("subs" in g) || !Array.isArray(g.subs)) continue;
    const guest = clean(g.guest, MAX_GUEST_NAME);
    if (!guest || out.some((p) => p.guest === guest)) continue;
    const subs: PhoneSub[] = [];
    for (const s of g.subs) {
      const sub = subOf(s);
      if (sub && !seen.has(sub.endpoint)) { seen.add(sub.endpoint); subs.push(sub); }
    }
    if (subs.length) out.push({ guest, subs: subs.slice(-PHONE_PUSH_MAX_DEVICES) });
  }
  return out;
}

export interface PhonePushDeps {
  store: PhonePushStore;
  /** The user's notification switches (attention.ts), read fresh per event. */
  prefs: () => AttentionPrefs;
  fetchImpl?: typeof fetch;
  now?: () => number;
  log?: (line: string) => void;
  /** ADR-0804: may phone push run (toward the push service host). Default regulated_policy.ts featureAllowed, which
   *  audits every refusal. */
  policy?: (feature: RegulatedFeature, tool: string, target?: FeatureTarget) => FeatureVerdict;
  /** The agent's name as a phone may show it (notificationAgentName: "An agent" when policy hides names). */
  agentName?: (name: string) => string;
  /** Where each send's SecurityEvent goes (web_push.ts SendOptions.audit); default emitSecurityEvent. */
  audit?: (ev: SecurityEventInput) => void;
}

const pushHost = (endpoint: string): string => { try { return new URL(endpoint).hostname; } catch { return ""; } };

/** One event's delivery: how many push services took it, how many subscriptions were dropped as gone, how many failed. */
export interface PushRound { sent: number; pruned: number; failed: number }

export class PhonePush {
  readonly #d: PhonePushDeps;
  #phones: PairedPhone[] | null = null;
  #vapid: Promise<VapidKeys | null> | null = null;

  constructor(deps: PhonePushDeps) {
    this.#d = deps;
  }

  #now(): number { return (this.#d.now ?? Date.now)(); }
  #log(line: string): void { (this.#d.log ?? ((l: string) => console.error(l)))(`[phone-push] ${line}`); }
  /** ADR-0804: the phonePush verdict, toward `endpoint`'s push service host when one is named. A refusal is audited by
   *  the policy itself. */
  #gate(endpoint?: string): FeatureVerdict {
    const target = endpoint === undefined ? undefined : { host: pushHost(endpoint) };
    return (this.#d.policy ?? featureAllowed)("phonePush", "phone-push", target);
  }

  #list(): PairedPhone[] {
    if (!this.#phones) {
      let raw: string | undefined;
      try { raw = this.#d.store.read(PUSH_SUBS_REF); } catch { raw = undefined; }
      this.#phones = parsePairedPhones(raw);
    }
    return this.#phones;
  }

  /** Persist first, then hold: a store that refuses leaves memory as it was (throws). */
  #save(next: PairedPhone[]): void {
    const live = next.filter((g) => g.subs.length > 0);
    if (live.length) this.#d.store.write(PUSH_SUBS_REF, JSON.stringify(live), "Phone push subscriptions");
    else this.#d.store.remove(PUSH_SUBS_REF);
    this.#phones = live;
  }

  /** The VAPID key pair: the kept one, or a new one kept now. Null when the store cannot hold it, or holds something
   *  that is not a key pair (never replaced: the phones subscribed with it). A null is retried on the next call. */
  vapidKeys(): Promise<VapidKeys | null> {
    this.#vapid ??= (async (): Promise<VapidKeys | null> => {
      try {
        const held = this.#d.store.read(PUSH_VAPID_REF);
        if (held) {
          const keys = await importVapidKeys(held);
          if (!keys) this.#log("the kept VAPID key does not import; phone push stays off");
          return keys;
        }
        const { keys, stored } = await generateVapidKeys();
        this.#d.store.write(PUSH_VAPID_REF, stored, "Phone push signing key (VAPID)");
        return keys;
      } catch (e) {
        this.#log(`no VAPID key: ${String((e as Error)?.message ?? e).slice(0, 160)}`);
        return null;
      }
    })();
    const pending = this.#vapid;
    return pending.then((k) => { if (!k && this.#vapid === pending) this.#vapid = null; return k; });
  }

  /** Keep `sub` for `guest`. The endpoint must be an allowed push service and the keys a real P-256 point and a 16-byte
   *  secret. An endpoint already held for anyone moves to this guest; the guest keeps its newest devices. */
  async subscribe(guest: string, sub: unknown, device: unknown): Promise<{ ok: true } | { ok: false; message: string }> {
    const who = clean(guest, MAX_GUEST_NAME);
    if (!who) return { ok: false, message: "The desktop could not tell who this phone belongs to." };
    if (!sub || typeof sub !== "object" || !("endpoint" in sub) || !("keys" in sub) || !sub.keys || typeof sub.keys !== "object") {
      return { ok: false, message: "That is not a push subscription." };
    }
    const endpoint = sub.endpoint;
    const keys = sub.keys;
    const p256dh = "p256dh" in keys ? keys.p256dh : undefined;
    const auth = "auth" in keys ? keys.auth : undefined;
    if (!isAllowedPushEndpoint(endpoint)) return { ok: false, message: "This phone's push service is not one the desktop sends to (Google, Mozilla, Apple or Windows)." };
    const verdict = this.#gate(endpoint);
    if (!verdict.allowed) return { ok: false, message: verdict.reason };
    if (typeof p256dh !== "string" || typeof auth !== "string" || !(await subscriptionKeysUsable(p256dh, auth))) {
      return { ok: false, message: "That push subscription has unusable keys." };
    }
    const fresh: PhoneSub = { endpoint, p256dh, auth, device: clean(device, MAX_DEVICE_LABEL) || "Phone", addedAt: this.#now() };
    const phones = this.#list().map((g) => ({ guest: g.guest, subs: g.subs.filter((s) => s.endpoint !== fresh.endpoint) }));
    let mine = phones.find((g) => g.guest === who);
    if (!mine) {
      if (phones.filter((g) => g.subs.length > 0).length >= PHONE_PUSH_MAX_GUESTS) {
        return { ok: false, message: `This desktop already notifies ${PHONE_PUSH_MAX_GUESTS} people. Remove one in Settings, Notifications.` };
      }
      mine = { guest: who, subs: [] };
      phones.push(mine);
    }
    mine.subs = [...mine.subs, fresh].slice(-PHONE_PUSH_MAX_DEVICES);
    try { this.#save(phones); } catch { return { ok: false, message: "The desktop could not keep it: its OS key vault refused the write." }; }
    return { ok: true };
  }

  /** Drop one of `guest`'s subscriptions (the phone turned notifications off). */
  unsubscribe(guest: string, endpoint: string): boolean {
    const who = clean(guest, MAX_GUEST_NAME);
    const list = this.#list();
    if (!list.some((g) => g.guest === who && g.subs.some((s) => s.endpoint === endpoint))) return false;
    try { this.#save(list.map((g) => (g.guest === who ? { guest: g.guest, subs: g.subs.filter((s) => s.endpoint !== endpoint) } : g))); } catch { return false; }
    return true;
  }

  /** Forget a guest and every phone it paired (Settings -> Notifications -> Remove). Throws when the store refuses. */
  revoke(guest: string): boolean {
    const list = this.#list();
    if (!list.some((g) => g.guest === guest)) return false;
    this.#save(list.filter((g) => g.guest !== guest));
    return true;
  }

  has(guest: string, endpoint: string): boolean {
    const who = clean(guest, MAX_GUEST_NAME);
    return this.#list().some((g) => g.guest === who && g.subs.some((s) => s.endpoint === endpoint));
  }

  phones(): PairedPhoneView[] {
    return this.#list().map((g) => ({ guest: g.guest, devices: g.subs.map((s) => ({ device: s.device, addedAt: s.addedAt })) }));
  }

  /** Send one attention event to every held phone, if the user's switches allow it. Dead subscriptions are dropped. */
  async notify(ev: AttentionEvent): Promise<PushRound> {
    const round: PushRound = { sent: 0, pruned: 0, failed: 0 };
    let prefs: AttentionPrefs;
    try { prefs = this.#d.prefs(); } catch { return round; }
    if (!wantsPhonePush(ev, prefs)) return round;
    const targets = this.#list().flatMap((g) => g.subs);
    if (!targets.length) return round;
    // ADR-0804: the posture first (regulated, FIPS, CUI lockdown), so a refused engine never makes or loads a VAPID key.
    if (!this.#gate().allowed) return round;
    const vapid = await this.vapidKeys();
    if (!vapid) return round;
    const payload = phonePushPayload({ kind: ev.kind, lane_name: (this.#d.agentName ?? notificationAgentName)(ev.lane_name), lane_id: ev.lane_id });
    const outcomes = await Promise.all(targets.map(async (t): Promise<PushOutcome> => {
      // A host the policy refuses (managed egress lists) is kept, not pruned: the admin may allow it again.
      if (!this.#gate(t.endpoint).allowed) return "failed";
      try {
        return (await sendWebPush(t, payload, vapid, { subject: PUSH_SUBJECT, ttl: PUSH_TTL_S, urgency: URGENCY[ev.kind], fetchImpl: this.#d.fetchImpl, now: this.#now(), audit: this.#d.audit })).outcome;
      } catch { return "failed"; }
    }));
    const gone = new Set<string>();
    outcomes.forEach((o, i) => {
      if (o === "sent") round.sent++;
      else if (o === "gone" || o === "refused") gone.add(targets[i]!.endpoint);
      else round.failed++;
    });
    if (gone.size) {
      try {
        this.#save(this.#list().map((g) => ({ guest: g.guest, subs: g.subs.filter((s) => !gone.has(s.endpoint)) })));
        round.pruned = gone.size;
      } catch { this.#log("could not drop dead subscriptions yet; the next event tries again"); }
    }
    if (round.failed) this.#log(`${round.failed} of ${targets.length} push services did not take a ${ev.kind} notice`);
    return round;
  }

  /** Listen on the engine's attention events. Returns the disposer. */
  attach(): () => void {
    return onAttention((ev) => { void this.notify(ev).catch(() => { /* a failed round never stops the inbox */ }); });
  }

  /** The face CollabHost talks to (an EDIT guest's sealed `push` frames). */
  sink(): CollabPushSink {
    return {
      // ADR-0804: a refused posture hands out no key, so none is generated (lazy) and the phone cannot subscribe.
      blocked: () => { const v = this.#gate(); return v.allowed ? null : v.reason; },
      vapidKey: async () => (this.#gate().allowed ? (await this.vapidKeys())?.publicKey ?? null : null),
      enabled: () => { try { const p = this.#d.prefs(); return p.enabled && p.phone; } catch { return false; } },
      subscribe: (guest, sub, device) => this.subscribe(guest.name, sub, device),
      unsubscribe: (guest, endpoint) => { this.unsubscribe(guest.name, endpoint); },
      has: (guest, endpoint) => this.has(guest.name, endpoint),
    };
  }
}

/** A store in memory (tests and the demo). */
export function memoryPhonePushStore(): PhonePushStore & { values: Map<string, string> } {
  const values = new Map<string, string>();
  return {
    values,
    read: (ref) => values.get(ref),
    write: (ref, value) => { values.set(ref, value); },
    remove: (ref) => { values.delete(ref); },
  };
}
