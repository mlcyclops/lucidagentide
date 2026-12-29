// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1
// Post-processing for the parity capture harness: ffmpeg/ffprobe via child_process (image filters for the stills;
// clips only with --video). Flat evidence dir layout: <ID>-<side>.png, <ID>-<side>-<name>.png, <ID>-compare.png,
// index-<side>.json, contact-sheet-<side>.png, and with --video <ID>-<side>.mp4, <ID>-compare.mp4.
import { execFile } from "node:child_process";
import { unlinkSync } from "node:fs";
import { promisify } from "node:util";
import { mkdtemp, readFile, readlink, writeFile, readdir, rename, rm, stat, symlink, unlink } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { childEnv } from "./env.mjs";
import { pidAlive } from "./lifecycle.mjs";

const execFileP = promisify(execFile);
const run = (file, args, opts) => execFileP(file, args, { ...opts, env: childEnv() }); // allow list only (env.mjs)
const BIN = { maxBuffer: 64 * 1024 * 1024 };

async function ff(args) {
  return run("ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", ...args], BIN);
}

let fontCache;
async function fontFile() {
  if (fontCache) return fontCache;
  for (const q of ["sans:bold", "sans", "monospace"]) {
    try {
      const { stdout } = await run("fc-match", ["-f", "%{file}", q]);
      if (stdout.trim()) return (fontCache = stdout.trim());
    } catch {}
  }
  throw new Error("post: no font found via fc-match");
}

// Filter-graph value escaping for paths (fontfile/textfile): we single-quote and escape.
const fq = (p) => `'${p.replace(/\\/g, "\\\\").replace(/'/g, "'\\\\\\''").replace(/:/g, "\\:")}'`;

async function withTmp(fn) {
  const dir = await mkdtemp(join(tmpdir(), "parity-post-"));
  try {
    return await fn(dir);
  } finally {
    await rm(dir, { recursive: true, force: true });
  }
}

// drawtext reading its text from a file: no escaping of the caption is needed (expansion=none).
async function textFilter(dir, name, text, extra) {
  const f = join(dir, `${name}.txt`);
  await writeFile(f, text.replace(/[\r\n]+/g, " "), "utf8");
  return `drawtext=fontfile=${fq(await fontFile())}:textfile=${fq(f)}:expansion=none:${extra}`;
}

export async function probeClip(mp4) {
  const { stdout } = await run(
    "ffprobe",
    ["-v", "error", "-count_frames", "-select_streams", "v:0",
      "-show_entries", "stream=nb_read_frames,r_frame_rate,width,height,codec_name,pix_fmt,duration:format=size,duration",
      "-of", "json", mp4],
    BIN,
  );
  const j = JSON.parse(stdout);
  const s = j.streams?.[0];
  if (!s) throw new Error(`probeClip: no video stream in ${mp4}`);
  const [n, d] = String(s.r_frame_rate).split("/").map(Number);
  const frames = Number(s.nb_read_frames);
  const fps = d ? n / d : n;
  const dur = Number(s.duration ?? j.format?.duration);
  return {
    frames,
    fps,
    width: s.width,
    height: s.height,
    codec: s.codec_name,
    pix_fmt: s.pix_fmt,
    bytes: Number(j.format.size),
    seconds: Number.isFinite(dur) ? dur : frames / fps,
  };
}

// Blank = every sampled frame is near uniform (luma range tiny).
export async function isBlank(file) {
  const { stderr, stdout } = await run(
    "ffmpeg",
    ["-hide_banner", "-loglevel", "error", "-i", file, "-vf",
      "fps=2,signalstats,metadata=print:key=lavfi.signalstats.YMIN:file=-:direct=1,"
      + "metadata=print:key=lavfi.signalstats.YMAX:file=-:direct=1",
      "-an", "-f", "null", "-"],
    BIN,
  ).catch((e) => e);
  const text = `${stdout ?? ""}${stderr ?? ""}`;
  const mins = [...text.matchAll(/YMIN=([\d.]+)/g)].map((m) => +m[1]);
  const maxs = [...text.matchAll(/YMAX=([\d.]+)/g)].map((m) => +m[1]);
  if (!mins.length || mins.length !== maxs.length) {
    // single images may come through without fps sampling output; fall back to one frame
    const r = await run(
      "ffmpeg",
      ["-hide_banner", "-loglevel", "error", "-i", file, "-frames:v", "1", "-vf",
        "signalstats,metadata=print:file=-:direct=1", "-f", "null", "-"],
      BIN,
    );
    const lo = +/YMIN=([\d.]+)/.exec(r.stdout)?.[1];
    const hi = +/YMAX=([\d.]+)/.exec(r.stdout)?.[1];
    if (!Number.isFinite(lo) || !Number.isFinite(hi)) throw new Error(`isBlank: cannot analyse ${file}`);
    return hi - lo <= 6;
  }
  return Math.max(...maxs.map((v, i) => v - mins[i])) <= 6;
}

export async function fitSize(mp4, maxBytes = 10_000_000) {
  const before = await probeClip(mp4);
  if (before.bytes <= maxBytes) return before;
  const tmp = `${mp4}.fit.mp4`;
  try {
    for (let crf = 26; crf <= 51; crf += 3) {
      await ff(["-i", mp4, "-an", "-c:v", "libx264", "-preset", "slow", "-crf", String(crf),
        "-pix_fmt", "yuv420p", "-fps_mode", "passthrough", "-movflags", "+faststart", tmp]);
      const p = await probeClip(tmp);
      if (p.frames !== before.frames) throw new Error(`fitSize: frame count changed ${before.frames} -> ${p.frames}`);
      if (p.bytes <= maxBytes) {
        await rename(tmp, mp4);
        return p;
      }
    }
    throw new Error(`fitSize: ${mp4} still over ${maxBytes} bytes at crf 51`);
  } finally {
    await rm(tmp, { force: true });
  }
}

export async function annotateStill(rawPng, outPng, { box, caption, id }) {
  const { width: W, height: H } = await probeClip(rawPng).catch(async () => {
    const { stdout } = await run("ffprobe", ["-v", "error", "-select_streams", "v:0",
      "-show_entries", "stream=width,height", "-of", "json", rawPng]);
    return JSON.parse(stdout).streams[0];
  });
  let { x, y, w, h } = box;
  x = Math.min(Math.max(Math.round(x), 0), W - 1);
  y = Math.min(Math.max(Math.round(y), 0), H - 1);
  w = Math.max(1, Math.min(Math.round(w), W - x));
  h = Math.max(1, Math.min(Math.round(h), H - y));
  const strip = 44;
  await withTmp(async (dir) => {
    const text = await textFilter(dir, "cap", `${id}: ${caption}`,
      `fontcolor=white:fontsize=22:x=12:y=h-${strip}+(${strip}-text_h)/2`);
    const vf = `drawbox=x=${x}:y=${y}:w=${w}:h=${h}:color=0xff2d55@1:t=3,`
      + `pad=iw:ih+${strip}:0:0:color=black,${text}`;
    await ff(["-i", rawPng, "-vf", vf, "-frames:v", "1", outPng]);
  });
}

// Runs with different --only sets record into one --out, some of them at the same time: the index is read, merged and
// replaced under a lock, so no run's records are lost to another run's write. The lock is a symlink to its owner's PID
// (created atomically, like Chromium's SingletonLock). A lock whose owner is dead is removed, and only under a second
// "break" lock after the owner is read again, so two waiters can never remove a lock a live run just took.
const held = new Set();
process.on("exit", () => { for (const l of held) { try { unlinkSync(l); } catch { /* gone */ } } });
const nap = () => new Promise((r) => setTimeout(r, 10 + Math.random() * 30));
// Windows answers a symlink or rename that meets an open or half-deleted file with one of these instead of EEXIST, and
// the same call works a moment later. Retried a bounded number of times: a real permission error still fails.
const TRANSIENT = new Set(["EPERM", "EACCES", "EBUSY"]);
const RETRIES = 50;
export async function retryTransient(op) {
  for (let i = 0; ; i++) {
    try { return await op(); } catch (e) { if (!TRANSIENT.has(e.code) || i >= RETRIES) throw e; }
    await nap();
  }
}
async function withLock(file, fn) {
  const lock = `${file}.lock`;
  const me = String(process.pid);
  const ownerOf = (l) => readlink(l).catch(() => "");
  for (let i = 0; ; i++) {
    // retryTransient passes EEXIST through at once: that one means the lock is held, and is waited for below.
    try { await retryTransient(() => symlink(me, lock)); break; } catch (e) { if (e.code !== "EEXIST") throw e; }
    const owner = await ownerOf(lock);
    if (owner && !pidAlive(Number(owner))) {
      const breaker = `${lock}.break`;
      if (await symlink(me, breaker).then(() => true, () => false)) {
        try { if ((await ownerOf(lock)) === owner) await unlink(lock).catch(() => {}); } finally { await unlink(breaker).catch(() => {}); }
        continue;
      }
    }
    if (i > 2400) throw new Error(`${lock} is held by PID ${owner || "unknown"}; if that capture run is gone, remove ${lock} and ${lock}.break`);
    await nap();
  }
  held.add(lock);
  try { return await fn(); } finally { held.delete(lock); await unlink(lock).catch(() => {}); }
}

/** Merges this run's records into index-<side>.json by entry id: records already there are kept, re-recorded ones are
 *  replaced. side, backend, mode, commit and captured_at describe the latest run. A video index also carries
 *  frame_stepped, which holds for every record; a stills index has no frame data. */
export async function writeIndex(evidenceDir, { side, backend, commit, frameStepped, entries, mode = "video" }) {
  const file = join(evidenceDir, `index-${side}.json`);
  return withLock(file, async () => {
    let old = {};
    const text = await readFile(file, "utf8").catch((e) => { if (e.code !== "ENOENT") throw e; return null; });
    if (text !== null) {
      try { old = JSON.parse(text); } catch { old = null; }
      if (old === null || typeof old !== "object" || Array.isArray(old)) throw new Error(`${file} is not a JSON index; fix or remove it, its content is not overwritten`);
    }
    const merged = { ...(old.entries ?? {}), ...entries };
    const index = {
      version: 1,
      side,
      backend,
      mode,
      commit,
      captured_at: new Date().toISOString(),
      ...(mode === "stills" ? {} : { frame_stepped: frameStepped && Object.values(merged).every((e) => e.frame_stepped !== false) }),
      entries: merged,
    };
    const tmp = `${file}.${process.pid}.tmp`;
    await writeFile(tmp, `${JSON.stringify(index, null, 2)}\n`);
    await retryTransient(() => rename(tmp, file)); // readers never see a half-written index
    return index;
  });
}

const exists = (p) => stat(p).then(() => true, () => false);

/** Before on the left, after on the right, from the two annotated stills. video: true also joins the two clips. */
export async function compare(evidenceDir, id, { video = false } = {}) {
  const b = join(evidenceDir, `${id}-before.png`);
  const a = join(evidenceDir, `${id}-after.png`);
  const missing = [];
  if (!(await exists(b))) missing.push("before");
  if (!(await exists(a))) missing.push("after");
  if (missing.length) throw new Error(`compare ${id}: missing ${missing.join(" and ")} side`);
  const out = join(evidenceDir, `${id}-compare.png`);
  await withTmp(async (dir) => {
    const dims = async (f) => {
      const { stdout } = await run("ffprobe", ["-v", "error", "-select_streams", "v:0",
        "-show_entries", "stream=width,height", "-of", "json", f]);
      return JSON.parse(stdout).streams[0];
    };
    const [db, da] = [await dims(b), await dims(a)];
    const H = Math.max(2, Math.min(db.height, da.height) & ~1);
    const lab = (n, t) => textFilter(dir, n, t, "fontcolor=white:fontsize=24:x=12:y=(40-text_h)/2");
    const lb = await lab("lb", "BEFORE (Electron)");
    const la = await lab("la", "AFTER (Rust)");
    await ff(["-i", b, "-i", a, "-filter_complex",
      `[0:v]scale=-2:${H},pad=iw:ih+40:0:40:color=black,${lb}[l];`
      + `[1:v]scale=-2:${H},pad=iw:ih+40:0:40:color=0x202020,${la}[r];`
      + `[l][r]hstack=inputs=2`, "-frames:v", "1", out]);
    if (!video) return; // stills mode: the side-by-side PNG is the whole comparison
    const mb = join(evidenceDir, `${id}-before.mp4`);
    const ma = join(evidenceDir, `${id}-after.mp4`);
    if (!(await exists(mb)) || !(await exists(ma))) return;
    const [pb, pa] = [await probeClip(mb), await probeClip(ma)];
    const fps = 30;
    const longer = Math.max(pb.seconds, pa.seconds);
    const pad = (p) => `tpad=stop_mode=clone:stop_duration=${Math.max(0, longer - p.seconds + 0.1).toFixed(3)}`;
    const vb = `[0:v]fps=${fps},scale=-2:${H},${pad(pb)},pad=iw:ih+40:0:40:color=black,${lb}[l];`;
    const va = `[1:v]fps=${fps},scale=-2:${H},${pad(pa)},pad=iw:ih+40:0:40:color=0x202020,${la}[r];`;
    await ff(["-i", mb, "-i", ma, "-filter_complex", `${vb}${va}[l][r]hstack=inputs=2,trim=duration=${longer.toFixed(3)},setpts=PTS-STARTPTS`,
      "-an", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "23", "-r", String(fps),
      "-movflags", "+faststart", join(evidenceDir, `${id}-compare.mp4`)]);
  });
  return out;
}

/** The contact sheet of one side: every still of that side, the extra stills (<ID>-<side>-<name>.png) included. */
export async function contactSheet(evidenceDir, side) {
  const re = new RegExp(`^([A-Z][A-Z0-9-]*)-${side}(?:-([a-z0-9-]+))?\\.png$`); // ids are upper case, still names lower case: a name such as "before-drag" on the other side does not match
  const ids = (await readdir(evidenceDir))
    .filter((f) => !f.startsWith("contact-sheet-"))
    .map((f) => ({ f, m: re.exec(f) }))
    .filter((t) => t.m)
    .map((t) => ({ file: t.f, label: t.m[2] ? `${t.m[1]} ${t.m[2]}` : t.m[1] }))
    .sort((a, b) => (a.label < b.label ? -1 : 1));
  if (!ids.length) throw new Error(`contactSheet: no ${side} stills in ${evidenceDir}`);
  const out = join(evidenceDir, `contact-sheet-${side}.png`);
  const cols = 4, TW = 480, TH = 300, LB = 30;
  await withTmp(async (dir) => {
    const parts = [];
    const args = [];
    for (let i = 0; i < ids.length; i++) {
      args.push("-i", join(evidenceDir, ids[i].file));
      const t = await textFilter(dir, `t${i}`, ids[i].label, "fontcolor=white:fontsize=20:x=8:y=(30-text_h)/2");
      parts.push(`[${i}:v]scale=${TW}:${TH}:force_original_aspect_ratio=decrease,`
        + `pad=${TW}:${TH + LB}:(ow-iw)/2:${LB}+(${TH}-ih)/2:color=0x101010,${t}[t${i}]`);
    }
    const layout = ids.map((_, i) => `${(i % cols) * TW}_${Math.floor(i / cols) * (TH + LB)}`).join("|");
    let graph = parts.join(";");
    if (ids.length === 1) graph += `;[t0]null[o]`;
    else graph += `;${ids.map((_, i) => `[t${i}]`).join("")}xstack=inputs=${ids.length}:layout=${layout}:fill=0x000000[o]`;
    await ff([...args, "-filter_complex", graph, "-map", "[o]", "-frames:v", "1", out]);
  });
  return out;
}
