// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups fleet-boards, folders, goal-reads, code-graph, system, market, git-ai, design-doc, kgw-reads,
// creator-reads, meetings and the arcade list of bundled with the front door owning them,
// as the built-in table says, before the REAL engine (desktop/dev.ts): a route of each is answered by the Rust program,
// what is lent by the engine, a commit of an agent's repository goes to the engine's audit, and all of it still works
// after the groups go back to the engine. The key store is a `secret-tool` of the run's own, so no keyring of the
// machine is reached. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_moved.ts BINARY'

import { execFileSync } from "node:child_process";
import { chmodSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { delimiter, join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const keys = mkdtempSync(join(tmpdir(), "lucid-real-keys-"));
writeFileSync(join(keys, "secret-tool"), `#!/bin/sh
for last; do :; done
case "$1" in
  store) cat > "${keys}/$last" ;;
  lookup) cat "${keys}/$last" 2>/dev/null ;;
  search) [ ! -f "${keys}/$last" ] || cat "${keys}/$last" ;;
  *) exit 1 ;;
esac
`, { mode: 0o755 });
process.env.PATH = `${keys}${delimiter}${process.env.PATH}`;
process.env.DBUS_SESSION_BUS_ADDRESS = "unix:path=/nonexistent";

const L = await lucid(() => "");
const { home, ws, ask, reply } = L;
const GROUPS = ["fleet-boards", "folders", "goal-reads", "code-graph", "system", "market", "git-ai", "design-doc", "kgw-reads", "creator-reads", "meetings", "bundled"];

const git = (...args: string[]): void => { execFileSync("git", ["-C", ws, ...args]); };
git("init", "-q", "-b", "main");
git("config", "user.name", "Test");
git("config", "user.email", "test@example.com");
git("config", "commit.gpgsign", "false");
git("commit", "-q", "--allow-empty", "-m", "start");
writeFileSync(join(ws, "a.ts"), "export const a = 1;\n");
git("add", "-A");
writeFileSync(join(ws, ".git", "hooks", "pre-commit"), "#!/bin/sh\necho no >&2\nexit 1\n");
chmodSync(join(ws, ".git", "hooks", "pre-commit"), 0o755);

const READS = ["/api/fleet/boards", "/api/fs/list", "/api/goal/reports", "/api/goal/resumable", "/api/goal/stats", "/api/goal/scopes", "/api/codegraph", "/api/system", "/api/market/auth", "/api/market/receipts", "/api/kgw/system"];
// These answer the same, refusals included (creator outside its build), from both engines as long as nothing is written between the two asks.
const SAME = ["/api/arcade/games", "/api/design", "/api/kgw/assets", "/api/creator/artifacts", "/api/creator/jobs", "/api/creator/library", "/api/creator/mixer/tracks", "/api/meetings"];

await L.run(async () => {
  const door = await L.start();
  for (const path of READS) check(`${path} is Rust's`, (await reply(path)).by === "rust");
  writeFileSync(join(ws, "DESIGN.md"), "# Design\n\nOne colour.\n");
  const ours = new Map<string, [number, unknown]>();
  for (const path of SAME) {
    const got = await ask("GET", path);
    check(`${path} is Rust's`, !got.headers.has("date"));
    ours.set(path, [got.status, await got.json()]);
  }
  // Another method of a lent path goes to the engine that takes any method there.
  const put = await ask("PUT", "/api/asksage/tokens");
  check("PUT /api/asksage/tokens is the engine's", put.headers.has("date") && put.status === 200, put.status);
  const scopes = await reply<{ current: string }>("/api/goal/scopes");
  check("git answers the scopes", scopes.data.current === "main", scopes.data);
  const kept = await reply<{ count: number }>("/api/market/receipts", "POST", { set: { "a-world": 5 } });
  check("a receipt is kept", kept.by === "rust" && kept.data.count === 1, kept);

  const spawned = await reply<unknown>("/api/fleet/spawn", "POST", { name: "one", cwd: ws });
  check("an agent is started", spawned.by === "typescript", spawned);
  const lane = await until("the agent", async () => (await reply<{ lanes: { id: string; cwd: string }[] }>("/api/fleet/status")).data.lanes[0]);
  const status = await reply<{ branch: string; hooks: string[] }>("/api/git-ai/status", "POST", { laneId: lane.id });
  check("the commit panel is Rust's", status.by === "rust" && status.data.hooks.includes("pre-commit"), status);
  type Commit = { head?: string; refused?: string };
  const refused = await reply<Commit>("/api/git-ai/commit", "POST", { laneId: lane.id, message: "one" });
  check("the hook refuses", refused.data.refused === "hook", refused);
  writeFileSync(join(ws, ".git", "hooks", "pre-commit"), "#!/bin/sh\nexit 0\n");
  const made = await reply<Commit>("/api/git-ai/commit", "POST", { laneId: lane.id, message: "two" });
  check("the commit is made", made.by === "rust" && !!made.data.head, made);
  const audit = join(home, ".omp", "lucid-audit.jsonl");
  await until("the audit", async () => readFileSync(audit, "utf8").split("Commit runs the repository's own hooks").length === 3);
  check("both decisions are in the engine's audit", true);
  const draft = await ask("POST", "/api/git-ai/draft", { laneId: lane.id });
  check("the draft is the engine's", draft.headers.has("date"), draft.status);

  await L.give(door, Object.fromEntries(GROUPS.map((g) => [g, "typescript" as const])));
  await until("the engine's turn", async () => (await reply("/api/fleet/boards")).by === "typescript");
  for (const path of READS) check(`${path} is the engine's again`, (await reply(path)).by === "typescript");
  for (const path of SAME) {
    const got = await ask("GET", path);
    const theirs: [number, unknown] = [got.status, await got.json()];
    check(`${path} answers as Rust did`, got.headers.has("date") && Bun.deepEquals(theirs, ours.get(path)), { theirs, ours: ours.get(path) });
  }
  const read = await reply<{ receipts: Record<string, number> }>("/api/market/receipts");
  check("the engine reads what Rust wrote", read.data.receipts["a-world"] === 5, read);
  await L.stop(door);
});
rmSync(keys, { recursive: true, force: true });
