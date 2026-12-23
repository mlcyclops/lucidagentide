// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/export.json from the TypeScript encoders:
// bun native/crates/lucid-design/diff/gen_export.ts
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import gif from "./cases_gif.ts";
import png from "./cases_png.ts";
import psd from "./cases_psd.ts";
import resample from "./cases_resample.ts";
import svgExport from "./cases_svg_export.ts";
import svgImport from "./cases_svg_import.ts";

const out = join(dirname(fileURLToPath(import.meta.url)), "..", "tests", "fixtures", "export.json");
const all = { resample: resample(), png: await png(), gif: gif(), psd: psd(), svg_export: svgExport(), svg_import: svgImport() };
mkdirSync(dirname(out), { recursive: true });
writeFileSync(out, JSON.stringify(all) + "\n");
