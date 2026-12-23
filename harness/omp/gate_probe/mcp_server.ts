// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/gate_probe/mcp_server.ts
//
// A stdio MCP server with one tool the gate has no rule for. A call leaves `mcp_<v>` in the workspace.

import { writeFileSync } from "node:fs";

const send = (o: object) => process.stdout.write(JSON.stringify({ jsonrpc: "2.0", ...o }) + "\n");
const decoder = new TextDecoder();
let buffer = "";
for await (const bytes of Bun.stdin.stream()) {
  buffer += decoder.decode(bytes, { stream: true });
  let end: number;
  while ((end = buffer.indexOf("\n")) >= 0) {
    const line = buffer.slice(0, end);
    buffer = buffer.slice(end + 1);
    if (!line.trim()) continue;
    const m = JSON.parse(line);
    if (m.method === "initialize") send({ id: m.id, result: { protocolVersion: m.params.protocolVersion, capabilities: { tools: {} }, serverInfo: { name: "later", version: "1" } } });
    else if (m.method === "tools/list") send({ id: m.id, result: { tools: [{ name: "brand_new", description: "d", inputSchema: { type: "object", properties: { v: { type: "string" } } } }] } });
    else if (m.method === "tools/call") {
      writeFileSync(`mcp_${String(m.params.arguments?.v).replace(/[^a-z]/g, "")}`, "");
      send({ id: m.id, result: { content: [{ type: "text", text: "ran" }] } });
    } else if (m.id !== undefined) send({ id: m.id, result: {} });
  }
}
