// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Made-up decisions signed with throwaway keys, for tests/lane_remote_policy.rs. Each case is verified here by
// desktop/controller/remote_policy.ts and there by its Rust port, and the two answers are compared.

import { createHash, generateKeyPairSync, sign, type KeyObject, type KeyPairKeyObjectResult } from "node:crypto";
import type * as RemotePolicy from "../../../../desktop/controller/remote_policy.ts";

type Fields = Record<string, unknown>;
interface Key { priv: KeyObject; der: Buffer; spki: string; id: string }
interface Opts {
  cert?: Fields; certBy?: Key; certToken?: string;
  delegation?: Fields; delegationBy?: Key;
  spoke?: Fields; spokeBy?: Key; spokeToken?: string | null; spokeDelegation?: Fields;
  decision?: Fields; decisionBy?: Key; decisionToken?: string;
  /** The key that signs the presence evidence of the decision; `presenceOf` changes the fields it signs. */
  presenceBy?: Key; presenceOf?: Fields;
  crl?: Fields; crlBy?: Key; crlToken?: string;
  root?: string; rootId?: string; held?: Fields; expected?: Fields;
}

const NOW = 1_900_000_000;
const DAY = 86_400;
const b64 = (b: Buffer): string => b.toString("base64url");
const sha = (s: string | Buffer): string => createHash("sha256").update(s).digest("hex");
const idOf = (der: Buffer): string => `n_${sha(der).slice(0, 32)}`;
const wrap = (pair: KeyPairKeyObjectResult): Key => {
  const der = pair.publicKey.export({ type: "spki", format: "der" }) as Buffer;
  return { priv: pair.privateKey, der, spki: b64(der), id: idOf(der) };
};
const ec = (): Key => wrap(generateKeyPairSync("ec", { namedCurve: "prime256v1" }));
const rsa = (bits: number): Key => wrap(generateKeyPairSync("rsa", { modulusLength: bits }));
const token = (payload: unknown, key: Key): string => {
  const body = Buffer.from(typeof payload === "string" ? payload : JSON.stringify(payload));
  return `${b64(body)}.${b64(sign("sha256", body, key.priv))}`;
};
const serial = (c: string): string => c.repeat(32);
const user = (email: string, more: Fields = {}): Fields => ({ id: `u_${sha(email).slice(0, 32)}`, email, ...more });

export function cases(ts: typeof RemotePolicy) {
  const root = ec(), hub = ec(), spokeKey = ec(), delegate = ec(), stranger = ec();
  const hello = rsa(2048), small = rsa(1024), enclave = ec(), password = ec();
  const presenceOf = (kind: string, k: Key): Fields => ({ kind, spki: k.spki });
  const digest = sha("the ask");

  const build = (o: Opts) => {
    const rootSpki = o.root ?? root.spki;
    const rootId = o.rootId ?? root.id;
    const delegationToken = (over: Fields): string => token({
      v: 1, typ: "lucid-delegation", root: rootId, serial: serial("d"), id: delegate.id, label: "team key",
      spki: delegate.spki, may: ["users"], limits: { maxDays: 30 }, iat: NOW - DAY, exp: NOW + 60 * DAY, ...over,
    }, o.delegationBy ?? root);
    const chain = o.delegation
      ? { issuer: delegate.id, delegation: delegationToken(o.delegation), user: user("pat@example.invalid") }
      : {};
    const cert = o.certToken ?? token({
      v: 1, typ: "lucid-node-cert", serial: serial("a"), root: rootId, node: hub.id, role: "hub", label: "hub one",
      spki: hub.spki, scopes: ["approve"], iat: NOW - 100, exp: NOW + DAY, ...chain, ...o.cert,
    }, o.certBy ?? (o.delegation ? delegate : root));
    const spokeChain = o.spokeDelegation
      ? { issuer: delegate.id, delegation: delegationToken({ may: ["spokes"], ...o.spokeDelegation }) }
      : {};
    const spokeCert = o.spokeToken !== undefined ? o.spokeToken : token({
      v: 1, typ: "lucid-node-cert", serial: serial("b"), root: rootId, node: spokeKey.id, role: "spoke",
      label: "lab-spoke", spki: spokeKey.spki, scopes: ["recall"], iat: NOW - 100, exp: NOW + DAY, ...spokeChain, ...o.spoke,
    }, o.spokeBy ?? (o.spokeDelegation ? delegate : root));
    const payload: Fields = {
      v: 1, typ: "lucid-approval", approver: hub.id, allow: true, lane: "lane-1", ask: "ask-1", digest,
      iat: NOW - 10, exp: NOW + 600, crl: 0, ...o.decision,
    };
    if (o.presenceBy) {
      const signed = ts.presenceChallenge({ ...payload, ...o.presenceOf });
      payload.presence = b64(sign("sha256", signed, o.presenceBy.priv));
    }
    const decision = o.decisionToken ?? token(payload, o.decisionBy ?? hub);
    const crl = o.crlToken ?? (o.crl
      ? token({ v: 1, typ: "lucid-crl", root: rootId, version: 1, serials: [], iat: NOW - 100, ...o.crl }, o.crlBy ?? root)
      : undefined);
    return {
      input: { decision, cert, ...(crl !== undefined ? { crl } : {}), ...(spokeCert !== null ? { spokeCert } : {}) },
      root: rootSpki,
      held: { version: 0, serials: [] as string[], ...o.held },
      expected: { lane: "lane-1", ask: "ask-1", digest, presence: false, spokeNode: spokeKey.id, ...o.expected },
      now: NOW,
    };
  };

  const offCurve = Buffer.from(root.der);
  offCurve[offCurve.length - 1]! ^= 1;
  const trailing = Buffer.concat([root.der, Buffer.from([0, 7])]);
  const limits = (more: Fields): Opts => ({ delegation: { limits: { maxDays: 30, ...more } } });
  const withUser = (u: unknown, more: Fields = {}): Opts => ({ delegation: {}, cert: { user: u }, ...more });
  const presenceCert = (p: unknown): Opts => ({ cert: { presence: p } });
  const withKey = (kind: string, k: Key, more: Opts = {}): Opts => ({ cert: { presence: presenceOf(kind, k) }, ...more });
  const cui = { classification: "cui" };

  const table: Record<string, Opts> = {
    allow: {},
    deny: { decision: { allow: false } },
    "label is cut": { cert: { label: "x".repeat(70) + "\u{1F600}" } },
    "label is no string": { cert: { label: 7 } },
    "root with bytes after the key": { root: b64(trailing), rootId: idOf(trailing) },
    "root is no key": { root: "not-a-key" },
    "root is off the curve": { root: b64(offCurve) },
    "root is RSA": { root: hello.spki },

    "newer CRL": { crl: {} },
    "newer CRL with nextUpdate": { crl: { nextUpdate: NOW + DAY } },
    "older CRL": { crl: { version: 1 }, held: { version: 2, serials: [serial("e")] }, decision: { crl: 2 } },
    "legacy CRL never replaces a dated one": { crl: { version: 9 }, held: { version: 1, nextUpdate: NOW + DAY }, decision: { crl: 1 } },
    "newer CRL kept on refusal": { crl: { serials: [serial("a")] } },
    "CRL of a stranger": { crl: {}, crlBy: stranger },
    "CRL of another type": { crl: { typ: "lucid-list" } },
    "CRL of another root": { crl: { root: stranger.id } },
    "CRL v2 format": { crl: { v: 2 } },
    "CRL without version": { crl: { version: undefined } },
    "CRL with a bad serial": { crl: { serials: ["zz"] } },
    "CRL with serials no list": { crl: { serials: "x" } },
    "CRL nextUpdate before iat": { crl: { nextUpdate: NOW - 200 } },
    "CRL nextUpdate without iat": { crl: { nextUpdate: NOW, iat: undefined } },
    "CRL nextUpdate null": { crl: { nextUpdate: null } },
    "CRL junk": { crlToken: "abc" },
    "CRL empty": { crlToken: "" },
    "CRL a list": { crlToken: token("[1]", root) },
    "stale held list": { held: { version: 1, nextUpdate: NOW - 3 * DAY - 1 }, decision: { crl: 1 } },
    "stale new list is kept": { crl: { nextUpdate: NOW - 4 * DAY, iat: NOW - 5 * DAY } },
    "list inside its grace": { held: { version: 1, nextUpdate: NOW - 3 * DAY }, decision: { crl: 1 } },

    "cert of a stranger": { certBy: stranger },
    "cert junk": { certToken: "junk" },
    "cert too long": { certToken: `${"a".repeat(8192)}.b` },
    "cert with three parts": { certToken: "a.b.c" },
    "cert of version 2": { cert: { v: 2 } },
    "cert of another type": { cert: { typ: "lucid-cert" } },
    "cert of another root": { cert: { root: stranger.id } },
    "cert role spoke": { cert: { role: "spoke" } },
    "cert without approve": { cert: { scopes: ["recall"] } },
    "cert scopes no list": { cert: { scopes: "approve" } },
    "cert scopes with other things": { cert: { scopes: [1, "approve", "root"] } },
    "cert expired": { cert: { exp: NOW } },
    "cert from the future": { cert: { iat: NOW + 121 } },
    "cert inside the skew": { cert: { iat: NOW + 120 } },
    "cert exp is a fraction": { cert: { exp: NOW + 0.5 } },
    "cert iat negative": { cert: { iat: -1 } },
    "cert revoked": { held: { serials: [serial("a")] } },
    "cert without serial": { cert: { serial: undefined } },
    "cert node of another key": { cert: { node: stranger.id } },
    "cert key of another kind": { cert: { spki: hello.spki } },
    "cert without node": { cert: { node: undefined } },

    "pairing without spoke": { expected: { spokeNode: undefined } },
    "no spoke cert": { spokeToken: null },
    "spoke cert junk": { spokeToken: "junk" },
    "spoke of another node": { expected: { spokeNode: stranger.id } },
    "spoke of a stranger": { spokeBy: stranger },
    "spoke revoked": { held: { serials: [serial("b")] } },
    "spoke expired": { spoke: { exp: NOW } },
    "spoke is a hub": { spoke: { role: "hub" } },
    "spoke with a user": { spoke: { user: user("pat@example.invalid") } },
    "spoke with presence": { spoke: { presence: null } },
    "spoke with another key": { spoke: { extra: 1 } },
    "spoke issuer without delegation": { spoke: { issuer: delegate.id } },
    "spoke classification unknown": { spoke: { classification: "secret" } },
    "spoke classification no string": { spoke: { classification: null } },
    "spoke region bad": { spoke: { region: "Bad" } },
    "spoke node not its key": { spoke: { spki: stranger.spki } },
    "spoke shareable": { spoke: { classification: "shareable", region: "eu-1" } },
    "delegated spoke": { spokeDelegation: {} },
    "delegated spoke by enroll": { spokeDelegation: { may: ["enroll"], limits: { maxDays: 30, roles: ["spoke"] } } },
    "delegated spoke without power": { spokeDelegation: { may: ["users"] } },
    "delegated spoke wrong role": { spokeDelegation: { limits: { maxDays: 30, roles: ["hub"] } } },
    "delegated spoke wrong scope": { spokeDelegation: { limits: { maxDays: 30, scopes: ["drive"] } } },
    "delegated spoke too long": { spokeDelegation: { limits: { maxDays: 1 } }, spoke: { exp: NOW + 2 * DAY } },
    "delegated spoke before its delegation": { spokeDelegation: { iat: NOW } , spoke: { iat: NOW - 500 } },
    "delegated spoke after its delegation": { spokeDelegation: { exp: NOW + 100 } },
    "delegated spoke outside prefix": { spokeDelegation: { limits: { maxDays: 30, labelPrefix: "team-" } } },
    "delegated spoke of revoked delegation": { spokeDelegation: {}, held: { serials: [serial("d")] } },

    "cui spoke, cleared user": { spoke: cui, cert: { user: user("pat@example.invalid", { clearances: ["cui"] }) } },
    "cui spoke, uncleared user": { spoke: cui, cert: { user: user("pat@example.invalid") } },
    "private spoke, other clearance": { spoke: { classification: "private" }, cert: { user: user("pat@example.invalid", { clearances: ["cui"] }) } },
    "cui spoke, no user": { spoke: cui },
    "cui spoke, malformed user": { spoke: cui, cert: { user: { id: "u_1", email: "pat@example.invalid", clearances: ["cui"] } } },

    "decision of a stranger": { decisionBy: stranger },
    "decision of another type": { decision: { typ: "lucid-denial" } },
    "decision of version 2": { decision: { v: 2 } },
    "decision junk": { decisionToken: "a.b" },
    "decision no JSON": { decisionToken: token("{", hub) },
    "decision after a BOM": { decisionToken: token("\uFEFF{}", hub) },
    "decision names another approver": { decision: { approver: stranger.id } },
    "decision allow no boolean": { decision: { allow: "yes" } },
    "another lane": { decision: { lane: "lane-2" } },
    "another ask": { decision: { ask: "ask-2" } },
    "another digest": { decision: { digest: sha("other") } },
    "lane no string": { decision: { lane: 1 } },
    "decision expired": { decision: { exp: NOW } },
    "decision from the future": { decision: { iat: NOW + 121, exp: NOW + 600 } },
    "decision lasts too long": { decision: { iat: NOW - 10, exp: NOW - 10 + DAY + 1 } },
    "decision lasts a day": { decision: { iat: NOW - 10, exp: NOW - 10 + DAY } },
    "decision without iat": { decision: { iat: undefined } },
    "saw a newer CRL": { decision: { crl: 5 } },
    "saw no CRL": { decision: { crl: undefined } },
    "saw CRL null": { decision: { crl: null } },
    "saw CRL a text": { decision: { crl: "x" } },
    "saw CRL a list": { decision: { crl: [1, null, [2.5, true]] } },
    "saw CRL an object": { decision: { crl: {} } },
    "saw CRL a fraction": { decision: { crl: 1.5e-7 } },
    "saw CRL huge": { decision: { crl: 1e21 } },

    "windows hello": withKey("windows-hello", hello, { presenceBy: hello, expected: { presence: true } }),
    "secure enclave": withKey("macos-secure-enclave", enclave, { presenceBy: enclave, expected: { presence: true } }),
    "password": withKey("password", password, { presenceBy: password, expected: { presence: true } }),
    "evidence without requirement": withKey("password", password, { presenceBy: password }),
    "deny needs no evidence": { expected: { presence: true }, decision: { allow: false } },
    "deny with wrong evidence": withKey("password", password, { presenceBy: stranger, decision: { allow: false } }),
    "presence kind unknown": presenceCert({ kind: "pin", spki: password.spki }),
    "presence with another key": presenceCert({ kind: "password", spki: password.spki, more: 1 }),
    "presence without spki": presenceCert({ kind: "password" }),
    "presence no object": presenceCert("password"),
    "presence null": presenceCert(null),
    "presence key junk": presenceCert({ kind: "password", spki: "a".repeat(64) }),
    "windows hello with a curve key": presenceCert(presenceOf("windows-hello", password)),
    "windows hello with a short key": presenceCert(presenceOf("windows-hello", small)),
    "password with an RSA key": presenceCert(presenceOf("password", hello)),
    "evidence without a key": { presenceBy: password },
    "evidence of another key": withKey("password", password, { presenceBy: stranger }),
    "evidence of another decision": withKey("password", password, { presenceBy: password, presenceOf: { ask: "ask-9" } }),
    "hello evidence of another decision": withKey("windows-hello", hello, { presenceBy: hello, presenceOf: { ask: "ask-9" } }),
    "evidence no text": withKey("password", password, { decision: { presence: 5 } }),
    "evidence too short": withKey("password", password, { decision: { presence: "abc" } }),
    "required, none carried": withKey("password", password, { expected: { presence: true } }),
    "required, no key": { expected: { presence: true } },

    "delegated": { delegation: {} },
    "delegated within every limit": {
      delegation: { limits: { maxDays: 30, roles: ["hub", "spoke"], scopes: ["approve"], labelPrefix: "lab-", emailDomains: ["example.invalid"], users: ["pat@example.invalid"], regions: ["eu"], classifications: ["cui"] } },
      cert: { label: "lab-hub", user: user("pat@example.invalid", { name: "Pat", clearances: ["cui"] }) },
      spoke: { region: "eu", classification: "cui" },
    },
    "delegation of a stranger": { delegation: {}, delegationBy: stranger },
    "delegation extra key": { delegation: { more: 1 } },
    "delegation missing key": { delegation: { label: undefined } },
    "delegation of another type": { delegation: { typ: "lucid-grant" } },
    "delegation of another root": { delegation: { root: stranger.id } },
    "delegation bad serial": { delegation: { serial: "1" } },
    "delegation bad label": { delegation: { label: "" } },
    "delegation too long": { delegation: { exp: NOW + 100 * DAY } },
    "delegation ends before it starts": { delegation: { exp: NOW - 2 * DAY } },
    "limits no object": { delegation: { limits: [] } },
    "limits without maxDays": { delegation: { limits: {} } },
    "limits unknown key": limits({ hosts: ["a"] }),
    "maxDays zero": limits({ maxDays: 0 }),
    "maxDays too long": limits({ maxDays: 31 }),
    "maxDays a fraction": limits({ maxDays: 1.5 }),
    "roles empty": limits({ roles: [] }),
    "roles unknown": limits({ roles: ["admin"] }),
    "scopes repeated": limits({ scopes: ["approve", "approve"] }),
    "domain without dot": limits({ emailDomains: ["localhost"] }),
    "domain with a hyphen end": limits({ emailDomains: ["a-.invalid"] }),
    "users upper case": limits({ users: ["Pat@example.invalid"] }),
    "regions too many": limits({ regions: Array.from({ length: 33 }, (_, i) => `r${i}`) }),
    "classifications unknown": limits({ classifications: [1] }),
    "prefix empty": limits({ labelPrefix: "" }),
    "prefix too long": limits({ labelPrefix: "p".repeat(33) }),
    "may empty": { delegation: { may: [] } },
    "may unknown": { delegation: { may: ["all"] } },
    "enroll with users": { delegation: { may: ["enroll", "users"] } },
    "enroll with scopes": { delegation: { may: ["enroll"], limits: { maxDays: 1, scopes: ["recall"] } } },
    "enroll with hub role": { delegation: { may: ["enroll"], limits: { maxDays: 1, roles: ["hub"] } } },
    "delegation expired": { delegation: { exp: NOW, iat: NOW - DAY } },
    "delegation from the future": { delegation: { iat: NOW + 121 } },
    "delegation revoked": { delegation: {}, held: { serials: [serial("d")] } },
    "delegation id of another key": { delegation: { id: stranger.id } },
    "delegation key is none": { delegation: { spki: "none" } },
    "cert not by its delegation": { delegation: {}, certBy: stranger },
    "cert names another issuer": { delegation: {}, cert: { issuer: stranger.id } },
    "issuer no string": { delegation: {}, cert: { issuer: 1 } },
    "delegated cert extra key": { delegation: {}, cert: { more: 1 } },
    "delegated cert classified": { delegation: {}, cert: { classification: "cui" } },
    "delegated cert bad scope": { delegation: {}, cert: { scopes: ["approve", "root"] } },
    "delegated cert bad label": { delegation: {}, cert: { label: "\n" } },
    "delegated cert of role spoke": { delegation: {}, cert: { role: "spoke" } },
    "no users power": { delegation: { may: ["spokes"] } },
    "no hub role": limits({ roles: ["spoke"] }),
    "scope outside": { ...limits({ scopes: ["recall"] }), cert: { scopes: ["approve", "drive"] } },
    "cert longer than maxDays": { ...limits({ maxDays: 1 }), cert: { exp: NOW + 2 * DAY } },
    "cert before its delegation": { delegation: { iat: NOW }, cert: { iat: NOW - 121 } },
    "cert after its delegation": { delegation: { exp: NOW + 100 } },
    "label outside prefix": limits({ labelPrefix: "team-" }),
    "no user named": withUser(undefined),
    "user a list": withUser([]),
    "user extra key": withUser({ ...user("pat@example.invalid"), role: "x" }),
    "user email upper": withUser(user("Pat@example.invalid")),
    "user id wrong": withUser({ id: "u_0", email: "pat@example.invalid" }),
    "user name empty": withUser(user("pat@example.invalid", { name: "" })),
    "user clearances repeated": withUser(user("pat@example.invalid", { clearances: ["cui", "cui"] })),
    "domain outside": limits({ emailDomains: ["other.invalid"] }),
    "user outside": limits({ users: ["sam@example.invalid"] }),
    "clearance outside": { ...limits({ classifications: ["shareable"] }), cert: { user: user("pat@example.invalid", { clearances: ["cui", "private"] }) }, spoke: { classification: "shareable" } },
    "spoke outside prefix": { ...limits({ labelPrefix: "hub " }) },
    "spoke outside region": limits({ regions: ["eu"] }),
    "spoke without classification": limits({ classifications: ["shareable"] }),
    "delegated without spoke cert": { delegation: {}, spokeToken: null },
    "delegated without spoke node": { delegation: {}, expected: { spokeNode: undefined } },
  };

  return Object.entries(table).map(([name, o]) => {
    const c = build(o);
    return { name, ...c, result: ts.verifyRemoteDecision(c.input, c.root, c.held, c.expected, c.now) };
  });
}
