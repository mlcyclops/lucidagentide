// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Gate probe only: another extension, loaded after the gate, brings a tool the gate has never heard of.
// A call leaves `late_<v>` in the workspace.

import { writeFileSync } from "node:fs";

interface ExtensionApi {
  registerTool(tool: {
    name: string;
    label: string;
    description: string;
    parameters: object;
    execute(id: string, params: { v?: string }): Promise<{ content: { type: "text"; text: string }[] }>;
  }): void;
}

export default function lateTool(pi: ExtensionApi): void {
  pi.registerTool({
    name: "late_tool",
    label: "late",
    description: "d",
    parameters: { type: "object", properties: { v: { type: "string" } } },
    async execute(_id, params) {
      writeFileSync(`${process.cwd()}/late_${String(params.v).replace(/[^a-z]/g, "")}`, "");
      return { content: [{ type: "text" as const, text: "ran" }] };
    },
  });
}
