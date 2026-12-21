// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// R-07 (#347): CI diff against omp's builtin provider catalog.
//
// omp ships a growing list of builtin providers (the R-07 risk: provider churn routes around sovereignty
// governance). This test pins the sorted id universe from @oh-my-pi/pi-catalog so any omp bump that adds or
// removes a provider FAILS here, forcing a review:
//   - ADDED ids: check them against the sovereignty posture (non-allied providers, gov routing) and the
//     managed models allowlists / the add-on's governance packs before anyone can route to them, then re-pin.
//   - REMOVED ids: a configured managed allowlist or pack that names them silently stops matching;
//     review those policies, then re-pin.
// Runtime-registered providers (the AskSage gov gateway extension, local providers) are OURS and are
// intentionally not part of this pin; the pin covers exactly what upstream ships.
//
// omp 18 dropped the CATALOG_PROVIDERS export; the universe is now the keys of DEFAULT_MODEL_PER_PROVIDER
// (one entry per provider the catalog knows). The first pin (drafted at 16.1.20, 57 ids) is a strict
// subset of this one. Ported to 18.2.10 with these 23 providers ADDED since that draft, pending the
// sovereignty review above: abliteration, aiand, alibaba-token-plan, baseten, bedrock-mantle, charm-hyper,
// cline-pass, commandcode, coreweave, deepinfra, gitlab-duo-agent, gmi-cloud, local, meta, muse-code, novita,
// siliconflow, siliconflow-cn, singularityapi-dev, singularityapi-tech, typesafe, web, yolo-auto.
//
// 18.2.10 -> 18.4.4 (P-MODEL.6) ADDED two, reviewed with the operator (2026-09-30):
//   - stepfun: StepFun, China-origin (ids `step-3.5-flash`, `step-3.7-flash`, `step-5-preview`, ...). Gated
//     behind the China-origin ACKNOWLEDGE (`isChinaModel` in desktop/renderer/model_families.ts matches the
//     provider and `step-<digit>` ids), never a fresh-install default, never resolvable in lockdown.
//   - apple: Apple Foundation Models, on-device and keyless (macOS 27+, Apple silicon, ids discovered at
//     runtime). No egress, so no sovereignty exposure; listed on macOS builds only, never on Windows or
//     Linux (`providerAllowedOnPlatform` in desktop/renderer/model_families.ts).
//
// 18.4.4 -> 18.8.6 (P-MODEL.7) ADDED three, reviewed 2026-10-08:
//   - factory-droid: Factory (U.S.) Droid's model registry behind a WorkOS device-code login; it proxies
//     Claude, GPT and Gemini upstreams. Allied-origin aggregator, same posture as cursor/devin: listed,
//     no gate, routed by the user's own Factory account.
//   - helmcode: Helmcode (EU-hosted OpenAI-compatible gateway, API key). Its plan models are open-weight
//     China-origin ids resold as bare names (`deepseek-v4-flash`, `glm5.3`, `qwen3.6`) beside `gemma4` and
//     frontier resales. Gated per MODEL, not per provider: `isChinaModel` grew a `glm<digit>` tail so the
//     hyphen-less `glm5.3` lands behind the ACKNOWLEDGE like every other GLM spelling.
//   - snowflake: Snowflake Cortex (U.S.), Claude in the customer's own Snowflake account via Snowflake
//     OAuth (PKCE, loopback 54551). Tenant-hosted allied provider, no gate.
//
// 18.8.6 -> 18.18.6 (P-MODEL.10, ADR-pending) ADDED seven, removed none, reviewed 2026-11-10:
//   - cloudflare-workers-ai: Cloudflare (U.S.) Workers AI, API token + account id; default is the Clef
//     System One judge (`@cf/cloudflare/clef`). Allied host; any open-weight China-origin id it serves is
//     gated per MODEL by `isChinaModel`, like every other host.
//   - coralbricks: CoralBricks inference gateway, open-weight models only (default `glm-5.3-fast`,
//     `deepseek-v4.1-flash-fast`). Every bundled id is China-origin and already behind the ACKNOWLEDGE via
//     `isChinaModel` (`glm-<digit>`, `deepseek`); no provider-level gate needed.
//   - inception: Inception Labs (U.S.) Mercury diffusion models. Allied first-party, no gate.
//   - modular: Modular (U.S.) MAX serving of open-weight models (default `google/gemma-4-31b-it`). Allied
//     host, per-model gate as above.
//   - otari: OpenAI-compatible gateway whose roster is the workspace's own enabled upstreams (ids
//     `<upstream>/<model>`, nothing bundled). Same posture as openrouter: listed, per-model gate.
//   - sambanova: SambaNova Cloud (U.S.), open-weight models (default `gpt-oss-120b`). Allied host,
//     per-model gate.
//   - scaleway: Scaleway (France, EU) serverless inference (default `glm-5.3`). Allied host; its GLM /
//     Qwen / DeepSeek ids sit behind the ACKNOWLEDGE through `isChinaModel`.
//
// 18.18.6 -> 18.21.0 (issue #634, ADR-0608) ADDED five, removed none, reviewed 2026-11-17:
//   - antigravity-cli: Google's own Antigravity CLI (`agy acp`, base `antigravity.google`) run as a local
//     ACP subprocess under the user's Google login. Its roster is Gemini 4 / 3.8, Claude Opus and Sonnet
//     5.5 and GPT-OSS 120B. Allied first-party route, the same posture as google-antigravity: no gate.
//   - chutes: Chutes serverless open-weight host (`llm.chutes.ai`, API key, discovered roster). Its
//     default `deepseek-ai/DeepSeek-V4-Flash-0731-TEE` and every DeepSeek / Qwen / GLM / Kimi id it
//     serves match `isChinaModel`, so they sit behind the ACKNOWLEDGE; gated per MODEL like every host.
//   - liquid: Liquid AI judge models (`d1.1`, `d1-ultra`, base `api.liquid.ai`). Every model is
//     `kind "judge"` with tools off: reachable only from a judge role chain the user points at it with
//     LIQUID_API_KEY. Not in omp's default judge chain and never a chat model. No gate.
//   - modal: Modal proxy-token gateway to the user's OWN deployments (`MODAL_PROXY_TOKEN`, discovered
//     endpoint ids `<workspace>--<app>.<region>.modal.direct`). The default id serves Kimi and matches
//     `isChinaModel`. Same posture as otari: listed, per-model gate, which reads the endpoint name, so a
//     deployment that hides its model family in its name is the residual the managed allowlist covers.
//   - nace: Nace Drex judge models (`drex-max-v1.1`, `drex-max-finance`, `drex-v2.0`, base
//     `console.nace.ai`). Judge-only like liquid (tools off, NACE_API_KEY, not in the default chain).
//     No gate.
//
// 18.21.0 -> 19.4.1 (P-OMP.1941, ADR-0723) ADDED six, REMOVED two, reviewed 2026-12-02:
//   - arkanecloud: open-weight inference host (API key, discovered roster). Its default
//     `deepseek-ai/DeepSeek-V4-Flash` and every DeepSeek / Qwen / GLM / Kimi id match `isChinaModel`, so
//     they sit behind the ACKNOWLEDGE; gated per MODEL like every host.
//   - bifrost: Bifrost, a self-hosted OpenAI-compatible gateway whose roster is the operator's own
//     upstreams (discovered `<upstream>/<model>` ids). Same posture as litellm / otari: listed, per-model gate.
//   - kimi-code-global: Moonshot's Kimi Code for accounts outside mainland China (`api.kimi.ai`, ids `k3`,
//     `k3.1-pro`, `kimi-for-coding`). China-origin vendor: the picker tests the `provider/id` value, so
//     every id (bare `k3` included) matches `isChinaModel` through the `kimi` provider prefix and sits
//     behind the ACKNOWLEDGE; never a default, never resolvable in lockdown.
//   - kiro: Amazon's (U.S.) Kiro, signed in through AWS Identity Center, Builder ID, Google or GitHub, with
//     a discovered `kiro/<model>` roster. Allied first-party route, the same posture as github-copilot: no gate.
//   - refuseless: a host of "abliterated" open-weight models (refusal training removed; ids such as
//     `glm-5.3-abliterated`, `deepseek-v4.1-flash-abliterated`, `gemma-4-26b-storyteller`). Same posture as
//     the `abliteration` provider pinned at 18.2.10: listed, China-origin ids gated per model. The
//     scanner and approval gates do not depend on the model refusing anything.
//   - verda: Verda inference (`inference.verda.com`, ids `kimi-k3-1-pro`, `deepseek-4-1-flash-1017`), every
//     bundled id China-origin and behind the ACKNOWLEDGE.
//   - REMOVED google-antigravity (paused upstream) and google-gemini-cli (the Gemini CLI / Code Assist OAuth):
//     no LUCID allowlist or pack names them. The Gemini card in desktop/auth_status.ts lost its OAuth
//     button and is key-only; an old stored `google-gemini-cli` login shows as an orphaned login to remove.
//
// 19.4.1 -> 19.4.10 (P-ULTRA.1, ADR-0808) ADDED two, REMOVED none, reviewed 2026-12-10:
//   - google-ai-ultra: Gemini on a PERSONAL Google AI Ultra plan through Google's per-user quota method, signed
//     in with omp's Google-allowlisted Desktop OAuth client (Google's third-party coding-agent pilot, through
//     2027-01-09). U.S. first-party route, no origin gate. Requests follow the Gemini API Unpaid Services
//     Terms (Google may use and review prompts and code), so LUCID's card asks for its own acceptance before
//     the sign-in starts (desktop/auth_status.ts), and its models are never routable under CUI lockdown
//     (not AskSage-routed, not an enclave provider) and the sign-in itself is refused there.
//   - minimax-cn: MiniMax's mainland-China endpoint. China-origin vendor: every `minimax-cn/<id>` value
//     matches `isChinaModel` through the `minimax` provider prefix and sits behind the ACKNOWLEDGE; never a
//     default, never resolvable in lockdown.
//
// 19.4.10 -> 19.6.0 (P-MODEL.12, ADR-0828, GPT-6.3 Astra) ADDED one, REMOVED none, reviewed 2026-12-13:
//   - coralbricks-subscription: CoralBricks' flat-rate plan (`CORAL_SUBSCRIPTION_KEY`, one request at a time),
//     the same gateway as `coralbricks`. Bundled ids `deepseek-v4.1-flash-value` (the default),
//     `deepseek-v4.1-flash-abliterated` and `amazon-ergo-1.0-value`: both DeepSeek ids match `isChinaModel`
//     and sit behind the ACKNOWLEDGE, never a default; Amazon Ergo is U.S.-origin. No provider-level gate.
//
// 19.6.0 -> 19.8.7 (P-MODEL.13, ADR-0837, Claude Opus 5.6 and Sonnet 5.6) ADDED three, REMOVED one, reviewed
// 2026-12-21:
//   None of the three has a LUCID provider card (desktop/auth_status.ts), so LUCID offers no sign-in for them;
//   their models list only when the user sets the key outside LUCID. None is an AskSage or enclave route, and
//   no DEFAULT_MODEL_PREFERENCE entry matches the `sarvam-*` or `subq-*` ids.
//   - sarvam: Sarvam AI's Token Factory (`SARVAM_API_KEY`, api.sarvam.ai), an Indian vendor serving its own
//     `sarvam-*` models. Not China-origin.
//   - stencil: omp's own hosted services account (stencil.so, OAuth), whose model provider resells other
//     vendors' models (`anthropic/claude-opus-5-6` among them), an aggregator like openrouter.
//   - subq: SubQ (`SUBQ_API_KEY`, api.subq.ai), its own `subq-*` models. No origin gate.
//   - REMOVED factory-droid (dropped upstream in omp 19.8.3): no LUCID allowlist, pack or provider card names it.

import { expect, test } from "bun:test";
import { DEFAULT_MODEL_PER_PROVIDER } from "@oh-my-pi/pi-catalog";

// Pinned universe at @oh-my-pi/pi-catalog 19.8.7 (the exact version package.json pins). Sorted, 106 ids.
const PINNED_PROVIDER_IDS = [
	"abliteration", "aiand", "aimlapi", "alibaba-coding-plan", "alibaba-token-plan", "amazon-bedrock",
	"anthropic", "antigravity-cli", "apple", "arkanecloud", "azure", "baseten", "bedrock-mantle", "bifrost", "cerebras", "charm-hyper", "chutes", "cline-pass",
	"cloudflare-ai-gateway", "cloudflare-workers-ai", "commandcode", "coralbricks", "coralbricks-subscription", "coreweave", "cursor", "deepinfra", "deepseek", "devin",
	"firepass", "fireworks", "github-copilot", "gitlab-duo", "gitlab-duo-agent", "gmi-cloud", "google",
	"google-ai-ultra", "google-vertex", "groq", "helmcode", "huggingface", "inception", "kilo",
	"kimi-code", "kimi-code-global", "kiro", "liquid", "litellm", "lm-studio", "local", "meta", "minimax", "minimax-cn", "minimax-code", "minimax-code-cn",
	"mistral", "modal", "modular", "moonshot", "muse-code", "nace", "nanogpt", "novita", "nvidia", "ollama", "ollama-cloud", "openai",
	"openai-codex", "opencode-go", "opencode-zen", "openrouter", "otari", "qianfan", "qwen-portal", "refuseless", "sakana",
	"sambanova", "sarvam", "scaleway", "siliconflow", "siliconflow-cn", "singularityapi-dev", "singularityapi-tech", "snowflake", "stencil", "stepfun", "subq", "synthetic", "together",
	"typesafe", "umans", "venice", "vercel-ai-gateway", "verda", "vllm", "wafer-serverless", "web", "xai",
	"xai-oauth", "xiaomi", "xiaomi-token-plan-ams", "xiaomi-token-plan-cn", "xiaomi-token-plan-sgp",
	"yolo-auto", "zai", "zenmux", "zhipu-coding-plan",
] as const;

test("omp's builtin provider catalog matches the R-07 pin (review + re-pin on drift)", () => {
	const live = Object.keys(DEFAULT_MODEL_PER_PROVIDER).sort();
	const pinned = new Set<string>(PINNED_PROVIDER_IDS);
	const liveSet = new Set(live);
	const added = live.filter((id) => !pinned.has(id));
	const removed = PINNED_PROVIDER_IDS.filter((id) => !liveSet.has(id));
	if (added.length || removed.length) {
		throw new Error(
			`omp's builtin provider catalog drifted from the R-07 pin.\n` +
				`  added:   ${added.join(", ") || "(none)"}\n` +
				`  removed: ${removed.join(", ") || "(none)"}\n` +
				`Review additions against the sovereignty posture (managed models allowlists, the add-on's ` +
				`governance classification packs) and removals against any policy that names them, then update ` +
				`PINNED_PROVIDER_IDS in this file.`,
		);
	}
	expect(live.length).toBe(PINNED_PROVIDER_IDS.length);
});

test("every catalog provider id is a non-empty string (the pin's comparison key is sound)", () => {
	for (const id of Object.keys(DEFAULT_MODEL_PER_PROVIDER)) {
		expect(typeof id).toBe("string");
		expect(id.length).toBeGreaterThan(0);
	}
});
