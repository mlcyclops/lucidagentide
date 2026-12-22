// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for whisper_binaries: calls the original TS functions.
import { whisperBinarySpec, keepWhisperMember } from "../../../../../desktop/whisper_binaries.ts";

export default function cases(): Record<string, unknown[]> {
  const pa: [string, string][] = [["linux", "x64"], ["linux", "arm64"], ["win32", "x64"], ["darwin", "arm64"], ["darwin", "x64"],
    ["win32", "arm64"], ["aix", "ppc"], ["", ""], ["Linux", "x64"], ["linux-x64", ""], ["linux", "x64-"], ["darwin", "ärm64"]];
  const names = ["", "whisper-server", "whisper-server.exe", "whisper-server.app", ".so", ".dll", "libwhisper.so", "libwhisper.so.1.9.1",
    "libwhisper.1.9.1.dylib", "libggml.dylib.2", "libggml.so.1a", "libggml.so.1.2.3.4", "libggml-cpu-zen4.so", "libparakeet.so",
    "whisper.dll", "ggml.dll", "ggml-base.dll", "ggml.DLL", "GGML.dll", "SDL2.dll", "parakeet.dll", "lib/libggml.so", "libwhisperX.so",
    "whisper-cli", "LICENSE", "libggml.so.", "ggml", "ggmlé.dll", "libwhisper.dll", "whisper.dll.so"];
  return {
    whisperBinarySpec: pa.map(([platform, arch]) => ({ in: { platform, arch }, out: whisperBinarySpec(platform, arch) })),
    keepWhisperMember: names.map((n) => ({ in: n, out: keepWhisperMember(n) })),
  };
}
