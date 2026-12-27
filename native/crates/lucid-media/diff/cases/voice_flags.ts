// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for voice_flags: calls the original TS functions.
import { applyReadAloudPatch, effectiveReadAloud, touchesReadAloud, type ReadAloudFlags } from "../../../../../desktop/voice_flags.ts";

export default function cases(): Record<string, unknown[]> {
  const B = [undefined, false, true] as const;
  const partials: Partial<ReadAloudFlags>[] = [];
  for (const a of B) for (const c of B) for (const d of B) {
    const p: Partial<ReadAloudFlags> = {};
    if (a !== undefined) p.ttsAutoSpeak = a;
    if (c !== undefined) p.ttsConversation = c;
    if (d !== undefined) p.ttsDigest = d;
    partials.push(p);
  }
  const fulls: ReadAloudFlags[] = [];
  for (const a of [false, true]) for (const c of [false, true]) for (const d of [false, true]) fulls.push({ ttsAutoSpeak: a, ttsConversation: c, ttsDigest: d });
  const apply: unknown[] = [];
  for (const cur of fulls) for (const patch of partials) apply.push({ in: { cur, patch }, out: applyReadAloudPatch(cur, patch) });
  const objs: object[] = [{}, { ttsVoice: "x" }, { ttsReadAloudChosen: true }, { ttsAutoSpeak: true }, { ttsConversation: false }, { ttsDigest: null },
    { ttsAutoSpeak: 1, other: 2 }, { TTSAUTOSPEAK: true }, { "ttsDigest ": true }, { sttUrl: "u", ttsDigest: false, ttsConversation: true }];
  return {
    effectiveReadAloud: partials.map((p) => ({ in: p, out: effectiveReadAloud(p) })),
    applyReadAloudPatch: apply,
    touchesReadAloud: objs.map((o) => ({ in: o, out: touchesReadAloud(o) })),
  };
}
