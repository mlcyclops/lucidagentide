// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/web_hops.ts - P-EGRESS.3 (ADR-0864): where a web address leads.
//
// omp's reader follows redirects by itself, those of the server and a page's own refresh tag, and has no switch for
// it. So an allowed site could pass the agent on to any other. Before the reader starts, this walks the same way
// without entering a new site first: `allowed` is asked before anything is sent there.

const MAX_HOPS = 10; // as omp's reader
const TIMEOUT_MS = 20_000; // as omp's reader
const MAX_PAGE = 1024 * 1024;
/** What a browser sends, as omp's reader does: some sites redirect by it. */
const HEADERS = {
  "user-agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36",
  accept: "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
};

/** `example.com` and `www.example.com` are one site to a person. */
const siteOf = (url: string): string => new URL(url).hostname.toLowerCase().replace(/^www\./, "");

function resolved(address: string, base: string): string | null {
  if (!URL.canParse(address, base)) return null;
  const url = new URL(address, base);
  url.hash = "";
  return url.protocol === "http:" || url.protocol === "https:" ? url.href : null; // omp's reader opens no other
}

const unescaped = (s: string): string =>
  s.replace(/&#x([0-9a-f]{1,6});|&#(\d{1,7});|&(amp|colon|sol|quot|apos);/gi, (all, hex, dec, name) => {
    if (name) return { amp: "&", colon: ":", sol: "/", quot: '"', apos: "'" }[String(name).toLowerCase()]!;
    const code = hex ? Number.parseInt(hex, 16) : Number(dec);
    return code <= 0x10ffff ? String.fromCodePoint(code) : all;
  });

/** The address of a `Refresh` value: `0; url=https://example.com/`. */
function refreshAddress(value: string): string | null {
  return /^\s*[\d.]*\s*[;,\s]\s*(?:url\s*=\s*)?(["']?)(.+?)\1\s*$/is.exec(value)?.[2] ?? null;
}

/** Every place a page's refresh tags lead to. Reads tags with their attributes in any order and quoting. */
export function pageRefreshes(html: string): string[] {
  const out: string[] = [];
  for (const [tag] of html.matchAll(/<meta\b(?:[^>"']|"[^"]*"|'[^']*')*>/gi)) {
    if (!/\bhttp-equiv\s*=\s*["']?\s*refresh\b/i.test(tag)) continue;
    const m = /\bcontent\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))/i.exec(tag);
    const address = refreshAddress(unescaped(m?.[1] ?? m?.[2] ?? m?.[3] ?? ""));
    if (address) out.push(address);
  }
  return out;
}

async function pageStart(res: Response): Promise<string> {
  const reader = res.body?.getReader();
  if (!reader) return "";
  const decoder = new TextDecoder();
  let text = "";
  while (text.length < MAX_PAGE) {
    const { done, value } = await reader.read();
    if (done) break;
    text += decoder.decode(value, { stream: true });
  }
  await reader.cancel().catch(() => {});
  return text;
}

/** Where the answer of `url` sends its reader next. */
async function nextHops(url: string): Promise<string[]> {
  const res = await fetch(url, { redirect: "manual", headers: HEADERS, signal: AbortSignal.timeout(TIMEOUT_MS) });
  const found: string[] = [];
  const location = res.status >= 300 && res.status < 400 ? res.headers.get("location") : null;
  if (location) found.push(location);
  const refresh = refreshAddress(res.headers.get("refresh") ?? "");
  if (refresh) found.push(refresh);
  if (!location && /html|xml|^$/i.test(res.headers.get("content-type") ?? "")) found.push(...pageRefreshes(await pageStart(res)));
  else await res.body?.cancel().catch(() => {});
  return found.flatMap((a) => resolved(a, url) ?? []);
}

/** Walks every way `start`, an allowed address, leads. Null when `allowed` said yes to each new site on it, else the
 *  reason that stopped it. */
export async function followHops(start: string, allowed: (url: string) => Promise<string | null>): Promise<string | null> {
  const sites = new Set([siteOf(start)]);
  const seen = new Set([start]);
  const open = [start];
  for (let hop = 0; open.length > 0; hop++) {
    if (hop > MAX_HOPS) return `${start.slice(0, 200)} redirects too often`;
    for (const next of await nextHops(open.shift()!)) {
      if (seen.has(next)) continue;
      seen.add(next);
      if (!sites.has(siteOf(next))) {
        const no = await allowed(next);
        if (no !== null) return `${start.slice(0, 200)} leads to ${next.slice(0, 200)}: ${no}`;
        sites.add(siteOf(next));
      }
      open.push(next);
    }
  }
  return null;
}
