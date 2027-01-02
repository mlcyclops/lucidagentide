// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The other process of settings_path.test.ts. One command per line on stdin, one answer per line on stdout.
//   owner    prints its port, then serves the route. "save <key> <value>", "hold", "release <key> <value>", "effects",
//            "write <name> <n>", "lapse" (the next write of the .bak file moves the clock past every open change)
//   alone    no role. "write <name> <n>"
//   writer   a sender. "write <n>", "error"
//   env      prints what a child of a taking-part engine can do, and what one gets that is started without `env`

import { renameSync } from "node:fs";
import { createInterface } from "node:readline";
import { _setVaultBackendForTest } from "../engine_vault.ts";
import { _setSettingsIoForTest, configureSettingsPath, load, onSettingsChanged, save, settingsRoute, settingsSaved, type GuiSettings } from "../settings_store.ts";

const { SP_TOKEN: token = "", SP_KEY = "", SP_PORT = "0", SP_URL, SP_NAME = "", SP_WAIT } = process.env;
_setVaultBackendForTest(SP_KEY ? () => ({ kind: "dpapi", read: () => Buffer.from(SP_KEY, "hex"), create: () => true }) : () => null);
// These processes are about what one sees of another's writes, which the page cache gives at once. Waiting for the disk
// after each of a few thousand saves only made the tests as slow as the disk of the machine was busy.
const noSync = { fsyncSync: (): void => {} };
_setSettingsIoForTest(noSync);
const say = (s: string): void => { process.stdout.write(`${s}\n`); };
const put = (s: GuiSettings, key: string, value: unknown): void => { (s as Record<string, unknown>)[key] = value; save(s); };

let lastError = "";
/** `n` changes to n settings, one after the other. A confirmed one reads back at once, a failed one is gone. */
async function write(name: string, n: number): Promise<string> {
  let failed = 0;
  for (let i = 0; i < n; i++) {
    let want: number | undefined = i;
    try { put(load(), `${name}${i}`, i); await settingsSaved(); } catch (e) { failed++; want = undefined; lastError = (e as Error).message; }
    if ((load() as Record<string, unknown>)[`${name}${i}`] !== want) throw new Error(`setting ${i} does not read back`);
  }
  return `wrote ${n - failed} failed ${failed}`;
}

/** Loaded before it gives way to others, saved after: what arrives in between must survive. */
async function writeOwn([name, n]: string[]): Promise<string> {
  for (let i = 0; i < Number(n); i++) { const s = load(); await new Promise((r) => setImmediate(r)); put(s, `${name}${i}`, i); }
  return `wrote ${n} failed 0`;
}

const mode = process.argv[2];
const commands: Record<string, (args: string[]) => string | Promise<string>> = {};
if (mode === "owner") {
  const effects: string[] = [];
  const clock = Date.now;
  let held: GuiSettings | null = null;
  configureSettingsPath({ role: "owner", token });
  onSettingsChanged((e) => { effects.push([...e].sort().join("+")); });
  const srv = Bun.serve({ port: Number(SP_PORT), hostname: "127.0.0.1", fetch: (req) => settingsRoute(req)! });
  Object.assign(commands, {
    save: ([k, v]: string[]) => { put(load(), k!, v); return "saved"; },
    hold: () => { held = load(); return "held"; },
    release: ([k, v]: string[]) => { put(held!, k!, v); return "saved"; },
    effects: () => effects.splice(0).join(" "),
    lapse: () => {
      Date.now = clock;
      _setSettingsIoForTest({ ...noSync, renameSync: (from, to) => { if (String(to).endsWith(".bak")) Date.now = () => clock() + 3_600_000; renameSync(from, to); } });
      return "lapse";
    },
    write: writeOwn,
  });
  say(String(srv.port));
} else if (mode === "alone") {
  commands.write = writeOwn;
} else if (mode === "writer") {
  configureSettingsPath({ role: "sender", url: SP_URL!, token, waitMs: SP_WAIT ? Number(SP_WAIT) : undefined });
  Object.assign(commands, { write: ([n]: string[]) => write(SP_NAME, Number(n)), error: () => lastError });
} else {
  const tryIn = async (file: string): Promise<string> => {
    const code = `const { setDeveloperMode } = await import(${JSON.stringify(new URL("../settings_store.ts", import.meta.url).href)}); try { setDeveloperMode(true); console.log(""); } catch (e) { console.log(e.message); }`;
    const p = Bun.spawn([process.execPath, "-e", code], { env: { ...process.env, LUCID_GUI_SETTINGS_FILE: file, LUCID_ENGINE_VAULT_DIR: `${file}.vault` }, stdout: "pipe", stderr: "inherit" });
    return (await new Response(p.stdout).text()).trim();
  };
  const inherited = Bun.spawnSync([process.execPath, "-e", "console.log(process.env.LUCID_SETTINGS_TOKEN ?? '')"]).stdout.toString().trim();
  say(JSON.stringify({ left: Object.keys(process.env).filter((k) => k.startsWith("LUCID_SETTINGS_")), inherited, same: await tryIn(process.env.SP_SAME ?? process.env.LUCID_GUI_SETTINGS_FILE!), other: await tryIn(process.env.SP_OTHER!) }));
}
commands.ready = () => "ready";
for await (const line of createInterface({ input: process.stdin })) {
  const [cmd, ...args] = line.split(" ");
  say(await commands[cmd!]!(args));
}
