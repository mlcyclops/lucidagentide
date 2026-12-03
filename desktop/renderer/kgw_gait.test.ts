// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG15 (ADR-0720): the gait finds legs by structure in the worlds' biped (hip, knee, foot), the mini Lucid
// (one-link legs, the boot a mesh under the knee) and a quadruped, and finds none in a blob; the speeds follow the leg
// length; the phase advances by distance over stride and the weight eases in and out; the pose swings the left hip
// forward at phase 0.25 and back at 0.75, bends the knee in swing only, keeps the foot level, puts the right leg half a
// cycle apart and the arms opposite; weight 0 leaves the figure's pose; and the stance foot does not slide (the planted
// check), nor hover over or sink into the ground.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { applyGait, carriedProps, findGaitRig, footPoint, gaitSpeeds, hipMiddle, newGait, sitsNow, stepGait, type GaitRig, type GaitState, type LegChain } from "./kgw_gait.ts";

const G = (p: THREE.Object3D, x: number, y: number, z: number): THREE.Group => {
  const g = new THREE.Group();
  g.position.set(x, y, z);
  p.add(g);
  return g;
};
const mesh = (p: THREE.Object3D, y: number, h = 0.1): THREE.Mesh => {
  const m = new THREE.Mesh(new THREE.BoxGeometry(0.05, h, 0.05), new THREE.MeshBasicMaterial());
  m.position.y = y;
  p.add(m);
  return m;
};

/** The Agent Worlds' buildBiped shape (1.75 m): hips at 0.9, shoulders at 1.45, legs 0.45 + 0.43, a shoe under the ankle. */
function world(): { fig: THREE.Group; head: THREE.Group; hipL: THREE.Group; hipR: THREE.Group; kneeL: THREE.Group; footL: THREE.Group; shL: THREE.Group; shR: THREE.Group } {
  const fig = new THREE.Group();
  const root = G(fig, 0, 0.9, 0), spine = G(root, 0, 0.1, 0), head = G(spine, 0, 0.6, 0);
  mesh(head, 0.1);
  const arm = (s: number): THREE.Group => { const sh = G(spine, s * 0.2, 0.45, 0), el = G(sh, 0, -0.3, 0); G(el, 0, -0.28, 0); return sh; };
  const shL = arm(1), shR = arm(-1);
  const leg = (s: number): { hip: THREE.Group; knee: THREE.Group; foot: THREE.Group } => {
    const hip = G(root, s * 0.1, 0, 0), knee = G(hip, 0, -0.45, 0), foot = G(knee, 0, -0.43, 0);
    mesh(foot, 0, 0.04);
    return { hip, knee, foot };
  };
  const l = leg(1), r = leg(-1);
  return { fig, head, hipL: l.hip, hipR: r.hip, kneeL: l.knee, footL: l.foot, shL, shR };
}

/** The mini Lucid's shape: meshes on every joint, arms two links deep, legs one (the boot is a mesh under the knee). */
function lucid(): { fig: THREE.Group; hipL: THREE.Group; kneeL: THREE.Group; hipR: THREE.Group } {
  const fig = new THREE.Group();
  const root = G(fig, 0, 0, 0), hips = G(root, 0, 0.86, 0), spine = G(hips, 0, 0, 0), chest = G(spine, 0, 0.26, 0);
  const neck = G(chest, 0, 0.36, 0), head = G(neck, 0, 0.08, 0), skull = G(head, 0, 0.2, 0);
  mesh(skull, 0);
  for (const side of [-1, 1]) {
    const sh = G(chest, side * 0.31, 0.3, 0);
    mesh(sh, -0.1);
    const el = G(sh, 0, -0.27, 0);
    mesh(el, -0.1);
    mesh(G(el, 0, -0.255, 0), 0);
  }
  const leg = (s: number): { hip: THREE.Group; knee: THREE.Group } => {
    const hip = G(hips, s * 0.115, -0.05, 0), knee = G(hip, 0, -0.35, 0);
    mesh(knee, -0.36);
    return { hip, knee };
  };
  const l = leg(1), r = leg(-1);
  return { fig, hipL: l.hip, kneeL: l.knee, hipR: r.hip };
}

/** A four-legged creature: two leg pairs at the same height, the front one at +z. */
function quad(): { fig: THREE.Group; fl: THREE.Group; br: THREE.Group } {
  const fig = new THREE.Group();
  const body = G(fig, 0, 0.6, 0);
  G(body, 0, 0.15, 0.4); // the head
  let fl!: THREE.Group, br!: THREE.Group;
  for (const z of [0.3, -0.3]) for (const s of [1, -1]) {
    const hip = G(body, s * 0.15, 0, z), knee = G(hip, 0, -0.25, 0);
    G(knee, 0, -0.3, 0);
    if (z > 0 && s > 0) fl = hip;
    if (z < 0 && s < 0) br = hip;
  }
  return { fig, fl, br };
}

const asBiped = (rig: GaitRig): Extract<GaitRig, { kind: "biped" }> => {
  if (rig.kind !== "biped") throw new Error(`expected a biped, got ${rig.kind}`);
  return rig;
};
const asQuad = (rig: GaitRig): Extract<GaitRig, { kind: "quad" }> => {
  if (rig.kind !== "quad") throw new Error(`expected a quad, got ${rig.kind}`);
  return rig;
};

const wrap = (x: number): number => x - Math.floor(x);
const _v = new THREE.Vector3();

/** The leg's foot in the figure's own frame. */
function footIn(fig: THREE.Object3D, leg: LegChain): THREE.Vector3 {
  fig.updateMatrixWorld(true);
  return fig.worldToLocal(footPoint(leg, new THREE.Vector3()));
}

/** A gait at full weight and the phase, applied to the rig. */
function pose(rig: GaitRig, phase: number, run = 0, speed = 1.5): GaitState {
  const st = newGait();
  st.weight = 1; st.phase = phase; st.run = run; st.speed = speed;
  applyGait(rig, st);
  return st;
}

describe("findGaitRig", () => {
  test("the worlds' biped: hip, knee and foot joints, +x is the left leg, lengths from the offsets, arms found", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    expect(rig.l.hip).toBe(w.hipL);
    expect(rig.r.hip).toBe(w.hipR);
    expect(rig.l.knee).toBe(w.kneeL);
    expect(rig.l.foot).toBe(w.footL);
    expect(rig.l.side).toBe(1);
    expect(rig.r.side).toBe(-1);
    expect(rig.l.upper).toBeCloseTo(0.45, 6);
    expect(rig.l.lower).toBeCloseTo(0.43, 6);
    expect(rig.legLen).toBeCloseTo(0.88, 6);
    expect(rig.height).toBe(1.75);
    expect(rig.arms).not.toBeNull();
    expect(rig.arms!.l.sh).toBe(w.shL);
  });

  test("the mini Lucid's shape: one-link legs, the knee bends, no foot joint, the boot's bottom ends the leg", () => {
    const a = lucid();
    const rig = asBiped(findGaitRig(a.fig, 2));
    expect(rig.l.hip).toBe(a.hipL);
    expect(rig.l.knee).toBe(a.kneeL);
    expect(rig.l.foot).toBeNull();
    expect(rig.r.hip).toBe(a.hipR);
    expect(rig.l.upper).toBeCloseTo(0.35, 6);
    expect(rig.l.lower).toBeCloseTo(0.41, 6); // the boot mesh's bottom, 0.41 under the knee
    expect(rig.legLen).toBeCloseTo(0.76, 6);
    expect(rig.arms).not.toBeNull();
  });

  test("a turned, moved and scaled figure: lengths in world units", () => {
    const w = world();
    w.fig.position.set(4, 0.4, -2);
    w.fig.rotation.y = 2.1;
    w.fig.scale.setScalar(1.5);
    const rig = asBiped(findGaitRig(w.fig, 1.75 * 1.5));
    expect(rig.l.hip).toBe(w.hipL);
    expect(rig.l.upper).toBeCloseTo(0.675, 5);
    expect(rig.legLen).toBeCloseTo(1.32, 5);
  });

  test("a quadruped: two leg pairs at the same height, the front pair at larger z, no arms", () => {
    const q = quad();
    const rig = asQuad(findGaitRig(q.fig, 1));
    expect(rig.fl.hip).toBe(q.fl);
    expect(rig.br.hip).toBe(q.br);
    expect(rig.fl.side).toBe(1);
    expect(rig.fr.side).toBe(-1);
    expect(rig.fl.hip.position.z).toBeCloseTo(0.3, 6);
    expect(rig.bl.hip.position.z).toBeCloseTo(-0.3, 6);
    expect(rig.legLen).toBeCloseTo(0.55, 6);
  });

  test("a blob or an empty group: none, with a leg length of half the height", () => {
    const fig = new THREE.Group();
    mesh(fig, 0.5, 1);
    const rig = findGaitRig(fig, 1);
    expect(rig.kind).toBe("none");
    expect(rig.legLen).toBeCloseTo(0.5, 6);
    expect(findGaitRig(new THREE.Group(), 1).kind).toBe("none");
    expect(findGaitRig(world().fig, 0).kind).toBe("none");
  });

  test("hair tails hung from the head that do not reach the ground are never legs", () => {
    const w = world();
    for (const s of [1, -1]) { const t = G(w.head, s * 0.05, 0.05, -0.1), m = G(t, 0, -0.18, 0); G(m, 0, -0.18, 0); }
    expect(asBiped(findGaitRig(w.fig, 1.75)).l.hip).toBe(w.hipL);
  });
});

describe("gaitSpeeds", () => {
  test("walk = clamp(1.9 * legLen, 0.8, 1.9), run = 2.4 * walk, so they scale with the leg length", () => {
    const at = (legLen: number) => gaitSpeeds({ kind: "none", legLen, height: 1 });
    expect(at(0.3).walk).toBeCloseTo(0.8, 9);
    expect(at(0.6).walk).toBeCloseTo(1.14, 9);
    expect(at(1.2).walk).toBeCloseTo(1.9, 9);
    expect(at(0.6).run).toBeCloseTo(2.4 * 1.14, 9);
    expect(at(0.5).walk).toBeLessThan(at(0.8).walk);
    const small = findGaitRig(world().fig, 1.75), big = world();
    big.fig.scale.setScalar(1.5);
    expect(gaitSpeeds(small).walk).toBeCloseTo(1.9 * 0.88, 6);
    expect(gaitSpeeds(findGaitRig(big.fig, 2.6)).walk).toBeCloseTo(1.9, 9);
  });
});

describe("stepGait", () => {
  test("the phase advances by distance over stride (4 legLen sin A, longer at a run) and wraps", () => {
    const rig = findGaitRig(world().fig, 1.75);
    const walk = 4 * rig.legLen * Math.sin(0.5), run = 4 * rig.legLen * Math.sin(0.68);
    const st = newGait();
    stepGait(st, rig, walk / 4, 0.016, true, 0, true);
    expect(st.phase).toBeCloseTo(0.25, 9);
    stepGait(st, rig, walk, 0.016, true, 0, true);
    expect(st.phase).toBeCloseTo(0.25, 9); // one more full cycle
    const fast = newGait();
    stepGait(fast, rig, run / 4, 0.016, true, 1, false); // reduced motion snaps the run blend
    expect(fast.run).toBe(1);
    expect(fast.phase).toBeCloseTo(0.25, 9);
    stepGait(fast, rig, 0, 0.016, true, 1, false);
    expect(fast.phase).toBeCloseTo(0.25, 9); // standing still: the phase holds
  });

  test("the weight eases in over 0.2 s and out over 0.25 s, and the speed smooths toward dist / dt", () => {
    const rig = findGaitRig(world().fig, 1.75);
    const st = newGait();
    let last = 0;
    for (let i = 0; i < 5; i++) { stepGait(st, rig, 0.03, 0.02, true, 0, true); expect(st.weight).toBeGreaterThan(last); last = st.weight; }
    expect(st.weight).toBeCloseTo(0.5, 9);
    for (let i = 0; i < 5; i++) stepGait(st, rig, 0.03, 0.02, true, 0, true);
    expect(st.weight).toBeCloseTo(1, 9); // ten steps of 0.02 s sum to 0.2 s only to rounding
    for (let i = 0; i < 40; i++) stepGait(st, rig, 0.03, 0.02, true, 0, true);
    expect(st.weight).toBe(1);
    expect(st.speed).toBeCloseTo(1.5, 2);
    last = 1;
    for (let i = 0; i < 6; i++) { stepGait(st, rig, 0, 0.02, false, 0, true); expect(st.weight).toBeLessThan(last); last = st.weight; }
    expect(st.weight).toBeCloseTo(1 - 0.12 / 0.25, 9);
    for (let i = 0; i < 8; i++) stepGait(st, rig, 0, 0.02, false, 0, true);
    expect(st.weight).toBe(0);
    expect(st.speed).toBeLessThan(0.1);
    const snap = newGait();
    stepGait(snap, rig, 0.03, 0.02, true, 0, false);
    expect(snap.weight).toBe(1);
    stepGait(snap, rig, 0, 0.02, false, 0, false);
    expect(snap.weight).toBe(0);
  });

  test("the run blend eases toward its goal and is clamped to 0..1", () => {
    const rig = findGaitRig(world().fig, 1.75);
    const st = newGait();
    stepGait(st, rig, 0.03, 0.02, true, 5, true);
    expect(st.run).toBeGreaterThan(0);
    expect(st.run).toBeLessThan(1);
    for (let i = 0; i < 200; i++) stepGait(st, rig, 0.03, 0.02, true, 5, true);
    expect(st.run).toBeCloseTo(1, 3);
  });
});

describe("applyGait on the worlds' biped", () => {
  const A = 0.5;

  test("the left foot swings forward at phase 0.25 and back at 0.75, the right leg half a cycle apart", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    const D = rig.legLen * Math.sin(A);
    pose(rig, 0.25);
    expect(footIn(w.fig, rig.l).z).toBeCloseTo(D, 5);
    expect(footIn(w.fig, rig.r).z).toBeCloseTo(-D, 5);
    pose(rig, 0.75);
    expect(footIn(w.fig, rig.l).z).toBeCloseTo(-D, 5);
    expect(footIn(w.fig, rig.r).z).toBeCloseTo(D, 5);
    expect(rig.l.hip.rotation.x).toBeCloseTo(A, 5); // the hip swings A back at lift-off...
    pose(rig, 0.25);
    expect(rig.l.hip.rotation.x).toBeCloseTo(-A, 5); // ...and A forward at touch-down: a negative X rotation swings forward
    for (const p of [0, 0.1, 0.3, 0.6, 0.9]) {
      pose(rig, p);
      const l = footIn(w.fig, rig.l);
      pose(rig, wrap(p + 0.5));
      const r = footIn(w.fig, rig.r); // the right leg at p + 0.5 is where the left leg is at p, mirrored in x only
      expect(r.z).toBeCloseTo(l.z, 6);
      expect(r.y).toBeCloseTo(l.y, 6);
      expect(l.x).toBeCloseTo(0.1, 6);
      expect(r.x).toBeCloseTo(-0.1, 6);
    }
  });

  test("the knee bends in swing only, straight at touch-down and lift-off", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    pose(rig, 0);
    expect(w.kneeL.rotation.x).toBeGreaterThan(0.8); // positive bends the shin back, the heel kicking up
    expect(w.kneeL.rotation.x).toBeLessThanOrEqual(1.0);
    expect(rig.r.knee!.rotation.x).toBeLessThan(0.15); // the right leg is in mid stance: a small flex only
    pose(rig, 0.25);
    expect(Math.abs(w.kneeL.rotation.x)).toBeLessThan(1e-6);
    pose(rig, 0.75);
    expect(Math.abs(w.kneeL.rotation.x)).toBeLessThan(1e-6);
    pose(rig, 0.5);
    expect(w.kneeL.rotation.x).toBeGreaterThan(0);
    expect(w.kneeL.rotation.x).toBeLessThan(0.15);
    pose(rig, 0, 1);
    expect(w.kneeL.rotation.x).toBeGreaterThan(1); // a run bends the knee further
  });

  test("the foot stays level at every phase, walking and running", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    const q0 = new THREE.Quaternion(), q1 = new THREE.Quaternion();
    for (const run of [0, 1]) for (let i = 0; i < 20; i++) {
      pose(rig, i / 20, run);
      w.fig.updateMatrixWorld(true);
      w.fig.getWorldQuaternion(q0);
      rig.l.foot!.getWorldQuaternion(q1);
      expect(q0.angleTo(q1)).toBeLessThan(1e-6);
      rig.r.foot!.getWorldQuaternion(q1);
      expect(q0.angleTo(q1)).toBeLessThan(1e-6);
    }
  });

  test("the arms swing opposite to the same-side leg (0.85 A), the elbows bent forward more at a run", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    pose(rig, 0.25);
    expect(rig.arms!.l.sh.rotation.x).toBeCloseTo(0.85 * A, 4); // the left leg forward, the left arm back
    expect(rig.arms!.r.sh.rotation.x).toBeCloseTo(-0.85 * A, 4);
    pose(rig, 0.75);
    expect(rig.arms!.l.sh.rotation.x).toBeCloseTo(-0.85 * A, 4);
    const walk = pose(rig, 0.5);
    expect(walk.bob).toBeLessThanOrEqual(1e-12);
    const elbowWalk = rig.arms!.l.el.rotation.x;
    expect(elbowWalk).toBeLessThan(0); // a negative X bends the forearm forward
    expect(elbowWalk).toBeGreaterThan(-0.5);
    pose(rig, 0.5, 1);
    expect(rig.arms!.l.el.rotation.x).toBeLessThan(-0.7);
  });

  test("weight 0 leaves the figure's pose, weight 0.5 is halfway, and a figure that never rewrites gets its pose back", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    w.hipL.rotation.x = 0.3;
    const st = newGait();
    st.phase = 0.25;
    applyGait(rig, st);
    expect(w.hipL.rotation.x).toBeCloseTo(0.3, 9);
    expect(st.bob).toBe(0);
    expect(st.lean).toBe(0);
    w.hipL.quaternion.identity();
    pose(rig, 0.25);
    const full = w.hipL.rotation.x;
    w.hipL.quaternion.identity(); // the figure writes its pose again, as its update does every frame
    st.weight = 0.5; st.run = 0;
    applyGait(rig, st);
    expect(w.hipL.rotation.x).toBeCloseTo(full / 2, 6);
    applyGait(rig, st); // not rewritten: the same result, not a creep toward the gait
    expect(w.hipL.rotation.x).toBeCloseTo(full / 2, 6);
    st.weight = 0;
    applyGait(rig, st); // the gait is off: the figure's own pose is back
    expect(Math.abs(w.hipL.rotation.x)).toBeLessThan(1e-9);
  });

  test("the pelvis bob is the exact drop that keeps the lower foot on the ground, never above it, never below", () => {
    const w = world();
    const rig = asBiped(findGaitRig(w.fig, 1.75));
    const rest = 0.9 - (0.45 + 0.43); // the ankle's rest height
    for (const run of [0, 1]) {
      let deepest = 0;
      for (let i = 0; i < 40; i++) {
        const st = pose(rig, i / 40, run);
        expect(st.bob).toBeLessThanOrEqual(1e-12);
        deepest = Math.min(deepest, st.bob);
        const yl = footIn(w.fig, rig.l).y + st.bob, yr = footIn(w.fig, rig.r).y + st.bob;
        expect(Math.min(yl, yr)).toBeCloseTo(rest, 6);
        expect(Math.max(yl, yr)).toBeGreaterThanOrEqual(rest - 1e-9);
      }
      expect(deepest).toBeGreaterThan(-0.25 * rig.legLen);
    }
    const swing = pose(rig, 0);
    expect(footIn(w.fig, rig.l).y + swing.bob).toBeGreaterThan(rest + 0.04); // the swing foot lifts off the ground
  });

  test("the lean is 0.04 rad at a walk and 0.14 at a run (eased by the weight and the speed), forward", () => {
    const w = world();
    const rig = findGaitRig(w.fig, 1.75);
    expect(pose(rig, 0.1, 0, gaitSpeeds(rig).walk).lean).toBeCloseTo(0.04, 9);
    expect(pose(rig, 0.1, 1, gaitSpeeds(rig).run).lean).toBeCloseTo(0.14, 9);
    expect(pose(rig, 0.1, 0, 0).lean).toBe(0); // turning on the spot: the feet step, the body does not lean
  });
});

describe("applyGait on the mini Lucid and a quadruped", () => {
  test("the mini Lucid's hips swing and its knees bend; the boot's end moves like the worlds' foot", () => {
    const a = lucid();
    const rig = asBiped(findGaitRig(a.fig, 2));
    const D = rig.legLen * Math.sin(0.5);
    pose(rig, 0.25);
    expect(footIn(a.fig, rig.l).z).toBeCloseTo(D, 5);
    expect(a.hipL.rotation.x).toBeLessThan(0);
    pose(rig, 0.75);
    expect(footIn(a.fig, rig.l).z).toBeCloseTo(-D, 5);
    pose(rig, 0);
    expect(a.kneeL.rotation.x).toBeGreaterThan(0.6);
    pose(rig, 0.25);
    expect(Math.abs(a.kneeL.rotation.x)).toBeLessThan(1e-6);
  });

  test("a quadruped trots: front-left with back-right, the other diagonal half a cycle later", () => {
    const q = quad();
    const rig = asQuad(findGaitRig(q.fig, 1));
    const D = rig.legLen * Math.sin(0.45);
    pose(rig, 0.25);
    expect(footIn(q.fig, rig.fl).z - 0.3).toBeCloseTo(D, 5);
    expect(footIn(q.fig, rig.br).z + 0.3).toBeCloseTo(D, 5);
    expect(footIn(q.fig, rig.fr).z - 0.3).toBeCloseTo(-D, 5);
    expect(footIn(q.fig, rig.bl).z + 0.3).toBeCloseTo(-D, 5);
    expect(pose(rig, 0.3).lean).toBe(0);
  });

  test("a blob hops: bob only, never below the ground, no joints touched", () => {
    const fig = new THREE.Group();
    mesh(fig, 0.5, 1);
    const rig = findGaitRig(fig, 1);
    let top = 0;
    for (let i = 0; i < 20; i++) {
      const st = pose(rig, i / 20);
      expect(st.bob).toBeGreaterThanOrEqual(0);
      expect(st.lean).toBe(0);
      top = Math.max(top, st.bob);
    }
    expect(top).toBeCloseTo(0.06, 2);
    const idle = newGait();
    applyGait(rig, idle);
    expect(idle.bob).toBe(0);
  });
});

/** Walks (or runs) the figure's group at the speed the phase implies and measures how far each stance foot moves in the
 *  world from where it landed, over several cycles. Returns the worst, in meters, and the step length. */
function stanceDrift(fig: THREE.Group, rig: GaitRig, run: number, yaw: number): { worst: number; step: number } {
  fig.rotation.y = yaw;
  const A = rig.kind === "quad" ? 0.45 + 0.25 * run : 0.5 + 0.18 * run;
  const legs = rig.kind === "biped" ? [rig.l, rig.r] : rig.kind === "quad" ? [rig.fl, rig.fr, rig.bl, rig.br] : [];
  const offs = rig.kind === "biped" ? [0, 0.5] : [0, 0.5, 0.5, 0];
  const st = newGait();
  st.weight = 1; st.run = run;
  const speed = run > 0 ? gaitSpeeds(rig).run : gaitSpeeds(rig).walk;
  const dt = 1 / 120, hx = Math.sin(yaw), hz = Math.cos(yaw);
  const anchor: (THREE.Vector3 | null)[] = legs.map(() => null);
  let worst = 0;
  for (let i = 0; i < 6 / dt; i++) {
    const dist = speed * dt;
    fig.position.x += hx * dist;
    fig.position.z += hz * dist;
    stepGait(st, rig, dist, dt, true, run, false);
    applyGait(rig, st);
    fig.updateMatrixWorld(true);
    legs.forEach((leg, j) => {
      const pl = wrap(st.phase + offs[j]!);
      if (!(pl >= 0.25 && pl < 0.75)) { anchor[j] = null; return; }
      footPoint(leg, _v);
      const a = anchor[j];
      if (!a) anchor[j] = _v.clone();
      else worst = Math.max(worst, Math.hypot(_v.x - a.x, _v.z - a.z));
    });
  }
  return { worst, step: 2 * rig.legLen * Math.sin(A) };
}

describe("the planted foot: the stance foot does not slide", () => {
  const shapes: [string, () => { fig: THREE.Group }, number][] = [
    ["the worlds' biped", world, 1.75],
    ["the mini Lucid", lucid, 2],
    ["a quadruped", quad, 1],
  ];
  for (const [name, build, h] of shapes) {
    for (const run of [0, 1]) {
      for (const yaw of [0, 0.7]) {
        test(`${name}, ${run ? "running" : "walking"}, heading ${yaw}: under 15% of the step`, () => {
          const f = build();
          const rig = findGaitRig(f.fig, h);
          expect(rig.kind).not.toBe("none");
          const { worst, step } = stanceDrift(f.fig, rig, run, yaw);
          expect(step).toBeGreaterThan(0.3);
          expect(worst).toBeLessThan(0.15 * step);
        });
      }
    }
  }

  test("the planted check bites: the same walk with the phase advancing at half the distance slides", () => {
    const w = world();
    const rig = findGaitRig(w.fig, 1.75);
    const st = newGait();
    st.weight = 1;
    const speed = gaitSpeeds(rig).walk, dt = 1 / 120;
    let anchor: THREE.Vector3 | null = null, worst = 0;
    for (let i = 0; i < 4 / dt; i++) {
      w.fig.position.z += speed * dt;
      stepGait(st, rig, 0.5 * speed * dt, dt, true, 0, false); // the phase believes the group moved half as far
      applyGait(rig, st);
      w.fig.updateMatrixWorld(true);
      if (!(st.phase >= 0.25 && st.phase < 0.75)) { anchor = null; continue; }
      footPoint(asBiped(rig).l, _v);
      if (!anchor) anchor = _v.clone();
      else worst = Math.max(worst, Math.hypot(_v.x - anchor.x, _v.z - anchor.z));
    }
    expect(worst).toBeGreaterThan(0.15 * 2 * rig.legLen * Math.sin(0.5));
  });
});

describe("carriedProps", () => {
  test("a desk or a bike set beside the figure is carried; its own torso and head are not", () => {
    const w = world();
    const torso = mesh(w.head.parent!, 0.2);
    const desk = new THREE.Mesh(new THREE.BoxGeometry(0.8, 0.7, 0.5), new THREE.MeshBasicMaterial());
    desk.position.set(0, 0.35, 0.75);
    w.fig.add(desk);
    const shadow = new THREE.Mesh(new THREE.CircleGeometry(0.3, 12), new THREE.MeshBasicMaterial());
    shadow.rotation.x = -Math.PI / 2; // a contact shadow lies flat under the feet
    w.fig.add(shadow);
    const rig = findGaitRig(w.fig, 1.75);
    const props = carriedProps(w.fig, rig, 1.75);
    expect(props).toContain(desk);
    expect(props).not.toContain(torso);
    expect(props).not.toContain(shadow);
    expect(props).not.toContain(w.head);
  });

  test("a figure without legs carries nothing", () => {
    const fig = new THREE.Group();
    const blob = new THREE.Mesh(new THREE.SphereGeometry(0.5, 12, 8), new THREE.MeshBasicMaterial());
    blob.position.y = 0.5;
    fig.add(blob);
    expect(carriedProps(fig, findGaitRig(fig, 1), 1)).toEqual([]);
  });

  test("a small, wide figure (a crab) keeps its own far-reaching legs and claws while a crate beside it is carried", () => {
    const fig = new THREE.Group();
    const root = G(fig, 0, 0.17, 0);
    const shell = new THREE.Mesh(new THREE.SphereGeometry(0.16, 12, 8), new THREE.MeshBasicMaterial());
    shell.scale.set(1.75, 0.55, 1.05);
    root.add(shell);
    const limbs: THREE.Object3D[] = [];
    for (const s of [1, -1]) {
      // walking legs fanning far out from the hip, down to the ground
      const hip = G(root, s * 0.12, 0, 0), knee = G(hip, 0, -0.06, 0);
      G(knee, 0, -0.06, 0);
      const fan = new THREE.Mesh(new THREE.BoxGeometry(0.2, 0.02, 0.1), new THREE.MeshBasicMaterial());
      fan.position.set(s * 0.1, -0.1, 0);
      hip.add(fan);
      // claws on long arms at the front corners
      const sh = G(root, s * 0.2, 0.1, 0.05), el = G(sh, 0, -0.06, 0), hand = G(el, 0, -0.06, 0); // held off the ground
      mesh(hand, -0.03, 0.06).position.x = s * 0.05;
      limbs.push(hip, sh);
    }
    const crate = new THREE.Mesh(new THREE.BoxGeometry(0.15, 0.15, 0.15), new THREE.MeshBasicMaterial());
    crate.position.set(0.45, 0.075, 0);
    fig.add(crate);
    fig.updateMatrixWorld(true);
    const rig = findGaitRig(fig, 0.38);
    expect(rig.kind).toBe("biped");
    const props = carriedProps(fig, rig, 0.38);
    expect(props).toEqual([crate]);
    for (const p of props) for (let n: THREE.Object3D | null = p; n; n = n.parent) expect(limbs).not.toContain(n);
  });
});

describe("a seated rider", () => {
  test("a driver whose thighs run forward rides without a gait (no hop) and its desk beside it is carried", () => {
    const G = (p: THREE.Object3D, x: number, y: number, z: number): THREE.Group => { const g = new THREE.Group(); g.position.set(x, y, z); p.add(g); return g; };
    const fig = new THREE.Group();
    const root = G(fig, 0, 0.55, 0), spine = G(root, 0, 0.1, 0), head = G(spine, 0, 0.6, 0);
    mesh(head, 0.1);
    for (const s of [1, -1]) { const sh = G(spine, s * 0.2, 0.45, 0), el = G(sh, 0, -0.3, 0); G(el, 0, -0.28, 0); }
    // seated as the rigs pose it: the limbs hang along -Y at rest, the hip turned so the thigh runs forward and the
    // knee bent so the shin hangs to the floor
    for (const s of [1, -1]) {
      const hip = G(root, s * 0.1, 0, 0), knee = G(hip, 0, -0.45, 0), foot = G(knee, 0, -0.5, 0);
      hip.rotation.x = -1.45; knee.rotation.x = 1.45;
      mesh(foot, 0, 0.04);
    }
    const desk = new THREE.Mesh(new THREE.BoxGeometry(0.8, 0.7, 0.5), new THREE.MeshBasicMaterial());
    desk.position.set(0, 0.35, 0.9);
    fig.add(desk);
    const rig = findGaitRig(fig, 1.4);
    expect(rig.kind).toBe("none");
    expect(rig.kind === "none" && rig.seated).toBe(true);
    const st = newGait();
    for (let i = 0; i < 30; i++) stepGait(st, rig, 0.03, 0.02, true, 0, true);
    applyGait(rig, st);
    expect(st.bob).toBe(0);
    expect(carriedProps(fig, rig, 1.4)).toContain(desk);
  });
});

describe("a figure with a companion", () => {
  test("a handler with a dog at heel walks on the handler's legs and the dog is carried", () => {
    const G = (p: THREE.Object3D, x: number, y: number, z: number): THREE.Group => { const g = new THREE.Group(); g.position.set(x, y, z); p.add(g); return g; };
    const w = world();
    // a small dog beside the handler: a body with two leg pairs 0.25 long, one ahead of the other
    const dog = G(w.fig, 0.6, 0.27, 0.1);
    mesh(dog, 0, 0.1);
    for (const z of [0.15, -0.15]) for (const s of [1, -1]) { const hip = G(dog, s * 0.06, 0, z), knee = G(hip, 0, -0.13, 0), paw = G(knee, 0, -0.12, 0); mesh(paw, 0, 0.02); }
    const rig = findGaitRig(w.fig, 1.75);
    expect(rig.kind).toBe("biped");
    expect(rig.kind === "biped" && rig.l.hip).toBe(w.hipL);
    expect(carriedProps(w.fig, rig, 1.75)).toContain(dog);
  });

  test("a quadruped carries nothing (its head and tail are its own)", () => {
    const G = (p: THREE.Object3D, x: number, y: number, z: number): THREE.Group => { const g = new THREE.Group(); g.position.set(x, y, z); p.add(g); return g; };
    const fig = new THREE.Group();
    const body = G(fig, 0, 0.5, 0);
    const head = G(body, 0, 0.15, 0.55);
    mesh(head, 0, 0.15);
    for (const z of [0.3, -0.3]) for (const s of [1, -1]) { const hip = G(body, s * 0.12, 0, z), knee = G(hip, 0, -0.25, 0), paw = G(knee, 0, -0.24, 0); mesh(paw, 0, 0.02); }
    const rig = findGaitRig(fig, 0.8);
    expect(rig.kind).toBe("quad");
    expect(carriedProps(fig, rig, 0.8)).toEqual([]);
  });
});

describe("the trunk and a late sit", () => {
  test("a figure that turns its body as it idles walks with the body held at rest, and turns again when it stops", () => {
    const w = world();
    const pelvis = w.fig.children[0]!;
    const rig = findGaitRig(w.fig, 1.75);
    expect(rig.kind === "biped" && rig.trunk).toContain(pelvis);
    const st: GaitState = { ...newGait(), weight: 1, phase: 0.3 };
    pelvis.rotation.y = 0.8; // the figure's own idle turn, written every frame
    applyGait(rig, st);
    expect(pelvis.quaternion.angleTo(new THREE.Quaternion())).toBeLessThan(1e-6);
    pelvis.rotation.y = 0.8;
    applyGait(rig, { ...st, weight: 0 });
    expect(pelvis.rotation.y).toBeCloseTo(0.8, 6);
  });

  test("a biped found standing that sits on its chair in its idle pose is caught when the walk starts; a crouch walks", () => {
    const w = world();
    const rig = findGaitRig(w.fig, 1.75);
    expect(rig.kind).toBe("biped");
    expect(sitsNow(w.fig, rig)).toBe(false);
    w.hipL.rotation.x = -1.45; w.hipR.rotation.x = -1.45; w.kneeL.rotation.x = 1.45;
    expect(sitsNow(w.fig, rig)).toBe(false); // both thighs forward with nothing under the hips: a crouch
    const chair = new THREE.Mesh(new THREE.BoxGeometry(0.5, 0.8, 0.5), new THREE.MeshBasicMaterial());
    chair.position.set(0, 0.4, 0); // its seat top at 0.8, just under the hips at 0.9
    w.fig.add(chair);
    expect(sitsNow(w.fig, rig)).toBe(true);
  });
});

test("a quadruped built turned on its root turns square while it walks, so its legs swing along its path", () => {
  const fig = new THREE.Group();
  const body = G(fig, 0, 0.5, 0);
  body.rotation.y = 0.8;
  mesh(body, 0, 0.2);
  for (const z of [0.3, -0.3]) for (const s of [1, -1]) { const hip = G(body, s * 0.12, 0, z), knee = G(hip, 0, -0.25, 0), paw = G(knee, 0, -0.24, 0); mesh(paw, 0, 0.02); }
  fig.updateMatrixWorld(true);
  const rig = findGaitRig(fig, 0.8);
  expect(rig.kind).toBe("quad");
  applyGait(rig, { ...newGait(), weight: 1, phase: 0.2 });
  fig.updateMatrixWorld(true);
  if (rig.kind !== "quad") return;
  const l = rig.fl.hip.getWorldPosition(new THREE.Vector3()), r = rig.fr.hip.getWorldPosition(new THREE.Vector3());
  expect(Math.abs(l.z - r.z)).toBeLessThan(1e-6);
  expect(l.x - r.x).toBeGreaterThan(0.2);
});

test("an upright creature with long flippers over stubby feet walks on its feet (a biped, not a quadruped)", () => {
  const fig = new THREE.Group();
  const body = G(fig, 0, 0.06, 0);
  mesh(body, 0.25, 0.4);
  for (const s of [1, -1]) { const hip = G(body, s * 0.06, 0, -0.02), knee = G(hip, 0, -0.03, 0), paw = G(knee, 0, -0.025, 0); mesh(paw, 0, 0.01); }
  for (const s of [1, -1]) { const sh = G(body, s * 0.12, 0.05, 0.08), el = G(sh, 0, -0.06, 0), tip = G(el, 0, -0.05, 0); mesh(tip, 0, 0.02); }
  fig.updateMatrixWorld(true);
  expect(findGaitRig(fig, 0.5).kind).toBe("biped");
});

test("a quadruped built on a biped rig (forelegs on the spine) walks with the spine at rest when its idle pose rears up", () => {
  // the Agent Worlds badger: buildBiped turned quadruped, the shoulders moved forward under the chest
  const fig = new THREE.Group();
  const body = G(fig, 0, 0, 0), root = G(body, 0, 0.135, 0), spine = G(root, 0, 0, 0);
  mesh(spine, 0, 0.06);
  const leg = (p: THREE.Object3D, x: number, z: number): THREE.Group => { const a = G(p, x, 0, z), b = G(a, 0, -0.065, 0), c = G(b, 0, -0.065, 0); mesh(c, 0, 0.01); return a; };
  leg(spine, 0.07, 0.24); leg(spine, -0.07, 0.24); leg(root, 0.07, 0); leg(root, -0.07, 0);
  fig.updateMatrixWorld(true);
  const rig = findGaitRig(fig, 0.2);
  expect(rig.kind).toBe("quad");
  if (rig.kind !== "quad") return;
  expect(rig.trunk).toContain(spine);
  spine.rotation.x = -0.9; // its idle: up on the hind legs, the forepaws in the air
  applyGait(rig, { ...newGait(), weight: 1, phase: 0.1 });
  expect(spine.quaternion.angleTo(new THREE.Quaternion())).toBeLessThan(1e-6);
});

test("a figure kneeling on one knee in its idle is not taken for a seated rider", () => {
  const w = world();
  const rig = findGaitRig(w.fig, 1.75);
  w.hipL.rotation.x = -1.45; w.kneeL.rotation.x = 1.45; // one thigh forward, the other leg straight down
  expect(sitsNow(w.fig, rig)).toBe(false);
});

test("a figure built beside a big prop (a crew member by the jet at its origin) carries the jet, not its own body", () => {
  const fig = new THREE.Group();
  const jet = G(fig, 0, 0.3, 0);
  mesh(jet, 0, 0.3);
  const body = G(fig, -0.45, 0, 0.3); // the crew member stands beside the jet
  const w = world();
  body.add(w.fig);
  fig.updateMatrixWorld(true);
  const rig = findGaitRig(fig, 1.75);
  expect(rig.kind).toBe("biped");
  jet.visible = false; // the figure shows it only from its first update
  const props = carriedProps(fig, rig, 1.75);
  expect(props).toContain(jet);
  expect(props).not.toContain(body);
  const mid = hipMiddle(rig, new THREE.Vector3());
  expect(mid?.x).toBeCloseTo(-0.45, 6);
  expect(mid?.z).toBeCloseTo(0.3, 6);
});
