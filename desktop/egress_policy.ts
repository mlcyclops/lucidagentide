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

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { BlockList, isIP } from "node:net";
import { homedir } from "node:os";
import { join } from "node:path";
import { managedConfig, type ManagedEgressPolicy, NO_MATCH, readableEgress } from "./managed_config.ts";
import { DEFAULT_POSTURE, type EgressPosture, ipv4ToInt, isIpv4, loadWhitelist, matchIp, whitelistMatch, type WhitelistContext, type WhitelistEntry, type WhitelistStore } from "./network_whitelist.ts";

const FILE = join(homedir(), ".omp", "lucid-egress.json");

export type EgressChoice = "allow-once" | "allow-site" | "ask-site" | "danger" | "deny";
export type EgressVerdict = "allow" | "prompt";

export interface EgressStore {
  dangerMode?: boolean;       // global allow-all egress
  allowHosts?: string[];      // hosts auto-allowed
  alwaysAskHosts?: string[];  // hosts that ALWAYS prompt (override danger mode)
}

/** Lowercase host of a URL, or null if it isn't a parseable absolute URL. Used as the per-site key. */
export function extractHost(url: string): string | null {
  if (!url) return null;
  try { return new URL(url).hostname.toLowerCase() || null; }
  catch {
    // tolerate a bare host or scheme-less URL ("example.com/path")
    const m = /^(?:[a-z]+:\/\/)?([^/:\s]+)/i.exec(url.trim());
    return m ? m[1]!.toLowerCase() : null;
  }
}

/** P-EGRESS.2 (ADR-0094): a browser/open tool may be pointed at a LOCAL file (a filesystem path or a
 *  `file://` URL) rather than a website. That is not a network reach in the usual sense — but a rendered
 *  local HTML page CAN still load remote resources, so we keep PROMPTING; we just present it accurately
 *  (a local-file open, not a website visit) and never persist a host decision for it. Pure, conservative:
 *  only an explicit `file://` or a clearly-absolute local path counts; anything ambiguous (a bare host, a
 *  relative path, any other scheme) is NOT local, so it falls through to the normal egress prompt. */
export function isLocalFileTarget(target: string): boolean {
  if (!target) return false;
  const t = target.trim();
  if (/^file:\/\//i.test(t)) return true;             // explicit file URL
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(t)) return false; // any other scheme (http(s), ftp, …) → not local
  if (/^[A-Za-z]:[\\/]/.test(t)) return true;          // Windows drive path: C:\… or C:/…
  if (/^\\\\/.test(t)) return true;                    // Windows UNC: \\server\share
  if (/^~[\\/]/.test(t)) return true;                  // home-relative: ~/…
  if (/^\//.test(t)) return true;                      // POSIX absolute: /…
  return false;
}

/** Pure decision: does this URL auto-allow, or must we PROMPT? Fail-closed to prompt on anything unknown
 *  (including an unparseable URL — we can't reason about a site we can't name). `ask-site` pins win over
 *  danger mode, honoring an explicit "always ask me for this one". */
export function egressVerdict(store: EgressStore, url: string): EgressVerdict {
  const host = extractHost(url);
  if (!host) return "prompt";
  if ((store.alwaysAskHosts ?? []).includes(host)) return "prompt";
  if ((store.allowHosts ?? []).includes(host)) return "allow";
  if (store.dangerMode) return "allow";
  return "prompt";
}

/** Pure update: fold a user's choice for `url` into the store. Returns a NEW store (never mutates). */
export function applyEgressChoice(store: EgressStore, url: string, choice: EgressChoice): EgressStore {
  const host = extractHost(url);
  const allow = new Set(store.allowHosts ?? []);
  const ask = new Set(store.alwaysAskHosts ?? []);
  let danger = store.dangerMode ?? false;
  switch (choice) {
    case "allow-site": if (host) { allow.add(host); ask.delete(host); } break;
    case "ask-site": if (host) { ask.add(host); allow.delete(host); } break; // pin to always-prompt
    case "danger": danger = true; break;
    case "allow-once": case "deny": break; // no persistence
  }
  return { dangerMode: danger, allowHosts: [...allow], alwaysAskHosts: [...ask] };
}

/** ADR-0068 (P-ENT.1): tighten a user's egress store by the managed CEILING, returning a NEW store that
 *  is never riskier than the user's. Pure. Tighten-only semantics:
 *   - `deniedHosts` can never be auto-allowed → dropped from allow + pinned to always-ask (they prompt
 *     even under danger mode).
 *   - `allowedHosts`, when present, is a RESTRICTIVE allow-list (a ceiling, not a pre-approval): the
 *     user's allow set is intersected with it, and danger mode is forced OFF (allow-all contradicts a
 *     whitelist), so a host outside the org list always prompts.
 *   - `disableDangerMode` forbids allow-all outright. */
export function clampEgress(store: EgressStore, managed?: ManagedEgressPolicy): EgressStore {
  managed = readableEgress(managed);
  if (!managed) return store;
  const norm = (h: string) => h.trim().toLowerCase();
  const denied = new Set((managed.deniedHosts ?? []).map(norm).filter(Boolean));
  const allowList = (managed.allowedHosts ?? []).map(norm).filter(Boolean);
  const allowWhitelist = allowList.length ? new Set(allowList) : null;

  let allow = (store.allowHosts ?? []).map(norm);
  if (allowWhitelist) allow = allow.filter((h) => allowWhitelist.has(h));
  allow = allow.filter((h) => !denied.has(h));

  const ask = new Set((store.alwaysAskHosts ?? []).map(norm));
  for (const d of denied) ask.add(d);

  // A restrictive allow-list or an explicit disable both kill allow-all (tighten only).
  const danger = managed.disableDangerMode || allowWhitelist ? false : store.dangerMode ?? false;
  return { dangerMode: danger, allowHosts: [...new Set(allow)], alwaysAskHosts: [...ask] };
}

/** The address rule of the organization's `deniedHosts`, for what a name resolves to. An entry that is an address
 *  (any spelling a URL accepts) or a block (`base/bits`) is covered; an IPv4 entry also covers the `::ffff:` and
 *  `64:ff9b::` forms of its addresses. A name adds no address rule. An entry is a URL only when it starts with
 *  `scheme://`, and only a web scheme is readable. With any address or block in the list the unspecified addresses
 *  are denied too (dialing them reaches this machine). Undefined when no entry is an address, null when the list
 *  cannot be read (a wrong type, or an entry that is neither a name, an address nor a block). The returned check
 *  counts text that is not an address as denied. Pure. */
export function deniedAddresses(managed: ManagedEgressPolicy | undefined): ((address: string) => boolean) | null | undefined {
  const list = new BlockList();
  let some = false;
  try {
    for (const raw of readableEgress(managed)?.deniedHosts ?? []) {
      if (raw === NO_MATCH) return null;
      const t = raw.trim().replace(/^\*?\./, "");
      const web = /^(?:https?|wss?):/i.test(t);
      // another scheme; a dotted name or `localhost` before `://` is a host with an empty port, not a scheme
      if (!web && /^(?!localhost:)[a-z][a-z0-9+-]*:\/\//i.test(t)) return null;
      const cut = web ? -1 : t.indexOf("/");
      const base = cut < 0 ? t : t.slice(0, cut);
      const v6 = /^[0-9a-f.]*:[0-9a-f.]*:[0-9a-f:.]*$/i.test(base);
      const host = new URL(web ? t : `http://${v6 ? `[${base}]` : base}`).hostname.replace(/^\[|\]$/g, "").replace(/\.+$/, "");
      const v = isIP(host);
      if (!v) {
        if (!/^[a-z0-9_-]+(\.[a-z0-9_-]+)*$/.test(host)) return null;
        continue;
      }
      const bits = cut < 0 ? (v === 4 ? "32" : "128") : t.slice(cut + 1);
      if (!/^\d{1,3}$/.test(bits) || (v === 4 && cut >= 0 && ipv4ToInt(base) === null)) return null;
      const ip = v === 4 && cut >= 0 ? base.split(".").map(Number).join(".") : host;
      list.addSubnet(ip, Number(bits), v === 4 ? "ipv4" : "ipv6"); // throws when the prefix is too long
      if (v === 4) list.addSubnet(`64:ff9b::${ip}`, 96 + Number(bits), "ipv6");
      // `::ffff:a.b.c.d` is that IPv4 address
      else if (host.startsWith("::ffff:") && Number(bits) >= 96) list.addSubnet(`64:ff9b::${host.slice(7)}`, Number(bits), "ipv6");
      some = true;
    }
  } catch {
    return null;
  }
  if (!some) return undefined;
  list.addAddress("0.0.0.0", "ipv4"); // and `::ffff:0.0.0.0`
  list.addAddress("::", "ipv6");
  list.addAddress("64:ff9b::", "ipv6");
  return (address) => {
    const a = address.split("%")[0]!; // without a zone
    const v = isIP(a);
    return !v || list.check(a, v === 4 ? "ipv4" : "ipv6");
  };
}

// ── thin persistence (machine-level, like settings) ─────────────────────────────────────────────────
export function loadEgress(): EgressStore {
  try { return existsSync(FILE) ? JSON.parse(readFileSync(FILE, "utf8")) : {}; } catch { return {}; }
}
function saveEgress(s: EgressStore): void {
  try { writeFileSync(FILE, JSON.stringify(s, null, 2), "utf8"); } catch { /* best-effort; never break a turn */ }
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
    const e = whitelistMatch(store, url, ctx);
    if (!e) return null;
    const host = extractHost(url);
    if (!host) return null;
    const norm = (h: string) => h.trim().toLowerCase();
    if (new Set((managed?.deniedHosts ?? []).map(norm)).has(host)) return null; // managed deny beats user allow
    const allowList = (managed?.allowedHosts ?? []).map(norm).filter(Boolean);
    if (allowList.length && !allowList.includes(host)) return null;              // restrictive managed ceiling
    return e;
  } catch { return null; }
}

/** Boolean convenience over egressWhitelistEntry. */
export function egressWhitelistAllows(store: WhitelistStore | null | undefined, url: string, managed?: ManagedEgressPolicy, ctx?: EgressContext): boolean {
  return !!egressWhitelistEntry(store, url, managed, ctx);
}

// ── P-NETWL.5 (ADR-0108): egress posture + the allow-all classifier ───────────────────────────────────
// LAN / private / loopback IPv4 (and localhost / *.local / bare hostnames) are "internal" - auto-allowed in
// allow-all mode ("+ local LAN access"). Everything else public auto-allows too, EXCEPT the still-prompt set:
// a public IP literal (we can't cheaply verify its country) and a foreign country-code TLD.
const PRIVATE_CIDRS = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "127.0.0.0/8", "169.254.0.0/16", "100.64.0.0/10"];
// 2-letter TLDs that are ccTLDs but overwhelmingly used generically - kept quiet so normal dev/AI sites don't prompt.
const GENERIC_CCTLD = new Set(["io", "ai", "co", "me", "tv", "cc", "ly", "gg", "fm", "to", "ws", "sh"]);

/** Is this host on the local network / loopback / intranet (so allow-all should permit it)? Pure. */
export function isPrivateOrLanHost(host: string): boolean {
  if (isIpv4(host)) return PRIVATE_CIDRS.some((c) => matchIp(c, host));
  const h = host.toLowerCase();
  if (h === "localhost" || h.endsWith(".local") || h.endsWith(".lan") || h.endsWith(".internal") || h.endsWith(".home")) return true;
  if (!h.includes(".")) return true; // a bare single-label hostname is an intranet name, not a public site
  return false;
}

/** Does this host end in a FOREIGN country-code TLD (a 2-letter ccTLD, excluding .us and the generic-use set)? Pure. */
export function isForeignTld(host: string): boolean {
  if (!host || isIpv4(host)) return false;
  const tld = host.toLowerCase().split(".").pop() ?? "";
  return tld.length === 2 && tld !== "us" && !GENERIC_CCTLD.has(tld);
}

/** P-NETWL.5: in ALLOW-ALL mode, may this URL auto-allow, or must it still PROMPT? Prompts for a public IP
 *  literal, a foreign ccTLD, or an unparseable target; allows LAN/private + ordinary US/generic domains. Pure. */
export function egressAllowAllVerdict(url: string): EgressVerdict {
  const host = extractHost(url);
  if (!host) return "prompt";                    // unparseable → still prompt
  if (isPrivateOrLanHost(host)) return "allow";  // LAN / private / localhost / intranet
  if (isIpv4(host)) return "prompt";             // public IP literal (country unknown) → prompt
  if (isForeignTld(host)) return "prompt";       // foreign country-code TLD → prompt
  return "allow";                                 // ordinary US / generic-TLD domain
}

/** The managed policy CLAMPS the posture: a restrictive allow-list or a disabled danger mode forces allowAll
 *  OFF (enterprise = whitelist-enforced; the "contact your Support Desk" path). Pure. */
export function clampPosture(posture: EgressPosture, managed?: ManagedEgressPolicy): EgressPosture {
  managed = readableEgress(managed);
  if (!managed) return posture;
  const restrictive = !!managed.disableDangerMode || (managed.allowedHosts?.length ?? 0) > 0;
  return { allowAll: restrictive ? false : posture.allowAll, allowWebSearch: posture.allowWebSearch };
}

/** The effective egress posture (user's toggles, clamped by any managed policy). */
export function egressPosture(): EgressPosture {
  return clampPosture(loadWhitelist().posture ?? DEFAULT_POSTURE, managedConfig().config?.security?.egress);
}

/** True when an enterprise-managed policy forces the whitelist on (allow-all is not the user's to toggle) -
 *  the "contact your Support Desk" case; the UI shows the toggle locked. */
export function egressAllowAllManaged(): boolean {
  const m = managedConfig().config?.security?.egress;
  return !!m && (!!m.disableDangerMode || (m.allowedHosts?.length ?? 0) > 0);
}

export interface EgressDecision { verdict: EgressVerdict; via: "whitelist" | "allow-all" | "host"; entry?: WhitelistEntry }

/** PURE, how this URL is decided. (1) an explicit curated whitelist match auto-allows first and returns the
 *  granting entry (so the caller can enforce its per-loop call budget); (2) else, in ALLOW-ALL mode, a host on
 *  the always-ask list (user pins + managed deniedHosts) prompts, so host lists apply in every posture; (3) else
 *  allow-all auto-allows unless the target is still-prompt (public IP / foreign ccTLD); (4) else the standing
 *  egress store decides. All honor the enterprise-managed ceiling (which also clamps allow-all off). */
export function egressDecide(input: { url: string; whitelist: WhitelistStore | null | undefined;
  egress: EgressStore; managed?: ManagedEgressPolicy; ctx?: EgressContext }): EgressDecision {
  const { url, whitelist, managed, ctx } = input;
  const entry = egressWhitelistEntry(whitelist, url, managed, ctx);
  if (entry) return { verdict: "allow", via: "whitelist", entry };
  const egress = clampEgress(input.egress, managed);
  const posture = clampPosture(whitelist?.posture ?? DEFAULT_POSTURE, managed);
  if (posture.allowAll) {
    const host = extractHost(url);
    if (host && (egress.alwaysAskHosts ?? []).includes(host)) return { verdict: "prompt", via: "host" };
    if (egressAllowAllVerdict(url) === "allow") return { verdict: "allow", via: "allow-all" };
  }
  return { verdict: egressVerdict(egress, url), via: "host" };
}

/** Read-side, detailed: loads the whitelist, egress store and managed ceiling, then `egressDecide`. */
export function egressDecisionDetailed(url: string, ctx?: EgressContext): EgressDecision {
  return egressDecide({ url, whitelist: loadWhitelist(), egress: loadEgress(), managed: managedConfig().config?.security?.egress, ctx });
}

/** Read-side: is this URL allowed without asking? (Verdict only - see egressDecisionDetailed for the entry.) */
export function egressDecision(url: string, ctx?: EgressContext): EgressVerdict {
  return egressDecisionDetailed(url, ctx).verdict;
}
/** Write-side: persist the user's choice (allow-once/deny are no-ops on disk). */
export function recordEgress(url: string, choice: EgressChoice): void { saveEgress(applyEgressChoice(loadEgress(), url, choice)); }
