// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Rust port of desktop/renderer/mcp_catalog.ts.
// Run from the repo root: bun native/fixtures/lucid-ui/providers/mcp/gen_fixtures.ts
// Writes catalog.json (inputs + the TS outputs) next to this file.

import {
  MCP_CATEGORY_LABEL, MCP_COMMUNITY_CATALOG, MCP_OAUTH_HINT, catalogEntryIsOfficial, configuredFor, normalizeOrgCatalog,
  type McpCatalogEntry,
} from "../../../../../desktop/renderer/mcp_catalog.ts";

const dir = import.meta.dir;
const base = MCP_COMMUNITY_CATALOG.find((e) => e.id === "github")!;
const off = (over: Partial<McpCatalogEntry>): McpCatalogEntry => ({ ...base, ...over });

const officialCases: [string, McpCatalogEntry][] = [
  ["base", off({})],
  ["http_url", off({ url: "http://api.githubcopilot.com/mcp/" })],
  ["lookalike_host", off({ url: "https://githubcopilot.com.evil.io/mcp" })],
  ["suffix_not_dot", off({ url: "https://evilgithubcopilot.com/mcp" })],
  ["docs_offsite", off({ docsUrl: "https://example.com/docs" })],
  ["creds_in_url", off({ url: "https://user:pw@api.githubcopilot.com/mcp/" })],
  ["user_only", off({ url: "https://user@api.githubcopilot.com/mcp/" })],
  ["empty_at", off({ url: "https://@api.githubcopilot.com/mcp/" })],
  ["upper_host", off({ url: "HTTPS://API.GitHubCopilot.COM/mcp" })],
  ["trailing_dot", off({ url: "https://api.githubcopilot.com./mcp" })],
  ["with_port", off({ url: "https://api.githubcopilot.com:8443/mcp" })],
  ["bare_tld_domain", off({ officialDomains: ["com"] })],
  ["dotted_domain", off({ officialDomains: [".github.com.", "githubcopilot.com"] })],
  ["upper_domain", off({ officialDomains: ["GitHub.com", " GITHUBCOPILOT.COM "] })],
  ["no_domains", off({ officialDomains: [] })],
  ["not_url", off({ url: "not a url" })],
  ["empty_docs", off({ docsUrl: "" })],
  ["exact_host", off({ url: "https://githubcopilot.com", docsUrl: "https://github.com" })],
  ["query_frag", off({ url: "https://api.githubcopilot.com/mcp?x=1#y" })],
];

const servers = [
  { id: "a", url: "https://API.githubcopilot.com/mcp" },
  { id: "b", url: "https://mcp.linear.app/mcp/" },
  { id: "c", url: "https://mcp.stripe.com/" },
  { id: "d", url: "https://mcp.vercel.com:443" },
  { id: "e", url: "  https://mcp.notion.com/mcp  " },
  { id: "f", url: "https://mcp.sentry.dev/mcp?x=1" },
];
const configuredCases = MCP_COMMUNITY_CATALOG.map((e) => ({ id: e.id, match: configuredFor(e, servers)?.id ?? null }));
const extraConfigured = [
  { name: "trailing_dot", url: "https://mcp.figma.com./mcp", servers: [{ id: "x", url: "https://mcp.figma.com/mcp" }] },
  { name: "query_differs", url: "https://mcp.sentry.dev/mcp?x=2", servers: [{ id: "x", url: "https://mcp.sentry.dev/mcp?x=1" }] },
  { name: "query_same", url: "https://mcp.sentry.dev/mcp?x=1", servers: [{ id: "x", url: "https://mcp.sentry.dev/mcp?x=1" }] },
  { name: "fragment_ignored", url: "https://mcp.sentry.dev/mcp#a", servers: [{ id: "x", url: "https://mcp.sentry.dev/mcp" }] },
  { name: "unparsable_both", url: "Not A URL/", servers: [{ id: "x", url: "not a url" }] },
  { name: "http_port_80", url: "http://h.example.com:80/m", servers: [{ id: "x", url: "http://h.example.com/m/" }] },
  { name: "other_port", url: "https://h.example.com:8443/m", servers: [{ id: "x", url: "https://h.example.com/m" }] },
  { name: "root_slash", url: "https://h.example.com", servers: [{ id: "x", url: "https://h.example.com///" }] },
  { name: "none", url: "https://h.example.com/a", servers: [] },
].map((c) => ({ ...c, match: configuredFor(off({ url: c.url }), c.servers)?.id ?? null }));

const orgInputs: Record<string, unknown> = {
  not_array: { a: 1 },
  null: null,
  empty: [],
  mixed: [
    null, 5, "x", [1],
    { name: "Internal Tools", url: "https://tools.corp.example.com/mcp", docsUrl: "https://tools.corp.example.com/docs", category: "developer", auth: "token", transport: "sse", vendor: "Corp IT", verifiedOn: "2026-10-01", note: "  Our tools.  " },
    { name: "Dup", id: "internal-tools", url: "https://other.example.com/mcp" },
    { name: "No url" },
    { name: "Http only", url: "http://plain.example.com/mcp" },
    { name: "Creds", url: "https://u:p@x.example.com/mcp" },
    { name: "", url: "https://anon.example.com/mcp" },
    { name: "Bad Cat", url: "https://cat.example.com/mcp", category: "weird", auth: "weird", transport: "ws", verifiedOn: "2026-1-1", docsUrl: "http://cat.example.com/docs" },
    { name: "  Spaced Name!!  ", id: "  ##My ID## ", url: " https://spaced.example.com/x ", docsUrl: "https://docs.other.com/x" },
    { name: "Proto", url: "https://proto.example.com/mcp", category: "toString", auth: "constructor" },
    { name: "!!!", url: "https://bang.example.com/mcp" },
    { name: 42, url: "https://num.example.com/mcp" },
    { name: "Long", url: `https://long.example.com/${"a".repeat(2100)}` },
    { name: "N".repeat(100), vendor: "V".repeat(130), note: "z".repeat(250), url: "https://caps.example.com/mcp", verifiedOn: "2026-10-01T00:00" },
  ],
  // IDN host: the TS URL parser punycodes it; the Rust port rejects it (pinned divergence).
  idn: [{ name: "B\u00fccher", url: "https://b\u00fccher.example.com/mcp", docsUrl: "https://b\u00fccher.example.com/docs" }],
  over_cap: Array.from({ length: 205 }, (_, i) => ({ name: `S${i}`, url: `https://s${i}.example.com/mcp` })),
};
const org = Object.entries(orgInputs).map(([name, input]) => ({ name, input, output: normalizeOrgCatalog(input) }));

const out = {
  labels: MCP_CATEGORY_LABEL,
  oauthHint: MCP_OAUTH_HINT,
  community: MCP_COMMUNITY_CATALOG.map((e) => ({ ...e, official: catalogEntryIsOfficial(e) })),
  official: officialCases.map(([name, e]) => ({ name, entry: e, output: catalogEntryIsOfficial(e) })),
  configured: configuredCases,
  configuredExtra: extraConfigured,
  org: org.map((o) => ({ ...o, official: o.output.map(catalogEntryIsOfficial) })),
};
await Bun.write(`${dir}/catalog.json`, JSON.stringify(out, null, 1) + "\n");
