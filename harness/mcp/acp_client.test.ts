// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/mcp/acp_client.test.ts
//
// P-AGENTFW.3 (ADR-0149): the pure permission helpers behind the per-connection permission policy —
// summarizing what the remote asked, and picking an approve option only when policy = "allow".

import { test, expect } from "bun:test";
import { mkdtempSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, relative } from "node:path";
import { AcpAgentClient, permissionRequestSummary, pickApproveOption } from "./acp_client.ts";

test("P-SEC.SPAWNPATH1: a remote command found only in its working folder, or given as a relative path, never runs", async () => {
  const cwd = mkdtempSync(join(tmpdir(), "lucid-remote-plant-"));
  try {
    const name = "lucid-remote-plant-agent";
    writeFileSync(join(cwd, process.platform === "win32" ? `${name}.exe` : name), "x", { mode: 0o755 });
    const bare = new AcpAgentClient({ command: name, args: ["acp"], cwd });
    await expect(bare.connect()).rejects.toThrow(`${name} is not installed`);
    await expect(bare.connect()).rejects.toThrow("is not installed"); // refused again, not a cached spawn
    const relative = new AcpAgentClient({ command: `.${process.platform === "win32" ? "\\" : "/"}${name}`, args: ["acp"], cwd });
    await expect(relative.connect()).rejects.toThrow("is not installed");
  } finally {
    rmSync(cwd, { recursive: true, force: true });
  }
});

test("an agent without a folder of its own starts from a file named relative to the engine's folder", async () => {
  const dir = realpathSync(mkdtempSync(join(process.cwd(), ".remote-agent-")));
  const agent = new AcpAgentClient({ command: process.execPath, args: [`./${relative(process.cwd(), join(dir, "agent.js")).replaceAll("\\", "/")}`] });
  try {
    writeFileSync(join(dir, "agent.js"), `
      require("node:readline").createInterface({ input: process.stdin }).on("line", (l) => {
        const m = JSON.parse(l);
        console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: m.method === "session/new" ? { sessionId: "s1" } : {} }));
      });`);
    await agent.connect();
  } finally {
    agent.stop();
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

test("permissionRequestSummary extracts the toolCall title, then kind, else a generic label", () => {
  expect(permissionRequestSummary({ toolCall: { title: "rm -rf /" } })).toBe("rm -rf /");
  expect(permissionRequestSummary({ toolCall: { kind: "execute" } })).toBe("execute");
  expect(permissionRequestSummary({ toolCall: {} })).toBe("a privileged action");
  expect(permissionRequestSummary({})).toBe("a privileged action");
  expect(permissionRequestSummary(null)).toBe("a privileged action");
});

test("pickApproveOption returns an 'allow*' optionId, else undefined (→ deny)", () => {
  expect(pickApproveOption({ options: [{ optionId: "a", kind: "allow_once" }, { optionId: "d", kind: "reject_once" }] })).toBe("a");
  expect(pickApproveOption({ options: [{ optionId: "b", kind: "allow_always" }] })).toBe("b");
  expect(pickApproveOption({ options: [{ optionId: "d", kind: "reject_once" }] })).toBeUndefined();
  expect(pickApproveOption({ options: [] })).toBeUndefined();
  expect(pickApproveOption({})).toBeUndefined();
  expect(pickApproveOption(null)).toBeUndefined();
});
