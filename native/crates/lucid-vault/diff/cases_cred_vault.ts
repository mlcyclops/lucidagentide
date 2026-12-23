// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/cred_vault.ts (fake secrets only). gen.ts calls the default export with its `add`.

import { deriveLast4, isValidRef, listCredentials, rotateCredential, rotationLabel, rotationStatus, storeCredential, type SafeStorageLike, type VaultIo } from "../../../../desktop/cred_vault.ts";
import type { Add } from "./gen.ts";

const safe: SafeStorageLike = { isEncryptionAvailable: () => true, encryptString: (s) => Buffer.from(s, "utf8"), decryptString: (b) => b.toString("utf8") };

function memIo(files: Map<string, Buffer>): VaultIo {
  return {
    ensureDir: () => {},
    writeFile: (p, data) => { files.set(p, Buffer.from(data)); },
    readFile: (p) => { const b = files.get(p); if (!b) throw new Error("ENOENT"); return b; },
    exists: (p) => files.has(p),
    remove: (p) => { files.delete(p); },
    list: (dir) => [...files.keys()].filter((k) => k.startsWith(dir + "/")).map((k) => k.slice(dir.length + 1)),
  };
}

const DAY = 86_400_000;

export default function credVaultCases(add: Add): void {
  const last4: Array<[string, string | null]> = [
    ["", null], ["a", null], ["abcd", null], ["abcde", null], ["sk-live-abcdEF99", "apikey"], ["token-value\n\n", null], ["  padded-key  ", null],
    ["tail\u00a0\u3000\ufeff", null], ["tail\u0085", null], ["ab\ud83d\ude00cd", null], ["\ud83d\ude00\ud83d\ude00", null], ["\u4e2d\u6587\u4e2d\u6587\u4e2d", null],
    ["-----BEGIN PRIVATE KEY-----\nMIIBVAIBADANBg==\n-----END PRIVATE KEY-----\n", "pem"], ["-----BEGIN A-----\n-----END A-----", "pem"], ["no armor body", "pem"],
    ["-----BEGIN PRIVATE KEY-----\nMIIBVAIBADANBg==\n-----END PRIVATE KEY-----\n", "jwt"], ["----- unterminated armor xy", "pem"], ["   ", null],
  ];
  last4.forEach(([secret, kind], i) => add("derive_last4", `${i}`, { secret, kind }, (v) => deriveLast4(v.secret, (v.kind ?? undefined) as never)));

  const refs = ["cred_jwt_abc-123", "../escape", "a/b", "has space", "", "A", "a".repeat(120), "a".repeat(121), "dot.bin", "line\n", "\u00e9", "_-_", "a\u0000b"];
  refs.forEach((r, i) => add("is_valid_ref", `${i}`, r, isValidRef));

  const NOW = 100 * DAY;
  type Times = { rotatedAt?: number; createdAt?: number; expiresAt?: number; rotationIntervalDays?: number };
  const times: Times[] = [
    {}, { rotatedAt: 60 * DAY, rotationIntervalDays: 30 }, { rotatedAt: 95 * DAY, rotationIntervalDays: 30 }, { rotatedAt: 99 * DAY, expiresAt: 90 * DAY },
    { createdAt: 98 * DAY }, { rotatedAt: NOW }, { rotatedAt: NOW + 1 }, { rotatedAt: NOW - 1 }, { expiresAt: NOW }, { expiresAt: NOW + 1 }, { expiresAt: NOW - 1 },
    { expiresAt: NOW + 7 * DAY }, { expiresAt: NOW + 7 * DAY + 1 }, { rotatedAt: 70 * DAY, rotationIntervalDays: 30 }, { rotatedAt: 77 * DAY, rotationIntervalDays: 30 },
    { rotatedAt: 1, rotationIntervalDays: 0 }, { rotatedAt: 1, rotationIntervalDays: -5 }, { rotationIntervalDays: 30 }, { rotatedAt: NOW - DAY / 2, rotationIntervalDays: 0.5 },
    { rotatedAt: NOW + 3 * DAY, createdAt: 1 }, { rotatedAt: 0, createdAt: NOW },
  ];
  times.forEach((t, i) => {
    add("rotation_status", `${i}`, { times: t, now: NOW }, (v) => rotationStatus(v.times, v.now));
    add("rotation_label", `${i}`, { times: t, now: NOW }, (v) => rotationLabel(rotationStatus(v.times, v.now)));
  });

  type Store = { ref: string; kind: string; secret: string; label?: string; createdAt?: number; expiresAt?: number; rotationIntervalDays?: number };
  const stores: Store[] = [
    { ref: "r1", kind: "jwt", secret: "fake-secret" }, { ref: "r2", kind: "oauth", secret: "fake-secret", label: "prod", createdAt: 1000 },
    { ref: "r3", kind: "saml", secret: "fake", label: "" }, { ref: "r4", kind: "pem", secret: "-----BEGIN K-----\nQUJD\n-----END K-----", createdAt: 0 },
    { ref: "r5", kind: "apikey", secret: "fake-secret", expiresAt: 5, rotationIntervalDays: 30, createdAt: 2 }, { ref: "r6", kind: "basic", secret: "user:fake", expiresAt: 0 },
    { ref: "r7", kind: "jwt", secret: "fake", label: "quote \" back \\ tab \t nl \n del \u007f ls \u2028 emoji \ud83d\ude00" }, { ref: "r8", kind: "jwt", secret: "fake", rotationIntervalDays: 0 },
    { ref: "r9", kind: "jwt", secret: "fake", rotationIntervalDays: 1.5 }, { ref: "../x", kind: "jwt", secret: "fake" }, { ref: "ok", kind: "jwt", secret: "" },
  ];
  stores.forEach((s, i) => add("store_credential", `${i}`, s, (v) => {
    const files = new Map<string, Buffer>();
    try {
      storeCredential(safe, memIo(files), "/v", v as never);
    } catch (e) {
      return { error: (e as Error).message };
    }
    return { meta: files.get(`/v/${v.ref}.meta.json`)!.toString("utf8") };
  }));

  type Rotate = { prev: string; secret: string; rotatedAt?: number; expiresAt?: number };
  const full = '{"ref":"k1","kind":"jwt","createdAt":1000,"rotatedAt":1000,"last4":"AAAA","label":"prod","rotationIntervalDays":30}';
  const rotates: Rotate[] = [
    { prev: full, secret: "new-BBBB", rotatedAt: 5000 }, { prev: full, secret: "new-BBBB" }, { prev: full, secret: "new-BBBB", expiresAt: 9 },
    { prev: '{"ref":"other","kind":"pem","extra":{"a":[1,2.5,null,true]},"last4":"x"}', secret: "-----BEGIN K-----\nQUJD\n-----END K-----", rotatedAt: 1 },
    { prev: '{"ref":"k1","kind":"nope","last4":"AAAA","zzz":1}', secret: "new-CCCC", rotatedAt: 2 }, { prev: '{}', secret: "new-DDDD", rotatedAt: 3, expiresAt: 4 },
    { prev: ' { "ref" : "k1" , "n" : 1.0 , "e" : 1e3 } ', secret: "new-EEEE", rotatedAt: 4 }, { prev: '{"b":1,"a":2,"b":3}', secret: "new-FFFF", rotatedAt: 5 },
    { prev: '{"label":"\\ud800 lone","ref":"k1"}', secret: "new-GGGG", rotatedAt: 6 }, { prev: '{"10":1,"2":2,"ref":"k1"}', secret: "new-HHHH", rotatedAt: 7 },
    { prev: "not json", secret: "new-IIII", rotatedAt: 8 }, { prev: full, secret: "", rotatedAt: 9 },
  ];
  // A lone surrogate in kept metadata is U+FFFD in the port (PORTING.md), so it is normalised here.
  rotates.forEach((r, i) => add("rotate_credential", `${i}`, r, (v) => {
    const files = new Map<string, Buffer>([["/v/k1.meta.json", Buffer.from(v.prev, "utf8")]]);
    try {
      const res = rotateCredential(safe, memIo(files), "/v", { ref: "k1", secret: v.secret, rotatedAt: v.rotatedAt, expiresAt: v.expiresAt });
      return res === null ? { result: null } : { meta: files.get("/v/k1.meta.json")!.toString("utf8").replace("\\ud800", "\ufffd") };
    } catch (e) {
      return { error: (e as Error).message };
    }
  }));

  const listings: Array<Record<string, string>> = [
    {}, { "a.meta.json": full }, { "a.meta.json": "not json" }, { "a.meta.json": '{"ref":5}' }, { "a.meta.json": "null" }, { "a.meta.json": "[1]" },
    { "a.meta.json": '{"ref":"a","kind":"pem","extra":1}' }, { "a.bin": "x", "a.meta.json": '{"ref":"a","kind":"jwt"}', "b.meta.json": '{"ref":"b","kind":"basic","label":"L"}' },
    { "bad name.meta.json": '{"ref":"a","kind":"jwt"}' }, { ".meta.json": '{"ref":"a","kind":"jwt"}' }, { "a.meta.json": '{"ref":"../zzz","kind":"jwt"}' },
    { "a.meta.json": '{"ref":"a","kind":"jwt","last4":"\\udc00"}' },
  ];
  listings.forEach((l, i) => add("list_credentials", `${i}`, l, (v) => {
    const files = new Map(Object.entries(v).map(([k, text]) => [`/v/${k}`, Buffer.from(text, "utf8")]));
    return JSON.parse(JSON.stringify(listCredentials(memIo(files), "/v")).replace("\\udc00", "\ufffd"));
  }));
}
