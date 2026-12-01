// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_noise.ts - P-WORLDS.KG2 (ADR-0706): the GLSL noise the Knowledge World's procedural materials
// share (water ripples, bark, foliage, ground, cabin wood, stone and tin). Pure strings, prepended to a shader once.
//
// `srdnoise` is ported from webgl-noise (psrdnoise2D.glsl, https://github.com/stegu/webgl-noise), Copyright (c) 2016
// Stefan Gustavson, MIT; `snoise3` from webgl-noise noise3D.glsl, Copyright (C) 2011 Ashima Arts, MIT (Ian McEwan,
// maintained by Stefan Gustavson). Both license texts are in THIRD-PARTY-NOTICES.md. The value noise, fbm, ridged and
// Worley helpers are first-party.
//
// Every function name carries the `kgw` prefix so a chunk can sit beside three.js's own shader chunks without clashing.

/** 2D helpers: hash, value noise, fbm, ridged fbm, Worley (F1 and the cell's hash), and Gustavson's rotating-gradient
 *  simplex noise with analytic derivatives (`kgwSrd(p, rot)` returns vec3(value, d/dx, d/dy), value about -1..1). */
export const NOISE_GLSL = /* glsl */ `
float kgwHash12(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.x + p3.y) * p3.z);
}
vec2 kgwHash22(vec2 p) {
  vec3 p3 = fract(vec3(p.xyx) * vec3(0.1031, 0.1030, 0.0973));
  p3 += dot(p3, p3.yzx + 33.33);
  return fract((p3.xx + p3.yz) * p3.zy);
}
float kgwNoise(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  vec2 u = f * f * (3.0 - 2.0 * f);
  float a = kgwHash12(i), b = kgwHash12(i + vec2(1.0, 0.0)), c = kgwHash12(i + vec2(0.0, 1.0)), d = kgwHash12(i + vec2(1.0, 1.0));
  return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}
float kgwFbm(vec2 p, int oct) {
  float s = 0.0, a = 0.5;
  for (int i = 0; i < 8; i++) {
    if (i >= oct) break;
    s += a * kgwNoise(p);
    p = mat2(1.6, 1.2, -1.2, 1.6) * p + 17.3;
    a *= 0.5;
  }
  return s;
}
float kgwRidged(vec2 p, int oct) {
  float s = 0.0, a = 0.55;
  for (int i = 0; i < 8; i++) {
    if (i >= oct) break;
    float n = 1.0 - abs(kgwNoise(p) * 2.0 - 1.0);
    s += a * n * n;
    p = mat2(1.7, 1.1, -1.1, 1.7) * p + 9.1;
    a *= 0.5;
  }
  return s;
}
// x: distance to the nearest feature point, y: that cell's hash (0..1)
vec2 kgwWorley(vec2 p) {
  vec2 i = floor(p), f = fract(p);
  float best = 9.0, id = 0.0;
  for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) {
    vec2 g = vec2(float(x), float(y));
    vec2 o = kgwHash22(i + g);
    vec2 d = g + o - f;
    float dd = dot(d, d);
    if (dd < best) { best = dd; id = kgwHash12(i + g + 7.7); }
  }
  return vec2(sqrt(best), id);
}

// --- webgl-noise srdnoise (Stefan Gustavson, MIT), renamed and with float overloads of its helpers ---
vec3 kgwMod289(vec3 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
float kgwMod289f(float x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
float kgwPermutef(float x) { return kgwMod289f(((x * 34.0) + 10.0) * x); }
vec2 kgwRgrad2(vec2 p, float rot) {
  float u = kgwPermutef(kgwPermutef(p.x) + p.y) * 0.0243902439 + rot;
  u = fract(u) * 6.28318530718;
  return vec2(cos(u), sin(u));
}
vec3 kgwSrd(vec2 pos, float rot) {
  pos.y += 0.001;
  vec2 uv = vec2(pos.x + pos.y * 0.5, pos.y);
  vec2 i0 = floor(uv);
  vec2 f0 = fract(uv);
  vec2 i1 = (f0.x > f0.y) ? vec2(1.0, 0.0) : vec2(0.0, 1.0);
  vec2 p0 = vec2(i0.x - i0.y * 0.5, i0.y);
  vec2 p1 = vec2(p0.x + i1.x - i1.y * 0.5, p0.y + i1.y);
  vec2 p2 = vec2(p0.x + 0.5, p0.y + 1.0);
  vec2 d0 = pos - p0;
  vec2 d1 = pos - p1;
  vec2 d2 = pos - p2;
  vec3 x = vec3(p0.x, p1.x, p2.x);
  vec3 y = vec3(p0.y, p1.y, p2.y);
  vec3 iuw = kgwMod289(x + 0.5 * y);
  vec3 ivw = kgwMod289(y);
  vec2 g0 = kgwRgrad2(vec2(iuw.x, ivw.x), rot);
  vec2 g1 = kgwRgrad2(vec2(iuw.y, ivw.y), rot);
  vec2 g2 = kgwRgrad2(vec2(iuw.z, ivw.z), rot);
  vec3 w = vec3(dot(g0, d0), dot(g1, d1), dot(g2, d2));
  vec3 t = 0.8 - vec3(dot(d0, d0), dot(d1, d1), dot(d2, d2));
  vec3 dtdx = -2.0 * vec3(d0.x, d1.x, d2.x);
  vec3 dtdy = -2.0 * vec3(d0.y, d1.y, d2.y);
  if (t.x < 0.0) { dtdx.x = 0.0; dtdy.x = 0.0; t.x = 0.0; }
  if (t.y < 0.0) { dtdx.y = 0.0; dtdy.y = 0.0; t.y = 0.0; }
  if (t.z < 0.0) { dtdx.z = 0.0; dtdy.z = 0.0; t.z = 0.0; }
  vec3 t2 = t * t;
  vec3 t4 = t2 * t2;
  vec3 t3 = t2 * t;
  float n = dot(t4, w);
  vec2 dn0 = t4.x * g0 + vec2(dtdx.x, dtdy.x) * 4.0 * t3.x * w.x;
  vec2 dn1 = t4.y * g1 + vec2(dtdx.y, dtdy.y) * 4.0 * t3.y * w.y;
  vec2 dn2 = t4.z * g2 + vec2(dtdx.z, dtdy.z) * 4.0 * t3.z * w.z;
  return 11.0 * vec3(n, dn0 + dn1 + dn2);
}
`;

/** 3D simplex noise, about -1..1 (webgl-noise noise3D.glsl, Ashima Arts, MIT). Needs NOISE_GLSL before it. */
export const NOISE3_GLSL = /* glsl */ `
vec4 kgwMod289v4(vec4 x) { return x - floor(x * (1.0 / 289.0)) * 289.0; }
vec4 kgwPermute4(vec4 x) { return kgwMod289v4(((x * 34.0) + 10.0) * x); }
vec4 kgwTaylorInvSqrt(vec4 r) { return 1.79284291400159 - 0.85373472095314 * r; }
float kgwSnoise3(vec3 v) {
  const vec2 C = vec2(1.0 / 6.0, 1.0 / 3.0);
  const vec4 D = vec4(0.0, 0.5, 1.0, 2.0);
  vec3 i = floor(v + dot(v, C.yyy));
  vec3 x0 = v - i + dot(i, C.xxx);
  vec3 g = step(x0.yzx, x0.xyz);
  vec3 l = 1.0 - g;
  vec3 i1 = min(g.xyz, l.zxy);
  vec3 i2 = max(g.xyz, l.zxy);
  vec3 x1 = x0 - i1 + C.xxx;
  vec3 x2 = x0 - i2 + C.yyy;
  vec3 x3 = x0 - D.yyy;
  i = kgwMod289(i);
  vec4 p = kgwPermute4(kgwPermute4(kgwPermute4(i.z + vec4(0.0, i1.z, i2.z, 1.0)) + i.y + vec4(0.0, i1.y, i2.y, 1.0)) + i.x + vec4(0.0, i1.x, i2.x, 1.0));
  float n_ = 0.142857142857;
  vec3 ns = n_ * D.wyz - D.xzx;
  vec4 j = p - 49.0 * floor(p * ns.z * ns.z);
  vec4 x_ = floor(j * ns.z);
  vec4 y_ = floor(j - 7.0 * x_);
  vec4 x = x_ * ns.x + ns.yyyy;
  vec4 y = y_ * ns.x + ns.yyyy;
  vec4 h = 1.0 - abs(x) - abs(y);
  vec4 b0 = vec4(x.xy, y.xy);
  vec4 b1 = vec4(x.zw, y.zw);
  vec4 s0 = floor(b0) * 2.0 + 1.0;
  vec4 s1 = floor(b1) * 2.0 + 1.0;
  vec4 sh = -step(h, vec4(0.0));
  vec4 a0 = b0.xzyw + s0.xzyw * sh.xxyy;
  vec4 a1 = b1.xzyw + s1.xzyw * sh.zzww;
  vec3 q0 = vec3(a0.xy, h.x);
  vec3 q1 = vec3(a0.zw, h.y);
  vec3 q2 = vec3(a1.xy, h.z);
  vec3 q3 = vec3(a1.zw, h.w);
  vec4 norm = kgwTaylorInvSqrt(vec4(dot(q0, q0), dot(q1, q1), dot(q2, q2), dot(q3, q3)));
  q0 *= norm.x; q1 *= norm.y; q2 *= norm.z; q3 *= norm.w;
  vec4 m = max(0.5 - vec4(dot(x0, x0), dot(x1, x1), dot(x2, x2), dot(x3, x3)), 0.0);
  m = m * m;
  return 105.0 * dot(m * m, vec4(dot(q0, x0), dot(q1, x1), dot(q2, x2), dot(q3, x3)));
}
`;

/** Screen-space bump: perturb a view-space normal by the screen derivatives of a height `h` (any procedural height
 *  evaluated once per fragment). `surfPos` is the view-space position (-vViewPosition in three's chunks). */
export const BUMP_GLSL = /* glsl */ `
vec3 kgwBump(vec3 surfPos, vec3 n, float h, float scale) {
  vec3 dpx = dFdx(surfPos), dpy = dFdy(surfPos);
  float dhx = dFdx(h) * scale, dhy = dFdy(h) * scale;
  vec3 r1 = cross(dpy, n), r2 = cross(n, dpx);
  float det = dot(dpx, r1);
  vec3 grad = sign(det) * (dhx * r1 + dhy * r2);
  return normalize(abs(det) * n - grad);
}
`;
