// Differential cases for relay_auth: imports the original TS and records inputs plus outputs.
// Every token is signed with the committed test-only keys next to this file (RSA PKCS1v15 is deterministic),
// so both this file's output and tests/fixtures/relay_auth_tokens.json are commit-stable.
import { createPrivateKey, createPublicKey, sign as signRsa } from "node:crypto";
import type { KeyObject } from "node:crypto";
import { readFileSync } from "node:fs";
import { admissionDecision, authFromEnv, createFirebaseVerifier, decodeJwt } from "../../../../desktop/collab/relay_auth.ts";
import type { RelayAuthGate } from "../../../../desktop/collab/relay_auth.ts";

const here = (name: string) => new URL(name, import.meta.url).pathname;
const privateKey = createPrivateKey(readFileSync(here("test_rsa_private.pem")));
const rogueKey = createPrivateKey(readFileSync(here("test_rsa_rogue.pem")));
const KID = "test-kid";
const PROJECT = "lucid-agent";
const NOW_MS = 1_800_000_000_000;
const NOW_S = NOW_MS / 1000;
const JWKS_URL = "https://fake.jwks.local/keys";

function publicJwk(key: KeyObject, kid: string): Record<string, string> {
  return { ...(createPublicKey(key).export({ format: "jwk" }) as Record<string, string>), kid, alg: "RS256", use: "sig" };
}
const jwk = publicJwk(privateKey, KID);
const rogueJwk = publicJwk(rogueKey, KID);

const b64u = (s: string | Uint8Array) => Buffer.from(s).toString("base64url");

/** Sign raw header/payload bytes; `sig` overrides the signature part verbatim. */
function rawToken(header: string | Uint8Array, payload: string | Uint8Array, opts: { key?: KeyObject; sig?: string } = {}): string {
  const signedInput = `${b64u(header)}.${b64u(payload)}`;
  const sig = opts.sig ?? signRsa("sha256", Buffer.from(signedInput), opts.key ?? privateKey).toString("base64url");
  return `${signedInput}.${sig}`;
}

function basePayload(project = PROJECT, iat = NOW_S - 60, exp = NOW_S + 3600): Record<string, unknown> {
  return {
    aud: project,
    iss: `https://securetoken.google.com/${project}`,
    sub: "uid-1",
    email: "user@gmail.com",
    email_verified: true,
    iat,
    exp,
    firebase: { sign_in_provider: "google.com" },
  };
}

/** The TS test's mint(): same payload defaults, same header shape. */
function mint(
  overrides: Record<string, unknown> = {},
  opts: { kid?: string; alg?: string; key?: KeyObject; header?: unknown } = {},
): string {
  const payload = { ...basePayload(), ...overrides };
  const header = opts.header ?? { alg: opts.alg ?? "RS256", kid: opts.kid ?? KID, typ: "JWT" };
  return rawToken(JSON.stringify(header), JSON.stringify(payload), { key: opts.key });
}

function forgedSwap(): string {
  const good = mint({ premium: false });
  const [h, , s] = good.split(".");
  return `${h}.${b64u(JSON.stringify({ ...basePayload(), premium: true }))}.${s}`;
}

/** Tokens the Rust ts_relay_auth tests load (names mirror the TS test cases). */
function testTokens(): Record<string, string> {
  return {
    premium: mint({ premium: true }),
    admin: mint({ admin: true }),
    plain: mint(),
    expired: mint({ exp: NOW_S - 3600 }),
    future: mint({ iat: NOW_S + 3600 }),
    wrong_aud: mint({ aud: "some-other-project", premium: true }),
    wrong_iss: mint({ iss: "https://securetoken.google.com/evil", premium: true }),
    unverified: mint({ email_verified: false, premium: true }),
    password_provider: mint({ firebase: { sign_in_provider: "password" }, premium: true }),
    rogue_premium: mint({ premium: true }, { key: rogueKey }),
    forged_swap: forgedSwap(),
    hs256: mint({ premium: true }, { alg: "HS256" }),
    unknown_kid: mint({ premium: true }, { kid: "not-in-the-set" }),
    premium_uid2: mint({ premium: true, sub: "uid-2" }),
  };
}

// ---------- verify (scripted JWKS transport, injected clock) ----------

interface JwksResponse { status?: number; headers?: Record<string, string>; body?: string; throw?: string }
interface VerifyInput {
  config: { projectId: string; allowedEmails?: string[]; jwksUrl?: string; jwksTtlMs?: number; clockSkewSec?: number };
  responses: JwksResponse[];
  steps: { now: number; token: string }[];
}

const okJwks = (keys: unknown[] = [jwk], cacheControl: string | null = "public, max-age=3600"): JwksResponse => ({
  status: 200,
  headers: cacheControl === null ? {} : { "cache-control": cacheControl },
  body: JSON.stringify({ keys }),
});

function respond(r: JwksResponse): Response {
  if (r.throw !== undefined) throw new Error(r.throw);
  return new Response(r.body ?? "", { status: r.status ?? 200, headers: r.headers ?? {} });
}

async function runVerify(input: VerifyInput) {
  let now = 0;
  const fetchUrls: string[] = [];
  const fetchImpl = (async (url: unknown) => {
    fetchUrls.push(String(url));
    return respond(input.responses[Math.min(fetchUrls.length - 1, input.responses.length - 1)]!);
  }) as unknown as typeof fetch;
  const verify = createFirebaseVerifier({ ...input.config, fetchImpl, now: () => now });
  const verdicts: unknown[] = [];
  const fetchCounts: number[] = [];
  for (const step of input.steps) {
    now = step.now;
    verdicts.push(await verify(step.token));
    fetchCounts.push(fetchUrls.length);
  }
  return { verdicts, fetchCounts, fetchUrls };
}

function single(token: string, config: Partial<VerifyInput["config"]> = {}, responses: JwksResponse[] = [okJwks()], now = NOW_MS): VerifyInput {
  return { config: { projectId: PROJECT, jwksUrl: JWKS_URL, ...config }, responses, steps: [{ now, token }] };
}

function verifyInputs(): [string, VerifyInput][] {
  const t = testTokens();
  const out: [string, VerifyInput][] = [];
  for (const [name, token] of Object.entries(t)) out.push([`ts token ${name}`, single(token)]);
  out.push(["allowlisted plain", single(t.plain!, { allowedEmails: ["  User@GMail.com "] })]);
  out.push(["allowlist other email", single(t.plain!, { allowedEmails: ["other@gmail.com", ""] })]);
  out.push(["default jwks url", { config: { projectId: PROJECT }, responses: [okJwks()], steps: [{ now: NOW_MS, token: t.premium! }] }]);

  // header shapes
  const p = { ...basePayload(), premium: true };
  const hdr = (h: unknown) => rawToken(JSON.stringify(h), JSON.stringify(p));
  out.push(["alg missing", single(hdr({ kid: KID }))]);
  out.push(["alg null", single(hdr({ alg: null, kid: KID }))]);
  out.push(["alg number", single(hdr({ alg: 256, kid: KID }))]);
  out.push(["alg float", single(hdr({ alg: 1.5, kid: KID }))]);
  out.push(["alg true", single(hdr({ alg: true, kid: KID }))]);
  out.push(["alg none", single(hdr({ alg: "none", kid: KID }))]);
  out.push(["alg lowercase", single(hdr({ alg: "rs256", kid: KID }))]);
  out.push(["alg array", single(hdr({ alg: ["RS256"], kid: KID }))]);
  out.push(["alg object", single(hdr({ alg: {}, kid: KID }))]);
  out.push(["kid missing", single(hdr({ alg: "RS256" }))]);
  out.push(["kid empty", single(hdr({ alg: "RS256", kid: "" }))]);
  out.push(["kid number", single(hdr({ alg: "RS256", kid: 7 }))]);
  out.push(["header array", single(rawToken("[1,2]", JSON.stringify(p)))]);
  out.push(["payload array", single(rawToken(JSON.stringify({ alg: "RS256", kid: KID }), "[1,2]"))]);
  out.push(["header null", single(rawToken("null", JSON.stringify(p)))]);
  out.push(["header number", single(rawToken("5", JSON.stringify(p)))]);
  out.push(["header not json", single(rawToken("{alg:RS256}", JSON.stringify(p)))]);
  out.push(["payload string", single(rawToken(JSON.stringify({ alg: "RS256", kid: KID }), "\"hi\""))]);
  out.push(["garbage", single("not-a-jwt")]);
  out.push(["empty", single("")]);
  out.push(["two dots only", single("..")]);
  out.push(["four parts", single(`${t.premium!}.x`)]);

  // time and claim edges
  const m = (o: Record<string, unknown>) => mint({ premium: true, ...o });
  out.push(["exp exactly at skew edge", single(m({ exp: NOW_S - 60 }))]);
  out.push(["exp one second inside skew", single(m({ exp: NOW_S - 59 }))]);
  out.push(["exp string", single(m({ exp: String(NOW_S + 3600) }))]);
  out.push(["exp missing", single(m({ exp: undefined }))]);
  out.push(["exp fractional", single(m({ exp: NOW_S - 59.5 }))]);
  out.push(["iat missing", single(m({ iat: undefined }))]);
  out.push(["iat string", single(m({ iat: String(NOW_S) }))]);
  out.push(["iat at skew edge", single(m({ iat: NOW_S + 60 }))]);
  out.push(["iat past skew edge", single(m({ iat: NOW_S + 61 }))]);
  out.push(["skew zero exp now", single(m({ exp: NOW_S }), { clockSkewSec: 0 })]);
  out.push(["skew zero exp next second", single(m({ exp: NOW_S + 1 }), { clockSkewSec: 0 })]);
  out.push(["skew 3600 old token", single(m({ exp: NOW_S - 3599 }), { clockSkewSec: 3600 })]);
  out.push(["aud array", single(m({ aud: [PROJECT] }))]);
  out.push(["aud missing", single(m({ aud: undefined }))]);
  out.push(["iss trailing slash", single(m({ iss: `https://securetoken.google.com/${PROJECT}/` }))]);
  out.push(["email_verified string", single(m({ email_verified: "true" }))]);
  out.push(["firebase missing", single(m({ firebase: undefined }))]);
  out.push(["firebase null", single(m({ firebase: null }))]);
  out.push(["firebase string", single(m({ firebase: "google.com" }))]);
  out.push(["provider uppercase", single(m({ firebase: { sign_in_provider: "Google.com" } }))]);
  out.push(["sub missing", single(m({ sub: undefined }))]);
  out.push(["sub number", single(m({ sub: 42 }))]);
  out.push(["sub empty", single(m({ sub: "" }))]);
  out.push(["email missing premium", single(m({ email: undefined }))]);
  out.push(["email missing allowlist empty", single(mint({ email: undefined }), { allowedEmails: ["", " "] })]);
  out.push(["email number", single(m({ email: 5 }))]);
  out.push(["unicode email allowlisted", single(mint({ email: "Ünïcode@Exämple.COM" }), { allowedEmails: ["ÜNÏCODE@exämple.com"] })]);
  out.push(["greek email lowercased", single(mint({ email: "ΟΔΟΣ@x.gr", admin: true }))]);
  out.push(["premium string", single(mint({ premium: "true" }))]);
  out.push(["admin 1", single(mint({ admin: 1 }))]);
  out.push(["premium and admin", single(mint({ premium: true, admin: true }))]);
  out.push(["project with unicode", single(rawToken(JSON.stringify({ alg: "RS256", kid: KID }), JSON.stringify({ ...basePayload("prøject é"), premium: true })), { projectId: "prøject é" })]);
  out.push(["duplicate payload keys last wins", single(rawToken(JSON.stringify({ alg: "RS256", kid: KID }), JSON.stringify(basePayload()).replace(/}$/, ",\"premium\":false,\"premium\":true}")))]);
  out.push(["invalid utf8 in payload string", single(rawToken(JSON.stringify({ alg: "RS256", kid: KID }), Buffer.concat([Buffer.from(JSON.stringify({ ...basePayload(), admin: true }).replace(/}$/, ",\"note\":\"")), Buffer.from([0xff, 0xfe]), Buffer.from("\"}")])))]);

  // signature encoding edges (Buffer base64url leniency)
  const [ph, pp, ps] = t.premium!.split(".");
  out.push(["signature padded", single(`${ph}.${pp}.${ps}==`)]);
  out.push(["signature with junk char", single(`${ph}.${pp}.${ps!.slice(0, 10)}!${ps!.slice(10)}`)]);
  out.push(["signature with space", single(`${ph}.${pp}.${ps!.slice(0, 10)} ${ps!.slice(10)}`)]);
  out.push(["signature truncated", single(`${ph}.${pp}.${ps!.slice(0, -4)}`)]);
  out.push(["signature empty", single(`${ph}.${pp}.`)]);
  out.push(["signature in std base64", single(`${ph}.${pp}.${Buffer.from(ps!, "base64url").toString("base64")}`)]);
  out.push(["header padded", single(`${ph}=.${pp}.${ps}`)]);

  // JWKS transport and content
  const pt = t.premium!;
  out.push(["jwks unreachable", single(pt, {}, [{ throw: "connect ECONNREFUSED" }])]);
  out.push(["jwks 500", single(pt, {}, [{ status: 500, body: "nope" }])]);
  out.push(["jwks 404", single(pt, {}, [{ status: 404, body: "" }])]);
  out.push(["jwks invalid json", single(pt, {}, [{ status: 200, body: "{not json" }])]);
  out.push(["jwks null body", single(pt, {}, [{ status: 200, body: "null" }])]);
  out.push(["jwks empty object", single(pt, {}, [{ status: 200, body: "{}" }])]);
  out.push(["jwks keys string", single(pt, {}, [{ status: 200, body: "{\"keys\":\"abc\"}" }])]);
  out.push(["jwks keys object", single(pt, {}, [{ status: 200, body: "{\"keys\":{}}" }])]);
  out.push(["jwks keys null entry", single(pt, {}, [{ status: 200, body: "{\"keys\":[null]}" }])]);
  out.push(["jwks numeric kid", single(pt, {}, [okJwks([{ ...jwk, kid: 5 }])])]);
  out.push(["jwk alg RS512", single(pt, {}, [okJwks([{ ...jwk, alg: "RS512" }])])]);
  out.push(["jwk use enc", single(pt, {}, [okJwks([{ ...jwk, use: "enc" }])])]);
  out.push(["jwk kty EC", single(pt, {}, [okJwks([{ ...jwk, kty: "EC" }])])]);
  out.push(["jwk missing e", single(pt, {}, [okJwks([{ ...jwk, e: undefined }])])]);
  out.push(["jwk key_ops sign", single(pt, {}, [okJwks([{ ...jwk, key_ops: ["sign"] }])])]);
  out.push(["jwk no alg no use", single(pt, {}, [okJwks([{ kty: jwk.kty, n: jwk.n, e: jwk.e, kid: KID }])])]);
  out.push(["duplicate kid later wins good", single(pt, {}, [okJwks([rogueJwk, jwk])])]);
  out.push(["duplicate kid later wins rogue", single(pt, {}, [okJwks([jwk, rogueJwk])])]);
  out.push(["second key in set", single(pt, {}, [okJwks([{ ...rogueJwk, kid: "other" }, jwk])])]);

  // cache semantics (multi-step)
  const steps = (...xs: [number, string][]) => xs.map(([dt, token]) => ({ now: NOW_MS + dt, token }));
  const cfg = { projectId: PROJECT, jwksUrl: JWKS_URL };
  out.push(["cache max-age honored", { config: cfg, responses: [okJwks()], steps: steps([0, pt], [1000, t.premium_uid2!], [3_599_000, pt]) }]);
  out.push(["cache max-age expiry refetches", { config: cfg, responses: [okJwks(undefined, "max-age=10")], steps: steps([0, pt], [9_999, pt], [10_000, pt], [10_001, pt]) }]);
  out.push(["cache max-age zero", { config: cfg, responses: [okJwks(undefined, "max-age=0")], steps: steps([0, pt], [0, pt], [1, pt]) }]);
  out.push(["cache no header uses ttl", { config: { ...cfg, jwksTtlMs: 1000 }, responses: [okJwks(undefined, null)], steps: steps([0, pt], [999, pt], [1000, pt]) }]);
  out.push(["cache uppercase Max-Age ignored", { config: { ...cfg, jwksTtlMs: 5000 }, responses: [okJwks(undefined, "Max-Age=100000")], steps: steps([0, pt], [4999, pt], [5000, pt]) }]);
  out.push(["cache s-maxage then max-age", { config: cfg, responses: [okJwks(undefined, "public, s-maxage=5, max-age=20")], steps: steps([0, pt], [6000, pt], [20_000, pt]) }]);
  out.push(["cache max-age not a number", { config: { ...cfg, jwksTtlMs: 2000 }, responses: [okJwks(undefined, "max-age=abc")], steps: steps([0, pt], [1999, pt], [2000, pt]) }]);
  const rotated = mint({ premium: true }, { kid: "rotated", key: rogueKey });
  out.push(["unknown kid refetch floor", {
    config: cfg,
    responses: [okJwks(), okJwks([jwk, { ...rogueJwk, kid: "rotated" }])],
    steps: steps([0, pt], [10_000, rotated], [59_999, rotated], [60_000, rotated], [61_000, rotated], [62_000, pt]),
  }]);
  out.push(["unknown kid first ever", { config: cfg, responses: [okJwks()], steps: steps([0, t.unknown_kid!], [1, t.unknown_kid!], [60_000, t.unknown_kid!]) }]);
  out.push(["fetch failure not cached", { config: cfg, responses: [{ throw: "boom" }, okJwks()], steps: steps([0, pt], [1, pt], [2, pt]) }]);
  out.push(["http error not cached", { config: cfg, responses: [{ status: 503, body: "busy" }, okJwks()], steps: steps([0, pt], [1, pt]) }]);
  out.push(["claim refusal before fetch", { config: cfg, responses: [okJwks()], steps: steps([0, t.expired!], [0, t.wrong_aud!], [0, "x.y"], [0, pt]) }]);
  out.push(["ttl fallback default", { config: cfg, responses: [okJwks(undefined, null)], steps: steps([0, pt], [3_599_999, pt], [3_600_000, mint({ premium: true, exp: NOW_S + 7200 })]) }]);
  return out;
}

// ---------- authFromEnv ----------

const ENV_IAT = 1_600_000_000;
const ENV_EXP = 4_000_000_000;
function envToken(project: string, extra: Record<string, unknown>): string {
  return rawToken(JSON.stringify({ alg: "RS256", kid: KID, typ: "JWT" }), JSON.stringify({ ...basePayload(project, ENV_IAT, ENV_EXP), ...extra }));
}

interface EnvInput { env: Record<string, string>; token?: string; responses?: JwksResponse[] }

async function runAuthFromEnv(input: EnvInput) {
  const fetchUrls: string[] = [];
  const saved = globalThis.fetch;
  const responses = (input.responses ??= [okJwks()]); // recorded in the case so Rust replays the same replies
  globalThis.fetch = (async (url: unknown) => {
    fetchUrls.push(String(url));
    return respond(responses[Math.min(fetchUrls.length - 1, responses.length - 1)]!);
  }) as unknown as typeof fetch;
  try {
    let r: { auth?: RelayAuthGate; summary: string };
    try {
      r = authFromEnv(input.env);
    } catch (e) {
      return { error: true, message: (e as Error).message };
    }
    const out: Record<string, unknown> = {
      summary: r.summary,
      auth: r.auth
        ? {
            deadlineMs: r.auth.deadlineMs ?? null,
            maxRoomsPerUser: r.auth.maxRoomsPerUser ?? null,
            maxConnectsPerMinute: r.auth.maxConnectsPerMinute ?? null,
            reclaimGraceMs: r.auth.reclaimGraceMs ?? null,
          }
        : null,
    };
    if (r.auth && input.token !== undefined) {
      out.verdict = await r.auth.verify(input.token);
      out.fetchUrls = fetchUrls;
    }
    return out;
  } finally {
    globalThis.fetch = saved;
  }
}

function envInputs(): [string, EnvInput][] {
  const fb = { RELAY_AUTH: "firebase", RELAY_FIREBASE_PROJECT: "env-project" };
  const premium = envToken("env-project", { premium: true });
  const plain = envToken("env-project", { email: "Operator.Sample@Example.com" });
  return [
    ["empty env", { env: {} }],
    ["off", { env: { RELAY_AUTH: "off" } }],
    ["OFF padded", { env: { RELAY_AUTH: "  OFF \t" } }],
    ["blank mode", { env: { RELAY_AUTH: "   " } }],
    ["off ignores project", { env: { RELAY_AUTH: "off", RELAY_FIREBASE_PROJECT: "x" } }],
    ["unknown mode", { env: { RELAY_AUTH: "iap" } }],
    ["unknown mode lowercased in message", { env: { RELAY_AUTH: " OAuth2 " } }],
    ["unknown mode unicode", { env: { RELAY_AUTH: "FİREBASE" } }],
    ["nbsp padded firebase", { env: { RELAY_AUTH: "\u00a0firebase\u00a0", RELAY_FIREBASE_PROJECT: "p" } }],
    ["firebase no project", { env: { RELAY_AUTH: "firebase" } }],
    ["firebase blank project", { env: { RELAY_AUTH: "Firebase", RELAY_FIREBASE_PROJECT: "  " } }],
    ["firebase minimal", { env: fb }],
    ["ts test env", { env: { RELAY_AUTH: "Firebase", RELAY_FIREBASE_PROJECT: "lucid-agent", RELAY_ALLOWED_EMAILS: "Operator.Sample@Example.com, second@x.io,", RELAY_AUTH_DEADLINE_MS: "2500" } }],
    ["one allowlisted email", { env: { ...fb, RELAY_ALLOWED_EMAILS: " , a@b.c ,," } }],
    ["project trimmed", { env: { RELAY_AUTH: "firebase", RELAY_FIREBASE_PROJECT: "  spaced-project  " } }],
    ["quotas valid", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "1500", RELAY_MAX_ROOMS_PER_USER: "2", RELAY_MAX_CONNECTS_PER_MINUTE: "10", RELAY_RECLAIM_GRACE_MS: "0" } }],
    ["quotas zero and negative", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "0", RELAY_MAX_ROOMS_PER_USER: "0", RELAY_MAX_CONNECTS_PER_MINUTE: "-3", RELAY_RECLAIM_GRACE_MS: "-1" } }],
    ["quotas fractional", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "2.5", RELAY_MAX_ROOMS_PER_USER: "2.5", RELAY_MAX_CONNECTS_PER_MINUTE: "3.0", RELAY_RECLAIM_GRACE_MS: "0.5" } }],
    ["quotas garbage", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "soon", RELAY_MAX_ROOMS_PER_USER: "four", RELAY_MAX_CONNECTS_PER_MINUTE: "1_000", RELAY_RECLAIM_GRACE_MS: "later" } }],
    ["quotas empty strings", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "", RELAY_MAX_ROOMS_PER_USER: "", RELAY_MAX_CONNECTS_PER_MINUTE: "", RELAY_RECLAIM_GRACE_MS: "  " } }],
    ["quotas js number syntax", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: " 7 ", RELAY_MAX_ROOMS_PER_USER: "0x10", RELAY_MAX_CONNECTS_PER_MINUTE: "1e2", RELAY_RECLAIM_GRACE_MS: "+5" } }],
    ["quotas more js number syntax", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: ".5", RELAY_MAX_ROOMS_PER_USER: "0b11", RELAY_MAX_CONNECTS_PER_MINUTE: "0o7", RELAY_RECLAIM_GRACE_MS: "5." } }],
    ["quotas infinity", { env: { ...fb, RELAY_AUTH_DEADLINE_MS: "Infinity", RELAY_MAX_ROOMS_PER_USER: "Infinity", RELAY_MAX_CONNECTS_PER_MINUTE: "-Infinity", RELAY_RECLAIM_GRACE_MS: "Infinity" } }],
    ["verify premium default url", { env: fb, token: premium }],
    ["verify custom jwks url", { env: { ...fb, RELAY_JWKS_URL: "  https://mirror.local/jwks  " }, token: premium }],
    ["verify blank jwks url falls back", { env: { ...fb, RELAY_JWKS_URL: "   " }, token: premium }],
    ["verify allowlist from env", { env: { ...fb, RELAY_ALLOWED_EMAILS: "OPERATOR.sample@example.com" }, token: plain }],
    ["verify not allowlisted", { env: { ...fb, RELAY_ALLOWED_EMAILS: "someone@else.com" }, token: plain }],
    ["verify wrong project", { env: { ...fb, RELAY_FIREBASE_PROJECT: "other-project" }, token: premium }],
    ["verify jwks down", { env: fb, token: premium, responses: [{ throw: "offline" }] }],
    ["verify garbage no fetch", { env: fb, token: "garbage" }],
  ];
}

// ---------- pure functions ----------

function decodeInputs(): [string, string][] {
  const t = testTokens();
  const [ph, pp, ps] = t.premium!.split(".");
  const h = b64u(JSON.stringify({ alg: "RS256", kid: KID }));
  return [
    ["premium", t.premium!],
    ["forged", t.forged_swap!],
    ["a.b", "a.b"],
    ["empty", ""],
    ["dots", ".."],
    ["not jwt", "not-a-jwt"],
    ["four parts", `${t.premium!}.x`],
    ["header not json", `${b64u("nope")}.${pp}.${ps}`],
    ["header null", `${b64u("null")}.${pp}.${ps}`],
    ["payload number", `${h}.${b64u("12")}.sig`],
    ["empty signature", `${ph}.${pp}.`],
    ["padded parts", `${ph}=.${pp}.${ps}==`],
    ["junk chars skipped", `${ph!.slice(0, 4)}!${ph!.slice(4)}.${pp}.${ps!.slice(0, 3)}*${ps!.slice(3)}`],
    ["std base64 chars", `${h}.${Buffer.from(JSON.stringify({ k: "\u00ff\u00fe>?" })).toString("base64")}.${Buffer.from([0xfb, 0xff, 0xbf]).toString("base64")}`],
    ["equals stops decoding", `${h}.${b64u("{}")}=${b64u("junk")}.AQID`],
    ["unicode payload", `${h}.${b64u(JSON.stringify({ email: "Ünïcode@例え.jp", n: 1.25, arr: [null, true] }))}.AQID`],
    ["invalid utf8 payload", `${h}.${b64u(Buffer.concat([Buffer.from("{\"e\":\""), Buffer.from([0xc3, 0x28, 0xff]), Buffer.from("\"}")]))}.AQID`],
    ["duplicate keys", `${h}.${b64u("{\"a\":1,\"a\":2}")}.AQID`],
    ["whitespace json", `${b64u(" { \"alg\" : \"RS256\" } ")}.${b64u("\n{}\n")}.`],
    ["token with unicode chars", `${h}.${b64u("{}")}.é`],
  ];
}

function admissionInputs(): [string, Record<string, unknown>, string[]][] {
  const base = { sub: "u", email: "A@B.com", email_verified: true };
  return [
    ["no subject", { ...base, sub: "" }, []],
    ["missing subject", { email: "a@b.com", premium: true }, []],
    ["numeric subject", { ...base, sub: 7, premium: true }, []],
    ["premium", { ...base, premium: true }, []],
    ["admin", { ...base, admin: true }, []],
    ["allowlisted", base, ["a@b.com"]],
    ["allowlist is not normalized", base, ["A@B.com"]],
    ["nothing", base, []],
    ["premium string", { ...base, premium: "true" }, []],
    ["admin 1", { ...base, admin: 1 }, []],
    ["email missing with empty allow entry", { sub: "u" }, [""]],
    ["email number", { sub: "u", email: 5 }, ["5"]],
    ["unicode email", { sub: "ü", email: "ÄÖÜ@Straße.DE" }, ["äöü@straße.de"]],
    ["final sigma", { sub: "s", email: "ΟΔΟΣ@X.GR" }, ["οδος@x.gr"]],
    ["dotted capital I", { sub: "i", email: "İ@x.tr" }, []],
    ["premium false admin false allowlisted", { ...base, premium: false, admin: false }, ["a@b.com"]],
  ];
}

export async function cases(): Promise<unknown[]> {
  const tokens = testTokens();
  const fixture = { project: PROJECT, kid: KID, nowMs: NOW_MS, jwksUrl: JWKS_URL, jwks: { keys: [jwk] }, tokens };
  await Bun.write(new URL("../tests/fixtures/relay_auth_tokens.json", import.meta.url).pathname, JSON.stringify(fixture, null, 2) + "\n");

  const out: unknown[] = [];
  for (const [name, token] of decodeInputs()) {
    const j = decodeJwt(token);
    const output = j
      ? {
          header: j.header,
          payload: j.payload,
          signedInput: new TextDecoder().decode(j.signedInput),
          signatureHex: Buffer.from(j.signature).toString("hex"),
        }
      : null;
    out.push({ fn: "decodeJwt", name, input: token, output });
  }
  for (const [name, payload, allowed] of admissionInputs()) {
    out.push({ fn: "admissionDecision", name, input: { payload, allowed }, output: admissionDecision(payload, allowed) });
  }
  for (const [name, input] of verifyInputs()) out.push({ fn: "verify", name, input, output: await runVerify(input) });
  for (const [name, input] of envInputs()) out.push({ fn: "authFromEnv", name, input, output: await runAuthFromEnv(input) });
  return out;
}
