// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.KG13 (ADR-0717 follow-up): the arms are found by structure in both rig shapes (the Agent Worlds' biped and
// the mini Lucid's), never in a quadruped, never in hair tails; the two-bone IK reaches a target in reach with the
// elbow toward the pole, stretches toward one out of reach, keeps the figure's pose at weight 0, and works on a moved,
// turned and scaled figure; the wrist bends toward a point and comes back.

import { describe, expect, test } from "bun:test";
import * as THREE from "three";
import { cupHand, faceMouth, faceOccluders, findArms, handProps, rigMouthY, snoutMouth, solveArm } from "./kgw_harmonica_hold.ts";

const G = (p: THREE.Object3D, x: number, y: number, z: number): THREE.Group => {
  const g = new THREE.Group();
  g.position.set(x, y, z);
  p.add(g);
  return g;
};
const mesh = (p: THREE.Object3D, y: number): THREE.Mesh => {
  const m = new THREE.Mesh(new THREE.BoxGeometry(0.05, 0.1, 0.05), new THREE.MeshBasicMaterial());
  m.position.y = y;
  p.add(m);
  return m;
};

/** The Agent Worlds' buildBiped shape (1.75 m): shoulders at 1.45 m, upper 0.3, fore 0.28, legs 0.45 + 0.43. */
function biped(): { fig: THREE.Group; shL: THREE.Group; shR: THREE.Group; elL: THREE.Group; handL: THREE.Group; spine: THREE.Group; head: THREE.Group } {
  const fig = new THREE.Group();
  const root = G(fig, 0, 0.9, 0), spine = G(root, 0, 0.1, 0), head = G(spine, 0, 0.6, 0);
  const shL = G(spine, 0.2, 0.45, 0), elL = G(shL, 0, -0.3, 0), handL = G(elL, 0, -0.28, 0);
  const shR = G(spine, -0.2, 0.45, 0), elR = G(shR, 0, -0.3, 0);
  G(elR, 0, -0.28, 0);
  for (const s of [1, -1]) { const hip = G(root, s * 0.1, 0, 0), kn = G(hip, 0, -0.45, 0); G(kn, 0, -0.43, 0); }
  mesh(head, 0.1);
  return { fig, shL, shR, elL, handL, spine, head };
}

/** The mini Lucid's shape: meshes on every joint, arms two links deep, legs one (the boot is a mesh). */
function anime(): { fig: THREE.Group; shL: THREE.Group; shR: THREE.Group } {
  const fig = new THREE.Group();
  const root = G(fig, 0, 0, 0), hips = G(root, 0, 0.86, 0), spine = G(hips, 0, 0, 0), chest = G(spine, 0, 0.26, 0);
  const neck = G(chest, 0, 0.36, 0), head = G(neck, 0, 0.08, 0), skull = G(head, 0, 0.2, 0);
  mesh(skull, 0);
  const tails = G(skull, 0, 0.16, -0.26);
  for (const s of [-1, 1]) mesh(tails, -0.12).position.x = s * 0.05;
  const arm = (side: number): THREE.Group => {
    const sh = G(chest, side * 0.31, 0.3, 0);
    mesh(sh, -0.1);
    const el = G(sh, 0, -0.27, 0);
    mesh(el, -0.1);
    const hand = G(el, 0, -0.255, 0);
    mesh(hand, 0);
    return sh;
  };
  const shL = arm(-1), shR = arm(1); // the anime's "L is -X" names do not matter: +x is the figure's left
  for (const s of [-1, 1]) { const hip = G(hips, s * 0.115, -0.05, 0), knee = G(hip, 0, -0.35, 0); mesh(knee, -0.36); }
  return { fig, shL, shR };
}

describe("findArms", () => {
  test("the Agent Worlds' biped: the shoulders, +x is the left arm, bone lengths from the offsets", () => {
    const b = biped();
    const rig = findArms(b.fig, 1.75)!;
    expect(rig).not.toBeNull();
    expect(rig.l.sh).toBe(b.shL);
    expect(rig.r.sh).toBe(b.shR);
    expect(rig.l.el).toBe(b.elL);
    expect(rig.l.hand).toBe(b.handL);
    expect(rig.l.side).toBe(1);
    expect(rig.r.side).toBe(-1);
    expect(rig.l.upper).toBeCloseTo(0.3, 6);
    expect(rig.l.fore).toBeCloseTo(0.28, 6);
    expect(rig.l.upperAxis.y).toBeCloseTo(-1, 6);
  });

  test("the mini Lucid's shape (one-link legs, meshes on the joints): the shoulders", () => {
    const a = anime();
    const rig = findArms(a.fig, 2.7)!;
    expect(rig).not.toBeNull();
    expect(rig.l.sh).toBe(a.shR); // at +x
    expect(rig.r.sh).toBe(a.shL);
    expect(rig.l.upper).toBeCloseTo(0.27, 6);
    expect(rig.l.fore).toBeCloseTo(0.255, 6);
  });

  test("a turned, moved, scaled and seated figure still finds them, lengths in world units", () => {
    const b = biped();
    b.fig.position.set(4, 0.4, -2);
    b.fig.rotation.y = 2.1;
    b.fig.scale.setScalar(1.5);
    const rig = findArms(b.fig, 1.75 * 1.5)!;
    expect(rig.l.sh).toBe(b.shL);
    expect(rig.l.upper).toBeCloseTo(0.45, 5);
  });

  test("a quadruped's four legs hang level: no arms", () => {
    const fig = new THREE.Group();
    const body = G(fig, 0, 0.6, 0);
    G(body, 0, 0.15, 0.4); // the head
    for (const z of [0.3, -0.3]) for (const s of [1, -1]) { const leg = G(body, s * 0.15, 0, z), knee = G(leg, 0, -0.25, 0); G(knee, 0, -0.3, 0); }
    expect(findArms(fig, 1)).toBeNull();
  });

  test("hair tails hung from the head are never the arms", () => {
    const b = biped();
    // close braids at the back of the head, and wide ones too (the shoulders must stay under the mouth)
    for (const [x, name] of [[0.04, "close"], [0.22, "wide"]] as const) {
      for (const s of [1, -1]) { const t = G(b.head, s * x, 0.05, -0.1), m = G(t, 0, -0.18, 0); G(m, 0, -0.18, 0); t.name = name; }
    }
    expect(findArms(b.fig, 1.75)!.l.sh).toBe(b.shL);
    expect(findArms(b.fig, 1.75, 1.6)!.l.sh).toBe(b.shL);
  });

  test("a blob or an empty group: null", () => {
    const fig = new THREE.Group();
    mesh(fig, 0.5);
    expect(findArms(fig, 1)).toBeNull();
    expect(findArms(new THREE.Group(), 1)).toBeNull();
  });
});

describe("rigMouthY", () => {
  /** A biped with a round head (0.3 wide) on its neck joint: the face's middle 0.2 over the neck. */
  const headed = (): ReturnType<typeof biped> => {
    const b = biped();
    b.head.clear();
    const skull = new THREE.Mesh(new THREE.SphereGeometry(0.15, 24, 16), new THREE.MeshBasicMaterial());
    skull.position.y = 0.2;
    b.head.add(skull);
    return b;
  };

  test("a quarter of the way from the chin up to the face's middle, the same turned and moved", () => {
    const b = headed();
    const rig = findArms(b.fig, 1.95)!;
    const y = rigMouthY(b.fig, rig, 1.95)!;
    // the face's middle at 1.8, 0.3 wide; half that width at 1.67 (the chin): the mouth near 1.70
    expect(y).toBeGreaterThan(1.6 + 0.03 * 1.95);
    expect(y).toBeCloseTo(1.8 - 0.32 * 0.3, 1);
    b.fig.position.set(3, 0.5, -1);
    b.fig.rotation.y = 1.2;
    expect(rigMouthY(b.fig, findArms(b.fig, 1.95)!, 1.95)!).toBeCloseTo(y, 5);
  });

  test("an additive glow around the head is not the face; no head joint gives null", () => {
    const b = headed();
    const glow = new THREE.Mesh(new THREE.SphereGeometry(0.6, 12, 8), new THREE.MeshBasicMaterial({ blending: THREE.AdditiveBlending, transparent: true }));
    glow.position.y = 0.2;
    b.head.add(glow);
    const rig = findArms(b.fig, 1.95)!;
    expect(rigMouthY(b.fig, rig, 1.95)!).toBeCloseTo(1.8 - 0.32 * 0.3, 1);
    b.spine.remove(b.head);
    expect(rigMouthY(b.fig, rig, 1.95)).toBeNull();
  });
});

describe("handProps", () => {
  test("what the hand carries (a socket group, a staff) but not the hand and thumb themselves", () => {
    const b = biped();
    const fist = new THREE.Mesh(new THREE.SphereGeometry(0.05, 8, 6), new THREE.MeshBasicMaterial());
    const thumb = new THREE.Mesh(new THREE.SphereGeometry(0.02, 8, 6), new THREE.MeshBasicMaterial());
    const staff = new THREE.Mesh(new THREE.CylinderGeometry(0.02, 0.02, 1.2), new THREE.MeshBasicMaterial());
    const socket = G(b.handL, 0, -0.035, 0.02);
    mesh(socket, 0);
    b.handL.add(fist, thumb, staff);
    const rig = findArms(b.fig, 1.75)!;
    const props = handProps(rig.l);
    expect(props).toContain(socket);
    expect(props).toContain(staff);
    expect(props).not.toContain(fist);
    expect(props).not.toContain(thumb);
    expect(handProps(rig.r)).toEqual([]);
  });
});

describe("faceOccluders", () => {
  test("a placard held up in front of the mouth, not the torso, the head or the arms", () => {
    const b = biped();
    const torso = mesh(b.spine, 0.2);
    const placard = new THREE.Mesh(new THREE.BoxGeometry(0.3, 0.25, 0.02), new THREE.MeshBasicMaterial());
    placard.position.set(0, 0.62, 0.25);
    b.spine.add(placard);
    const rig = findArms(b.fig, 1.95)!;
    const forearm = mesh(rig.l.el, -0.1);
    const out = faceOccluders(b.fig, rig, { x: 0, y: 1.6, z: 0.15 }, 0.3);
    expect(out).toContain(placard);
    expect(out).not.toContain(torso);
    expect(out).not.toContain(forearm);
    expect(out.some((o) => o.parent === b.head)).toBe(false);
  });
});

describe("snoutMouth", () => {
  const box = (p: THREE.Object3D, w: number, h: number, d: number, x: number, y: number, z: number): void => {
    const m = new THREE.Mesh(new THREE.BoxGeometry(w, h, d, 4, 4, 4), new THREE.MeshBasicMaterial());
    m.position.set(x, y, z);
    p.add(m);
  };
  test("a goat's head held out ahead of its body: the snout's tip, low on it; an upright figure: null", () => {
    const goat = new THREE.Group();
    box(goat, 0.2, 0.2, 0.5, 0, 0.3, 0); // the body
    for (const [x, z] of [[0.07, 0.2], [-0.07, 0.2], [0.07, -0.2], [-0.07, -0.2]]) box(goat, 0.05, 0.25, 0.05, x!, 0.1, z!);
    box(goat, 0.1, 0.12, 0.16, 0, 0.5, 0.36); // the head, its front at z 0.44
    const at = snoutMouth(goat, 0.2)!;
    expect(at.z).toBeCloseTo(0.44, 2);
    expect(at.y).toBeGreaterThan(0.44);
    expect(at.y).toBeLessThan(0.5);
    const upright = biped().fig;
    mesh(upright.children[0]!, 0.6);
    expect(snoutMouth(upright, 0.35 * 1.75)).toBeNull();
  });
});

describe("faceMouth", () => {
  const painted = (w: number, h: number): THREE.Mesh => {
    const tex = new THREE.Texture();
    tex.image = { width: w, height: h };
    const m = new THREE.Mesh(new THREE.PlaneGeometry(0.2, 0.168, 8, 24), new THREE.MeshBasicMaterial({ map: tex }));
    m.position.set(0, 1.5, 0.12);
    return m;
  };

  test("the world face kit's canvas: the mouth line about three quarters down, in the figure's frame", () => {
    const fig = new THREE.Group();
    fig.add(painted(256, 168));
    const at = faceMouth(fig)!;
    expect(at.y).toBeCloseTo(1.5 + 0.084 - (127 / 168) * 0.168, 2);
    expect(at.z).toBeCloseTo(0.12, 5);
    expect(at.x).toBeCloseTo(0, 5);
    expect(at.yaw).toBeCloseTo(0, 5);
    fig.children[0]!.rotation.y = 0.5; // the head looks to its left
    expect(faceMouth(fig)!.yaw).toBeCloseTo(0.5, 5);
    fig.children[0]!.rotation.y = 0;
    fig.position.set(2, 0.3, -1);
    fig.rotation.y = 0.8;
    expect(faceMouth(fig)!.y).toBeCloseTo(at.y, 5);
  });

  test("another canvas (the mini Lucid's wide face strip, a badge) is not that face: null", () => {
    const fig = new THREE.Group();
    fig.add(painted(768, 168), painted(128, 128));
    expect(faceMouth(fig)).toBeNull();
  });
});

describe("solveArm", () => {
  const near = (a: THREE.Vector3, b: THREE.Vector3): number => a.distanceTo(b);

  test("reaches a target in reach, the elbow toward the pole", () => {
    const b = biped();
    const rig = findArms(b.fig, 1.75)!;
    const target = new THREE.Vector3(0.05, 1.55, 0.3); // in front of the face
    const pole = new THREE.Vector3(0.6, 0.8, -0.1); // down, out to the left, a little back
    const gap = solveArm(rig.l, target, pole);
    expect(gap).toBeLessThan(1e-4);
    const hand = rig.l.hand.getWorldPosition(new THREE.Vector3());
    expect(near(hand, target)).toBeLessThan(1e-4);
    const sh = rig.l.sh.getWorldPosition(new THREE.Vector3()), el = rig.l.el.getWorldPosition(new THREE.Vector3());
    expect(near(sh, el)).toBeCloseTo(0.3, 5); // the bones keep their lengths
    expect(near(el, hand)).toBeCloseTo(0.28, 5);
    expect(el.y).toBeLessThan(sh.y);
    expect(el.x).toBeGreaterThan(sh.x - 0.05); // out on the pole's side, not across the chest
  });

  test("stretches toward a target out of reach (98% of the arm)", () => {
    const b = biped();
    const rig = findArms(b.fig, 1.75)!;
    const sh = b.shL.getWorldPosition(new THREE.Vector3());
    const target = sh.clone().add(new THREE.Vector3(0, 0, 3));
    solveArm(rig.l, target, new THREE.Vector3(0, 0, 0));
    const hand = rig.l.hand.getWorldPosition(new THREE.Vector3());
    expect(near(hand, sh)).toBeCloseTo(0.98 * 0.58, 4);
    expect(hand.z - sh.z).toBeCloseTo(0.98 * 0.58, 4);
  });

  test("weight 0 keeps the figure's pose; it works on a turned, scaled figure", () => {
    const b = biped();
    const rig = findArms(b.fig, 1.75)!;
    b.shL.rotation.set(-0.4, 0, 0.2);
    const before = b.shL.quaternion.clone();
    solveArm(rig.l, new THREE.Vector3(0, 1.5, 0.4), new THREE.Vector3(1, 0, 0), 0);
    expect(b.shL.quaternion.angleTo(before)).toBeLessThan(1e-9);

    const c = biped();
    c.fig.position.set(-3, 0.3, 5);
    c.fig.rotation.y = -1.2;
    c.fig.scale.setScalar(0.8);
    c.fig.updateMatrixWorld(true);
    const rc = findArms(c.fig, 1.4)!;
    const target = c.head.localToWorld(new THREE.Vector3(0.05, -0.15, 0.3));
    const pole = c.spine.localToWorld(new THREE.Vector3(0.8, -0.6, -0.2));
    expect(solveArm(rc.l, target, pole)).toBeLessThan(1e-4);
    expect(solveArm(rc.r, c.head.localToWorld(new THREE.Vector3(-0.05, -0.15, 0.3)), c.spine.localToWorld(new THREE.Vector3(-0.8, -0.6, -0.2)))).toBeLessThan(1e-4);
  });
});

describe("cupHand", () => {
  test("bends the wrist toward a point by at most 0.45 rad, and weight 0 puts it back", () => {
    const b = biped();
    const rig = findArms(b.fig, 1.75)!;
    solveArm(rig.l, new THREE.Vector3(0.05, 1.55, 0.3), new THREE.Vector3(0.6, 0.8, -0.1));
    const rest = b.handL.quaternion.clone();
    cupHand(rig.l, new THREE.Vector3(-0.2, 1.55, 0.35), 1);
    const bent = b.handL.quaternion.angleTo(rest);
    expect(bent).toBeGreaterThan(0.05);
    expect(bent).toBeLessThanOrEqual(0.45 + 1e-6);
    cupHand(rig.l, new THREE.Vector3(-0.2, 1.55, 0.35), 0);
    expect(b.handL.quaternion.angleTo(rest)).toBeLessThan(1e-9);
  });
});
