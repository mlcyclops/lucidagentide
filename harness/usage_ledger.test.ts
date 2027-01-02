// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/usage_ledger.test.ts — P10.2 (ADR-0011): the cross-model cost & savings ledger.
// Aggregation is read-only over omp session .jsonl; the savings figure is DERIVED from the
// data (cache reads billed at ~10% of input → est. savings = cost.cacheRead × 9), so it's
// tested against a fixture with a known cost breakdown.

import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { tmpdir } from "node:os";
import { __resetUsageLedger, ledgerProvider, setUsageLedgerStore, usageLedger } from "../tools/memory_data.ts";
import { noteSessionFileChanged } from "../tools/session_files.ts";

const roots: string[] = [];
afterAll(() => { for (const r of roots) try { rmSync(r, { recursive: true, force: true }); } catch { /* ignore */ } });

function fixtureRoot(): string {
  const root = mkdtempSync(join(tmpdir(), "lucid-ledger-"));
  roots.push(root);
  const sess = (name: string, lines: object[]) => {
    const dir = join(root, name); mkdirSync(dir, { recursive: true });
    writeFileSync(join(dir, "s.jsonl"), lines.map((l) => JSON.stringify(l)).join("\n") + "\n", "utf8");
  };
  // session 1 — Opus, one turn with a big cache READ (the source of savings)
  sess("a", [
    { type: "session", cwd: "/x", timestamp: "2026-06-19T00:00:00Z" },
    { type: "model_change", model: "anthropic/claude-opus-4-8" },
    { type: "message", message: { model: "claude-opus-4-8", usage: { input: 100, output: 50, cacheRead: 900, cacheWrite: 0, totalTokens: 1050, cost: { input: 0.0005, output: 0.00375, cacheRead: 0.00045, cacheWrite: 0, total: 0.0047 } } } },
  ]);
  // session 2 — a gov GPT model, no cache
  sess("b", [
    { type: "session", cwd: "/y", timestamp: "2026-06-19T01:00:00Z" },
    { type: "message", message: { model: "asksage-openai/gpt-5.2", usage: { input: 200, output: 80, cacheRead: 0, cacheWrite: 0, totalTokens: 280, cost: { input: 0.001, output: 0.004, cacheRead: 0, cacheWrite: 0, total: 0.005 } } } },
  ]);
  return root;
}

test("aggregates per model with derived savings + cache hit-rate", async () => {
  const led = await usageLedger({ root: fixtureRoot() });
  expect(led.models.length).toBe(2);
  const opus = led.models.find((m) => m.model === "claude-opus-4-8")!;
  expect(opus.turns).toBe(1);
  expect(opus.tokens.cacheRead).toBe(900);
  expect(opus.cost.total).toBeCloseTo(0.0047, 6);
  // savings = cost.cacheRead × 9
  expect(opus.savings).toBeCloseTo(0.00045 * 9, 8);
  // cache hit-rate = cacheRead / (cacheRead + cacheWrite + input) = 900 / 1000
  expect(opus.cacheHitRate).toBeCloseTo(0.9, 6);
  expect(opus.provider).toBe("anthropic");
  expect(opus.source).toBe("subscription");
});

test("classifies provider + strips the gateway prefix from the model id", async () => {
  const led = await usageLedger({ root: fixtureRoot() });
  const gpt = led.models.find((m) => m.model === "gpt-5.2")!; // asksage-openai/ prefix stripped
  expect(gpt).toBeTruthy();
  expect(gpt.provider).toBe("openai");
});

test("totals sum across models; sorted by spend; all subscription (no local)", async () => {
  const led = await usageLedger({ root: fixtureRoot() });
  expect(led.totals.sessions).toBe(2);
  expect(led.totals.cost).toBeCloseTo(0.0047 + 0.005, 6);
  expect(led.totals.savings).toBeCloseTo(0.00045 * 9, 8);
  expect(led.models[0]!.cost.total).toBeGreaterThanOrEqual(led.models[1]!.cost.total); // sorted desc
  expect(led.bySource.local.cost).toBe(0);
  expect(led.bySource.subscription.cost).toBeCloseTo(led.totals.cost, 6);
});

test("missing/empty root yields an empty ledger (never throws)", async () => {
  const led = await usageLedger({ root: join(tmpdir(), "lucid-no-such-" + process.pid) });
  expect(led.models.length).toBe(0);
  expect(led.totals.cost).toBe(0);
});

test("ledgerProvider maps known + local model families", () => {
  expect(ledgerProvider("claude-opus-4-8")).toBe("anthropic");
  expect(ledgerProvider("gpt-5.2")).toBe("openai");
  expect(ledgerProvider("google-gemini-2.5-flash")).toBe("google");
  expect(ledgerProvider("llama-3-70b")).toBe("local");
  expect(ledgerProvider("rag")).toBe("asksage-rag");
});

// P-PERF.IDLE1: the per-file totals survive a restart, so a boot reads only transcripts that changed. Proof: after a
// "restart" a file whose bytes changed but whose mtime did not is answered from the store, not re-read; a real
// change (new mtime) is re-read.
test("the store answers unchanged files after a restart; a changed file is re-read", async () => {
  const root = fixtureRoot();
  const storeDir = mkdtempSync(join(tmpdir(), "lucid-ledger-store-"));
  roots.push(storeDir);
  setUsageLedgerStore(join(storeDir, "ledger.json"));
  try {
    // A whole-second mtime, so restoring it after the rewrite is exact on every filesystem.
    const file = join(root, "b", "s.jsonl");
    const pinned = new Date(Math.floor(Date.now() / 1000) * 1000 - 60_000);
    utimesSync(file, pinned, pinned);
    __resetUsageLedger();
    const first = await usageLedger({ root });
    expect(existsSync(join(storeDir, "ledger.json"))).toBe(true);
    writeFileSync(file, JSON.stringify({ type: "message", message: { model: "gpt-5.2", usage: { input: 1, output: 1, totalTokens: 2, cost: { total: 9 } } } }) + "\n", "utf8");
    utimesSync(file, pinned, pinned);
    __resetUsageLedger(); // a restart: memory empty, the store remains
    const again = await usageLedger({ root });
    expect(again.totals.cost).toBeCloseTo(first.totals.cost, 8);
    utimesSync(file, pinned, new Date(pinned.getTime() + 5000));
    noteSessionFileChanged(file); // what the watcher reports a moment later, without waiting on it
    const changed = await usageLedger({ root });
    expect(changed.models.find((m) => m.model === "gpt-5.2")!.cost.total).toBe(9);
  } finally {
    setUsageLedgerStore(null);
    __resetUsageLedger();
  }
});

// P-COST.1 (ADR-0877): a subagent writes its own transcript below its session's. Its spend was not counted at all.
const answer = (model: string, cost: number): object => ({ type: "message", message: { model, usage: { input: 10, output: 1, totalTokens: 11, cost: { total: cost } } } });
function withSubagents(): string {
  const root = fixtureRoot(), put = (p: string, lines: object[]): void => { mkdirSync(join(p, ".."), { recursive: true }); writeFileSync(p, lines.map((l) => JSON.stringify(l)).join("\n") + "\n"); };
  put(join(root, "a", "s", "Scout.jsonl"), [answer("claude-opus-4-8", 2), answer("claude-haiku-4-5", 0.5)]);
  put(join(root, "a", "s", "Scout", "Deeper.jsonl"), [answer("claude-haiku-4-5", 0.25)]); // a subagent's own subagent
  put(join(root, "a", "s", "artifacts", "export.jsonl"), [answer("claude-opus-4-8", 99)]); // not a transcript of the session
  put(join(root, "a", "other", "Orphan.jsonl"), [answer("claude-opus-4-8", 99)]); // no session of that name
  return root;
}
test("subagents and their subagents are part of the spend, and a session counts once per model", async () => {
  const led = await usageLedger({ root: withSubagents() });
  expect(led.subagents).toEqual({ runs: 2, cost: 2.75, pending: 0 });
  expect(led.totals.cost).toBeCloseTo(0.0047 + 0.005 + 2.75, 6);
  const opus = led.models.find((m) => m.model === "claude-opus-4-8")!, haiku = led.models.find((m) => m.model === "claude-haiku-4-5")!;
  expect([opus.sessions, opus.turns, haiku.sessions, haiku.turns]).toEqual([1, 2, 1, 2]);
  expect(led.files).toBe(2);
});
test("out of reading time the ledger says how many transcripts are missing, and the next call has them", async () => {
  const root = withSubagents();
  const first = await usageLedger({ root, readMs: 0 });
  expect(first.subagents).toEqual({ runs: 2, cost: 0, pending: 2 });
  expect((await usageLedger({ root })).subagents).toEqual({ runs: 2, cost: 2.75, pending: 0 });
});
