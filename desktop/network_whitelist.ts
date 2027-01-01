// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/network_whitelist.ts
//
// P-NETWL.1 (ADR-0106): a user-authored network WHITELIST that sits on top of the per-website egress gate
// (P-EGRESS.1, egress_policy.ts). Where egress_policy remembers ad-hoc "always allow this host" choices,
// this is the deliberate, structured allow-list the user (or an admin, later) curates:
//
//   - separate INTERNAL (intranet) and EXTERNAL (internet) zones,
//   - TLD-level (`*.com`) and sub-level exact (`api.example.com`) domain patterns,
//   - optional IP / CIDR ranges (`10.0.0.0/8`, `192.168.1.5`),
//   - a per-entry TRUST SCOPE (`always` | `project` | `loop`) mirroring how tool-call approvals scope,
//   - an optional per-loop CALL BUDGET, and
//   - an optional AUTH reference (JWT/OAuth/SAML/PEM/API-key/basic) whose SECRET lives OS-encrypted in the
//     credential vault (cred_vault.ts) - this entry only ever holds an opaque `vaultRef`, never the secret.
//
// This file is PURE + self-contained (matching + verdict + a thin JSON persistence). It imports nothing
// from egress_policy so egress_policy can import IT with no cycle. It runs in the Bun backend (dev.ts /
// acp_backend.ts) alongside egress_policy; the SECRET side (cred_vault.ts) lives in the Electron main.
//
// FAIL-CLOSED is the invariant: this layer can only ever GRANT an auto-allow. Any malformed entry, parse
// error, or unmatched target yields "no whitelist match", and the call falls through to the normal egress
// prompt. No path here can turn a would-be prompt into a block being skipped for the wrong reason.
//
// SCOPE ENFORCEMENT (P-NETWL.3): `whitelistMatch` now honors ALL scopes given a context - `always` grants
// everywhere; `project` grants only when `ctx.project` equals the entry's workspace; `loop` grants only when
// `ctx.loop` is true (inside a goal loop). The per-entry `callBudget` is a per-loop cap the loop RUNNER
// enforces (it needs mutable per-loop counters), not this pure matcher - see acp_backend.ts.

import { chmodSync, copyFileSync, lstatSync, mkdirSync, readFileSync, readlinkSync, realpathSync } from "node:fs";
import { homedir } from "node:os";
import { basename, dirname, isAbsolute, join } from "node:path";
import { errCode, writeAtomic } from "./atomic_file.ts";
import { withFileLock } from "./engine_vault.ts";
import type { ManagedEgressPolicy } from "./managed_config.ts";

export const WHITELIST_FILE = join(homedir(), ".omp", "lucid-whitelist.json");

/** Bump only via a migration-aware load (never edit an entry shape in place). */
export const WHITELIST_SCHEMA_VERSION = 1;

/** Trust scopes are a CLOSED set. Only `always` is enforced in P-NETWL.1. */
export const TRUST_SCOPES = ["always", "project", "loop"] as const;
export type TrustScope = (typeof TRUST_SCOPES)[number];

/** The auth kinds a whitelisted endpoint may require. The secret itself never lives here. */
export const AUTH_KINDS = ["jwt", "oauth", "saml", "pem", "apikey", "basic"] as const;
export type AuthKind = (typeof AUTH_KINDS)[number];

/** intranet vs internet - the user keeps these as separate lists in the UI. */
export const NET_ZONES = ["internal", "external"] as const;
export type NetZone = (typeof NET_ZONES)[number];

export type EntryKind = "domain" | "ip";

/** A reference to a secret in the OS-encrypted credential vault (cred_vault.ts). Non-secret metadata only. */
export interface AuthRef {
  kind: AuthKind;
  vaultRef: string;      // opaque id into the encrypted vault; NEVER the secret bytes
  username?: string;     // non-secret: basic-auth user, or an API-key label
  header?: string;       // non-secret: header name for apikey (e.g. "X-API-Key")
  note?: string;
}

export interface WhitelistEntry {
  id: string;                  // stable id (minted once, never regenerated)
  kind: EntryKind;             // "domain" (pattern) | "ip" (single IP or CIDR)
  pattern: string;             // normalized domain pattern, or an IP / CIDR string
  zone: NetZone;               // internal (intranet) | external (internet)
  scope: TrustScope;           // always | project | loop  (only "always" enforced in .1)
  project?: string | null;     // workspace path this applies to when scope === "project"
  callBudget?: number | null;  // max calls to this host per loop (enforced by the loop, P-NETWL.3)
  auth?: AuthRef | null;
  addedAt?: number;
}

/** P-NETWL.5 (ADR-0108): the egress POSTURE - the two pre-checked toggles that decide whether the curated
 *  whitelist actually gates. `allowAll` (default true) = "allow all websites + local LAN" (permissive personal
 *  default; the whitelist enforces only when this is OFF). `allowWebSearch` (default true) = let the agent use
 *  omp's default web-search providers without prompting. An enterprise managed policy can clamp allowAll off. */
export interface EgressPosture {
  allowAll: boolean;
  allowWebSearch: boolean;
}
export const DEFAULT_POSTURE: EgressPosture = { allowAll: true, allowWebSearch: true };

export interface WhitelistStore {
  version: number;
  entries: WhitelistEntry[];
  posture: EgressPosture;
  /** The file is present but could not be read: every host asks. Set on load and kept by the store edits, so the
   *  next save keeps a copy of the old text; never written to the file. */
  unreadable?: boolean;
}

/** Context for a verdict (the current project / whether we're inside a goal loop). Reserved for the
 *  `project` / `loop` scopes that P-NETWL.2/.3 will enforce; unused by the `always`-only path today. */
export interface WhitelistContext {
  project?: string | null;
  loop?: boolean;
}

export const emptyStore = (): WhitelistStore => ({ version: WHITELIST_SCHEMA_VERSION, entries: [], posture: { ...DEFAULT_POSTURE } });

// ── host / ip primitives (the one host function: egress_policy.ts, the proxy and the list checks use it) ──

/** An authority (user info, host and port) longer than this has no host. */
export const MAX_AUTHORITY = 1024;

/** P-POLICY.4 (ADR-0843): the host of a web target, or null when it has none (such a target always asks).
 *  The URL parser decides: the target as given, or with `https://` in front when it has no scheme. The host
 *  comes back lowercased, without port, user info, brackets or trailing dots; IPv4 numbers become dotted
 *  quads. Only http, https, ws and wss targets have a host; a local path or a target with a backslash (clients
 *  read that one differently) has none. The input can come from a contained process: every step is linear. */
export function normalizeHost(target: string): string | null {
  const t = (target ?? "").replace(/[\t\n\r]/g, "").trim(); // the parser drops tabs and line breaks too
  if (!t || /^[~/]/.test(t) || t.includes("\\")) return null;
  const head = t.split(/[/?#]/, 1)[0]!;
  const authority = t.replace(/^[a-z][a-z0-9+.-]*:\/+/i, "").split(/[/?#]/, 1)[0]!;
  if (Math.max(head.length, authority.length) > MAX_AUTHORITY) return null;
  if (/^[0-9a-f.]*:[0-9a-f.]*:[0-9a-f:.]*$/i.test(t)) return parsedHost(`https://[${t}]`); // bare IPv6
  // `localhost:3000` and `example.com:8443` are a host and a port; any other `name:` is a scheme.
  const colon = head.indexOf(":");
  const name = head.slice(0, colon);
  const bare = colon < 0 || head.startsWith("[") || ((name.includes(".") || name.toLowerCase() === "localhost") && /^\d*$/.test(head.slice(colon + 1)));
  if (bare) return parsedHost(`https://${t}`);
  return /^[a-z][a-z0-9+.-]*:/i.test(t) ? parsedHost(t) : null;
}

function parsedHost(url: string): string | null {
  try {
    const u = new URL(url);
    if (!/^(?:https?|wss?):$/.test(u.protocol)) return null;
    const h = u.hostname.replace(/^\[|\]$/g, "");
    let end = h.length;
    while (h[end - 1] === ".") end--;
    if (!end) return null;
    return end === h.length ? h : parsedHost(`https://${h.slice(0, end)}`); // a number left without its dots is an address
  } catch { return null; }
}

/** The IPv4 address a host stands for: itself, or the one inside ::ffff:0:0/96 or 64:ff9b::/96 (NAT64); else null. */
export function ipv4Of(host: string): string | null {
  if (isIpv4(host)) return host;
  const g = ipv6Groups(host);
  if (!g) return null;
  const mapped = g[5] === 0xffff && g.slice(0, 5).every((x) => x === 0);
  const nat64 = g[0] === 0x64 && g[1] === 0xff9b && g.slice(2, 6).every((x) => x === 0);
  return mapped || nat64 ? [g[6]! >> 8, g[6]! & 255, g[7]! >> 8, g[7]! & 255].join(".") : null;
}

/** The eight groups of an IPv6 host as normalizeHost spells it; null for any other host. */
export function ipv6Groups(host: string): number[] | null {
  if (!host.includes(":")) return null;
  const [left = "", right = ""] = host.split("::");
  const l = left ? left.split(":") : [];
  const r = right ? right.split(":") : [];
  return [...l, ...Array<string>(Math.max(0, 8 - l.length - r.length)).fill("0"), ...r].map((x) => parseInt(x, 16));
}

// Addresses and names that serve a cloud machine's own credentials, as the vendors document them.
const METADATA_HOSTS = new Set([
  "169.254.169.254", "fd00:ec2::254", // AWS EC2; the IPv4 address also Google, Azure and Oracle
  "169.254.170.2", "169.254.170.23", "fd00:ec2::23", // AWS ECS tasks, EKS pods
  "metadata.google.internal", "metadata.goog", "fd20:ce::254", // Google
  "fd00:c1::a9fe:a9fe", // Oracle
  "100.100.100.200", // Alibaba
]);

/** A cloud metadata service: only an exact entry of the user allows it. */
export function isMetadataHost(host: string): boolean {
  return METADATA_HOSTS.has(ipv4Of(host) ?? host);
}

/** True for a dotted-quad IPv4 literal (each octet 0-255). */
export function isIpv4(host: string): boolean {
  return ipv4ToInt(host) !== null;
}

/** IPv4 string → uint32, or null if not a valid dotted quad. */
export function ipv4ToInt(ip: string): number | null {
  const parts = ip.trim().split(".");
  if (parts.length !== 4) return null;
  let n = 0;
  for (const p of parts) {
    if (!/^\d{1,3}$/.test(p)) return null;
    const v = Number(p);
    if (v > 255) return null;
    n = n * 256 + v;
  }
  return n >>> 0;
}

/** Is `host` a single IP, or inside an IPv4 CIDR (`10.0.0.0/8`)? An IPv6 host that carries an IPv4 address
 *  counts as that address. Pure; CIDR blocks are IPv4-only. */
export function matchIp(pattern: string, host: string): boolean {
  const v4 = ipv4Of(host);
  const p = pattern.trim();
  const slash = p.indexOf("/");
  if (slash < 0) {
    const one = normalizeHost(p);
    if (!one) return false;
    return v4 ? ipv4Of(one) === v4 : host.includes(":") && one === host;
  }
  const hostInt = v4 ? ipv4ToInt(v4) : null;
  const base = ipv4ToInt(p.slice(0, slash));
  const bits = p.slice(slash + 1);
  if (hostInt === null || base === null || !/^\d{1,2}$/.test(bits) || Number(bits) > 32) return false;
  if (Number(bits) === 0) return true; // /0 = everything
  const mask = (0xffffffff << (32 - Number(bits))) >>> 0;
  return (base & mask) === (hostInt & mask);
}

/** One entry of a host list: a host (`sub`: written `*.name`, so it covers subdomains) or an IPv4 CIDR block. */
export interface HostEntry { host: string; sub: boolean; cidr?: string }

/** Read a host-list entry with the host function: a leading `*.` or `.`, a port and a scheme are accepted.
 *  Null when it cannot be read. Pure. */
export function parseHostEntry(raw: unknown): HostEntry | null {
  if (typeof raw !== "string") return null;
  const text = raw.trim();
  const sub = text.startsWith("*.");
  const t = text.replace(/^\*?\./, "");
  if (!t || /^[~\\/]/.test(t)) return null;
  const hasScheme = /^[a-z][a-z0-9+.-]*:\/\//i.test(t);
  const slash = t.indexOf("/");
  if (!hasScheme && slash > 0) {
    const base = normalizeHost(t.slice(0, slash));
    if (base && (isIpv4(base) || base.includes(":"))) { // an address with a slash is a block, not a path
      return !sub && matchIp(t, base) ? { host: "", sub: false, cidr: t } : null;
    }
  }
  const host = normalizeHost(t) ?? (hasScheme ? null : normalizeHost(`https://${t}`)); // `build01:443`
  if (!host || !(host.includes(":") || /^[a-z0-9_-]+(?:\.[a-z0-9_-]+)*$/.test(host))) return null;
  return { host, sub };
}

/** Does the entry cover this (normalized) host? `subdomains` is for the deny and always-ask lists, where
 *  every entry covers its subdomains. Pure. */
export function entryCovers(e: HostEntry, host: string, subdomains: boolean): boolean {
  if (e.cidr) return matchIp(e.cidr, host);
  if (host === e.host) return true;
  const v4 = ipv4Of(host);
  if (v4 !== null && v4 === ipv4Of(e.host)) return true;
  return (e.sub || subdomains) && host.endsWith(`.${e.host}`);
}

/** May this allow entry open this host? A metadata host needs an entry for exactly that host. Pure. */
export function entryAllows(e: HostEntry, host: string): boolean {
  return entryCovers(e, host, false) && !(isMetadataHost(host) && (e.sub || e.cidr));
}

/** Does `host` match a domain pattern? `*.example.com` matches example.com and any subdomain; an exact
 *  pattern matches only itself. Case-insensitive; a leading dot is tolerated. */
export function matchDomain(pattern: string, host: string): boolean {
  const e = parseHostEntry(pattern);
  return !!e && !e.cidr && entryAllows(e, host);
}

/** A managed host list, read whole: blank entries are skipped; null when the list or any entry cannot be read. */
function managedList(list: unknown): HostEntry[] | null {
  if (list == null) return [];
  if (!Array.isArray(list)) return null;
  const out: HostEntry[] = [];
  for (const raw of list) {
    if (typeof raw === "string" && !raw.trim()) continue;
    const e = parseHostEntry(raw);
    if (!e) return null;
    out.push(e);
  }
  return out;
}

/** True when the managed allow or deny list cannot be read: a policy like that makes every host ask. */
export function managedListsUnreadable(managed: ManagedEgressPolicy | null | undefined): boolean {
  return !managedList(managed?.deniedHosts) || !managedList(managed?.allowedHosts);
}

/** The one check of a target against the managed host lists (websites, plugin downloads, image edits). Null
 *  when they do not stand in the way. A denied entry covers its subdomains; an allowed entry is exact unless
 *  written `*.name`. Pure. */
export function managedHostProblem(managed: Pick<ManagedEgressPolicy, "allowedHosts" | "deniedHosts"> | null | undefined, target: string): "unreadable" | "denied" | "not-listed" | null {
  const denied = managedList(managed?.deniedHosts);
  const allowed = managedList(managed?.allowedHosts);
  if (!denied || !allowed) return "unreadable";
  if (!denied.length && !allowed.length) return null;
  const host = normalizeHost(target);
  if (!host) return "not-listed";
  if (denied.some((e) => entryCovers(e, host, true))) return "denied";
  return allowed.length && !allowed.some((e) => entryCovers(e, host, false)) ? "not-listed" : null;
}

// ── verdict (the load-bearing, fail-closed grant) ───────────────────────────────────────────────────

/** Normalize a project / workspace path for comparison: trim trailing separators, case-insensitive (the
 *  primary Windows host treats paths case-insensitively). Pure. */
export function normProject(p: string): string {
  return p.trim().replace(/[\\/]+$/, "").toLowerCase();
}

/** Pure: does the whitelist AUTO-ALLOW this target, and via which entry? Returns the matching entry or null.
 *  Honors the trust scope against the context (P-NETWL.3): `always` everywhere; `project` only when
 *  `ctx.project` equals the entry's workspace; `loop` only when `ctx.loop` is true. Fail-closed: a malformed
 *  entry, or one whose scope isn't satisfied, is skipped - never granted. */
export function whitelistMatch(store: WhitelistStore | null | undefined, target: string, ctx: WhitelistContext = {}): WhitelistEntry | null {
  const host = normalizeHost(target);
  if (!host) return null;
  const entries = store?.entries;
  if (!Array.isArray(entries)) return null;
  const proj = ctx.project ? normProject(ctx.project) : null;
  for (const e of entries) {
    try {
      if (!e || typeof e !== "object" || typeof e.pattern !== "string") continue;
      // scope gate — the entry only participates if its scope is satisfied by the context.
      if (e.scope === "project") { if (!proj || !e.project || normProject(e.project) !== proj) continue; }
      else if (e.scope === "loop") { if (!ctx.loop) continue; }
      // else "always": no scope constraint.
      if (e.kind !== "ip" ? matchDomain(e.pattern, host) : matchIp(e.pattern, host) && !(isMetadataHost(host) && e.pattern.includes("/"))) return e;
    } catch { /* fail-closed: a bad entry never grants access */ }
  }
  return null;
}

/** Thin verdict wrapper. */
export function whitelistVerdict(store: WhitelistStore | null | undefined, target: string, ctx: WhitelistContext = {}): "allow" | "none" {
  return whitelistMatch(store, target, ctx) ? "allow" : "none";
}

/** Per-loop call-budget check (P-NETWL.3): given how many times a host has ALREADY been auto-allowed this
 *  loop and the entry's `callBudget`, may THIS call still auto-allow? A null/undefined budget = unlimited.
 *  Pure; the loop runner owns the per-host counter (see acp_backend.ts loopHostCalls). */
export function withinCallBudget(used: number, budget: number | null | undefined): boolean {
  if (budget == null) return true;
  return used < budget;
}

// ── pure store edits ─────────────────────────────────────────────────────────────────────────────────

/** Coerce arbitrary parsed JSON into a valid store, dropping any entry that can't be validated. A dropped
 *  entry means "not whitelisted" (fail-closed) - never a silent widening. */
export function sanitizeStore(raw: unknown): WhitelistStore {
  const r = (raw ?? {}) as { entries?: unknown; posture?: unknown };
  const out: WhitelistEntry[] = [];
  if (Array.isArray(r.entries)) {
    for (const e of r.entries) {
      const v = sanitizeEntry(e);
      if (v) out.push(v);
    }
  }
  return { version: WHITELIST_SCHEMA_VERSION, entries: out, posture: sanitizePosture(r.posture) };
}

/** Coerce a posture; a missing/partial posture defaults to the permissive personal default (both ON) - which
 *  is exactly the "pre-checked" behavior an existing (posture-less) config should get on upgrade. */
export function sanitizePosture(raw: unknown): EgressPosture {
  const o = (raw ?? {}) as Record<string, unknown>;
  return {
    allowAll: typeof o.allowAll === "boolean" ? o.allowAll : DEFAULT_POSTURE.allowAll,
    allowWebSearch: typeof o.allowWebSearch === "boolean" ? o.allowWebSearch : DEFAULT_POSTURE.allowWebSearch,
  };
}

/** Pure: set the posture, preserving entries. */
export function setPosture(store: WhitelistStore, posture: Partial<EgressPosture>): WhitelistStore {
  return edited(store, [...(store.entries ?? [])], { ...store.posture, ...posture });
}

/** The store after an edit. The `unreadable` mark stays for the save. */
function edited(store: WhitelistStore, entries: WhitelistEntry[], posture: unknown = store.posture): WhitelistStore {
  return { version: WHITELIST_SCHEMA_VERSION, entries, posture: sanitizePosture(posture), ...(store.unreadable && { unreadable: true }) };
}

function sanitizeEntry(e: unknown): WhitelistEntry | null {
  if (!e || typeof e !== "object") return null;
  const o = e as Record<string, unknown>;
  const id = typeof o.id === "string" && o.id ? o.id : null;
  const pattern = typeof o.pattern === "string" ? o.pattern.trim() : "";
  const kind: EntryKind = o.kind === "ip" ? "ip" : "domain";
  const zone: NetZone = o.zone === "internal" ? "internal" : "external";
  const scope: TrustScope = (TRUST_SCOPES as readonly string[]).includes(o.scope as string) ? (o.scope as TrustScope) : "always";
  if (!id || !pattern) return null;
  const entry: WhitelistEntry = { id, kind, pattern, zone, scope };
  if (typeof o.project === "string") entry.project = o.project;
  if (typeof o.callBudget === "number" && Number.isFinite(o.callBudget) && o.callBudget >= 0) entry.callBudget = Math.floor(o.callBudget);
  if (typeof o.addedAt === "number") entry.addedAt = o.addedAt;
  const auth = sanitizeAuth(o.auth);
  if (auth) entry.auth = auth;
  return entry;
}

function sanitizeAuth(a: unknown): AuthRef | null {
  if (!a || typeof a !== "object") return null;
  const o = a as Record<string, unknown>;
  if (!(AUTH_KINDS as readonly string[]).includes(o.kind as string)) return null;
  if (typeof o.vaultRef !== "string" || !o.vaultRef) return null;
  const ref: AuthRef = { kind: o.kind as AuthKind, vaultRef: o.vaultRef };
  if (typeof o.username === "string") ref.username = o.username;
  if (typeof o.header === "string") ref.header = o.header;
  if (typeof o.note === "string") ref.note = o.note;
  return ref;
}

/** Add or replace an entry by id. Pure - returns a NEW store, never mutates; preserves the posture. */
export function upsertEntry(store: WhitelistStore, entry: WhitelistEntry): WhitelistStore {
  const clean = sanitizeEntry(entry);
  if (!clean) return edited(store, [...(store.entries ?? [])]);
  return edited(store, [...(store.entries ?? []).filter((e) => e.id !== clean.id), clean]);
}

/** Remove an entry by id. Pure; preserves the posture. */
export function removeEntry(store: WhitelistStore, id: string): WhitelistStore {
  return edited(store, (store.entries ?? []).filter((e) => e.id !== id));
}

// ── thin persistence (machine-level, like egress_policy / settings) ──────────────────────────────────

/** The object in a store file: undefined when the file is missing, null when it is present but cannot be read. */
export function readStoreFile(path: string): Record<string, unknown> | null | undefined {
  try {
    const v: unknown = JSON.parse(readFileSync(path, "utf8"));
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
  } catch (e) {
    if (errCode(e) !== "ENOENT") return null;
    try { lstatSync(path); return null; } catch { return undefined; } // a link to nowhere is present
  }
}

/** Where a store file is written: the file itself, or what it links to, so a link stays a link. A link to a missing
 *  file gives that file's path. Throws when the folder of a link's target cannot be found. The system finds each
 *  folder (`native`): `..` after a linked folder is the parent of the folder it links to. */
function storeTarget(path: string): string {
  try { return realpathSync.native(path); } catch (e) { if (errCode(e) !== "ENOENT") throw e; }
  let link: string;
  try { link = readlinkSync(path); } catch { return path; } // no file yet
  const folder = isAbsolute(link) ? dirname(link) : `${realpathSync.native(dirname(path))}/${dirname(link)}`;
  return storeTarget(join(realpathSync.native(folder), basename(link)));
}

/** Replace a store file whole (atomic, user-only). When the store was loaded as `unreadable`, or the file cannot be
 *  read now, its old text is first copied beside it as `<name>.<time>.bad`; when that copy fails, the file stays as
 *  it is. `note` ends the log line of such a write. Throws on failure. */
export function writeStoreFile(path: string, store: { unreadable?: boolean }, note = ""): void {
  const { unreadable, ...value } = store;
  const target = storeTarget(path);
  let kept = "";
  if (unreadable || readStoreFile(path) === null) {
    const copy = `${path}.${Date.now()}.bad`;
    try {
      copyFileSync(target, copy);
      chmodSync(copy, 0o600);
      kept = `its old text is kept in ${copy}`;
    } catch (e) {
      if (errCode(e) !== "ENOENT") throw e;
      kept = "it had no text to keep"; // a link to a missing file
    }
  }
  writeAtomic(target, JSON.stringify(value, null, 2));
  if (kept) console.error(`[egress] ${path} could not be read and was written new; ${kept}${note}`);
}

/** A missing file is the default store; an unreadable one has no entries, both toggles off, and is marked. */
export function loadWhitelist(): WhitelistStore {
  const raw = readStoreFile(WHITELIST_FILE);
  return raw === null ? { ...emptyStore(), posture: { allowAll: false, allowWebSearch: false }, unreadable: true } : sanitizeStore(raw);
}

/** Run `fn` under the lock of the whitelist file, which every writer in both engines takes (the Rust `store_lock`).
 *  Not reentrant. Throws when the lock cannot be had. */
export function withWhitelistLock<T>(fn: (stillOurs: () => boolean) => T): T {
  mkdirSync(dirname(WHITELIST_FILE), { recursive: true });
  return withFileLock(`${WHITELIST_FILE}.lock`, fn, { timeoutMs: 1500, staleMs: 5000 });
}

/** Put `store` in place, unless the lock was taken over while this process stood still. */
function writeWhitelist(store: WhitelistStore, stillOurs: () => boolean): void {
  if (!stillOurs()) throw new Error("the lock of the network rules was taken over; nothing was saved");
  writeStoreFile(WHITELIST_FILE, { ...sanitizeStore(store), unreadable: store.unreadable });
}

/** Replace the whole store, best effort. To change what is there use `editWhitelist`, which loads under the lock. */
export function saveWhitelist(store: WhitelistStore): void {
  try { withWhitelistLock((stillOurs) => writeWhitelist(store, stillOurs)); } catch { /* never break a turn */ }
}

/** Load, change and save a change the user made, under the lock; returns what was saved. Work nobody asked for must
 *  not save a store marked `unreadable`. Throws when it was not saved. */
export function editWhitelist(change: (store: WhitelistStore) => WhitelistStore): WhitelistStore {
  return withWhitelistLock((stillOurs) => {
    const next = change(loadWhitelist());
    writeWhitelist(next, stillOurs);
    return next;
  });
}
