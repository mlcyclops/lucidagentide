// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Writes the scripts a served preview page carries, from where they are written (desktop/preview_bridge.ts), to the
// files the Rust engine embeds. `cargo test -p lucid-engine` compares both engines' pages, so a stale copy fails there.
import { join } from "node:path";
import { PREVIEW_BRIDGE_JS, PREVIEW_SHIM_JS, PREVIEW_ZOOM_JS } from "../desktop/preview_bridge.ts";
import { PREVIEW_MUTE_JS, PREVIEW_MUTE_LISTEN_JS } from "../desktop/preview_mute.ts";

const out = join(import.meta.dirname, "../native/crates/lucid-engine/src/preview_files");
const files = { "shim.js": PREVIEW_SHIM_JS + PREVIEW_MUTE_JS + PREVIEW_MUTE_LISTEN_JS, "bridge.js": PREVIEW_BRIDGE_JS, "zoom.js": PREVIEW_ZOOM_JS };
for (const [name, text] of Object.entries(files)) await Bun.write(join(out, name), text);
