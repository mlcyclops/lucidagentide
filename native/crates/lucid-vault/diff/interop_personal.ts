// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/personal_bun.rs: the real desktop/personal.ts, harness/personal/store.ts and
// protectors.ts on the folder LUCID_PERSONAL_DIR names. Made-up passphrases, temporary folders.
// Usage: bun interop_personal.ts <file>; the file holds a JSON list of operations, and one result per operation is
// printed. Text that may hold half a surrogate pair crosses as UTF-16 code units, a decrypted document as base64.

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { changePersonalPassphrase, enablePersonal, setupCui, setupPersonal, unlockCui, unlockPersonal, unlockPersonalWithKey } from "../../../../desktop/personal.ts";
import { personalProtectorsPath, personalStorePath } from "../../../../desktop/settings_store.ts";
import { decrypt, encrypt } from "../../../../harness/personal/crypto.ts";
import { newEntry, readProtectors, unlockWithPassword, withProtector, writeProtectors } from "../../../../harness/personal/protectors.ts";
import { PersonalStore, type PersonalScope, type StoreVersion } from "../../../../harness/personal/store.ts";

type Op = [name: string, ...args: unknown[]];
const ops = JSON.parse(readFileSync(process.argv[2]!, "utf8")) as Op[];
const units = (s: string) => Array.from({ length: s.length }, (_, i) => s.charCodeAt(i));
let open: PersonalStore | null = null;

function add(statement: string, scope: PersonalScope): void {
  open!.addFact({ entityId: open!.upsertEntity("topic", "user:interest", "trusted"), statement, trustLabel: "trusted", scope });
  open!.save();
}

function run([name, ...args]: Op): unknown {
  // The one writer of the list is personal_bun.rs; `a` is the text arguments, which is all but two operations.
  const a = args as string[];
  switch (name) {
    case "setup": return setupPersonal(a[0]);
    case "unlock": return unlockPersonal(a[0]);
    case "unlockKey": return unlockPersonalWithKey(a[0]);
    case "passphrase": return changePersonalPassphrase(a[0] as "main" | "cui", a[1]!, a[2]!);
    case "enable": return void enablePersonal(true);
    case "cuiSetup": return setupCui(a[0]);
    case "cuiUnlock": return unlockCui(a[0]);
    case "create": { // [file, "passphrase" | "key", passphrase or base64 key, version?]
      const [file, custody, secret, version] = a as [string, string, string, StoreVersion?];
      open = custody === "key" ? PersonalStore.createWithKey(file, Buffer.from(secret, "base64"), { version }) : PersonalStore.createWithPassphrase(file, secret, { version });
      return null;
    }
    case "open": {
      const [file, custody, secret, version] = a as [string, string, string, StoreVersion?];
      open = custody === "key" ? PersonalStore.openWithKey(file, Buffer.from(secret, "base64"), { version }) : PersonalStore.openWithPassphrase(file, secret, { version });
      return null;
    }
    case "fact": return add(String.fromCharCode(...(args[0] as number[])), (a[1] as PersonalScope | undefined) ?? "personal");
    case "facts": return open!.graph({ includeForgotten: true }).facts.map((f) => units(f.statement));
    case "loop": { // [go file, count]: saves one at a time, once the other side writes
      const [go, count] = args as [string, number];
      while (!existsSync(go)) Bun.sleepSync(2);
      for (let i = 0; i < count; i++) { add(`ts ${i}`, "personal"); Bun.sleepSync(3); }
      return null;
    }
    case "envelopeKey": return PersonalStore.unwrapPassphraseDek(a[0], a[1]).toString("base64");
    case "protectorKey": return unlockWithPassword(readProtectors(personalProtectorsPath())!, a[0]).toString("base64");
    case "addHello": { // [passphrase, base64 key of the device]
      const doc = readProtectors(personalProtectorsPath())!;
      const entry = newEntry(Buffer.from(a[1], "base64"), unlockWithPassword(doc, a[0]), "hello", "Windows Hello", { challenge: "AAAA", key_name: "made-up", auto_unlock: false });
      writeProtectors(personalProtectorsPath(), withProtector(doc, entry));
      return null;
    }
    case "plain": { // [file, base64 key]
      const env = JSON.parse(readFileSync(a[0], "utf8"));
      return decrypt(env.data, Buffer.from(a[1], "base64")).toString("base64");
    }
    case "raw": // [base64 key, graph text]: a keystore store with exactly this document
      return void writeFileSync(personalStorePath(), JSON.stringify({ v: "personal-kg.v1", custody: "keystore", data: encrypt(a[1], Buffer.from(a[0], "base64")) }));
    default: throw new Error(`unknown op ${name}`);
  }
}

console.log(JSON.stringify(ops.map((op) => { try { return run(op) ?? null; } catch (e) { return { error: (e as Error).message }; } })));
