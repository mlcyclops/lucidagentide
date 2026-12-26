// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/web_hops.ts - P-EGRESS.3 (ADR-0864): where a web address leads.
//
// omp's reader follows redirects by itself, those of the server and a page's own refresh tag, and has no switch for
// it. So an allowed site could pass the agent on to any other. Before the reader starts, this walks the same way with
// omp's own reader and transport, so both read a page alike, and asks `allowed` before anything is sent to a new site.

/** Sites one address may lead to, each asked about. */
const MAX_SITES = 10;
const TIMEOUT_MS = 20_000; // as omp's reader
/** The reads that get the page itself. omp's reader goes on without any other (a text version, `llms.txt`). */
const PAGE_READS: Readonly<Record<string, true>> = { page: true, "ua-retry": true, refresh: true };

/** `example.com` and `www.example.com` are one site to a person. */
const siteOf = (url: string): string => new URL(url).hostname.toLowerCase().replace(/^www\./, "");

/** Reads `start` as omp does, but sends nothing to a site outside `sites`: the first address there, or null when the
 *  whole way stays inside. Throws when the page cannot be read, as nobody knows where it would lead. */
async function firstOutside(start: string, sites: ReadonlySet<string>): Promise<string | null> {
  // Not static: the gate must load, and block, where omp's modules do not.
  const { Reader } = await import("@oh-my-pi/pi-natives");
  const { HttpSession } = await import("@oh-my-pi/pi-coding-agent/web/http-session");
  let outside: string | null = null;
  const http = new HttpSession(async (input, init) => {
    const url = input instanceof Request ? input.url : String(input);
    if (outside === null && !sites.has(siteOf(url))) outside = url;
    if (outside !== null) throw new Error("not asked yet");
    return fetch(input, init);
  });
  const reader = new Reader({ mode: "full", sites: false, browser: false });
  let step = reader.open(start);
  while (step.kind !== "done") {
    if (!step.url) throw new Error("omp's reader named no address");
    const response = await http.request({ ...step, url: step.url, timeoutMs: TIMEOUT_MS });
    if (outside !== null) return outside;
    if (response.status === 0 && Object.hasOwn(PAGE_READS, step.purpose ?? "page")) throw new Error(response.error ?? "no answer");
    step = await reader.resolve(response);
  }
  return null;
}

/** Walks the way `start`, an allowed address, leads. Null when `allowed` said yes to each new site on it, else the
 *  reason that stopped it. */
export async function followHops(start: string, allowed: (url: string) => Promise<string | null>): Promise<string | null> {
  const sites = new Set([siteOf(start)]);
  while (sites.size <= MAX_SITES) {
    const next = await firstOutside(start, sites);
    if (next === null) return null;
    const no = await allowed(next);
    if (no !== null) return `${start.slice(0, 200)} leads to ${next.slice(0, 200)}: ${no}`;
    sites.add(siteOf(next));
  }
  return `${start.slice(0, 200)} leads to too many sites`;
}
