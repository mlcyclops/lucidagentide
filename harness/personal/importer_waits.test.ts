// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/importer_waits.test.ts - an import and a scanner that is slow to answer. The real ScannerClient
// runs a stand-in server.py that starts late or hangs, as a slow computer makes the real one do.

import { afterAll, expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ScannerClient } from "../security/scanner_client.ts";
import { randomKey } from "./crypto.ts";
import { heuristicExtractor, type Extractor } from "./distiller.ts";
import { importConversations } from "./importer.ts";
import { PersonalStore } from "./store.ts";

/** Starts after `__START__` seconds. A text with HANG-ONCE gets no answer the first time, one with HANG-ALWAYS
 *  none until a file `healed` lies beside the program. */
const SERVER = `import json, os, sys, time
here = os.path.dirname(os.path.abspath(__file__))
def there(name): return os.path.exists(os.path.join(here, name))
time.sleep(__START__)
for line in sys.stdin:
    request = json.loads(line)
    if "HANG-ALWAYS" in request["text"] and not there("healed"):
        time.sleep(600)
    if "HANG-ONCE" in request["text"] and not there("hung"):
        open(os.path.join(here, "hung"), "w").close()
        time.sleep(600)
    print(json.dumps({"id": request["id"], "findings": [], "scanner_version": "stand-in"}), flush=True)
`;

const roots: string[] = [];
const scanners: ScannerClient[] = [];
afterAll(() => {
  for (const s of scanners) s.stop();
  for (const r of roots) rmSync(r, { recursive: true, force: true });
});

function setUp(startSeconds = 0) {
  const dir = mkdtempSync(join(tmpdir(), "lucid-import-waits-"));
  roots.push(dir);
  writeFileSync(join(dir, "server.py"), SERVER.replace("__START__", String(startSeconds)));
  const scanner = new ScannerClient({ timeoutMs: 1000, resolveDir: () => ({ dir, usable: true, source: "env", note: "" }) });
  scanners.push(scanner);
  scanner.start(); // as desktop/personal.ts does
  const key = randomKey();
  const file = join(dir, "store.enc");
  return { dir, scanner, file, key, store: PersonalStore.createWithKey(file, key) };
}

const said = (...texts: string[]) => [{ id: "c", title: "t", messages: texts.map((text) => ({ role: "user" as const, text })) }];
const THREE = ["I prefer Rust", "HANG-ALWAYS I like vim", "I use Kubernetes"];
const statements = (store: PersonalStore) => store.graph().facts.map((f) => f.statement).sort();

test("an import waits for a scanner that is still starting", async () => {
  const { scanner, store } = setUp(2.5);
  const sum = await importConversations(store, scanner, said("I prefer Rust", "I use Kubernetes"), { vendor: "openai", scope: "personal" });
  expect(sum).toMatchObject({ messages: 2, blocked: 0 });
  expect(sum.failed).toBeUndefined();
  expect(sum.learned).toBeGreaterThanOrEqual(2);
}, 30_000);

test("without a first answer the import fails and nothing counts as blocked", async () => {
  const { scanner, store } = setUp(600);
  const sum = await importConversations(store, scanner, said("I prefer Rust"), { vendor: "openai", scope: "personal", scannerWaitMs: 1500 });
  expect(sum).toMatchObject({ messages: 0, learned: 0, blocked: 0 });
  expect(sum.failed).toContain("did not answer");
  expect(store.graph().facts).toEqual([]);
}, 30_000);

test("the wait for the first answer can be stopped", async () => {
  const { scanner, store } = setUp(600);
  const stop = new AbortController();
  const running = importConversations(store, scanner, said("I prefer Rust"), { vendor: "openai", scope: "personal", signal: stop.signal });
  stop.abort(); // the import is waiting for the scanner now
  const sum = await running;
  expect(sum).toMatchObject({ cancelled: true, messages: 0, blocked: 0 });
  expect(sum.failed).toBeUndefined();
}, 30_000);

test("a scan without an answer is tried once more", async () => {
  const { scanner, store } = setUp();
  const sum = await importConversations(store, scanner, said("I prefer Rust", "HANG-ONCE I like vim", "I use Kubernetes"), { vendor: "openai", scope: "personal" });
  expect(sum).toMatchObject({ messages: 3, blocked: 0 });
  expect(sum.failed).toBeUndefined();
  expect(statements(store).join(" ")).toContain("vim");
}, 30_000);

test("a second scan without an answer stops the import, and the same file again adds only the rest", async () => {
  const { dir, scanner, store, file, key } = setUp();
  const asked: string[] = [];
  const extract: Extractor = (turn) => { asked.push(turn.user); return heuristicExtractor(turn); };
  const run = (into: PersonalStore) => importConversations(into, scanner, said(...THREE), { vendor: "openai", scope: "personal", extract, scannerWaitMs: 1500 });

  const first = await run(store);
  expect(first).toMatchObject({ messages: 1, blocked: 0 });
  expect(first.failed).toContain("stopped answering");
  expect(asked).toEqual([THREE[0]!]); // nothing unscanned reached the extractor

  writeFileSync(join(dir, "healed"), "");
  const saved = PersonalStore.openWithKey(file, key);
  const kept = statements(saved);
  expect(kept.length).toBeGreaterThan(0);
  asked.length = 0;
  const again = await run(saved);
  expect(again).toMatchObject({ messages: 2, blocked: 0 });
  expect(again.failed).toBeUndefined();
  expect(asked).toEqual([THREE[1]!, THREE[2]!]); // what was imported is not asked about again
  const all = statements(saved);
  expect(all).toEqual([...new Set(all)]);
  expect(all).toEqual(expect.arrayContaining(kept));
  expect(all.length).toBeGreaterThan(kept.length);
}, 30_000);
