// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-SESS-ARCHIVE.1 (ADR-0517): archiving must see sessions held by OTHER running engines, and must not be
// blocked forever by a record a dead or hung engine left behind.

import { afterAll, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { LIVE_STALE_MS, otherEnginesOpenSessions, otherEnginesSessions, publishLiveSessions, withdrawLiveSessions } from "./live_sessions.ts";

const dir = mkdtempSync(join(tmpdir(), "lucid-live-"));
afterAll(() => rmSync(dir, { recursive: true, force: true }));
const NOW = 1_800_000_000_000;

test("another living engine's sessions are held; our own, dead, stale and malformed records are not", () => {
  publishLiveSessions(["mine"], [], dir, 100, NOW);
  publishLiveSessions(["theirs-a", "theirs-b"], [], dir, 200, NOW - 10_000);
  publishLiveSessions(["dead"], [], dir, 300, NOW);
  publishLiveSessions(["hung"], [], dir, 400, NOW - LIVE_STALE_MS - 1);
  writeFileSync(join(dir, "engine-500.json"), "{not json");
  const alive = (pid: number): boolean => pid !== 300;
  expect([...otherEnginesSessions(dir, 100, NOW, alive)].sort()).toEqual(["theirs-a", "theirs-b"]);
  expect(existsSync(join(dir, "engine-300.json"))).toBe(false); // a dead engine's record is cleaned up
  expect(existsSync(join(dir, "engine-400.json"))).toBe(true); // a stale one is ignored, not deleted (its pid lives)
});

test("a stopped lane's session is held for archiving and is not open; a record without the field counts whole", () => {
  const own = mkdtempSync(join(dir, "stopped-"));
  publishLiveSessions(["live", "parked", "both"], ["parked", "both"], own, 200, NOW);
  publishLiveSessions(["both"], [], own, 300, NOW);
  writeFileSync(join(own, "engine-400.json"), JSON.stringify({ pid: 400, at: NOW, ids: ["older"] }));
  expect([...otherEnginesSessions(own, 100, NOW, () => true)].sort()).toEqual(["both", "live", "older", "parked"]);
  expect([...otherEnginesOpenSessions(own, 100, NOW, () => true)].sort()).toEqual(["both", "live", "older"]);
});

test("withdrawing on exit releases the sessions at once", () => {
  withdrawLiveSessions(dir, 200);
  expect(otherEnginesSessions(dir, 100, NOW, () => true).has("theirs-a")).toBe(false);
});
