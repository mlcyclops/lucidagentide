// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/web_push.test.ts - P-PWAPUSH.1 (ADR-0793): the Web Push primitives, pinned to the standards.
//   - aes128gcm (RFC 8291 over RFC 8188) reproduces the RFC 8291 section 5 message byte for byte from the Appendix A
//     inputs, every intermediate value included, and the receiver side opens it again;
//   - the VAPID JWT (RFC 8292) has the ES256 shape and its signature verifies with the public key it advertises;
//   - the push service allow list (the SSRF guard) admits only https endpoints of Google, Mozilla, Apple and Windows,
//     and the test seam admits exactly one extra origin;
//   - sendWebPush refuses before any network call, sends the RFC 8030 headers, and reads 404/410 as gone.

import { afterEach, describe, expect, it } from "bun:test";
import {
  _allowPushOriginForTest, b64uDecode, b64uEncode, decryptPushPayload, encryptPushPayload, generateEcdhKeyPair, generateVapidKeys,
  importEcdhKeyPair, importVapidKeys, isAllowedPushEndpoint, MAX_PUSH_PLAINTEXT, pushKeySchedule, pushServiceOf, sendWebPush, subscriptionKeysShaped,
  subscriptionKeysUsable, vapidJwt,
} from "./web_push.ts";

// RFC 8291 section 5 and Appendix A.
const RFC = {
  plaintext: "When I grow up, I want to be a watermelon",
  asPublic: "BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8",
  asPrivate: "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw",
  uaPublic: "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
  uaPrivate: "q1dXpw3UpT5VOmu_cf_v6ih07Aems3njxI-JWgLcM94",
  salt: "DGv6ra1nlYgDCS1FRnbzlw",
  auth: "BTBZMqHH6r4Tts7J_aSIgg",
  ecdh: "kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs",
  ikm: "S4lYMb_L0FxCeq0WhDx813KgSYqU26kOyzWUdsXYyrg",
  cek: "oIhVW04MRdy2XN9CiKLxTg",
  nonce: "4h_95klXJ5E_qnoN",
  message: "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27ml"
    + "mlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPT"
    + "pK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN",
};
const enc = new TextEncoder();
const dec = new TextDecoder();

afterEach(() => _allowPushOriginForTest(null));

describe("aes128gcm (RFC 8291)", () => {
  it("derives the Appendix A IKM, CEK and NONCE", async () => {
    const k = await pushKeySchedule(b64uDecode(RFC.ecdh), b64uDecode(RFC.auth), b64uDecode(RFC.uaPublic), b64uDecode(RFC.asPublic), b64uDecode(RFC.salt));
    expect(b64uEncode(k.ikm)).toBe(RFC.ikm);
    expect(b64uEncode(k.cek)).toBe(RFC.cek);
    expect(b64uEncode(k.nonce)).toBe(RFC.nonce);
  });

  it("reproduces the section 5 message from the test vector inputs", async () => {
    const server = await importEcdhKeyPair(b64uDecode(RFC.asPrivate), b64uDecode(RFC.asPublic));
    const body = await encryptPushPayload(enc.encode(RFC.plaintext), { p256dh: b64uDecode(RFC.uaPublic), auth: b64uDecode(RFC.auth) }, { salt: b64uDecode(RFC.salt), server });
    expect(b64uEncode(body)).toBe(RFC.message);
    expect(body.byteLength).toBe(86 + RFC.plaintext.length + 1 + 16);
  });

  it("opens the section 5 message with the user agent's private key", async () => {
    const ua = await importEcdhKeyPair(b64uDecode(RFC.uaPrivate), b64uDecode(RFC.uaPublic));
    const out = await decryptPushPayload(b64uDecode(RFC.message), { ...ua, auth: b64uDecode(RFC.auth) });
    expect(dec.decode(out)).toBe(RFC.plaintext);
  });

  it("uses a fresh key pair and salt per message, round-trips, and fails closed on tampering", async () => {
    const phone = await generateEcdhKeyPair();
    const auth = crypto.getRandomValues(new Uint8Array(16));
    const a = await encryptPushPayload(enc.encode("hello"), { p256dh: phone.publicRaw, auth });
    const b = await encryptPushPayload(enc.encode("hello"), { p256dh: phone.publicRaw, auth });
    expect(b64uEncode(a.subarray(0, 86))).not.toBe(b64uEncode(b.subarray(0, 86)));
    expect(dec.decode(await decryptPushPayload(a, { ...phone, auth }))).toBe("hello");
    const bad = a.slice();
    bad[bad.length - 1] = bad[bad.length - 1]! ^ 1;
    await expect(decryptPushPayload(bad, { ...phone, auth })).rejects.toThrow();
    await expect(decryptPushPayload(a, { ...phone, auth: new Uint8Array(16) })).rejects.toThrow();
  });

  it("refuses a payload that does not fit one record, a short auth secret and a point off the curve", async () => {
    const phone = await generateEcdhKeyPair();
    const auth = new Uint8Array(16);
    await expect(encryptPushPayload(new Uint8Array(MAX_PUSH_PLAINTEXT + 1), { p256dh: phone.publicRaw, auth })).rejects.toThrow();
    await expect(encryptPushPayload(enc.encode("x"), { p256dh: phone.publicRaw, auth: new Uint8Array(8) })).rejects.toThrow();
    const offCurve = phone.publicRaw.slice();
    offCurve[64] = offCurve[64]! ^ 1; // y changes, x stays: almost surely no longer on the curve
    await expect(encryptPushPayload(enc.encode("x"), { p256dh: offCurve, auth })).rejects.toThrow();
    expect(await subscriptionKeysUsable(b64uEncode(offCurve), b64uEncode(auth))).toBe(false);
    expect(await subscriptionKeysUsable(b64uEncode(phone.publicRaw), b64uEncode(auth))).toBe(true);
  });

  it("checks subscription key shapes", () => {
    expect(subscriptionKeysShaped(RFC.uaPublic, RFC.auth)).toBe(true);
    expect(subscriptionKeysShaped(RFC.uaPublic.slice(0, 40), RFC.auth)).toBe(false);
    expect(subscriptionKeysShaped(RFC.uaPublic, "short")).toBe(false);
    expect(subscriptionKeysShaped("not base64!", RFC.auth)).toBe(false);
    expect(subscriptionKeysShaped(42, RFC.auth)).toBe(false);
  });
});

describe("VAPID (RFC 8292)", () => {
  it("signs an ES256 JWT { aud, exp, sub } that verifies with the advertised public key", async () => {
    const { keys, stored } = await generateVapidKeys();
    expect(b64uDecode(keys.publicKey).byteLength).toBe(65);
    const jwt = await vapidJwt(keys, "https://fcm.googleapis.com", "https://lucid-agents.com", 1_900_000_000);
    const [h, c, s] = jwt.split(".");
    expect(JSON.parse(dec.decode(b64uDecode(h!)))).toEqual({ typ: "JWT", alg: "ES256" });
    expect(JSON.parse(dec.decode(b64uDecode(c!)))).toEqual({ aud: "https://fcm.googleapis.com", exp: 1_900_000_000, sub: "https://lucid-agents.com" });
    const sig = b64uDecode(s!);
    expect(sig.byteLength).toBe(64); // JWS ES256: raw r | s
    const pub = await crypto.subtle.importKey("raw", b64uDecode(keys.publicKey), { name: "ECDSA", namedCurve: "P-256" }, false, ["verify"]);
    const verify = (data: string): Promise<boolean> => crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, sig, enc.encode(data));
    expect(await verify(`${h}.${c}`)).toBe(true);
    expect(await verify(`${h}.${c}x`)).toBe(false);
    // the kept JSON imports back to the same identity, and signs verifiably
    const again = await importVapidKeys(stored);
    expect(again?.publicKey).toBe(keys.publicKey);
    const jwt2 = await vapidJwt(again!, "https://web.push.apple.com", "https://lucid-agents.com", 1);
    const [h2, c2, s2] = jwt2.split(".");
    expect(await crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pub, b64uDecode(s2!), enc.encode(`${h2}.${c2}`))).toBe(true);
  });

  it("never guesses a malformed kept key", async () => {
    expect(await importVapidKeys("not json")).toBeNull();
    expect(await importVapidKeys(JSON.stringify({ v: 1, publicKey: "abc", d: "def" }))).toBeNull();
    expect(await importVapidKeys(JSON.stringify({ v: 1 }))).toBeNull();
  });
});

describe("push service allow list (SSRF guard)", () => {
  it("admits the https endpoints of the known push services", () => {
    expect(pushServiceOf("https://fcm.googleapis.com/fcm/send/abc:APA91")).toBe("Google");
    expect(pushServiceOf("https://updates.push.services.mozilla.com/wpush/v2/gAAAA")).toBe("Mozilla");
    expect(pushServiceOf("https://web.push.apple.com/QGx3")).toBe("Apple");
    expect(pushServiceOf("https://wns2-bl2p.notify.windows.com/w/?token=BQYAAA")).toBe("Windows");
  });

  it("refuses everything else", () => {
    for (const bad of [
      "http://fcm.googleapis.com/fcm/send/x", "https://fcm.googleapis.com:8443/x", "https://user:pw@fcm.googleapis.com/x",
      "https://fcm.googleapis.com/x#frag", "https://fcm.googleapis.com.evil.example/x", "https://evilnotify.windows.com/x",
      "https://notify.windows.com.evil.example/x", "https://push.apple.com.evil.example/x", "https://169.254.169.254/latest",
      "https://localhost/x", "http://127.0.0.1:9/push", "file:///etc/passwd", "javascript:alert(1)", "", 42, null,
      `https://fcm.googleapis.com/${"a".repeat(2100)}`,
    ]) expect(isAllowedPushEndpoint(bad)).toBe(false);
  });

  it("the test seam admits exactly one origin, and is cleared", () => {
    _allowPushOriginForTest("http://127.0.0.1:7999");
    expect(isAllowedPushEndpoint("http://127.0.0.1:7999/push/abc")).toBe(true);
    expect(isAllowedPushEndpoint("http://127.0.0.1:7998/push/abc")).toBe(false);
    expect(isAllowedPushEndpoint("http://localhost:7999/push/abc")).toBe(false);
    _allowPushOriginForTest(null);
    expect(isAllowedPushEndpoint("http://127.0.0.1:7999/push/abc")).toBe(false);
  });
});

describe("sendWebPush (RFC 8030)", () => {
  const phoneSub = async (endpoint: string) => {
    const phone = await generateEcdhKeyPair();
    const auth = crypto.getRandomValues(new Uint8Array(16));
    return { phone, auth, target: { endpoint, p256dh: b64uEncode(phone.publicRaw), auth: b64uEncode(auth) } };
  };

  it("refuses a non-allowed endpoint without touching the network", async () => {
    const { keys } = await generateVapidKeys();
    const { target } = await phoneSub("https://push.example.net/push/abc");
    let calls = 0;
    const fetchImpl = (async () => { calls++; return new Response(null, { status: 201 }); }) as unknown as typeof fetch;
    const r = await sendWebPush(target, "{}", keys, { subject: "https://lucid-agents.com", ttl: 60, urgency: "high", fetchImpl });
    expect(r).toEqual({ outcome: "refused", status: 0 });
    expect(calls).toBe(0);
  });

  it("posts the encrypted body with VAPID, TTL and Urgency, never following a redirect; 404 and 410 are gone", async () => {
    const { keys } = await generateVapidKeys();
    const { phone, auth, target } = await phoneSub("https://fcm.googleapis.com/fcm/send/abc");
    const seen: { url: string; init: RequestInit }[] = [];
    let status = 201;
    const fetchImpl = (async (url: string, init: RequestInit) => { seen.push({ url, init }); return new Response(null, { status }); }) as unknown as typeof fetch;
    const opts = { subject: "https://lucid-agents.com", ttl: 3600, urgency: "high" as const, fetchImpl, now: 1_700_000_000_000 };
    expect((await sendWebPush(target, '{"kind":"done","lane":"x"}', keys, opts)).outcome).toBe("sent");
    const { url, init } = seen[0]!;
    expect(url).toBe("https://fcm.googleapis.com/fcm/send/abc");
    expect(init.method).toBe("POST");
    expect(init.redirect).toBe("manual");
    const h = init.headers as Record<string, string>;
    expect(h["content-encoding"]).toBe("aes128gcm");
    expect(h.ttl).toBe("3600");
    expect(h.urgency).toBe("high");
    expect(h.authorization).toMatch(new RegExp(`^vapid t=[\\w-]+\\.[\\w-]+\\.[\\w-]+, k=${keys.publicKey}$`));
    const claims = JSON.parse(dec.decode(b64uDecode(h.authorization!.slice(8).split(",")[0]!.split(".")[1]!)));
    expect(claims.aud).toBe("https://fcm.googleapis.com");
    expect(claims.exp).toBe(1_700_000_000 + 12 * 3600);
    const body = init.body as Uint8Array;
    expect(dec.decode(await decryptPushPayload(body, { ...phone, auth }))).toBe('{"kind":"done","lane":"x"}');
    status = 410;
    expect((await sendWebPush(target, "{}", keys, opts)).outcome).toBe("gone");
    status = 404;
    expect((await sendWebPush(target, "{}", keys, opts)).outcome).toBe("gone");
    status = 500;
    expect((await sendWebPush(target, "{}", keys, opts)).outcome).toBe("failed");
    const down = (async () => { throw new Error("offline"); }) as unknown as typeof fetch;
    expect((await sendWebPush(target, "{}", keys, { ...opts, fetchImpl: down })).outcome).toBe("failed");
  });
});
