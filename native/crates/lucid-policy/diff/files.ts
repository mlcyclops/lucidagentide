// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Expected bytes of the files the Rust port writes, produced by the TS originals.
// Output: tests/fixtures/files.json { whitelist, overlay, incident }. The random id of an incident is
// replaced by "@ID@" (Rust substitutes the id it was given, read from the file name).
import { mkdtempSync, readdirSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { sanitizeStore } from "../../../../desktop/network_whitelist.ts";
import { judgmentOverlayYaml } from "../../../../desktop/judgment_policy.ts";
import { markIncidentSeen, recordIncident } from "../../../../desktop/incident_store.ts";
import type { IncidentInput } from "../../../../desktop/incident_report.ts";

const HOME = "C:\\Users\\User";
const T0 = 1_700_000_000_000;

const rawStores: unknown[] = [
  {},
  { entries: [{ id: "a", pattern: "x.com", auth: { kind: "jwt", vaultRef: "c1", username: "u", header: "H", note: "n", secret: "S" } }] },
  { entries: [{ id: "a", pattern: "x", kind: "ip", zone: "internal", scope: "loop", project: "/p", callBudget: 3.7, addedAt: 12.5 }] },
  { posture: { allowAll: false, allowWebSearch: false }, entries: [{ id: "ü", pattern: "bücher.de", project: "C:\\Work\\App\\" }, { id: "b", pattern: "*.日本.jp", scope: "project", project: "/x/y/" }] },
  { entries: [{ id: "z", pattern: "z.com", zone: "internal", kind: "domain" }, { id: "y", pattern: "\"q\"\n\\", scope: "always" }] },
];
const chains: string[][] = [[], ["typesafe/jev-latest"], ["a/b", "c/d", "e/f"], ["quote\"d", "back\\slash"], ["ü/模型", "emoji/😀"]];

const base = (over: Partial<IncidentInput> = {}): IncidentInput => ({
  kind: "unclean-shutdown", outcome: "recovered", product: "LUCID", version: "2.3.0", platform: "win32", arch: "x64",
  summary: `Crashed in ${HOME}\\repo. token=abcdefghijkl`, events: [{ at: T0, what: "Found engine 4242" }], home: HOME, ...over,
});
const many = <T>(n: number, f: (i: number) => T): T[] => Array.from({ length: n }, (_, i) => f(i));
const incidentInputs: [string, IncidentInput, number][] = [
  ["base", base(), T0],
  ["name and text limits", base({ product: "p".repeat(400), version: "é".repeat(400), summary: "s".repeat(2500), arch: "a".repeat(301) }), T0],
  ["events trimmed to newest 200", base({ events: many(250, (i) => ({ at: T0 + i, what: `e${i} ${"w".repeat(i % 50 ? 5 : 2100)}` })) }), T0],
  ["processes capped at 200", base({ kind: "leftover-processes", outcome: "not-recovered", processes: many(230, (i) => ({ pid: i, name: `n${i}`.padEnd(i === 3 ? 400 : 1, "x"), role: "engine", startedAt: i % 2 ? "2026-01-01T00:00:00Z" : undefined, action: "stopped" as const })) }), T0],
  ["logs capped at 4 and tailed", base({ kind: "engine-unreachable", logs: many(6, (i) => ({ name: `l${i}.log`, text: i === 0 ? `OLD${"z".repeat(12_100)}NEW` : `[ASKSAGE_DIAG] raw\nline ${i} ${HOME}\\x` })) }), T0],
  ["negative pid", base({ processes: [{ pid: -3, name: "n", role: "r", action: "stopped" }, { pid: 0, name: "n", role: "r", action: "left-running" }] }), T0],
  ["unicode", base({ summary: "名前 😀 ü", events: [{ at: T0, what: "日本語" }] }), T0],
];

const rec = (dir: string, input: IncidentInput, now: number) => {
  const meta = recordIncident(input, dir, now)!;
  const jsonText = readFileSync(join(dir, `${meta.id}.json`), "utf8");
  const mdText = readFileSync(join(dir, `${meta.id}.md`), "utf8");
  markIncidentSeen(meta.id, dir);
  const seenText = readFileSync(join(dir, `${meta.id}.json`), "utf8");
  const sub = (t: string) => t.split(meta.id).join("@ID@");
  return { json: sub(jsonText), md: sub(mdText), seen: sub(seenText), files: readdirSync(dir).length };
};

export default function files(): unknown {
  const root = mkdtempSync(join(tmpdir(), "lp-files-"));
  try {
    return {
      whitelist: rawStores.map((raw) => ({ raw, text: JSON.stringify(sanitizeStore(raw), null, 2) })),
      overlay: chains.map((chain) => ({ chain, text: judgmentOverlayYaml(chain) })),
      incident: incidentInputs.map(([label, input, now], i) => {
        const dir = join(root, `d${i}`);
        return { label, input, now, ...rec(dir, input, now) };
      }),
    };
  } finally { rmSync(root, { recursive: true, force: true }); }
}
