// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/agent/file_store.ts — P-AGENT.2b (ADR-0133): workspace-local Agent Spec persistence as JSON files
// under `<root>/.omp/agents/<spec_id>.json`.
//
// The DESKTOP engine uses this (not the DuckDB store in store.ts): it opens the shared agent_obs.duckdb
// READ-ONLY because omp's gate child is the single writer, so it can't write specs there. Authored specs
// therefore live with the workspace like `codegraph.json` — editable, versionable, portable. The DuckDB
// `agent_specs` table remains the runtime/audit record (written later, P-AGENT.4).
//
// Fail-closed both ways: `saveSpecFile` REFUSES an invalid spec (never writes it); the readers re-validate and
// skip/return-null on a corrupted file. `spec_id` is sanitized to a safe filename to defeat path traversal.

import { existsSync, readdirSync, readFileSync, renameSync, writeFileSync, rmSync } from "node:fs";
import { createHash } from "node:crypto";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";
import { ensureDir } from "../fs_dirs.ts"; // tolerates Bun-on-Windows EEXIST when the dir already exists
import { mustOwn } from "../../desktop/engine_owners.ts";
import { validateSpec, type AgentSpec } from "./spec.ts";
import { assertSecretFree } from "./secret_guard.ts";
import type { TrustLabel } from "../contracts.ts";

const agentsDir = (root: string): string => join(root, ".omp", "agents");
const specFile = (root: string, id: string): string => join(agentsDir(root), `${id}.json`);
const trustFile = (root: string, id: string): string => join(agentsDir(root), `${id}.trust.json`);
const historyDir = (root: string, id: string): string => join(agentsDir(root), "history", id);

/** P-AGENT.17 (ADR-0145): revisions kept per spec. Old snapshots are pruned newest-first. */
export const SPEC_HISTORY_KEEP = 20;

export interface SpecFileSummary {
  spec_id: string;
  name: string;
  mode: string;
  self_edit: string;
  updated_at: number;
  trust_label?: TrustLabel;
  trust_reason?: string;
}

export interface SpecTrustRecord {
  trustLabel: TrustLabel;
  reason: string;
  reviewed_at?: number;
}

/** Only allow the minted id charset (`agent_<uuid>`) as a filename — never a path separator / traversal. */
function safeId(id: unknown): string | null {
  return typeof id === "string" && /^[A-Za-z0-9_-]+$/.test(id) ? id : null;
}

/** Where an export of the spec `id` goes, or null: only an id that is a file name names a folder. */
export function exportDir(root: string, id: string, target: string): string | null {
  const sid = safeId(id);
  return sid ? join(root, ".omp", "agent-exports", sid, target) : null;
}

/** The file stem of a share of the spec `id` named `name`: the name, or with a tag of the id when the file of that name
 *  (`<name><ext>` in `dir`) is another agent's. `mark` is how that file names its agent. */
export function shareStem(dir: string, name: string, ext: string, id: string, mark: string): string {
  const base = name.replace(/[^A-Za-z0-9._-]+/g, "_").slice(0, 40) || "agent";
  let held: string;
  try { held = readFileSync(join(dir, `${base}${ext}`), "utf8"); } catch { return base; }
  return held.includes(mark) ? base : `${base}-${createHash("sha256").update(id).digest("hex").slice(0, 8)}`;
}

/** How the import writes a file: whole or not at all. */
type Write = (path: string, data: string | Uint8Array) => void;
const writeWhole: Write = (path, data) => {
  const temp = `${path}.${crypto.randomUUID()}.tmp`;
  try {
    writeFileSync(temp, data);
    renameSync(temp, path);
  } catch (e) {
    rmSync(temp, { force: true });
    throw e;
  }
};

/** A file's bytes, or null when there is none. Anything else that stops the read throws. */
function readThere(path: string): Buffer | null {
  try {
    return readFileSync(path);
  } catch (e) {
    if ((e as NodeJS.ErrnoException).code === "ENOENT") return null;
    throw e;
  }
}

/** The id `spec` may be saved under. Throws (fail-closed) for one that may not be saved. */
function savableId(spec: AgentSpec): string {
  const v = validateSpec(spec);
  if (!v.ok) throw new Error(`refusing to save invalid agent spec: ${v.errors.join("; ")}`);
  assertSecretFree(v.spec!); // P-AGENT.8: never persist a spec that embeds a secret
  const id = safeId(spec.spec_id);
  if (!id) throw new Error(`invalid spec_id: ${String(spec.spec_id)}`);
  return id;
}

/** Validate then write a spec to `<root>/.omp/agents/<spec_id>.json`. Throws (fail-closed) if invalid. */
export function saveSpecFile(root: string, spec: AgentSpec): void {
  const id = savableId(spec);
  mustOwn("agent-builder");
  ensureDir(agentsDir(root));
  keepEarlier(root, id, readThere(specFile(root, id)), spec, writeWhole, true); // a hand edit is not lost
  writeFileSync(specFile(root, id), JSON.stringify(spec, null, 2));
  snapshot(root, id, spec);
}

function snapshot(root: string, id: string, spec: AgentSpec): void {
  // P-AGENT.17: revision snapshot, keyed by updated_at (the canvas bumps it on every edit — identical
  // timestamps are re-saves of the same revision and simply overwrite). History is best-effort provenance:
  // a snapshot/prune failure NEVER fails the save that matters.
  try {
    const dir = historyDir(root, id);
    ensureDir(dir);
    writeFileSync(join(dir, `${spec.updated_at}.json`), JSON.stringify(spec, null, 2));
    const snaps = readdirSync(dir).filter((f) => /^\d+\.json$/.test(f)).sort((a, b) => Number.parseInt(b) - Number.parseInt(a));
    for (const stale of snaps.slice(SPEC_HISTORY_KEEP)) rmSync(join(dir, stale));
  } catch {
    /* provenance only */
  }
}

export interface SpecRevisionSummary {
  updated_at: number;
  name: string;
  nodes: number;
  edges: number;
}

/** P-AGENT.17: list a spec's revisions, newest first. Corrupted snapshots are skipped, never fatal. */
export function listSpecHistory(root: string, id: string): SpecRevisionSummary[] {
  const sid = safeId(id);
  if (!sid) return [];
  let files: string[];
  try {
    files = readdirSync(historyDir(root, sid)).filter((f) => /^\d+\.json$/.test(f));
  } catch {
    return [];
  }
  const out: SpecRevisionSummary[] = [];
  for (const f of files) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(readFileSync(join(historyDir(root, sid), f), "utf8"));
    } catch {
      continue;
    }
    if (typeof parsed !== "object" || parsed === null) continue;
    const s = parsed as Record<string, unknown>;
    if (typeof s.name !== "string" || typeof s.updated_at !== "number" || !Array.isArray(s.nodes) || !Array.isArray(s.edges)) continue;
    out.push({ updated_at: s.updated_at, name: s.name, nodes: s.nodes.length, edges: s.edges.length });
  }
  return out.sort((a, b) => b.updated_at - a.updated_at);
}

/** P-AGENT.17: load ONE full revision (fully re-validated — a corrupted snapshot is never restored). */
export function loadSpecRevision(root: string, id: string, updatedAt: number): AgentSpec | null {
  const sid = safeId(id);
  if (!sid || !Number.isInteger(updatedAt) || updatedAt <= 0) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(join(historyDir(root, sid), `${updatedAt}.json`), "utf8"));
  } catch {
    return null;
  }
  const v = validateSpec(parsed);
  return v.ok ? v.spec! : null;
}

/** Load + re-validate a spec by id. Returns null if absent, unreadable, or invalid (a corrupted file is
 *  never returned as a valid spec). Reads directly in try/catch — no existsSync-then-read (CodeQL TOCTOU). */
export function loadSpecFile(root: string, id: string): AgentSpec | null {
  const sid = safeId(id);
  if (!sid) return null;
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(specFile(root, sid), "utf8"));
  } catch {
    return null;
  }
  const v = validateSpec(parsed);
  return v.ok ? v.spec! : null;
}

/** List valid stored specs (metadata only), newest first. Corrupted files are skipped, not fatal. */
export function listSpecFiles(root: string): SpecFileSummary[] {
  let files: string[];
  try {
    files = readdirSync(agentsDir(root)).filter((f) => f.endsWith(".json") && !f.endsWith(".trust.json"));
  } catch {
    return []; // no agents dir yet
  }
  const out: SpecFileSummary[] = [];
  for (const f of files) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(readFileSync(join(agentsDir(root), f), "utf8"));
    } catch {
      continue;
    }
    const v = validateSpec(parsed);
    if (v.ok && v.spec) {
      const trust = loadSpecTrust(root, v.spec.spec_id);
      out.push({
        spec_id: v.spec.spec_id,
        name: v.spec.name,
        mode: v.spec.mode,
        self_edit: v.spec.selfEdit,
        updated_at: v.spec.updated_at,
        trust_label: trust.trustLabel,
        trust_reason: trust.reason,
      });
    }
  }
  return out.sort((a, b) => b.updated_at - a.updated_at);
}

const TRUST_LABELS: Record<TrustLabel, true> = { trusted: true, untrusted: true, suspicious: true, quarantined: true };

/** Store provenance/trust metadata OUTSIDE the AgentSpec so portable specs remain pure. */
export function saveSpecTrust(root: string, id: string, trust: SpecTrustRecord, write: Write = writeWhole): void {
  const sid = safeId(id);
  if (!sid) throw new Error(`invalid spec_id: ${String(id)}`);
  if (!TRUST_LABELS[trust.trustLabel]) throw new Error(`invalid trust label: ${String(trust.trustLabel)}`);
  mustOwn("agent-builder");
  ensureDir(agentsDir(root));
  write(trustFile(root, sid), JSON.stringify(trust, null, 2));
}

const timeless = (v: object): object => ({ ...v, updated_at: 0 });

/** Puts the version in `held`, which `incoming` is about to replace, into the history under a time of its own,
 *  unless `incoming` or a revision that stays holds the same. The revision at the time of `incoming` does not stay,
 *  save for one case: a `resave` under the time the held version has, whose own revision that is. */
function keepEarlier(root: string, id: string, held: Buffer | null, incoming: AgentSpec, write: Write, resave = false): void {
  if (!held) return;
  let old: unknown;
  try { old = JSON.parse(held.toString("utf8")); } catch { old = null; }
  const dir = historyDir(root, id);
  ensureDir(dir);
  const taken = `${incoming.updated_at}.json`;
  const version = typeof old === "object" && old !== null ? old : null;
  if (version) {
    if (isDeepStrictEqual(timeless(version), timeless(JSON.parse(JSON.stringify(incoming))))) return;
    const gone = resave && "updated_at" in version && version.updated_at === incoming.updated_at ? null : taken;
    const staying = readdirSync(dir).filter((f) => /^\d+\.json$/.test(f) && f !== gone).sort((a, b) => Number.parseInt(b) - Number.parseInt(a)).slice(0, SPEC_HISTORY_KEEP - 1);
    const holds = (f: string): boolean => {
      try { return isDeepStrictEqual(timeless(JSON.parse(readFileSync(join(dir, f), "utf8"))), timeless(version)); } catch { return false; }
    };
    if (staying.some(holds)) return;
  }
  let at = Date.now();
  while (`${at}.json` === taken || existsSync(join(dir, `${at}.json`))) at++;
  // A file that is no JSON object is kept as its bytes: no revision to restore, and nothing of it lost.
  write(join(dir, `${at}.json`), version ? JSON.stringify({ ...version, updated_at: at }, null, 2) : held);
}

/** A spec from outside with its label. A failure leaves the spec and the label as they were, and the new spec is
 *  never in place without its label. The order: the versions about to be replaced go into the history, then the
 *  label, then the spec. A spec that cannot be written puts the old label back; should that fail too, the old spec
 *  stays under the import's label, which is never a trusted one. */
export function saveImportedSpec(root: string, spec: AgentSpec, trust: SpecTrustRecord, write: Write = writeWhole): void {
  const id = savableId(spec);
  mustOwn("agent-builder");
  ensureDir(agentsDir(root));
  keepEarlier(root, id, readThere(specFile(root, id)), spec, write);
  keepEarlier(root, id, readThere(join(historyDir(root, id), `${spec.updated_at}.json`)), spec, write);
  const label = readThere(trustFile(root, id));
  saveSpecTrust(root, id, trust, write);
  try {
    write(specFile(root, id), JSON.stringify(spec, null, 2));
  } catch (e) {
    try {
      if (label) write(trustFile(root, id), label);
      else rmSync(trustFile(root, id), { force: true });
    } catch { /* the old spec stays under the import's label */ }
    throw e;
  }
  snapshot(root, id, spec);
}

/** Load trust metadata. Missing sidecar = trusted local legacy spec. */
export function loadSpecTrust(root: string, id: string): SpecTrustRecord {
  const sid = safeId(id);
  if (!sid) return { trustLabel: "quarantined", reason: "invalid spec id" };
  let parsed: unknown;
  try {
    parsed = JSON.parse(readFileSync(trustFile(root, sid), "utf8"));
  } catch (e) {
    // No sidecar is a spec written here; one that cannot be read or understood blocks.
    return (e as NodeJS.ErrnoException).code === "ENOENT" ? { trustLabel: "trusted", reason: "locally authored or legacy spec" } : { trustLabel: "quarantined", reason: "invalid trust sidecar" };
  }
  if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return { trustLabel: "quarantined", reason: "invalid trust sidecar" };
  const r = parsed as Record<string, unknown>;
  const label = r.trustLabel;
  const reason = r.reason;
  const reviewedAt = r.reviewed_at;
  if (typeof label !== "string" || !Object.hasOwn(TRUST_LABELS, label)) return { trustLabel: "quarantined", reason: "invalid trust sidecar" };
  return {
    trustLabel: label as TrustLabel,
    reason: typeof reason === "string" ? reason : "stored trust metadata",
    ...(typeof reviewedAt === "number" ? { reviewed_at: reviewedAt } : {}),
  };
}

/** Delete a spec file by id. Returns true if a file was removed. */
export function deleteSpecFile(root: string, id: string): boolean {
  const sid = safeId(id);
  if (!sid) return false;
  mustOwn("agent-builder");
  try {
    rmSync(specFile(root, sid));
    // The trust note stays: the history can bring the spec back, and it comes back as it was judged.
    return true;
  } catch {
    return false;
  }
}
