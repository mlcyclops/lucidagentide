// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/vault_store_bun.rs: the real desktop/vault_store.ts and desktop/vault_backup.ts.
// The vault is the one of LUCID_GUI_SETTINGS_FILE, its master key a file that stands in for the OS key store.
// Usage: bun interop_vault_store.ts <mode> <key file> [file]; the last argument names a JSON file with the input.

import { readFileSync, writeFileSync } from "node:fs";
import { _setVaultBackendForTest } from "../../../../desktop/engine_vault.ts";
import { createVaultBackup, openVaultBackup } from "../../../../desktop/vault_backup.ts";
import {
  credList, importLegacyCredential, vaultDelete, vaultExportEntries, vaultGet, vaultImportEntries, vaultList, vaultPut, vaultPutMany, vaultRotate, vaultStatus,
} from "../../../../desktop/vault_store.ts";

const [mode, keyFile, inputFile] = process.argv.slice(2) as [string, string, string | undefined];
_setVaultBackendForTest(() => ({
  kind: "dpapi",
  read: () => { try { return readFileSync(keyFile); } catch { return { missing: "absent" }; } },
  create: (k) => { writeFileSync(keyFile, k); return true; },
}));
const input = inputFile ? JSON.parse(readFileSync(inputFile, "utf8")) : null;
const print = (v: unknown) => console.log(JSON.stringify(v));

type Op = [name: string, ...args: any[]];
function run([name, ...a]: Op): unknown {
  switch (name) {
    case "put": return vaultPut(a[0]);
    case "putMany": return vaultPutMany(a[0], a[1], a[2]);
    case "rotate": return vaultRotate(a[0], a[1], a[2] === null ? {} : { expiresAt: a[2] });
    case "delete": return vaultDelete(a[0]);
    case "get": return vaultGet(a[0]) ?? null;
    case "import": return vaultImportEntries(a[0], "newer-wins");
    case "legacy": return importLegacyCredential(a[0], a[1], a[2]);
    case "list": return vaultList();
    case "creds": return credList();
    case "status": { const { custody, state, entries } = vaultStatus(); return { custody, state, entries }; }
    default: throw new Error(`unknown op ${name}`);
  }
}

switch (mode) {
  case "ops":
    print((input as Op[]).map((op) => { try { return run(op); } catch (e) { return { error: (e as Error).message }; } }));
    break;
  case "backup":
    print(createVaultBackup(input.passphrase));
    break;
  case "open":
    try { print({ entries: openVaultBackup(input.file, input.passphrase) }); } catch (e) { print({ code: (e as { code?: string }).code ?? String(e) }); }
    break;
  case "export":
    print(vaultExportEntries());
    break;
  default:
    throw new Error(`unknown mode ${mode}`);
}
