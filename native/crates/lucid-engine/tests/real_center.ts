// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The groups editor and network-rules with the front door owning them, as the built-in table says, before the REAL
// engine (desktop/dev.ts): every route is answered by the Rust program, a save goes through the real scanner, the
// engine reads the network rules Rust wrote, and the engine writes on after the groups go back to it. Run by hand like
// real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_center.ts BINARY'

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const L = await lucid(() => "");
const { home, ws, ask, reply } = L;
const GROUPS = ["editor", "network-rules"];

interface Entry { id: string; pattern: string; project?: string }
type Saved = { ok: boolean; blocked?: boolean; sha256?: string };

await L.run(async () => {
  const door = await L.start();

  const file = join(home, "ws", "a.txt");
  const saved = await reply<Saved>("/api/editor/save", "POST", { path: file, content: "one\n" });
  check("the editor saves", saved.by === "rust" && saved.data.ok, saved);
  const read = await reply<{ content: string; sha256: string }>("/api/editor/file", "POST", { path: file });
  check("the editor reads it", read.by === "rust" && read.data.content === "one\n" && read.data.sha256 === saved.data.sha256, read);
  const hidden = await reply<Saved>("/api/editor/save", "POST", { path: file, content: "a\u200b\u202eb", baseSha: read.data.sha256 });
  check("the real scanner blocks hidden characters", hidden.data.blocked === true && readFileSync(file, "utf8") === "one\n", hidden);

  const added = await reply<Entry>("/api/whitelist", "POST", { id: "a", pattern: "example.com", scope: "project" });
  check("a site is allowed", added.by === "rust" && added.data.project === ws, added);
  check("the list", (await reply<Entry[]>("/api/whitelist")).data.map((e) => e.id).join() === "a");
  const posture = await reply<{ allowAll: boolean; unreadable: string[] }>("/api/whitelist/posture", "POST", { allowAll: false });
  check("the posture", posture.by === "rust" && !posture.data.allowAll && posture.data.unreadable.length === 0, posture);
  const gone = await ask("POST", "/api/whitelist/remove", { id: "none" });
  check("a removal", !gone.headers.has("date") && gone.status === 200);

  await L.give(door, Object.fromEntries(GROUPS.map((g) => [g, "typescript" as const])));
  await until("the engine's turn", async () => (await reply("/api/whitelist")).by === "typescript");
  const theirs = await reply<Entry[]>("/api/whitelist");
  check("the engine reads what Rust wrote", theirs.data.map((e) => e.id).join() === "a", theirs);
  await reply("/api/whitelist", "POST", { id: "b", pattern: "example.org" });
  check("the engine writes on", (await reply<Entry[]>("/api/whitelist")).data.map((e) => e.id).join() === "a,b");
  const again = await reply<{ content: string }>("/api/editor/file", "POST", { path: file });
  check("the editor is the engine's again", again.by === "typescript" && again.data.content === "one\n", again);
  await L.stop(door);
});
