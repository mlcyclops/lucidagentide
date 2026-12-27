// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes vault_view.json, the golden outputs of desktop/renderer/vault_settings_view.ts's pure
// functions, checked by native/crates/lucid-ui/tests/vault_golden.rs.
//
// Run from anywhere: bun native/fixtures/lucid-ui/vault/export_vault_view.ts
//
// Format: a JSON array with one case per line; every case is a flat array of strings or nulls,
// non-ASCII escaped as \uXXXX, so the Rust test reads it with a tiny line parser (lucid-ui has no
// serde_json). All values are obvious fakes.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  sourceLabel,
  kindLabel,
  whereUsed,
  shortDate,
  passphraseStrength,
  parseVaultList,
  type VaultMetaView,
} from "../../../../desktop/renderer/vault_settings_view.ts";

type Cell = string | null;
const cases: Cell[][] = [];

for (const s of ["typed", "migrated-settings", "migrated-safestorage", "env-import", "agent-request", "restore", "destination-pull", "unknown-src", ""])
  cases.push(["source", s, sourceLabel(s)]);
for (const k of ["apikey", "token", "bearer", "pat", "oauth", "password", "basic", "pem", "jwt", "saml", "json", "other", "mystery", ""])
  cases.push(["kind", k, kindLabel(k)]);

// [ref, envName, workspace]
const refs: Cell[][] = [
  ["ws:abc123:OPENAI_API_KEY", null, "/home/fake/proj"],
  ["ws:abc123:OPENAI_API_KEY", "FAKE_ENV", "/home/fake/proj/"],
  ["ws:abc123:A:B", null, null],
  ["ws:abc123:X", null, "C:\\Users\\fake\\repo\\"],
  ["ws:abc123:X", null, "C:\\Users\\fake\\repo"],
  ["ws:abc123:X", null, "/"],
  ["ws:abc123", null, "/home/fake/p"],
  ["key:openai", null, null],
  ["mcp:github", null, null],
  ["account:fake@example.com", null, null],
  ["oauth:google:fake", null, null],
  ["oauth:", null, null],
  ["kg:dek:v1", null, null],
  ["turn:credential", null, null],
  ["git_pat", null, null],
  ["git_pat_github.com", null, null],
  ["figma_pat", null, null],
  ["meeting_hub_token", null, null],
  ["lpkey_x", null, null],
  ["plain_ref", "FAKE_TOKEN", null],
  ["plain_ref", null, null],
];
for (const [ref, env, ws] of refs) {
  const m: VaultMetaView = { ref: ref!, label: "L", kind: "other", source: "typed", addedAt: 0, updatedAt: 0 };
  if (env !== null) m.envName = env;
  if (ws !== null) m.scope = { workspace: ws };
  cases.push(["where", ref, env, ws, whereUsed(m)]);
}

for (const p of [
  "", "abcdefghi", "abcdefghij", "abcdefghijklmn", "abcdefghijklmnopqrst", "Abcdefgh1!",
  "Abcdefghij1", "abc def ghi jkl", "  a b c d  ", "aaaaaaaaaaaaaaaaaaaaaa", "AAAAAAAAAAAA1",
  "\u{1F600}".repeat(9), "\u{1F600}".repeat(5) + "abcde", "\u{1F600}".repeat(10), "\u{1F600}".repeat(14), "\u{1F600}".repeat(20), "fake horse battery staple", "ab\tcd\nef gh ij",
]) {
  const r = passphraseStrength(p);
  cases.push(["strength", p, String(r.score), r.label]);
}

for (const ms of [undefined, 0, -1, NaN, Infinity]) cases.push(["date", ms === undefined ? null : String(ms), shortDate(ms)]);

const lists: unknown[] = [
  { status: { state: "unlocked", custody: "os-keychain", entries: 2, crypto: { module: "aws-lc", fips: true } },
    entries: [
      { ref: "key:openai", label: "OpenAI", kind: "apikey", source: "typed", addedAt: 1700000000000, updatedAt: 1700000001000,
        rotatedAt: 1700000002000, expiresAt: 1800000000000, rotationIntervalDays: 90, last4: "fake", envName: "OPENAI_API_KEY" },
      { ref: "ws:abc:TOKEN", scope: { workspace: "/home/fake/proj" } },
    ] },
  { status: { state: "locked" }, entries: [] },
  { status: { state: "unlocked", crypto: { module: "ring", fips: "yes" } }, entries: [{ ref: "a" }] },
  { status: { state: "unlocked", crypto: { fips: true } }, entries: [] },
  { status: { state: "unlocked", crypto: null, custody: 7, entries: "2" }, entries: [{ ref: "a" }, { ref: "b" }] },
  { status: { state: "x" }, entries: [{ ref: "r", label: 5, kind: null, source: [], addedAt: "1", updatedAt: 1.5, last4: 1234,
    scope: { workspace: "" }, envName: false, extra: "ignored" }] },
  { status: { state: "x" }, entries: [{ ref: "r", scope: { workspace: 3 } }] },
  { status: { state: "x" }, entries: [{ ref: "r", scope: "str" }] },
  null, 5, "str", [], {},
  { entries: [] },
  { status: {}, entries: [] },
  { status: { state: 1 }, entries: [] },
  { status: null, entries: [] },
  { status: { state: "x" }, entries: {} },
  { status: { state: "x" }, entries: [null] },
  { status: { state: "x" }, entries: [{ label: "no ref" }] },
  { status: { state: "x" }, entries: [{ ref: 5 }] },
  { status: { state: "x" }, entries: [{ ref: "ok" }, 3] },
];
const n = (v: number | undefined): Cell => (v === undefined ? null : String(v));
for (const l of lists) {
  const v = parseVaultList(l);
  const out: Cell[] = ["list", JSON.stringify(l)];
  if (!v) out.push(null);
  else {
    const s = v.status;
    out.push(s.state, s.custody ?? null, String(s.entries), s.crypto ? s.crypto.module : null, s.crypto ? String(s.crypto.fips) : null);
    for (const e of v.entries)
      out.push(e.ref, e.label, e.kind, e.source, e.scope?.workspace ?? null, e.envName ?? null, String(e.addedAt), String(e.updatedAt),
        n(e.rotatedAt), n(e.expiresAt), n(e.rotationIntervalDays), e.last4 ?? null);
  }
  cases.push(out);
}

const ascii = (s: string): string => s.replace(/[^\x20-\x7e]/g, (c) => "\\u" + c.charCodeAt(0).toString(16).padStart(4, "0"));
const body = "[\n" + cases.map((c) => ascii(JSON.stringify(c))).join(",\n") + "\n]\n";
writeFileSync(join(import.meta.dir, "vault_view.json"), body);
console.log(`wrote ${cases.length} cases`);
