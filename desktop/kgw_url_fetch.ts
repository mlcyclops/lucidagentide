// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_url_fetch.ts - P-WORLDS.KG11 (ADR-0716): fetch ONE public web page as text for a grooming pass.
//
// The user names a page; the engine fetches it. So this is a server-side request on a user-typed URL, and every
// guard is fail-closed (invariant 3): http(s) only, no credentials in the URL, ports 80 and 443 only, and the host
// must resolve ONLY to public addresses (loopback, private RFC 1918 and fc00::/7, link-local, CGNAT, multicast,
// unspecified and reserved ranges are refused, IPv4-mapped and NAT64 forms included). Every resolved address is
// checked, and the request goes to a checked address (the URL's host is pinned to it; the Host header, the TLS
// server name and the certificate check keep the real name), so a second DNS answer cannot swap in an internal one.
// Redirects are followed by hand, at most 3, each re-validated from scratch. The body is capped (2 MB by default)
// and typed (HTML, plain text, Markdown, JSON); the whole fetch has one deadline (15 s by default). HTML becomes
// plain text. The text is untrusted: the groom runner scans it before any prompt.

import { lookup } from "node:dns/promises";
import { checkServerIdentity } from "node:tls";

export interface SafeFetchOptions {
  maxBytes?: number;
  timeoutMs?: number;
  /** Every address the host resolves to (default: the system resolver, all families). */
  resolve?: (host: string) => Promise<string[]>;
  fetch?: typeof fetch;
}
export type SafeFetchResult = { ok: true; text: string; title: string; finalUrl: string } | { ok: false; reason: string };

export const URL_FETCH_DEFAULTS = { maxBytes: 2 * 1024 * 1024, timeoutMs: 15_000, redirects: 3 } as const;
const TEXT_TYPES: ReadonlySet<string> = new Set(["text/html", "text/plain", "text/markdown", "application/json"]);
const REDIRECTS: ReadonlySet<number> = new Set([301, 302, 303, 307, 308]);

// ---- addresses ----

function parseV4(s: string): number[] | null {
  if (!/^\d{1,3}(?:\.\d{1,3}){3}$/.test(s)) return null;
  const parts = s.split(".").map(Number);
  return parts.every((n) => n <= 255) ? parts : null;
}

/** Eight 16-bit groups, or null. Accepts brackets, a zone suffix and an embedded IPv4 tail. */
function parseV6(raw: string): number[] | null {
  let s = raw.toLowerCase();
  if (s.startsWith("[") && s.endsWith("]")) s = s.slice(1, -1);
  const zone = s.indexOf("%");
  if (zone >= 0) s = s.slice(0, zone);
  if (!s.includes(":")) return null;
  if (s.includes(".")) {
    const cut = s.lastIndexOf(":");
    const v4 = parseV4(s.slice(cut + 1));
    if (!v4) return null;
    s = `${s.slice(0, cut + 1)}${((v4[0]! << 8) | v4[1]!).toString(16)}:${((v4[2]! << 8) | v4[3]!).toString(16)}`;
  }
  const halves = s.split("::");
  if (halves.length > 2) return null;
  const groups = (h: string): string[] => (h ? h.split(":") : []);
  const head = groups(halves[0] ?? "");
  const tail = halves.length === 2 ? groups(halves[1] ?? "") : [];
  const fill = halves.length === 2 ? 8 - head.length - tail.length : 0;
  if (halves.length === 2 ? fill < 1 : head.length !== 8) return null;
  const all = [...head, ...Array<string>(fill).fill("0"), ...tail];
  if (!all.every((g) => /^[0-9a-f]{1,4}$/.test(g))) return null;
  return all.map((g) => parseInt(g, 16));
}

function v4Reason(o: readonly number[]): string | null {
  const [a = 0, b = 0, c = 0] = o;
  if (a === 0) return "an unspecified address";
  if (a === 127) return "a loopback address";
  if (a === 10 || (a === 172 && b >= 16 && b <= 31) || (a === 192 && b === 168)) return "a private network address";
  if (a === 169 && b === 254) return "a link-local address";
  if (a === 100 && b >= 64 && b <= 127) return "a carrier-grade NAT address";
  if (a >= 224 && a <= 239) return "a multicast address";
  if (a >= 240) return "a reserved address";
  if ((a === 192 && b === 0 && (c === 0 || c === 2)) || (a === 198 && (b === 18 || b === 19)) || (a === 198 && b === 51 && c === 100) || (a === 203 && b === 0 && c === 113)) return "a reserved address";
  return null;
}

function v4Of(hi: number, lo: number): number[] {
  return [hi >> 8, hi & 0xff, lo >> 8, lo & 0xff];
}

function v6Reason(g: readonly number[]): string | null {
  const [g0 = 0, g1 = 0, g2 = 0, g3 = 0, g4 = 0, g5 = 0, g6 = 0, g7 = 0] = g;
  const zeroTo = (n: number): boolean => g.slice(0, n).every((x) => x === 0);
  if (zeroTo(8)) return "an unspecified address";
  if (zeroTo(7) && g7 === 1) return "a loopback address";
  if (zeroTo(5) && g5 === 0xffff) return v4Reason(v4Of(g6, g7)); // IPv4-mapped
  if (zeroTo(4) && g4 === 0xffff && g5 === 0) return "a reserved address"; // IPv4-translated (::ffff:0:0/96)
  if (g0 === 0x64 && g1 === 0xff9b && g2 === 1) return "a reserved address"; // local-use translation prefix (RFC 8215)
  if (zeroTo(6)) return "a reserved address"; // IPv4-compatible (deprecated)
  if (g0 === 0x64 && g1 === 0xff9b && g2 === 0 && g3 === 0 && g4 === 0 && g5 === 0) return v4Reason(v4Of(g6, g7)); // NAT64
  if (g0 === 0x2002) return v4Reason(v4Of(g1, g2)); // 6to4
  if ((g0 & 0xfe00) === 0xfc00) return "a private network address";
  if ((g0 & 0xffc0) === 0xfe80) return "a link-local address";
  if ((g0 & 0xffc0) === 0xfec0) return "a site-local address";
  if ((g0 & 0xff00) === 0xff00) return "a multicast address";
  if (g0 === 0x2001 && (g1 === 0 || g1 === 0xdb8)) return "a reserved address"; // Teredo, documentation
  if (g0 === 0x100 && g1 === 0 && g2 === 0 && g3 === 0) return "a reserved address"; // discard-only
  return null;
}

/** PURE: why an address may not be fetched ("a loopback address", ...), or null for a public one. Anything that is
 *  not an IP address is refused too. */
export function blockedAddress(ip: string): string | null {
  const v4 = parseV4(ip);
  if (v4) return v4Reason(v4);
  const v6 = parseV6(ip);
  if (v6) return v6Reason(v6);
  return "not an IP address";
}

// ---- HTML to text ----

const NAMED: Readonly<Record<string, string>> = {
  amp: "&", lt: "<", gt: ">", quot: "\"", apos: "'", nbsp: " ", copy: "\u00a9", reg: "\u00ae", trade: "\u2122",
  hellip: "\u2026", mdash: "\u2014", ndash: "\u2013", lsquo: "\u2018", rsquo: "\u2019", ldquo: "\u201c", rdquo: "\u201d",
  laquo: "\u00ab", raquo: "\u00bb", middot: "\u00b7", bull: "\u2022", deg: "\u00b0", times: "\u00d7",
};

function decodeEntities(s: string): string {
  return s.replace(/&(#x[0-9a-f]{1,6}|#\d{1,7}|[a-z]{2,8});/gi, (m, body: string) => {
    if (body[0] === "#") {
      const n = body[1] === "x" || body[1] === "X" ? parseInt(body.slice(2), 16) : parseInt(body.slice(1), 10);
      return n > 0 && n <= 0x10ffff && !(n >= 0xd800 && n <= 0xdfff) ? String.fromCodePoint(n) : "\ufffd";
    }
    return NAMED[body.toLowerCase()] ?? m;
  });
}

const BLOCK_TAG = /<\/?(?:p|div|br|li|ul|ol|dl|dt|dd|h[1-6]|tr|td|th|table|section|article|header|footer|nav|aside|main|blockquote|pre|hr|figure|figcaption)\b[^>]*>/gi;

/** PURE: readable text and the title of an HTML page: comments, scripts, styles, the head and the title removed, block tags
 *  become line breaks, every other tag is stripped, entities decoded, whitespace collapsed. */
export function htmlToText(html: string): { text: string; title: string } {
  const title = decodeEntities((/<title\b[^>]*>([\s\S]*?)<\/title\s*>/i.exec(html)?.[1] ?? "").replace(/<[^>]*>/g, " ")).replace(/\s+/g, " ").trim();
  const body = html
    .replace(/<!--[\s\S]*?(?:-->|$)/g, " ")
    .replace(/<(script|style|noscript|template|svg|head|title|iframe|object)\b[\s\S]*?<\/\1\s*>/gi, " ")
    .replace(/<(?:script|style)\b[\s\S]*$/i, " ")
    .replace(BLOCK_TAG, "\n")
    .replace(/<[^>]*>/g, " ");
  const text = decodeEntities(body)
    .split("\n")
    .map((l) => l.replace(/[^\S\n]+/g, " ").trim())
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  return { text, title };
}

// ---- the fetch ----

type Checked = { ok: true; url: URL; address: string; literal: boolean } | { ok: false; reason: string };

function refuse(reason: string): { ok: false; reason: string } {
  return { ok: false, reason };
}

async function defaultResolve(host: string): Promise<string[]> {
  return (await lookup(host, { all: true, verbatim: true })).map((a) => a.address);
}

/** Reject when `signal` aborts first (the resolver takes no signal of its own). */
function untilAbort<T>(p: Promise<T>, signal: AbortSignal): Promise<T> {
  if (signal.aborted) return Promise.reject(new Error("aborted"));
  const { promise, resolve, reject } = Promise.withResolvers<T>();
  const onAbort = (): void => reject(new Error("aborted"));
  signal.addEventListener("abort", onAbort, { once: true });
  p.then((v) => { signal.removeEventListener("abort", onAbort); resolve(v); }, (e: unknown) => { signal.removeEventListener("abort", onAbort); reject(e); });
  return promise;
}

/** Validate one URL from scratch: scheme, credentials, port, and every address its host resolves to. */
async function check(raw: string, resolve: (host: string) => Promise<string[]>, signal: AbortSignal): Promise<Checked> {
  let url: URL;
  try { url = new URL(raw); } catch { return refuse("That is not a web address."); }
  if (url.protocol !== "http:" && url.protocol !== "https:") return refuse("Only http and https web pages can be fetched.");
  if (url.username || url.password) return refuse("A web address with a user name or password in it is not fetched.");
  if (url.port !== "" && url.port !== "80" && url.port !== "443") return refuse("Only web pages on the standard ports (80 and 443) are fetched.");
  const host = url.hostname;
  if (!host) return refuse("That web address has no host.");
  const literal = parseV4(host) !== null || host.startsWith("[");
  let addresses: string[];
  if (literal) addresses = [host.replace(/^\[|\]$/g, "")];
  else {
    try { addresses = await untilAbort(resolve(host), signal); }
    catch (e) {
      if (signal.aborted) throw e;
      return refuse(`${host} could not be found.`);
    }
  }
  if (!addresses.length) return refuse(`${host} could not be found.`);
  for (const a of addresses) {
    const why = blockedAddress(a);
    if (why) return refuse(`${host} points to ${why}, so it is not fetched. Only public web pages are.`);
  }
  return { ok: true, url, address: addresses[0]!, literal };
}

/** A request pinned to a checked address: the URL with the address in place of the name, the Host header, and for
 *  https the name as TLS server name and certificate identity. The one way LUCID dials a checked address with fetch. */
export interface PinnedRequest { url: string; host: string; tls?: BunFetchRequestInit["tls"] }
export function pinnedRequest(url: URL, address: string): PinnedRequest {
  const u = new URL(url.toString());
  const name = url.hostname;
  const literal = name === address || name === `[${address}]`;
  u.hostname = address.includes(":") ? `[${address}]` : address;
  // An address the URL cannot hold (one with a zone, `fe80::1%2`) leaves the name in place: never send that.
  if (!literal && u.hostname === name) throw new Error(`${address} cannot be put in a web address`);
  return {
    url: u.toString(),
    host: url.host,
    ...(url.protocol === "https:" && !literal
      ? { tls: { serverName: name, checkServerIdentity: (_host: string, cert: Parameters<typeof checkServerIdentity>[1]) => checkServerIdentity(name, cert) } }
      : {}),
  };
}

/** A request sent to a checked address goes there directly: a proxy from the environment would get the address, not
 *  the name its NO_PROXY list names. */
const DIRECT = { proxy: false } as unknown as BunFetchRequestInit;

/** Connect errors: nothing was sent, so the next checked address may be tried. */
const NOT_CONNECTED = new Set(["ECONNREFUSED", "ENETUNREACH", "EHOSTUNREACH", "EADDRNOTAVAIL", "ConnectionRefused", "FailedToOpenSocket", "NetworkUnreachable", "HostUnreachable"]);

/** Send `init` to `url` at the checked `addresses`, in order: the next one is tried only when the connection could not
 *  be made (nothing was sent). The name stays the Host and the TLS server name; no proxy from the environment is used. */
export async function fetchPinned(url: URL, addresses: readonly string[], init: BunFetchRequestInit, fetchImpl: typeof fetch = fetch): Promise<Response> {
  for (let i = 0; ; i++) {
    let p: PinnedRequest;
    try { p = pinnedRequest(url, addresses[i]!); } catch (e) {
      if (i + 1 >= addresses.length) throw e;
      continue; // an address the URL cannot hold: nothing was sent
    }
    try {
      return await fetchImpl(p.url, { ...init, ...DIRECT, headers: { ...(init.headers as Record<string, string> | undefined), host: p.host }, ...(p.tls && { tls: p.tls }) });
    } catch (e) {
      const code = (e as { code?: unknown } | null)?.code;
      if (i + 1 >= addresses.length || !(typeof code === "string" && NOT_CONNECTED.has(code))) throw e;
    }
  }
}

function requestInit(p: PinnedRequest, signal: AbortSignal): BunFetchRequestInit {
  return {
    ...DIRECT,
    method: "GET",
    redirect: "manual",
    signal,
    headers: {
      host: p.host,
      accept: "text/html, text/plain, text/markdown, application/json;q=0.9",
      "user-agent": "LUCID-Knowledge-World/1 (grooming one page the user asked for)",
    },
    ...(p.tls && { tls: p.tls }),
  };
}

/** The body, or null when it is larger than `max` (the stream is cancelled at once). */
async function readCapped(res: Response, max: number): Promise<Uint8Array | null> {
  if (!res.body) return new Uint8Array(0);
  const reader = res.body.getReader();
  const chunks: Uint8Array[] = [];
  let total = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    total += value.byteLength;
    if (total > max) { void reader.cancel().catch(() => {}); return null; }
    chunks.push(value);
  }
  const out = new Uint8Array(total);
  let at = 0;
  for (const c of chunks) { out.set(c, at); at += c.byteLength; }
  return out;
}

function decode(bytes: Uint8Array, charset: string | undefined): string {
  // A label the page sent: an unknown one throws, and utf-8 is used. (Node's types list only the labels it knows.)
  const label = (charset || "utf-8") as ConstructorParameters<typeof TextDecoder>[0];
  try { return new TextDecoder(label).decode(bytes); }
  catch { return new TextDecoder("utf-8").decode(bytes); }
}

function mb(n: number): string {
  return n >= 1024 * 1024 ? `${Math.round(n / (1024 * 1024))} MB` : `${Math.round(n / 1024)} KB`;
}

/** Fetch one public page as text. Never throws: every refusal and failure is a one-line reason. */
export async function safeFetchText(url: string, o: SafeFetchOptions = {}): Promise<SafeFetchResult> {
  const maxBytes = o.maxBytes ?? URL_FETCH_DEFAULTS.maxBytes;
  const timeoutMs = o.timeoutMs ?? URL_FETCH_DEFAULTS.timeoutMs;
  const resolve = o.resolve ?? defaultResolve;
  const doFetch = o.fetch ?? fetch;
  const ctl = new AbortController();
  const timer = setTimeout(() => ctl.abort(), timeoutMs);
  try {
    let current = url;
    for (let hop = 0; ; hop++) {
      const c = await check(current, resolve, ctl.signal);
      if (!c.ok) return c;
      const p = pinnedRequest(c.url, c.address);
      const res = await doFetch(p.url, requestInit(p, ctl.signal));
      if (REDIRECTS.has(res.status)) {
        void res.body?.cancel().catch(() => {});
        const location = res.headers.get("location");
        if (!location) return refuse("The page redirected without saying where.");
        if (hop >= URL_FETCH_DEFAULTS.redirects) return refuse(`The page redirected more than ${URL_FETCH_DEFAULTS.redirects} times.`);
        try { current = new URL(location, c.url).toString(); } catch { return refuse("The page redirected to an address that is not valid."); }
        continue;
      }
      if (!res.ok) { void res.body?.cancel().catch(() => {}); return refuse(`The page answered with status ${res.status}.`); }
      const type = (res.headers.get("content-type") ?? "").toLowerCase();
      const media = type.split(";")[0]?.trim() ?? "";
      if (!TEXT_TYPES.has(media)) {
        void res.body?.cancel().catch(() => {});
        return refuse(`That page is ${media || "of an unknown type"}; only web pages, plain text, Markdown and JSON are read.`);
      }
      const declared = Number(res.headers.get("content-length") ?? "");
      if (Number.isFinite(declared) && declared > maxBytes) { void res.body?.cancel().catch(() => {}); return refuse(`That page is over the ${mb(maxBytes)} limit.`); }
      const bytes = await readCapped(res, maxBytes);
      if (!bytes) return refuse(`That page is over the ${mb(maxBytes)} limit.`);
      const charset = /charset\s*=\s*"?([\w.:-]+)"?/.exec(type)?.[1];
      const raw = decode(bytes, charset);
      const fallback = `${c.url.host}${c.url.pathname === "/" ? "" : c.url.pathname}`;
      if (media === "text/html") {
        const h = htmlToText(raw);
        return { ok: true, text: h.text, title: h.title || fallback, finalUrl: c.url.toString() };
      }
      return { ok: true, text: raw.replace(/\r\n?/g, "\n").trim(), title: fallback, finalUrl: c.url.toString() };
    }
  } catch (e) {
    if (ctl.signal.aborted) return refuse(`The page did not answer within ${Math.round(timeoutMs / 1000)} s.`);
    return refuse(`The page could not be fetched (${(e instanceof Error ? e.message : String(e)).replace(/\s+/g, " ").slice(0, 160)}).`);
  } finally {
    clearTimeout(timer);
  }
}
