// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// Backend-neutral entry runner. A backend implements open/reset/runSetup/record/close and hands the script a stage
// (navigate, click, hover, type, key, waitFor, settle, rect, still). See spec.md "Backend interface".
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
 * Runs one entry: reset, setup (off camera), record the steps with the still taken at still_at, then post-process.
 * Returns the index.json entry. opts: { outDir (evidence dir), workDir, side, defaults }.
 */
export async function runEntry(backend, entry, { outDir, workDir, side, defaults }) {
  const post = await import("./post.mjs");
  mkdirSync(outDir, { recursive: true });
  mkdirSync(workDir, { recursive: true });
  const mp4 = join(outDir, `${entry.id}-${side}.mp4`);
  const png = join(outDir, `${entry.id}-${side}.png`);
  const raw = join(workDir, `${entry.id}-${side}-raw.png`);
  const stillAt = entry.still_at ?? "end";
  let box = null;
  let approximate = false;

  await backend.reset(entry);
  const setup = [...(defaults.setup ?? []), ...(entry.setup ?? [])];
  if (setup.length) await backend.runSetup(setup);

  const grab = async (stage) => {
    const a = entry.annotate;
    const r = a.box ? { x: a.box[0], y: a.box[1], w: a.box[2], h: a.box[3] } : await stage.rect(a.target);
    box = r && { x: r.x, y: r.y, w: r.w, h: r.h };
    approximate = !!r?.approximate;
    if (!box) throw new Error(`${entry.id}: annotate target ${JSON.stringify(a.target)} not found when the still was taken`);
    await stage.still(raw);
  };
  const rec = await backend.record(mp4, { fps: defaults.fps, live: !!entry.live }, async (stage) => {
    await stage.settle(0.5); // lead-in: frame 0 is the state before the first action
    await runSteps(stage, entry.steps, async (i) => { if (stillAt === i) await grab(stage); });
    if (stillAt === "end") await grab(stage);
  });

  await post.annotateStill(raw, png, { box, caption: entry.annotate.caption, id: entry.id });
  await post.fitSize(mp4);
  const probe = await post.probeClip(mp4);
  if (rec.fps && Math.abs(probe.fps - rec.fps) > 0.01) throw new Error(`${entry.id}: clip is ${probe.fps} fps, wanted ${rec.fps}`);
  if (rec.frameStepped && rec.frames !== probe.frames) throw new Error(`${entry.id}: recorded ${rec.frames} frames, clip has ${probe.frames}`);
  if (await post.isBlank(mp4)) throw new Error(`${entry.id}: clip is blank`);
  if (await post.isBlank(png)) throw new Error(`${entry.id}: still is blank`);
  return {
    rows: entry.rows ?? [entry.id],
    title: entry.title,
    caption: entry.annotate.caption,
    mp4: `${entry.id}-${side}.mp4`,
    png: `${entry.id}-${side}.png`,
    frames: probe.frames,
    fps: probe.fps,
    seconds: probe.seconds,
    bytes: probe.bytes,
    frame_stepped: !!rec.frameStepped,
    ...(approximate ? { box_approximate: true } : {}),
    ...(entry.live ? { live: entry.live } : {}),
  };
}
