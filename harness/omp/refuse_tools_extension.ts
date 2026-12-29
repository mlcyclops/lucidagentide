// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/omp/refuse_tools_extension.ts - for a session that gets text and returns text: whatever tool omp has there,
// no call of it runs.

export default function refuseTools(pi: { on(event: "tool_call", handler: () => { block: true; reason: string }): void }): void {
  pi.on("tool_call", () => ({ block: true, reason: "This session answers with text only. No tool runs here." }));
}
