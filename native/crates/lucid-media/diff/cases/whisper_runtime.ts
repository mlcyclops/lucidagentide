// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for whisper_runtime: export default function cases(): Record<string, unknown[]>.
// Only the pure / idle-state entry points are differential: whisperStatus and removeWhisperModel on a fresh
// module (nothing running), shouldAutostartWhisper, whisperModelFiles. install/start/stop are async and
// mutate module state; they are covered by tests/ts_whisper_runtime.rs instead.
import type { MachineSpecs, WhisperTier } from "../../../../../desktop/whisper_capability.ts";
import type { ResolvedBin } from "../../../../../desktop/whisper_manager.ts";
import type { WhisperRuntimeDeps, WhisperStatusView } from "../../../../../desktop/whisper_runtime.ts";

// DEFAULT_PORT is read from LUCID_WHISPER_PORT at module load; pin it so the fixture is env-independent.
// Dynamic import on purpose: a static import would evaluate the module before this delete runs.
delete process.env.LUCID_WHISPER_PORT;
const rt = await import("../../../../../desktop/whisper_runtime.ts");

const spec = (totalRamGB: number, accel?: MachineSpecs["accel"], platform = "darwin", arch = "arm64"): MachineSpecs =>
  accel === undefined ? { arch, platform, totalRamGB, cpuCores: 8 } : { arch, platform, totalRamGB, cpuCores: 8, accel };

interface StatusIn { specs: MachineSpecs; modelDir: string; models: string[]; bin: ResolvedBin | null; sizes: Record<string, number | null> | null }
interface RemoveIn { modelDir: string; models: string[]; remover: boolean | null; tier: WhisperTier }

function deps(i: { specs?: MachineSpecs; modelDir: string; models: string[]; bin?: ResolvedBin | null; sizes?: Record<string, number | null> | null; remover?: boolean | null }): WhisperRuntimeDeps {
  const d: WhisperRuntimeDeps = {
    specs: () => i.specs ?? spec(8, "metal"),
    modelDir: i.modelDir,
    listModels: () => i.models,
    resolveBin: () => i.bin ?? null,
    download: async () => { throw new Error("not differential"); },
    spawn: () => { throw new Error("not differential"); },
    health: async () => false,
    setSttUrl: () => {},
    sleep: async () => {},
  };
  if (i.sizes) { const sizes = i.sizes; d.modelSizeMB = (f) => (f in sizes ? sizes[f]! : null); }
  if (i.remover !== null && i.remover !== undefined) { const ok = i.remover; d.removeModel = () => ok; }
  return d;
}

export default function cases(): Record<string, unknown[]> {
  const statusIns: StatusIn[] = [
    { specs: spec(8, "metal"), modelDir: "/models", models: [], bin: { path: "/bin/whisper-server", source: "path" }, sizes: null },
    { specs: spec(0), modelDir: "/models", models: [], bin: null, sizes: null },
    { specs: spec(1.5, "cpu", "linux", "x64"), modelDir: "/m", models: ["ggml-tiny.en.bin"], bin: null, sizes: { "ggml-tiny.en.bin": 74.1 } },
    { specs: spec(2), modelDir: "/m", models: ["ggml-tiny.en.bin", "ggml-base.en.bin"], bin: { path: "/opt/ws", source: "env" }, sizes: { "ggml-tiny.en.bin": 75 } },
    { specs: spec(2.5, "cuda", "win32", "x64"), modelDir: "C:/Models", models: ["ggml-small.en.bin"], bin: { path: "C:/res/whisper/whisper-server.exe", source: "bundled" }, sizes: {} },
    { specs: spec(3), modelDir: "/m", models: ["ggml-medium.en.bin", "ggml-large-v3-turbo.bin"], bin: { path: "/staged/whisper-server", source: "staged" }, sizes: { "ggml-medium.en.bin": 1533, "ggml-large-v3-turbo.bin": 1620.5 } },
    { specs: spec(4), modelDir: "/m", models: ["ggml-small.en.bin", "ggml-small.en.bin"], bin: null, sizes: { "ggml-small.en.bin": null } },
    { specs: spec(6), modelDir: "/m", models: ["GGML-TINY.EN.BIN", "ggml-tiny.en.bin.part", ""], bin: null, sizes: null },
    { specs: spec(12, "metal"), modelDir: "/m", models: ["ggml-base.en.bin"], bin: { path: "/usr/local/bin/whisper-server", source: "path" }, sizes: { "ggml-base.en.bin": 0 } },
    { specs: spec(16, undefined, "linux", "x64"), modelDir: "/m", models: ["modèle-ü.bin", "ggml-large-v3-turbo.bin"], bin: null, sizes: null },
    { specs: spec(64, "cuda", "linux", "x64"), modelDir: "/m", models: [], bin: { path: "/home/u/.omp/whisper/bin/whisper-server", source: "staged" }, sizes: null },
    { specs: spec(512, "metal"), modelDir: "/m", models: ["ggml-tiny.en.bin", "ggml-base.en.bin", "ggml-small.en.bin", "ggml-medium.en.bin", "ggml-large-v3-turbo.bin"], bin: null, sizes: { "ggml-tiny.en.bin": 77.7, "ggml-base.en.bin": 147.9, "ggml-small.en.bin": 487.6, "ggml-medium.en.bin": 1533.2, "ggml-large-v3-turbo.bin": 1624 } },
  ];
  const whisperStatus = statusIns.map((i) => {
    const out: WhisperStatusView = rt.whisperStatus(deps(i));
    if (out.port !== 9111 || out.running) throw new Error("whisper_runtime cases: module state is not fresh");
    return { in: i, out };
  });

  const removeIns: RemoveIn[] = [
    { modelDir: "/models", models: ["ggml-medium.en.bin"], remover: true, tier: "medium" },
    { modelDir: "/models", models: [], remover: true, tier: "base" },
    { modelDir: "/models", models: [], remover: null, tier: "tiny" },
    { modelDir: "/models", models: ["ggml-tiny.en.bin"], remover: false, tier: "tiny" },
    { modelDir: "/models", models: ["ggml-tiny.en.bin"], remover: null, tier: "tiny" },
    { modelDir: "C:\\Users\\Zoë\\models", models: ["ggml-large-v3-turbo.bin"], remover: false, tier: "large-turbo" },
    { modelDir: "/m/", models: ["ggml-small.en.bin"], remover: false, tier: "small" },
    { modelDir: "", models: ["ggml-base.en.bin"], remover: false, tier: "base" },
    { modelDir: "/m", models: ["ggml-base.en.bin"], remover: true, tier: "small" },
    { modelDir: "/m", models: ["GGML-BASE.EN.BIN"], remover: false, tier: "base" },
    { modelDir: "/m", models: ["ggml-large-v3-turbo.bin"], remover: true, tier: "large-turbo" },
  ];
  const removeWhisperModel = removeIns.map((i) => ({ in: i, out: rt.removeWhisperModel(deps(i), i.tier) }));

  type GateIn = { capable: boolean; binAvailable: boolean; running: boolean; installActive: boolean; sttProvider: string; sttUrl: string };
  const g = (over: Partial<GateIn>): GateIn => ({ capable: true, binAvailable: true, running: false, installActive: false, sttProvider: "whisper", sttUrl: "", ...over });
  const gateIns: GateIn[] = [
    g({}),
    g({ sttProvider: "elevenlabs" }),
    g({ sttProvider: "" }),
    g({ sttProvider: "Whisper" }),
    g({ capable: false }),
    g({ binAvailable: false }),
    g({ running: true }),
    g({ installActive: true }),
    g({ sttUrl: "http://127.0.0.1:9111" }),
    g({ sttUrl: "http://localhost:9000" }),
    g({ sttUrl: "http://LOCALHOST:9000/v1" }),
    g({ sttUrl: "http://[::1]:9111" }),
    g({ sttUrl: "http://stt.example.com:9000" }),
    g({ sttUrl: "https://127.0.0.2" }),
    g({ sttUrl: "http://127.1:9111" }),
    g({ sttUrl: "http://0x7f.0.0.1" }),
    g({ sttUrl: "localhost:9000" }),
    g({ sttUrl: "not a url" }),
    g({ sttUrl: "/relative/path" }),
    g({ sttUrl: "http://user:pw@localhost:1/" }),
    g({ sttUrl: "http://localhost.:9000" }),
    g({ sttUrl: "http://ünïcode.example/" }),
    g({ sttUrl: "file:///tmp/x" }),
    g({ sttUrl: " http://localhost:9000 " }),
  ];
  const shouldAutostartWhisper = gateIns.map((i) => {
    const status = { capable: i.capable, binAvailable: i.binAvailable, running: i.running, install: { active: i.installActive } } as unknown as WhisperStatusView;
    return { in: i, out: rt.shouldAutostartWhisper(status, { sttProvider: i.sttProvider, sttUrl: i.sttUrl }) };
  });

  return {
    whisperStatus,
    removeWhisperModel,
    shouldAutostartWhisper,
    // Zero-argument: a single case is the whole input space.
    whisperModelFiles: [{ in: null, out: rt.whisperModelFiles() }],
  };
}
