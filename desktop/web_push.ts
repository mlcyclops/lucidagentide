// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/web_push.ts - P-PWAPUSH.1 (ADR-0793): Web Push from the engine straight to the phone's push service.
//
// Three standards, WebCrypto only (no dependency):
//   - RFC 8030 (Generic Event Delivery Using HTTP Push): one POST to the subscription's endpoint, with TTL and Urgency.
//   - RFC 8292 (VAPID): an ES256 JWT `{ aud: <push service origin>, exp, sub }` signed with the engine's P-256 key, sent
//     as `Authorization: vapid t=<jwt>, k=<public key>`. The phone subscribed with that public key, so the push service
//     only accepts messages this engine signed.
//   - RFC 8291 (Message Encryption for Web Push) over RFC 8188 `aes128gcm`: a fresh ECDH key pair and salt per message,
//     HKDF-SHA-256 mixes the shared secret with the phone's 16-byte auth secret, one AES-128-GCM record. The push
//     service carries ciphertext only.
//
// SSRF guard: a message is only ever sent to an https endpoint (default port, no credentials) of a known push service:
// Google FCM, Mozilla autopush, Apple, Windows (WNS). Anything else is refused before any key work or network call, and
// a redirect from the push service is never followed. `_allowPushOriginForTest` admits ONE extra origin (a local fake
// push service); nothing in the engine calls it.
//
// The receiver side (`decryptPushPayload`) is here too: the unit tests and the demo use it to open what was sent with
// the subscription's private key, which is how they prove the payload carries only what the policy allows.

import { emitSecurityEvent, type SecurityEventInput } from "./audit_export.ts";

const enc = new TextEncoder();

/** The RFC 8291 record size in the header. One record always (RFC 8291 section 4). */
export const PUSH_RECORD_SIZE = 4096;
/** The most plaintext one push may carry: 4096 - 86 (header) - 1 (delimiter) - 16 (tag). */
export const MAX_PUSH_PLAINTEXT = 3993;
const HEADER_BYTES = 86; // salt 16 + rs 4 + idlen 1 + keyid 65
const P256_POINT_BYTES = 65;
const AUTH_SECRET_BYTES = 16;
const SALT_BYTES = 16;
/** A push service URL longer than this is not one. */
export const MAX_PUSH_ENDPOINT = 2048;
/** How long a VAPID JWT is good for (RFC 8292 allows up to 24 hours). */
export const VAPID_TTL_S = 12 * 60 * 60;

// ── bytes ───────────────────────────────────────────────────────────────────────────────────────────────

export function b64uEncode(bytes: Uint8Array): string {
  let s = "";
  for (const b of bytes) s += String.fromCharCode(b);
  return btoa(s).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** Strict base64url (padding tolerated). Throws on anything else. */
export function b64uDecode(s: string): Uint8Array<ArrayBuffer> {
  if (!/^[A-Za-z0-9_-]*={0,2}$/.test(s)) throw new Error("not base64url");
  const t = s.replace(/=+$/, "").replace(/-/g, "+").replace(/_/g, "/");
  if (t.length % 4 === 1) throw new Error("not base64url");
  const bin = atob(t + "=".repeat((4 - (t.length % 4)) % 4));
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function concat(...parts: Uint8Array[]): Uint8Array<ArrayBuffer> {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.byteLength, 0));
  let at = 0;
  for (const p of parts) { out.set(p, at); at += p.byteLength; }
  return out;
}

/** WebCrypto wants an ArrayBuffer-backed, zero-offset view (collab/crypto.ts has the same helper). */
function strict(bytes: Uint8Array): Uint8Array<ArrayBuffer> {
  if (bytes.buffer instanceof ArrayBuffer && bytes.byteOffset === 0 && bytes.byteLength === bytes.buffer.byteLength) return bytes as Uint8Array<ArrayBuffer>;
  const copy = new Uint8Array(bytes.byteLength);
  copy.set(bytes);
  return copy;
}

/** A base64url string that decodes to exactly `n` bytes, or null. */
function bytesOf(s: unknown, n: number): Uint8Array<ArrayBuffer> | null {
  if (typeof s !== "string" || s.length > 200) return null;
  try { const b = b64uDecode(s); return b.byteLength === n ? b : null; } catch { return null; }
}

/** The subscription's keys have the right shapes: p256dh an uncompressed P-256 point, auth 16 bytes. Shape only; the
 *  point is checked against the curve when it is imported (`subscriptionKeysUsable`). */
export function subscriptionKeysShaped(p256dh: unknown, auth: unknown): boolean {
  const pub = bytesOf(p256dh, P256_POINT_BYTES);
  return !!pub && pub[0] === 0x04 && !!bytesOf(auth, AUTH_SECRET_BYTES);
}

// ── P-256 keys ─────────────────────────────────────────────────────────────────────────────────────────

const ECDH_P256 = { name: "ECDH", namedCurve: "P-256" } as const;

/** Import an uncompressed P-256 point for ECDH. WebCrypto refuses a point that is not on the curve, which is the check
 *  RFC 8291 section 7 requires before using a public key. */
async function importPoint(raw: Uint8Array): Promise<CryptoKey> {
  if (raw.byteLength !== P256_POINT_BYTES || raw[0] !== 0x04) throw new Error("not an uncompressed P-256 point");
  return crypto.subtle.importKey("raw", strict(raw), ECDH_P256, false, []);
}

/** Whether the phone's public key is a real P-256 point and its auth secret 16 bytes. */
export async function subscriptionKeysUsable(p256dh: string, auth: string): Promise<boolean> {
  if (!subscriptionKeysShaped(p256dh, auth)) return false;
  try { await importPoint(b64uDecode(p256dh)); return true; } catch { return false; }
}

/** A P-256 private key given as its scalar `d` plus its public point, as a JWK (WebCrypto has no raw EC private import). */
function privateJwk(d: Uint8Array, publicRaw: Uint8Array) {
  return { kty: "EC", crv: "P-256", x: b64uEncode(publicRaw.subarray(1, 33)), y: b64uEncode(publicRaw.subarray(33, 65)), d: b64uEncode(d), ext: true };
}

/** One side's ECDH key pair, the public half as the 65-byte point. */
export interface EcdhKeyPair { privateKey: CryptoKey; publicRaw: Uint8Array }

/** A fresh ECDH key pair (the application server's per-message key, or a test phone's subscription key). */
export async function generateEcdhKeyPair(): Promise<EcdhKeyPair> {
  const kp = await crypto.subtle.generateKey(ECDH_P256, true, ["deriveBits"]);
  return { privateKey: kp.privateKey, publicRaw: new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey)) };
}

/** Import a known ECDH key pair from its private scalar and public point (the RFC 8291 test vector, and tests). */
export async function importEcdhKeyPair(d: Uint8Array, publicRaw: Uint8Array): Promise<EcdhKeyPair> {
  if (d.byteLength !== 32 || publicRaw.byteLength !== P256_POINT_BYTES || publicRaw[0] !== 0x04) throw new Error("not a P-256 key pair");
  const privateKey = await crypto.subtle.importKey("jwk", privateJwk(d, publicRaw), ECDH_P256, false, ["deriveBits"]);
  return { privateKey, publicRaw: strict(publicRaw) };
}

// ── RFC 8291 key schedule and aes128gcm ────────────────────────────────────────────────────────────────

async function hkdf(salt: Uint8Array, ikm: Uint8Array, info: Uint8Array, bytes: number): Promise<Uint8Array<ArrayBuffer>> {
  const key = await crypto.subtle.importKey("raw", strict(ikm), "HKDF", false, ["deriveBits"]);
  return new Uint8Array(await crypto.subtle.deriveBits({ name: "HKDF", hash: "SHA-256", salt: strict(salt), info: strict(info) }, key, bytes * 8));
}

/** RFC 8291 section 3.4: the IKM from the ECDH secret and the auth secret, then RFC 8188's CEK and NONCE from the salt.
 *  Exported so the tests can pin every intermediate value of the RFC's Appendix A. */
export async function pushKeySchedule(ecdhSecret: Uint8Array, authSecret: Uint8Array, uaPublic: Uint8Array, asPublic: Uint8Array, salt: Uint8Array): Promise<{ ikm: Uint8Array; cek: Uint8Array; nonce: Uint8Array }> {
  const keyInfo = concat(enc.encode("WebPush: info"), Uint8Array.of(0), uaPublic, asPublic);
  const ikm = await hkdf(authSecret, ecdhSecret, keyInfo, 32);
  const cek = await hkdf(salt, ikm, concat(enc.encode("Content-Encoding: aes128gcm"), Uint8Array.of(0)), 16);
  const nonce = await hkdf(salt, ikm, concat(enc.encode("Content-Encoding: nonce"), Uint8Array.of(0)), 12);
  return { ikm, cek, nonce };
}

async function ecdhSecret(privateKey: CryptoKey, peerPublic: Uint8Array): Promise<Uint8Array<ArrayBuffer>> {
  return new Uint8Array(await crypto.subtle.deriveBits({ name: "ECDH", public: await importPoint(peerPublic) }, privateKey, 256));
}

/** The receiving phone, as the encryption sees it: its subscription public key and auth secret. */
export interface PushReceiverKeys { p256dh: Uint8Array; auth: Uint8Array }

/**
 * Encrypt one push message (RFC 8291 over RFC 8188 aes128gcm): `salt | rs | idlen | as_public | AES-GCM(plaintext | 0x02)`.
 * `seam` fixes the salt and the server key pair, for the RFC test vector only; the engine never passes it, so every
 * message gets a fresh key pair and salt.
 */
export async function encryptPushPayload(plaintext: Uint8Array, ua: PushReceiverKeys, seam: { salt?: Uint8Array; server?: EcdhKeyPair } = {}): Promise<Uint8Array<ArrayBuffer>> {
  if (plaintext.byteLength > MAX_PUSH_PLAINTEXT) throw new Error("push payload too large");
  if (ua.auth.byteLength !== AUTH_SECRET_BYTES) throw new Error("the auth secret must be 16 bytes");
  const server = seam.server ?? await generateEcdhKeyPair();
  const salt = seam.salt ?? crypto.getRandomValues(new Uint8Array(SALT_BYTES));
  if (salt.byteLength !== SALT_BYTES) throw new Error("the salt must be 16 bytes");
  const secret = await ecdhSecret(server.privateKey, ua.p256dh); // throws on a point off the curve
  const { cek, nonce } = await pushKeySchedule(secret, ua.auth, ua.p256dh, server.publicRaw, salt);
  const key = await crypto.subtle.importKey("raw", strict(cek), "AES-GCM", false, ["encrypt"]);
  const ct = new Uint8Array(await crypto.subtle.encrypt({ name: "AES-GCM", iv: strict(nonce) }, key, concat(plaintext, Uint8Array.of(0x02))));
  const header = new Uint8Array(HEADER_BYTES);
  header.set(salt, 0);
  new DataView(header.buffer).setUint32(SALT_BYTES, PUSH_RECORD_SIZE, false);
  header[20] = P256_POINT_BYTES;
  header.set(server.publicRaw, 21);
  return concat(header, ct);
}

/** Open one push message with the subscription's private key (what the phone's browser does). Throws on a malformed
 *  header, more than one record, a failed tag or a bad padding delimiter (RFC 8291 section 4). */
export async function decryptPushPayload(body: Uint8Array, ua: EcdhKeyPair & { auth: Uint8Array }): Promise<Uint8Array> {
  if (body.byteLength < HEADER_BYTES + 17) throw new Error("push message too short");
  const salt = body.subarray(0, SALT_BYTES);
  const rs = new DataView(strict(body).buffer).getUint32(SALT_BYTES, false);
  if (body[20] !== P256_POINT_BYTES) throw new Error("the keyid is not a P-256 point");
  const asPublic = body.subarray(21, HEADER_BYTES);
  const ct = body.subarray(HEADER_BYTES);
  if (ct.byteLength > rs) throw new Error("more than one record");
  const secret = await ecdhSecret(ua.privateKey, asPublic);
  const { cek, nonce } = await pushKeySchedule(secret, ua.auth, ua.publicRaw, asPublic, salt);
  const key = await crypto.subtle.importKey("raw", strict(cek), "AES-GCM", false, ["decrypt"]);
  const rec = new Uint8Array(await crypto.subtle.decrypt({ name: "AES-GCM", iv: strict(nonce) }, key, strict(ct)));
  let end = rec.byteLength - 1;
  while (end >= 0 && rec[end] === 0) end--;
  if (end < 0 || rec[end] !== 0x02) throw new Error("bad padding delimiter");
  return rec.slice(0, end);
}

// ── VAPID (RFC 8292) ───────────────────────────────────────────────────────────────────────────────────

const ECDSA_P256 = { name: "ECDSA", namedCurve: "P-256" } as const;

/** The engine's VAPID identity: the public point (base64url, what the phone passes as applicationServerKey) and the
 *  non-extractable signing key. */
export interface VapidKeys { publicKey: string; privateKey: CryptoKey }

/** A fresh VAPID key pair and the JSON to keep in the vault (`{ v, publicKey, d }`, all base64url). */
export async function generateVapidKeys(): Promise<{ keys: VapidKeys; stored: string }> {
  const kp = await crypto.subtle.generateKey(ECDSA_P256, true, ["sign", "verify"]);
  const publicKey = b64uEncode(new Uint8Array(await crypto.subtle.exportKey("raw", kp.publicKey)));
  const jwk = await crypto.subtle.exportKey("jwk", kp.privateKey);
  if (typeof jwk.d !== "string") throw new Error("the VAPID key did not export");
  const stored = JSON.stringify({ v: 1, publicKey, d: jwk.d });
  const keys = await importVapidKeys(stored);
  if (!keys) throw new Error("the VAPID key did not import back");
  return { keys, stored };
}

/** The kept VAPID key pair, or null when the JSON is not one (never guessed or repaired). */
export async function importVapidKeys(stored: string): Promise<VapidKeys | null> {
  let o: unknown;
  try { o = JSON.parse(stored); } catch { return null; }
  if (!o || typeof o !== "object" || !("publicKey" in o) || !("d" in o)) return null;
  const pub = bytesOf(o.publicKey, P256_POINT_BYTES);
  const d = bytesOf(o.d, 32);
  if (!pub || pub[0] !== 0x04 || !d) return null;
  try {
    const privateKey = await crypto.subtle.importKey("jwk", privateJwk(d, pub), ECDSA_P256, false, ["sign"]);
    return { publicKey: b64uEncode(pub), privateKey };
  } catch { return null; }
}

/** The VAPID JWT (ES256, JWS compact form: WebCrypto's ECDSA signature is already the raw r|s JWS wants). */
export async function vapidJwt(keys: VapidKeys, audience: string, subject: string, expiresAtS: number): Promise<string> {
  const part = (o: unknown): string => b64uEncode(enc.encode(JSON.stringify(o)));
  const input = `${part({ typ: "JWT", alg: "ES256" })}.${part({ aud: audience, exp: expiresAtS, sub: subject })}`;
  const sig = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, keys.privateKey, enc.encode(input)));
  return `${input}.${b64uEncode(sig)}`;
}

// ── the push service allow list (SSRF guard) ───────────────────────────────────────────────────────────

/** Known push services. `suffix` also admits subdomains (Apple's web.push.apple.com, WNS's regional hosts). */
const PUSH_SERVICES: readonly { host: string; suffix: boolean; name: string }[] = [
  { host: "fcm.googleapis.com", suffix: false, name: "Google" },
  { host: "updates.push.services.mozilla.com", suffix: false, name: "Mozilla" },
  { host: "push.apple.com", suffix: true, name: "Apple" },
  { host: "notify.windows.com", suffix: true, name: "Windows" },
];

let testOrigin: string | null = null;
/** TEST SEAM ONLY (unit tests and the demo's local fake push service): admit one exact extra origin, http allowed.
 *  `null` removes it. Nothing in the engine calls this. */
export function _allowPushOriginForTest(origin: string | null): void {
  testOrigin = origin === null ? null : new URL(origin).origin;
}

/** The push service an endpoint belongs to, or null when it must be refused: not a URL, not https, a non-default port,
 *  credentials or a fragment in it, or a host outside the allow list. */
export function pushServiceOf(endpoint: unknown): string | null {
  if (typeof endpoint !== "string" || !endpoint || endpoint.length > MAX_PUSH_ENDPOINT) return null;
  let u: URL;
  try { u = new URL(endpoint); } catch { return null; }
  if (u.username || u.password || u.hash) return null;
  if (testOrigin !== null && u.origin === testOrigin) return "test";
  if (u.protocol !== "https:" || u.port !== "") return null;
  const host = u.hostname.toLowerCase();
  for (const s of PUSH_SERVICES) if (host === s.host || (s.suffix && host.endsWith(`.${s.host}`))) return s.name;
  return null;
}
export const isAllowedPushEndpoint = (endpoint: unknown): endpoint is string => pushServiceOf(endpoint) !== null;

// ── sending (RFC 8030) ─────────────────────────────────────────────────────────────────────────────────

/** One subscription as the engine keeps it (keys base64url). */
export interface PushTarget { endpoint: string; p256dh: string; auth: string }
/** sent: the push service took it (2xx). gone: 404/410, the subscription is dead, drop it. refused: the endpoint is
 *  not an allowed push service, nothing was sent. failed: anything else (kept; the next event tries again). */
export type PushOutcome = "sent" | "gone" | "refused" | "failed";

export interface SendOptions {
  /** VAPID `sub`: a mailto: or https: contact for the push service operator. */
  subject: string;
  /** Seconds the push service keeps an undelivered message. */
  ttl: number;
  urgency: "very-low" | "low" | "normal" | "high";
  fetchImpl?: typeof fetch;
  /** Epoch ms, for the JWT expiry. */
  now?: number;
  timeoutMs?: number;
  /** Where the send's SecurityEvent goes (ADR-0804): audit_export.ts's emitSecurityEvent; tests pass a recorder. */
  audit?: (ev: SecurityEventInput) => void;
}

/** The host an endpoint names, for the audit only (never the path: it identifies the phone). */
function auditHost(endpoint: unknown): string {
  try { return typeof endpoint === "string" ? new URL(endpoint).hostname.slice(0, 120) || "unknown" : "unknown"; } catch { return "unknown"; }
}

/** Encrypt `payload` for the subscription and POST it to its push service. Network failures come back as "failed".
 *  Every send is audited (metadata only, the push service host): one egress allow before the POST, or one egress
 *  block when the endpoint is outside the push service allow list. */
export async function sendWebPush(target: PushTarget, payload: string, vapid: VapidKeys, opts: SendOptions): Promise<{ outcome: PushOutcome; status: number }> {
  const audit = opts.audit ?? ((ev: SecurityEventInput) => { emitSecurityEvent(ev); });
  if (!isAllowedPushEndpoint(target.endpoint)) {
    audit({ category: "egress", type: "egress_decision", decision: "block", severity: "medium", tool: "phone-push", reason: `not a known push service: ${auditHost(target.endpoint)}` });
    return { outcome: "refused", status: 0 };
  }
  const url = new URL(target.endpoint);
  const body = await encryptPushPayload(enc.encode(payload), { p256dh: b64uDecode(target.p256dh), auth: b64uDecode(target.auth) });
  const jwt = await vapidJwt(vapid, url.origin, opts.subject, Math.floor((opts.now ?? Date.now()) / 1000) + VAPID_TTL_S);
  audit({ category: "egress", type: "egress_decision", decision: "allow", severity: "info", tool: "phone-push", reason: url.hostname });
  let res: Response;
  try {
    res = await (opts.fetchImpl ?? fetch)(url.href, {
      method: "POST",
      redirect: "manual", // a push service never redirects a push; following one would leave the allow list
      headers: {
        "content-type": "application/octet-stream",
        "content-encoding": "aes128gcm",
        ttl: String(Math.max(0, Math.floor(opts.ttl))),
        urgency: opts.urgency,
        authorization: `vapid t=${jwt}, k=${vapid.publicKey}`,
      },
      body,
      signal: AbortSignal.timeout(opts.timeoutMs ?? 10_000),
    });
  } catch { return { outcome: "failed", status: 0 }; }
  try { await res.arrayBuffer(); } catch { /* the body is not needed */ }
  if (res.status === 404 || res.status === 410) return { outcome: "gone", status: res.status };
  return { outcome: res.status >= 200 && res.status < 300 ? "sent" : "failed", status: res.status };
}
