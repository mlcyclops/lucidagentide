// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Differential cases for blender_cli and creator_blender (see tests/differential.rs).
import { blenderRenderArgv, classifyBlenderOutput, type BlenderRenderInput } from "../../../../../harness/creator/blender_cli.ts";
import { blenderJobNeed, runBlenderRender, type BlenderRunInput } from "../../../../../desktop/creator_blender.ts";

export default async function cases(): Promise<Record<string, unknown[]>> {
  const base = { exe: "/opt/blender", blend: "/p/s.blend", outPattern: "/o/f_####" };
  const inputs: Record<string, unknown>[] = [
    { ...base }, { ...base, frame: 0 }, { ...base, frame: -0 }, { ...base, frame: 3.5 }, { ...base, frame: -2 },
    { ...base, frame: 1e20 }, { ...base, frame: 1, range: { start: 1, end: 2 } }, { ...base, range: { start: 1, end: 3600 } },
    { ...base, range: { start: 0, end: 3600 } }, { ...base, range: { start: 9, end: 2 } }, { ...base, range: { start: 1.5, end: 2 } },
    { ...base, range: { start: 1, end: -1 } }, { ...base, frame: 1, exe: "\u{feff} " }, { ...base, frame: 1, blend: "\u{85}" },
    { ...base, frame: 1, outPattern: " \t" }, { ...base, frame: 1, exe: "a\u{1}b" }, { ...base, frame: 1, scene: "x\u{7f}" },
    { ...base, frame: 1, scene: "é".repeat(200) + "\n" }, { ...base, frame: 1, scene: "a".repeat(159) + "😀\n" },
    { ...base, frame: 1, scene: "../.." }, { ...base, frame: 1, blend: "/p/..\\s.blend" }, { ...base, frame: 1, blend: "..blend" },
    { ...base, frame: 1, blend: "/p/s.Blend" }, { ...base, frame: 1, pythonScript: "x.PY" }, { ...base, frame: 1, pythonScript: "" },
    { ...base, frame: 1, format: "png" }, { ...base, frame: 1, engine: "" },
    { ...base, frame: 7, format: "WEBP", scene: "S", engine: "BLENDER_EEVEE_NEXT", pythonScript: "/p/a.py" },
  ];
  const outputs: [number | null, string, string][] = [
    [0, "", ""], [null, "", ""], [1, "", ""], [-1073741819, "Saved: 'a'", ""], [3221225477, "", "x"],
    [0, "Saved: 'a'\r\nSaved: b\r\nSaved:c \nSaved:\u{feff} d\u{feff}\n", ""], [0, "Saved: ''\nSaved:\nSaved:   \n", ""],
    [0, "x Saved: nope Saved: 'yes' Saved: 'two'", ""], [0, "", "Saved: /from/stderr\u{2028}tail"],
    [0, "Saved: it's\nSaved: 'unterminated", ""], [2, "ok\nError: first\u{1b}[0m", "Error: second\nlast\n \u{feff}\n"],
    [3, "out", "one\ntwo\r\n\n"], [3, "", "\u{feff}\n  \n"], [1, "Error: " + "a".repeat(392) + "😀tail", ""],
    [0, "Saved: '" + "b".repeat(399) + "😀😀'", ""],
  ];
  const admission = { ok: true, cpuPct: 1.5, memPct: null, gpuPct: 3, vramPct: 4, gpuEvidenceMissing: true, reason: "" };
  const saved = { code: 0, stdout: "Saved: 'a.png'\n", stderr: "" };
  const runs: { input: Record<string, unknown>; spawn: unknown; missing?: string[] }[] = [
    { input: { ...base, frame: 1, admission }, spawn: saved },
    { input: { ...base, frame: 1, admission, timeoutMs: 0.5, cwd: "" }, spawn: saved },
    { input: { ...base, frame: 1, admission, timeoutMs: 1e12, label: "é".repeat(130) }, spawn: saved },
    { input: { ...base, frame: 1, admission, label: "" }, spawn: { code: 4, stdout: "", stderr: "" } },
    { input: { ...base, frame: 1, admission: { ...admission, ok: false, reason: "busy" } }, spawn: saved },
    { input: { ...base, frame: 1, admission: null }, spawn: saved },
    { input: { ...base, frame: 1, admission, pythonScript: "/p/a.py" }, spawn: saved },
    { input: { ...base, frame: 1, admission }, spawn: saved, missing: ["/opt/blender"] },
    { input: { ...base, frame: 1, admission }, spawn: saved, missing: ["/p/s.blend"] },
    { input: { ...base, admission }, spawn: saved },
    { input: { ...base, frame: 1, admission }, spawn: { throws: "boom" } },
  ];
  const ran = [];
  for (const run of runs) {
    const ledger: string[] = [];
    const spawns: unknown[] = [];
    let ids = 0;
    let clock = 1000;
    const result = await runBlenderRender({
      spawn: async (argv, opts) => {
        spawns.push(opts);
        const s = run.spawn as { throws?: string; code: number; stdout: string; stderr: string };
        if (s.throws) throw s.throws;
        return s;
      },
      jobIo: { ensureDir: () => {}, readText: () => ledger.join("\n"), appendLine: (_p, l) => { ledger.push(l); }, now: () => 5, id: () => `job${++ids}` },
      exists: (p) => !(run.missing ?? []).includes(p),
      now: () => (clock += 250),
    }, "/b", run.input as unknown as BlenderRunInput);
    ran.push({ in: run, out: { result, spawns, ledger: ledger.map((l) => JSON.parse(l)) } });
  }
  return {
    blenderRenderArgv: inputs.map((input) => ({ in: input, out: blenderRenderArgv(input as unknown as BlenderRenderInput) })),
    classifyBlenderOutput: outputs.map(([code, stdout, stderr]) => ({ in: { code, stdout, stderr }, out: classifyBlenderOutput(code, stdout, stderr) })),
    blenderJobNeed: [{}, { engine: "BLENDER_WORKBENCH", vramMB: 10 }, { vramMB: -1 }, { label: "x".repeat(121), vramMB: 0.5 }, { blend: "b".repeat(200) }].map((over) => {
      const input = { ...base, frame: 1, ...over };
      return { in: input, out: blenderJobNeed(input as unknown as BlenderRunInput) };
    }),
    runBlenderRender: ran,
  };
}
