// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for desktop/ask_lucid_features.ts.
// - parse_seen: in = the stored text or null. add_seen: in = { seen, ids }. surfaces: in = panel kinds.
// - unused: in = FeatureSignals; out = the ids left. context: in = the posted ids. constants: the catalog and brief.
import {
  addSeen, ASK_FEATURES, ASK_FEATURES_BRIEF, featureQuestion, featuresFromSurfaces, parseSeen, unusedFeatures, unusedFeaturesContext, type FeatureSignals,
} from "../../../../desktop/ask_lucid_features.ts";
import { prng } from "./prng.ts";

const IDS = [...ASK_FEATURES.map((f) => f.id), "bogus", "", "Fleet"];
const SURFACES = [...ASK_FEATURES.flatMap((f) => f.surfaces), "Chat", "Settings", "preview panel"];

export function cases(): Record<string, { in: unknown; out: unknown }[]> {
  const r = prng(19);
  const seen: (string | null)[] = [null, "", "x", "{}", "7", "\"fleet\"", "null"];
  for (let i = 0; i < 40; i++) seen.push(JSON.stringify(r.many<unknown>([...IDS, 7, null, {}], 8)));
  const signals: FeatureSignals[] = Array.from({ length: 120 }, () => ({
    seen: r.many(IDS, 3), lanes: r.below(3), orbitGoal: r.below(4) === 0, knowledge: r.below(3) === 0, seasonOn: r.below(3) === 0, autoArchive: r.below(3) === 0, localModels: r.below(3) === 0,
  }));
  const posted: unknown[] = [null, "preview", {}, [], 7];
  for (let i = 0; i < 40; i++) posted.push(r.many<unknown>([...IDS, 7, null], 9));
  return {
    parse_seen: seen.map((s) => ({ in: s, out: parseSeen(s) })),
    add_seen: Array.from({ length: 60 }, () => ({ seen: r.many(IDS, 4), ids: r.many(IDS, 4) })).map((c) => ({ in: c, out: addSeen(c.seen, c.ids) })),
    surfaces: Array.from({ length: 60 }, () => r.many(SURFACES, 4)).map((k) => ({ in: k, out: featuresFromSurfaces(k) })),
    unused: signals.map((s) => ({ in: s, out: unusedFeatures(s).map((f) => f.id) })),
    context: posted.map((p) => ({ in: p, out: unusedFeaturesContext(p) })),
    constants: [{ in: null, out: {
      brief: ASK_FEATURES_BRIEF,
      catalog: ASK_FEATURES.map((f) => [f.id, f.title, f.pitch, f.surfaces, f.view ?? null, f.setting ? [f.setting.key, f.setting.value] : null, featureQuestion(f)]),
    } }],
  };
}
