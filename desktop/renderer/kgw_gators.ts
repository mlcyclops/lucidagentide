// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_gators.ts - P-WORLDS.KG1 (ADR-0705): the Knowledge World's alligators. They wade the night
// lake mostly submerged (knobby head, eye glints and dorsal scutes above the waterline), drift along smooth closed
// loops with an S sway, dip under now and then and trail a faint V wake; with three or more, one basks on the far
// shore. Every body part kind is one InstancedMesh (plus its ink hull) shared by all gators, so the draw calls stay
// flat however many wade.

import * as THREE from "three";
import type { KgwGatorOptions, KgwPart } from "./kgw_parts.ts";
import type { WorldKit } from "./viz_world_api.ts";

// The body chain behind the neck joint (gator local: +Z forward, y 0 the waterline while wading). Head 0.66 plus
// these 2.6 make the 3.2-ish adult.
const SEG_L = [0.42, 0.5, 0.45, 0.48, 0.42, 0.33];
const SEG_W = [0.17, 0.23, 0.21, 0.14, 0.09, 0.05];
const SEG_H = [0.1, 0.13, 0.12, 0.085, 0.06, 0.035];
const SEG_Y = [-0.08, -0.1, -0.1, -0.1, -0.1, -0.095];
const SWAY = [0.03, 0.045, 0.065, 0.1, 0.14, 0.18];
const SEGS = SEG_L.length;
// The basker's relaxed tail curl, per joint.
const CURL = [0, 0.03, 0.05, 0.1, 0.14, 0.16];

const COL_TOP = new THREE.Color(0x36421d);
const COL_SIDE = new THREE.Color(0x56612f);
const COL_BELLY = new THREE.Color(0xa8a56c);
const COL_SCUTE = new THREE.Color(0x27311a);
const COL_DARK = new THREE.Color(0x161a0e);
const COL_PALATE = new THREE.Color(0xc9a08a);
const COL_MOUTH = new THREE.Color(0xb27866);
const COL_TOOTH = new THREE.Color(0xece2c4);

const WAKE_SLOTS = 4;
const WAKE_LIFE = 3.8;
// Linear rgb; additive at this strength stays well under the bloom threshold.
const WAKE_R = 0.75, WAKE_G = 0.88, WAKE_B = 1.0;
// Above the ~0.85 bloom threshold at full strength, so the eyes just catch the moonlight.
const GLINT_R = 0.92, GLINT_G = 1.0, GLINT_B = 0.5;

const LEN_HEAD = 0.62;

interface Gator {
  basker: boolean;
  size: number;
  phase: number;
  root: THREE.Object3D;
  head: THREE.Object3D;
  jaw: THREE.Object3D;
  eyes: THREE.Object3D[];
  joints: THREE.Object3D[];
  shapes: THREE.Object3D[];
  // The loop, in lake-normalized units (the inner ellipse is the unit disc).
  ox: number;
  oz: number;
  s: number;
  b: number;
  phi: number;
  theta0: number;
  omega: number;
  dir: number;
  // Basker spot.
  bx: number;
  bz: number;
  bh: number;
  curl: number;
  prevH: number;
  hasPrev: boolean;
  turn: number;
  diveP: number;
  diveOff: number;
  env: number;
  wakeT: number;
  wakeGap: number;
  wakeNext: number;
}

/** An ellipsoid()'s radius factor at vz (-1 back .. 1 front); floored so a full taper never collapses the normals. */
const taper = (vz: number, f: number, b: number): number => Math.max(0.12, vz >= 0 ? 1 - f * vz : 1 + b * vz);

const _v = new THREE.Vector3();
const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _qDown = new THREE.Quaternion().setFromEuler(new THREE.Euler(Math.PI, 0, 0));
const _pos = new THREE.Vector3();
const _scl = new THREE.Vector3();
const _col = new THREE.Color();

/** A unit sphere stretched to an ellipsoid (long axis Z), optionally tapering toward its front or back. Normals are
 *  the analytic ellipsoid ones so there is no seam crease under the toon ramp. */
function ellipsoid(rx: number, ry: number, rz: number, ws: number, hs: number, tf = 0, tb = 0): THREE.BufferGeometry {
  const g = new THREE.SphereGeometry(1, ws, hs);
  const p = g.getAttribute("position") as THREE.BufferAttribute;
  const n = g.getAttribute("normal") as THREE.BufferAttribute;
  for (let i = 0; i < p.count; i++) {
    const vx = p.getX(i), vy = p.getY(i), vz = p.getZ(i);
    const k = taper(vz, tf, tb);
    p.setXYZ(i, vx * rx * k, vy * ry * k, vz * rz);
    _v.set(vx / (rx * k), vy / (ry * k), vz / rz).normalize();
    n.setXYZ(i, _v.x, _v.y, _v.z);
  }
  return g;
}

/** The top of an ellipsoid() placed at (0, yc, zc), at x and z. */
function surfaceY(x: number, z: number, yc: number, zc: number, rx: number, ry: number, rz: number, tf: number, tb: number): number {
  const vz = (z - zc) / rz;
  if (vz <= -1 || vz >= 1) return yc;
  const k = taper(vz, tf, tb);
  const vx = x / (rx * k);
  const q = 1 - vx * vx - vz * vz;
  return yc + (q > 0 ? Math.sqrt(q) : 0) * ry * k;
}

/** Vertex colors by facing: the back, the flank (the lighter belly line) and the underside. */
function paint(g: THREE.BufferGeometry, top: THREE.Color, side: THREE.Color, under: THREE.Color, hi = 0.15, lo = -0.5): THREE.BufferGeometry {
  const n = g.getAttribute("normal");
  const a = new Float32Array(n.count * 3);
  for (let i = 0; i < n.count; i++) {
    const ny = n.getY(i);
    const c = ny > hi ? top : ny > lo ? side : under;
    a[i * 3] = c.r; a[i * 3 + 1] = c.g; a[i * 3 + 2] = c.b;
  }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

const fill = (g: THREE.BufferGeometry, c: THREE.Color): THREE.BufferGeometry => paint(g, c, c, c);

/** The V wake: two thin strips flaring back from the apex, brightest mid-arm (vertex color, black is invisible under
 *  additive blending). */
function chevron(seg: number): THREE.BufferGeometry {
  const pos: number[] = [], col: number[] = [], idx: number[] = [];
  const w = 0.02;
  for (const s of [-1, 1]) {
    const base = pos.length / 3;
    for (let i = 0; i <= seg; i++) {
      const t = i / seg;
      const a = 0.4 + 0.14 * t;
      const cx = s * Math.sin(a) * t, cz = -Math.cos(a) * t;
      const px = Math.cos(a), pz = s * Math.sin(a);
      pos.push(cx - px * w, 0, cz - pz * w, cx + px * w, 0, cz + pz * w);
      const k = Math.pow(Math.sin(Math.PI * t), 0.8);
      col.push(k, k, k, k, k, k);
      if (i < seg) {
        const v = base + i * 2;
        idx.push(v, v + 1, v + 2, v + 1, v + 3, v + 2);
      }
    }
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("color", new THREE.Float32BufferAttribute(col, 3));
  g.setIndex(idx);
  return g;
}

export function buildGators(kit: WorldKit, o: KgwGatorOptions): KgwPart {
  const tier = o.tier;
  const low = tier === "minimal" || tier === "reduced";
  const fine = tier === "ultra" || tier === "cinematic";
  const hasWakes = tier !== "minimal";
  let n = Math.max(1, Math.min(6, Math.round(o.count) || 1));
  if (tier === "minimal") n = Math.min(n, 2);
  const hasBasker = n >= 3;
  const ws = low ? 10 : fine ? 22 : 16, hs = low ? 7 : fine ? 14 : 10;
  const bws = low ? 6 : 8, bhs = low ? 4 : 6;

  const group = new THREE.Group();
  group.name = "kgw-gators";
  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const meshes: THREE.InstancedMesh[] = [];

  const merge = (parts: THREE.BufferGeometry[]): THREE.BufferGeometry => {
    const g = kit.merge(parts);
    for (const p of parts) p.dispose();
    if (!g) throw new Error("kgw_gators: geometry merge failed");
    geos.push(g);
    return g;
  };

  // A four-sided pyramid, base at y 0, corners on the axes (so a z stretch makes a keel): scutes and teeth.
  const pyr = new THREE.ConeGeometry(1, 1, 4, 1, true).translate(0, 0.5, 0);
  const placed = (x: number, y: number, z: number, sx: number, sy: number, sz: number, down: boolean, c: THREE.Color): THREE.BufferGeometry => {
    _m.compose(_pos.set(x, y, z), down ? _qDown : _q.identity(), _scl.set(sx, sy, sz));
    return fill(pyr.clone().applyMatrix4(_m), c);
  };

  // ---- Body segments (joint-local, each hangs back along -Z from its joint).
  const segGeos: THREE.BufferGeometry[] = [];
  for (let k = 0; k < SEGS; k++) {
    const L = SEG_L[k]!, rx = SEG_W[k]!, ry = SEG_H[k]!, yc = SEG_Y[k]!;
    const zc = -L / 2, rz = L * 0.62;
    const next = k + 1 < SEGS ? SEG_W[k + 1]! : rx * 0.15;
    const tb = Math.min(0.85, Math.max(0, 1 - next / rx) * 0.8);
    const parts = [paint(ellipsoid(rx, ry, rz, ws, hs, 0, tb).translate(0, yc, zc), COL_TOP, COL_SIDE, COL_BELLY)];
    // Dorsal scutes: paired rows on the back, merging into a single crest down the tail.
    let rows: number[], sp: number, h: number;
    if (k <= 2) { rows = low ? [0] : fine ? [-0.12, -0.05, 0.05, 0.12] : [-0.055, 0.055]; sp = low ? 0.14 : fine ? 0.07 : 0.1; h = 0.045; }
    else if (k === 3) { rows = low ? [0] : [-0.035, 0.035]; sp = low ? 0.14 : fine ? 0.07 : 0.1; h = 0.055; }
    else { rows = [0]; sp = low ? 0.14 : fine ? 0.07 : 0.1; h = k === 4 ? 0.05 : 0.035; }
    const cnt = Math.max(1, Math.round((L - 0.06) / sp));
    for (const x of rows) {
      const outer = Math.abs(x) > 0.1;
      for (let i = 0; i < cnt; i++) {
        const z = -0.03 - ((i + 0.5) * (L - 0.06)) / cnt;
        const y = surfaceY(x, z, yc, zc, rx, ry, rz, 0, tb) - 0.01;
        parts.push(placed(x, y, z, outer ? 0.016 : fine ? 0.02 : 0.025, outer ? h * 0.65 : h, (L / cnt) * 0.42, false, COL_SCUTE));
      }
    }
    // Splayed legs under the shoulders and hips (underwater while wading, tucked on the bank while basking).
    if (k === 0 || k === 2) {
      const hind = k === 2;
      for (const s of [-1, 1]) {
        const limb = hind ? ellipsoid(0.065, 0.05, 0.15, bws + 2, bhs) : ellipsoid(0.05, 0.04, 0.13, bws + 2, bhs);
        limb.rotateY(hind ? -s * 1.0 : s * 1.0).translate(s * (hind ? 0.22 : 0.2), yc - (hind ? 0.05 : 0.06), hind ? -0.3 : -0.2);
        parts.push(paint(limb, COL_SIDE, COL_SIDE, COL_BELLY));
        const foot = hind ? ellipsoid(0.07, 0.022, 0.09, bws, bhs) : ellipsoid(0.06, 0.02, 0.07, bws, bhs);
        foot.translate(s * (hind ? 0.34 : 0.3), yc - (hind ? 0.11 : 0.1), hind ? -0.42 : -0.12);
        parts.push(paint(foot, COL_SIDE, COL_SIDE, COL_BELLY));
      }
    }
    segGeos.push(merge(parts));
  }

  // ---- Head (upper jaw), from the neck joint forward.
  const headParts: THREE.BufferGeometry[] = [
    paint(ellipsoid(0.15, 0.08, 0.17, ws, hs, 0.1, 0.15).translate(0, -0.04, 0.1), COL_TOP, COL_SIDE, COL_PALATE),
    paint(ellipsoid(0.11, 0.055, 0.3, ws, hs, 0.35, 0).translate(0, -0.055, 0.36), COL_TOP, COL_SIDE, COL_PALATE),
    paint(ellipsoid(0.07, 0.04, 0.07, bws + 2, bhs).translate(0, -0.04, 0.6), COL_TOP, COL_SIDE, COL_PALATE),
  ];
  for (const s of [-1, 1]) {
    headParts.push(fill(ellipsoid(0.024, 0.02, 0.026, bws, bhs).translate(s * 0.026, -0.006, 0.625), COL_DARK));
    headParts.push(paint(ellipsoid(0.048, 0.05, 0.065, bws + 2, bhs).translate(s * 0.078, 0.015, 0.1), COL_TOP, COL_SIDE, COL_SIDE));
    headParts.push(fill(ellipsoid(0.022, 0.022, 0.022, bws, bhs).translate(s * 0.09, 0.035, 0.125), COL_DARK));
  }
  if (fine) {
    for (const s of [-1, 1]) {
      for (let i = 0; i < 9; i++) {
        const z = 0.2 + i * 0.05, vz = (z - 0.36) / 0.3, k = taper(vz, 0.35, 0);
        const x = 0.11 * k * Math.sqrt(Math.max(0, 1 - vz * vz)) * 0.88;
        headParts.push(placed(s * x, -0.055 - 0.055 * k * 0.55, z, 0.011, 0.032, 0.011, true, COL_TOOTH));
      }
    }
  }
  const headGeo = merge(headParts);

  // ---- Lower jaw, hinged under the back of the skull.
  const jawParts: THREE.BufferGeometry[] = [paint(ellipsoid(0.12, 0.04, 0.32, ws, hs, 0.35, 0).translate(0, -0.01, 0.3), COL_MOUTH, COL_SIDE, COL_BELLY, 0.4)];
  if (fine) {
    for (const s of [-1, 1]) {
      for (let i = 0; i < 8; i++) {
        const z = 0.12 + i * 0.05, vz = (z - 0.3) / 0.32, k = taper(vz, 0.35, 0);
        const x = 0.12 * k * Math.sqrt(Math.max(0, 1 - vz * vz)) * 0.82;
        jawParts.push(placed(s * x, -0.01 + 0.04 * k * 0.5, z, 0.01, 0.028, 0.01, false, COL_TOOTH));
      }
    }
  }
  const jawGeo = merge(jawParts);
  pyr.dispose();

  // ---- Instanced meshes: one per part kind, each with an ink hull sharing its instance matrices.
  const bodyMat = kit.toon({ color: 0xffffff }, false);
  bodyMat.vertexColors = true;
  mats.push(bodyMat);
  const inked = (geo: THREE.BufferGeometry, count: number, ink: number): THREE.InstancedMesh => {
    const m = new THREE.InstancedMesh(geo, bodyMat, count);
    m.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
    m.frustumCulled = false;
    const hull = new THREE.InstancedMesh(geo, kit.ink(ink), count);
    hull.instanceMatrix = m.instanceMatrix;
    hull.frustumCulled = false;
    hull.name = "ink";
    group.add(m, hull);
    meshes.push(m, hull);
    return m;
  };
  const headMesh = inked(headGeo, n, 0.012);
  const jawMesh = inked(jawGeo, n, 0.012);
  const segMeshes = segGeos.map((g, k) => inked(g, n, k < 3 ? 0.016 : 0.013));

  const glintGeo = new THREE.SphereGeometry(0.014, bws, bhs);
  geos.push(glintGeo);
  const glintMat = new THREE.MeshBasicMaterial({ color: 0xffffff, toneMapped: false });
  mats.push(glintMat);
  const glintMesh = new THREE.InstancedMesh(glintGeo, glintMat, n * 2);
  glintMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
  glintMesh.frustumCulled = false;
  for (let i = 0; i < n * 2; i++) glintMesh.setColorAt(i, _col.setRGB(GLINT_R, GLINT_G, GLINT_B));
  group.add(glintMesh);
  meshes.push(glintMesh);

  let wakeMesh: THREE.InstancedMesh | null = null;
  const wakeN = n * WAKE_SLOTS;
  const wX = new Float32Array(wakeN), wZ = new Float32Array(wakeN), wH = new Float32Array(wakeN), wAge = new Float32Array(wakeN).fill(-1);
  if (hasWakes) {
    const wakeGeo = chevron(fine ? 12 : 8);
    geos.push(wakeGeo);
    const wakeMat = new THREE.MeshBasicMaterial({
      vertexColors: true, transparent: true, blending: THREE.AdditiveBlending, depthWrite: false, side: THREE.DoubleSide, toneMapped: false,
    });
    mats.push(wakeMat);
    wakeMesh = new THREE.InstancedMesh(wakeGeo, wakeMat, wakeN);
    wakeMesh.instanceMatrix.setUsage(THREE.DynamicDrawUsage);
    wakeMesh.frustumCulled = false;
    wakeMesh.renderOrder = 2;
    _m.makeScale(0, 0, 0);
    for (let i = 0; i < wakeN; i++) { wakeMesh.setMatrixAt(i, _m); wakeMesh.setColorAt(i, _col.setRGB(0, 0, 0)); }
    group.add(wakeMesh);
    meshes.push(wakeMesh);
  }

  // ---- The gators: a chain of plain Object3Ds each (never rendered), read back into the instances every frame.
  const lake = o.lake;
  const ix = Math.max(0.6, lake.rx - 2.3), iz = Math.max(0.6, lake.rz - 2.3);
  const rnd = kit.random((o.seed ^ 0x6a7e57) >>> 0);
  const waders = hasBasker ? n - 1 : n;
  const off = waders > 1 ? 0.55 : 0;
  const loop = waders > 1 ? Math.min(0.92 - off, off * Math.sin(Math.PI / waders) * 0.95) : 0.75;
  const gators: Gator[] = [];
  for (let i = 0; i < n; i++) {
    const basker = hasBasker && i === n - 1;
    const root = new THREE.Object3D();
    root.rotation.order = "YXZ";
    const head = new THREE.Object3D();
    const jaw = new THREE.Object3D();
    jaw.position.set(0, -0.08, 0.02);
    head.add(jaw);
    const eyes: THREE.Object3D[] = [];
    for (const s of [-1, 1]) {
      const e = new THREE.Object3D();
      e.position.set(s * 0.094, 0.042, 0.135);
      head.add(e);
      eyes.push(e);
    }
    root.add(head);
    const joints: THREE.Object3D[] = [], shapes: THREE.Object3D[] = [];
    let parent: THREE.Object3D = root;
    for (let k = 0; k < SEGS; k++) {
      const j = new THREE.Object3D();
      if (k > 0) j.position.z = -SEG_L[k - 1]!;
      const sh = new THREE.Object3D();
      j.add(sh);
      parent.add(j);
      joints.push(j);
      shapes.push(sh);
      parent = j;
    }
    const size = basker ? 1.12 : 0.88 + rnd() * 0.17;
    root.scale.setScalar(size);
    // Sectors start beside the far shore so no loop crowds the basker.
    const sector = Math.PI / 2 + (2 * Math.PI * (i + 0.5)) / Math.max(1, waders) + (rnd() - 0.5) * 0.5;
    const side = rnd() < 0.5 ? -1 : 1;
    const bh = Math.PI + side * 0.45;
    const g: Gator = {
      basker, size, phase: rnd() * 100, root, head, jaw, eyes, joints, shapes,
      ox: off * Math.cos(sector), oz: off * Math.sin(sector), s: loop, b: 0.18 + rnd() * 0.1, phi: rnd() * Math.PI * 2,
      theta0: rnd() * Math.PI * 2, omega: 0, dir: rnd() < 0.5 ? -1 : 1,
      bx: lake.cx + Math.sin(bh) * 0.9, bz: lake.cz + lake.rz + Math.cos(bh) * 0.9, bh, curl: side,
      prevH: 0, hasPrev: false, turn: 0,
      diveP: 22 + rnd() * 14, diveOff: rnd() * 30, env: 0,
      wakeT: rnd(), wakeGap: 0.85 + rnd() * 0.3, wakeNext: 0,
    };
    // A slow drift: 0.12 to 0.2 units a second along a loop of mean radius s times the inner ellipse.
    g.omega = (0.12 + rnd() * 0.08) / Math.max(0.3, g.s * (ix + iz) * 0.5);
    gators.push(g);
  }

  let clock = 0;
  let stillPosed = false;

  const poseWader = (g: Gator, step: number, motion: boolean): void => {
    const th = g.theta0 + g.dir * g.omega * clock;
    const c1 = Math.cos(th), s1 = Math.sin(th), c2 = Math.cos(2 * th + g.phi), s2 = Math.sin(2 * th + g.phi);
    // An epicycle: smooth and cusp free for b < 0.5, inside radius s.
    const r = g.s / (1 + g.b), w = g.dir * g.omega * r;
    const x = lake.cx + (g.ox + r * (c1 + g.b * c2)) * ix;
    const z = lake.cz + (g.oz + r * (s1 + g.b * s2)) * iz;
    const dx = w * (-s1 - 2 * g.b * s2) * ix, dz = w * (c1 + 2 * g.b * c2) * iz;
    const h = Math.atan2(dx, dz);
    const speed = Math.max(0.05, Math.hypot(dx, dz));
    if (step > 0) {
      if (g.hasPrev) {
        let dh = h - g.prevH;
        if (dh > Math.PI) dh -= Math.PI * 2; else if (dh < -Math.PI) dh += Math.PI * 2;
        g.turn += (dh / step - g.turn) * Math.min(1, step * 1.5);
      }
      g.prevH = h;
      g.hasPrev = true;
    }
    // Submerge and resurface: down over 1.5 s, under for 3.5 s, up over 2 s.
    let env = 0;
    if (motion) {
      const u = (clock + g.diveOff) % g.diveP;
      env = u < 1.5 ? kit.ease.inOut(u / 1.5) : u < 5 ? 1 : u < 7 ? 1 - kit.ease.inOut((u - 5) / 2) : 0;
    }
    g.env = env;
    const t = clock + g.phase;
    g.root.position.set(x, o.waterY + 0.012 * Math.sin(t * 0.9) - 0.24 * env, z);
    g.root.rotation.set(0.015 * Math.sin(t * 0.7) + 0.05 * env * (1 - env), h, 0);
    const sw = t * 1.3;
    g.head.rotation.set(0, 0.03 * Math.sin(sw + 0.9), 0);
    g.jaw.rotation.x = 0.02;
    // The tail tip lifts through the surface now and then.
    const lift = Math.min(1, Math.max(0, (kit.noise1(t * 0.11 + 5.7) - 0.2) / 0.5));
    for (let k = 0; k < SEGS; k++) {
      // Each segment lies along where the path was, so the body follows the curve; the sway rides on top.
      const arc = k === 0 ? SEG_L[0]! / 2 : (SEG_L[k - 1]! + SEG_L[k]!) / 2;
      let yaw = (-g.turn * arc) / speed;
      yaw = yaw > 0.3 ? 0.3 : yaw < -0.3 ? -0.3 : yaw;
      yaw += SWAY[k]! * Math.sin(sw - k * 0.85);
      const pitch = k === 4 ? 0.22 * lift : k === 5 ? 0.3 * lift : 0;
      g.joints[k]!.rotation.set(pitch, yaw, 0);
      g.shapes[k]!.scale.set(1, 1, 1);
    }
  };

  const poseBasker = (g: Gator): void => {
    const t = clock + g.phase;
    const br = Math.sin(t * 1.2);
    g.env = 0;
    // Hauled out up the bank: nose over the water, tail up the slope.
    g.root.position.set(g.bx, o.waterY + 0.14, g.bz);
    g.root.rotation.set(0.06, g.bh, 0);
    const nz = kit.noise1(t * 0.09 + 13.1);
    const a = Math.abs(nz);
    const turn = (nz < 0 ? -1 : 1) * kit.ease.inOut(Math.min(1, Math.max(0, (a - 0.25) / 0.4))) * 0.45;
    g.head.rotation.set(-0.12, turn, 0);
    g.jaw.rotation.x = 0.26 + 0.03 * br;
    for (let k = 0; k < SEGS; k++) {
      g.joints[k]!.rotation.set(0, (k === 0 ? -turn * 0.3 : 0) + CURL[k]! * g.curl, 0);
      const bk = k === 1 ? 1 : k === 2 ? 0.8 : 0;
      g.shapes[k]!.scale.set(1 + 0.03 * br * bk, 1 + 0.05 * br * bk, 1);
    }
  };

  const update = (_t: number, dt: number, motion: boolean): void => {
    if (!motion && stillPosed) return;
    const step = motion ? Math.min(Math.max(dt, 0), 0.1) : 0;
    clock += step;
    for (let i = 0; i < n; i++) {
      const g = gators[i]!;
      if (g.basker) poseBasker(g); else poseWader(g, step, motion);
      g.root.updateMatrixWorld(true);
      headMesh.setMatrixAt(i, g.head.matrixWorld);
      jawMesh.setMatrixAt(i, g.jaw.matrixWorld);
      for (let k = 0; k < SEGS; k++) segMeshes[k]!.setMatrixAt(i, g.shapes[k]!.matrixWorld);
      for (let e = 0; e < 2; e++) {
        glintMesh.setMatrixAt(i * 2 + e, g.eyes[e]!.matrixWorld);
        const tw = (0.86 + 0.14 * kit.noise1(clock * 0.6 + g.phase * 3 + e * 7)) * (1 - g.env);
        glintMesh.setColorAt(i * 2 + e, _col.setRGB(GLINT_R * tw, GLINT_G * tw, GLINT_B * tw));
      }
      if (wakeMesh && motion && !g.basker) {
        g.wakeT += step;
        if (g.wakeT >= g.wakeGap && g.env < 0.15) {
          g.wakeT = 0;
          const slot = i * WAKE_SLOTS + g.wakeNext;
          g.wakeNext = (g.wakeNext + 1) % WAKE_SLOTS;
          const h = g.root.rotation.y, reach = LEN_HEAD * g.size;
          wX[slot] = g.root.position.x + Math.sin(h) * reach;
          wZ[slot] = g.root.position.z + Math.cos(h) * reach;
          wH[slot] = h;
          wAge[slot] = 0;
        }
      }
    }
    headMesh.instanceMatrix.needsUpdate = true;
    jawMesh.instanceMatrix.needsUpdate = true;
    for (let k = 0; k < SEGS; k++) segMeshes[k]!.instanceMatrix.needsUpdate = true;
    glintMesh.instanceMatrix.needsUpdate = true;
    glintMesh.instanceColor!.needsUpdate = true;

    if (wakeMesh) {
      wakeMesh.visible = motion;
      if (motion) {
        for (let i = 0; i < wakeN; i++) {
          let age = wAge[i]!;
          if (age < 0) continue;
          age += step;
          if (age >= WAKE_LIFE) {
            wAge[i] = -1;
            _m.makeScale(0, 0, 0);
            wakeMesh.setMatrixAt(i, _m);
            wakeMesh.setColorAt(i, _col.setRGB(0, 0, 0));
            continue;
          }
          wAge[i] = age;
          const s = 0.45 + 0.5 * age;
          const f = Math.min(1, age / 0.35) * Math.pow(1 - age / WAKE_LIFE, 1.6) * 0.3;
          _m.makeRotationY(wH[i]!).scale(_v.set(s, 1, s)).setPosition(wX[i]!, o.waterY + 0.012, wZ[i]!);
          wakeMesh.setMatrixAt(i, _m);
          wakeMesh.setColorAt(i, _col.setRGB(WAKE_R * f, WAKE_G * f, WAKE_B * f));
        }
        wakeMesh.instanceMatrix.needsUpdate = true;
        wakeMesh.instanceColor!.needsUpdate = true;
      }
    }
    stillPosed = !motion;
  };

  // Pose once so the first frame is right even before the scene ticks.
  update(0, 0, false);
  stillPosed = false;

  return {
    group,
    update,
    dispose(): void {
      for (const m of meshes) { group.remove(m); m.dispose(); }
      for (const g of geos) g.dispose();
      // The ink materials are the kit's shared cache; only our own are freed.
      for (const m of mats) m.dispose();
      meshes.length = geos.length = mats.length = 0;
    },
  };
}
