// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/firebase_market_provider.test.ts — P-KGMARKET.3 (ADR-0206). Pins the provider's contract
// with a mocked fetch + injected auth: it calls the right callable with the ID token; a signed-out user (no
// token) short-circuits to null WITHOUT a network call; a callable error resolves to null (the decision core
// re-checks fail-closed); and registerFirebaseMarketProvider only registers when configured.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { makeFirebaseMarketProvider, registerFirebaseMarketProvider } from "./firebase_market_provider.ts";
import { getMarketProvider, nullProvider, registerMarketProvider } from "./market_gate.ts";
import type { AuthState } from "../../harness/market/entitlement.ts";

const BASE = "https://us-central1-lucid-agent.cloudfunctions.net";
type Call = { url: string; auth: string | null; body: unknown };
let calls: Call[] = [];
let reply: (name: string) => { ok: boolean; body: unknown } = () => ({ ok: true, body: { result: null } });
const realFetch = globalThis.fetch;

beforeEach(() => {
  calls = [];
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    const name = String(url).split("/").pop()!;
    const headers = (init.headers ?? {}) as Record<string, string>;
    calls.push({ url: String(url), auth: headers.authorization ?? null, body: JSON.parse(String(init.body)) });
    const r = reply(name);
    return { ok: r.ok, status: r.ok ? 200 : 400, json: async () => r.body } as Response;
  }) as unknown as typeof fetch;
});
afterEach(() => { globalThis.fetch = realFetch; registerMarketProvider(null); });

const signedIn = (over: Partial<{ user: AuthState; token: string | null }> = {}) => makeFirebaseMarketProvider({
  functionsBaseUrl: BASE,
  auth: { getUser: () => over.user ?? { signedIn: true, email: "buyer@example.com" }, getIdToken: async () => (over.token === undefined ? "id-tok-123" : over.token) },
});

describe("makeFirebaseMarketProvider", () => {
  test("configured; auth() reflects the injected user", async () => {
    const p = signedIn();
    expect(p.configured()).toBe(true);
    expect(await p.auth()).toEqual({ signedIn: true, email: "buyer@example.com" });
  });

  test("entitlement() calls getEntitlement with the bearer token + packId", async () => {
    reply = () => ({ ok: true, body: { result: { packId: "p1", state: "active", method: "card" } } });
    const ent = await signedIn().entitlement("p1");
    expect(ent).toEqual({ packId: "p1", state: "active", method: "card" });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`${BASE}/getEntitlement`);
    expect(calls[0]!.auth).toBe("Bearer id-tok-123");
    expect(calls[0]!.body).toEqual({ data: { packId: "p1" } });
  });

  test("checkoutUrl() and downloadUrl() return the callable's url", async () => {
    reply = (n) => ({ ok: true, body: { result: { url: `https://x/${n}` } } });
    const p = signedIn();
    expect(await p.checkoutUrl("p1", "one-time")).toBe("https://x/createCheckout");
    expect(await p.downloadUrl("p1")).toBe("https://x/getPackDownload");
  });

  test("a signed-out user (no token) short-circuits to null with NO network call", async () => {
    const p = signedIn({ user: { signedIn: false }, token: null });
    expect(await p.entitlement("p1")).toBeNull();
    expect(await p.checkoutUrl("p1", "one-time")).toBeNull();
    expect(await p.downloadUrl("p1")).toBeNull();
    expect(calls).toHaveLength(0);
  });

  test("checkout sends the licensing the contract names (createCheckout({ packId, licensing }))", async () => {
    reply = () => ({ ok: true, body: { result: { url: "https://x/co" } } });
    await signedIn().checkoutUrl("pathfinder", "one-time");
    expect(calls[0]!.body).toEqual({ data: { packId: "pathfinder", licensing: "one-time" } });
  });

  test("P-WORLDS.STORE1: the Sponsor world pack's checkout carries its picks; other packs send none", async () => {
    reply = () => ({ ok: true, body: { result: { url: "https://x/co" } } });
    const picks = ["world-farm", "world-golf", "world-circus", "world-tennis", "world-hockey", "world-soccer"];
    await signedIn().checkoutUrl("bundle-sponsor", "one-time", { picks });
    expect(calls[0]!.body).toEqual({ data: { packId: "bundle-sponsor", licensing: "one-time", picks } });
    await signedIn().checkoutUrl("bundle-patron", "one-time", {});
    expect(calls[1]!.body).toEqual({ data: { packId: "bundle-patron", licensing: "one-time" } });
  });

  test("P-WORLDS.STORE1: redeemWorldCredit returns the credits left, or the callable's own reason", async () => {
    reply = () => ({ ok: true, body: { result: { ok: true, remaining: 5 } } });
    const p = signedIn();
    expect(await p.redeemWorldCredit("world-farm")).toEqual({ ok: true, remaining: 5 });
    expect(calls[0]!.url).toBe(`${BASE}/redeemWorldCredit`);
    expect(calls[0]!.body).toEqual({ data: { packId: "world-farm" } });
    reply = () => ({ ok: false, body: { error: { message: "No world credits are left on this Sponsor pack." } } });
    expect(await p.redeemWorldCredit("world-golf")).toEqual({ ok: false, error: "No world credits are left on this Sponsor pack." });
    reply = () => ({ ok: true, body: { result: { ok: "yes" } } });
    expect((await p.redeemWorldCredit("world-golf")).ok).toBe(false);
    const before = calls.length;
    expect((await signedIn({ user: { signedIn: false }, token: null }).redeemWorldCredit("world-golf")).ok).toBe(false);
    expect(calls.length).toBe(before);
  });

  test("government access: a known status passes through; an error, junk, or no token reads as none", async () => {
    reply = (n) => ({ ok: true, body: { result: { status: n === "getGovAccess" ? "approved" : "pending" } } });
    const p = signedIn();
    expect(await p.govAccess()).toBe("approved");
    expect(await p.requestGovAccess({ organization: "Army", role: "S3", cage: "1ABC2" })).toBe("pending");
    expect(calls[1]!.body).toEqual({ data: { organization: "Army", role: "S3", cage: "1ABC2" } });
    reply = () => ({ ok: true, body: { result: { status: "granted-by-magic" } } });
    expect(await p.govAccess()).toBe("none");
    reply = () => ({ ok: false, body: { error: { message: "permission-denied" } } });
    expect(await p.govAccess()).toBe("none");
    expect(await p.requestGovAccess({ organization: "Army", role: "S3" })).toBeNull();
    const out = signedIn({ user: { signedIn: false }, token: null });
    const before = calls.length;
    expect(await out.govAccess()).toBe("none");
    expect(calls.length).toBe(before);
  });

  test("a callable error resolves to null (fail-safe; the decision core re-checks fail-closed)", async () => {
    reply = () => ({ ok: false, body: { error: { message: "permission-denied" } } });
    const p = signedIn();
    expect(await p.entitlement("p1")).toBeNull();
    expect(await p.downloadUrl("p1")).toBeNull();
  });

  test("ADR-0811: prices() calls getPrices with no token, keeps valid entries, and reads any error as {}", async () => {
    // Fixture amounts, not the price list.
    reply = () => ({ ok: true, body: { result: { prices: { a: { cents: 1234, currency: "usd", interval: null }, b: { cents: "1234", currency: "usd", interval: null } } } } });
    const out = signedIn({ user: { signedIn: false }, token: null });
    expect(await out.prices()).toEqual({ a: { cents: 1234, currency: "usd", interval: null } });
    expect(calls).toHaveLength(1);
    expect(calls[0]!.url).toBe(`${BASE}/getPrices`);
    expect(calls[0]!.auth).toBeNull();
    expect(calls[0]!.body).toEqual({ data: {} });
    reply = () => ({ ok: true, body: { result: null } });
    expect(await out.prices()).toEqual({});
    reply = () => ({ ok: false, body: { error: { message: "unavailable" } } });
    expect(await out.prices()).toEqual({});
    expect(await nullProvider.prices()).toEqual({});
  });
});

describe("registerFirebaseMarketProvider", () => {
  test("registers when configured; is a no-op (stays fail-closed) otherwise", () => {
    expect(getMarketProvider()).toBe(nullProvider);
    expect(registerFirebaseMarketProvider(null)).toBe(false);
    expect(registerFirebaseMarketProvider({ functionsBaseUrl: "", auth: { getUser: () => ({ signedIn: false }), getIdToken: async () => null } })).toBe(false);
    expect(getMarketProvider()).toBe(nullProvider);

    expect(registerFirebaseMarketProvider({ functionsBaseUrl: BASE, auth: { getUser: () => ({ signedIn: false }), getIdToken: async () => null } })).toBe(true);
    expect(getMarketProvider().configured()).toBe(true);
  });
});
