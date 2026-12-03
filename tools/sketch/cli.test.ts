// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

import { afterAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { runCli } from "./cli.ts";

const work = mkdtempSync(join(tmpdir(), "lucid-sketch-"));
afterAll(() => rmSync(work, { recursive: true, force: true }));

const SKILL = join(import.meta.dir, "..", "..", "skills", "builtin", "design", "lucid-sketch", "lucid-sketch");
const EXAMPLES = join(SKILL, "examples");

function run(argv: string[]): { code: number; out: string[]; err: string[] } {
  const out: string[] = [];
  const err: string[] = [];
  const code = runCli(argv, { out: (l) => out.push(l), err: (l) => err.push(l) });
  return { code, out, err };
}

function fixture(name: string, data: unknown): string {
  const path = join(work, name);
  writeFileSync(path, JSON.stringify(data));
  return path;
}

const SPEC = { title: "One", nodes: [{ id: "a", title: "A" }, { id: "b", title: "B" }], edges: [{ from: "a", to: "b" }] };

describe("runCli", () => {
  test("a single spec writes html, svg and excalidraw and prints each path", () => {
    const file = fixture("one.json", SPEC);
    const outDir = join(work, "single");
    const r = run([file, "--out", outDir]);
    expect(r.code).toBe(0);
    expect(r.err).toEqual([]);
    expect(r.out.map((p) => p.slice(outDir.length + 1)).sort()).toEqual(["one.excalidraw", "one.html", "one.svg"]);
    for (const p of r.out) expect(existsSync(p)).toBe(true);
    expect(readFileSync(join(outDir, "one.html"), "utf8").startsWith("<!doctype html>")).toBe(true);
    expect(readFileSync(join(outDir, "one.svg"), "utf8").startsWith('<?xml version="1.0" encoding="UTF-8"?>\n<svg xmlns=')).toBe(true);
    expect(JSON.parse(readFileSync(join(outDir, "one.excalidraw"), "utf8")).type).toBe("excalidraw");
  });

  test("a multi-diagram document makes one page and one svg and scene per diagram", () => {
    const file = fixture("multi.json", {
      title: "Tour",
      diagrams: [
        { id: "context", heading: "Context", spec: SPEC },
        { id: "flow", heading: "Flow", spec: SPEC },
      ],
    });
    const outDir = join(work, "multi");
    const r = run([file, "--out", outDir]);
    expect(r.code).toBe(0);
    expect(readdirSync(outDir).sort()).toEqual([
      "multi.context.excalidraw", "multi.context.svg", "multi.flow.excalidraw", "multi.flow.svg", "multi.html",
    ]);
  });

  test("--format, --theme, --static and --font are honored", () => {
    const file = fixture("opts.json", SPEC);
    const outDir = join(work, "opts");
    const r = run([file, `--out=${outDir}`, "--format", "svg", "--theme", "dark", "--static", "--font", "clean"]);
    expect(r.code).toBe(0);
    expect(readdirSync(outDir)).toEqual(["opts.svg"]);
    const svg = readFileSync(join(outDir, "opts.svg"), "utf8");
    expect(svg).toContain("sk-dark");
    expect(svg).toContain("sk-clean");
    expect(svg).not.toContain("animateMotion");
  });

  test("by default files land next to the input", () => {
    const file = fixture("beside.json", SPEC);
    const r = run([file, "--format", "html"]);
    expect(r.code).toBe(0);
    expect(r.out).toEqual([join(work, "beside.html")]);
  });

  test("normalization warnings go to stderr, not stdout", () => {
    const file = fixture("warn.json", { nodes: [{ id: "a" }], edges: [{ from: "a", to: "ghost" }] });
    const r = run([file, "--out", join(work, "warn"), "--format", "svg"]);
    expect(r.code).toBe(0);
    expect(r.err.some((l) => l.startsWith("warning:") && l.includes("ghost"))).toBe(true);
    expect(r.out.every((l) => !l.startsWith("warning:"))).toBe(true);
  });

  test("bad input fails with a message and a non-zero code", () => {
    const bad = join(work, "bad.json");
    writeFileSync(bad, "{ not json");
    const cases: string[][] = [
      [],
      [join(work, "missing.json")],
      [bad],
      [fixture("x.json", SPEC), "--format", "pdf"],
      [fixture("y.json", SPEC), "--theme", "neon"],
      [fixture("z.json", SPEC), "--font", "comic"],
      [fixture("w.json", SPEC), "--nope"],
      [fixture("v.json", SPEC), "--out"],
      [fixture("u.json", SPEC), "extra.json"],
    ];
    for (const argv of cases) {
      const r = run(argv);
      expect(r.code).toBe(1);
      expect(r.err.length).toBeGreaterThan(0);
      expect(r.out).toEqual([]);
    }
  });

  test("--help prints the usage and succeeds", () => {
    const r = run(["--help"]);
    expect(r.code).toBe(0);
    expect(r.out.join("\n")).toContain("usage: bun tools/sketch/cli.ts");
  });
});

describe("skill examples", () => {
  const examples = existsSync(EXAMPLES) ? readdirSync(EXAMPLES).filter((f) => f.endsWith(".json")).sort() : [];

  test("the skill ships three examples", () => {
    expect(examples.length).toBe(3);
  });

  for (const name of examples) {
    test(`${name} renders cleanly to html, svg and excalidraw`, () => {
      const outDir = join(work, `ex-${name}`);
      const r = run([join(EXAMPLES, name), "--out", outDir]);
      expect(r.err).toEqual([]);
      expect(r.code).toBe(0);
      expect(r.out.some((p) => p.endsWith(".html"))).toBe(true);
      expect(r.out.some((p) => p.endsWith(".svg"))).toBe(true);
      expect(r.out.some((p) => p.endsWith(".excalidraw"))).toBe(true);
      const html = readFileSync(r.out.find((p) => p.endsWith(".html"))!, "utf8");
      expect(html).toContain("<svg");
      expect(html).not.toMatch(/https?:/);
    });
  }

  test("the skill wrapper script forwards argv to the engine", () => {
    const script = join(SKILL, "scripts", "sketch.ts");
    const outDir = join(work, "wrapper");
    const spawned = Bun.spawnSync([process.execPath, script, join(EXAMPLES, examples[0] ?? "missing.json"), "--out", outDir, "--format", "svg"]);
    expect(spawned.exitCode).toBe(0);
    expect(spawned.stdout.toString().trim().endsWith(".svg")).toBe(true);
  });
});
