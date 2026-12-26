// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden data for the Connectors cards (native/crates/lucid-ui/src/areas/settings/cards/mcp_quick.rs).
// Runs the TypeScript spec (desktop/renderer/mcp_catalog.ts) and writes:
//   catalog.json: the community catalog and category labels the Quick connect card embeds;
//   golden.json:  catalogEntryIsOfficial, configuredFor and normalizeOrgCatalog results the tests assert.
//   bun native/fixtures/lucid-ui/settings/connectors/gen.ts

import { writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import {
  catalogEntryIsOfficial,
  configuredFor,
  MCP_CATEGORY_LABEL,
  MCP_COMMUNITY_CATALOG,
  MCP_OAUTH_HINT,
  normalizeOrgCatalog,
} from "../../../../../desktop/renderer/mcp_catalog.ts";

const here = dirname(new URL(import.meta.url).pathname);
const put = (name: string, v: unknown): void => writeFileSync(join(here, name), `${JSON.stringify(v, null, 2)}\n`);

put("catalog.json", { labels: MCP_CATEGORY_LABEL, oauthHint: MCP_OAUTH_HINT, entries: MCP_COMMUNITY_CATALOG });

const orgRaw: unknown[] = [
  { name: "Internal Tools", url: "https://mcp.corp.example.com/mcp", docsUrl: "https://docs.corp.example.com/mcp", category: "developer", auth: "token", vendor: "Corp IT", note: "  Our tools.  " },
  { id: "Wiki!!", name: "Wiki", url: "https://Wiki.Example.COM./sse", transport: "sse", category: "bogus", auth: "bogus" },
  { name: "Plain http", url: "http://mcp.example.com/mcp" },
  { name: "Creds", url: "https://user:pw@mcp.example.com/mcp" },
  { name: "", url: "https://noname.example.com/mcp" },
  { name: "Wiki", url: "https://dup.example.com/mcp" },
  { name: "Port", url: "https://mcp.example.com:8443/mcp", docsUrl: "ftp://x.example.com", verifiedOn: "2026-01-02" },
  { name: "Same host", url: "https://tools.example.org/mcp", docsUrl: "https://tools.example.org/docs", auth: "none", category: "data" },
  "not an object",
  null,
  ["array"],
];
const servers = [
  { url: "HTTPS://API.GITHUBCOPILOT.COM/mcp/", enabled: false },
  { url: "https://mcp.notion.com/mcp?x=1", enabled: true },
];
put("golden.json", {
  official: MCP_COMMUNITY_CATALOG.map((e) => [e.id, catalogEntryIsOfficial(e)]),
  orgRaw,
  org: normalizeOrgCatalog(orgRaw).map((e) => ({ ...e, official: catalogEntryIsOfficial(e) })),
  servers,
  configured: MCP_COMMUNITY_CATALOG.map((e) => [e.id, servers.findIndex((s) => s === configuredFor(e, servers))]),
});
