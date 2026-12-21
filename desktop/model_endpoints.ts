// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_endpoints.ts - the lucid-model-endpoint v1 reader (the Private AI Platform's LLM handoff).
//
// The platform's "Send to LUCID" writes <home>/.omp/model_endpoints/<id>.json: a served model's base URL,
// its models with the context window the SERVER declared (`max_model_len`), the auth kind and the vault
// NAME its key lives under. This module is the LUCID-side parser for that document, the bounded per-file
// fail-soft mailbox scan, and the engine's plan for Add; the Settings > Local Providers card lists the
// result. The mailbox is UNTRUSTED: any process that can write ~/.omp, a contained agent included, can
// put a file there. So:
//   - unknown kind/version is rejected, never guessed at, and a file must be named after its id;
//   - NO SECRETS ride the file. The only credential-shaped key allowed is `auth.credentialName`, and its
//     value must be an environment-variable shaped vault NAME; any other credential-like key, or a base
//     URL with userinfo, rejects the whole document. A keyed kind with no vault name is refused too;
//   - a keyed endpoint off this machine (anything but localhost, ::1 and 127.0.0.0/8) must be https;
//   - every string from the file shown in the UI (fields, reasons, file names) is control-character free
//     and length capped;
//   - the scan lists at most MAX_MODEL_ENDPOINT_DIR_ENTRIES directory entries and reads at most
//     MAX_MODEL_ENDPOINT_FILES regular files of at most MAX_MODEL_ENDPOINT_BYTES, through async fs. It
//     refuses a mailbox that is itself a link or junction and never opens a file that lstat reports as a
//     link (a swap between the directory lstat and its open is not caught);
//   - nothing in the file is trusted to say where a key may go or what the CUI lockdown allows. Add of a
//     keyed endpoint ALWAYS needs the user's confirm naming the host and the vault entry; an open one
//     needs it when the host is not loopback, private or link-local. The confirm binds both the origin and
//     the vault entry, so a file rewritten after the row was drawn asks again; the engine enforces it. The
//     enclave attestation is never taken from the file, and a public host is always the external zone.
// The directory read is injected, so the scan is unit-testable without touching $HOME.

import { constants as fsc } from "node:fs";
import { lstat, open, opendir } from "node:fs/promises";
import { baseUrlOrigin, newLocalProviderId, sanitizeModelCompat, slugify, vaultBindingReasons, type LocalAuthKind, type LocalModelCompat, type LocalModelDef, type LocalProviderDef } from "./local_providers.ts";
import { isIpv4, matchIp } from "./network_whitelist.ts";
import { enrichModelFromCatalog } from "./renderer/local_presets.ts";

export interface ModelEndpointModel {
  id: string;
  name?: string;
  /** Tokens, as the serving engine declared them. Absent when the server declared nothing. */
  contextWindow?: number;
  reasoning?: boolean;
  supportsTools?: boolean;
  compat?: LocalModelCompat;
}

export interface ModelEndpointAuth {
  kind: "none" | "bearer" | "apikey";
  /** Vault NAME holding the key. Never a value. Always set for a keyed kind. */
  credentialName?: string;
  /** Header for "apikey". Absent means Authorization. */
  headerName?: string;
}

export interface ModelEndpointTransport {
  kind: "direct" | "ssh-forward" | "https-proxy";
  /** Tunnel recipe. Informational only: LUCID shows it, it NEVER executes it. */
  command?: string;
  note?: string;
}

export interface ModelEndpointConfig {
  kind: "lucid-model-endpoint";
  version: 1;
  /** Stable slug, the handoff filename stem. */
  id: string;
  label: string;
  engine: "vllm" | "llama.cpp" | "unknown";
  /** OpenAI-compatible base, ending at /v1. */
  baseUrl: string;
  zone: "internal" | "external";
  auth: ModelEndpointAuth;
  models: ModelEndpointModel[];
  transport?: ModelEndpointTransport;
  exportedAt?: number;
  /** Which tool wrote the file (e.g. "dgx-loader 1.4.0"). Shown, never trusted. */
  source?: string;
}

export type ModelEndpointParse = { ok: true; config: ModelEndpointConfig } | { ok: false; reason: string };

export interface ModelEndpointScan {
  endpoints: ModelEndpointConfig[];
  rejects: { file: string; reason: string }[];
  /** `.json` files past MAX_MODEL_ENDPOINT_FILES that were not read at all. */
  overflow: number;
}

/** Where a base URL's host sits. Only IP literals and the exact name `localhost` count as local (no
 *  `*.localhost`, no other name): DNS is not evidence. */
export type EndpointHostClass = "loopback" | "private" | "link-local" | "public";

/** What Add would do for one listed endpoint, as the engine decided it (GET /api/model-endpoints). */
export interface ModelEndpointReview {
  id: string;
  /** `scheme://host[:port]`: what a confirm must name. */
  origin: string;
  /** `host[:port]`, as the row shows it. */
  host: string;
  hostClass: EndpointHostClass;
  /** The vault entry Add would send there ("" for none): what a confirm must name next to `origin`. */
  vaultRef: string;
  /** Why Add needs the user to confirm this host and vault entry. Empty: Add needs no confirm. */
  confirm: string[];
  /** "add" a new provider; "update" the provider this endpoint already became (same omp provider id, a
   *  changed base URL, key or model list); "added": it is already there and Add does nothing. */
  action: "add" | "update" | "added";
  /** The saved provider it matches, for "update" and "added". */
  provider?: { id: string; name: string };
}

/** The GET /api/model-endpoints answer: the scan plus the engine's review of each endpoint. */
export interface ModelEndpointListing extends ModelEndpointScan {
  reviews: ModelEndpointReview[];
}

/** Hyphen-separated runs only (no `--`, no leading or trailing hyphen), so two ids never slugify to one
 *  omp provider id (`alex-dgx` and `alex--dgx` would both become `alex_dgx`). */
const SLUG_RE = /^[a-z0-9]+(?:-[a-z0-9]+)*$/;
const MAX_ID_LEN = 64;
/** The platform's vault-name rule (CREDENTIAL_NAME_RE there), and a valid cred_vault ref here. */
const CREDENTIAL_NAME_RE = /^[A-Z][A-Z0-9_]{2,63}$/;
const HEADER_NAME_RE = /^[A-Za-z0-9-]{1,64}$/;
/** Credential-like key names, matched on the key with case and separators removed (`x-api-key`,
 *  `API_KEY`, `Authorization`, `clientSecret`). `auth.credentialName` is the one exemption. */
const SECRET_KEY_RE = /secret|passw(?:or)?d|passphrase|apikey|accesskey|privatekey|bearer|credential|authorization|cookie/;
/** Credential-like WORDS: matched per word, so `accessToken` and `x-auth-token` hit but `maxTokens` does not. */
const SECRET_WORDS: readonly string[] = ["token", "private"];
const ALLOWED_SECRET_PATH = "auth.credentialName";
const MAX_MODELS = 100;
const MAX_MODEL_ID_LEN = 200;
/** Same ceiling as discovery's `positiveInt`, so a file and a /models answer agree on what is plausible. */
const MAX_CONTEXT_WINDOW = 100_000_000;
/** A handoff document is a few KB; anything this large is not one. */
export const MAX_MODEL_ENDPOINT_BYTES = 256_000;
/** Files read per scan. A real mailbox holds a handful; the rest are counted, not read. */
export const MAX_MODEL_ENDPOINT_FILES = 64;
/** Directory entries listed per scan (any kind of entry): a mailbox stuffed with names is not walked to the end. */
export const MAX_MODEL_ENDPOINT_DIR_ENTRIES = 1024;
/** Longest base URL accepted, as written in the file and as stored after normalizing. */
export const MAX_BASE_URL_LEN = 2048;
/** Longest reason or file name the card shows for a skipped file. */
export const MAX_REJECT_TEXT = 160;
/** Longest piece of file content echoed inside a reason. */
const MAX_ECHO = 60;
const PRIVATE_V4: readonly string[] = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"];
const LINK_LOCAL_V4 = "169.254.0.0/16";
const LOOPBACK_V4 = "127.0.0.0/8";

/** Display-safe text: every \p{C} character (controls, format characters including bidi overrides and
 *  zero-width ones, unpaired surrogates) removed, then at most `max` code points, never splitting a pair. */
export function displayText(v: string, max: number): string {
  const s = v.replace(/\p{C}/gu, "");
  if (s.length <= max) return s;
  // max code points never span more than 2*max code units, so only that prefix is split into code points.
  return Array.from(s.slice(0, max * 2)).slice(0, max).join("");
}

/** A field value: trimmed, refused (undefined) when it carries any \p{C} character, capped at `max` code points. */
function str(v: unknown, max: number): string | undefined {
  if (typeof v !== "string") return undefined;
  const s = v.trim();
  return s && !/\p{C}/u.test(s) ? displayText(s, max) : undefined;
}

/** File content quoted inside a reason. */
const echo = (v: unknown): string => displayText(String(v), MAX_ECHO);

/** Every key path at every depth (arrays descended without adding a segment). */
function collectKeyPaths(value: unknown, prefix: string, out: string[]): string[] {
  if (Array.isArray(value)) { for (const v of value) collectKeyPaths(v, prefix, out); return out; }
  if (value && typeof value === "object") {
    for (const [k, v] of Object.entries(value)) {
      const path = prefix ? `${prefix}.${k}` : k;
      out.push(path);
      collectKeyPaths(v, path, out);
    }
  }
  return out;
}

/** Whether a JSON key names a credential. */
export function credentialLikeKey(key: string): boolean {
  if (SECRET_KEY_RE.test(key.toLowerCase().replace(/[^a-z0-9]/g, ""))) return true;
  const words = key.replace(/([a-z0-9])([A-Z])/g, "$1 $2").replace(/([A-Z]+)([A-Z][a-z])/g, "$1 $2").toLowerCase().split(/[^a-z0-9]+/);
  return words.some((w) => SECRET_WORDS.includes(w));
}

/** Loopback (exactly `localhost`, `::1` or 127.0.0.0/8), RFC 1918 private, link-local, or anything else.
 *  IPv6 unique-local (fc00::/7) counts as private. Deliberately narrower than lockdown_route's
 *  isLoopbackHost: `x.localhost` is a NAME here, and a name is public. */
export function endpointHostClass(hostname: string): EndpointHostClass {
  const h = hostname.toLowerCase().replace(/^\[|\]$/g, "");
  if (h === "localhost" || h === "::1") return "loopback";
  if (isIpv4(h)) {
    if (matchIp(LOOPBACK_V4, h)) return "loopback";
    if (PRIVATE_V4.some((c) => matchIp(c, h))) return "private";
    return matchIp(LINK_LOCAL_V4, h) ? "link-local" : "public";
  }
  // URL.hostname spells IPv6 in canonical lowercase, so the first group of fc00::/7 and fe80::/10 has 4 digits.
  if (/^f[cd][0-9a-f]{2}:/.test(h)) return "private";
  if (/^fe[89ab][0-9a-f]:/.test(h)) return "link-local";
  return "public";
}

function parseModel(raw: unknown): ModelEndpointModel | null {
  if (!raw || typeof raw !== "object") return null;
  const e = raw as Record<string, unknown>;
  const id = typeof e.id === "string" ? e.id.trim() : "";
  // A comma would split one id into two in the add form; \p{C} also catches zero-width and bidi characters.
  if (!id || id.length > MAX_MODEL_ID_LEN || /[\p{C},]/u.test(id)) return null;
  const m: ModelEndpointModel = { id };
  const name = str(e.name, 120);
  if (name) m.name = name;
  const ctx = e.contextWindow;
  if (typeof ctx === "number" && Number.isInteger(ctx) && ctx > 0 && ctx <= MAX_CONTEXT_WINDOW) m.contextWindow = ctx;
  if (typeof e.reasoning === "boolean") m.reasoning = e.reasoning;
  if (typeof e.supportsTools === "boolean") m.supportsTools = e.supportsTools;
  const compat = sanitizeModelCompat(e.compat as LocalModelCompat | undefined);
  if (compat) m.compat = compat;
  return m;
}

/** Validate an untrusted parsed-JSON payload into a ModelEndpointConfig. Fail-closed and specific: every
 *  rejection names what is wrong (file content in it is display-safe and capped). */
export function parseModelEndpointConfig(raw: unknown): ModelEndpointParse {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { ok: false, reason: "not a JSON object" };
  for (const path of collectKeyPaths(raw, "", [])) {
    const key = path.slice(path.lastIndexOf(".") + 1);
    if (path !== ALLOWED_SECRET_PATH && credentialLikeKey(key)) {
      return { ok: false, reason: `refusing a config carrying a credential-like field ("${echo(path)}"): secrets never travel in endpoint exports` };
    }
  }
  const r = raw as Record<string, unknown>;
  if (r.kind !== "lucid-model-endpoint") return { ok: false, reason: "not a lucid-model-endpoint file" };
  if (r.version !== 1) return { ok: false, reason: `unsupported version (${r.version === undefined ? "missing" : echo(r.version)}): this LUCID understands version 1` };
  if (typeof r.id !== "string" || r.id.length > MAX_ID_LEN || !SLUG_RE.test(r.id)) return { ok: false, reason: "id must be a 1-64 char lowercase slug (a-z and 0-9 runs joined by single hyphens)" };
  const label = str(r.label, 80);
  if (!label) return { ok: false, reason: "label must be a non-empty string without control characters" };
  if (r.api !== undefined && r.api !== "openai-completions") return { ok: false, reason: `unsupported api (${echo(r.api)}): this LUCID speaks openai-completions` };
  if (typeof r.baseUrl !== "string") return { ok: false, reason: "baseUrl is required" };
  if (r.baseUrl.length > MAX_BASE_URL_LEN) return { ok: false, reason: `baseUrl is longer than ${MAX_BASE_URL_LEN} characters` };
  let url: URL;
  try { url = new URL(r.baseUrl.trim()); } catch { return { ok: false, reason: `baseUrl does not parse (${echo(r.baseUrl)})` }; }
  if (url.protocol !== "http:" && url.protocol !== "https:") return { ok: false, reason: `baseUrl must be http(s), got ${echo(url.protocol)}` };
  if (url.username || url.password) return { ok: false, reason: "baseUrl must not embed credentials: secrets never travel in endpoint exports" };
  // What is stored is the normalized form (percent-encoding and punycode can make it longer than the raw text).
  const baseUrl = `${url.origin}${url.pathname.replace(/\/+$/, "")}`;
  if (baseUrl.length > MAX_BASE_URL_LEN) return { ok: false, reason: `baseUrl is longer than ${MAX_BASE_URL_LEN} characters once normalized` };
  const hostClass = endpointHostClass(url.hostname);
  if (r.zone !== undefined && r.zone !== "internal" && r.zone !== "external") return { ok: false, reason: 'zone must be "internal" or "external"' };
  // A public host is the external zone whatever the file says, so its provider is never offered the enclave tick.
  const zone: ModelEndpointConfig["zone"] = hostClass === "public" || r.zone === "external" ? "external" : "internal";

  const a = r.auth;
  if (!a || typeof a !== "object" || Array.isArray(a)) return { ok: false, reason: "auth is required" };
  const ar = a as Record<string, unknown>;
  const authKind = ar.kind === "none" ? "none" : ar.kind === "bearer" ? "bearer" : ar.kind === "apikey" ? "apikey" : null;
  if (!authKind) return { ok: false, reason: `unsupported auth kind (${echo(ar.kind)})` };
  const credentialName = ar.credentialName;
  if (credentialName !== undefined && (typeof credentialName !== "string" || !CREDENTIAL_NAME_RE.test(credentialName))) {
    return { ok: false, reason: "auth.credentialName is not a vault name (expected an environment-variable shaped NAME, never the key itself)" };
  }
  let auth: ModelEndpointAuth = { kind: "none" };
  if (authKind !== "none") {
    // Saved as open, a keyed endpoint would only ever answer 401: refuse it and say which name is missing.
    if (typeof credentialName !== "string") return { ok: false, reason: `auth.kind is ${authKind} but auth.credentialName is missing: name the vault entry that holds the key` };
    if (url.protocol === "http:" && hostClass !== "loopback") return { ok: false, reason: "a keyed endpoint off this machine must use https: the key would cross the network in clear text" };
    auth = { kind: authKind, credentialName };
    const headerName = ar.headerName;
    if (authKind === "apikey" && headerName !== undefined) {
      if (typeof headerName !== "string" || !HEADER_NAME_RE.test(headerName)) return { ok: false, reason: "auth.headerName must be an HTTP header name" };
      auth.headerName = headerName;
    }
  }

  if (!Array.isArray(r.models) || r.models.length === 0) return { ok: false, reason: "models must list at least one model" };
  const models: ModelEndpointModel[] = [];
  const seen = new Set<string>(); // dynamic membership over a runtime list
  for (const m of r.models.slice(0, MAX_MODELS)) {
    const parsed = parseModel(m);
    if (!parsed) return { ok: false, reason: "every model needs a usable id (non-empty, at most 200 chars, no commas or control characters)" };
    if (seen.has(parsed.id)) continue;
    seen.add(parsed.id);
    models.push(parsed);
  }

  let transport: ModelEndpointTransport | undefined;
  if (r.transport && typeof r.transport === "object" && !Array.isArray(r.transport)) {
    const t = r.transport as Record<string, unknown>;
    const kind = t.kind === "ssh-forward" ? "ssh-forward" : t.kind === "https-proxy" ? "https-proxy" : "direct";
    const command = str(t.command, 500);
    const note = str(t.note, 300);
    transport = { kind, ...(command ? { command } : {}), ...(note ? { note } : {}) };
  }
  const engine = r.engine === "vllm" ? "vllm" : r.engine === "llama.cpp" ? "llama.cpp" : "unknown";
  const exportedAt = typeof r.exportedAt === "number" && Number.isFinite(r.exportedAt) ? r.exportedAt : undefined;
  const source = str(r.source, 80);
  return {
    ok: true,
    config: {
      kind: "lucid-model-endpoint",
      version: 1,
      id: r.id,
      label,
      engine,
      baseUrl,
      zone,
      auth,
      models,
      ...(transport ? { transport } : {}),
      ...(exportedAt !== undefined ? { exportedAt } : {}),
      ...(source ? { source } : {}),
    },
  };
}

export interface ModelEndpointIo {
  /** At most `max` entry names in directory order; `more` is true when entries were left unlisted. Rejects
   *  when the directory does not exist yet. */
  list(dir: string, max: number): Promise<{ names: string[]; more: boolean }>;
  /** Never follows a link: a symlink or junction reports as a link, not as its target. */
  lstat(path: string): Promise<{ isFile(): boolean; isDirectory(): boolean; size: number }>;
  /** The text of a regular file of at most `max` bytes, else null. Checks again on the open handle, so
   *  a file swapped for a link, a FIFO or a bigger file after lstat is still refused. */
  readBounded(path: string, max: number): Promise<string | null>;
}

/** The real mailbox, through async fs. The listing reads the directory one entry at a time and stops at
 *  `max`, so a mailbox with a huge number of names costs at most `max` entries. */
export const modelEndpointFsIo: ModelEndpointIo = {
  async list(dir, max) {
    const d = await opendir(dir);
    const names: string[] = [];
    try {
      for (;;) {
        const e = await d.read();
        if (!e) return { names, more: false };
        if (names.length === max) return { names, more: true };
        names.push(e.name);
      }
    } finally { await d.close(); }
  },
  lstat: (path) => lstat(path),
  async readBounded(path, max) {
    // O_NOFOLLOW and O_NONBLOCK exist on POSIX only (0 elsewhere): a FIFO swapped in must not block the open.
    const fh = await open(path, fsc.O_RDONLY | (fsc.O_NOFOLLOW ?? 0) | (fsc.O_NONBLOCK ?? 0));
    try {
      const st = await fh.stat();
      if (!st.isFile() || st.size > max) return null;
      const buf = Buffer.alloc(st.size + 1); // one spare byte detects a file that grew since fstat
      const { bytesRead } = await fh.read(buf, 0, buf.length, 0);
      return bytesRead > st.size ? null : buf.toString("utf8", 0, bytesRead);
    } finally { await fh.close(); }
  },
};

/** The name a mailbox-level problem is reported under. */
const MAILBOX_NAME = "model_endpoints";

/** Read the mailbox's `<id>.json` files. Bounded: the mailbox itself must be a real directory (a link or
 *  junction there is refused, not followed), at most MAX_MODEL_ENDPOINT_DIR_ENTRIES entries are listed,
 *  and at most MAX_MODEL_ENDPOINT_FILES files are read (the other listed `.json` files are counted in
 *  `overflow`), regular files only, size checked before any read. Per-file fail-soft: a bad file is
 *  reported by (display-safe) name with its reason and skipped, never fatal. A file whose name is not its
 *  id is refused, so one file cannot stand in for another endpoint. */
export async function scanModelEndpointDir(io: ModelEndpointIo, dir: string): Promise<ModelEndpointScan> {
  const scan: ModelEndpointScan = { endpoints: [], rejects: [], overflow: 0 };
  let listed: { names: string[]; more: boolean };
  try {
    const st = await io.lstat(dir);
    if (!st.isDirectory()) {
      scan.rejects.push({ file: MAILBOX_NAME, reason: "the mailbox is not a plain folder (a link or junction is never followed)" });
      return scan;
    }
    listed = await io.list(dir, MAX_MODEL_ENDPOINT_DIR_ENTRIES);
  } catch { return scan; } // no mailbox yet
  if (listed.more) scan.rejects.push({ file: MAILBOX_NAME, reason: `the mailbox holds more than ${MAX_MODEL_ENDPOINT_DIR_ENTRIES} entries; only the first ${MAX_MODEL_ENDPOINT_DIR_ENTRIES} were listed` });
  let files = listed.names.filter((f) => f.endsWith(".json")).sort();
  if (files.length > MAX_MODEL_ENDPOINT_FILES) {
    scan.overflow = files.length - MAX_MODEL_ENDPOINT_FILES;
    files = files.slice(0, MAX_MODEL_ENDPOINT_FILES);
  }
  for (const name of files) {
    const reject = (reason: string): void => { scan.rejects.push({ file: displayText(name, MAX_REJECT_TEXT), reason: displayText(reason, MAX_REJECT_TEXT) }); };
    const path = `${dir}/${name}`;
    let text: string | null;
    try {
      const st = await io.lstat(path);
      if (!st.isFile()) { reject("not a regular file (a link, folder or device is never read)"); continue; }
      if (st.size > MAX_MODEL_ENDPOINT_BYTES) { reject("too large to be an endpoint file"); continue; }
      text = await io.readBounded(path, MAX_MODEL_ENDPOINT_BYTES);
    } catch { reject("unreadable or not JSON"); continue; }
    if (text === null) { reject("changed while it was read (no longer a regular file, or too large)"); continue; }
    let parsed: unknown;
    try { parsed = JSON.parse(text); } catch { reject("unreadable or not JSON"); continue; }
    const r = parseModelEndpointConfig(parsed);
    if (!r.ok) { reject(r.reason); continue; }
    if (`${r.config.id}.json` !== name) { reject(`its id is ${r.config.id}, so its file must be named ${r.config.id}.json`); continue; }
    scan.endpoints.push(r.config);
  }
  return scan;
}

/** The Local Provider an endpoint file becomes. Auth is a bearer (or header) key read from the vault
 *  entry the file NAMES; the key itself is never in the file and never here. The enclave attestation is
 *  NEVER set from the file: the user ticks it on the saved provider's row. Each model keeps what the file
 *  declared (context window, reasoning, compat: the server's own facts win), and the catalog fills only
 *  what the file left out. */
export function providerFromModelEndpoint(cfg: ModelEndpointConfig, now: number): LocalProviderDef {
  const credential = cfg.auth.kind !== "none" ? cfg.auth.credentialName : undefined;
  const authKind: LocalAuthKind = credential ? (cfg.auth.kind === "apikey" ? "apikey" : "bearer") : "none";
  return {
    id: newLocalProviderId(cfg.id, now),
    name: cfg.label,
    ompProvider: slugify(cfg.id),
    baseUrl: cfg.baseUrl,
    api: "openai-completions",
    authKind,
    ...(credential ? { vaultRef: credential } : {}),
    ...(authKind === "apikey" && cfg.auth.headerName ? { headerName: cfg.auth.headerName } : {}),
    zone: cfg.zone,
    models: cfg.models.map((m) => {
      const out = enrichModelFromCatalog({
        id: m.id,
        ...(m.name ? { name: m.name } : {}),
        ...(m.contextWindow ? { contextWindow: m.contextWindow } : {}),
        ...(m.supportsTools !== undefined ? { supportsTools: m.supportsTools } : {}),
      });
      // enrichModelFromCatalog lets the catalog set reasoning and compat; a value the file declared wins.
      if (m.reasoning === true) out.reasoning = true;
      else if (m.reasoning === false) delete out.reasoning;
      if (m.compat) out.compat = m.compat;
      return out;
    }),
    enabled: true,
    createdAt: now,
    updatedAt: now,
  };
}

const normUrl = (u: string): string => u.trim().replace(/\/+$/, "").toLowerCase();
/** Whether the user's confirm covers what the engine would save NOW: the exact origin and the exact vault
 *  entry ("" for none). A confirm given for what the row showed before the file was rewritten does not.
 *  POST /api/model-endpoints/add saves nothing a review asks about unless this holds. */
export function confirmCovers(review: Pick<ModelEndpointReview, "origin" | "vaultRef">, origin: string | undefined, vaultRef: string | undefined): boolean {
  return origin === review.origin && vaultRef === review.vaultRef;
}

/** Every fact a save stores (provider and per model), in the shape upsertLocalProvider stores it, so a
 *  stored provider and a freshly built one compare equal exactly when saving would change nothing. */
const providerFacts = (p: LocalProviderDef): string => JSON.stringify([
  normUrl(p.baseUrl), p.name.trim(), p.zone, p.authKind, p.vaultRef ?? "", p.headerName ?? "",
  p.models.map((m: LocalModelDef) => [
    m.id, m.name?.trim() || "", m.contextWindow ?? null, m.maxTokens ?? null, !!m.reasoning, !!m.vision, m.supportsTools ?? null,
    sanitizeModelCompat(m.compat) ?? null,
  ]),
]);

/** The engine's plan for Add: the provider to save and the review the row shows. An endpoint already
 *  saved under its omp provider id is UPDATED in place (its id, creation time, on/off state kept; its
 *  enclave tick kept only while the origin stays the same), never added twice; one whose base URL a saved
 *  provider already uses, or whose every stored fact (URL, label, zone, auth, models with their reasoning,
 *  compat and tool support) is unchanged, is "added" and Add does nothing. `confirm` lists why the user
 *  must confirm the host and vault entry first: the endpoint is keyed (always), the host is not loopback,
 *  private or link-local, the update rebinds a keyed provider, or the vault name is already held or sent
 *  to another origin (vaultBindingReasons). */
export function planModelEndpointAdd(cfg: ModelEndpointConfig, providers: readonly LocalProviderDef[], vaultHas: (ref: string) => boolean | null, now: number): { def: LocalProviderDef; review: ModelEndpointReview } {
  const fresh = providerFromModelEndpoint(cfg, now);
  const url = new URL(cfg.baseUrl);
  const hostClass = endpointHostClass(url.hostname);
  const same = providers.find((p) => p.ompProvider === fresh.ompProvider);
  const byUrl = same ? undefined : providers.find((p) => normUrl(p.baseUrl) === normUrl(cfg.baseUrl));
  const base = { id: cfg.id, origin: url.origin, host: url.host, hostClass };
  const matched = same ?? byUrl;
  if (matched && (byUrl || providerFacts(matched) === providerFacts(fresh))) {
    return { def: matched, review: { ...base, vaultRef: matched.vaultRef ?? "", confirm: [], action: "added", provider: { id: matched.id, name: matched.name } } };
  }
  const sameOrigin = !!same && baseUrlOrigin(same.baseUrl) === url.origin;
  const def: LocalProviderDef = same
    ? { ...fresh, id: same.id, createdAt: same.createdAt, enabled: same.enabled, ...(same.enclave === true && sameOrigin && fresh.zone === "internal" ? { enclave: true } : {}) }
    : fresh;
  const ref = def.vaultRef ?? "";
  const confirm = [
    ...(hostClass === "public" && !sameOrigin ? [`${url.host} is not this machine or a private-network address`] : []),
    // Every keyed Add or Update is confirmed, so a name nothing holds yet cannot be bound to a host unseen.
    ...(ref ? [`it sends the key in vault entry ${ref} to ${url.host}`] : []),
    // A keyed provider dropping its key while it moves: vaultBindingReasons covers the keyed case.
    ...(!ref && same?.vaultRef && !sameOrigin ? [`${same.name} sent vault entry ${same.vaultRef} to ${baseUrlOrigin(same.baseUrl) ?? "its host"}; this update sends no key to ${url.origin}`] : []),
    ...vaultBindingReasons(def, providers, vaultHas),
  ];
  return { def, review: { ...base, vaultRef: ref, confirm, action: same ? "update" : "add", ...(same ? { provider: { id: same.id, name: same.name } } : {}) } };
}
