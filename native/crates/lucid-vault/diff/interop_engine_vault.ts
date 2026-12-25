// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/engine_vault_bun.rs: the real desktop/engine_vault.ts on a directory the Rust port uses too.
// The master key is a file that stands in for the OS key store. Fake secrets only.
// Usage: bun interop_engine_vault.ts <mode> <vault dir> <key file> [args]

import { existsSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { _setVaultBackendForTest, ensureMasterKey, mutateVault, readVault, sealSecrets, SECRETS_FILE, updateVault, vaultDerivedKey, vaultStatus, withFileLock, type OsKeyStore } from "../../../../desktop/engine_vault.ts";

const [mode, dir, keyFile, ...args] = process.argv.slice(2) as [string, string, string, ...string[]];
let creates = 0;
const store: OsKeyStore = {
  kind: "dpapi",
  read: () => { try { return readFileSync(keyFile); } catch { return { missing: "absent" }; } },
  create: (k) => {
    creates++;
    if (mode === "race") Bun.sleepSync(300); // both racers are inside together
    const t = `${keyFile}.${process.pid}`;
    writeFileSync(t, k);
    renameSync(t, keyFile);
    return true;
  },
};
_setVaultBackendForTest(() => store);
const print = (v: unknown) => console.log(JSON.stringify(v));
const until = (at: number) => { while (Date.now() < at) Bun.sleepSync(1); };

switch (mode) {
  case "read": {
    const { exists, version, problem, entries } = readVault(dir);
    print({ exists, version: version ?? null, problem: problem ?? null, entries, status: vaultStatus(dir) });
    break;
  }
  case "write-v1":
    writeFileSync(`${dir}/${SECRETS_FILE}`, JSON.stringify(sealSecrets(readFileSync(keyFile), JSON.parse(args[0]!)), null, 2));
    break;
  case "update":
    updateVault(dir, JSON.parse(args[0]!));
    break;
  case "derived":
    print(vaultDerivedKey(dir, args[0]!)!.toString("hex"));
    break;
  case "bump": // <prefix> <count> <start at>: one locked write per ref, and one counter all processes share
    until(Number(args[2]));
    for (let i = 0; i < Number(args[1]); i++) {
      mutateVault(dir, (now) => ({ set: { [`${args[0]}:${i}`]: `value-${i}`, counter: String(Number(now.counter?.value ?? "0") + 1) }, del: [] }));
    }
    break;
  case "race": { // <start at>
    until(Number(args[0]));
    const key = ensureMasterKey(store, dir);
    print({ key: Buffer.isBuffer(key) ? key.toString("hex") : key, creates });
    break;
  }
  case "steady": { // <name> <stop file>: counts up until the file is there; every count has to find the one before
    let n = 0;
    while (!existsSync(args[1]!)) {
      mutateVault(dir, (now) => {
        const held = now[args[0]!]?.value ?? "PLAIN-0";
        if (held !== `PLAIN-${n}`) { console.log(`lost: ${n} acknowledged`); process.exit(3); }
        return { set: { [args[0]!]: `PLAIN-${n + 1}` }, del: [] };
      });
      n++;
      Bun.sleepSync(2); // leaves the others a gap to get the lock in
    }
    print(n);
    break;
  }
  case "die-in-write": // holds secrets.lock, says so, and is killed there
    mutateVault(dir, () => { console.log("held"); process.kill(process.pid, "SIGKILL"); Bun.sleepSync(10_000); return { set: {}, del: [] }; });
    break;
  case "lock": // <lock file> <ms>
    withFileLock(args[0]!, () => { console.log("held"); Bun.sleepSync(Number(args[1])); });
    break;
  default:
    throw new Error(`unknown mode ${mode} (${existsSync(dir)})`);
}
