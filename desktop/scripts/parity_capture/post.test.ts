// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import * as post from "./post.mjs";

let dir: string;
const run = (args: string[]) => {
  const r = Bun.spawnSync(["ffmpeg", "-y", "-v", "error", ...args]);
  if (r.exitCode !== 0) throw new Error(r.stderr.toString());
};
const raw = (png: string, w: number, h: number): Buffer => {
  const r = Bun.spawnSync(["ffmpeg", "-v", "error", "-i", png, "-f", "rawvideo", "-pix_fmt", "rgb24", "-"]);
  return Buffer.from(r.stdout);
};
const dims = (png: string) => {
  const r = Bun.spawnSync(["ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0", png]);
  const [w, h] = r.stdout.toString().trim().split(",").map(Number);
  return { w, h };
};

// These tests render real clips: without ffmpeg and ffprobe on PATH (the Windows runner) they are skipped, not failed.
const NO_FFMPEG = !Bun.which("ffmpeg") || !Bun.which("ffprobe");
beforeAll(() => {
  if (NO_FFMPEG) return;
  dir = mkdtempSync(join(tmpdir(), "parity-post-"));
  run(["-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", join(dir, "small.mp4")]);
  run(["-f", "lavfi", "-i", "color=c=black:s=640x360:r=30:d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", join(dir, "blank.mp4")]);
  run(["-f", "lavfi", "-i", "testsrc=s=640x360:r=1:d=1", "-frames:v", "1", join(dir, "ok.png")]);
  run(["-f", "lavfi", "-i", "color=c=0x202020:s=640x360", "-frames:v", "1", join(dir, "blank.png")]);
  run(["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=3,noise=alls=100:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-qp", "4", "-pix_fmt", "yuv420p", join(dir, "big.mp4")]);
});
afterAll(() => dir && rmSync(dir, { recursive: true, force: true }));

describe.skipIf(NO_FFMPEG)("probeClip", () => {
  test("reports frames fps size codec pix_fmt bytes seconds", async () => {
    const p = await post.probeClip(join(dir, "small.mp4"));
    expect(p.frames).toBe(60);
    expect(p.fps).toBe(30);
    expect(p.width).toBe(640);
    expect(p.height).toBe(360);
    expect(p.codec).toBe("h264");
    expect(p.pix_fmt).toBe("yuv420p");
    expect(p.bytes).toBe(statSync(join(dir, "small.mp4")).size);
    expect(p.seconds).toBeCloseTo(2, 1);
  });
});

describe.skipIf(NO_FFMPEG)("isBlank", () => {
  test("true for uniform clip and png", async () => {
    expect(await post.isBlank(join(dir, "blank.mp4"))).toBe(true);
    expect(await post.isBlank(join(dir, "blank.png"))).toBe(true);
  });
  test("false for a test pattern clip and png", async () => {
    expect(await post.isBlank(join(dir, "small.mp4"))).toBe(false);
    expect(await post.isBlank(join(dir, "ok.png"))).toBe(false);
  });
});

describe.skipIf(NO_FFMPEG)("fitSize", () => {
  test("brings an oversized clip under 10 MB, same frames and fps", async () => {
    const f = join(dir, "big.mp4");
    const before = await post.probeClip(f);
    expect(before.bytes).toBeGreaterThan(10_000_000); // precondition
    await post.fitSize(f);
    const after = await post.probeClip(f);
    expect(after.bytes).toBeLessThan(10_000_000);
    expect(after.frames).toBe(before.frames);
    expect(after.fps).toBe(before.fps);
    expect(after.pix_fmt).toBe("yuv420p");
  }, 120_000);
  test("leaves a small clip byte-identical", async () => {
    const f = join(dir, "small.mp4");
    const a = readFileSync(f);
    await post.fitSize(f);
    expect(Buffer.compare(a, readFileSync(f))).toBe(0);
  });
});

describe.skipIf(NO_FFMPEG)("annotateStill", () => {
  const box = { x: 100, y: 80, w: 200, h: 100 };
  test("draws the box border and a caption strip", async () => {
    const out = join(dir, "ann.png");
    await post.annotateStill(join(dir, "ok.png"), out, { box, caption: "Settings opens", id: "SHELL-BOOT" });
    const i = dims(join(dir, "ok.png"));
    const o = dims(out);
    const a = raw(join(dir, "ok.png"), i.w, i.h);
    const b = raw(out, o.w, o.h);
    // changed on the box top edge (row box.y, columns inside the box)
    let diff = 0;
    for (let x = box.x; x < box.x + box.w; x++) {
      const k = (box.y * i.w + x) * 3;
      const k2 = (box.y * o.w + x) * 3;
      if (a[k] !== b[k2] || a[k + 1] !== b[k2 + 1] || a[k + 2] !== b[k2 + 2]) diff++;
    }
    expect(diff).toBeGreaterThan(box.w / 2);
    // caption strip: taller, or bottom rows changed
    let bottomChanged = false;
    if (o.h === i.h) {
      for (let x = 0; x < i.w; x++) {
        const k = ((i.h - 4) * i.w + x) * 3;
        if (a[k] !== b[k] || a[k + 1] !== b[k + 1] || a[k + 2] !== b[k + 2]) { bottomChanged = true; break; }
      }
    }
    expect(o.h > i.h || bottomChanged).toBe(true);
    expect(o.w).toBeGreaterThanOrEqual(i.w);
  });
  test("survives caption with : ' \" % and backslash", async () => {
    const out = join(dir, "ann2.png");
    await post.annotateStill(join(dir, "ok.png"), out, { box, caption: "a:b 'c' \"d\" 100% \\e", id: "SHELL-BOOT" });
    expect(existsSync(out)).toBe(true);
    expect(statSync(out).size).toBeGreaterThan(0);
    expect(await post.isBlank(out)).toBe(false);
  });
});

describe.skipIf(NO_FFMPEG)("writeIndex", () => {
  test("merges entries across calls and keeps the side", async () => {
    const ev = join(dir, "ev-index");
    mkdirSync(ev, { recursive: true });
    const e = (n: number) => ({ rows: ["SHELL-001"], title: "t", caption: "c", mp4: "x.mp4", png: "x.png", frames: n, fps: 30, seconds: 1, bytes: 1 });
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": e(30) } });
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "B-2": e(45), "A-1": e(31) } });
    const idx = JSON.parse(readFileSync(join(ev, "index-before.json"), "utf8"));
    expect(idx.version).toBe(1);
    expect(idx.side).toBe("before");
    expect(idx.backend).toBe("electron");
    expect(idx.frame_stepped).toBe(true);
    expect(Object.keys(idx.entries).sort()).toEqual(["A-1", "B-2"]);
    expect(idx.entries["A-1"].frames).toBe(31); // newer wins
    expect(idx.entries["B-2"].frames).toBe(45);
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "C-3": e(1) } });
    const idx2 = JSON.parse(readFileSync(join(ev, "index-before.json"), "utf8"));
    expect(Object.keys(idx2.entries).sort()).toEqual(["A-1", "B-2", "C-3"]);
  });
});

describe.skipIf(NO_FFMPEG)("compare and contactSheet", () => {
  const mk = (name: string) => {
    const ev = join(dir, name);
    mkdirSync(ev, { recursive: true });
    return ev;
  };
  test("compare fails naming the missing side", async () => {
    const ev = mk("ev-cmp-missing");
    copyFileSync(join(dir, "ok.png"), join(ev, "X-1-before.png"));
    copyFileSync(join(dir, "small.mp4"), join(ev, "X-1-before.mp4"));
    let msg = "";
    try { await post.compare(ev, "X-1"); } catch (e: any) { msg = String(e.message); }
    expect(msg).toContain("after");
    expect(existsSync(join(ev, "X-1-compare.png"))).toBe(false);
  });
  test("compare succeeds with both sides", async () => {
    const ev = mk("ev-cmp-both");
    for (const s of ["before", "after"]) {
      copyFileSync(join(dir, "ok.png"), join(ev, `X-1-${s}.png`));
      copyFileSync(join(dir, "small.mp4"), join(ev, `X-1-${s}.mp4`));
    }
    await post.compare(ev, "X-1");
    const out = join(ev, "X-1-compare.png");
    expect(existsSync(out)).toBe(true);
    expect(dims(out).w).toBeGreaterThan(dims(join(dir, "ok.png")).w);
    expect(await post.isBlank(out)).toBe(false);
  });
  test("contactSheet writes a non-blank sheet", async () => {
    const ev = mk("ev-sheet");
    copyFileSync(join(dir, "ok.png"), join(ev, "A-1-before.png"));
    copyFileSync(join(dir, "ok.png"), join(ev, "B-2-before.png"));
    await post.contactSheet(ev, "before");
    const out = join(ev, "contact-sheet-before.png");
    expect(existsSync(out)).toBe(true);
    expect(await post.isBlank(out)).toBe(false);
  });
});
