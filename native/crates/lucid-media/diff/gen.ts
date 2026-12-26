// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Regenerate: bun native/crates/lucid-media/diff/gen.ts (from repo root). Deterministic: no clocks, randomness or absolute paths.
import { writeFileSync } from "node:fs";
import creator_jobs from "./cases/creator_jobs.ts";
import creator_library from "./cases/creator_library.ts";
import creator_preamble from "./cases/creator_preamble.ts";
import figma_client from "./cases/figma_client.ts";
import voice_flags from "./cases/voice_flags.ts";
import whisper_binaries from "./cases/whisper_binaries.ts";
import whisper_capability from "./cases/whisper_capability.ts";
import whistle_assets from "./cases/whistle_assets.ts";
import whisper_install from "./cases/whisper_install.ts";
import whisper_runtime from "./cases/whisper_runtime.ts";
import whisper_manager from "./cases/whisper_manager.ts";
import resample from "./cases/resample.ts";
import tts_backend from "./cases/tts_backend.ts";
import timeline from "./cases/timeline.ts";
import creator_editor from "./cases/creator_editor.ts";
import creator_blender from "./cases/creator_blender.ts";
import creator_hyperframes from "./cases/creator_hyperframes.ts";
import creator_drift from "./cases/creator_drift.ts";
import creator_dgx from "./cases/creator_dgx.ts";
import creator_dgx_vision from "./cases/creator_dgx_vision.ts";
import creator_probe from "./cases/creator_probe.ts";
import creator_openfilm from "./cases/creator_openfilm.ts";
import creator_image from "./cases/creator_image.ts";
import mix from "./cases/mix.ts";
import creator_mixer from "./cases/creator_mixer.ts";
import creator_monitor from "./cases/creator_monitor.ts";
type Cases = Record<string, unknown[]>;
const mods: Record<string, () => Cases | Promise<Cases>> = { creator_jobs, creator_library, creator_preamble, figma_client, voice_flags, whisper_binaries, whisper_capability, whistle_assets, whisper_install, whisper_runtime, whisper_manager, resample, tts_backend, timeline, creator_editor, mix, creator_mixer, creator_monitor, creator_blender, creator_image, creator_hyperframes, creator_openfilm, creator_drift, creator_dgx, creator_dgx_vision, creator_probe, };
const out: Record<string, Record<string, unknown[]>> = {};
for (const k of Object.keys(mods).sort()) out[k] = await mods[k]!();
writeFileSync(new URL("../tests/fixtures/differential.json", import.meta.url), JSON.stringify(out, null, 1) + "\n");
