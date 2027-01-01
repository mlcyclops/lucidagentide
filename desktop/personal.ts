// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/personal.ts - server-side lifecycle for the encrypted personalization
// store (ADR-0010 P9.1 + ADR-0012 compartments). The Bun dev server uses PASSPHRASE
// custody (the OS-keystore path needs Electron safeStorage in the packaged app - a
// documented seam, not wired here). The passphrase lives only in this process's memory
// for the moment of derivation; it is NEVER persisted and NEVER returned over the API.
// Only booleans + compartment counts ever leave the server.
//
// While the Rust engine owns the group `personal`, the store and its key are there only: nothing here opens it, and
// what this engine still needs for the chat, the groom and the trivia it asks the Rust engine (personal_door.ts). A
// question that cannot be put is answered closed and logged, never as an empty success.

import { mkdirSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { mustOwn, owns } from "./engine_owners.ts";
import { askPersonal } from "./personal_door.ts";
import { importJobStatus, type ImportJobView } from "./import_job.ts";
import type { GroomFactWrite } from "./kgw_groom.ts";
import { dirname, join, normalize, sep } from "node:path";
import { homedir } from "node:os";
import { pathWithin } from "./path_guard.ts";
import { CUI_STORE_VERSION, PersonalStore, UNREACHABLE, type PersonalGraph, type PersonalScope, type ScopeView, type UserKind } from "../harness/personal/store.ts";
// P-KG.3: the PURE decision layer for the agent's KG read/write tools (lock / trust / compartment /
// shape gates + ranking). Kept out of this file so it is testable without crypto, fs, or HTTP.
import { LOCKED_READ_REASON, LOCKED_WRITE_REASON, searchGraph, vetAgentWrite, type KgHit, type KgQuery } from "../harness/personal/agent_kg.ts";
import { mostSevere } from "../harness/security/trust_propagation.ts"; // P-CAP.1b (ADR-0590): a memory write is never trusted more than its session's sources
import { load, personalAuditPath, personalCuiArchiveDir, personalCuiStorePath, personalProtectorsPath, personalStorePath, personalVaultDir, setPersonalization, setPersonalScope } from "./settings_store.ts";
// ADR-0454: the main store's Lucid Vault Protector Spec v1 file (password + Windows Hello / Touch ID protectors)
import { createProtectors, ProtectorError, readProtectors, rewrapPassword, unlockWithPassword, writeProtectors, type ProtectorDoc } from "../harness/personal/protectors.ts";
import { FipsRequiredError } from "../harness/crypto/fips_crypto.ts";
import { randomKey } from "../harness/personal/crypto.ts";
import { linkedFile, removeLeftovers, withPersonalLock } from "../harness/personal/lock.ts";
import { buildRecall, buildRecallFromGraph } from "../harness/personal/recall.ts";
import { distillTurn, heuristicExtractor, modelExtractor, type CompleteFn, type Extractor } from "../harness/personal/distiller.ts";
import { isConversationShard, mergeConversationShards, parseExport, type ImportVendor } from "../harness/personal/import_adapters.ts";
import { importConversations, type ImportProgressTick } from "../harness/personal/importer.ts";
import { lockedVaultHint } from "./vault_hint.ts";
import { readZipEntriesMatching, readZipEntry } from "../harness/personal/unzip.ts";
import { ScannerClient } from "../harness/security/scanner_client.ts";
import { buildCuiArchive, buildVault, type CuiDesignation, type VaultFile } from "../harness/export/vault_export.ts";
import { Telemetry } from "../harness/telemetry/events.ts";
import { Snowflake } from "@oh-my-pi/pi-utils";

// Hard CUI isolation (ADR-0014, P9.5a): TWO independent encrypted stores, each with its own
// DEK in memory. `store` holds work + personal; `cuiStore` holds ONLY cui. A single key never
// decrypts both. The CUI store auto-locks the moment CUI is not the selected compartment.
let store: PersonalStore | null = null; // main: work + personal
let cuiStore: PersonalStore | null = null; // isolated CUI store

export interface PersonalStatus {
  enabled: boolean;
  aiExtract: boolean; // ADR-0042: opt-in model extractor (Settings); mirrors renderer/bridge.ts PersonalStatus
  configured: boolean; // the main store file exists on disk
  unlocked: boolean;
  scope: ScopeView; // the active compartment (view)
  counts: { work: number; personal: number; cui: number } | null;
  // CUI store (separate file + passphrase). cui counts come from HERE, not the main store.
  cuiConfigured: boolean;
  cuiUnlocked: boolean;
  // Legacy cui facts still sitting in the main store from before isolation (pending P9.5b
  // migration). Surfaced so the UI can prompt; they are NOT recalled or exported meanwhile.
  legacyCuiInMain: number;
}

export function personalStatus(): PersonalStatus {
  const s = load();
  const main = store ? store.scopeCounts() : null;
  const cuiUnlocked = !!cuiStore;
  return {
    enabled: !!s.personalizationEnabled,
    aiExtract: !!s.personalAiExtract,
    configured: PersonalStore.exists(personalStorePath()),
    unlocked: !!store,
    scope: (s.personalScope ?? "personal") as ScopeView,
    counts: main ? { work: main.work, personal: main.personal, cui: cuiStore ? cuiStore.scopeCounts().cui : 0 } : null,
    cuiConfigured: PersonalStore.exists(personalCuiStorePath()),
    cuiUnlocked,
    legacyCuiInMain: main ? main.cui : 0,
  };
}

export function enablePersonal(enabled: boolean): PersonalStatus {
  setPersonalization(enabled);
  if (!enabled) lockPersonal(); // disabling locks + drops BOTH in-memory keys
  return personalStatus();
}

/** First-run: create the main (work+personal) encrypted store under a new passphrase. */
export function setupPersonal(passphrase: string): { ok: boolean; error?: string } {
  if (!passphrase || passphrase.length < 8) return { ok: false, error: "Passphrase must be at least 8 characters." };
  if (PersonalStore.unreachable(personalStorePath())) return { ok: false, error: UNREACHABLE };
  if (PersonalStore.exists(personalStorePath())) return { ok: false, error: "A store already exists - unlock it instead." };
  try {
    mkdirSync(dirname(personalStorePath()), { recursive: true });
    // ADR-0454: the store's DEK is the Protector Spec v1 VMK. The store (with its legacy passphrase envelope)
    // lands first, then the protector file, as the Hub orders it: a protector file that fails to land leaves a
    // store that still opens on the envelope and migrates on the next unlock. A stale protector file left by an
    // earlier store is overwritten here, which also drops any device protector bound to that old key.
    const dek = randomKey();
    withPersonalLock(personalStorePath(), () => {
      store = PersonalStore.createWithPassphrase(personalStorePath(), passphrase, { dek });
      writeProtectors(personalProtectorsPath(), createProtectors(dek, passphrase));
    });
    return { ok: true };
  }
  catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** Unlock the main store. Generic error on a wrong passphrase (don't distinguish why).
 *  ADR-0454: the protector file is preferred; when it exists, the store opens through it or not at all (a
 *  malformed or unsupported file is fatal, never a quiet fall back to the envelope, which would downgrade the
 *  unlock). With no protector file yet, the legacy envelope opens the store and the DEK is migrated, unchanged,
 *  into a new protector file (spec §7: zero re-encryption). */
export function unlockPersonal(passphrase: string): { ok: boolean; error?: string } {
  mustOwn("personal"); // opening can create the protector file, and an open store is what writes it
  if (PersonalStore.unreachable(personalStorePath())) return { ok: false, error: UNREACHABLE };
  if (!PersonalStore.exists(personalStorePath())) return { ok: false, error: "No store yet - set a passphrase to create one." };
  tidy();
  let doc: ProtectorDoc | null;
  try { doc = readProtectors(personalProtectorsPath()); }
  catch (e) { return { ok: false, error: `The store's protector file is unusable: ${(e as Error).message}.` }; }
  if (!doc) {
    try { store = PersonalStore.openWithPassphrase(personalStorePath(), passphrase); }
    catch { return { ok: false, error: "Wrong passphrase, or the store could not be read." }; }
    migrateToProtectors(passphrase);
    return { ok: true };
  }
  let vmk: Buffer;
  try { vmk = unlockWithPassword(doc, passphrase); }
  catch (e) {
    // A policy refusal (FIPS required, no validated module) says nothing about the passphrase.
    if (e instanceof FipsRequiredError) return { ok: false, error: `FIPS mode refused the operation: ${e.message}` };
    return { ok: false, error: e instanceof ProtectorError && e.code !== "auth" ? `The store's protector file is unusable: ${e.message}.` : "Wrong passphrase, or the store could not be read." };
  }
  try { store = PersonalStore.openWithKey(personalStorePath(), vmk); return { ok: true }; }
  catch { vmk.fill(0); return { ok: false, error: "The protector file does not belong to this store." }; }
}

/** Removes what writes that never finished left of the stores and the protector file, as a store is opened. Best
 *  effort, and not at all while somebody else writes. */
function tidy(): void {
  try {
    withPersonalLock(personalStorePath(), () => {
      for (const path of [personalStorePath(), personalProtectorsPath(), personalCuiStorePath()]) removeLeftovers(path);
    }, 0);
  } catch { /* opening goes on; destroying or rewrapping a store says when such a file stays */ }
}

/** P-KGPASS.1 (ADR-0455): change the passphrase of the main or the CUI store. The store must be unlocked (the
 *  open store owns the envelope it saves) and the current passphrase is re-proven. A re-wrap, never a re-key:
 *  - main: the protector file's password entry is re-wrapped (spec `rewrap_password`; every device protector
 *    keeps working), then the store envelope is re-wrapped too, so the old passphrase opens neither and an
 *    older build still opens the store with the new one. Protector file first: a crash between the two writes
 *    leaves the NEW passphrase working (unlock prefers the protector file) and the envelope still on the old
 *    one; the next change, made with the passphrase that unlocks, re-wraps the envelope and ends that.
 *  - cui: the CUI store's own envelope only (it has no protector file; ADR-0014).
 *  Passphrases never leave here. */
export function changePersonalPassphrase(which: "main" | "cui", current: string, next: string): { ok: boolean; error?: string } {
  const target = which === "cui" ? cuiStore : store;
  if (!target) return { ok: false, error: `Unlock your ${which === "cui" ? "CUI store" : "store"} first.` };
  if (!next || next.length < 8) return { ok: false, error: "The new passphrase must be at least 8 characters." };
  if (next === current) return { ok: false, error: "The new passphrase is the same as the current one." };
  const wrong = { ok: false, error: "The current passphrase is wrong." };
  try {
    if (which === "cui") {
      return withPersonalLock(personalCuiStorePath(), () => {
        removeLeftovers(personalCuiStorePath()); // a copy left behind may still open with the current passphrase
        return target.changePassphrase(current, next) ? { ok: true } : wrong;
      });
    }
    // One lock over the protector file and the envelope, from the read of the first to the write of the second.
    return withPersonalLock(personalStorePath(), () => {
    removeLeftovers(personalStorePath()); // a copy left behind may still open with the current passphrase
    removeLeftovers(personalProtectorsPath());
    const doc = readProtectors(personalProtectorsPath());
    if (!doc) { // never migrated (a failed write at unlock): change the envelope, then migrate under the new passphrase
      if (!target.changePassphrase(current, next)) return wrong;
      migrateToProtectors(next);
      return { ok: true };
    }
    let vmk: Buffer;
    try { vmk = unlockWithPassword(doc, current); } catch (e) { if (e instanceof ProtectorError && e.code === "auth") return wrong; throw e; }
    try {
      // Both copies must be one store before either is replaced: the protector file's key has to be the
      // open store's key. `current` is proven by the protector entry above; the envelope is NOT asked
      // for it. An earlier change that died between the two writes leaves the envelope on the passphrase
      // before it, and asking would make that state unrepairable (no passphrase would pass both checks).
      if (!target.passphraseSealed) return { ok: false, error: "This store has no passphrase to change." };
      if (!target.holdsKey(vmk)) return { ok: false, error: "The store and its protector file disagree - nothing was changed." };
      writeProtectors(personalProtectorsPath(), rewrapPassword(doc, vmk, next));
      try {
        target.rewrapPassphraseWithKey(vmk, next);
      } catch (e) {
        const why = e instanceof Error ? e.message : String(e);
        return { ok: false, error: `The new passphrase is set, but the store file could not be rewritten (${why}). Unlock with the new passphrase and change it once more to finish.` };
      }
    } finally { vmk.fill(0); }
    return { ok: true };
    });
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** Spec §7 migration: the envelope's DEK becomes the VMK unchanged. Written, then re-read and re-proven; a
 *  file that does not verify is removed. Best-effort: on any failure the store keeps opening on its envelope
 *  and the next unlock tries again. The envelope itself is left as is (an older build can still open it). */
function migrateToProtectors(passphrase: string): void {
  const path = personalProtectorsPath();
  let dek: Buffer | null = null;
  try {
    withPersonalLock(path, () => {
      if (readProtectors(path)) return; // another window made it meanwhile
      try {
        dek = PersonalStore.unwrapPassphraseDek(personalStorePath(), passphrase);
        writeProtectors(path, createProtectors(dek, passphrase));
        const proven = unlockWithPassword(readProtectors(path)!, passphrase);
        const same = proven.equals(dek);
        proven.fill(0);
        if (!same) rmSync(path, { force: true });
      } catch { try { rmSync(path, { force: true }); } catch { /* nothing to undo */ } }
      finally { dek?.fill(0); }
    });
  } catch { /* busy, or an unusable file that is not ours to remove */ }
}

/** P-KGBIO.1 (ADR-0454): unlock the main store with its DEK, released by the desktop main process after a
 *  Windows Hello / Touch ID check. Already unlocked -> no-op (never swaps the live store out from under a
 *  turn). The key is zeroed here on any failure; on success the store owns it. Main store only (never CUI). */
export function unlockPersonalWithKey(dekB64: string): { ok: boolean; error?: string } {
  mustOwn("personal");
  if (store) return { ok: true };
  if (PersonalStore.unreachable(personalStorePath())) return { ok: false, error: UNREACHABLE };
  if (!PersonalStore.exists(personalStorePath())) return { ok: false, error: "No store yet - set a passphrase to create one." };
  tidy();
  const dek = Buffer.from(dekB64, "base64");
  if (dek.length !== 32) { dek.fill(0); return { ok: false, error: "Malformed key." }; }
  try { store = PersonalStore.openWithKey(personalStorePath(), dek); return { ok: true }; }
  catch { dek.fill(0); return { ok: false, error: "That key does not open this store." }; }
}

// P-VAULT-HINT.2 (ADR-0080): last-known ACTIVE fact counts, captured IN MEMORY at lock time — NEVER
// written to disk (no plaintext-count leak) and never a decrypt. Enriches the locked-vault hint; null
// until the vault is locked at least once this session (a fresh locked start → boolean hint).
const lastFactCount: { personal: number | null; cui: number | null } = { personal: null, cui: null };

export function lockPersonal(): PersonalStatus {
  if (store) try { lastFactCount.personal = store.graph().facts.length; } catch { /* keep prior count */ }
  store?.lock(); store = null;
  lockCui();
  return personalStatus();
}

// ── CUI store: separate file, separate passphrase, separate DEK (P9.5a) ─────────────
/** First-run for the isolated CUI store. A DISTINCT passphrase is recommended (not forced). */
export function setupCui(passphrase: string): { ok: boolean; error?: string } {
  if (!load().personalizationEnabled) return { ok: false, error: "Enable personalization first." };
  if (!passphrase || passphrase.length < 8) return { ok: false, error: "Passphrase must be at least 8 characters." };
  if (PersonalStore.unreachable(personalCuiStorePath())) return { ok: false, error: UNREACHABLE };
  if (PersonalStore.exists(personalCuiStorePath())) return { ok: false, error: "A CUI store already exists - unlock it instead." };
  try { mkdirSync(dirname(personalCuiStorePath()), { recursive: true }); cuiStore = PersonalStore.createWithPassphrase(personalCuiStorePath(), passphrase, { version: CUI_STORE_VERSION }); return { ok: true }; }
  catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** Unlock the isolated CUI store for this session (until CUI is deselected). */
export function unlockCui(passphrase: string): { ok: boolean; error?: string } {
  mustOwn("personal");
  if (PersonalStore.unreachable(personalCuiStorePath())) return { ok: false, error: UNREACHABLE };
  if (!PersonalStore.exists(personalCuiStorePath())) return { ok: false, error: "No CUI store yet - set a passphrase to create one." };
  tidy();
  try { cuiStore = PersonalStore.openWithPassphrase(personalCuiStorePath(), passphrase, { version: CUI_STORE_VERSION }); return { ok: true }; }
  catch { return { ok: false, error: "Wrong passphrase, or the CUI store could not be read." }; }
}

/** Lock the CUI store: zero its DEK + drop it. Called on deselect, lock, and disable. */
export function lockCui(): PersonalStatus {
  if (cuiStore) try { lastFactCount.cui = cuiStore.graph({ scope: "cui" }).facts.length; } catch { /* keep prior count */ }
  cuiStore?.lock(); cuiStore = null;
  return personalStatus();
}

/** Switch the active compartment. ADR-0014 decision: the CUI store AUTO-LOCKS the moment CUI
 *  is not the selected compartment — returning to CUI requires re-entering its passphrase. */
export function setScope(scope: ScopeView): PersonalStatus {
  setPersonalScope(scope);
  if (scope !== "cui") lockCui();
  return personalStatus();
}

/** After a change of settings that another program made: lock what is no longer in use. */
export async function lockUnused(): Promise<void> {
  const s = load();
  const which = !s.personalizationEnabled ? "main" : s.personalScope !== "cui" ? "cui" : null;
  if (!which) return;
  if (owns("personal")) { if (which === "main") lockPersonal(); else lockCui(); return; }
  try { await askPersonal("lock", { which }); }
  catch (e) { console.error(`[personal] the store could not be locked: ${why(e)}`); }
}

const why = (e: unknown): string => String((e as Error)?.message ?? e);

/** Drop the cui-scoped facts from a main-store graph (legacy pre-migration facts never surface). */
function nonCui(g: PersonalGraph): PersonalGraph { return { ...g, facts: g.facts.filter((f) => f.scope !== "cui") }; }
/** Which unlocked store backs the active scope: cui → the CUI store, everything else → main. */
function storeForScope(scope: ScopeView): PersonalStore | null { return scope === "cui" ? cuiStore : store; }

// ── P9.3: knowledge-graph view data + edits ───────────────────────────────────────
export interface GraphNode { id: string; name: string; kind: string; trust: string; count: number }
export interface GraphEdge { from: string; to: string; relation: string }
export interface GraphFact { id: string; entity_id: string; statement: string; scope: string; trust: string; confidence: number; session?: string; at: string }
export interface PersonalGraphData { nodes: GraphNode[]; edges: GraphEdge[]; facts: GraphFact[] }

/** The statements, then the node names, of the view selected, for the trivia reseed. Empty when off or locked. */
export async function graphTexts(): Promise<string[]> {
  if (!owns("personal")) {
    try { return (await askPersonal<{ texts: string[] }>("graph-texts", {})).texts; }
    catch (e) { console.error(`[personal] the trivia go without the knowledge graph: ${why(e)}`); return []; }
  }
  const g = personalGraph();
  return g ? [...g.facts.map((f) => f.statement), ...g.nodes.map((n) => n.name)] : [];
}

// ── KG11 (ADR-0716): where the groom's accepted facts go (kgw_groom.ts GroomFactSink) ─────────────────
/** Why facts cannot be written now, or null. */
export async function groomReady(): Promise<string | null> {
  if (!owns("personal")) {
    try { return (await askPersonal<{ reason: string | null }>("groom-ready", {})).reason; }
    catch (e) { return `Your personal graph could not be asked (${why(e)}). Try again, or untick the facts.`; }
  }
  const s = load();
  if (!s.personalizationEnabled) return "Facts about you go into your personal graph, and personalization is off. Turn it on in Settings, or untick the facts.";
  if (!store) return "Your personal graph is locked. Unlock it in Settings, or untick the facts.";
  if (s.personalScope === "cui") return "Groomed facts are not added to the CUI compartment. Switch to Work or Personal, or untick the facts.";
  return null;
}

/** Accepted facts go into the personal graph through the store's own write path (upsertEntity, addFact, save, as
 *  addReportToKg does), labeled `untrusted` (derived from documents) with the groom job as provenance. The user's tick
 *  on each fact is the approval; the personal store has no promotion gate of its own to record it in. Returns how many,
 *  or throws with nothing written. */
export async function groomWrite(facts: readonly GroomFactWrite[]): Promise<number> {
  if (!owns("personal")) return (await askPersonal<{ written: number }>("groom-write", { facts })).written;
  const target = store;
  if (!target) throw new Error("the personal graph is locked");
  const scope: PersonalScope = load().personalScope === "work" ? "work" : "personal";
  for (const f of facts) {
    const entityId = target.upsertEntity(f.entity, f.kind, "untrusted");
    target.addFact({ entityId, statement: f.statement, trustLabel: "untrusted", scope, sourceRunId: f.runId, provenanceArtifactId: f.provenance });
  }
  target.save();
  return facts.length;
}

/** The node/edge graph for the active (or given) compartment, or null when off/locked.
 *  Routes cui → the isolated CUI store; everything else → main (cui facts never surface). */
export function personalGraph(scopeArg?: ScopeView): PersonalGraphData | null {
  const s = load();
  if (!s.personalizationEnabled || !store) return null;
  const scope = scopeArg ?? ((s.personalScope ?? "personal") as ScopeView);
  const src = storeForScope(scope);
  if (!src) return { nodes: [], edges: [], facts: [] }; // cui selected but its store is locked
  const g = scope === "cui" ? src.graph({ scope: "cui" }) : nonCui(src.graph({ scope }));
  const byEntity = new Map<string, typeof g.facts>();
  for (const f of g.facts) (byEntity.get(f.entity_id) ?? byEntity.set(f.entity_id, []).get(f.entity_id)!).push(f);
  const nodes: GraphNode[] = g.entities
    .filter((e) => byEntity.has(e.id))
    .map((e) => ({ id: e.id, name: e.name, kind: e.kind, trust: e.trust_label, count: byEntity.get(e.id)!.length }));
  const ids = new Set(nodes.map((n) => n.id));
  const edges: GraphEdge[] = g.links
    .filter((l) => ids.has(l.from_entity_id) && ids.has(l.to_entity_id))
    .map((l) => ({ from: l.from_entity_id, to: l.to_entity_id, relation: l.relation }));
  const facts: GraphFact[] = g.facts.map((f) => ({ id: f.id, entity_id: f.entity_id, statement: f.statement, scope: f.scope, trust: f.trust_label, confidence: f.confidence, session: f.source_session_id, at: f.promoted_at }));
  return { nodes, edges, facts };
}

/** Forget (soft-delete) a fact the user no longer wants remembered. Looks in whichever store
 *  currently holds it (main, then the CUI store if unlocked). */
export function forgetFact(factId: string): { ok: boolean } {
  for (const src of [store, cuiStore]) {
    if (src?.forgetFact(factId)) { src.save(); return { ok: true }; }
  }
  return { ok: false };
}

/** Tidy a user-typed relation label: strip control chars, collapse whitespace, cap length, default
 *  to "related". The label is display-only (links never enter the prompt — recall is fact-only), so this
 *  is hygiene, not a trust boundary. */
function sanitizeRelation(relation?: string): string {
  const cleaned = String(relation ?? "")
    .replace(/[\u0000-\u001f\u007f-\u009f]/g, " ") // drop control chars (display hygiene)
    .replace(/\s+/g, " ").trim().slice(0, 40);
  return cleaned || "related";
}

/** Relate two entities the user connected in the graph (P-KG-REL.1, ADR-0075). USER-AUTHORED and
 *  first-party: it does NOT pass through the scanner (it is not external/retrieved content) and never
 *  auto-promotes a fact (keystone #2) — it only links two EXISTING, currently-visible nodes. Both must
 *  live in the currently-scoped store and be different; the relation label is sanitized + capped. */
export function relateEntities(fromId: string, toId: string, relation?: string): { ok: boolean; error?: string; id?: string } {
  const s = load();
  if (!s.personalizationEnabled || !store) return { ok: false, error: "Personalization is off." };
  const scope = (s.personalScope ?? "personal") as ScopeView;
  const src = storeForScope(scope);
  if (!src) return { ok: false, error: "That compartment is locked." };
  const from = String(fromId ?? ""), to = String(toId ?? "");
  if (!from || !to || from === to) return { ok: false, error: "Pick two different nodes." };
  // Only relate nodes that are actually visible in the current view (entities that have active facts).
  const ids = new Set((personalGraph(scope)?.nodes ?? []).map((n) => n.id));
  if (!ids.has(from) || !ids.has(to)) return { ok: false, error: "Both nodes must be in the current view." };
  const rel = sanitizeRelation(relation);
  // Dedup: an identical from→to→relation already asserted is a no-op (don't pile up duplicate edges).
  const existing = src.graph({ scope }).links.find((l) => l.from_entity_id === from && l.to_entity_id === to && l.relation === rel);
  if (existing) return { ok: true, id: existing.id };
  const id = src.addLink(from, to, rel);
  src.save();
  return { ok: true, id };
}

/** Remove a user-authored relationship between two nodes (P-KG-REL.3, ADR-0082). With `relation`, only
 *  that exact edge; otherwise every edge between the pair (in that direction). Operates on the
 *  currently-scoped store; returns how many edges were removed. */
export function unrelateEntities(fromId: string, toId: string, relation?: string): { ok: boolean; error?: string; removed?: number } {
  const s = load();
  if (!s.personalizationEnabled || !store) return { ok: false, error: "Personalization is off." };
  const scope = (s.personalScope ?? "personal") as ScopeView;
  const src = storeForScope(scope);
  if (!src) return { ok: false, error: "That compartment is locked." };
  const from = String(fromId ?? ""), to = String(toId ?? "");
  if (!from || !to) return { ok: false, error: "Pick two nodes." };
  const removed = src.removeLink(from, to, relation == null ? undefined : String(relation)); // match the stored label as-is
  if (removed) src.save();
  return { ok: true, removed };
}

// ── P9.4: audited Obsidian vault export + NARA-aligned CUI archive ─────────────────
export interface ExportSummary {
  ok: boolean; error?: string; dest?: string;
  entities?: number; facts?: number; files?: number; bytes?: number;
  scopes?: PersonalScope[]; includedCui?: boolean; payloadSha256?: string; manifestSha256?: string;
}

// M2 (ADR-0023): confine every GUI-driven file path — an import SOURCE or an export DESTINATION —
// to the user's home subtree, the same boundary the in-app folder browser navigates (M1, ADR-0022).
// writeFiles() already contains files WITHIN the chosen dir; this confines the dir/source ITSELF so
// the GUI can't read an arbitrary file or write an export outside home. Canonicalizes (collapsing
// any ../) and returns the safe absolute path, or null for the caller to turn into a user error.
function confineToHome(p: string): string | null {
  return pathWithin(homedir(), p);
}

/** Write the export's files under destDir, refusing any path that escapes it. Returns bytes. */
function writeFiles(destDir: string, files: VaultFile[]): number {
  const root = normalize(destDir);
  let bytes = 0;
  for (const f of files) {
    const target = normalize(join(root, f.path));
    if (target !== root && !target.startsWith(root + sep)) throw new Error(`unsafe export path: ${f.path}`);
    mkdirSync(dirname(target), { recursive: true });
    writeFileSync(target, f.content, "utf8");
    bytes += Buffer.byteLength(f.content, "utf8");
  }
  return bytes;
}

/** Emit a metadata-only audit event (counts + hashes; never content, never dest). */
function auditExport(event: "personal_vault_exported" | "personal_cui_archived" | "personal_cui_migrated" | "personal_cui_destroyed", fields: Record<string, unknown>): void {
  try { new Telemetry({ runId: Snowflake.next(), sessionId: "personal", sink: personalAuditPath() }).emit(event, fields); }
  catch { /* audit is best-effort; the encrypted in-store trail is the source of truth */ }
}

/** Export the portable Obsidian vault. CUI is EXCLUDED unless explicitly requested
 *  (ADR-0012). Decrypt→write→audit: writes files, records the action inside the
 *  encrypted store, and emits a metadata-only telemetry event. */
export function exportVault(opts: { scopes?: PersonalScope[]; dest?: string; reviewer?: string } = {}): ExportSummary {
  const dest = confineToHome(opts.dest?.trim() || personalVaultDir());
  if (!dest) return { ok: false, error: "Export destination must be inside your home folder." };
  const s = load();
  if (!s.personalizationEnabled || !store) return { ok: false, error: "Personalization is off or locked." };
  // The portable vault reads the MAIN store only — CUI lives in its own isolated store and is
  // never in the vault (P9.5a). CUI is exported solely via the audited CUI-archive path.
  const scopes = (opts.scopes && opts.scopes.length ? opts.scopes : (["personal", "work"] as PersonalScope[]))
    .filter((x): x is PersonalScope => x === "personal" || x === "work");
  if (!scopes.length) return { ok: false, error: "Select Personal and/or Work to export. CUI uses the CUI archive." };
  try {
    const build = buildVault(store.graph({ scope: "combined" }), { scopes, now: new Date().toISOString() });
    if (build.summary.entities === 0) return { ok: false, error: "Nothing to export in the selected compartment(s) yet." };
    const bytes = writeFiles(dest, build.files);
    store.recordExport({
      kind: "vault", scopes, entity_count: build.summary.entities, fact_count: build.summary.facts,
      file_count: build.summary.files, payload_sha256: build.summary.payloadSha256, dest,
      reviewer: opts.reviewer, included_cui: build.summary.includedCui,
    });
    store.save();
    auditExport("personal_vault_exported", {
      scopes, included_cui: build.summary.includedCui, entities: build.summary.entities,
      facts: build.summary.facts, files: build.summary.files, payload_sha256: build.summary.payloadSha256,
    });
    return { ok: true, dest, entities: build.summary.entities, facts: build.summary.facts, files: build.summary.files, bytes, scopes, includedCui: build.summary.includedCui, payloadSha256: build.summary.payloadSha256 };
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** The loud, audited CUI-compartment migration for archive requirements (National
 *  Archives / NARA records management). Exports ONLY the cui scope into a CUI-marked,
 *  records-managed package with a SHA-256 manifest. Never bundled into the normal vault. */
export function exportCuiArchive(opts: { dest?: string; designation?: CuiDesignation; reviewer?: string } = {}): ExportSummary {
  const dest = confineToHome(opts.dest?.trim() || personalCuiArchiveDir());
  if (!dest) return { ok: false, error: "Archive destination must be inside your home folder." };
  const s = load();
  if (!s.personalizationEnabled) return { ok: false, error: "Personalization is off." };
  if (!cuiStore) return { ok: false, error: "Unlock the CUI store first (select the CUI compartment and enter its passphrase)." };
  if (cuiStore.scopeCounts().cui === 0) return { ok: false, error: "No CUI-compartment facts to archive." };
  const designation = { ...opts.designation, reviewer: opts.reviewer ?? opts.designation?.reviewer };
  try {
    const build = buildCuiArchive(cuiStore.graph({ scope: "cui" }), { now: new Date().toISOString(), designation });
    const bytes = writeFiles(dest, build.files);
    cuiStore.recordExport({
      kind: "cui-archive", scopes: ["cui"], entity_count: build.summary.entities, fact_count: build.summary.facts,
      file_count: build.summary.files, payload_sha256: build.summary.payloadSha256, manifest_sha256: build.summary.manifestSha256,
      dest, reviewer: designation.reviewer, included_cui: true,
    });
    cuiStore.save();
    auditExport("personal_cui_archived", {
      scopes: ["cui"], included_cui: true, entities: build.summary.entities, facts: build.summary.facts,
      files: build.summary.files, payload_sha256: build.summary.payloadSha256, manifest_sha256: build.summary.manifestSha256,
    });
    return { ok: true, dest, entities: build.summary.entities, facts: build.summary.facts, files: build.summary.files, bytes, scopes: ["cui"], includedCui: true, payloadSha256: build.summary.payloadSha256, manifestSha256: build.summary.manifestSha256 };
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** The decrypt→export audit trail (metadata only), most-recent first; null when locked.
 *  Merges the main store's vault exports with the CUI store's archive exports (when unlocked). */
export function exportHistory(): ReturnType<PersonalStore["exportLog"]> | null {
  if (!store) return null;
  const merged = [...store.exportLog(), ...(cuiStore?.exportLog() ?? [])];
  return merged.sort((a, b) => b.at.localeCompare(a.at));
}

// ── P9.5b: audited migration + records destruction (ADR-0014) ──────────────────────
/** MOVE legacy cui facts out of the main store into the isolated CUI store. Explicit +
 *  audited (it relocates controlled data). Idempotent: re-running after a complete move is a
 *  no-op. Requires BOTH stores unlocked (the destination must be open to receive). */
export function migrateCuiIntoStore(): { ok: boolean; error?: string; moved?: number; entities?: number } {
  if (!load().personalizationEnabled) return { ok: false, error: "Personalization is off." };
  if (!store) return { ok: false, error: "Unlock your main store first." };
  if (!cuiStore) return { ok: false, error: "Unlock the CUI store first (select CUI and enter its passphrase)." };
  try {
    const active = store.graph({ scope: "cui" }); // active cui facts + entities + links
    const cuiFacts = active.facts;
    if (!cuiFacts.length) return { ok: true, moved: 0, entities: 0 };
    const entityIds = new Set(cuiFacts.map((f) => f.entity_id));
    // 1) copy the cui subgraph into the isolated store (ids + timestamps preserved)
    for (const e of active.entities) if (entityIds.has(e.id)) cuiStore.importEntity(e);
    for (const f of cuiFacts) cuiStore.importFact(f);
    for (const l of active.links) if (entityIds.has(l.from_entity_id) && entityIds.has(l.to_entity_id)) cuiStore.importLink(l);
    cuiStore.save();
    // 2) only after the destination is durably saved, remove ALL cui facts (incl. forgotten)
    //    from the main store so no cui data lingers in the wrong place.
    const allCui = store.graph({ includeForgotten: true, scope: "cui" }).facts;
    for (const f of allCui) store.removeFact(f.id);
    store.save();
    auditExport("personal_cui_migrated", { facts: cuiFacts.length, entities: entityIds.size });
    return { ok: true, moved: cuiFacts.length, entities: entityIds.size };
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

/** Destroy the CUI records: zeroize the in-memory key and DELETE the encrypted CUI file.
 *  IRREVERSIBLE — the NARA-aligned records-destruction action. Audited. */
export function destroyCui(): { ok: boolean; error?: string; destroyed?: boolean; facts?: number } {
  mustOwn("personal");
  if (!load().personalizationEnabled) return { ok: false, error: "Personalization is off." };
  const existed = PersonalStore.exists(personalCuiStorePath());
  const facts = cuiStore ? cuiStore.scopeCounts().cui : undefined; // known only if unlocked
  lockCui(); // zeroize the DEK + drop the store first
  try {
    // Also without a store file: an unfinished write may have left a copy.
    withPersonalLock(personalCuiStorePath(), () => {
      if (PersonalStore.unreachable(personalCuiStorePath())) throw new Error(UNREACHABLE);
      removeLeftovers(personalCuiStorePath());
      rmSync(linkedFile(personalCuiStorePath()), { force: true }); // the store is the file a link leads to
      rmSync(personalCuiStorePath(), { force: true }); // then the link
    });
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
  auditExport("personal_cui_destroyed", { existed, facts: facts ?? null });
  return { ok: true, destroyed: existed, facts };
}

// ── P9.2: learn from / recall into conversations ───────────────────────────────────
let distillScanner: ScannerClient | null = null;
function getScanner(): ScannerClient {
  if (!distillScanner) { distillScanner = new ScannerClient(); distillScanner.start(); }
  return distillScanner;
}

/** The <user-profile> recall block for the active compartment, or "" when off/locked.
 *  The agent uses it to tailor responses; it enters the user turn, never the frozen prefix. */
export async function recallPreamble(): Promise<string> {
  const s = load();
  if (!s.personalizationEnabled) return "";
  if (!owns("personal")) {
    try { return (await askPersonal<{ block: string }>("recall-preamble", {})).block; }
    catch (e) { console.error(`[personal] this turn goes without the profile: ${why(e)}`); return ""; }
  }
  const scope = (s.personalScope ?? "personal") as ScopeView;
  try {
    // Unlocked path: the live <user-profile> recall block (CUI only from its own store; combined never CUI).
    if (store) {
      if (scope === "cui") { if (cuiStore) return buildRecall(cuiStore, { scope: "cui" }).block; }
      else if (scope === "combined") return buildRecallFromGraph(nonCui(store.graph({ scope: "combined" }))).block;
      else return buildRecall(store, { scope }).block;
    }
  } catch { return ""; }
  // P-VAULT-HINT.1 (ADR-0077): the vault is CONFIGURED but LOCKED for this scope → emit a content-free
  // hint so the agent knows it EXISTS and can offer to unlock. Fail-closed: metadata only, never a decrypt.
  return lockedVaultHint({
    scope,
    personalConfigured: PersonalStore.exists(personalStorePath()),
    personalUnlocked: !!store,
    cuiConfigured: PersonalStore.exists(personalCuiStorePath()),
    cuiUnlocked: !!cuiStore,
    count: (scope === "cui" ? lastFactCount.cui : lastFactCount.personal) ?? undefined, // in-memory, this session only
  });
}

/** Learn durable user-facts from one finished turn (best-effort). Fail-closed: only a
 *  clean, trusted user message contributes facts (the distiller scans before storing).
 *  Uses the offline heuristic extractor (no per-turn model cost); the model extractor is
 *  available in the harness for an opt-in upgrade. New facts join the active compartment
 *  (Combined view defaults them to Personal). */
export async function learnFromTurn(
  userText: string,
  assistantText: string,
  complete?: (system: string, user: string) => Promise<string>,
): Promise<void> {
  const s = load();
  if (!s.personalizationEnabled || !userText.trim()) return; // off or empty
  if (!owns("personal")) {
    // The Rust engine scans, and asks this one for the model over /internal/complete when the setting says so.
    try { await askPersonal("learn", { userText, assistantText }); }
    catch (e) { console.error(`[personal] nothing was learned from this turn: ${why(e)}`); }
    return;
  }
  const view = (s.personalScope ?? "personal") as ScopeView;
  // Route cui learning to the isolated CUI store; if it's locked, learn NOTHING (fail-closed —
  // a cui-scoped fact must never be written into the main store). Combined defaults to Personal.
  const scope: PersonalScope = view === "combined" ? "personal" : view;
  const target = scope === "cui" ? cuiStore : store;
  if (!target) return; // main locked, or cui selected but its store is locked
  // Opt-in (Settings): the MODEL extractor pulls richer facts + relations but costs one extra model
  // call per turn. Off by default → the offline heuristic. Falls back to heuristic if no model fn.
  const extract = s.personalAiExtract && complete ? modelExtractor(complete) : heuristicExtractor;
  try { await distillTurn(target, getScanner(), { userText, assistantText, scope, extract }); }
  catch { /* best-effort; the turn already happened */ }
}

/** P-REPORT.3 (ADR-0117): push a report (loop AAR or brief) into the KG as ONE trusted node - the whole
 *  report markdown as a single fact under an "Engineering Report: <title>" entity, in the chosen compartment.
 *  Reports are FIRST-PARTY (LUCID-generated from the repo's own logs), so they enter as trustLabel "trusted";
 *  the store enforces compartment isolation (a cui push requires the cui store unlocked). No AI extraction
 *  (the user's choice). Fail-closed: personalization off or a locked target returns an actionable error. */
export function addReportToKg(scope: PersonalScope, title: string, markdown: string): { ok: boolean; error?: string } {
  if (!load().personalizationEnabled) return { ok: false, error: "Personalization is off - enable it in Settings first." };
  const target = scope === "cui" ? cuiStore : store;
  if (!target) return { ok: false, error: scope === "cui" ? "The CUI knowledge graph is locked - unlock it in Settings." : "The knowledge graph is locked - unlock it in Settings." };
  const clean = (markdown || "").trim();
  if (!clean) return { ok: false, error: "empty report" };
  try {
    const entityId = target.upsertEntity(`Engineering Report: ${(title || "report").trim()}`.slice(0, 120), "user:decision", "trusted");
    target.addFact({ entityId, statement: clean.slice(0, 20_000), trustLabel: "trusted", scope });
    // P-KG.3: store mutations are IN-MEMORY until save() (store.ts:139). This call was missing, so a
    // report pushed to the KG survived only until the next lock or restart, then vanished with no error.
    // Every other mutating seam here (forgetFact, relateEntities) already saves.
    target.save();
    return { ok: true };
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}

// ── P-KG.3: the AGENT's read/write path into the unlocked personal graph ────────────────────────────
// Before this, an agent could only SEE the graph as a server-injected <user-profile> preamble
// (recallPreamble below) and could not write to it at all. These two seams back the omp-native
// `memory_recall` / `memory_retain` tools, so an agent can look something up on demand instead of
// hoping it was in the preamble, and can durably record a preference the user just stated.
//
// The whole decision layer is the PURE harness/personal/agent_kg.ts (locked / trust / compartment /
// shape gates, plus ranking), so it is unit-tested without crypto, fs, or HTTP. These functions only
// bind it to the unlocked store.
//
// WHY NO INDEX. The personal graph is encrypted at rest precisely so its contents are unreadable
// without the passphrase. A vector or FTS index file would be a PLAINTEXT shadow of exactly that
// content, sitting next to the vault it exists to protect, so we deliberately rank in memory over the
// already-decrypted graph while it is unlocked. The non-secret workspace KB (harness/kb) keeps its
// embeddings index; this store must not have one. Graphs here are hundreds of facts, not millions.

/** Resolve the compartment an agent write lands in. "combined" is a VIEW, not a store, so it defaults
 *  to personal, matching what learnFromTurn already does for distilled facts. `cui` is passed through
 *  unchanged so vetAgentWrite can REFUSE it: an agent may never classify data as CUI (ADR-0014). */
function agentWriteScope(view: ScopeView): string {
  return view === "combined" ? "personal" : view;
}

export interface AgentRecallResult { ok: boolean; locked?: boolean; hits?: KgHit[]; reason?: string }

/** P-KG.3: rank the unlocked graph against the agent's query. Fail-closed: personalization off or a
 *  locked store returns `locked: true` with NO hits and an explicit reason, never an empty success,
 *  because "no facts found" and "I could not look" must not read the same way to a model. */
export function agentRecall(q: KgQuery): AgentRecallResult {
  const s = load();
  const view = (s.personalScope ?? "personal") as ScopeView;
  const src = s.personalizationEnabled ? storeForScope(view) : null;
  if (!src) return { ok: true, locked: true, hits: [], reason: LOCKED_READ_REASON };
  // Same compartment discipline as personalGraph: cui reads only from the isolated cui store, and
  // legacy cui facts still sitting in the main store never surface.
  const graph = view === "cui" ? src.graph({ scope: "cui" }) : nonCui(src.graph({ scope: view }));
  return { ok: true, hits: searchGraph(graph, q, { unlocked: true }) };
}

export interface AgentRetainResult { ok: boolean; locked?: boolean; id?: string; refused?: string }

// The two routes of the memory tools: lent to this engine while the Rust engine owns the store, because only this one
// can tell who calls and prove the answer to a held lane.
/** `memory_recall`: a store that could not be asked reads as locked, with the reason. */
export async function recallForAgent(q: KgQuery): Promise<AgentRecallResult> {
  if (owns("personal")) return agentRecall(q);
  try { return await askPersonal<AgentRecallResult>("agent-recall", q); }
  catch (e) { return { ok: true, locked: true, hits: [], reason: `The personal knowledge graph could not be searched: ${why(e)}. This does not mean the user has no stored facts.` }; }
}

/** `memory_retain`: anything but the store's own yes is a refusal. */
export async function retainForAgent(input: unknown): Promise<AgentRetainResult> {
  if (owns("personal")) return agentRetain(input);
  try { return await askPersonal<AgentRetainResult>("agent-retain", { input }); }
  catch (e) { return { ok: false, refused: `Not stored: ${why(e)}` }; }
}

/** The import that runs or ran last, for the process list. */
export async function currentImport(): Promise<ImportJobView | null> {
  return owns("personal") ? importJobStatus() : askPersonal<ImportJobView | null>("import-status", {});
}

/** P-KG.3: vet and persist an agent-proposed fact. Every refusal path returns `ok: false` with a reason
 *  written for the model, because reporting a phantom success would teach it that it has memory it does
 *  not have.
 *
 *  TRUST: the label is assigned HERE, as `untrusted`, and is never taken from the agent's payload. An
 *  agent does not get to declare its own input trusted (same discipline as promoteFactGated). `untrusted`
 *  is the honest label for model-relayed conversation text: recallable, and treated as DATA rather than
 *  instruction by buildRecallFromGraph. The authoritative content check is upstream and unavoidable: the
 *  security gate's in-process `tool_call` hook scans every string of this call and blocks it outright
 *  before the request is ever made, so a Unicode-attack payload never reaches this function. The
 *  BLOCKED_TRUST gate inside vetAgentWrite is the second layer, for the day provenance is threaded
 *  through per-fact. */
export function agentRetain(input: unknown): AgentRetainResult {
  const s = load();
  const view = (s.personalScope ?? "personal") as ScopeView;
  const scope = agentWriteScope(view);
  const target = s.personalizationEnabled ? storeForScope(view) : null;
  // P-CAP.1b (ADR-0590): the memory tool posts the label of what its session was shown (`sourceTrust`).
  // It is combined with `untrusted` by severity, so a posted label can only make this stricter: a caller
  // cannot post its way to `trusted`, and a label that is not one of the four counts as quarantined.
  const posted = typeof input === "object" && input !== null && "sourceTrust" in input ? [(input as { sourceTrust?: unknown }).sourceTrust] : [];
  const verdict = vetAgentWrite(input, { trust: mostSevere(posted, "untrusted"), unlocked: !!target, scope });
  if (!verdict.ok) return { ok: false, ...(target ? {} : { locked: true }), refused: verdict.reason };
  if (!target) return { ok: false, locked: true, refused: LOCKED_WRITE_REASON }; // unreachable; keeps the narrowing honest
  const w = verdict.write;
  try {
    // `entity` names an EXISTING node to attach to; only honor it when it really exists in this
    // compartment, else fall back to upserting by (subject, kind) rather than orphaning the fact.
    const known = w.entity && target.graph({ scope: view }).entities.some((e) => e.id === w.entity);
    const entityId = known ? w.entity! : target.upsertEntity(w.subject, w.kind as UserKind, "untrusted");
    const id = target.addFact({
      entityId, statement: w.text, trustLabel: "untrusted",
      scope: scope as PersonalScope,
      ...(w.confidence === undefined ? {} : { confidence: w.confidence }),
    });
    target.save();
    return { ok: true, id };
  } catch (e) { return { ok: false, refused: `Not stored: ${String((e as Error)?.message ?? e)}` }; }
}

// ── P9.7: import a third-party chat export (ChatGPT / Claude / Gemini) into the active store ──
export interface ImportResult {
  ok: boolean; error?: string;
  vendor?: ImportVendor; conversations?: number; messages?: number; learned?: number; blocked?: number;
  skipped?: number; extractor?: "heuristic" | "model";
  cancelled?: boolean; // P-KG-INGEST.1: the background run was canceled mid-flight (partial facts kept)
}

// Model-mode bounds cost: at most this many user messages get a model call per import. The
// heuristic mode (default) is free + unbounded. No silent truncation — the summary reports skips.
const MODEL_IMPORT_CAP = 500;
// ChatGPT/Claude, then Gemini Takeout, then Grok (xAI nests it under varying folders like
// ttl/30d/export_data/<id>/; readZipEntry matches by basename, case-insensitive).
const EXPORT_FILES = ["conversations.json", "MyActivity.json", "prod-grok-backend.json"];
/** Folder-listing lookup for EXPORT_FILES: exact name first, then a case-insensitive match. */
const findExportName = (names: string[], want: string): string | undefined =>
  names.includes(want) ? want : names.find((n) => n.toLowerCase() === want.toLowerCase());

/** Resolve the export's JSON text from a folder, a .json file, or a .zip (reads the entry
 *  in-memory — no extraction to disk). Returns a user-facing error when nothing usable is found.
 *  Exported for direct FS-branch testing (TOCTOU-safe read path). */
export function loadExportText(raw: string): { ok: true; text: string } | { ok: false; error: string } {
  const fromZip = (buf: Buffer): { ok: true; text: string } | { ok: false; error: string } => {
    try {
      for (const c of EXPORT_FILES) { const e = readZipEntry(buf, c); if (e) return { ok: true, text: e.toString("utf8") }; }
      return { ok: false, error: "That .zip has no conversations.json / MyActivity.json / prod-grok-backend.json inside." };
    } catch (e) { return { ok: false, error: `Couldn't read that .zip: ${String((e as Error)?.message ?? e)}` }; }
  };
  const errCode = (e: unknown): string => (e as { code?: string })?.code ?? "";

  // js/file-system-race (TOCTOU): do NOT stat-then-read — the path could be swapped between the
  // check and the use. Read `raw` directly and let the failure classify it: EISDIR means it's a
  // folder (fall through), ENOENT means it's gone. One operation, no check/use gap.
  try {
    if (raw.toLowerCase().endsWith(".zip")) return fromZip(readFileSync(raw));
    return { ok: true, text: readFileSync(raw, "utf8") };
  } catch (e) {
    if (errCode(e) === "ENOENT") return { ok: false, error: "That path doesn't exist." };
    if (errCode(e) !== "EISDIR") return { ok: false, error: "Couldn't read that file." };
    // EISDIR → it's a directory; handle it below.
  }

  // Directory: read the listing ONCE, then pick from it — no per-file existsSync check-then-read.
  let names: string[];
  try { names = readdirSync(raw); } catch { return { ok: false, error: "Couldn't read that folder." }; }
  const pick = (name: string): { ok: true; text: string } | null => {
    try { return { ok: true, text: readFileSync(join(raw, name), "utf8") }; } catch { return null; }
  };
  for (const c of EXPORT_FILES) { const hit = findExportName(names, c); if (hit) { const r = pick(hit); if (r) return r; } }
  const zip = names.find((n) => n.toLowerCase().endsWith(".zip"));
  if (zip) { try { return fromZip(readFileSync(join(raw, zip))); } catch (e) { return { ok: false, error: `Couldn't read that .zip: ${String((e as Error)?.message ?? e)}` }; } }
  const jsons = names.filter((n) => n.toLowerCase().endsWith(".json"));
  if (jsons.length === 1) { const r = pick(jsons[0]!); if (r) return r; }
  return { ok: false, error: "No conversations.json / MyActivity.json / prod-grok-backend.json (or an export .zip) found in that folder." };
}

/** Decompress + merge every `conversations(-NNN).json` shard from a zip buffer into one
 *  conversation array (the modern ChatGPT export splits history across shards). null = the zip
 *  has no shards (caller falls back to the single-file path). */
function shardsFromZipBuf(buf: Buffer): unknown[] | null {
  const entries = readZipEntriesMatching(buf, isConversationShard);
  if (!entries.length) return null;
  entries.sort((a, b) => a.name.localeCompare(b.name)); // conversations-000, -001, … deterministic
  const arrays = entries.map((e) => { try { return JSON.parse(e.data.toString("utf8")); } catch { return null; } });
  const merged = mergeConversationShards(arrays);
  return merged.length ? merged : null;
}

/** Resolve the export's decoded JSON value from a folder, a .json file, or a .zip — SHARD-AWARE.
 *  A modern ChatGPT export has no single conversations.json; it ships conversations-000.json …
 *  -NNN.json (loose in the folder or inside the .zip). This gathers + concatenates every shard
 *  into the one conversation array the rest of the pipeline expects, and otherwise falls back to
 *  the legacy single-file resolution (conversations.json / MyActivity.json / a lone .json). Same
 *  TOCTOU-safe read discipline as loadExportText: one read per resource, classify by error code. */
export function loadExportData(raw: string): { ok: true; data: unknown } | { ok: false; error: string } {
  const msg = (e: unknown): string => String((e as Error)?.message ?? e);
  const errCode = (e: unknown): string => (e as { code?: string })?.code ?? "";
  const parse = (text: string): { ok: true; data: unknown } | { ok: false; error: string } => {
    try { return { ok: true, data: JSON.parse(text) }; } catch { return { ok: false, error: "That export file isn't valid JSON." }; }
  };
  const fromZip = (buf: Buffer): { ok: true; data: unknown } | { ok: false; error: string } => {
    try {
      const shards = shardsFromZipBuf(buf);
      if (shards) return { ok: true, data: shards };
      for (const c of EXPORT_FILES) { const e = readZipEntry(buf, c); if (e) return parse(e.toString("utf8")); }
      return { ok: false, error: "That .zip has no conversations(-NNN).json / MyActivity.json / prod-grok-backend.json inside." };
    } catch (e) { return { ok: false, error: `Couldn't read that .zip: ${msg(e)}` }; }
  };

  // 1) read `raw` directly (no stat-then-read; EISDIR => folder, ENOENT => gone).
  try {
    if (raw.toLowerCase().endsWith(".zip")) return fromZip(readFileSync(raw));
    return parse(readFileSync(raw, "utf8")); // a lone .json, or one conversations-NNN.json shard
  } catch (e) {
    if (errCode(e) === "ENOENT") return { ok: false, error: "That path doesn't exist." };
    if (errCode(e) !== "EISDIR") return { ok: false, error: "Couldn't read that file." };
  }

  // 2) directory: list once, then pick from the listing.
  let names: string[];
  try { names = readdirSync(raw); } catch { return { ok: false, error: "Couldn't read that folder." }; }
  // 2a) loose shards — the modern sharded ChatGPT export.
  const shardNames = names.filter(isConversationShard).sort();
  if (shardNames.length) {
    const arrays: unknown[] = [];
    for (const n of shardNames) { try { arrays.push(JSON.parse(readFileSync(join(raw, n), "utf8"))); } catch { /* skip a bad shard, keep the rest */ } }
    const merged = mergeConversationShards(arrays);
    if (merged.length) return { ok: true, data: merged };
  }
  // 2b) legacy single named file.
  for (const c of EXPORT_FILES) { const hit = findExportName(names, c); if (hit) { try { return parse(readFileSync(join(raw, hit), "utf8")); } catch { /* fall through */ } } }
  // 2c) a .zip inside the folder (may itself hold shards).
  const zip = names.find((n) => n.toLowerCase().endsWith(".zip"));
  if (zip) { try { return fromZip(readFileSync(join(raw, zip))); } catch (e) { return { ok: false, error: `Couldn't read that .zip: ${msg(e)}` }; } }
  // 2d) a single lone .json.
  const jsons = names.filter((n) => n.toLowerCase().endsWith(".json"));
  if (jsons.length === 1) { try { return parse(readFileSync(join(raw, jsons[0]!), "utf8")); } catch { /* fall through */ } }
  return { ok: false, error: "No conversations(-NNN).json / MyActivity.json / prod-grok-backend.json (or an export .zip) found in that folder." };
}

// ── P-IMP.2 (ADR-0035): pre-import estimate for the AI-mode token/time warning ──────
export interface ImportEstimate {
  ok: boolean; error?: string;
  vendor?: ImportVendor; conversations?: number; userMessages?: number; userChars?: number;
}

/** Read-only pre-check: how big is this export? Resolves + parses the source (shard-aware) and
 *  counts the USER messages + characters that would teach the profile — NO scan, NO store write,
 *  no personalization-enabled requirement. The renderer uses this to warn about AI-mode token cost
 *  and runtime before the (capped, sequential, paid) model extraction runs. */
export async function estimateChatExport(pathArg: string): Promise<ImportEstimate> {
  const raw = String(pathArg ?? "").trim();
  if (!raw) return { ok: false, error: "Choose your exported folder, .json, or .zip." };
  const safe = confineToHome(raw);
  if (!safe) return { ok: false, error: `Choose a folder inside ${homedir()}. Imports are confined to your home folder.` };
  const loaded = loadExportData(safe);
  if (!loaded.ok) return loaded;
  let parsed: ReturnType<typeof parseExport>;
  try { parsed = parseExport(loaded.data); }
  catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
  let userMessages = 0, userChars = 0;
  for (const c of parsed.conversations) for (const m of c.messages) if (m.role === "user" && m.text.trim()) { userMessages++; userChars += m.text.length; }
  return { ok: true, vendor: parsed.vendor, conversations: parsed.conversations.length, userMessages, userChars };
}

/** Import a ChatGPT / Claude / Gemini data export into the active (unlocked) compartment.
 *  `pathArg` may be the extracted FOLDER, the JSON file, or the export .zip itself. Every
 *  imported user message passes the fail-closed scanner gate (keystone #2); cui routes to the
 *  isolated CUI store and learns nothing if it is locked. When `opts.complete` is supplied
 *  (model mode), the richer LLM extractor runs (capped); otherwise the offline heuristic. */
export async function importChatExport(
  pathArg: string,
  opts: { vendorHint?: ImportVendor; complete?: CompleteFn; onProgress?: (tick: ImportProgressTick) => void; signal?: AbortSignal } = {},
): Promise<ImportResult> {
  // Validate the untrusted source path up front (M2, ADR-0023): it must resolve inside home,
  // so an import can't be pointed at an arbitrary file (e.g. /etc/passwd) to read it in.
  const raw = String(pathArg ?? "").trim();
  if (!raw) return { ok: false, error: "Choose your exported folder, .json, or .zip." };
  const safe = confineToHome(raw);
  if (!safe) return { ok: false, error: `Choose a folder inside ${homedir()}. Imports are confined to your home folder.` };

  const s = load();
  if (!s.personalizationEnabled) return { ok: false, error: "Personalization is off." };
  const view = (s.personalScope ?? "personal") as ScopeView;
  const scope: PersonalScope = view === "combined" ? "personal" : view;
  const target = scope === "cui" ? cuiStore : store;
  if (!target) return { ok: false, error: scope === "cui" ? "Unlock the CUI store first (select CUI and enter its passphrase)." : "Unlock your store first." };

  // Shard-aware: a modern ChatGPT export has no single conversations.json, only
  // conversations-000.json … -NNN.json. loadExportData gathers + concatenates them (folder or zip).
  const loaded = loadExportData(safe);
  if (!loaded.ok) return loaded;
  const data = loaded.data;

  let parsed: ReturnType<typeof parseExport>;
  try { parsed = parseExport(data, opts.vendorHint); }
  catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
  if (!parsed.conversations.length) return { ok: false, error: "No conversations found in that export." };

  // Heuristic (offline, free) by default; model extractor only when a completion fn is provided.
  const useModel = typeof opts.complete === "function";
  const extract: Extractor = useModel ? modelExtractor(opts.complete!) : heuristicExtractor;

  try {
    const tel = new Telemetry({ runId: Snowflake.next(), sessionId: "personal", sink: personalAuditPath() });
    const sum = await importConversations(target, getScanner(), parsed.conversations, {
      vendor: parsed.vendor, scope, extract, extractorKind: useModel ? "model" : "heuristic",
      maxMessages: useModel ? MODEL_IMPORT_CAP : undefined, telemetry: tel,
      onProgress: opts.onProgress, signal: opts.signal,
    });
    return sum.failed ? { ok: false, error: sum.failed } : { ok: true, ...sum };
  } catch (e) { return { ok: false, error: String((e as Error)?.message ?? e) }; }
}
