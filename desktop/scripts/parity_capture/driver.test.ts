// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { existsSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import { runEntry, runStep } from "./driver.mjs";

let dir: string;
beforeAll(() => { dir = mkdtempSync(join(tmpdir(), "parity-driver-")); });
afterAll(() => rmSync(dir, { recursive: true, force: true }));

const ff = (args: string[]) => {
  const r = Bun.spawnSync(["ffmpeg", "-y", "-v", "error", ...args]);
  if (r.exitCode !== 0) throw new Error(r.stderr.toString());
};

type Opts = { rects?: Record<string, any>; frameStepped?: boolean; reportFrames?: number; clipFrames?: number };

function fake(opts: Opts = {}) {
  const calls: string[] = [];
  const rects = opts.rects ?? {};
  const clipFrames = opts.clipFrames ?? 60;
  const stage = {
    async navigate(to: string) { calls.push(`navigate:${to}`); },
    async click(t: any) { calls.push(`click:${t.name}`); },
    async hover(t: any) { calls.push(`hover:${t.name}`); },
    async type(t: any, text: string) { calls.push(`type:${t.name}:${text}`); },
    async key(k: string) { calls.push(`key:${k}`); },
    async waitFor(t: any, s: string) { calls.push(`waitFor:${t.name}:${s}`); },
    async settle(s: number) { calls.push(`settle:${s}`); },
    async rect(t: any) { calls.push(`rect:${t.name}`); return t.name in rects ? rects[t.name] : { x: 100, y: 80, w: 200, h: 100 }; },
    async still(out: string) {
      calls.push("still");
      ff(["-f", "lavfi", "-i", "testsrc=s=640x360:r=1:d=1", "-frames:v", "1", out]);
    },
  };
  const backend = {
    name: "fake",
    frameStepped: opts.frameStepped ?? true,
    async open() {},
    async reset() { calls.push("reset"); },
    async runSetup(steps: any[]) { calls.push("runSetup:" + steps.map((s) => s.do + ":" + (s.target?.name ?? s.seconds ?? "")).join(",")); },
    async record(out: string, o: any, script: (s: any) => Promise<void>) {
      calls.push("record:start");
      await script(stage);
      calls.push("record:end");
      ff(["-f", "lavfi", "-i", `testsrc=s=640x360:r=30:d=${clipFrames / 30}`, "-frames:v", String(clipFrames), "-c:v", "libx264", "-pix_fmt", "yuv420p", out]);
      return { frames: opts.reportFrames ?? clipFrames, fps: 30, seconds: clipFrames / 30, frameStepped: backend.frameStepped };
    },
    async close() {},
  };
  return { backend, stage, calls };
}

const T = (name: string) => ({ role: "button", name });
const entry = (over: any = {}) => ({
  id: "UNIT-ONE",
  rows: ["UNIT-001"],
  title: "t",
  setup: [{ do: "settle", seconds: 0.01 }],
  steps: [
    { do: "click", target: T("A") },
    { do: "click", target: T("B") },
    { do: "click", target: T("C") },
  ],
  still_at: "end",
  annotate: { target: T("B"), caption: "caption here" },
  ...over,
});
const run = (backend: any, e: any, side = "before", defaults: any = { fps: 30 }) =>
  runEntry(backend, e, { outDir: join(dir, "out-" + e.id + side), workDir: join(dir, "work"), side, defaults });
const idx = (calls: string[], s: string) => calls.findIndex((c) => c === s || c.startsWith(s));

describe("runStep", () => {
  test("dispatches every step kind to the stage", async () => {
    const { stage, calls } = fake();
    await runStep(stage, { do: "navigate", to: "/x" });
    await runStep(stage, { do: "click", target: T("A") });
    await runStep(stage, { do: "hover", target: T("A") });
    await runStep(stage, { do: "type", target: T("A"), text: "hi" });
    await runStep(stage, { do: "key", keys: "Escape" });
    await runStep(stage, { do: "wait_for", target: T("A"), state: "gone", timeout_s: 1 });
    await runStep(stage, { do: "settle", seconds: 0.2 });
    expect(calls).toEqual(["navigate:/x", "click:A", "hover:A", "type:A:hi", "key:Escape", "waitFor:A:gone", "settle:0.2"]);
  });
  test("optional step with a missing target is skipped", async () => {
    const { stage, calls } = fake({ rects: { Gone: null } });
    await runStep(stage, { do: "click", target: T("Gone"), optional: true });
    expect(calls.some((c) => c.startsWith("click:"))).toBe(false);
  }, 15_000);
  test("optional step with a present target runs", async () => {
    const { stage, calls } = fake();
    await runStep(stage, { do: "click", target: T("Here"), optional: true });
    expect(calls).toContain("click:Here");
  });
  test("non-optional step is not skipped when rect is null", async () => {
    const { stage, calls } = fake({ rects: { Gone: null } });
    await runStep(stage, { do: "click", target: T("Gone") });
    expect(calls).toContain("click:Gone");
  });
  test("unknown step kind throws naming it", async () => {
    const { stage } = fake();
    await expect(runStep(stage, { do: "teleport" })).rejects.toThrow(/teleport/);
  });
});

// runEntry renders real clips: skipped, not failed, without ffmpeg and ffprobe on PATH (the Windows runner).
describe.skipIf(!Bun.which("ffmpeg") || !Bun.which("ffprobe"))("runEntry", () => {
  test("defaults.setup runs before entry.setup, both before record", async () => {
    const f = fake();
    await run(f.backend, entry(), "before", { fps: 30, setup: [{ do: "click", target: T("Default") }] });
    const setups = f.calls.filter((c) => c.startsWith("runSetup:")).join("|");
    expect(setups).toContain("Default");
    expect(setups).toContain("settle");
    expect(setups.indexOf("Default")).toBeLessThan(setups.indexOf("settle"));
    expect(idx(f.calls, "reset")).toBeLessThan(idx(f.calls, "runSetup:"));
    expect(f.calls.lastIndexOf(f.calls.filter((c) => c.startsWith("runSetup:")).at(-1)!)).toBeLessThan(idx(f.calls, "record:start"));
  });

  test("still is taken right after step still_at (index)", async () => {
    const f = fake();
    await run(f.backend, entry({ still_at: 1, id: "UNIT-IDX" }));
    const rec = f.calls.slice(idx(f.calls, "record:start"));
    const stillAt = rec.indexOf("still");
    const before = rec.slice(0, stillAt).filter((c) => c.startsWith("click:"));
    const after = rec.slice(stillAt).filter((c) => c.startsWith("click:"));
    expect(before).toEqual(["click:A", "click:B"]);
    expect(after).toEqual(["click:C"]);
    expect(rec.filter((c) => c === "still").length).toBe(1);
  });

  test("still_at end takes the still after the last step", async () => {
    const f = fake();
    await run(f.backend, entry({ id: "UNIT-END" }));
    const rec = f.calls.slice(idx(f.calls, "record:start"));
    expect(rec.lastIndexOf("click:C")).toBeLessThan(rec.indexOf("still"));
    expect(rec.filter((c) => c === "still").length).toBe(1);
  });

  test("lead-in settle precedes the first step", async () => {
    const f = fake();
    await run(f.backend, entry({ id: "UNIT-LEAD" }));
    const rec = f.calls.slice(idx(f.calls, "record:start"));
    expect(rec.findIndex((c) => c.startsWith("settle:"))).toBeLessThan(rec.indexOf("click:A"));
  });

  test("output names are <ID>-<side>.mp4 and .png, record names match", async () => {
    const f = fake();
    const out = join(dir, "out-names");
    const rec = await runEntry(f.backend, entry({ id: "UNIT-NAME" }), { outDir: out, workDir: join(dir, "work"), side: "after", defaults: { fps: 30 } });
    expect(existsSync(join(out, "UNIT-NAME-after.mp4"))).toBe(true);
    expect(existsSync(join(out, "UNIT-NAME-after.png"))).toBe(true);
    expect(rec.mp4).toBe("UNIT-NAME-after.mp4");
    expect(rec.png).toBe("UNIT-NAME-after.png");
    expect(rec.frames).toBe(60);
  });

  test("frame-stepped backend reporting a different frame count makes runEntry throw", async () => {
    const f = fake({ frameStepped: true, reportFrames: 59, clipFrames: 60 });
    await expect(run(f.backend, entry({ id: "UNIT-FRAMES" }))).rejects.toThrow(/frames|59|60/);
  });

  test("a live backend with a differing frame count does not throw", async () => {
    const f = fake({ frameStepped: false, reportFrames: 59, clipFrames: 60 });
    const rec = await run(f.backend, entry({ id: "UNIT-LIVE" }));
    expect(rec.frames).toBe(60);
  });

  test("approximate rect yields box_approximate true; exact rect omits it", async () => {
    const a = fake({ rects: { B: { x: 100, y: 80, w: 200, h: 100, approximate: true } } });
    expect((await run(a.backend, entry({ id: "UNIT-APPROX" }))).box_approximate).toBe(true);
    const b = fake();
    expect((await run(b.backend, entry({ id: "UNIT-EXACT" }))).box_approximate).toBeFalsy();
  });
});
