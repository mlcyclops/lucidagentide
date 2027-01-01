// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// /api/secret/manager with the front door owning the group settings, as the built-in table says, before the REAL engine
// (desktop/dev.ts), with and without a made-up enterprise add-on: every caller and every odd body is answered by the
// Rust program and then by the engine alone, and what is kept is compared. Every name is made up. Run by hand like
// real_engine.ts:
//
//   unshare -rn sh -c 'ip link set lo up && timeout 600 bun native/crates/lucid-engine/tests/real_manager_question.ts BINARY'

import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { check, lucid, until } from "./real_common.ts";

const addon = mkdtempSync(join(tmpdir(), "lucid-addon-"));

const L = await lucid(() => "", { LUCID_ADDON_DIR: addon });
const { data, port, reply } = L;
const UI = "ui".padEnd(64, "0");
const kept = join(data, "secret-intake.json");
const settings = join(data, "gui.json");
const connector = join(addon, "connectors", "kms");

const CALLERS: [string, Record<string, string>, string][] = [
  ["the app", { "x-lucid-token": UI }, ""],
  ["the app's own page", { "x-lucid-token": UI, origin: `http://127.0.0.1:${port}` }, ""],
  ["nobody", {}, ""],
  ["a wrong token", { "x-lucid-token": "x".repeat(64) }, ""],
  ["the token in the address", {}, `?t=${UI}`],
  ["another page", { "x-lucid-token": UI, origin: "https://evil.example" }, ""],
  ["another host name", { "x-lucid-token": UI, host: "evil.example" }, ""],
  ["the agent", { "x-lucid-agent-token": "y".repeat(64) }, ""],
  ["a guest", { authorization: `Bearer ${"z".repeat(64)}` }, ""],
];

const BODIES = [
  "null", "no json", "[]", "{}", '{"answer":"toString"}', '{"answer":7}',
  '{"answer":"none"}', '{"answer":"other","name":"  Made\\u200bup\\n\\tstore  "}',
  JSON.stringify({ answer: "aws-sm", name: "n".repeat(200), config: { region: "  made-up-1 ", other: "dropped", address: 4 } }),
  JSON.stringify({ answer: "azure-kv", config: { vaultName: "made-up-vault", cloud: "public" } }),
  JSON.stringify({ answer: "gcp-sm", config: {} }),
  JSON.stringify({ answer: "hashicorp-vault", name: `AKIA${"A".repeat(16)}` }),
  JSON.stringify({ answer: "hashicorp-vault", config: { address: `password = ${"made-up-".repeat(3)}` } }),
];

const said = (file: string): string => (existsSync(file) ? readFileSync(file, "utf8") : "none");
/** The two files without times and fresh ids. */
const state = (): string => {
  const destinations: unknown = existsSync(settings) ? JSON.parse(readFileSync(settings, "utf8")).vaultDestinations : undefined;
  return `${said(kept)} ${JSON.stringify(destinations)}`.replace(/"(recordedAt|addedAt)": ?\d+/g, '"$1":0').replace(/dest-[0-9a-f]{8}/g, "dest-x");
};
const forget = () => {
  rmSync(kept, { force: true });
  if (!existsSync(settings)) return;
  const { vaultDestinations: _, ...rest } = JSON.parse(readFileSync(settings, "utf8"));
  writeFileSync(settings, JSON.stringify(rest));
};

async function one(who: string, headers: Record<string, string>, query: string, method: string, body?: string): Promise<string> {
  const r = await fetch(`http://127.0.0.1:${port}/api/secret/manager${query}`, { method, body, headers: { "content-type": "application/json", ...headers }, signal: AbortSignal.timeout(60_000) });
  return `${who}: ${method} ${body} ${r.status} ${(await r.text()).replace(/"recordedAt":\d+/, '"recordedAt":0')} ${state()}`;
}

/** What every caller and every body gets, without the add-on and with it. */
async function told(): Promise<string[]> {
  const out: string[] = [];
  for (const installed of [false, true]) {
    rmSync(connector, { recursive: true, force: true });
    if (installed) {
      mkdirSync(join(connector, "src"), { recursive: true });
      writeFileSync(join(connector, "package.json"), "{}");
      writeFileSync(join(connector, "src", "cli.ts"), "");
    }
    forget();
    for (const [who, headers, query] of CALLERS) {
      out.push(await one(who, headers, query, "GET"));
      out.push(await one(who, headers, query, "POST", '{"answer":"none"}'));
      forget();
    }
    for (const body of BODIES) {
      forget();
      const app = { "x-lucid-token": UI };
      out.push(await one("the app", app, "", "POST", body));
      out.push(await one("the app", app, "", "GET"));
    }
    out.push(await one("the app", { "x-lucid-token": UI }, "", "DELETE"));
  }
  return out;
}

await L.run(async () => {
  const door = await L.start();
  const first = await reply<{ enterprise: boolean; preference: unknown }>("/api/secret/manager");
  check("Rust answers the question", first.by === "rust" && first.data.enterprise === false && first.data.preference === null, first);

  const ours = await told();
  const strangers = ours.filter((l) => /^(nobody|a wrong token|the token in the address|another host name|the agent|a guest):/.test(l));
  check("no stranger is answered or changes anything", strangers.length === 24 && strangers.every((l) => / 403 /.test(l) && l.endsWith(" none undefined")), strangers.filter((l) => !/ 403 /.test(l)));
  check("with the add-on a manager becomes a destination", ours.some((l) => l.includes('"saved":true')));

  await L.give(door, { settings: "typescript" });
  await until("the engine's group", async () => (await reply("/api/secret/manager")).by === "typescript");
  const theirs = await told();
  const different = ours.flatMap((l, i) => (l === theirs[i] ? [] : [`rust: ${l} | typescript: ${theirs[i]}`]));
  check("every caller and body is told the same and keeps the same", different.length === 0, different);
  await L.stop(door);
});
rmSync(addon, { recursive: true, force: true });
