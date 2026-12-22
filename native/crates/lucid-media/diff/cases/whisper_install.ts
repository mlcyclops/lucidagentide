// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for whisper_install: export default function cases(): Record<string, unknown[]>.
import { WHISPER_TIERS, whisperCapability, type MachineSpecs, type WhisperCapability, type WhisperTier } from "../../../../../desktop/whisper_capability.ts";
import {
  DEFAULT_WHISPER_TIER, isOfferedTier, looksLikeWhisperModel, OFFERED_TIERS, offeredRecommendation, planFromSpecs,
  planWhisperInstall, WHISPER_MODELS, whisperModelFileNames, whisperServerArgs, whisperServeUrl,
} from "../../../../../desktop/whisper_install.ts";

const mac = (totalRamGB: number): MachineSpecs => ({ arch: "arm64", platform: "darwin", totalRamGB, cpuCores: 10, accel: "metal" });
const RAMS = [0, 1, 1.999, 2, 2.5, 3, 3.5, 4, 5, 6, 8, 12, 16, 512];
const PICKS: (WhisperTier | undefined)[] = [undefined, ...WHISPER_TIERS];
const PRESENT: (string[] | undefined)[] = [undefined, [], ["ggml-tiny.en.bin"], ["ggml-small.en.bin", "ggml-base.en.bin"], ["ggml-tiny.en.bin.part", "GGML-TINY.EN.BIN"]];
// Hand-built capabilities: exercise planWhisperInstall/offeredRecommendation on shapes whisperCapability never emits.
const HAND: WhisperCapability[] = [
  { capable: true, recommended: "tiny", tiers: [{ tier: "tiny", runnable: true, comfortable: true, reason: "x" }], summary: "" },
  { capable: true, recommended: "medium", tiers: [{ tier: "medium", runnable: true, comfortable: true, reason: "ok" }], summary: "" },
  { capable: true, recommended: null, tiers: [{ tier: "small", runnable: false, comfortable: false, reason: "naïve ✗ reason" }], summary: "s" },
  { capable: false, recommended: "tiny", tiers: [{ tier: "tiny", runnable: true, comfortable: true, reason: "" }], summary: "" },
  { capable: true, recommended: null, tiers: [], summary: "" },
  { capable: true, recommended: "base", tiers: [
    { tier: "base", runnable: true, comfortable: false, reason: "" },
    { tier: "tiny", runnable: true, comfortable: true, reason: "" },
  ], summary: "" },
];

// planWhisperInstall/planFromSpecs input: { caps|specs, tier: tier|null, presentModels: string[]|null }.
function planCases(useSpecs: boolean) {
  const out: unknown[] = [];
  for (const r of RAMS) {
    for (const tier of PICKS) {
      const presentModels = PRESENT[(RAMS.indexOf(r) + PICKS.indexOf(tier)) % PRESENT.length];
      const opts = { tier, presentModels: presentModels ? new Set(presentModels) : undefined };
      const res = useSpecs ? planFromSpecs(mac(r), opts) : planWhisperInstall(whisperCapability(mac(r)), opts);
      out.push({ in: { [useSpecs ? "specs" : "caps"]: useSpecs ? mac(r) : whisperCapability(mac(r)), tier: tier ?? null, presentModels: presentModels ?? null }, out: res });
    }
  }
  if (!useSpecs) {
    for (const caps of HAND) for (const tier of [undefined, "tiny", "base", "small", "medium"] as (WhisperTier | undefined)[]) {
      out.push({ in: { caps, tier: tier ?? null, presentModels: null }, out: planWhisperInstall(caps, { tier }) });
    }
  }
  return out;
}

export default function cases(): Record<string, unknown[]> {
  const big = 200 * 1024 * 1024;
  const looks: [number[], number, number][] = [
    [[0x00, 0x01], big, 148],
    [[0x3c], big, 148],
    [[0x7b], big, 148],
    [[0x00], 1024, 148],
    [[], big, 148],
    [[0x00, 0x3c], big, 148],
    [[0x00], 77_594_623, 148],
    [[0x00], 77_594_624, 148],
    [[0x00], 999_999, 0],
    [[0x00], 1_000_000, 0],
    [[0x3c], 0, 0],
    [[0x47, 0x47, 0x4d, 0x4c], 1620 * 1024 * 1024, 1620],
    [[0x7c], big, 1.5],
    [[0xff], 851_443_711, 1623.9],
    [[0x3b], big, 78],
  ];
  return {
    isOfferedTier: WHISPER_TIERS.map((t) => ({ in: t, out: isOfferedTier(t) })),
    offeredRecommendation: [
      ...RAMS.map((r) => ({ in: whisperCapability(mac(r)), out: offeredRecommendation(whisperCapability(mac(r))) })),
      ...HAND.map((c) => ({ in: c, out: offeredRecommendation(c) })),
    ],
    planWhisperInstall: planCases(false),
    planFromSpecs: planCases(true),
    whisperServeUrl: [0, 1, 80, 443, 1024, 8080, 9111, 11434, 32768, 65535].map((p) => ({ in: p, out: whisperServeUrl(p) })),
    whisperServerArgs: [
      ["/models/ggml-base.en.bin", 9111],
      ["", 0],
      ["models/ggml-tiny.en.bin", 1],
      ["C:\\Users\\me\\AppData\\ggml-small.en.bin", 65535],
      ["/home/me/My Models/ggml base.bin", 8080],
      ["/models/日本語/ггмл.bin", 443],
      ["--port", 9111],
      ["/m/ggml-tiny.en.bin; rm -rf /", 9112],
      ["\\\\server\\share\\ggml.bin", 12345],
      ["./a/../b/ggml.bin", 2],
    ].map(([m, p]) => ({ in: { modelPath: m, port: p }, out: whisperServerArgs(m as string, p as number) })),
    looksLikeWhisperModel: looks.map(([head, sizeBytes, expectedMB]) => ({ in: { head, sizeBytes, expectedMB }, out: looksLikeWhisperModel(new Uint8Array(head), sizeBytes, expectedMB) })),
    whisperModelFileNames: [{ in: null, out: whisperModelFileNames() }],
    WHISPER_MODELS: [{ in: null, out: WHISPER_TIERS.map((t) => WHISPER_MODELS[t]) }],
    OFFERED_TIERS: [{ in: null, out: [...OFFERED_TIERS] }],
    DEFAULT_WHISPER_TIER: [{ in: null, out: DEFAULT_WHISPER_TIER }],
  };
}
