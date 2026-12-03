// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-PROV.1 (ADR-0210): first-party enterprise providers. Asserts the descriptor set (Azure OpenAI, GitHub
// Copilot OAuth, Google Vertex / Gemini Enterprise, + the Gemini-CLI enterprise project field) and that
// providerAuth() reports each extra config field's status: secret fields masked to last4, non-secret config
// (project id, resource name, location) echoed back so the Settings inputs pre-fill.

import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { AZURE_AUTH_MODE_ENV, AZURE_AUTH_MODES, AZURE_CLIENT_ID_ENV } from "../harness/omp/azure_entra.ts";
import { ANTIGRAVITY_LOGIN_ID, isRiskGatedLogin, loginUrlPattern, loginWarningFor, MAJORS, providerAuth, resolveOauthPromptAnswer, RISK_GATED_LOGINS, type Provider } from "./auth_status.ts";

const find = (id: string): Provider | undefined => MAJORS.find((m) => m.id === id);
const fieldEnvs = (p: Provider | undefined): string[] => (p?.fields ?? []).map((f) => f.env);

describe("provider descriptors (ADR-0210)", () => {
  test("GitHub Copilot is an OAuth-only major (no key env, device-flow broker id)", () => {
    const cp = find("github-copilot");
    expect(cp).toBeDefined();
    expect(cp!.oauthId).toBe("github-copilot");
    expect(cp!.canOauth).toBe(true);
    expect(cp!.env).toBe(""); // OAuth-only → no primary key input
    expect(cp!.fields ?? []).toHaveLength(0);
  });

  test("Azure OpenAI: key + the omp-read config envs", () => {
    const az = find("azure");
    expect(az).toBeDefined();
    expect(az!.env).toBe("AZURE_OPENAI_API_KEY");
    expect(az!.canOauth).toBe(false);
    const envs = fieldEnvs(az);
    expect(envs).toContain("AZURE_OPENAI_RESOURCE_NAME");
    expect(envs).toContain("AZURE_OPENAI_BASE_URL");
    expect(envs).toContain("AZURE_OPENAI_API_VERSION");
  });

  test("Azure OpenAI (ADR-0504): the Sign-in choice offers exactly the modes the engine accepts, key first", () => {
    const az = find("azure");
    const mode = az?.fields?.find((f) => f.env === AZURE_AUTH_MODE_ENV);
    expect(mode?.options?.map((o) => o.value)).toEqual([...AZURE_AUTH_MODES]);
    expect(mode?.options?.[0]?.value).toBe("key"); // unset = key, omp's unchanged default
    expect(mode?.secret).toBeUndefined();
    const clientId = az?.fields?.find((f) => f.env === AZURE_CLIENT_ID_ENV);
    expect(clientId).toBeDefined();
    expect(clientId?.secret).toBeUndefined(); // an identity's client id is not a credential
  });

  test("Google Vertex (Gemini Enterprise): key OR ADC (project + location + credentials)", () => {
    const vx = find("google-vertex");
    expect(vx).toBeDefined();
    expect(vx!.env).toBe("GOOGLE_CLOUD_API_KEY"); // omp's Vertex api-key env (NOT the markdown's VERTEX_API_KEY)
    const envs = fieldEnvs(vx);
    expect(envs).toContain("GOOGLE_CLOUD_PROJECT");
    expect(envs).toContain("GOOGLE_CLOUD_LOCATION");
    expect(envs).toContain("GOOGLE_APPLICATION_CREDENTIALS");
  });

  test("the Gemini card is key-only: omp 19 has no Gemini CLI OAuth to offer", () => {
    const g = find("google");
    expect(g).toBeDefined();
    expect(g!.canOauth).toBe(false);
    expect(g!.oauthId).toBe("");
  });

  test("issue #722: personal AI Pro / Ultra has its own Antigravity card, distinct from the key and Enterprise cards", () => {
    const ag = find("antigravity-cli");
    expect(ag).toBeDefined();
    expect(ag!.oauthId).toBe("antigravity-cli"); // omp's provider id, so the vault row and its models line up
    expect(ag!.oauthId).toBe(ANTIGRAVITY_LOGIN_ID);
    expect(ag!.canOauth).toBe(true);
    expect(ag!.env).toBe(""); // OAuth-only: no key box
    expect(ag!.fields ?? []).toHaveLength(0); // no Cloud project field for personal accounts
    expect(ag!.name).toContain("Antigravity");
    expect(ag!.name).toContain("AI Pro / Ultra");
    expect(ag!.name).not.toContain("\n");
    expect(ag!.name).not.toBe(find("google")!.name);
    expect(ag!.name).not.toBe(find("google-vertex")!.name);
    expect(find("google-vertex")).toBeDefined(); // Workspace / Enterprise keeps its own card
  });
});

describe("risk-gated sign-in (issue #722)", () => {
  const OMP_TEXT = "Google explicitly supports ACP-compatible editors, but its guidance is inconsistent.";
  const reads = (text: string | undefined) => async () => text;
  const throws = async (): Promise<string | undefined> => { throw new Error("module not found"); };

  test("Antigravity is gated; ordinary providers are not", () => {
    expect(isRiskGatedLogin("antigravity-cli")).toBe(true);
    for (const id of ["openai-codex", "anthropic", "xai-oauth", "github-copilot", "toString", "__proto__"]) expect(isRiskGatedLogin(id)).toBe(false);
  });

  test("/api/auth marks exactly the gated card so the renderer needs no id list", () => {
    const a = providerAuth();
    const gated = [...a.gateway, ...a.majors, ...a.others].filter((p) => p.riskGated).map((p) => p.id);
    expect(gated).toEqual(["antigravity-cli"]);
  });

  test("the card gets omp's own warning text, trimmed, and is told acceptance is required", async () => {
    expect(await loginWarningFor("antigravity-cli", reads(`  ${OMP_TEXT}\n`))).toEqual({ required: true, warning: OMP_TEXT, source: "omp" });
  });

  test("when omp's text cannot be read the fixed copy is shown and labeled as the fallback", async () => {
    const w = await loginWarningFor("antigravity-cli", throws);
    expect(w.source).toBe("fallback");
    expect(w.required).toBe(true);
    expect(w.warning).toBe(RISK_GATED_LOGINS["antigravity-cli"]!.fallbackWarning);
  });

  test("when omp reports no warning, omp will not prompt: nothing is required", async () => {
    expect(await loginWarningFor("antigravity-cli", reads(undefined))).toEqual({ required: false, warning: "", source: "omp" });
  });

  test("an ungated provider has no warning and the reader is never asked", async () => {
    let asked = false;
    const w = await loginWarningFor("openai-codex", async () => { asked = true; return OMP_TEXT; });
    expect(asked).toBe(false);
    expect(w).toEqual({ required: false, warning: "", source: "none" });
    // The id comes from a query string: object-prototype names are not gated logins either.
    expect(await loginWarningFor("__proto__", reads(OMP_TEXT))).toEqual({ required: false, warning: "", source: "none" });
  });

  test("consent gate: no acceptance means no login, whatever else the body carries", async () => {
    for (const body of [{}, { acceptRisk: false }, { acceptRisk: "true" }, { acceptRisk: 1 }, { acceptRisk: undefined }, { promptAnswer: "yes" }, { promptAnswer: "yes", acceptRisk: "yes" }]) {
      const r = await resolveOauthPromptAnswer("antigravity-cli", body, reads(OMP_TEXT));
      expect(r.ok).toBe(false);
      if (!r.ok) expect(r.error).toContain("acceptance");
    }
  });

  test("consent gate: an explicit acceptance answers omp's risk prompt with exactly yes", async () => {
    expect(await resolveOauthPromptAnswer("antigravity-cli", { acceptRisk: true }, reads(OMP_TEXT))).toEqual({ ok: true, answer: "yes" });
    // The fallback copy is still a warning omp will ask about, so acceptance still answers it.
    expect(await resolveOauthPromptAnswer("antigravity-cli", { acceptRisk: true }, throws)).toEqual({ ok: true, answer: "yes" });
    // A client-sent promptAnswer never replaces the engine's own answer.
    expect(await resolveOauthPromptAnswer("antigravity-cli", { acceptRisk: true, promptAnswer: "no" }, reads(OMP_TEXT))).toEqual({ ok: true, answer: "yes" });
  });

  test("consent gate: accepted, but omp asks nothing, so no stray line is written to its stdin", async () => {
    expect(await resolveOauthPromptAnswer("antigravity-cli", { acceptRisk: true }, reads(undefined))).toEqual({ ok: true, answer: undefined });
  });

  test("other providers keep today's prompt answers (Copilot's domain defaults to blank)", async () => {
    expect(await resolveOauthPromptAnswer("openai-codex", {})).toEqual({ ok: true, answer: undefined });
    expect(await resolveOauthPromptAnswer("github-copilot", {})).toEqual({ ok: true, answer: "" });
    expect(await resolveOauthPromptAnswer("github-copilot", { promptAnswer: "ghe.example.com" })).toEqual({ ok: true, answer: "ghe.example.com" });
    // acceptRisk is meaningless for them and never turns into an answer.
    expect(await resolveOauthPromptAnswer("anthropic", { acceptRisk: true })).toEqual({ ok: true, answer: undefined });
  });

  test("the Antigravity sign-in URL comes from accounts.google.com only, never from the warning prose", () => {
    const re = loginUrlPattern("antigravity-cli");
    const out = `⚠ Antigravity CLI: use at your own risk\n\nSee https://example.com/terms for details.\n\nOpen this URL in your browser:\nhttps://accounts.google.com/o/oauth2/v2/auth?client_id=x&state=y\n\n`;
    expect(re.exec(out)?.[1]).toBe("https://accounts.google.com/o/oauth2/v2/auth?client_id=x&state=y");
    expect(re.exec("Open https://evil.example/?u=https://accounts.google.com.evil.example/x \n")).toBeNull();
    expect(re.exec("http://accounts.google.com/o/oauth2 \n")).toBeNull();
    // Everyone else keeps the generic first-URL rule.
    expect(loginUrlPattern("openai-codex").exec("go https://auth.openai.com/x \n")?.[1]).toBe("https://auth.openai.com/x");
  });
});

describe("providerAuth() field reporting", () => {
  const touched: string[] = [];
  const setEnv = (k: string, v: string) => { touched.push(k); process.env[k] = v; };
  afterEach(() => { for (const k of touched.splice(0)) delete process.env[k]; });
  // Machine-state isolation: providerAuth() reads load().keys FIRST (persisted settings shadow
  // process.env by design), so a developer whose real lucid-gui.json saves e.g. GOOGLE_CLOUD_PROJECT
  // would watch these env-driven assertions fail. Point the store at a file that does not exist:
  // load() then yields {} and the env values under test are the only input.
  beforeEach(() => setEnv("LUCID_GUI_SETTINGS_FILE", join(tmpdir(), "lucid-gui-does-not-exist.json")));

  test("secret key masks to last4; non-secret config echoes its value", () => {
    setEnv("AZURE_OPENAI_API_KEY", "sk-azure-SECRET-9animal7"); // secret primary key
    setEnv("AZURE_OPENAI_RESOURCE_NAME", "contoso-openai");     // non-secret config
    const az = providerAuth().majors.find((m) => m.id === "azure");
    expect(az).toBeDefined();
    expect(az!.keySet).toBe(true);
    expect(az!.keyLast4).toBe("mal7"); // last 4 of the key, never the whole thing
    const resField = az!.fields?.find((f) => f.env === "AZURE_OPENAI_RESOURCE_NAME");
    expect(resField?.set).toBe(true);
    expect(resField?.value).toBe("contoso-openai"); // echoed (non-secret) so the input pre-fills
    expect(resField?.last4).toBeUndefined();
    const unsetField = az!.fields?.find((f) => f.env === "AZURE_OPENAI_BASE_URL");
    expect(unsetField?.set).toBe(false);
    expect(unsetField?.value).toBeUndefined();
  });

  test("an Entra sign-in with no key reports the chosen mode and client id, and the card reads configured", () => {
    setEnv("AZURE_OPENAI_AUTH_MODE", "managed-identity");
    setEnv("AZURE_OPENAI_CLIENT_ID", "0b6f1a52-3c1d-4e8f-9a7b-2d4c6e8f0a1b");
    const az = providerAuth().majors.find((m) => m.id === "azure")!;
    expect(az.keySet).toBe(false);
    expect(az.fields?.find((f) => f.env === "AZURE_OPENAI_AUTH_MODE")?.value).toBe("managed-identity");
    expect(az.fields?.find((f) => f.env === "AZURE_OPENAI_CLIENT_ID")?.value).toBe("0b6f1a52-3c1d-4e8f-9a7b-2d4c6e8f0a1b");
    expect(az.fields?.some((f) => f.set)).toBe(true); // provStatusBadges: "configured", not "not set"
  });
});
