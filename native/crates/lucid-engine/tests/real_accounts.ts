// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Switching and removing an account with the group sign-in owned by the front door, as the built-in table says, before
// the REAL engine (desktop/dev.ts): the agent is restarted without ending the open chat, no key is logged, and a key of a variable the engine was started with is left to the engine. Every key is made up.
// Run by hand like real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_accounts.ts BINARY'

import { check, lucid, until } from "./real_common.ts";

const SHELL_KEY = "sk-made-up-from-the-shell-7070";
const L = await lucid(() => "", { OPENROUTER_API_KEY: SHELL_KEY });
const { reply } = L;

interface Account { id: string; name: string; active: boolean; keyLast4?: string }
type Accounts = Partial<Record<string, Account[]>>;

const session = async (): Promise<string | null> => (await reply<{ sessionId: string | null }>("/api/session/busy")).data.sessionId;

await L.run(async () => {
  const door = await L.start();
  const first = "sk-made-up-first-1111", second = "sk-made-up-second-2222";
  await reply("/api/auth/key", "POST", { env: "ANTHROPIC_API_KEY", key: first });
  const added = await reply<Accounts>("/api/accounts/add", "POST", { providerId: "anthropic", name: "Second", key: second });
  const other = added.data.anthropic?.find((a) => a.name === "Second");
  check("a second account is there", other && !other.active, added.data);

  await (await L.ask("POST", "/api/chat", { text: "hello" })).text();
  const open = await until("the chat's session", session);

  const switched = await reply<Accounts>("/api/accounts/switch", "POST", { providerId: "anthropic", accountId: other?.id });
  check("Rust switches the account", switched.by === "rust" && switched.data.anthropic?.find((a) => a.id === other?.id)?.active === true, switched);
  check("the key in the field was kept as an account", switched.data.anthropic?.some((a) => a.keyLast4 === "1111") === true, switched.data);
  check("and the chat stays open", (await session()) === open);
  await (await L.ask("POST", "/api/chat", { text: "again" })).text();
  check("with the same session after the next turn", (await session()) === open, await session());

  const removed = await reply<Accounts>("/api/accounts/remove", "POST", { providerId: "anthropic", accountId: other?.id });
  check("Rust removes it", removed.by === "rust" && removed.data.anthropic?.every((a) => a.id !== other?.id) === true, removed);
  check("and the chat stays open", (await session()) === open);

  const started = await reply<Accounts>("/api/accounts/remove", "POST", { providerId: "openrouter", accountId: "key:legacy" });
  check("a key from the engine's own environment is removed by the engine", started.by === "typescript" && !started.data.openrouter, started);

  // Where a key is stored depends on the machine's key store; what is held to on every machine is the log.
  check("no key is in the log", [first, second, SHELL_KEY].every((key) => !L.log().includes(key)));
  await L.stop(door);
});
