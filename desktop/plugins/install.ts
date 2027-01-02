// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/plugins/install.ts - P-PLUGINS.2 (ADR-0462): gated install / uninstall of `.lplugin` packages.
//
// Mirrors the KG Pack import (desktop/kb_pack.ts) with the gates a CODE package needs, all fail-closed,
// in this order, and nothing reaches the live install folder unless every one passes:
//   download  https only (loopback http only under the LUCID_PLUGIN_DEV_LOOPBACK smoke switch), a size cap,
//             and a managed egress DENY is honored;
//   manifest  schema 1, safe paths (no traversal, no absolute, no case collisions), id == the requested id;
//   hash      every file matches the signed `files` list, nothing missing, nothing extra;
//   signature REQUIRED for premium, verified against the publisher key baked into the IDE;
//   authenticode  every .exe/.dll of a daemon package on Windows is Valid and signed by TECHLEAD 187 LLC;
//   scan      the existing fail-closed scanner over every text file (a dead scanner refuses too).
// Layout: userData/plugins/<id>/<version>/ (the package), userData/plugins/<id>/current.json (the atomic
// version pointer: written to a temp file and renamed), userData/plugin-data/<id>/ (the plugin's state,
// kept across updates and, unless asked, across uninstall). Every attempt is appended to
// ~/.omp/lucid-plugins.jsonl.
//
// P-PLUGINS.7 (ADR-0505): a PRIVATE install from a local `.lplugin.zip` the user picked. The same bytes go
// through the same gates and the same runtime; on top, the private path admits only free, civilian plugins
// whose id is not a store plugin on sale (premium needs a license, Government needs verified access, both
// only from the store), an unsigned package only after the user accepted the unsigned warning for exactly
// the bytes they reviewed (sha256), and it never replaces a store install. `current.json` records the
// source, so the store card never mistakes a private copy for the purchased one and nothing updates it.
//
// ADR-0541: an OFFERED add-on (Herd) ships inside the app as a signed package in `<resources>/addons/`, named
// by `addons/index.json`, and installs only when the user presses Install on its card. It goes through the
// private-install path with the index sha256 as the reviewed bytes, must carry exactly the index id, and must
// be signed: an unsigned offered package is refused. An id the index does not name is refused.
//
// ADR-0648 (Lucid Agent Worlds): a package of kind "world" installs through the same gates, from the store
// (installPluginFromUrl) or from a file the user imports (installWorldBytes: kind world and a valid signature
// required, never the private path). Either way the ORIGINAL signed bytes are kept beside the version dir as
// plugins/<id>/<id>-<version>.lplugin.zip, which exportWorld hands back for an offline move to another machine.
//
// P-WORLDS.HEAL1: every successful catalog-source install (a store download, a world import, an update, a restore)
// is recorded in the install ledger with a backup of its signed package (ledger.ts), outside the plugins folder; only
// the user's uninstall removes the record. restore.ts reinstalls a missing or damaged one from that backup through
// these same gates.

import { randomBytes } from "node:crypto";
import { appendFileSync, closeSync, existsSync, fstatSync, mkdirSync, openSync, readdirSync, readFileSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, isAbsolute, join, resolve, sep } from "node:path";
import { sha256Bytes, type TrustedPackKey } from "../../harness/kb/pack.ts";
import { DEFAULT_POLICY, scanAndDecide, type GateDecision } from "../../harness/security/gate.ts";
import { readAllZipEntries } from "../../harness/personal/unzip.ts";
import {
  ADDONS_INDEX, PLUGIN_LICENSE, PLUGIN_MANIFEST, PLUGIN_SIGNATURE, canonicalPluginBytes, parseOfferedIndex, verifyPluginEntries,
  type OfferedAddon, type PackageCheck, type PluginGate, type PluginManifest,
} from "../../harness/plugins/package.ts";
import { trustedPluginKeys } from "../../harness/plugins/publisher_key.ts";
import { needsAuthenticode, probeAuthenticode, type AuthenticodeProbe } from "./authenticode.ts";
import {
  PLUGIN_ID_RE, listInstalledWorlds, pluginDataDir, pluginsRoot, readInstalled, worldPackageName, worldPackagePath,
  type CurrentPointer, type InstalledPlugin, type InstalledWorldView, type PluginSource,
} from "./installed.ts";
import { forgetInstall, ledgerPath, readLedger, recordInstall } from "./ledger.ts";
import { mustOwn, owns } from "../engine_owners.ts";
import { withWriteLock } from "./write_lock.ts";
import { managedHostProblem, normalizeHost } from "../network_whitelist.ts";
import { managedPolicyNow, type ManagedEgressPolicy, readableEgress } from "../managed_config.ts";
import { isScannerUnavailable } from "../kb_pack.ts";
import { kbScanner } from "../kb_store.ts";
import { recordBlock } from "../security_log.ts";
import { PREMIUM_PLUGINS } from "../renderer/plugin_catalog.ts"; // pure data, DOM-free

/** Download ceiling (compressed) and expansion ceiling (uncompressed). */
export const MAX_DOWNLOAD_BYTES = 512 * 1024 * 1024;
export const MAX_EXPANDED_BYTES = 1024 * 1024 * 1024;
/** The scanner answers one request within 5 s; a bundle is scanned in slices that fit comfortably. */
const SCAN_SLICE_CHARS = 200_000;
const DOWNLOAD_TIMEOUT_MS = 10 * 60_000;

/** The attempt log the contract names: ~/.omp/lucid-plugins.jsonl. */
export function pluginLogPath(): string { return process.env.LUCID_PLUGIN_LOG_PATH || join(homedir(), ".omp", "lucid-plugins.jsonl"); }
/** ADR-0541: the offered add-ons folder, `<resources>/addons` (extraResources `addons`, found like
 *  `<resources>/runtimes`; a dev run passes the desktop folder, so it is `desktop/addons`). LUCID_ADDONS_DIR
 *  overrides, for tests and isolated smoke runs. */
export function addonsDir(resourcesPath: string): string { return process.env.LUCID_ADDONS_DIR || join(resourcesPath, "addons"); }

/** The add-ons this build offers. A missing or unreadable index offers nothing (the card says Not in this build). */
export function readOfferedAddons(dir: string): OfferedAddon[] {
  let raw: unknown;
  try { raw = JSON.parse(readFileSync(join(dir, ADDONS_INDEX), "utf8")); } catch { return []; }
  return parseOfferedIndex(raw);
}

/** The installed LICENSE text (capped), so the card can show what the user accepted. */
export function readPluginLicense(id: string): { ok: boolean; id?: string; version?: string; text?: string; error?: string } {
  const p = readInstalled(id);
  if (!p) return { ok: false, error: "that plugin is not installed" };
  try { return { ok: true, id, version: p.manifest.version, text: readFileSync(join(p.dir, PLUGIN_LICENSE), "utf8").slice(0, 256 * 1024) }; }
  catch { return { ok: false, error: "the installed package has no readable LICENSE" }; }
}

export type InstallResult =
  | { ok: true; id: string; version: string; signed: boolean; keyId?: string }
  | { ok: false; gate: PluginGate; reason: string; logPath?: string };

export interface InstallDeps {
  fetchImpl?: typeof fetch;
  /** Trusted publisher keys; default: the key baked into this build. */
  trusted?: TrustedPackKey[];
  /** Fail-closed scan decision for one text slice; default: the shared KB scanner sidecar. */
  decide?: (text: string) => Promise<GateDecision>;
  authenticode?: AuthenticodeProbe;
  platform?: string;
  maxDownloadBytes?: number;
  /** The enterprise egress ceiling (default: managed config). A managed-denied host, or a host outside a
   *  restrictive managed allow-list, refuses the download, the same tighten-only rule as clampEgress. */
  managedEgress?: ManagedEgressPolicy;
  /** Called after every gate passed and before the version pointer moves (the runtime stops the plugin). */
  beforeSwitch?: (id: string) => Promise<void>;
  record?: (b: { tool: string; severity?: string; findings?: string; reason: string }) => void;
  root?: string;
  /** Recorded in the version pointer; default catalog. Only installPluginFile passes private. */
  source?: PluginSource;
}

/** Append one attempt to ~/.omp/lucid-plugins.jsonl. Never throws. The URL is logged without its query
 *  string: a signed download URL's signature is a credential. */
export function logPluginAttempt(entry: Record<string, unknown>): string {
  const path = pluginLogPath();
  try {
    mkdirSync(dirname(path), { recursive: true });
    appendFileSync(path, JSON.stringify({ at: new Date().toISOString(), platform: `${process.platform}-${process.arch}`, appVersion: process.env.LUCID_APP_VERSION, ...entry }) + "\n", "utf8");
  } catch { /* a diagnostic must never break the operation it describes */ }
  return path;
}

/** Is this download URL acceptable? https anywhere; plain http only to loopback under the explicit
 *  LUCID_PLUGIN_DEV_LOOPBACK=1 smoke switch. Returns a refusal reason or null. Pure apart from env. */
export function downloadUrlProblem(url: string): string | null {
  let u: URL;
  try { u = new URL(url); } catch { return "not a valid URL"; }
  if (u.username || u.password) return "credentials in the URL are not allowed";
  if (u.protocol === "https:") return null;
  if (u.protocol === "http:" && process.env.LUCID_PLUGIN_DEV_LOOPBACK === "1" && (u.hostname === "127.0.0.1" || u.hostname === "localhost")) return null;
  return "plugin downloads must use https";
}

async function download(url: string, deps: InstallDeps): Promise<{ ok: true; bytes: Buffer } | { ok: false; reason: string }> {
  const cap = deps.maxDownloadBytes ?? MAX_DOWNLOAD_BYTES;
  let res: Response;
  try { res = await (deps.fetchImpl ?? fetch)(url, { redirect: "error", signal: AbortSignal.timeout(DOWNLOAD_TIMEOUT_MS) }); }
  catch (e) { return { ok: false, reason: `download failed: ${(e as Error).message}` }; }
  if (!res.ok) return { ok: false, reason: `download failed (${res.status})` };
  const declared = Number(res.headers.get("content-length") ?? "");
  if (Number.isFinite(declared) && declared > cap) return { ok: false, reason: `package is ${declared} bytes, over the ${cap}-byte limit` };
  if (!res.body) return { ok: false, reason: "download returned no body" };
  const chunks: Uint8Array[] = [];
  let total = 0;
  const reader = res.body.getReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.length;
      if (total > cap) { await reader.cancel().catch(() => {}); return { ok: false, reason: `package exceeds the ${cap}-byte limit` }; }
      chunks.push(value);
    }
  } catch (e) { return { ok: false, reason: `download interrupted: ${(e as Error).message}` }; }
  return { ok: true, bytes: Buffer.concat(chunks) };
}

/** Download a `.lplugin.zip` and install it through every gate. */
export async function installPluginFromUrl(url: string, expectId: string, deps: InstallDeps = {}): Promise<InstallResult> {
  const startedAt = Date.now();
  const source = url ? url.split("?")[0] : "(no url)";
  const fail = (gate: PluginGate, reason: string): InstallResult => {
    (deps.record ?? recordBlock)({ tool: "plugin_install", severity: "high", findings: gate, reason: `plugin "${expectId}" refused at the ${gate} gate: ${reason}` });
    return { ok: false, gate, reason, logPath: logPluginAttempt({ action: "install", source, expectId, ok: false, gate, reason, ms: Date.now() - startedAt }) };
  };
  // P-PLUGINS.ID1: a request without a valid id is a caller bug, not a package refused at a gate: nothing was
  // downloaded, so it is refused and logged but never filed as a high Live block (eight such blocks, from a test
  // script that sent `id` instead of `expectId`, read as failed purchases).
  if (!PLUGIN_ID_RE.test(expectId)) {
    return { ok: false, gate: "manifest", reason: "invalid plugin id", logPath: logPluginAttempt({ action: "install", source, expectId, ok: false, gate: "manifest", reason: "invalid plugin id", ms: Date.now() - startedAt }) };
  }
  const problem = downloadUrlProblem(url);
  if (problem) return fail("download", problem);
  if (managedHostProblem(readableEgress(deps.managedEgress ?? managedPolicyNow().config?.security?.egress), url)) {
    return fail("download", `your organization's network policy does not allow downloads from ${normalizeHost(url) ?? "this address"}`);
  }
  const d = await download(url, deps);
  if (!d.ok) return fail("download", d.reason);
  const r = await installPluginBytes(d.bytes, expectId, deps);
  if (!r.ok) return fail(r.gate, r.reason);
  logPluginAttempt({ action: "install", source, expectId, ok: true, id: r.id, version: r.version, signed: r.signed, keyId: r.keyId, ms: Date.now() - startedAt });
  return r;
}

// ── private install from a file (ADR-0505) ──────────────────────────────────────────────────────────

/** Store plugins on sale install only from their card: the store checks the license and, for Government,
 *  verified access. A coming-soon card's id stays open to a private build until it goes on sale. */
const STORE_IDS = new Set(PREMIUM_PLUGINS.filter((p) => p.sale === "buy" && p.available).map((p) => p.id));

/** Why the private path refuses this verified package, or null. Pure. The Premium/Free and Civilian/
 *  Government rules stay with the store: a private install is free and civilian, and never displaces a
 *  store install (the user removes that first). */
export function privatePluginProblem(m: PluginManifest, installed: InstalledPlugin | null): string | null {
  if (m.kind === "world") return "a Lucid Agent World installs from Import world file under Lucid Agent Worlds in the Plugins drawer";
  if (m.tier !== "free") return "a premium plugin installs only from the LUCID store, where its license is checked";
  if (m.section !== "civilian") return "a Government plugin installs only from the LUCID store, after government access is verified";
  if (STORE_IDS.has(m.id)) return `"${m.id}" is a LUCID store plugin; install it from its card`;
  if (installed?.source === "catalog") return `"${m.id}" is installed from the LUCID store; remove it before installing a private copy`;
  return null;
}

/** What the confirmation sheet shows before a private install. `sha256` names exactly these bytes, so the
 *  install can refuse a file that changed after the user reviewed it. `replaces` is the installed private
 *  version this would replace (null when none). */
export type PluginFileInspect =
  | {
    ok: true; id: string; name: string; version: string; publisher: string; kind: PluginManifest["kind"];
    permissions: string[]; hasMcp: boolean; signed: boolean; keyId?: string; sha256: string; replaces: string | null;
  }
  | { ok: false; gate: PluginGate; reason: string; logPath?: string };

function readPackageFile(path: string): { ok: true; bytes: Buffer } | { ok: false; reason: string } {
  if (!path || !isAbsolute(path)) return { ok: false, reason: "choose a .lplugin.zip file" };
  if (!/\.zip$/i.test(path)) return { ok: false, reason: "a plugin package is a .lplugin.zip file" };
  // One open file for the checks and the read, so the bytes read are the file that was checked.
  let fd: number;
  try { fd = openSync(path, "r"); } catch { return { ok: false, reason: "that file does not exist" }; }
  try {
    const st = fstatSync(fd);
    if (!st.isFile()) return { ok: false, reason: "that is not a file" };
    if (st.size > MAX_DOWNLOAD_BYTES) return { ok: false, reason: `package is ${st.size} bytes, over the ${MAX_DOWNLOAD_BYTES}-byte limit` };
    const bytes = readFileSync(fd);
    if (bytes.length > MAX_DOWNLOAD_BYTES) return { ok: false, reason: `package is over the ${MAX_DOWNLOAD_BYTES}-byte limit` };
    return { ok: true, bytes };
  } catch (e) {
    return { ok: false, reason: `could not read the file: ${(e as Error).message}` };
  } finally { closeSync(fd); }
}

/** Every gate that needs no disk write: zip, manifest, hashes, signature (when present), the private rules. */
function inspectPluginBytes(bytes: Buffer, deps: InstallDeps): PluginFileInspect {
  let entries: { name: string; data: Buffer }[];
  try { entries = readAllZipEntries(bytes, { maxTotalBytes: MAX_EXPANDED_BYTES }); }
  catch (e) { return { ok: false, gate: "manifest", reason: `not a valid .lplugin.zip: ${(e as Error).message}` }; }
  let id = "";
  try {
    const raw: unknown = JSON.parse(entries.find((e) => e.name === PLUGIN_MANIFEST)?.data.toString("utf8") ?? "");
    if (raw && typeof raw === "object" && "id" in raw && typeof raw.id === "string") id = raw.id;
  } catch { /* refused just below */ }
  if (!PLUGIN_ID_RE.test(id)) return { ok: false, gate: "manifest", reason: `the package has no valid ${PLUGIN_MANIFEST} id` };
  const check = verifyPluginEntries(entries, { expectId: id, trusted: deps.trusted ?? trustedPluginKeys() });
  if (!check.ok) return { ok: false, gate: check.gate, reason: check.reason };
  const m = check.manifest;
  const installed = readInstalled(id, deps.root ?? pluginsRoot());
  const problem = privatePluginProblem(m, installed);
  if (problem) return { ok: false, gate: "private", reason: problem };
  return {
    ok: true, id, name: m.name, version: m.version, publisher: m.publisher, kind: m.kind, permissions: [...(m.permissions ?? [])],
    hasMcp: !!m.mcp, signed: check.signed, keyId: check.keyId, sha256: sha256Bytes(bytes), replaces: installed?.manifest.version ?? null,
  };
}

function refusePrivate(deps: InstallDeps, path: string, startedAt: number, action: string, gate: PluginGate, reason: string): { ok: false; gate: PluginGate; reason: string; logPath: string } {
  (deps.record ?? recordBlock)({ tool: "plugin_install", severity: "high", findings: gate, reason: `private plugin file refused at the ${gate} gate: ${reason}` });
  return { ok: false, gate, reason, logPath: logPluginAttempt({ action, source: path, ok: false, gate, reason, ms: Date.now() - startedAt }) };
}

/** Step one of a private install: read the picked file and say what it is, installing nothing. */
export function inspectPluginFile(path: string, deps: InstallDeps = {}): PluginFileInspect {
  const startedAt = Date.now();
  const f = readPackageFile(path);
  if (!f.ok) return refusePrivate(deps, path, startedAt, "inspect-file", "private", f.reason);
  const r = inspectPluginBytes(f.bytes, deps);
  return r.ok ? r : refusePrivate(deps, path, startedAt, "inspect-file", r.gate, r.reason);
}

/** What the user confirmed on the sheet: the reviewed bytes, and (for an unsigned package) the warning.
 *  `offeredId` (ADR-0541): the file is an add-on this build offers, so it must carry exactly that id and be
 *  signed; `sha256` is then the index's, and `acceptUnsigned` is ignored. */
export interface PluginFileConfirm { sha256: string; acceptUnsigned: boolean; offeredId?: string }

/** Step two: install exactly the reviewed file, through every gate, recorded as a private install. */
export async function installPluginFile(path: string, confirm: PluginFileConfirm, deps: InstallDeps = {}): Promise<InstallResult> {
  const startedAt = Date.now();
  const offered = confirm.offeredId;
  const action = offered ? "install-offered" : "install-file";
  const fail = (gate: PluginGate, reason: string): InstallResult => refusePrivate(deps, path, startedAt, action, gate, reason);
  const f = readPackageFile(path);
  if (!f.ok) return fail("private", f.reason);
  if (!confirm.sha256 || sha256Bytes(f.bytes) !== confirm.sha256) {
    return fail("private", offered ? "the package does not match this build's add-on index" : "the file changed after you reviewed it; choose it again");
  }
  const seen = inspectPluginBytes(f.bytes, deps);
  if (!seen.ok) return fail(seen.gate, seen.reason);
  if (offered && seen.id !== offered) return fail("manifest", `the package is "${seen.id}", not the offered add-on "${offered}"`);
  if (offered && !seen.signed) return fail("signature", "an offered add-on must be signed by TECHLEAD 187 LLC; this package is not");
  if (!seen.signed && confirm.acceptUnsigned !== true) return fail("signature", "an unsigned package installs only after you accept the unsigned warning");
  const r = await installPluginBytes(f.bytes, seen.id, { ...deps, source: "private" });
  if (!r.ok) return fail(r.gate, r.reason);
  logPluginAttempt({ action, source: path, ok: true, id: r.id, version: r.version, signed: r.signed, keyId: r.keyId, ms: Date.now() - startedAt });
  return r;
}

/** ADR-0541: install an add-on this build offers, only when the user pressed Install. The package is the one
 *  `addons/index.json` names, pinned to the index sha256, through every private-install gate, and signed. */
export async function installOfferedPlugin(id: string, dir: string, deps: InstallDeps = {}): Promise<InstallResult> {
  const entry = readOfferedAddons(dir).find((a) => a.id === id);
  if (!entry) return refusePrivate(deps, join(dir, ADDONS_INDEX), Date.now(), "install-offered", "private", `"${id}" is not an add-on this build offers`);
  return installPluginFile(join(dir, entry.file), { sha256: entry.sha256, acceptUnsigned: false, offeredId: entry.id }, deps);
}

const TEXT_EXT = /\.(c?js|mjs|ts|tsx|jsx|json|html?|css|md|txt|py|svg|xml|ya?ml|toml|ini|cfg|sh|ps1|bat|cmd|map|csv|env|lock)$/i;

/** Text files the scanner reads: a known text extension, or an extension-less file (LICENSE, README)
 *  with no NUL byte. Binary payloads are covered by the hash and signature gates instead. */
export function isScannableText(name: string, data: Buffer): boolean {
  if (TEXT_EXT.test(name)) return true;
  const base = name.split("/").pop() ?? name;
  return !base.includes(".") && !data.subarray(0, 8192).includes(0);
}

async function scanPayload(payload: { name: string; data: Buffer }[], decide: (t: string) => Promise<GateDecision>): Promise<string | null> {
  for (const f of payload) {
    if (!isScannableText(f.name, f.data)) continue;
    const s = f.data.toString("utf8");
    for (let at = 0; at < s.length; at += SCAN_SLICE_CHARS) {
      let d: GateDecision;
      try { d = await decide(s.slice(at, at + SCAN_SLICE_CHARS)); }
      catch (e) { return `scanner unavailable: ${(e as Error).message}`; }
      if (d.block) return isScannerUnavailable(d.reason) ? `scanner unavailable: ${d.reason}` : `${f.name} flagged: ${d.reason}`;
    }
  }
  return null;
}

/** Install from package bytes (the download path and the tests share it). Does not log; the URL entry
 *  point owns the one log line per attempt. */
export async function installPluginBytes(bytes: Buffer, expectId: string, deps: InstallDeps = {}): Promise<InstallResult> {
  const v = verifyPackageBytes(bytes, expectId, deps);
  if (!v.ok) return v;
  return installVerified(bytes, v.entries, v.check, deps);
}

export type ZipEntry = { name: string; data: Buffer };
export type VerifiedPackage = Extract<PackageCheck, { ok: true }>;

/** The disk-free gates over package bytes: zip, manifest, hashes, signature. `expectId` null takes the id the
 *  manifest declares (a world imported from a file has no catalog id to match). Writes nothing; restore.ts uses it
 *  to check a world's kept package before adopting it as the backup. */
export function verifyPackageBytes(bytes: Buffer, expectId: string | null, deps: InstallDeps): { ok: true; entries: ZipEntry[]; check: VerifiedPackage } | { ok: false; gate: PluginGate; reason: string } {
  let entries: ZipEntry[];
  try { entries = readAllZipEntries(bytes, { maxTotalBytes: MAX_EXPANDED_BYTES }); }
  catch (e) { return { ok: false, gate: "manifest", reason: `not a valid .lplugin.zip: ${(e as Error).message}` }; }
  let id = expectId ?? "";
  if (expectId === null) {
    try {
      const raw: unknown = JSON.parse(entries.find((e) => e.name === PLUGIN_MANIFEST)?.data.toString("utf8") ?? "");
      if (raw && typeof raw === "object" && "id" in raw && typeof raw.id === "string") id = raw.id;
    } catch { /* refused just below */ }
    if (!PLUGIN_ID_RE.test(id)) return { ok: false, gate: "manifest", reason: `the package has no valid ${PLUGIN_MANIFEST} id` };
  }
  const check = verifyPluginEntries(entries, { expectId: id, trusted: deps.trusted ?? trustedPluginKeys() });
  if (!check.ok) return { ok: false, gate: check.gate, reason: check.reason };
  return { ok: true, entries, check };
}

/** Unpack a verified package, run the disk and scan gates, then switch the version in atomically. */
async function installVerified(bytes: Buffer, entries: ZipEntry[], check: VerifiedPackage, deps: InstallDeps): Promise<InstallResult> {
  if (check.manifest.kind !== "world") mustOwn("plugins"); // Agent Worlds stay in this engine (ADR-R010)
  const root = deps.root ?? pluginsRoot();
  const run = (): Promise<InstallResult> => unpackAndSwitch(bytes, entries, check, deps, root);
  if (owns("plugins")) return run();
  // Rust writes these folders too. The lock is held from the unpack on: its repair would remove the staging folder.
  try { return await withWriteLock(join(root, check.manifest.id), run); }
  catch (e) { return { ok: false, gate: "manifest", reason: `install failed: ${(e as Error).message}` }; }
}

async function unpackAndSwitch(bytes: Buffer, entries: ZipEntry[], check: VerifiedPackage, deps: InstallDeps, root: string): Promise<InstallResult> {
  const { manifest, payload } = check;
  const pluginDir = join(root, manifest.id);
  const staging = join(pluginDir, `.staging-${randomBytes(6).toString("hex")}`);
  const cleanup = (): void => { try { rmSync(staging, { recursive: true, force: true }); } catch { /* best effort */ } };
  try {
    mkdirSync(staging, { recursive: true });
    const base = resolve(staging) + sep;
    for (const f of payload) {
      const abs = resolve(staging, f.name);
      if (!abs.startsWith(base)) { cleanup(); return { ok: false, gate: "manifest", reason: `unsafe path in package: ${f.name}` }; }
      mkdirSync(dirname(abs), { recursive: true });
      writeFileSync(abs, f.data);
    }
    writeFileSync(join(staging, PLUGIN_MANIFEST), canonicalPluginBytes(manifest));
    const sig = entries.find((e) => e.name === PLUGIN_SIGNATURE);
    if (sig) writeFileSync(join(staging, PLUGIN_SIGNATURE), sig.data);
  } catch (e) { cleanup(); return { ok: false, gate: "manifest", reason: `could not unpack: ${(e as Error).message}` }; }

  if (manifest.kind === "daemon" && (deps.platform ?? process.platform) === "win32") {
    const probe = deps.authenticode ?? probeAuthenticode;
    for (const f of payload) {
      if (!needsAuthenticode(f.name)) continue;
      const v = probe(join(staging, f.name));
      if (!v.ok) { cleanup(); return { ok: false, gate: "authenticode", reason: `${f.name}: ${v.reason}` }; }
    }
  }

  const flagged = await scanPayload(payload, deps.decide ?? ((t: string) => scanAndDecide(kbScanner(), t, DEFAULT_POLICY)));
  if (flagged) { cleanup(); return { ok: false, gate: "scan", reason: flagged }; }

  // Every gate passed. Stop a running copy, then move the version in and flip the pointer atomically.
  try {
    await deps.beforeSwitch?.(manifest.id);
    const target = join(pluginDir, manifest.version);
    let displaced: string | null = null;
    if (!existsSync(staging)) throw new Error("the unpacked files were removed meanwhile; try again");
    if (existsSync(target)) { displaced = join(pluginDir, `.old-${randomBytes(6).toString("hex")}`); renameSync(target, displaced); }
    try { renameSync(staging, target); }
    catch (e) { if (displaced) renameSync(displaced, target); throw e; } // the version that was there stays
    // A world keeps its ORIGINAL signed package beside the version dir (never inside it, so the payload still
    // matches the signed file list): Export hands back exactly these bytes, which install on any machine.
    const kept = manifest.kind === "world" ? worldPackageName(manifest.id, manifest.version) : null;
    if (kept) {
      const tmpPkg = join(pluginDir, `.package-${randomBytes(4).toString("hex")}.zip`);
      writeFileSync(tmpPkg, bytes);
      renameSync(tmpPkg, join(pluginDir, kept));
    }
    const ptr: CurrentPointer = { id: manifest.id, version: manifest.version, installedAt: new Date().toISOString(), signed: check.signed, keyId: check.keyId, source: deps.source ?? "catalog" };
    const tmp = join(pluginDir, `.current-${randomBytes(4).toString("hex")}.json`);
    writeFileSync(tmp, JSON.stringify(ptr, null, 2));
    renameSync(tmp, join(pluginDir, "current.json"));
    if (manifest.kind !== "world") mkdirSync(pluginDataDir(manifest.id), { recursive: true }); // a world has no fs permission
    // Older versions and leftovers go (an older world's kept package too); the data dir is elsewhere and untouched.
    for (const n of readdirSync(pluginDir)) {
      if (n === manifest.version || n === "current.json" || n === kept) continue;
      try { rmSync(join(pluginDir, n), { recursive: true, force: true }); } catch { /* a locked file on Windows: retried on the next install */ }
    }
    if (displaced) try { rmSync(displaced, { recursive: true, force: true }); } catch { /* already handled above */ }
  } catch (e) {
    cleanup();
    return { ok: false, gate: "manifest", reason: `install failed: ${(e as Error).message}` };
  }
  // P-WORLDS.HEAL1: a store install or world import is recorded with a backup of its signed bytes. The install
  // already succeeded, so a ledger problem is logged, never turned into a failed install.
  if ((deps.source ?? "catalog") === "catalog") {
    try {
      const record = () => recordInstall(manifest, bytes, root);
      const entry = owns("plugins") ? record() : await withWriteLock(ledgerPath(root), record);
      if (entry.backupSkipped) logPluginAttempt({ action: "backup", id: manifest.id, version: manifest.version, ok: false, reason: entry.backupSkipped });
    } catch (e) {
      logPluginAttempt({ action: "ledger", id: manifest.id, version: manifest.version, ok: false, reason: `the install ledger could not be written: ${(e as Error).message}` });
    }
  }
  return { ok: true, id: manifest.id, version: manifest.version, signed: check.signed, keyId: check.keyId };
}

/** `uninstallPlugin`, the user's, while Rust writes these folders too: under the locks it takes. */
export async function uninstallBesideRust(id: string, keepData: boolean, root = pluginsRoot()): Promise<{ ok: true } | { ok: false; error: string }> {
  if (owns("plugins") || !PLUGIN_ID_RE.test(id)) return uninstallPlugin(id, keepData, root);
  try { return await withWriteLock(join(root, id), () => withWriteLock(ledgerPath(root), () => uninstallPlugin(id, keepData, root))); }
  catch (e) { return { ok: false, error: `uninstall failed: ${(e as Error).message}` }; }
}

/** Remove the installed package: the USER's uninstall (only the runtime's uninstall, behind the uninstall routes,
 *  calls this). The data dir stays unless `keepData` is false. P-WORLDS.HEAL1: the install-ledger record and the
 *  backup go FIRST (if that write fails nothing is removed, so the next start never restores an uninstall); a
 *  recorded item whose package is already gone is just forgotten. */
export function uninstallPlugin(id: string, keepData: boolean, root = pluginsRoot()): { ok: true } | { ok: false; error: string } {
  if (!PLUGIN_ID_RE.test(id)) return { ok: false, error: "invalid plugin id" };
  const dir = join(root, id);
  const recorded = readLedger(root).entries[id] !== undefined;
  if (!existsSync(dir) && !recorded) return { ok: false, error: "that plugin is not installed" };
  try { forgetInstall(id, root); }
  catch (e) { return { ok: false, error: `uninstall failed: the install ledger could not be written: ${(e as Error).message}` }; }
  try {
    rmSync(dir, { recursive: true, force: true });
    if (!keepData) rmSync(pluginDataDir(id), { recursive: true, force: true });
  } catch (e) { return { ok: false, error: `uninstall failed: ${(e as Error).message}` }; }
  logPluginAttempt({ action: "uninstall", id, keepData, ok: true });
  return { ok: true };
}

// ── Lucid Agent Worlds (ADR-0648) ────────────────────────────────────────────────────────────────────

export type WorldInstallResult =
  | { ok: true; world: InstalledWorldView }
  | { ok: false; gate: PluginGate; reason: string; logPath?: string };

/** Install a world from a package file the user imported (offline: exported on one machine, imported on another).
 *  Every gate of a store install runs (manifest, hashes, signature, scan), and on top the package must be kind
 *  "world" and SIGNED by the publisher key: an unsigned world is refused whatever its tier. This is the ONLY
 *  file path a world installs through (privatePluginProblem refuses worlds). Whether the user may USE the world is
 *  the Visualize host's entitlement check, not this gate. Logs one line per attempt. `expectId` (a restore from the
 *  install ledger's backup, P-WORLDS.HEAL1) also requires exactly that world id. */
export async function installWorldBytes(bytes: Buffer, filename: string, deps: InstallDeps = {}, expectId: string | null = null): Promise<WorldInstallResult> {
  const startedAt = Date.now();
  const source = `file:${(filename.split(/[\\/]/).pop() ?? "").slice(0, 200) || "(unnamed)"}`;
  const fail = (gate: PluginGate, reason: string): WorldInstallResult => {
    (deps.record ?? recordBlock)({ tool: "plugin_install", severity: "high", findings: gate, reason: `world file refused at the ${gate} gate: ${reason}` });
    return { ok: false, gate, reason, logPath: logPluginAttempt({ action: "install-world-file", source, ok: false, gate, reason, ms: Date.now() - startedAt }) };
  };
  if (!/\.zip$/i.test(filename)) return fail("manifest", "a world package is a .lplugin.zip file");
  if (bytes.length > MAX_DOWNLOAD_BYTES) return fail("manifest", `package is over the ${MAX_DOWNLOAD_BYTES}-byte limit`);
  if (expectId !== null && !PLUGIN_ID_RE.test(expectId)) return fail("manifest", "invalid plugin id");
  const v = verifyPackageBytes(bytes, expectId, deps);
  if (!v.ok) return fail(v.gate, v.reason);
  if (v.check.manifest.kind !== "world") return fail("manifest", "this package is not a Lucid Agent World");
  if (!v.check.signed) return fail("signature", "a world must be signed by TECHLEAD 187 LLC; this package is not");
  const r = await installVerified(bytes, v.entries, v.check, { ...deps, source: "catalog" });
  if (!r.ok) return fail(r.gate, r.reason);
  const world = listInstalledWorlds(deps.root ?? pluginsRoot()).find((w) => w.id === r.id);
  if (!world) return fail("manifest", "the world installed but could not be read back");
  logPluginAttempt({ action: "install-world-file", source, ok: true, id: r.id, version: r.version, signed: r.signed, keyId: r.keyId, ms: Date.now() - startedAt });
  return { ok: true, world };
}

/** The kept original package of an installed world, for Export. Refuses anything that is not an installed world. */
export function exportWorld(id: string, root = pluginsRoot()): { ok: true; bytes: Buffer; name: string } | { ok: false; error: string } {
  const p = readInstalled(id, root);
  if (!p || p.manifest.kind !== "world") return { ok: false, error: "that world is not installed" };
  const name = worldPackageName(p.manifest.id, p.manifest.version);
  try { return { ok: true, bytes: readFileSync(worldPackagePath(p.manifest.id, p.manifest.version, root)), name }; }
  catch { return { ok: false, error: "the installed world has no kept package; reinstall it to export" }; }
}
