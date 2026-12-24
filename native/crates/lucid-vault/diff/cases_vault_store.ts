// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the pure parts of desktop/engine_vault.ts, vault_store.ts and vault_backup.ts. gen.ts calls the
// default export with its `add`. What touches a vault file runs live: interop_engine_vault.ts, interop_vault_store.ts.

import { inferMeta, vaultLast4, type VaultKind } from "../../../../desktop/engine_vault.ts";
import { parseVaultBackup } from "../../../../desktop/vault_backup.ts";
import { credViewOf, isVaultRef, mintCredRef, workspaceRef } from "../../../../desktop/vault_store.ts";
import type { Add } from "./gen.ts";

export default function vaultStoreCases(add: Add): void {
  const refs = [
    "", "a", "_a", "-a", ".a", ":a", "a b", "a/b", "a\\b", "a\n", "\u00e9", "a\u00e9", "key:A_KEY", "key:", "key:1A", "key:A-B", "key:A\n", "KEY:A", "account:x", "accounts", "mcp:docs", "mcp:",
    "turn:credential", "turn:credentials", "oauth:a:b", "ws:0123456789abcdef:API_KEY", "ws:0123456789ABCDEF:API_KEY", "ws:0123456789abcde:API_KEY", "ws:0123456789abcdef0:API_KEY",
    "ws:0123456789abcdef:", "ws:0123456789abcdef:1A", "ws:0123456789abcdef:A:B", "ws:0123456789abcdef:A\n", "figma_pat", "git_pat_x.y", "cred_a_b", "a@b+c-d.e", "x".repeat(200), "x".repeat(201), "constructor", "7",
    "turn:credential@0a1b2c3d", "turn:credential@", "turn:credential:x",
  ];
  refs.forEach((r, i) => {
    add("is_vault_ref", `${i}`, r, isVaultRef);
    add("infer_meta", `${i}`, r, (x) => { const m = inferMeta(x); return { kind: m.kind, label: m.label, envName: m.envName ?? null }; });
  });

  const lists: string[][] = [
    refs.filter(isVaultRef),
    ["a_b", "a-b", "a.b", "a:b", "a@b", "a+b", "ab", "aB", "Ab", "AB", "a1", "a10", "a2", "0", "9", "10", "key:A", "key:a", "key_A", "KEY:A", "z", "Z", "a__b", "a_-b"],
    ["b", "a", "B", "A"], ["ab", "a-b", "a-c", "ac", "aB-", "ab_"], ["aBc", "abC", "ABc", "abc", "Abd"], ["x1", "x", "x_", "x-1"], ["key:B", "account:B", "mcp:a", "ws:1:A"],
    ["a9", "aa", "a_"], ["1a", "1A", "1-a", "1"], ["secret:prod_jwt_2", "secret:prod_jwt", "secret:prod-jwt"],
  ];
  lists.forEach((l, i) => add("compare_refs", `${i}`, l, (x) => [...x].sort((a, b) => a.localeCompare(b))));

  const values: Array<[string, VaultKind]> = [
    ["", "token"], ["12345678901", "token"], ["123456789012", "token"], ["12345678901 \n", "token"], ["            ", "token"], ["\u4e2d".repeat(12), "token"], ["abcdefgh\u{1f600}\u{1f600}", "token"], ["abcdefgh1\u{1f600}x", "token"],
    ["-----BEGIN KEY-----\nABCDEFGH\n-----END KEY-----\n", "pem"], ["-----BEGIN KEY-----\nABCDEFGH\n-----END KEY-----\n", "token"], ["-----BEGIN KEY-----", "pem"], ["a b c d e f g h", "pem"],
  ];
  values.forEach(([value, kind], i) => add("vault_last4", `${i}`, { value, kind }, (x) => vaultLast4(x.value, x.kind) ?? null));

  for (const [i, path] of ["", "/", "/home/x/App", "/home/x/app", "/w/\u00e9\u4e2d", "/a b", "relative", "C:/x", "/x/", "/home/x/App/sub"].entries()) {
    add("workspace_ref", `${i}`, { path, env: "API_KEY" }, (x) => workspaceRef(x.path, x.env));
  }
  for (const [i, kind] of ["pat", "", "a-b_c", "x".repeat(30), "\u00e9", "Json", "bearer", "a b", "1", "!!"].entries()) {
    add("mint_cred_ref", `${i}`, { kind, at: 1_700_000_000_000 + i }, (x) => mintCredRef(x.kind, x.at).replace(/_[0-9a-z]+$/, "_"));
  }

  const meta = { ref: "r", label: "l", kind: "pat", source: "typed", addedAt: 5, updatedAt: 9 } as const;
  const metas = [{}, { rotatedAt: 7 }, { rotatedAt: 0 }, { last4: "abcd" }, { expiresAt: 0 }, { expiresAt: 1.5 }, { rotationIntervalDays: 90 }, { envName: "E", scope: { workspace: "w" } }, { source: "restore" }, { kind: "saml" }];
  metas.forEach((m, i) => add("cred_view", `${i}`, { ...meta, ...m }, (x) => credViewOf(x as never)));

  const b64 = (n: number) => Buffer.alloc(n, 0xfb).toString("base64");
  const good = { v: 1, kdf: { algo: "PBKDF2-HMAC-SHA256", iter: 600000, salt: b64(16) }, alg: "A256GCM", iv: b64(12), tag: b64(16), ct: b64(5) };
  const kdf = (o: object) => ({ ...good, kdf: { ...good.kdf, ...o } });
  const files: unknown[] = [
    good, { ...good, extra: 1 }, { ...good, v: 2 }, { ...good, v: "1" }, { ...good, v: true }, { ...good, alg: "A128GCM" }, { ...good, kdf: null }, { ...good, kdf: [] }, kdf({ algo: "x" }),
    kdf({ iter: 99_999 }), kdf({ iter: 100_000 }), kdf({ iter: 10_000_000 }), kdf({ iter: 10_000_001 }), kdf({ iter: 600000.5 }), kdf({ iter: "600000" }), kdf({ iter: null }), kdf({ iter: -600000 }), kdf({ iter: 4_295_567_296 }),
    kdf({ salt: b64(15) }), kdf({ salt: "" }), kdf({ salt: 5 }), { ...good, iv: "not base64!" }, { ...good, iv: b64(13) }, { ...good, tag: b64(12) }, { ...good, ct: "" }, { ...good, ct: null }, { ...good, ct: "AA=A" },
    { ...good, iv: b64(12).replaceAll("+", "-").replaceAll("/", "_") }, { ...good, iv: `${b64(12)}\n` }, null, [], "x", 5, {},
  ];
  files.forEach((f, i) => add("parse_backup", `${i}`, JSON.stringify(f), (text) => {
    try { return { ok: parseVaultBackup(text) }; } catch (e) { return { code: (e as { code: string }).code, message: (e as Error).message }; }
  }));
  for (const [name, text] of [["cut", "{\"v\":1"], ["empty", ""], ["exponent", JSON.stringify(good).replace("600000", "6e5")], ["float", JSON.stringify(good).replace("\"v\":1", "\"v\":1.0")]] as const) {
    add("parse_backup", name, text, (t) => { try { return { ok: parseVaultBackup(t) }; } catch (e) { return { code: (e as { code: string }).code, message: (e as Error).message }; } });
  }
}
