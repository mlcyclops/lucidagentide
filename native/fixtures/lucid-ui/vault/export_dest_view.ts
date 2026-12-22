// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes dest_view.json, the golden outputs of desktop/renderer/vault_dest_card.ts (destSummary,
// autoBackupLine, and the texts vaultDestCardHtml draws), checked by
// native/crates/lucid-ui/tests/vault_dest_golden.rs.
//
// Run: TZ=UTC LC_ALL=en_US.UTF-8 bun native/fixtures/lucid-ui/vault/export_dest_view.ts
// (the Rust port renders dates in UTC, en-US; the original follows the OS).
//
// Format: a JSON array, one case per line, each a flat array of strings or nulls. All values are
// obvious fakes.

import { writeFileSync } from "node:fs";
import { join } from "node:path";
import {
  autoBackupLine, destSummary, vaultDestCardHtml, type DestinationsData, type DestRow, type VaultRefOption,
} from "../../../../desktop/renderer/vault_dest_card.ts";

if (new Date(0).getTimezoneOffset() !== 0) throw new Error("run with TZ=UTC");

type Cell = string | null;
const cases: Cell[][] = [];

// One pass, so "&amp;lt;" decodes to "&lt;" and never further (no double unescaping).
const ENTITY: Record<string, string> = { "&lt;": "<", "&gt;": ">", "&quot;": '"', "&amp;": "&" };
const unesc = (s: string): string => s.replace(/&(?:lt|gt|quot|amp);/g, (m) => ENTITY[m]!);
// Tags are removed until none is left, then entities decoded once: decoding can't create a tag.
const stripTags = (html: string): string => {
  let prev: string;
  do {
    prev = html;
    html = html.replace(/<[^>]*>/g, "");
  } while (html !== prev);
  return html;
};
const text = (html: string): string => unesc(stripTags(html));
const data = (installed: boolean, destinations: DestRow[], version: string | null = "0.9.0"): DestinationsData => ({
  addon: { installed, note: "Fake note about the fake add-on.", version: installed ? version : null },
  kinds: ["azure-kv", "aws-sm", "gcp-sm", "hashicorp-vault"],
  destinations,
});

const base: DestRow = { id: "dest-1", name: "Fake <KV>", kind: "azure-kv", config: { vaultName: "fake-kv", cloud: "usgov", auth: "azure-cli" }, addedAt: Date.UTC(2026, 10, 1) };
const rows: DestRow[] = [
  base,
  { ...base, config: { vaultName: "fake-kv", cloud: "public", auth: "client-secret", tenantId: "fake.example", clientId: "fake-client", clientSecretRef: "key:fake" }, addedAt: Date.UTC(2026, 0, 31, 13, 5) },
  { ...base, config: { vaultName: "fake-kv", cloud: "mars", auth: "telepathy" }, addedAt: Date.UTC(2026, 11, 31, 23, 59) },
  { ...base, config: { cloud: "public" }, addedAt: Date.UTC(2026, 5, 15, 12, 0) },
  { ...base, config: {}, addedAt: Date.UTC(2024, 1, 29, 0, 30) },
  { ...base, kind: "aws-sm", config: { region: "us-east-1", roleRef: "key:fake-role" }, addedAt: 0 },
  { ...base, kind: "hashicorp-vault", config: { addr: "https://vault.fake" }, addedAt: Date.UTC(1969, 6, 20, 20, 17) },
  { ...base, kind: "mystery", config: {}, addedAt: Date.UTC(2030, 2, 1, 11, 59) },
  { ...base, addedAt: 8.64e15 },
  { ...base, addedAt: 8.64e15 + 1 },
  { ...base, autoBackup: true },
  { ...base, autoBackup: true, lastAutoBackup: { at: Date.UTC(2026, 11, 21, 9, 7), ok: true, pushed: 2, detail: "ok" } },
  { ...base, lastAutoBackup: { at: Date.UTC(2026, 11, 21, 12, 0), ok: true, pushed: 1, detail: "ok" } },
  { ...base, autoBackup: true, lastAutoBackup: { at: Date.UTC(2026, 11, 21, 0, 0), ok: false, pushed: 0, detail: "403 Fake Secrets Officer" } },
];
for (const r of rows) {
  const j = JSON.stringify(r);
  cases.push(["summary", j, destSummary(r)]);
  cases.push(["auto", j, autoBackupLine(r)]);
}

for (const kind of ["azure-kv", "aws-sm", "gcp-sm", "hashicorp-vault", "mystery"]) {
  const h = vaultDestCardHtml(data(true, [{ ...base, kind }]), [], true);
  cases.push(["kind", kind, unesc(/lp-pill ok">([^<]*)</.exec(h)?.[1] ?? "")]);
}

for (const n of [1, 2, 5]) {
  const h = vaultDestCardHtml(data(false, Array.from({ length: n }, (_, i) => ({ ...base, id: `d${i}` }))), [], true);
  cases.push(["stale", String(n), unesc(/<span>([^<]*saved while[^<]*)<\/span>/.exec(h)?.[1] ?? "")]);
}

for (const v of ["0.9.0", null, ""]) {
  const h = vaultDestCardHtml(data(true, [], v), [], true);
  cases.push(["banner", v, text(/data-vd-state="installed">(.*?)<\/span><\/div>/s.exec(h)?.[1] ?? "")]);
}

for (const e of ["the engine did not answer", ""]) {
  const h = vaultDestCardHtml(null, [], true, e);
  cases.push(["error", e, text(/set-note warn">(.*?)<\/div>/s.exec(h)?.[1] ?? "")]);
}

const refSets: VaultRefOption[][] = [
  [],
  [{ ref: "key:fake", label: "Fake client", kind: "password" }, { ref: "key:same", label: "key:same", kind: "token" }, { ref: "key:nolabel", label: "", kind: "other" }],
];
for (const refs of refSets) {
  const h = vaultDestCardHtml(data(true, []), refs, true);
  const sel = /id="vdSecretRef">(.*?)<\/select>/s.exec(h)?.[1] ?? "";
  const opts = [...sel.matchAll(/<option value="[^"]*">([^<]*)<\/option>/g)].map((m) => unesc(m[1]!));
  cases.push(["refs", JSON.stringify(refs.map((r) => ({ ref: r.ref, label: r.label }))), opts.join("\n")]);
}

const esc = (s: string): string => s.replace(/[\u007f-\uffff]/g, (c) => `\\u${c.charCodeAt(0).toString(16).padStart(4, "0")}`);
const out = `[\n${cases.map((c) => esc(JSON.stringify(c))).join(",\n")}\n]\n`;
writeFileSync(join(import.meta.dir, "dest_view.json"), out);
console.log(`wrote ${cases.length} cases`);
