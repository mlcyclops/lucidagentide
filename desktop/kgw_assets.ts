// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/kgw_assets.ts - the Knowledge World asset store (KG5 frames, KG7 music).
//
// Images and audio the user uploads, paints, or generates (ElevenLabs music) live under ~/.omp/kgw/assets
// as <id> files beside one assets.json index. The id is content-addressed (the first 24 hex characters of
// the bytes' sha256 plus the sniffed extension), so the same bytes stored twice are one asset.
//
// TYPED BY MAGIC BYTES ONLY. The name and any claimed type are ignored: png, jpeg, webp and gif for images;
// mp3 (ID3 or a frame sync), wav (RIFF/WAVE), ogg (OggS), flac (fLaC) and m4a/mp4 (ftyp) for audio.
// Anything else, svg and html included, is refused. readAsset sniffs the bytes AGAIN before serving them:
// the folder sits under ~/.omp, which the contained agent may write, so neither the index nor a file is
// trusted from one call to the next.
//
// CONFINED. Ids are validated by regex before any path join; nothing is written through a link or junction
// (the root must be a real folder, files land by temp + rename, which replaces a planted link rather than
// following it), and a file that is not a real file is never read.

import { createHash, randomBytes } from "node:crypto";
import { mustOwn } from "./engine_owners.ts";
import { closeSync, lstatSync, mkdirSync, openSync, readFileSync, unlinkSync, writeSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { writeAtomic } from "./atomic_file.ts";
import { sanitizeAttachName } from "./attachments.ts";
import { pathWithin } from "./path_guard.ts";

export type KgwAssetKind = "image" | "audio";
export type KgwAssetOrigin = "upload" | "painted" | "elevenlabs-music";

export interface KgwAsset {
  id: string;
  kind: KgwAssetKind;
  name: string;
  mime: string;
  bytes: number;
  createdAt: string;
  origin?: KgwAssetOrigin;
}

export type StoreAssetResult = { ok: true; asset: KgwAsset } | { ok: false; error: string };

export const KGW_ASSET_LIMITS = {
  imageBytes: 12 * 1024 * 1024,
  audioBytes: 60 * 1024 * 1024,
  totalBytes: 1.5 * 1024 * 1024 * 1024,
} as const;

const INDEX = "assets.json";
const EXTS = ["png", "jpg", "webp", "gif", "mp3", "wav", "ogg", "flac", "m4a"] as const;
type AssetExt = (typeof EXTS)[number];
const ID_RE = /^[a-f0-9]{24}\.(png|jpg|webp|gif|mp3|wav|ogg|flac|m4a)$/;
const ORIGINS: readonly KgwAssetOrigin[] = ["upload", "painted", "elevenlabs-music"];

/** The default store root, ~/.omp/kgw/assets. Every export takes `root` so tests can point elsewhere. */
export function kgwAssetRoot(): string {
  return join(homedir(), ".omp", "kgw", "assets");
}

/** PURE: true for a well-formed asset id (checked before any path join). */
export function isKgwAssetId(id: unknown): id is string {
  return typeof id === "string" && ID_RE.test(id);
}

const ascii = (b: Uint8Array, at: number, s: string): boolean => {
  if (b.length < at + s.length) return false;
  for (let i = 0; i < s.length; i++) if (b[at + i] !== s.charCodeAt(i)) return false;
  return true;
};

/** PURE: the asset type the bytes declare in their header, or null when it is not one we accept. */
export function sniffAsset(b: Uint8Array): { kind: KgwAssetKind; mime: string; ext: AssetExt } | null {
  if (b.length < 12) return null;
  if (b[0] === 0x89 && ascii(b, 1, "PNG\r\n\u001a\n")) return { kind: "image", mime: "image/png", ext: "png" };
  if (b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff) return { kind: "image", mime: "image/jpeg", ext: "jpg" };
  if (ascii(b, 0, "GIF87a") || ascii(b, 0, "GIF89a")) return { kind: "image", mime: "image/gif", ext: "gif" };
  if (ascii(b, 0, "RIFF") && ascii(b, 8, "WEBP")) return { kind: "image", mime: "image/webp", ext: "webp" };
  if (ascii(b, 0, "RIFF") && ascii(b, 8, "WAVE")) return { kind: "audio", mime: "audio/wav", ext: "wav" };
  if (ascii(b, 0, "OggS")) return { kind: "audio", mime: "audio/ogg", ext: "ogg" };
  if (ascii(b, 0, "fLaC")) return { kind: "audio", mime: "audio/flac", ext: "flac" };
  if (ascii(b, 4, "ftyp")) return { kind: "audio", mime: "audio/mp4", ext: "m4a" };
  if (ascii(b, 0, "ID3")) return { kind: "audio", mime: "audio/mpeg", ext: "mp3" };
  // A bare MPEG audio frame: 11 sync bits, a real version and layer, a usable bitrate and sample rate.
  const b1 = b[1]!, b2 = b[2]!;
  if (b[0] === 0xff && (b1 & 0xe0) === 0xe0 && ((b1 >> 3) & 3) !== 1 && ((b1 >> 1) & 3) !== 0 && (b2 >> 4) !== 0xf && ((b2 >> 2) & 3) !== 3)
    return { kind: "audio", mime: "audio/mpeg", ext: "mp3" };
  return null;
}

/** True when `p` is a real directory (never a link or junction a writer could have planted). */
function realDir(p: string): boolean {
  try { return lstatSync(p).isDirectory(); } catch { return false; }
}
function realFile(p: string): boolean {
  try { return lstatSync(p).isFile(); } catch { return false; }
}

/** One index entry, validated field by field (the index is writable by the agent). */
function validEntry(v: unknown): KgwAsset | null {
  if (!v || typeof v !== "object") return null;
  const r = v as Record<string, unknown>;
  const { id, kind, name, mime, bytes, createdAt, origin } = r;
  const k: KgwAssetKind | null = kind === "image" ? "image" : kind === "audio" ? "audio" : null;
  if (!isKgwAssetId(id) || !k) return null;
  if (typeof name !== "string" || typeof mime !== "string" || typeof createdAt !== "string") return null;
  if (typeof bytes !== "number" || !Number.isFinite(bytes) || bytes < 0) return null;
  const o = ORIGINS.find((x) => x === origin);
  return { id, kind: k, name: name.slice(0, 120), mime, bytes, createdAt, ...(o ? { origin: o } : {}) };
}

function readIndex(root: string): KgwAsset[] {
  const p = join(root, INDEX);
  if (!realFile(p)) return [];
  let raw: unknown;
  try { raw = JSON.parse(readFileSync(p, "utf8")); } catch { return []; }
  const list = raw && typeof raw === "object" && "assets" in raw ? raw.assets : null;
  if (!Array.isArray(list)) return [];
  const out: KgwAsset[] = [];
  for (const v of list) { const a = validEntry(v); if (a && !out.some((x) => x.id === a.id)) out.push(a); }
  return out;
}

function writeIndex(root: string, assets: KgwAsset[]): void {
  writeAtomic(join(root, INDEX), JSON.stringify({ assets }, null, 1));
}

const mb = (n: number): string => `${Math.round(n / (1024 * 1024))} MB`;

/** Store one image or audio file. Refuses a type that is not sniffed from the bytes, a kind mismatch, a file
 *  over its kind's cap, and a store that would grow past the total cap. Storing bytes already present
 *  returns the existing asset. */
export function storeAsset(
  input: { kind: KgwAssetKind; name: string; data: Uint8Array; origin?: KgwAssetOrigin },
  root: string = kgwAssetRoot(),
  now: () => number = Date.now,
): StoreAssetResult {
  const data = input.data;
  const sniff = sniffAsset(data);
  if (!sniff) return { ok: false, error: input.kind === "image" ? "Only PNG, JPEG, WebP or GIF images can be added." : "Only MP3, WAV, OGG, FLAC or M4A audio can be added." };
  if (sniff.kind !== input.kind) return { ok: false, error: `That file is ${sniff.kind === "image" ? "an image" : "audio"}, not ${input.kind === "image" ? "an image" : "audio"}.` };
  const cap = sniff.kind === "image" ? KGW_ASSET_LIMITS.imageBytes : KGW_ASSET_LIMITS.audioBytes;
  if (data.byteLength > cap) return { ok: false, error: `That ${sniff.kind} is ${mb(data.byteLength)}, over the ${mb(cap)} limit.` };

  const id = `${createHash("sha256").update(data).digest("hex").slice(0, 24)}.${sniff.ext}`;
  if (!isKgwAssetId(id)) return { ok: false, error: "The asset id was malformed." };
  const file = pathWithin(root, id);
  if (!file) return { ok: false, error: "The asset folder is out of bounds." };

  try {
    mustOwn("knowledge");
    mkdirSync(root, { recursive: true });
  } catch (e) {
    return { ok: false, error: `The asset could not be stored: ${e instanceof Error ? e.message : String(e)}`.slice(0, 400) };
  }
  if (!realDir(root)) return { ok: false, error: "The asset folder is a link, so nothing was written to it." };

  const index = readIndex(root);
  const existing = index.find((a) => a.id === id);
  if (existing && realFile(file)) return { ok: true, asset: existing };
  const used = index.reduce((n, a) => n + (a.id === id ? 0 : a.bytes), 0);
  if (used + data.byteLength > KGW_ASSET_LIMITS.totalBytes)
    return { ok: false, error: `The Knowledge World asset store is full (${mb(KGW_ASSET_LIMITS.totalBytes)}). Remove some images or music first.` };

  const name = sanitizeAttachName(input.name) ?? `${sniff.kind}.${sniff.ext}`;
  const origin = ORIGINS.find((x) => x === input.origin);
  const asset: KgwAsset = { id, kind: sniff.kind, name, mime: sniff.mime, bytes: data.byteLength, createdAt: new Date(now()).toISOString(), ...(origin ? { origin } : {}) };
  try {
    writeAtomic(file, data); // temp + rename: a planted link at `file` is replaced, never written through
    writeIndex(root, [...index.filter((a) => a.id !== id), asset]);
  } catch (e) {
    return { ok: false, error: `The asset could not be stored: ${e instanceof Error ? e.message : String(e)}`.slice(0, 400) };
  }
  return { ok: true, asset };
}

/** The stored assets (optionally one kind), newest first. Entries whose file is gone are left out. */
export function listAssets(kind?: KgwAssetKind, root: string = kgwAssetRoot()): KgwAsset[] {
  if (!realDir(root)) return [];
  return readIndex(root)
    .filter((a) => (!kind || a.kind === kind) && realFile(join(root, a.id)))
    .sort((a, b) => (a.createdAt < b.createdAt ? 1 : a.createdAt > b.createdAt ? -1 : 0));
}

/** The bytes and mime of one asset, or null when the id is malformed or unknown, the file is not a real file,
 *  or its bytes no longer sniff as the type its id names. The mime comes from the bytes, never the index. */
export function readAsset(id: string, root: string = kgwAssetRoot()): { data: Uint8Array; mime: string } | null {
  if (!isKgwAssetId(id) || !realDir(root)) return null;
  const file = pathWithin(root, id);
  if (!file || !realFile(file)) return null;
  let data: Uint8Array;
  try { data = readFileSync(file); } catch { return null; }
  const sniff = sniffAsset(data);
  if (!sniff || !id.endsWith(`.${sniff.ext}`)) return null;
  return { data, mime: sniff.mime };
}

// ── KG8: a chat export uploaded from the browser build ─────────────────────────────────────────────
// The batch ingest takes a PATH, and a browser has none to give, so the upload lands under
// ~/.omp/kgw/imports/<random>.<ext> first. Only .zip or .json, at most 120 MB (under the engine's one request limit,
// so no route needs a larger one; the desktop app hands the engine the file's path and uploads nothing), streamed to
// disk (never held whole in memory), the file created exclusively so nothing pre-planted at the name is written
// through, and the first bytes checked against the extension (a zip opens with PK, JSON with { or [).

export const KGW_CHAT_FILE_MAX_BYTES = 120 * 1024 * 1024;

/** The default upload root, ~/.omp/kgw/imports. */
export function kgwImportsRoot(): string {
  return join(homedir(), ".omp", "kgw", "imports");
}

/** Stream one uploaded chat export to `<root>/<random>.<zip|json>`. A refusal deletes the partial file. */
export async function saveChatUpload(
  body: ReadableStream<Uint8Array> | null,
  filename: string,
  root: string = kgwImportsRoot(),
  max: number = KGW_CHAT_FILE_MAX_BYTES,
): Promise<{ ok: true; path: string } | { ok: false; error: string }> {
  mustOwn("knowledge");
  const ext = /\.zip$/i.test(filename) ? "zip" : /\.json$/i.test(filename) ? "json" : "";
  if (!ext) return { ok: false, error: "Choose the export .zip (or the .json inside it)." };
  if (!body) return { ok: false, error: "The upload was empty." };
  const file = pathWithin(root, `${randomBytes(12).toString("hex")}.${ext}`);
  if (!file) return { ok: false, error: "The imports folder is out of bounds." };
  try { mkdirSync(root, { recursive: true }); } catch { return { ok: false, error: "The imports folder could not be created." }; }
  if (!realDir(root)) return { ok: false, error: "The imports folder is a link, so nothing was written to it." };

  let fd: number;
  try { fd = openSync(file, "wx", 0o600); } catch { return { ok: false, error: "The upload could not be saved." }; }
  const refuse = (error: string): { ok: false; error: string } => {
    try { unlinkSync(file); } catch { /* already gone */ }
    return { ok: false, error };
  };
  const reader = body.getReader();
  let total = 0;
  let head = "";
  let failure = "";
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      total += value.byteLength;
      if (total > max) { failure = `That export is over the ${mb(max)} limit.`; break; }
      if (head.length < 16) head += new TextDecoder().decode(value.subarray(0, 16 - head.length));
      for (let off = 0; off < value.byteLength;) off += writeSync(fd, value, off);
    }
  } catch {
    failure = "The upload could not be read.";
  } finally {
    closeSync(fd);
  }
  if (failure) { reader.cancel().catch(() => {}); return refuse(failure); }
  if (!total) return refuse("The upload was empty.");
  const lead = head.replace(/^\ufeff/, "").trimStart();
  if (ext === "zip" ? !head.startsWith("PK") : !(lead.startsWith("{") || lead.startsWith("["))) return refuse(`That file is not a ${ext === "zip" ? ".zip" : "JSON"} export.`);
  return { ok: true, path: file };
}

/** Delete one asset (its file and its index entry). False when the id is malformed or unknown. */
export function removeAsset(id: string, root: string = kgwAssetRoot()): boolean {
  mustOwn("knowledge");
  if (!isKgwAssetId(id) || !realDir(root)) return false;
  const file = pathWithin(root, id);
  if (!file) return false;
  const index = readIndex(root);
  const had = index.some((a) => a.id === id);
  let removedFile = false;
  try { lstatSync(file); unlinkSync(file); removedFile = true; } catch { /* absent; unlink never follows a link */ }
  if (had) {
    try { writeIndex(root, index.filter((a) => a.id !== id)); } catch { return removedFile; }
  }
  return had || removedFile;
}
