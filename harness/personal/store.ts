// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// harness/personal/store.ts — the encrypted personalization knowledge-graph store
// (ADR-0010, P9.1). A private "second brain" of user-facts the agent learns and recalls
// to tailor responses. OPT-IN, LOCAL-FIRST, ENCRYPTED-AT-REST.
//
// The store is a single AES-256-GCM-encrypted document (default ~/.omp/lucid-personal.kg.enc).
// The graph is small, so we load-decrypt into memory, mutate, and re-encrypt on save.
// The data-encryption key (DEK) lives ONLY in memory; it is sealed at rest two ways:
//   - passphrase custody: the DEK is wrapped by a PBKDF2-HMAC-SHA256 key-encryption key.
//   - keystore custody:   the DEK is sealed by the OS keystore (Electron safeStorage) by
//                         the desktop main process, and handed to openWithKey() unsealed.
// A passphrase-custodied store can ALSO be opened with its DEK via openWithKey(): the main store's DEK is
// the Lucid Vault Protector Spec v1 VMK (ADR-0454), unwrapped from protectors.ts by the password or a
// Windows Hello / Touch ID protector.
// Format is versioned `personal-kg.v1` (its own frozen contract; a bump re-encrypts).

import { timingSafeEqual } from "node:crypto";
import { mustOwn } from "../../desktop/engine_owners.ts";
import { chmodSync, existsSync, readFileSync, writeFileSync } from "node:fs";
import { Snowflake } from "@oh-my-pi/pi-utils";
import type { Telemetry } from "../telemetry/events.ts";
import type { TrustLabel } from "../contracts.ts";
import { decrypt, deriveKey, encrypt, KDF_ITERS, randomKey, randomSalt, type Sealed } from "./crypto.ts";

export const STORE_VERSION = "personal-kg.v1" as const; // main store: work + personal
// Hard CUI isolation (ADR-0014, P9.5a): the CUI compartment lives in its OWN encrypted
// document with its OWN DEK + custody, so a single key never decrypts both CUI and non-CUI.
// Same envelope shape + algorithm layer; a distinct format string so a CUI file can never be
// loaded as a main store (or vice versa).
export const CUI_STORE_VERSION = "personal-cui.v1" as const;
export type StoreVersion = typeof STORE_VERSION | typeof CUI_STORE_VERSION;
export type UserKind =
  | "user:preference" | "user:decision" | "user:interest" | "user:behavior"
  | "user:personality" | "user:link" | "user:skill" | "user:goal" | "user:relationship";

// Compartment a fact belongs to (ADR-0012). A fact is in exactly one scope; "combined"
// is a VIEW (the union), never a stored value. CUI = Controlled Unclassified Information
// — heightened handling: never auto-exported / shared with external consumers.
export type PersonalScope = "work" | "personal" | "cui";
export type ScopeView = PersonalScope | "combined";
export const SCOPES: readonly PersonalScope[] = ["work", "personal", "cui"];

export interface PersonalEntity { id: string; name: string; kind: UserKind; trust_label: TrustLabel; confidence: number; created_at: string }
export interface PersonalFact {
  id: string; entity_id: string; statement: string; scope: PersonalScope; trust_label: TrustLabel; confidence: number;
  source_session_id?: string; source_run_id?: string; provenance_artifact_id?: string;
  status: "active" | "forgotten"; promoted_at: string;
}
export interface PersonalLink { id: string; from_entity_id: string; to_entity_id: string; relation: string; created_at: string }
// An audited decrypt→export action (P9.4). Kept INSIDE the encrypted store so the export
// trail is as private + tamper-evident as the data it concerns. Metadata only — never
// fact content. `kind: "cui-archive"` is the loud, NARA-aligned CUI migration path.
export interface PersonalExportEvent {
  id: string; kind: "vault" | "cui-archive"; scopes: PersonalScope[];
  entity_count: number; fact_count: number; file_count: number;
  payload_sha256: string; manifest_sha256?: string; dest?: string; reviewer?: string;
  included_cui: boolean; at: string;
}
export interface PersonalGraph {
  entities: PersonalEntity[]; facts: PersonalFact[]; links: PersonalLink[];
  /** Append-only audit of decrypt→export actions (P9.4). Optional for back-compat. */
  exports?: PersonalExportEvent[];
}

type Custody = "passphrase" | "keystore";
interface Envelope {
  v: StoreVersion;
  custody: Custody;
  kdf?: { algo: "pbkdf2-hmac-sha256"; iters: number; salt: string };
  wrappedDek?: Sealed; // passphrase custody only
  data: Sealed; // the graph JSON, encrypted with the DEK
}

const EMPTY: PersonalGraph = { entities: [], facts: [], links: [] };
const now = (): string => new Date().toISOString();

export class PersonalStore {
  #path: string;
  #dek: Buffer;
  #custody: Custody;
  #kdf?: { algo: "pbkdf2-hmac-sha256"; iters: number; salt: string };
  #wrappedDek?: Sealed;
  #graph: PersonalGraph;
  #version: StoreVersion;

  private constructor(path: string, dek: Buffer, custody: Custody, graph: PersonalGraph, version: StoreVersion, kdf?: Envelope["kdf"], wrappedDek?: Sealed) {
    this.#path = path; this.#dek = dek; this.#custody = custody; this.#graph = graph; this.#version = version; this.#kdf = kdf; this.#wrappedDek = wrappedDek;
  }

  /** This store's format variant. CUI_STORE_VERSION ⇒ the isolated CUI store. */
  get version(): StoreVersion { return this.#version; }
  get isCui(): boolean { return this.#version === CUI_STORE_VERSION; }

  // ── passphrase custody ──────────────────────────────────────────────────────
  /** Create a brand-new encrypted store sealed by a passphrase. `version` selects the
   *  variant (default = the main work/personal store; CUI_STORE_VERSION = the CUI store). `dek` lets the
   *  caller supply the key it also wraps elsewhere (the protector file, ADR-0454); default a fresh one. */
  static createWithPassphrase(path: string, passphrase: string, opts: { version?: StoreVersion; dek?: Buffer } = {}): PersonalStore {
    const version = opts.version ?? STORE_VERSION;
    const salt = randomSalt();
    const kek = deriveKey(passphrase, salt, KDF_ITERS);
    const dek = opts.dek ?? randomKey();
    const wrappedDek = encrypt(dek, kek);
    const kdf = { algo: "pbkdf2-hmac-sha256" as const, iters: KDF_ITERS, salt: salt.toString("base64") };
    const s = new PersonalStore(path, dek, "passphrase", structuredClone(EMPTY), version, kdf, wrappedDek);
    s.save();
    return s;
  }

  /** Open + unlock a passphrase-sealed store. THROWS on a wrong passphrase, tampering, or a
   *  format-variant mismatch (a CUI file can't be opened as a main store, or vice versa). */
  static openWithPassphrase(path: string, passphrase: string, opts: { telemetry?: Telemetry; version?: StoreVersion } = {}): PersonalStore {
    const version = opts.version ?? STORE_VERSION;
    const env = readEnvelope(path, version);
    const dek = dekFromEnvelope(env, passphrase);
    const graph = decodeGraph(decrypt(env.data, dek));
    opts.telemetry?.emit(version === CUI_STORE_VERSION ? "personal_cui_store_unlocked" : "personal_store_unlocked", { custody: "passphrase", entities: graph.entities.length, facts: graph.facts.length });
    return new PersonalStore(path, dek, "passphrase", graph, version, env.kdf, env.wrappedDek);
  }

  /** The DEK from a passphrase-sealed file's own envelope, without opening the graph. The protector-file
   *  migration (ADR-0454) uses it to adopt the existing DEK as the VMK. THROWS like openWithPassphrase. */
  static unwrapPassphraseDek(path: string, passphrase: string, opts: { version?: StoreVersion } = {}): Buffer {
    return dekFromEnvelope(readEnvelope(path, opts.version ?? STORE_VERSION), passphrase);
  }

  // ── OS-keystore custody (DEK sealed externally by Electron safeStorage) ──────
  /** Create a store whose DEK is custodied by the OS keystore (caller persists the
   *  sealed DEK separately). `dek` is a fresh key from crypto.randomKey(). */
  static createWithKey(path: string, dek: Buffer, opts: { version?: StoreVersion } = {}): PersonalStore {
    const s = new PersonalStore(path, dek, "keystore", structuredClone(EMPTY), opts.version ?? STORE_VERSION);
    s.save();
    return s;
  }
  /** Open a store with its raw DEK, whatever sealed that DEK at rest. A keystore-custodied store gets
   *  the DEK the OS keystore unsealed; a passphrase-custodied store can get the DEK a device unlock
   *  (P-KGBIO.1, ADR-0454) released, and keeps its passphrase envelope (kdf + wrappedDek) on save, so
   *  the passphrase still opens it. THROWS on a wrong key (GCM auth) or a format-variant mismatch. */
  static openWithKey(path: string, dek: Buffer, opts: { telemetry?: Telemetry; version?: StoreVersion } = {}): PersonalStore {
    const version = opts.version ?? STORE_VERSION;
    const env = readEnvelope(path, version);
    if (env.custody === "passphrase" && (!env.kdf || !env.wrappedDek)) throw new Error("passphrase store is missing its key envelope");
    const graph = decodeGraph(decrypt(env.data, dek)); // throws on a wrong key
    opts.telemetry?.emit(version === CUI_STORE_VERSION ? "personal_cui_store_unlocked" : "personal_store_unlocked", { custody: env.custody, entities: graph.entities.length, facts: graph.facts.length });
    return new PersonalStore(path, dek, env.custody, graph, version, env.kdf, env.wrappedDek);
  }

  static exists(path: string): boolean { return existsSync(path); }

  // ── graph mutation (in-memory; call save() to persist) ──────────────────────
  /** Add or reuse an entity by (name, kind). Returns its id. */
  upsertEntity(name: string, kind: UserKind, trustLabel: TrustLabel, confidence = 1): string {
    const found = this.#graph.entities.find((e) => e.name === name && e.kind === kind);
    if (found) return found.id;
    const id = Snowflake.next();
    this.#graph.entities.push({ id, name, kind, trust_label: trustLabel, confidence, created_at: now() });
    return id;
  }
  addFact(input: { entityId: string; statement: string; trustLabel: TrustLabel; scope?: PersonalScope; confidence?: number; sourceSessionId?: string; sourceRunId?: string; provenanceArtifactId?: string }): string {
    // Hard isolation invariant (ADR-0014): cui facts live ONLY in the cui store, and the
    // cui store holds ONLY cui facts. Enforced at the data layer — fail loud, never coerce.
    const scope = input.scope ?? "personal";
    if (this.isCui && scope !== "cui") throw new Error("the CUI store holds only cui-scoped facts");
    if (!this.isCui && scope === "cui") throw new Error("cui-scoped facts must go in the isolated CUI store");
    const id = Snowflake.next();
    this.#graph.facts.push({
      id, entity_id: input.entityId, statement: input.statement, scope, trust_label: input.trustLabel,
      confidence: input.confidence ?? 1, source_session_id: input.sourceSessionId, source_run_id: input.sourceRunId,
      provenance_artifact_id: input.provenanceArtifactId, status: "active", promoted_at: now(),
    });
    return id;
  }
  addLink(fromEntityId: string, toEntityId: string, relation: string): string {
    const id = Snowflake.next();
    this.#graph.links.push({ id, from_entity_id: fromEntityId, to_entity_id: toEntityId, relation, created_at: now() });
    return id;
  }
  /** Remove user-authored link(s) between two entities (P-KG-REL.3). With `relation`, only that exact
   *  relation; otherwise every link between the pair (in that direction). Returns how many were removed. */
  removeLink(fromEntityId: string, toEntityId: string, relation?: string): number {
    const before = this.#graph.links.length;
    this.#graph.links = this.#graph.links.filter((l) =>
      !(l.from_entity_id === fromEntityId && l.to_entity_id === toEntityId && (relation === undefined || l.relation === relation)));
    return before - this.#graph.links.length;
  }
  /** Record an audited export (P9.4). Appends to the encrypted, in-store trail and
   *  returns the event id. The caller persists with save(). Metadata only. */
  recordExport(ev: Omit<PersonalExportEvent, "id" | "at">): string {
    const id = Snowflake.next();
    (this.#graph.exports ??= []).push({ ...ev, id, at: now() });
    return id;
  }
  /** The decrypt→export audit trail (most recent first). */
  exportLog(): PersonalExportEvent[] {
    return structuredClone([...(this.#graph.exports ?? [])].reverse());
  }

  /** Soft-delete a fact (the user "forgets" it). */
  forgetFact(factId: string): boolean {
    const f = this.#graph.facts.find((x) => x.id === factId);
    if (!f) return false;
    f.status = "forgotten";
    return true;
  }

  // ── migration primitives (P9.5b): MOVE the cui subgraph between stores, preserving
  //    ids + timestamps. importFact re-checks the isolation invariant; dedup is by id. ──
  /** Import an entity verbatim (preserve id). No-op if the id already exists. */
  importEntity(e: PersonalEntity): void {
    if (!this.#graph.entities.some((x) => x.id === e.id)) this.#graph.entities.push(structuredClone(e));
  }
  /** Import a fact verbatim (preserve id + timestamps). Enforces the isolation invariant. */
  importFact(f: PersonalFact): void {
    if (this.isCui && f.scope !== "cui") throw new Error("the CUI store holds only cui-scoped facts");
    if (!this.isCui && f.scope === "cui") throw new Error("cui-scoped facts must go in the isolated CUI store");
    if (!this.#graph.facts.some((x) => x.id === f.id)) this.#graph.facts.push(structuredClone(f));
  }
  /** Import a link verbatim (preserve id). No-op if the id already exists. */
  importLink(l: PersonalLink): void {
    if (!this.#graph.links.some((x) => x.id === l.id)) this.#graph.links.push(structuredClone(l));
  }
  /** Hard-remove a fact (used by migration to MOVE it out of the source store). */
  removeFact(factId: string): boolean {
    const i = this.#graph.facts.findIndex((x) => x.id === factId);
    if (i < 0) return false;
    this.#graph.facts.splice(i, 1);
    return true;
  }
  /** A copy of the current graph (active facts only by default), optionally filtered to
   *  one compartment. `scope: "combined"` (the default) returns every compartment. */
  graph(opts: { includeForgotten?: boolean; scope?: ScopeView } = {}): PersonalGraph {
    let facts = opts.includeForgotten ? this.#graph.facts : this.#graph.facts.filter((f) => f.status === "active");
    if (opts.scope && opts.scope !== "combined") facts = facts.filter((f) => f.scope === opts.scope);
    return structuredClone({ entities: this.#graph.entities, facts, links: this.#graph.links });
  }
  /** Active-fact counts per compartment — for the UI selector + risk surfacing. */
  scopeCounts(): Record<PersonalScope, number> {
    const c: Record<PersonalScope, number> = { work: 0, personal: 0, cui: 0 };
    for (const f of this.#graph.facts) if (f.status === "active") c[f.scope]++;
    return c;
  }

  /** Re-encrypt the graph and write it to disk (user-only perms, best-effort). */
  save(): void {
    mustOwn("personal");
    const env: Envelope = {
      v: this.#version, custody: this.#custody, kdf: this.#kdf, wrappedDek: this.#wrappedDek,
      data: encrypt(JSON.stringify(this.#graph), this.#dek),
    };
    // js/insecure-temporary-file: create owner-only at write time so the encrypted blob is never
    // briefly world-readable (the default 0644 window between create and chmod). `mode` applies on
    // creation; the chmod stays to also tighten an already-existing file on overwrite.
    writeFileSync(this.#path, JSON.stringify(env), { encoding: "utf8", mode: 0o600 });
    try { chmodSync(this.#path, 0o600); } catch { /* best-effort on Windows */ }
  }
  /** P-KGPASS.1 (ADR-0455): change the passphrase of an OPEN passphrase-custodied store. A re-wrap: the
   *  DEK is unchanged (no re-key), and it is wrapped again under a KEK from the new
   *  passphrase with a FRESH salt (and the current KDF_ITERS), and the envelope is saved. Returns false,
   *  changing nothing, when `current` is not the passphrase. THROWS for a non-passphrase store. */
  changePassphrase(current: string, next: string): boolean {
    if (this.#custody !== "passphrase" || !this.#kdf || !this.#wrappedDek) throw new Error("store is not passphrase-sealed");
    const oldKek = deriveKey(current, Buffer.from(this.#kdf.salt, "base64"), this.#kdf.iters);
    let proven: Buffer | null = null;
    try { proven = decrypt(this.#wrappedDek, oldKek); } catch { return false; } // GCM auth: wrong passphrase
    finally { oldKek.fill(0); }
    const same = proven.equals(this.#dek);
    proven.fill(0);
    if (!same) return false;
    this.#rewrapUnder(next);
    return true;
  }
  /** True when this store carries a passphrase envelope (the only kind a passphrase change applies to). */
  get passphraseSealed(): boolean {
    return this.#custody === "passphrase" && !!this.#kdf && !!this.#wrappedDek;
  }
  /** True when `key` is this open store's DEK. */
  holdsKey(key: Buffer): boolean {
    return key.length === this.#dek.length && timingSafeEqual(key, this.#dek);
  }
  /** P-KGPASS.1 (ADR-0455): re-wrap the envelope under `next` for a caller that proved the current
   *  passphrase somewhere else (the protector file) and holds this store's key as the evidence. The
   *  envelope is NOT asked for the current passphrase, so a change that was interrupted after the
   *  protector file was written, leaving the envelope on the old passphrase, can be finished. Returns
   *  false, changing nothing, when `key` is not the DEK. THROWS for a non-passphrase store. */
  rewrapPassphraseWithKey(key: Buffer, next: string): boolean {
    if (!this.passphraseSealed) throw new Error("store is not passphrase-sealed");
    if (!this.holdsKey(key)) return false;
    this.#rewrapUnder(next);
    return true;
  }
  /** Wrap the DEK under `passphrase` with a fresh salt and save. The in-memory envelope changes only
   *  when the write lands: after a failed save this instance, and its next save, stay on the envelope
   *  the caller was told is still current. */
  #rewrapUnder(passphrase: string): void {
    const previous = { wrappedDek: this.#wrappedDek, kdf: this.#kdf };
    const salt = randomSalt();
    const kek = deriveKey(passphrase, salt, KDF_ITERS);
    try { this.#wrappedDek = encrypt(this.#dek, kek); } finally { kek.fill(0); }
    this.#kdf = { algo: "pbkdf2-hmac-sha256", iters: KDF_ITERS, salt: salt.toString("base64") };
    try {
      this.save();
    } catch (e) {
      this.#wrappedDek = previous.wrappedDek;
      this.#kdf = previous.kdf;
      throw e;
    }
  }
  /** Zero the in-memory key (call when locking the store). */
  lock(): void { this.#dek.fill(0); }
}

function readEnvelope(path: string, expected: StoreVersion): Envelope {
  const env = JSON.parse(readFileSync(path, "utf8")) as Envelope;
  if (env.v !== expected) throw new Error(`store format mismatch: file is ${env.v}, expected ${expected}`);
  return env;
}
/** Unwrap a passphrase envelope's DEK. THROWS for a non-passphrase store or a wrong passphrase (GCM auth). */
function dekFromEnvelope(env: Envelope, passphrase: string): Buffer {
  if (env.custody !== "passphrase" || !env.kdf || !env.wrappedDek) throw new Error("store is not passphrase-sealed");
  const kek = deriveKey(passphrase, Buffer.from(env.kdf.salt, "base64"), env.kdf.iters);
  try { return decrypt(env.wrappedDek, kek); } finally { kek.fill(0); }
}
function decodeGraph(buf: Buffer): PersonalGraph {
  const g = JSON.parse(buf.toString("utf8")) as Partial<PersonalGraph>;
  return { entities: g.entities ?? [], facts: g.facts ?? [], links: g.links ?? [], exports: g.exports ?? [] };
}
