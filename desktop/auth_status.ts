// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/auth_status.ts
//
// Per-provider auth status for the Settings page: reads omp's credential vault
// (~/.omp/agent/agent.db → auth_credentials) for OAuth/subscription logins, and
// the local key store + env for API keys. Returns masked status only.

import { Database } from "bun:sqlite";
import { existsSync } from "node:fs";
import { homedir } from "node:os";
import { join } from "node:path";
import { keyVaultStatus, load } from "./settings_store.ts";
import type { VaultStatus } from "./engine_vault.ts";

// P-PROV.1 (ADR-0210): extra per-provider config env beyond the single primary key. Azure OpenAI and
// Vertex/Gemini-Enterprise need MORE than one value (resource/base/version; project/location/ADC path).
// Each field is just an omp-read env var; it rides the SAME setKey→process.env→omp seam as the primary
// key (applyEnv reapplies all on startup, /api/auth/key restarts omp), so no new storage is introduced.
// `secret:false` values are
// non-sensitive (a project id, a region, a resource name) and are echoed back to pre-fill the input; a
// secret field is masked like the primary key.
// `options` makes the field a closed choice (a select in the card; the first option is the default when
// unset), for a mode switch such as Azure's sign-in (ADR-0504).
export interface ProviderField { env: string; label: string; placeholder?: string; secret?: boolean; options?: { value: string; label: string }[] }
export interface ProviderFieldAuth extends ProviderField { set: boolean; value?: string; last4?: string }

export interface ProviderAuth {
  id: string; name: string; env: string; oauthId: string; canOauth: boolean;
  oauthActive: boolean; oauthIdentity?: string;
  /** P-PROV.3: the device-code broker id offered beside the redirect sign-in (OpenAI). */
  deviceOauthId?: string;
  /** Issue #722: this sign-in needs the user's explicit account-risk acceptance first (RISK_GATED_LOGINS);
   *  the card shows omp's warning and sends `acceptRisk` only after the user ticks the box. */
  riskGated?: true;
  keySet: boolean; keyLast4?: string;
  fields?: ProviderFieldAuth[];
  /** Why the LAST OAuth attempt died after the browser said "success" (broker exited without a
   *  credential). Set by dev.ts from the drained broker output; absent once a login lands. */
  oauthError?: { message: string; at: number };
  /** P-AUTH.RELOGIN1 (ADR-0640): this sign-in used to work and is gone (omp disabled it after a failed
   *  refresh, or it vanished); set by dev.ts from oauth_relogin.ts. Never set on a deliberate sign-out. */
  relogin?: { reason: "expired" | "missing"; detail?: string };
  /** P-AUTH.RELOGIN1: the model the user was on when this sign-in was lost, to go back to once it returns. */
  restoreModel?: string;
}

/** The full per-section auth snapshot `/api/auth` returns (mirrored as AuthStatus in bridge.ts). `vault`
 *  (P-VAULT-KEYS.1, ADR-0472) says where saved keys live: custody + state only, never a secret.
 *  `upgradedFrom` (P-AUTH.RELOGIN1): the version the previous engine start ran, when it differs. */
export interface ProviderAuthSnapshot { gateway: ProviderAuth[]; majors: ProviderAuth[]; others: ProviderAuth[]; vault: VaultStatus; upgradedFrom?: string }

/** omp's provider id for Google's official Antigravity CLI (`agy`): the personal AI Pro / Ultra sign-in. */
export const ANTIGRAVITY_LOGIN_ID = "antigravity-cli";

/** Broker logins that put the user's account at risk by the provider's own terms. `omp auth-broker login <id>`
 *  first asks `Type "yes" to accept the risk and continue` on stdin and cancels on anything else, so LUCID may
 *  start one only after the user accepted the warning in the visible UI (the engine enforces it, see
 *  resolveOauthPromptAnswer). `fallbackWarning` is shown only when omp's own text cannot be read;
 *  `urlHost` is the one host the sign-in URL is taken from, so a URL inside the warning prose is never opened. */
export const RISK_GATED_LOGINS: Readonly<Record<string, { fallbackWarning: string; urlHost: string }>> = {
  [ANTIGRAVITY_LOGIN_ID]: {
    fallbackWarning: "Google explicitly supports ACP-compatible editors, but its guidance on third-party coding agents is inconsistent. This provider uses the official agy CLI over ACP with your Antigravity login.",
    urlHost: "accounts.google.com",
  },
};

export function isRiskGatedLogin(oauthId: string): boolean {
  return Object.hasOwn(RISK_GATED_LOGINS, oauthId);
}

/** What the card shows before a risk-gated sign-in starts. `required`: omp will ask for the acceptance.
 *  `source`: "omp" = omp's own `loginRiskWarning` text; "fallback" = omp's text could not be read, so the
 *  fixed copy is shown and the card says so. */
export interface LoginWarning { required: boolean; warning: string; source: "omp" | "fallback" | "none" }

/** omp's exported warning for a built-in login (pi-ai `registry/oauth`), or undefined when it has none.
 *  Imported lazily ON PURPOSE: a static import that fails would stop the whole engine from booting, while a
 *  failed dynamic one lets loginWarningFor show the fixed copy (and say so). */
async function readOmpLoginWarning(oauthId: string): Promise<string | undefined> {
  const oauth = await import("@oh-my-pi/pi-ai/registry/oauth");
  return oauth.loginRiskWarning(oauthId);
}

export async function loginWarningFor(oauthId: string, read: (id: string) => Promise<string | undefined> = readOmpLoginWarning): Promise<LoginWarning> {
  if (!isRiskGatedLogin(oauthId)) return { required: false, warning: "", source: "none" };
  const gated = RISK_GATED_LOGINS[oauthId]!;
  try {
    const text = (await read(oauthId))?.trim();
    return text ? { required: true, warning: text, source: "omp" } : { required: false, warning: "", source: "omp" };
  } catch (e) {
    console.error(`[oauth] could not read omp's login warning for ${oauthId}; showing the fixed copy:`, e);
    return { required: true, warning: gated.fallbackWarning, source: "fallback" };
  }
}

/** The answer to write to the broker's first stdin prompt, or why the login must not start. Plain providers
 *  read no leading prompt (undefined unless the caller sent one); GitHub Copilot's is its Enterprise domain
 *  (blank = github.com). A risk-gated login starts ONLY on `acceptRisk === true` (a boolean the card sends
 *  after the user ticked the box; no other body field counts) and then answers omp's prompt with exactly
 *  "yes". Nothing here ever accepts on the user's behalf. */
export async function resolveOauthPromptAnswer(
  oauthId: string,
  body: { promptAnswer?: unknown; acceptRisk?: unknown },
  read?: (id: string) => Promise<string | undefined>,
): Promise<{ ok: true; answer: string | undefined } | { ok: false; error: string }> {
  if (isRiskGatedLogin(oauthId)) {
    if (body.acceptRisk !== true) return { ok: false, error: "This sign-in needs your explicit acceptance of the account-risk warning first." };
    const w = await loginWarningFor(oauthId, read);
    return { ok: true, answer: w.required ? "yes" : undefined };
  }
  const answer = typeof body.promptAnswer === "string" ? body.promptAnswer : undefined;
  return { ok: true, answer: oauthId === "github-copilot" ? (answer ?? "") : answer };
}

/** The sign-in URL pattern for a broker's output: a complete URL followed by whitespace. A risk-gated login
 *  accepts only its own host, so the warning prose can never supply the page the browser opens. */
export function loginUrlPattern(oauthId: string): RegExp {
  const host = RISK_GATED_LOGINS[oauthId]?.urlHost;
  return host ? new RegExp(`(https://${escapeRegExp(host)}/\\S*?)(?=\\s)`) : /(https?:\/\/\S+?)(?=\s)/;
}

/** `text` as a literal inside a RegExp: every metacharacter, the backslash included, is escaped. */
function escapeRegExp(text: string): string {
  return text.replace(/[\\^$.*+?()[\]{}|/-]/g, "\\$&");
}

// The AskSage gov gateway (ADR-0007): API-key only, key in keys.ASKSAGE_API_KEY. Surfaced ABOVE the
// Providers section in its own card (it routes through an accredited gov proxy, not a direct provider).
export const GATEWAY: Provider[] = [
  { id: "asksage", name: "AskSage · Gov gateway", env: "ASKSAGE_API_KEY", oauthId: "", canOauth: false },
];
// A provider descriptor: primary key `env` (may be "" for OAuth-only providers), the omp broker `oauthId`,
// and optional extra config `fields`. Every string here (env names, oauthId) must match what omp 16.x reads.
export interface Provider {
  id: string; name: string; env: string; oauthId: string; canOauth: boolean; fields?: ProviderField[];
  /** P-PROV.3: a second broker id for the same account that runs a DEVICE-CODE flow (the user types a
   *  short code on the provider's page; no loopback callback). Offered beside the redirect sign-in for
   *  hosts where port 1455 or the browser callback is blocked. Its credential lands under `oauthId`
   *  (omp's `storeCredentialsAs`, mirrored in desktop/device_code.ts). */
  deviceOauthId?: string;
}

// Primary providers (the Providers card): U.S. frontier labs, key or OAuth. omp's broker provider ids
// drive the OAuth path.
export const MAJORS: Provider[] = [
  { id: "openai", name: "OpenAI · ChatGPT", env: "OPENAI_API_KEY", oauthId: "openai-codex", canOauth: true, deviceOauthId: "openai-codex-device" },
  // Google consumer Gemini (AI Studio key). omp 19 removed the Gemini CLI / Code Assist OAuth
  // (`google-gemini-cli`, ADR-0723), so this card is key-only; Workspace / Enterprise accounts use the
  // Google Cloud (Vertex AI) card below.
  { id: "google", name: "Google · Gemini", env: "GEMINI_API_KEY", oauthId: "", canOauth: false },
  // Personal Google AI Pro / Ultra subscriptions (issue #722). omp 19.4.1 signs these in through Google's
  // official Antigravity CLI (`agy`, omp provider id `antigravity-cli`) with no Cloud project. OAuth-only (env
  // ""); the sign-in is gated behind an explicit risk acceptance (RISK_GATED_LOGINS below), so the card is
  // never an API-key path and never auto-accepts. Distinct from the Gemini API key card above and from the
  // Gemini Enterprise (Google Cloud) card below.
  { id: ANTIGRAVITY_LOGIN_ID, name: "Google · Antigravity (AI Pro / Ultra)", env: "", oauthId: ANTIGRAVITY_LOGIN_ID, canOauth: true },
  { id: "anthropic", name: "Anthropic · Claude", env: "ANTHROPIC_API_KEY", oauthId: "anthropic", canOauth: true },
  { id: "xai", name: "xAI · Grok", env: "XAI_API_KEY", oauthId: "xai-oauth", canOauth: true },
  // GitHub Copilot (ADR-0210): omp's `github-copilot` broker runs a device-code OAuth that signs in a
  // Copilot Business/Enterprise (or individual) subscription and enables its model catalog. OAuth-only
  // (env ""), device-flow (the paste-code UI + DEVICE_FLOW_IDS already handle it), and the broker prompts
  // for a GitHub Enterprise domain (blank = github.com) so GHE/self-hosted orgs work too.
  { id: "github-copilot", name: "GitHub · Copilot", env: "", oauthId: "github-copilot", canOauth: true },
  // Azure OpenAI (ADR-0210): no OAuth broker. omp reads AZURE_OPENAI_API_KEY plus a base:
  // either AZURE_OPENAI_RESOURCE_NAME (→ https://<name>.openai.azure.com/openai/v1) or a full
  // AZURE_OPENAI_BASE_URL; API version defaults to "v1"; an optional deployment-name map aliases model
  // ids to Azure deployment names. All ride the same setKey→env→omp seam as any key.
  // ADR-0504: AZURE_OPENAI_AUTH_MODE switches the sign-in to Microsoft Entra ID (the VM's managed identity,
  // optionally a user-assigned one by client id, or the signed-in Azure CLI); harness/omp/azure_entra_extension.ts
  // then signs each request with a short-lived token held in omp's memory, so the key box stays empty.
  { id: "azure", name: "Azure · OpenAI", env: "AZURE_OPENAI_API_KEY", oauthId: "", canOauth: false,
    fields: [
      { env: "AZURE_OPENAI_AUTH_MODE", label: "Sign-in", options: [
        { value: "key", label: "API key" },
        { value: "managed-identity", label: "Microsoft Entra ID: managed identity (Azure VM)" },
        { value: "azure-cli", label: "Microsoft Entra ID: Azure CLI (az login)" },
      ] },
      { env: "AZURE_OPENAI_CLIENT_ID", label: "Managed identity client ID (optional)", placeholder: "user-assigned identity; blank = the VM's system-assigned identity" },
      { env: "AZURE_OPENAI_RESOURCE_NAME", label: "Resource name", placeholder: "my-resource → my-resource.openai.azure.com" },
      { env: "AZURE_OPENAI_BASE_URL", label: "…or full base URL", placeholder: "https://my-resource.openai.azure.com/openai/v1" },
      { env: "AZURE_OPENAI_API_VERSION", label: "API version", placeholder: "v1 (default)" },
      { env: "AZURE_OPENAI_DEPLOYMENT_NAME_MAP", label: "Deployment map (optional)", placeholder: "gpt-4o=my-deploy,o3=my-o3" },
    ] },
  // Gemini Enterprise (ADR-0210) — Google's CURRENT name for the enterprise Gemini backend formerly called
  // "Vertex AI" (omp's provider id is still `google-vertex`; that stays). The enterprise-governed OAuth path
  // is Application Default Credentials: `gcloud auth application-default login` mints a browser-consented
  // refresh token (or use a service-account JSON via GOOGLE_APPLICATION_CREDENTIALS), which omp reads together
  // with the project + location. A GOOGLE_CLOUD_API_KEY is the non-OAuth alternative for the key box.
  //
  // Air-gapped / government (ADR-0372): Gemini also runs INSIDE customer enclaves on Google Distributed
  // Cloud air-gapped (DoD IL5/IL6 provisional authorizations; Secret and Top Secret per Google's
  // il6-gdc-compliance-scope). Those endpoints live at a customer-local hostname signed by the GDC zone's
  // OWN certificate authority, so trusting that CA is a hard prerequisite for ANY private deployment.
  // NODE_EXTRA_CA_CERTS is the Node/Bun-native trust env: it rides the same setKey→env→omp seam (the omp
  // child restarts on save and picks it up at boot; proven with a live self-signed TLS server, see
  // docs/GEMINI-GOV-AIRGAP.md). What LUCID can NOT do yet: point omp's google-vertex provider at the
  // enclave hostname. omp 18 hardcodes `*.googleapis.com` via resolveVertexEndpointHost with no override
  // env; that is an upstream omp ask (invariant 1: extend, never fork). Until it lands, an enclave's
  // OpenAI-compatible endpoint is wired through Local Providers, which take any base URL today.
  { id: "google-vertex", name: "Google Cloud · Gemini Enterprise", env: "GOOGLE_CLOUD_API_KEY", oauthId: "", canOauth: false,
    fields: [
      { env: "GOOGLE_CLOUD_PROJECT", label: "GCP project ID", placeholder: "my-project-123" },
      { env: "GOOGLE_CLOUD_LOCATION", label: "Location", placeholder: "us-central1 (or global)" },
      { env: "GOOGLE_APPLICATION_CREDENTIALS", label: "Service-account JSON (blank = gcloud OAuth / ADC)", placeholder: "/path/to/sa.json, or run: gcloud auth application-default login" },
      { env: "NODE_EXTRA_CA_CERTS", label: "Private CA bundle (air-gapped / GDC zone CA)", placeholder: "/path/to/zone-ca.pem, trust for private Gemini endpoints (GDC air-gapped, NIPRNet+)" },
    ] },
  // Perplexity (Sonar) is U.S.-based. omp supports OAuth too, but its login is interactive email-OTP /
  // the macOS app token — neither works through our non-interactive broker spawn — so we expose the
  // API-key path. canOauth:false hides the dead OAuth button.
  { id: "perplexity", name: "Perplexity · Sonar", env: "PERPLEXITY_API_KEY", oauthId: "perplexity", canOauth: false },
  // Amazon Bedrock: omp's transport self-resolves the AWS credential chain, so a stray ~/.aws profile makes
  // omp list EVERY Bedrock model (six regional Claude variants and more) while nothing in LUCID was ever
  // configured, and each one fails on the first turn. This descriptor is what "configured" means to LUCID:
  // a Bedrock bearer token or an explicit access-key pair saved HERE (a ~/.aws profile is exactly the ambient
  // case, so it is not offered). The picker hides amazon-bedrock/* until a key is set (renderer
  // curatedModels via credentialedProviderIds). Region is optional: omp derives it from the inference profile.
  { id: "amazon-bedrock", name: "Amazon · Bedrock", env: "AWS_BEARER_TOKEN_BEDROCK", oauthId: "", canOauth: false,
    fields: [
      { env: "AWS_ACCESS_KEY_ID", label: "Access key ID", placeholder: "AKIA…", secret: true },
      { env: "AWS_SECRET_ACCESS_KEY", label: "Secret access key", placeholder: "wJalr…", secret: true },
      { env: "AWS_REGION", label: "Region (optional)", placeholder: "us-east-1" },
    ] },
];
// More providers (third-party / non-U.S. / custom aggregators) - gated behind a typed acknowledgment
// in the UI because they route to servers outside U.S. jurisdiction or aggregate many origins.
export const OTHERS: Provider[] = [
  { id: "openrouter", name: "OpenRouter", env: "OPENROUTER_API_KEY", oauthId: "openrouter", canOauth: true },
  { id: "deepseek", name: "DeepSeek", env: "DEEPSEEK_API_KEY", oauthId: "deepseek", canOauth: false },
  { id: "moonshot", name: "Moonshot · Kimi", env: "MOONSHOT_API_KEY", oauthId: "moonshot", canOauth: false },
  // P-PROV.2: native omp open-weight / regional providers (models pre-bundled in omp's catalog, so a saved
  // key surfaces that provider's models). Qwen has a real browser OAuth broker (qwen-portal); GLM (z.ai) and
  // MiniMax authenticate by key only; omp's "login" for them is an api-key paste, so we expose the key path
  // and DON'T render a dead OAuth button (same call the repo already makes for DeepSeek / Moonshot).
  { id: "qwen-portal", name: "Alibaba · Qwen", env: "QWEN_PORTAL_API_KEY", oauthId: "qwen-portal", canOauth: true },
  { id: "zai", name: "Z.AI · GLM", env: "ZAI_API_KEY", oauthId: "", canOauth: false },
  { id: "minimax", name: "MiniMax", env: "MINIMAX_API_KEY", oauthId: "", canOauth: false },
  { id: "groq", name: "Groq", env: "GROQ_API_KEY", oauthId: "", canOauth: false },
  // P-VOICE.1 (ADR-0115): ElevenLabs is a VOICE provider (TTS/STT), not a chat model. It's listed here so
  // the key gets the same masked keySet/last4 plumbing, but the Settings UI renders it in a dedicated
  // "Voice" card (secVoice) and EXCLUDES it from the model-provider list — it never enters the model picker.
  { id: "elevenlabs", name: "ElevenLabs · Voice", env: "ELEVENLABS_API_KEY", oauthId: "", canOauth: false },
  // P-JEV.1 (ADR-0374): TypeSafe is a JUDGMENT provider (Jev / System One answers typed choice / yes-no /
  // score questions), not a chat model: omp's catalog has no providers/typesafe entry on purpose, so it never
  // enters the model picker. Same keySet/last4 plumbing as ElevenLabs, rendered in its own Settings card
  // (secJudgment) and excluded from the model-provider lists. Key-only: omp's `/login typesafe` is a key paste.
  { id: "typesafe", name: "TypeSafe · Jev judgment", env: "TYPESAFE_API_KEY", oauthId: "", canOauth: false },
];

/** One omp vault row, metadata only (the token blob is never read here). */
export interface VaultRow { provider: string; credential_type: string; identity_key: string | null; disabled_cause: string | null }

export function vaultRows(): VaultRow[] {
  const p = join(homedir(), ".omp", "agent", "agent.db");
  if (!existsSync(p)) return [];
  try {
    const db = new Database(p, { readonly: true });
    try { return db.query("select provider, credential_type, identity_key, disabled_cause from auth_credentials").all() as VaultRow[]; }
    finally { db.close(); }
  } catch { return []; }
}

/** P-JEV.2 (ADR-0377): is a TypeSafe key saved, by the same rule the Judgment card's `keySet` pill uses
 *  (the settings slot first, then the process env the omp child inherits). */
export function typesafeKeySet(): boolean {
  return !!((load().keys ?? {})["TYPESAFE_API_KEY"] ?? process.env.TYPESAFE_API_KEY);
}

export function providerAuth(): ProviderAuthSnapshot {
  const rows = vaultRows();
  const keys = load().keys ?? {};
  const valueFor = (env: string): string | undefined => (env ? (keys[env] ?? process.env[env]) : undefined) || undefined;
  const map = (m: Provider): ProviderAuth => {
    const oauth = m.oauthId ? rows.find((r) => r.provider === m.oauthId && r.credential_type === "oauth" && !r.disabled_cause) : undefined;
    const key = valueFor(m.env);
    // Field status: `set` always; secret fields report only last4 (never the value); non-secret config
    // (project id, region, resource name, ADC path) echoes its value so the input pre-fills.
    const fields: ProviderFieldAuth[] | undefined = m.fields?.map((f) => {
      const v = valueFor(f.env);
      return {
        ...f, set: !!v,
        value: v && !f.secret ? String(v) : undefined,
        last4: v && f.secret ? String(v).slice(-4) : undefined,
      };
    });
    return {
      id: m.id, name: m.name, env: m.env, oauthId: m.oauthId, canOauth: m.canOauth,
      ...(m.deviceOauthId ? { deviceOauthId: m.deviceOauthId } : {}),
      ...(isRiskGatedLogin(m.oauthId) ? { riskGated: true as const } : {}),
      oauthActive: !!oauth, oauthIdentity: oauth?.identity_key ?? undefined,
      keySet: !!key, keyLast4: key ? String(key).slice(-4) : undefined,
      ...(fields ? { fields } : {}),
    };
  };
  return { gateway: GATEWAY.map(map), majors: MAJORS.map(map), others: OTHERS.map(map), vault: keyVaultStatus() };
}
