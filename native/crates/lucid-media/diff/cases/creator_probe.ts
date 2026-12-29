// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_probe (see tests/differential.rs).
import { attestComfyCapabilities, attestElevenCapabilities, probeFreshness, probeProvider, type ProbeDeps } from "../../../../../desktop/creator_probe.ts";
import type { CreatorEndpointDef, CreatorProviderId } from "../../../../../desktop/creator_registry.ts";

export default async function cases(): Promise<Record<string, unknown[]>> {
  const ids = ["elevenlabs", "dots-tts", "whistle", "suno", "comfyui", "threejs", "blender", "unreal", "hyperframes", "openfilm", "dgx-avatar", "heygen", "dgx-vision", "design", "drift", "dgx-cad", "pdf-markup", "autodesk-aps", "bluebeam-studio", "classcad", "oda-drawings"] as const;
  const ep = (providerId: string): CreatorEndpointDef => ({ id: "e", providerId: providerId as CreatorProviderId, label: "L", baseUrl: "http://h:1//", command: "/bin/tool", zone: "local", enabled: true });
  const replies: { status: number; body: string }[] = [
    { status: 0, body: "" }, { status: 401, body: "" }, { status: 403, body: "{}" }, { status: 500, body: "{}" }, { status: 200, body: "<html>" }, { status: 200, body: "{}" }, { status: 200, body: "[]" },
    { status: 200, body: JSON.stringify({ SaveImage: {}, KSampler: {}, x: {} }) },
    { status: 200, body: JSON.stringify([{ can_do_text_to_speech: true, can_use_style: true, can_use_speaker_boost: 1 }]) },
    { status: 200, body: JSON.stringify([{ can_use_speaker_boost: true }]) },
    { status: 200, body: JSON.stringify({ ok: true, service: "dgx-avatar", version: "2", engines: { musetalk: { ready: false }, echomimic: { ready: false, detail: "no" } }, compose: { ready: true } }) },
    { status: 200, body: JSON.stringify({ ok: true, service: "dgx-cad", version: "3", capabilities: {}, detail: { dwg: "d" } }) },
    { status: 200, body: JSON.stringify({ ok: true, service: "dgx-cad", version: "3", capabilities: { model: true, dxf: true, ifc: true, dwg: true } }) },
    { status: 200, body: JSON.stringify({ ok: true, service: "dgx-vision", version: "4", capabilities: {}, models: {} }) },
  ];
  const probes: unknown[] = [];
  for (const id of ids) {
    for (const [i, reply] of replies.entries()) {
      for (const declared of [true, false]) {
        const deps: ProbeDeps = {
          fetchImpl: async () => { if (!reply.status) throw new Error("dead"); return new Response(reply.body, { status: reply.status }); },
          exec: () => { if (i % 3 === 1) throw new Error("exit 1"); return i % 3 === 2 ? "" : `  v${i}  \nmore`; },
          exists: () => i % 4 !== 3,
          now: () => 5000,
          secret: () => (i % 5 === 4 ? "" : "k"),
          platform: i % 2 ? "linux" : "win32",
          env: { HOME: "/h" },
          driftSession: () => ({ path: "/s.json", session: i % 2 ? { port: 7, url: "", token: i % 3 ? "t" : "", pid: 1 } : null, error: "" }),
          ...(i % 2 ? { whistle: async () => ({ state: "unreachable" as const, detail: "why", version: "w" }) } : {}),
        };
        probes.push({ input: { id, reply, i, declared }, output: await probeProvider(deps, id, declared ? [ep(id)] : []) });
      }
    }
  }
  const comfy: unknown[] = [null, 1, "x", [], ["SaveImage"], {}, { LoadImageMask: 1, SamplerCustom: null, Preview3D: {}, SaveWEBM: {}, PreviewImage: {} }];
  const eleven: unknown[] = [null, {}, [], [null, 1, "x", []], [{ can_use_style: true }, { can_do_text_to_speech: true }, { can_do_voice_conversion: "true" }]];
  return {
    probes,
    comfy: comfy.map((input) => ({ input, output: attestComfyCapabilities(input) })),
    eleven: eleven.map((input) => ({ input, output: attestElevenCapabilities(input) })),
    freshness: [[0, 0], [-1, 5], [1, 1], [1000, 120_999], [1000, 121_000], [1000, 901_000], [1000, 900_999], [5000, 1000]].map(([at, now]) => ({ input: { at, now }, output: probeFreshness(at!, now!) })),
  };
}
