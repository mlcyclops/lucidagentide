// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
import { afterAll, beforeAll, describe, expect, test } from "bun:test";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
// @ts-ignore .mjs without types
import * as post from "./post.mjs";
// @ts-ignore .ts helper next to the tests
import { missing, testNeeding } from "./test_needs.ts";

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
const VIDEO = process.env.LUCID_PARITY_VIDEO_TESTS === "1"; // no video is encoded by a test unless this is set (owner order of 2026-12-21)
const NO_VIDEO = !VIDEO || missing(["ffmpeg", "ffprobe"]).length > 0;
const STILL = ["ffmpeg", "ffprobe", "fc-match"]; // a still is drawn by ffmpeg, measured by ffprobe and captioned in a font fc-match finds

beforeAll(() => {
  dir = mkdtempSync(join(tmpdir(), "parity-post-"));
  if (missing(["ffmpeg"]).length) return; // the fixtures are made with ffmpeg; every test that reads one names it as a need
  run(["-f", "lavfi", "-i", "testsrc=s=640x360:r=1:d=1", "-frames:v", "1", join(dir, "ok.png")]);
  run(["-f", "lavfi", "-i", "color=c=0x202020:s=640x360", "-frames:v", "1", join(dir, "blank.png")]);
  if (!VIDEO) return;
  run(["-f", "lavfi", "-i", "testsrc=s=640x360:r=30:d=2", "-c:v", "libx264", "-pix_fmt", "yuv420p", join(dir, "small.mp4")]);
  run(["-f", "lavfi", "-i", "color=c=black:s=640x360:r=30:d=1", "-c:v", "libx264", "-pix_fmt", "yuv420p", join(dir, "blank.mp4")]);
  run(["-f", "lavfi", "-i", "testsrc2=s=1920x1080:r=30:d=3,noise=alls=100:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-qp", "4", "-pix_fmt", "yuv420p", join(dir, "big.mp4")]);
});
afterAll(() => rmSync(dir, { recursive: true, force: true }));

describe.skipIf(NO_VIDEO)("probeClip", () => {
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

describe("isBlank", () => {
  testNeeding(["ffmpeg"], "true for a uniform png, false for a test pattern", async () => {
    expect(await post.isBlank(join(dir, "blank.png"))).toBe(true);
    expect(await post.isBlank(join(dir, "ok.png"))).toBe(false);
  });
  test.skipIf(NO_VIDEO)("clips: true for a uniform clip, false for a test pattern", async () => {
    expect(await post.isBlank(join(dir, "blank.mp4"))).toBe(true);
    expect(await post.isBlank(join(dir, "small.mp4"))).toBe(false);
  });
});

describe.skipIf(NO_VIDEO)("fitSize", () => {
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

describe("annotateStill", () => {
  const box = { x: 100, y: 80, w: 200, h: 100 };
  testNeeding(STILL, "draws the box border and a caption strip", async () => {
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
  testNeeding(STILL, "survives caption with : ' \" % and backslash", async () => {
    const out = join(dir, "ann2.png");
    await post.annotateStill(join(dir, "ok.png"), out, { box, caption: "a:b 'c' \"d\" 100% \\e", id: "SHELL-BOOT" });
    expect(existsSync(out)).toBe(true);
    expect(statSync(out).size).toBeGreaterThan(0);
    expect(await post.isBlank(out)).toBe(false);
  });
});

describe("writeIndex", () => {
  testNeeding(["symlinks"], "merges entries across calls and keeps the side", async () => {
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
  testNeeding(["symlinks"], "a stills index says mode stills and carries no frame data", async () => {
    const ev = join(dir, "ev-index-stills");
    mkdirSync(ev, { recursive: true });
    const e = (commit: string) => ({ rows: ["SHELL-001"], title: "t", caption: "c", mode: "stills", png: "x.png", stills: ["x.png", "x-menu.png"], commit });
    await post.writeIndex(ev, { side: "after", backend: "native", mode: "stills", commit: "abc", frameStepped: false, entries: { "A-1": e("abc"), "B-2": e("abc") } });
    await post.writeIndex(ev, { side: "after", backend: "native", mode: "stills", commit: "def", frameStepped: false, entries: { "B-2": e("def") } });
    const idx = JSON.parse(readFileSync(join(ev, "index-after.json"), "utf8"));
    expect(idx.mode).toBe("stills");
    expect("frame_stepped" in idx).toBe(false);
    expect(idx.commit).toBe("def");
    expect(idx.entries["A-1"]).toEqual(e("abc")); // merge by id: the earlier run's record and its commit stay
    expect(idx.entries["B-2"].commit).toBe("def");
    expect(JSON.stringify(idx)).not.toMatch(/frames|fps|mp4/);
  });
});

describe("compare and contactSheet", () => {
  const mk = (name: string) => {
    const ev = join(dir, name);
    mkdirSync(ev, { recursive: true });
    return ev;
  };
  testNeeding(["ffmpeg"], "compare fails naming the missing side", async () => {
    const ev = mk("ev-cmp-missing");
    copyFileSync(join(dir, "ok.png"), join(ev, "X-1-before.png"));
    let msg = "";
    try { await post.compare(ev, "X-1"); } catch (e: any) { msg = String(e.message); }
    expect(msg).toContain("after");
    expect(existsSync(join(ev, "X-1-compare.png"))).toBe(false);
  });
  testNeeding(STILL, "compare builds the side-by-side PNG from the two stills and no clip, even with clips lying there", async () => {
    const ev = mk("ev-cmp-both");
    for (const s of ["before", "after"]) {
      copyFileSync(join(dir, "ok.png"), join(ev, `X-1-${s}.png`));
      writeFileSync(join(ev, `X-1-${s}.mp4`), "left by an earlier --video run");
    }
    await post.compare(ev, "X-1");
    const out = join(ev, "X-1-compare.png");
    expect(existsSync(out)).toBe(true);
    expect(dims(out).w).toBeGreaterThan(dims(join(dir, "ok.png")).w);
    expect(await post.isBlank(out)).toBe(false);
    expect(existsSync(join(ev, "X-1-compare.mp4"))).toBe(false);
  });
  testNeeding(STILL, "contactSheet writes a non-blank sheet with one tile per still, extra stills included", async () => {
    const ev = mk("ev-sheet");
    copyFileSync(join(dir, "ok.png"), join(ev, "A-1-before.png"));
    copyFileSync(join(dir, "ok.png"), join(ev, "A-1-before-menu-open.png"));
    copyFileSync(join(dir, "ok.png"), join(ev, "B-2-before.png"));
    copyFileSync(join(dir, "ok.png"), join(ev, "B-2-after.png")); // the other side, and a comparison: not on this sheet
    copyFileSync(join(dir, "ok.png"), join(ev, "B-2-after-before-drag.png")); // an after still whose name has "before" in it
    copyFileSync(join(dir, "ok.png"), join(ev, "B-2-compare.png"));
    await post.contactSheet(ev, "before");
    const out = join(ev, "contact-sheet-before.png");
    expect(dims(out)).toEqual({ w: 3 * 480, h: 330 });
    expect(await post.isBlank(out)).toBe(false);
    await post.contactSheet(ev, "before"); // a second build does not take the first sheet for a still
    expect(dims(out)).toEqual({ w: 3 * 480, h: 330 });
  });
});

describe("writeIndex across runs", () => {
  const e = (n: number, extra: any = {}) => ({ rows: ["SHELL-001"], title: "t", caption: "c", mp4: "x.mp4", png: "x.png", frames: n, fps: 30, seconds: 1, bytes: 1, frame_stepped: true, ...extra });
  const mk = (name: string) => { const ev = join(dir, name); mkdirSync(ev, { recursive: true }); return ev; };
  const read = (ev: string) => JSON.parse(readFileSync(join(ev, "index-before.json"), "utf8"));
  testNeeding(["symlinks"], "runs writing at the same time lose no record", async () => {
    const ev = mk("ev-index-race");
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "OLD-1": e(9) } });
    await Promise.all(Array.from({ length: 14 }, (_, i) =>
      post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { [`RUN-${i}`]: e(30 + i) } })));
    const idx = read(ev);
    expect(Object.keys(idx.entries).length).toBe(15);
    expect(idx.entries["OLD-1"].frames).toBe(9);
    expect(idx.entries["RUN-13"].frames).toBe(43);
    expect(readdirSync(ev).filter((f) => /\.lock$|\.tmp$/.test(f))).toEqual([]);
  });
  testNeeding(["symlinks"], "an --only re-record replaces its own record and keeps the others", async () => {
    const ev = mk("ev-index-only");
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": e(30), "B-2": e(40) } });
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "def", frameStepped: true, entries: { "B-2": e(41) } });
    const idx = read(ev);
    expect(idx.entries["A-1"].frames).toBe(30);
    expect(idx.entries["B-2"].frames).toBe(41);
    expect(idx.commit).toBe("def");
  });
  testNeeding(["symlinks"], "frame_stepped stays false while an earlier live record is in the index", async () => {
    const ev = mk("ev-index-live");
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: false, entries: { "LIVE-1": e(30, { frame_stepped: false }) } });
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": e(30) } });
    expect(read(ev).frame_stepped).toBe(false);
  });
  testNeeding(["symlinks"], "an unreadable index is reported and left as it is", async () => {
    const ev = mk("ev-index-bad");
    writeFileSync(join(ev, "index-before.json"), "{ not json");
    await expect(post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": e(30) } })).rejects.toThrow(/index-before\.json/);
    expect(readFileSync(join(ev, "index-before.json"), "utf8")).toBe("{ not json");
  });
});

describe("retryTransient", () => {
  const failing = (code: string, times: number) => {
    let calls = 0;
    const rename = async () => { if (++calls <= times) throw Object.assign(new Error(code), { code }); return "renamed"; };
    return { rename, calls: () => calls };
  };

  for (const code of ["EPERM", "EACCES", "EBUSY"]) {
    test(`a rename that answers ${code} twice goes through on the third try`, async () => {
      const f = failing(code, 2);
      expect(await post.retryTransient(f.rename)).toBe("renamed");
      expect(f.calls()).toBe(3);
    });
  }

  test("a rename that never stops answering EPERM fails after a bounded number of tries", async () => {
    const f = failing("EPERM", Infinity);
    await expect(post.retryTransient(f.rename)).rejects.toMatchObject({ code: "EPERM" });
    expect(f.calls()).toBe(51);
  });

  test("any other error fails on the first try", async () => {
    const f = failing("ENOENT", Infinity);
    await expect(post.retryTransient(f.rename)).rejects.toMatchObject({ code: "ENOENT" });
    expect(f.calls()).toBe(1);
  });
});

describe("writeIndex lock", () => {
  const rec = { rows: ["SHELL-001"], title: "t", caption: "c", mp4: "x.mp4", png: "x.png", frames: 30, fps: 30, seconds: 1, bytes: 1, frame_stepped: true };
  testNeeding(["true", "symlinks"], "a lock left by a dead run is taken over and removed", async () => {
    const ev = join(dir, "ev-index-stale-lock");
    mkdirSync(ev, { recursive: true });
    const dead = Bun.spawnSync(["true"]).pid;
    symlinkSync(String(dead), join(ev, "index-before.json.lock"));
    await post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": rec } });
    expect(JSON.parse(readFileSync(join(ev, "index-before.json"), "utf8")).entries["A-1"].frames).toBe(30);
    expect(readdirSync(ev).filter((f) => /\.(lock|break|tmp)$/.test(f))).toEqual([]);
  });
  testNeeding(["symlinks"], "a valid JSON file that is not an index is reported and left as it is", async () => {
    const ev = join(dir, "ev-index-array");
    mkdirSync(ev, { recursive: true });
    writeFileSync(join(ev, "index-before.json"), "[]");
    await expect(post.writeIndex(ev, { side: "before", backend: "electron", commit: "abc", frameStepped: true, entries: { "A-1": rec } })).rejects.toThrow(/not a JSON index/);
    expect(readFileSync(join(ev, "index-before.json"), "utf8")).toBe("[]");
  });
});
