// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/memory/promotion_gate.test.ts
//
// CORRECTNESS KEYSTONE #2: over-tested. Suspicious-source content must never auto-promote into semantic
// memory. The cases are in promotion_gate_cases.json; the Rust port runs the same file
// (native/crates/lucid-policy/tests/promotion_gate.rs). Add cases there.

import { test, expect, beforeEach, afterEach } from "bun:test";
import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Db } from "./db.ts";
import { BLOCKED_TRUST, promoteFactGated } from "./promotion_gate.ts";
import { mostSevere, needsReview } from "../security/trust_propagation.ts";
import { TRUST_LABELS, type TrustLabel } from "../contracts.ts";
import cases from "./promotion_gate_cases.json";
import { Telemetry, type TelemetryEvent } from "../telemetry/events.ts";

let dir: string;
let db: Db;

beforeEach(async () => {
  dir = mkdtempSync(join(tmpdir(), "promote-test-"));
  db = await Db.open(join(dir, "t.duckdb"));
});
afterEach(() => {
  db.close();
  rmSync(dir, { recursive: true, force: true });
});

async function addArtifact(id: string, trust: string) {
  await db.run(
    `INSERT INTO content_artifacts (artifact_id, run_id, source_type, trust_label, raw_sha256, created_at)
     VALUES ($1,'run-1','import',$2,'h', now())`,
    [id, trust],
  );
}
async function approve(artifactId: string, action: string) {
  await db.run(
    `INSERT INTO approval_events (approval_id, artifact_id, action, decided_by, created_at)
     VALUES ($1,$2,$3,'tester', now())`,
    [`ap-${artifactId}-${action}`, artifactId, action],
  );
}
interface Want { promoted: boolean; reason: string; sourceTrust: string | null; source?: string | null; event?: { artifact: string | null; reason: string } }
interface Step { approve?: string[]; promote?: { trustLabel: string; sourceArtifactId?: string; derivedFrom?: string[] }; want?: Want }

test("mostSevere and needsReview answer the shared cases", () => {
  for (const c of cases.mostSevere) expect([c, mostSevere(c.inputs, c.floor as TrustLabel)]).toEqual([c, c.want as TrustLabel]);
  for (const c of cases.needsReview) expect([c, needsReview(c.label)]).toEqual([c, c.want]);
  expect(TRUST_LABELS.filter(needsReview)).toEqual(TRUST_LABELS.filter((l) => BLOCKED_TRUST.has(l)));
});

for (const c of cases.gate) {
  test(c.name, async () => {
    for (const [id, trust] of Object.entries(c.artifacts as Record<string, string>)) await addArtifact(id, trust);
    let written = 0;
    for (const [n, step] of (c.steps as Step[]).entries()) {
      if (step.approve) {
        await approve(step.approve[0]!, step.approve[1]!);
        continue;
      }
      const want = step.want!;
      const events: TelemetryEvent[] = [];
      const telemetry = new Telemetry({ runId: "r", sessionId: "s", sink: (e) => events.push(e) });
      const input = { ...step.promote!, trustLabel: step.promote!.trustLabel as TrustLabel, entityName: `e${n}`, statement: `s${n}` };
      const out = await promoteFactGated(db, input, { telemetry });
      expect({ promoted: out.promoted, blocked: out.blocked, reason: out.reason, sourceTrust: out.sourceTrust ?? null })
        .toEqual({ promoted: want.promoted, blocked: !want.promoted, reason: want.reason, sourceTrust: want.sourceTrust });
      expect(events.map((e) => ({ event: e.event, artifact: e.artifact_id ?? null, entity: e.entity, reason: e.reason })))
        .toEqual(want.event ? [{ event: "memory_promotion_blocked", entity: `e${n}`, ...want.event }] : []);
      if (want.promoted) {
        written++;
        const fact = await db.get("SELECT trust_label, source_artifact_id FROM semantic_facts WHERE statement=$1", [`s${n}`]);
        expect(fact).toEqual({ trust_label: want.sourceTrust, source_artifact_id: want.source });
      }
      expect(Number((await db.get("SELECT count(*)::INT AS n FROM semantic_facts"))?.n)).toBe(written);
    }
  });
}
