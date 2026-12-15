// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/release_sites_check.ts - docs/RELEASING.md step 5: after a stable release, every live site names the new
// version, and no marketing page shows an add-on price (prices live only behind Show price on the store's sales pages).
//
//   bun tools/release_sites_check.ts
//
// Reads APP_VERSION from desktop/version.ts, fetches each page with a cache-busting query, and exits 1 on any miss.

import { APP_VERSION } from "../desktop/version.ts";

interface Page {
  url: string;
  /** The page must contain `v<version>` (or the bare version for JSON-LD and llms.txt). */
  version: boolean;
  /** A marketing page: no add-on price may appear. */
  noPrices: boolean;
}

const PAGES: readonly Page[] = [
  { url: "https://lucid-agents.com/", version: true, noPrices: true },
  { url: "https://lucid-agents.com/learn.html", version: true, noPrices: true },
  { url: "https://lucid-agents.com/llms.txt", version: true, noPrices: true },
  { url: "https://docs.lucid-agents.com/get-started/install-windows/", version: true, noPrices: true },
  { url: "https://docs.lucid-agents.com/get-started/install-linux/", version: true, noPrices: true },
  { url: "https://techlead187.com/", version: true, noPrices: true },
  { url: "https://techlead187.com/llms.txt", version: true, noPrices: true },
];

/** Add-on prices: a dollar amount with cents of .99, or a dollar amount followed by "/mo" or "/month" (a
 *  subscription). The figures themselves live only in the add-on price book (ADR-0811). */
const ADDON_PRICE = /\$\d{1,4}(?:\.99\b|(?:\.\d\d)?\s*\/\s*(?:mo|month)\b)/g;

const failures: string[] = [];

async function fetchText(url: string): Promise<string> {
  const res = await fetch(`${url}${url.includes("?") ? "&" : "?"}release-check=${Date.now()}`, { redirect: "follow" });
  if (!res.ok) throw new Error(`HTTP ${res.status}`);
  return res.text();
}

for (const page of PAGES) {
  let text: string;
  try {
    text = await fetchText(page.url);
  } catch (e) {
    failures.push(`${page.url}: could not fetch (${(e as Error).message})`);
    continue;
  }
  if (page.version && !text.includes(APP_VERSION)) failures.push(`${page.url}: does not name ${APP_VERSION}`);
  if (page.noPrices) {
    const prices = [...new Set(text.match(ADDON_PRICE) ?? [])];
    if (prices.length) failures.push(`${page.url}: shows add-on prices ${prices.slice(0, 5).join(", ")}`);
  }
  console.log(`checked ${page.url}`);
}

// /releases/latest/download/<file> (the README, website and docs buttons) resolves to GitHub's Latest release: the
// version tag itself, or the rolling `latest` release that the publish_latest dispatch names "LUCID <version> ...".
const latest = await fetch("https://api.github.com/repos/mlcyclops/lucidagentide/releases/latest", {
  headers: { accept: "application/vnd.github+json" },
}).then((r) => (r.ok ? (r.json() as Promise<{ tag_name?: string; name?: string }>) : null)).catch(() => null);
const latestLabel = `${latest?.tag_name ?? "unknown"} (${latest?.name ?? "no name"})`;
const latestIsCurrent = latest?.tag_name === `v${APP_VERSION}` || (latest?.tag_name === "latest" && new RegExp(`\\b${APP_VERSION.replaceAll(".", "\\.")}\\b`).test(latest.name ?? ""));
if (!latestIsCurrent) failures.push(`GitHub latest release is ${latestLabel}, not ${APP_VERSION}`);
else console.log(`checked GitHub latest release ${latestLabel}`);

if (failures.length) {
  console.error(`\nrelease sites: ${failures.length} problem(s) for v${APP_VERSION}`);
  for (const f of failures) console.error(`  - ${f}`);
  process.exit(1);
}
console.log(`\nrelease sites: every page names v${APP_VERSION} and no marketing page shows an add-on price`);
