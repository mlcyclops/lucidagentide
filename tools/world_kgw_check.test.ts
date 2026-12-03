// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// P-WORLDS.5 (ADR-0736): the Knowledge World avatar check on tiny synthetic rigs built like the worlds' shared biped
// (a face-kit face on a head joint, mirrored shoulder, elbow and hand chains, hip, knee and foot chains, shoes with
// their toes ahead): the good biped passes every check with its hands on the harmonica, its painted mouth found and its
// planted foot not sliding; an armless four-legged creature plays hands-free at its snout and trots (cast as people
// too); a seated rider rides; a hat pulled over the face, a figure floating over the ground and one built facing -Z
// fail; a NaN pose in a hidden branch only warns; the pure judge's walk, arm, size and leg limits; the state folder
// selection; the headless canvas the kit paints faces into.

import { afterAll, describe, expect, test } from "bun:test";
import type { ThreeNs } from "../desktop/renderer/viz_world_api.ts";
import { createWorldHost } from "../desktop/renderer/viz_world_kit.ts";
import {
  FIGURE_HEIGHT, installCanvasShim, judge, MAX_SLIP, measureFigure, parseCheckArgs, resolveSources, worst,
  type FigureMeasure, type Finding,
} from "./world_kgw_check.ts";

const kit = createWorldHost().kit;
const THREE = createWorldHost().THREE;
type Obj = InstanceType<ThreeNs["Object3D"]>;
type Group = InstanceType<ThreeNs["Group"]>;

const G = (p: Obj, x: number, y: number, z: number): Group => {
  const g = new THREE.Group();
  g.position.set(x, y, z);
  p.add(g);
  return g;
};
const box = (p: Obj, w: number, h: number, d: number, x: number, y: number, z: number): void => {
  const m = new THREE.Mesh(new THREE.BoxGeometry(w, h, d), new THREE.MeshBasicMaterial());
  m.position.set(x, y, z);
  p.add(m);
};

const THIGH = 0.26, SHIN = 0.25, SHOE = 0.04, SIT = 1.45;

/** The shared biped's shape at about kit.FIGURE_HEIGHT: pelvis, spine, head joint with a sphere and a face-kit face
 *  (a plane whose map is a 256 by 168 canvas), arms 0.17 + 0.16, legs 0.26 + 0.25 with a shoe under the ankle whose
 *  toes reach ahead. `seated`: the thighs forward and the shins down, the feet still on the ground. */
function biped(o: { seated?: boolean } = {}): { fig: Group; pelvis: Group; head: Group } {
  const fig = new THREE.Group();
  const pelvis = G(fig, 0, (o.seated ? THIGH * Math.cos(SIT) : THIGH) + SHIN + SHOE, 0);
  const spine = G(pelvis, 0, 0.05, 0);
  box(spine, 0.26, 0.3, 0.15, 0, 0.15, 0);
  const head = G(spine, 0, 0.33, 0);
  const skull = new THREE.Mesh(new THREE.SphereGeometry(0.1, 16, 12), new THREE.MeshBasicMaterial());
  skull.position.y = 0.1;
  head.add(skull);
  const tex = new THREE.Texture();
  tex.image = { width: 256, height: 168 };
  const face = new THREE.Mesh(new THREE.PlaneGeometry(0.15, 0.1, 4, 4), new THREE.MeshBasicMaterial({ map: tex }));
  face.position.set(0, 0.09, 0.102);
  head.add(face);
  for (const s of [1, -1]) {
    const sh = G(spine, s * 0.17, 0.28, 0), el = G(sh, 0, -0.17, 0), hand = G(el, 0, -0.16, 0);
    box(sh, 0.06, 0.17, 0.06, 0, -0.085, 0);
    box(el, 0.05, 0.16, 0.05, 0, -0.08, 0);
    box(hand, 0.05, 0.05, 0.05, 0, -0.02, 0);
    const hip = G(pelvis, s * 0.08, 0, 0), knee = G(hip, 0, -THIGH, 0), foot = G(knee, 0, -SHIN, 0);
    box(hip, 0.08, THIGH, 0.08, 0, -THIGH / 2, 0);
    box(knee, 0.07, SHIN, 0.07, 0, -SHIN / 2, 0);
    box(foot, 0.07, SHOE, 0.14, 0, -SHOE / 2, 0.03);
    if (o.seated) { hip.rotation.x = -SIT; knee.rotation.x = SIT; }
  }
  return { fig, pelvis, head };
}

/** A four-legged creature with no arms and no painted face, its head held out ahead (+Z). */
function quad(): Group {
  const fig = new THREE.Group();
  const body = G(fig, 0, 0.56, 0);
  box(body, 0.3, 0.22, 0.7, 0, 0, 0);
  const head = G(body, 0, 0.12, 0.4);
  box(head, 0.18, 0.18, 0.24, 0, 0, 0.05);
  for (const z of [0.25, -0.25]) for (const s of [1, -1]) {
    const hip = G(body, s * 0.1, -0.05, z), knee = G(hip, 0, -0.24, 0), paw = G(knee, 0, -0.23, 0);
    box(hip, 0.06, 0.24, 0.06, 0, -0.12, 0);
    box(knee, 0.05, 0.23, 0.05, 0, -0.115, 0);
    box(paw, 0.07, 0.04, 0.1, 0, -0.02, 0.02);
  }
  return fig;
}

const still = (group: Group): { group: Group; update(): void } => ({ group, update() { /* holds its pose */ } });
const only = (fs: readonly Finding[], check: Finding["check"]): Finding[] => fs.filter((f) => f.check === check);
const why = (fs: readonly Finding[]): string => fs.filter((f) => f.status !== "PASS").map((f) => `${f.status} ${f.check}: ${f.msg}`).join("\n");

describe("measureFigure on synthetic rigs", () => {
  test("the shared biped passes: biped legs that do not slide, hands on the harmonica, the painted mouth, facing +Z", () => {
    const m = measureFigure(still(biped().fig), { role: "agent", human: true });
    const fs = judge(m);
    expect(why(fs)).toBe("");
    expect(worst(fs)).toBe("PASS");
    expect(m.legs.kind).toBe("biped");
    expect(m.legs.seated).toBeNull();
    expect(m.arms).not.toBeNull();
    expect(m.arms!.shortBy).toBeLessThan(0.6);
    expect(m.arms!.gap).toBeLessThan(0.02);
    expect(m.mouth?.source).toBe("face kit");
    expect(m.facing.by).toBe("face");
    expect(m.facing.yaw).toBeCloseTo(0, 3);
    expect(Math.abs(m.floor)).toBeLessThan(0.005);
    expect(m.bodyH / FIGURE_HEIGHT).toBeGreaterThan(0.9);
    expect(m.slip).not.toBeNull();
    expect(Math.max(m.slip!.walk, m.slip!.run)).toBeLessThan(0.6 * MAX_SLIP);
    expect(m.faceCover).toBeNull();
    expect(m.stray).toBe(0);
  });

  test("an armless four-legged creature trots and plays hands-free at its snout, even when cast as people", () => {
    const m = measureFigure(still(quad()), { role: "subagent", human: false });
    const fs = judge(m);
    expect(worst(fs)).toBe("PASS");
    expect(m.legs.kind).toBe("quad");
    expect(m.arms).toBeNull();
    expect(m.mouth?.source).toBe("snout");
    expect(m.facing.by).toBe("snout");
    expect(m.slip).not.toBeNull();
    expect(Math.max(m.slip!.walk, m.slip!.run)).toBeLessThan(MAX_SLIP);
    // four legs read as a creature even when the world casts the role as people (it ignores the appearance)
    expect(worst(judge({ ...m, human: true, role: "agent" }))).toBe("PASS");
  });

  test("a seated rider over its seat rides without a gait and still holds the harmonica", () => {
    const r = biped({ seated: true });
    box(r.fig, 0.36, 0.28, 0.36, 0, 0.14, 0.12); // the seat, beside the body on its own branch
    const m = measureFigure(still(r.fig), { role: "hub", human: true });
    const fs = judge(m);
    expect(why(fs)).toBe("");
    expect(m.legs.kind).toBe("none");
    expect(m.legs.seated).toBe("rest");
    expect(m.slip).toBeNull();
    expect(m.arms).not.toBeNull();
    expect(Math.abs(m.floor)).toBeLessThan(0.005);
  });

  test("a hat brim pulled down over the painted eyes and mouth fails the face check", () => {
    const r = biped();
    const hat = new THREE.Mesh(new THREE.BoxGeometry(0.3, 0.12, 0.04), new THREE.MeshBasicMaterial());
    hat.name = "hat";
    hat.position.set(0, 0.08, 0.16);
    r.head.add(hat);
    const m = measureFigure(still(r.fig), { role: "agent", human: true });
    expect(m.faceCover).toContain("hat");
    const face = only(judge(m), "face");
    expect(face.length).toBe(1);
    expect(face[0]!.status).toBe("FAIL");
  });

  test("a see-through visor, or a mask over the mouth only, does not hide the face", () => {
    const r = biped();
    const visor = new THREE.Mesh(new THREE.BoxGeometry(0.3, 0.12, 0.04), new THREE.MeshBasicMaterial({ transparent: true, opacity: 0.3 }));
    visor.position.set(0, 0.08, 0.16);
    r.head.add(visor);
    const mask = new THREE.Mesh(new THREE.BoxGeometry(0.12, 0.03, 0.02), new THREE.MeshBasicMaterial());
    mask.position.set(0, 0.064, 0.13);
    r.head.add(mask);
    expect(measureFigure(still(r.fig), { role: "agent", human: true }).faceCover).toBeNull();
  });

  test("a figure floating over its origin fails the feet check", () => {
    const r = biped();
    r.pelvis.position.y += 0.3;
    const m = measureFigure(still(r.fig), { role: "agent", human: true });
    expect(m.floor).toBeCloseTo(0.3, 2);
    expect(only(judge(m), "feet")[0]!.status).toBe("FAIL");
  });

  test("a figure built facing -Z fails the facing check", () => {
    const r = biped();
    r.pelvis.rotation.y = Math.PI;
    const m = measureFigure(still(r.fig), { role: "agent", human: true });
    expect(m.facing.by).toBe("face");
    expect(only(judge(m), "facing")[0]!.status).toBe("FAIL");
  });

  test("a NaN pose in a hidden branch is a warning naming it, not a failure", () => {
    const r = biped();
    const away = new THREE.Group();
    away.name = "canoe";
    away.visible = false;
    away.rotation.y = Number.NaN; // a set piece posed from NaN while it is away
    r.fig.add(away);
    box(away, 0.1, 0.1, 0.1, 0, 0, 0);
    const m = measureFigure(still(r.fig), { role: "agent", human: true });
    expect(m.nanAt).toBeNull();
    expect(m.nanHidden).toContain("canoe");
    expect(only(judge(m), "build").map((f) => f.status)).toEqual(["WARN"]);
  });

  test("an update that throws is reported as a FAIL naming the stage", () => {
    const fig = { group: biped().fig, update(): void { throw new Error("boom"); } };
    const m = measureFigure(fig, { role: "agent", human: true });
    expect(m.error).toContain("idle");
    expect(m.error).toContain("boom");
    expect(worst(judge(m))).toBe("FAIL");
  });
});

describe("judge", () => {
  const good = (): FigureMeasure => ({
    role: "agent", human: true, figureHeight: 1.1, error: null, nanAt: null, nanHidden: null, standH: 1.1, bodyH: 1.1, floor: 0,
    facing: { by: "face", yaw: 0 }, faceCover: null, mouth: { source: "face kit", y: 0.95 },
    arms: { reach: 0.33, shortBy: -0.4, gap: 0.001, handProps: 0, occluders: 0 },
    legs: { kind: "biped", seated: null, legLen: 0.5, stride: 0.96 }, stray: 0, carried: 0,
    slip: { walk: 0.02, run: 0.03 }, hover: 0.01, sink: 0,
  });

  test("a good figure passes", () => {
    expect(worst(judge(good()))).toBe("PASS");
  });

  test("the planted foot: creeping warns, sliding past the KG15 bar fails", () => {
    expect(only(judge({ ...good(), slip: { walk: 0.05, run: 0.18 } }), "walk")[0]!.status).toBe("WARN");
    expect(only(judge({ ...good(), slip: { walk: MAX_SLIP, run: 0.1 } }), "walk")[0]!.status).toBe("FAIL");
  });

  test("arms: a lead or crew person without arms or with arms too short warns; a creature or a helper plays hands-free", () => {
    expect(only(judge({ ...good(), arms: null }), "arms")[0]!.status).toBe("WARN");
    expect(only(judge({ ...good(), arms: { ...good().arms!, shortBy: 0.9 } }), "arms")[0]!.status).toBe("WARN");
    expect(only(judge({ ...good(), human: false, arms: null }), "arms")[0]!.status).toBe("PASS");
    expect(only(judge({ ...good(), role: "subagent", arms: { ...good().arms!, shortBy: 0.9 } }), "arms")[0]!.status).toBe("PASS");
    expect(only(judge({ ...good(), arms: { ...good().arms!, gap: 0.2 } }), "arms")[0]!.status).toBe("WARN");
    expect(only(judge({ ...good(), arms: { ...good().arms!, gap: 0.1 } }), "arms")[0]!.status).toBe("PASS"); // a child's reach
  });

  test("non-finite values: shown fails, a hidden branch warns", () => {
    expect(only(judge({ ...good(), nanAt: "a Group" }), "build")[0]!.status).toBe("FAIL");
    expect(only(judge({ ...good(), nanHidden: "a Group" }), "build")[0]!.status).toBe("WARN");
  });

  test("walking: never touching down or a foot through the ground warns", () => {
    expect(only(judge({ ...good(), hover: 0.09 }), "walk").map((f) => f.status)).toContain("WARN");
    expect(only(judge({ ...good(), sink: 0.09 }), "walk").map((f) => f.status)).toContain("WARN");
  });

  test("size: a lead far off the frame height fails, a small helper passes, a giant helper warns", () => {
    expect(only(judge({ ...good(), role: "hub", bodyH: 0.3 }), "height")[0]!.status).toBe("FAIL");
    expect(only(judge({ ...good(), role: "subagent", bodyH: 0.35 }), "height")[0]!.status).toBe("PASS");
    expect(only(judge({ ...good(), role: "subagent", bodyH: 2.2 }), "height")[0]!.status).toBe("WARN");
  });

  test("a person with legs nowhere warns, a seated rider passes, a stray leg pair warns", () => {
    expect(only(judge({ ...good(), legs: { kind: "none", seated: null, legLen: 0, stride: 0 }, slip: null }), "legs")[0]!.status).toBe("WARN");
    expect(only(judge({ ...good(), legs: { kind: "none", seated: "idle", legLen: 0, stride: 0 }, slip: null }), "legs")[0]!.status).toBe("PASS");
    expect(only(judge({ ...good(), stray: 2 }), "legs").map((f) => f.status)).toEqual(["PASS", "WARN"]);
  });

  test("an error is the only finding", () => {
    const fs = judge({ ...good(), error: "createFigure threw: x" });
    expect(fs).toEqual([{ status: "FAIL", check: "build", msg: "createFigure threw: x" }]);
  });
});

describe("the command line", () => {
  test("--root with --states picks only U.S. state folders, sorted, after the explicit sources", () => {
    const a = parseCheckArgs(["--src", "w/christmas", "--root", "w", "--states"]);
    const dirs = resolveSources(a, () => ["farm", "texas", "_api", "new-york", "christmas", "arizona"]);
    expect(dirs.map((d) => d.replace(/\\/g, "/").split("/").at(-1))).toEqual(["christmas", "arizona", "new-york", "texas"]);
  });

  test("unknown flags and --states without --root are refused", () => {
    expect(() => parseCheckArgs(["--nope"])).toThrow("unknown argument");
    expect(() => parseCheckArgs(["--states"])).toThrow("--root");
  });
});

describe("the headless canvas", () => {
  const g = globalThis as Record<string, unknown>;
  const had = { document: "document" in g, offscreen: "OffscreenCanvas" in g };
  afterAll(() => {
    if (!had.document) delete g.document;
    if (!had.offscreen) delete g.OffscreenCanvas;
  });

  test("the kit paints a face-kit canvas without a DOM, and the texture keeps the canvas size the host reads", () => {
    installCanvasShim();
    let measured = 0;
    const tex = kit.canvasTexture(256, 168, (ctx) => {
      const grad = ctx.createLinearGradient(0, 0, 0, 168);
      grad.addColorStop(0, "#fff");
      ctx.fillStyle = grad;
      ctx.fillRect(0, 0, 256, 168);
      ctx.font = "bold 24px sans-serif";
      measured = ctx.measureText("LUCID").width;
      expect(ctx.getImageData(0, 0, 4, 4).data.length).toBe(64);
    });
    const img = tex.image; // the shim's canvas, which three keeps as the texture's image
    expect(img.width).toBe(256);
    expect(img.height).toBe(168);
    expect("draws" in img && typeof img.draws === "number" ? img.draws : 0).toBeGreaterThan(0);
    expect(measured).toBeGreaterThan(0);
    tex.dispose();
  });
});
