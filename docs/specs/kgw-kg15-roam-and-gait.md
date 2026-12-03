# P-WORLDS.KG15: every avatar walks well and roams the whole world (binding contract)

ADR-0720. The owner asked for every avatar (the mini Lucid and every Agent World figure) to walk properly and roam
freely around the Knowledge World, looking good. Today the avatar walks only inside the cabin, gliding in the
`dash` pose (a crouch with speed streaks); the fire, the dock and the trees are reached by teleport; the grove has
no walking, no collisions and no ground height.

Conventions: meters, radians, seconds. A figure faces +Z with +X its left; limbs hang along -Y from their joints, so
a negative X rotation swings a limb forward and a positive knee X bends the shin back (both rig shapes: the mini
Lucid `viz_anime.ts` and the worlds' `buildBiped`). World positions are in the scene's frame; the avatar group
carries the scene yaw and may carry a scale.

## 1. `desktop/renderer/kgw_gait.ts` (new, pure over three.js objects; tests `kgw_gait.test.ts`)

```ts
export interface LegChain {
  hip: THREE.Object3D;            // swings forward and back (X)
  knee: THREE.Object3D | null;    // bends (X); null for a one-link leg whose only link is the knee (see below)
  foot: THREE.Object3D | null;    // kept level (counter-rotated) when the leg has a foot joint
  upper: number; lower: number;   // world lengths at the find (hip to knee, knee to the end)
  side: 1 | -1;                   // 1 the figure's left (+x)
}
export type GaitRig =
  | { kind: "biped"; l: LegChain; r: LegChain; arms: ArmRig | null; legLen: number; height: number; trunk: THREE.Object3D[] }
  | { kind: "quad"; fl: LegChain; fr: LegChain; bl: LegChain; br: LegChain; legLen: number; height: number; trunk: THREE.Object3D[] }
  | { kind: "none"; legLen: number; height: number; seated?: true };   // a blob, a robot on a wheel: it bobs; a seated rider glides
export function findGaitRig(root: THREE.Object3D, height: number): GaitRig;
/** A biped that sat down in its own idle pose since the find (checked when a walk starts). */
export function sitsNow(root: THREE.Object3D, rig: GaitRig): boolean;
/** Branches the figure keeps beside it (a desk, a bike, a dog), put away while it walks; none for a quadruped. */
export function carriedProps(root: THREE.Object3D, rig: GaitRig, height: number): THREE.Object3D[];

export interface GaitState {
  phase: number;    // 0..1 through one full cycle (two steps)
  weight: number;   // 0..1, the gait's blend over the figure's own pose (eases in 0.2 s, out 0.25 s)
  speed: number;    // smoothed ground speed (m/s)
  run: number;      // 0..1, walk to run blend
  bob: number;      // this frame's vertical offset for the group (m, <= 0)
  lean: number;     // this frame's forward pitch for the group (rad)
}
export function newGait(): GaitState;
/** Walk and run speeds for a rig (m/s), from its leg length: walk = clamp(1.9 * legLen, 0.8, 1.9), run = 2.4 * walk (P-WORLDS.KG16: was 2.2). */
export function gaitSpeeds(rig: GaitRig): { walk: number; run: number };
/** Advance: `dist` is the ground distance the group moved this frame (world m), `moving` whether it is under way,
 *  `run` 0..1. The phase advances by dist / stride, so the planted foot does not slide. */
export function stepGait(st: GaitState, rig: GaitRig, dist: number, dt: number, moving: boolean, run: number, motion: boolean): void;
/** Write the pose: each joint's local quaternion slerped from what the figure set this frame toward the gait pose by
 *  st.weight (call after the figure's update). Returns nothing; st.bob and st.lean are for the caller to apply to the
 *  group. Allocation-free. */
export function applyGait(rig: GaitRig, st: GaitState): void;
/** The end of a leg (its foot) in world space, for the slip measure. */
export function footPoint(leg: LegChain, out: THREE.Vector3): THREE.Vector3;
```

- **Finding legs** reuses the limb-pair search of `kgw_harmonica_hold.ts` (move the shared internals, `isJoint`,
  `downLink`, `chainOf` and the pair collection, into exported helpers there or into `kgw_gait.ts` and import them
  back; `findArms` must keep its behavior and tests). Legs are the lowest mirrored pair whose links hang down and
  reach the ground (the chain's end, or its lowest mesh, within 0.15 x height of the figure's lowest point). A pair
  with two links is hip, knee (and a third link, when present, the foot). The mini Lucid's legs have one link
  (hip -> knee, the boot a mesh under the knee): there the hip swings and the knee bends. Four legs in two pairs at
  about the same height and length, one pair ahead of the other in z, make a quadruped (front = larger z); the
  shortest leg sets its stride. A pair of much longer legs well away from the lowest pair (a handler beside its dog)
  wins over it. Thighs more than 0.9 rad from straight down (at the find, or in the idle pose when a walk starts): a
  seated rider, "none" with no hop. Neither: "none". The trunk (joints below the root holding every hip) is held at
  its rest rotation while walking, the top one turned so the hips' left-right line is square to the path.
- **The cycle** (phase p, left leg; the right leg at p + 0.5): hip swing `-A * sin(2 pi p)` (forward first), knee
  bend `B * max(0, sin(2 pi p + 0.6))` in the swing half plus a small stance flex, the foot counter-rotated to stay
  level. Stride (one full cycle) `S = 4 * legLen * sin(A)`; at walk A = 0.50, B = 1.00; at run A = 0.68, B = 1.35,
  blended by `run` (amended 2026-12-02: the first values, A 0.42 and B 0.75, read as stiff legs from the follow camera
  behind the figure; the larger swing and the heel kicking up behind show the step from there). Cadence follows from
  the phase advancing by dist / S. Arms (when found) swing opposite to the same-side leg, `0.85 * A`, elbows bent 0.35
  (walk) to 0.9 (run). Bob: `-0.03 * legLen * (1 - cos(4 pi p)) / 2`
  (x2 at a run). Lean: 0.04 rad at a walk, 0.14 at a run, eased.
- **Quadruped:** a trot: front-left with back-right, front-right with back-left half a cycle later; hip swing
  A = 0.45 (0.7 at a run), knee bend in the swing half; no arms.
- **None:** a waddle: the group's roll comes back in `lean` as a small sway is not wanted; use only `bob` (a hop of
  0.06 x height at the step rate) so a blob reads as moving.
- **Turning in place** (moving false but the yaw changing more than 1 rad/s): the caller passes `dist` = 0.25 x the
  turn's arc at the feet so the feet step around.

## 2. `desktop/renderer/kgw_roam.ts` (new, pure; tests `kgw_roam.test.ts`)

```ts
export interface RoamCircle { x: number; z: number; r: number }
export interface RoamWalkway { minX: number; maxX: number; minZ: number; maxZ: number; y: number }  // a dock or pier over water
export interface RoamRamp { minX: number; maxX: number; minZ: number; maxZ: number; axis: "x" | "z"; y0: number; y1: number }  // porch steps: y from y0 at the min edge to y1 at the max edge
export interface RoamWorld {
  land(x: number, z: number): boolean;   // dry ground (the grove's disk minus the lake; the island minus the sea)
  boxes: readonly KgwBox[];              // solid footprints (the cabin, its wing, benches, the rack...)
  circles: readonly RoamCircle[];        // trunks, posts, the fire ring, lamps
  walkways: readonly RoamWalkway[];      // walkable over water, at their height
  ramps: readonly RoamRamp[];            // porch steps
  floors: readonly RoamWalkway[];        // raised flat floors (the porch deck)
  bounds: { minX: number; maxX: number; minZ: number; maxZ: number };
}
export function groundY(w: RoamWorld, x: number, z: number): number;            // ramps, then floors, then walkways, else 0
export function standable(w: RoamWorld, x: number, z: number, r: number): boolean; // on land or a walkway/floor/ramp, clear of boxes and circles
/** Move from (x0, z0) toward (x1, z1) for a body of radius r: the full move when it is standable, else sliding along
 *  what is in the way (try x alone, then z alone), else stay. */
export function moveRoam(w: RoamWorld, x0: number, z0: number, x1: number, z1: number, r: number): [number, number];
/** A clear path (x, z pairs, excluding the start, ending at the goal or the nearest standable point to it) around
 *  boxes, circles and water: a visibility graph over grown box corners, 8 points around each grown circle and points
 *  around the lake's edge, Dijkstra; segments are checked by sampling standable every 0.2 m. Null when the goal
 *  cannot be reached. Bounded work: at most 400 nodes. */
export function routeRoam(w: RoamWorld, x0: number, z0: number, x1: number, z1: number, r: number): number[] | null;
```

## 3. Scene and input (`kgw_scene.ts`, `kgw_view.ts`)

- **Grove roaming:** the avatar stands in the grove (the porch at first, as now) and walks there: WASD or the
  arrows (camera-relative, as in the cabin; Shift runs), and a click on the open ground walks there by `routeRoam`.
  The grove's `RoamWorld` is built from what the scene already has: the grass disk (or the island via
  `islandShore(x, z) > 0.6`) minus the lake, the cabin's outer footprint and wing (solid), the porch deck as a floor
  with its steps as a ramp, the dock planks (and the island's pier) as walkways, the fire pit's ring and benches,
  tree trunks (from the forest's trees, radius by size), the rack, the bell, lamps and posts, and placed objects.
- **No more teleports:** clicking the fire, the dock end or a climbable tree (or a leaf card's Climb in the Grove,
  `scene.walkToTree`) walks there first, then sits, casts or
  climbs as today; any walk key while seated, fishing or at a tree's foot stands up where the avatar is (not back to
  the porch). Esc still ends an activity.
- **The door:** walking up the porch steps into the doorway enters the cabin (the cabin mode, the avatar at
  `doorInside`, the camera as today); walking out through the cabin's doorway leaves for the porch (the grove mode).
  The Grove / Cabin buttons keep working.
- **Camera (amended: the classic third-person camera, as in Roblox; `kgw_follow_cam.ts`):** from the avatar's
  first step (grove or cabin) until a scripted view (a flight to a leaf, a station, the fire, the dock, the
  harmonica's close-up, a climb, the home view), the view's middle is the avatar's head (0.78 of its standing
  height), eased on over 0.6 s and then held exactly. Either mouse button dragged turns the camera around it (a
  click without a drag still walks or picks), the wheel zooms (grove 2.5 to 30 m, cabin 1.8 to 10 m; a camera
  coming from a wider view glides to 7.5 m, 5 m in the cabin), one finger turns and two pinch and turn; no pan. The
  camera does not turn with the avatar, and walk keys move relative to it. A wall, the porch roof or a trunk between
  the head and the camera pulls the camera in at once, 0.25 m in front of it; it eases back out when clear; it stays
  0.35 m over the ground. While released, the controls are the free orbit with pan exactly as before. Probe
  `scene().cam {follow, dist, shown, pos, target}`.
- **The walk:** while moving the figure's activity is `scan` at a low intensity (never `dash`), and the gait (section
  1) is applied each frame after `avatar.update`, before the KG13 hand hold; the group gets `bob` added to its ground
  height and `lean` on its pitch (YXZ order; the harmonica's lean is not in use while walking). Speeds from
  `gaitSpeeds`; turning eases at 8 rad/s as now.
- **Probe** (`probe().avatar`): `{x, y, z, yaw, moving, speed, run, mode, gait: {kind, phase, weight, slip}}` where
  `slip` is the planted foot's mean horizontal speed over the last second of walking divided by the walking speed
  (0 is perfect; under 0.25 reads as planted). The planted foot is the one the gait has in stance (left, or front
  left, for phases 0.25 to 0.75, else the other), not the lower one: a quadruped's swinging hoof dips below the planted
  one just before it lands.

## 4. Proof

`desktop/scripts/demo_p_worlds_kg15.mjs`: in the sample grove, the mini Lucid walks off the porch with WASD around
the cabin, to the fire (click, walks, sits), stands with W, walks onto the dock and back, up the porch steps and in
through the door, and out again; then for every avatar in the menu (worlds imported from a folder, as KG13), a
short walk and run with stills at four gait phases and the probe's slip; every figure with legs reads slip < 0.25,
no figure leaves the ground or sinks into it (feet within 0.08 x height of the ground at stance), no page error.
