// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/ts_vault_env_import.rs: the real desktop/vault_env_import.ts on a vault, a workspace and a
// journal the Rust port uses too. The master key is a file that stands in for the OS key store. Fake secrets only.
// Usage: bun interop_vault_env_import.ts <mode> <key file> <workspace> [names]; the journal is under LUCID_DATA_ROOT.

import { readFileSync, writeFileSync } from "node:fs";
import { _setVaultBackendForTest } from "../../../../desktop/engine_vault.ts";
import { importEnvFile, materializeEnvFile, reblankMaterializedJournal, scanEnvFile, workspaceSecretEnv } from "../../../../desktop/vault_env_import.ts";

const [mode, keyFile, ws] = process.argv.slice(2) as [string, string, string];
_setVaultBackendForTest(() => ({
  kind: "dpapi",
  read: () => { try { return readFileSync(keyFile); } catch { return { missing: "absent" }; } },
  create: (k) => { writeFileSync(keyFile, k); return true; },
}));
const print = (v: unknown) => console.log(JSON.stringify(v));

switch (mode) {
  case "scan": print(await scanEnvFile(ws)); break;
  case "import": print(await importEnvFile(ws, ".env", { blank: true, gitignore: true })); break;
  case "secrets": print(workspaceSecretEnv(ws)); break;
  // Ends without blanking, as an engine that is killed.
  case "materialize": print(await materializeEnvFile(ws, ".env", 5)); process.kill(process.pid, "SIGKILL"); break;
  case "reblank": print(reblankMaterializedJournal()); break;
  default: throw new Error(`unknown mode ${mode}`);
}
