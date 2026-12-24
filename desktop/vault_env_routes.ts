// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/vault_env_routes.ts
//
// P-VAULT-ENV.1 (ADR-0477): `.env` import over HTTP. Chained from vault_routes.ts handleVaultRoutes (one
// line), so the dispatch, the `{ ok, data }` / `{ ok: false, error }` shape and the token rule are V2's:
// the header UI token only (never a `?t=` query token, never in dev.ts AGENT_ROUTES). Every route works on
// the CURRENT workspace (workspace.ts currentWorkspace()), never on a path the request names, and reads
// only `.env` / `.env.<suffix>` directly in it.
//
//   POST /api/vault/env/scan           { file? }                          -> EnvScan (names, slots, last-4; no values)
//   POST /api/vault/env/import         { file?, names?, confirmReplace?, blank?, gitignore? } -> EnvImportResult (names and refs)
//                                      confirmReplace: the names the user confirmed may replace a saved global key
//   POST /api/vault/env/materialize    { file?, minutes? }                -> { path, names, until }
//   POST /api/vault/env/unmaterialize  { file? }                          -> { blanked, names }
//   POST /api/vault/env/names          { answer: "sessions" | "not-sessions", shown: [{ ref, name }] } -> { names }
//                                      ADR-0849: the user's one answer for the entries the question showed,
//                                      each answered only while the ref still holds that name and still waits

import { isNameAnswer } from "./engine_vault.ts";
import { tokenValid } from "./origin_guard.ts";
import {
  DEFAULT_ENV_FILE, importEnvFile, materializeEnvFile, scanEnvFile, unmaterializeEnvFile,
} from "./vault_env_import.ts";
import { afterWrite, type VaultRouteCtx } from "./vault_routes.ts";
import { vaultAnswerEnvNames } from "./vault_store.ts";
import { currentWorkspace } from "./workspace.ts";

export const VAULT_ENV_ROUTES: readonly string[] = [
  "/api/vault/env/scan", "/api/vault/env/import", "/api/vault/env/materialize", "/api/vault/env/unmaterialize", "/api/vault/env/names",
];

const reply = (status: number, body: unknown): Response =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json; charset=utf-8", "cache-control": "no-store" } });

/** `/api/vault/env/*`, or null for any other path. */
export async function handleVaultEnvRoutes(req: Request, p: string, ctx: VaultRouteCtx): Promise<Response | null> {
  if (!VAULT_ENV_ROUTES.includes(p)) return null;
  if (!tokenValid(req.headers.get("x-lucid-token"), ctx.uiToken)) return reply(403, { ok: false, error: "forbidden" });
  if (req.method !== "POST") return reply(405, { ok: false, error: "method not allowed" });
  const raw: unknown = await req.json().catch(() => null);
  const b = raw && typeof raw === "object" && !Array.isArray(raw) ? (raw as Record<string, unknown>) : {};
  const file = typeof b.file === "string" && b.file ? b.file : DEFAULT_ENV_FILE;
  const ws = currentWorkspace();
  try {
    // v2.5.1 upgrade review VAULT-ENV-SCAN-SYNC-GIT: scan, import and materialize run their git probes
    // async; each is awaited here so a rejection still lands in the catch below.
    if (p === "/api/vault/env/scan") return reply(200, { ok: true, data: await scanEnvFile(ws, file) });
    if (p === "/api/vault/env/import") {
      const strings = (v: unknown): string[] | undefined => (Array.isArray(v) ? v.filter((n): n is string => typeof n === "string") : undefined);
      const opts = { names: strings(b.names), confirmReplace: strings(b.confirmReplace), blank: b.blank === true, gitignore: b.gitignore === true };
      return reply(200, { ok: true, data: await importEnvFile(ws, file, opts) });
    }
    if (p === "/api/vault/env/names") {
      if (!isNameAnswer(b.answer)) return reply(400, { ok: false, error: "answer must be sessions or not-sessions" });
      const shown = (Array.isArray(b.shown) ? b.shown : []).flatMap((s: unknown) =>
        s && typeof s === "object" && typeof Reflect.get(s, "ref") === "string" && typeof Reflect.get(s, "name") === "string"
          ? [{ ref: String(Reflect.get(s, "ref")), name: String(Reflect.get(s, "name")) }] : []);
      if (!shown.length) return reply(400, { ok: false, error: "shown must list the entries the question showed (ref and name)" });
      const names = vaultAnswerEnvNames(shown, b.answer);
      for (const { ref } of shown) if (ref.startsWith("key:")) afterWrite(ref); // a global name answered "sessions" goes live now
      return reply(200, { ok: true, data: { names } });
    }
    if (p === "/api/vault/env/materialize") {
      const minutes = typeof b.minutes === "number" ? b.minutes : undefined;
      return reply(200, { ok: true, data: await materializeEnvFile(ws, file, minutes) });
    }
    return reply(200, { ok: true, data: unmaterializeEnvFile(ws, file) });
  } catch (e) {
    // CodeQL #122 (js/stack-trace-exposure, P-SEC.1): an Error's message only (vault_env_import's curated,
    // value-free reasons), never the thrown value or its stack.
    return reply(400, { ok: false, error: e instanceof Error ? e.message.slice(0, 240) : "internal error" });
  }
}
