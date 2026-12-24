// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/oauth_relogin.ts. gen.ts calls the default export with its `add`.

import { LUCID_INACTIVE_CAUSE } from "../../../../desktop/account_policy.ts";
import type { ProviderAuth, ProviderAuthSnapshot } from "../../../../desktop/auth_status.ts";
import { annotateRelogin, clearDisplaced, forgetOauth, modelProvider, observeOauth, reloginNeed, type OauthMemory, type VaultRowLite } from "../../../../desktop/oauth_relogin.ts";
import type { Add } from "./gen.ts";

type Card = { oauthId: string; canOauth: boolean; oauthActive: boolean };
type Scene = { cards: Card[]; rows: VaultRowLite[]; memory: OauthMemory; current: string[]; ids: string[] };

const CAUSES: Array<string | null> = [
  null, "", LUCID_INACTIVE_CAUSE, "deleted by user", "Logged OUT", "logout", "auth-broker refresh failed: x", "INVALID_GRANT", "invalid_token", "Revoked",
  "unauthorised", "Unauthorized", "token expired", "rate limited", `expired ${"x".repeat(230)}\u{1f600}tail`, `refresh failed ${"y".repeat(400)}`, "revo\u212aed",
];
const IDS = ["", "anthropic", "openai-codex", "xai-oauth"];
const MODELS = ["", "anthropic/claude", "openai-codex/gpt", "xai-oauth/grok", "/x", "plain", "anthropic/a/b"];

// Deterministic pseudo-random scenes: every branch turns on which rows, memory and cards meet.
function scenes(count: number): Scene[] {
  let seed = 11;
  const next = (n: number): number => {
    seed = (seed * 48271) % 2147483647;
    return seed % n;
  };
  const pick = <T>(list: readonly T[]): T => list[next(list.length)]!;
  const some = <T>(max: number, make: () => T): T[] => Array.from({ length: next(max + 1) }, make);
  return Array.from({ length: count }, () => {
    const displaced: Record<string, string> = {};
    for (const id of some(2, () => pick(IDS))) displaced[id] = pick(MODELS);
    return {
      cards: some(3, () => ({ oauthId: pick(IDS), canOauth: next(4) > 0, oauthActive: next(3) === 0 })),
      rows: some(3, () => ({ provider: pick(IDS), credential_type: next(5) === 0 ? "api_key" : "oauth", disabled_cause: pick(CAUSES) })),
      memory: { seen: some(3, () => pick(IDS)), displaced },
      current: some(2, () => pick(MODELS)),
      ids: some(2, () => pick(IDS)),
    };
  });
}

const snapshot = (cards: Card[]): ProviderAuthSnapshot => ({
  gateway: [], others: [],
  majors: cards.map((c): ProviderAuth => ({ id: c.oauthId, name: c.oauthId, env: "", keySet: false, ...c })),
  vault: { custody: "dpapi", state: "ok" },
});

export default function oauthReloginCases(add: Add): void {
  MODELS.concat(["a/", "a//b", "//", "\u00e9/x"]).forEach((m, i) => add("model_provider", `${i}`, m, modelProvider));
  CAUSES.forEach((cause, i) => add("relogin_need", `cause/${i}`, { id: "anthropic", rows: [{ provider: "anthropic", credential_type: "oauth", disabled_cause: cause }], memory: { seen: ["anthropic"], displaced: {} } as OauthMemory }, (v) => reloginNeed(v.id, v.rows, v.memory) ?? null));
  scenes(150).forEach((s, i) => {
    add("relogin_need", `${i}`, { id: s.ids[0] ?? "anthropic", rows: s.rows, memory: s.memory }, (v) => reloginNeed(v.id, v.rows, v.memory) ?? null);
    add("observe_oauth", `${i}`, s, (v) => {
      const m = observeOauth(snapshot(v.cards), v.rows, v.memory, v.current);
      return m === v.memory ? null : m;
    });
    add("forget_oauth", `${i}`, { memory: s.memory, ids: s.ids }, (v) => {
      const m = forgetOauth(v.memory, v.ids);
      return m === v.memory ? null : m;
    });
    add("clear_displaced", `${i}`, { memory: s.memory, id: s.ids[0] ?? "anthropic" }, (v) => {
      const m = clearDisplaced(v.memory, v.id);
      return m === v.memory ? null : m;
    });
    add("annotate_relogin", `${i}`, { cards: s.cards, rows: s.rows, memory: s.memory }, (v) =>
      annotateRelogin(snapshot(v.cards), v.rows, v.memory).majors.map((p) => ({ relogin: p.relogin ?? null, restoreModel: p.restoreModel ?? null })));
  });
}
