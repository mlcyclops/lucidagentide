// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Backend-neutral entry runner. A backend implements open/reset/runSetup/walk/record/close and hands the script a
// stage (navigate, click, hover, type, key, waitFor, settle, rect, still). See spec.md "Backend interface".
import { mkdirSync } from "node:fs";
import { join } from "node:path";

// What a backend says when a target cannot be resolved to a point on screen: absent, hidden, or outside the viewport.
const UNRESOLVED = /target not found|not found or outside the viewport/;

/** Runs one step. An optional step is skipped, with a log line, when its target is absent (after a 1.5 s look) or
 *  cannot be resolved (hidden, outside the viewport); any other failure of an optional step still throws. */
export async function runStep(stage, step, log = console.error) {
  if (!step.optional) return perform(stage, step);
  const probe = step.target ?? step.container; // a scroll step by delta names its container instead of a target
  const skipped = (why) => log(`skip optional ${step.do} ${JSON.stringify(probe ?? {})}: ${why}`);
  if (probe) {
    let seen = null;
    for (let i = 0; i < 5 && !seen; i++) { seen = await stage.rect(probe); if (!seen) await new Promise((r) => setTimeout(r, 300)); }
    if (!seen) return skipped("target absent");
  }
  try { return await perform(stage, step); } catch (e) {
    if (!UNRESOLVED.test(String(e?.message))) throw e;
    skipped(e.message);
  }
}

function perform(stage, step) {
  switch (step.do) {
    case "navigate": return stage.navigate(step.to);
    case "click": return stage.click(step.target, step.at);
    case "hover": return stage.hover(step.target, step.at);
    case "drag": return stage.drag(step.target, step.at, step.to, step.seconds ?? 0.8);
    case "type": return stage.type(step.target, step.text);
    case "scroll": return stage.scroll({ target: step.target, container: step.container, dy: step.dy, seconds: step.seconds });
    case "key": return stage.key(step.keys);
    case "key_down": return stage.keyDown(step.keys);
    case "key_up": return stage.keyUp(step.keys);
    case "wait_for": return stage.waitFor(step.target, step.state ?? "visible", step.timeout_s ?? 10);
    case "settle": return stage.settle(step.seconds);
    default: throw new Error(`unknown step kind ${step.do}`);
  }
}

/** A point inside a box {x, y, w, h}: `at` as fractions of its width and height (0,0 top left, 1,1 bottom right);
 *  the center without it. Canvas and 3D surfaces are driven this way, so entries do not depend on the resolution. */
export function pointIn(r, at) {
  return [r.x + r.w * (at?.x ?? 0.5), r.y + r.h * (at?.y ?? 0.5)];
}

/** Runs steps in order; after(i) runs once step i is done. A key a key_down left held is released when the steps end,
 *  also when one of them fails, so a forgotten key_up cannot leak into the next entry. */
export async function runSteps(stage, steps, after, log = console.error) {
  const held = [];
  try {
    for (let i = 0; i < steps.length; i++) {
      const s = steps[i];
      await runStep(stage, s, log);
      if (s.do === "key_down" && !held.includes(s.keys)) held.push(s.keys);
      if (s.do === "key_up" && held.includes(s.keys)) held.splice(held.indexOf(s.keys), 1);
      await after?.(i);
    }
  } finally {
    for (const keys of held.reverse()) {
      log(`released held key ${keys}: no key_up before the end of the steps`);
      await stage.keyUp(keys).catch(() => {});
    }
  }
}

/**
 * Runs one entry: reset, setup (off camera), then the steps, with a screenshot at still_at and at each of the entry's
 * extra `stills`; every screenshot becomes an annotated still. Stills mode (the default) records nothing: the backend
 * walks the steps (backend.walk). With video: true the steps are recorded into a clip as well (backend.record).
 * Returns the index.json entry. opts: { outDir (evidence dir), workDir, side, defaults, video }.
 */
export async function runEntry(backend, entry, { outDir, workDir, side, defaults, video = false }) {
  const post = await import("./post.mjs");
  mkdirSync(outDir, { recursive: true });
  mkdirSync(workDir, { recursive: true });
  const base = `${entry.id}-${side}`;
  const mp4 = join(outDir, `${base}.mp4`);
  const shots = [
    { at: entry.still_at ?? "end", file: `${base}.png`, annotate: entry.annotate },
    ...(entry.stills ?? []).map((s) => ({ at: s.after_step, file: `${base}-${s.name}.png`, annotate: s.annotate ?? entry.annotate })),
  ];
  let approximate = false;

  await backend.reset(entry);
  const setup = [...(defaults.setup ?? []), ...(entry.setup ?? [])];
  if (setup.length) await backend.runSetup(setup);

  const grab = async (stage, shot) => {
    const a = shot.annotate;
    const r = a.box ? { x: a.box[0], y: a.box[1], w: a.box[2], h: a.box[3] } : await stage.rect(a.target);
    if (!r) throw new Error(`${entry.id}: annotate target ${JSON.stringify(a.target)} not found when the still ${shot.file} was taken`);
    shot.box = { x: r.x, y: r.y, w: r.w, h: r.h };
    if (r.approximate) approximate = true;
    shot.raw = join(workDir, shot.file.replace(/\.png$/, "-raw.png"));
    await stage.still(shot.raw);
  };
  const script = async (stage) => {
    await stage.settle(0.5); // lead-in: the app is at rest before the first action
    await runSteps(stage, entry.steps, async (i) => { for (const s of shots) if (s.at === i) await grab(stage, s); });
    for (const s of shots) if (s.at === "end") await grab(stage, s);
  };
  const o = { fps: defaults.fps, live: !!entry.live };
  const rec = video ? await backend.record(mp4, o, script) : void (await backend.walk(o, script));

  for (const s of shots) {
    await post.annotateStill(s.raw, join(outDir, s.file), { box: s.box, caption: s.annotate.caption, id: entry.id });
    if (await post.isBlank(join(outDir, s.file))) throw new Error(`${entry.id}: still ${s.file} is blank`);
  }
  const common = {
    rows: entry.rows ?? [entry.id],
    title: entry.title,
    caption: entry.annotate.caption,
    mode: video ? "video" : "stills",
    png: shots[0].file,
    stills: shots.map((s) => s.file),
    ...(approximate ? { box_approximate: true } : {}),
    ...(entry.live ? { live: entry.live } : {}),
  };
  if (!video) return common;

  await post.fitSize(mp4);
  const probe = await post.probeClip(mp4);
  if (rec.fps && Math.abs(probe.fps - rec.fps) > 0.01) throw new Error(`${entry.id}: clip is ${probe.fps} fps, wanted ${rec.fps}`);
  if (rec.frameStepped && rec.frames !== probe.frames) throw new Error(`${entry.id}: recorded ${rec.frames} frames, clip has ${probe.frames}`);
  if (await post.isBlank(mp4)) throw new Error(`${entry.id}: clip is blank`);
  return {
    ...common,
    mp4: `${base}.mp4`,
    frames: probe.frames,
    fps: probe.fps,
    seconds: probe.seconds,
    bytes: probe.bytes,
    frame_stepped: !!rec.frameStepped,
  };
}
