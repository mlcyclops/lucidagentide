// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// desktop/renderer/kgw_forge.ts - P-WORLDS.KG8 (ADR-0714): the workbench's forge, as pure rules. Three finds from the
// Chest of Wonders go in, one comes out: a tier rarer when all three share a rarity (three commons make an uncommon),
// else as rare as the best of them. What comes out is picked from the pool by the inputs, so the same three always
// forge the same thing, and a find the forger does not own yet is preferred. The inputs are used up.

import { eggId, type KgwPoolItem, type KgwSave } from "./kgw_model.ts";
import type { KgwRarity } from "./kgw_parts.ts";

export const FORGE_INPUTS = 3;
const ORDER: readonly KgwRarity[] = ["common", "uncommon", "rare", "legendary"];

/** The rarity three inputs forge into. */
export function forgeRarity(inputs: readonly KgwRarity[]): KgwRarity {
  const best = Math.max(...inputs.map((r) => ORDER.indexOf(r)));
  const same = inputs.every((r) => r === inputs[0]);
  return ORDER[Math.min(ORDER.length - 1, best + (same ? 1 : 0))]!;
}

export interface ForgeResult { readonly save: KgwSave; readonly id: string; readonly item: string; readonly rarity: KgwRarity }

/** Forge `ids` (owned finds in the chest, FORGE_INPUTS of them, all different) into one new find from `pool`.
 *  `rarityOf` names an item's rarity (null: unknown item). Never throws: a refusal says why in words. */
export function forge(s: KgwSave, ids: readonly string[], pool: readonly KgwPoolItem[], rarityOf: (item: string) => KgwRarity | null, now: number): ForgeResult | { error: string } {
  const uniq = [...new Set(ids)];
  if (uniq.length !== FORGE_INPUTS) return { error: `Pick ${FORGE_INPUTS} different finds to forge.` };
  const inputs: KgwRarity[] = [];
  for (const id of uniq) {
    const o = Object.prototype.hasOwnProperty.call(s.owned, id) ? s.owned[id] : undefined;
    if (!o) return { error: "One of those finds is not yours any more." };
    if (o.place) return { error: "Take it down from the cabin first: only finds in the chest can be forged." };
    const r = rarityOf(o.item);
    if (!r) return { error: "One of those finds cannot be forged." };
    inputs.push(r);
  }
  const rarity = forgeRarity(inputs);
  const used = new Set(uniq.map((id) => s.owned[id]!.item));
  const have = new Set(Object.values(s.owned).map((o) => o.item));
  const of = pool.filter((p) => p.rarity === rarity && !used.has(p.id));
  if (!of.length) return { error: "Nothing of that rarity can be forged here yet." };
  const fresh = of.filter((p) => !have.has(p.id));
  const choices = fresh.length ? fresh : of;
  const key = [...uniq].sort().join("+");
  const pick = choices[hashKey(key) % choices.length]!;
  const id = eggId(`forge:${key}`);
  const owned = { ...s.owned };
  for (const i of uniq) delete owned[i];
  owned[id] = { item: pick.id, at: now, place: null };
  return { save: { ...s, owned }, id, item: pick.id, rarity };
}

function hashKey(k: string): number {
  let h = 2166136261;
  for (let i = 0; i < k.length; i++) { h ^= k.charCodeAt(i); h = Math.imul(h, 16777619); }
  return h >>> 0;
}
