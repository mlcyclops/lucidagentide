// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/scripts/demo_p_model_12_window.ts
//
// P-MODEL.12 (ADR-0828): LUCID's acp_config.yml opens GPT-6.3 Astra's 922K Codex window and nothing else, and keeps
// two omp 19.5 defaults at their pre-19.5 values. The demo loads omp's OWN settings loader with and without the
// overlay, builds omp's real model registry offline, and reads the window omp would run each model with (the same
// `contextWindow` it reports to the status ring).
//
//   1. without the overlay, omp opens openai-codex/gpt-6.3-astra at 272K
//   2. with it, 922K, the documented Codex input maximum
//   3. the overlay moves no other model: GPT-6.2 Astra on Codex, GPT-6.3 Astra on the API, Claude Opus 5.5
//   4. idle compaction and the Claude cache keepalive are on in omp by default and off under the overlay
//
// Run: bun run desktop/scripts/demo_p_model_12_window.ts

import { mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { ModelRegistry } from "@oh-my-pi/pi-coding-agent/config/model-registry";
import { Settings } from "@oh-my-pi/pi-coding-agent/config/settings";
import { AuthStorage } from "@oh-my-pi/pi-coding-agent/session/auth-storage";
import { cfgCompactionIdleEnabled } from "@oh-my-pi/pi-coding-agent/session/context-settings";
import { cfgProvidersAnthropicCacheKeepalive } from "@oh-my-pi/pi-coding-agent/session/settings";

class DemoFailure extends Error {}
const fail = (m: string): never => { throw new DemoFailure(m); };
const ok = (m: string): void => console.log(`   ok - ${m}`);

const ACP_CONFIG = join(import.meta.dir, "..", "..", "harness", "omp", "acp_config.yml");
const CACHE_CONFIG = join(import.meta.dir, "..", "..", "harness", "omp", "cache_config.yml"); // ADR-0868: cache keys moved here
const work = mkdtempSync(join(tmpdir(), "lucid-model12-"));
const agentDir = join(work, "agent");
mkdirSync(agentDir);
const offline = (() => Promise.reject(new Error("offline demo"))) as unknown as typeof fetch;
const MODELS = [
  ["openai-codex", "gpt-6.3-astra"],
  ["openai-codex", "gpt-6.2-astra"],
  ["openai", "gpt-6.3-astra"],
  ["anthropic", "claude-opus-5-5"],
] as const;

async function load(overlay: boolean): Promise<{ windows: Map<string, number | null | undefined>; idle: boolean; keepalive: boolean }> {
  const tag = overlay ? "on" : "off";
  const settings = await Settings.loadReadOnly({ cwd: work, agentDir, configFiles: overlay ? [ACP_CONFIG, CACHE_CONFIG] : [] });
  const auth = await AuthStorage.create(join(work, `auth-${tag}.db`));
  try {
    const registry = new ModelRegistry(auth, join(work, "models.yml"), { settings, cacheDbPath: join(work, `models-${tag}.db`), fetch: offline });
    return {
      windows: new Map(MODELS.map(([provider, id]) => [`${provider}/${id}`, registry.find(provider, id)?.contextWindow])),
      idle: cfgCompactionIdleEnabled.get(settings),
      keepalive: cfgProvidersAnthropicCacheKeepalive.get(settings),
    };
  } finally {
    auth.close(); // Windows cannot remove the work folder while auth.db is open
  }
}

try {
  const before = await load(false);
  const after = await load(true);

  console.log("1) without LUCID's overlay omp opens GPT-6.3 Astra on Codex at its standard window");
  if (before.windows.get("openai-codex/gpt-6.3-astra") !== 272_000) fail(`expected 272000, got ${before.windows.get("openai-codex/gpt-6.3-astra")}`);
  ok("openai-codex/gpt-6.3-astra -> 272000");

  console.log("2) with acp_config.yml it opens the documented Codex input maximum");
  if (after.windows.get("openai-codex/gpt-6.3-astra") !== 922_000) fail(`expected 922000, got ${after.windows.get("openai-codex/gpt-6.3-astra")}`);
  ok("openai-codex/gpt-6.3-astra -> 922000");

  console.log("3) no other model's window moves");
  for (const [provider, id] of MODELS.slice(1)) {
    const key = `${provider}/${id}`;
    if (before.windows.get(key) === undefined) fail(`${key} is missing from omp's offline catalog, so this check would prove nothing`);
    if (after.windows.get(key) !== before.windows.get(key)) fail(`${key} moved from ${before.windows.get(key)} to ${after.windows.get(key)}`);
    ok(`${key} -> ${after.windows.get(key)} with and without the overlay`);
  }

  console.log("4) omp 19.5's new defaults stay at their pre-19.5 values under the overlay");
  if (before.idle !== true || before.keepalive !== true) fail(`expected omp's defaults on (idle ${before.idle}, keepalive ${before.keepalive}), so this check would prove nothing`);
  if (after.idle !== false) fail("compaction.idleEnabled is still on with acp_config.yml");
  ok("compaction.idleEnabled: true by default -> false");
  if (after.keepalive !== false) fail("providers.anthropic.cacheKeepalive is still on with acp_config.yml");
  ok("providers.anthropic.cacheKeepalive: true by default -> false");
  console.log("PASS");
} catch (e) {
  if (!(e instanceof DemoFailure)) throw e;
  console.error(`FAIL: ${e.message}`);
  process.exitCode = 1;
} finally {
  rmSync(work, { recursive: true, force: true });
}
