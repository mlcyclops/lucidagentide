#!/usr/bin/env bun
// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Parity-capture fixture installer: puts the `remote-spokes` fixture hub into a QA engine data root as an installed,
// unsigned private daemon plugin with a running intent, so the engine autostarts it at its next launch.
//   bun install.mjs <engineDataRoot>        e.g. /tmp/lucid-qa-fleet-8122/data
// Layout (desktop/plugins/installed.ts, intent.ts): <root>/plugins/remote-spokes/{current.json,1.0.0/...} and
// <root>/plugin-data/.running-intent/remote-spokes.
import { createHash } from "node:crypto";
import { chmodSync, copyFileSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";

const dataRoot = process.argv[2];
if (!dataRoot) { console.error("usage: bun install.mjs <engineDataRoot>"); process.exit(2); }
const HERE = import.meta.dir;
const REPO = process.env.LUCID_REPO || join(HERE, "..", "..", "..", "..", "..");
const ID = "remote-spokes", VERSION = "1.0.0";

// The intent must carry this build's version: a release build forgets an intent a dev build wrote (intent.ts).
const appVersion = /export const APP_VERSION = "([^"]+)"/.exec(readFileSync(join(REPO, "desktop", "version.ts"), "utf8"))?.[1];
if (!appVersion) { console.error(`APP_VERSION not found in ${REPO}/desktop/version.ts`); process.exit(1); }

const pluginDir = join(dataRoot, "plugins", ID);
const verDir = join(pluginDir, VERSION);
mkdirSync(verDir, { recursive: true });
copyFileSync(join(HERE, "hub.mjs"), join(verDir, "hub.mjs"));
chmodSync(join(verDir, "hub.mjs"), 0o755);
writeFileSync(join(verDir, "mode-path"), join(HERE, "spokes-mode") + "\n");
writeFileSync(join(verDir, "LICENSE"), "Parity-capture fixture. Not a product. No license is granted.\n");

const sha = (f) => createHash("sha256").update(readFileSync(join(verDir, f))).digest("hex");
const manifest = {
  schema: 1, id: ID, name: "Remote Agents", version: VERSION, publisher: "Parity capture fixture", license: "Proprietary",
  tier: "premium", section: "civilian", kind: "daemon", entry: { exe: "hub.mjs", healthPath: "/health" },
  permissions: ["network:loopback", "fs:plugin-data"],
  files: { "hub.mjs": sha("hub.mjs"), LICENSE: sha("LICENSE") },
};
writeFileSync(join(verDir, "lucid-plugin.json"), `${JSON.stringify(manifest, null, 2)}\n`);
writeFileSync(join(pluginDir, "current.json"), `${JSON.stringify({ id: ID, version: VERSION, installedAt: new Date().toISOString(), signed: false, source: "private" })}\n`);

const intentDir = join(dataRoot, "plugin-data", ".running-intent");
mkdirSync(intentDir, { recursive: true, mode: 0o700 });
mkdirSync(join(dataRoot, "plugin-data", ID), { recursive: true });
const intent = join(intentDir, ID);
writeFileSync(intent, `${JSON.stringify({ at: new Date().toISOString(), appVersion })}\n`, { mode: 0o600 });
chmodSync(intent, 0o600);

// Optional check against the repo's own validator and hash check, when importable.
try {
  const { validatePluginManifest } = await import(join(REPO, "harness", "plugins", "package.ts"));
  const v = validatePluginManifest(manifest, { requireFiles: true });
  if (!v.ok) { console.error(`manifest invalid: ${v.reason}`); process.exit(1); }
  const { readInstalled } = await import(join(REPO, "desktop", "plugins", "installed.ts"));
  const p = readInstalled(ID, join(dataRoot, "plugins"));
  if (!p) { console.error("readInstalled returned null"); process.exit(1); }
  console.log(`installed ${ID} ${VERSION} (manifest valid, readInstalled ok, intent appVersion ${appVersion}) in ${dirname(pluginDir)}`);
} catch (e) {
  console.log(`installed ${ID} ${VERSION} in ${dirname(pluginDir)} (validator not run: ${e.message})`);
}
