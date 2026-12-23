// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/cred_env.ts (fake values only). gen.ts calls the default export with its `add`.

import { credEnvPlan, creatorTargetEnvName, type EmbeddingsAuth } from "../../../../desktop/cred_env.ts";
import type { Add } from "./gen.ts";

// A null value is a ref that is listed but reads as null; "!" is a ref whose read throws.
type Plan = { creds: Record<string, string | null>; refsThrow?: boolean; embeddings: EmbeddingsAuth | null };

const ALL = { figma_pat: "fake-figma", git_pat: "fake-git", git_pat_github_com: "fake-gh", meeting_hub_token: "fake-hub", embed: "fake-embed", other: "fake-other" };
const EMBED = { enabled: true, authKind: "bearer", vaultRef: "embed" };

export default function credEnvCases(add: Add): void {
  const plans: Plan[] = [
    { creds: {}, embeddings: null }, { creds: ALL, embeddings: EMBED }, { creds: ALL, embeddings: null }, { creds: ALL, embeddings: { ...EMBED, authKind: "apikey" } },
    { creds: ALL, embeddings: { ...EMBED, authKind: "basic" } }, { creds: ALL, embeddings: { ...EMBED, enabled: false } }, { creds: ALL, embeddings: { enabled: true, authKind: "bearer" } },
    { creds: { ...ALL, "": "fake-empty" }, embeddings: { ...EMBED, vaultRef: "" } }, { creds: { figma_pat: "", git_pat: null, meeting_hub_token: "!" }, embeddings: EMBED },
    { creds: ALL, refsThrow: true, embeddings: EMBED }, { creds: { git_pat_: "fake", "git_pat_!!": "fake", "git_pat_A.b-C": "fake-caps", git_pat_gitlab_com: "!" }, embeddings: null },
    { creds: { git_pat_a_b: "first", "git_pat_A_B": "second" }, embeddings: null }, { creds: { embed: "fake-embed" }, embeddings: { ...EMBED, vaultRef: "gone" } },
  ];
  plans.forEach((p, i) => add("cred_env_plan", `${i}`, p, (v) => credEnvPlan({
    refs: () => { if (v.refsThrow) throw new Error("locked"); return Object.keys(v.creds); },
    read: (ref) => { const value = v.creds[ref] ?? null; if (value === "!") throw new Error("locked"); return value; },
  }, v.embeddings)));

  const refs = ["", "cred_apikey_1", "a-b.c d", "UPPER_0", "\u00e9", "\u00df", "\ufb01", "a\ud83d\ude00b", "\u0131", "\u017f", "x/y\\z", "\u4e2d", "tab\t"];
  refs.forEach((r, i) => add("creator_target_env_name", `${i}`, r, creatorTargetEnvName));
}
