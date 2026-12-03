// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_props.ts - P-WORLDS.KG1 (ADR-0705): the Knowledge World's collectibles, the curios a user finds
// among the banyan limbs and sets out in the cabin. Every id has its own small procedural model, built lazily on
// request with the shared world kit (toon materials, ink outlines, merged geometry) and normalized so it rests on y 0,
// centered on x/z, front toward +Z, its largest side between 0.28 and 0.55 (table size beside a 1.1 tall avatar).

import * as THREE from "three";
import type { KgwPart, KgwPropDef, KgwPropOptions, KgwPropTheme, KgwRarity } from "./kgw_parts.ts";
import type { PerfTier } from "./perf_tier.ts";
import type { WorldKit } from "./viz_world_api.ts";

const def = (id: string, label: string, rarity: KgwRarity, theme: KgwPropTheme, blurb: string): KgwPropDef =>
  ({ id, label, blurb, rarity, theme });

/** The built-in collectibles. Ids are saved in collections: never rename or reuse one. */
export const KGW_PROPS: readonly KgwPropDef[] = [
  // lake
  def("fishing-lure", "Lucky Crankbait Lure", "uncommon", "lake", "A painted lure that once fooled the biggest bass in the whole lake."),
  def("red-bobber", "Red and White Bobber", "common", "lake", "It bobs, it dips, and every dip feels like a story starting."),
  def("tackle-box", "Green Tackle Box", "common", "lake", "Hooks, sinkers and a secret pocket of pure fishing optimism."),
  def("cane-pole", "Cane Fishing Pole", "common", "lake", "A bamboo pole for lazy afternoons on the dock."),
  def("gator-tooth", "Gold-Capped Gator Tooth", "rare", "lake", "A gift from the oldest gator, set in gold for good luck."),
  def("turtle-shell", "Old Turtle Shell", "uncommon", "lake", "Shed by a turtle who swam slow and saw everything."),
  def("conch-shell", "Pink Conch Shell", "uncommon", "lake", "Hold it close and you can hear a faraway shore."),
  def("cypress-knee", "Cypress Knee", "common", "lake", "A knobby knee from a cypress that stands with its feet in the lake."),
  def("cattail-bundle", "Cattail Bundle", "common", "lake", "Fuzzy brown cattails tied with twine, picked at the water's edge."),
  def("frog-figurine", "Lily Pad Frog", "common", "lake", "A cheerful frog who keeps watch on the lily pads at night."),
  def("heron-feather", "Blue Heron Feather", "uncommon", "lake", "Dropped by a heron that fishes the shallows at dawn."),
  def("minnow-bucket", "Minnow Bucket", "common", "lake", "A tin bucket of bait minnows still swimming tiny circles."),
  def("moon-pearl-oyster", "Moon Pearl Oyster", "rare", "lake", "An oyster that opens only for the full moon and its glowing pearl."),
  // cabin
  def("mason-jar-lantern", "Mason Jar Lantern", "uncommon", "cabin", "A candle in a jar, the warmest light on the porch."),
  def("oil-lamp", "Brass Oil Lamp", "rare", "cabin", "Its steady flame has lit a hundred late-night reading sessions."),
  def("cast-iron-skillet", "Cast-Iron Skillet", "common", "cabin", "Seasoned by years of breakfasts, with one egg sizzling right now."),
  def("quilt-stack", "Patchwork Quilt Stack", "common", "cabin", "Folded quilts stitched from every shirt the family wore out."),
  def("banjo", "Front Porch Banjo", "uncommon", "cabin", "Five strings and a whole lot of front porch evenings."),
  def("harmonica", "Pocket Harmonica", "common", "cabin", "Small enough for a pocket, big enough for a lonesome tune."),
  def("moonshine-jug", "Stoneware Jug", "common", "cabin", "A triple-X jug that now holds nothing stronger than sweet tea."),
  def("rocking-horse", "Wooden Rocking Horse", "uncommon", "cabin", "Carved by hand and worn smooth by many happy riders."),
  def("cuckoo-clock", "Mantel Cuckoo Clock", "rare", "cabin", "Every few seconds a little bird pops out to say hello."),
  def("tea-kettle", "Blue Enamel Kettle", "common", "cabin", "It whistles a cheerful note whenever the water is ready."),
  def("candle-stub", "Candle Stub", "common", "cabin", "Burned low on long nights of thinking, and still glowing."),
  def("rag-doll", "Yarn-Haired Rag Doll", "common", "cabin", "Button eyes, yarn hair and a stitched smile that never fades."),
  def("honey-pot", "Honey Pot", "common", "cabin", "Wildflower honey from bees that nest in the old oak."),
  // forest
  def("acorn", "Big Acorn", "common", "forest", "Every mighty oak starts as a small nut that holds its ground."),
  def("pinecone", "Longleaf Pinecone", "common", "forest", "A pinecone from the tallest pine, scales open to the stars."),
  def("mushroom-cluster", "Toadstool Log", "common", "forest", "Red-capped toadstools on a mossy log, a fairy's favorite seat."),
  def("potted-fern", "Potted Fern", "common", "forest", "A fern dug from the shady grove, still unrolling new fronds."),
  def("birch-canoe", "Birch Bark Canoe", "uncommon", "forest", "A tiny canoe built for paddling across a puddle-sized lake."),
  def("owl-figurine", "Barn Owl Figurine", "uncommon", "forest", "A wise little owl who asks who, who is still awake."),
  def("deer-antler", "Shed Deer Antler", "uncommon", "forest", "Dropped in the woods by a buck who will grow a bigger one."),
  def("walking-stick", "Carved Walking Stick", "common", "forest", "Whittled from hickory for long walks and short shortcuts."),
  def("hornet-nest", "Empty Hornet Nest", "uncommon", "forest", "A paper palace the hornets left behind for good."),
  def("robin-nest", "Robin's Nest", "common", "forest", "Three sky-blue eggs tucked in a nest of twigs and grass."),
  def("carved-bear", "Whittled Bear", "uncommon", "forest", "A wooden bear proudly holding the fish it caught."),
  def("geode", "Amethyst Geode", "rare", "forest", "Plain rock outside, a glowing purple cave inside."),
  def("golden-acorn", "Golden Acorn", "legendary", "forest", "Legend says the first banyan grew from this shining seed."),
  // night
  def("firefly-jar", "Jar of Fireflies", "rare", "night", "Fireflies borrowed for one evening, blinking their little hellos."),
  def("crescent-charm", "Crescent Moon Charm", "uncommon", "night", "A slice of moonlight that sways gently on its string."),
  def("star-lantern", "Paper Star Lantern", "rare", "night", "A many-pointed star lantern that turns slowly as it glows."),
  def("wind-chime", "Silver Wind Chime", "uncommon", "night", "It sings softly whenever the night breeze drifts through."),
  def("dreamcatcher", "Dreamcatcher", "uncommon", "night", "It catches the bad dreams and lets the good ones through."),
  def("constellation-globe", "Constellation Globe", "rare", "night", "The whole night sky, small enough to turn with one finger."),
  def("glowing-moth", "Glowing Luna Moth", "rare", "night", "A pale green moth with wings that shine like moonlit leaves."),
  def("wisp-orb", "Will-o'-Wisp Orb", "legendary", "night", "A wandering swamp light that finally found a home."),
  def("moonflower", "Potted Moonflower", "common", "night", "A flower that opens only after the sun goes down."),
  def("bat-figurine", "Little Bat Figurine", "common", "night", "A friendly bat who eats mosquitoes and keeps the porch cozy."),
  def("tin-star", "Punched Tin Star", "common", "night", "Light peeks through its holes like a sky full of stars."),
  def("sleepy-cat", "Sleepy Cat", "common", "night", "A curled-up cat dreaming of fireflies it will never catch."),
  def("moonstone", "Moonstone on a Pillow", "uncommon", "night", "A smooth stone that keeps a little moonlight inside."),
  // curio
  def("brass-compass", "Brass Compass", "uncommon", "curio", "It always points north, and sometimes toward adventure."),
  def("pocket-watch", "Gold Pocket Watch", "rare", "curio", "It still ticks, and it is never late for anything important."),
  def("spyglass", "Brass Spyglass", "uncommon", "curio", "Look through it to see the far shore up close."),
  def("music-box", "Dancer Music Box", "legendary", "curio", "Wind the key and a tiny dancer twirls to an old lullaby."),
  def("snow-globe", "Cabin Snow Globe", "rare", "curio", "A tiny cabin where it snows every time you look."),
  def("ship-in-bottle", "Ship in a Bottle", "rare", "curio", "Nobody knows how the ship got in, and that is half the fun."),
  def("crystal-ball", "Crystal Ball", "uncommon", "curio", "Mist swirls inside, hinting at what you will learn next."),
  def("hourglass", "Hourglass", "uncommon", "curio", "Golden sand that measures out one thoughtful half-minute."),
  def("old-key", "Old Skeleton Key", "common", "curio", "It opens a door somewhere, and someday you may find it."),
  def("treasure-map", "Treasure Map", "common", "curio", "X marks the spot, somewhere just past the cypress trees."),
  def("ornate-egg", "Jeweled Egg", "legendary", "curio", "An enameled egg set with gems, slowly turning on its stand."),
  def("gramophone", "Gramophone", "uncommon", "curio", "It plays scratchy old records that make the cabin dance."),
  def("tin-robot", "Wind-Up Tin Robot", "common", "curio", "Turn the key and this little robot marches off to learn."),
  // knowledge
  def("book-stack", "Stack of Books", "common", "knowledge", "A pile of favorite books with an apple on top for the teacher."),
  def("rune-book", "Book of Glowing Runes", "legendary", "knowledge", "Its runes rise off the page whenever someone learns something new."),
  def("quill-inkwell", "Quill and Inkwell", "common", "knowledge", "For writing down ideas before they flutter away."),
  def("scroll", "Sealed Scroll", "common", "knowledge", "A rolled scroll sealed with red wax, waiting to be read."),
  def("abacus", "Counting Abacus", "common", "knowledge", "Slide the beads and the numbers line up to help."),
  def("astrolabe", "Brass Astrolabe", "rare", "knowledge", "Old sailors read the stars with it to find their way home."),
  def("brain-coral", "Brain Coral", "uncommon", "knowledge", "A coral that looks like it is thinking very hard."),
  def("lightbulb", "Bright Idea Bulb", "uncommon", "knowledge", "It glows warm whenever a good idea arrives."),
  def("neuron-sculpture", "Neuron Sculpture", "rare", "knowledge", "A glowing nerve cell, with a spark racing down its axon."),
  def("banyan-bonsai", "Banyan Bonsai", "legendary", "knowledge", "A tiny banyan whose glowing leaves mirror your whole knowledge grove."),
  def("chalk-slate", "Chalk Slate", "common", "knowledge", "A school slate with chalk doodles of letters and sums."),
  def("magnifying-glass", "Magnifying Glass", "common", "knowledge", "Every small thing becomes big and interesting up close."),
  def("microscope", "Brass Microscope", "uncommon", "knowledge", "For peeking at the tiny worlds hiding in a drop of lake water."),
];

/** P-WORLDS.KG16 (ADR-0721): curios found while fishing and hunting. Kept apart from KGW_PROPS so the treasure eggs of
 *  existing forests do not change. Ids are saved: never rename or reuse one. */
export const KGW_FIND_PROPS: readonly KgwPropDef[] = [
  def("gold-ring", "Old Gold Ring", "rare", "lake", "Somebody's sweetheart lost it off the dock, and a fish kept it safe all these years."),
  def("silver-dollar", "Old Silver Dollar", "uncommon", "lake", "A heavy old coin that still rings true when you flip it."),
  def("message-bottle", "Message in a Bottle", "rare", "lake", "A rolled-up note sealed tight, waiting a long time for someone to read it."),
  def("golden-scale", "Golden Fish Scale", "legendary", "lake", "Shed by the golden fish they whisper about, it still shimmers like sunrise on the water."),
  def("flint-arrowhead", "Flint Arrowhead", "uncommon", "forest", "Chipped by careful hands long ago, still sharp enough to tell its story."),
  def("turkey-fan", "Turkey Feather Fan", "uncommon", "forest", "A proud gobbler's tail, fanned out and ready to strut."),
  def("lucky-wishbone", "Lucky Wishbone", "common", "forest", "Saved from a campfire supper, waiting for two friends and one big wish."),
  def("boar-tusk", "Boar Tusk Charm", "rare", "forest", "A curved tusk on a beaded cord, worn by the bravest of the woods."),
  def("golden-arrow", "Golden Arrow", "legendary", "forest", "An arrow so true it is said to find its mark before you let it fly."),
  def("hunters-horn", "Hunter's Horn", "rare", "forest", "One long note on this horn and the whole forest knows the hunt went well."),
];

const PI = Math.PI, TAU = PI * 2, H = PI / 2;
const INK_W = 0.01;
const MIN_SIDE = 0.28, MAX_SIDE = 0.55;
const WOOD = "#8b5a33", WOOD_D = "#5a3820", WOOD_L = "#c48d58", BRASS = "#d6a446", GOLD = "#f3c24f", INKC = "#1c1a22";

type Geo = THREE.BufferGeometry;
type Anim = (t: number, dt: number) => void;
type Builder = (b: P) => Anim | void;

// Build-time scratch (props are built one at a time; update() never touches these).
const UP = new THREE.Vector3(0, 1, 0), ONE = new THREE.Vector3(1, 1, 1);
const _e = new THREE.Euler(), _q = new THREE.Quaternion(), _p = new THREE.Vector3(), _s = new THREE.Vector3();
const _m = new THREE.Matrix4(), _a = new THREE.Vector3(), _b = new THREE.Vector3(), _d = new THREE.Vector3(), _v = new THREE.Vector3();

/** Bake scale, then XYZ rotation, then translation into a geometry. */
function xf(g: Geo, x = 0, y = 0, z = 0, rx = 0, ry = 0, rz = 0, sx = 1, sy = sx, sz = sx): Geo {
  _p.set(x, y, z);
  _q.setFromEuler(_e.set(rx, ry, rz));
  _s.set(sx, sy, sz);
  return g.applyMatrix4(_m.compose(_p, _q, _s));
}

/** Turn a geometry's +Y toward (nx, ny, nz), then move it to (x, y, z). */
function aim(g: Geo, x: number, y: number, z: number, nx: number, ny: number, nz: number): Geo {
  _d.set(nx, ny, nz).normalize();
  _q.setFromUnitVectors(UP, _d);
  _p.set(x, y, z);
  return g.applyMatrix4(_m.compose(_p, _q, ONE));
}

/** Move every vertex through `fn`, then reshade. */
function warp(g: Geo, fn: (v: THREE.Vector3) => void): Geo {
  const a = g.getAttribute("position") as THREE.BufferAttribute;
  for (let i = 0; i < a.count; i++) {
    _v.fromBufferAttribute(a, i);
    fn(_v);
    a.setXYZ(i, _v.x, _v.y, _v.z);
  }
  a.needsUpdate = true;
  g.computeVertexNormals();
  return g;
}

function shape(pts: readonly number[]): THREE.Shape {
  const s = new THREE.Shape();
  s.moveTo(pts[0]!, pts[1]!);
  for (let i = 2; i < pts.length; i += 2) s.lineTo(pts[i]!, pts[i + 1]!);
  s.closePath();
  return s;
}

function starPts(n: number, R: number, r: number): number[] {
  const o: number[] = [];
  for (let i = 0; i < n * 2; i++) {
    const a = H + (i * PI) / n, rr = i % 2 ? r : R;
    o.push(Math.cos(a) * rr, Math.sin(a) * rr);
  }
  return o;
}

/** A crescent: the outer circle (R, at the origin) minus an inner one (r, shifted dx right). */
function crescentPts(R: number, r: number, dx: number, seg: number): number[] {
  const x = (R * R - r * r + dx * dx) / (2 * dx), y = Math.sqrt(Math.max(0, R * R - x * x));
  const a0 = Math.atan2(y, x), b0 = Math.atan2(y, x - dx);
  const o: number[] = [];
  for (let i = 0; i <= seg; i++) {
    const a = a0 + ((TAU - 2 * a0) * i) / seg;
    o.push(Math.cos(a) * R, Math.sin(a) * R);
  }
  for (let i = 1; i < seg; i++) {
    const a = TAU - b0 - ((TAU - 2 * b0) * i) / seg;
    o.push(dx + Math.cos(a) * r, Math.sin(a) * r);
  }
  return o;
}

/** A leaf outline along +Y, optionally lobed (oak). */
function leafPts(len: number, wid: number, lobes: number, depth: number, n: number): number[] {
  const right: number[] = [];
  for (let i = 1; i < n; i++) {
    const s = i / n;
    const w = wid * Math.pow(Math.sin(PI * s), 0.8) * (1 - depth + depth * Math.abs(Math.cos(s * lobes * PI)));
    right.push(w, s * len);
  }
  const o: number[] = [0, 0];
  for (let i = 0; i < right.length; i += 2) o.push(right[i]!, right[i + 1]!);
  o.push(0, len);
  for (let i = right.length - 2; i >= 0; i -= 2) o.push(-right[i]!, right[i + 1]!);
  return o;
}

const PHI = (1 + Math.sqrt(5)) / 2;
const ICO_DIRS = [0, 1, PHI, 0, -1, PHI, 0, 1, -PHI, 0, -1, -PHI, 1, PHI, 0, -1, PHI, 0, 1, -PHI, 0, -1, -PHI, 0, PHI, 0, 1, -PHI, 0, 1, PHI, 0, -1, -PHI, 0, -1];

/** A star glint: scale pulses (cubed sine) so it flashes briefly, then rests near zero. */
function twinkle(p: THREE.Object3D, t: number, ph: number): void {
  const k = Math.sin(t * 1.9 + ph), s = k > 0 ? k * k * k : 0;
  p.scale.setScalar(0.12 + 0.88 * s);
  p.rotation.z = t * 0.6 + ph;
}

/** A candle flame's flutter. */
function flick(kit: WorldKit, p: THREE.Object3D, t: number, ph: number): void {
  p.scale.set(1 + 0.06 * Math.sin(t * 17 + ph), 1 + 0.15 * kit.noise1(t * 6 + ph), 1 + 0.06 * Math.sin(t * 13 + ph * 2));
}

interface Batch { mat: THREE.Material; parent: THREE.Object3D; ol: boolean; geos: Geo[] }

/** One prop under construction: materials cached per color, parts batched per (material, parent, outline) and
 *  merged into one mesh each on finish(). */
class P {
  readonly root = new THREE.Group();
  /** minimal / reduced: fewer segments, no extras. */
  readonly lo: boolean;
  /** ultra / cinematic: extra detail. */
  readonly hi: boolean;
  private readonly inked: boolean;
  private readonly f: number;
  private readonly batches: Batch[] = [];
  private readonly cache = new Map<string, THREE.Material>();
  private readonly mats: THREE.Material[] = [];
  private readonly texs: THREE.Texture[] = [];
  private readonly geos: Geo[] = [];

  constructor(readonly kit: WorldKit, tier: PerfTier) {
    this.lo = tier === "minimal" || tier === "reduced";
    this.hi = tier === "ultra" || tier === "cinematic";
    this.inked = tier !== "minimal";
    this.f = tier === "minimal" ? 0.5 : tier === "reduced" ? 0.75 : this.hi ? 1.4 : 1;
  }

  n(base: number, min = 3): number { return Math.max(min, Math.round(base * this.f)); }
  rand(seed: number): () => number { return this.kit.random(seed); }

  private own<M extends THREE.Material>(key: string, make: () => M): M {
    const hit = this.cache.get(key);
    if (hit) return hit as M;
    const m = make();
    this.cache.set(key, m);
    this.mats.push(m);
    return m;
  }

  t(color: string, emissive?: string, ei = 1): THREE.MeshToonMaterial {
    return this.own(`t${color}${emissive ?? ""}${ei}`, () =>
      this.kit.toon(emissive ? { color, emissive, emissiveIntensity: ei } : { color }, false));
  }
  /** Double-sided toon, for open shells (horns, flowers, wings). */
  ds(color: string, emissive?: string, ei = 1): THREE.MeshToonMaterial {
    return this.own(`d${color}${emissive ?? ""}${ei}`, () =>
      this.kit.toon(emissive ? { color, emissive, emissiveIntensity: ei, side: THREE.DoubleSide } : { color, side: THREE.DoubleSide }, false));
  }
  brass(ei = 0.35): THREE.MeshToonMaterial { return this.t(BRASS, "#6a4a10", ei); }
  gold(ei = 0.9): THREE.MeshToonMaterial { return this.t(GOLD, "#b07810", ei); }
  glass(color = "#d4ecf5", opacity = 0.3): THREE.MeshToonMaterial {
    return this.own(`g${color}${opacity}`, () => {
      const m = this.kit.toon({ color, transparent: true, opacity, side: THREE.DoubleSide }, false);
      m.depthWrite = false;
      return m;
    });
  }
  /** Unlit glow; k > 1 pushes it past the bloom threshold. `tag` splits a material a prop animates on its own. */
  glow(color: string, k = 1.6, tag = ""): THREE.MeshBasicMaterial {
    return this.own(`w${color}${k}${tag}`, () => {
      const m = new THREE.MeshBasicMaterial({ color, toneMapped: false });
      m.color.multiplyScalar(k);
      return m;
    });
  }
  /** A soft additive halo around a light. */
  halo(color: string, opacity: number, tag = ""): THREE.MeshBasicMaterial {
    return this.own(`h${color}${opacity}${tag}`, () =>
      new THREE.MeshBasicMaterial({ color, transparent: true, opacity, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  }
  tex(w: number, h: number, paint: (c: CanvasRenderingContext2D) => void): THREE.CanvasTexture {
    const t = this.kit.canvasTexture(w, h, paint);
    this.texs.push(t);
    return t;
  }
  map(tex: THREE.Texture, color = "#ffffff", side: THREE.Side = THREE.FrontSide): THREE.MeshToonMaterial {
    return this.own(`m${tex.uuid}${color}${side}`, () => this.kit.toon({ color, map: tex, side }, false));
  }
  glowMap(tex: THREE.Texture, color: string, k: number): THREE.MeshBasicMaterial {
    return this.own(`gm${tex.uuid}${color}${k}`, () => {
      const m = new THREE.MeshBasicMaterial({ color, map: tex, transparent: true, depthWrite: false, toneMapped: false, side: THREE.DoubleSide });
      m.color.multiplyScalar(k);
      return m;
    });
  }

  box(w: number, h: number, d: number, r = 0): Geo {
    return r > 0 ? this.kit.roundedBox(w, h, d, this.lo ? 1 : 2, Math.min(r, w * 0.49, h * 0.49, d * 0.49)) : new THREE.BoxGeometry(w, h, d);
  }
  cyl(rt: number, rb: number, h: number, seg = 16, open = false, t0 = 0, tl = TAU): Geo {
    return new THREE.CylinderGeometry(rt, rb, h, this.n(seg), 1, open, t0, tl);
  }
  sph(r: number, seg = 16, t0 = 0, tl = PI): Geo {
    return new THREE.SphereGeometry(r, this.n(seg, 4), this.n(Math.max(3, seg * 0.7), 2), 0, TAU, t0, tl);
  }
  cone(r: number, h: number, seg = 12): Geo { return new THREE.ConeGeometry(r, h, this.n(seg)); }
  tor(R: number, r: number, seg = 24, rs = 8, arc = TAU): Geo { return new THREE.TorusGeometry(R, r, this.n(rs), this.n(seg), arc); }
  cap(r: number, len: number, seg = 12): Geo { return new THREE.CapsuleGeometry(r, len, this.lo ? 2 : 4, this.n(seg)); }
  ico(r: number, detail = 0): Geo { return new THREE.IcosahedronGeometry(r, detail); }
  oct(r: number): Geo { return new THREE.OctahedronGeometry(r, 0); }
  plane(w: number, h: number): Geo { return new THREE.PlaneGeometry(w, h); }
  lathe(pts: readonly number[], seg = 20, ph = 0, len = TAU): Geo {
    const v: THREE.Vector2[] = [];
    for (let i = 0; i < pts.length; i += 2) v.push(new THREE.Vector2(pts[i]!, pts[i + 1]!));
    return new THREE.LatheGeometry(v, this.n(seg), ph, len);
  }
  /** An open vessel with a wall (outer up, rim, inner down), so it reads hollow from above. */
  cup(rb: number, rt: number, h: number, wall: number, seg = 24): Geo {
    return this.lathe([0, 0, rb, 0, rt, h, rt - wall, h, rb - wall, wall, 0, wall], seg);
  }
  curve(pts: readonly number[], closed = false): THREE.CatmullRomCurve3 {
    const v: THREE.Vector3[] = [];
    for (let i = 0; i < pts.length; i += 3) v.push(new THREE.Vector3(pts[i]!, pts[i + 1]!, pts[i + 2]!));
    return new THREE.CatmullRomCurve3(v, closed);
  }
  tube(pts: readonly number[], r: number, seg = 24, rs = 6, closed = false): Geo {
    return new THREE.TubeGeometry(this.curve(pts, closed), this.n(seg), r, this.n(rs), closed);
  }
  /** A flat extrusion centered on z. */
  ext(pts: readonly number[], depth: number, bevel = 0.003): Geo {
    const g = new THREE.ExtrudeGeometry(shape(pts), {
      depth, bevelEnabled: bevel > 0, bevelThickness: bevel, bevelSize: bevel, bevelSegments: 1, curveSegments: this.n(8),
    });
    g.translate(0, 0, -depth / 2);
    return g;
  }

  /** Queue a part; parts sharing (material, parent, outline) merge into one mesh. */
  add(m: THREE.Material, g: Geo, parent: THREE.Object3D = this.root, ol = true): void {
    const inked = ol && this.inked && m instanceof THREE.MeshToonMaterial && !m.transparent;
    let bt = this.batches.find((x) => x.mat === m && x.parent === parent && x.ol === inked);
    if (!bt) {
      bt = { mat: m, parent, ol: inked, geos: [] };
      this.batches.push(bt);
    }
    bt.geos.push(g);
  }
  /** A part too thin for an ink hull (wires, strings, small details). */
  fine(m: THREE.Material, g: Geo, parent: THREE.Object3D = this.root): void { this.add(m, g, parent, false); }

  pivot(x = 0, y = 0, z = 0, parent: THREE.Object3D = this.root): THREE.Group {
    const p = new THREE.Group();
    p.position.set(x, y, z);
    parent.add(p);
    return p;
  }

  /** A tapered branch through `pts` (xyz triples): cylinders between the points with ball joints. */
  limb(m: THREE.Material, pts: readonly number[], r0: number, r1: number, parent: THREE.Object3D = this.root, ol = true, seg = 8): void {
    const n = pts.length / 3 - 1;
    for (let i = 0; i < n; i++) {
      _a.set(pts[i * 3]!, pts[i * 3 + 1]!, pts[i * 3 + 2]!);
      _b.set(pts[i * 3 + 3]!, pts[i * 3 + 4]!, pts[i * 3 + 5]!);
      const ra = r0 + ((r1 - r0) * i) / n, rb = r0 + ((r1 - r0) * (i + 1)) / n;
      const ax = _a.x, ay = _a.y, az = _a.z;
      const dx = _b.x - ax, dy = _b.y - ay, dz = _b.z - az, len = Math.hypot(dx, dy, dz);
      this.add(m, aim(xf(this.cyl(rb, ra, len, seg), 0, len / 2), ax, ay, az, dx, dy, dz), parent, ol);
      if (i > 0) this.add(m, xf(this.sph(ra, seg), ax, ay, az), parent, ol);
    }
  }
  /** A straight thin rod between two points. */
  rod(m: THREE.Material, x1: number, y1: number, z1: number, x2: number, y2: number, z2: number, r: number, parent: THREE.Object3D = this.root): void {
    const dx = x2 - x1, dy = y2 - y1, dz = z2 - z1, len = Math.hypot(dx, dy, dz);
    this.fine(m, aim(xf(this.cyl(r, r, len, 5), 0, len / 2), x1, y1, z1, dx, dy, dz), parent);
  }

  /** A four-point star glint on its own pivot (animate with twinkle). */
  sparkle(x: number, y: number, z: number, r = 0.025, parent: THREE.Object3D = this.root): THREE.Group {
    const p = this.pivot(x, y, z, parent), m = this.glow("#fff4d0", 2.4);
    this.add(m, xf(this.oct(r), 0, 0, 0, 0, 0, 0, 0.22, 1.6, 0.22), p);
    this.add(m, xf(this.oct(r), 0, 0, 0, 0, 0, 0, 1.6, 0.22, 0.22), p);
    this.add(m, this.oct(r * 0.45), p);
    return p;
  }
  /** A candle flame on its own pivot, its base at the pivot (animate with flick). */
  flame(x: number, y: number, z: number, s = 1, parent: THREE.Object3D = this.root): THREE.Group {
    const p = this.pivot(x, y, z, parent);
    this.add(this.glow("#ff9a3c", 1.7), xf(this.sph(0.02 * s, 10), 0, 0.03 * s, 0, 0, 0, 0, 1, 1.9, 1), p);
    this.add(this.glow("#fff0b8", 2.4), xf(this.sph(0.01 * s, 8), 0, 0.022 * s, 0, 0, 0, 0, 1, 1.7, 1), p);
    return p;
  }

  /** Merge the batches into meshes, ink them, normalize the size and footing, and hand back the part. */
  finish(anim: Anim | void): KgwPart {
    for (const bt of this.batches) {
      const merged = bt.geos.length === 1 ? bt.geos[0]! : this.kit.merge(bt.geos);
      if (merged && bt.geos.length > 1) for (const g of bt.geos) g.dispose();
      for (const g of merged ? [merged] : bt.geos) {
        this.geos.push(g);
        const mesh = new THREE.Mesh(g, bt.mat);
        bt.parent.add(mesh);
        if (bt.ol) this.kit.outline(mesh, INK_W);
      }
    }
    this.batches.length = 0;
    const box = new THREE.Box3().setFromObject(this.root, true);
    box.getSize(_v);
    const side = Math.max(_v.x, _v.y, _v.z);
    const s = side > MAX_SIDE ? (MAX_SIDE * 0.98) / side : side < MIN_SIDE && side > 0 ? (MIN_SIDE * 1.07) / side : 1;
    this.root.scale.setScalar(s);
    this.root.position.set((-(box.min.x + box.max.x) / 2) * s, -box.min.y * s, (-(box.min.z + box.max.z) / 2) * s);
    const group = new THREE.Group();
    group.add(this.root);
    const step = anim || null;
    const geos = this.geos, mats = this.mats, texs = this.texs;
    return {
      group,
      update: (t: number, dt: number, motion: boolean) => { if (motion && step) step(t, dt); },
      dispose: () => {
        // The ink materials are the kit's shared ones; only what this prop made is freed.
        for (const g of geos) g.dispose();
        for (const m of mats) m.dispose();
        for (const x of texs) x.dispose();
        geos.length = 0;
        mats.length = 0;
        texs.length = 0;
      },
    };
  }
}

// ---- canvas painters -------------------------------------------------------------------------------------------

function paintPatchwork(c: CanvasRenderingContext2D): void {
  const tones = ["#ffffff", "#d8d8d8", "#bcbcbc", "#ececec"];
  for (let i = 0; i < 4; i++) for (let j = 0; j < 4; j++) {
    c.fillStyle = tones[(i * 3 + j) % 4]!;
    c.fillRect(i * 32, j * 32, 32, 32);
    c.fillStyle = "rgba(0,0,0,0.12)";
    c.beginPath();
    c.moveTo(i * 32 + 16, j * 32 + 4); c.lineTo(i * 32 + 28, j * 32 + 16); c.lineTo(i * 32 + 16, j * 32 + 28); c.lineTo(i * 32 + 4, j * 32 + 16);
    c.fill();
  }
  c.strokeStyle = "rgba(255,255,255,0.9)";
  c.setLineDash([3, 3]);
  c.lineWidth = 1.5;
  for (let k = 1; k < 4; k++) {
    c.beginPath(); c.moveTo(k * 32, 0); c.lineTo(k * 32, 128); c.stroke();
    c.beginPath(); c.moveTo(0, k * 32); c.lineTo(128, k * 32); c.stroke();
  }
}

function paintGingham(c: CanvasRenderingContext2D): void {
  c.fillStyle = "#ffffff";
  c.fillRect(0, 0, 64, 64);
  c.fillStyle = "rgba(0,0,0,0.28)";
  for (let k = 0; k < 64; k += 16) { c.fillRect(k, 0, 8, 64); c.fillRect(0, k, 64, 8); }
}

function paintCompass(c: CanvasRenderingContext2D): void {
  c.fillStyle = "#f1e4c4";
  c.fillRect(0, 0, 256, 256);
  c.translate(128, 128);
  c.strokeStyle = "#5a4630";
  c.lineWidth = 3;
  c.beginPath(); c.arc(0, 0, 112, 0, TAU); c.stroke();
  for (let i = 0; i < 32; i++) {
    const a = (i * TAU) / 32, r0 = i % 8 === 0 ? 84 : i % 2 === 0 ? 96 : 102;
    c.beginPath(); c.moveTo(Math.cos(a) * r0, Math.sin(a) * r0); c.lineTo(Math.cos(a) * 110, Math.sin(a) * 110); c.stroke();
  }
  for (let k = 0; k < 8; k++) {
    const a = (k * TAU) / 8 - H, len = k % 2 ? 44 : 78;
    c.fillStyle = k % 2 ? "#a8864e" : k === 0 ? "#b8342a" : "#3a2a1a";
    c.beginPath(); c.moveTo(0, 0);
    c.lineTo(Math.cos(a - 0.28) * 16, Math.sin(a - 0.28) * 16);
    c.lineTo(Math.cos(a) * len, Math.sin(a) * len);
    c.lineTo(Math.cos(a + 0.28) * 16, Math.sin(a + 0.28) * 16);
    c.fill();
  }
  c.font = "bold 30px serif";
  c.textAlign = "center";
  c.textBaseline = "middle";
  c.fillStyle = "#b8342a"; c.fillText("N", 0, -92);
  c.fillStyle = "#3a2a1a"; c.fillText("S", 0, 92); c.fillText("E", 92, 0); c.fillText("W", -92, 0);
}

function paintWatch(c: CanvasRenderingContext2D): void {
  const g = c.createRadialGradient(128, 128, 10, 128, 128, 128);
  g.addColorStop(0, "#fbf4e0"); g.addColorStop(1, "#e8d8b0");
  c.fillStyle = g;
  c.fillRect(0, 0, 256, 256);
  c.translate(128, 128);
  const nums = ["XII", "I", "II", "III", "IIII", "V", "VI", "VII", "VIII", "IX", "X", "XI"];
  c.fillStyle = "#2a2018";
  c.font = "bold 24px serif";
  c.textAlign = "center";
  c.textBaseline = "middle";
  for (let i = 0; i < 12; i++) {
    const a = (i * TAU) / 12 - H;
    c.fillText(nums[i]!, Math.cos(a) * 94, Math.sin(a) * 94);
  }
  c.strokeStyle = "#2a2018";
  c.lineWidth = 2;
  c.beginPath(); c.arc(0, 0, 116, 0, TAU); c.stroke();
  c.beginPath(); c.arc(0, 0, 74, 0, TAU); c.stroke();
}

function paintMap(c: CanvasRenderingContext2D, r: () => number): void {
  c.fillStyle = "#e9d6a4";
  c.fillRect(0, 0, 512, 384);
  for (let i = 0; i < 40; i++) {
    c.fillStyle = `rgba(120,80,30,${0.04 + r() * 0.06})`;
    c.beginPath(); c.arc(r() * 512, r() * 384, 10 + r() * 40, 0, TAU); c.fill();
  }
  c.fillStyle = "#9cc0a0";
  c.beginPath();
  for (let i = 0; i <= 24; i++) {
    const a = (i / 24) * TAU, rr = 130 + 30 * Math.sin(a * 3) + 18 * Math.sin(a * 7 + 1);
    const x = 250 + Math.cos(a) * rr * 1.25, y = 190 + Math.sin(a) * rr * 0.85;
    if (i) c.lineTo(x, y); else c.moveTo(x, y);
  }
  c.fill();
  c.strokeStyle = "#6a4a2a"; c.lineWidth = 3; c.stroke();
  c.strokeStyle = "#7a9ab8"; c.lineWidth = 2;
  for (let i = 0; i < 6; i++) {
    const x = 30 + r() * 80, y = 40 + i * 55;
    c.beginPath(); c.arc(x, y, 8, PI, TAU); c.arc(x + 16, y, 8, PI, TAU); c.stroke();
  }
  c.fillStyle = "#3f6a3a";
  for (let i = 0; i < 9; i++) {
    const x = 180 + r() * 170, y = 120 + r() * 130;
    c.beginPath(); c.moveTo(x, y - 14); c.lineTo(x + 9, y + 6); c.lineTo(x - 9, y + 6); c.fill();
  }
  c.strokeStyle = "#7a2a1a"; c.lineWidth = 4; c.setLineDash([10, 9]);
  c.beginPath(); c.moveTo(150, 290); c.bezierCurveTo(200, 200, 280, 300, 330, 150); c.stroke();
  c.setLineDash([]);
  c.strokeStyle = "#c0281e"; c.lineWidth = 8;
  c.beginPath(); c.moveTo(318, 138); c.lineTo(344, 164); c.moveTo(344, 138); c.lineTo(318, 164); c.stroke();
  c.translate(440, 300);
  c.fillStyle = "#5a3a1e";
  for (let k = 0; k < 4; k++) {
    const a = (k * TAU) / 4 - H;
    c.beginPath(); c.moveTo(Math.cos(a - 0.4) * 8, Math.sin(a - 0.4) * 8); c.lineTo(Math.cos(a) * 40, Math.sin(a) * 40); c.lineTo(Math.cos(a + 0.4) * 8, Math.sin(a + 0.4) * 8); c.fill();
  }
  c.font = "bold 20px serif"; c.textAlign = "center"; c.fillText("N", 0, -46);
}

function paintRunes(c: CanvasRenderingContext2D, r: () => number): void {
  c.clearRect(0, 0, 256, 256);
  c.strokeStyle = "#ffffff";
  c.lineCap = "round";
  c.lineWidth = 5;
  for (let row = 0; row < 4; row++) for (let col = 0; col < 4; col++) {
    const x0 = 22 + col * 58, y0 = 20 + row * 58;
    c.beginPath();
    c.moveTo(x0 + 18, y0);
    c.lineTo(x0 + 18, y0 + 40);
    for (let k = 0; k < 2; k++) {
      const yy = y0 + 6 + r() * 28, side = r() > 0.5 ? 18 : -18;
      c.moveTo(x0 + 18, yy);
      c.lineTo(x0 + 18 + side, yy + (r() - 0.5) * 24);
    }
    c.stroke();
  }
}

function paintPage(c: CanvasRenderingContext2D): void {
  c.fillStyle = "#f6ecd2";
  c.fillRect(0, 0, 256, 256);
  c.strokeStyle = "rgba(90,70,40,0.35)";
  c.lineWidth = 3;
  for (let y = 30; y < 240; y += 22) { c.beginPath(); c.moveTo(24, y); c.lineTo(232, y); c.stroke(); }
}

function paintScript(c: CanvasRenderingContext2D, r: () => number): void {
  c.fillStyle = "#f3e6c4";
  c.fillRect(0, 0, 256, 192);
  c.strokeStyle = "#2a2a4a";
  c.lineWidth = 2;
  for (let y = 30; y < 180; y += 22) {
    c.beginPath();
    c.moveTo(20, y);
    const end = 150 + r() * 80;
    for (let x = 20; x < end; x += 6) c.lineTo(x, y + Math.sin(x * 0.4 + y) * 4 * r());
    c.stroke();
  }
}

function paintAstro(c: CanvasRenderingContext2D): void {
  c.fillStyle = "#c9963c";
  c.fillRect(0, 0, 256, 256);
  c.translate(128, 128);
  c.strokeStyle = "#5a3a10";
  c.lineWidth = 2;
  for (const rr of [118, 100, 70, 40]) { c.beginPath(); c.arc(0, 0, rr, 0, TAU); c.stroke(); }
  for (let i = 0; i < 72; i++) {
    const a = (i * TAU) / 72, r0 = i % 6 === 0 ? 100 : 110;
    c.beginPath(); c.moveTo(Math.cos(a) * r0, Math.sin(a) * r0); c.lineTo(Math.cos(a) * 118, Math.sin(a) * 118); c.stroke();
  }
  for (let i = 0; i < 6; i++) {
    c.beginPath(); c.arc(0, 30 + i * 8, 60 - i * 4, PI * 1.1, PI * 1.9); c.stroke();
  }
}

function paintChalk(c: CanvasRenderingContext2D, r: () => number): void {
  c.fillStyle = "#2c3833";
  c.fillRect(0, 0, 512, 384);
  for (let i = 0; i < 60; i++) {
    c.fillStyle = `rgba(255,255,255,${0.02 + r() * 0.04})`;
    c.fillRect(r() * 512, r() * 384, 40 + r() * 80, 6 + r() * 12);
  }
  c.fillStyle = "#f4f1e6";
  c.strokeStyle = "#f4f1e6";
  c.font = "bold 64px serif";
  c.textBaseline = "middle";
  c.fillText("A B C", 40, 80);
  c.font = "bold 54px serif";
  c.fillText("1 + 1 = 2", 40, 190);
  c.lineWidth = 6;
  c.lineCap = "round";
  c.beginPath(); c.moveTo(400, 330); c.lineTo(400, 250); c.stroke();
  c.beginPath(); c.arc(400, 215, 50, 0, TAU); c.stroke();
  c.beginPath(); c.moveTo(380, 280); c.lineTo(350, 320); c.moveTo(420, 280); c.lineTo(450, 320); c.stroke();
  c.fillStyle = "#f6e27a";
  c.beginPath();
  for (let i = 0; i < 10; i++) {
    const a = -H + (i * PI) / 5, rr = i % 2 ? 14 : 34;
    c.lineTo(120 + Math.cos(a) * rr, 300 + Math.sin(a) * rr);
  }
  c.fill();
}

// ---- the builders --------------------------------------------------------------------------------------------

const BUILD: Record<string, Builder> = {
  // ---------------- lake ----------------
  "fishing-lure": (b) => {
    const wood = b.t(WOOD), wire = b.t("#b9c2c8"), body = b.t("#f2d14a"), head = b.t("#d8452f"), dark = b.t(INKC);
    b.add(wood, xf(b.box(0.4, 0.035, 0.14, 0.01), 0, 0.0175));
    for (const x of [-0.11, 0.11]) b.fine(wire, xf(b.cyl(0.005, 0.005, 0.12, 6), x, 0.09));
    b.add(body, xf(b.cap(0.05, 0.16, 14), 0, 0.17, 0, 0, 0, H, 1, 1, 0.8));
    b.add(head, xf(b.sph(0.053, 14), 0.1, 0.17, 0, 0, 0, 0, 1.05, 0.95, 0.82));
    for (const z of [-0.036, 0.036]) b.add(dark, xf(b.sph(0.013, 8), 0.125, 0.185, z));
    for (let i = 0; i < 4; i++) b.fine(dark, xf(b.sph(0.012, 6), -0.1 + i * 0.045, 0.212, 0, 0, 0, 0, 1, 0.45, 1));
    b.add(b.glass("#e8f4ff", 0.5), xf(b.box(0.05, 0.005, 0.06), 0.175, 0.15, 0, 0, 0, -0.5));
    for (const x of [-0.06, 0.05]) {
      b.fine(wire, xf(b.tor(0.006, 0.002, 8, 4), x, 0.118));
      b.fine(wire, xf(b.tor(0.018, 0.003, 10, 4, PI * 1.3), x, 0.094, 0, 0, 0, PI * 0.85));
    }
  },

  "red-bobber": (b) => {
    const red = b.t("#d63b30"), white = b.t("#f4f1ea"), band = b.t("#2a2a30"), line = b.t("#d9cfa8");
    b.add(red, xf(b.sph(0.12, 18, 0, H), 0, 0.17));
    b.add(white, xf(b.sph(0.12, 18, H, H), 0, 0.17));
    b.add(white, xf(b.cyl(0.012, 0.018, 0.09, 8), 0, 0.32));
    b.add(red, xf(b.sph(0.02, 8), 0, 0.37));
    b.add(white, xf(b.cyl(0.016, 0.006, 0.06, 8), 0, 0.03));
    b.fine(band, xf(b.tor(0.121, 0.006, 28, 5), 0, 0.17, 0, H));
    b.fine(line, xf(b.tor(0.1, 0.005, 28, 5), 0, 0.005, 0, H));
    b.fine(line, xf(b.tor(0.085, 0.005, 28, 5), 0.012, 0.013, 0.006, H));
  },

  "tackle-box": (b) => {
    const g = b.t("#3f7a4e"), gd = b.t("#2d5a39"), br = b.brass(0.2), grey = b.t("#9aa3aa");
    b.add(g, xf(b.box(0.42, 0.17, 0.22, 0.02), 0, 0.085));
    b.add(gd, xf(b.box(0.43, 0.06, 0.23, 0.02), 0, 0.2));
    b.add(grey, xf(b.tor(0.07, 0.01, 16, 6, PI), 0, 0.23));
    for (const x of [-0.12, 0.12]) b.add(br, xf(b.box(0.04, 0.05, 0.015, 0.004), x, 0.17, 0.115));
    b.add(br, xf(b.box(0.1, 0.035, 0.008), 0, 0.09, 0.112));
    // A lure hooked on the handle, so the box says what it is.
    b.add(b.t("#d8452f"), xf(b.cap(0.012, 0.04, 8), 0.05, 0.27, 0.02, 0, 0, 0.4));
    if (!b.lo) for (const x of [-0.19, 0.19]) for (const y of [0.03, 0.14]) b.fine(grey, xf(b.sph(0.006, 6), x, y, 0.11));
  },

  "cane-pole": (b) => {
    const bam = b.t("#d8bb6a"), node = b.t("#a3843a"), wood = b.t(WOOD), red = b.t("#d63b30"), line = b.t("#e8e0c0"), cork = b.t("#b98a5a");
    b.add(wood, xf(b.box(0.5, 0.025, 0.12, 0.008), 0, 0.0125));
    for (const x of [-0.17, 0.12]) {
      b.add(wood, xf(b.box(0.03, 0.12, 0.03), x, 0.085));
      for (const z of [-0.018, 0.018]) b.add(wood, xf(b.box(0.03, 0.04, 0.008), x, 0.16, z));
    }
    b.add(bam, xf(b.cyl(0.008, 0.015, 0.56, 10), 0.01, 0.155, 0, 0, 0, -H));
    for (let i = 0; i < 6; i++) {
      const x = -0.24 + i * 0.1, r = 0.0175 - ((x + 0.27) / 0.56) * 0.007;
      b.add(node, xf(b.cyl(r, r, 0.012, 10), x, 0.155, 0, 0, 0, H));
    }
    b.add(cork, xf(b.cyl(0.02, 0.02, 0.08, 10), -0.23, 0.155, 0, 0, 0, H));
    b.fine(line, xf(b.tor(0.012, 0.003, 12, 4), -0.18, 0.155, 0, 0, H));
    b.fine(line, xf(b.cyl(0.002, 0.002, 0.12, 4), 0.29, 0.095));
    b.add(red, xf(b.sph(0.022, 10, 0, H), 0.29, 0.035));
    b.add(b.t("#f4f1ea"), xf(b.sph(0.022, 10, H, H), 0.29, 0.035));
  },

  "gator-tooth": (b) => {
    const ivory = b.t("#f2e8cc"), gold = b.gold(), vel = b.t("#5a1a2e"), cord = b.t("#6b4423");
    b.add(vel, xf(b.box(0.26, 0.06, 0.22, 0.025), 0, 0.03));
    const tooth = warp(xf(b.cone(0.045, 0.26, 14), 0, 0.13), (v) => { v.x += 0.9 * v.y * v.y; });
    b.add(ivory, xf(tooth, -0.02, 0.09));
    b.add(gold, xf(b.cyl(0.05, 0.055, 0.05, 14), -0.02, 0.085));
    b.add(gold, xf(b.tor(0.054, 0.008, 16, 6), -0.02, 0.11, 0, H));
    b.fine(cord, xf(b.tor(0.09, 0.006, 24, 5), 0, 0.063, 0, H));
    const sp = b.sparkle(0.03, 0.3, 0.05, 0.03);
    return (t) => twinkle(sp, t, 0);
  },

  "turtle-shell": (b) => {
    const shell = b.t("#5e6b34"), plate = b.t("#8c9a4a"), rim = b.t("#c2a25a");
    const A = 0.2, B = 0.11, C = 0.24, y0 = 0.02;
    b.add(shell, xf(b.sph(1, 20, 0, H), 0, y0, 0, 0, 0, 0, A, B, C));
    b.add(rim, xf(b.tor(1, 0.1, 28, 6), 0, y0, 0, H, 0, 0, A + 0.005, C + 0.005, 0.2));
    const spots: number[] = [0, 0];
    for (let i = 0; i < 6; i++) spots.push(0.75, (i * TAU) / 6 + PI / 6);
    if (!b.lo) for (let i = 0; i < 10; i++) spots.push(1.25, (i * TAU) / 10);
    for (let i = 0; i < spots.length; i += 2) {
      const ph = spots[i]!, th = spots[i + 1]!;
      const sx = Math.sin(ph) * Math.cos(th), sy = Math.cos(ph), sz = Math.sin(ph) * Math.sin(th);
      const r = ph === 0 ? 0.06 : ph < 1 ? 0.055 : 0.035;
      b.add(plate, aim(b.cyl(r, r * 1.08, 0.016, 6), sx * A, y0 + sy * B, sz * C, sx / (A * A), sy / (B * B), sz / (C * C)));
    }
  },

  "conch-shell": (b) => {
    const sh = b.t("#f0d6b8"), lip = b.ds("#f2a3a0"), tip = b.t("#d9b48c");
    const N = b.lo ? 7 : 11;
    for (let i = 0; i < N; i++) {
      const u = i / (N - 1), r = 0.11 * (1 - u * 0.82), a = u * TAU * 1.7;
      const x = -0.12 + u * 0.3, y = 0.11 + Math.sin(a) * r * 0.3, z = Math.cos(a) * r * 0.3;
      b.add(sh, xf(b.sph(r, 14), x, y, z));
      if (i > 1 && i < N - 1) b.add(tip, aim(xf(b.cone(r * 0.25, r * 0.6, 6), 0, r * 0.3), x, y + r * 0.7, z, 0.4, 1, 0));
    }
    b.add(lip, xf(b.sph(0.1, 16, 0, 1.0), -0.07, 0.1, 0.06, H, 0, 0.2, 1, 1, 0.55));
  },

  "cypress-knee": (b) => {
    const bark = b.t("#7b6a58"), barkD = b.t("#5a4b3e"), moss = b.t("#6f9a3e");
    const prof = [0, 0, 0.15, 0, 0.14, 0.04, 0.1, 0.1, 0.085, 0.18, 0.07, 0.27, 0.05, 0.33, 0.03, 0.37, 0, 0.385];
    const knobby = (g: Geo, k: number): Geo => warp(g, (v) => {
      const a = Math.atan2(v.z, v.x);
      const f = 1 + k * (Math.sin(3 * a + v.y * 14) * 0.5 + Math.sin(5 * a - v.y * 9) * 0.5);
      v.x *= f; v.z *= f;
    });
    b.add(bark, knobby(b.lathe(prof, 16), 0.12));
    b.add(barkD, xf(knobby(b.lathe(prof, 12), 0.15), 0.13, 0, 0.05, 0, 1, 0, 0.55, 0.5, 0.55));
    b.limb(barkD, [0.1, 0.02, -0.05, 0.2, 0.014, -0.12, 0.26, 0.012, -0.13], 0.025, 0.012);
    b.limb(barkD, [-0.1, 0.02, 0.02, -0.19, 0.014, 0.08, -0.25, 0.012, 0.06], 0.025, 0.012);
    for (const [x, z] of [[0.12, 0.1], [-0.08, 0.12], [-0.12, -0.08], [0.05, -0.13]] as const) {
      b.add(moss, xf(b.sph(0.035, 8), x, 0.012, z, 0, 0, 0, 1, 0.35, 1));
    }
  },

  "cattail-bundle": (b) => {
    const crock = b.t("#a8654a"), rimC = b.t("#8a4e38"), stalk = b.t("#6c8f3e"), head = b.t("#6b3f22"), twine = b.t("#c9a96b"), leaf = b.t("#7fae4a");
    b.add(crock, b.cup(0.07, 0.085, 0.13, 0.012, 18));
    b.add(rimC, xf(b.tor(0.085, 0.01, 18, 6), 0, 0.13, 0, H));
    const r = b.rand(11);
    for (let i = 0; i < 5; i++) {
      const a = (i / 5) * TAU + r() * 0.6, lean = 0.05 + r() * 0.05, top = 0.44 + r() * 0.1;
      const tx = Math.cos(a) * lean, tz = Math.sin(a) * lean;
      b.limb(stalk, [Math.cos(a) * 0.015, 0.1, Math.sin(a) * 0.015, tx * 0.6, top * 0.6, tz * 0.6, tx, top, tz], 0.006, 0.004, b.root, false, 6);
      b.add(head, aim(b.cap(0.018, 0.08, 10), tx * 0.9, top - 0.08, tz * 0.9, tx * 0.4, top * 0.4, tz * 0.4));
      b.rod(stalk, tx, top, tz, tx * 1.05, top + 0.05, tz * 1.05, 0.0025);
    }
    for (let i = 0; i < 3; i++) {
      const a = (i / 3) * TAU + 0.5;
      b.fine(leaf, aim(xf(b.cone(0.02, 0.4, 4), 0, 0.2, 0, 0, 0, 0, 1, 1, 0.25), Math.cos(a) * 0.02, 0.12, Math.sin(a) * 0.02, Math.cos(a) * 0.35, 1, Math.sin(a) * 0.35));
    }
    b.fine(twine, xf(b.tor(0.035, 0.006, 14, 5), 0, 0.25, 0, H));
  },

  "frog-figurine": (b) => {
    const fg = b.t("#5aa548"), belly = b.t("#d6e59a"), pad = b.t("#3f7d3a"), eye = b.t("#f4e7a0"), dark = b.t(INKC), pink = b.t("#e98aa0");
    b.add(pad, xf(b.cyl(0.2, 0.2, 0.02, 24, false, PI + 0.3, TAU - 0.6), 0, 0.01));
    b.add(fg, xf(b.sph(0.11, 16), 0, 0.1, -0.01, -0.3, 0, 0, 1, 0.85, 1.1));
    b.add(belly, xf(b.sph(0.08, 12), 0, 0.09, 0.055, 0, 0, 0, 1, 0.9, 0.6));
    b.add(fg, xf(b.sph(0.085, 16), 0, 0.17, 0.05, 0, 0, 0, 1.15, 0.8, 1));
    for (const s of [-1, 1]) {
      b.add(fg, xf(b.sph(0.035, 10), s * 0.05, 0.22, 0.06));
      b.add(eye, xf(b.sph(0.028, 10), s * 0.055, 0.232, 0.078));
      b.add(dark, xf(b.sph(0.012, 6), s * 0.058, 0.236, 0.104));
      b.fine(pink, xf(b.sph(0.016, 6), s * 0.07, 0.165, 0.11, 0, 0, 0, 1, 0.6, 0.4));
      b.add(fg, xf(b.cap(0.02, 0.05, 8), s * 0.07, 0.05, 0.09, 0.3, 0, s * 0.2));
      b.add(fg, xf(b.sph(0.05, 10), s * 0.1, 0.045, -0.03, 0, 0, 0, 0.6, 0.45, 1.15));
      for (const dz of [-0.015, 0.015]) b.add(fg, xf(b.sph(0.012, 6), s * 0.08 + dz, 0.022, 0.125));
    }
    b.fine(dark, xf(b.tor(0.05, 0.004, 12, 4, PI), 0, 0.165, 0.13, 0, 0, PI));
    if (!b.lo) {
      const petal = b.t("#f4b6c8");
      for (let i = 0; i < 6; i++) b.add(petal, aim(xf(b.cone(0.018, 0.05, 6), 0, 0.025), -0.13, 0.02, -0.08, Math.cos((i * TAU) / 6) * 0.6, 1, Math.sin((i * TAU) / 6) * 0.6));
    }
  },

  "heron-feather": (b) => {
    const vase = b.glass("#b9e3d0", 0.4), wood = b.t(WOOD_D), shaft = b.t("#e8e2d0"), vane = b.t("#8fa3b5"), tipC = b.t("#4f6175");
    b.add(wood, xf(b.cyl(0.09, 0.095, 0.018, 20), 0, 0.009));
    b.add(vase, b.lathe([0, 0.018, 0.06, 0.018, 0.075, 0.06, 0.06, 0.12, 0.022, 0.17, 0.024, 0.21, 0, 0.21], 18));
    const f = b.pivot(0, 0.05, 0);
    f.rotation.set(0.08, 0, -0.16);
    b.fine(shaft, xf(b.cyl(0.003, 0.004, 0.46, 5), 0, 0.23), f);
    b.add(vane, xf(b.sph(1, 12), 0.012, 0.31, 0, 0, 0, 0.04, 0.045, 0.17, 0.008), f);
    b.add(tipC, xf(b.sph(1, 10), 0.01, 0.43, 0, 0, 0, 0.06, 0.028, 0.06, 0.009), f);
  },

  "minnow-bucket": (b) => {
    const tin = b.t("#a9b3ba"), tinD = b.t("#7d878f"), water = b.glass("#4f93bf", 0.6), fishC = b.t("#d5dee2"), grip = b.t(WOOD_L);
    b.add(tin, b.cup(0.12, 0.15, 0.28, 0.01, 24));
    for (const y of [0.07, 0.19]) b.add(tinD, xf(b.tor(0.124 + (0.03 * y) / 0.28, 0.008, 24, 5), 0, y, 0, H));
    b.add(tinD, xf(b.tor(0.152, 0.009, 24, 5), 0, 0.28, 0, H));
    b.fine(tinD, xf(b.tor(0.155, 0.005, 20, 5, PI), 0, 0.27, 0, -0.35));
    b.add(grip, xf(b.cyl(0.014, 0.014, 0.08, 8), 0, 0.27 + 0.155 * Math.cos(0.35), -0.155 * Math.sin(0.35), 0, 0, H));
    b.add(water, xf(b.cyl(0.138, 0.138, 0.012, 24), 0, 0.235));
    const school = b.pivot(0, 0.236, 0);
    for (let i = 0; i < 3; i++) {
      const a = (i * TAU) / 3, x = Math.cos(a) * 0.075, z = Math.sin(a) * 0.075, tx = -Math.sin(a), tz = Math.cos(a), ry = -(a + H);
      b.add(fishC, xf(b.sph(1, 8), x, 0, z, 0, ry, 0, 0.032, 0.011, 0.011), school);
      b.add(fishC, xf(b.cone(0.012, 0.02, 4), x - tx * 0.035, 0, z - tz * 0.035, 0, ry, H), school);
    }
    return (t) => { school.rotation.y = -t * 0.5; };
  },

  "moon-pearl-oyster": (b) => {
    const shellC = b.t("#7d7590"), shellL = b.t("#a79fb8"), nacre = b.t("#efe9f7", "#b8aee0", 0.35), sand = b.t("#d9c79a");
    b.add(sand, xf(b.sph(0.2, 18, 0, H), 0, 0, 0, 0, 0, 0, 1, 0.18, 0.9));
    b.add(shellC, xf(b.sph(0.15, 18, H, H), 0, 0.075, 0, 0, 0, 0, 1, 0.45, 0.85));
    b.fine(shellL, xf(b.tor(1, 0.06, 24, 5), 0, 0.075, 0, H, 0, 0, 0.15, 0.1275, 0.15));
    b.add(nacre, xf(b.sph(0.14, 16), 0, 0.075, 0, 0, 0, 0, 1, 0.08, 0.8));
    const lid = b.pivot(0, 0.075, -0.125);
    b.add(shellC, xf(b.sph(0.15, 18, 0, H), 0, 0, 0.125, 0, 0, 0, 1, 0.4, 0.85), lid);
    b.add(nacre, xf(b.sph(0.14, 16, H, H), 0, 0, 0.125, 0, 0, 0, 1, 0.2, 0.8), lid);
    for (let i = 0; i < (b.lo ? 2 : 4); i++) b.fine(shellL, xf(b.tor(0.13 - i * 0.03, 0.005, 20, 4, PI), 0, 0.01 + i * 0.012, 0.125, H, 0, 0, 1, 0.85, 1), lid);
    lid.rotation.x = -0.85;
    const pearl = b.pivot(0, 0.12, 0.01);
    b.add(b.glow("#f6f1ff", 1.6), b.sph(0.04, 16), pearl);
    b.add(b.halo("#c8c0ff", 0.35), b.sph(0.065, 14), pearl);
    const sp = b.sparkle(0.05, 0.2, 0.06, 0.025);
    return (t) => {
      lid.rotation.x = -0.85 - 0.08 * Math.sin(t * 0.8);
      pearl.scale.setScalar(1 + 0.06 * Math.sin(t * 2));
      twinkle(sp, t, 1);
    };
  },

  // ---------------- cabin ----------------
  "mason-jar-lantern": (b) => {
    const glass = b.glass("#cfe9e0", 0.35), tin = b.t("#b8bfc6"), wire = b.t("#8a9096"), wax = b.t("#f3e7c6");
    b.add(glass, b.lathe([0, 0, 0.085, 0, 0.095, 0.02, 0.095, 0.2, 0.07, 0.24, 0.06, 0.245, 0.06, 0.27, 0, 0.27], 20));
    b.add(tin, xf(b.cyl(0.066, 0.066, 0.035, 20), 0, 0.265));
    b.fine(wire, xf(b.tor(0.09, 0.004, 20, 5, PI), 0, 0.27, 0, 0, H));
    b.add(wax, xf(b.cyl(0.03, 0.03, 0.08, 12), 0, 0.045));
    b.fine(b.t(INKC), xf(b.cyl(0.002, 0.002, 0.012, 4), 0, 0.09));
    const fl = b.flame(0, 0.088, 0, 1.1);
    b.add(b.halo("#ffb347", 0.22), xf(b.sph(0.075, 14), 0, 0.12));
    return (t) => flick(b.kit, fl, t, 0);
  },

  "oil-lamp": (b) => {
    const brass = b.gold(0.6), glass = b.glass("#f2ead8", 0.3), oil = b.glass("#e0a040", 0.5);
    b.add(brass, b.lathe([0, 0, 0.1, 0, 0.1, 0.015, 0.06, 0.03, 0.035, 0.06, 0.03, 0.09, 0, 0.09], 22));
    b.add(oil, b.lathe([0, 0.09, 0.075, 0.12, 0.085, 0.16, 0.06, 0.2, 0, 0.205], 22));
    b.add(brass, xf(b.tor(0.08, 0.008, 22, 6), 0, 0.16, 0, H));
    b.add(brass, xf(b.cyl(0.04, 0.045, 0.03, 16), 0, 0.22));
    b.add(brass, xf(b.cyl(0.008, 0.008, 0.05, 8), 0.05, 0.225, 0, 0, 0, H));
    b.add(brass, xf(b.cyl(0.015, 0.015, 0.008, 10), 0.078, 0.225, 0, 0, 0, H));
    b.add(brass, xf(b.tor(0.035, 0.008, 14, 6), 0.11, 0.08));
    b.add(glass, b.lathe([0.035, 0.235, 0.05, 0.27, 0.065, 0.32, 0.045, 0.37, 0.03, 0.42, 0.032, 0.44], 18));
    const fl = b.flame(0, 0.238, 0, 1.3);
    b.add(b.halo("#ffb347", 0.25), xf(b.sph(0.08, 14), 0, 0.29));
    const sp = b.sparkle(-0.07, 0.15, 0.06, 0.02);
    return (t) => { flick(b.kit, fl, t, 0); twinkle(sp, t, 2); };
  },

  "cast-iron-skillet": (b) => {
    const iron = b.t("#36363d"), ironL = b.t("#4a4a52"), white = b.t("#f7f4ec"), yolk = b.t("#f5b82e", "#c07a10", 0.2), butter = b.t("#f6e08a");
    b.add(iron, b.cup(0.15, 0.175, 0.055, 0.012, 28));
    b.add(iron, xf(b.box(0.2, 0.025, 0.045, 0.01), 0.27, 0.045, 0, 0, 0, 0.15));
    b.add(ironL, xf(b.tor(0.016, 0.006, 12, 5), 0.355, 0.058, 0, H, 0, 0.15));
    b.add(iron, xf(b.box(0.05, 0.02, 0.05, 0.008), -0.19, 0.045));
    b.add(white, xf(b.sph(0.075, 16), -0.02, 0.014, 0.01, 0, 0, 0, 1, 0.12, 0.85));
    b.add(yolk, xf(b.sph(0.03, 12, 0, H), -0.01, 0.018, 0.02));
    b.add(butter, xf(b.box(0.035, 0.02, 0.03, 0.005), 0.07, 0.02, -0.06, 0, 0.4, 0));
  },

  "quilt-stack": (b) => {
    const tex = b.tex(128, 128, paintPatchwork);
    const cols = ["#c9473f", "#3f6fa8", "#d9a33a", "#5a8f4e"], r = b.rand(4);
    let top = 0;
    for (let i = 0; i < cols.length; i++) {
      const h = 0.055;
      b.add(b.map(tex, cols[i]!), xf(b.box(0.36 - i * 0.012, h, 0.3 - i * 0.01, 0.02), (r() - 0.5) * 0.02, top + h / 2, (r() - 0.5) * 0.02, 0, (r() - 0.5) * 0.12, 0));
      top += h;
    }
    const ribbon = b.t("#efe3c4");
    b.add(ribbon, xf(b.box(0.03, top + 0.008, 0.31), 0, top / 2));
    b.add(ribbon, xf(b.tor(0.025, 0.008, 12, 5), -0.025, top + 0.02, 0, 0, 0, 0.5));
    b.add(ribbon, xf(b.tor(0.025, 0.008, 12, 5), 0.025, top + 0.02, 0, 0, 0, -0.5));
  },

  banjo: (b) => {
    const head = b.t("#f2ead6"), rim = b.t(WOOD_L), wood = b.t(WOOD), dark = b.t(WOOD_D), metal = b.t("#c2c8ce"), peg = b.t("#efe3c4");
    b.add(rim, xf(b.cyl(0.13, 0.13, 0.06, 28), 0, 0.03));
    b.add(head, xf(b.cyl(0.115, 0.115, 0.004, 28), 0, 0.062));
    b.add(metal, xf(b.tor(0.122, 0.008, 28, 5), 0, 0.062, 0, H));
    if (!b.lo) for (let i = 0; i < 12; i++) {
      const a = (i * TAU) / 12;
      b.fine(metal, xf(b.box(0.008, 0.04, 0.008), Math.cos(a) * 0.133, 0.035, Math.sin(a) * 0.133));
    }
    b.add(wood, xf(b.box(0.36, 0.025, 0.05, 0.006), 0.29, 0.07));
    b.add(dark, xf(b.box(0.34, 0.008, 0.046), 0.29, 0.086));
    b.add(wood, xf(b.box(0.1, 0.03, 0.075, 0.01), 0.51, 0.068, 0, 0, 0, -0.12));
    for (const x of [0.49, 0.53]) for (const s of [-1, 1]) b.add(peg, xf(b.cyl(0.008, 0.008, 0.04, 6), x, 0.07, s * 0.05, H));
    b.add(peg, xf(b.cyl(0.007, 0.007, 0.035, 6), 0.2, 0.075, 0.035, H));
    b.add(dark, xf(b.box(0.012, 0.018, 0.06), -0.04, 0.072));
    b.add(metal, xf(b.box(0.04, 0.008, 0.05, 0.003), -0.1, 0.068));
    for (let i = 0; i < 4; i++) b.fine(metal, xf(b.box(0.58, 0.0025, 0.0025), 0.18, 0.092, -0.015 + i * 0.01));
  },

  harmonica: (b) => {
    const cloth = b.t("#a8323a"), tin = b.t("#c7ced4"), comb = b.t(WOOD_L), dark = b.t(INKC);
    b.add(cloth, xf(b.box(0.36, 0.008, 0.22, 0.004), 0, 0.004, 0, 0, 0.12, 0));
    b.add(cloth, xf(b.box(0.2, 0.008, 0.14, 0.004), 0.06, 0.011, 0.03, 0, -0.3, 0));
    const h = b.pivot(0, 0.015, 0);
    h.rotation.y = 0.2;
    b.add(comb, xf(b.box(0.28, 0.028, 0.05), 0, 0.022), h);
    b.add(tin, xf(b.box(0.3, 0.012, 0.064, 0.005), 0, 0.006), h);
    b.add(tin, xf(b.box(0.3, 0.014, 0.064, 0.006), 0, 0.042), h);
    for (let i = 0; i < 10; i++) b.fine(dark, xf(b.box(0.016, 0.012, 0.004), -0.117 + i * 0.026, 0.022, 0.026), h);
    for (const z of [-0.012, 0.012]) b.fine(dark, xf(b.box(0.24, 0.0015, 0.002), 0, 0.0495, z), h);
  },

  "moonshine-jug": (b) => {
    const cream = b.t("#efe2c2"), brown = b.t("#7a4a26"), cork = b.t("#c49a62"), mark = b.t("#3a2416");
    b.add(cream, b.lathe([0, 0, 0.12, 0, 0.14, 0.05, 0.145, 0.12, 0.14, 0.17, 0, 0.17], 22));
    b.add(brown, b.lathe([0, 0.17, 0.14, 0.17, 0.12, 0.23, 0.07, 0.28, 0.04, 0.3, 0.04, 0.34, 0.046, 0.35, 0, 0.35], 22));
    b.add(cork, xf(b.cyl(0.036, 0.03, 0.045, 10), 0, 0.365));
    b.add(brown, xf(b.tor(0.05, 0.014, 14, 6, PI), 0.06, 0.27, 0, 0, 0, -1.1));
    for (let i = 0; i < 3; i++) {
      const x = -0.04 + i * 0.04;
      for (const r of [0.6, -0.6]) b.fine(mark, xf(b.box(0.006, 0.04, 0.006), x, 0.1, 0.142, 0, 0, r));
    }
  },

  "rocking-horse": (b) => {
    const wood = b.t("#c98a4e"), rock = b.t("#7a4e2c"), red = b.t("#c0392b"), mane = b.t("#f2e2c4"), dark = b.t(INKC);
    const R = 0.6, rp = b.pivot(0, R, 0), y0 = -R;
    for (const z of [-0.06, 0.06]) b.add(rock, xf(b.tor(R, 0.012, 32, 6, 0.8), 0, 0, z, 0, 0, -H - 0.4), rp);
    for (const x of [-0.2, 0.2]) b.add(rock, xf(b.box(0.03, 0.02, 0.14), x, -R * Math.cos(Math.asin(x / R)) + 0.016, 0), rp);
    for (const x of [-0.12, 0.12]) for (const z of [-0.055, 0.055]) {
      b.limb(wood, [x, -R * Math.cos(Math.asin(x / R)) + 0.01, z, x * 0.8, y0 + 0.22, z * 0.6], 0.012, 0.014, rp);
    }
    b.add(wood, xf(b.cap(0.065, 0.2, 14), 0, y0 + 0.24, 0, 0, 0, H), rp);
    b.add(wood, xf(b.cap(0.04, 0.1, 10), 0.14, y0 + 0.32, 0, 0, 0, -0.6), rp);
    b.add(wood, xf(b.box(0.13, 0.065, 0.06, 0.02), 0.2, y0 + 0.39, 0, 0, 0, -0.35), rp);
    for (const z of [-0.02, 0.02]) {
      b.add(wood, xf(b.cone(0.012, 0.035, 6), 0.165, y0 + 0.445, z), rp);
      b.add(dark, xf(b.sph(0.009, 6), 0.205, y0 + 0.405, z * 1.55), rp);
    }
    for (let i = 0; i < 5; i++) b.add(mane, xf(b.sph(0.02, 8), 0.09 + i * 0.016, y0 + 0.33 + i * 0.024, 0), rp);
    b.add(red, xf(b.box(0.1, 0.02, 0.11, 0.008), -0.01, y0 + 0.305, 0), rp);
    b.fine(red, xf(b.tor(0.035, 0.005, 14, 4), 0.235, y0 + 0.375, 0, 0, H, 0), rp);
    b.add(mane, xf(b.cone(0.03, 0.12, 8), -0.18, y0 + 0.22, 0, 0, 0, 2.3), rp);
    return (t) => { rp.rotation.z = 0.1 * Math.sin(t * 1.6); };
  },

  "cuckoo-clock": (b) => {
    const wood = b.t("#7a4a28"), dark = b.t("#4a2c18"), face = b.t("#f3e8cc"), hand = b.t(INKC), brass = b.gold(0.7), leaf = b.t("#5a3a1e"), bird = b.t("#f0c430"), beak = b.t("#e07a2a");
    b.add(dark, xf(b.box(0.26, 0.03, 0.16, 0.01), 0, 0.015));
    b.add(wood, xf(b.box(0.22, 0.3, 0.12, 0.012), 0, 0.18));
    for (const s of [-1, 1]) b.add(dark, xf(b.box(0.17, 0.016, 0.16), s * 0.065, 0.365, 0, 0, 0, -s * 0.6));
    for (let i = 0; i < 5; i++) b.add(leaf, xf(b.sph(0.022, 8), -0.06 + i * 0.03, 0.42 + (i % 2) * 0.01, 0.02, 0, 0, 0, 1, 0.6, 0.5));
    b.add(face, xf(b.cyl(0.065, 0.065, 0.01, 24), 0, 0.22, 0.061, H));
    for (let i = 0; i < 12; i++) {
      const a = (i * TAU) / 12;
      b.fine(hand, xf(b.box(0.004, 0.012, 0.002), Math.sin(a) * 0.052, 0.22 + Math.cos(a) * 0.052, 0.067, 0, 0, -a));
    }
    const minute = b.pivot(0, 0.22, 0.068), hour = b.pivot(0, 0.22, 0.069);
    b.fine(hand, xf(b.box(0.005, 0.048, 0.002), 0, 0.022), minute);
    b.fine(hand, xf(b.box(0.007, 0.032, 0.002), 0, 0.014), hour);
    hour.rotation.z = -1.2;
    b.add(dark, xf(b.box(0.05, 0.05, 0.004), 0, 0.31, 0.061));
    const bp = b.pivot(0, 0.31, 0.02);
    b.add(bird, xf(b.sph(0.02, 10), 0, 0, 0, 0, 0, 0, 1, 0.9, 1.2), bp);
    b.add(beak, xf(b.cone(0.007, 0.018, 6), 0, 0, 0.03, H), bp);
    const pend = b.pivot(0, 0.15, 0.075);
    b.fine(brass, xf(b.box(0.006, 0.09, 0.004), 0, -0.045), pend);
    b.add(brass, xf(b.cyl(0.024, 0.024, 0.006, 16), 0, -0.095, 0, H), pend);
    const sp = b.sparkle(0.06, 0.25, 0.08, 0.02);
    return (t) => {
      pend.rotation.z = 0.35 * Math.sin(t * PI);
      minute.rotation.z = -t * 0.1;
      hour.rotation.z = -1.2 - t * 0.0083;
      const ph = t % 8;
      bp.position.z = 0.02 + (ph < 1.2 ? Math.sin((ph / 1.2) * PI) * 0.06 : 0);
      twinkle(sp, t, 0.5);
    };
  },

  "tea-kettle": (b) => {
    const enamel = b.t("#3d6fa8"), white = b.t("#f1efe8"), black = b.t("#2a2a30"), wood = b.t(WOOD_D);
    b.add(enamel, b.lathe([0, 0, 0.12, 0, 0.15, 0.04, 0.155, 0.09, 0.13, 0.15, 0.08, 0.18, 0.06, 0.185, 0, 0.185], 22));
    b.add(enamel, b.lathe([0, 0.183, 0.065, 0.183, 0.05, 0.2, 0.015, 0.21, 0, 0.21], 16));
    b.add(black, xf(b.sph(0.016, 8), 0, 0.222));
    b.add(enamel, b.tube([0.12, 0.06, 0, 0.2, 0.12, 0, 0.235, 0.17, 0], 0.018, 12, 8));
    b.fine(black, xf(b.tor(0.11, 0.008, 18, 5, PI), 0, 0.17));
    b.add(wood, xf(b.cyl(0.016, 0.016, 0.08, 10), 0, 0.28, 0, 0, 0, H));
    b.add(white, xf(b.tor(0.135, 0.008, 24, 5), 0, 0.02, 0, H));
    if (!b.lo) {
      const r = b.rand(9);
      for (let i = 0; i < 14; i++) {
        const a = r() * TAU, y = 0.05 + r() * 0.08;
        b.fine(white, xf(b.sph(0.005, 5), Math.cos(a) * 0.154, y, Math.sin(a) * 0.154));
      }
    }
  },

  "candle-stub": (b) => {
    const tin = b.t("#9aa4ad"), wax = b.t("#f4e9cf"), wick = b.t(INKC);
    b.add(tin, b.cup(0.11, 0.12, 0.03, 0.008, 24));
    b.add(tin, xf(b.tor(0.035, 0.008, 12, 6), 0.14, 0.03));
    b.add(wax, xf(b.cyl(0.045, 0.048, 0.1, 16), 0, 0.058));
    b.add(wax, xf(b.sph(0.07, 14, 0, H), 0, 0.008, 0, 0, 0, 0, 1, 0.15, 1));
    for (const [a, l] of [[0.3, 0.04], [2.1, 0.06], [4, 0.03]] as const) b.add(wax, xf(b.cap(0.008, l, 6), Math.cos(a) * 0.047, 0.09 - l / 2, Math.sin(a) * 0.047));
    b.fine(wick, xf(b.cyl(0.002, 0.002, 0.016, 4), 0, 0.114));
    const fl = b.flame(0, 0.115, 0, 1);
    b.add(b.halo("#ffb347", 0.2), xf(b.sph(0.06, 12), 0, 0.14));
    return (t) => flick(b.kit, fl, t, 1.3);
  },

  "rag-doll": (b) => {
    const tex = b.tex(64, 64, paintGingham);
    const dress = b.map(tex, "#c9473f"), skin = b.t("#f3d6b8"), hair = b.t("#e07a3a"), dark = b.t(INKC), cheek = b.t("#f0a0a0"), apron = b.t("#f6f1e6"), shoe = b.t("#3a2a2a");
    b.add(dress, b.lathe([0, 0, 0.11, 0, 0.1, 0.04, 0.06, 0.14, 0.04, 0.18, 0, 0.18], 16));
    b.add(apron, xf(b.box(0.08, 0.1, 0.01, 0.004), 0, 0.08, 0.085, -0.3));
    b.add(skin, xf(b.sph(0.07, 16), 0, 0.245));
    for (let i = 0; i < 9; i++) {
      const a = PI * 0.1 + (i / 8) * PI * 0.8;
      b.add(hair, xf(b.sph(0.03, 8), Math.cos(a) * 0.065, 0.27 + Math.sin(a) * 0.035, -0.02 - Math.sin(a) * 0.02));
    }
    for (const s of [-1, 1]) {
      b.add(hair, xf(b.sph(0.03, 8), s * 0.08, 0.215, -0.01));
      b.fine(dark, xf(b.cyl(0.009, 0.009, 0.004, 8), s * 0.025, 0.255, 0.067, H));
      b.fine(cheek, xf(b.sph(0.012, 6), s * 0.04, 0.232, 0.06, 0, 0, 0, 1, 0.6, 0.4));
      b.add(skin, xf(b.cap(0.016, 0.07, 8), s * 0.07, 0.13, 0.02, 0.4, 0, s * 0.5));
      b.add(skin, xf(b.cap(0.018, 0.08, 8), s * 0.04, 0.02, 0.1, H));
      b.add(shoe, xf(b.sph(0.022, 8), s * 0.04, 0.022, 0.16));
      for (let k = 0; k < 2; k++) b.fine(apron, xf(b.tor(0.019, 0.004, 10, 4), s * 0.04, 0.02, 0.08 + k * 0.03));
    }
    b.fine(dark, xf(b.tor(0.02, 0.003, 10, 4, PI), 0, 0.232, 0.065, 0, 0, PI));
  },

  "honey-pot": (b) => {
    const pot = b.t("#e0a634"), potD = b.t("#b57a1e"), honey = b.t("#f0a020", "#a85a00", 0.3), wood = b.t(WOOD_L), bee = b.t("#f2c230"), black = b.t(INKC), wing = b.glass("#eaf6ff", 0.6);
    b.add(pot, b.lathe([0, 0, 0.1, 0, 0.13, 0.06, 0.13, 0.14, 0.1, 0.19, 0.095, 0.2, 0, 0.2], 22));
    b.add(potD, b.lathe([0, 0.2, 0.105, 0.2, 0.1, 0.215, 0.06, 0.235, 0, 0.24], 20));
    b.add(potD, xf(b.tor(0.13, 0.008, 22, 5), 0, 0.06, 0, H));
    b.add(wood, xf(b.cyl(0.008, 0.008, 0.2, 8), 0.06, 0.28, 0, 0, 0, -0.5));
    b.add(wood, xf(b.sph(0.016, 8), 0.107, 0.367));
    b.add(honey, xf(b.cap(0.012, 0.05, 8), 0.125, 0.16, 0.03));
    b.add(honey, xf(b.sph(0.03, 10), 0.13, 0.002, 0.05, 0, 0, 0, 1, 0.12, 1));
    const bz = b.pivot(-0.03, 0.25, 0.02);
    b.add(bee, xf(b.sph(1, 10), 0, 0, 0, 0, 0.4, 0, 0.022, 0.018, 0.03), bz);
    for (const z of [-0.008, 0.01]) b.fine(black, xf(b.tor(0.019, 0.003, 12, 4), 0, 0, z, 0, 0.4, 0, 1, 0.9, 1), bz);
    for (const s of [-1, 1]) b.add(wing, xf(b.sph(1, 8), s * 0.016, 0.018, -0.005, 0, 0, s * 0.5, 0.014, 0.003, 0.02), bz);
    if (!b.lo) for (let i = 0; i < 6; i++) {
      const a = (i * TAU) / 6 + 0.3;
      b.fine(potD, aim(b.cyl(0.012, 0.012, 0.004, 6), Math.cos(a) * 0.131, 0.1, Math.sin(a) * 0.131, Math.cos(a), 0, Math.sin(a)));
    }
  },

  // ---------------- forest ----------------
  acorn: (b) => {
    const nut = b.t("#b9824a"), cap = b.t("#7a5a36"), capD = b.t("#5e4228"), stem = b.t("#5a3e22"), leaf = b.t("#7aa04a"), vein = b.t("#5a8038");
    b.add(leaf, xf(b.ext(leafPts(0.34, 0.12, 4, 0.35, b.lo ? 12 : 24), 0.008, 0.002), 0, 0.006, 0.17, -H, 0, 0.3));
    b.fine(vein, xf(b.box(0.004, 0.003, 0.3), -0.05, 0.012, 0.03, 0, 0.3, 0));
    const a = b.pivot(0, 0.105, 0);
    a.rotation.set(0.2, 0.3, 1.2);
    b.add(nut, b.lathe([0, -0.1, 0.03, -0.088, 0.075, -0.05, 0.1, 0, 0.105, 0.06, 0.095, 0.1, 0, 0.1], 18), a);
    b.add(cap, xf(b.sph(0.115, 18, 0, H * 1.15), 0, 0.075, 0, 0, 0, 0, 1, 0.6, 1), a);
    if (!b.lo) for (let i = 0; i < 14; i++) {
      const th = (i * TAU) / 7 + (i >= 7 ? 0.45 : 0), ph = i >= 7 ? 0.7 : 1.25;
      b.fine(capD, xf(b.sph(0.016, 6), Math.sin(ph) * Math.cos(th) * 0.115, 0.075 + Math.cos(ph) * 0.07, Math.sin(ph) * Math.sin(th) * 0.115), a);
    }
    b.add(stem, xf(b.cyl(0.01, 0.014, 0.05, 8), 0.005, 0.16, 0, 0, 0, -0.3), a);
  },

  pinecone: (b) => {
    const scale = b.t("#8a5632"), tipC = b.t("#c79a62"), core = b.t("#5a3a20");
    b.add(core, b.lathe([0, 0, 0.04, 0.03, 0.06, 0.12, 0.045, 0.25, 0, 0.31], 12));
    const L = b.lo ? 6 : b.hi ? 11 : 9, C = b.lo ? 6 : 9;
    for (let l = 0; l < L; l++) {
      const u = l / (L - 1), y = 0.03 + u * 0.26, rr = 0.03 + 0.06 * Math.sin(PI * (0.2 + 0.8 * u));
      const s = 0.55 + 0.45 * Math.sin(PI * (0.15 + 0.85 * u)), tilt = 0.7 - u * 0.5;
      for (let k = 0; k < C; k++) {
        const th = (k / C) * TAU + l * 2.4, cx = Math.cos(th), cz = Math.sin(th);
        b.add(scale, xf(b.sph(1, 6), cx * (rr + 0.02 * s), y, cz * (rr + 0.02 * s), 0, -th, tilt, 0.035 * s, 0.011 * s, 0.03 * s));
        b.fine(tipC, xf(b.sph(1, 5), cx * (rr + 0.048 * s), y + 0.03 * s * tilt, cz * (rr + 0.048 * s), 0, -th, tilt, 0.012 * s, 0.008 * s, 0.022 * s));
      }
    }
  },

  "mushroom-cluster": (b) => {
    const log = b.t("#6e4a2e"), logEnd = b.t("#c9a06a"), moss = b.t("#6f9a3e"), stem = b.t("#efe6d0"), red = b.t("#d1402f"), spot = b.t("#fbf6ea"), brown = b.t("#c98a4a");
    b.add(log, xf(b.cyl(0.08, 0.08, 0.4, 16), 0, 0.08, 0, 0, 0, H));
    for (const x of [-0.2, 0.2]) b.add(logEnd, xf(b.cyl(0.07, 0.07, 0.004, 16), x, 0.08, 0, 0, 0, H));
    for (const x of [-0.2, 0.2]) b.fine(log, xf(b.tor(0.035, 0.004, 14, 4), x * 1.012, 0.08, 0, 0, H, 0));
    const list: readonly (readonly [number, number, number, number, number, boolean])[] = [
      [-0.08, 0.155, 0.0, 0.1, 0.06, true], [0.03, 0.155, 0.03, 0.14, 0.075, true], [0.12, 0.155, -0.02, 0.07, 0.04, true],
      [-0.15, 0, 0.1, 0.06, 0.04, false], [0.16, 0, 0.11, 0.05, 0.035, false],
    ];
    for (const [x, y, z, h, r, isRed] of list) {
      b.add(stem, xf(b.cyl(r * 0.3, r * 0.4, h, 10), x, y + h / 2, z));
      b.add(isRed ? red : brown, xf(b.sph(r, 14, 0, H), x, y + h - r * 0.1, z, 0, 0, 0, 1, 0.7, 1));
      if (isRed) for (let i = 0; i < 4; i++) {
        const th = i * 1.7, ph = 0.6 + (i % 2) * 0.4;
        b.fine(spot, xf(b.sph(r * 0.16, 6), x + Math.sin(ph) * Math.cos(th) * r, y + h - r * 0.1 + Math.cos(ph) * r * 0.7, z + Math.sin(ph) * Math.sin(th) * r, 0, 0, 0, 1, 0.5, 1));
      }
    }
    for (const x of [-0.14, 0.08]) b.add(moss, xf(b.sph(0.05, 8), x, 0.15, -0.03, 0, 0, 0, 1, 0.3, 0.8));
  },

  "potted-fern": (b) => {
    const pot = b.t("#c0643c"), potD = b.t("#9a4c2c"), soil = b.t("#4a3222"), frond = b.t("#4f9a46"), frondL = b.t("#7cc35e");
    b.add(pot, b.cup(0.09, 0.12, 0.16, 0.012, 22));
    b.add(potD, xf(b.tor(0.124, 0.016, 22, 6), 0, 0.16, 0, H));
    b.add(soil, xf(b.cyl(0.112, 0.112, 0.01, 18), 0, 0.15));
    const N = b.lo ? 5 : 8, K = b.lo ? 5 : b.hi ? 11 : 8, r = b.rand(21);
    for (let i = 0; i < N; i++) {
      const th = (i / N) * TAU + r() * 0.4, c = Math.cos(th), s = Math.sin(th), reach = 0.26 + r() * 0.08, lift = 0.3 + r() * 0.08;
      const pts = [0, 0.15, 0, c * 0.08, lift, s * 0.08, c * reach * 0.7, lift + 0.02, s * reach * 0.7, c * reach, lift - 0.1, s * reach];
      b.fine(frond, b.tube(pts, 0.004, 12, 4));
      const cv = b.curve(pts), px = -s, pz = c, ry = -(th + H);
      for (let k = 1; k <= K; k++) {
        const u = 0.15 + (k / K) * 0.82, sz = 1 - u * 0.65;
        cv.getPoint(u, _a);
        for (const side of [-1, 1]) {
          b.fine(k % 2 ? frond : frondL, xf(b.sph(1, 6), _a.x + px * side * 0.026 * sz, _a.y, _a.z + pz * side * 0.026 * sz, 0, ry, 0, 0.03 * sz, 0.006, 0.012 * sz));
        }
      }
    }
  },

  "birch-canoe": (b) => {
    const bark = b.ds("#f1ede2"), mark = b.t("#2d2a28"), gun = b.t(WOOD_L), wood = b.t(WOOD), cradle = b.t(WOOD_D);
    const L = 0.25, W = 0.065, y0 = 0.12;
    b.add(bark, warp(xf(b.sph(1, 22, H, H), 0, y0, 0, 0, 0, 0, L, 0.08, W), (v) => { const u = v.x / L; v.y += 0.05 * u * u * u * u; }));
    const ring: number[] = [];
    const RN = b.lo ? 16 : 28;
    for (let i = 0; i < RN; i++) {
      const a = (i / RN) * TAU, x = Math.cos(a) * L, u = x / L;
      ring.push(x, y0 + 0.05 * u * u * u * u, Math.sin(a) * W);
    }
    b.add(gun, b.tube(ring, 0.007, RN * 2, 5, true));
    for (const x of [-0.17, -0.09, 0.02, 0.11, 0.18]) for (const s of [-1, 1]) {
      const zz = W * Math.sqrt(Math.max(0, 1 - (x / L) ** 2));
      b.fine(mark, xf(b.box(0.018, 0.004, 0.002), x, y0 - 0.02, s * (zz - 0.004), s * 0.4, 0, 0));
    }
    for (const x of [-0.1, 0, 0.1]) b.add(wood, xf(b.box(0.016, 0.008, 2 * W * Math.sqrt(1 - (x / L) ** 2)), x, y0 - 0.005));
    b.add(wood, xf(b.cyl(0.005, 0.005, 0.2, 6), 0, y0 + 0.002, 0.01, 0, 0.25, H));
    b.add(wood, xf(b.sph(1, 10), 0.11, y0 + 0.004, 0.04, 0, 0.25, 0, 0.04, 0.006, 0.018));
    for (const x of [-0.12, 0.12]) b.add(cradle, xf(b.box(0.04, 0.05, 0.13, 0.008), x, 0.025));
  },

  "owl-figurine": (b) => {
    const body = b.t("#8a6040"), wing = b.t("#6e4a30"), belly = b.t("#d9bf94"), face = b.t("#efe0c0"), eye = b.t("#f2c230"), dark = b.t(INKC), beak = b.t("#e08a2a"), branch = b.t("#5a3e26");
    b.add(branch, xf(b.cyl(0.03, 0.028, 0.42, 12), 0, 0.03, 0.02, 0, 0, H));
    b.add(branch, xf(b.sph(0.03, 8), -0.21, 0.03, 0.02));
    b.add(body, xf(b.sph(0.11, 18), 0, 0.17, 0, 0, 0, 0, 1, 1.25, 0.9));
    b.add(belly, xf(b.sph(0.085, 14), 0, 0.15, 0.04, 0, 0, 0, 1, 1.1, 0.7));
    for (const s of [-1, 1]) {
      b.add(face, xf(b.sph(0.05, 12), s * 0.042, 0.24, 0.07, 0, 0, 0, 1, 1, 0.35));
      b.add(eye, xf(b.sph(0.028, 10), s * 0.042, 0.245, 0.084));
      b.add(dark, xf(b.sph(0.014, 8), s * 0.042, 0.247, 0.106));
      b.add(body, xf(b.cone(0.022, 0.06, 6), s * 0.065, 0.32, 0.02, 0, 0, -s * 0.4));
      b.add(wing, xf(b.sph(0.08, 12), s * 0.095, 0.16, -0.01, 0, 0, 0, 0.35, 1, 0.85));
      b.add(beak, xf(b.sph(0.016, 6), s * 0.03, 0.06, 0.08));
    }
    b.add(beak, xf(b.cone(0.012, 0.035, 6), 0, 0.21, 0.1, PI - 0.3));
    if (!b.lo) for (let i = 0; i < 6; i++) b.fine(wing, xf(b.tor(0.012, 0.003, 8, 3, PI), -0.03 + (i % 3) * 0.03, 0.12 + Math.floor(i / 3) * 0.035, 0.1, 0, 0, PI));
  },

  "deer-antler": (b) => {
    const bone = b.t("#e6d8b8"), burr = b.t("#b89f78"), tipC = b.t("#f6efdc");
    const beam = [-0.22, 0.035, 0, -0.1, 0.05, 0.03, 0.02, 0.06, 0.02, 0.12, 0.09, -0.01, 0.22, 0.16, -0.03];
    b.limb(bone, beam, 0.026, 0.012);
    b.add(burr, aim(b.tor(0.032, 0.012, 14, 6), -0.215, 0.035, 0, 0, 0, 1), b.root);
    for (const [bx, by, bz, ex, ey, ez] of [[-0.1, 0.05, 0.03, -0.12, 0.17, 0.06], [0.0, 0.058, 0.02, 0.0, 0.2, 0.04], [0.1, 0.085, -0.005, 0.12, 0.22, 0.0]] as const) {
      b.limb(bone, [bx, by, bz, (bx + ex) / 2 + 0.01, (by + ey) / 2, (bz + ez) / 2, ex, ey, ez], 0.016, 0.008);
      b.add(tipC, xf(b.sph(0.008, 6), ex, ey, ez));
    }
    b.add(tipC, xf(b.sph(0.012, 6), 0.22, 0.16, -0.03));
  },

  "walking-stick": (b) => {
    const wood = b.t("#8a5a34"), wrap = b.t("#4a2e1a"), stone = b.t("#7a7f86"), knob = b.t("#6e4426"), bead1 = b.t("#3fb8b0"), bead2 = b.t("#c8433a"), cord = b.t("#d9c8a0");
    b.add(stone, xf(b.cyl(0.1, 0.12, 0.04, 14), 0, 0.02));
    const pts: number[] = [];
    for (let i = 0; i <= 6; i++) {
      const u = i / 6;
      pts.push(Math.sin(u * 7) * 0.012, 0.03 + u * 0.5, Math.cos(u * 5) * 0.008);
    }
    b.limb(wood, pts, 0.017, 0.014);
    b.add(knob, xf(b.sph(0.03, 12), pts[18]!, 0.55, pts[20]!, 0, 0, 0, 1, 0.85, 1));
    for (let i = 0; i < 4; i++) {
      const y = 0.42 + i * 0.016, u = (y - 0.03) / 0.5;
      b.add(wrap, xf(b.tor(0.017, 0.005, 12, 5), Math.sin(u * 7) * 0.012, y, Math.cos(u * 5) * 0.008, H));
    }
    b.rod(cord, 0.0, 0.41, 0.016, 0.02, 0.33, 0.03, 0.002);
    b.add(bead1, xf(b.sph(0.01, 8), 0.012, 0.37, 0.024));
    b.add(bead2, xf(b.sph(0.009, 8), 0.02, 0.335, 0.03));
  },

  "hornet-nest": (b) => {
    const paper = b.t("#b8b0a2"), stripe = b.t("#d6cfc0"), hole = b.t("#2a2622"), wood = b.t(WOOD), twig = b.t("#5e4630");
    b.add(wood, xf(b.box(0.32, 0.025, 0.14, 0.008), 0, 0.0125));
    for (const x of [-0.13, 0.13]) b.add(wood, xf(b.cyl(0.01, 0.012, 0.42, 8), x, 0.23));
    b.add(twig, xf(b.cyl(0.012, 0.012, 0.3, 8), 0, 0.43, 0, 0, 0, H));
    const prof = [0, 0.1, 0.05, 0.11, 0.1, 0.16, 0.115, 0.23, 0.1, 0.3, 0.06, 0.36, 0.02, 0.4, 0, 0.41];
    b.add(paper, warp(b.lathe(prof, 18), (v) => { const a = Math.atan2(v.z, v.x), f = 1 + 0.04 * Math.sin(4 * a + v.y * 20); v.x *= f; v.z *= f; }));
    for (const [y, r] of [[0.16, 0.1], [0.21, 0.114], [0.26, 0.112], [0.31, 0.097], [0.35, 0.07]] as const) b.fine(stripe, xf(b.tor(r + 0.003, 0.005, 20, 4), 0, y, 0, H));
    b.add(hole, xf(b.cyl(0.025, 0.025, 0.006, 12), 0, 0.12, 0.045, 0.9));
    b.limb(twig, [0, 0.4, 0, 0.01, 0.43, 0], 0.01, 0.008);
  },

  "robin-nest": (b) => {
    const nest = b.t("#8a6a42"), nestD = b.t("#6a4e30"), inner = b.t("#5a4028"), egg = b.t("#7fc8d6");
    b.add(nest, xf(b.tor(0.12, 0.05, 22, 10), 0, 0.055, 0, H, 0, 0, 1, 1, 0.8));
    b.add(inner, xf(b.sph(0.12, 16, H, H), 0, 0.07, 0, 0, 0, 0, 1, 0.45, 1));
    const r = b.rand(5), T = b.lo ? 8 : 16;
    for (let i = 0; i < T; i++) b.fine(nestD, xf(b.tor(0.15 + r() * 0.02, 0.004, 14, 3, 1 + r() * 1.5), 0, 0.04 + r() * 0.05, 0, H + (r() - 0.5) * 0.5, r() * TAU, (r() - 0.5) * 0.3));
    for (const [x, z, ry] of [[-0.035, 0.02, 0.3], [0.035, 0.025, -0.5], [0, -0.035, 1.2]] as const) b.add(egg, xf(b.sph(0.035, 12), x, 0.075, z, 1.2, ry, 0, 1, 1.25, 1));
  },

  "carved-bear": (b) => {
    const wood = b.t("#b07a48"), stump = b.t("#6a4226"), ringC = b.t("#c99a62"), nose = b.t(INKC), fish = b.t("#9fb4c4");
    b.add(stump, xf(b.cyl(0.13, 0.14, 0.06, 18), 0, 0.03));
    b.fine(ringC, xf(b.tor(0.08, 0.004, 18, 3), 0, 0.061, 0, H));
    b.add(wood, xf(b.sph(0.1, 16), 0, 0.16, 0, 0, 0, 0, 1, 1.15, 0.9));
    b.add(wood, xf(b.sph(0.07, 14), 0, 0.29, 0.02));
    b.add(wood, xf(b.sph(0.032, 10), 0, 0.28, 0.075, 0, 0, 0, 1, 0.8, 1));
    b.add(nose, xf(b.sph(0.012, 6), 0, 0.29, 0.105));
    for (const s of [-1, 1]) {
      b.add(wood, xf(b.sph(0.025, 8), s * 0.05, 0.345, 0.0));
      b.add(nose, xf(b.sph(0.008, 6), s * 0.025, 0.305, 0.08));
      b.add(wood, xf(b.cap(0.026, 0.07, 8), s * 0.06, 0.19, 0.07, 1.1, 0, s * 0.3));
      b.add(wood, xf(b.cap(0.03, 0.05, 8), s * 0.06, 0.09, 0.08, H, 0, 0));
    }
    b.add(fish, xf(b.sph(1, 10), 0, 0.18, 0.12, 0, 0, 0, 0.065, 0.022, 0.016));
    b.add(fish, xf(b.cone(0.02, 0.03, 4), 0.075, 0.18, 0.12, 0, 0, -H));
  },

  geode: (b) => {
    const rock = b.t("#7a6f68"), rind = b.t("#d8d0c8"), wood = b.t(WOOD_D), back = b.t("#4a2470", "#3a1060", 0.6);
    const crystal = b.t("#9b59d0", "#7a2fc8", 1.4);
    b.add(wood, xf(b.box(0.28, 0.03, 0.14, 0.01), 0, 0.015));
    for (const x of [-0.08, 0.08]) b.add(wood, xf(b.box(0.03, 0.06, 0.06), x, 0.05, -0.01));
    const c = 0.17;
    b.add(rock, warp(xf(b.sph(0.14, 18, 0, H), 0, 0, 0, -H, 0, 0, 1, 1, 0.8), (v) => {
      const f = 1 + 0.06 * Math.sin(v.x * 40) * Math.cos(v.y * 33);
      v.x *= f; v.y *= f;
    }).translate(0, c, 0));
    b.add(rind, xf(b.tor(0.13, 0.012, 24, 6), 0, c, 0));
    b.add(back, xf(b.sph(0.12, 16, 0, H), 0, c, -0.005, -H, 0, 0, 1, 1, 0.6));
    const r = b.rand(33), K = b.lo ? 12 : 22;
    for (let i = 0; i < K; i++) {
      const a = r() * TAU, rr = 0.03 + r() * 0.08, dx = Math.cos(a) * rr, dy = Math.sin(a) * rr, dz = -0.07 * Math.sqrt(Math.max(0, 1 - (rr / 0.12) ** 2));
      b.add(crystal, aim(xf(b.cone(0.012 + r() * 0.008, 0.04 + r() * 0.03, 5), 0, 0.02), dx, c + dy, dz, -dx * 0.6, -dy * 0.6, 0.6 + r() * 0.3));
    }
    const glowP = b.pivot(0, c, -0.01);
    b.add(b.halo("#c890ff", 0.3), b.sph(0.08, 12), glowP);
    const sp = b.sparkle(0.03, c + 0.04, 0.04, 0.02);
    return (t) => { crystal.emissiveIntensity = 1.3 + 0.35 * Math.sin(t * 1.4); twinkle(sp, t, 0.7); };
  },

  "golden-acorn": (b) => {
    const gold = b.t("#f5c84a", "#c88a10", 1.1), capG = b.t("#d9a030", "#9a6a08", 0.9), wood = b.t("#3e2a1c"), vel = b.t("#2c4a7a"), tassel = b.gold(0.5);
    b.add(wood, b.lathe([0, 0, 0.12, 0, 0.12, 0.02, 0.09, 0.035, 0.07, 0.08, 0.1, 0.1, 0.1, 0.115, 0, 0.115], 20));
    b.add(vel, xf(b.box(0.15, 0.04, 0.15, 0.018), 0, 0.135));
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) {
      b.add(tassel, xf(b.sph(0.01, 6), x * 0.07, 0.15, z * 0.07));
      b.add(tassel, xf(b.cone(0.012, 0.035, 6), x * 0.075, 0.13, z * 0.075, PI));
    }
    const sp = b.pivot(0, 0.155, 0);
    // Few lathe segments on purpose: a faceted, gem-cut look.
    b.add(gold, b.lathe([0, 0, 0.03, 0.01, 0.06, 0.045, 0.072, 0.1, 0.068, 0.14, 0, 0.145], 8), sp);
    b.add(capG, xf(new THREE.SphereGeometry(0.08, 8, 5, 0, TAU, 0, H * 1.1), 0, 0.135, 0, 0, 0, 0, 1, 0.6, 1), sp);
    b.fine(capG, xf(b.tor(0.072, 0.005, 16, 4), 0, 0.128, 0, H), sp);
    b.add(capG, xf(b.cyl(0.008, 0.012, 0.04, 6), 0, 0.2, 0, 0, 0, 0.2), sp);
    const orb = b.pivot(0, 0.24, 0);
    b.add(b.glow("#ffe9a0", 1.4), xf(b.tor(0.12, 0.003, 32, 4), 0, 0, 0, H + 0.3), orb);
    const s1 = b.sparkle(0.14, 0, 0, 0.022, orb), s2 = b.sparkle(-0.1, 0.06, 0.08, 0.018, orb), s3 = b.sparkle(0, -0.04, -0.13, 0.02, orb);
    return (t) => {
      sp.rotation.y = t * 0.6;
      orb.rotation.y = -t * 0.9;
      twinkle(s1, t, 0); twinkle(s2, t, 2.1); twinkle(s3, t, 4.2);
      gold.emissiveIntensity = 1.0 + 0.25 * Math.sin(t * 1.5);
    };
  },

  // ---------------- night ----------------
  "firefly-jar": (b) => {
    const glass = b.glass("#d8f0e0", 0.28), cloth = b.map(b.tex(64, 64, paintGingham), "#c84a3a", THREE.DoubleSide), twine = b.t("#c9a96b"), grass = b.t("#5f9a48");
    b.add(glass, b.lathe([0, 0, 0.09, 0, 0.11, 0.04, 0.115, 0.16, 0.09, 0.23, 0.07, 0.25, 0.07, 0.27, 0, 0.27], 20));
    b.add(cloth, xf(b.sph(0.085, 16, 0, H), 0, 0.27, 0, 0, 0, 0, 1, 0.4, 1));
    b.add(cloth, xf(b.cyl(0.078, 0.1, 0.05, 16, true), 0, 0.25));
    b.fine(twine, xf(b.tor(0.075, 0.005, 18, 4), 0, 0.255, 0, H));
    for (let i = 0; i < 6; i++) {
      const a = (i * TAU) / 6;
      b.fine(grass, aim(xf(b.cone(0.01, 0.07, 4), 0, 0.035), Math.cos(a) * 0.04, 0.005, Math.sin(a) * 0.04, Math.cos(a) * 0.3, 1, Math.sin(a) * 0.3));
    }
    const N = b.lo ? 4 : 7, r = b.rand(77), base = new Float32Array(N * 4), flies: THREE.Group[] = [];
    const fly = b.glow("#d9ff6a", 2.3), aura = b.halo("#c8ff60", 0.4);
    for (let i = 0; i < N; i++) {
      const a = r() * TAU, rr = r() * 0.06;
      base[i * 4] = Math.cos(a) * rr; base[i * 4 + 1] = 0.06 + r() * 0.14; base[i * 4 + 2] = Math.sin(a) * rr; base[i * 4 + 3] = r() * TAU;
      const p = b.pivot(base[i * 4]!, base[i * 4 + 1]!, base[i * 4 + 2]!);
      b.add(fly, b.sph(0.008, 6), p);
      b.add(aura, b.sph(0.022, 8), p);
      flies.push(p);
    }
    return (t) => {
      for (let i = 0; i < N; i++) {
        const p = flies[i]!, ph = base[i * 4 + 3]!;
        p.position.set(base[i * 4]! + 0.015 * Math.sin(t * 0.9 + ph), base[i * 4 + 1]! + 0.012 * Math.sin(t * 1.3 + ph * 2), base[i * 4 + 2]! + 0.015 * Math.cos(t * 0.7 + ph));
        const k = Math.sin(t * (1.1 + (i % 3) * 0.35) + ph);
        p.scale.setScalar(k > 0.2 ? 1 : 0.12);
      }
    };
  },

  "crescent-charm": (b) => {
    const moon = b.t("#f6e7a8", "#e8c860", 1.2), wood = b.t(WOOD_D), str = b.t("#d9cfb8"), star = b.glow("#fff3b0", 1.8);
    b.add(wood, xf(b.box(0.2, 0.025, 0.12, 0.008), 0, 0.0125));
    b.add(wood, xf(b.cyl(0.008, 0.01, 0.42, 8), -0.08, 0.22));
    b.add(wood, xf(b.cyl(0.007, 0.007, 0.16, 8), 0, 0.425, 0, 0, 0, H));
    const hp = b.pivot(0.06, 0.42, 0);
    b.fine(str, xf(b.cyl(0.0015, 0.0015, 0.08, 4), 0, -0.04), hp);
    b.add(moon, xf(b.ext(crescentPts(0.09, 0.075, 0.045, b.lo ? 10 : 18), 0.022, 0.004), 0, -0.17, 0, 0, 0, 0.25), hp);
    b.fine(str, xf(b.cyl(0.0015, 0.0015, 0.04, 4), 0, -0.28), hp);
    b.add(star, xf(b.ext(starPts(5, 0.022, 0.01), 0.006, 0.002), 0, -0.31), hp);
    return (t) => { hp.rotation.z = 0.08 * Math.sin(t * 0.9); hp.rotation.y = 0.3 * Math.sin(t * 0.5); };
  },

  "star-lantern": (b) => {
    const paper = b.t("#ffd98a", "#ffb040", 1.5), wood = b.t(WOOD_D), wire = b.t("#8a8f96");
    b.add(wood, b.lathe([0, 0, 0.1, 0, 0.1, 0.02, 0.06, 0.035, 0, 0.035], 18));
    b.add(wood, xf(b.cyl(0.01, 0.012, 0.2, 8), 0, 0.13));
    const sp = b.pivot(0, 0.34, 0);
    b.add(paper, b.ico(0.06, 1), sp);
    for (let i = 0; i < ICO_DIRS.length; i += 3) {
      const dx = ICO_DIRS[i]!, dy = ICO_DIRS[i + 1]!, dz = ICO_DIRS[i + 2]!, l = Math.hypot(dx, dy, dz);
      if (dy / l < -0.8) continue;
      b.add(paper, aim(xf(b.cone(0.032, 0.11, 5), 0, 0.055), (dx / l) * 0.05, (dy / l) * 0.05, (dz / l) * 0.05, dx, dy, dz), sp);
    }
    b.fine(wire, xf(b.cyl(0.004, 0.004, 0.05, 4), 0, -0.07), sp);
    const halo = b.pivot(0, 0.34, 0);
    b.add(b.halo("#ffc060", 0.25), b.sph(0.13, 14), halo);
    return (t) => { sp.rotation.y = t * 0.4; halo.scale.setScalar(1 + 0.06 * Math.sin(t * 2.2)); };
  },

  "wind-chime": (b) => {
    const wood = b.t(WOOD), metal = b.t("#c9d2d8", "#556070", 0.25), cord = b.t("#d9cfb8"), sail = b.t("#4a7fa8");
    b.add(wood, xf(b.box(0.22, 0.025, 0.14, 0.008), 0, 0.0125));
    b.add(wood, xf(b.cyl(0.009, 0.011, 0.5, 8), -0.09, 0.25));
    b.add(wood, xf(b.cyl(0.008, 0.008, 0.16, 8), -0.01, 0.495, 0, 0, 0, H));
    const cp = b.pivot(0.04, 0.49, 0);
    b.fine(cord, xf(b.cyl(0.0015, 0.0015, 0.04, 4), 0, -0.02), cp);
    b.add(wood, xf(b.cyl(0.07, 0.07, 0.015, 18), 0, -0.045), cp);
    b.fine(cord, xf(b.cyl(0.0015, 0.0015, 0.25, 4), 0, -0.17), cp);
    b.add(wood, xf(b.cyl(0.025, 0.025, 0.01, 12), 0, -0.2), cp);
    b.add(sail, xf(b.box(0.05, 0.08, 0.004, 0.002), 0, -0.33), cp);
    const tubes: THREE.Group[] = [];
    for (let i = 0; i < 5; i++) {
      const a = (i * TAU) / 5, len = 0.18 + (i % 3) * 0.04 + i * 0.008;
      const tp = b.pivot(Math.cos(a) * 0.05, -0.055, Math.sin(a) * 0.05, cp);
      b.fine(metal, xf(b.cyl(0.0015, 0.0015, 0.02, 4), 0, -0.01), tp);
      b.fine(metal, xf(b.cyl(0.008, 0.008, len, 10), 0, -0.02 - len / 2), tp);
      tubes.push(tp);
    }
    return (t) => {
      cp.rotation.z = 0.05 * Math.sin(t * 0.7);
      for (let i = 0; i < tubes.length; i++) {
        const tp = tubes[i]!;
        tp.rotation.z = 0.12 * Math.sin(t * 1.3 + i);
        tp.rotation.x = 0.1 * Math.sin(t * 1.1 + i * 1.7);
      }
    };
  },

  dreamcatcher: (b) => {
    const wood = b.t(WOOD), wrap = b.t("#c9a072"), web = b.t("#efe6d2"), bead = b.t("#3fb8b0"), feather = b.t("#f4efe4"), tipC = b.t("#4a3a30");
    b.add(wood, xf(b.box(0.2, 0.025, 0.12, 0.008), 0, 0.0125));
    b.add(wood, xf(b.cyl(0.009, 0.011, 0.48, 8), 0, 0.24, -0.04));
    b.add(wood, xf(b.cyl(0.007, 0.007, 0.07, 8), 0, 0.47, -0.01, H));
    const dc = b.pivot(0, 0.47, 0.02);
    b.fine(web, xf(b.cyl(0.0015, 0.0015, 0.04, 4), 0, -0.02), dc);
    const cy = -0.15, R = 0.105;
    b.add(wrap, xf(b.tor(0.11, 0.01, 32, 6), 0, cy), dc);
    for (let i = 0; i < 8; i++) {
      const a0 = (i * TAU) / 8, a1 = ((i + 3) * TAU) / 8;
      b.rod(web, Math.cos(a0) * R, cy + Math.sin(a0) * R, 0, Math.cos(a1) * R, cy + Math.sin(a1) * R, 0, 0.0016, dc);
    }
    b.fine(web, xf(b.tor(0.045, 0.002, 16, 3), 0, cy), dc);
    b.add(bead, xf(b.sph(0.012, 8), 0, cy), dc);
    const fp = b.pivot(0, cy - 0.11, 0, dc);
    for (const x of [-0.07, 0, 0.07]) {
      const len = x === 0 ? 0.06 : 0.035;
      b.fine(web, xf(b.cyl(0.0015, 0.0015, len, 4), x, -len / 2 + 0.01), fp);
      b.add(bead, xf(b.sph(0.009, 6), x, -len + 0.01), fp);
      b.add(feather, xf(b.sph(1, 10), x, -len - 0.05, 0, 0, 0, 0, 0.02, 0.055, 0.005), fp);
      b.add(tipC, xf(b.sph(1, 8), x, -len - 0.1, 0, 0, 0, 0, 0.012, 0.02, 0.006), fp);
    }
    return (t) => {
      dc.rotation.z = 0.04 * Math.sin(t * 0.6);
      fp.rotation.x = 0.15 * Math.sin(t * 1.2);
      fp.rotation.z = 0.05 * Math.sin(t * 0.9);
    };
  },

  "constellation-globe": (b) => {
    const night = b.t("#1c2a5a", "#0c1640", 0.6), brass = b.brass(0.5), wood = b.t(WOOD_D), stars = b.glow("#fff4c8", 2.0), lines = b.glow("#9fc4ff", 1.2);
    b.add(wood, b.lathe([0, 0, 0.11, 0, 0.11, 0.02, 0.07, 0.04, 0.03, 0.05, 0, 0.05], 20));
    b.add(brass, xf(b.cyl(0.012, 0.016, 0.06, 8), 0, 0.08));
    const C = 0.25;
    b.add(brass, xf(b.tor(0.15, 0.008, 28, 6, PI), 0, C, 0, 0, 0, H - 0.41));
    const gp = b.pivot(0, C, 0);
    gp.rotation.z = -0.41;
    const spin = b.pivot(0, 0, 0, gp);
    b.add(night, b.sph(0.13, 24), spin);
    b.fine(brass, xf(b.cyl(0.004, 0.004, 0.32, 5), 0, 0), gp);
    const r = b.rand(1234), dir = (o: number[]): void => {
      const u = r() * 2 - 1, a = r() * TAU, s = Math.sqrt(1 - u * u);
      o[0] = s * Math.cos(a); o[1] = u; o[2] = s * Math.sin(a);
    };
    const d = [0, 0, 0];
    for (let i = 0; i < (b.lo ? 24 : 44); i++) {
      dir(d);
      b.add(stars, xf(b.sph(0.004 + r() * 0.003, 5), d[0]! * 0.132, d[1]! * 0.132, d[2]! * 0.132), spin);
    }
    for (let c = 0; c < 5; c++) {
      dir(d);
      let px = d[0]!, py = d[1]!, pz = d[2]!;
      for (let k = 0; k < 4; k++) {
        const nx = px + (r() - 0.5) * 0.5, ny = py + (r() - 0.5) * 0.5, nz = pz + (r() - 0.5) * 0.5, l = Math.hypot(nx, ny, nz);
        const qx = nx / l, qy = ny / l, qz = nz / l;
        b.add(stars, xf(b.sph(0.007, 6), qx * 0.133, qy * 0.133, qz * 0.133), spin);
        b.rod(lines, px * 0.134, py * 0.134, pz * 0.134, qx * 0.134, qy * 0.134, qz * 0.134, 0.0016, spin);
        px = qx; py = qy; pz = qz;
      }
    }
    return (t) => { spin.rotation.y = t * 0.25; };
  },

  "glowing-moth": (b) => {
    const twig = b.t("#5e4630"), stone = b.t("#6b6f78"), body = b.t("#efe6cf"), wing = b.ds("#b8f0a0", "#7ad060", 1.1), spot = b.glow("#fff0a0", 1.8), ant = b.t("#c8b890");
    b.add(stone, xf(b.ico(0.08, 1), 0, 0.035, 0, 0, 0, 0, 1, 0.5, 0.8));
    b.limb(twig, [0, 0.05, 0, 0.02, 0.15, 0.01, 0.04, 0.24, 0], 0.012, 0.007);
    const mp = b.pivot(0.04, 0.255, 0);
    b.add(body, xf(b.cap(0.014, 0.05, 10), 0, 0, 0, H), mp);
    b.add(body, xf(b.sph(0.013, 8), 0, 0.002, 0.042), mp);
    for (const s of [-1, 1]) b.limb(ant, [s * 0.005, 0.006, 0.05, s * 0.02, 0.03, 0.075, s * 0.035, 0.04, 0.085], 0.0018, 0.0012, mp, false, 4);
    const upper = [0, 0.01, -0.05, 0.05, -0.1, 0.045, -0.115, 0.015, -0.085, -0.015, -0.03, -0.012];
    const lower = [0, -0.005, -0.04, -0.02, -0.07, -0.05, -0.08, -0.1, -0.06, -0.13, -0.045, -0.08, -0.015, -0.03];
    const wings: THREE.Group[] = [];
    for (const s of [-1, 1]) {
      const wp = b.pivot(s * 0.012, 0, 0, mp);
      // The right wings mirror x; ExtrudeGeometry fixes the flipped winding itself.
      for (const outline of [upper, lower]) b.add(wing, xf(b.ext(outline.map((v, i) => (i % 2 === 0 ? -s * v : v)), 0.003, 0.0015), 0, 0, 0, H), wp);
      b.add(spot, xf(b.cyl(0.011, 0.011, 0.006, 10), s * 0.07, 0, 0.02), wp);
      b.add(spot, xf(b.cyl(0.008, 0.008, 0.006, 10), s * 0.05, 0, -0.06), wp);
      wings.push(wp);
    }
    const [wl, wr] = wings as [THREE.Group, THREE.Group];
    return (t) => {
      const lift = 0.35 + 0.35 * Math.sin(t * 2.2);
      wl.rotation.z = -lift;
      wr.rotation.z = lift;
    };
  },

  "wisp-orb": (b) => {
    const stone = b.t("#5a5f6a"), iron = b.t("#2e2e36"), shell = b.glass("#9ff0ff", 0.25), core = b.glow("#7ff6ff", 2.2), mote = b.glow("#d8ffff", 2.0);
    b.add(stone, b.lathe([0, 0, 0.12, 0, 0.11, 0.04, 0.08, 0.06, 0, 0.06], 18));
    for (let k = 0; k < 3; k++) {
      const a = (k * TAU) / 3 + H, c = Math.cos(a), s = Math.sin(a);
      b.fine(iron, b.tube([c * 0.05, 0.055, s * 0.05, c * 0.09, 0.12, s * 0.09, c * 0.085, 0.19, s * 0.085, c * 0.05, 0.22, s * 0.05], 0.007, 16, 5));
    }
    const op = b.pivot(0, 0.25, 0);
    b.add(shell, b.sph(0.08, 20), op);
    const cp = b.pivot(0, 0, 0, op);
    b.add(core, b.sph(0.035, 14), cp);
    b.add(b.halo("#60e8ff", 0.35), b.sph(0.06, 14), cp);
    const mo = b.pivot(0, 0, 0, op);
    for (let i = 0; i < 4; i++) {
      const a = (i * TAU) / 4;
      b.add(mote, b.sph(0.008, 6).translate(Math.cos(a) * 0.11, (i % 2 ? 1 : -1) * 0.03, Math.sin(a) * 0.11), mo);
    }
    return (t) => {
      op.position.y = 0.25 + 0.015 * Math.sin(t * 1.3);
      cp.scale.setScalar(1 + 0.12 * Math.sin(t * 2.7));
      mo.rotation.y = t * 1.1;
      mo.rotation.x = 0.3 * Math.sin(t * 0.4);
    };
  },

  moonflower: (b) => {
    const pot = b.t("#3e5f8a"), potL = b.t("#d8e2ee"), soil = b.t("#3a2a1e"), stem = b.t("#4f8a46"), petal = b.ds("#f4f6ff", "#aab8ff", 0.35), throat = b.t("#f0e7a0");
    b.add(pot, b.cup(0.07, 0.1, 0.13, 0.01, 20));
    b.add(potL, xf(b.tor(0.1, 0.01, 20, 5), 0, 0.13, 0, H));
    b.add(soil, xf(b.cyl(0.09, 0.09, 0.008, 16), 0, 0.12));
    b.limb(stem, [0, 0.12, 0, 0.01, 0.22, 0.01, 0.03, 0.33, 0.02], 0.007, 0.005, b.root, false, 6);
    for (const [x, y, z, ry] of [[0.005, 0.18, 0.005, 0.5], [0.02, 0.26, 0.015, 2.8]] as const) {
      b.add(stem, xf(b.ext(leafPts(0.1, 0.04, 0, 0, 10), 0.004, 0.001), x, y, z, -0.8, ry, 0));
    }
    const fp = b.pivot(0.03, 0.335, 0.02);
    fp.rotation.x = 0.6;
    b.add(petal, b.lathe([0.008, 0, 0.015, 0.05, 0.04, 0.09, 0.09, 0.12, 0.1, 0.125], 20), fp);
    b.add(throat, xf(b.cone(0.012, 0.05, 8), 0, 0.03, 0, PI), fp);
    b.add(stem, xf(b.cap(0.012, 0.04, 8), -0.06, 0.26, -0.02, 0, 0, 0.5));
  },

  "bat-figurine": (b) => {
    const fur = b.t("#4a3a5a"), wingC = b.ds("#3a2c4a"), inner = b.t("#e88aa0"), eye = b.t("#f2e08a"), fang = b.t("#ffffff"), stone = b.t("#6e6a74");
    b.add(stone, xf(b.box(0.22, 0.04, 0.14, 0.015), 0, 0.02));
    b.add(fur, xf(b.sph(0.065, 14), 0, 0.11, 0, 0, 0, 0, 1, 1.15, 0.9));
    b.add(fur, xf(b.sph(0.055, 14), 0, 0.19, 0.01));
    for (const s of [-1, 1]) {
      b.add(fur, xf(b.cone(0.024, 0.07, 6), s * 0.035, 0.25, 0, 0, 0, -s * 0.3));
      b.fine(inner, xf(b.cone(0.014, 0.045, 6), s * 0.035, 0.248, 0.012, 0, 0, -s * 0.3));
      b.add(eye, xf(b.sph(0.012, 8), s * 0.022, 0.2, 0.052));
      b.fine(fang, xf(b.cone(0.004, 0.012, 4), s * 0.01, 0.166, 0.054, PI));
      b.add(fur, xf(b.sph(0.016, 6), s * 0.03, 0.045, 0.03));
      const w = s < 0
        ? [0, 0, -0.12, 0.06, -0.2, 0.0, -0.17, -0.04, -0.13, -0.02, -0.1, -0.06, -0.06, -0.03, -0.02, -0.06]
        : [0, 0, 0.02, -0.06, 0.06, -0.03, 0.1, -0.06, 0.13, -0.02, 0.17, -0.04, 0.2, 0.0, 0.12, 0.06];
      b.add(wingC, xf(b.ext(w, 0.004, 0.0015), s * 0.05, 0.14, -0.02, 0, -s * 0.5, 0));
    }
  },

  "tin-star": (b) => {
    const tin = b.t("#c2cad1", "#556070", 0.15), lit = b.glow("#ffcf70", 1.5), wood = b.t(WOOD);
    b.add(wood, xf(b.box(0.18, 0.04, 0.09, 0.01), 0, 0.02));
    const c = 0.16, depth = 0.012;
    b.add(tin, xf(b.ext(starPts(5, 0.16, 0.07), depth, 0.004), 0, c));
    b.add(tin, xf(b.tor(0.012, 0.003, 10, 4), 0, c + 0.172));
    const holes: number[] = [0, 0];
    for (let k = 0; k < 5; k++) {
      const a = H + (k * TAU) / 5;
      for (const rr of [0.04, 0.075, 0.105]) holes.push(Math.cos(a) * rr, Math.sin(a) * rr);
    }
    for (let i = 0; i < holes.length; i += 2) b.add(lit, xf(b.cyl(0.0055, 0.0055, 0.003, 8), holes[i]!, c + holes[i + 1]!, depth / 2 + 0.0045, H));
  },

  "sleepy-cat": (b) => {
    const fur = b.t("#e09a4a"), furL = b.t("#f6e2c0"), stripe = b.t("#b8702e"), cushion = b.t("#4a5f9a"), dark = b.t(INKC), pink = b.t("#f0a0a8"), tassel = b.t("#e8c060");
    b.add(cushion, xf(b.box(0.32, 0.06, 0.28, 0.03), 0, 0.03));
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) b.add(tassel, xf(b.sph(0.012, 6), x * 0.155, 0.03, z * 0.135));
    b.add(fur, xf(b.tor(0.075, 0.055, 18, 10, PI * 1.5), 0, 0.11, 0, H, 3.93, 0));
    for (let i = 0; i < 4; i++) {
      const a = PI + 0.4 + i * 0.4;
      b.fine(stripe, xf(b.sph(0.03, 8), Math.cos(a) * 0.075, 0.158, -Math.sin(a) * 0.075, 0, a, 0, 0.35, 0.25, 1));
    }
    b.add(fur, xf(b.sph(0.06, 14), 0.01, 0.12, 0.08));
    b.add(furL, xf(b.sph(0.03, 10), 0.01, 0.105, 0.128, 0, 0, 0, 1.2, 0.7, 0.8));
    b.fine(pink, xf(b.sph(0.007, 6), 0.01, 0.115, 0.14));
    for (const s of [-1, 1]) {
      b.add(fur, xf(b.cone(0.02, 0.04, 6), 0.01 + s * 0.032, 0.17, 0.07, 0, 0, -s * 0.35));
      b.fine(dark, xf(b.tor(0.012, 0.0025, 10, 3, PI), 0.01 + s * 0.023, 0.128, 0.135, 0, 0, PI));
    }
    b.limb(fur, [0.08, 0.08, -0.04, 0.11, 0.07, 0.05, 0.06, 0.07, 0.12, -0.03, 0.075, 0.12], 0.018, 0.014);
    b.add(furL, xf(b.sph(0.016, 8), -0.035, 0.075, 0.12));
  },

  moonstone: (b) => {
    const stone = b.t("#cfe0ff", "#8aa8ff", 0.9), pillow = b.t("#5a3a8a"), tassel = b.gold(0.4);
    b.add(pillow, xf(b.box(0.26, 0.07, 0.26, 0.035), 0, 0.035));
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) {
      b.add(tassel, xf(b.sph(0.01, 6), x * 0.125, 0.035, z * 0.125));
      b.add(tassel, xf(b.cone(0.012, 0.035, 6), x * 0.135, 0.015, z * 0.135, PI));
    }
    b.add(stone, xf(b.sph(0.09, 20), 0, 0.115, 0, 0, 0.4, 0, 1, 0.65, 0.8));
    const hp = b.pivot(0, 0.115, 0);
    b.add(b.halo("#a8c0ff", 0.3), xf(b.sph(0.1, 16), 0, 0, 0, 0, 0.4, 0, 1, 0.7, 0.85), hp);
    const sp = b.sparkle(0.04, 0.17, 0.04, 0.02);
    return (t) => { hp.scale.setScalar(1 + 0.05 * Math.sin(t * 1.3)); twinkle(sp, t, 0.3); };
  },

  // ---------------- curio ----------------
  "brass-compass": (b) => {
    const brass = b.brass(0.35), face = b.map(b.tex(256, 256, paintCompass)), red = b.t("#c8382c"), blue = b.t("#2c4a8a"), inner = b.t("#efe0b8");
    b.add(brass, xf(b.cyl(0.12, 0.125, 0.04, 28), 0, 0.02));
    b.add(brass, xf(b.tor(0.118, 0.01, 28, 6), 0, 0.04, 0, H));
    b.add(face, xf(b.cyl(0.106, 0.106, 0.002, 28), 0, 0.041));
    b.add(brass, xf(b.tor(0.02, 0.005, 12, 5), 0.14, 0.03));
    b.add(brass, xf(b.cyl(0.008, 0.008, 0.02, 8), 0.125, 0.03, 0, 0, 0, H));
    const lid = b.pivot(0, 0.04, -0.125);
    lid.rotation.x = 1.35;
    b.add(brass, xf(b.cyl(0.12, 0.12, 0.012, 28), 0, 0, -0.12), lid);
    b.add(inner, xf(b.cyl(0.1, 0.1, 0.002, 24), 0, -0.007, -0.12), lid);
    const np = b.pivot(0, 0.05, 0);
    b.add(red, xf(b.cone(0.012, 0.08, 4), 0, 0, -0.04, -H, 0, 0, 1, 1, 0.3), np);
    b.add(blue, xf(b.cone(0.012, 0.08, 4), 0, 0, 0.04, H, 0, 0, 1, 1, 0.3), np);
    b.add(brass, b.sph(0.008, 8), np);
    return (t) => { np.rotation.y = 0.25 * Math.sin(t * 0.7) + 0.05 * Math.sin(t * 3.1); };
  },

  "pocket-watch": (b) => {
    const gold = b.gold(0.8), dial = b.map(b.tex(256, 256, paintWatch)), hand = b.t(INKC), inner = b.t("#e8d090", "#806010", 0.3);
    b.add(gold, xf(b.cyl(0.1, 0.1, 0.03, 28), 0, 0.015));
    b.add(dial, xf(b.cyl(0.088, 0.088, 0.002, 28), 0, 0.031));
    b.add(gold, xf(b.tor(0.092, 0.008, 28, 6), 0, 0.03, 0, H));
    b.add(gold, xf(b.cyl(0.008, 0.008, 0.02, 8), 0, 0.015, -0.108, H));
    b.add(gold, xf(b.cyl(0.013, 0.013, 0.012, 10), 0, 0.015, -0.122, H));
    b.add(gold, xf(b.tor(0.026, 0.005, 14, 5), 0, 0.006, -0.152, H));
    const lid = b.pivot(-0.1, 0.03, 0);
    lid.rotation.z = -1.35;
    b.add(gold, xf(b.cyl(0.1, 0.1, 0.01, 28), -0.1, 0, 0), lid);
    b.add(inner, xf(b.cyl(0.085, 0.085, 0.002, 24), -0.1, 0.006, 0), lid);
    for (let i = 0; i < (b.lo ? 6 : 12); i++) {
      const u = i / 11;
      b.fine(gold, xf(b.tor(0.009, 0.0025, 8, 4), 0.02 + Math.sin(u * 4) * 0.06, 0.003, -0.18 - u * 0.12 + Math.cos(u * 3) * 0.02, i % 2 ? H : 0, u * 2, 0));
    }
    const hourP = b.pivot(0, 0.034, 0), minP = b.pivot(0, 0.035, 0), secP = b.pivot(0, 0.036, 0);
    b.fine(hand, xf(b.box(0.006, 0.002, 0.045), 0, 0, -0.022), hourP);
    b.fine(hand, xf(b.box(0.004, 0.002, 0.065), 0, 0, -0.032), minP);
    b.fine(b.t("#b8342a"), xf(b.box(0.002, 0.002, 0.07), 0, 0, -0.03), secP);
    b.add(gold, xf(b.sph(0.006, 6), 0, 0.037));
    hourP.rotation.y = -1.1;
    const sp = b.sparkle(0.06, 0.06, 0.05, 0.022);
    return (t) => {
      secP.rotation.y = -Math.floor(t) * (TAU / 60);
      minP.rotation.y = -t * (TAU / 3600);
      hourP.rotation.y = -1.1 - t * (TAU / 43200);
      twinkle(sp, t, 1.4);
    };
  },

  spyglass: (b) => {
    const brass = b.brass(0.3), leather = b.t("#6a3e22"), lens = b.t("#9fd0ff", "#4080c0", 0.5), cradle = b.t(WOOD_D);
    const y = 0.075, along = (g: Geo, x: number): Geo => xf(g, x, y, 0, 0, 0, H);
    b.add(leather, along(b.cyl(0.04, 0.04, 0.16, 16), -0.12));
    b.add(brass, along(b.cyl(0.045, 0.04, 0.03, 16), -0.215));
    b.add(lens, along(b.cyl(0.038, 0.038, 0.004, 16), -0.231));
    for (const x of [-0.04, -0.2]) b.add(brass, xf(b.tor(0.041, 0.006, 16, 5), x, y, 0, 0, H, 0));
    b.add(brass, along(b.cyl(0.032, 0.032, 0.13, 14), 0.02));
    b.add(brass, xf(b.tor(0.033, 0.005, 14, 5), 0.085, y, 0, 0, H, 0));
    b.add(brass, along(b.cyl(0.025, 0.025, 0.1, 12), 0.13));
    b.add(brass, along(b.cyl(0.018, 0.022, 0.03, 12), 0.195));
    for (const x of [-0.12, 0.08]) b.add(cradle, xf(b.box(0.04, 0.045, 0.08, 0.008), x, 0.0225));
  },

  "music-box": (b) => {
    const wood = b.t("#6a3420"), gold = b.gold(1.0), velvet = b.t("#8a1e3a"), mirror = b.t("#cfe0ee", "#7090b0", 0.4), pink = b.ds("#ffb0c8"), skin = b.t("#f3d6b8"), note = b.glow("#ffe9a0", 1.8);
    const by = 0.075;
    b.add(wood, xf(b.box(0.3, 0.12, 0.2, 0.012), 0, by));
    b.add(velvet, xf(b.box(0.27, 0.006, 0.17), 0, by + 0.06));
    for (const [x, z, w, d] of [[0, 0.1, 0.3, 0.008], [0, -0.1, 0.3, 0.008], [0.15, 0, 0.008, 0.2], [-0.15, 0, 0.008, 0.2]] as const) b.add(gold, xf(b.box(w, 0.012, d), x, by + 0.055, z));
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) b.add(gold, xf(b.sph(0.015, 8), x * 0.13, 0.012, z * 0.08));
    const lid = b.pivot(0, by + 0.06, -0.1);
    lid.rotation.x = -1.9;
    b.add(wood, xf(b.box(0.3, 0.025, 0.2, 0.01), 0, 0.0125, 0.1), lid);
    b.add(mirror, xf(b.box(0.24, 0.003, 0.15), 0, -0.001, 0.1), lid);
    b.add(gold, xf(b.cyl(0.03, 0.03, 0.006, 16), 0, 0.026, 0.1), lid);
    const dp = b.pivot(0, by + 0.063, 0.01);
    b.add(gold, xf(b.cyl(0.02, 0.024, 0.012, 14), 0, 0.006), dp);
    b.add(pink, b.lathe([0.002, 0.045, 0.035, 0.05, 0.038, 0.054, 0.005, 0.062], 16), dp);
    b.add(pink, xf(b.cap(0.01, 0.025, 8), 0, 0.075), dp);
    b.fine(skin, xf(b.cyl(0.003, 0.003, 0.045, 5), 0, 0.034), dp);
    b.fine(skin, xf(b.sph(0.011, 8), 0, 0.105), dp);
    b.fine(skin, xf(b.tor(0.02, 0.0025, 12, 4, PI), 0, 0.09), dp);
    const kp = b.pivot(0.155, by, 0);
    b.add(gold, xf(b.cyl(0.005, 0.005, 0.03, 6), 0.015, 0, 0, 0, 0, H), kp);
    b.add(gold, xf(b.sph(1, 8), 0.03, 0, 0, 0, 0, 0, 0.004, 0.025, 0.012), kp);
    const notes = b.pivot(0.08, by + 0.1, 0.06);
    b.add(note, xf(b.sph(0.008, 6), 0, 0, 0, 0, 0, 0, 1.2, 1, 1), notes);
    b.fine(note, xf(b.box(0.003, 0.03, 0.003), 0.008, 0.015), notes);
    return (t) => {
      dp.rotation.y = t * 1.2;
      kp.rotation.x = -t * 0.8;
      const u = (t * 0.35) % 1;
      notes.position.y = by + 0.08 + u * 0.15;
      notes.position.x = 0.08 + 0.02 * Math.sin(t * 2);
      notes.scale.setScalar(Math.sin(u * PI) + 0.01);
    };
  },

  "snow-globe": (b) => {
    const wood = b.t("#4a2a1a"), gold = b.gold(0.7), glass = b.glass("#e0f2ff", 0.22), snow = b.t("#f4f8ff"), cabin = b.t("#7a4a28"), roof = b.t("#b8342a"), tree = b.t("#2f6a3a"), win = b.glow("#ffc860", 1.8);
    b.add(wood, b.lathe([0, 0, 0.13, 0, 0.13, 0.02, 0.11, 0.03, 0.1, 0.08, 0.09, 0.09, 0, 0.09], 22));
    b.add(gold, xf(b.box(0.06, 0.025, 0.004), 0, 0.05, 0.107, -0.12));
    b.add(glass, xf(b.sph(0.12, 22), 0, 0.2));
    b.add(snow, xf(b.sph(0.1, 16, 0, H), 0, 0.095, 0, 0, 0, 0, 1, 0.35, 1));
    b.add(cabin, xf(b.box(0.05, 0.035, 0.04), -0.02, 0.145));
    b.add(roof, xf(b.ext([-0.032, 0, 0.032, 0, 0, 0.026], 0.05, 0.002), -0.02, 0.162, 0));
    b.add(win, xf(b.box(0.012, 0.012, 0.002), -0.02, 0.145, 0.021));
    for (let i = 0; i < 3; i++) b.add(tree, xf(b.cone(0.03 - i * 0.007, 0.04, 8), 0.04, 0.14 + i * 0.022, -0.02));
    const fl = b.pivot(0, 0.2, 0), r = b.rand(55);
    for (let i = 0; i < (b.lo ? 10 : 18); i++) {
      const a = r() * TAU, rr = r() * 0.09, y = -0.05 + r() * 0.13;
      b.add(snow, b.sph(0.004, 4).translate(Math.cos(a) * rr, y, Math.sin(a) * rr), fl);
    }
    const sp = b.sparkle(-0.06, 0.27, 0.07, 0.022);
    return (t) => { fl.rotation.y = t * 0.3; fl.position.y = 0.2 + 0.008 * Math.sin(t * 0.6); twinkle(sp, t, 2.6); };
  },

  "ship-in-bottle": (b) => {
    const glass = b.glass("#bfe8d8", 0.25), cork = b.t("#c49a62"), wood = b.t(WOOD), hull = b.t("#6a3a1e"), sail = b.t("#f4efe2"), sea = b.t("#2f6a9a"), flag = b.t("#c8342a");
    b.add(wood, xf(b.box(0.4, 0.015, 0.12, 0.005), 0.17, 0.0075));
    for (const x of [0.06, 0.24]) b.add(wood, xf(b.box(0.04, 0.035, 0.11, 0.006), x, 0.03));
    const ay = 0.105;
    b.add(glass, xf(b.lathe([0, 0, 0.08, 0, 0.085, 0.02, 0.085, 0.26, 0.06, 0.3, 0.03, 0.32, 0.025, 0.37, 0, 0.37], 20), 0, ay, 0, 0, 0, -H));
    b.add(cork, xf(b.cyl(0.024, 0.02, 0.04, 10), 0.385, ay, 0, 0, 0, H));
    b.add(sea, xf(b.box(0.24, 0.02, 0.11, 0.008), 0.13, ay - 0.06));
    const ship = b.pivot(0.13, ay - 0.045, 0);
    b.add(hull, xf(b.box(0.12, 0.03, 0.04, 0.01), 0, 0.012), ship);
    b.add(hull, xf(b.cone(0.02, 0.04, 6), 0.075, 0.016, 0, 0, 0, -H, 1, 1, 0.9), ship);
    for (const [x, h] of [[-0.03, 0.09], [0.025, 0.11]] as const) {
      b.fine(wood, xf(b.cyl(0.0025, 0.0025, h, 5), x, 0.025 + h / 2), ship);
      b.add(sail, xf(b.box(0.004, h * 0.4, 0.05, 0.002), x + 0.004, 0.035 + h * 0.4), ship);
      b.add(sail, xf(b.box(0.004, h * 0.25, 0.04, 0.002), x + 0.004, 0.04 + h * 0.75), ship);
    }
    b.fine(flag, xf(b.box(0.018, 0.01, 0.002), 0.035, 0.14), ship);
    const lamp = b.pivot(-0.07, 0.035, 0, ship);
    b.add(b.glow("#ffc860", 2.0), b.sph(0.006, 6), lamp);
    const sp = b.sparkle(0.3, ay + 0.06, 0.04, 0.02);
    return (t) => {
      ship.rotation.x = 0.06 * Math.sin(t * 1.2);
      ship.rotation.z = 0.04 * Math.sin(t * 0.9);
      lamp.scale.setScalar(1 + 0.25 * Math.sin(t * 5));
      twinkle(sp, t, 3.3);
    };
  },

  "crystal-ball": (b) => {
    const glass = b.glass("#c8b8ff", 0.3), brass = b.brass(0.3), wood = b.t(WOOD_D), mist = b.glow("#b48cff", 1.3);
    b.add(wood, b.lathe([0, 0, 0.1, 0, 0.1, 0.02, 0.08, 0.04, 0.07, 0.06, 0, 0.06], 20));
    b.add(brass, xf(b.tor(0.062, 0.008, 20, 5), 0, 0.062, 0, H));
    for (let k = 0; k < 3; k++) {
      const a = (k * TAU) / 3, c = Math.cos(a), s = Math.sin(a);
      b.fine(brass, b.tube([c * 0.06, 0.06, s * 0.06, c * 0.1, 0.12, s * 0.1, c * 0.085, 0.17, s * 0.085, c * 0.06, 0.19, s * 0.06], 0.006, 14, 5));
    }
    b.add(glass, xf(b.sph(0.11, 24), 0, 0.2));
    const sw = b.pivot(0, 0.2, 0);
    b.add(mist, new THREE.TorusKnotGeometry(0.045, 0.006, b.n(64), b.n(6), 2, 3), sw);
    b.add(b.halo("#9a70ff", 0.25), b.sph(0.07, 14), sw);
    return (t) => { sw.rotation.y = t * 0.5; sw.rotation.x = t * 0.2; };
  },

  hourglass: (b) => {
    const wood = b.t(WOOD), glass = b.glass("#e0f0f6", 0.25), sand = b.t("#e8c37a");
    for (const y of [0.0125, 0.3875]) b.add(wood, xf(b.cyl(0.11, 0.11, 0.025, 20), 0, y));
    for (let k = 0; k < 3; k++) {
      const a = H + (k * TAU) / 3;
      b.add(wood, xf(b.lathe([0, 0, 0.012, 0, 0.01, 0.05, 0.016, 0.1, 0.009, 0.17, 0.012, 0.3, 0.016, 0.33, 0.01, 0.35, 0, 0.35], 8), Math.cos(a) * 0.088, 0.025, Math.sin(a) * 0.088));
    }
    b.add(glass, b.lathe([0, 0.025, 0.06, 0.03, 0.075, 0.07, 0.07, 0.13, 0.03, 0.18, 0.008, 0.2, 0.03, 0.22, 0.07, 0.27, 0.075, 0.33, 0.06, 0.37, 0, 0.375], 20));
    const top = b.pivot(0, 0.2, 0), bottom = b.pivot(0, 0.03, 0), stream = b.pivot(0, 0.2, 0);
    b.add(sand, xf(b.cone(0.06, 0.08, 16), 0, 0.04, 0, PI), top);
    b.add(sand, xf(b.cone(0.065, 0.07, 16), 0, 0.035), bottom);
    b.fine(sand, xf(b.cyl(0.0025, 0.0025, 0.17, 4), 0, -0.085), stream);
    bottom.scale.setScalar(0.4);
    return (t) => {
      const u = (t % 30) / 30;
      top.scale.setScalar(Math.max(0.02, Math.cbrt(1 - u)));
      bottom.scale.setScalar(Math.max(0.02, Math.cbrt(u)));
      stream.scale.y = u < 0.98 ? 1 : 0.001;
    };
  },

  "old-key": (b) => {
    const iron = b.t("#8a7356"), dark = b.t("#5a4a3a"), ribbon = b.t("#a8323a");
    const y = 0.014;
    b.add(iron, xf(b.tor(0.06, 0.013, 22, 8), -0.17, y, 0, H));
    for (let k = 0; k < 3; k++) {
      const a = (k * TAU) / 3;
      b.fine(iron, xf(b.tor(0.017, 0.006, 12, 5), -0.17 + Math.cos(a) * 0.02, y, Math.sin(a) * 0.02, H));
    }
    b.add(iron, xf(b.cyl(0.011, 0.011, 0.28, 12), 0.03, y, 0, 0, 0, H));
    for (const x of [-0.1, -0.07]) b.add(dark, xf(b.tor(0.013, 0.004, 12, 5), x, y, 0, 0, H, 0));
    for (const [x, d] of [[0.13, 0.05], [0.15, 0.035], [0.165, 0.05]] as const) b.add(iron, xf(b.box(0.012, 0.022, d), x, y, -d / 2 - 0.006));
    b.add(iron, xf(b.sph(0.013, 8), 0.17, y));
    b.fine(ribbon, b.tube([-0.23, y, 0, -0.26, y, 0.04, -0.22, y + 0.004, 0.07, -0.2, y, 0.03], 0.006, 16, 4));
    b.fine(ribbon, xf(b.box(0.012, 0.004, 0.08), -0.25, 0.004, 0.08, 0, 0.4, 0));
  },

  "treasure-map": (b) => {
    const tex = b.tex(512, 384, (c) => paintMap(c, b.rand(808))), paper = b.map(tex), roll = b.t("#d8c290"), stone = b.t("#8a8a92"), string = b.t("#a8323a");
    b.fine(paper, xf(b.plane(0.36, 0.26), 0, 0.004, 0, -H));
    for (const s of [-1, 1]) b.add(roll, xf(b.cyl(0.022, 0.022, 0.27, 14), s * 0.19, 0.022, 0, H));
    b.add(stone, xf(b.sph(0.03, 10), 0.12, 0.018, 0.1, 0, 0, 0, 1.2, 0.6, 1));
    b.fine(string, xf(b.tor(0.024, 0.003, 14, 4), -0.19, 0.022, 0.05, 0, H, 0));
  },

  "ornate-egg": (b) => {
    const enamel = b.t("#1f7a8a", "#0a3a44", 0.5), gold = b.gold(1.1), gemR = b.t("#e0304a", "#ff2040", 1.6), gemG = b.t("#30d080", "#20ff80", 1.4), pearl = b.t("#f6f0ff", "#c8c0e0", 0.5);
    b.add(gold, b.lathe([0, 0, 0.08, 0, 0.08, 0.015, 0.03, 0.03, 0.025, 0.06, 0.05, 0.08, 0, 0.08], 20));
    for (let k = 0; k < 3; k++) {
      const a = (k * TAU) / 3;
      b.fine(gold, b.tube([Math.cos(a) * 0.045, 0.075, Math.sin(a) * 0.045, Math.cos(a) * 0.07, 0.1, Math.sin(a) * 0.07, Math.cos(a) * 0.075, 0.13, Math.sin(a) * 0.075], 0.005, 8, 4));
    }
    const ep = b.pivot(0, 0.085, 0);
    const prof = [0, 0, 0.05, 0.01, 0.085, 0.06, 0.095, 0.13, 0.08, 0.2, 0.045, 0.25, 0, 0.265];
    b.add(enamel, b.lathe(prof, 24), ep);
    b.add(gold, xf(b.tor(0.097, 0.005, 28, 5), 0, 0.13, 0, H), ep);
    const radiusAt = (y: number): number => {
      for (let i = 0; i < prof.length - 2; i += 2) {
        const y0 = prof[i + 1]!, y1 = prof[i + 3]!;
        if (y >= y0 && y <= y1) return prof[i]! + ((prof[i + 2]! - prof[i]!) * (y - y0)) / (y1 - y0 || 1);
      }
      return 0;
    };
    for (let k = 0; k < 4; k++) {
      const a = (k * TAU) / 4, pts: number[] = [];
      for (let i = 0; i <= 10; i++) {
        const y = 0.012 + (i / 10) * 0.24, r = radiusAt(y) + 0.003;
        pts.push(Math.cos(a) * r, y, Math.sin(a) * r);
      }
      b.fine(gold, b.tube(pts, 0.004, 20, 4), ep);
      b.add(k % 2 ? gemG : gemR, xf(b.ico(0.013, 0), Math.cos(a) * 0.1, 0.13, Math.sin(a) * 0.1), ep);
      b.add(k % 2 ? gemR : gemG, xf(b.ico(0.009, 0), Math.cos(a + PI / 4) * 0.092, 0.08, Math.sin(a + PI / 4) * 0.092), ep);
    }
    b.add(pearl, xf(b.sph(0.016, 10), 0, 0.272), ep);
    const s1 = b.sparkle(0.07, 0.3, 0.06, 0.022), s2 = b.sparkle(-0.08, 0.2, 0.07, 0.018);
    return (t) => {
      ep.rotation.y = t * 0.35;
      gemR.emissiveIntensity = 1.4 + 0.4 * Math.sin(t * 2.1);
      twinkle(s1, t, 0); twinkle(s2, t, 2.7);
    };
  },

  gramophone: (b) => {
    const wood = b.t("#7a4426"), felt = b.t("#2a5a3a"), rec = b.t("#18181c"), label = b.t("#c8342a"), brass = b.brass(0.35), horn = b.ds(BRASS, "#6a4a10", 0.3);
    b.add(wood, xf(b.box(0.26, 0.1, 0.26, 0.012), 0, 0.06));
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) b.add(brass, xf(b.sph(0.012, 6), x * 0.11, 0.01, z * 0.11));
    b.add(felt, xf(b.cyl(0.11, 0.11, 0.008, 24), 0, 0.114));
    const rp = b.pivot(0, 0.12, 0);
    b.add(rec, xf(b.cyl(0.1, 0.1, 0.004, 28), 0, 0), rp);
    b.add(label, xf(b.cyl(0.03, 0.03, 0.005, 16), 0, 0), rp);
    if (!b.lo) for (const r of [0.05, 0.07, 0.09]) b.fine(b.t("#303036"), xf(b.tor(r, 0.0012, 28, 3), 0, 0.002, 0, H), rp);
    b.add(brass, xf(b.cyl(0.012, 0.012, 0.06, 8), 0.1, 0.14, -0.1));
    b.fine(brass, b.tube([0.1, 0.17, -0.1, 0.06, 0.15, -0.02, 0.04, 0.13, 0.03], 0.006, 12, 5));
    b.add(brass, xf(b.box(0.02, 0.012, 0.016, 0.003), 0.04, 0.127, 0.035));
    const hp = b.pivot(0.1, 0.17, -0.1);
    hp.rotation.set(0.95, 0, -0.35);
    b.add(horn, b.lathe([0.012, 0, 0.016, 0.06, 0.03, 0.14, 0.07, 0.2, 0.13, 0.23], 22), hp);
    b.add(brass, xf(b.tor(0.13, 0.006, 28, 5), 0, 0.23, 0, H), hp);
    b.fine(brass, b.tube([0.13, 0.06, 0, 0.16, 0.06, 0.03, 0.16, 0.08, 0.06], 0.005, 8, 4));
    return (t) => { rp.rotation.y = -t * 3.5; };
  },

  "tin-robot": (b) => {
    const red = b.t("#c8433a"), tin = b.t("#b8c0c8"), eye = b.t("#ffe070", "#ffb000", 0.5), dark = b.t("#2a2a30"), brass = b.brass(0.3);
    for (const s of [-1, 1]) {
      b.add(tin, xf(b.box(0.05, 0.08, 0.06, 0.006), s * 0.035, 0.05));
      b.add(dark, xf(b.box(0.06, 0.02, 0.08, 0.006), s * 0.035, 0.01, 0.01));
      b.add(tin, xf(b.cap(0.016, 0.07, 8), s * 0.085, 0.15, 0.01, 0.2, 0, s * 0.25));
      b.fine(dark, xf(b.tor(0.014, 0.004, 10, 4, PI * 1.4), s * 0.1, 0.095, 0.02, 0, H, 0));
      b.add(eye, xf(b.cyl(0.012, 0.012, 0.006, 10), s * 0.022, 0.265, 0.041, H));
    }
    b.add(red, xf(b.box(0.13, 0.13, 0.09, 0.012), 0, 0.155));
    b.add(tin, xf(b.box(0.08, 0.07, 0.006, 0.003), 0, 0.16, 0.046));
    for (let i = 0; i < 3; i++) b.add(i === 1 ? brass : dark, xf(b.cyl(0.008, 0.008, 0.004, 8), -0.025 + i * 0.025, 0.17, 0.05, H));
    b.add(tin, xf(b.box(0.1, 0.08, 0.08, 0.01), 0, 0.26));
    for (let i = 0; i < 4; i++) b.fine(dark, xf(b.box(0.004, 0.014, 0.003), -0.015 + i * 0.01, 0.238, 0.041));
    b.fine(dark, xf(b.cyl(0.003, 0.003, 0.05, 5), 0, 0.325));
    b.add(red, xf(b.sph(0.012, 8), 0, 0.355));
    const kp = b.pivot(0, 0.16, -0.045);
    b.add(brass, xf(b.cyl(0.005, 0.005, 0.03, 6), 0, 0, -0.015, H), kp);
    b.add(brass, xf(b.sph(1, 8), 0, 0, -0.033, 0, 0, 0, 0.03, 0.012, 0.004), kp);
    return (t) => { kp.rotation.z = t * 1.5; };
  },

  // ---------------- knowledge ----------------
  "book-stack": (b) => {
    const cols = ["#7a2f2f", "#2f4f7a", "#3f6a3a", "#8a6a2a"], pages = b.t("#f2e8cc"), gold = b.brass(0.2), ribbon = b.t("#c8383a"), r = b.rand(17);
    let y = 0;
    for (let i = 0; i < cols.length; i++) {
      const w = 0.36 - i * 0.025 - r() * 0.02, d = 0.25 - i * 0.012, h = 0.045 + r() * 0.02, ry = (r() - 0.5) * 0.35, cx = (r() - 0.5) * 0.02;
      const cover = b.t(cols[i]!), place = (g: Geo): Geo => xf(g, cx, y, 0, 0, ry, 0);
      b.add(cover, place(xf(b.box(w, 0.008, d, 0.003), 0, 0.004)));
      b.add(cover, place(xf(b.box(w, 0.008, d, 0.003), 0, h - 0.004)));
      b.add(cover, place(xf(b.box(0.012, h, d, 0.004), -w / 2 + 0.006, h / 2)));
      b.add(pages, place(xf(b.box(w - 0.016, h - 0.014, d - 0.012), 0.004, h / 2)));
      b.fine(gold, place(xf(b.box(0.004, h * 0.25, d * 0.9), -w / 2 - 0.0005, h * 0.5)));
      y += h;
    }
    b.fine(ribbon, xf(b.box(0.01, 0.06, 0.002), 0.05, y - 0.07, 0.125));
    b.add(b.t("#d0342c"), xf(b.sph(0.045, 16), 0.02, y + 0.04, 0, 0, 0, 0, 1, 0.9, 1));
    b.add(b.t("#5a3a1e"), xf(b.cyl(0.003, 0.004, 0.025, 5), 0.02, y + 0.085, 0, 0, 0, 0.2));
    b.add(b.t("#5fa04e"), xf(b.ext(leafPts(0.035, 0.012, 0, 0, 8), 0.003, 0.001), 0.025, y + 0.088, 0, 0, 0, -1.1));
  },

  "rune-book": (b) => {
    const wood = b.t(WOOD), leather = b.t("#5a1e2a"), pages = b.t("#f2e4c0"), gold = b.gold(0.9), ribbon = b.t("#c8383a");
    const pageTex = b.tex(256, 256, paintPage), runeTex = b.tex(256, 256, (c) => paintRunes(c, b.rand(99)));
    const pageMat = b.map(pageTex), runeMat = b.glowMap(runeTex, "#7ff0ff", 2.0);
    b.add(wood, xf(b.box(0.3, 0.03, 0.2, 0.01), 0, 0.015));
    b.add(wood, xf(b.box(0.06, 0.12, 0.06, 0.008), 0, 0.09));
    b.add(wood, xf(b.box(0.36, 0.02, 0.26, 0.006), 0, 0.16, 0, 0.35));
    const bp = b.pivot(0, 0.172, 0);
    bp.rotation.x = 0.35;
    b.add(leather, xf(b.box(0.38, 0.012, 0.26, 0.005), 0, 0.006), bp);
    for (const s of [-1, 1]) {
      b.add(pages, xf(b.box(0.17, 0.02, 0.24, 0.004), s * 0.088, 0.022, 0, 0, 0, s * 0.08), bp);
      b.fine(pageMat, xf(b.plane(0.155, 0.22), s * 0.088, 0.0325 + 0.007, 0, -H, 0, s * 0.08), bp);
      b.fine(runeMat, xf(b.plane(0.12, 0.17), s * 0.088, 0.0335 + 0.007, 0, -H, 0, s * 0.08), bp);
    }
    for (const [x, z] of [[-1, -1], [1, -1], [-1, 1], [1, 1]] as const) b.add(gold, xf(b.box(0.025, 0.014, 0.025, 0.004), x * 0.18, 0.006, z * 0.12), bp);
    b.fine(ribbon, xf(b.box(0.01, 0.002, 0.16), 0, 0.034, 0.08, 0.6, 0, 0), bp);
    const floats: THREE.Group[] = [];
    for (let i = 0; i < 3; i++) {
      const fp = b.pivot((i - 1) * 0.08, 0.06, 0, bp);
      b.fine(runeMat, xf(b.plane(0.04, 0.04), 0, 0, 0, -0.3), fp);
      floats.push(fp);
    }
    return (t) => {
      for (let i = 0; i < floats.length; i++) {
        const fp = floats[i]!, u = (t * 0.25 + i / 3) % 1;
        fp.position.y = 0.05 + u * 0.18;
        fp.rotation.y = Math.sin(t + i) * 0.5;
        fp.scale.setScalar(Math.sin(u * PI) + 0.01);
      }
    };
  },

  "quill-inkwell": (b) => {
    const paper = b.map(b.tex(256, 192, (c) => paintScript(c, b.rand(3)))), inkGlass = b.t("#1f2f5a"), ink = b.t("#0a0a14"), brass = b.brass(0.3), vane = b.t("#f6f2ea"), shaft = b.t("#d8cfb8");
    b.add(paper, xf(b.box(0.32, 0.004, 0.24), 0.02, 0.002, 0.02, 0, 0.12, 0));
    const wx = -0.07, wz = -0.03, wy = 0.004;
    b.add(inkGlass, xf(b.lathe([0, 0, 0.07, 0, 0.075, 0.02, 0.07, 0.06, 0.04, 0.08, 0.035, 0.09, 0, 0.09], 18), wx, wy, wz));
    b.add(brass, xf(b.cyl(0.037, 0.037, 0.014, 14), wx, wy + 0.095, wz));
    b.add(ink, xf(b.cyl(0.03, 0.03, 0.002, 14), wx, wy + 0.102, wz));
    const q = b.pivot(wx, wy + 0.07, wz);
    q.rotation.set(-0.12, 0.3, -0.38);
    b.fine(shaft, xf(b.cyl(0.003, 0.004, 0.44, 6), 0, 0.22), q);
    b.add(vane, xf(b.ext([0, 0.12, 0.03, 0.18, 0.045, 0.3, 0.035, 0.4, 0.005, 0.45, -0.02, 0.38, -0.025, 0.25, -0.012, 0.14], 0.004, 0.0015), 0.002, 0, 0), q);
  },

  scroll: (b) => {
    const paper = b.t("#efe0b8"), paperD = b.t("#c9b080"), wood = b.t("#7a4a28"), ribbon = b.t("#b8323a"), seal = b.t("#a01e2a");
    const y = 0.062;
    b.add(paper, xf(b.cyl(0.06, 0.06, 0.3, 20), 0, y, 0, 0, 0, H));
    for (const s of [-1, 1]) {
      for (const r of [0.02, 0.035, 0.05]) b.fine(paperD, xf(b.tor(r, 0.002, 18, 3), s * 0.151, y, 0, 0, H, 0));
      b.add(wood, b.lathe([0, 0, 0.012, 0, 0.018, 0.02, 0.012, 0.04, 0, 0.045], 10).rotateZ(-s * H).translate(s * 0.15, y, 0));
    }
    b.add(ribbon, xf(b.tor(0.062, 0.01, 20, 6), 0, y, 0, 0, H, 0));
    for (const s of [-1, 1]) b.add(ribbon, xf(b.tor(0.018, 0.006, 10, 5), s * 0.02, y + 0.03, 0.06, 0, 0, s * 0.4));
    b.add(seal, xf(b.cyl(0.024, 0.026, 0.008, 14), 0, y - 0.01, 0.064, H));
    b.add(paper, xf(b.box(0.24, 0.004, 0.08), 0, 0.002, 0.08));
  },

  abacus: (b) => {
    const wood = b.t("#7a4a28"), rod = b.t("#c8ccd2"), beads = ["#c8433a", "#e0a63a", "#3a7ac8", "#4a9a4a"];
    b.add(wood, xf(b.box(0.4, 0.03, 0.05, 0.006), 0, 0.05));
    b.add(wood, xf(b.box(0.4, 0.03, 0.05, 0.006), 0, 0.33));
    for (const s of [-1, 1]) {
      b.add(wood, xf(b.box(0.03, 0.31, 0.05, 0.006), s * 0.185, 0.19));
      b.add(wood, xf(b.box(0.05, 0.035, 0.14, 0.008), s * 0.17, 0.0175));
    }
    const R = b.lo ? 5 : 6, C = b.lo ? 8 : 10, r = b.rand(12);
    for (let i = 0; i < R; i++) {
      const y = 0.09 + (i * 0.21) / (R - 1), split = Math.floor(r() * (C + 1));
      b.fine(rod, xf(b.cyl(0.003, 0.003, 0.34, 5), 0, y, 0, 0, 0, H));
      for (let k = 0; k < C; k++) {
        const x = k < split ? -0.155 + k * 0.026 : 0.155 - (C - 1 - k) * 0.026;
        b.add(b.t(beads[i % beads.length]!), xf(b.sph(0.015, 10), x, y, 0, 0, 0, 0, 0.75, 1, 1));
      }
    }
  },

  astrolabe: (b) => {
    const brass = b.gold(0.6), brassD = b.t("#a87a2a", "#5a3a08", 0.4), plate = b.map(b.tex(256, 256, paintAstro)), wood = b.t(WOOD_D);
    b.add(wood, b.lathe([0, 0, 0.12, 0, 0.12, 0.025, 0.08, 0.04, 0, 0.04], 20));
    for (const s of [-1, 1]) b.add(brass, b.tube([s * 0.03, 0.04, 0, s * 0.12, 0.12, 0, s * 0.165, 0.25, 0], 0.008, 12, 5));
    const C = 0.27;
    b.add(brassD, xf(b.cyl(0.15, 0.15, 0.02, 32), 0, C, 0, H));
    b.add(brass, xf(b.tor(0.15, 0.012, 32, 6), 0, C));
    b.fine(plate, xf(b.cyl(0.135, 0.135, 0.002, 32), 0, C, 0.011, H));
    b.add(brass, xf(b.tor(0.035, 0.008, 14, 5), 0, C + 0.18));
    b.add(brass, xf(b.box(0.03, 0.02, 0.02, 0.005), 0, C + 0.155));
    const rp = b.pivot(0, C, 0.016);
    b.fine(brass, xf(b.tor(0.08, 0.004, 28, 4), 0, 0.03), rp);
    b.fine(brass, b.tor(0.12, 0.004, 32, 4), rp);
    for (let k = 0; k < 6; k++) {
      const a = (k * TAU) / 6 + 0.3;
      b.fine(brass, aim(xf(b.cone(0.008, 0.05, 4), 0, 0.025), Math.cos(a) * 0.065, Math.sin(a) * 0.065, 0, Math.cos(a), Math.sin(a), 0), rp);
    }
    const ap = b.pivot(0, C, 0.026);
    b.add(brass, xf(b.box(0.29, 0.012, 0.004), 0, 0), ap);
    for (const s of [-1, 1]) b.add(brass, xf(b.box(0.012, 0.012, 0.016), s * 0.1, 0, 0.008), ap);
    b.add(brass, xf(b.sph(0.01, 8), 0, 0, 0.004), ap);
    const sp = b.sparkle(0.09, C + 0.11, 0.04, 0.022);
    return (t) => {
      rp.rotation.z = t * 0.15;
      ap.rotation.z = -t * 0.25 + 0.3 * Math.sin(t * 0.2);
      twinkle(sp, t, 0.9);
    };
  },

  "brain-coral": (b) => {
    const coral = b.t("#e8907a"), sand = b.t("#e6d3a3"), star = b.t("#f08a3a"), shell = b.t("#f4e6d8");
    b.add(sand, xf(b.sph(0.2, 18, 0, H), 0, 0, 0, 0, 0, 0, 1, 0.12, 1));
    const g = warp(b.sph(0.15, b.lo ? 24 : 40, 0, H * 1.05), (v) => {
      const len = v.length(), th = Math.atan2(v.z, v.x), ph = Math.acos(Math.min(1, v.y / (len || 1)));
      const ridge = 0.5 + 0.5 * Math.sin(16 * ph + 3 * Math.sin(5 * th) + 2 * Math.sin(3 * th + ph * 4));
      v.multiplyScalar(1 + 0.05 * ridge * ridge);
    });
    b.add(coral, xf(g, 0, 0.012, 0, 0, 0, 0, 1, 0.75, 1));
    b.add(star, xf(b.ext(starPts(5, 0.045, 0.018), 0.01, 0.003), 0.14, 0.02, 0.1, -H, 0, 0.3));
    b.add(shell, xf(b.sph(0.022, 10, 0, H), -0.15, 0.015, 0.09, 0, 0, 0, 1, 0.6, 1.2));
  },

  lightbulb: (b) => {
    const glass = b.glass("#fff4d8", 0.3), fil = b.glow("#ffb24a", 2.2), metal = b.t("#b8bcc0"), wood = b.t(WOOD_D), socket = b.t("#2a2a30");
    b.add(wood, xf(b.box(0.16, 0.05, 0.16, 0.012), 0, 0.025));
    b.add(socket, xf(b.cyl(0.035, 0.04, 0.03, 16), 0, 0.065));
    b.add(metal, xf(b.cyl(0.03, 0.03, 0.05, 16), 0, 0.1));
    for (let i = 0; i < 3; i++) b.add(metal, xf(b.tor(0.031, 0.004, 16, 4), 0, 0.085 + i * 0.014, 0, H));
    b.add(glass, b.lathe([0.028, 0.125, 0.035, 0.14, 0.07, 0.2, 0.085, 0.26, 0.07, 0.32, 0.035, 0.35, 0, 0.355], 20));
    const zig: number[] = [];
    for (let i = 0; i <= 8; i++) zig.push(-0.04 + i * 0.01, 0.25 + (i % 2) * 0.02, 0);
    b.fine(fil, b.tube(zig, 0.0025, 24, 4));
    b.rod(metal, -0.04, 0.13, 0, -0.04, 0.25, 0, 0.0015);
    b.rod(metal, 0.04, 0.13, 0, 0.04, 0.25, 0, 0.0015);
    const hp = b.pivot(0, 0.25, 0);
    b.add(b.halo("#ffb860", 0.3), b.sph(0.085, 16), hp);
    return (t) => { hp.scale.setScalar(1 + 0.04 * Math.sin(t * 3) + 0.03 * b.kit.noise1(t * 4)); };
  },

  "neuron-sculpture": (b) => {
    const stone = b.t("#2a2a34"), rod = b.brass(0.3), soma = b.t("#ff6ad5", "#ff2fb8", 1.4), dend = b.t("#c85ab8", "#a02a98", 0.9), myelin = b.t("#f0e8ff"), bulb = b.glow("#ff9ae8", 1.6);
    b.add(stone, xf(b.box(0.34, 0.05, 0.16, 0.015), 0, 0.025));
    const sx = -0.1, sy = 0.24;
    b.rod(rod, sx, 0.05, 0, sx, sy - 0.04, 0, 0.005);
    b.rod(rod, 0.12, 0.05, 0, 0.12, 0.2, 0, 0.004);
    b.add(soma, xf(b.ico(0.05, 1), sx, sy));
    const dirs = [-1, 0.5, 0.2, -0.6, 1, -0.3, -0.3, 0.8, 0.7, -0.9, -0.2, -0.6, 0.1, 1, 0.1];
    for (let i = 0; i < dirs.length; i += 3) {
      const l = Math.hypot(dirs[i]!, dirs[i + 1]!, dirs[i + 2]!), dx = dirs[i]! / l, dy = dirs[i + 1]! / l, dz = dirs[i + 2]! / l;
      const mx = sx + dx * 0.09 + dz * 0.01, my = sy + dy * 0.09, mz = dz * 0.09;
      b.limb(dend, [sx + dx * 0.04, sy + dy * 0.04, dz * 0.04, mx, my, mz, sx + dx * 0.14, sy + dy * 0.14 + 0.01, dz * 0.14], 0.009, 0.003, b.root, false, 6);
      b.limb(dend, [mx, my, mz, mx + dy * 0.04 + dx * 0.02, my - dx * 0.04 + dy * 0.02, mz + 0.02], 0.005, 0.002, b.root, false, 5);
    }
    const axon = [sx + 0.04, sy - 0.005, 0, 0, 0.22, 0.02, 0.07, 0.25, -0.01, 0.14, 0.21, 0, 0.18, 0.2, 0];
    b.fine(dend, b.tube(axon, 0.007, 32, 6));
    const cv = b.curve(axon), N = 40, samples = new Float32Array(N * 3);
    for (let i = 0; i < N; i++) {
      cv.getPoint(i / (N - 1), _a);
      samples[i * 3] = _a.x; samples[i * 3 + 1] = _a.y; samples[i * 3 + 2] = _a.z;
    }
    for (const u of [0.28, 0.48, 0.68]) {
      cv.getPoint(u, _a);
      cv.getTangent(u, _b);
      b.add(myelin, aim(b.cap(0.013, 0.025, 10), _a.x, _a.y, _a.z, _b.x, _b.y, _b.z));
    }
    for (const [dx, dy, dz] of [[0.04, 0.03, 0.01], [0.04, -0.02, 0.02], [0.03, 0.0, -0.035]] as const) {
      b.limb(dend, [0.18, 0.2, 0, 0.18 + dx, 0.2 + dy, dz], 0.004, 0.002, b.root, false, 5);
      b.add(bulb, xf(b.sph(0.008, 6), 0.18 + dx, 0.2 + dy, dz));
    }
    const pp = b.pivot(samples[0]!, samples[1]!, samples[2]!);
    b.add(b.glow("#fff0ff", 2.4), b.sph(0.013, 8), pp);
    b.add(b.halo("#ff80e0", 0.5), b.sph(0.03, 10), pp);
    return (t) => {
      const u = (t * 0.45) % 1, f = u * (N - 1), i = Math.min(N - 2, Math.floor(f)), k = f - i;
      pp.position.set(
        samples[i * 3]! + (samples[i * 3 + 3]! - samples[i * 3]!) * k,
        samples[i * 3 + 1]! + (samples[i * 3 + 4]! - samples[i * 3 + 1]!) * k,
        samples[i * 3 + 2]! + (samples[i * 3 + 5]! - samples[i * 3 + 2]!) * k,
      );
      soma.emissiveIntensity = 1.2 + 0.8 * Math.max(0, 1 - u * 5);
    };
  },

  "banyan-bonsai": (b) => {
    const tray = b.t("#2f5a6a"), soil = b.t("#3a2a1e"), moss = b.t("#5f8a3a"), bark = b.t("#8a6a4a"), stoneC = b.t("#8a8a92");
    const leaves = b.t("#5fe0a0", "#2fd090", 1.3), mote = b.glow("#c8ffe0", 2.0);
    b.add(tray, xf(b.box(0.36, 0.05, 0.22, 0.015), 0, 0.025));
    b.add(soil, xf(b.box(0.33, 0.012, 0.19), 0, 0.052));
    for (const [x, z] of [[-0.12, 0.05], [0.1, -0.06], [0.13, 0.06]] as const) b.add(moss, xf(b.sph(0.035, 8), x, 0.058, z, 0, 0, 0, 1, 0.3, 0.8));
    b.add(stoneC, xf(b.ico(0.022, 0), -0.13, 0.065, -0.05));
    b.limb(bark, [0, 0.055, 0, 0.02, 0.1, 0.01, -0.01, 0.15, -0.01, 0.015, 0.2, 0], 0.03, 0.02);
    const tips = [0.13, 0.26, 0.01, -0.12, 0.27, 0, 0.03, 0.31, -0.06, -0.03, 0.3, 0.06];
    for (let i = 0; i < tips.length; i += 3) {
      const tx = tips[i]!, ty = tips[i + 1]!, tz = tips[i + 2]!;
      b.limb(bark, [0.01, 0.19, 0, (0.01 + tx) / 2, (0.19 + ty) / 2 + 0.03, tz / 2, tx, ty, tz], 0.016, 0.008);
    }
    if (!b.lo) for (const [x, z] of [[0.1, 0.02], [0.12, 0.0], [-0.1, -0.01], [-0.115, 0.012], [0.02, -0.05]] as const) {
      b.limb(bark, [x, 0.25, z, x + 0.004, 0.15, z, x + 0.006, 0.058, z], 0.004, 0.006, b.root, false, 5);
    }
    for (const [x, z] of [[0.09, 0.05], [-0.08, 0.04], [0.06, -0.07], [-0.07, -0.06]] as const) {
      b.limb(bark, [0, 0.06, 0, x * 0.5, 0.066, z * 0.5, x, 0.058, z], 0.014, 0.004);
    }
    const pads = [0.13, 0.29, 0.01, -0.12, 0.3, 0, 0.03, 0.34, -0.06, -0.03, 0.33, 0.06, 0, 0.37, 0];
    const r = b.rand(61);
    for (let i = 0; i < pads.length; i += 3) for (let k = 0; k < 3; k++) {
      b.add(leaves, xf(b.ico(0.05, 1), pads[i]! + (r() - 0.5) * 0.06, pads[i + 1]! + (r() - 0.5) * 0.02, pads[i + 2]! + (r() - 0.5) * 0.05, 0, r() * TAU, 0, 1, 0.55, 1));
    }
    const mp = b.pivot(0, 0.3, 0);
    for (let i = 0; i < 5; i++) {
      const a = (i * TAU) / 5;
      b.add(mote, b.sph(0.006, 5).translate(Math.cos(a) * 0.17, (i % 2) * 0.05, Math.sin(a) * 0.11), mp);
    }
    return (t) => { leaves.emissiveIntensity = 1.1 + 0.35 * Math.sin(t * 1.2); mp.rotation.y = t * 0.4; };
  },

  "chalk-slate": (b) => {
    const tex = b.tex(512, 384, (c) => paintChalk(c, b.rand(44))), slate = b.map(tex), wood = b.t("#9a6a3a"), chalk = b.t("#f6f4ec"), felt = b.t("#4a4a52");
    const sp = b.pivot(0, 0, 0);
    sp.rotation.x = -0.2;
    const W = 0.34, Hh = 0.26, y = 0.04 + Hh / 2;
    b.fine(slate, xf(b.plane(W, Hh), 0, y, 0.006), sp);
    b.add(slate, xf(b.box(W, Hh, 0.008), 0, y, 0), sp);
    for (const s of [-1, 1]) {
      b.add(wood, xf(b.box(W + 0.04, 0.02, 0.02, 0.004), 0, y + s * (Hh / 2 + 0.01), 0), sp);
      b.add(wood, xf(b.box(0.02, Hh, 0.02, 0.004), s * (W / 2 + 0.01), y, 0), sp);
    }
    b.add(wood, xf(b.box(W + 0.04, 0.012, 0.05, 0.003), 0, 0.022, 0.02), sp);
    b.add(chalk, xf(b.cyl(0.006, 0.006, 0.05, 6), -0.08, 0.034, 0.03, 0, 0.2, H), sp);
    b.add(wood, xf(b.box(0.06, 0.018, 0.025, 0.004), 0.09, 0.037, 0.03), sp);
    b.add(felt, xf(b.box(0.06, 0.008, 0.025), 0.09, 0.024, 0.03), sp);
    b.add(wood, xf(b.box(0.03, 0.025, 0.2), 0, 0.0125, -0.06));
    b.add(wood, xf(b.box(0.02, 0.2, 0.012), 0, 0.12, -0.11, -0.45, 0, 0));
  },

  "magnifying-glass": (b) => {
    const brass = b.brass(0.35), lens = b.glass("#e0f4ff", 0.35), handle = b.t("#5a2e1a"), leaf = b.t("#6aa84a"), red = b.t("#d0342c"), dark = b.t(INKC);
    const ly = 0.018;
    b.add(leaf, xf(b.ext(leafPts(0.2, 0.07, 0, 0, 14), 0.006, 0.002), -0.08, 0.003, 0.1, -H, 0, 0.4));
    b.add(brass, xf(b.tor(0.08, 0.012, 28, 8), -0.09, ly, 0, H));
    b.add(lens, xf(b.cyl(0.078, 0.078, 0.008, 28), -0.09, ly));
    b.add(brass, xf(b.cyl(0.014, 0.016, 0.03, 10), 0.0, ly, 0, 0, 0, H));
    b.add(handle, b.lathe([0, 0, 0.014, 0, 0.018, 0.03, 0.016, 0.12, 0.019, 0.17, 0, 0.18], 12).rotateZ(-H).translate(0.012, ly, 0));
    const bx = 0.1, bz = 0.08;
    b.add(red, xf(b.sph(0.025, 12, 0, H), bx, 0, bz, 0, 0.5, 0, 1, 0.8, 1.2));
    b.add(dark, xf(b.sph(0.012, 8), bx + Math.sin(0.5) * 0.028, 0.008, bz + Math.cos(0.5) * 0.028));
    for (const [dx, dz] of [[0.01, -0.005], [-0.012, 0.004], [0.004, 0.014], [-0.006, -0.014]] as const) b.fine(dark, xf(b.sph(0.005, 6), bx + dx, 0.018, bz + dz));
  },

  microscope: (b) => {
    const iron = b.t("#2f3440"), brass = b.brass(0.35), glassM = b.glass("#e8f4ff", 0.5), mirror = b.t("#d8eaff", "#8aa8d0", 0.3);
    b.add(iron, xf(b.box(0.18, 0.03, 0.2, 0.012), 0, 0.015));
    b.add(iron, xf(b.cyl(0.018, 0.022, 0.08, 10), 0, 0.07, -0.06));
    b.limb(iron, [0, 0.1, -0.07, 0, 0.2, -0.08, 0, 0.3, -0.05, 0, 0.36, -0.01], 0.022, 0.016);
    b.add(iron, xf(b.box(0.13, 0.012, 0.12, 0.004), 0, 0.15, 0.02));
    b.add(glassM, xf(b.box(0.07, 0.003, 0.025), 0, 0.158, 0.02));
    for (const s of [-1, 1]) b.fine(brass, xf(b.box(0.006, 0.003, 0.04), s * 0.04, 0.158, 0.02));
    b.add(mirror, xf(b.cyl(0.03, 0.03, 0.006, 16), 0, 0.09, 0.02, 0.6));
    b.add(brass, xf(b.tor(0.031, 0.004, 16, 4), 0, 0.09, 0.02, 0.6 + H));
    b.add(brass, xf(b.cyl(0.022, 0.022, 0.14, 14), 0, 0.31, 0.02));
    b.add(brass, xf(b.cyl(0.016, 0.016, 0.04, 12), 0, 0.4, 0.02));
    b.add(iron, xf(b.tor(0.017, 0.004, 12, 4), 0, 0.42, 0.02, H));
    b.add(brass, xf(b.cyl(0.03, 0.026, 0.02, 14), 0, 0.235, 0.02));
    for (let k = 0; k < 3; k++) {
      const a = (k * TAU) / 3, dx = Math.cos(a) * 0.016, dz = Math.sin(a) * 0.016;
      b.add(brass, aim(xf(b.cyl(0.01, 0.006, 0.04, 8), 0, -0.02), dx, 0.225, 0.02 + dz, -dx * 4, -1, -dz * 4));
    }
    for (const s of [-1, 1]) b.add(brass, xf(b.cyl(0.025, 0.025, 0.012, 14), s * 0.03, 0.3, -0.045, 0, 0, H));
  },

  // ---------------- finds (P-WORLDS.KG16, ADR-0721) ----------------
  "gold-ring": (b) => {
    const vel = b.t("#6a1f3a"), velD = b.t("#4a1428"), gold = b.gold(), gem = b.t("#e0384f", "#801020", 0.7);
    b.add(vel, xf(b.box(0.26, 0.07, 0.26, 0.03), 0, 0.035));
    for (const [x, z] of [[-0.12, -0.12], [0.12, -0.12], [-0.12, 0.12], [0.12, 0.12]] as const) b.add(velD, xf(b.sph(0.016, 8), x, 0.06, z));
    // The band stands in a slot in the pillow, its gem on top.
    b.add(velD, xf(b.box(0.03, 0.01, 0.1), 0, 0.07));
    b.add(gold, xf(b.tor(0.06, 0.011, 28, 8), 0, 0.12));
    b.add(gold, xf(b.cyl(0.02, 0.014, 0.02, 10), 0, 0.185));
    for (let k = 0; k < 4; k++) {
      const a = (k * TAU) / 4 + PI / 4;
      b.fine(gold, xf(b.cyl(0.003, 0.003, 0.02, 4), Math.cos(a) * 0.017, 0.2, Math.sin(a) * 0.017));
    }
    b.add(gem, xf(b.oct(0.022), 0, 0.205, 0, 0, PI / 4, 0, 1, 0.8, 1));
    const sp = b.sparkle(0.03, 0.24, 0.03, 0.028);
    return (t) => twinkle(sp, t, 0.7);
  },

  "silver-dollar": (b) => {
    const silver = b.t("#c9d0d6", "#3a4048", 0.3), silverD = b.t("#9aa3ac"), wood = b.t(WOOD), woodD = b.t(WOOD_D);
    b.add(wood, xf(b.box(0.3, 0.03, 0.16, 0.01), 0, 0.015));
    b.add(woodD, xf(b.box(0.26, 0.02, 0.025, 0.006), 0, 0.04, 0.03));
    b.add(woodD, xf(b.box(0.04, 0.16, 0.02, 0.006), 0, 0.09, -0.05, -0.3));
    // The coin leans back on its stand; its face (local +Z) looks up and forward.
    const c = b.pivot(0, 0.04 + 0.13 * Math.cos(0.3), 0.0);
    c.rotation.x = -0.3;
    b.add(silver, xf(b.cyl(0.13, 0.13, 0.02, 32), 0, 0, 0, H), c);
    b.add(silverD, xf(b.tor(0.13, 0.006, 32, 5), 0, 0, 0), c);
    b.fine(silverD, xf(b.tor(0.108, 0.003, 32, 4), 0, 0, 0.011), c);
    b.add(silverD, xf(b.ext(starPts(5, 0.05, 0.022), 0.004, 0.001), 0, 0.01, 0.012), c);
    if (!b.lo) for (let k = 0; k < 13; k++) {
      const a = H + PI * 0.75 - (k * PI * 1.5) / 12;
      b.fine(silverD, xf(b.sph(0.005, 5), Math.cos(a) * 0.092, Math.sin(a) * 0.092, 0.011, 0, 0, 0, 1, 1, 0.4), c);
    }
    b.fine(silverD, xf(b.box(0.07, 0.008, 0.004), 0, -0.065, 0.012), c);
    const sp = b.sparkle(0.07, 0.07, 0.02, 0.026, c);
    return (t) => twinkle(sp, t, 1.3);
  },

  "message-bottle": (b) => {
    const glassM = b.glass("#3f9a5a", 0.42), cork = b.t("#b98a5a"), paper = b.t("#efe3c2"), twine = b.t("#a8743c"), wood = b.t(WOOD_L), sand = b.t("#e2cf9a");
    b.add(sand, xf(b.sph(0.2, 18, 0, H), 0, 0, 0, 0, 0, 0, 1.1, 0.12, 0.6));
    for (const x of [-0.1, 0.1]) b.add(wood, xf(b.box(0.04, 0.035, 0.12, 0.008), x, 0.03));
    // Bottle profile along +Y, laid down along +X.
    const prof = [0, 0, 0.08, 0, 0.085, 0.02, 0.085, 0.2, 0.06, 0.25, 0.028, 0.28, 0.028, 0.34, 0.033, 0.35, 0, 0.35];
    b.add(glassM, xf(b.lathe(prof, 22), -0.17, 0.135, 0, 0, 0, -H));
    b.add(cork, xf(b.cyl(0.027, 0.023, 0.06, 10), 0.18, 0.135, 0, 0, 0, -H));
    b.add(paper, xf(b.cyl(0.032, 0.032, 0.17, 12), -0.04, 0.12, 0, 0, 0, H));
    b.fine(twine, xf(b.tor(0.033, 0.004, 14, 4), -0.04, 0.12, 0, 0, H));
    b.fine(b.t("#c0392b"), xf(b.sph(0.009, 6), -0.04, 0.12, 0.034));
  },

  "golden-scale": (b) => {
    const gold = b.gold(1.1), goldD = b.t("#c8902a", "#6a4a10", 0.5), wood = b.t(WOOD_D), brass = b.brass();
    b.add(wood, xf(b.cyl(0.11, 0.13, 0.04, 24), 0, 0.02));
    b.add(brass, xf(b.cyl(0.01, 0.012, 0.1, 8), 0, 0.09));
    b.add(brass, xf(b.box(0.06, 0.02, 0.03, 0.005), 0, 0.145));
    const sc = b.pivot(0, 0.29, 0);
    // A fish scale: a broad rounded fan with a pointed root, gently cupped.
    const pts: number[] = [];
    const n = b.lo ? 12 : 20;
    for (let i = 0; i <= n; i++) {
      const a = -0.2 * PI + (1.4 * PI * i) / n;
      pts.push(Math.cos(a) * 0.13, Math.sin(a) * 0.13);
    }
    pts.push(0, -0.15);
    const cupped = (v: THREE.Vector3): void => { v.z -= 1.2 * v.x * v.x; };
    b.add(gold, warp(b.ext(pts, 0.012, 0.004), cupped), sc);
    for (const r of [0.1, 0.075, 0.05]) b.fine(goldD, warp(xf(b.tor(r, 0.003, 24, 4, PI * 1.2), 0, 0, 0.01, 0, 0, -0.1 * PI), cupped), sc);
    const sheen = b.halo("#b8ffe0", 0.16, "scale");
    b.fine(sheen, warp(xf(b.ext(pts, 0.002, 0), 0, 0, 0.012), cupped), sc);
    const sp = b.sparkle(0.06, 0.09, 0.03, 0.03, sc);
    return (t) => {
      sc.rotation.y = 0.3 * Math.sin(t * 0.7);
      sheen.opacity = 0.1 + 0.12 * (0.5 + 0.5 * Math.sin(t * 1.6));
      twinkle(sp, t, 0.4);
    };
  },

  "flint-arrowhead": (b) => {
    const flint = b.t("#6f6a66"), chip = b.t("#4d4946"), light = b.t("#9a948d"), leather = b.t("#8a5a34"), stitch = b.t("#e8d8b0");
    b.add(leather, xf(b.box(0.32, 0.025, 0.24, 0.012), 0, 0.0125));
    if (!b.lo) for (let k = 0; k < 10; k++) {
      const x = -0.14 + (k * 0.28) / 9;
      for (const z of [-0.105, 0.105]) b.fine(stitch, xf(b.box(0.016, 0.004, 0.004), x, 0.026, z));
    }
    // Knapped point: thin at the edges, thick down the spine, flaked facets on top.
    const pts = [0, 0.2, 0.07, 0.03, 0.075, 0.0, 0.045, 0.02, 0.035, -0.03, -0.035, -0.03, -0.045, 0.02, -0.075, 0.0, -0.07, 0.03];
    const head = warp(b.ext(pts, 0.018, 0.003), (v) => { v.z *= 1 - Math.min(0.75, Math.abs(v.x) / 0.1); });
    const place = (g: Geo): Geo => xf(xf(g, 0, -0.085, 0), 0, 0.04, 0, -H, 0.5, 0);
    b.add(flint, place(head));
    const r = b.rand(16);
    const nChips = b.lo ? 5 : 11;
    for (let k = 0; k < nChips; k++) {
      const s = r(), y = -0.01 + s * 0.17, w = 0.065 * (1 - (y - 0.03) / 0.17);
      const x = (r() * 2 - 1) * Math.max(0.01, w * 0.7);
      b.fine(k % 3 ? chip : light, place(xf(b.ico(0.016 + r() * 0.008), x, y, 0.008, 0, 0, r() * TAU, 1, 0.8, 0.2)));
    }
  },

  "turkey-fan": (b) => {
    const wood = b.t(WOOD), woodD = b.t(WOOD_D), bronze = b.t("#8a5a2c"), bar = b.t("#2e1f14"), tip = b.t("#e8dcc0"), cord = b.t("#b8402c");
    b.add(woodD, xf(b.box(0.22, 0.03, 0.12, 0.01), 0, 0.015));
    b.add(wood, xf(b.cyl(0.018, 0.022, 0.16, 10), 0, 0.11));
    b.add(woodD, xf(b.sph(0.03, 10), 0, 0.2));
    b.fine(cord, xf(b.tor(0.021, 0.004, 12, 4), 0, 0.17, 0, H));
    const n = b.lo ? 7 : 9, len = 0.26, bars = b.lo ? 2 : 4;
    for (let i = 0; i < n; i++) {
      const a = -1.25 + (2.5 * i) / (n - 1), z = 0.006 * (i % 2) - 0.003;
      const put = (g: Geo): Geo => xf(g, 0, 0.2, z, 0, 0, a);
      b.add(bronze, put(b.ext(leafPts(len, 0.034, 0, 0, b.lo ? 6 : 10), 0.004, 0.001)));
      for (let k = 1; k <= bars; k++) {
        const s = 0.3 + (0.55 * k) / (bars + 1), w = 0.068 * Math.pow(Math.sin(PI * s), 0.8);
        b.fine(bar, put(xf(b.box(w, 0.01, 0.007), 0, s * len, 0)));
      }
      b.fine(tip, put(xf(b.box(0.05 * Math.pow(Math.sin(PI * 0.9), 0.8), 0.018, 0.007), 0, 0.9 * len, 0)));
      b.fine(bar, put(xf(b.cyl(0.002, 0.002, len * 0.95, 4), 0, len * 0.475, 0.004)));
    }
  },

  "lucky-wishbone": (b) => {
    const bone = b.t("#ecdcb8"), wood = b.t(WOOD_L), ribbon = b.t("#d0283a");
    b.add(wood, xf(b.cyl(0.13, 0.14, 0.03, 24), 0, 0.015));
    const arm = (s: number): void =>
      b.add(bone, b.tube([s * 0.11, 0.035, 0, s * 0.085, 0.12, 0, s * 0.045, 0.22, 0, s * 0.012, 0.29, 0], 0.011, 20, 8));
    arm(-1);
    arm(1);
    b.add(bone, xf(b.sph(0.022, 12), 0, 0.3, 0, 0, 0, 0, 1.3, 0.8, 0.7));
    for (const s of [-1, 1]) b.add(bone, xf(b.sph(0.016, 8), s * 0.11, 0.04, 0));
    // A red bow tied just below the joint.
    b.add(ribbon, xf(b.tor(0.032, 0.006, 16, 5), 0, 0.255, 0, H, 0, 0, 1, 0.55, 1));
    for (const s of [-1, 1]) {
      b.add(ribbon, xf(b.sph(0.022, 10), s * 0.03, 0.265, 0.03, 0, 0, s * 0.4, 1.2, 0.6, 0.35));
      b.add(ribbon, xf(b.box(0.016, 0.07, 0.004), s * 0.018, 0.22, 0.03, 0, 0, s * 0.35));
    }
    b.add(ribbon, xf(b.sph(0.011, 8), 0, 0.262, 0.033));
  },

  "boar-tusk": (b) => {
    const ivory = b.t("#efe2c4"), root = b.t("#c8a878"), leather = b.t("#6b4423"), beads = ["#2f7fbf", "#d0283a", "#f3c24f", "#2a9a6a"];
    // A cord loop on the table, beads threaded on it, the tusk lashed where it closes.
    const loop: number[] = [];
    const m = 10;
    for (let i = 0; i < m; i++) {
      const a = (i * TAU) / m;
      loop.push(Math.cos(a) * 0.16, 0.008, Math.sin(a) * 0.1);
    }
    b.fine(leather, b.tube(loop, 0.006, 40, 5, true));
    const nb = b.lo ? 4 : 8;
    for (let i = 0; i < nb; i++) {
      const a = PI * 0.25 + (i * PI * 1.5) / (nb - 1);
      b.add(b.t(beads[i % beads.length]!), xf(b.sph(0.016, 10), Math.cos(a) * 0.16, 0.016, Math.sin(a) * 0.1));
    }
    const tusk = warp(xf(b.cone(0.042, 0.3, 14), 0, 0.15), (v) => { v.z += 1.3 * v.y * v.y; v.x *= 1.05; });
    b.add(ivory, xf(tusk, -0.13, 0.045, -0.04, 0, 0, -H));
    b.add(root, xf(b.cyl(0.043, 0.042, 0.03, 14), -0.145, 0.045, -0.04, 0, 0, H));
    for (const x of [-0.11, -0.095]) b.add(leather, xf(b.tor(0.044, 0.006, 16, 5), x, 0.045, -0.04, 0, H));
  },

  "golden-arrow": (b) => {
    const gold = b.gold(1), wood = b.t(WOOD), woodD = b.t(WOOD_D), fl = b.glow("#ffd86a", 1.9);
    b.add(woodD, xf(b.box(0.5, 0.03, 0.12, 0.01), 0, 0.015));
    for (const x of [-0.14, 0.14]) {
      b.add(wood, xf(b.box(0.03, 0.15, 0.03), x, 0.1));
      for (const z of [-0.018, 0.018]) b.add(wood, xf(b.box(0.03, 0.04, 0.008), x, 0.19, z));
    }
    const ar = b.pivot(0, 0.185, 0);
    b.add(gold, xf(b.cyl(0.008, 0.008, 0.5, 10), 0, 0, 0, 0, 0, H), ar);
    const headPts = [0.07, 0, 0, -0.022, 0, 0.022];
    b.add(gold, xf(b.ext(headPts, 0.006, 0.002), 0.25, 0), ar);
    b.add(gold, xf(b.ext(headPts, 0.006, 0.002), 0.25, 0, 0, H), ar);
    b.add(gold, xf(b.sph(0.012, 8), -0.252, 0), ar);
    const vane = [0, 0, 0.1, 0, 0.04, 0.038, 0, 0.038];
    for (let k = 0; k < 3; k++) b.add(fl, xf(b.ext(vane, 0.003, 0), -0.245, 0, 0, (k * TAU) / 3), ar);
    const glowM = b.halo("#ffd86a", 0.2, "arrow");
    b.fine(glowM, xf(b.sph(0.06, 12), -0.2, 0, 0, 0, 0, 0, 1.4, 1, 1), ar);
    const sp = b.sparkle(0.3, 0, 0, 0.03, ar);
    return (t) => {
      glowM.opacity = 0.12 + 0.12 * (0.5 + 0.5 * Math.sin(t * 2.1));
      twinkle(sp, t, 2.2);
    };
  },

  "hunters-horn": (b) => {
    const horn = b.t("#e6d3a8"), hornD = b.ds("#3a2a1c"), brass = b.brass(0.4), leather = b.t("#7a4a26");
    // A curved horn resting on the table: mouth at i = 0, mouthpiece at the end.
    const n = 6, R = 0.24, r0 = 0.06, r1 = 0.014;
    const pts: number[] = [];
    for (let i = 0; i <= n; i++) {
      const a = -0.15 + (1.5 * i) / n;
      pts.push(R * Math.sin(a), r0 + ((r1 - r0) * i) / n, R * Math.cos(a));
    }
    b.limb(horn, pts, r0, r1, b.root, true, 14);
    const px = (i: number): number => pts[i * 3]!, py = (i: number): number => pts[i * 3 + 1]!, pz = (i: number): number => pts[i * 3 + 2]!;
    const dx = px(0) - px(1), dy = py(0) - py(1), dz = pz(0) - pz(1);
    b.add(horn, aim(b.lathe([r0, 0, r0 * 1.25, 0.03, r0 * 1.32, 0.045], 20), px(0), py(0), pz(0), dx, dy, dz));
    b.add(hornD, aim(xf(b.cyl(r0 * 1.26, r0 * 1.26, 0.002, 18), 0, 0.04), px(0), py(0), pz(0), dx, dy, dz));
    b.add(brass, aim(xf(b.tor(r0 * 1.3, 0.008, 24, 6), 0, 0.045, 0, H), px(0), py(0), pz(0), dx, dy, dz));
    for (const i of [2, 4]) {
      const rr = r0 + ((r1 - r0) * i) / n + 0.004;
      b.add(brass, aim(xf(b.cyl(rr, rr, 0.025, 14), 0, 0, 0), px(i), py(i), pz(i), px(i + 1) - px(i - 1), py(i + 1) - py(i - 1), pz(i + 1) - pz(i - 1)));
    }
    const ex = px(n) - px(n - 1), ey = py(n) - py(n - 1), ez = pz(n) - pz(n - 1);
    b.add(brass, aim(b.lathe([0.016, 0, 0.012, 0.03, 0.013, 0.045, 0.02, 0.055, 0.006, 0.06], 12), px(n), py(n), pz(n), ex, ey, ez));
    // The carrying strap arcs over from the mouth band to the second band.
    const s0 = 1, s1 = 4;
    b.add(leather, b.tube([
      px(s0), py(s0) + r0, pz(s0),
      (px(s0) + px(s1)) / 2, 0.2, (pz(s0) + pz(s1)) / 2 - 0.08,
      px(s1), py(s1) + 0.03, pz(s1),
    ], 0.007, 20, 5));
  },
};

/** Build one collectible by id; null for an id with no model. */
export function buildProp(kit: WorldKit, id: string, o: KgwPropOptions): KgwPart | null {
  const make = Object.prototype.hasOwnProperty.call(BUILD, id) ? BUILD[id] : undefined;
  if (!make) return null;
  const b = new P(kit, o.tier);
  const part = b.finish(make(b));
  part.group.name = `kgw-prop:${id}`;
  return part;
}
