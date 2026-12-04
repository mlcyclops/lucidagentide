// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// tools/sketch/cli.ts - `bun tools/sketch/cli.ts <file.json> [--out <dir>] [--format html,svg,excalidraw]
// [--theme light|dark|auto] [--static] [--compact] [--font hand|clean]`. The file is one diagram spec or
// `{ title, subtitle?, diagrams: [{ id, heading, description, spec }] }`. Prints the path of every file written.

import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { basename, dirname, extname, join, resolve } from "node:path";
import { toExcalidraw } from "./excalidraw.ts";
import { renderHtml } from "./html.ts";
import type { FontMode } from "./layout.ts";
import { renderSvg } from "./render.ts";
import { normalizeDoc, sanitizeId, type Theme } from "./spec.ts";

const FORMATS = ["html", "svg", "excalidraw"] as const;
type Format = (typeof FORMATS)[number];

export const USAGE = [
  "LUCID Sketch: draw architecture, data-flow and user-flow diagrams from a small JSON spec.",
  "",
  "usage: bun tools/sketch/cli.ts <file.json> [options]",
  "  --out <dir>                    output folder (default: next to the input file)",
  "  --format html,svg,excalidraw   what to write (default: all three)",
  "  --theme light|dark|auto        color theme (default: auto, follows the viewer)",
  "  --static                       no draw-in animation and no flow particles",
  "  --compact                      SVG only: no minimum frame, tight margin (for embedding in a narrow column)",
  "  --font hand|clean              handwriting or clean type (default: hand)",
  "",
  "The file is one diagram spec or { title, subtitle?, diagrams: [{ id, heading, description, spec }] }.",
].join("\n");

export interface CliIo { out: (line: string) => void; err: (line: string) => void }

interface Args { file: string; out: string | null; formats: Format[]; theme: Theme; static: boolean; compact: boolean; font: FontMode }

function parseArgs(argv: readonly string[]): Args | { help: true } | { error: string } {
  const args: Args = { file: "", out: null, formats: [...FORMATS], theme: "auto", static: false, compact: false, font: "hand" };
  for (let i = 0; i < argv.length; i++) {
    const raw = argv[i]!;
    if (raw === "--help" || raw === "-h") return { help: true };
    if (!raw.startsWith("--")) {
      if (args.file) return { error: `unexpected argument "${raw}"` };
      args.file = raw;
      continue;
    }
    if (raw === "--static") {
      args.static = true;
      continue;
    }
    if (raw === "--compact") {
      args.compact = true;
      continue;
    }
    const eq = raw.indexOf("=");
    const name = eq < 0 ? raw : raw.slice(0, eq);
    const value = eq < 0 ? argv[++i] : raw.slice(eq + 1);
    if (value === undefined) return { error: `${name} needs a value` };
    switch (name) {
      case "--out":
        args.out = value;
        break;
      case "--format": {
        const wanted = value.split(",").map((s) => s.trim().toLowerCase()).filter(Boolean);
        const bad = wanted.find((f) => !(FORMATS as readonly string[]).includes(f));
        if (bad || wanted.length === 0) return { error: `unknown format "${bad ?? value}" (use html, svg, excalidraw)` };
        args.formats = FORMATS.filter((f) => wanted.includes(f));
        break;
      }
      case "--theme":
        if (value !== "light" && value !== "dark" && value !== "auto") return { error: `unknown theme "${value}" (use light, dark, auto)` };
        args.theme = value;
        break;
      case "--font":
        if (value !== "hand" && value !== "clean") return { error: `unknown font "${value}" (use hand, clean)` };
        args.font = value;
        break;
      default:
        return { error: `unknown option ${name}` };
    }
  }
  if (!args.file) return { error: "missing input file" };
  return args;
}

/** Run the CLI; returns the process exit code. */
export function runCli(argv: readonly string[], io: CliIo = { out: (l) => console.log(l), err: (l) => console.error(l) }): number {
  const parsed = parseArgs(argv);
  if ("help" in parsed) {
    io.out(USAGE);
    return 0;
  }
  if ("error" in parsed) {
    io.err(`error: ${parsed.error}\n\n${USAGE}`);
    return 1;
  }
  const file = resolve(parsed.file);
  let raw: unknown;
  try {
    raw = JSON.parse(readFileSync(file, "utf8").replace(/^\uFEFF/, ""));
  } catch (e) {
    io.err(`error: cannot read ${file} as JSON: ${e instanceof Error ? e.message : String(e)}`);
    return 1;
  }
  const { doc, warnings } = normalizeDoc(raw);
  for (const w of warnings) io.err(`warning: ${w}`);

  const outDir = parsed.out ? resolve(parsed.out) : dirname(file);
  const base = sanitizeId(basename(file, extname(file)), "diagram");
  const single = doc.diagrams.length === 1;
  const written: string[] = [];
  const emit = (name: string, content: string): void => {
    const path = join(outDir, name);
    writeFileSync(path, content);
    written.push(path);
  };
  try {
    mkdirSync(outDir, { recursive: true });
    for (const format of parsed.formats) {
      if (format === "html") emit(`${base}.html`, renderHtml(doc, { theme: parsed.theme, static: parsed.static, font: parsed.font }));
      else {
        for (const d of doc.diagrams) {
          const stem = single ? base : `${base}.${d.id}`;
          if (format === "svg") {
            const svg = renderSvg(d.spec, { theme: parsed.theme, static: parsed.static, compact: parsed.compact, font: parsed.font, idPrefix: d.id });
            emit(`${stem}.svg`, `<?xml version="1.0" encoding="UTF-8"?>\n${svg}\n`);
          } else {
            const scene = toExcalidraw(d.spec, { font: parsed.font, theme: parsed.theme });
            emit(`${stem}.excalidraw`, `${JSON.stringify(scene, null, 2)}\n`);
          }
        }
      }
    }
  } catch (e) {
    io.err(`error: cannot write to ${outDir}: ${e instanceof Error ? e.message : String(e)}`);
    return 1;
  }
  for (const p of written) io.out(p);
  return 0;
}

if (import.meta.main) process.exitCode = runCli(process.argv.slice(2));
