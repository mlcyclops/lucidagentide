// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for creator_monitor (see tests/differential.rs).
import {
  creatorAdmission, freshnessOf, gpuFromDcgm, gpuPeak, hotMsFor, parseNvidiaSmi, parsePrometheusText,
  perCoreBusy, pressureLevel, pushCreatorSample, sampleCreatorCpu, sampleLocalGpu, sampleOf,
  telemetryFromAgentJson, validateRemoteTarget, DCGM_FIELDS, type CreatorSample,
} from "../../../../../desktop/creator_monitor.ts";

export default async function cases(): Promise<Record<string, unknown[]>> {
  const smi = [
    "", "0, GB10, 42, 131072, 65536, 61, 118.5, 250", "0,GB10,1\n1, X , [N/A], N/A, na, [na], n/a], Not Supported",
    "x, GB10, 1", "0, , 1", "0, GB10", "0x1, A, 1e1, 0, 5", " 2 , B , .5, -10, 5, +3, 1., Infinity",
    "0, C, ERR, 100, 900", "\u{feff}3, D, 4, 3, 2\r\n4, E, 5, 8, 1", "[N/A], F, 1", "0, G, [not SUPPORTED], 7, 7,,,",
  ];
  const prom = [
    "", 'DCGM_FI_DEV_GPU_UTIL{gpu="0",modelName="NVIDIA GB10"} 55 1700000000',
    'DCGM_FI_DEV_GPU_UTIL{gpu="1"} NaN\nDCGM_FI_DEV_GPU_UTIL{gpu="1"} +Inf\nDCGM_FI_DEV_GPU_UTIL{gpu="1"} -Inf',
    'DCGM_FI_DEV_GPU_UTIL 1e3\nDCGM_FI_DEV_GPU_UTIL 1e-3\nDCGM_FI_DEV_GPU_UTIL +5\nDCGM_FI_DEV_GPU_UTIL 1.2.3\nDCGM_FI_DEV_GPU_UTIL .5',
    'DCGM_FI_DEV_GPU_UTIL{ gpu = "a\\"b\\\\c" , bad, x="1,2"} 7', 'DCGM_FI_DEV_GPU_UTIL{gpu="0"}7',
    'DCGM_FI_DEV_GPU_UTIL\t7\t99  \r', "# DCGM_FI_DEV_GPU_UTIL 1", "OTHER 3\nDCGM_FI_DEV_FB_USED{} 4",
  ];
  const dcgm = [
    "", "OTHER 1",
    'DCGM_FI_DEV_GPU_UTIL{gpu="10"} 140\nDCGM_FI_DEV_GPU_UTIL{gpu="2",model_name="B"} -3\nDCGM_FI_DEV_GPU_UTIL{gpu="0",modelName=""} 2.5',
    'DCGM_FI_DEV_FB_USED{gpu="0",modelName="late"} 40000.5\nDCGM_FI_DEV_FB_FREE{gpu="0"} 60000\nDCGM_FI_DEV_GPU_UTIL{gpu="0",modelName=""} 1\nDCGM_FI_DEV_GPU_TEMP{gpu="0"} 58.5\nDCGM_FI_DEV_POWER_USAGE{gpu="0"} 140.4',
    'DCGM_FI_DEV_FB_USED{GPU="1"} 0\nDCGM_FI_DEV_FB_FREE{GPU="1"} 0\nDCGM_FI_DEV_FB_USED{device="nvidia0"} 5',
    "DCGM_FI_DEV_FB_USED 1e308\nDCGM_FI_DEV_FB_FREE 1e308", "DCGM_FI_DEV_FB_FREE 10",
  ];
  const agent: unknown[] = [
    null, 5, "x", [], {}, { cpu: [], mem: 3, gpu: { devices: "no" } },
    { cpu: { busyPct: 12, cores: 20, speedMHz: 2400, model: "m".repeat(100) }, mem: { totalMB: 1000, freeMB: 250 } },
    { cpu: { cores: 0, busyPct: 0 }, mem: { totalMB: 100, freeMB: 500 } },
    { cpu: { busyPct: "99" }, mem: { totalMB: 0, freeMB: 1 }, gpu: { devices: [{ busyPct: "80", vendor: "acme" }] } },
    { gpu: { devices: [null, 3, { index: 7.5, name: "  ", vendor: "AMD", memTotalMB: 0, memUsedMB: 1 }, { name: " n ".repeat(60), vendor: "Intel", memTotalMB: 100, memUsedMB: 300, tempC: -4, powerW: 1.25, powerCapW: 3 }] } },
    { gpu: { devices: Array.from({ length: 20 }, (_, i) => ({ index: i, vendor: "apple" })) } },
  ];
  const targets = [
    { id: "dgx", label: "D", url: "https://dgx.internal:9400/metrics", kind: "dcgm-exporter" },
    { id: "d", label: "D", url: "http://h", kind: "lucid-agent" },
    { id: "-x", label: "", url: "", kind: "" },
    { id: "a".repeat(49), label: "\u{feff} ", url: "ftp://h/", kind: "dcgm-exporter" },
    { id: "a".repeat(50), label: "x", url: "http://user@h/", kind: "dcgm-exporter" },
    { id: "ok", label: "x", url: "http://:pw@h/", kind: "dcgm-exporter" },
    { id: "ok", label: "x", url: "http://@h/", kind: "dcgm-exporter" },
    { id: "ok", label: "x", url: "HTTPS://H", kind: "dcgm-exporter", vaultRef: "" },
    { id: "ok", label: "x", url: "file:///etc/passwd", kind: "dcgm-exporter", vaultRef: "sk-abcdefghijkl" },
    { id: "ok", label: "x", url: "localhost:9400", kind: "dcgm-exporter", vaultRef: "my-xi-api-key" },
    { id: "ok", label: "x", url: "http://[::1", kind: "dcgm-exporter", vaultRef: "sk-short" },
    { id: "ok", label: "x", url: "http://h", kind: "dcgm-exporter", vaultRef: "Upper" },
  ];
  const t = (idle: number, user: number) => ({ idle, user, nice: 0, sys: 0, irq: 0 });
  const cores: [number, number, number, number][] = [[0, 0, 100, 100], [100, 100, 100, 0], [10, 10, 10, 10], [0, 0, 3, 1], [5, 5, 1000, 8]];
  const series = (n: number, step: number, cpu: number | null, mem: number | null, gpu: number | null) =>
    Array.from({ length: n }, (_, i) => ({ at: 1000 + i * step, cpuPct: cpu, memPct: mem, gpuPct: gpu, vramPct: null }));
  const histories: CreatorSample[][] = [
    [], series(1, 3000, 99, 99, 99), series(11, 3000, 95.4, 20, 20), series(11, 3000, 20, 94, 99), series(15, 3000, 20, 20, 90),
    [...series(12, 3000, 99, null, 99), { at: 40000, cpuPct: null, memPct: 99, gpuPct: 89, vramPct: 1 }],
  ];
  const card = (total: number | null) => ({ available: true, source: "nvidia-smi" as const, note: "", devices: [
    { index: 0, name: "a", vendor: "nvidia" as const, busyPct: 10, memTotalMB: total, memUsedMB: 10, memPct: 10, tempC: null, powerW: null, powerCapW: null },
    { index: 1, name: "b", vendor: "nvidia" as const, busyPct: null, memTotalMB: null, memUsedMB: null, memPct: null, tempC: null, powerW: null, powerCapW: null },
  ] });
  const none = { available: false, source: "none" as const, note: "n", devices: [] };
  const needs = [{ label: "a render" }, { label: "r", gpu: true }, { label: "big", vramMB: 40960 }, { label: "zero", vramMB: 0 }, { label: "fit", vramMB: 900.4 }];
  const admissions: unknown[] = [];
  for (const [h, history] of histories.entries()) {
    for (const [n, need] of needs.entries()) {
      for (const [g, gpu] of [none, card(8192), card(null), card(1536)].entries()) {
        if ((h + n + g) % 3) continue;
        admissions.push({ in: { history, need, gpu, linePct: 90, sustainMs: 30000 }, out: creatorAdmission(history, need, gpu) });
      }
    }
    admissions.push({ in: { history, need: needs[0], gpu: none, linePct: 90.5, sustainMs: 12500 }, out: creatorAdmission(history, needs[0]!, none, 90.5, 12500) });
  }
  const pushes = [
    { history: series(3, 3000, 1, 1, 1), sample: { at: 500, cpuPct: 1, memPct: 1, gpuPct: 1, vramPct: 1 }, sustainMs: 30000 },
    { history: series(30, 3000, 1, 1, 1), sample: { at: 91000, cpuPct: 2, memPct: null, gpuPct: 2, vramPct: 2 }, sustainMs: 30000 },
    { history: series(260, 10, 1, 1, 1), sample: { at: 4000, cpuPct: 2, memPct: 2, gpuPct: 2, vramPct: 2 }, sustainMs: 30000 },
  ];
  const gib = 1024 * 1024 * 1024;
  const cpuSamples = [[16 * gib, 4 * gib], [0, 0], [1536 * 1024, 5 * gib]].map(async ([total, free]) => {
    let calls = 0;
    const out = await sampleCreatorCpu({
      cpus: () => (calls++ === 0 ? [{ model: " M \u{feff}", speed: 3600, times: t(100, 0) }, { model: "n", speed: 1, times: t(100, 0) }] : [{ model: "M", speed: 9, times: t(150, 50) }, { model: "n", speed: 1, times: t(100, 100) }]),
      totalmem: () => total!, freemem: () => free!, sleep: async () => {},
    }, 0);
    return { in: { total, free }, out };
  });
  const fail = () => { throw new Error("ENOENT"); };
  return {
    parseNvidiaSmi: smi.map((text) => ({ in: text, out: parseNvidiaSmi(text) })),
    parsePrometheusText: prom.map((text) => ({ in: text, out: parsePrometheusText(text, DCGM_FIELDS) })),
    gpuFromDcgm: dcgm.map((text) => ({ in: text, out: gpuFromDcgm(text) })),
    telemetryFromAgentJson: agent.map((raw) => {
      const out = telemetryFromAgentJson(raw, { id: "i", label: "L" }, 1234);
      return { in: raw, out, sample: sampleOf(out), peak: gpuPeak(out.gpu) };
    }),
    validateRemoteTarget: targets.map((def) => ({ in: { ...def, enabled: true }, out: validateRemoteTarget({ ...def, enabled: true } as never) })),
    sampleCreatorCpu: await Promise.all(cpuSamples),
    perCoreBusy: cores.map(([a, b, c, d]) => ({ in: [a, b, c, d], out: perCoreBusy([{ times: t(a, b) }, { times: t(c, d) }], [{ times: t(c, d) }]) })),
    sampleLocalGpu: [["win32", null], ["linux", null], ["darwin", null], ["freebsd", null], ["linux", ""], ["linux", "0, A, 1"]].map(([platform, text]) => ({
      in: { platform, text }, out: sampleLocalGpu(text === null ? fail : () => text!, platform as NodeJS.Platform),
    })),
    freshnessOf: [[1000, 1500], [1000, 9000], [1000, 30999], [1000, 31000], [0, 1], [-5, 1], [5000, 1]].map(([at, now]) => ({ in: [at, now], out: freshnessOf(at!, now!) })),
    pressureLevel: [null, 0, 69.9, 70, 89.9, 90, 1000].map((pct) => ({ in: pct, out: pressureLevel(pct) })),
    hotMsFor: histories.flatMap((history) => (["cpuPct", "memPct", "gpuPct", "vramPct"] as const).map((metric) => ({ in: { history, metric }, out: hotMsFor(history, metric) }))),
    pushCreatorSample: pushes.map((p) => ({ in: p, out: pushCreatorSample(p.history, p.sample, p.sustainMs) })),
    creatorAdmission: admissions,
  };
}
