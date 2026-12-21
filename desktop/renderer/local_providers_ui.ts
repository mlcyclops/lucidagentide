// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/local_providers_ui.ts — P-LOCAL.3 (ADR-0135): the Settings → "Local Providers" card.
//
// Pure builders (no DOM, no fetch) so the card + the add-form parsing are unit-testable. The card lists the
// user's declared self-hosted / custom endpoints and offers an add form; the API key is typed here but goes
// straight to the OS-encrypted vault (app.ts stores it, then saves the provider with only the opaque vaultRef).

import { esc } from "./format.ts";
import { icon } from "./icons.ts";
import { enrichModelFromCatalog, localPresetChipsHtml } from "./local_presets.ts"; // P-LOCAL.4/.5/.6: the curated catalog
import {
  LOCAL_AUTH_KINDS,
  newLocalProviderId,
  slugify,
  validateLocalProvider,
  type LocalAuthKind,
  type LocalModelDef,
  type LocalProviderDef,
} from "../local_providers.ts";
import { OMP_DEFAULT_THRESHOLD_KB, RESULT_WINDOW_FIXED_KB, type ResultWindow, type ResultWindowSetting } from "../result_window.ts"; // P-CTX.2b (ADR-0579)
import type { ModelEndpointConfig, ModelEndpointListing, ModelEndpointReview } from "../model_endpoints.ts"; // types only: the mailbox reader is engine code

// CUI lockdown: the DGX enclave attestation, shown on the add form and on each internal provider's row.
const ENCLAVE_LABEL = "DGX enclave host, CUI-authorized";
const ENCLAVE_TIP = "Tick only for a DGX box inside your enclave. Under CUI lockdown its models become an allowed route next to AskSage (your own lockdown only; an organization-managed lockdown stays AskSage-only).";

export function authLabel(k: LocalAuthKind): string {
  return k === "none" ? "No auth (open, e.g. local Ollama)"
    : k === "bearer" ? "Bearer token"
    : k === "apikey" ? "API key header"
    : "Basic auth";
}

/** Vault/enablement status for a provider row. */
export function providerStatus(p: LocalProviderDef, vaultRefs: Set<string>): { label: string; tone: "ok" | "warn" } {
  if (p.authKind === "none") return { label: "open · no key", tone: "ok" };
  if (p.vaultRef && vaultRefs.has(p.vaultRef)) return { label: "key in vault", tone: "ok" };
  return { label: "needs a key", tone: "warn" };
}

function modelSummary(models: LocalModelDef[]): string {
  const n = models.length;
  const head = models.slice(0, 3).map((m) => m.id).join(", ");
  // P-LOCAL.5: a model the catalog does not recognize runs on omp's conservative defaults (8192-token
  // window, no reasoning). That used to be invisible, which is the difference between a 131K context
  // and a silently truncated one, so the row states it. Reads the STORED def, so it also shows when a
  // hand-edited settings file has lost its metadata.
  const bare = models.filter((m) => !m.contextWindow).length;
  const tail = bare ? ` \u00b7 ${bare} on default 8K ctx` : "";
  return `${n} model${n === 1 ? "" : "s"}${head ? ` \u00b7 ${esc(head)}${n > 3 ? " …" : ""}` : ""}${tail}`;
}

function providerRow(p: LocalProviderDef, vaultRefs: Set<string>): string {
  const st = providerStatus(p, vaultRefs);
  const authed = p.authKind !== "none";
  return `<div class="lp-row-wrap" data-lp-id="${esc(p.id)}">
    <div class="lp-row">
      <label class="set-toggle lp-en" data-tip="Enable / disable"><input type="checkbox" data-lp-toggle aria-label="Enable / disable" ${p.enabled ? "checked" : ""}/><span class="lp-en-box"></span></label>
      <div class="lp-meta">
        <div class="lp-name"><span class="lp-name-tx" title="${esc(p.name)}">${esc(p.name)}</span><span class="lp-pill ${st.tone}" title="${esc(st.label)}">${esc(st.label)}</span></div>
        <div class="lp-sub">${esc(p.baseUrl)} · ${modelSummary(p.models)}</div>
        ${p.zone === "internal" ? `<label class="lp-ext" data-tip="${esc(ENCLAVE_LABEL)}|${esc(ENCLAVE_TIP)}"><input type="checkbox" data-lp-enclave ${p.enclave ? "checked" : ""}/> <span>${esc(ENCLAVE_LABEL)}</span></label>` : ""}
      </div>
      <button class="btn-mini" data-lp-test data-url="${esc(p.baseUrl)}" data-tip="Check the endpoint is reachable (no key sent)">Test</button>
      <button class="btn-mini" data-lp-discover data-tip="Ask this endpoint what it serves and refresh the model list (uses the key from the vault)">Discover</button>
      ${authed ? `<button class="btn-mini" data-lp-rekey data-tip="Add / update the key in the vault">Key</button>` : ""}
      <button class="btn-mini danger" data-lp-del aria-label="Remove this provider" data-tip="Remove this provider">${icon("close", 12)}</button>
    </div>
    ${authed ? `<div class="lp-rekey" hidden>
      <input class="prov-key lp-rekey-input" type="password" placeholder="Paste the key/token → OS-encrypted vault" autocomplete="off" />
      <button class="btn-mini ok" data-lp-rekey-save>${icon("check", 12)} Save key</button>
    </div>` : ""}
  </div>`;
}

/** P-CTX.2b (ADR-0579): what the tool-output window control shows. Mirrors bridge.ts ResultWindowView. */
export interface ResultWindowControlView { setting: ResultWindowSetting; model: string; contextTokens: number | null; window: ResultWindow | null }

/** PURE: one sentence saying what the stored choice does for the current chat model. */
export function resultWindowSummary(v: ResultWindowControlView): string {
  const size = v.window ? `${v.window.thresholdKb} KB` : `${OMP_DEFAULT_THRESHOLD_KB} KB (omp's default)`;
  if (v.setting === "omp") return `Every model gets omp's default of ${OMP_DEFAULT_THRESHOLD_KB} KB.`;
  if (typeof v.setting === "number") return `Every model gets ${size}.`;
  if (v.contextTokens === null) return v.model ? `${v.model} is not a local provider model, so it gets ${size}.` : `No local model is selected, so the window is ${size}.`;
  return `${v.model} has a ${v.contextTokens.toLocaleString("en-US")} token context window, so it gets ${size}.`;
}

/** PURE: the tool-output window control: a labeled select and a one-paragraph note. The label and the
 *  option text stay on one line (invariant 11); the note is a `.set-note` block, never a flex row. */
export function resultWindowControlHtml(v: ResultWindowControlView | null): string {
  if (!v) return "";
  const sel = (value: string, on: boolean, label: string) => `<option value="${esc(value)}"${on ? " selected" : ""}>${esc(label)}</option>`;
  const fixed: number[] = [...RESULT_WINDOW_FIXED_KB];
  if (typeof v.setting === "number" && !fixed.includes(v.setting)) fixed.push(v.setting); // a size stored by hand still shows as selected
  fixed.sort((a, b) => a - b);
  const options = [
    sel("auto", v.setting === "auto", "Automatic (sized to the model)"),
    sel("omp", v.setting === "omp", `omp default (${OMP_DEFAULT_THRESHOLD_KB} KB)`),
    ...fixed.map((kb) => sel(String(kb), v.setting === kb, `${kb} KB (about ${Math.round(kb * 256).toLocaleString("en-US")} tokens)`)),
  ].join("");
  return `<div class="lp-window">
      <label class="lp-window-row"><span class="lp-window-label">Tool output window</span><select class="prov-key lp-window-sel" id="lpResultWindow">${options}</select></label>
      <div class="set-note">${icon("info", 12)} ${esc(`The most of one tool result the model is shown. The rest is stored as a session artifact the model can read back in pages. ${resultWindowSummary(v)} A change applies after a restart.`)}</div>
    </div>`;
}

/** The card body: intro + the list of providers + the add form. `vaultRefs` = the refs currently in the
 *  vault (so a provider shows "key in vault" vs "needs a key"); `isElectron` gates the key/vault affordances.
 *  `windowView` (P-CTX.2b) adds the tool-output window control under the list; null leaves it out. */
export function localProvidersCardBody(providers: LocalProviderDef[], vaultRefs: Set<string>, isElectron: boolean, windowView: ResultWindowControlView | null = null, endpoints: ModelEndpointListing | null = null): string {
  const list = providers.length
    ? `<div class="lp-list">${providers.map((p) => providerRow(p, vaultRefs)).join("")}</div>`
    : `<div class="set-note">${icon("info", 12)} No local providers yet. Add a self-hosted or custom OpenAI-compatible endpoint below.</div>`;
  const authOpts = LOCAL_AUTH_KINDS.filter((k) => k !== "basic").map((k) => `<option value="${k}">${esc(authLabel(k))}</option>`).join(""); // basic not yet supported
  const vaultWarn = isElectron ? "" : `<div class="set-note">${icon("info", 12)} Storing a key needs the LUCID desktop app (the OS-encrypted vault). You can still add an open (no-auth) endpoint here.</div>`;
  const applyBtn = isElectron && providers.some((p) => p.enabled)
    ? `<div class="lp-apply-row"><button class="btn-mini" data-lp-apply data-tip="Restart LUCID so the agent picks up your local providers">${icon("shield", 12)} Restart to apply</button><span class="lp-apply-note">New or changed providers apply after a restart.</span></div>`
    : "";
  return `
    <div class="set-note">${icon("info", 12)} Point LUCID at a self-hosted or custom OpenAI-compatible LLM - Ollama, llama.cpp, vLLM, LM Studio, or a box reached over a VPN tunnel (bring the tunnel up in your VPN client first). The endpoint + models live here; the API key goes only into the OS-encrypted vault. Changes apply on the next app restart.</div>
    ${list}
    ${modelEndpointsHtml(endpoints, vaultRefs)}
    ${resultWindowControlHtml(windowView)}
    ${applyBtn}
    ${vaultWarn}
    <div class="lp-add">
      <button class="lp-add-h" data-lp-addtoggle type="button">${icon("plus", 12)} <span>Add a local provider</span><span class="lp-add-chev">${icon("chevron", 14)}</span></button>
      <div class="lp-add-body">
        ${localPresetChipsHtml()}
        <input class="prov-key" id="lpName" placeholder="Name (e.g. Hybrid/Private Cloud LLM)" />
        <input class="prov-key" id="lpBaseUrl" placeholder="Base URL (e.g. http://localhost:11434/v1)" />
        <input class="prov-key" id="lpModels" placeholder="Model ids, comma-separated (e.g. llama3.1:8b, gemma3:12b)" />
        <input class="prov-key" id="lpCtx" inputmode="numeric" autocomplete="off" placeholder="Context window in tokens, for every model above (default ${DEFAULT_CONTEXT_WINDOW}; Discover fills it)" data-tip="Context window|The most tokens the server holds per request (vLLM max_model_len). Blank keeps the catalog value, else ${DEFAULT_CONTEXT_WINDOW}." />
        <div class="lp-add-row">
          <select class="prov-key lp-auth-sel" id="lpAuth">${authOpts}</select>
          <input class="prov-key" id="lpKey" type="password" placeholder="API key / token (stored in the vault)" autocomplete="off" />
        </div>
        <label class="lp-ext"><input type="checkbox" id="lpExternal" /> <span>This endpoint is on the public internet (external). Leave off for a LAN / VPN / localhost box.</span></label>
        <label class="lp-ext" data-tip="${esc(ENCLAVE_LABEL)}|${esc(ENCLAVE_TIP)}"><input type="checkbox" id="lpEnclave" /> <span>${esc(ENCLAVE_LABEL)}: allowed under CUI lockdown. Never for an external endpoint.</span></label>
        <div class="lp-add-actions">
          <button class="btn-mini" data-lp-test-form data-tip="Check the endpoint is reachable (no key sent)">${icon("shield", 12)} Test connection</button>
          <button class="btn-mini" data-lp-discover-form data-tip="Ask the endpoint what it serves and fill the model ids from its answer">${icon("bolt", 12)} Discover models</button>
          <button class="btn-mini ok" data-lp-add>${icon("check", 12)} Add provider</button>
        </div>
      </div>
    </div>`;
}

/** omp's window for a model that declares none (`toModelEntry` in local_providers.ts writes the same). */
export const DEFAULT_CONTEXT_WINDOW = 8192;
/** Below this a typed window is a typo ("8" for 8K), not a model: it would truncate every request silently. */
export const MIN_CONTEXT_WINDOW = 1024;
/** Same ceiling as discovery's `positiveInt`. */
const MAX_CONTEXT_WINDOW = 100_000_000;

/** PURE: the add form's Context window field. Blank means "not set" (the catalog value, else omp's 8192).
 *  Thousands separators are accepted ("131,072"); anything else that is not a whole number in range is an
 *  error, because a mistyped window fails silently at run time as truncation. */
export function parseContextWindowField(raw: string | undefined): { value?: number; error?: string } {
  const s = (raw ?? "").replace(/[\s,_]/g, "");
  if (!s) return {};
  const n = /^\d+$/.test(s) ? Number(s) : NaN;
  if (!Number.isSafeInteger(n) || n < MIN_CONTEXT_WINDOW || n > MAX_CONTEXT_WINDOW) {
    return { error: `context window must be a whole number of tokens from ${MIN_CONTEXT_WINDOW} to ${MAX_CONTEXT_WINDOW}` };
  }
  return { value: n };
}

/** PURE: what Discover writes into the Context window field. The SMALLEST window the server reported,
 *  because the field applies to every model in the list and a window larger than what the server loaded
 *  truncates silently; "" when the server reported none, so the field is left as the user had it. Also ""
 *  when the smallest is under MIN_CONTEXT_WINDOW: the field would refuse that value on Add, and a larger
 *  one would overrun the small model, so the user decides. */
export function contextFieldValue(models: LocalModelDef[]): string {
  const sizes = models.map((m) => m.contextWindow).filter((n): n is number => typeof n === "number" && n > 0);
  const least = sizes.length ? Math.min(...sizes) : 0;
  return least >= MIN_CONTEXT_WINDOW ? String(least) : "";
}

export interface LpFormInput { name: string; baseUrl: string; auth: string; models: string; contextWindow?: string; headerName?: string; external?: boolean; enclave?: boolean }

/** PURE: build a validated LocalProviderDef draft from the add-form values (no vaultRef yet — app.ts stores
 *  the key in the vault and sets it). Returns `errors` (fail-closed) when the draft is malformed. */
export function draftFromForm(inp: LpFormInput, now: number): { def?: LocalProviderDef; errors: string[]; needsKey: boolean } {
  const name = (inp.name || "").trim();
  const authKind: LocalAuthKind = (LOCAL_AUTH_KINDS as string[]).includes(inp.auth) ? (inp.auth as LocalAuthKind) : "none";
  // A preset chip writes only its id into the models field, so the curated attributes (context window,
  // reasoning, vision, and the compat wire shape a LAN endpoint cannot advertise) have to be recovered
  // here. Before P-LOCAL.5 they were dropped and every preset silently fell back to omp's 8192-token,
  // non-reasoning defaults. Matching is by SERVED id, not exact string: the user is told to edit these
  // ids to what their box exposes (`zai-org/GLM-5.3-Flash-FP8`), and doing exactly that used to be the
  // one thing that lost the metadata again. A typed Context window wins over the catalog, exactly as a
  // server-reported one does (enrichModelFromCatalog keeps a window the model already carries).
  const ctx = parseContextWindowField(inp.contextWindow);
  const models: LocalModelDef[] = (inp.models || "")
    .split(/[,\n]/).map((s) => s.trim()).filter(Boolean)
    .map((id) => enrichModelFromCatalog(ctx.value ? { id, contextWindow: ctx.value } : { id }));
  const def: LocalProviderDef = {
    id: newLocalProviderId(name || "provider", now),
    name,
    ompProvider: slugify(name),
    baseUrl: (inp.baseUrl || "").trim(),
    api: "openai-completions",
    authKind,
    zone: inp.external ? "external" : "internal",
    // CUI lockdown: only an explicit tick attests; external + enclave is refused by validateLocalProvider.
    ...(inp.enclave === true ? { enclave: true } : {}),
    headerName: authKind === "apikey" ? (inp.headerName?.trim() || undefined) : undefined,
    models,
    enabled: true,
    createdAt: now,
    updatedAt: now,
  };
  const errors = [...(ctx.error ? [ctx.error] : []), ...validateLocalProvider(def)];
  return { def: errors.length ? undefined : def, errors, needsKey: authKind !== "none" };
}

// ── The Private AI Platform's model endpoint handoff (~/.omp/model_endpoints) ─────────────────────
// The mailbox is untrusted, so the ENGINE decides what Add does (model_endpoints.ts planModelEndpointAdd)
// and builds the provider itself; the card only shows the engine's review. The row puts the host up
// front, says nothing that reads as a trust verdict, and keeps the confirm (when the engine asks for one)
// in the row, naming the origin the key would go to.

const HOST_NOTE: Record<ModelEndpointReview["hostClass"], string> = {
  loopback: "this machine",
  private: "a private-network address",
  "link-local": "a link-local address",
  public: "not this machine or a private-network address",
};

function endpointModelSummary(models: ModelEndpointConfig["models"]): string {
  const n = models.length;
  const head = models.slice(0, 3).map((m) => m.id).join(", ");
  const sizes = models.map((m) => m.contextWindow).filter((x): x is number => typeof x === "number");
  const lo = sizes.length ? Math.min(...sizes) : 0;
  const hi = sizes.length ? Math.max(...sizes) : 0;
  const fmt = (x: number): string => x.toLocaleString("en-US");
  const ctx = !sizes.length ? "context window not declared"
    : lo === hi ? `${fmt(lo)} token context`
    : `${fmt(lo)} to ${fmt(hi)} token context`;
  return `${n} model${n === 1 ? "" : "s"} \u00b7 ${head}${n > 3 ? " \u2026" : ""} \u00b7 ${ctx}`;
}

/** The key part of an endpoint row: which vault entry it would send, stated, not judged. */
function endpointKeyText(cfg: ModelEndpointConfig, vaultRefs: Set<string>): string {
  const ref = cfg.auth.kind !== "none" ? cfg.auth.credentialName : undefined;
  if (!ref) return "no key";
  return vaultRefs.has(ref) ? `sends vault entry ${ref}` : `sends vault entry ${ref} (not stored yet)`;
}

/** PURE: the in-row confirm the engine asked for. Names the origin the requests (and the key) would go
 *  to, the vault entry the ENGINE reviewed (not the file as the card read it) and every reason; the button
 *  carries that exact origin and vault entry back, so a file rewritten since then asks again. */
export function endpointConfirmHtml(review: ModelEndpointReview): string {
  const ref = review.vaultRef;
  const what = `${review.action === "update" ? "Update" : "Add"} sends this provider's requests${ref ? ` and the key in vault entry ${ref}` : " (no key)"} to ${review.origin}.`;
  return `<div class="lp-me-confirm" hidden>
      <div class="set-note">${icon("shield", 12)} ${esc(`${what} Confirm only if you know this host. LUCID asks because ${review.confirm.join("; ")}.`)}</div>
      <div class="lp-add-actions"><button class="btn-mini" data-me-cancel>Cancel</button><button class="btn-mini" data-me-confirm data-origin="${esc(review.origin)}" data-vault-ref="${esc(ref)}">${icon("check", 12)} Confirm host and ${review.action === "update" ? "update" : "add"}</button></div>
    </div>`;
}

/** PURE: the endpoint files the Private AI Platform left in ~/.omp/model_endpoints, as the engine reviewed
 *  them: each row leads with its host, then the vault entry it would send, the base URL and models, and
 *  offers Add (Update when the endpoint's provider exists with other settings; "added" when it is already
 *  there). One note names any file that was skipped and any file past the scan's cap. Empty when the
 *  mailbox is empty or unreadable, so the card is unchanged for users without the platform. An endpoint
 *  the engine did not review gets no row: Add exists only where the engine decided what it does. */
export function modelEndpointsHtml(listing: ModelEndpointListing | null, vaultRefs: Set<string>): string {
  if (!listing || (!listing.endpoints.length && !listing.rejects.length && !listing.overflow)) return "";
  const rows = listing.endpoints.map((cfg) => {
    const review = listing.reviews.find((r) => r.id === cfg.id);
    if (!review) return "";
    const hostTip = `${review.host}: ${HOST_NOTE[review.hostClass]}`;
    const sub = `${endpointKeyText(cfg, vaultRefs)} \u00b7 ${cfg.baseUrl} \u00b7 ${endpointModelSummary(cfg.models)}`;
    const action = review.action === "added"
      ? `<span class="lp-pill" title="${esc(`Saved as ${review.provider?.name ?? cfg.label}`)}">added</span>`
      : review.action === "update"
        ? `<button class="btn-mini" data-me-add data-tip="${esc(`Update ${review.provider?.name ?? cfg.label} from this file`)}">${icon("refresh", 12)} Update</button>`
        : `<button class="btn-mini" data-me-add data-tip="Add this endpoint as a local provider">${icon("plus", 12)} Add</button>`;
    return `<div class="lp-row-wrap" data-me-id="${esc(cfg.id)}">
      <div class="lp-row">
        <div class="lp-meta">
          <div class="lp-name"><span class="lp-name-tx" title="${esc(cfg.label)}">${esc(cfg.label)}</span><span class="lp-pill lp-host${review.hostClass === "public" ? " warn" : ""}" title="${esc(hostTip)}">${esc(review.host)}</span></div>
          <div class="lp-sub" title="${esc(sub)}">${esc(sub)}</div>
        </div>
        ${action}
      </div>
      ${review.confirm.length && review.action !== "added" ? endpointConfirmHtml(review) : ""}
    </div>`;
  }).join("");
  const skippedText = [
    listing.rejects.length ? `Skipped ${listing.rejects.length} endpoint file${listing.rejects.length === 1 ? "" : "s"}: ${listing.rejects.map((r) => `${r.file} (${r.reason})`).join("; ")}.` : "",
    listing.overflow ? `${listing.overflow} more endpoint file${listing.overflow === 1 ? " was" : "s were"} not read: LUCID reads a bounded number per scan.` : "",
  ].filter(Boolean).join(" ");
  return `
    <div class="set-note">${icon("info", 12)} Model endpoint files in ~/.omp/model_endpoints, written by the Private AI Platform or by any program on this machine. Check the host before you add one: Add puts its models in the picker and sends the key in the vault entry it names to that host.</div>
    ${rows ? `<div class="lp-list">${rows}</div>` : ""}
    ${skippedText ? `<div class="set-note">${icon("info", 12)} ${esc(skippedText)}</div>` : ""}`;
}

// ── P-LOCAL.6: what the endpoint answered, turned into something the UI can use ──────────────────

/** The `Model ids` field value for a discovered list. Ids only and order preserved, because the field
 *  is the user's editable source of truth: the metadata is re-derived from these ids on save. */
export function modelsFieldValue(models: LocalModelDef[]): string {
  return models.map((m) => m.id).join(", ");
}

/** Refresh a SAVED provider's models from what its endpoint reported, enriching each with the catalog.
 *  The server's list is authoritative about WHICH models exist, so an id the endpoint no longer serves
 *  is removed rather than kept as a dead entry the model picker would still offer. Returns the def
 *  unchanged when discovery came back empty, so a transient blank answer can never wipe a provider. */
export function providerWithDiscovered(def: LocalProviderDef, discovered: LocalModelDef[], now: number): { def: LocalProviderDef; added: string[]; removed: string[] } {
  if (!discovered.length) return { def, added: [], removed: [] };
  const before = new Set(def.models.map((m) => m.id));
  const models = discovered.map((m) => enrichModelFromCatalog(m));
  const after = new Set(models.map((m) => m.id));
  return {
    def: { ...def, models, updatedAt: now },
    added: models.map((m) => m.id).filter((id) => !before.has(id)),
    removed: [...before].filter((id) => !after.has(id)),
  };
}
