// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The group sign-in with the front door owning it, as the built-in table says, before the REAL engine
// (desktop/dev.ts): the Rust program stores keys and accounts, the engine and its agent get them, the routes that stay
// with the engine work on what Rust wrote and the other way round. The key store is a `secret-tool` of the run's own, so no
// keyring of the machine is reached, and every key is made up. Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_signin.ts BINARY'

import { Database } from "bun:sqlite";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

process.env.DBUS_SESSION_BUS_ADDRESS = "unix:path=/nonexistent"; // no keyring of this computer
delete process.env.ANTHROPIC_API_KEY;
process.env.GROQ_API_KEY = "made-up-from-the-shell-7777";

const L = await lucid((root) => {
  const ring = join(root, "keyring");
  writeFileSync(join(root, "bin", "secret-tool"), `#!/bin/sh
for last; do :; done
case "$1" in
  store) cat > "${ring}-$last" ;;
  lookup) cat "${ring}-$last" 2>/dev/null ;;
  search) [ ! -f "${ring}-$last" ] || cat "${ring}-$last" ;;
  *) exit 1 ;;
esac
`, { mode: 0o755 });
  // Each start of the agent notes the ends of the keys it was given.
  return `require("node:fs").appendFileSync(${JSON.stringify(join(root, "agent-keys"))}, String(process.env.ANTHROPIC_API_KEY ?? "").slice(-4) + "\\n");`;
});
const { root, data, home, ask, reply } = L;

interface Row { id: string; env: string; keySet: boolean; keyLast4?: string; oauthActive: boolean }
interface Auth { majors: Row[]; others: Row[]; vault: { state: string } }
interface Account { id: string; name: string; kind: string; active: boolean; keyLast4?: string }
type Accounts = Record<string, Account[]>;

const row = (auth: Auth, id: string): Row => [...auth.majors, ...auth.others].find((p) => p.id === id)!;

await L.run(async () => {
  mkdirSync(join(home, ".omp", "agent"), { recursive: true });
  const db = new Database(join(home, ".omp", "agent", "agent.db"));
  db.exec("create table auth_credentials (id integer primary key autoincrement, provider text not null, credential_type text not null, data text not null default '{}', disabled_cause text, identity_key text, created_at integer not null default 0, updated_at integer not null default 0)");
  db.exec("insert into auth_credentials (provider, credential_type, identity_key) values ('openai-codex', 'oauth', 'email:made-up@example.test')");
  db.close();
  const door = await L.start();

  const keyed = await reply<Auth>("/api/auth/key", "POST", { env: "ANTHROPIC_API_KEY", key: "sk-made-up-real-1111" });
  check("Rust stores a key", keyed.by === "rust" && row(keyed.data, "anthropic").keyLast4 === "1111" && keyed.data.vault.state === "ok", keyed);
  const written = readFileSync(join(data, "gui.json"), "utf8");
  check("the settings file does not hold it", !written.includes("sk-made-up-real-1111"), written);
  const auth = await reply<Auth>("/api/auth");
  check("the engine reads it", auth.by === "typescript" && row(auth.data, "anthropic").keyLast4 === "1111" && row(auth.data, "openai").oauthActive, auth.data.vault);
  const keys = join(root, "agent-keys");
  await (await ask("POST", "/api/chat", { text: "hello" })).text();
  check("the agent is given it", existsSync(keys) && readFileSync(keys, "utf8").trim().split("\n").at(-1) === "1111");

  const added = await reply<Accounts>("/api/accounts/add", "POST", { providerId: "anthropic", name: "Second", key: "sk-made-up-real-2222" });
  const second = added.data.anthropic!.find((a) => a.name === "Second")!;
  check("Rust adds an account", added.by === "rust" && second.keyLast4 === "2222" && !second.active, added);
  const offer = await reply<{ to: { id: string } }>("/api/accounts/after-limit", "POST", { providerId: "anthropic" });
  check("it is offered after a limit", offer.by === "rust" && offer.data.to.id === second.id, offer);
  const switched = await reply<Accounts>("/api/accounts/switch", "POST", { providerId: "anthropic", accountId: second.id });
  check("the engine switches to it", switched.by === "typescript" && switched.data.anthropic!.find((a) => a.id === second.id)!.active, switched);
  const listed = await reply<Accounts>("/api/accounts");
  check("Rust lists the same", listed.by === "rust" && JSON.stringify(listed.data) === JSON.stringify(switched.data), listed);
  const renamed = await reply<Accounts>("/api/accounts/rename", "POST", { providerId: "anthropic", accountId: second.id, name: "Renamed" });
  check("Rust renames it", renamed.by === "rust" && renamed.data.anthropic!.some((a) => a.name === "Renamed" && a.active), renamed);
  const removed = await reply<Accounts>("/api/accounts/remove", "POST", { providerId: "anthropic", accountId: second.id });
  check("the engine removes it", removed.by === "typescript" && !removed.data.anthropic!.some((a) => a.id === second.id), removed);

  const restored = await reply<boolean>("/api/auth/relogin-restored", "POST", { oauthId: "openai-codex" });
  check("Rust notes a model put back", restored.by === "rust" && restored.data, restored);
  const out = await ask("POST", "/api/auth/logout-all", {});
  const outBody = await out.json() as { ok: boolean; removed: number; data: Auth };
  check("Rust signs out of everything", !out.headers.has("date") && outBody.ok && outBody.removed === 1 && !row(outBody.data, "openai").oauthActive, outBody.removed);

  const cleared = await reply<Auth>("/api/auth/key", "POST", { env: "GROQ_API_KEY", key: "" });
  check("the engine clears a key of its own environment", cleared.by === "typescript" && !row(cleared.data, "groq").keySet, cleared.by);

  await L.give(door, { settings: "typescript" });
  await until("the engine's settings", async () => (await reply("/api/accounts")).by === "typescript");
  const theirs = await reply<Accounts>("/api/accounts");
  check("the engine reads what Rust wrote", theirs.data.anthropic?.map((a) => a.keyLast4).join() === "1111", theirs);
  const more = await reply<Accounts>("/api/accounts/add", "POST", { providerId: "openai", name: "Theirs", key: "sk-made-up-real-3333" });
  check("with the settings at the engine it does the work of the group", more.by === "typescript" && more.data.openai!.length === 1, more);
  await L.give(door, { settings: "rust", "sign-in": "typescript" });
  await until("the engine's sign-in", async () => (await reply("/api/accounts")).by === "typescript" && (await reply("/api/settings")).by === "rust");
  check("the group goes back as a whole", (await reply<Accounts>("/api/accounts")).data.openai!.length === 1);
  await L.give(door, {});
  await until("Rust again", async () => (await reply("/api/accounts")).by === "rust");
  check("Rust reads what the engine wrote", (await reply<Accounts>("/api/accounts")).data.openai![0]!.keyLast4 === "3333");
  await L.stop(door);
});
