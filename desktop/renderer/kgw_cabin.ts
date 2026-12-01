// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_cabin.ts - P-WORLDS.KG1 (ADR-0705): the agent's cabin in the Knowledge World, a Florida
// cracker cabin on piers or an Ozarks log cabin on a stone footing. Both styles share one floor plan, so the
// placement surfaces, the colliders, the door and the porch line up whatever the style; only the shell, the hearth
// and the porch dressing differ. Static parts are vertex-colored and merged per (parent, material), so the cabin is
// a few dozen draw calls; the cut-away parts (roof, front wall, porch roof) are their own groups, so setCutaway is a
// visibility flip.

import * as THREE from "three";
import type { KgwBox, KgwCabin, KgwCabinOptions, KgwSurfaceKind } from "./kgw_parts.ts";
import type { WorldKit } from "./viz_world_api.ts";

/** The interior floor height above the ground (the piers or the stone footing). */
export const CABIN_FLOOR_Y = 0.55;

const F = CABIN_FLOOR_Y;
const HX = 3.5; // outer wall faces
const HZ = 2.7;
const IX = 3.3; // inner wall faces (walls 0.2 thick)
const IZ = 2.5;
const WT = F + 2.6; // wall top
const RY = WT + 2.0; // ridge, on the roof's underside line
const ROOF_A = Math.atan2(RY - WT, HZ);
const ROOF_TH = 0.1;
const ROOF_L = (HZ + 0.35) / Math.cos(ROOF_A); // slant length out to the 0.35 eave
const ROOF_HX = HX + 0.35;
const ROOF_TOP = RY + ROOF_TH / Math.cos(ROOF_A); // the roof skin's top line at the ridge
const POST_Z = 4.42;
const PR_K = 0.19; // porch roof pitch (rise per run)
const PR_Y0 = 2.88; // porch roof skin top at the front wall, tucked under the main eave
const PR_A = Math.atan(PR_K);
const PR_L = (4.7 - HZ) / Math.cos(PR_A);
const PR_TH = 0.08;
const PR_HX = 3.62;
const POST_TOP = PR_Y0 - (POST_Z - HZ) * PR_K - PR_TH / Math.cos(PR_A) - 0.14;
const DOOR_W = 1.0;
const DOOR_H = 2.0;
const WIN_W = 1.0;
const WIN_Y0 = F + 0.85;
const WIN_Y1 = F + 1.95;
const SILL_Y = F + 0.87;
const LOG_R = 0.14;
const INK = 0.014;
const CHEST_X = 0.55;
const CHEST_Z = -2.025;
const CHEST_OPEN = (100 * Math.PI) / 180;
const FIRE_X = -1.3;
const FIRE_I = 5;
const LAMP_I = 1.3;
const TABLE_X = 2.2;
const TABLE_Z = 1.3;
const TABLE_Y = F + 0.52;
const ROCKER_X = -2.2;
const ROCKER_Z = -0.6;
const ROCKER_YAW = Math.atan2(0.9, -1.0); // faces the fire
const PX = 1, NX = 2, PZ = 4, NZ = 8; // stone faces

interface Palette {
  wall: number; batten: number; trim: number; lining: number; floor: number;
  wood: number; woodDark: number; woodLight: number; porch: number; door: number;
  roof: number; roofDark: number; curtain: number; curtainDark: number; cabinet: number;
  seat: number; cushion: number; plank: [number, number, number]; quilt: string[]; rug: string[];
}

const FLORIDA: Palette = {
  wall: 0xb9c6a6, batten: 0xc8d3b6, trim: 0xece7d8, lining: 0xc99a68, floor: 0xa8713f,
  wood: 0x8a5a34, woodDark: 0x5e3b22, woodLight: 0xb98a58, porch: 0x8e918a, door: 0x6c9ea6,
  roof: 0xb3c2cf, roofDark: 0x9aabb9, curtain: 0x8fb1cf, curtainDark: 0x7396b6, cabinet: 0xd8d2b4,
  seat: 0xc9a66b, cushion: 0xc0584a, plank: [30, 46, 47],
  quilt: ["#c8553f", "#e9c46a", "#7fa6c9", "#f4ede0", "#8fb07a", "#d98c6a"],
  rug: ["#7f9fb8", "#e7dcc3", "#c46a4a", "#8aa37a", "#d8b260", "#5f7f99"],
};

const OZARKS: Palette = {
  wall: 0x8b5a36, batten: 0xd6c8aa, trim: 0x4f311c, lining: 0x8b5a36, floor: 0x8a5733,
  wood: 0x7d4f2e, woodDark: 0x4f311c, woodLight: 0xa77a4c, porch: 0x7c5333, door: 0x6a4428,
  roof: 0x7a4c33, roofDark: 0x5e3826, curtain: 0xb3473a, curtainDark: 0x963a30, cabinet: 0x8a5c38,
  seat: 0xb08a5a, cushion: 0x3f6e8c, plank: [24, 40, 37],
  quilt: ["#a63a2e", "#d9a441", "#3f6e8c", "#efe6d2", "#6b8a4a", "#7a4a6a"],
  rug: ["#8c3b30", "#d8c7a0", "#4c6a7c", "#a58a4a", "#5f7a45", "#b5623f"],
};

const IRON = 0x2c2c31;
const BRASS = 0xc9a24a;
const STONES = [0x9c958a, 0x857f76, 0xaaa294, 0x7b746c, 0x9b8a72];
const MORTAR = 0x8b8377;
const BOOKS = [0x8c2f2a, 0x2f4f6e, 0x4f6b35, 0x7a5a2a, 0x5a3a5e, 0xb98a3a, 0x2e2e3a, 0xa0522d];
const CHEST_WOOD = 0x8a5230;
const CHEST_CARVE = 0xb07a48;

type Put = (g: THREE.BufferGeometry, c: THREE.ColorRepresentation) => void;
interface Hole { u0: number; u1: number; y0: number; y1: number }
interface Wall { m: THREE.Matrix4; parent: THREE.Object3D; yaw: number; side: boolean; front: boolean; holes: Hole[]; put: Put; glow: Put }
interface Bucket { parent: THREE.Object3D; mat: THREE.Material; ink: number; geos: THREE.BufferGeometry[] }

// Build-time scratch (never touched by update()).
const _m = new THREE.Matrix4();
const _q = new THREE.Quaternion();
const _e = new THREE.Euler();
const _p = new THREE.Vector3();
const _s = new THREE.Vector3(1, 1, 1);
const _c = new THREE.Color();

function at<G extends THREE.BufferGeometry>(g: G, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): G {
  _e.set(rx, ry, rz);
  _q.setFromEuler(_e);
  _p.set(x, y, z);
  _m.compose(_p, _q, _s);
  g.applyMatrix4(_m);
  return g;
}

function xform(x: number, y: number, z: number, yaw = 0): THREE.Matrix4 {
  return new THREE.Matrix4().compose(new THREE.Vector3(x, y, z), new THREE.Quaternion().setFromAxisAngle(new THREE.Vector3(0, 1, 0), yaw), new THREE.Vector3(1, 1, 1));
}

function paint(g: THREE.BufferGeometry, c: THREE.ColorRepresentation): THREE.BufferGeometry {
  _c.set(c);
  const n = g.getAttribute("position").count;
  const a = new Float32Array(n * 3);
  for (let i = 0; i < n; i++) { a[i * 3] = _c.r; a[i * 3 + 1] = _c.g; a[i * 3 + 2] = _c.b; }
  g.setAttribute("color", new THREE.BufferAttribute(a, 3));
  return g;
}

function shade(hex: number, rnd: () => number, amt: number): THREE.Color {
  return new THREE.Color(hex).offsetHSL(0, 0, (rnd() - 0.5) * amt);
}

function hdr(r: number, g: number, b: number): THREE.Color {
  return new THREE.Color().setRGB(r, g, b);
}

/** An AABB around a w x d footprint centered at x/z and turned by yaw. */
function footprint(x: number, z: number, yaw: number, hx: number, hz: number): KgwBox {
  const c = Math.abs(Math.cos(yaw)), s = Math.abs(Math.sin(yaw));
  const ex = c * hx + s * hz, ez = s * hx + c * hz;
  return { minX: x - ex, maxX: x + ex, minZ: z - ez, maxZ: z + ez };
}

function plankTexture(kit: WorldKit, seed: number, hue: number, sat: number, light: number): THREE.CanvasTexture {
  return kit.canvasTexture(1024, 768, (ctx) => {
    const r = kit.random(seed);
    const rows = 24, rh = 768 / rows; // ~0.21 wide boards across the 5.0 deep room
    for (let i = 0; i < rows; i++) {
      let x = -r() * 240;
      while (x < 1024) {
        const len = 150 + r() * 280;
        const l = light + (r() - 0.5) * 10, h = hue + (r() - 0.5) * 8;
        ctx.fillStyle = `hsl(${h.toFixed(1)}, ${sat}%, ${l.toFixed(1)}%)`;
        ctx.fillRect(x, i * rh, len, rh);
        ctx.strokeStyle = `hsla(${h.toFixed(1)}, ${sat}%, ${(l - 14).toFixed(1)}%, 0.35)`;
        ctx.lineWidth = 1;
        for (let k = 0; k < 3; k++) {
          const y = i * rh + 4 + r() * (rh - 8);
          ctx.beginPath();
          ctx.moveTo(x, y);
          ctx.bezierCurveTo(x + len * 0.3, y + (r() - 0.5) * 6, x + len * 0.7, y + (r() - 0.5) * 6, x + len, y);
          ctx.stroke();
        }
        ctx.fillStyle = "rgba(40,22,10,0.55)";
        ctx.fillRect(x, i * rh, 2, rh);
        ctx.fillStyle = "rgba(25,15,8,0.7)";
        ctx.fillRect(x + 8, i * rh + rh * 0.25, 3, 3);
        ctx.fillRect(x + 8, i * rh + rh * 0.7, 3, 3);
        x += len;
      }
      ctx.fillStyle = "rgba(35,20,10,0.6)";
      ctx.fillRect(0, i * rh, 1024, 2);
    }
  });
}

function quiltTexture(kit: WorldKit, seed: number, pal: readonly string[]): THREE.CanvasTexture {
  return kit.canvasTexture(256, 256, (ctx) => {
    const r = kit.random(seed);
    const n = 6, s = 256 / n;
    const pick = (): string => pal[Math.floor(r() * pal.length)] ?? "#c8553f";
    for (let i = 0; i < n; i++) {
      for (let j = 0; j < n; j++) {
        const x = i * s, y = j * s;
        ctx.fillStyle = pick();
        ctx.fillRect(x, y, s, s);
        const kind = r();
        ctx.fillStyle = pick();
        if (kind < 0.4) { // half-square triangle
          ctx.beginPath();
          ctx.moveTo(x, y);
          ctx.lineTo(x + s, y);
          ctx.lineTo(x, y + s);
          ctx.closePath();
          ctx.fill();
        } else if (kind < 0.65) { // nine-patch center
          ctx.fillRect(x + s / 3, y + s / 3, s / 3, s / 3);
        } else { // calico dots
          ctx.globalAlpha = 0.5;
          for (let k = 0; k < 9; k++) ctx.fillRect(x + 3 + r() * (s - 6), y + 3 + r() * (s - 6), 2, 2);
          ctx.globalAlpha = 1;
        }
      }
    }
    ctx.strokeStyle = "rgba(250,244,230,0.85)";
    ctx.lineWidth = 1.2;
    ctx.setLineDash([3, 3]);
    for (let i = 0; i <= n; i++) {
      ctx.beginPath(); ctx.moveTo(i * s + 1, 0); ctx.lineTo(i * s + 1, 256); ctx.stroke();
      ctx.beginPath(); ctx.moveTo(0, i * s + 1); ctx.lineTo(256, i * s + 1); ctx.stroke();
    }
  });
}

/** A braided rag rug: concentric rings with chevron ticks, drawn on a circle (the mesh scales it to an oval). */
function rugTexture(kit: WorldKit, pal: readonly string[]): THREE.CanvasTexture {
  return kit.canvasTexture(512, 512, (ctx) => {
    const ring = 22;
    for (let k = 0, rad = 256; rad > 6; k++, rad -= ring) {
      ctx.fillStyle = pal[k % pal.length] ?? "#8c3b30";
      ctx.beginPath();
      ctx.arc(256, 256, rad, 0, Math.PI * 2);
      ctx.fill();
      const mid = rad - ring / 2;
      if (mid < 6) continue;
      const steps = Math.max(10, Math.floor((2 * Math.PI * mid) / 9));
      ctx.strokeStyle = "rgba(0,0,0,0.22)";
      ctx.lineWidth = 2;
      for (let s = 0; s < steps; s++) {
        const a = (s / steps) * Math.PI * 2, d = (s % 2 ? 1 : -1) * (6 / mid);
        ctx.beginPath();
        ctx.moveTo(256 + Math.cos(a) * (mid - ring * 0.38), 256 + Math.sin(a) * (mid - ring * 0.38));
        ctx.lineTo(256 + Math.cos(a + d) * (mid + ring * 0.38), 256 + Math.sin(a + d) * (mid + ring * 0.38));
        ctx.stroke();
      }
      ctx.strokeStyle = "rgba(30,15,10,0.35)";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(256, 256, rad - 0.5, 0, Math.PI * 2);
      ctx.stroke();
    }
  });
}

function starShape(ro: number, ri: number, n: number): THREE.Shape {
  const s = new THREE.Shape();
  for (let i = 0; i < n * 2; i++) {
    const r = i % 2 ? ri : ro, a = Math.PI / 2 + (i * Math.PI) / n;
    if (i === 0) s.moveTo(Math.cos(a) * r, Math.sin(a) * r);
    else s.lineTo(Math.cos(a) * r, Math.sin(a) * r);
  }
  s.closePath();
  return s;
}

export function buildCabin(kit: WorldKit, o: KgwCabinOptions): KgwCabin {
  const florida = o.style === "florida";
  const P = florida ? FLORIDA : OZARKS;
  const tier = o.tier;
  const minimal = tier === "minimal";
  const lo = minimal || tier === "reduced";
  const hi = tier === "ultra" || tier === "cinematic";
  const SEG = lo ? 6 : hi ? 14 : 10;
  const RSEG = lo ? 1 : 2;
  const NIN = florida ? 0 : -0.04; // wall-local depth of the inner and outer skins (logs bulge past the plan)
  const NOUT = florida ? 0.225 : 0.27;
  const rnd = kit.random(florida ? 0x0f10a1 : 0x02a4c5);

  const geos: THREE.BufferGeometry[] = [];
  const mats: THREE.Material[] = [];
  const texs: THREE.Texture[] = [];
  const buckets: Bucket[] = [];

  const toon = (p: Parameters<WorldKit["toon"]>[0]): THREE.MeshToonMaterial => { const m = kit.toon(p, false); mats.push(m); return m; };
  const basic = (p: THREE.MeshBasicMaterialParameters): THREE.MeshBasicMaterial => { const m = new THREE.MeshBasicMaterial({ toneMapped: false, ...p }); mats.push(m); return m; };

  const vcMat = toon({ color: 0xffffff });
  vcMat.vertexColors = true;
  const tinMat = florida ? toon({ color: P.roof, emissive: 0x1b2633, emissiveIntensity: 0.6 }) : null;
  const windowMat = basic({ color: hdr(1.3, 0.86, 0.45) });
  const bulbMat = basic({ color: hdr(1.7, 1.2, 0.62) });
  const fireMat = basic({ color: 0xffffff, vertexColors: true });
  const glassMat = basic({ color: 0xfff2d6, transparent: true, opacity: 0.28, depthWrite: false });
  const screenMat = basic({ color: 0x1c2428, transparent: true, opacity: 0.42, depthWrite: false, side: THREE.DoubleSide });
  const GLOW_DARK = new THREE.Color(0x1a1008);
  const GLOW_HOT = hdr(2.2, 1.5, 0.55);
  const chestGlowMat = basic({ color: GLOW_DARK });
  const surfMat = new THREE.MeshBasicMaterial({ visible: false });
  mats.push(surfMat);

  let floorMat: THREE.MeshToonMaterial | null = null;
  let quiltMat: THREE.MeshToonMaterial;
  if (minimal) {
    quiltMat = toon({ color: florida ? 0xc0604a : 0xa63a2e });
  } else {
    const pt = plankTexture(kit, florida ? 11 : 12, P.plank[0], P.plank[1], P.plank[2]);
    const qt = quiltTexture(kit, florida ? 21 : 22, P.quilt);
    texs.push(pt, qt);
    floorMat = toon({ color: 0xffffff, map: pt });
    quiltMat = toon({ color: 0xffffff, map: qt });
  }
  const rt = rugTexture(kit, P.rug);
  texs.push(rt);
  const rugMat = toon({ color: 0xffffff, map: rt });

  const FLAME_OUT = hdr(2.2, 0.75, 0.18);
  const FLAME_CORE = hdr(2.6, 1.8, 0.6);
  const EMBER = hdr(1.1, 0.3, 0.06);

  // ── groups ─────────────────────────────────────────────────────────────────
  const group = new THREE.Group();
  group.name = "kgw-cabin";
  const front = new THREE.Group();
  front.name = "kgw-cabin-front-wall";
  const roof = new THREE.Group();
  roof.name = "kgw-cabin-roof";
  const porchRoof = new THREE.Group();
  porchRoof.name = "kgw-cabin-porch-roof";
  group.add(front, roof, porchRoof);

  // ── batching ───────────────────────────────────────────────────────────────
  function bucket(parent: THREE.Object3D, mat: THREE.Material, ink: number): Bucket {
    let b = buckets.find((k) => k.parent === parent && k.mat === mat);
    if (!b) { b = { parent, mat, ink, geos: [] }; buckets.push(b); }
    return b;
  }
  /** Every part is painted (white when its material ignores vertex colors) so each bucket merges cleanly. */
  function putter(parent: THREE.Object3D, mat: THREE.Material, ink: number, xf?: THREE.Matrix4): Put {
    const b = bucket(parent, mat, ink);
    return (g, c) => { if (xf) g.applyMatrix4(xf); b.geos.push(paint(g, c)); };
  }
  function flush(): void {
    for (const b of buckets) {
      if (!b.geos.length) continue;
      const g = kit.merge(b.geos);
      for (const s of b.geos) s.dispose();
      b.geos.length = 0;
      if (!g) continue;
      geos.push(g);
      const mesh = new THREE.Mesh(g, b.mat);
      mesh.matrixAutoUpdate = false; // positions are baked into the merged geometry
      b.parent.add(mesh);
      if (b.ink > 0) kit.outline(mesh, b.ink);
    }
  }

  const box = (w: number, h: number, d: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): THREE.BufferGeometry =>
    at(new THREE.BoxGeometry(w, h, d), x, y, z, rx, ry, rz);
  const rbox = (w: number, h: number, d: number, r: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): THREE.BufferGeometry =>
    at(kit.roundedBox(w, h, d, RSEG, Math.max(0.001, Math.min(r, Math.min(w, h, d) / 2 - 0.002))), x, y, z, rx, ry, rz);
  const cyl = (rt: number, rb: number, h: number, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0, seg = SEG): THREE.BufferGeometry =>
    at(new THREE.CylinderGeometry(rt, rb, h, seg), x, y, z, rx, ry, rz);
  const sph = (r: number, x: number, y: number, z: number, sy = 1): THREE.BufferGeometry => {
    const g = new THREE.SphereGeometry(r, SEG, Math.max(4, Math.round(SEG * 0.7)));
    if (sy !== 1) g.scale(1, sy, 1);
    return at(g, x, y, z);
  };
  const cone = (r: number, h: number, x: number, y: number, z: number, seg = SEG): THREE.BufferGeometry =>
    at(new THREE.ConeGeometry(r, h, seg), x, y, z);

  const put = putter(group, vcMat, INK);
  const fput = putter(front, vcMat, INK);
  const rput = putter(roof, vcMat, INK);
  const pput = putter(porchRoof, vcMat, INK);

  // ── surfaces ───────────────────────────────────────────────────────────────
  const surfaces: THREE.Mesh[] = [];
  function surface(kind: KgwSurfaceKind, w: number, d: number, parent: THREE.Object3D, x: number, y: number, z: number, yaw = 0, cut = false): void {
    const g = new THREE.PlaneGeometry(w, d);
    g.rotateX(-Math.PI / 2);
    geos.push(g);
    const m = new THREE.Mesh(g, surfMat);
    m.name = `kgw-surface-${kind}`;
    m.position.set(x, y, z);
    m.rotation.y = yaw;
    m.userData.kgwSurface = kind;
    // Hidden with the front wall by setCutaway: the scene may want to hide what rests on it too.
    if (cut) m.userData.kgwCutaway = true;
    parent.add(m);
    surfaces.push(m);
  }

  // ── stone ──────────────────────────────────────────────────────────────────
  /** A mortar core with fieldstones on the listed faces (PX | NX | PZ | NZ). */
  function stoneBox(p: Put, x0: number, x1: number, y0: number, y1: number, z0: number, z1: number, faces: number): void {
    p(box(x1 - x0, y1 - y0, z1 - z0, (x0 + x1) / 2, (y0 + y1) / 2, (z0 + z1) / 2), MORTAR);
    const rowH = lo ? 0.3 : 0.2, wMin = lo ? 0.36 : 0.18, wVar = lo ? 0.2 : 0.16;
    const face = (alongX: boolean, fixed: number, sign: number, a0: number, a1: number): void => {
      let row = 0;
      for (let y = y0; y < y1 - 0.04; row++) {
        const h = Math.min(rowH * (0.8 + rnd() * 0.4), y1 - y);
        let a = a0;
        let first = true;
        while (a < a1 - 0.03) {
          let w = wMin + rnd() * wVar;
          if (first && row % 2) w *= 0.5; // stagger the joints
          first = false;
          w = Math.min(w, a1 - a);
          const depth = 0.06 + rnd() * 0.03;
          const n = fixed + sign * (0.03 - depth / 2);
          const sw = Math.max(0.03, w - 0.025), sh = Math.max(0.03, h - 0.025);
          const c = shade(STONES[Math.floor(rnd() * STONES.length)] ?? MORTAR, rnd, 0.08);
          const cx = a + w / 2, cy = y + h / 2;
          // Hundreds of stones: plain boxes when lo, else one-segment rounded boxes (RSEG would triple the vertices).
          const sr = Math.min(0.02, Math.min(sw, sh) / 2 - 0.002);
          const g = alongX
            ? (lo ? box(sw, sh, depth, cx, cy, n) : at(kit.roundedBox(sw, sh, depth, 1, sr), cx, cy, n))
            : (lo ? box(depth, sh, sw, n, cy, cx) : at(kit.roundedBox(depth, sh, sw, 1, sr), n, cy, cx));
          p(g, c);
          a += w;
        }
        y += h;
      }
    };
    if (faces & PZ) face(true, z1, 1, x0, x1);
    if (faces & NZ) face(true, z0, -1, x0, x1);
    if (faces & PX) face(false, x1, 1, z0, z1);
    if (faces & NX) face(false, x0, -1, z0, z1);
  }

  // ── walls ──────────────────────────────────────────────────────────────────
  /** A wall slab between ua..ub (wall-local u), split around the holes it crosses. */
  function slab(p: Put, c: THREE.ColorRepresentation, ua: number, ub: number, ya: number, yb: number, na: number, nb: number, holes: readonly Hole[]): void {
    const cuts = [ua, ub];
    for (const h of holes) {
      if (h.u0 > ua && h.u0 < ub) cuts.push(h.u0);
      if (h.u1 > ua && h.u1 < ub) cuts.push(h.u1);
    }
    cuts.sort((p1, p2) => p1 - p2);
    for (let i = 0; i + 1 < cuts.length; i++) {
      const a = cuts[i]!, b = cuts[i + 1]!;
      if (b - a < 1e-4) continue;
      const mid = (a + b) / 2;
      const h = holes.find((k) => mid > k.u0 && mid < k.u1);
      const spans: [number, number][] = h ? [[ya, Math.min(yb, h.y0)], [Math.max(ya, h.y1), yb]] : [[ya, yb]];
      for (const [s0, s1] of spans) if (s1 - s0 > 1e-4) p(box(b - a, s1 - s0, nb - na, mid, (s0 + s1) / 2, (na + nb) / 2), c);
    }
  }

  function mkWall(parent: THREE.Object3D, tx: number, tz: number, yaw: number, side: boolean, isFront: boolean, holes: Hole[]): Wall {
    const m = xform(tx, 0, tz, yaw);
    return { m, parent, yaw, side, front: isFront, holes, put: putter(parent, vcMat, INK, m), glow: putter(parent, windowMat, 0, m) };
  }
  const winHole = (uc: number): Hole => ({ u0: uc - WIN_W / 2, u1: uc + WIN_W / 2, y0: WIN_Y0, y1: WIN_Y1 });
  // Wall-local frame: u along the wall, n outward from the inner face. Front u = x, back u = -x, right u = -z, left u = z.
  const frontWall = mkWall(front, 0, IZ, 0, false, true, [{ u0: -DOOR_W / 2, u1: DOOR_W / 2, y0: F - 0.3, y1: F + DOOR_H }, winHole(-2.05), winHole(2.05)]);
  const walls: Wall[] = [
    frontWall,
    mkWall(group, 0, -IZ, Math.PI, false, false, []),
    mkWall(group, IX, 0, Math.PI / 2, true, false, [winHole(0.1)]),
    mkWall(group, -IX, 0, -Math.PI / 2, true, false, [winHole(1.3)]),
  ];

  const logPiece = (p: Put, a: number, b: number, yc: number): void => {
    if (b - a < 0.05) return;
    const r = LOG_R * (0.95 + rnd() * 0.07);
    p(cyl(r, r, b - a, (a + b) / 2, yc, 0.12, 0, 0, Math.PI / 2), shade(P.wall, rnd, 0.07));
  };

  for (const w of walls) {
    const uo = w.side ? IZ : HX, ui = w.side ? IZ : IX;
    if (florida) {
      slab(w.put, P.lining, -ui, ui, F, WT, 0, 0.04, w.holes);
      slab(w.put, P.wall, -uo, uo, F - 0.18, WT, 0.04, 0.2, w.holes);
      const step = lo ? 0.72 : 0.36;
      for (let u = -uo + 0.2; u < uo - 0.12; u += step) slab(w.put, P.batten, u - 0.025, u + 0.025, F - 0.18, WT - 0.16, 0.2, NOUT, w.holes);
      slab(w.put, P.trim, -uo, uo, WT - 0.16, WT, 0.2, NOUT + 0.01, []);
    } else {
      slab(w.put, P.batten, -uo, uo, F - 0.15, WT, 0.04, 0.2, w.holes); // chinking behind the logs
      const ul = w.side ? 2.95 : 3.75; // log ends cross past the corners, side courses offset half a log
      for (let k = 0; ; k++) {
        const yc = F + (w.side ? 0.135 : 0) + k * 0.27;
        if (yc > WT) break;
        let a = -ul;
        const cut = w.holes.filter((h) => yc + LOG_R > h.y0 && yc - LOG_R < h.y1).sort((h1, h2) => h1.u0 - h2.u0);
        for (const h of cut) { logPiece(w.put, a, h.u0, yc); a = h.u1; }
        logPiece(w.put, a, ul, yc);
      }
    }
  }

  if (florida) { // corner boards
    for (const sx of [-1, 1]) {
      for (const sz of [-1, 1]) {
        const p = sz > 0 ? fput : put;
        p(box(0.17, WT - F + 0.18, 0.17, sx * (HX - 0.06), (WT + F - 0.18) / 2, sz * (HZ - 0.06)), P.trim);
      }
    }
  }

  function curtains(w: Wall, u0: number, u1: number): void {
    const top = WIN_Y1 + 0.12, n = NIN - 0.06, uc = (u0 + u1) / 2;
    w.put(cyl(0.012, 0.012, u1 - u0 + 0.44, uc, top + 0.03, n, 0, 0, Math.PI / 2, 6), IRON);
    w.put(box(u1 - u0 + 0.36, 0.14, 0.025, uc, top - 0.04, n - 0.01), P.curtain);
    const h = top - (SILL_Y + 0.06), strips = lo ? 1 : 3, sw = 0.3 / strips;
    for (const side of [-1, 1]) {
      const edge = side < 0 ? u0 : u1;
      const a = edge - side * 0.16; // panels hang mostly beside the glass so the sill stays clear
      for (let i = 0; i < strips; i++) {
        const c = a + side * (i + 0.5) * sw;
        w.put(box(sw + 0.006, h, 0.02, c, top - h / 2, n + (i % 2 ? -0.022 : 0)), i % 2 ? P.curtainDark : P.curtain);
      }
      w.put(box(0.33, 0.04, 0.05, a + side * 0.15, SILL_Y + 0.42, n - 0.01), P.curtainDark); // tie-back
    }
  }

  function windowAt(w: Wall, uc: number): void {
    const u0 = uc - WIN_W / 2, u1 = uc + WIN_W / 2, ym = (SILL_Y + WIN_Y1) / 2, ph = WIN_Y1 - SILL_Y;
    const nd = NOUT - NIN + 0.02, nm = (NOUT + NIN) / 2;
    const jc = florida ? P.trim : P.woodDark;
    w.put(box(0.05, ph + 0.04, nd, u0 + 0.025, ym, nm), jc);
    w.put(box(0.05, ph + 0.04, nd, u1 - 0.025, ym, nm), jc);
    w.put(box(WIN_W, 0.05, nd, uc, WIN_Y1 - 0.025, nm), jc);
    // One board: the ledge inside (0.15 deep) and the nose outside.
    w.put(box(WIN_W + 0.16, 0.04, nd + 0.2, uc, SILL_Y - 0.02, nm - 0.04), jc);
    w.put(box(WIN_W + 0.08, 0.08, 0.025, uc, SILL_Y - 0.08, NIN - 0.0125), jc);
    // The pane faces out only: lit from outside, see-through from inside.
    w.glow(at(new THREE.PlaneGeometry(WIN_W - 0.06, ph - 0.03), uc, ym, 0.12), 0xffffff);
    const mc = florida ? P.trim : P.wood;
    w.put(box(0.035, ph, 0.05, uc, ym, 0.12), mc);
    w.put(box(WIN_W - 0.06, 0.035, 0.05, uc, ym, 0.12), mc);
    if (florida) {
      w.put(box(0.1, ph + 0.16, 0.03, u0 - 0.05, ym + 0.02, NOUT + 0.015), P.trim);
      w.put(box(0.1, ph + 0.16, 0.03, u1 + 0.05, ym + 0.02, NOUT + 0.015), P.trim);
      w.put(box(WIN_W + 0.32, 0.13, 0.035, uc, WIN_Y1 + 0.08, NOUT + 0.017), P.trim);
      if (hi) {
        for (const s of [-1, 1]) {
          const su = s < 0 ? u0 - 0.27 : u1 + 0.27;
          w.put(box(0.32, ph + 0.1, 0.03, su, ym, NOUT + 0.04), P.door);
          for (let i = 0; i < 7; i++) w.put(box(0.26, 0.02, 0.012, su, SILL_Y + 0.12 + i * 0.13, NOUT + 0.058), P.wall);
        }
      }
    }
    curtains(w, u0, u1);
    const nIn = NIN - 0.14, nOut = 0.09;
    const c = new THREE.Vector3(uc, SILL_Y, (nIn + nOut) / 2).applyMatrix4(w.m);
    surface("sill", WIN_W - 0.08, nOut - nIn, w.parent, c.x, c.y, c.z, w.yaw, w.front);
  }

  windowAt(frontWall, -2.05);
  windowAt(frontWall, 2.05);
  windowAt(walls[2]!, 0.1);
  windowAt(walls[3]!, 1.3);

  // ── door (open, swung in against the inner front wall) ─────────────────────
  {
    const w = frontWall, hw = DOOR_W / 2;
    const nd = NOUT - NIN + 0.04, nm = (NOUT + NIN) / 2, jc = florida ? P.trim : P.woodDark;
    w.put(box(0.07, DOOR_H + 0.08, nd, -hw - 0.035, F + (DOOR_H + 0.08) / 2, nm), jc);
    w.put(box(0.07, DOOR_H + 0.08, nd, hw + 0.035, F + (DOOR_H + 0.08) / 2, nm), jc);
    w.put(box(DOOR_W + 0.14, 0.08, nd, 0, F + DOOR_H + 0.04, nm), jc);
    w.put(box(DOOR_W, 0.03, nd, 0, F + 0.015, nm), P.woodDark);
    if (florida) {
      w.put(box(0.12, DOOR_H + 0.16, 0.03, -hw - 0.1, F + (DOOR_H + 0.16) / 2, NOUT + 0.015), P.trim);
      w.put(box(0.12, DOOR_H + 0.16, 0.03, hw + 0.1, F + (DOOR_H + 0.16) / 2, NOUT + 0.015), P.trim);
      w.put(box(DOOR_W + 0.36, 0.14, 0.035, 0, F + DOOR_H + 0.13, NOUT + 0.017), P.trim);
    }
    const dm = new THREE.Matrix4().multiplyMatrices(w.m, xform(-hw + 0.03, F + 0.015, NIN + 0.03, 1.66));
    const d = putter(front, vcMat, INK, dm);
    const dw = DOOR_W - 0.06, dh = DOOR_H - 0.03;
    if (florida) {
      d(box(dw, dh, 0.045, dw / 2, dh / 2, 0), P.door);
      const groove = new THREE.Color(P.door).offsetHSL(0, 0, -0.08);
      for (let i = 1; i < 5; i++) d(box(0.012, dh - 0.04, 0.004, (i * dw) / 5, dh / 2, 0.024), groove);
      for (const y of [0.25, dh / 2, dh - 0.25]) d(box(dw - 0.08, 0.12, 0.025, dw / 2, y, -0.035), P.door);
      d(box(0.1, 0.95, 0.025, dw / 2, dh * 0.37, -0.035, 0, 0, -0.72), P.door);
      d(box(0.1, 0.95, 0.025, dw / 2, dh * 0.63, -0.035, 0, 0, -0.72), P.door);
    } else {
      const pw = dw / 5;
      for (let i = 0; i < 5; i++) d(box(pw - 0.008, dh, 0.05, (i + 0.5) * pw, dh / 2, 0), shade(P.door, rnd, 0.06));
      for (const y of [0.3, dh - 0.3]) d(box(0.62, 0.05, 0.012, 0.31, y, 0.031), IRON);
      for (const y of [0.3, dh - 0.3]) d(box(dw - 0.06, 0.12, 0.025, dw / 2, y, -0.037), P.door);
      d(at(new THREE.TorusGeometry(0.045, 0.008, 4, 10), dw - 0.1, 1.0, 0.04), IRON);
    }
    d(sph(0.032, dw - 0.08, 0.98, 0.05), BRASS);
    d(sph(0.032, dw - 0.08, 0.98, -0.05), BRASS);
  }

  // ── floor and rug ──────────────────────────────────────────────────────────
  put(box(2 * HX, 0.2, 2 * HZ, 0, F - 0.1, 0), P.floor);
  if (floorMat) putter(group, floorMat, 0)(at(new THREE.PlaneGeometry(2 * IX, 2 * IZ), 0, F + 0.004, 0, -Math.PI / 2), 0xffffff);
  const rugPut = putter(group, rugMat, 0);
  const rug = (rx: number, rz: number, x: number, z: number): void => {
    const g = new THREE.CircleGeometry(1, lo ? 28 : 56);
    g.rotateX(-Math.PI / 2);
    g.scale(rx, 1, rz);
    g.translate(x, F + 0.01, z);
    rugPut(g, 0xffffff);
  };
  rug(1.2, 0.8, -0.45, -0.35);
  if (hi) rug(0.42, 0.28, 0, 2.08); // a door mat

  surface("floor", 2 * IX, 2 * IZ, group, 0, F, 0);

  // ── hearth: stove (florida) or stone fireplace (ozarks), back wall left of center ──
  let flame: THREE.Mesh | null = null;
  const firePut = putter(group, fireMat, 0);
  const candle = (x: number, y: number, z: number): void => {
    put(cyl(0.04, 0.045, 0.015, x, y + 0.0075, z), BRASS);
    put(cyl(0.012, 0.012, 0.11, x, y + 0.07, z), BRASS);
    put(cyl(0.03, 0.02, 0.02, x, y + 0.13, z), BRASS);
    put(cyl(0.018, 0.018, 0.12, x, y + 0.2, z), 0xf1e6c8);
  };
  let fireY: number, fireZ: number;
  if (florida) {
    const sz = -1.85;
    put(rbox(1.8, 0.04, 1.1, 0.01, FIRE_X, F + 0.02, -1.95), 0x9a4b38); // hearth pad
    // brick heat shield on the back wall
    if (lo) put(box(1.4, 1.3, 0.03, FIRE_X, F + 0.69, -IZ + 0.015), 0xa85a40);
    else {
      put(box(1.4, 1.3, 0.02, FIRE_X, F + 0.69, -IZ + 0.01), 0xcfc3ad);
      for (let row = 0; row < 12; row++) {
        const y = F + 0.08 + row * 0.105;
        for (let b = -1; b < 6; b++) {
          const x0 = Math.max(-2.0, -2.0 + b * 0.24 + (row % 2) * 0.12), x1 = Math.min(-0.6, x0 + 0.225);
          if (x1 - x0 < 0.04) continue;
          put(box(x1 - x0, 0.09, 0.02, (x0 + x1) / 2, y, -IZ + 0.025), shade(0xa85a40, rnd, 0.1));
        }
      }
    }
    for (const lx of [-0.27, 0.27]) for (const lz of [-0.21, 0.21]) put(cyl(0.03, 0.022, 0.2, FIRE_X + lx, F + 0.14, sz + lz), IRON);
    put(rbox(0.7, 0.48, 0.55, 0.04, FIRE_X, F + 0.48, sz), IRON);
    put(rbox(0.78, 0.04, 0.63, 0.01, FIRE_X, F + 0.74, sz), 0x222226);
    put(rbox(0.38, 0.28, 0.03, 0.01, FIRE_X, F + 0.46, -1.565), 0x3a3a40);
    firePut(at(new THREE.PlaneGeometry(0.24, 0.12), FIRE_X, F + 0.48, -1.548), FLAME_OUT);
    firePut(at(new THREE.PlaneGeometry(0.3, 0.018), FIRE_X, F + 0.29, -1.548), EMBER); // draft slot
    for (const bx of [-0.06, 0.06]) put(box(0.012, 0.13, 0.01, FIRE_X + bx, F + 0.48, -1.544), IRON);
    put(box(0.05, 0.02, 0.03, FIRE_X + 0.15, F + 0.46, -1.54), BRASS);
    put(box(0.5, 0.03, 0.06, FIRE_X, F + 0.27, -1.56), IRON);
    // stovepipe: up, an elbow, back through the wall, then up the outside past the eave
    put(cyl(0.095, 0.095, 0.05, FIRE_X, F + 0.785, -1.95), IRON);
    put(cyl(0.075, 0.075, 0.33, FIRE_X, F + 0.925, -1.95), IRON);
    put(sph(0.08, FIRE_X, F + 1.1, -1.95), IRON);
    put(cyl(0.075, 0.075, 0.55, FIRE_X, F + 1.1, -2.225, Math.PI / 2), IRON);
    put(cyl(0.12, 0.12, 0.02, FIRE_X, F + 1.1, -IZ + 0.01, Math.PI / 2), 0x55555c);
    put(cyl(0.075, 0.075, 0.5, FIRE_X, F + 1.1, -2.95, Math.PI / 2), IRON);
    put(sph(0.08, FIRE_X, F + 1.1, -3.2), IRON);
    const pipeTop = ROOF_TOP + 0.45;
    put(cyl(0.075, 0.075, pipeTop - (F + 1.1), FIRE_X, (pipeTop + F + 1.1) / 2, -3.2), IRON);
    put(cone(0.17, 0.14, FIRE_X, pipeTop + 0.15, -3.2), IRON);
    put(box(0.04, 0.04, 0.5, FIRE_X, 2.45, -2.95), IRON);
    // mantle shelf on the wall above the stove
    put(rbox(1.8, 0.04, 0.28, 0.01, FIRE_X, F + 1.4, -2.36), P.woodLight);
    for (const bx of [-0.8, 0.8]) put(box(0.04, 0.18, 0.2, FIRE_X + bx, F + 1.29, -2.4), P.wood);
    surface("mantle", 1.7, 0.24, group, FIRE_X, F + 1.42, -2.36);
    candle(-2.05, F + 1.42, -2.36);
    candle(-0.55, F + 1.42, -2.36);
    if (!lo) { // kettle on the stove top
      const kx = -1.08, kz = -1.72, ky = F + 0.76;
      put(cyl(0.075, 0.1, 0.11, kx, ky + 0.055, kz), 0x5a7fa0);
      put(cyl(0.035, 0.06, 0.03, kx, ky + 0.125, kz), 0x5a7fa0);
      put(sph(0.015, kx, ky + 0.145, kz), IRON);
      put(at(new THREE.ConeGeometry(0.02, 0.1, 6), kx + 0.11, ky + 0.09, kz, 0, 0, -0.9), 0x5a7fa0);
      const hg = new THREE.TorusGeometry(0.07, 0.007, 4, 10, Math.PI);
      put(at(hg, kx, ky + 0.12, kz), IRON);
    }
    fireY = F + 0.42;
    fireZ = -1.4;
  } else {
    const z0 = -IZ, z1 = -1.95;
    stoneBox(put, -2.2, -1.7, F, F + 1.3, z0, z1, PZ | NX);
    stoneBox(put, -0.9, -0.4, F, F + 1.3, z0, z1, PZ | PX);
    stoneBox(put, -1.7, -0.9, F + 0.75, F + 1.3, z0, z1, PZ);
    stoneBox(put, -1.95, -0.65, F + 1.42, WT, z0, -2.05, PZ | PX | NX); // chimney breast
    // firebox, sooted
    put(box(0.8, 0.75, 0.15, FIRE_X, F + 0.375, -2.425), 0x1c1612);
    put(box(0.8, 0.08, 0.4, FIRE_X, F + 0.04, -2.15), 0x2a221c);
    put(box(0.01, 0.67, 0.4, -1.695, F + 0.41, -2.15), 0x2a221c);
    put(box(0.01, 0.67, 0.4, -0.905, F + 0.41, -2.15), 0x2a221c);
    put(box(0.8, 0.01, 0.55, FIRE_X, F + 0.745, -2.22), 0x2a221c);
    put(box(0.9, 0.05, 0.03, FIRE_X, F + 0.76, -1.94), IRON);
    for (const ax of [-0.25, 0.25]) {
      put(box(0.03, 0.12, 0.03, FIRE_X + ax, F + 0.14, -1.99), IRON);
      put(box(0.025, 0.025, 0.3, FIRE_X + ax, F + 0.1, -2.12), IRON);
    }
    put(cyl(0.06, 0.06, 0.6, FIRE_X, F + 0.15, -2.2, 0, 0.2, Math.PI / 2), 0x4a2f1e);
    put(cyl(0.055, 0.055, 0.55, FIRE_X, F + 0.15, -2.07, 0, -0.25, Math.PI / 2), 0x5a3a24);
    firePut(box(0.6, 0.03, 0.3, FIRE_X, F + 0.095, -2.15), EMBER);
    // hearth slabs
    for (const hx of [-0.67, 0, 0.67]) put(rbox(0.66, 0.08, 0.55, 0.02, FIRE_X + hx, F + 0.04, -1.675), shade(0x9c958a, rnd, 0.1));
    // mantle beam
    put(rbox(2.0, 0.12, 0.32, 0.02, FIRE_X, F + 1.36, -1.9), P.wood);
    surface("mantle", 1.85, 0.26, group, FIRE_X, F + 1.42, -1.9);
    candle(-2.15, F + 1.42, -1.9);
    candle(-0.45, F + 1.42, -1.9);
    // flames: one merged mesh so update() can lick it with a scale
    const fg: THREE.BufferGeometry[] = [
      paint(at(new THREE.ConeGeometry(0.13, 0.42, 8), 0, 0.21, 0), FLAME_OUT),
      paint(at(new THREE.ConeGeometry(0.08, 0.3, 8), -0.14, 0.15, 0.03), FLAME_OUT),
      paint(at(new THREE.ConeGeometry(0.08, 0.28, 8), 0.14, 0.14, -0.02), FLAME_OUT),
      paint(at(new THREE.ConeGeometry(0.07, 0.26, 8), 0, 0.13, 0.07), FLAME_CORE),
    ];
    const fm = kit.merge(fg);
    for (const g of fg) g.dispose();
    if (fm) {
      geos.push(fm);
      flame = new THREE.Mesh(fm, fireMat);
      flame.name = "kgw-cabin-flame";
      flame.position.set(FIRE_X, F + 0.16, -2.15);
      group.add(flame);
    }
    if (!lo) { // dutch oven on the hearth
      const ox = -0.62, oz = -1.62, oy = F + 0.08;
      put(cyl(0.12, 0.105, 0.13, ox, oy + 0.065, oz), IRON);
      put(cyl(0.125, 0.125, 0.02, ox, oy + 0.14, oz), 0x222226);
      put(sph(0.02, ox, oy + 0.16, oz), IRON);
      put(at(new THREE.TorusGeometry(0.12, 0.006, 4, 12, Math.PI), ox, oy + 0.13, oz), IRON);
    }
    // the fieldstone chimney outside the back wall
    stoneBox(put, -2.0, -0.6, 0, WT - 0.25, -3.3, -HZ, NZ | PX | NX);
    stoneBox(put, -1.65, -0.95, WT - 0.25, ROOF_TOP + 0.5, -3.2, -2.8, NZ | PX | NX | PZ);
    put(rbox(0.86, 0.1, 0.56, 0.02, FIRE_X, ROOF_TOP + 0.55, -3.0), 0x6f6a63);
    put(box(0.3, 0.02, 0.2, FIRE_X, ROOF_TOP + 0.6, -3.0), 0x151210);
    fireY = F + 0.42;
    fireZ = -1.55;
  }

  // woodpile beside the hearth (inside the hearth collider)
  for (let row = 0; row < 3; row++) {
    for (let i = 0; i < 3 - row; i++) {
      const x = -2.72 + 0.16 * i + 0.08 * row, y = F + 0.075 + row * 0.13;
      put(cyl(0.072, 0.072, 0.42, x, y, -2.23, Math.PI / 2), shade(0x5a3a24, rnd, 0.1));
    }
  }

  const fireLight = new THREE.PointLight(0xff8a3d, FIRE_I, 7, 2);
  fireLight.name = "kgw-cabin-firelight";
  fireLight.position.set(FIRE_X, fireY, fireZ);
  group.add(fireLight);

  // ── bed, back-right corner, headboard on the back wall ─────────────────────
  {
    const x0 = 2.2, x1 = 3.25, z0 = -IZ, z1 = -0.85, cx = (x0 + x1) / 2;
    for (const [px, pz, ph] of [[x0 + 0.04, z0 + 0.05, 1.0], [x1 - 0.04, z0 + 0.05, 1.0], [x0 + 0.04, z1 - 0.04, 0.66], [x1 - 0.04, z1 - 0.04, 0.66]] as const) {
      put(cyl(0.035, 0.035, ph, px, F + ph / 2, pz), P.woodDark);
      put(sph(0.045, px, F + ph + 0.02, pz), P.woodDark);
    }
    put(rbox(x1 - x0 - 0.08, 0.46, 0.04, 0.015, cx, F + 0.7, z0 + 0.05), P.wood);
    put(box(x1 - x0, 0.06, 0.06, cx, F + 0.95, z0 + 0.05), P.woodDark);
    put(rbox(x1 - x0 - 0.08, 0.26, 0.04, 0.015, cx, F + 0.46, z1 - 0.04), P.wood);
    put(box(0.05, 0.12, z1 - z0 - 0.1, x0 + 0.04, F + 0.24, (z0 + z1) / 2), P.woodDark);
    put(box(0.05, 0.12, z1 - z0 - 0.1, x1 - 0.04, F + 0.24, (z0 + z1) / 2), P.woodDark);
    put(rbox(0.9, 0.16, 1.48, 0.05, cx, F + 0.32, -1.655), 0xe9e1cd);
    put(rbox(0.68, 0.11, 0.3, 0.05, cx, F + 0.455, -2.23), 0xf3eee2);
    put(box(0.94, 0.06, 0.16, cx, F + 0.43, -2.06), 0xf3eee2); // sheet turned down
    const q = putter(group, quiltMat, 0.01);
    q(box(0.96, 0.05, 1.1, cx, F + 0.425, -1.47), 0xffffff);
    q(box(0.02, 0.2, 1.1, cx - 0.49, F + 0.33, -1.47), 0xffffff);
    q(box(0.02, 0.2, 1.1, cx + 0.49, F + 0.33, -1.47), 0xffffff);
    if (!lo) { // a little night-lake painting over the bed
      put(box(0.56, 0.42, 0.03, cx, F + 1.5, -IZ + 0.015), P.woodDark);
      put(box(0.46, 0.32, 0.01, cx, F + 1.5, -IZ + 0.034), 0x2b3d66);
      put(box(0.46, 0.08, 0.012, cx, F + 1.38, -IZ + 0.036), 0x24504f);
      put(cyl(0.045, 0.045, 0.01, cx + 0.12, F + 1.58, -IZ + 0.04, Math.PI / 2), 0xf2e6b0);
    }
  }

  // ── table, chairs and the oil lamp, front-right ────────────────────────────
  {
    put(rbox(0.95, 0.05, 0.75, 0.015, TABLE_X, TABLE_Y - 0.025, TABLE_Z), P.woodLight);
    for (const lx of [-0.41, 0.41]) for (const lz of [-0.31, 0.31]) put(box(0.06, 0.47, 0.06, TABLE_X + lx, F + 0.235, TABLE_Z + lz), P.wood);
    for (const lz of [-0.31, 0.31]) put(box(0.82, 0.08, 0.03, TABLE_X, F + 0.43, TABLE_Z + lz), P.wood);
    for (const lx of [-0.41, 0.41]) put(box(0.03, 0.08, 0.6, TABLE_X + lx, F + 0.43, TABLE_Z), P.wood);
    if (!lo) put(box(0.3, 0.006, 0.72, TABLE_X - 0.15, TABLE_Y + 0.003, TABLE_Z), florida ? 0xe9dcc0 : 0xc9b48a); // runner
    surface("table", 0.85, 0.65, group, TABLE_X, TABLE_Y, TABLE_Z);

    const ladderChair = (m: THREE.Matrix4): void => {
      const p = putter(group, vcMat, INK, m);
      p(rbox(0.42, 0.04, 0.4, 0.01, 0, 0.3, 0), P.seat);
      for (const sx of [-0.18, 0.18]) {
        p(box(0.035, 0.3, 0.035, sx, 0.15, 0.17), P.wood);
        p(box(0.035, 0.78, 0.035, sx, 0.39, -0.17), P.wood);
        if (!lo) p(sph(0.025, sx, 0.79, -0.17), P.wood);
        p(box(0.025, 0.025, 0.34, sx, 0.1, 0), P.wood);
      }
      for (const y of [0.5, 0.62, 0.74]) p(box(0.34, 0.05, 0.02, 0, y, -0.17), P.wood);
      p(box(0.34, 0.025, 0.025, 0, 0.1, 0.17), P.wood);
    };
    ladderChair(xform(TABLE_X, F, 0.6, 0));
    ladderChair(xform(TABLE_X, F, 2.0, Math.PI));

    const lx = TABLE_X + 0.25, lz = TABLE_Z - 0.2, ty = TABLE_Y;
    put(cyl(0.055, 0.065, 0.02, lx, ty + 0.01, lz), BRASS);
    put(sph(0.06, lx, ty + 0.07, lz, 0.8), 0xc78a3a);
    put(cyl(0.025, 0.03, 0.03, lx, ty + 0.125, lz), BRASS);
    putter(group, glassMat, 0)(cyl(0.03, 0.04, 0.16, lx, ty + 0.22, lz), 0xffffff);
    firePut(cone(0.014, 0.05, lx, ty + 0.17, lz, 6), hdr(2.4, 1.7, 0.7));
  }
  let lampLight: THREE.PointLight | null = null;
  if (!lo) {
    lampLight = new THREE.PointLight(0xffb866, LAMP_I, 3.5, 2);
    lampLight.name = "kgw-cabin-lamplight";
    // above the chimney, not at the flame: with decay 2 a light 0.2 over the tabletop blows it out to white
    lampLight.position.set(TABLE_X + 0.25, TABLE_Y + 0.62, TABLE_Z - 0.2);
    group.add(lampLight);
  }

  // ── rocking chairs ─────────────────────────────────────────────────────────
  function rockingChair(m: THREE.Matrix4, cushion: number | null): void {
    const p = putter(group, vcMat, INK, m);
    const R = 1.0, tube = 0.02, t = 0.2;
    for (const sx of [-0.21, 0.21]) {
      const g = new THREE.TorusGeometry(R, tube, lo ? 4 : 6, lo ? 6 : 12, 0.78);
      g.rotateZ(-Math.PI / 2 - 0.39);
      g.rotateY(Math.PI / 2);
      g.translate(sx, R + tube, 0.02);
      p(g, P.woodDark);
      p(box(0.035, 0.3, 0.035, sx, 0.2, 0.17), P.wood);
      p(box(0.035, 0.3, 0.035, sx, 0.2, -0.15), P.wood);
      p(box(0.04, 0.68, 0.04, sx, 0.35 + 0.34 * Math.cos(t), -0.16 - 0.34 * Math.sin(t), -t), P.wood);
      p(box(0.06, 0.03, 0.44, sx * 1.12, 0.56, 0.02), P.wood);
      p(box(0.03, 0.2, 0.03, sx * 1.12, 0.46, 0.2), P.wood);
    }
    p(rbox(0.46, 0.04, 0.42, 0.012, 0, 0.36, 0.01), P.wood);
    for (const s of [0.22, 0.36, 0.5]) p(box(0.38, 0.05, 0.02, 0, 0.36 + s * Math.cos(t), -0.16 - s * Math.sin(t), -t), P.woodLight);
    p(rbox(0.48, 0.08, 0.035, 0.012, 0, 0.36 + 0.64 * Math.cos(t), -0.16 - 0.64 * Math.sin(t), -t), P.wood);
    if (cushion !== null) p(rbox(0.4, 0.05, 0.36, 0.02, 0, 0.405, 0.02), cushion);
  }
  rockingChair(xform(ROCKER_X, F, ROCKER_Z, ROCKER_YAW), lo ? null : P.cushion);

  // ── bookshelf, left wall at the back ───────────────────────────────────────
  {
    const x0 = -IX, x1 = -2.9, z0 = -2.45, z1 = -1.35, H = 1.9, cx = (x0 + x1) / 2, cz = (z0 + z1) / 2;
    put(box(0.4, H, 0.04, cx, F + H / 2, z0 + 0.02), P.wood);
    put(box(0.4, H, 0.04, cx, F + H / 2, z1 - 0.02), P.wood);
    put(box(0.02, H, z1 - z0, x0 + 0.01, F + H / 2, cz), P.woodDark);
    put(box(0.42, 0.04, z1 - z0 + 0.02, cx + 0.01, F + H - 0.02, cz), P.wood);
    put(box(0.02, 0.06, z1 - z0 - 0.08, x1 - 0.01, F + 0.03, cz), P.wood);
    const levels = [0.06, 0.5, 0.94, 1.38];
    const fill = minimal ? 0.55 : 0.85;
    for (const lv of levels) {
      put(box(0.38, 0.03, z1 - z0 - 0.08, cx, F + lv, cz), P.wood);
      const base = F + lv + 0.015;
      let zz = z0 + 0.05;
      const zEnd = z1 - 0.05;
      while (zz < zEnd) {
        const th = 0.035 + rnd() * 0.04;
        if (zz + th > zEnd) break;
        if (rnd() > fill) { zz += th + 0.03; continue; }
        const h = 0.2 + rnd() * 0.14, d = 0.22 + rnd() * 0.08;
        const bc = BOOKS[Math.floor(rnd() * BOOKS.length)] ?? 0x8c2f2a;
        put(box(d, h, th - 0.004, x1 - 0.02 - d / 2, base + h / 2, zz + th / 2), shade(bc, rnd, 0.08));
        if (!lo) put(box(0.004, 0.02, th - 0.008, x1 - 0.019, base + h * 0.8, zz + th / 2), 0xd9b45a);
        zz += th;
      }
    }
    surface("shelf", 0.36, 1.0, group, cx, F + H, cz);
  }

  // ── kitchen counter, left wall front half, under the left window ───────────
  {
    const z0 = 0.33, z1 = 2.32, cz = (z0 + z1) / 2, top = F + 0.64;
    put(box(0.5, 0.56, z1 - z0 - 0.04, -3.05, F + 0.32, cz), P.cabinet);
    put(box(0.46, 0.04, z1 - z0 - 0.1, -3.07, F + 0.02, cz), P.woodDark);
    put(rbox(0.56, 0.05, z1 - z0, 0.012, -3.02, top - 0.025, cz), P.woodLight);
    const dz = (z1 - z0 - 0.08) / 3;
    for (let i = 0; i < 3; i++) {
      const z = z0 + 0.04 + (i + 0.5) * dz;
      put(box(0.02, 0.44, dz - 0.04, -2.795, F + 0.33, z), new THREE.Color(P.cabinet).offsetHSL(0, 0, 0.04));
      put(sph(0.018, -2.778, F + 0.46, z + dz * 0.3), BRASS);
    }
    put(box(0.03, 0.18, z1 - z0, -IX + 0.015, top + 0.09, cz), P.cabinet);
    surface("counter", 0.5, 1.9, group, -3.02, top, cz);
    // cast-iron skillet, handle out over the edge
    put(cyl(0.13, 0.11, 0.045, -3.0, top + 0.0225, 0.62), IRON);
    put(cyl(0.115, 0.115, 0.005, -3.0, top + 0.045, 0.62), 0x1c1c20);
    put(box(0.22, 0.025, 0.04, -2.77, top + 0.035, 0.62, 0, 0, 0.12), IRON);
    const jar = (x: number, y: number, z: number, h: number, c: number): void => {
      put(cyl(0.045, 0.045, h - 0.03, x, y + (h - 0.03) / 2, z, 0, 0, 0, lo ? 6 : 10), c);
      put(cyl(0.035, 0.04, 0.02, x, y + h - 0.02, z, 0, 0, 0, lo ? 6 : 10), 0xbfd4cc);
      put(cyl(0.04, 0.04, 0.015, x, y + h - 0.0075, z, 0, 0, 0, lo ? 6 : 10), 0xc9b98a);
    };
    jar(-3.15, top, 2.1, 0.2, 0xe59a3c);
    jar(-3.0, top, 2.2, 0.17, 0x7a9a3a);
    jar(-3.13, top, 1.96, 0.16, 0x5a2a4a);

    // ── wall shelf, two boards on the right wall above the table ─────────────
    for (const yb of [1.25, 1.62]) {
      put(box(0.26, 0.03, 1.2, 3.17, F + yb - 0.015, 1.45), P.woodLight);
      for (const bz of [0.95, 1.95]) put(box(0.03, 0.2, 0.025, 3.21, F + yb - 0.1, bz, 0, 0, -0.7), P.wood);
      surface("shelf", 0.22, 1.12, group, 3.18, F + yb, 1.45);
    }
    jar(3.18, F + 1.25, 1.95, 0.13, 0xc84a3a);
    put(cyl(0.06, 0.07, 0.12, 3.18, F + 1.62 + 0.06, 0.98), 0xd9cfb8);
    put(cyl(0.062, 0.066, 0.02, 3.18, F + 1.62 + 0.08, 0.98), 0x3f5f8c);
  }

  // ── peg rail with a hat and scarf (left wall, by the rocker) ───────────────
  if (!lo) {
    put(box(0.03, 0.08, 1.1, -IX + 0.015, F + 1.55, -0.55), P.wood);
    for (const pz of [-1.0, -0.55, -0.1]) put(cyl(0.012, 0.012, 0.1, -IX + 0.07, F + 1.55, pz, 0, 0, Math.PI / 2, 6), P.woodDark);
    put(cyl(0.17, 0.17, 0.015, -IX + 0.09, F + 1.45, -0.55, 0, 0, Math.PI / 2), 0xd8bd7a);
    put(cyl(0.085, 0.095, 0.09, -IX + 0.13, F + 1.45, -0.55, 0, 0, Math.PI / 2), 0xd8bd7a);
    put(box(0.02, 0.45, 0.08, -IX + 0.09, F + 1.32, -1.0), florida ? 0xc0584a : 0x3f6e8c);
  }
  if (hi) { // broom by the door
    put(cyl(0.012, 0.012, 1.1, -0.9, F + 0.62, 2.38, 0.08), P.woodLight);
    put(cone(0.09, 0.3, -0.9, F + 0.12, 2.34, 8), 0xd8c27a);
  }

  // ── underpinning, porch, steps ─────────────────────────────────────────────
  const POST_X = [-3.42, -1.0, 1.0, 3.42];
  if (florida) {
    for (const x of [-3.3, -1.1, 1.1, 3.3]) for (const z of [-2.5, 0, 2.5, 4.35]) put(box(0.26, F - 0.2, 0.26, x, (F - 0.2) / 2, z), shade(0x9a5a45, rnd, 0.08));
    put(box(2 * HX, 0.16, 4.5 - HZ, 0, F - 0.13, (HZ + 4.5) / 2), P.woodDark);
  } else {
    stoneBox(put, -3.58, 3.58, 0, F - 0.14, -2.78, 2.78, PX | NX | PZ | NZ);
    for (const x of [-3.38, -1.0, 1.0, 3.38]) {
      put(rbox(0.36, F - 0.24, 0.36, 0.04, x, (F - 0.24) / 2, 4.38), shade(0x8a847b, rnd, 0.1));
      put(rbox(0.4, 0.06, 0.4, 0.02, x, F - 0.21, 4.38), shade(0x9c958a, rnd, 0.1));
    }
    put(cyl(0.09, 0.09, 2 * HX, 0, F - 0.13, 4.38, 0, 0, Math.PI / 2), P.wall);
    put(box(2 * HX, 0.12, 4.38 - HZ, 0, F - 0.11, (HZ + 4.38) / 2), P.woodDark);
  }
  const boardW = (4.5 - HZ) / 8;
  for (let i = 0; i < 8; i++) put(box(2 * HX, 0.05, boardW - 0.006, 0, F - 0.025, HZ + (i + 0.5) * boardW), shade(P.porch, rnd, 0.05));
  const stepD = 0.7 / 3;
  for (let i = 0; i < 3; i++) {
    const top = (F * (3 - i)) / 4, zc = 4.5 + (i + 0.5) * stepD;
    if (florida) put(box(1.6, top, stepD, 0, top / 2, zc), shade(P.porch, rnd, 0.04));
    else put(rbox(1.6 + (rnd() - 0.5) * 0.1, top, stepD + 0.02, 0.03, (rnd() - 0.5) * 0.05, top / 2, zc), shade(0x958e84, rnd, 0.12));
  }
  if (florida) for (const sx of [-0.83, 0.83]) put(box(0.05, 0.18, 0.9, sx, F / 2 - 0.02, 4.85, Math.atan2(F, 0.7)), P.porch);

  // posts
  for (const x of POST_X) {
    if (florida) put(box(0.12, POST_TOP - F, 0.12, x, (F + POST_TOP) / 2, POST_Z), P.trim);
    else put(cyl(0.085, 0.09, POST_TOP - F + 0.02, x, (F + POST_TOP) / 2, POST_Z), shade(P.wall, rnd, 0.06));
  }

  if (florida) { // screens with kick plates
    const sput = putter(group, screenMat, 0);
    const run = (a: number, b: number, fixed: number, alongX: boolean): void => {
      const len = b - a, mid = (a + b) / 2;
      const part = (y: number, w: number, h: number, d: number, along = mid): void =>
        put(alongX ? box(w, h, d, along, y, fixed) : box(d, h, w, fixed, y, along), P.trim);
      part(F + 0.25, len, 0.5, 0.03);
      part(F + 0.52, len, 0.05, 0.08);
      part(POST_TOP - 0.03, len, 0.06, 0.08);
      if (len > 1.2) part((F + 0.55 + POST_TOP) / 2, 0.05, POST_TOP - F - 0.55, 0.06);
      const sh = POST_TOP - 0.06 - (F + 0.55);
      const g = new THREE.PlaneGeometry(len, sh);
      if (!alongX) g.rotateY(Math.PI / 2);
      g.translate(alongX ? mid : fixed, F + 0.55 + sh / 2, alongX ? fixed : mid);
      sput(g, 0xffffff);
    };
    run(-3.42, -1.0, POST_Z, true);
    run(1.0, 3.42, POST_Z, true);
    run(HZ + 0.02, POST_Z, -3.42, false);
    run(HZ + 0.02, POST_Z, 3.42, false);

    rockingChair(xform(-2.35, F, 3.55, 0.3), lo ? null : P.cushion);
    rockingChair(xform(2.35, F, 3.55, -0.3), lo ? null : 0x8fb07a);

    const fern = (x: number, z: number): void => {
      put(cyl(0.14, 0.1, 0.22, x, F + 0.11, z), 0xb5653d);
      put(cyl(0.155, 0.155, 0.035, x, F + 0.21, z), 0xc0714a);
      put(cyl(0.125, 0.125, 0.01, x, F + 0.225, z), 0x3b2a1e);
      const n = lo ? 6 : 11;
      for (let i = 0; i < n; i++) {
        const g = new THREE.ConeGeometry(0.055, 0.5, 4);
        g.scale(1, 1, 0.35);
        g.translate(0, 0.25, 0);
        g.rotateX(0.55 + rnd() * 0.5);
        g.rotateY((i / n) * Math.PI * 2 + rnd() * 0.3);
        g.translate(x, F + 0.22, z);
        put(g, shade(0x4f8a3e, rnd, 0.1));
      }
      put(sph(0.1, x, F + 0.27, z, 0.7), 0x4f8a3e);
    };
    fern(-1.4, 4.15);
    fern(1.4, 4.15);

    // porch light by the door, on the front wall
    const plx = 0.85, ply = F + 1.72, plz = IZ + NOUT;
    fput(box(0.12, 0.2, 0.025, plx, ply, plz + 0.0125), P.trim);
    fput(cyl(0.012, 0.012, 0.1, plx, ply, plz + 0.07, Math.PI / 2, 0, 0, 6), IRON);
    fput(cone(0.09, 0.07, plx, ply + 0.1, plz + 0.13), IRON);
    putter(front, bulbMat, 0)(sph(0.06, plx, ply + 0.02, plz + 0.13), 0xffffff);
  } else { // split rails
    const rail = (a: number, b: number, fixed: number, alongX: boolean, y: number): void => {
      const g = new THREE.CylinderGeometry(0.06, 0.06, b - a + 0.1, 3);
      g.rotateY(rnd() * 2);
      if (alongX) g.rotateZ(Math.PI / 2);
      else g.rotateX(Math.PI / 2);
      g.translate(alongX ? (a + b) / 2 : fixed, y, alongX ? fixed : (a + b) / 2);
      put(g, shade(0x8a6a4a, rnd, 0.08));
    };
    for (const y of [F + 0.38, F + 0.75]) {
      rail(-3.42, -1.0, POST_Z, true, y);
      rail(1.0, 3.42, POST_Z, true, y);
      rail(2.97, POST_Z, -3.42, false, y);
      rail(2.97, POST_Z, 3.42, false, y);
    }
    rockingChair(xform(-2.3, F, 3.55, 0.3), lo ? null : P.cushion);

    // lantern hung from a bracket on the post by the steps
    const lx = 1.0, lz = POST_Z - 0.3, ly = F + 1.38;
    put(box(0.04, 0.04, 0.34, lx, F + 1.66, POST_Z - 0.17), IRON);
    put(cyl(0.004, 0.004, 0.12, lx, F + 1.58, lz, 0, 0, 0, 4), IRON);
    put(cone(0.075, 0.07, lx, ly + 0.13, lz), IRON);
    put(cyl(0.06, 0.065, 0.025, lx, ly - 0.06, lz), IRON);
    if (!lo) for (const cx of [-0.045, 0.045]) for (const cz of [-0.045, 0.045]) put(box(0.01, 0.15, 0.01, lx + cx, ly + 0.02, lz + cz), IRON);
    putter(group, bulbMat, 0)(cyl(0.042, 0.042, 0.13, lx, ly + 0.02, lz), 0xffffff);

    if (!lo) { // firewood stacked against the front wall, right of the door
      for (let row = 0; row < 3; row++) {
        for (let i = 0; i < 3 - row; i++) {
          put(cyl(0.07, 0.07, 1.4, 2.3, F + 0.07 + row * 0.12, 2.86 + i * 0.14 + row * 0.07, 0, 0, Math.PI / 2), shade(0x5a3a24, rnd, 0.12));
        }
      }
    }
    if (hi) { // a wash bucket
      put(cyl(0.12, 0.1, 0.22, -1.4, F + 0.11, 4.1), 0x8a6a4a);
      for (const y of [0.05, 0.17]) put(cyl(0.123, 0.123, 0.015, -1.4, F + y, 4.1), IRON);
    }
  }

  // ── main roof (cut away) ───────────────────────────────────────────────────
  interface Slope { zr: number; yr: number; a: number; dir: number }
  const onSlope = (g: THREE.BufferGeometry, u: number, s: number, h: number, sl: Slope, tilt = 0): THREE.BufferGeometry => {
    const sa = Math.sin(sl.a), ca = Math.cos(sl.a);
    return at(g, u, sl.yr - s * sa + h * ca, sl.zr + sl.dir * (s * ca + h * sa), sl.dir * (sl.a - tilt));
  };
  const roofSkin = (parent: THREE.Object3D, sl: Slope, L: number, hx: number, th: number): void => {
    const p = putter(parent, vcMat, INK);
    if (florida && tinMat) {
      const t = putter(parent, tinMat, INK);
      t(onSlope(new THREE.BoxGeometry(2 * hx, th, L), 0, L / 2, -th / 2, sl), 0xffffff);
      const step = lo ? 0.9 : 0.45;
      for (let u = -hx + 0.2; u < hx - 0.1; u += step) t(onSlope(new THREE.BoxGeometry(0.035, 0.05, L), u, L / 2, 0.02, sl), 0xffffff);
    } else {
      p(onSlope(new THREE.BoxGeometry(2 * hx, th, L), 0, L / 2, -th / 2, sl), P.roofDark);
      // cedar shakes, eave course first; each course tilted so its butt stands proud of the one below
      for (let c = 0; ; c++) {
        const sc = L - c * 0.27;
        if (sc - 0.38 < -0.06) break;
        if (lo) {
          p(onSlope(new THREE.BoxGeometry(2 * hx, 0.035, 0.38), 0, sc - 0.19, 0.03, sl, 0.1), c % 2 ? P.roof : P.roofDark);
          continue;
        }
        let u = -hx - rnd() * 0.15;
        while (u < hx) {
          const w = Math.min(0.18 + rnd() * 0.14, hx - u);
          if (w > 0.04) p(onSlope(new THREE.BoxGeometry(w - 0.015, 0.035, 0.38), u + w / 2, sc - 0.19, 0.03, sl, 0.1), shade(rnd() < 0.5 ? P.roof : P.roofDark, rnd, 0.08));
          u += w;
        }
      }
    }
  };
  const trimC = florida ? P.trim : P.woodDark;
  for (const dir of [1, -1]) {
    const sl: Slope = { zr: 0, yr: ROOF_TOP, a: ROOF_A, dir };
    roofSkin(roof, sl, ROOF_L, ROOF_HX, ROOF_TH);
    for (const side of [-1, 1]) rput(onSlope(new THREE.BoxGeometry(0.07, 0.2, ROOF_L + 0.02), side * (ROOF_HX + 0.035), ROOF_L / 2, -0.06, sl), trimC);
    rput(onSlope(new THREE.BoxGeometry(2 * ROOF_HX + 0.14, 0.18, 0.05), 0, ROOF_L - 0.025, -0.07, sl), trimC);
  }
  if (florida && tinMat) putter(roof, tinMat, INK)(box(2 * ROOF_HX + 0.04, 0.05, 0.36, 0, ROOF_TOP + 0.01, 0), 0xffffff);
  else rput(box(2 * ROOF_HX + 0.04, 0.1, 0.24, 0, ROOF_TOP + 0.03, 0), P.woodDark);
  // gables
  {
    const tri = new THREE.Shape();
    tri.moveTo(-HZ, WT);
    tri.lineTo(HZ, WT);
    tri.lineTo(0, RY);
    tri.closePath();
    const gc = florida ? P.wall : 0x7a5a3a, bc = florida ? P.batten : 0x5e4430;
    for (const side of [-1, 1]) {
      const g = new THREE.ExtrudeGeometry(tri, { depth: 0.2, bevelEnabled: false });
      g.rotateY(-Math.PI / 2);
      g.translate(side > 0 ? HX : -IX, 0, 0);
      rput(g, gc);
      for (let z = -HZ + 0.2; z < HZ - 0.15; z += lo ? 0.72 : 0.36) {
        const h = RY - (Math.abs(z) * (RY - WT)) / HZ - WT - 0.06;
        if (h < 0.1) continue;
        rput(box(0.025, h, 0.05, side * (HX + 0.0125), WT + h / 2, z), bc);
      }
    }
  }

  // ── porch roof (cut away) ──────────────────────────────────────────────────
  {
    const sl: Slope = { zr: HZ, yr: PR_Y0, a: PR_A, dir: 1 };
    roofSkin(porchRoof, sl, PR_L, PR_HX, PR_TH);
    if (florida) {
      pput(onSlope(new THREE.BoxGeometry(2 * PR_HX - 0.1, 0.02, PR_L - 0.12), 0, PR_L / 2, -PR_TH - 0.012, sl), 0x9ccfd3); // haint-blue ceiling
      pput(box(2 * PR_HX - 0.2, 0.14, 0.14, 0, POST_TOP + 0.07, POST_Z), P.trim);
    } else {
      pput(cyl(0.09, 0.09, 2 * PR_HX - 0.1, 0, POST_TOP + 0.07, POST_Z, 0, 0, Math.PI / 2), P.wall);
    }
    pput(onSlope(new THREE.BoxGeometry(2 * PR_HX + 0.1, 0.16, 0.05), 0, PR_L - 0.025, -0.06, sl), trimC);
  }

  // ── the Chest of Wonders, back wall right of the hearth ────────────────────
  const chest = new THREE.Group();
  chest.name = "kgw-chest";
  chest.position.set(CHEST_X, F, CHEST_Z);
  group.add(chest);
  const lid = new THREE.Group();
  lid.name = "kgw-chest-lid";
  lid.position.set(0, 0.43, -0.275); // the back hinge line
  chest.add(lid);
  {
    const cp = putter(chest, vcMat, 0.012), lp = putter(lid, vcMat, 0.012), gp = putter(chest, chestGlowMat, 0);
    cp(rbox(0.94, 0.05, 0.59, 0.015, 0, 0.025, 0), P.woodDark);
    cp(rbox(0.9, 0.38, 0.55, 0.02, 0, 0.23, 0), CHEST_WOOD);
    for (const y of [0.16, 0.29]) cp(box(0.84, 0.008, 0.004, 0, y, 0.2765), P.woodDark);
    for (const x of [-0.3, 0.3]) cp(box(0.06, 0.4, 0.57, x, 0.225, 0), IRON);
    cp(box(0.92, 0.035, 0.57, 0, 0.4, 0), IRON);
    for (const sx of [-1, 1]) for (const sy of [0.07, 0.37]) for (const sz of [-1, 1]) cp(rbox(0.08, 0.08, 0.08, 0.015, sx * 0.43, sy, sz * 0.255), BRASS);
    cp(rbox(0.11, 0.13, 0.02, 0.008, 0, 0.27, 0.283), BRASS);
    gp(at(new THREE.CircleGeometry(0.016, 10), 0, 0.285, 0.2935), 0xffffff);
    gp(at(new THREE.PlaneGeometry(0.012, 0.04), 0, 0.26, 0.2935), 0xffffff);
    // The seam: light leaking from the gap under the lid; its top face is the glowing hoard once the lid opens.
    gp(box(0.88, 0.016, 0.53, 0, 0.425, 0), 0xffffff);
    const curve = lo ? 3 : 6;
    cp(at(new THREE.ExtrudeGeometry(starShape(0.065, 0.028, 5), { depth: 0.014, bevelEnabled: false, curveSegments: curve }), 0, 0.13, 0.272), BRASS);
    const leaf = new THREE.Shape();
    leaf.moveTo(0, -0.06);
    leaf.quadraticCurveTo(0.035, 0, 0, 0.06);
    leaf.quadraticCurveTo(-0.035, 0, 0, -0.06);
    for (const s of [-1, 1]) cp(at(new THREE.ExtrudeGeometry(leaf, { depth: 0.01, bevelEnabled: false, curveSegments: curve }), s * 0.17, 0.13, 0.272, 0, 0, s * 1.1), CHEST_CARVE);
    for (const x of [-0.3, 0.3]) cp(cyl(0.018, 0.018, 0.1, x, 0.43, -0.28, 0, 0, Math.PI / 2, 8), IRON);
    if (!lo) {
      for (const s of [-1, 1]) {
        const h = new THREE.TorusGeometry(0.05, 0.008, 4, 8, Math.PI);
        h.rotateZ(Math.PI);
        h.rotateY(Math.PI / 2);
        cp(at(h, s * 0.46, 0.3, 0), IRON);
        cp(box(0.012, 0.03, 0.12, s * 0.455, 0.3, 0), BRASS);
      }
    }
    const domeSeg = lo ? 8 : 16, domeY = 0.18 / 0.275;
    lp(box(0.9, 0.02, 0.55, 0, 0.01, 0.275), P.woodDark);
    const dome = new THREE.CylinderGeometry(0.275, 0.275, 0.9, domeSeg, 1, false, 0, Math.PI);
    dome.rotateZ(Math.PI / 2);
    dome.scale(1, domeY, 1);
    dome.translate(0, 0, 0.275);
    lp(dome, CHEST_WOOD);
    for (const x of [-0.3, 0.3]) {
      const b = new THREE.CylinderGeometry(0.284, 0.284, 0.06, domeSeg, 1, false, 0, Math.PI);
      b.rotateZ(Math.PI / 2);
      b.scale(1, domeY, 1);
      b.translate(x, 0, 0.275);
      lp(b, IRON);
    }
    lp(box(0.92, 0.03, 0.02, 0, 0.015, 0.555), IRON);
    lp(box(0.92, 0.03, 0.02, 0, 0.015, -0.005), IRON);
    for (const sx of [-1, 1]) for (const z of [0.03, 0.52]) lp(rbox(0.07, 0.07, 0.07, 0.012, sx * 0.43, 0.035, z), BRASS);
    lp(box(0.07, 0.1, 0.015, 0, -0.03, 0.562), BRASS); // hasp over the keyhole plate
  }

  flush();
  chest.traverse((c) => { if ((c as THREE.Mesh).isMesh) c.userData.kgwChest = true; });

  // ── footprints ─────────────────────────────────────────────────────────────
  const bounds: KgwBox = { minX: -IX + 0.25, maxX: IX - 0.25, minZ: -IZ + 0.25, maxZ: IZ - 0.25 };
  const colliders: KgwBox[] = [
    { minX: 2.15, maxX: IX, minZ: -IZ, maxZ: -0.8 }, // bed
    { minX: 1.7, maxX: 2.7, minZ: 0.38, maxZ: 2.22 }, // table and both chairs
    { minX: -2.85, maxX: -0.28, minZ: -IZ, maxZ: -1.38 }, // stove or fireplace hearth, with the woodpile
    footprint(ROCKER_X, ROCKER_Z, ROCKER_YAW, 0.27, 0.42), // rocking chair
    { minX: -IX, maxX: -2.88, minZ: -2.47, maxZ: -1.33 }, // bookshelf
    { minX: -IX, maxX: -2.73, minZ: 0.33, maxZ: 2.32 }, // counter
    { minX: CHEST_X - 0.47, maxX: CHEST_X + 0.47, minZ: -IZ, maxZ: CHEST_Z + 0.3 }, // chest, lid swing included
  ];

  // ── state ──────────────────────────────────────────────────────────────────
  let openTarget = 0;
  let openT = 0;
  let glow = 0;

  return {
    group,
    style: o.style,
    floorY: F,
    bounds,
    colliders,
    surfaces,
    doorInside: new THREE.Vector3(0, F, 2.0),
    porchSpot: new THREE.Vector3(0, F, 4.2),
    chest,
    setCutaway(on: boolean): void {
      front.visible = !on;
      roof.visible = !on;
      porchRoof.visible = !on;
    },
    setChestOpen(open: boolean): void {
      openTarget = open ? 1 : 0;
    },
    setChestGlow(level: number): void {
      glow = Math.min(1, Math.max(0, level));
      chestGlowMat.color.copy(GLOW_DARK).lerp(GLOW_HOT, glow);
    },
    update(tSec: number, dt: number, motion: boolean): void {
      const n1 = motion ? kit.noise1(tSec * 6.1) : 0;
      const n2 = motion ? kit.noise1(tSec * 15.7 + 3.1) : 0;
      const f = 0.86 + 0.1 * n1 + 0.05 * n2;
      fireLight.intensity = FIRE_I * f;
      fireMat.color.setScalar(0.8 + 0.3 * f);
      if (flame) {
        flame.scale.set(1 + 0.06 * n2, 0.85 + 0.25 * (0.5 + 0.5 * n1), 1 + 0.06 * n2);
        flame.rotation.y = 0.15 * n2;
      }
      if (lampLight) lampLight.intensity = LAMP_I * (0.95 + 0.04 * n2);
      if (openT !== openTarget) {
        if (motion) {
          const step = Math.max(0, dt) / 0.9;
          openT = openTarget > openT ? Math.min(openTarget, openT + step) : Math.max(openTarget, openT - step);
        } else openT = openTarget;
        lid.rotation.x = -CHEST_OPEN * kit.ease.inOut(openT);
      }
      if (glow > 0 && motion) chestGlowMat.color.copy(GLOW_DARK).lerp(GLOW_HOT, glow * (0.92 + 0.08 * Math.sin(tSec * 2.2)));
    },
    dispose(): void {
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      for (const t of texs) t.dispose();
      fireLight.dispose();
      lampLight?.dispose();
    },
  };
}
