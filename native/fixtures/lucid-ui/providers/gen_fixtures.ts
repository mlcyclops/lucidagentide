// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Golden fixtures for the Rust port of desktop/renderer/provider_hub.ts and relogin.ts.
// Run from the repo root: bun native/fixtures/lucid-ui/providers/gen_fixtures.ts
// Writes hub.json and relogin.json (inputs + the TS outputs) next to this file.

import type { AuthStatus, ProviderAuth } from "../../../../desktop/renderer/bridge.ts";
import { buildHubSections, configuredProviderCount, credentialedProviderIds, providerConfigured } from "../../../../desktop/renderer/provider_hub.ts";
import { humanModelId, loginChoices, providerShortName, reloginCopy, reloginTargets } from "../../../../desktop/renderer/relogin.ts";

const dir = import.meta.dir;
const prov = (id: string, over: Partial<ProviderAuth> = {}): ProviderAuth =>
  ({ id, name: id, env: `${id.toUpperCase()}_KEY`, oauthId: "", canOauth: false, oauthActive: false, keySet: false, ...over });
const p = (name: string, oauthId: string, extra: Partial<ProviderAuth> = {}): ProviderAuth =>
  ({ id: oauthId, name, env: "", oauthId, canOauth: true, oauthActive: false, keySet: false, ...extra });

const sample = (await Bun.file(`${dir}/auth_sample.json`).json()).data as AuthStatus;

const hubAuths: Record<string, AuthStatus | null> = {
  null: null,
  test_auth: {
    gateway: [prov("asksage")],
    majors: [prov("openai", { canOauth: true, oauthActive: true }), prov("anthropic", { canOauth: true })],
    others: [prov("qwen-portal", { canOauth: true }), prov("zai"), prov("minimax"), prov("elevenlabs", { keySet: true })],
  },
  antigravity: { gateway: [], others: [], majors: [prov("antigravity-cli", { env: "", canOauth: true })] },
  credentialed: {
    gateway: [], others: [],
    majors: [
      prov("anthropic", { oauthActive: true }),
      prov("amazon-bedrock", { fields: [{ env: "AWS_ACCESS_KEY_ID", label: "k", secret: true, set: true }, { env: "AWS_REGION", label: "r", set: true }] }),
      prov("google-vertex", { fields: [{ env: "GOOGLE_CLOUD_PROJECT", label: "p", set: true }] }),
      prov("openai", { keySet: true }),
    ],
  },
  empty: { gateway: [], majors: [], others: [] },
  excluded_only: { gateway: [], majors: [], others: [prov("elevenlabs", { keySet: true }), prov("typesafe", { keySet: true })] },
  fields_unset: { gateway: [], others: [prov("deepseek", { fields: [{ env: "X", label: "x", set: false }] })], majors: [prov("e", { fields: [{ env: "X", label: "x", secret: true, set: false }] })] },
  sample,
};

const configuredCases = [
  prov("a", { oauthActive: true }), prov("b", { keySet: true }), prov("c", { fields: [{ env: "X", label: "x", set: true }] }),
  prov("d"), prov("e", { fields: [{ env: "X", label: "x", set: false }] }), prov("f", { fields: [] }),
];

const hub = {
  configured: configuredCases.map((input) => ({ input, output: providerConfigured(input) })),
  cases: Object.entries(hubAuths).flatMap(([name, auth]) =>
    [false, true].map((ack) => ({
      name: `${name}/ack=${ack}`,
      auth,
      ack,
      sections: buildHubSections(auth, { thirdPartyAck: ack }),
      credentialed: [...credentialedProviderIds(auth)].sort(),
      count: configuredProviderCount(auth),
    }))),
};

const claudeLost = p("Anthropic \u00b7 Claude", "anthropic", { relogin: { reason: "expired" }, restoreModel: "anthropic/claude-opus-5-5" });
const gptLost = p("OpenAI \u00b7 ChatGPT", "openai-codex", { relogin: { reason: "missing" } });
const geminiLost = p("Google \u00b7 Gemini", "google-gemini-cli", { relogin: { reason: "expired" } });
const qwenLost = p("Alibaba \u00b7 Qwen", "qwen-portal", { relogin: { reason: "missing" } });
const auth = (majors: ProviderAuth[], others: ProviderAuth[] = [], gateway: ProviderAuth[] = []): AuthStatus => ({ gateway, majors, others });

const targetCases: { name: string; auth: AuthStatus | null; dismissed: string[] }[] = [
  { name: "null", auth: null, dismissed: [] },
  { name: "signed_in_never", auth: auth([claudeLost, { ...gptLost, oauthActive: true }]), dismissed: [] },
  { name: "dismissed", auth: auth([claudeLost, { ...gptLost, oauthActive: true }]), dismissed: ["anthropic"] },
  { name: "order_majors_others_gateway", auth: auth([claudeLost], [qwenLost], [p("AskSage", "asksage", { relogin: { reason: "missing" } })]), dismissed: [] },
  { name: "sample", auth: sample, dismissed: [] },
];
const choiceCases: { name: string; auth: AuthStatus | null }[] = [
  { name: "null", auth: null },
  {
    name: "test_order",
    auth: auth(
      [p("OpenAI \u00b7 ChatGPT", "openai-codex", { oauthActive: true }), p("Google \u00b7 Gemini", "google-gemini-cli"), claudeLost, p("Azure \u00b7 OpenAI", "", { canOauth: false })],
      [p("OpenRouter", "openrouter"), qwenLost],
    ),
  },
  { name: "sample", auth: sample },
];
const restore = (p: ProviderAuth) => (p.restoreModel ? humanModelId(p.restoreModel) : undefined);
const copyCases: { name: string; targets: ProviderAuth[]; upgradedFrom?: string; restore: boolean }[] = [
  { name: "one_expired_upgrade_restore", targets: [claudeLost], upgradedFrom: "2.5.4-beta.7", restore: true },
  { name: "one_expired_no_restore", targets: [claudeLost], restore: false },
  { name: "one_missing", targets: [gptLost], restore: true },
  { name: "two", targets: [claudeLost, gptLost], restore: false },
  { name: "two_upgrade", targets: [claudeLost, gptLost], upgradedFrom: "2.5.3", restore: true },
  { name: "three", targets: [claudeLost, gptLost, geminiLost], restore: true },
  { name: "empty_targets", targets: [], restore: true },
  { name: "empty_upgraded_from", targets: [claudeLost], upgradedFrom: "", restore: true },
  { name: "no_dot_name", targets: [p("OpenRouter", "openrouter", { relogin: { reason: "expired" } })], restore: true },
];

const relogin = {
  shortName: ["Anthropic \u00b7 Claude", "OpenRouter", "  A \u00b7 B \u00b7  C  ", "\u00b7", ""].map((input) => ({ input, output: providerShortName(input) })),
  humanModelId: [
    "anthropic/claude-opus-5-5", "openai-codex/gpt-6.1-terra", "google-gemini-cli/gemini-3-pro", "claude-sonnet-4-5-20250929",
    "x/GPT-4o", "a/b/deepseek-v3--1", "gpt-5", "qwen3-coder-480b", "model-1.2-3",
  ].map((input) => ({ input, output: humanModelId(input) })),
  targets: targetCases.map((c) => ({ ...c, output: reloginTargets(c.auth, new Set(c.dismissed)).map((x) => x.oauthId) })),
  choices: choiceCases.map((c) => ({ ...c, output: loginChoices(c.auth).map((x) => ({ oauthId: x.provider.oauthId, state: x.state })) })),
  copy: copyCases.map((c) => ({ ...c, output: reloginCopy(c.targets, c.upgradedFrom, c.restore ? restore : () => undefined) })),
};

await Bun.write(`${dir}/hub.json`, JSON.stringify(hub, null, 2) + "\n");
await Bun.write(`${dir}/relogin.json`, JSON.stringify(relogin, null, 2) + "\n");
