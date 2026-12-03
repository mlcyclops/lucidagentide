// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kb_graph_data.ts - the compiled knowledge base (pages + links, bridge.kbGraph) as the shared
// canvas's PersonalGraphData. P-KB.2b (ADR-0099/0100) wrote it in app.ts for the Knowledge panel; P-WORLDS.KG4
// (ADR-0710) shares it with the Knowledge World's crafting draft. Pure.

import type { KbGraphView, PersonalGraphData } from "./bridge.ts";

export function kbToGraphData(g: KbGraphView): PersonalGraphData {
  const degree = new Map<string, number>();
  for (const l of g.links) { degree.set(l.from_page_id, (degree.get(l.from_page_id) ?? 0) + 1); degree.set(l.to_page_id, (degree.get(l.to_page_id) ?? 0) + 1); }
  return {
    nodes: g.pages.map((p) => ({ id: p.page_id, name: p.title || p.slug, kind: p.kind, trust: p.trust_label, count: degree.get(p.page_id) ?? 0 })),
    edges: g.links.map((l) => ({ from: l.from_page_id, to: l.to_page_id, relation: l.relation })),
    facts: [],
  };
}
