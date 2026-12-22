// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential case generator for whisper_manager: export default function cases(): Record<string, unknown[]>.
// resolveWhisperBin is pure with injected I/O, so every case carries its fake env / filesystem / PATH.
// downloadWhisperModel (async) and spawnWhisperServer (real process) are covered by tests/ts_whisper_manager.rs.
import { resolveWhisperBin } from "../../../../../desktop/whisper_manager.ts";

interface BinIn {
  env: Record<string, string>;
  existing: string[];
  which: Record<string, string>;
  resourcesPath: string | null;
  stagedDir: string | null;
  platform: string;
}

const b = (over: Partial<BinIn>): BinIn => ({ env: {}, existing: [], which: {}, resourcesPath: null, stagedDir: null, platform: "darwin", ...over });

export default function cases(): Record<string, unknown[]> {
  const ins: BinIn[] = [
    b({}),
    b({ env: { LUCID_WHISPER_BIN: "/opt/ws" }, existing: ["/opt/ws"] }),
    b({ env: { LUCID_WHISPER_BIN: "/opt/ws" }, which: { "whisper-server": "/usr/bin/whisper-server" } }),
    b({ env: { LUCID_WHISPER_BIN: "" }, existing: [""], which: { "whisper-server": "/usr/bin/whisper-server" } }),
    b({ env: { OTHER: "/x" }, existing: ["/x"] }),
    b({ resourcesPath: "/app/res", existing: ["/app/res/whisper/whisper-server"] }),
    b({ resourcesPath: "/app/res/", existing: ["/app/res//whisper/whisper-server"] }),
    b({ resourcesPath: "/app/res", platform: "win32", existing: ["/app/res/whisper/whisper-server", "/app/res/whisper/whisper-server.exe"] }),
    b({ resourcesPath: "C:\\Program Files\\LUCID\\resources", platform: "win32", existing: ["C:\\Program Files\\LUCID\\resources/whisper/whisper-server.exe"] }),
    b({ resourcesPath: "", stagedDir: "", existing: ["/whisper/whisper-server", "/whisper-server"] }),
    b({ stagedDir: "/home/u/.omp/whisper/bin", existing: ["/home/u/.omp/whisper/bin/whisper-server"] }),
    b({ resourcesPath: "/app/res", stagedDir: "/staged", existing: ["/app/res/whisper/whisper-server", "/staged/whisper-server"] }),
    b({ stagedDir: "/staged", existing: ["/staged/whisper-server"], which: { "whisper-server": "/usr/bin/whisper-server" } }),
    b({ which: { "whisper-server": "/usr/local/bin/whisper-server" } }),
    b({ platform: "win32", which: { "whisper-server.exe": "C:/ws.exe" } }),
    b({ platform: "win32", which: { "whisper-server": "C:/bin/whisper-server" } }),
    b({ platform: "win32", which: { "whisper-server.exe": "C:/a.exe", "whisper-server": "C:/b" } }),
    b({ platform: "linux", which: { "whisper-cli": "/usr/bin/whisper-cli" } }),
    b({ platform: "linux", which: { "whisper-server": "" } }),
    b({ env: { LUCID_WHISPER_BIN: "/Users/Zoë/bin/whisper sërver" }, existing: ["/Users/Zoë/bin/whisper sërver"] }),
    b({ resourcesPath: "/ресурсы", existing: ["/ресурсы/whisper/whisper-server"], platform: "linux" }),
    b({ env: { LUCID_WHISPER_BIN: "/opt/ws" }, resourcesPath: "/app/res", stagedDir: "/staged", existing: ["/opt/ws", "/app/res/whisper/whisper-server", "/staged/whisper-server"], which: { "whisper-server": "/usr/bin/whisper-server" } }),
  ];
  return {
    resolveWhisperBin: ins.map((i) => {
      const existing = new Set(i.existing);
      const out = resolveWhisperBin({
        env: i.env,
        exists: (p) => existing.has(p),
        which: (n) => (n in i.which ? i.which[n]! : null),
        ...(i.resourcesPath === null ? {} : { resourcesPath: i.resourcesPath }),
        ...(i.stagedDir === null ? {} : { stagedDir: i.stagedDir }),
        platform: i.platform,
      });
      return { in: i, out };
    }),
  };
}
