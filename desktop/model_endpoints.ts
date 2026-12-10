// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/model_endpoints.ts - the lucid-model-endpoint v1 reader (the Private AI Platform's LLM handoff).
//
// The platform's "Send to LUCID" writes <home>/.omp/model_endpoints/<id>.json: a served model's base URL,
// its models with the context window the SERVER declared (`max_model_len`), the auth kind and the vault
// NAME its key lives under. This module is the LUCID-side parser for that document and the per-file
// fail-soft mailbox scan; the Settings > Local Providers card lists the result and turns one into a
// Local Provider on Add. Same posture as the voice and creator mailboxes:
//   - unknown kind/version is rejected, never guessed at;
//   - NO SECRETS ride the file. The only credential-shaped key allowed is `auth.credentialName`, and its
//     value must be an environment-variable shaped vault NAME; any other credential-like key, or a base
//     URL with userinfo, rejects the whole document;
//   - every string bound for models.yml or the UI is length capped and control-character free.
// Pure: the directory read is injected, so the scan is unit-testable without touching $HOME.

import { sanitizeModelCompat, type LocalModelCompat } from "./local_providers.ts";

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
  /** Vault NAME holding the key. Never a value. */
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
  /** Which tool wrote the file (e.g. "dgx-loader 1.4.0"). */
  source?: string;
}

export type ModelEndpointParse = { ok: true; config: ModelEndpointConfig } | { ok: false; reason: string };

export interface ModelEndpointScan {
  endpoints: ModelEndpointConfig[];
  rejects: { file: string; reason: string }[];
}

const SLUG_RE = /^[a-z0-9][a-z0-9-]{0,63}$/;
/** The platform's vault-name rule (CREDENTIAL_NAME_RE there), and a valid cred_vault ref here. */
const CREDENTIAL_NAME_RE = /^[A-Z][A-Z0-9_]{2,63}$/;
const HEADER_NAME_RE = /^[A-Za-z0-9-]{1,64}$/;
/** Keys that smell like credentials, as in the voice contract. `auth.credentialName` is the one exemption. */
const SECRET_KEY_RE = /token|secret|password|passwd|apikey|api_key|bearer|credential|private/i;
const ALLOWED_SECRET_PATH = "auth.credentialName";
const MAX_MODELS = 100;
const MAX_MODEL_ID_LEN = 200;
/** Same ceiling as discovery's `positiveInt`, so a file and a /models answer agree on what is plausible. */
const MAX_CONTEXT_WINDOW = 100_000_000;
/** A handoff document is a few KB; anything this large is not one. */
export const MAX_MODEL_ENDPOINT_BYTES = 256_000;

function str(v: unknown, max: number): string | undefined {
  if (typeof v !== "string") return undefined;
  const s = v.trim();
  return s && !/\p{C}/u.test(s) ? s.slice(0, max) : undefined;
}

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
 *  rejection names what is wrong so the card can show it verbatim. */
export function parseModelEndpointConfig(raw: unknown): ModelEndpointParse {
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return { ok: false, reason: "not a JSON object" };
  for (const path of collectKeyPaths(raw, "", [])) {
    const key = path.slice(path.lastIndexOf(".") + 1);
    if (path !== ALLOWED_SECRET_PATH && SECRET_KEY_RE.test(key)) {
      return { ok: false, reason: `refusing a config carrying a credential-like field ("${path}"): secrets never travel in endpoint exports` };
    }
  }
  const r = raw as Record<string, unknown>;
  if (r.kind !== "lucid-model-endpoint") return { ok: false, reason: "not a lucid-model-endpoint file" };
  if (r.version !== 1) return { ok: false, reason: `unsupported version (${r.version === undefined ? "missing" : String(r.version)}): this LUCID understands version 1` };
  if (typeof r.id !== "string" || !SLUG_RE.test(r.id)) return { ok: false, reason: "id must be a 1-64 char lowercase slug (a-z, 0-9, hyphen)" };
  const label = str(r.label, 80);
  if (!label) return { ok: false, reason: "label must be a non-empty string" };
  if (r.api !== undefined && r.api !== "openai-completions") return { ok: false, reason: `unsupported api (${String(r.api)}): this LUCID speaks openai-completions` };
  if (typeof r.baseUrl !== "string") return { ok: false, reason: "baseUrl is required" };
  let url: URL;
  try { url = new URL(r.baseUrl.trim()); } catch { return { ok: false, reason: `baseUrl does not parse (${r.baseUrl.slice(0, 80)})` }; }
  if (url.protocol !== "http:" && url.protocol !== "https:") return { ok: false, reason: `baseUrl must be http(s), got ${url.protocol}` };
  if (url.username || url.password) return { ok: false, reason: "baseUrl must not embed credentials: secrets never travel in endpoint exports" };
  const zone = r.zone === undefined || r.zone === "internal" ? "internal" : r.zone === "external" ? "external" : null;
  if (!zone) return { ok: false, reason: 'zone must be "internal" or "external"' };

  const a = r.auth;
  if (!a || typeof a !== "object" || Array.isArray(a)) return { ok: false, reason: "auth is required" };
  const ar = a as Record<string, unknown>;
  const authKind = ar.kind === "none" ? "none" : ar.kind === "bearer" ? "bearer" : ar.kind === "apikey" ? "apikey" : null;
  if (!authKind) return { ok: false, reason: `unsupported auth kind (${String(ar.kind)})` };
  const credentialName = ar.credentialName;
  let auth: ModelEndpointAuth = { kind: "none" };
  if (credentialName !== undefined) {
    if (typeof credentialName !== "string" || !CREDENTIAL_NAME_RE.test(credentialName)) {
      return { ok: false, reason: "auth.credentialName is not a vault name (expected an environment-variable shaped NAME, never the key itself)" };
    }
    if (authKind !== "none") {
      auth = { kind: authKind, credentialName };
      const headerName = ar.headerName;
      if (authKind === "apikey" && headerName !== undefined) {
        if (typeof headerName !== "string" || !HEADER_NAME_RE.test(headerName)) return { ok: false, reason: "auth.headerName must be an HTTP header name" };
        auth.headerName = headerName;
      }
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
      baseUrl: `${url.origin}${url.pathname.replace(/\/+$/, "")}`,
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
  /** File names in the mailbox; throws when the directory does not exist yet. */
  listJson(dir: string): string[];
  readText(path: string): string;
}

/** Read every `<id>.json` in the mailbox. Per-file fail-soft: a malformed file is reported by name and
 *  skipped, never fatal. Two files declaring the same id keep the newer export. */
export function scanModelEndpointDir(io: ModelEndpointIo, dir: string): ModelEndpointScan {
  const scan: ModelEndpointScan = { endpoints: [], rejects: [] };
  let files: string[];
  try { files = io.listJson(dir).filter((f) => f.endsWith(".json")).sort(); } catch { return scan; } // no mailbox yet
  for (const file of files) {
    let parsed: unknown;
    try {
      const text = io.readText(`${dir}/${file}`);
      if (text.length > MAX_MODEL_ENDPOINT_BYTES) { scan.rejects.push({ file, reason: "too large to be an endpoint file" }); continue; }
      parsed = JSON.parse(text);
    } catch { scan.rejects.push({ file, reason: "unreadable or not JSON" }); continue; }
    const r = parseModelEndpointConfig(parsed);
    if (!r.ok) { scan.rejects.push({ file, reason: r.reason }); continue; }
    const i = scan.endpoints.findIndex((e) => e.id === r.config.id);
    if (i < 0) scan.endpoints.push(r.config);
    else if ((r.config.exportedAt ?? 0) > (scan.endpoints[i]!.exportedAt ?? 0)) scan.endpoints[i] = r.config;
  }
  return scan;
}
