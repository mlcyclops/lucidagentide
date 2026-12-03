// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_image_fit.ts - P-WORLDS.KG5 (ADR-0711): the pure image math behind the Knowledge World's picture
// frames (no DOM). coverRect is the part of a source image a frame shows (centered cover crop, then the user's zoom and
// pan); clampPan / clampZoom / panBy keep the crop view's state in range while dragging; fitInside sizes a box of an
// aspect inside an area; floodFill is the paint pad's bounded scanline fill.

export interface Size { w: number; h: number }
export interface Pan { x: number; y: number }
export interface SrcRect { sx: number; sy: number; sw: number; sh: number }

/** The crop view's zoom range (1 = the plain cover crop). */
export const ZOOM_MIN = 1;
export const ZOOM_MAX = 8;

const clamp = (v: number, lo: number, hi: number): number => (Number.isFinite(v) ? Math.min(hi, Math.max(lo, v)) : lo + (hi - lo) / 2);

/** A pan with each axis kept in -1..1 (a non-finite axis reads as centered, 0). */
export function clampPan(pan: Pan): Pan {
  return { x: clamp(pan.x, -1, 1), y: clamp(pan.y, -1, 1) };
}

/** A zoom kept in ZOOM_MIN..ZOOM_MAX (a non-finite zoom reads as ZOOM_MIN). */
export function clampZoom(zoom: number): number {
  return Number.isFinite(zoom) ? Math.min(ZOOM_MAX, Math.max(ZOOM_MIN, zoom)) : ZOOM_MIN;
}

/** The source rect that covers a target aspect, centered, after a user zoom (>=1) and pan (-1..1 each axis).
 *  Pan -1 shows the left (top) edge, 1 the right (bottom) edge. */
export function coverRect(src: Size, aspect: number, zoom: number, pan: Pan): SrcRect {
  const a = aspect > 0 && Number.isFinite(aspect) ? aspect : 1;
  const z = clampZoom(zoom);
  const p = clampPan(pan);
  let sw: number, sh: number;
  if (src.w / src.h > a) { sh = src.h; sw = src.h * a; } else { sw = src.w; sh = src.w / a; }
  sw /= z;
  sh /= z;
  const sx = ((src.w - sw) / 2) * (1 + p.x);
  const sy = ((src.h - sh) / 2) * (1 + p.y);
  return { sx, sy, sw, sh };
}

/** The pan after dragging the picture by (dx, dy) screen pixels in a crop view `view` big: the picture follows the
 *  pointer. An axis with nothing to pan into (the crop spans the whole source) stays at 0. */
export function panBy(src: Size, aspect: number, zoom: number, pan: Pan, dx: number, dy: number, view: Size): Pan {
  const r = coverRect(src, aspect, zoom, { x: 0, y: 0 });
  const freeX = src.w - r.sw;
  const freeY = src.h - r.sh;
  const p = clampPan(pan);
  const nx = freeX > 1e-6 && view.w > 0 ? p.x - (dx * (r.sw / view.w) * 2) / freeX : 0;
  const ny = freeY > 1e-6 && view.h > 0 ? p.y - (dy * (r.sh / view.h) * 2) / freeY : 0;
  return clampPan({ x: nx, y: ny });
}

/** The biggest box of `aspect` that fits inside `area` (each side at least 1). */
export function fitInside(aspect: number, area: Size): Size {
  const a = aspect > 0 && Number.isFinite(aspect) ? aspect : 1;
  const w = Math.max(1, area.w);
  const h = Math.max(1, area.h);
  return w / h > a ? { w: Math.max(1, h * a), h } : { w, h: Math.max(1, w / a) };
}

export interface Pixels { width: number; height: number; data: Uint8ClampedArray }

/** Fill the region of pixels around (x0, y0) that match the seed's color within `tol` (per channel, RGBA) with an
 *  opaque `rgb`. Iterative scanline fill: every pixel is visited at most once, so the work is bounded by the image
 *  size. Returns how many pixels were painted (0 when the seed is outside or already that color). */
export function floodFill(img: Pixels, x0: number, y0: number, rgb: readonly [number, number, number], tol: number): number {
  const { width: w, height: h, data } = img;
  const sx = Math.floor(x0), sy = Math.floor(y0);
  if (sx < 0 || sy < 0 || sx >= w || sy >= h) return 0;
  const i0 = (sy * w + sx) * 4;
  const tr = data[i0]!, tg = data[i0 + 1]!, tb = data[i0 + 2]!, ta = data[i0 + 3]!;
  const [fr, fg, fb] = rgb;
  if (tr === fr && tg === fg && tb === fb && ta === 255) return 0;
  const t = Math.max(0, tol);
  const seen = new Uint8Array(w * h);
  const match = (p: number): boolean => {
    if (seen[p]) return false;
    const i = p * 4;
    return Math.abs(data[i]! - tr) <= t && Math.abs(data[i + 1]! - tg) <= t && Math.abs(data[i + 2]! - tb) <= t && Math.abs(data[i + 3]! - ta) <= t;
  };
  const stack: number[] = [sx, sy];
  let painted = 0;
  while (stack.length) {
    const y = stack.pop()!;
    const x = stack.pop()!;
    const row = y * w;
    if (!match(row + x)) continue;
    let l = x, r = x;
    while (l > 0 && match(row + l - 1)) l--;
    while (r < w - 1 && match(row + r + 1)) r++;
    for (let i = l; i <= r; i++) {
      const p = row + i;
      seen[p] = 1;
      const k = p * 4;
      data[k] = fr; data[k + 1] = fg; data[k + 2] = fb; data[k + 3] = 255;
    }
    painted += r - l + 1;
    for (const ny of [y - 1, y + 1]) {
      if (ny < 0 || ny >= h) continue;
      const nrow = ny * w;
      let inRun = false;
      for (let i = l; i <= r; i++) {
        if (match(nrow + i)) {
          if (!inRun) { stack.push(i, ny); inRun = true; }
        } else inRun = false;
      }
    }
  }
  return painted;
}
