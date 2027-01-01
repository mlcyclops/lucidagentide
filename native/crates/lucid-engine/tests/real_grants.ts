// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The folders given for good, with the chat in the Rust engine and in the TypeScript engine, the real omp and the
// address its `sandbox_grant_dir` tool got: both must answer the same. On Linux every grant is refused; the right on a
// folder itself needs Windows.
//
//   bun native/crates/lucid-engine/tests/real_grants.ts <lucid-engine-rs>

import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until, WINDOWS } from "./real_common.ts";
import { model, no, say, useModel } from "./real_model.ts";

interface Row { path: string; mode: string; unconfirmed?: boolean }
const L = await lucid("real omp");
useModel(L.home);
const old = join(L.home, ".omp", "lucid-sandbox-grants.json");
const list = join(L.data, "sandbox-grants.json");
const saved = (): Row[] => existsSync(list) ? (JSON.parse(readFileSync(list, "utf8")) as { grants: Row[] }).grants : [];
const agentAddress = (): string | undefined => {
  for (const pid of readdirSync("/proc")) {
    try {
      const set = readFileSync(`/proc/${pid}/environ`, "utf8").split("\0").find((v) => v.startsWith("LUCID_SANDBOX_GRANT_URL="));
      if (set) return set.slice(set.indexOf("=") + 1);
    } catch { /* not a process, or not ours */ }
  }
  return undefined;
};

await L.run(async () => {
  if (WINDOWS) return; // the dialog and the system's prompt need a person
  const answers = new Map<string, unknown[]>();
  for (const [owner, folder] of [["rust", "D:\\old-one"], ["typescript", "D:\\old-two"]] as const) {
    console.log(`the chat is ${owner}'s`);
    mkdirSync(join(L.home, ".omp"), { recursive: true });
    writeFileSync(old, JSON.stringify({ grants: [{ path: folder, mode: "rw", grantedAt: "2025-01-01T00:00:00.000Z", reason: "old" }] }));
    const door = await L.start({ chat: owner });
    await say(L.ask, "hello", no); // starts the agent
    await until("the old list", async () => !existsSync(old));
    const row = saved().find((r) => r.path === folder);
    check("the list of before is listed and not trusted", row?.unconfirmed === true, saved());
    const address = await until("the agent's address", async () => agentAddress());
    const got: unknown[] = [];
    const post = async (what: string, r: Response): Promise<void> => {
      const body = await r.json() as { ok: boolean; data: unknown };
      check(`${what} is answered by the ${owner} engine`, r.status === 200 && body.ok && r.headers.has("date") === (owner === "typescript"), { status: r.status, body });
      got.push(body.data);
    };
    await post("the agent's claim", await fetch(address, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ path: "D:\\data", mode: "read-write", reason: "to read" }) }));
    await post("a claim with the window's token", await L.ask("POST", "/api/sandbox/grant", { path: " ", mode: "read" }));
    await post("Add folder", await L.ask("POST", "/api/security/sandbox-grant/add", { mode: "rw" }));
    await post("Revoke without a path", await L.ask("POST", "/api/security/sandbox-grant/revoke", {}));
    await post("Revoke", await L.ask("POST", "/api/security/sandbox-grant/revoke", { path: folder }));
    check("a row stays while its right cannot be removed", saved().some((r) => r.path === folder), saved());
    const stats = await (await L.ask("GET", "/api/security")).json() as { data: { sandbox: { grants: Row[] } } };
    check("the panel lists the saved rows", stats.data.sandbox.grants.some((r) => r.path === folder), stats.data.sandbox);
    answers.set(owner, got);
    await L.stop(door);
  }
  check("both engines say the same", JSON.stringify(answers.get("rust")) === JSON.stringify(answers.get("typescript")), Object.fromEntries(answers));
});
await model.stop(true);
