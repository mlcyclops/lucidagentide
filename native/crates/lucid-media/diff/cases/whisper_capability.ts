// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for whisper_capability: export default function cases(): Record<string, unknown[]>.
import { WHISPER_TIERS, whisperCapability, type MachineSpecs } from "../../../../../desktop/whisper_capability.ts";

const spec = (totalRamGB: number, arch = "arm64", accel?: MachineSpecs["accel"], platform = "darwin"): MachineSpecs =>
  accel === undefined ? { arch, platform, totalRamGB, cpuCores: 8 } : { arch, platform, totalRamGB, cpuCores: 8, accel };

export default function cases(): Record<string, unknown[]> {
  const specs: MachineSpecs[] = [
    spec(0),
    spec(0.4),
    spec(1),
    spec(1.5),
    spec(1.999),
    spec(2),
    spec(2.5),
    spec(3),
    spec(4),
    spec(5.99),
    spec(6),
    spec(8, "x64", "cpu", "linux"),
    spec(11.5, "x64", "cuda", "win32"),
    spec(12, "arm64", "metal"),
    spec(15.5, "arm64", "metal"),
    spec(16, "x64", undefined, "linux"),
    spec(64, "riscv64", "cuda"),
    spec(512, "arm64", "metal"),
    spec(1_000_000, "x64"),
    spec(-2.5, "arm64"),
    spec(-3, "x64", "cuda"),
    spec(8, "", undefined, ""),
    spec(8, "ärm64 ✓", "metal", "darwin"),
  ];
  return {
    whisperCapability: specs.map((s) => ({ in: s, out: whisperCapability(s) })),
    WHISPER_TIERS: [{ in: null, out: [...WHISPER_TIERS] }],
  };
}
