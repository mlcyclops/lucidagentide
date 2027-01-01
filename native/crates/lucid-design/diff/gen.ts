// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Regenerates tests/fixtures/differential.json from the TS modules:
//   bun native/crates/lucid-design/diff/gen.ts
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import agentView from "./cases_agent_view.ts";
import anim from "./cases_anim.ts";
import blend from "./cases_blend.ts";
import color from "./cases_color.ts";
import doc from "./cases_doc.ts";
import sniff from "./cases_sniff.ts";
import svgCheck from "./cases_svg_check.ts";

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, "..", "tests", "fixtures", "differential.json");
const all = { agent_view: agentView(), anim: anim(), blend: blend(), color: color(), doc: doc(), sniff: sniff(), svg_check: svgCheck() };
mkdirSync(dirname(out), { recursive: true });
// One line per case keeps the file small and its diffs readable.
const lines = (v: unknown): string =>
  Array.isArray(v) ? `[\n${v.map((x) => JSON.stringify(x)).join(",\n")}\n]`
    : `{\n${Object.entries(v as Record<string, unknown>).map(([k, x]) => `${JSON.stringify(k)}:${typeof x === "object" && x !== null ? lines(x) : JSON.stringify(x)}`).join(",\n")}\n}`;
writeFileSync(out, `${lines(all)}\n`);
