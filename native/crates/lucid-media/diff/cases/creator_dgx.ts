// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for the DGX avatar and CAD clients' checks (see tests/differential.rs).
import { avatarHealthCapabilities, buildAvatarSpec, parseAvatarHealth, parseAvatarJob, parseAvatarTemplates } from "../../../../../desktop/creator_dgx_avatar.ts";
import { buildCadModelRequest, cadHealthCapabilities, checkInspectName, parseCadHealth, parseCadInspect, parseCadModelResult } from "../../../../../desktop/creator_dgx_cad.ts";

export default function cases(): Record<string, unknown[]> {
  const odd: unknown[] = [null, 1, "x", [], {}, { ok: true }, { ok: 1, service: "dgx-avatar" }];
  const avatarHealth = [...odd,
    { ok: true, service: "dgx-avatar" }, { ok: true, service: "dgx-avatar", version: "v".repeat(50), engines: { musetalk: { ready: true, detail: "d".repeat(301) }, echomimic: [] }, compose: { ready: 1 } },
    { ok: true, service: "dgx-avatar", version: 3, engines: "no", compose: { ready: true, detail: "" } },
  ];
  const templates = [...odd, { templates: [] }, { templates: [null, "s", [], { path: 5 }, { path: "p".repeat(600), name: 3, sizeBytes: "1" }, { path: "a", name: "n".repeat(200), sizeBytes: 1.5 }], folders: "x" }, { templates: [], folders: [1, "a\u007f", "f".repeat(600)] }];
  const jobs = [...odd, { id: "j", state: "queued" }, { id: 1, state: "done" }, { id: "j", state: "DONE" },
    { id: "i".repeat(90), state: "done", stage: "done", message: 4, error: "", renderMs: 1.5, composeMs: "2", outputs: [] },
    { id: "j", state: "running", stage: "other", outputs: { avatar: 1, composed: true } }];
  const specs: Record<string, unknown>[] = [
    {}, { engine: "musetalk" }, { engine: "musetalk", templatePath: 1 }, { engine: "musetalk", templatePath: " t " },
    { engine: "musetalk", templatePath: "p".repeat(501) }, { engine: "musetalk", templatePath: "t", tuning: null, compose: null },
    { engine: "musetalk", templatePath: "t", tuning: [] }, { engine: "musetalk", templatePath: "t", tuning: 1 }, { engine: "musetalk", templatePath: "t", compose: "x" },
    { engine: "musetalk", templatePath: "t", tuning: {}, compose: {} }, { engine: "musetalk", templatePath: "t", tuning: { steps: null } },
    { engine: "musetalk", templatePath: "t", tuning: { prompt: "p".repeat(2001), parsingMode: "m".repeat(50), extraMargin: -1.5, audioGuidanceScale: 3, rightCheekWidth: 0, leftCheekWidth: 9, guidanceScale: 1, steps: 2 } },
    { engine: "musetalk", templatePath: "t", tuning: { parsingMode: "a\nb" } }, { engine: "musetalk", templatePath: "t", tuning: { parsingMode: 1 } }, { engine: "musetalk", templatePath: "t", tuning: { prompt: 1 } },
    { engine: "echomimic", templatePath: "t", compose: { title: "  ", subtitle: " s ", captionText: "c".repeat(8001) } },
  ];
  const cadHealth = [...odd, { ok: true, service: "dgx-cad" }, { ok: true, service: "dgx-cad", version: "1", capabilities: { model: true, dxf: true, ifc: true, dwg: true }, detail: { model: "m".repeat(400), dxf: "", ifc: 3 } }];
  const names = ["", " ", "a.dxf", " A.STEP ", "a.stp", ".ifc", "a.dwg.exe", "a/b.dxf", "a\\b.dxf", "..", ".", "a\n.dxf", "x".repeat(197) + ".dxf", "x".repeat(196) + ".dxf"];
  const requests: Record<string, unknown>[] = [
    {}, { script: "  " }, { script: 1 }, { script: "s" }, { script: "s", outputs: "step" }, { script: "s", outputs: [1] }, { script: "s", outputs: [null] }, { script: "s", outputs: [{ a: "b" }] }, { script: "s", outputs: ["o".repeat(60)] },
    { script: "a\u0000", outputs: ["step"] },
    ...[undefined, 1, 120, 0.999, 120.5, 60.9, "5", null].map((timeoutSec) => ({ script: "s", outputs: ["dxf", "svg", "dxf", "stl"], timeoutSec })),
  ];
  const hex = "0123456789abcdef".repeat(2);
  const results = [...odd, { ok: false }, { ok: true, artifacts: "x", svg: "", log: 1, error: "" },
    { ok: true, artifacts: [1, null, { id: hex }, { id: hex.toUpperCase() }, { id: hex + "\n" }, { id: hex, name: "n".repeat(200), kind: "k".repeat(30), bytes: 1.5 }], svg: "<svg/>", log: "l", error: "e".repeat(2001) },
    { ok: true, artifacts: Array.from({ length: 20 }, () => ({ id: hex })) }];
  const inspects = [...odd, { kind: "dxf", layers: [1] }, { kind: "ifc" }, { kind: "step" }, { kind: "pdf" }, { kind: 1 }];
  const map = (inputs: unknown[], f: (i: never) => unknown) => inputs.map((input) => ({ input: JSON.parse(JSON.stringify(input)), output: f(JSON.parse(JSON.stringify(input)) as never) }));
  return {
    avatarHealth: map(avatarHealth, (i) => { const h = parseAvatarHealth(i); return h ? { health: h, caps: avatarHealthCapabilities(h) } : null; }),
    templates: map(templates, parseAvatarTemplates),
    jobs: map(jobs, parseAvatarJob),
    specs: map(specs, buildAvatarSpec),
    cadHealth: map(cadHealth, (i) => { const h = parseCadHealth(i); return h ? { health: h, caps: cadHealthCapabilities(h) } : null; }),
    names: map(names, checkInspectName),
    requests: map(requests, buildCadModelRequest),
    results: map(results, parseCadModelResult),
    inspects: map(inspects, parseCadInspect),
  };
}
