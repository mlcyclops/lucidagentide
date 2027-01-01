// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of two_languages.rs: desktop/settings_store.ts as an owner or a sender in a process of its own.
// One command per line on stdin, one answer per line on stdout ("@ " before each). An owner first says its port.
//   write <name> <n>   n changes to n settings; one that was not saved is not there, and is tried again
//   add <name> <n>     puts n entries at the end of `list`, one after the other; a refused one is tried again

import { existsSync, readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { _setVaultBackendForTest } from "../../../../desktop/engine_vault.ts";
import { configureSettingsPath, load, save, settingsRoute, settingsSaved } from "../../../../desktop/settings_store.ts";

const { PEER = "", PEER_PORT = "0", PEER_CLOCK = "", PEER_TOKEN: token = "" } = process.env;
const now = Date.now;
Date.now = () => now() + (existsSync(PEER_CLOCK) ? Number(readFileSync(PEER_CLOCK, "utf8")) : 0);
_setVaultBackendForTest(() => null); // never this machine's key store

const say = (s: string): void => { process.stdout.write(`@ ${s}\n`); };
const get = (key: string): unknown => (load() as Record<string, unknown>)[key];
/** Sets a value that comes from the old one, both from one load: between two, another process may write. */
const set = async (key: string, value: (old: unknown) => unknown): Promise<string> => {
  const s = load() as Record<string, unknown>;
  s[key] = value(s[key]);
  try { save(s); await settingsSaved(); return ""; } catch (e) { return (e as Error).message; }
};

if (PEER === "owner") {
  configureSettingsPath({ role: "owner", token });
  const srv = Bun.serve({ port: Number(PEER_PORT), hostname: "127.0.0.1", fetch: (req) => settingsRoute(req)! });
  say(String(srv.port));
} else {
  configureSettingsPath({ role: "sender", url: `http://127.0.0.1:${PEER_PORT}/internal/settings/change`, token });
  say("ready");
}
for await (const line of createInterface({ input: process.stdin })) {
  const [cmd, ...args] = line.split(" ");
  const n = Number(args.at(-1));
  let again = 0, error = "";
  for (let i = 0; i < n;) {
    if (PEER === "owner") await new Promise((r) => setImmediate(r)); // the requests get their turn
    error = cmd === "write" ? await set(`${args[0]}${i}`, () => i) : await set("list", (old) => [...((old as string[]) ?? []), `${args[0]}${i}`]);
    if (cmd === "write" && get(`${args[0]}${i}`) !== (error ? undefined : i)) { error = `${args[0]}${i} does not read back`; again = -1; break; }
    if (error) again++; else i++;
    if (args.includes("once")) break;
  }
  say(`${again} ${error}`);
}
// The test closed the pipe or is gone: an owner would serve forever.
process.exit(0);
