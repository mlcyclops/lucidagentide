// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/egress_policy.ts
//
// P-EGRESS.1 (ADR-0062): per-website approval for the agent's network-reaching tools (browser,
// web_search). In a security/provenance product, an agent autonomously browsing arbitrary internet
// sites is a real risk, so omp is configured to PROMPT for those tools (acp_config.yml `tools.approval`),
// and this module decides — per the user's standing choices — whether a given URL is auto-allowed or
// needs the approval dialog. Fail-closed: anything not explicitly allowed PROMPTS.
//
// The four "Yes" choices the dialog offers map to:
//   allow-once  → approve this call, remember nothing.
//   allow-site  → approve + auto-allow this host from now on.
//   ask-site    → approve, but ALWAYS ask for this host again (pins it to prompt, even under danger mode).
//   danger      → "danger is my middle name": auto-allow ALL egress from now on (except ask-site pins).
//   deny        → block this call (no persistence).

import { lookup } from "node:dns/promises";
import { isIP } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { blockedAddress } from "./kgw_url_fetch.ts";
import { managedConfig, type ManagedEgressPolicy } from "./managed_config.ts";
import {
  DEFAULT_POSTURE, embeddedIpv4, type EgressPosture, entryAllows, entryCovers, type HostEntry, ipv4Of, ipv6Groups, isMetadataHost, loadWhitelist,
  managedHostProblem, managedListsUnreadable, matchIp, normalizeHost, parseHostEntry, readStoreFile, removeEntry, sanitizeStore, setPosture, upsertEntry,
  WHITELIST_FILE, whitelistMatch, withStoreLock, writeStoreFile, type WhitelistContext, type WhitelistEntry, type WhitelistStore,
} from "./network_whitelist.ts";

const FILE = join(homedir(), ".omp", "lucid-egress.json");

export type EgressChoice = "allow-once" | "allow-site" | "ask-site" | "danger" | "deny";
export type EgressVerdict = "allow" | "prompt";

export interface EgressStore {
  dangerMode?: boolean;       // global allow-all egress
  allowHosts?: string[];      // hosts auto-allowed
  alwaysAskHosts?: string[];  // hosts that ALWAYS prompt, subdomains included (override danger mode)
  unreadable?: boolean;       // the file or the managed lists could not be read: every host prompts (never written to the file)
  badPins?: string[];         // always-ask entries that cannot be read; they make the file unreadable (never written)
}

/** The per-site key of a target: the one host function (network_whitelist.ts). */
export const extractHost = normalizeHost;

/** Pure decision: does this URL auto-allow, or must we PROMPT? Fail-closed to prompt on anything unknown
 *  (including an unparseable URL — we can't reason about a site we can't name). `ask-site` pins win over
 *  danger mode, honoring an explicit "always ask me for this one". */
export function egressVerdict(store: EgressStore, url: string): EgressVerdict {
  const host = extractHost(url);
  if (!host || store.unreadable || alwaysAsks(store, host)) return "prompt";
  if (userList(store.allowHosts).some((e) => entryAllows(e, host))) return "allow";
  return store.dangerMode && !isMetadataHost(host) ? "allow" : "prompt";
}

/** The readable entries of one of the user's own lists; an entry that cannot be read is ignored. */
function userList(list: string[] | undefined): HostEntry[] {
  return (list ?? []).map(parseHostEntry).filter((e) => e !== null);
}
function alwaysAsks(store: EgressStore, host: string): boolean {
  return userList(store.alwaysAskHosts).some((e) => entryCovers(e, host, true));
}

/** Pure update: fold a user's choice for `url` into the store. Returns a NEW store (never mutates). */
export function applyEgressChoice(store: EgressStore, url: string, choice: EgressChoice): EgressStore {
  const host = extractHost(url);
  const allow = new Set(store.allowHosts ?? []);
  const ask = new Set(store.alwaysAskHosts ?? []);
  // Drop every spelling of this host from the other list ("Example.com:443" is example.com).
  const drop = (list: Set<string>) => { for (const raw of list) { const e = parseHostEntry(raw); if (e && !e.sub && e.host === host) list.delete(raw); } };
  let danger = store.dangerMode ?? false;
  switch (choice) {
    case "allow-site": if (host) { allow.add(host); drop(ask); } break;
    case "ask-site": if (host) { ask.add(host); drop(allow); } break; // pin to always-prompt
    case "danger": danger = true; break;
    case "allow-once": case "deny": break; // no persistence
  }
  return { dangerMode: danger, allowHosts: [...allow], alwaysAskHosts: [...ask], ...(store.unreadable && { unreadable: true }) };
}

/** ADR-0068 (P-ENT.1): tighten a user's egress store by the managed CEILING, returning a NEW store that
 *  is never riskier than the user's. Pure. Tighten-only semantics:
 *   - `deniedHosts` can never be auto-allowed → dropped from allow + pinned to always-ask (they prompt
 *     even under danger mode).
 *   - `allowedHosts`, when present, is a RESTRICTIVE allow-list (a ceiling, not a pre-approval): the
 *     user's allow set is intersected with it, and danger mode is forced OFF (allow-all contradicts a
 *     whitelist), so a host outside the org list always prompts.
 *   - `disableDangerMode` forbids allow-all outright.
 *   - a managed list that cannot be read makes every host prompt. */
export function clampEgress(store: EgressStore, managed?: ManagedEgressPolicy): EgressStore {
  if (!managed) return store;
  if (managedListsUnreadable(managed)) return { dangerMode: false, allowHosts: [], alwaysAskHosts: [], unreadable: true };
  const listed = (list: string[] | undefined) => (list ?? []).filter((h) => h.trim());
  const allow = (store.allowHosts ?? []).filter((h) => {
    const e = parseHostEntry(h);
    return e && !managedHostProblem(managed, e.cidr ? e.cidr.split("/")[0]! : e.host);
  });
  // A restrictive allow-list or an explicit disable both kill allow-all (tighten only).
  const danger = managed.disableDangerMode || listed(managed.allowedHosts).length ? false : store.dangerMode ?? false;
  return { ...store, dangerMode: danger, allowHosts: allow, alwaysAskHosts: [...new Set([...(store.alwaysAskHosts ?? []), ...listed(managed.deniedHosts)])] };
}

// ── thin persistence (machine-level, like settings) ─────────────────────────────────────────────────
/** A missing file is the empty store. A file that cannot be read, or whose lists are not lists, makes every host prompt. */
export function loadEgress(): EgressStore {
  const raw = readStoreFile(FILE);
  if (raw === undefined) return {};
  const { dangerMode, allowHosts, alwaysAskHosts } = raw ?? {};
  if (!raw || !Array.isArray(allowHosts ?? []) || !Array.isArray(alwaysAskHosts ?? []) || alwaysAskHosts === null) return { unreadable: true };
  // An always-ask entry that cannot be read would ask for nothing: the file counts as unreadable, and Settings names it.
  const badPins = (alwaysAskHosts as unknown[] ?? []).filter((e) => parseHostEntry(e) === null).map((e) => String(e).slice(0, 200));
  if (badPins.length) return { unreadable: true, badPins };
  return { dangerMode: dangerMode === true, allowHosts: (allowHosts ?? []) as string[], alwaysAskHosts: (alwaysAskHosts ?? []) as string[] };
}

/** Decision context (P-NETWL.3): the current project/workspace + whether we're inside a goal loop, so
 *  `project`- and `loop`-scoped whitelist entries can be honored. Omit for the plain "always"-only path. */
export type EgressContext = WhitelistContext;

/** P-NETWL.1/.3 (ADR-0106): PURE - the curated whitelist ENTRY that grants this URL under the managed ceiling,
 *  or null. The managed ceiling still wins: a managed-denied host, or one outside a restrictive managed
 *  allow-list, is never granted (tighten-only, same rule as clampEgress). Scope is honored via `ctx`
 *  (`project`/`loop`). Fail-closed: any error → null. Store-injected so it's testable without touching disk. */
export function egressWhitelistEntry(store: WhitelistStore | null | undefined, url: string, managed?: ManagedEgressPolicy, ctx?: EgressContext): WhitelistEntry | null {
  try {
    return managedHostProblem(managed, url) ? null : whitelistMatch(store, url, ctx);
  } catch { return null; }
}

/** Boolean convenience over egressWhitelistEntry. */
export function egressWhitelistAllows(store: WhitelistStore | null | undefined, url: string, managed?: ManagedEgressPolicy, ctx?: EgressContext): boolean {
  return !!egressWhitelistEntry(store, url, managed, ctx);
}

// ── P-NETWL.5 (ADR-0108): egress posture + the allow-all classifier ───────────────────────────────────
// LAN / private / loopback addresses (and localhost / *.local / bare hostnames) are "internal" - auto-allowed in
// allow-all mode ("+ local LAN access"). Everything else public auto-allows too, EXCEPT the still-prompt set:
// a public IP literal (we can't cheaply verify its country), a foreign country-code TLD and a cloud metadata host.
const PRIVATE_CIDRS = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8", "169.254.0.0/16", "100.64.0.0/10"];
// 2-letter TLDs that are ccTLDs but overwhelmingly used generically - kept quiet so normal dev/AI sites don't prompt.
const GENERIC_CCTLD = new Set(["io", "ai", "co", "me", "tv", "cc", "ly", "gg", "fm", "to", "ws", "sh"]);

/** Is this (normalized) host on the local network / loopback / intranet (so allow-all should permit it)? Pure. */
export function isPrivateOrLanHost(host: string): boolean {
  if (ipv4Of(host)) return PRIVATE_CIDRS.some((c) => matchIp(c, host));
  const h = host.toLowerCase();
  const first = ipv6Groups(h)?.[0];
  if (first !== undefined) return h === "::1" || (first & 0xfe00) === 0xfc00 || (first & 0xffc0) === 0xfe80; // fc00::/7, fe80::/10
  if (h === "localhost" || h.endsWith(".localhost") || h.endsWith(".local") || h.endsWith(".lan") || h.endsWith(".internal") || h.endsWith(".home")) return true;
  if (!h.includes(".")) return true; // a bare single-label hostname is an intranet name, not a public site
  return false;
}

/** Does this host end in a FOREIGN country-code TLD (a 2-letter ccTLD, excluding .us and the generic-use set,
 *  or an internationalized `xn--` TLD)? Pure. */
export function isForeignTld(host: string): boolean {
  if (!host || isIpLiteral(host)) return false;
  const tld = host.toLowerCase().split(".").pop() ?? "";
  return tld.startsWith("xn--") || (tld.length === 2 && tld !== "us" && !GENERIC_CCTLD.has(tld));
}

const isIpLiteral = (host: string): boolean => host.includes(":") || ipv4Of(host) !== null;

/** P-NETWL.5: in ALLOW-ALL mode, may this URL auto-allow, or must it still PROMPT? Prompts for a public IP
 *  literal, a foreign ccTLD, a cloud metadata host, or an unparseable target; allows LAN/private + ordinary US/generic domains. Pure. */
export function egressAllowAllVerdict(url: string): EgressVerdict {
  const host = extractHost(url);
  if (!host) return "prompt";                    // unparseable → still prompt
  if (isMetadataHost(host)) return "prompt";     // cloud metadata service, on a private address or not
  if (isPrivateOrLanHost(host)) return "allow";  // LAN / private / localhost / intranet
  if (isIpLiteral(host)) return "prompt";        // public IP literal (country unknown) → prompt
  if (isForeignTld(host)) return "prompt";       // foreign country-code TLD → prompt
  return "allow";                                 // ordinary US / generic-TLD domain
}

/** The managed policy CLAMPS the posture: a restrictive allow-list or a disabled danger mode forces allowAll
 *  OFF (enterprise = whitelist-enforced; the "contact your Support Desk" path), and so do managed lists that
 *  cannot be read. Pure. */
export function clampPosture(posture: EgressPosture, managed?: ManagedEgressPolicy): EgressPosture {
  if (!managed) return posture;
  return { allowAll: forbidsAllowAll(managed) ? false : posture.allowAll, allowWebSearch: posture.allowWebSearch };
}

function forbidsAllowAll(m: ManagedEgressPolicy): boolean {
  return !!m.disableDangerMode || (m.allowedHosts?.length ?? 0) > 0 || managedListsUnreadable(m);
}

/** The effective egress posture (user's toggles, clamped by any managed policy). While one of the two store
 *  files cannot be read both toggles are off, so a web search asks as every site does. */
export function egressPosture(): EgressPosture {
  const whitelist = loadWhitelist();
  if (whitelist.unreadable || loadEgress().unreadable) return { allowAll: false, allowWebSearch: false };
  return clampPosture(whitelist.posture ?? DEFAULT_POSTURE, managedConfig().config?.security?.egress);
}

/** True when an enterprise-managed policy forces the whitelist on (allow-all is not the user's to toggle) -
 *  the "contact your Support Desk" case; the UI shows the toggle locked. */
export function egressAllowAllManaged(): boolean {
  const m = managedConfig().config?.security?.egress;
  return !!m && forbidsAllowAll(m);
}

/** `question`: the sentence for the user when a name is allowed but an address it stands for asks; `remember`: what
 *  "allow this site" keeps for it; `refused`: the reason a request is refused without a question. */
export interface EgressDecision {
  verdict: EgressVerdict; via: "whitelist" | "allow-all" | "host"; entry?: WhitelistEntry;
  question?: string; remember?: RememberKind; refused?: string;
}

/** What "allow this site" keeps on the user's entry for a name: an address on the local network, this machine's own
 *  address, or a name LUCID could not look up. */
export type RememberKind = "local" | "loopback" | "noLookup";
const REMEMBER_FIELD = { local: "localAddress", loopback: "loopbackAddress", noLookup: "noLookup" } as const;

/** A resolved address as a target the host function reads (an IPv6 address in brackets, without a zone). */
const addressTarget = (a: string): string => {
  const bare = a.split("%")[0]!;
  return bare.includes(":") && !bare.startsWith("[") ? `[${bare}]` : bare;
};

/** The user's entry for exactly this name keeps `kind` (in its scope). */
function remembered(whitelist: WhitelistStore | null | undefined, host: string, ctx: EgressContext | undefined, kind: RememberKind): boolean {
  const field = REMEMBER_FIELD[kind];
  return (whitelist?.entries ?? []).some((e) => e[field] === true && e.kind === "domain" && normalizeHost(e.pattern) === host
    && !!whitelistMatch({ ...whitelist!, entries: [e] }, host, ctx));
}

/** `rank`: how serious the reason is, so a name with several addresses is asked about the most serious one (a refusal 4,
 *  a metadata, denied or always-ask address 3, this machine's own address 2, the local network 1). */
export type AddressVerdict = { ok: true } | { ok: false; rank: number; question?: string; remember?: RememberKind; refused?: string };

/** P-POLICY.7 (ADR-0857), PURE: may the name `host` be reached at `address`? The address gets the rules of a typed
 *  address: one on an organization's denied list, or on the user's always-ask list, asks; a metadata address needs an
 *  exact entry of the user for it; an unspecified address (`0.0.0.0`, `::`) is refused; a public address is fine. An
 *  address on the local network is fine for a name that is local by itself, under Allow all websites or the choice to
 *  allow every site, under an entry or range of the user's lists for the address, for a host an organization allows,
 *  and for the user's exact entry of the name once the user allowed it there; this machine's own address needs that
 *  answer for itself. Otherwise the user is asked. */
export function addressVerdict(host: string, address: string, input: { whitelist: WhitelistStore | null | undefined;
  egress?: EgressStore; managed?: ManagedEgressPolicy; ctx?: EgressContext }): AddressVerdict {
  const { whitelist, managed, ctx } = input;
  const egress = clampEgress(input.egress ?? {}, managed);
  // Only an address as a resolver writes it counts; anything else (another spelling, a name) holds the request back.
  if (typeof address !== "string" || isIP(address.split("%")[0]!) === 0) return { ok: false, rank: 3 };
  const target = addressTarget(address);
  const a = normalizeHost(target);
  if (!a || !isIpLiteral(a)) return { ok: false, rank: 3 };
  // An IPv6 form that carries an IPv4 address is held back by every rule that holds back that IPv4 address.
  const inner = embeddedIpv4(a);
  const both = inner && inner !== a ? [a, inner] : [a];
  if (both.some((x) => managedHostProblem({ deniedHosts: managed?.deniedHosts }, addressTarget(x)) || alwaysAsks(egress, x))) return { ok: false, rank: 3 };
  if (both.some(isMetadataHost)) {
    return egressWhitelistEntry(whitelist, target, managed, ctx) ? { ok: true } : { ok: false, rank: 3, question: `${host} is at ${a}, the address of a cloud metadata service` };
  }
  const why = blockedAddress(a);
  if (why === "an unspecified address") return { ok: false, rank: 4, refused: `${host} is blocked by your network's name service` };
  const lan = isPrivateOrLanHost(a);
  const isPublic = why === null && !lan;
  if (isPublic) return { ok: true };
  // While the always-ask list cannot be read, it may hold this address: a request no one is asked about is refused.
  if (egress.unreadable) return { ok: false, rank: 3 };
  if (lan && !isIpLiteral(host) && isPrivateOrLanHost(host)) return { ok: true };
  const everySite = clampPosture(whitelist?.posture ?? DEFAULT_POSTURE, managed).allowAll || !!egress.dangerMode;
  if (everySite && (lan || matchIp(BENCHMARK, a))) return { ok: true };
  if (egressWhitelistEntry(whitelist, target, managed, ctx) || userList(egress.allowHosts).some((e) => entryAllows(e, a))) return { ok: true };
  if (userList(managed?.allowedHosts).some((e) => !e.cidr && entryCovers(e, host, false))) return { ok: true };
  const kind: RememberKind = both.some(isLoopback) ? "loopback" : "local";
  if (remembered(whitelist, host, ctx, kind)) return { ok: true };
  return { ok: false, rank: kind === "loopback" ? 2 : 1, remember: kind, question: lan ? `${host} is at ${a} on your local network` : `${host} is at ${a}, an address set aside for special use` };
}

/** Addresses some proxy programs give out in place of a site's own (198.18.0.0/15, set aside for tests). */
const BENCHMARK = "198.18.0.0/15";
const isLoopback = (a: string): boolean => a === "::1" || matchIp("127.0.0.0/8", a);

/** PURE, how this URL is decided. (0) a target without a host, a store file or managed list that cannot be read, or
 *  a host the managed lists stop: prompt; (1) an explicit curated whitelist match auto-allows first and returns the
 *  granting entry (so the caller can enforce its per-loop call budget); (2) else, in ALLOW-ALL mode, a host on
 *  the always-ask list (user pins + managed deniedHosts) prompts, so host lists apply in every posture; (3) else
 *  allow-all auto-allows unless the target is still-prompt (public IP / foreign ccTLD); (4) else the standing
 *  egress store decides. All honor the enterprise-managed ceiling (which also clamps allow-all off). With `addresses`
 *  (P-POLICY.7), an allowed name is allowed only when every address passes `addressVerdict`. */
export function egressDecide(input: { url: string; whitelist: WhitelistStore | null | undefined;
  egress: EgressStore; managed?: ManagedEgressPolicy; ctx?: EgressContext; addresses?: string[] }): EgressDecision {
  const d = nameDecide(input);
  const host = d.verdict === "allow" && input.addresses?.length ? extractHost(input.url) : null;
  if (!host || isIpLiteral(host)) return d;
  let worst: Exclude<AddressVerdict, { ok: true }> | null = null;
  for (const a of input.addresses!) {
    const v = addressVerdict(host, a, input);
    if (!v.ok && (!worst || v.rank > worst.rank)) worst = v;
  }
  if (!worst) return d;
  return { verdict: "prompt", via: "host", ...(worst.question && { question: worst.question }), ...(worst.remember && { remember: worst.remember }), ...(worst.refused && { refused: worst.refused }) };
}

/** The decision on the name alone (P-POLICY.4 rules). */
function nameDecide(input: { url: string; whitelist: WhitelistStore | null | undefined;
  egress: EgressStore; managed?: ManagedEgressPolicy; ctx?: EgressContext }): EgressDecision {
  const { url, whitelist, managed, ctx } = input;
  const host = extractHost(url);
  const egress = clampEgress(input.egress, managed);
  if (!host || egress.unreadable || whitelist?.unreadable || managedHostProblem(managed, host)) return { verdict: "prompt", via: "host" };
  const entry = egressWhitelistEntry(whitelist, url, managed, ctx);
  if (entry) return { verdict: "allow", via: "whitelist", entry };
  const posture = clampPosture(whitelist?.posture ?? DEFAULT_POSTURE, managed);
  if (posture.allowAll) {
    if (alwaysAsks(egress, host)) return { verdict: "prompt", via: "host" };
    if (egressAllowAllVerdict(url) === "allow") return { verdict: "allow", via: "allow-all" };
  }
  return { verdict: egressVerdict(egress, url), via: "host" };
}

/** Read-side, detailed: loads the whitelist, egress store and managed ceiling, then `egressDecide`. `addresses`: what
 *  the name resolved to (none: no lookup was made). */
export function egressDecisionDetailed(url: string, ctx?: EgressContext, addresses?: string[]): EgressDecision {
  return egressDecide({ url, whitelist: loadWhitelist(), egress: loadEgress(), managed: managedConfig().config?.security?.egress, ctx, addresses });
}

/** Every address a name resolves to, with the system resolver (all families, in its order). */
export async function lookupAll(host: string): Promise<string[]> {
  return (await lookup(host, { all: true, verbatim: true })).map((a) => a.address);
}

/** The longest wait for a lookup the policy makes. */
export const LOOKUP_TIMEOUT_MS = 5_000;

/** `p`, or a rejection after `ms`. */
export function withinMs<T>(p: Promise<T>, ms: number): Promise<T> {
  const { promise: late, reject } = Promise.withResolvers<never>();
  const t = setTimeout(() => reject(new Error(`no answer within ${ms} ms`)), ms);
  return Promise.race([p, late]).finally(() => clearTimeout(t));
}

/** The first of `names` set to a value that is not empty. */
function envValue(env: Record<string, string | undefined>, ...names: string[]): string | undefined {
  for (const n of names) {
    const v = env[n]?.trim().replace(/^(["'])(.*)\1$/, "$2").trim(); // a value of empty quotes is no value
    if (v) return v;
  }
  return undefined;
}

/** True when a proxy from the environment carries a request to `url`, read as Bun's fetch reads it: the lower-case
 *  variable first, an empty one skipped, `https_proxy` or `http_proxy` by scheme and then `all_proxy`; `no_proxy`
 *  lists `*` or names that are the host or a parent of it, with an optional port. Such a request is sent to that
 *  proxy by name. */
export function envProxyApplies(url: string, env: Record<string, string | undefined> = process.env): boolean {
  let u: URL;
  try { u = new URL(url); } catch { return false; }
  const https = u.protocol === "https:" || u.protocol === "wss:";
  const proxy = https ? envValue(env, "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY") : envValue(env, "http_proxy", "HTTP_PROXY", "all_proxy", "ALL_PROXY");
  if (!proxy) return false;
  const host = extractHost(url);
  if (!host) return false;
  const port = u.port || (https ? "443" : "80");
  for (const raw of (envValue(env, "no_proxy", "NO_PROXY") ?? "").split(/[\s,]+/)) {
    const entry = raw.trim().toLowerCase();
    if (!entry) continue;
    if (entry === "*") return false;
    const m = /^(.*?)(?::(\d+))?$/.exec(entry)!;
    if (m[2] && Number(m[2]) !== Number(port)) continue;
    const name = m[1]!.replace(/^\*?\./, "").replace(/^\[|\]$/g, "").replace(/\.$/, "");
    if (name && (host === name || host.endsWith(`.${name}`))) return false;
  }
  return true;
}

/** Look a name up for the policy: null when a proxy from the environment carries the request (it is sent to that proxy
 *  by name), else the addresses. Throws when the name does not resolve in time. */
export async function addressesFor(url: string, resolve: (host: string) => Promise<string[]> = lookupAll,
  env: Record<string, string | undefined> = process.env): Promise<string[] | null> {
  const host = extractHost(url);
  if (!host || isIpLiteral(host) || envProxyApplies(url, env)) return null;
  const addresses = await withinMs(resolve(host), LOOKUP_TIMEOUT_MS);
  if (!Array.isArray(addresses) || !addresses.length || !addresses.every((a) => typeof a === "string")) throw new Error(`${host} has no address`);
  return addresses;
}

/** The decision with the addresses the name stands for. A name refused by itself is not looked up. A name LUCID could
 *  not look up asks, saying so, until the user allows it for that name. The lists are read once. */
export async function egressDecisionResolved(url: string, ctx?: EgressContext, resolve: (host: string) => Promise<string[]> = lookupAll,
  env: Record<string, string | undefined> = process.env): Promise<EgressDecision> {
  const input = { url, whitelist: loadWhitelist(), egress: loadEgress(), managed: managedConfig().config?.security?.egress, ctx };
  const d = egressDecide(input);
  if (d.verdict !== "allow") return d;
  let addresses: string[] | null;
  try { addresses = await addressesFor(url, resolve, env); } catch {
    const host = extractHost(url)!;
    // The choice to allow every site covers it too; a name on the always-ask or denied list never got this far.
    const everySite = !!clampEgress(input.egress, input.managed).dangerMode;
    return everySite || remembered(input.whitelist, host, ctx, "noLookup") ? d : { verdict: "prompt", via: "host", question: `LUCID could not look up ${host}`, remember: "noLookup" };
  }
  return addresses ? egressDecide({ ...input, addresses }) : d;
}

/** For a request LUCID sends itself without asking anyone: the checked addresses to send it to, in order (null: send
 *  it as it is, to a proxy from the environment or to an address typed as is), or the first address the policy refuses
 *  with the reason. An address that would ask is refused too. Throws when the name does not resolve. `whitelist`,
 *  `egress` (default: the user's) and `managed` (default: the organization's) are the lists that count. */
export async function checkedAddress(url: string, opts: { ctx?: EgressContext; resolve?: (host: string) => Promise<string[]>;
  env?: Record<string, string | undefined>; whitelist?: WhitelistStore | null; managed?: ManagedEgressPolicy; egress?: EgressStore } = {}): Promise<{ addresses: string[] | null; refused: string | null; reason?: string }> {
  const host = extractHost(url);
  const resolved = await addressesFor(url, opts.resolve, opts.env);
  // An address typed as is is judged as itself and sent as it is.
  const addresses = resolved ?? (host && isIpLiteral(host) ? [host] : null);
  if (!host || !addresses) return { addresses: null, refused: null };
  const input = { whitelist: opts.whitelist === undefined ? loadWhitelist() : opts.whitelist, egress: opts.egress ?? loadEgress(),
    managed: "managed" in opts ? opts.managed : managedConfig().config?.security?.egress, ctx: opts.ctx };
  for (const a of addresses) {
    const v = addressVerdict(host, a, input);
    if (!v.ok) return { addresses: null, refused: a, ...((v.refused ?? v.question) && { reason: v.refused ?? v.question }) };
  }
  return { addresses: resolved, refused: null };
}

/** P-POLICY.7: the list entries LUCID cannot read, in words for Settings: always-ask entries (every site asks until
 *  the file is saved again) and whitelist entries that are left out. */
export function networkListProblems(): string[] {
  return [
    ...(loadEgress().badPins ?? []).map((p) => `The always-ask entry "${p}" cannot be read.`),
    ...(loadWhitelist().dropped ?? []).map((p) => `The whitelist entry "${p}" cannot be read, so it is not used.`),
  ];
}

/** The store files that are present but could not be read, by path. While there is one, every host asks. */
export function unreadableNetworkFiles(): string[] {
  return [...(loadWhitelist().unreadable ? [WHITELIST_FILE] : []), ...(loadEgress().unreadable ? [FILE] : [])];
}

/** Write-side: persist the user's choice (allow-once/deny are no-ops on disk). When the egress file could not be
 *  read, its always-ask pins are not known: allow-all is turned off first and "danger" is saved for this one site, so
 *  a site without a saved choice still asks until the user turns allow-all on again. `remember`: what "allow this site"
 *  keeps for the name (EgressDecision.remember); "always ask" takes every such answer back. Returns false when the
 *  choice could not be saved (it then holds for this one request). */
export function recordEgress(url: string, choice: EgressChoice, opts: { remember?: RememberKind } = {}): boolean {
  if (choice === "allow-once" || choice === "deny") return true;
  // Both lists are locked (egress first, then the whitelist) before anything is written, so a choice is saved whole or
  // not at all; each write first checks that its lock is still ours.
  try {
    withStoreLock(FILE, (egressOurs) => withStoreLock(WHITELIST_FILE, (whitelistOurs) => {
      const store = loadEgress();
      const w = loadWhitelist();
      let next: WhitelistStore | null = null;
      // Allow-all must be off before the unreadable file is replaced.
      if (store.unreadable && w.posture.allowAll) next = setPosture(w, { allowAll: false });
      if (choice === "allow-site" && opts.remember) next = rememberIn(next ?? w, url, opts.remember);
      if (choice === "ask-site") next = forgetIn(next ?? w, url) ?? next;
      const egress = applyEgressChoice(store, url, store.unreadable && choice === "danger" ? "allow-site" : choice);
      if (!egressOurs() || !whitelistOurs()) throw new Error("the lock of a network list was taken over");
      if (next) writeStoreFile(WHITELIST_FILE, { ...sanitizeStore(next), unreadable: next.unreadable, dropped: w.dropped });
      writeStoreFile(FILE, egress, "; every other site asks until Allow all websites is turned on again in Settings");
    }));
    return true;
  } catch { return false; }
}

/** P-POLICY.7: "allow this site" for a name that asked about its address, kept on the user's exact entry for the name
 *  or on a new one. Pure. */
function rememberIn(w: WhitelistStore, url: string, kind: RememberKind): WhitelistStore {
  const host = extractHost(url);
  if (!host) return w;
  const own = w.entries.find((e) => e.kind === "domain" && e.scope === "always" && normalizeHost(e.pattern) === host);
  return upsertEntry(w, own ? { ...own, [REMEMBER_FIELD[kind]]: true }
    : { id: `local_${host}`, kind: "domain", pattern: host, zone: "internal", scope: "always", addedAt: Date.now(), [REMEMBER_FIELD[kind]]: true });
}

/** "Always ask" for a name takes back what "allow this site" kept for it; null when there is nothing to take back. Pure. */
function forgetIn(w: WhitelistStore, url: string): WhitelistStore | null {
  const host = extractHost(url);
  if (!host) return null;
  const mine = (e: WhitelistEntry) => e.kind === "domain" && normalizeHost(e.pattern) === host;
  if (!w.entries.some((e) => mine(e) && (e.localAddress || e.loopbackAddress || e.noLookup))) return null;
  let next = removeEntry(w, `local_${host}`);
  for (const e of next.entries.filter(mine)) next = upsertEntry(next, { ...e, localAddress: undefined, loopbackAddress: undefined, noLookup: undefined });
  return next;
}
