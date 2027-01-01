// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// The TypeScript side of tests/personal_port_bun.rs: the real unzip.ts, import_adapters.ts, importer.ts,
// vault_export.ts and loadExportData of desktop/personal.ts. Made-up data, temporary folders.
// Usage: bun interop_personal_port.ts <file>; the file holds a JSON list of [name, argument] operations, and one JSON
// list with one result per operation is printed.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { loadExportData } from "../../../../desktop/personal.ts";
import { buildCuiArchive, buildVault, isSafeUrl, type CuiDesignation } from "../../../../harness/export/vault_export.ts";
import { randomKey } from "../../../../harness/personal/crypto.ts";
import { cleanGrokText, grokTimeMs, isConversationShard, parseExport, type ImportVendor, type ImportedConversation } from "../../../../harness/personal/import_adapters.ts";
import { importConversations } from "../../../../harness/personal/importer.ts";
import { PersonalStore, type PersonalGraph, type PersonalScope } from "../../../../harness/personal/store.ts";
import { listZipEntries, readAllZipEntries, readZipEntriesMatching, readZipEntry } from "../../../../harness/personal/unzip.ts";
import type { ScannerClient } from "../../../../harness/security/scanner_client.ts";

const b64 = (b: Buffer) => b.toString("base64");
const attempt = (run: () => unknown): unknown => {
  try { return run(); } catch { return "error"; }
};
// A file is written as UTF-8, where half a surrogate pair becomes U+FFFD.
const written = <T extends { files: { path: string; content: string }[] }>(build: T): T => ({
  ...build,
  files: build.files.map((f) => ({ path: f.path.toWellFormed(), content: f.content.toWellFormed() })),
});
const clean = { scan: async () => ({ findings: [] }) } as unknown as ScannerClient;

async function run([name, arg]: [string, any]): Promise<unknown> {
  switch (name) {
    case "unzip": {
      const zip = Buffer.from(arg, "base64");
      return {
        list: attempt(() => listZipEntries(zip)),
        shards: attempt(() => readZipEntriesMatching(zip, isConversationShard).map((e) => [e.name, b64(e.data)])),
        entry: attempt(() => { const e = readZipEntry(zip, "Conversations.JSON"); return e ? b64(e) : null; }),
        all: attempt(() => readAllZipEntries(zip, { maxTotalBytes: 1000 }).map((e) => [e.name, b64(e.data)])),
      };
    }
    case "parse": {
      const [json, hint] = arg as [string, ImportVendor | null];
      try { return parseExport(JSON.parse(json), hint ?? undefined); } catch (e) { return { error: (e as Error).message }; }
    }
    case "grokTime": return (arg as unknown[]).map(grokTimeMs);
    case "cleanGrok": return (arg as string[]).map(cleanGrokText);
    case "shard": return (arg as string[]).map(isConversationShard);
    case "safeUrl": return (arg as string[]).map(isSafeUrl);
    case "sorted": return (arg as string[]).slice().sort((a, b) => a.localeCompare(b));
    case "vault": {
      const [graph, scopes, now] = arg as [PersonalGraph, PersonalScope[], string];
      return written(buildVault(graph, { scopes, now }));
    }
    case "archive": {
      const [graph, now, designation] = arg as [PersonalGraph, string, CuiDesignation];
      return written(buildCuiArchive(graph, { now, designation }));
    }
    case "load": {
      const r = loadExportData(arg as string);
      // A damaged archive has its own message on each side.
      return r.ok ? r : { ok: false, error: r.error.replace(/^(Couldn't read that \.zip: ).*/s, "$1") };
    }
    case "import": {
      const [dir, conversations, cap] = arg as [string, ImportedConversation[], number | null];
      const store = PersonalStore.createWithKey(join(dir, "ts-import.enc"), randomKey());
      const summary = await importConversations(store, clean, conversations, { vendor: "openai", scope: "work", maxMessages: cap ?? undefined });
      const graph = store.graph();
      const named = new Map(graph.entities.map((e) => [e.id, e.name]));
      return {
        summary: [summary.conversations, summary.messages, summary.learned, summary.blocked, summary.skipped],
        entities: graph.entities.map((e) => [e.name, e.kind, e.trust_label, e.confidence]),
        facts: graph.facts.map((f) => [named.get(f.entity_id), f.statement, f.scope, f.confidence, f.source_session_id, f.source_run_id]),
        links: graph.links.map((l) => [named.get(l.from_entity_id), named.get(l.to_entity_id), l.relation]),
      };
    }
    default: throw new Error(`unknown operation ${name}`);
  }
}

const ops = JSON.parse(readFileSync(process.argv[2]!, "utf8")) as [string, unknown][];
const results: unknown[] = [];
for (const op of ops) results.push(await run(op));
process.stdout.write(JSON.stringify(results));
