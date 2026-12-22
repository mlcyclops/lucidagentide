// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/judgment_policy.ts. writeJudgmentOverlay is not here (file I/O; it writes
// exactly judgmentOverlayYaml(chain), which is covered).

import { jevActive, judgeChain, judgmentOverlayYaml, parseJudgmentProvider, resolveJudgmentProvider, type JudgmentProvider } from "../../../../desktop/judgment_policy.ts";

type Case = { input: unknown; output: unknown };
const PROVIDERS: JudgmentProvider[] = ["none", "auto", "typesafe", "llm"];
// Rust takes Option<&str>: only strings and null are representable (a non-string is null there).
const RAW: (string | null)[] = [null, "", "none", "auto", "typesafe", "llm", "TYPESAFE", " llm", "llm ", "Auto", "jev", "ñone", "typesafe/jev-latest"];

export default function cases(): Record<string, Case[]> {
  const out: Record<string, Case[]> = {};
  out.parseJudgmentProvider = RAW.map((v) => ({ input: { v }, output: parseJudgmentProvider(v ?? undefined) }));
  out.resolveJudgmentProvider = RAW.flatMap((stored) => [false, true].map((locked) => ({
    input: { stored, locked },
    output: resolveJudgmentProvider(stored ?? undefined, locked),
  })));
  out.jevActive = PROVIDERS.flatMap((effective) => [false, true].map((keySet) => ({ input: { effective, keySet }, output: jevActive(effective, keySet) })));
  const localsSets: string[][] = [[], ["dgx-spark/glm-5.3-flash", "ollama/qwen3"], ["a/b", "a/b", ""], ["typesafe/jev-latest", "x/y"], ["ü/模型"]];
  const chats = ["", "anthropic/claude-fable-5-1", "dgx-spark/glm-5.3-flash", "typesafe/jev-latest"];
  out.judgeChain = [];
  for (const effective of PROVIDERS) for (const keySet of [false, true]) for (const locals of localsSets) for (const chatModel of chats) {
    const input = { effective, keySet, locals, chatModel };
    out.judgeChain.push({ input, output: judgeChain(input) });
  }
  const chains: string[][] = [[], ["typesafe/jev-latest"], ["a/b", "c/d", "e/f"], ["quote\"d", "back\\slash"], ["ü/模型", "emoji/😀"], [""], ["new\nline", "tab\t"], ["\u0001ctl"], ["lucid-none/none"], ["x".repeat(500)]];
  out.judgmentOverlayYaml = chains.map((chain) => ({ input: { chain }, output: judgmentOverlayYaml(chain) }));
  return out;
}
