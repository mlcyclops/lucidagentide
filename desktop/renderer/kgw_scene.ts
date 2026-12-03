// Copyright (c) 2026 TechLead 187 LLC
// SPDX-License-Identifier: BUSL-1.1

// desktop/renderer/kgw_scene.ts - P-WORLDS.KG1 (ADR-0705): the Knowledge World's three.js scene.
//
// A night by the lake: the agent's cabin (kgw_cabin) at the origin facing the lake, the knowledge graph as banyan
// trees around it (kgw_model.growForest: tapered bark tubes for trunks, limbs, aerial prop roots and the ground roots
// between trees; every node a glowing leaf; every edge a vein whose light packets drift slowly along it), alligators
// wading (kgw_gators), fireflies over the shore, and a Reflector lake that mirrors the glow (minimal tier: plain dark
// water). Treasures (kgw_model.eggsFor) twinkle faintly until their leaf is reviewed, then show nestled between the
// limbs; a click collects one. In the Cabin mode the roof and front wall cut away and the avatar (a figure borrowed
// from an installed Lucid Agent World, or the mini Lucid) walks the room by keyboard or click; found items stand
// where the user sets them.
//
// P-WORLDS.KG2 (ADR-0706): the environment is MeshStandardMaterial with procedural detail (kgw_noise): a forest floor,
// weathered dock and stones, kgw_flora's bark, leaf clusters and grass, kgw_water's lake, the cabin's wood, stone and
// tin, all lit by the moon and a prefiltered night-sky environment; a night sky with a Milky Way and a moon with maria;
// drifting lake mist; and a final grade (lift/gain values from gremlin-church src/engine/Pipeline.js,
// https://github.com/Token-Gremlin/gremlin-church, Copyright (c) 2026 Token Gremlin, MIT). The figures stay cel-shaded.
//
// P-WORLDS.KG3 (ADR-0709): the cabin's workshop stations. A click on one reports it, the avatar's nearest stand spot is
// reported when it changes, walkTo() routes the avatar around the furniture and through the wing's doorway (shortest
// path over the colliders' corners), and focusStation() frames one. The yard, the grass and the ground roots between
// trees keep off the wing.
//
// P-WORLDS.KG10 (ADR-0715): the rod rack is one more station; setRack() stands the user's rods (kgw_tackle_meshes
// rodGeometry) in its slots with the cabin's vertex-color material, and setTackle() hands the fishing rod and lure to
// the fishing graphics.
//
// P-WORLDS.KG11 (ADR-0716): the rack's rods are the display build, scaled only as far as the wing roof needs. A click
// on a trunk (an invisible pick per trunk, tagged userData.kgwTree) reports onTree; climbStart() puts the avatar on
// that tree and the scene steps the climb (kgw_climb) every frame: the avatar rides climbPos, the camera follows from
// behind and above, the next segment and node glow, and the tree's treasures and tackle caches show at their leaves
// (sparkling with the climb-sense perk) until they are collected.
//
// P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire. harmonica() puts kgw_harmonica_mesh's harmonica at the
// seated avatar's mouth (placed from the figure itself, measured in its seated pose by harmonicaFit, so it fits every
// avatar type and size), holes to the lips; harpNote() slides it so the played hole is at the mouth with a breath
// pulse; faceCam() flies to a close-up of the face (the fire's warmth on it while lit), back to the seat's view, or
// into a slow wide sweep around the fire while the agent plays. All of it ends when the avatar leaves the fire.
//
// P-WORLDS.KG13: the hands hold it. The figure's arms are found once by structure (kgw_harmonica_hold.findArms, no
// names, so every Agent World figure and the mini Lucid), and after the figure poses itself each frame a two-bone IK
// brings both hands to the harmonica's ends, blended in and out from the figure's own pose; a figure without arms
// (a quadruped, a mascot) keeps the floating harmonica.
//
// P-WORLDS.KG15 (ADR-0720): the avatar roams the whole grove. Its walkable world (kgw_roam: the land, the house, the
// porch deck and steps, the dock, the fire pit, the trunks) is built from what stands here; WASD or the arrows walk it
// (camera-relative, Shift runs), a click on the ground walks there by routeRoam, and the fire, the dock's end and a
// tree are walked to before the sit, the cast or the climb. Up the porch steps and through the doorway is the Cabin;
// out through it again is the porch. While it walks the figure's legs step (kgw_gait, found by structure once per
// avatar), applied after its own update and before the KG13 hands; the camera's target follows it.
//
// P-WORLDS.KG17 (ADR-0732): Day mode. The save's time of day (night, day, or auto by the local clock) turns the world
// live: kgw_daylight_gfx turns the sky (DAY_SKY_GLSL: a blue sky, the sun, drifting clouds), the moon light into the sun,
// the fill, fog, exposure, environment and the graph's glow; syncTime() turns the rest (bloom, fireflies, mist, the
// cabin's windows, the lake's fog, the island's sea and mountains). timeOfDay()/onTimeOfDay() tell other modules.
//
// Resource contract (Visualize's, ADR-0522): a DPR-capped canvas sized by a ResizeObserver, a frame loop that parks
// while the page is hidden, and destroy() frees every geometry, material, texture, render target and the context.

import * as THREE from "three";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";
import { cssZoom } from "./dom.ts";
import { EffectComposer } from "three/examples/jsm/postprocessing/EffectComposer.js";
import { OutputPass } from "three/examples/jsm/postprocessing/OutputPass.js";
import { RenderPass } from "three/examples/jsm/postprocessing/RenderPass.js";
import { UnrealBloomPass } from "three/examples/jsm/postprocessing/UnrealBloomPass.js";
import { ShaderPass } from "three/examples/jsm/postprocessing/ShaderPass.js";
import { BUMP_GLSL, NOISE3_GLSL, NOISE_GLSL } from "./kgw_noise.ts";
import { createLakeWater } from "./kgw_water.ts";
import { createFlora } from "./kgw_flora.ts";
import type { PerfTier } from "./perf_tier.ts";
import { buildCabin, CABIN_FLOOR_Y, CABIN_WING_X, type KgwCabinBuilt } from "./kgw_cabin.ts";
import { RACK_MAX, type LureBuild, type RodBuild } from "./kgw_tackle.ts"; // P-WORLDS.KG10 (ADR-0715)
import { cacheGeometry, RACK_LEAN, rackSlot, rodGeometry } from "./kgw_tackle_meshes.ts";
import {
  climbChoices, climbGraph, climbHeight, climbPos, climbStep, startClimb, tackleCaches, type ClimbEvent, type ClimbGraph, type ClimbInput, type ClimbState,
} from "./kgw_climb.ts"; // P-WORLDS.KG11 (ADR-0716)
import type { HarpNote } from "./kgw_harmonica.ts"; // P-WORLDS.KG12 (ADR-0717)
import { HARMONICA_SIZE, harmonicaFit, harmonicaGeometry, holeX, type HarmonicaFit } from "./kgw_harmonica_mesh.ts";
import { cupHand, faceMouth, faceOccluders, findArms, handProps, rigMouthY, snoutMouth, solveArm, type ArmChain, type ArmRig } from "./kgw_harmonica_hold.ts"; // P-WORLDS.KG13
import { buildGators } from "./kgw_gators.ts";
import { nearestStation, type KgwStationId } from "./kgw_interact.ts";
import {
  BODY_R, canPlace, hash01, ISLAND, islandShore, LAKE, resolveBody, stepToward, type KgwEgg, type KgwFlow, type KgwForest, type KgwPlace, type KgwSave, type Vec3,
} from "./kgw_model.ts";
import type { KgwBox, KgwCabin, KgwCabinStyle, KgwPart, KgwSurfaceKind } from "./kgw_parts.ts";
import { applyGait, carriedProps, findGaitRig, footPoint, gaitSpeeds, hipMiddle, newGait, sitsNow, stepGait, type GaitRig, type LegChain } from "./kgw_gait.ts"; // P-WORLDS.KG15
import { groundY, moveRoam, routeRoam, standable, type RoamCircle, type RoamRamp, type RoamWalkway, type RoamWorld } from "./kgw_roam.ts";
import type { KgwLoadLevel } from "./kgw_load.ts";
import { createFirePit, type KgwFirePit } from "./kgw_firepit.ts"; // P-WORLDS.KG7 (ADR-0713)
import { createFishingGfx, type KgwFishingGfx } from "./kgw_fishing_gfx.ts";
import { createIsland, type KgwIsland } from "./kgw_island.ts"; // P-WORLDS.KG6 (ADR-0712)
import { buildPalms, type KgwPalms } from "./kgw_palms.ts";
import { createFollowCam, type FollowLimits } from "./kgw_follow_cam.ts"; // P-WORLDS.KG15
import type { HuntArea, HuntView, SpitView } from "./kgw_camp_types.ts"; // P-WORLDS.KG16 (ADR-0721)
import { createSpit, SPIT_ROD_Y, type KgwSpit } from "./kgw_spit.ts";
import { createSasquatchWorld, type KgwSasquatchWorld } from "./kgw_sasquatch_world.ts"; // P-WORLDS.KG19 (ADR-0734)
import type { RoastSight } from "./kgw_roast.ts"; // P-WORLDS.KG18 (ADR-0733)
import { createHuntGfx, type KgwHuntGfx } from "./kgw_hunt_gfx.ts";
import { isDay, type KgwTimeOfDay } from "./kgw_daylight.ts"; // P-WORLDS.KG17 (ADR-0732)
import { createDaylight, DAY_SKY_GLSL } from "./kgw_daylight_gfx.ts";
import type { WorldFigure, WorldKit } from "./viz_world_api.ts";
import type { MiniActivity } from "./viz_mini_look.ts";

/** P-WORLDS.KG7: the Grove's spots outside the cabin. */
export type KgwOutdoorSpot = "fire" | "fish" | "hunt";
/** P-WORLDS.KG12: the cameras around the harmonica player (faceCam). */
export type KgwHarpCam = "face" | "fire" | "orbit";

/** The flora (bark, leaf cards, grass) a cabin style grows: the island's tropical green is Florida's. */
const floraStyle = (s: KgwCabinStyle): "florida" | "ozarks" => (s === "ozarks" ? "ozarks" : "florida");

/** The surface a borrowed figure needs here: a world figure or the built-in anime one (same shape). */
export type KgwFigure = Pick<WorldFigure, "group" | "setActivity" | "setIntensity" | "setState" | "update" | "dispose"> & {
  react(kind: "stare" | "outburst", camera: THREE.Camera): void;
};

/** Builds an item's 3D model (a built-in prop or a world throwable), feet at y 0, about 0.45 across. */
export interface KgwItemSource { build(item: string): KgwPart | null }

export type KgwMode = "grove" | "cabin";

export interface KgwSceneEvents {
  /** The first whole frame drew (the view swaps the loading state out then). */
  onFirstFrame(): void;
  /** A leaf was clicked (null: empty space in the grove). */
  onLeaf(id: string | null): void;
  /** A revealed treasure was clicked. */
  onEgg(eggId: string): void;
  onChest(): void;
  /** A placed item in the cabin was clicked. */
  onItem(uid: string): void;
  /** A placement landed (the view saves it). */
  onPlaced(uid: string, at: KgwPlace): void;
  /** The cursor is over a leaf (its id and screen point) or nothing. */
  onHover(id: string | null, x: number, y: number): void;
  /** A station in the cabin or its workshop wing was clicked (Cabin mode; before the floor walk). */
  onStation(id: KgwStationId): void;
  /** The avatar came to a station's stand spot or left it (fires only on a change). */
  onNear(id: KgwStationId | null): void;
  /** P-WORLDS.KG7 (ADR-0713): the fire pit or the dock was clicked in the Grove. */
  onOutdoor(spot: KgwOutdoorSpot): void;
  /** P-WORLDS.KG11 (ADR-0716): a tree's trunk was clicked in the Grove (no leaf, treasure or outdoor spot in front). */
  onTree?(tree: number): void;
  /** P-WORLDS.KG11: the climb arrived somewhere ("fork", "top", "leaf", "ground", "arrive"); `at` is the node id. */
  onClimb?(ev: ClimbEvent, at: string | null): void;
  /** P-WORLDS.KG15 (ADR-0720): a click walks the avatar away from the fire, the dock or a climb: the owner ends that
   *  activity (its cards and panels) now; the avatar stands up where it is. */
  onStand?(): void;
  /** P-WORLDS.KG15: the avatar walked through the cabin's doorway and changed the mode by itself (in or out). */
  onMode?(mode: KgwMode): void;
  /** The context was lost: the view shows its error state. */
  onLost(): void;
}

export interface KgwSceneHandle {
  setWorld(forest: KgwForest, eggs: readonly KgwEgg[]): void;
  /** Options, finds and placements (the scene diffs what changed). */
  setSave(save: KgwSave): void;
  setAvatar(fig: KgwFigure | null): void;
  setMode(mode: KgwMode): void;
  mode(): KgwMode;
  /** Fly to a leaf and reveal its treasure (null: back to the grove view). */
  focusLeaf(id: string | null): void;
  /** The treasure flies home to the cabin; then `done`. */
  collectEgg(eggId: string, done: () => void): void;
  /** Carry an item to a spot in the cabin (switches to the Cabin mode). */
  beginPlace(uid: string, item: string): void;
  cancelPlace(): void;
  placing(): string | null;
  /** Turn the item being placed. */
  turnPlace(dir: 1 | -1): void;
  /** The avatar's walk keys (forward, right in camera space, -1..1) in either mode; `run` while Shift is held. */
  setWalk(fx: number, fz: number, run?: boolean): void;
  /** P-WORLDS.KG15: what a click on open ground in the Grove does: the avatar walks to (x, z) by routeRoam (standing up
   *  first from a seat, the dock or a tree). False when not in the Grove or nothing there can be reached. */
  roamTo(x: number, z: number): boolean;
  /** P-WORLDS.KG15: the avatar walks to a tree's foot, then onTree starts the climb (straight away when it cannot walk
   *  there, as before). */
  walkToTree(tree: number): void;
  setChestOpen(open: boolean): void;
  /** The avatar walks (around the furniture, through the wing's doorway) to a station's stand spot and turns to it. */
  walkTo(id: KgwStationId): void;
  ringBell(): void;
  /** The station the avatar stands at, or null. */
  near(): KgwStationId | null;
  /** A short camera move that frames a station (Cabin mode); null goes back to the cabin view. */
  focusStation(id: KgwStationId | null): void;
  /** A small PNG of an item (cached), or null when it cannot be drawn. */
  thumbnail(item: string): string | null;
  /** Demo only (?kgwDemo=1): put the camera at `pos` looking at `target`, for scripted stills. */
  shot(pos: Vec3, target: Vec3): void;
  /** P-WORLDS.KG4 (ADR-0710): new leaves (node ids just committed) grow in with a spark burst while the camera flies out
   *  to frame them in the grove. Ids not drawn are skipped. */
  celebrate(ids: readonly string[]): void;
  /** P-WORLDS.KG5 (ADR-0711): the pictures a frame shows (asset URLs); the digital frame cycles them every `intervalSec`
   *  with a short fade. An empty list puts the blank canvas back. */
  setFrame(id: KgwStationId, urls: readonly string[], intervalSec: number): void;
  /** P-WORLDS.KG5: a station's focal point in CSS px from the canvas's top-left, or null when it is not in the Cabin's
   *  view or something opaque hides it (that check re-runs at most every 250 ms; cheap enough to call per frame). */
  stationPoint(id: KgwStationId): { x: number; y: number } | null;
  /** P-WORLDS.KG5: the cabin's frames, each with the aspect and pixel size a picture for it is made at. */
  frameSlots(): { id: KgwStationId; aspect: number; px: { w: number; h: number } }[];
  /** P-WORLDS.KG8 (ADR-0714): draw lighter while the machine is busy (kgw_load.ts): 1 drops bloom, caps 30 fps and a
   *  pixel ratio of 1; 2 also renders at 0.75 and caps 20 fps. 0 puts the tier's own settings back. */
  setLoad(level: KgwLoadLevel): void;
  /** P-WORLDS.KG7 (ADR-0713): the avatar goes outside (the Grove) to a spot, facing `yaw`, doing `act` (meditate reads
   *  as sitting by the fire), the camera flying to frame it when `camera` is given; null stands it up where it is
   *  (KG15: clear of the bench or the trunk, never back to the porch). */
  goOut(at: { pos: Vec3; yaw: number; act: MiniActivity; camera?: { from: Vec3; to: Vec3 } } | null): void;
  /** P-WORLDS.KG7: where the avatar goes for a spot: the fire pit's lake-side seat facing the flames, or the end of
   *  the dock facing the water; with a camera that frames it from behind. */
  spot(which: KgwOutdoorSpot): { pos: Vec3; yaw: number; camera: { from: Vec3; to: Vec3 } };
  /** P-WORLDS.KG7: light the fire pit or put it out. */
  fire(on: boolean): void;
  fireLit(): boolean;
  /** P-WORLDS.KG7: the fishing graphics (line, bobber, ripples, predators) and the rod in the avatar's hands. */
  fishGfx(): KgwFishingGfx;
  setRod(on: boolean): void;
  /** P-WORLDS.KG10 (ADR-0715): the rods standing in the cabin's rack (the starter first), up to RACK_MAX in the slots;
   *  redrawn only when the list changes, and again on a cabin rebuild. */
  setRack(rods: RodBuild[]): void;
  /** P-WORLDS.KG10: the rod's look and the lure at the line end while fishing (forwards to the fishing graphics). */
  setTackle(rod: RodBuild | null, lure: LureBuild | null): void;
  /** P-WORLDS.KG11 (ADR-0716): climb a tree of the Grove: the avatar stands at its base, the camera follows from behind
   *  and above; the scene steps the climb every frame (kgw_climb.climbStep) and reports arrivals by onClimb. */
  climbStart(tree: number): void;
  /** Up and down are held levels, left and right one-shot edges (each used by the next frame's step only). */
  climbInput(i: ClimbInput): void;
  /** Down from the tree: the avatar stands at the tree's foot (KG15) and the camera comes to it. */
  climbStop(): void;
  climbing(): ClimbState | null;
  /** The tackle caches already found (by leaf id): their props are not shown. */
  setCaches(found: ReadonlySet<string>): void;
  /** The climb-sense perk: the climbed tree's treasures and caches sparkle. */
  climbSense(on: boolean): void;
  /** P-WORLDS.KG12 (ADR-0717): the avatar holds the harmonica at its mouth while seated by the fire (ignored elsewhere;
   *  hidden again when it leaves the fire, on goOut(null), a mode change or destroy). */
  harmonica(on: boolean): void;
  /** The harmonica slides so the played hole is at the mouth, with a breath pulse (a slight lean in on a blow and back
   *  on a draw, a tiny bob, the figure's intensity) scaled by `breath01` (default 1); null rests. */
  harpNote(n: HarpNote | null, breath01?: number): void;
  /** "face": a close-up of the face and the harmonica from in front, slightly below eye level; "fire": back to the
   *  fire seat's view; "orbit": a slow wide sweep around the fire (6 m out, 2.5 m up). Only while seated by the fire. */
  faceCam(mode: KgwHarpCam): void;
  /** P-WORLDS.KG16 (ADR-0721): the spit over the fire pit draws this (the food, its turn and browning, the sizzle);
   *  null takes the food off and leaves the empty spit standing. */
  spit(v: SpitView | null): void;
  /** While seated by the fire: frame the spit over the flames (true), or back to the fire seat's view. */
  cookCam(on: boolean): void;
  /** P-WORLDS.KG18 (ADR-0733): the point over the spit's food on the stage and how far the avatar and the camera are
   *  from the fire pit (Infinity in the Cabin); one object, reused every call. */
  roastSight(): RoastSight;
  /** P-WORLDS.KG18: walk to an outdoor spot as a click on it does (then onOutdoor), standing up first. */
  walkToSpot(spot: KgwOutdoorSpot): void;
  /** The cooked food comes off the spit into the avatar's hands at its mouth and is eaten, bite by bite, over the
   *  seconds returned (0 when there is nothing on the spit or it is not seated by the fire). */
  eat(): number;
  /** The woods behind the house where the animals live. */
  huntArea(): HuntArea;
  /** Hunting on: the bow in the avatar's hands, the animals and arrows drawn, the left mouse button left to the hunt
   *  HUD (the right still turns the camera); off puts it all away. */
  hunt(on: boolean): void;
  /** The shot through a point on the stage (client px): from the bow toward what is under the pointer (the ground, or
   *  60 m out along the view); the hunter turns to it. Null when not hunting. */
  huntAim(clientX: number, clientY: number): { origin: Vec3; dir: Vec3 } | null;
  /** The hunt's animals, arrows, path and target ring this frame, and the bow's draw. */
  huntView(v: HuntView | null): void;
  /** Where the avatar is (the hunt's alert distance) and whether it is walking. */
  hunter(): { x: number; z: number; moving: boolean };
  /** A world point on the stage (client px), `on` when in front of the camera and on the canvas. */
  project3(p: readonly [number, number, number]): { x: number; y: number; on: boolean };
  /** P-WORLDS.KG16 (ADR-0721): the leaves to name now (Show labels), in the Grove only: in front of the camera and on
   *  the canvas, within LABEL_FAR, each tree's crown root first then by connections and nearness, never overlapping
   *  (estimated text boxes), at most LABEL_MAX. Client px; the array and its entries are reused every call. */
  leafLabels(): readonly KgwLeafLabel[];
  /** Read-only, for the demo probe: screen points of leaves, eggs, the chest, the avatar, placed items. */
  probe(): KgwProbe;
  resize(): void;
  /** P-WORLDS.KG17 (ADR-0732): the save's time of day and whether the world shows the day now (kgw_daylight.timeLook
   *  gives the light and glow values a module draws with). */
  timeOfDay(): KgwTimeOfDay;
  /** Called on every change of the choice or of day and night (not at once); returns the unsubscribe. */
  onTimeOfDay(f: (t: KgwTimeOfDay) => void): () => void;
  /** P-WORLDS.KG19 (ADR-0734): the Sasquatch of the Grove (the view connects its save and hears its events). */
  sasquatch(): KgwSasquatchWorld;
  destroy(): void;
}

/** P-WORLDS.KG16: a leaf's name on screen (client px at the leaf; the label sits just above it). `root`: its tree's
 *  crown root (the topic); `alpha` fades with distance. */
export interface KgwLeafLabel { id: string; name: string; x: number; y: number; root: boolean; alpha: number }
/** At most this many names at once, and none for leaves farther than LABEL_FAR (m) from the camera. */
export const LABEL_MAX = 60, LABEL_FAR = 48;
/** A tree's topic (its crown root) is named out to here (m): every tree from anywhere in the world. */
const LABEL_FAR_ROOT = 140;
/** A longer name is cut to this many characters with an ellipsis. */
const LABEL_CHARS = 30;

/** A cabin floor point on screen; `clear` when a click there walks the avatar to it. */
export interface KgwFloorPoint { x: number; y: number; on: boolean; clear: boolean }

export interface KgwProbe {
  mode: KgwMode;
  frames: number;
  /** The leaf under the cursor. */
  hovered: string | null;
  /** The reviewed leaf. */
  selected: string | null;
  leaves: { id: string; x: number; y: number; on: boolean }[];
  eggs: { id: string; revealed: boolean; x: number; y: number; on: boolean }[];
  chest: { x: number; y: number; on: boolean } | null;
  /** The stations' screen points (their focal points: a table's top, a frame's middle, the bell). `clear`: a click there
   *  picks the station. `approach`: the floor 1.2 m back from its stand spot, where a wall station is in view; `stand`:
   *  the stand spot itself. A floor point's `clear`: a click there walks to it. */
  stations: { id: KgwStationId; x: number; y: number; on: boolean; clear: boolean; approach: KgwFloorPoint; stand: KgwFloorPoint }[];
  /** The floor just inside the workshop wing's doorway (a walk there brings the wing into view). */
  wingDoor: KgwFloorPoint;
  /** The station the avatar stands at. */
  near: KgwStationId | null;
  /** P-WORLDS.KG10: the rods setRack() was given (up to RACK_MAX) and the rod meshes standing in the rack now (attached
   *  to the cabin's rack and visible up the whole parent chain). */
  rack: { rods: number; meshes: number };
  /** P-WORLDS.KG3: how many times the wall bell was rung. */
  bell: number;
  /** P-WORLDS.KG7: the avatar outside (where, doing what) or null, and the fire pit's state. */
  outdoor: { x: number; y: number; z: number; act: MiniActivity } | null;
  fire: { lit: boolean; heat: number; crackle: boolean };
  /** P-WORLDS.KG6: the scene was built as the island (sea, pier, palms) rather than the lake. */
  island: boolean;
  /** The fire pit's and the dock's end's screen points (Grove clicks there go outside). */
  spots: { fire: { x: number; y: number; on: boolean }; fish: { x: number; y: number; on: boolean }; hunt: { x: number; y: number; on: boolean } };
  /** P-WORLDS.KG16: the spit, eating (0..1 through it, null when not eating) and the hunt (the bow held by both hands). */
  camp: {
    spit: ReturnType<KgwSpit["probe"]> | null;
    eating: number | null;
    hunt: { on: boolean; bow: boolean; draw: number; held: boolean; arms: boolean; gap: number; gfx: ReturnType<KgwHuntGfx["probe"]> | null };
  };
  /** P-WORLDS.KG4: leaves growing in after a crafting commit now, and every leaf celebrate() was given so far. */
  sprout: { growing: number; total: number };
  /** P-WORLDS.KG5: each frame's pictures as the scene shows them (the picture on screen now for the digital frame). */
  frameArt: { id: KgwStationId; pictures: number; showing: number; loaded: boolean }[];
  /** A clear spot on the cabin floor (no furniture, no placed item), on screen. */
  floorSpot: KgwFloorPoint | null;
  /** KG15: `y` the figure's height now (bob included), `groundY` the ground under it before the bob (the cabin's floor
   *  inside), `speed` the gait's smoothed ground speed, `run` its walk-to-run blend 0..1, `activity` the activity last
   *  set on the figure; `gait.slip` the planted foot's mean horizontal speed over the last second of walking divided by
   *  the walking speed (0: planted). */
  avatar: {
    x: number; y: number; z: number; yaw: number; moving: boolean; speed: number; run: number; mode: KgwMode; groundY: number;
    activity: MiniActivity; gait: { kind: GaitRig["kind"]; phase: number; weight: number; slip: number; bob: number };
  } | null;
  /** P-WORLDS.KG15: Grove points a demo walks to (roamTo): the porch just outside the doorway (a walk there, heading
   *  in, enters the cabin), where the walk to the fire ends, and the dock's end. */
  roam: { door: { x: number; z: number }; fire: { x: number; z: number }; dockEnd: { x: number; z: number } };
  /** P-WORLDS.KG15: the camera: following the avatar (kgw_follow_cam), the distance the user zoomed to and the one
   *  shown (shorter while a wall or trunk is in the way), its position and the view's middle. */
  cam: { follow: boolean; dist: number; shown: number; pos: [number, number, number]; target: [number, number, number] };
  /** P-WORLDS.KG11: the climb in progress: the segment, how far along it, the height above the ground, where up goes
   *  next and the chosen one. */
  climb: { tree: number; from: string; to: string; t: number; height: number; choices: string[]; choice: number } | null;
  /** P-WORLDS.KG12: the harmonica held, the camera around it (null: none of them), the hole played last (null: a
   *  rest or nothing yet) and whether a camera flight is still under way (a still taken then is mid-move). KG13:
   *  `hands` "held" when both arms reached the harmonica this frame at full grip, and `handGap` the larger of the two
   *  hand joints' distances to their targets in meters (-1 while no arm reaches for it). */
  harmonica: { on: boolean; cam: KgwHarpCam | null; hole: number | null; flying: boolean; hands: "held" | "none"; handGap: number };
  placed: { uid: string; x: number; y: number; z: number }[];
  quality: { tier: PerfTier; reflector: boolean; bloom: boolean; pixelRatio: number };
}

const WATER_Y = -0.06;
const TAU = Math.PI * 2;
const SKY_R = 420;
const FLOW_SPEED: Record<KgwFlow, number> = { gentle: 0.9, lively: 2.2, still: 0 };
const UP = new THREE.Vector3(0, 1, 0);
/** An ellipse (world x/z) around the house: the cabin and its chimney, the workshop wing out to its eaves, the porch
 *  and steps; it covers their corners with a margin for a root's sway. */
const HOUSE = { cx: (CABIN_WING_X + 0.35 - 3.9) / 2, cz: 1.05, rx: 9.4, rz: 6.8 };
/** P-WORLDS.KG7 (ADR-0713): the fire pit in the front yard, left of the path to the dock, clear of the house and trees. */
const FIRE_AT = new THREE.Vector3(-5.6, 0, 8.4);
const FIRE_CLEAR = 2.8;
/** P-WORLDS.KG15 (ADR-0720): the porch as kgw_cabin builds it, in the Grove: the deck from the front wall's outer face
 *  (z 2.7) out to z 4.5 across |x| <= 3.5 at the floor's height; railings (screens, split rails) on z 4.42 and on
 *  x +-3.42, open for the steps between the posts at x +-1.0; three steps 1.6 wide down to the ground at z 5.2. */
const PORCH = { hx: 3.5, z0: 2.7, z1: 4.5, stepZ: 5.2, stepHX: 0.8, railZ: 4.42, endX: 3.42, gateX: 1.0 };
/** The house's footprint behind the porch: out to x -3.58 and z -2.78 (the outer walls at 3.5 and 2.7, the Ozarks
 *  stone footing a little beyond); the workshop wing runs on to CABIN_WING_X. */
const HX_FOOT = 3.58, HZ_FOOT = 2.78;
/** The front doorway (1.0 wide at x 0): a body this far either side of its middle passes. */
const DOOR_HX = 0.4;
/** Heading in on the porch, in the doorway and this close to the front wall: through the door. */
const DOOR_Z = PORCH.z0 + BODY_R + 0.1;
/** P-WORLDS.KG16 (ADR-0721): a clicked walk is at a walk for its last ROUTE_WALK_M and runs fully from
 *  ROUTE_WALK_M + ROUTE_EASE_M (3 m) of route left. */
const ROUTE_WALK_M = 1.2, ROUTE_EASE_M = 1.8;
/** P-WORLDS.KG16: the hunting stand behind the cabin; the woods the animals keep to (a disk behind it, only past
 *  HUNT_BACK_Z); the seconds eating takes and its bites. */
const HUNT_AT = { x: 2.2, z: -6.2 };
const HUNT_AREA = { cx: 0, cz: -18, r: 13 };
const HUNT_BACK_Z = -5.5;
/** While hunting the camera starts this close behind the hunter (m). */
const HUNT_CAM_D = 3.6;
export const EAT_S = 3.6;
const EAT_BITES = 4;
/** The Grove's land: the grass disk buildGrass fills (the lake cut out by roamLand). */
const GROVE = { cz: LAKE.cz * 0.4, r: 42 };
/** The banyan trunk's fused strands stand on a ring this wide at the ground (buildGrove). */
const trunkRing = (size: number): number => 0.55 + Math.min(1.4, Math.sqrt(size) * 0.16);
/** < 1 inside HOUSE, 1 on its edge. */
function houseQ(x: number, z: number): number {
  return Math.hypot((x - HOUSE.cx) / HOUSE.rx, (z - HOUSE.cz) / HOUSE.rz);
}

interface TierOpts { pixelRatio: number; antialias: boolean; bloom: boolean; reflector: number; tubular: number; radial: number; fireflies: number; foliage: number; fps: number; extras: boolean }

function tierOpts(tier: PerfTier): TierOpts {
  switch (tier) {
    case "minimal": return { pixelRatio: 1, antialias: false, bloom: false, reflector: 0, tubular: 6, radial: 4, fireflies: 80, foliage: 1, fps: 30, extras: false };
    case "reduced": return { pixelRatio: 1, antialias: false, bloom: true, reflector: 0.35, tubular: 8, radial: 6, fireflies: 180, foliage: 2, fps: 45, extras: false };
    case "full": return { pixelRatio: 1.5, antialias: true, bloom: true, reflector: 0.5, tubular: 14, radial: 8, fireflies: 380, foliage: 3, fps: 60, extras: true };
    default: return { pixelRatio: 2, antialias: true, bloom: true, reflector: 0.75, tubular: 18, radial: 10, fireflies: 650, foliage: 4, fps: 60, extras: true };
  }
}

// ------------------------------------------------------------------------------------------------ geometry helpers

/** A tube along `curve` whose radius runs from r0 to r1 (three's TubeGeometry has one radius). uv.x runs 0..1 along.
 *  `bark`: uv in metres instead (x along, y around the circumference), so the bark keeps one scale on every limb, and
 *  aRoot (1 at the ground, 0 from 3 m up) for the damp, mossy base. */
function taperTube(curve: THREE.Curve<THREE.Vector3>, tubular: number, radial: number, r0: number, r1: number, bark = false): THREE.BufferGeometry {
  const frames = curve.computeFrenetFrames(tubular, false);
  const pos: number[] = [], nor: number[] = [], uv: number[] = [], idx: number[] = [], root: number[] = [];
  const p = new THREE.Vector3(), n = new THREE.Vector3();
  const len = bark ? curve.getLength() : 1;
  for (let i = 0; i <= tubular; i++) {
    const u = i / tubular;
    curve.getPointAt(u, p);
    const r = r0 + (r1 - r0) * u;
    const N = frames.normals[i]!, B = frames.binormals[i]!;
    for (let j = 0; j <= radial; j++) {
      const a = (j / radial) * TAU;
      const s = Math.sin(a), c = -Math.cos(a);
      n.set(c * N.x + s * B.x, c * N.y + s * B.y, c * N.z + s * B.z).normalize();
      pos.push(p.x + r * n.x, p.y + r * n.y, p.z + r * n.z);
      nor.push(n.x, n.y, n.z);
      uv.push(u * len, bark ? (j / radial) * TAU * Math.max(r, 0.05) : j / radial);
      if (bark) root.push(Math.min(1, Math.max(0, 1 - (p.y + r * n.y) / 3)));
    }
  }
  for (let i = 0; i < tubular; i++) for (let j = 0; j < radial; j++) {
    const a = i * (radial + 1) + j, b = (i + 1) * (radial + 1) + j;
    idx.push(a, b, a + 1, b, b + 1, a + 1);
  }
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.Float32BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.Float32BufferAttribute(nor, 3));
  g.setAttribute("uv", new THREE.Float32BufferAttribute(uv, 2));
  if (bark) g.setAttribute("aRoot", new THREE.Float32BufferAttribute(root, 1));
  g.setIndex(idx);
  return g;
}

/** The same tube with a vein's attributes: aLen (its length, so packets keep one speed) and aSeed (its phase). */
function veinTube(curve: THREE.Curve<THREE.Vector3>, tubular: number, radial: number, r0: number, r1: number, seed: number): THREE.BufferGeometry {
  const g = taperTube(curve, tubular, radial, r0, r1);
  const n = g.getAttribute("position").count;
  const len = curve.getLength();
  g.setAttribute("aLen", new THREE.Float32BufferAttribute(new Float32Array(n).fill(len), 1));
  g.setAttribute("aSeed", new THREE.Float32BufferAttribute(new Float32Array(n).fill(seed), 1));
  return g;
}

const v3 = (p: Vec3): THREE.Vector3 => new THREE.Vector3(p[0], p[1], p[2]);

/** A limb from `a` to `b` that arches a little above the straight line (more for long limbs). */
function limbCurve(a: THREE.Vector3, b: THREE.Vector3, arch: number): THREE.CatmullRomCurve3 {
  const m = a.clone().lerp(b, 0.5);
  m.y += a.distanceTo(b) * arch;
  const q = a.clone().lerp(b, 0.22);
  q.y += a.distanceTo(b) * arch * 0.7;
  return new THREE.CatmullRomCurve3([a, q, m, b], false, "centripetal");
}

// ------------------------------------------------------------------------------------------------ shaders

const FOG_DENSITY = 0.0105;
const FOG_COLOR = "#0b1630";

/** Light packets drifting along a vein; additive, faded by distance like the fog. */
const VEIN_VS = /* glsl */`
attribute float aLen; attribute float aSeed;
varying float vD; varying float vSeed; varying float vRim; varying float vDepth;
void main() {
  vD = uv.x * aLen; vSeed = aSeed;
  vec4 mv = modelViewMatrix * vec4(position, 1.0);
  vec3 n = normalize(normalMatrix * normal);
  vRim = 1.0 - abs(dot(n, normalize(-mv.xyz)));
  vDepth = -mv.z;
  gl_Position = projectionMatrix * mv;
}`;
const VEIN_FS = /* glsl */`
uniform vec3 color; uniform float time; uniform float speed; uniform float base; uniform float strength; uniform float fogDensity; uniform float glow;
varying float vD; varying float vSeed; varying float vRim; varying float vDepth;
void main() {
  float s = fract((vD - time * speed) / 3.2 + vSeed);
  float packet = smoothstep(0.0, 0.1, s) * (1.0 - smoothstep(0.1, 0.42, s));
  float a = base * (0.3 + 0.7 * vRim) + packet * strength * (0.55 + 0.45 * vRim);
  float fogF = exp(-fogDensity * fogDensity * vDepth * vDepth);
  gl_FragColor = vec4(color * a * fogF * glow, 1.0);
}`;

const LEAF_VS = /* glsl */`
attribute float aPhase; attribute vec3 aColor; attribute float aState;
uniform float time; uniform float sway;
varying vec3 vColor; varying float vState; varying vec2 vUv; varying float vDepth; varying float vPulse;
void main() {
  vec3 p = position;
  float t = time * 0.9 + aPhase;
  p.z += sin(t + p.y * 2.0) * 0.05 * sway * p.y;
  p.x += cos(t * 0.7) * 0.03 * sway * p.y;
  vec4 mv = modelViewMatrix * instanceMatrix * vec4(p, 1.0);
  vColor = aColor; vState = aState; vUv = uv; vDepth = -mv.z;
  vPulse = 0.5 + 0.5 * sin(time * 1.3 + aPhase * 3.0);
  gl_Position = projectionMatrix * mv;
}`;
const LEAF_FS = /* glsl */`
uniform float fogDensity; uniform vec3 fogColor; uniform float glow;
varying vec3 vColor; varying float vState; varying vec2 vUv; varying float vDepth; varying float vPulse;
void main() {
  float rib = 1.0 - smoothstep(0.0, 0.07, abs(vUv.x - 0.5));
  float edge = smoothstep(0.0, 0.35, min(vUv.x, 1.0 - vUv.x) * 2.0);
  float lift = vState > 1.5 ? 1.55 : vState > 0.5 ? 1.3 : vState < -0.5 ? 0.25 : 1.0;
  vec3 c = vColor * (0.7 + 0.5 * edge + 1.1 * rib) * (0.85 + 0.25 * vPulse) * lift * glow;
  float fogF = exp(-fogDensity * fogDensity * vDepth * vDepth);
  gl_FragColor = vec4(mix(fogColor, c, fogF), 1.0);
}`;

/** Soft round glows (leaf halos, fireflies, treasure twinkles). aSize in world units; additive. */
const GLOW_VS = /* glsl */`
attribute float aSize; attribute vec3 aColor; attribute float aPhase;
uniform float time; uniform float scale; uniform float blink; uniform float drift;
varying vec3 vColor; varying float vA;
void main() {
  vec3 p = position;
  float t = time + aPhase * 6.2831;
  p += drift * vec3(sin(t * 0.37) * 0.6, sin(t * 0.53) * 0.35, cos(t * 0.41) * 0.6);
  vec4 mv = modelViewMatrix * vec4(p, 1.0);
  float on = mix(1.0, pow(max(0.0, sin(t * 0.9)), 6.0), blink);
  vA = on * exp(-0.0001 * mv.z * mv.z);
  vColor = aColor;
  gl_PointSize = aSize * scale / max(0.5, -mv.z);
  gl_Position = projectionMatrix * mv;
}`;
const GLOW_FS = /* glsl */`
uniform float star;
#ifdef KGW_GAIN
uniform float gain; // P-WORLDS.KG17: the leaf halos dim by day
#endif
varying vec3 vColor; varying float vA;
void main() {
  vec2 q = gl_PointCoord - 0.5;
  float r = length(q) * 2.0;
  float a = pow(max(0.0, 1.0 - r), 2.2);
  float spike = star * (max(0.0, 1.0 - abs(q.x) * 18.0) + max(0.0, 1.0 - abs(q.y) * 18.0)) * max(0.0, 1.0 - r);
  float k = (a + spike) * vA;
#ifdef KGW_GAIN
  k *= gain;
#endif
  if (k < 0.004) discard;
  gl_FragColor = vec4(vColor * k, 1.0);
}`;

const SKY_VS = /* glsl */`
varying vec3 vDir;
void main() { vDir = normalize(position); gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`;
/** The night: a deep gradient with a moonlit horizon band and low mist, two layers of round twinkling stars with a
 *  color per star, a faint Milky Way, and the moon: a disc with dark maria, a tight glow and a soft corona ring. */
const SKY_FS = /* glsl */`
uniform vec3 moonDir;
uniform float time;
uniform float stars;
uniform float day; // P-WORLDS.KG17 (ADR-0732): 1 draws the day sky (moonDir is then the sun's direction)
uniform vec3 dayZenith;
uniform vec3 dayHorizon;
varying vec3 vDir;
${NOISE_GLSL}
${NOISE3_GLSL}
${DAY_SKY_GLSL}
float hash3(vec3 p) { p = fract(p * 0.3183099 + 0.1); p *= 17.0; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
// one star per lit cell, a gaussian dot off the cell's center (so the lattice never shows), twinkling
vec3 starLayer(vec3 d, float scale, float density, float seed) {
  vec3 g = d * scale + seed;
  vec3 cell = floor(g);
  float s = hash3(cell);
  if (s < density) return vec3(0.0);
  vec3 off = vec3(hash3(cell + 1.3), hash3(cell + 2.7), hash3(cell + 4.1)) * 0.6 + 0.2;
  vec3 q = fract(g) - off;
  float r2 = dot(q, q);
  float b = exp(-r2 * 90.0) * (0.35 + 0.65 * hash3(cell + 9.2));
  float tw = 0.75 + 0.25 * sin(time * (1.3 + 2.0 * hash3(cell + 5.5)) + s * 40.0);
  float temp = hash3(cell + 3.3);
  vec3 tint = temp < 0.2 ? vec3(1.0, 0.82, 0.68) : temp < 0.55 ? vec3(1.0, 0.97, 0.92) : vec3(0.78, 0.86, 1.0);
  return tint * b * tw;
}
void main() {
  vec3 d = normalize(vDir);
  if (day > 0.5) { gl_FragColor = vec4(kgwDaySky(d, normalize(moonDir), time, stars, dayZenith, dayHorizon), 1.0); return; }
  float h = clamp(d.y, -1.0, 1.0);
  vec3 zenith = vec3(0.003, 0.006, 0.02), mid = vec3(0.012, 0.022, 0.055), horizon = vec3(0.045, 0.066, 0.12), below = vec3(0.012, 0.02, 0.04);
  vec3 c = h > 0.0 ? mix(mix(horizon, mid, smoothstep(0.0, 0.18, h)), zenith, smoothstep(0.12, 0.85, h)) : mix(horizon, below, min(1.0, -h * 4.0));
  vec3 md = normalize(moonDir);
  float m = dot(d, md);
  // the moonlit side of the sky is a touch lighter all the way down to the horizon
  c += vec3(0.02, 0.03, 0.055) * pow(max(0.0, m), 3.0) * (1.0 - smoothstep(0.0, 0.7, h));
  // Milky Way: a soft band of dust and haze across a tilted great circle
  vec3 axis = normalize(vec3(0.35, 0.55, 0.76));
  float band = exp(-pow(dot(d, axis) * 3.2, 2.0));
  float dust = kgwSnoise3(d * 3.0) * 0.5 + 0.5;
  float lanes = smoothstep(0.35, 0.75, kgwSnoise3(d * 7.0 + 3.0) * 0.5 + 0.5);
  float sky = smoothstep(0.02, 0.3, h);
  c += vec3(0.05, 0.055, 0.075) * band * dust * (1.0 - 0.6 * lanes) * sky * stars;
  // stars: fine and sparse bright ones, thinning toward the hazy horizon
  vec3 st = starLayer(d, 260.0, 0.985, 0.0) * 1.1 + starLayer(d, 120.0, 0.994, 11.0) * 2.4 + starLayer(d, 520.0, 0.975 - band * 0.03, 23.0) * 0.6;
  c += st * sky * stars * (1.0 - smoothstep(0.9985, 0.9995, m));
  // the moon: a lit disc with maria and a soft limb, a tight glow and a faint corona ring
  float disc = smoothstep(0.99955, 0.99968, m);
  vec3 side = normalize(cross(md, vec3(0.0, 1.0, 0.0)));
  vec3 up = cross(side, md);
  vec2 mp = vec2(dot(d, side), dot(d, up)) * 40.0;
  float maria = smoothstep(0.45, 0.75, kgwFbm(mp * 3.0 + 4.0, 4));
  float limb = 1.0 - pow(1.0 - clamp((m - 0.99955) / 0.00013, 0.0, 1.0), 2.0);
  c += vec3(0.95, 0.96, 1.0) * disc * (1.25 - 0.55 * maria) * (0.7 + 0.3 * limb) * 1.05;
  float ang = acos(clamp(m, -1.0, 1.0));
  c += vec3(0.3, 0.38, 0.6) * exp(-ang * 70.0) * 0.22;
  c += vec3(0.12, 0.15, 0.24) * exp(-ang * 10.0) * 0.16;
  float ring = exp(-pow((ang - 0.085) * 60.0, 2.0));
  c += vec3(0.07, 0.08, 0.11) * ring * 0.6;
  // low mist sitting on the horizon
  c = mix(c, vec3(0.05, 0.07, 0.11), (1.0 - smoothstep(-0.02, 0.08, h)) * 0.6);
  gl_FragColor = vec4(c, 1.0);
}`;

// ------------------------------------------------------------------------------------------------ the forest floor

const MAX_CROWNS = 9;

/** The ground: MeshStandardMaterial with a procedural albedo, bump and roughness in world x/z. Moss and grass in the
 *  open, leaf litter and dark roots under each crown (setTrees), a wet, glossy mud bank at the lake's edge, a trodden
 *  path from the porch steps to the dock, and trampled earth around the cabin. */
function groundMaterial(tier: PerfTier): { material: THREE.MeshStandardMaterial; setTrees(trees: readonly { base: Vec3; crown: number }[]): void } {
  const oct = tier === "minimal" ? 2 : tier === "reduced" ? 3 : 5;
  const crowns = { value: Array.from({ length: MAX_CROWNS }, () => new THREE.Vector4(0, 0, 0, 0)) };
  const material = new THREE.MeshStandardMaterial({ color: "#ffffff", roughness: 0.95, metalness: 0 });
  material.onBeforeCompile = (shader) => {
    shader.uniforms.kgwCrowns = crowns;
    shader.uniforms.kgwLake = { value: new THREE.Vector4(LAKE.cx, LAKE.cz, LAKE.rx, LAKE.rz) };
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vKgwWorld;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwWorld = (modelMatrix * vec4(transformed, 1.0)).xyz;");
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>
varying vec3 vKgwWorld;
uniform vec4 kgwCrowns[${MAX_CROWNS}];
uniform vec4 kgwLake;
${NOISE_GLSL}
${BUMP_GLSL}
float kgwFloor(vec2 p, out vec3 albedo, out float rough) {
  float lod = clamp(1.0 - length(fwidth(p)) * 2.0, 0.0, 1.0);
  float big = kgwFbm(p * 0.045, 3);
  float mid = kgwFbm(p * 0.35 + 3.0, ${oct});
  float fine = kgwNoise(p * 4.0) * lod;
  // under the crowns: shade, litter and the roots' hummocks
  float canopy = 0.0;
  for (int i = 0; i < ${MAX_CROWNS}; i++) {
    vec4 t = kgwCrowns[i];
    if (t.w < 0.5) continue;
    float d = length(p - t.xy) / max(t.z, 1.0);
    canopy = max(canopy, 1.0 - smoothstep(0.35, 1.15, d));
  }
  vec2 le = (p - kgwLake.xy) / kgwLake.zw;
  float lakeR = length(le);
  float bank = 1.0 - smoothstep(1.0, 1.1, lakeR);
  float damp = 1.0 - smoothstep(1.0, 1.35, lakeR);
  // the path: porch steps (0, 5.2) to the dock (0, lake front)
  float pz = clamp((p.y - 5.0) / max(kgwLake.y - kgwLake.w - 5.0, 1.0), 0.0, 1.0);
  float px = abs(p.x - sin(p.y * 0.55) * 0.35);
  float path = (1.0 - smoothstep(0.55, 1.1, px + (kgwNoise(p * 2.3) - 0.5) * 0.4)) * step(4.8, p.y) * step(p.y, kgwLake.y - kgwLake.w + 0.4);
  float yard = 1.0 - smoothstep(4.2, 6.5, length(vec2(p.x * 0.75, p.y - 0.5)));
  yard = max(yard, 1.0 - smoothstep(2.6, 4.6, length(vec2((p.x - ${(CABIN_WING_X - 2.3).toFixed(2)}) * 0.9, p.y * 0.85)))); // the workshop wing
  vec3 moss = mix(vec3(0.035, 0.075, 0.025), vec3(0.075, 0.13, 0.035), mid);
  vec3 grass = mix(vec3(0.06, 0.1, 0.025), vec3(0.11, 0.15, 0.04), fine);
  vec3 dirt = mix(vec3(0.1, 0.07, 0.045), vec3(0.15, 0.11, 0.07), mid);
  vec3 litter = mix(vec3(0.13, 0.075, 0.035), vec3(0.2, 0.12, 0.05), kgwNoise(p * 6.0 + 2.0));
  vec3 mud = vec3(0.05, 0.04, 0.03);
  vec3 c = mix(moss, grass, smoothstep(0.45, 0.7, big));
  c = mix(c, dirt, smoothstep(0.6, 0.8, mid) * 0.5);
  // fallen leaves: Worley flecks, dense under the crowns
  vec2 w = kgwWorley(p * 3.1);
  float leaf = (1.0 - smoothstep(0.1, 0.3, w.x)) * step(0.45 - canopy * 0.4, w.y);
  c = mix(c, litter, leaf * (0.25 + 0.6 * canopy) * lod);
  c *= 1.0 - canopy * 0.35;
  c = mix(c, dirt * 1.1, yard * 0.55);
  c = mix(c, dirt * 0.95, path * 0.85);
  c = mix(c, mud, damp * 0.75);
  albedo = c * (0.85 + 0.3 * fine);
  rough = mix(0.97, 0.38, bank) * (1.0 - leaf * 0.05);
  // height: hummocks, root ridges under the crowns, a trodden groove on the path
  return big * 0.6 + mid * 0.35 + fine * 0.08 + canopy * kgwRidged(p * 0.9, 2) * 0.25 - path * 0.15;
}`)
      .replace("#include <map_fragment>", `#include <map_fragment>
vec3 kgwAlb; float kgwRough;
float kgwH = kgwFloor(vKgwWorld.xz, kgwAlb, kgwRough);
diffuseColor.rgb = kgwAlb;`)
      .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
      .replace("#include <normal_fragment_maps>", "#include <normal_fragment_maps>\nnormal = kgwBump(-vViewPosition, normal, kgwH, 0.6);");
  };
  material.customProgramCacheKey = () => `kgw-ground-${oct}`;
  return {
    material,
    setTrees(trees) {
      crowns.value.forEach((v, i) => {
        const t = trees[i];
        if (t) v.set(t.base[0], t.base[2], t.crown, 1); else v.set(0, 0, 0, 0);
      });
    },
  };
}

/** Weathered detail for the props outside the cabin (the dock's planks and posts, the stepping stones, the lily pads):
 *  MeshStandardMaterial with a world-space procedural albedo, bump and roughness. Wood runs its grain along world x
 *  (the dock's boards lie across the walk) and varies per board; stone is lichen-spotted; pads are waxy and veined. */
function detailMaterial(color: string, kind: "wood" | "stone" | "pad", tier: PerfTier): THREE.MeshStandardMaterial {
  const material = new THREE.MeshStandardMaterial({ color, roughness: kind === "pad" ? 0.42 : 0.88, metalness: 0 });
  if (tier === "minimal") return material;
  material.onBeforeCompile = (shader) => {
    shader.vertexShader = shader.vertexShader
      .replace("#include <common>", "#include <common>\nvarying vec3 vKgwWorld;")
      .replace("#include <begin_vertex>", "#include <begin_vertex>\nvKgwWorld = (modelMatrix * instanceMatrixOrIdentity() * vec4(transformed, 1.0)).xyz;")
      .replace("void main() {", `mat4 instanceMatrixOrIdentity() {
#ifdef USE_INSTANCING
  return instanceMatrix;
#else
  return mat4(1.0);
#endif
}
void main() {`);
    const body = kind === "wood" ? `
  float board = floor(p.z / 0.34);
  float grain = kgwNoise(vec2(p.x * 1.4, p.z * 26.0 + board * 7.0)) * 0.6 + kgwNoise(vec2(p.x * 6.0, p.z * 80.0)) * 0.4;
  float rings = sin((p.z * 40.0 + kgwNoise(vec2(p.x * 0.8, board)) * 6.0) * 3.1) * 0.5 + 0.5;
  float seam = smoothstep(0.0, 0.02, abs(fract(p.z / 0.34) - 0.5) - 0.47);
  tint = (0.75 + 0.25 * kgwHash12(vec2(board, 3.0))) * (0.82 + 0.25 * grain) * (0.9 + 0.1 * rings);
  tint *= 1.0 - seam * 0.6;
  rough = 0.82 + 0.1 * grain;
  h = grain * 0.5 + rings * 0.15 - seam;` : kind === "stone" ? `
  vec2 w = kgwWorley(p.xz * 6.0);
  float n = kgwFbm(p.xz * 9.0, 3);
  float lichen = smoothstep(0.55, 0.75, kgwNoise(p.xz * 4.0 + 5.0));
  tint = 0.8 + 0.3 * n;
  tint = mix(tint, 1.35, lichen * 0.35);
  rough = 0.9;
  h = n * 0.6 - w.x * 0.2;` : `
  vec2 q = p.xz * 3.0;
  float veins = abs(sin(atan(fract(q.y) - 0.5, fract(q.x) - 0.5) * 9.0));
  tint = 0.85 + 0.2 * kgwNoise(p.xz * 5.0) - 0.08 * smoothstep(0.9, 1.0, veins);
  rough = 0.85;
  h = 0.0; // the vein pattern jumps at cell edges; as a bump it threw the normals into pale glints`;
    shader.fragmentShader = shader.fragmentShader
      .replace("#include <common>", `#include <common>
varying vec3 vKgwWorld;
${NOISE_GLSL}
${BUMP_GLSL}
float kgwDetail(vec3 p, out float tint, out float rough) {
  float h = 0.0;${body}
  return h;
}`)
      .replace("#include <map_fragment>", `#include <map_fragment>
float kgwTint, kgwRough;
float kgwH = kgwDetail(vKgwWorld, kgwTint, kgwRough);
diffuseColor.rgb *= kgwTint;`)
      .replace("#include <roughnessmap_fragment>", "#include <roughnessmap_fragment>\nroughnessFactor = kgwRough;")
      .replace("#include <normal_fragment_maps>", "#include <normal_fragment_maps>\nnormal = kgwBump(-vViewPosition, normal, kgwH, 0.02);");
  };
  material.customProgramCacheKey = () => `kgw-detail-${kind}`;
  return material;
}

/** The final grade, on display-referred color after the tone mapping: a cool lift in the shadows and a warm gain in
 *  the lights (as gremlin-church's Pipeline composite), a little saturation, a soft vignette and fine film grain. */
const GRADE_SHADER = {
  name: "KgwGrade",
  uniforms: { tDiffuse: { value: null }, time: { value: 0 }, grain: { value: 0.018 }, sat: { value: 1.08 } },
  vertexShader: /* glsl */`varying vec2 vUv; void main() { vUv = uv; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.0); }`,
  fragmentShader: /* glsl */`
uniform sampler2D tDiffuse; uniform float time; uniform float grain; uniform float sat;
varying vec2 vUv;
void main() {
  vec3 c = texture2D(tDiffuse, vUv).rgb;
  vec3 lift = vec3(0.008, 0.009, 0.018), gain = vec3(1.0, 0.985, 0.95);
  c = c * (gain - lift) + lift;
  float l = dot(c, vec3(0.2126, 0.7152, 0.0722));
  c = mix(vec3(l), c, sat); // 1.08; P-WORLDS.KG17: more by day (kgw_daylight saturation)
  vec2 q = vUv - 0.5;
  c *= mix(1.0, smoothstep(0.95, 0.25, length(q * vec2(1.1, 1.0))), 0.42);
  float n = fract(sin(dot(vUv * 1000.0 + time * 7.31, vec2(12.9898, 78.233))) * 43758.5453) - 0.5;
  c += n * grain;
  gl_FragColor = vec4(clamp(c, 0.0, 1.0), 1.0);
}`,
};

// ------------------------------------------------------------------------------------------------ the scene

export interface KgwSceneInit {
  tier: PerfTier;
  motion: boolean;
  kit: WorldKit;
  items: KgwItemSource;
  save: KgwSave;
}

export function mountKgwScene(host: HTMLElement, init: KgwSceneInit, ev: KgwSceneEvents): KgwSceneHandle {
  const o = tierOpts(init.tier);
  const kit = init.kit;
  const motion = init.motion;
  let save = init.save;
  const renderer = new THREE.WebGLRenderer({ antialias: o.antialias, alpha: false, powerPreference: "high-performance" });
  renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, o.pixelRatio));
  renderer.toneMapping = THREE.ACESFilmicToneMapping;
  renderer.toneMappingExposure = 1.15;
  renderer.outputColorSpace = THREE.SRGBColorSpace;
  const canvas = renderer.domElement;
  canvas.className = "kgw-canvas";
  canvas.style.opacity = "0";
  host.appendChild(canvas);

  const scene = new THREE.Scene();
  const fog = new THREE.FogExp2(FOG_COLOR, FOG_DENSITY);
  scene.fog = fog;
  const camera = new THREE.PerspectiveCamera(48, 1, 0.1, 900);
  camera.position.set(10, 7.5, 36);
  const controls = new OrbitControls(camera, canvas);
  controls.enableDamping = true;
  controls.dampingFactor = 0.08;
  controls.target.set(0, 3, 0);
  controls.maxPolarAngle = Math.PI * 0.47;
  controls.minDistance = 3;
  controls.maxDistance = 140;
  // P-WORLDS.KG15: the third-person camera while the avatar is on its feet (kgw_follow_cam): it turns around the
  // avatar's head with either mouse button, zooms with the wheel, never pans, and comes in front of a wall or a trunk
  const follow = createFollowCam(camera, controls);
  const FOLLOW_GROVE: FollowLimits = { min: 2.5, max: 30, start: 7.5, minPolar: 0.15, maxPolar: 1.62 };
  const FOLLOW_CABIN: FollowLimits = { min: 1.8, max: 10, start: 5, minPolar: 0.35, maxPolar: 1.4 };

  // Everything this scene made, freed by destroy() (world parts free their own).
  const geos = new Set<THREE.BufferGeometry>();
  const mats = new Set<THREE.Material>();
  const texs = new Set<THREE.Texture>();
  const keepG = <G extends THREE.BufferGeometry>(g: G): G => { geos.add(g); return g; };
  const keepM = <M extends THREE.Material>(m: M): M => { mats.add(m); return m; };

  // ---- light
  // the toon figures and props read this; the standard materials also get the sky's environment, so keep it low
  const hemi = new THREE.HemisphereLight("#5a74b8", "#14261a", 0.6);
  scene.add(hemi);
  const moon = new THREE.DirectionalLight("#b8c8ff", 1.3);
  // low over the grove behind the cabin, so it hangs in the home view and its glint lands on the lake
  // (P-WORLDS.KG17: by day the sun; kgw_daylight_gfx turns this vector and the light to it, and back)
  const moonDir = new THREE.Vector3(-0.4, 0.3, -0.87).normalize();
  moon.position.copy(moonDir).multiplyScalar(60);
  scene.add(moon);
  // KG17: the key light's glint and the sky gradient the lake and the sea mirror, shared so they follow the time of day
  const keyColor = new THREE.Color("#b8c8ff");
  const skyHorizon = new THREE.Color(0.045, 0.066, 0.12), skyZenith = new THREE.Color(0.003, 0.006, 0.02);

  // ---- sky
  const skyMat = keepM(new THREE.ShaderMaterial({
    vertexShader: SKY_VS, fragmentShader: SKY_FS, side: THREE.BackSide, depthWrite: false, fog: false,
    uniforms: { moonDir: { value: moonDir }, time: { value: 0 }, stars: { value: 1 }, day: { value: 0 }, dayZenith: { value: new THREE.Color() }, dayHorizon: { value: new THREE.Color() } },
  }));
  const sky = new THREE.Mesh(keepG(new THREE.SphereGeometry(SKY_R, 48, 24)), skyMat);
  sky.renderOrder = -10;
  scene.add(sky);
  // The environment the standard materials reflect: the sky alone (the moon's glow and the horizon band by night; the
  // day sky by day), prefiltered once per time of day (kgw_daylight_gfx). The tin roof, wet mud, glossy leaves and the
  // cabin's glass catch it; stars and the sun's disc stay out (they would sparkle as noise).
  const daylight = createDaylight({ renderer, scene, fog, hemi, key: moon, keyDir: moonDir, keyColor, skyHorizon, skyZenith, skyMat, skyGeometry: sky.geometry });
  daylight.set(false, true); // the night first, so everything below is built as before; syncTime() then turns to day

  // ---- the ground with the lake cut out: a procedural forest floor (moss, grass, leaf litter under the crowns, wet mud
  // and a dark bank at the waterline, a trodden path from the porch to the dock)
  // P-WORLDS.KG6 (ADR-0712): the Island style has its own ground, sea, pier and mountains instead (kgw_island.ts); a
  // change to or from it remounts the scene, so this branch is fixed for the scene's life
  const islandStyle = save.style === "island";
  let groundMat: ReturnType<typeof groundMaterial> | null = null;
  let lake: ReturnType<typeof createLakeWater> | null = null;
  let island: KgwIsland | null = null;
  if (!islandStyle) {
    const groundShape = new THREE.Shape();
    groundShape.absarc(0, 0, 170, 0, TAU, false);
    const hole = new THREE.Path();
    hole.absellipse(LAKE.cx, -LAKE.cz, LAKE.rx, LAKE.rz, 0, TAU, true, 0);
    groundShape.holes.push(hole);
    groundMat = groundMaterial(init.tier);
    scene.add(new THREE.Mesh(keepG(new THREE.ShapeGeometry(groundShape, 64).rotateX(-Math.PI / 2)), keepM(groundMat.material)));
    lake = createLakeWater({
      lake: LAKE, waterY: WATER_Y, tier: init.tier, reflector: o.reflector,
      width: Math.max(1, host.clientWidth) * renderer.getPixelRatio(), height: Math.max(1, host.clientHeight) * renderer.getPixelRatio(),
      moonDir, moonColor: keyColor, skyHorizon, skyZenith, // KG17: shared, so the lake follows the time of day
    });
    scene.add(lake.mesh);
  } else {
    island = createIsland({ tier: init.tier, motion, moonDir, moonColor: keyColor, fogColor: new THREE.Color(FOG_COLOR) });
    scene.add(island.group);
  }

  // ---- mist: two thin drifting layers low over the lake and its banks, moonlit, thinning with height and toward the
  // trees (full tier and up; a soft, cheap stand-in for volumetric fog)
  const mistMat = keepM(new THREE.ShaderMaterial({
    transparent: true, depthWrite: false, side: THREE.DoubleSide, fog: false,
    uniforms: { time: { value: 0 }, lake: { value: new THREE.Vector4(LAKE.cx, LAKE.cz, LAKE.rx, LAKE.rz) }, color: { value: new THREE.Color("#7f93bd") }, strength: { value: 0.16 } },
    vertexShader: /* glsl */`varying vec3 vW; varying float vDepth;
void main() { vec4 w = modelMatrix * vec4(position, 1.0); vW = w.xyz; vec4 mv = viewMatrix * w; vDepth = -mv.z; gl_Position = projectionMatrix * mv; }`,
    fragmentShader: /* glsl */`uniform float time; uniform vec4 lake; uniform vec3 color; uniform float strength;
varying vec3 vW; varying float vDepth;
${NOISE_GLSL}
void main() {
  vec2 p = vW.xz;
  float n = kgwFbm(p * 0.07 + vec2(time * 0.012, time * 0.004), 4);
  float n2 = kgwFbm(p * 0.19 - vec2(time * 0.02, -time * 0.011) + 7.0, 3);
  float wisps = smoothstep(0.38, 0.78, n * 0.7 + n2 * 0.45);
  float r = length((p - lake.xy) / lake.zw);
  float over = 1.0 - smoothstep(0.75, 1.65, r);
  float near = smoothstep(2.0, 9.0, vDepth) * (1.0 - smoothstep(90.0, 160.0, vDepth));
  float a = wisps * over * near * strength;
  if (a < 0.003) discard;
  gl_FragColor = vec4(color * 0.5, a);
}`,
  }));
  const mist = new THREE.Group();
  if (o.extras) {
    const mistG = keepG(new THREE.PlaneGeometry(LAKE.rx * 3.6, LAKE.rz * 3.6, 1, 1).rotateX(-Math.PI / 2));
    for (const [y, dx] of [[0.28, 0], [0.75, 13]] as const) {
      const m = new THREE.Mesh(mistG, mistMat);
      m.position.set(LAKE.cx + dx * 0.1, y, LAKE.cz);
      m.renderOrder = 5;
      mist.add(m);
    }
  }
  if (!islandStyle) scene.add(mist); // KG6: the island has the sea, not the lake's mist

  // ---- the shore's furniture: a dock with a lantern, stepping stones from the porch, lily pads, cattails, a treeline
  const decor = new THREE.Group();
  const treelineMat = keepM(new THREE.MeshLambertMaterial({ color: "#0e1a13" })); // KG17: greener by day (syncTime)
  if (!islandStyle) scene.add(decor); // KG6: the island brings its own pier, rocks and jungle
  const plank = keepM(detailMaterial("#7a6047", "wood", init.tier));
  const dark = keepM(detailMaterial("#3f3125", "wood", init.tier));
  {
    const z0 = LAKE.cz - LAKE.rz - 1.4, z1 = LAKE.cz - LAKE.rz + 3.4;
    const parts: THREE.BufferGeometry[] = [];
    for (let z = z0; z < z1; z += 0.34) parts.push(new THREE.BoxGeometry(1.7, 0.07, 0.3).translate(0, 0.32, z + 0.15));
    const dockG = kit.merge(parts);
    parts.forEach((g) => g.dispose());
    if (dockG) { const dock = new THREE.Mesh(keepG(dockG), plank); dock.userData.kgwOutdoor = "fish"; decor.add(dock); } // KG7: a click fishes
    const posts: THREE.BufferGeometry[] = [];
    for (const z of [z0 + 0.3, (z0 + z1) / 2, z1 - 0.2]) for (const x of [-0.8, 0.8]) posts.push(new THREE.CylinderGeometry(0.08, 0.09, 1.1, 6).translate(x, -0.1, z));
    posts.push(new THREE.CylinderGeometry(0.05, 0.05, 1.5, 6).translate(0.8, 1.05, z1 - 0.2));
    const postG = kit.merge(posts);
    posts.forEach((g) => g.dispose());
    if (postG) decor.add(new THREE.Mesh(keepG(postG), dark));
    const lantern = new THREE.Mesh(keepG(new THREE.SphereGeometry(0.11, 10, 8)), keepM(new THREE.MeshBasicMaterial({ color: new THREE.Color("#ffcf7a").multiplyScalar(3), toneMapped: false })));
    lantern.position.set(0.8, 1.9, z1 - 0.2);
    decor.add(lantern);
    if (o.extras) {
      const l = new THREE.PointLight("#ffb45e", 6, 9, 1.6);
      l.position.copy(lantern.position);
      decor.add(l);
    }
    const stones: THREE.BufferGeometry[] = [];
    const rnd = kit.random(11);
    for (let z = 5.6; z < z0; z += 0.9) stones.push(new THREE.CylinderGeometry(0.32 + rnd() * 0.12, 0.36, 0.08, 8).translate((rnd() - 0.5) * 0.5, 0.03, z));
    const stoneG = kit.merge(stones);
    stones.forEach((g) => g.dispose());
    if (stoneG) decor.add(new THREE.Mesh(keepG(stoneG), keepM(detailMaterial("#45484c", "stone", init.tier))));
  }
  {
    const rnd = kit.random(23);
    const pad = keepG(new THREE.CircleGeometry(0.42, 10, 0.3, TAU - 0.3).rotateX(-Math.PI / 2));
    const pads = new THREE.InstancedMesh(pad, keepM(detailMaterial("#1e4426", "pad", init.tier)), 46);
    const m = new THREE.Matrix4(), q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3();
    for (let i = 0; i < 46; i++) {
      const a = rnd() * TAU, r = 0.72 + rnd() * 0.24;
      p.set(LAKE.cx + Math.sin(a) * LAKE.rx * r, WATER_Y + 0.02, LAKE.cz + Math.cos(a) * LAKE.rz * r);
      q.setFromAxisAngle(UP, rnd() * TAU);
      const k = 0.6 + rnd() * 0.8;
      pads.setMatrixAt(i, m.compose(p, q, s.set(k, 1, k)));
    }
    decor.add(pads);
    const stalk = keepG(kit.merge([new THREE.CylinderGeometry(0.018, 0.022, 1.3, 4).translate(0, 0.65, 0), new THREE.CapsuleGeometry(0.05, 0.22, 2, 6).translate(0, 1.2, 0)])!);
    const tails = new THREE.InstancedMesh(stalk, keepM(kit.toon({ color: "#5a4a2a" }, false)), 90);
    for (let i = 0; i < 90; i++) {
      const a = rnd() * TAU, r = 1.0 + rnd() * 0.1;
      p.set(LAKE.cx + Math.sin(a) * LAKE.rx * r + (rnd() - 0.5) * 0.6, 0, LAKE.cz + Math.cos(a) * LAKE.rz * r);
      if (Math.abs(p.x) < 1.6 && p.z < LAKE.cz) p.x += 2.4; // keep the dock clear
      q.setFromEuler(new THREE.Euler((rnd() - 0.5) * 0.25, rnd() * TAU, (rnd() - 0.5) * 0.25));
      const k = 0.7 + rnd() * 0.6;
      tails.setMatrixAt(i, m.compose(p, q, s.set(k, k, k)));
    }
    decor.add(tails);
    // The far treeline: loblolly pines (stacked, ragged tiers on a bare trunk) and live oaks (lumpy round crowns),
    // two rings deep, dark and moon-rimmed through the fog, so the horizon reads as a forest, not a saw blade.
    const pineParts: THREE.BufferGeometry[] = [new THREE.CylinderGeometry(0.06, 0.09, 0.55, 5).translate(0, 0.27, 0)];
    for (let k = 0; k < 4; k++) pineParts.push(new THREE.ConeGeometry(0.42 - k * 0.08, 0.34, 7).translate(0, 0.5 + k * 0.15, 0).rotateY(k * 0.7));
    const pineG = keepG(kit.merge(pineParts)!);
    pineParts.forEach((g) => g.dispose());
    const oakParts: THREE.BufferGeometry[] = [new THREE.CylinderGeometry(0.05, 0.08, 0.4, 5).translate(0, 0.2, 0)];
    for (let k = 0; k < 5; k++) oakParts.push(new THREE.IcosahedronGeometry(0.22 + (k % 2) * 0.06, 1).scale(1.3, 0.8, 1.3).translate(Math.sin(k * 1.9) * 0.22, 0.5 + (k % 3) * 0.08, Math.cos(k * 1.9) * 0.2));
    const oakG = keepG(kit.merge(oakParts)!);
    oakParts.forEach((g) => g.dispose());
    const pines = new THREE.InstancedMesh(pineG, treelineMat, 260), oaks = new THREE.InstancedMesh(oakG, treelineMat, 160);
    let pi = 0, oi = 0;
    for (let i = 0; i < 420; i++) {
      const a = (i / 420) * TAU + rnd() * 0.03, r = (i % 2 ? 98 : 118) + rnd() * 22;
      p.set(Math.sin(a) * r, -0.3, Math.cos(a) * r);
      q.setFromAxisAngle(UP, rnd() * TAU);
      const h = 14 + rnd() * 18;
      if (rnd() < 0.62 && pi < 260) pines.setMatrixAt(pi++, m.compose(p, q, s.set(h * 0.55, h, h * 0.55)));
      else if (oi < 160) oaks.setMatrixAt(oi++, m.compose(p, q, s.set(h * 0.9, h * 0.75, h * 0.9)));
    }
    pines.count = pi; oaks.count = oi;
    decor.add(pines, oaks);
  }

  // ---- fireflies: over the near shore, around the porch and through the grove, low and slow
  const fireflies = (() => {
    const n = o.fireflies;
    const rnd = kit.random(31);
    const pos = new Float32Array(n * 3), size = new Float32Array(n), col = new Float32Array(n * 3), ph = new Float32Array(n);
    const c = new THREE.Color();
    for (let i = 0; i < n; i++) {
      const t = rnd();
      let x: number, z: number;
      if (t < 0.55) { x = (rnd() - 0.5) * 34; z = 4 + rnd() * 11; }
      else if (t < 0.75) { const a = rnd() * TAU, r = LAKE.rx * (1.02 + rnd() * 0.3); x = LAKE.cx + Math.sin(a) * r; z = LAKE.cz + Math.cos(a) * LAKE.rz * (1.02 + rnd() * 0.3); }
      else { const a = Math.PI * (0.35 + rnd() * 1.3), r = 10 + rnd() * 30; x = Math.sin(a) * r; z = Math.cos(a) * r; }
      pos.set([x, 0.3 + rnd() * rnd() * 3.2, z], i * 3);
      size[i] = 0.16 + rnd() * 0.16;
      c.set(rnd() < 0.8 ? "#d9ff6e" : "#ffe27a").multiplyScalar(2.4);
      col.set([c.r, c.g, c.b], i * 3);
      ph[i] = rnd();
    }
    const g = keepG(new THREE.BufferGeometry());
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(size, 1));
    g.setAttribute("aColor", new THREE.BufferAttribute(col, 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(ph, 1));
    const m = keepM(new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 1 }, drift: { value: 1 }, star: { value: 0 } },
    }));
    const pts = new THREE.Points(g, m);
    pts.frustumCulled = false;
    scene.add(pts);
    return { pts, mat: m };
  })();

  // ---- the cabin, the gators, the avatar
  let cabin: KgwCabinBuilt = buildCabin(kit, { style: save.style, tier: init.tier });
  cabin.setHue(save.hue);
  scene.add(cabin.group);
  // P-WORLDS.KG10 (ADR-0715): the rods standing in the cabin's rack (setRack), drawn with the cabin's material; the
  // geometries are the scene's (freed on a redraw), the material the cabin's. A rod taller than the wing roof allows
  // there stands scaled down to fit.
  let rackRods: RodBuild[] = [];
  let rackKey = "";
  const rackGeos: THREE.BufferGeometry[] = [];
  const rackMeshes: THREE.Mesh[] = [];
  // P-WORLDS.KG11: the filled slots' marks (a plate on the base, a cap on the top bar, a hang tag), one merged mesh per
  // redraw in a material with a gentle warm lift, so a row of colors reads from the Cabin's camera above
  let rackMarks: THREE.Mesh | null = null;
  const marksMat = keepM(new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.55, emissive: new THREE.Color(0x2e2618) }));
  const clearRack = (): void => {
    for (const m of rackMeshes) m.removeFromParent();
    rackMeshes.length = 0;
    rackMarks?.removeFromParent();
    rackMarks = null;
    for (const g of rackGeos) g.dispose();
    rackGeos.length = 0;
  };
  /** The marks of the filled slots, rack-local (the rack's base top at y 0.09, the slot holes at z 0.08, the top bar at
   *  y 1.3 from z -0.185 to -0.115, the loading side and the Cabin's camera toward +z). */
  const rackMarksGeometry = (rods: readonly RodBuild[]): THREE.BufferGeometry | null => {
    const parts: THREE.BufferGeometry[] = [];
    const c = new THREE.Color(), white = new THREE.Color(1, 1, 1), border = new THREE.Color(0xf2ead8);
    const add = (w: number, h: number, d: number, x: number, y: number, z: number, tilt: number, col: THREE.Color): void => {
      const g = new THREE.BoxGeometry(w, h, d);
      if (tilt) g.rotateX(tilt);
      g.translate(x, y, z);
      const n = g.getAttribute("position").count, a = new Float32Array(n * 3);
      for (let k = 0; k < n; k++) a.set([col.r, col.g, col.b], k * 3);
      g.setAttribute("color", new THREE.BufferAttribute(a, 3));
      parts.push(g);
    };
    const TAG_TILT = -0.68; // the tag's face turned up toward the Cabin's camera (about 39 degrees above the rack)
    rods.forEach((b, i) => {
      const s = rackSlot(i);
      const wrap = c.set(b.wrap).lerp(white, 0.15).clone();
      add(0.07, 0.008, 0.085, s.x, 0.094, 0.155, 0, wrap); // the slot plate, in front of the hole
      add(0.05, 0.016, 0.05, s.x, 1.338, -0.16, 0, wrap); // the cap on the top bar, behind the notch the rod rests in
      // the hang tag: on a short cord from the bar, half a slot toward the middle (clear of the end posts), a little
      // in front of the rods, staggered in height so neighbors do not overlap
      const tx = s.x + (s.x > 0 ? -0.05 : 0.05), ty = i % 2 ? 1.12 : 1.2, tz = -0.01;
      // the cord: from the bar's front underside (y 1.27, z -0.115) down and forward to the tag's top edge
      const cy = ty + 0.02, dy = 1.27 - cy, dz = tz + 0.115;
      add(0.004, Math.hypot(dy, dz), 0.004, tx, (1.27 + cy) / 2, (tz - 0.115) / 2, -Math.atan2(dz, dy), border);
      add(0.08, 0.05, 0.004, tx, ty, tz, TAG_TILT, border);
      add(0.068, 0.04, 0.006, tx, ty, tz, TAG_TILT, c.set(b.color).lerp(white, 0.1).clone());
    });
    const g = parts.length ? kit.merge(parts) : null;
    for (const p of parts) p.dispose();
    return g;
  };
  const drawRack = (): void => {
    clearRack();
    const r = cabin.rack;
    const mg = rackMarksGeometry(rackRods);
    if (mg) {
      rackGeos.push(mg);
      rackMarks = new THREE.Mesh(mg, marksMat);
      rackMarks.name = "kgw-rack-marks";
      rackMarks.userData.kgwStation = "rack" satisfies KgwStationId;
      r.group.add(rackMarks);
    }
    rackRods.forEach((b, i) => {
      // P-WORLDS.KG11 (ADR-0716): the display build (thicker blank, bright wrap bands, a tip bead) reads from above
      const g = rodGeometry(b, init.tier, { display: true });
      rackGeos.push(g);
      const m = r.mesh(g);
      const s = rackSlot(i);
      m.name = `kgw-rack-rod-${i}`;
      m.position.set(s.x, s.y, s.z);
      // spun half round on its own axis so the reel (rod-local -z) faces the rack's loading side and the Cabin's
      // camera, then leaning back into its notch, away from that camera and toward the ridge
      m.rotation.set(-RACK_LEAN, Math.PI, 0);
      // the largest scale (1 at most) whose tip stays under the wing roof: the roof rises as the tip leans back, so
      // a bisection over the scale (a 3.6 m rod keeps about 0.73 of its length; shorter ones stand whole)
      const len = Math.max(0.1, b.lengthM), up = len * Math.cos(RACK_LEAN), back = len * Math.sin(RACK_LEAN);
      let lo = 0.4, hi = 1;
      if (s.y + up > r.headroom(s.z - back)) {
        for (let k = 0; k < 14; k++) {
          const mid = (lo + hi) / 2;
          if (s.y + up * mid <= r.headroom(s.z - back * mid)) lo = mid; else hi = mid;
        }
      } else lo = 1;
      m.scale.setScalar(lo);
      r.group.add(m);
      rackMeshes.push(m);
    });
  };
  // the stations' stand spots (cabin-local x/z) for nearestStation, remade when the cabin is rebuilt
  let spots: { id: KgwStationId; x: number; z: number }[] = [];
  let spotsFor: KgwCabin | null = null;
  const avAt = { x: 0, z: 0 };
  let near: KgwStationId | null = null;
  let gators: KgwPart | null = null;
  const syncGators = (): void => {
    if (save.gators && !gators && !islandStyle) { gators = buildGators(kit, { tier: init.tier, count: 4, lake: LAKE, waterY: WATER_Y, seed: 5 }); scene.add(gators.group); }
    if (!save.gators && gators) { scene.remove(gators.group); gators.dispose(); gators = null; }
  };
  syncGators();
  fireflies.pts.visible = save.fireflies;

  // ---- flora: the bark, the banyan leaf clusters and the grass share one wind clock and the moon/cabin lights
  const warmPos = new THREE.Vector3(0, 1.6, 0.6), warmColor = new THREE.Color("#ffa055");
  let flora = createFlora({ tier: init.tier, style: floraStyle(save.style), hue: save.hue });
  flora.setLights(moonDir, warmPos, warmColor);
  let grass: THREE.InstancedMesh | null = null;
  const grassCount = init.tier === "minimal" ? 0 : init.tier === "reduced" ? 900 : init.tier === "full" ? 2400 : 4200;
  /** Tufts of grass and fern over the banks, the yard and the grove's edge: never in the lake, on the path or under
   *  the cabin; thickest near the water. */
  function buildGrass(): void {
    if (grass) { scene.remove(grass); grass.dispose(); grass = null; }
    if (!grassCount) return;
    const rnd = kit.random(61);
    const mesh = new THREE.InstancedMesh(flora.grassGeometry, flora.grass, grassCount);
    const m = new THREE.Matrix4(), q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3();
    let n = 0;
    for (let tries = 0; tries < grassCount * 6 && n < grassCount; tries++) {
      const a = rnd() * TAU, r = Math.sqrt(rnd()) * 42;
      const x = Math.sin(a) * r, z = LAKE.cz * 0.4 + Math.cos(a) * r;
      const lq = Math.hypot((x - LAKE.cx) / LAKE.rx, (z - LAKE.cz) / LAKE.rz);
      if (lq < 1.03) continue; // the lake
      if (Math.abs(x) < 4.1 && z > -3.3 && z < 5.6) continue; // the cabin, its porch and steps
      if (x > 0 && x < CABIN_WING_X + 0.6 && z > -3.4 && z < 3.4) continue; // the workshop wing and its eaves
      if (Math.abs(x) < 1.2 && z > 5 && z < LAKE.cz - LAKE.rz + 0.5) continue; // the path to the dock
      if (Math.hypot(x - FIRE_AT.x, z - FIRE_AT.z) < FIRE_CLEAR) continue; // the fire pit's clearing (KG7)
      if (islandStyle && islandShore(x, z) < ISLAND.beachWidth + 5) continue; // KG6: no tufts on the sand (it fades to grass past the beach) or in the sea
      if (lq > 1.6 && rnd() < 0.55) continue; // thinner away from the water
      p.set(x, 0, z);
      q.setFromAxisAngle(UP, rnd() * TAU);
      const k = (0.7 + rnd() * 0.8) * (lq < 1.3 ? 1.35 : 1);
      mesh.setMatrixAt(n++, m.compose(p, q, s.set(k, k * (0.8 + rnd() * 0.5), k)));
    }
    mesh.count = n;
    grass = mesh;
    scene.add(mesh);
  }
  buildGrass();

  // ---- P-WORLDS.KG7 (ADR-0713): the fire pit in the yard (rebuilt with the cabin style); its meshes pick as the
  // "fire" spot, the dock's as "fish"
  let firePit: KgwFirePit = createFirePit({ tier: init.tier, style: save.style });
  const placeFirePit = (): void => {
    firePit.group.position.copy(FIRE_AT);
    firePit.group.traverse((x) => { x.userData.kgwOutdoor = "fire"; });
    scene.add(firePit.group);
  };
  placeFirePit();
  // the fishing line, bobber, ripples and predators (KG7); the rod follows the avatar's hands while fishing
  const fishGfx: KgwFishingGfx = createFishingGfx(scene, { tier: init.tier, style: save.style, water: islandStyle ? ISLAND.seaY : WATER_Y });
  let rodOn = false;
  const rodButt = new THREE.Vector3(), rodTip = new THREE.Vector3();

  // ---- P-WORLDS.KG16 (ADR-0721): camp life. The spit over the fire pit (made on first use, rebuilt with the style),
  // eating what came off it (held at the mouth by the KG13 hands, bitten smaller over EAT_S), the hunting stand behind
  // the cabin (a stump, a straw target and a bow, picked as the "hunt" spot) and, while hunting, the animals, arrows
  // and the bow in the avatar's hands (kgw_hunt_gfx, drawn only then).
  let spit: KgwSpit | null = null;
  const eat = { on: false, obj: null as THREE.Object3D | null, t: 0, len: 0, hh: 0, base: 1, fitIn: 0 };
  let huntGfx: KgwHuntGfx | null = null;
  const hunt = { on: false, yaw: 0, dir: new THREE.Vector3(0, 0, -1), draw: 0, armT: 0, armTries: 0 };
  const huntStand = new THREE.Group();
  huntStand.name = "kgw-hunt-stand";
  {
    const wood = keepM(kit.toon({ color: "#7a5233" }, false)), cut = keepM(kit.toon({ color: "#c99a62" }, false));
    const straw = keepM(kit.toon({ color: "#d9b85c" }, false)), red = keepM(kit.toon({ color: "#c8372d" }, false));
    const white = keepM(kit.toon({ color: "#f1eadb" }, false)), bowM = keepM(kit.toon({ color: "#5a3a22" }, false));
    const add = (g: THREE.BufferGeometry, m: THREE.Material, x: number, y: number, z: number, rx = 0, ry = 0, rz = 0): THREE.Mesh => {
      const mesh = new THREE.Mesh(keepG(g), m);
      mesh.position.set(x, y, z);
      mesh.rotation.set(rx, ry, rz);
      kit.outline(mesh, 0.012);
      huntStand.add(mesh);
      return mesh;
    };
    add(new THREE.CylinderGeometry(0.3, 0.38, 0.46, 12), wood, 0, 0.23, 0);
    add(new THREE.CylinderGeometry(0.29, 0.29, 0.02, 12), cut, 0, 0.465, 0);
    // a straw bale with a painted target, a little to the side and facing the house
    add(new THREE.BoxGeometry(0.95, 0.62, 0.5), straw, -1.35, 0.31, -0.25, 0, 0.25, 0);
    for (const [r, m, dz] of [[0.26, white, 0.252], [0.19, red, 0.256], [0.12, white, 0.26], [0.06, red, 0.264]] as const) {
      const disk = new THREE.Mesh(keepG(new THREE.CircleGeometry(r, 20)), m);
      disk.position.set(-1.35 + Math.sin(0.25) * dz, 0.34, -0.25 + Math.cos(0.25) * dz);
      disk.rotation.y = 0.25;
      huntStand.add(disk);
    }
    // the bow leaning on the stump, its string, and a quiver of arrows beside it
    const bow = add(new THREE.TorusGeometry(0.3, 0.016, 6, 16, 2.2), bowM, 0.33, 0.36, 0.2, 0, 0, Math.PI / 2 - 1.1 + 0.18);
    bow.rotation.order = "ZYX";
    add(new THREE.CylinderGeometry(0.003, 0.003, 0.54, 4), white, 0.29, 0.37, 0.21, 0, 0, 0.18);
    add(new THREE.CylinderGeometry(0.07, 0.06, 0.42, 10), wood, -0.3, 0.33, 0.28, 0.12, 0, -0.1);
    for (let k = 0; k < 4; k++) add(new THREE.CylinderGeometry(0.006, 0.006, 0.3, 4), cut, -0.31 + (k % 2) * 0.03, 0.62, 0.27 + (k > 1 ? 0.03 : 0), 0.15, 0, -0.1);
    huntStand.traverse((x) => { x.userData.kgwOutdoor = "hunt"; });
    huntStand.position.set(HUNT_AT.x, 0, HUNT_AT.z);
    scene.add(huntStand);
  }
  /** Where the avatar stands at the hunting stand: on the woods' side of it, facing them, so the view past it is clear. */
  function huntSpot(): { pos: Vec3; yaw: number; camera: { from: Vec3; to: Vec3 } } {
    const [x, z] = freeSpot(HUNT_AT.x + 0.5, HUNT_AT.z - 1.3);
    return { pos: [x, 0, z], yaw: Math.PI, camera: { from: [x + 1.2, 2.2, z + 3.4], to: [x, 1.0, z - 4] } };
  }
  /** The woods behind the house where the animals live (inside the Grove or the island, away from the house). */
  function huntArea(): HuntArea {
    const w = roamWorld();
    return {
      cx: HUNT_AREA.cx, cz: HUNT_AREA.cz, r: HUNT_AREA.r,
      canStand: (x, z, r) => z < HUNT_BACK_Z && Math.hypot(x - HUNT_AT.x, z - HUNT_AT.z) > 2.5 && standable(w, x, z, r),
    };
  }
  function ensureSpit(): KgwSpit {
    if (spit) return spit;
    spit = createSpit(kit, { tier: init.tier, style: save.style });
    spit.group.position.copy(FIRE_AT);
    spit.group.traverse((x) => { x.userData.kgwOutdoor = "fire"; });
    scene.add(spit.group);
    return spit;
  }
  function dropSpit(): void {
    if (!spit) return;
    scene.remove(spit.group);
    spit.dispose();
    spit = null;
  }
  function ensureHuntGfx(): KgwHuntGfx {
    if (huntGfx) return huntGfx;
    huntGfx = createHuntGfx(kit, { tier: init.tier, style: save.style });
    huntGfx.group.visible = false;
    huntGfx.bow.visible = false;
    scene.add(huntGfx.group);
    if (!huntGfx.bow.parent) scene.add(huntGfx.bow);
    return huntGfx;
  }

  let avatar: KgwFigure | null = null;
  // face: the yaw to turn to once the walk ends (a station's), else null. KG15: one walker for both modes: `y` the
  // ground it stands on (eased over a step up or down), `run` the walk-to-run blend 0..1 (Shift)
  const av = { x: 0, y: 0, z: 0, yaw: 0, tx: 0, tz: 0, walking: false, moving: false, run: 0, face: null as number | null };
  // the waypoints after the current target (x, z pairs), from routeTo (the cabin) or routeRoam (the Grove); `routeAt` is
  // the next one's index
  const route: number[] = [];
  let routeAt = 0;
  // P-WORLDS.KG15: what the walk does when it arrives (sit at the fire, fish, climb), dropped by a walk key or a new walk
  let arrive: (() => void) | null = null;
  // the activity last set on the figure (the probe's)
  let figAct: MiniActivity = "scan";
  const pose = (state: Parameters<KgwFigure["setState"]>[0], act: MiniActivity, intensity: number): void => {
    if (!avatar) return;
    avatar.setState(state);
    avatar.setActivity(act);
    avatar.setIntensity(intensity);
    figAct = act;
  };
  // P-WORLDS.KG15: the legs' rig (found once per avatar), the gait's state and speeds, whether the walk lean is on the
  // group, and the slip measure: the planted foot (its index, last world point) and the last frames' foot and ground
  // travel with their durations (a ring; the probe sums the last second of walking)
  const gait = {
    rig: null as GaitRig | null, for: null as KgwFigure | null, st: newGait(), speeds: { walk: 1.6, run: 3.5 }, leaned: false,
    // the rig and carried props as found; `rig` and `props` are this walk's (a figure sitting when it starts rides)
    found: null as GaitRig | null, carried: [] as THREE.Object3D[],
    // where the figure stands against its origin (the middle of its hips, across the ground, in its own frame, world
    // units): a crew member built beside its jet stands 0.45 m out; on its feet it is placed so that point is the
    // avatar's position, which it walks, routes and collides by
    center: new THREE.Vector3(),
    foot: -1, fx: 0, fz: 0, frameDist: 0, frameDt: 0,
    // what the figure keeps beside it (a desk, a bike, a dog): put away while it walks, shown again when it stops
    props: [] as THREE.Object3D[], stowed: [] as THREE.Object3D[],
  };
  const SLIP_N = 256;
  const slipFoot = new Float32Array(SLIP_N), slipGround = new Float32Array(SLIP_N), slipDt = new Float32Array(SLIP_N);
  let slipAt = 0, slipCount = 0;
  const footA = new THREE.Vector3(), footB = new THREE.Vector3(); // reused every frame
  // P-WORLDS.KG7 (ADR-0713): the avatar outside the cabin, at a seat by the fire pit or the end of the dock (the
  // Grove only); null: home on the porch
  let outdoor: { x: number; y: number; z: number; yaw: number; act: MiniActivity } | null = null;
  // P-WORLDS.KG11 (ADR-0716): the climb in progress (the avatar rides it through `outdoor`), its props and glow; the
  // held up/down keys and the one-shot left/right edges the next step uses
  let climb: {
    g: ClimbGraph; s: ClimbState; group: THREE.Group; geos: THREE.BufferGeometry[]; mats: THREE.Material[];
    ring: THREE.Mesh; lit: THREE.Mesh; litKey: string; litMat: THREE.MeshBasicMaterial; glowMats: THREE.ShaderMaterial[];
    props: { egg: boolean; key: string; obj: THREE.Group; sparkle: THREE.Points; part: KgwPart | null }[];
  } | null = null;
  const climbIn: ClimbInput = { up: false, down: false, left: false, right: false };
  let climbSenseOn = false;
  let cachesFound: ReadonlySet<string> = new Set();
  // P-WORLDS.KG12 (ADR-0717): the harmonica and its cameras. `fit` is the figure measured in its seated pose
  // (harmonicaFit, every half second while it matters), `standH` its standing height (measured once per avatar), `at`
  // the smoothed harmonica point at the mouth in the figure's frame; `ctl` while the close-up's camera limits apply.
  const harp = {
    on: false, cam: null as KgwHarpCam | null, hole: null as number | null,
    slide: 0, slideTo: 0, pulse: 0, dir: 1, warm: 0, orbitT: 0, orbitA: 0, orbitSwing: 0, fitIn: 0, ctl: false,
    fit: null as HarmonicaFit | null, standH: 0, at: new THREE.Vector3(), atSet: false,
    // P-WORLDS.KG13: the arms found for `armsFor` (null: none, the harmonica floats), the hands' grip 0..1, and this
    // frame's hold (both arms solved at full grip) and worst hand-to-target gap (-1: not holding)
    arms: null as ArmRig | null, armsFor: null as KgwFigure | null, rigMouth: false, grip: 0, held: false, handGap: -1,
    // what the hands carry (put away while they hold the harmonica) and what this hid, to show again on release
    props: [] as THREE.Object3D[], hidden: [] as THREE.Object3D[],
    // the way the painted face looks, turned on the body (a head that looks around), and the harmonica's turn toward it
    yawTo: 0, yaw: 0,
  };
  let harpMesh: THREE.Mesh | null = null;
  const harpTmpA = new THREE.Vector3(), harpTmpB = new THREE.Vector3(); // KG13: the shoulders against the figure's base
  let harpLight: THREE.PointLight | null = null;
  // P-WORLDS.KG15: the last steps from where a walk ended into the seat (the fire's bench, the dock's end), eased
  // over SETTLE_S rather than a jump
  let settle: { x: number; y: number; z: number; yaw: number; t: number } | null = null;
  const SETTLE_S = 0.4;
  const placeAvatar = (): void => {
    if (!avatar) return;
    if (outdoor) {
      if (settle) {
        const u = Math.min(1, settle.t / SETTLE_S), k = u * u * (3 - 2 * u), dy = outdoor.yaw - settle.yaw;
        avatar.group.position.set(settle.x + (outdoor.x - settle.x) * k, settle.y + (outdoor.y - settle.y) * k, settle.z + (outdoor.z - settle.z) * k);
        avatar.group.rotation.y = settle.yaw + Math.atan2(Math.sin(dy), Math.cos(dy)) * k;
        return;
      }
      avatar.group.position.set(outdoor.x, outdoor.y, outdoor.z);
      avatar.group.rotation.y = outdoor.yaw;
      return;
    }
    // KG15: the figure's standing point (gait.center) on the avatar's position, its origin set off from it
    const c = Math.cos(av.yaw), s = Math.sin(av.yaw), cx = gait.center.x, cz = gait.center.z;
    avatar.group.position.set(av.x - (cx * c + cz * s), av.y, av.z - (cz * c - cx * s));
    avatar.group.rotation.y = av.yaw;
  };
  const avatarHome = (): void => {
    const p = mode === "cabin" ? cabin.doorInside : cabin.porchSpot;
    av.x = av.tx = p.x; av.y = p.y; av.z = av.tz = p.z; av.yaw = mode === "cabin" ? Math.PI : 0; av.walking = false;
    av.face = null; route.length = 0; routeAt = 0; arrive = null;
    placeAvatar();
  };
  /** P-WORLDS.KG15: the avatar on its feet at (x, z) in the Grove, facing `yaw`, standing still. */
  const standAt = (x: number, z: number, yaw: number): void => {
    av.x = av.tx = x; av.z = av.tz = z; av.y = groundY(roamWorld(), x, z); av.yaw = yaw; av.walking = false;
    av.face = null; route.length = 0; routeAt = 0; arrive = null;
    placeAvatar();
  };

  /** Walk to (x, z) in the cabin by the shortest clear path: a visibility graph over the corners of the colliders
   *  (grown by the body's radius), so the avatar goes around the furniture and through the wing's doorway. Straight
   *  when no path is clear (the old behavior: resolveBody slides along what is in the way). */
  function routeTo(x: number, z: number): void {
    const R = BODY_R, boxes = cabin.colliders, bounds = cabin.bounds;
    arrive = null;
    [x, z] = resolveBody(x, z, R, bounds, boxes);
    const e = R - 0.02; // a segment is blocked when it enters a box grown by a little less than the radius
    const clear = (ax: number, az: number, bx: number, bz: number): boolean => {
      const dx = bx - ax, dz = bz - az;
      for (const b of boxes) {
        // Liang-Barsky: clip the segment to the open box; any length left inside blocks it
        let t0 = 0, t1 = 1, out = false;
        for (const [p, d, lo, hi] of [[ax, dx, b.minX - e, b.maxX + e], [az, dz, b.minZ - e, b.maxZ + e]] as const) {
          if (Math.abs(d) < 1e-9) { if (p <= lo || p >= hi) { out = true; break; } continue; }
          let ta = (lo - p) / d, tb = (hi - p) / d;
          if (ta > tb) [ta, tb] = [tb, ta];
          t0 = Math.max(t0, ta); t1 = Math.min(t1, tb);
          if (t1 - t0 <= 1e-6) { out = true; break; }
        }
        if (!out) return false;
      }
      return true;
    };
    const inside = (px: number, pz: number): boolean => boxes.some((b) => px > b.minX - e && px < b.maxX + e && pz > b.minZ - e && pz < b.maxZ + e);
    // nodes: the start, every grown corner that is in bounds and free, the goal
    const nx: number[] = [av.x], nz: number[] = [av.z];
    const g = R + 0.04;
    for (const b of boxes) {
      for (const cx of [b.minX - g, b.maxX + g]) for (const cz of [b.minZ - g, b.maxZ + g]) {
        if (cx < bounds.minX || cx > bounds.maxX || cz < bounds.minZ || cz > bounds.maxZ || inside(cx, cz)) continue;
        nx.push(cx); nz.push(cz);
      }
    }
    nx.push(x); nz.push(z);
    const n = nx.length, goal = n - 1;
    const dist = new Array<number>(n).fill(Infinity), prev = new Array<number>(n).fill(-1), done = new Array<boolean>(n).fill(false);
    dist[0] = 0;
    for (;;) {
      let u = -1;
      for (let i = 0; i < n; i++) if (!done[i] && dist[i]! < Infinity && (u < 0 || dist[i]! < dist[u]!)) u = i;
      if (u < 0 || u === goal) break;
      done[u] = true;
      const ux = nx[u]!, uz = nz[u]!;
      for (let v = 0; v < n; v++) {
        if (done[v]) continue;
        const d = dist[u]! + Math.hypot(nx[v]! - ux, nz[v]! - uz);
        if (d < dist[v]! && clear(ux, uz, nx[v]!, nz[v]!)) { dist[v] = d; prev[v] = u; }
      }
    }
    route.length = 0; routeAt = 0;
    if (prev[goal]! < 0) { av.tx = x; av.tz = z; av.walking = true; return; }
    const chain: number[] = [];
    for (let v = goal; v > 0; v = prev[v]!) chain.push(v);
    chain.reverse();
    for (const v of chain) route.push(nx[v]!, nz[v]!);
    av.tx = route[0]!; av.tz = route[1]!; routeAt = 2;
    av.walking = true;
  }

  // ---- P-WORLDS.KG15 (ADR-0720): the Grove's walkable world (kgw_roam), built from what stands in it on first use and
  // again after the forest or the style changes; `trunks` keeps each tree's trunk circle (by tree index) for its foot
  let roam: RoamWorld | null = null;
  const trunks = new Map<number, RoamCircle>();
  function roamWorld(): RoamWorld {
    roam ??= buildRoam();
    return roam;
  }
  function buildRoam(): RoamWorld {
    const F = CABIN_FLOOR_Y;
    const boxes: KgwBox[] = [], circles: RoamCircle[] = [], walkways: RoamWalkway[] = [], ramps: RoamRamp[] = [], floors: RoamWalkway[] = [];
    // the house: the cabin and its workshop wing out to their outer walls (the Ozarks stone footing 0.08 beyond), and
    // the Ozarks fieldstone chimney outside the back wall
    boxes.push({ minX: -HX_FOOT, maxX: CABIN_WING_X, minZ: -HZ_FOOT, maxZ: PORCH.z0 });
    if (save.style === "ozarks") boxes.push({ minX: -2.0, maxX: -0.6, minZ: -3.3, maxZ: -HZ_FOOT });
    // the porch deck at the floor's height and its steps, a ramp down to the ground; the railings (0.14 thick on their
    // lines, the front ones out to the posts by the steps), and the steps' sides
    floors.push({ minX: -PORCH.hx, maxX: PORCH.hx, minZ: PORCH.z0, maxZ: PORCH.z1, y: F });
    ramps.push({ minX: -PORCH.stepHX, maxX: PORCH.stepHX, minZ: PORCH.z1, maxZ: PORCH.stepZ, axis: "z", y0: F, y1: 0 });
    const rt = 0.07, gate = PORCH.gateX - 0.09;
    boxes.push(
      { minX: -PORCH.hx, maxX: -gate, minZ: PORCH.railZ - rt, maxZ: PORCH.z1 },
      { minX: gate, maxX: PORCH.hx, minZ: PORCH.railZ - rt, maxZ: PORCH.z1 },
      { minX: -PORCH.hx, maxX: -PORCH.endX + rt, minZ: PORCH.z0, maxZ: PORCH.z1 },
      { minX: PORCH.endX - rt, maxX: PORCH.hx, minZ: PORCH.z0, maxZ: PORCH.z1 },
      { minX: -PORCH.stepHX - 0.1, maxX: -PORCH.stepHX, minZ: PORCH.z1, maxZ: PORCH.stepZ },
      { minX: PORCH.stepHX, maxX: PORCH.stepHX + 0.1, minZ: PORCH.z1, maxZ: PORCH.stepZ },
    );
    // what stands on the deck (kgw_cabin's porch dressing per style: rocking chairs, ferns, Adirondack chairs and their
    // side table, the hammock across the left bay, the firewood by the door, the wash bucket)
    if (save.style === "florida") {
      circles.push({ x: -2.35, z: 3.55, r: 0.42 }, { x: 2.35, z: 3.55, r: 0.42 }, { x: -1.4, z: 4.15, r: 0.16 }, { x: 1.4, z: 4.15, r: 0.16 });
    } else if (save.style === "island") {
      circles.push({ x: 1.6, z: 3.7, r: 0.42 }, { x: 2.8, z: 3.72, r: 0.42 }, { x: 2.2, z: 4.12, r: 0.18 }, { x: -3.05, z: 3.0, r: 0.16 });
      boxes.push({ minX: -PORCH.endX, maxX: -0.85, minZ: PORCH.z0 + 0.1, maxZ: PORCH.railZ });
    } else {
      circles.push({ x: -2.3, z: 3.55, r: 0.42 }, { x: -1.4, z: 4.1, r: 0.13 });
      boxes.push({ minX: 1.6, maxX: 3.0, minZ: PORCH.z0, maxZ: 3.25 });
    }
    // the dock (its planks' tops at 0.355, posts at the edges, the lantern's on the last right one) or the island's
    // pier (its deck at pier.y + 0.03, the step at its foot a ramp up from the sand, posts every 2.4 m)
    if (islandStyle) {
      const p = ISLAND.pier, y = p.y + 0.03;
      walkways.push({ minX: p.x - 0.9, maxX: p.x + 0.9, minZ: p.z0, maxZ: p.z1 + 0.24, y });
      ramps.push({ minX: p.x - 0.8, maxX: p.x + 0.8, minZ: p.z0 - 0.7, maxZ: p.z0, axis: "z", y0: 0, y1: y });
      for (let z = p.z0 + 0.3; z <= p.z1; z += 2.4) for (const x of [-0.85, 0.85]) circles.push({ x: p.x + x, z, r: 0.1 });
      circles.push({ x: p.x + 0.85, z: p.z1 - 0.2, r: 0.06 });
    } else {
      const z0 = LAKE.cz - LAKE.rz - 1.4, z1 = LAKE.cz - LAKE.rz + 3.4;
      walkways.push({ minX: -0.85, maxX: 0.85, minZ: z0, maxZ: z1 + 0.26, y: 0.355 });
      for (const z of [z0 + 0.3, (z0 + z1) / 2, z1 - 0.2]) for (const x of [-0.8, 0.8]) circles.push({ x, z, r: 0.09 });
    }
    // P-WORLDS.KG16: the hunting stand's stump and its straw target
    circles.push({ x: HUNT_AT.x, z: HUNT_AT.z, r: 0.42 }, { x: HUNT_AT.x - 1.35, z: HUNT_AT.z - 0.25, r: 0.55 });
    // the fire pit's stone ring and benches
    for (const b of firePit.colliders) boxes.push({ minX: FIRE_AT.x + b.minX, maxX: FIRE_AT.x + b.maxX, minZ: FIRE_AT.z + b.minZ, maxZ: FIRE_AT.z + b.maxZ });
    // the trunks: a banyan's strands stand on trunkRing * 1.25 and are about 0.3 thick there, a palm's bole (the
    // buttress and ground roots are low enough to step over; the thin aerial roots stay out of the router's graph,
    // which routeRoam caps at 400 nodes, 8 for every circle)
    trunks.clear();
    const f = forest;
    if (f && islandStyle) for (const p of f.palms ?? []) trunks.set(p.tree, { x: p.base[0], z: p.base[2], r: 0.25 + 0.01 * p.top[1] });
    else if (f) for (const t of f.trees) trunks.set(t.index, { x: t.base[0], z: t.base[2], r: trunkRing(t.size) * 1.25 + 0.3 });
    circles.push(...trunks.values());
    // the land: the grass disk minus the lake, or the island above its waterline
    const land = islandStyle
      ? (x: number, z: number): boolean => islandShore(x, z) > 0.6
      : (x: number, z: number): boolean => Math.hypot(x, z - GROVE.cz) < GROVE.r && Math.hypot((x - LAKE.cx) / LAKE.rx, (z - LAKE.cz) / LAKE.rz) > 1.03;
    const cx = islandStyle ? ISLAND.cx : 0, cz = islandStyle ? ISLAND.cz : GROVE.cz, r = islandStyle ? ISLAND.radius : GROVE.r;
    return { land, boxes, circles, walkways, ramps, floors, bounds: { minX: cx - r, maxX: cx + r, minZ: cz - r, maxZ: cz + r } };
  }
  /** The world changed under the avatar: build it afresh on next use, and step the avatar clear when it now stands in
   *  something (a trunk grown where it was). */
  function roamChanged(): void {
    roam = null;
    if (mode !== "grove" || outdoor || climb || !avatar) return;
    const [x, z] = freeSpot(av.x, av.z);
    if (x !== av.x || z !== av.z) standAt(x, z, av.yaw);
  }
  /** The nearest point to (x, z) the avatar can stand on in the Grove (searched outward in rings), else the porch. */
  function freeSpot(x: number, z: number): [number, number] {
    const w = roamWorld();
    if (standable(w, x, z, BODY_R)) return [x, z];
    for (let r = 0.15; r <= 4; r += 0.15) for (let k = 0; k < 16; k++) {
      const a = (k / 16) * TAU, px = x + Math.sin(a) * r, pz = z + Math.cos(a) * r;
      if (standable(w, px, pz, BODY_R)) return [px, pz];
    }
    return [cabin.porchSpot.x, cabin.porchSpot.z];
  }
  /** Where a walk to the fire ends: behind its lake-side seat, out from the flames. */
  function fireStand(): [number, number] {
    const s = fireSeat().pos, dx = s[0] - FIRE_AT.x, dz = s[2] - FIRE_AT.z, d = Math.hypot(dx, dz) || 1;
    return freeSpot(FIRE_AT.x + (dx / d) * 2.9, FIRE_AT.z + (dz / d) * 2.9);
  }
  /** A tree's foot: out from its trunk toward the Grove's home camera (the side the climb goes up), clear of it. */
  function treeFoot(tree: number): [number, number] | null {
    roamWorld();
    const c = trunks.get(tree);
    if (!c) return null;
    const ox = HOME_POS.x - c.x, oz = HOME_POS.z - c.z, ol = Math.hypot(ox, oz) || 1, d = c.r + BODY_R + 0.12;
    return freeSpot(c.x + (ox / ol) * d, c.z + (oz / ol) * d);
  }
  /** Walk the Grove to (x, z) by routeRoam, then `then` on arrival; up from a seat, the dock or a tree first. False when
   *  not in the Grove or the goal cannot be reached. */
  function roamNow(x: number, z: number, then: (() => void) | null): boolean {
    if (mode !== "grove" || !avatar || carry) return false;
    if (outdoor || climb) {
      ev.onStand?.(); // the owner closes the activity's cards (and stands it up through goOut or climbStop)
      if (climb) stopClimbNow(false);
      standUpNow();
    }
    const path = routeRoam(roamWorld(), av.x, av.z, x, z, BODY_R);
    if (!path) return false;
    av.face = null; focused = null; route.length = 0; routeAt = 0;
    for (const v of path) route.push(v);
    if (route.length < 2) { av.walking = false; arrive = null; then?.(); return true; } // already there
    av.tx = route[0]!; av.tz = route[1]!; routeAt = 2; av.walking = true;
    arrive = then;
    return true;
  }
  /** Up from the seat, the dock's end or a perch, where it is (clear of the bench or the trunk); the camera comes to
   *  it when it is very near (a face close-up) or far off. */
  function standUpNow(): void {
    const o = outdoor;
    if (!o) return;
    outdoor = null;
    const [x, z] = freeSpot(o.x, o.z);
    standAt(x, z, o.yaw);
    pose("idle", "scan", 0.25);
    av.moving = false;
    if (mode !== "grove") return;
    followPose();
    const d = camera.position.distanceTo(followTarget);
    if (d < 3 || d > 16) flyTo(followPos, followTarget, 1.0);
  }
  /** A click on the fire pit or the dock: walk there, then the spot's action (the owner sits or fishes). */
  function walkToSpot(spot: KgwOutdoorSpot): void {
    if (spot !== "hunt" && outdoor && !climb && (spot === "fire") === atFire()) { ev.onOutdoor(spot); return; } // already there
    const fish = fishSpot().pos, stand = huntSpot().pos; // KG16: the hunting stand behind the cabin
    const [x, z] = spot === "fire" ? fireStand() : spot === "hunt" ? [stand[0], stand[2]] as const : [fish[0], fish[2]] as const;
    if (!roamNow(x, z, () => ev.onOutdoor(spot))) ev.onOutdoor(spot); // no way to walk there (the old way: straight there)
  }
  /** A click on a trunk: walk to its foot, then the climb (the owner starts it). */
  function walkToTree(tree: number): void {
    const foot = treeFoot(tree);
    if (!foot || !roamNow(foot[0], foot[1], () => ev.onTree?.(tree))) ev.onTree?.(tree);
  }
  const groundPlane = new THREE.Plane(new THREE.Vector3(0, 1, 0), 0), groundAt = new THREE.Vector3();
  /** A click on open ground in the Grove walks there (on a raised floor or the dock, to the point on it); one on the
   *  house walks to its door, then in. */
  function walkClick(): boolean {
    groundPlane.constant = 0;
    let hit = ray.ray.intersectPlane(groundPlane, groundAt);
    if (hit) {
      const y = groundY(roamWorld(), hit.x, hit.z);
      if (y > 0.01) { groundPlane.constant = -y; hit = ray.ray.intersectPlane(groundPlane, groundAt); }
    }
    const house = ray.intersectObject(cabin.group, true)[0];
    if (house && (!hit || house.distance < ray.ray.origin.distanceTo(hit))) {
      const p = house.point;
      if (p.x > -HX_FOOT && p.x < CABIN_WING_X && p.z > -HZ_FOOT && p.z < PORCH.z0) return roamNow(0, DOOR_Z - 0.05, () => throughDoor("cabin"));
      return roamNow(p.x, p.z, null);
    }
    if (!hit || ray.ray.origin.distanceTo(hit) > 150) return false;
    return roamNow(hit.x, hit.z, null);
  }
  /** Through the front door, in or out (the owner hears of the mode change). */
  function throughDoor(into: KgwMode): void {
    if (mode === into) return;
    setModeNow(into, true);
    ev.onMode?.(into);
  }

  // ---- the grove (rebuilt by setWorld)
  const grove = new THREE.Group();
  scene.add(grove);
  const groveGeos: THREE.BufferGeometry[] = [];
  const groveMats: THREE.Material[] = [];
  let forest: KgwForest | null = null;
  let eggs: KgwEgg[] = [];
  let leafIds: string[] = [];
  let leafMesh: THREE.InstancedMesh | null = null;
  let pickMesh: THREE.InstancedMesh | null = null;
  let halos: THREE.Points | null = null;
  let hints: THREE.Points | null = null;
  const veinMats: THREE.ShaderMaterial[] = [];
  let leafMat: THREE.ShaderMaterial | null = null;
  let hiVeins: THREE.Mesh | null = null;
  /** The leaf hiVeins was built for. */
  let hiFor: string | null = null;
  const revealed = new Map<string, { group: THREE.Group; part: KgwPart; glow: THREE.Points; base: THREE.Vector3; spin: number }>();
  let selected: string | null = null;
  let hovered: string | null = null;
  const owned = (): ReadonlySet<string> => new Set(Object.keys(save.owned));

  const hueColor = (kind: string, weight: number, out: THREE.Color): THREE.Color => {
    out.set(save.hue);
    if (save.byKind) {
      const hsl = { h: 0, s: 0, l: 0 };
      out.getHSL(hsl);
      out.setHSL((hsl.h + (hash01(kind, 3) - 0.5) * 0.36 + 1) % 1, Math.min(1, hsl.s * 1.05), hsl.l);
    }
    return out.multiplyScalar(0.95 + weight * 1.15);
  };

  const veinMaterial = (base: number, strength: number): THREE.ShaderMaterial => {
    const m = new THREE.ShaderMaterial({
      vertexShader: VEIN_VS, fragmentShader: VEIN_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { color: { value: new THREE.Color(save.hue).multiplyScalar(1.2) }, time: { value: 0 }, speed: { value: FLOW_SPEED[save.flow] }, base: { value: base }, strength: { value: strength }, fogDensity: daylight.u.fogDensity, glow: daylight.u.veinGlow },
    });
    veinMats.push(m);
    groveMats.push(m);
    return m;
  };

  let palms: KgwPalms | null = null; // P-WORLDS.KG6: the island's palms, rebuilt with the grove
  // P-WORLDS.KG11 (ADR-0716): an invisible cylinder per trunk takes the Grove's tree clicks (cheap to ray, unlike the
  // merged bark), tagged userData.kgwTree like the bark meshes
  const treePicks: THREE.Mesh[] = [];
  // the banyan foliage cards: their InstancedMesh, per instance (tree, x, y, z) in fours, and the ones the climb has
  // hidden (instance -> its matrix, put back when the view clears or the climb ends)
  let foliageMesh: THREE.InstancedMesh | null = null;
  const foliageTree: number[] = [];
  const foliageHidden = new Map<number, THREE.Matrix4>();
  const treePickG = keepG(new THREE.CylinderGeometry(1, 1, 1, 8).translate(0, 0.5, 0));
  const treePickM = keepM(new THREE.MeshBasicMaterial({ visible: false }));
  function treePick(tree: number, base: THREE.Vector3, top: THREE.Vector3, r: number): void {
    const m = new THREE.Mesh(treePickG, treePickM);
    const up = top.clone().sub(base);
    m.position.copy(base);
    m.quaternion.setFromUnitVectors(UP, up.clone().normalize());
    m.scale.set(r, up.length(), r);
    m.userData.kgwTree = tree;
    grove.add(m);
    treePicks.push(m);
  }
  const clearGrove = (): void => {
    treePicks.length = 0; // P-WORLDS.KG11 (they leave with grove.clear() below)
    stopClimbNow(false); // the climbed tree's graph and props belong to the old forest
    for (const r of revealed.values()) { r.part.dispose(); }
    revealed.clear();
    palms?.dispose(); palms = null; // KG6 (the vein material it was given is the grove's and goes below)
    grove.traverse((x) => { if (x instanceof THREE.InstancedMesh) x.dispose(); }); // frees their instance buffers
    grove.clear();
    for (const g of groveGeos) g.dispose();
    for (const m of groveMats) m.dispose();
    groveGeos.length = 0; groveMats.length = 0; veinMats.length = 0;
    leafMesh = pickMesh = null; halos = hints = null; leafMat = null; hiVeins = null; hiFor = null;
    foliageMesh = null; foliageTree.length = 0; foliageHidden.clear(); // P-WORLDS.KG11
    leafIds = [];
  };

  function buildGrove(f: KgwForest): void {
    clearGrove();
    // the flora's materials live with the scene (they are shared and rebuilt only with the cabin style), not the grove
    const bark = flora.bark, barkDeep = flora.bark;
    const T = o.tubular, R = o.radial;
    const limbR = (load: number): number => Math.min(0.62, 0.07 + 0.075 * Math.sqrt(load));
    const veinParts: THREE.BufferGeometry[] = [];
    const vineParts: THREE.BufferGeometry[] = [];
    let seedN = 0;
    // P-WORLDS.KG6 (ADR-0712): on the island the palms (trunks, fronds, coconuts, glowing lianas) replace every banyan
    // part below (bark, limbs, veins, vines, ground and prop roots, leaf cards, moss); the glowing leaves stay shared
    const banyan: Pick<KgwForest, "trees" | "limbs" | "veins" | "roots"> = islandStyle ? { trees: [], limbs: [], veins: [], roots: [] } : f;
    if (islandStyle) {
      palms = buildPalms(f, { tier: init.tier, tubular: T, radial: R, veinMaterial: veinMaterial(0.16, 1.9), hue: save.hue });
      grove.add(palms.group);
      // P-WORLDS.KG11: the palms merge into one mesh, so each trunk takes its clicks through its own pick
      for (const p of f.palms ?? []) treePick(p.tree, v3(p.base).setY(0), v3(p.top), 0.4 + 0.014 * p.top[1]);
    }
    for (const t of banyan.trees) {
      const parts: THREE.BufferGeometry[] = [];
      const base = v3(t.base), top = v3(t.top);
      // A banyan trunk is many fused roots: strands from a ring on the ground twisting up to the crown.
      const strands = 3 + Math.min(5, Math.floor(t.size / 9));
      const ringR = trunkRing(t.size);
      for (let s = 0; s < strands; s++) {
        const a = (s / strands) * TAU + hash01(`${t.root}s${s}`, 1) * 0.6;
        const pts = [
          new THREE.Vector3(base.x + Math.sin(a) * ringR * 1.25, -0.1, base.z + Math.cos(a) * ringR * 1.25),
          new THREE.Vector3(base.x + Math.sin(a + 0.5) * ringR * 0.75, top.y * 0.35, base.z + Math.cos(a + 0.5) * ringR * 0.75),
          new THREE.Vector3(base.x + Math.sin(a + 1.1) * ringR * 0.55, top.y * 0.72, base.z + Math.cos(a + 1.1) * ringR * 0.55),
          new THREE.Vector3(top.x + Math.sin(a + 1.6) * ringR * 0.35, top.y + 0.2, top.z + Math.cos(a + 1.6) * ringR * 0.35),
        ];
        parts.push(taperTube(new THREE.CatmullRomCurve3(pts), T + 4, R + 1, 0.42 + ringR * 0.18, 0.28 + ringR * 0.08, true));
        // the buttress root this strand grew from, snaking out over the ground
        const out = new THREE.Vector3(Math.sin(a), 0, Math.cos(a));
        const rootPts = [pts[0]!.clone().setY(0.25), pts[0]!.clone().addScaledVector(out, 1.4).setY(0.18), pts[0]!.clone().addScaledVector(out, 2.8 + hash01(`${t.root}r${s}`, 2) * 1.6).setY(-0.15)];
        parts.push(taperTube(new THREE.CatmullRomCurve3(rootPts), Math.max(4, T - 4), R, 0.3, 0.06, true));
      }
      for (const l of banyan.limbs) {
        if (l.tree !== t.index) continue;
        const a = v3(l.from), b = v3(l.to);
        const curve = limbCurve(a, b, 0.1);
        const r0 = limbR(l.load), r1 = Math.max(0.05, limbR(l.load) * 0.55);
        parts.push(taperTube(curve, T, R, r0, r1, true));
        // the vein: a thin luminous strand running along the limb's back (an enveloping sheath read as a neon band)
        const back = new THREE.CatmullRomCurve3(curve.points.map((pt, i, arr) => {
          const u = i / Math.max(1, arr.length - 1);
          return pt.clone().add(new THREE.Vector3(0, (r0 + (r1 - r0) * u) * 0.92, 0));
        }), false, "centripetal");
        veinParts.push(veinTube(back, T, 4, 0.03 + r0 * 0.06, 0.022, hash01(l.child, 9)));
      }
      for (const r of banyan.roots) {
        if (f.leaves.get(r.leaf)?.tree !== t.index) continue;
        // a banyan's aerial root: a thin, slightly wandering cord from the limb that thickens into a pillar where it
        // has rooted, then splays into a few short feet
        const a = v3(r.from), b = v3(r.to);
        const pts: THREE.Vector3[] = [];
        for (let i = 0; i <= 5; i++) {
          const u = i / 5;
          const w = Math.sin(u * Math.PI) * 0.35;
          pts.push(a.clone().lerp(b, u).add(new THREE.Vector3((hash01(r.leaf, 20 + i) - 0.5) * w, 0, (hash01(r.leaf, 30 + i) - 0.5) * w)));
        }
        const rootR = 0.07 + hash01(r.leaf, 5) * 0.06;
        parts.push(taperTube(new THREE.CatmullRomCurve3(pts), Math.max(6, T), Math.max(4, R - 2), 0.035, rootR, true));
        if (o.extras) for (let k = 0; k < 3; k++) {
          const ang = hash01(r.leaf, 40 + k) * TAU;
          const foot = b.clone().setY(0.35);
          const tip = b.clone().add(new THREE.Vector3(Math.sin(ang) * 0.55, -0.12, Math.cos(ang) * 0.55));
          parts.push(taperTube(new THREE.CatmullRomCurve3([foot, foot.clone().lerp(tip, 0.5).setY(0.12), tip]), 4, Math.max(3, R - 3), rootR * 0.8, 0.02, true));
        }
      }
      const merged = kit.merge(parts);
      parts.forEach((g) => g.dispose());
      if (merged) {
        groveGeos.push(merged);
        const mesh = new THREE.Mesh(merged, bark);
        if (o.extras) { const hull = kit.outline(mesh, 0.025); hull.renderOrder = -1; }
        mesh.traverse((x) => { x.userData.kgwTree = t.index; }); // P-WORLDS.KG11
        grove.add(mesh);
      }
      treePick(t.index, base.clone().setY(0), top, ringR * 0.9);
      seedN++;
    }
    // Veins between leaves that are not parent and child: vines within a tree, ground roots between trees.
    const pairs = new Map<string, number>();
    for (const v of banyan.veins) {
      if (v.kind === "limb") continue;
      const la = f.leaves.get(v.a)!, lb = f.leaves.get(v.b)!;
      if (v.kind === "vine") {
        const a = v3(la.pos), b = v3(lb.pos);
        const m = a.clone().lerp(b, 0.5);
        m.y -= a.distanceTo(b) * 0.22;
        const curve = new THREE.CatmullRomCurve3([a, a.clone().lerp(m, 0.5).setY(m.y * 0.4 + a.y * 0.6), m, b.clone().lerp(m, 0.5).setY(m.y * 0.4 + b.y * 0.6), b]);
        vineParts.push(taperTube(curve, T, Math.max(3, R - 2), 0.035, 0.035, true));
        veinParts.push(veinTube(curve, T, Math.max(3, R - 2), 0.06, 0.06, hash01(v.a + v.b, 9)));
        continue;
      }
      const ta = Math.min(la.tree, lb.tree), tb = Math.max(la.tree, lb.tree);
      const k = `${ta}:${tb}`;
      pairs.set(k, (pairs.get(k) ?? 0) + 1);
    }
    // One gnarled ground root per pair of trees, thicker for more shared edges, with a vein per edge.
    for (const [k, count] of pairs) {
      const [ta, tb] = k.split(":").map(Number) as [number, number];
      const A = v3(f.trees[ta]!.base), B = v3(f.trees[tb]!.base);
      const dir = B.clone().sub(A).setY(0).normalize();
      const a = A.clone().addScaledVector(dir, 1.2).setY(0.12), b = B.clone().addScaledVector(dir, -1.2).setY(0.12);
      const side = new THREE.Vector3(-dir.z, 0, dir.x);
      const pts: THREE.Vector3[] = [];
      // A root whose line would cross the house bends around it, on more points.
      let crosses = false;
      for (let k = 0; k <= 24 && !crosses; k++) crosses = houseQ(a.x + (b.x - a.x) * (k / 24), a.z + (b.z - a.z) * (k / 24)) < 1.15;
      const steps = crosses ? 16 : 6;
      for (let i = 0; i <= steps; i++) {
        const u = i / steps;
        const p = a.clone().lerp(b, u);
        p.addScaledVector(side, Math.sin(u * Math.PI * 2 + ta) * 1.1);
        p.y = 0.08 + Math.sin(u * Math.PI * 5 + tb) * 0.1 + (i % 3 === 1 ? 0.22 : 0);
        const q = houseQ(p.x, p.z);
        if (q < 1) {
          if (q < 1e-3) p.addScaledVector(side, HOUSE.rz);
          else { p.x = HOUSE.cx + (p.x - HOUSE.cx) / q; p.z = HOUSE.cz + (p.z - HOUSE.cz) / q; }
        }
        pts.push(p);
      }
      const curve = new THREE.CatmullRomCurve3(pts);
      const r = Math.min(0.32, 0.1 + 0.04 * count);
      vineParts.push(taperTube(curve, T * 3, R, r, r, true));
      // the veins run along the root's back, one thin strand per shared edge, side by side
      for (let i = 0; i < Math.min(count, 4); i++) {
        const off = (i - (Math.min(count, 4) - 1) / 2) * 0.07;
        const back = new THREE.CatmullRomCurve3(pts.map((p) => p.clone().addScaledVector(side, off).setY(p.y + r * 0.82)));
        veinParts.push(veinTube(back, T * 3, 4, 0.035, 0.035, hash01(`${k}#${i}`, 9)));
      }
    }
    const vines = kit.merge(vineParts);
    vineParts.forEach((g) => g.dispose());
    if (vines) { groveGeos.push(vines); grove.add(new THREE.Mesh(vines, barkDeep)); }
    const veinsG = kit.merge(veinParts);
    veinParts.forEach((g) => g.dispose());
    if (veinsG) {
      groveGeos.push(veinsG);
      const vm = new THREE.Mesh(veinsG, veinMaterial(0.16, 1.9));
      vm.renderOrder = 2;
      grove.add(vm);
    }

    // Foliage: banyan leaf clusters (alpha cards that sway, back-lit by the moon and warmed toward the cabin) along the
    // limbs and over each trunk's crown, never on a node leaf, so every glowing leaf stays in the open at a limb's tip.
    const all = [...f.leaves.values()];
    const perLimb = o.foliage + 2;
    const crownCards = init.tier === "minimal" ? 6 : 16;
    const foliage = new THREE.InstancedMesh(flora.leafGeometry, flora.leaves, Math.max(1, banyan.limbs.length * perLimb + banyan.trees.length * crownCards));
    const m4 = new THREE.Matrix4(), q = new THREE.Quaternion(), s = new THREE.Vector3(), p = new THREE.Vector3(), e = new THREE.Euler();
    let fi = 0;
    for (const l of banyan.limbs) {
      if (l.from === f.trees[l.tree]!.top) continue; // the crown root's own limb is the trunk's top
      const dx = l.to[0] - l.from[0], dz = l.to[2] - l.from[2];
      const yaw = Math.atan2(dx, dz);
      for (let k = 0; k < perLimb; k++) {
        const u = 0.2 + hash01(l.child, 50 + k) * 0.55;
        const a = hash01(l.child, 60 + k) * TAU, r = 0.1 + hash01(l.child, 65 + k) * 0.25;
        p.set(l.from[0] + dx * u + Math.sin(a) * r, l.from[1] + (l.to[1] - l.from[1]) * u + 0.05, l.from[2] + dz * u + Math.cos(a) * r);
        const sc = 0.75 + hash01(l.child, 80 + k) * 0.6;
        // the cluster leans out along its limb, a little to either side
        q.setFromEuler(e.set(0.35 + hash01(l.child, 90 + k) * 0.5, yaw + (hash01(l.child, 95 + k) - 0.5) * 1.6, (hash01(l.child, 97 + k) - 0.5) * 0.6, "YXZ"));
        foliageTree.push(l.tree, p.x, p.y, p.z);
        foliage.setMatrixAt(fi++, m4.compose(p, q, s.set(sc, sc, sc)));
      }
    }
    for (const t of banyan.trees) {
      for (let k = 0; k < crownCards; k++) {
        const a = (k / crownCards) * TAU + hash01(t.root, 130 + k), r = t.crown * (0.15 + hash01(t.root, 140 + k) * 0.35);
        p.set(t.top[0] + Math.sin(a) * r, t.top[1] + 0.4 + hash01(t.root, 150 + k) * 1.2, t.top[2] + Math.cos(a) * r);
        const sc = 1.1 + hash01(t.root, 160 + k) * 0.8;
        q.setFromEuler(e.set(0.25 + hash01(t.root, 170 + k) * 0.4, a, 0, "YXZ"));
        foliageTree.push(t.index, p.x, p.y, p.z);
        foliage.setMatrixAt(fi++, m4.compose(p, q, s.set(sc, sc, sc)));
      }
    }
    foliage.count = fi;
    grove.add(foliage);
    foliageMesh = foliage; // P-WORLDS.KG11: the climb hides the climbed tree's cards between the camera and the climber
    // Florida: Spanish moss hanging in grey-green beards from about a third of the limbs
    if (save.style === "florida" && init.tier !== "minimal") {
      const beardG = new THREE.ConeGeometry(0.11, 1, 5, 1, true).rotateX(Math.PI).translate(0, -0.5, 0);
      groveGeos.push(beardG);
      const mossMat = new THREE.MeshStandardMaterial({ color: "#5d6a58", roughness: 1, side: THREE.DoubleSide });
      groveMats.push(mossMat);
      const moss = new THREE.InstancedMesh(beardG, mossMat, Math.max(1, f.limbs.length));
      let mi = 0;
      for (const l of f.limbs) {
        if (l.from === f.trees[l.tree]!.top || hash01(l.child, 120) > 0.36) continue;
        const u = 0.3 + hash01(l.child, 121) * 0.4;
        p.set(l.from[0] + (l.to[0] - l.from[0]) * u, l.from[1] + (l.to[1] - l.from[1]) * u - 0.05, l.from[2] + (l.to[2] - l.from[2]) * u);
        const len = 0.7 + hash01(l.child, 122) * 1.1;
        q.setFromEuler(e.set((hash01(l.child, 123) - 0.5) * 0.15, hash01(l.child, 124) * TAU, 0));
        moss.setMatrixAt(mi++, m4.compose(p, q, s.set(1 + hash01(l.child, 125) * 0.6, len, 1)));
      }
      moss.count = mi;
      grove.add(moss);
    }

    // The leaves: one glowing leaf per node (instanced), a halo, and an invisible pick sphere.
    leafIds = all.map((l) => l.id);
    const leafShape = new THREE.Shape();
    leafShape.moveTo(0, 0);
    leafShape.bezierCurveTo(0.42, 0.22, 0.4, 0.78, 0, 1.15);
    leafShape.bezierCurveTo(-0.4, 0.78, -0.42, 0.22, 0, 0);
    const leafG = new THREE.ShapeGeometry(leafShape, 8);
    // uv.x across the blade (0..1), uv.y root to tip; a slight cup so it catches the light like a real leaf
    const lp = leafG.getAttribute("position"), luv = leafG.getAttribute("uv");
    for (let i = 0; i < lp.count; i++) {
      const x = lp.getX(i), y = lp.getY(i);
      luv.setXY(i, x / 0.84 + 0.5, y / 1.15);
      lp.setZ(i, x * x * 0.6);
    }
    leafG.translate(0, -0.1, 0);
    groveGeos.push(leafG);
    const n = all.length;
    const aPhase = new Float32Array(n), aColor = new Float32Array(n * 3), aState = new Float32Array(n);
    leafMat = new THREE.ShaderMaterial({ vertexShader: LEAF_VS, fragmentShader: LEAF_FS, side: THREE.DoubleSide, uniforms: { time: { value: 0 }, sway: { value: motion ? 1 : 0 }, fogDensity: daylight.u.fogDensity, fogColor: daylight.u.leafFog, glow: daylight.u.leafGlow } });
    groveMats.push(leafMat);
    leafMesh = new THREE.InstancedMesh(leafG, leafMat, Math.max(1, n));
    const pickG = new THREE.SphereGeometry(1, 6, 4);
    groveGeos.push(pickG);
    const pickMat = new THREE.MeshBasicMaterial({ visible: false });
    groveMats.push(pickMat);
    pickMesh = new THREE.InstancedMesh(pickG, pickMat, Math.max(1, n));
    const hp = new Float32Array(n * 3), hs = new Float32Array(n), hc = new Float32Array(n * 3), hph = new Float32Array(n);
    const c = new THREE.Color();
    all.forEach((l, i) => {
      const tree = f.trees[l.tree]!;
      const out = new THREE.Vector3(l.pos[0] - tree.base[0], 0, l.pos[2] - tree.base[2]);
      const yaw = out.lengthSq() > 1e-4 ? Math.atan2(out.x, out.z) : hash01(l.id, 2) * TAU;
      q.setFromEuler(e.set(-0.5 - hash01(l.id, 3) * 0.6, yaw + (hash01(l.id, 5) - 0.5) * 1.2, (hash01(l.id, 6) - 0.5) * 0.8, "YXZ"));
      const sc = 0.62 + l.weight * 0.8 + (l.depth === 0 ? 0.3 : 0);
      leafMesh!.setMatrixAt(i, m4.compose(p.set(l.pos[0], l.pos[1], l.pos[2]), q, s.set(sc, sc, sc)));
      pickMesh!.setMatrixAt(i, m4.compose(p, q.identity(), s.setScalar(Math.max(0.55, sc * 0.9))));
      aPhase[i] = hash01(l.id, 8) * TAU;
      hueColor(l.kind, l.weight, c);
      aColor.set([c.r, c.g, c.b], i * 3);
      aState[i] = l.trust === "quarantined" ? -1 : 0;
      hp.set(l.pos, i * 3);
      hs[i] = 0.7 + l.weight * 1.3;
      hc.set([c.r * 0.32, c.g * 0.32, c.b * 0.32], i * 3);
      hph[i] = hash01(l.id, 12);
    });
    leafG.setAttribute("aPhase", new THREE.InstancedBufferAttribute(aPhase, 1));
    leafG.setAttribute("aColor", new THREE.InstancedBufferAttribute(aColor, 3));
    leafG.setAttribute("aState", new THREE.InstancedBufferAttribute(aState, 1));
    leafMesh.count = n; pickMesh.count = n;
    leafMesh.frustumCulled = false;
    grove.add(leafMesh, pickMesh);
    const hg = new THREE.BufferGeometry();
    hg.setAttribute("position", new THREE.BufferAttribute(hp, 3));
    hg.setAttribute("aSize", new THREE.BufferAttribute(hs, 1));
    hg.setAttribute("aColor", new THREE.BufferAttribute(hc, 3));
    hg.setAttribute("aPhase", new THREE.BufferAttribute(hph, 1));
    groveGeos.push(hg);
    const hm = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, defines: { KGW_GAIN: "" },
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 0 }, drift: { value: 0 }, star: { value: 0 }, gain: daylight.u.haloGlow },
    });
    groveMats.push(hm);
    halos = new THREE.Points(hg, hm);
    halos.frustumCulled = false;
    grove.add(halos);
    buildHints();
    if (selected && f.leaves.has(selected)) focusLeafNow(selected, false); else selected = null;
  }

  /** A new glow color: leaves, halos, veins and the foliage's tint change in place (a color picker drag fires many). */
  function recolor(): void {
    if (!forest || !leafMesh || !halos) return;
    const lc = leafMesh.geometry.getAttribute("aColor") as THREE.InstancedBufferAttribute;
    const hc = halos.geometry.getAttribute("aColor") as THREE.BufferAttribute;
    const c = new THREE.Color();
    leafIds.forEach((id, i) => {
      const l = forest!.leaves.get(id)!;
      hueColor(l.kind, l.weight, c);
      lc.setXYZ(i, c.r, c.g, c.b);
      hc.setXYZ(i, c.r * 0.32, c.g * 0.32, c.b * 0.32);
    });
    lc.needsUpdate = true;
    hc.needsUpdate = true;
    for (const m of veinMats) (m.uniforms.color!.value as THREE.Color).set(save.hue).multiplyScalar(1.2);
    flora.setHue(save.hue);
  }

  /** Twinkles over the leaves that still hide something (when hints are on). */
  function buildHints(): void {
    if (hints) { grove.remove(hints); hints.geometry.dispose(); (hints.material as THREE.Material).dispose(); hints = null; }
    const have = owned();
    const open = eggs.filter((e) => !have.has(e.id) && !revealed.has(e.id));
    if (!open.length) return;
    const pos = new Float32Array(open.length * 3), size = new Float32Array(open.length), col = new Float32Array(open.length * 3), ph = new Float32Array(open.length);
    const c = new THREE.Color("#ffd772");
    open.forEach((e, i) => {
      pos.set(e.pos, i * 3);
      size[i] = e.rarity === "legendary" ? 1.1 : e.rarity === "rare" ? 0.85 : 0.65;
      const k = e.rarity === "legendary" ? 3.2 : 2.4;
      col.set([c.r * k, c.g * k, c.b * k], i * 3);
      ph[i] = hash01(e.id, 4);
    });
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(size, 1));
    g.setAttribute("aColor", new THREE.BufferAttribute(col, 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(ph, 1));
    const m = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 1 }, drift: { value: 0 }, star: { value: 1 } },
    });
    hints = new THREE.Points(g, m);
    hints.frustumCulled = false;
    hints.visible = save.hints;
    grove.add(hints);
  }

  const eggPickG = keepG(new THREE.SphereGeometry(0.75, 8, 6));
  const eggPickM = keepM(new THREE.MeshBasicMaterial({ visible: false }));

  /** Normalize a model: about `size` across, feet at y 0, centered. */
  const box = new THREE.Box3();
  const fit = (obj: THREE.Object3D, size: number): void => {
    obj.updateMatrixWorld(true);
    box.setFromObject(obj);
    if (box.isEmpty()) return;
    const dim = Math.max(box.max.x - box.min.x, box.max.y - box.min.y, box.max.z - box.min.z);
    const k = dim > 1e-4 ? size / dim : 1;
    obj.scale.multiplyScalar(k);
    obj.position.set(-((box.min.x + box.max.x) / 2) * k, -box.min.y * k, -((box.min.z + box.max.z) / 2) * k);
  };
  const itemModel = (item: string, size: number): { holder: THREE.Group; part: KgwPart } | null => {
    const part = init.items.build(item);
    if (!part) return null;
    const holder = new THREE.Group();
    const inner = new THREE.Group();
    inner.add(part.group);
    fit(inner, size);
    holder.add(inner);
    return { holder, part };
  };

  function revealEgg(e: KgwEgg): void {
    if (revealed.has(e.id) || owned().has(e.id)) return;
    const built = itemModel(e.item, 1.0);
    if (!built) return;
    const group = new THREE.Group();
    group.add(built.holder);
    built.holder.position.y = -0.4;
    group.position.set(e.pos[0], e.pos[1], e.pos[2]);
    // a generous invisible sphere around the find takes the click (a flat coin or a thin feather is a tiny target)
    const pick = new THREE.Mesh(eggPickG, eggPickM);
    pick.position.y = 0.1;
    group.add(pick);
    group.traverse((obj) => { obj.userData.kgwEgg = e.id; });
    const g = new THREE.BufferGeometry();
    g.setAttribute("position", new THREE.BufferAttribute(new Float32Array([0, 0.1, 0]), 3));
    g.setAttribute("aSize", new THREE.BufferAttribute(new Float32Array([e.rarity === "legendary" ? 3.8 : 2.8]), 1));
    const gc = new THREE.Color(e.rarity === "legendary" ? "#ffcf5a" : e.rarity === "rare" ? "#b9a2ff" : "#fff2c4").multiplyScalar(1.1);
    g.setAttribute("aColor", new THREE.BufferAttribute(new Float32Array([gc.r, gc.g, gc.b]), 3));
    g.setAttribute("aPhase", new THREE.BufferAttribute(new Float32Array([0]), 1));
    groveGeos.push(g);
    const gm = new THREE.ShaderMaterial({
      vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
      uniforms: { time: { value: 0 }, scale: { value: 600 }, blink: { value: 0 }, drift: { value: 0 }, star: { value: 1 } },
    });
    groveMats.push(gm);
    const glow = new THREE.Points(g, gm);
    glow.frustumCulled = false;
    group.add(glow);
    grove.add(group);
    revealed.set(e.id, { group, part: built.part, glow, base: group.position.clone(), spin: hash01(e.id, 3) * TAU });
    buildHints();
  }

  function dropRevealed(id: string): void {
    const r = revealed.get(id);
    if (!r) return;
    grove.remove(r.group);
    r.part.dispose();
    revealed.delete(id);
  }

  // ---- the selected leaf: brighter, its veins lit, its treasure shown; the hovered leaf a little brighter
  function highlight(id: string | null): void {
    if (!leafMesh || !forest) return;
    const st = leafMesh.geometry.getAttribute("aState") as THREE.InstancedBufferAttribute;
    for (let i = 0; i < leafIds.length; i++) {
      const l = forest.leaves.get(leafIds[i]!)!;
      st.setX(i, leafIds[i] === id ? 2 : leafIds[i] === hovered ? 1 : l.trust === "quarantined" ? -1 : 0);
    }
    st.needsUpdate = true;
    if (id === hiFor) return; // a hover change: the lit veins stay
    hiFor = id;
    if (hiVeins) {
      const m = hiVeins.material as THREE.ShaderMaterial;
      grove.remove(hiVeins); hiVeins.geometry.dispose(); m.dispose();
      veinMats.splice(veinMats.indexOf(m), 1);
      groveMats.splice(groveMats.indexOf(m), 1);
      hiVeins = null;
    }
    if (!id) return;
    const parts: THREE.BufferGeometry[] = [];
    for (const v of forest.veins) {
      if (v.a !== id && v.b !== id) continue;
      const a = v3(forest.leaves.get(v.a)!.pos), b = v3(forest.leaves.get(v.b)!.pos);
      parts.push(veinTube(limbCurve(a, b, v.kind === "limb" ? 0.1 : -0.18), o.tubular, 5, 0.06, 0.06, hash01(v.a + v.b, 9)));
    }
    const g = kit.merge(parts);
    parts.forEach((x) => x.dispose());
    if (!g) return;
    const m = veinMaterial(0.12, 1.7);
    hiVeins = new THREE.Mesh(g, m);
    hiVeins.renderOrder = 3;
    grove.add(hiVeins);
  }

  // ---- the camera's flights
  const fly = { on: false, t: 0, dur: 1.2, p0: new THREE.Vector3(), t0: new THREE.Vector3(), p1: new THREE.Vector3(), t1: new THREE.Vector3() };
  const flyTo = (pos: THREE.Vector3, target: THREE.Vector3, dur = 1.2): void => {
    follow.release(); // P-WORLDS.KG15: a scripted view; the next walk follows again
    fly.p0.copy(camera.position); fly.t0.copy(controls.target);
    fly.p1.copy(pos); fly.t1.copy(target);
    fly.t = 0; fly.dur = motion ? dur : 0.001; fly.on = true;
    controls.enabled = false;
  };
  const HOME_POS = new THREE.Vector3(10, 7.5, 36), HOME_TARGET = new THREE.Vector3(0, 3.2, 0);

  function focusLeafNow(id: string, flight: boolean): void {
    if (!forest) return;
    const l = forest.leaves.get(id);
    if (!l) return;
    selected = id;
    highlight(id);
    const tree = forest.trees[l.tree]!;
    const out = new THREE.Vector3(l.pos[0] - tree.base[0], 0, l.pos[2] - tree.base[2]);
    if (out.lengthSq() < 1e-4) out.set(-tree.base[0], 0, -tree.base[2]);
    out.normalize();
    const target = v3(l.pos);
    const pos = target.clone().addScaledVector(out, 7.5).add(new THREE.Vector3(0, 1.8, 0));
    if (flight) flyTo(pos, target, 1.4);
    const e = eggs.find((x) => x.leaf === id);
    if (e) revealEgg(e);
  }

  // ---- mode
  let mode: KgwMode = "grove";
  const CABIN_OFF = new THREE.Vector3(0, 5.2, 6.4);
  /** The station the camera frames (focusStation); the camera stops following the avatar meanwhile. */
  let focused: KgwStationId | null = null;
  /** `door`: the avatar walked through the front doorway (KG15): out of it, it stands on the porch at the doorway and
   *  the camera comes in behind it rather than flying home. */
  function setModeNow(next: KgwMode, door = false): void {
    if (next === mode) return;
    follow.release(); // P-WORLDS.KG15: the controls back before this mode sets its own limits
    mode = next;
    focused = null;
    endClimb(); // P-WORLDS.KG11
    harpOff(); // P-WORLDS.KG12
    outdoor = null; // P-WORLDS.KG7: a mode change brings the avatar home
    cabin.setCutaway(next === "cabin");
    if (next === "cabin") {
      selected = null; highlight(null);
      avatarHome();
      av.tz = cabin.doorInside.z - 1.4; av.walking = true;
      const t = new THREE.Vector3(av.x, cabin.floorY + 0.7, av.z - 0.8);
      flyTo(t.clone().add(CABIN_OFF), t, 1.3);
      controls.minDistance = 3; controls.maxDistance = 12;
      controls.minPolarAngle = 0.35; controls.maxPolarAngle = 1.15;
    } else {
      cancelPlaceNow();
      cabin.setChestOpen(false);
      controls.minDistance = 3; controls.maxDistance = 140;
      controls.minPolarAngle = 0; controls.maxPolarAngle = Math.PI * 0.47;
      if (door) {
        // out on the porch just past the doorway, on a few steps toward the porch's middle (a held key takes over)
        const x = Math.max(-0.3, Math.min(0.3, av.x));
        standAt(x, DOOR_Z + 0.06, 0);
        av.tz = cabin.porchSpot.z - 0.3; av.walking = true;
        followPose();
        flyTo(followPos, followTarget, 1.0);
      } else {
        avatarHome();
        flyTo(HOME_POS, HOME_TARGET, 1.3);
      }
    }
    // KG15: in the cabin, or out of its door on foot, the follow camera takes over once the flight lands (the walk is
    // already under way, so its first step would not engage it); the Grove button flies to the overview instead
    if (next === "cabin" || door) follow.engage();
  }

  // ---- placed items in the cabin
  const placedObjs = new Map<string, { holder: THREE.Group; part: KgwPart; item: string; at: KgwPlace }>();
  const syncPlaced = (): void => {
    for (const [uid, p] of placedObjs) {
      const want = save.owned[uid];
      if (want?.place && want.item === p.item && sameAt(want.place, p.at) && uid !== carry?.uid) continue;
      cabin.group.remove(p.holder);
      p.part.dispose();
      placedObjs.delete(uid);
    }
    for (const [uid, own] of Object.entries(save.owned)) {
      if (!own.place || placedObjs.has(uid) || uid === carry?.uid) continue;
      const built = itemModel(own.item, 0.42);
      if (!built) continue;
      built.holder.position.set(own.place.x, own.place.y, own.place.z);
      built.holder.rotation.y = own.place.r;
      built.holder.traverse((obj) => { obj.userData.kgwOwned = uid; });
      cabin.group.add(built.holder);
      placedObjs.set(uid, { holder: built.holder, part: built.part, item: own.item, at: own.place });
    }
    cabin.setChestGlow(Math.min(1, Object.values(save.owned).filter((x) => !x.place).length / 12));
  };
  const sameAt = (a: KgwPlace, b: KgwPlace): boolean => a.x === b.x && a.y === b.y && a.z === b.z && a.r === b.r && a.s === b.s;

  // ---- placing
  let carry: { uid: string; item: string; holder: THREE.Group; part: KgwPart; r: number; ok: boolean; at: KgwPlace | null } | null = null;
  const ringMat = keepM(new THREE.MeshBasicMaterial({ color: "#7dffb0", transparent: true, opacity: 0.85, toneMapped: false, depthWrite: false }));
  const ring = new THREE.Mesh(keepG(new THREE.RingGeometry(0.2, 0.26, 32).rotateX(-Math.PI / 2)), ringMat);
  ring.visible = false;
  ring.renderOrder = 4;
  scene.add(ring);
  function cancelPlaceNow(): void {
    if (!carry) return;
    scene.remove(carry.holder);
    carry.part.dispose();
    carry = null;
    ring.visible = false;
    syncPlaced();
  }

  // ---- picking
  const ray = new THREE.Raycaster();
  const ndc = new THREE.Vector2();
  const setNdc = (e: PointerEvent): void => {
    const r = canvas.getBoundingClientRect();
    ndc.set(((e.clientX - r.left) / r.width) * 2 - 1, -((e.clientY - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(ndc, camera);
  };
  const pickLeaf = (): string | null => {
    if (!pickMesh) return null;
    const hit = ray.intersectObject(pickMesh, false)[0];
    return hit && hit.instanceId !== undefined ? leafIds[hit.instanceId] ?? null : null;
  };
  const pickEgg = (): string | null => {
    for (const hit of ray.intersectObjects([...revealed.values()].map((r) => r.group), true)) if (typeof hit.object.userData.kgwEgg === "string") return hit.object.userData.kgwEgg;
    return null;
  };
  /** P-WORLDS.KG7: the fire pit or the dock under the ray (the Grove's two spots outside the cabin). */
  const pickOutdoor = (): KgwOutdoorSpot | null => {
    for (const h of ray.intersectObjects([firePit.group, island ? island.group : decor, huntStand], true)) {
      const s = h.object.userData.kgwOutdoor;
      if (s === "fire" || s === "fish" || s === "hunt") return s;
    }
    return null;
  };
  const pickSurface = (): { point: THREE.Vector3; kind: KgwSurfaceKind } | null => {
    // the front sills hide with the front wall in the Cabin's cutaway, so nothing may be set on them
    const hit = ray.intersectObjects(cabin.surfaces.filter((s) => !s.userData.kgwCutaway), false)[0];
    if (!hit) return null;
    return { point: cabin.group.worldToLocal(hit.point.clone()), kind: hit.object.userData.kgwSurface as KgwSurfaceKind };
  };

  /** The first chest, placed item or station under the ray in the cabin, unless something drawn and opaque (a wall, a
   *  piece of furniture) comes first: a frame on the far side of the wall between the rooms is not clicked through it. */
  const pickTagged = (): THREE.Object3D | null => {
    for (const h of ray.intersectObject(cabin.group, true)) {
      const u = h.object.userData;
      if (u.kgwChest || typeof u.kgwOwned === "string" || typeof u.kgwStation === "string") return h.object;
      const m = (h.object as THREE.Mesh).material;
      if (!m || Array.isArray(m) || !m.visible || m.transparent) continue;
      let shown = true;
      for (let p: THREE.Object3D | null = h.object; p && shown; p = p.parent) shown = p.visible; // the cutaway hides whole groups
      if (shown) return null;
    }
    return null;
  };
  let down: { x: number; y: number } | null = null;
  const onDown = (e: PointerEvent): void => { down = { x: e.clientX, y: e.clientY }; };
  const onUp = (e: PointerEvent): void => {
    const d = down; down = null;
    if (!d || Math.hypot(e.clientX - d.x, e.clientY - d.y) > 5 || e.button !== 0) return; // a drag turned the camera
    if (hunt.on) return; // P-WORLDS.KG16: while hunting the left button draws the bow (the hunt HUD)
    if (carry) {
      // resolve the spot under this very click (the hover pass runs per frame and may not have seen it yet)
      hoverAt = { x: e.clientX, y: e.clientY, dirty: true };
      updateHover();
      if (carry.ok && carry.at) { const at = carry.at, uid = carry.uid; cancelPlaceNow(); ev.onPlaced(uid, at); }
      return;
    }
    setNdc(e);
    if (mode === "grove") {
      const egg = pickEgg();
      if (egg) { ev.onEgg(egg); return; }
      const leaf = pickLeaf();
      // KG7, KG11, KG15: the fire pit, the dock and a trunk are walked to first; open ground (with no leaf open) walks
      if (!leaf) { const spot = pickOutdoor(); if (spot) { walkToSpot(spot); return; } }
      if (!leaf && ev.onTree) { const tree = pickTree(); if (tree !== null) { walkToTree(tree); return; } }
      if (!leaf && !selected && walkClick()) return;
      ev.onLeaf(leaf);
      return;
    }
    const tag = pickTagged()?.userData;
    if (tag?.kgwChest) { ev.onChest(); return; }
    if (typeof tag?.kgwOwned === "string") { ev.onItem(tag.kgwOwned); return; }
    if (typeof tag?.kgwStation === "string") { ev.onStation(tag.kgwStation as KgwStationId); return; }
    const s = pickSurface();
    if (s && s.kind === "floor") { av.face = null; focused = null; routeTo(s.point.x, s.point.z); }
  };
  let hoverAt = { x: 0, y: 0, dirty: false };
  const onMove = (e: PointerEvent): void => { hoverAt = { x: e.clientX, y: e.clientY, dirty: true }; };
  const onLeave = (): void => { if (hovered) { hovered = null; highlight(selected); } ev.onHover(null, 0, 0); };
  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointerup", onUp);
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerleave", onLeave);
  controls.addEventListener("start", () => { fly.on = false; controls.enabled = true; });
  // P-WORLDS.KG11: the climb's follow camera holds off while the user drags the view
  let orbiting = false;
  controls.addEventListener("start", () => { orbiting = true; });
  controls.addEventListener("end", () => { orbiting = false; });

  const updateHover = (): void => {
    if (!hoverAt.dirty) return;
    hoverAt.dirty = false;
    const r = canvas.getBoundingClientRect();
    ndc.set(((hoverAt.x - r.left) / r.width) * 2 - 1, -((hoverAt.y - r.top) / r.height) * 2 + 1);
    ray.setFromCamera(ndc, camera);
    if (carry) {
      const s = pickSurface();
      if (!s) { carry.ok = false; carry.at = null; ring.visible = false; carry.holder.visible = false; return; }
      const others = [...placedObjs.entries()].filter(([u]) => u !== carry!.uid).map(([, p]) => p.at);
      const at: KgwPlace = { x: s.point.x, y: s.point.y, z: s.point.z, r: carry.r, s: s.kind };
      carry.ok = canPlace(at, others, cabin.colliders);
      carry.at = at;
      carry.holder.visible = true;
      carry.holder.position.copy(cabin.group.localToWorld(s.point.clone()));
      carry.holder.rotation.y = carry.r;
      ring.visible = true;
      ring.position.copy(carry.holder.position).y += 0.01;
      ringMat.color.set(carry.ok ? "#7dffb0" : "#ff6b6b");
      canvas.style.cursor = carry.ok ? "copy" : "not-allowed";
      return;
    }
    if (mode !== "grove") {
      canvas.style.cursor = pickTagged() ? "pointer" : "default";
      return;
    }
    if (hunt.on) { canvas.style.cursor = "none"; return; } // P-WORLDS.KG16: the hunt HUD draws the reticle
    const egg = pickEgg();
    const leaf = egg ? null : pickLeaf();
    canvas.style.cursor = egg || leaf || pickOutdoor() || (ev.onTree && pickTree() !== null) ? "pointer" : "grab";
    if (leaf !== hovered) { hovered = leaf; highlight(selected); }
    ev.onHover(leaf, hoverAt.x, hoverAt.y);
  };

  /** P-WORLDS.KG11: the tree whose trunk pick is under the ray, or null. */
  const pickTree = (): number | null => {
    const t = ray.intersectObjects(treePicks, false)[0]?.object.userData.kgwTree;
    return typeof t === "number" ? t : null;
  };

  // ---- P-WORLDS.KG11 (ADR-0716): climbing a tree of the Grove
  // The climb's own group holds a ring at the next node, a brighter tube over the next segment, and the tree's
  // uncollected treasures and tackle caches at their leaves (each with a soft glow, plus a sparkle shown with the
  // climb-sense perk). It is freed whole when the climb ends.
  const CLIMB_HUE = new THREE.Color("#ffe08a");
  function endClimb(): void {
    const c = climb;
    if (!c) return;
    climb = null;
    climbIn.up = climbIn.down = climbIn.left = climbIn.right = false;
    restoreCrown();
    scene.remove(c.group);
    for (const p of c.props) p.part?.dispose();
    c.lit.geometry.dispose();
    for (const g of c.geos) g.dispose();
    for (const m of c.mats) m.dispose();
  }
  /** Down from the tree: on its feet at the tree's foot (KG15; the porch when the tree is gone), the camera coming to
   *  it (when `flyCam`). */
  function stopClimbNow(flyCam: boolean): void {
    if (!climb) return;
    const tree = climb.g.tree;
    endClimb();
    outdoor = null;
    const foot = mode === "grove" ? treeFoot(tree) : null;
    const t = foot ? trunks.get(tree) : undefined;
    if (foot) standAt(foot[0], foot[1], t ? Math.atan2(foot[0] - t.x, foot[1] - t.z) : av.yaw); else avatarHome();
    pose("idle", "scan", 0.25);
    av.moving = false;
    if (flyCam && mode === "grove") { followPose(); flyTo(followPos, followTarget, 1.2); }
  }
  /** Which props show: treasures not yet owned, caches not yet found; the sparkles only with the perk. */
  function syncClimbProps(): void {
    if (!climb) return;
    const have = owned();
    for (const p of climb.props) {
      p.obj.visible = p.egg ? !have.has(p.key) && !revealed.has(p.key) : !cachesFound.has(p.key);
      p.sparkle.visible = climbSenseOn;
    }
  }
  function startClimbNow(tree: number): void {
    if (!forest || !forest.trees[tree]) return;
    cancelPlaceNow();
    if (mode !== "grove") setModeNow("grove");
    endClimb();
    const f = forest;
    const g = climbGraph(f, tree);
    const group = new THREE.Group();
    group.name = "kgw-climb";
    const geos: THREE.BufferGeometry[] = [], mats: THREE.Material[] = [];
    const glow = (star: number): THREE.ShaderMaterial => {
      const m = new THREE.ShaderMaterial({
        vertexShader: GLOW_VS, fragmentShader: GLOW_FS, transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
        uniforms: { time: { value: 0 }, scale: { value: Math.max(1, host.clientHeight) * renderer.getPixelRatio() * 0.55 }, blink: { value: star }, drift: { value: 0 }, star: { value: star } },
      });
      mats.push(m);
      return m;
    };
    const softM = glow(0), sparkM = glow(1); // a steady soft glow; a twinkling star (the climb-sense sparkle)
    const point = (size: number, color: THREE.Color, m: THREE.ShaderMaterial, phase: number): THREE.Points => {
      const pg = new THREE.BufferGeometry();
      pg.setAttribute("position", new THREE.BufferAttribute(new Float32Array([0, 0.05, 0]), 3));
      pg.setAttribute("aSize", new THREE.BufferAttribute(new Float32Array([size]), 1));
      pg.setAttribute("aColor", new THREE.BufferAttribute(new Float32Array([color.r, color.g, color.b]), 3));
      pg.setAttribute("aPhase", new THREE.BufferAttribute(new Float32Array([phase]), 1));
      geos.push(pg);
      const pts = new THREE.Points(pg, m);
      pts.frustumCulled = false;
      return pts;
    };
    const props: NonNullable<typeof climb>["props"] = [];
    const addProp = (egg: boolean, key: string, at: Vec3, obj: THREE.Object3D, part: KgwPart | null, color: THREE.Color): void => {
      const holder = new THREE.Group();
      holder.position.set(at[0], at[1] - 0.3, at[2]);
      holder.add(obj);
      holder.add(point(1.4, color.clone().multiplyScalar(0.55), softM, hash01(key, 2)));
      const sparkle = point(2.6, color.clone().multiplyScalar(2.6), sparkM, hash01(key, 3));
      holder.add(sparkle);
      group.add(holder);
      props.push({ egg, key, obj: holder, sparkle, part });
    };
    // the tree's treasures, small, at their leaves (one already revealed in the grove shows there instead)
    for (const e of eggs) {
      if (f.leaves.get(e.leaf)?.tree !== tree) continue;
      const built = itemModel(e.item, 0.32);
      if (!built) continue;
      addProp(true, e.id, e.pos, built.holder, built.part, new THREE.Color(e.rarity === "legendary" ? "#ffcf5a" : e.rarity === "rare" ? "#b9a2ff" : "#fff2c4"));
    }
    // its tackle cache: a tackle box for a lure pack, a rod tube for a rod
    const cacheMat = new THREE.MeshStandardMaterial({ vertexColors: true, roughness: 0.55, metalness: 0.1, emissive: new THREE.Color(0x3a2a10) });
    mats.push(cacheMat);
    for (const c of tackleCaches(f).values()) {
      const leaf = c.tree === tree ? f.leaves.get(c.leaf) : undefined;
      if (!leaf) continue;
      const cg = cacheGeometry(c.kind, init.tier);
      geos.push(cg);
      const mesh = new THREE.Mesh(cg, cacheMat);
      mesh.rotation.y = hash01(c.leaf, 7) * TAU;
      addProp(false, c.leaf, leaf.pos, mesh, null, new THREE.Color(c.kind === "rod" ? "#9fe6ff" : "#ffd28a"));
    }
    // the next node's ring and the next segment's glow
    const ringMat = new THREE.MeshBasicMaterial({ color: CLIMB_HUE.clone().multiplyScalar(1.6), transparent: true, opacity: 0.85, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false });
    const litMat = new THREE.MeshBasicMaterial({ color: CLIMB_HUE.clone().multiplyScalar(1.3), transparent: true, opacity: 0.5, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false });
    mats.push(ringMat, litMat);
    const ringG = new THREE.TorusGeometry(0.42, 0.035, 6, 28).rotateX(Math.PI / 2);
    geos.push(ringG);
    const ringMesh = new THREE.Mesh(ringG, ringMat);
    ringMesh.renderOrder = 4;
    const lit = new THREE.Mesh(new THREE.BufferGeometry(), litMat);
    lit.renderOrder = 3;
    group.add(ringMesh, lit);
    scene.add(group);
    climb = { g, s: startClimb(g), group, geos, mats, ring: ringMesh, lit, litKey: "", litMat, glowMats: [softM, sparkM], props };
    climbIn.up = climbIn.down = climbIn.left = climbIn.right = false;
    syncClimbProps();
    outdoor = { x: 0, y: 0, z: 0, yaw: 0, act: "scan" };
    av.moving = false;
    pose("idle", "scan", 0.3);
    placeClimber(1);
    const { pos, target } = climbCamera();
    flyTo(pos, target, 1.2);
  }
  /** The avatar on the climb: on the trunk's camera side facing it, or on top of a limb facing along it. */
  function placeClimber(dt: number): void {
    const c = climb, f = forest;
    if (!c || !f || !outdoor) return;
    const p = climbPos(c.g, c.s);
    const tr = f.trees[c.g.tree];
    const nf = c.g.nodes.get(c.s.from)?.pos, nt = c.g.nodes.get(c.s.to)?.pos;
    const trunk = c.s.from === c.g.root || c.s.to === c.g.root;
    let x = p[0], y = p[1], z = p[2], yaw = outdoor.yaw;
    if (trunk && tr) {
      // out from the trunk's axis toward the Grove's home camera, by the trunk's girth at this height
      const ox = HOME_POS.x - tr.base[0], oz = HOME_POS.z - tr.base[2], ol = Math.hypot(ox, oz) || 1;
      const u = Math.min(1, Math.max(0, p[1] / Math.max(0.1, tr.top[1])));
      const ringR = trunkRing(tr.size);
      const r = islandStyle ? 0.35 + 0.014 * tr.top[1] * (1 - 0.4 * u) : ringR * (1.1 - 0.75 * u) + 0.15;
      x += (ox / ol) * r; z += (oz / ol) * r;
      yaw = Math.atan2(-ox, -oz);
    } else {
      y += 0.12; // standing on the limb, not inside it
      if (nf && nt) {
        let dx = nt[0] - nf[0], dz = nt[2] - nf[2];
        if (climbIn.down && !climbIn.up) { dx = -dx; dz = -dz; }
        if (Math.hypot(dx, dz) > 0.05) yaw = Math.atan2(dx, dz);
      }
    }
    const act: MiniActivity = c.s.moving ? "dash" : "scan";
    if (act !== outdoor.act || c.s.moving !== av.moving) {
      av.moving = c.s.moving;
      pose(c.s.moving ? "working" : "idle", act, c.s.moving ? 0.7 : 0.3);
    }
    outdoor = { x, y, z, yaw: turn(outdoor.yaw, yaw, dt * 8), act };
    placeAvatar();
  }
  /** Outside the climbed tree's crown, on the side facing the Grove's home camera (max(6 m, crown + 3 m) from the trunk's
   *  axis) and 2.2 m above the climber, looking at its chest. */
  const climbCamPos = new THREE.Vector3(), climbCamTarget = new THREE.Vector3(); // reused every frame
  function climbCamera(): { pos: THREE.Vector3; target: THREE.Vector3 } {
    const at = outdoor ?? { x: 0, y: 0, z: 0, yaw: 0 };
    const target = climbCamTarget.set(at.x, at.y + 0.9, at.z);
    const tr = climb && forest ? forest.trees[climb.g.tree] : undefined;
    if (!tr) return { pos: climbCamPos.set(at.x - Math.sin(at.yaw) * 6, at.y + 2.2, at.z - Math.cos(at.yaw) * 6), target };
    const ox = HOME_POS.x - tr.base[0], oz = HOME_POS.z - tr.base[2], ol = Math.hypot(ox, oz) || 1;
    const d = Math.max(6, tr.crown + 3);
    return { pos: climbCamPos.set(tr.base[0] + (ox / ol) * d, at.y + 2.2, tr.base[2] + (oz / ol) * d), target };
  }
  /** Hide the climbed tree's foliage cards within 2.5 m of the camera's line to the climber (their matrices kept and
   *  put back as the line moves off them or the climb ends); checked at most every 0.15 s. */
  let cutAt = 0;
  const cutM = new THREE.Matrix4().makeScale(0, 0, 0), cutP = new THREE.Vector3(), cutQ = new THREE.Vector3(), cutR = new THREE.Vector3();
  function cutCrown(tree: number, a: THREE.Vector3, b: THREE.Vector3): void {
    const fm = foliageMesh;
    const now = performance.now() / 1000;
    if (!fm || now - cutAt < 0.15) return;
    cutAt = now;
    const ab = cutQ.copy(b).sub(a), len2 = Math.max(1e-6, ab.lengthSq());
    let changed = false;
    for (let i = 0; i * 4 < foliageTree.length; i++) {
      if (foliageTree[i * 4] !== tree) continue;
      cutP.set(foliageTree[i * 4 + 1]!, foliageTree[i * 4 + 2]!, foliageTree[i * 4 + 3]!);
      const u = Math.min(1, Math.max(0, cutR.copy(cutP).sub(a).dot(ab) / len2));
      const near = cutP.distanceTo(cutR.copy(a).addScaledVector(ab, u)) < 2.5;
      const kept = foliageHidden.get(i);
      if (near && !kept) {
        const m = new THREE.Matrix4();
        fm.getMatrixAt(i, m);
        foliageHidden.set(i, m);
        fm.setMatrixAt(i, cutM);
        changed = true;
      } else if (!near && kept) {
        fm.setMatrixAt(i, kept);
        foliageHidden.delete(i);
        changed = true;
      }
    }
    if (changed) fm.instanceMatrix.needsUpdate = true;
  }
  function restoreCrown(): void {
    const fm = foliageMesh;
    if (fm && foliageHidden.size) {
      for (const [i, m] of foliageHidden) fm.setMatrixAt(i, m);
      fm.instanceMatrix.needsUpdate = true;
    }
    foliageHidden.clear();
  }
  /** The next segment's glow and the ring at the node it leads to. */
  function climbGlow(t: number): void {
    const c = climb;
    if (!c) return;
    const ch = climbChoices(c.g, c.s);
    const at = c.s.t >= 0.5 ? c.s.to : c.s.from;
    const pick = ch.length ? ch[((c.s.choice % ch.length) + ch.length) % ch.length] : undefined;
    const [a, b] = c.s.moving || !pick ? [c.s.from, c.s.to] : [at, pick];
    const key = `${a}>${b}`;
    if (key !== c.litKey) {
      c.litKey = key;
      const pa = c.g.nodes.get(a)?.pos, pb = c.g.nodes.get(b)?.pos;
      c.lit.geometry.dispose();
      if (pa && pb && a !== b) {
        const A = v3(pa), B = v3(pb);
        const curve = a === c.g.root || b === c.g.root ? new THREE.CatmullRomCurve3([A, B]) : limbCurve(A, B, 0.1);
        c.lit.geometry = new THREE.TubeGeometry(curve, 16, 0.07, 6, false);
        c.ring.position.copy(B);
        c.lit.visible = c.ring.visible = true;
      } else {
        c.lit.geometry = new THREE.BufferGeometry();
        c.lit.visible = c.ring.visible = false;
      }
    }
    const pulse = motion ? 0.5 + 0.5 * Math.sin(t * 3.2) : 0.6;
    c.ring.scale.setScalar(0.9 + 0.2 * pulse);
    c.litMat.opacity = 0.35 + 0.3 * pulse;
    for (const m of c.glowMats) m.uniforms.time!.value = t;
  }
  /** One frame of the climb: step it, place the climber, glow the way, follow with the camera, then report. */
  function stepClimb(dt: number, t: number): void {
    const c = climb;
    if (!c) return;
    const r = climbStep(c.g, c.s, { up: climbIn.up, down: climbIn.down, left: climbIn.left, right: climbIn.right }, dt);
    climbIn.left = climbIn.right = false; // edges: used once
    c.s = r.state;
    placeClimber(dt);
    climbGlow(t);
    for (const p of c.props) p.part?.update(t, dt, motion);
    const { pos, target } = climbCamera();
    if (!fly.on && !orbiting) { // the user's own drag wins while it lasts
      const k = Math.min(1, dt * 2.5);
      camera.position.lerp(pos, k);
      controls.target.lerp(target, k);
    }
    cutCrown(c.g.tree, camera.position, target);
    for (const e of r.ev) ev.onClimb?.(e, r.at); // last: a handler may end the climb
  }

  // ---- P-WORLDS.KG12 (ADR-0717): the harmonica by the campfire
  // The harmonica is a scene mesh placed every frame at the seated avatar's mouth (harmonicaFit's point, smoothed),
  // turned with the avatar's yaw so the holes face the lips and hole 1 is on the player's left. harpNote slides it
  // along its length so the played hole is at the mouth and starts a breath pulse: the figure leans in on a blow and
  // back on a draw by a hair (its group pitched about its seat), the harmonica bobs, the figure's intensity lifts. The
  // cameras: "face" flies in front of the face, framing the head and shoulders with the mouth 30% down the stage (the
  // harmonica panel covers its lower part; the target then keeps to the face while the user's angle stays, and a small
  // warm light follows the fire's heat on it), "fire" back to the seat's view, "orbit" a slow pendulum sweep 6 m out
  // and 2.5 m up, side-on to the player so it and the fire stand side by side (from behind the player the flames sit
  // right behind it and it reads as sitting in them), on whichever side keeps clear of the house.
  const HARP_SEAT_R = 3.2; // the seats are 2.1 m from the fire's middle
  const ORBIT_R = 6, ORBIT_Y = 2.5, ORBIT_PERIOD = 80;
  /** The face close-up: the mouth this far above the stage's middle in NDC (0.4: 30% down from the top). */
  const MOUTH_NDC = 0.4;
  const harpP = new THREE.Vector3(), harpQ = new THREE.Vector3(), harpR = new THREE.Vector3(); // reused every frame

  /** Seated at the fire pit (the Grove, not climbing): the only place the harmonica and its cameras work. */
  function atFire(): boolean {
    return !!outdoor && !climb && mode === "grove" && Math.hypot(outdoor.x - FIRE_AT.x, outdoor.z - FIRE_AT.z) < HARP_SEAT_R;
  }
  /** The fire pit's lake-side seat facing the flames, with a camera three-quarter behind it (spot("fire")). */
  function fireSeat(): { pos: Vec3; yaw: number; camera: { from: Vec3; to: Vec3 } } {
    const seat = firePit.seats.reduce((a, b) => (b.z > a.z ? b : a), firePit.seats[0] ?? new THREE.Vector3(0, 0.45, 1.6));
    const w = seat.clone().add(FIRE_AT);
    const back = new THREE.Vector3(seat.x, 0, seat.z).normalize(), side = new THREE.Vector3(back.z, 0, -back.x);
    // seated on the bench top; the camera three-quarter behind and to the side, so the flames are not hidden behind
    // the sitter and the lit cabin is in the frame
    const mid = w.clone().lerp(FIRE_AT, 0.45);
    return {
      pos: [w.x, Math.max(0, seat.y - 0.08), w.z], yaw: Math.atan2(-seat.x, -seat.z),
      camera: { from: [w.x + back.x * 2.6 + side.x * 3.0, 2.3, w.z + back.z * 2.6 + side.z * 3.0], to: [mid.x, 0.75, mid.z] },
    };
  }
  /** The end of the dock (KG6: of the island's pier) facing the water, with a camera that frames it from behind
   *  (spot("fish")). */
  function fishSpot(): { pos: Vec3; yaw: number; camera: { from: Vec3; to: Vec3 } } {
    if (islandStyle) { // KG6: the end of the pier into the bay
      const p = ISLAND.pier, z = p.z1 - 0.45, y = p.y + 0.03;
      return { pos: [p.x + 0.3, y, z], yaw: 0, camera: { from: [p.x - 1.6, y + 2.3, z - 3.6], to: [p.x + 0.6, ISLAND.seaY, z + 4] } };
    }
    const z = LAKE.cz - LAKE.rz + 3.05; // the dock's far end (its planks run to cz - rz + 3.4)
    return { pos: [0.3, 0.355, z], yaw: 0, camera: { from: [-1.6, 2.6, z - 3.6], to: [0.6, 0.2, z + 4] } };
  }
  /** A point in the seated figure's frame (x its left, y up, z forward), the figure leaning forward by `tilt`, in the
   *  world. */
  function harpWorld(lx: number, ly: number, lz: number, tilt: number, out: THREE.Vector3): THREE.Vector3 {
    const a = outdoor;
    if (!a) return out.set(lx, ly, lz);
    const c = Math.cos(tilt), s = Math.sin(tilt);
    const y = ly * c - lz * s, z = ly * s + lz * c;
    const cy = Math.cos(a.yaw), sy = Math.sin(a.yaw);
    return out.set(a.x + lx * cy + z * sy, a.y + y, a.z - lx * sy + z * cy);
  }
  /** Measures the figure in its pose now (against its standing height); false when there is nothing to measure. */
  function harpMeasure(): boolean {
    if (!avatar) return false;
    // P-WORLDS.KG13: without this figure's forearms and hands (at the mouth they would widen the face; the upper arms
    // stay, the shoulders are what the neck is found against)
    const rig = harp.arms && harp.armsFor === avatar ? harp.arms : null;
    const arms = rig ? [rig.l.el, rig.r.el] : [];
    // the neck is searched from a little under the shoulders up (in the figure's frame: its yaw and a small lean)
    let fromY: number | undefined;
    if (rig) {
      avatar.group.updateMatrixWorld(true);
      const base = avatar.group.getWorldPosition(harpTmpA).y;
      const sh = (rig.l.sh.getWorldPosition(harpTmpB).y + rig.r.sh.getWorldPosition(harpTmpB).y) / 2;
      fromY = sh - base - 0.06 * (harp.standH > 0 ? harp.standH : 1);
    }
    // the mouth: where a world's face kit painted it, else from the head joint when the silhouette misled, else the
    // silhouette's neck
    // (a four-legged creature with no painted face: its snout, when its head reaches well ahead of its body)
    const hStand = harp.standH > 0 ? harp.standH : 1;
    const painted = faceMouth(avatar.group) ?? (!rig && harp.armsFor === avatar ? snoutMouth(avatar.group, 0.35 * hStand) : null);
    const mouthAt = painted?.y
      ?? (rig && harp.rigMouth ? rigMouthY(avatar.group, rig, harp.standH > 0 ? harp.standH : 1) ?? undefined : undefined);
    let f = harmonicaFit(avatar.group, harp.standH > 0 ? harp.standH : undefined, arms, fromY, mouthAt);
    if (!f) return false;
    // a painted mouth also says where across and how far forward (a head turned on its body, a snout)
    if (painted) {
      // the comb's front at the lips, out along where the mouth looks (1.4 cm ahead of the center at scale 1, pressed
      // in a few millimeters)
      const out = 0.01 * f.scale;
      f = { ...f, x: painted.x + Math.sin(painted.yaw) * out, z: painted.z + Math.cos(painted.yaw) * out };
    }
    harp.yawTo = painted?.yaw ?? 0;
    // what stands in front of the mouth (a map held up to the chest) is put away with the hands' props, for as long
    // as they hold (gathered over the measures: once put away it no longer shows to be found)
    if (rig) for (const o of faceOccluders(avatar.group, rig, { x: f.x, y: f.mouthY, z: f.z }, f.faceW)) if (!harp.props.includes(o)) harp.props.push(o);
    harp.fit = f;
    if (!harp.atSet) { harp.at.set(f.x, f.mouthY, f.z); harp.atSet = true; }
    return true;
  }
  /** The close-up comes nearer than the Grove's 3 m minimum and a little under the mouth's level; the mode's limits
   *  come back once a flight away from it lands (a clamp mid-flight would jump the camera). */
  function harpControls(face: boolean): void {
    if (face === harp.ctl) return;
    harp.ctl = face;
    controls.minDistance = face ? 0.25 : 3;
    controls.maxPolarAngle = face ? Math.PI * 0.56 : mode === "cabin" ? 1.15 : Math.PI * 0.47;
  }
  /** The face close-up, in front of the face (the avatar's forward, a little to its left): far enough that the stage
   *  shows the whole head and the shoulders (6 face widths tall, or the mouth to the shoulders in the 22% of the stage
   *  under the mouth that the panel leaves), from a little under the eyes, pitched down so the mouth lands MOUTH_NDC
   *  above the stage's middle. */
  function faceShot(pos: THREE.Vector3, target: THREE.Vector3): boolean {
    const f = harp.fit;
    if (!f || !harp.atSet) return false;
    const tn = Math.tan(THREE.MathUtils.degToRad(camera.fov) / 2);
    // (KG13: and the whole head above the mouth in the 30% of the stage over it: a goat's horns, a tall hat)
    // (a creature that plays hands-free, its head anywhere on its body, is framed whole)
    const creature = harp.armsFor === avatar && !harp.arms;
    const view = Math.max(6 * f.faceW, (f.mouthY - f.shoulderY) / 0.22, (f.top - harp.at.y) / 0.28, creature ? 1.1 * f.height : 0);
    // (KG13: in front of the face where it looks, a head turned on its body included)
    const side = 0.22 + harp.yawTo;
    // (KG13) never inside the figure: in front of the farthest it reaches forward at the head's height
    const clear = (Math.max(0, f.reach - harp.at.z) + 0.25 * f.faceW) / Math.max(0.3, Math.cos(side));
    const d = Math.max(clear, Math.min(1.6 * f.height, Math.max(0.25 * f.height, view / (2 * tn))));
    const camY = harp.at.y + 0.18 * f.faceW;
    const pitch = Math.atan(MOUTH_NDC * tn) + Math.atan2(camY - harp.at.y, d);
    harpWorld(harp.at.x + Math.sin(side) * d, camY, harp.at.z + Math.cos(side) * d, 0, pos);
    harpWorld(harp.at.x, camY - d * Math.tan(pitch), harp.at.z, 0, target);
    return true;
  }
  /** Where the orbit swings: square to the line from the fire to the player (either side), as wide as the house
   *  allows (it never comes within 1.15 of the house's ellipse). */
  function orbitPlan(): void {
    const a = outdoor;
    const seat = a ? Math.atan2(a.x - FIRE_AT.x, a.z - FIRE_AT.z) : 0;
    // the widest clear swing wins, then the more clearance; with nothing clear, the clearest side stands still
    let best = { a0: seat + Math.PI / 2, swing: 0, score: -Infinity };
    for (const a0 of [seat + Math.PI / 2, seat - Math.PI / 2]) {
      for (const swing of [0.7, 0.45, 0.2, 0]) {
        let clear = Infinity;
        for (let k = -4; k <= 4; k++) {
          const ang = a0 + (swing * k) / 4;
          clear = Math.min(clear, houseQ(FIRE_AT.x + Math.sin(ang) * ORBIT_R, FIRE_AT.z + Math.cos(ang) * ORBIT_R));
        }
        const ok = clear >= 1.15;
        const score = (ok ? 10 + swing : 0) + 0.01 * Math.min(clear, 5);
        if (score > best.score) best = { a0, swing: ok ? swing : 0, score };
      }
    }
    harp.orbitA = best.a0;
    harp.orbitSwing = best.swing;
  }
  /** The orbit at time `t`, looking between the fire and the player. */
  function orbitShot(t: number, pos: THREE.Vector3, target: THREE.Vector3): void {
    const a = harp.orbitA + harp.orbitSwing * Math.sin((TAU * t) / ORBIT_PERIOD);
    pos.set(FIRE_AT.x + Math.sin(a) * ORBIT_R, ORBIT_Y, FIRE_AT.z + Math.cos(a) * ORBIT_R);
    target.copy(FIRE_AT);
    if (outdoor) target.lerp(harpR.set(outdoor.x, 0, outdoor.z), 0.5);
    target.y = 0.8;
  }
  function ensureHarpMesh(): THREE.Mesh {
    if (harpMesh) return harpMesh;
    // group 0 the chrome covers, marks, screws and reed plates; group 1 the wooden comb
    const metal = keepM(new THREE.MeshStandardMaterial({ vertexColors: true, metalness: 0.8, roughness: 0.3 }));
    const wood = keepM(new THREE.MeshStandardMaterial({ vertexColors: true, metalness: 0, roughness: 0.62 }));
    const m = new THREE.Mesh(keepG(harmonicaGeometry(init.tier)), [metal, wood]);
    m.name = "kgw-harmonica";
    m.visible = false;
    scene.add(m);
    harpMesh = m;
    return m;
  }
  /** The fire's warmth on the face in the close-up (made once, at the first close-up; dark otherwise). */
  function ensureHarpLight(): THREE.PointLight {
    if (harpLight) return harpLight;
    const l = new THREE.PointLight(0xff9a4a, 0, 2, 2);
    l.name = "kgw-harmonica-warm";
    scene.add(l);
    harpLight = l;
    return l;
  }
  /** Everything off: the harmonica hidden, no camera mode, the figure upright (the camera limits follow on landing). */
  function harpOff(): void {
    harp.on = false; harp.cam = null; harp.hole = null; harp.pulse = 0;
    harp.fit = null; harp.atSet = false;
    if (harpMesh) harpMesh.visible = false;
    if (harpLight) harpLight.intensity = 0;
    if (avatar) avatar.group.rotation.x = 0;
  }
  /** One frame: re-measure now and then, slide and pulse, place the harmonica and the warm light, keep the camera. */
  function stepHarp(dt: number, t: number): void {
    if (harp.ctl && harp.cam !== "face" && !fly.on) harpControls(false);
    if (!harp.on && !harp.cam) return;
    if (!avatar || !atFire()) { harpOff(); return; }
    if (harp.on || harp.cam === "face") {
      harp.fitIn -= dt;
      if (harp.fitIn <= 0 || !harp.fit) { harp.fitIn = 0.5; harpMeasure(); }
    }
    const f = harp.fit;
    if (f) harp.at.lerp(harpQ.set(f.x, f.mouthY, f.z), motion ? Math.min(1, dt * 6) : 1);
    harp.pulse = motion ? harp.pulse * Math.exp(-dt / 0.3) : 0;
    harp.slide += (harp.slideTo - harp.slide) * (motion ? Math.min(1, dt * 14) : 1);
    const tilt = harp.on ? harp.dir * 0.022 * harp.pulse : 0;
    avatar.group.rotation.order = "YXZ"; // the lean about the figure's own x, after its yaw
    avatar.group.rotation.x = tilt;
    if (harp.on && f) {
      const m = ensureHarpMesh();
      // the hole played sits at the mouth: the harmonica's x runs to the figure's right (it faces the figure)
      // (KG13: turned with a face that looks aside, sliding along its own length)
      harp.yaw += (harp.yawTo - harp.yaw) * (motion ? Math.min(1, dt * 4) : 1);
      const sx = harp.slide * f.scale;
      harpWorld(harp.at.x + Math.cos(harp.yaw) * sx, harp.at.y + 0.0012 * f.scale * harp.pulse, harp.at.z - Math.sin(harp.yaw) * sx, tilt, m.position);
      m.rotation.set(-tilt, (outdoor?.yaw ?? 0) + Math.PI + harp.yaw, 0, "YXZ");
      m.scale.setScalar(f.scale);
      m.visible = true;
    } else if (harpMesh) harpMesh.visible = false;
    const warmTo = firePit.lit ? 1 : 0;
    harp.warm = motion ? harp.warm + (warmTo - harp.warm) * Math.min(1, dt / 0.8) : warmTo;
    if (harp.cam === "face" && f) {
      // in front of the face and below it, where the fire is (the avatar faces the flames), flickering with them
      const l = ensureHarpLight(), fw = f.faceW;
      const flick = motion ? 0.88 + 0.08 * Math.sin(t * 11.3) + 0.04 * Math.sin(t * 17.9 + 1.3) : 1;
      // (KG13: level with the face and softer, so a white coat under it does not blow out)
      harpWorld(harp.at.x, harp.at.y - 0.35 * fw, harp.at.z + 3 * fw, 0, l.position);
      l.distance = 6 * fw;
      l.intensity = 0.12 * harp.warm * flick * (fw / 0.12) ** 2;
    } else if (harpLight) harpLight.intensity = 0;
    if (fly.on || orbiting) return; // a flight or the user's own drag wins while it lasts
    if (harp.cam === "face" && faceShot(harpP, harpQ)) {
      // the target keeps to the face and the camera moves with it, so the user's angle stays; a distance far off the
      // shot's (a zoom, a flight cut short) eases back to it
      const k = Math.min(1, dt * 3);
      const want = harpP.distanceTo(harpQ), now = camera.position.distanceTo(controls.target);
      harpR.copy(harpQ).sub(controls.target).multiplyScalar(k);
      controls.target.add(harpR);
      camera.position.add(harpR);
      if (now > 1.5 * want || now < 0.6 * want) camera.position.lerp(harpP, k);
    } else if (harp.cam === "orbit") {
      if (motion) harp.orbitT += dt;
      orbitShot(harp.orbitT, harpP, harpQ);
      const k = Math.min(1, dt * 1.5);
      camera.position.lerp(harpP, k);
      controls.target.lerp(harpQ, k);
    }
  }
  // P-WORLDS.KG13: the hands on the harmonica. After the figure sets its pose each frame, both arms reach (two-bone
  // IK, kgw_harmonica_hold) for the harmonica's ends where it is now (0.42 of its length out from the middle, a quarter
  // of its height under it and toward the face), each end to the nearer shoulder, the elbows down, out and a little
  // back, the wrists cupped toward it; the grip blends in and out over 0.35 s from the figure's own pose.
  const handA = new THREE.Vector3(), handB = new THREE.Vector3(), handAx = new THREE.Vector3(), handAz = new THREE.Vector3();
  const shL = new THREE.Vector3(), shR = new THREE.Vector3(), handPole = new THREE.Vector3();
  const figFwd = new THREE.Vector3(), figLeft = new THREE.Vector3();
  /** One arm toward `target` (`sh` its shoulder's world point); the hand's gap to the target. */
  function holdArm(arm: ArmChain, target: THREE.Vector3, sh: THREE.Vector3, center: THREE.Vector3): number {
    handPole.copy(sh).addScaledVector(figLeft, arm.side * 0.7 * arm.upper).addScaledVector(figFwd, -0.2 * arm.upper);
    handPole.y -= arm.upper;
    const gap = solveArm(arm, target, handPole, harp.grip);
    cupHand(arm, center, harp.grip);
    return gap;
  }
  /** What the hands carried, shown again. */
  function propsBack(): void {
    for (const p of harp.hidden) p.visible = true;
    harp.hidden.length = 0;
  }
  function stepHands(dt: number): void {
    harp.held = false;
    harp.handGap = -1;
    // P-WORLDS.KG16: the same hands hold the food being eaten by the fire and, while hunting, the bow (the left at its
    // grip, the right at the nock)
    const kind = hunt.on && huntGfx?.bow.visible ? "bow" : eat.on && eat.obj ? "eat" : "harp";
    const rig = harp.arms, m: THREE.Object3D | null = kind === "bow" ? huntGfx!.bow : kind === "eat" ? eat.obj : harpMesh;
    if (!rig || !avatar || harp.armsFor !== avatar || !m) { harp.grip = 0; propsBack(); return; }
    if (kind !== "bow" && !atFire()) { // gone from the fire: let go at once (the arms must not reach back for it)
      if (harp.grip > 0) { cupHand(rig.l, m.position, 0); cupHand(rig.r, m.position, 0); }
      harp.grip = 0;
      propsBack();
      return;
    }
    const want = kind !== "harp" || (harp.on && m.visible) ? 1 : 0, was = harp.grip;
    harp.grip = !motion ? want : want > was ? Math.min(want, was + dt / 0.35) : Math.max(want, was - dt / 0.35);
    if (harp.grip <= 0) {
      if (was > 0) { cupHand(rig.l, m.position, 0); cupHand(rig.r, m.position, 0); } // the wrists their own again
      propsBack();
      return;
    }
    // the hands set down what they carry (every frame: a figure may show its props again in its own update)
    for (const p of harp.props) if (p.visible) { p.visible = false; if (!harp.hidden.includes(p)) harp.hidden.push(p); }
    if (kind === "bow") {
      huntGfx!.bowGrip(handA);
      huntGfx!.bowNock(handB);
    } else {
      // the harmonica's (or the food's) ends, where it is this frame (its last place while it is put away)
      const len = kind === "eat" ? eat.len * m.scale.x : HARMONICA_SIZE.x * m.scale.x;
      const hh = kind === "eat" ? eat.hh * m.scale.x : HARMONICA_SIZE.y * m.scale.x;
      handAx.set(1, 0, 0).applyQuaternion(m.quaternion);
      handAz.set(0, 0, 1).applyQuaternion(m.quaternion); // the holes' side: toward the face
      handA.copy(m.position).addScaledVector(handAx, 0.42 * len).addScaledVector(handAz, 0.25 * hh);
      handB.copy(m.position).addScaledVector(handAx, -0.42 * len).addScaledVector(handAz, 0.25 * hh);
      handA.y -= 0.25 * hh;
      handB.y -= 0.25 * hh;
    }
    // the figure's forward (+z) and left (+x) in the world
    avatar.group.updateMatrixWorld();
    figFwd.setFromMatrixColumn(avatar.group.matrixWorld, 2).setY(0).normalize();
    figLeft.setFromMatrixColumn(avatar.group.matrixWorld, 0).setY(0).normalize();
    rig.l.sh.getWorldPosition(shL);
    rig.r.sh.getWorldPosition(shR);
    const swap = shL.distanceTo(handA) + shR.distanceTo(handB) > shL.distanceTo(handB) + shR.distanceTo(handA);
    // limbs that fall short of the harmonica's ends by more than 60% of their own length (a bird's wings, stubby
    // flippers) do not try: the figure plays it hands-free, its own pose untouched; arms a little short stretch to it
    const reachL = rig.l.upper + rig.l.fore, reachR = rig.r.upper + rig.r.fore;
    const shortBy = Math.max((shL.distanceTo(swap ? handB : handA) - reachL) / reachL, (shR.distanceTo(swap ? handA : handB) - reachR) / reachR);
    if (shortBy > 0.6) {
      cupHand(rig.l, m.position, 0); cupHand(rig.r, m.position, 0);
      // KG16: the bow out of reach for a moment (a sharp turn) lets go; the arms stay found for the next frame
      if (kind === "bow") { harp.grip = 0; propsBack(); return; }
      harp.arms = null; harp.grip = 0;
      propsBack();
      if (harp.cam === "face") faceCamNow("face"); // now a hands-free creature: the close-up frames it whole
      return;
    }
    const gl = holdArm(rig.l, swap ? handB : handA, shL, m.position);
    const gr = holdArm(rig.r, swap ? handA : handB, shR, m.position);
    harp.handGap = Math.max(gl, gr);
    harp.held = harp.grip >= 0.999;
  }
  /** P-WORLDS.KG13: the figure's arms, found once per avatar (for the harmonica in its seated pose; KG16: or standing,
   *  for the bow), the shoulders under the mouth. */
  function acquireArms(): void {
    if (!avatar || harp.armsFor === avatar) return;
    harp.armsFor = avatar;
    const h = harp.standH > 0 ? harp.standH : harp.fit?.height ?? 0;
    // a seated figure whose waist read as a neck has its "mouth" under its shoulders: look again without that
    // limit and, with arms found, measure the face from the shoulders up
    harp.arms = findArms(avatar.group, h, harp.fit?.mouthY);
    harp.rigMouth = false;
    if (!harp.arms) {
      harp.arms = findArms(avatar.group, h);
      harp.rigMouth = !!harp.arms; // the silhouette's "neck" was under the shoulders: the head joint finds the mouth
    }
    harp.props = harp.arms ? [...handProps(harp.arms.l), ...handProps(harp.arms.r)] : [];
    if (harp.arms) { harp.atSet = false; harpMeasure(); }
  }

  // ---- P-WORLDS.KG16 (ADR-0721): eating by the fire and the bow while hunting
  const eatQ = new THREE.Vector3();
  /** One frame of eating: the food at the mouth (where the harmonica would be, a little lower and out), turned across
   *  the face, a bite every EAT_S / EAT_BITES (a lean in, then shorter by a bite); gone at the end. */
  function stepEat(dt: number): void {
    const o = eat.obj;
    if (!eat.on || !o) return;
    if (!avatar || !atFire()) { eatOff(); return; }
    eat.t += dt;
    eat.fitIn -= dt;
    if (eat.fitIn <= 0 || !harp.fit) { eat.fitIn = 0.5; harpMeasure(); }
    const f = harp.fit;
    if (!f) return;
    harp.at.lerp(eatQ.set(f.x, f.mouthY, f.z), motion ? Math.min(1, dt * 6) : 1);
    const p = Math.min(1, eat.t / EAT_S), steps = p * EAT_BITES;
    const bites = Math.min(EAT_BITES, Math.floor(steps + 0.3));
    const lean = motion ? Math.max(0, Math.sin(Math.min(1, (steps % 1) / 0.3) * Math.PI)) : 0;
    o.scale.set(eat.base * (1 - (0.78 * bites) / EAT_BITES), eat.base, eat.base);
    harpWorld(harp.at.x, harp.at.y - 0.25 * eat.hh * eat.base, harp.at.z + 0.5 * eat.hh * eat.base + (1 - lean) * 0.35 * f.faceW, 0, o.position);
    o.rotation.set(0, (outdoor?.yaw ?? 0) + Math.PI + harp.yaw, 0, "YXZ");
    o.visible = true;
    if (avatar) { avatar.group.rotation.order = "YXZ"; avatar.group.rotation.x = 0.05 * lean; }
    if (p >= 1) eatOff();
  }
  function eatOff(): void {
    const o = eat.obj;
    eat.on = false; eat.obj = null; eat.t = 0;
    if (o) {
      scene.remove(o);
      // the spit's food frees its own geometry and material (its ink outline's material is the kit's, shared)
      for (const c of o.children) (c.userData.dispose as (() => void) | undefined)?.();
    }
    if (avatar) avatar.group.rotation.x = 0;
  }
  const bowE = new THREE.Euler(0, 0, 0, "YXZ"), bowAt = new THREE.Vector3();
  /** One frame of the hunt: the avatar turns to the aim while it stands (the walk keys still walk it), the bow in front
   *  of its chest along the aim, held by the hands (stepHands), drawn by `hunt.draw`. */
  function stepHuntPose(dt: number): void {
    const g = huntGfx;
    if (!hunt.on || !g || !avatar) return;
    // the arms are looked for again (a few times, half a second apart) when the first look came mid-step
    if (!harp.arms && hunt.armTries < 6 && (hunt.armT -= dt) <= 0) { hunt.armT = 0.5; hunt.armTries++; harp.armsFor = null; acquireArms(); }
    if (!av.walking) av.yaw = turn(av.yaw, hunt.yaw, dt * 9);
    const h = harp.standH > 0 ? harp.standH : 1.1, s = h / 1.1;
    const fx = Math.sin(av.yaw), fz = Math.cos(av.yaw);
    // the bow out in front at shoulder height, a little to the left (within the arms' reach: the KG13 hold lets go of
    // what is farther than 1.6 arm lengths), pitched with the aim and canted a few degrees
    const fit = harp.fit, shY = fit ? fit.shoulderY : 0.56 * h, fw = fit ? fit.faceW : 0.12 * s;
    const out = Math.max(0.16 * s, 1.7 * fw), side = 0.45 * fw;
    bowAt.set(av.x + fx * out + fz * side, av.y + shY + 0.25 * fw, av.z + fz * out - fx * side);
    g.bow.position.copy(bowAt);
    const pitch = Math.asin(Math.max(-0.6, Math.min(0.6, hunt.dir.y)));
    bowE.set(-pitch, av.yaw, 0.12, "YXZ");
    g.bow.quaternion.setFromEuler(bowE);
    g.bow.scale.setScalar(0.55 * s);
    g.setDraw(hunt.draw);
    g.bow.visible = true;
  }
  function faceCamNow(m: KgwHarpCam): void {
    if (!avatar || !atFire()) return;
    if (m === "face") {
      // measured now (from any camera, the orbit included), the shot from the fresh fit
      harp.atSet = false;
      if (!harpMeasure() || !faceShot(harpP, harpQ)) return;
      harp.fitIn = 0.5;
      ensureHarpLight();
      harp.cam = "face";
      harpControls(true);
      flyTo(harpP, harpQ, 1.3);
      return;
    }
    harp.cam = m;
    if (m === "fire") {
      const s = fireSeat();
      flyTo(v3(s.camera.from), v3(s.camera.to), 1.2);
      return;
    }
    harp.orbitT = 0;
    orbitPlan();
    orbitShot(0, harpP, harpQ);
    flyTo(harpP, harpQ, 2.2);
  }

  // ---- post
  let composer: EffectComposer | null = null;
  let bloom: UnrealBloomPass | null = null;
  let grade: ShaderPass | null = null;
  if (o.bloom) {
    composer = new EffectComposer(renderer);
    composer.addPass(new RenderPass(scene, camera));
    bloom = new UnrealBloomPass(new THREE.Vector2(256, 256), 0.6, 0.5, 0.86);
    composer.addPass(bloom);
    composer.addPass(new OutputPass());
    grade = new ShaderPass(GRADE_SHADER);
    grade.uniforms.grain!.value = o.extras ? 0.018 : 0;
    composer.addPass(grade);
  }

  // ---- P-WORLDS.KG17 (ADR-0732): the time of day. The save's choice (auto: the local clock, looked at again every
  // TIME_CHECK_S while drawing) picks the day or the night; kgw_daylight_gfx turned the sky, lights, fog, exposure,
  // environment and glow when it changed, and this turns the rest: the bloom, the fireflies, the mist, the cabin's warm
  // light on the flora and its windows, the lake's fog and the island's sea and mountains. Listeners (onTimeOfDay) hear
  // every change of the choice or of day and night.
  const TIME_CHECK_S = 20;
  let timeCheckAt = 0;
  const timeListeners = new Set<(t: KgwTimeOfDay) => void>();
  const warmNight = warmColor.clone();
  function syncTime(force = false): void {
    if (!daylight.set(isDay(Date.now(), save.time)) && !force) return;
    const l = daylight.look();
    if (bloom) { bloom.strength = l.bloom.strength; bloom.radius = l.bloom.radius; bloom.threshold = l.bloom.threshold; }
    if (grade) grade.uniforms.sat!.value = l.saturation;
    fireflies.pts.visible = save.fireflies && l.fireflies;
    mist.visible = l.mist > 0;
    mistMat.uniforms.strength!.value = l.mist;
    (mistMat.uniforms.color!.value as THREE.Color).set(l.mistColor);
    warmColor.copy(warmNight).multiplyScalar(l.warm);
    flora.setLights(moonDir, warmPos, warmColor);
    cabin.setDaylight(l.day);
    treelineMat.color.set(l.treeline);
    lake?.setFog(fog.color, l.fogDensity);
    island?.setSky({ day: l.day ? 1 : 0, horizon: skyHorizon, zenith: skyZenith, fog: fog.color, fogDensity: l.fogDensity });
    const t: KgwTimeOfDay = { mode: save.time, day: l.day };
    for (const f of timeListeners) f(t);
  }

  // ---- size
  // the pixel ratio for the load level (setLoad), times the CSS zoom on the view (the browser build's text zoom lays
  // the canvas out smaller and scales it up; this keeps it drawn at the screen's own resolution)
  const basePixelRatio = renderer.getPixelRatio();
  let loadLevel: KgwLoadLevel = 0;
  const resize = (): void => {
    const w = Math.max(1, host.clientWidth), h = Math.max(1, host.clientHeight);
    const pr = (loadLevel === 0 ? basePixelRatio : Math.min(basePixelRatio, loadLevel === 1 ? 1 : 0.75)) * cssZoom(host);
    if (renderer.getPixelRatio() !== pr) renderer.setPixelRatio(pr);
    renderer.setSize(w, h, false);
    canvas.style.width = "100%";
    canvas.style.height = "100%";
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    composer?.setSize(w, h);
    const scale = h * renderer.getPixelRatio() * 0.55;
    fireflies.mat.uniforms.scale!.value = scale;
    for (const m of groveMats) if (m instanceof THREE.ShaderMaterial && m.uniforms.scale) m.uniforms.scale.value = scale;
  };
  const ro = new ResizeObserver(() => resize());
  ro.observe(host);
  resize();

  // ---- the loop
  let raf = 0, last = performance.now(), acc = 0, frames = 0, lost = false;
  let frameMs = 1000 / o.fps; // P-WORLDS.KG8: setLoad lowers the cap while the machine is busy
  const t0 = performance.now();
  const tmpV = new THREE.Vector3();
  const flyEase = (t: number): number => (t < 0.5 ? 4 * t * t * t : 1 - Math.pow(-2 * t + 2, 3) / 2);
  let walkFx = 0, walkFz = 0, walkRun = false;
  const camFwd = new THREE.Vector3(), camRight = new THREE.Vector3();

  /** One frame of the walker, in either mode (KG15: the Grove on kgw_roam, the cabin on its colliders): the keys or the
   *  route, the ground height, the doorway, the gait's step, the figure's activity; then the walk's action on arrival. */
  function stepAvatar(dt: number): void {
    if (!avatar) return;
    if (outdoor) { // P-WORLDS.KG7: sitting by the fire, fishing or climbing
      if (settle && (settle.t += dt) >= SETTLE_S) settle = null;
      gaitRest(); placeAvatar(); return;
    }
    const x0 = av.x, z0 = av.z, yaw0 = av.yaw;
    let moving = false, wantX = 0, wantZ = 0;
    if (!carry && (walkFx || walkFz)) {
      camera.getWorldDirection(camFwd).setY(0).normalize();
      camRight.set(-camFwd.z, 0, camFwd.x);
      const dx = camFwd.x * walkFx + camRight.x * walkFz, dz = camFwd.z * walkFx + camRight.z * walkFz;
      const len = Math.hypot(dx, dz) || 1;
      wantX = dx / len; wantZ = dz / len;
      av.tx = av.x + wantX * 0.5; av.tz = av.z + wantZ * 0.5; av.walking = true;
      av.face = null; route.length = 0; routeAt = 0; focused = null; arrive = null;
    }
    const keyed = wantX !== 0 || wantZ !== 0;
    // P-WORLDS.KG16 (ADR-0721): a clicked walk runs while more than 3 m of its route remain and slows to a walk over
    // the last 1.2 m; the keys run only with Shift
    const runTo = keyed ? (walkRun ? 1 : 0) : av.walking ? Math.max(0, Math.min(1, (routeLeft() - ROUTE_WALK_M) / ROUTE_EASE_M)) : 0;
    av.run += (runTo - av.run) * (motion ? Math.min(1, dt * 4) : 1);
    let then: (() => void) | null = null;
    if (av.walking) {
      if (!keyed) { wantX = av.tx - av.x; wantZ = av.tz - av.z; }
      const speed = gait.speeds.walk + (gait.speeds.run - gait.speeds.walk) * av.run;
      const s = stepToward(av.x, av.z, av.tx, av.tz, speed, dt);
      const [x, z] = mode === "cabin" ? resolveBody(s.x, s.z, BODY_R, cabin.bounds, cabin.colliders) : moveRoam(roamWorld(), av.x, av.z, s.x, s.z, BODY_R);
      moving = Math.hypot(x - av.x, z - av.z) > 1e-4;
      av.x = x; av.z = z;
      if (s.heading !== null && moving) av.yaw = turn(av.yaw, s.heading, dt * 8);
      if (s.arrived && routeAt + 1 < route.length) { // on to the next waypoint
        av.tx = route[routeAt]!; av.tz = route[routeAt + 1]!; routeAt += 2;
        moving = true;
      } else if (s.arrived || !moving) {
        // the walk's action (KG15) on arrival, or stuck within half a meter of the goal on the last leg
        if (arrive && (s.arrived || (routeAt >= route.length && Math.hypot(av.tx - av.x, av.tz - av.z) < 0.5))) then = arrive;
        arrive = null;
        av.walking = false;
        route.length = 0; routeAt = 0;
        if (!s.arrived) av.face = null; // stuck short of the spot: do not turn to a station it did not reach
      }
    }
    if (!av.walking && av.face !== null) { // turn to the station
      av.yaw = turn(av.yaw, av.face, dt * 8);
      if (Math.abs(((av.face - av.yaw + Math.PI) % TAU + TAU) % TAU - Math.PI) < 1e-3) av.face = null;
    }
    // P-WORLDS.KG15: the ground underfoot (the porch, its steps, the dock), eased over a step so it reads as stepping
    const gy = mode === "cabin" ? cabin.floorY : groundY(roamWorld(), av.x, av.z);
    av.y = !motion || Math.abs(gy - av.y) > 1 ? gy : av.y + (gy - av.y) * Math.min(1, dt * 12);
    // the front doorway: heading in on the porch at the wall, or heading out at the cabin's front wall
    const want = Math.hypot(wantX, wantZ);
    let door: KgwMode | null = null;
    if (want > 1e-6 && Math.abs(av.x) < DOOR_HX) {
      if (mode === "grove" && av.z > PORCH.z0 && av.z < DOOR_Z && wantZ < -0.5 * want) door = "cabin";
      else if (mode === "cabin" && !carry && av.z > cabin.bounds.maxZ - 0.06 && wantZ > 0.5 * want) door = "grove";
    }
    // the gait steps by the ground covered; turning in place, by a quarter of the turn's arc at the feet
    const dist = Math.hypot(av.x - x0, av.z - z0);
    let stepDist = dist, stepping = moving;
    if (!moving && gait.rig && dt > 0) {
      const turned = Math.abs(((av.yaw - yaw0 + Math.PI) % TAU + TAU) % TAU - Math.PI);
      if (turned / dt > 1) { stepping = true; stepDist = 0.25 * turned * footReach(); }
    }
    if (gait.rig) stepGait(gait.st, gait.rig, stepDist, dt, stepping, av.run, motion);
    gait.frameDist = moving ? dist : 0;
    gait.frameDt = dt;
    if (moving !== av.moving) {
      av.moving = moving;
      pose("idle", "scan", moving ? 0.15 : 0.25); // the legs walk (kgw_gait); the figure's own pose stays calm
      if (moving) follow.engage(); // KG15: the camera follows from the first step (eased in from wherever it was)
    }
    placeAvatar();
    if (door) throughDoor(door);
    else then?.();
  }
  /** P-WORLDS.KG16: how much of the walk's route is left (m): to the waypoint it heads for, then the rest. */
  function routeLeft(): number {
    let d = Math.hypot(av.tx - av.x, av.tz - av.z), px = av.tx, pz = av.tz;
    for (let i = routeAt; i + 1 < route.length; i += 2) {
      d += Math.hypot(route[i]! - px, route[i + 1]! - pz);
      px = route[i]!; pz = route[i + 1]!;
    }
    return d;
  }
  /** Off its feet (seated, fishing, climbing): the gait stops at once and the walk's lean comes off the group. */
  function gaitRest(): void {
    const st = gait.st;
    st.weight = 0; st.speed = 0; st.bob = 0; st.lean = 0;
    gait.foot = -1;
    if (gait.leaned && avatar) avatar.group.rotation.x = 0;
    gait.leaned = false;
  }
  /** A rig's first leg pair (a biped's legs, a quadruped's front legs). */
  const legOf = (rig: Exclude<GaitRig, { kind: "none" }>, right: boolean): LegChain =>
    rig.kind === "biped" ? (right ? rig.r : rig.l) : (right ? rig.fr : rig.fl);
  /** How far the feet stand from the figure's middle (for a turn's arc at the feet). */
  function footReach(): number {
    const rig = gait.rig;
    if (!rig || !avatar) return 0;
    if (rig.kind === "none") return 0.1 * rig.height;
    const p = avatar.group.position;
    footPoint(legOf(rig, false), footA);
    footPoint(legOf(rig, true), footB);
    return Math.max(0.05, (Math.hypot(footA.x - p.x, footA.z - p.z) + Math.hypot(footB.x - p.x, footB.z - p.z)) / 2);
  }
  /** KG15: put the figure's carried props away (every frame while walking: a figure may show them again in its own
   *  update), or show again what this put away. */
  function stowProps(away: boolean): void {
    if (away) {
      for (const p of gait.props) if (p.visible) { p.visible = false; if (!gait.stowed.includes(p)) gait.stowed.push(p); }
    } else if (gait.stowed.length) {
      for (const p of gait.stowed) p.visible = true;
      gait.stowed.length = 0;
    }
  }
  /** P-WORLDS.KG15: the legs over the pose the figure just set (after its update, before the KG13 hands), the bob on
   *  its group's height and the walk's lean on its pitch (not while the harmonica is out); then the slip sample. */
  function applyGaitNow(): void {
    const rig = gait.rig, st = gait.st;
    if (!avatar || !rig || gait.for !== avatar || outdoor) { stowProps(false); return; }
    if (st.weight <= 0) {
      if (gait.leaned) { avatar.group.rotation.x = 0; gait.leaned = false; }
      gait.foot = -1;
      stowProps(false);
      if (gait.found && gait.rig !== gait.found) { gait.rig = gait.found; gait.props = gait.carried; } // the next walk decides again
      return;
    }
    // the first frames of a walk: a biped sitting in its own idle pose (a driver in its cart, a gamer in its chair)
    // rides along without a gait for this walk, and keeps what it sits in or at beside it
    if (gait.foot === -1 && rig.kind === "biped" && st.weight < 0.25 && sitsNow(avatar.group, rig)) {
      applyGait(rig, { ...st, weight: 0 }); // puts its legs back as the figure posed them
      stowProps(false);
      gait.rig = { kind: "none", legLen: rig.legLen, height: rig.height, seated: true };
      gait.props = [];
      return;
    }
    stowProps(true);
    applyGait(rig, st);
    avatar.group.position.y += st.bob;
    if (!harp.on) {
      avatar.group.rotation.order = "YXZ";
      avatar.group.rotation.x = st.lean;
      gait.leaned = true;
    }
    // the slip: the foot in its stance (the left one, or the front left, from phase 0.25 to 0.75; kgw_gait) and how
    // far it slid since the last frame, while fully walking. Not "the lower foot": a quadruped's swinging hoof dips
    // below the planted one just before it lands
    if (rig.kind === "none" || gait.frameDist <= 0 || st.weight < 0.9) { gait.foot = -1; return; }
    const foot = st.phase >= 0.25 && st.phase < 0.75 ? 0 : 1, p = footA;
    footPoint(legOf(rig, foot === 1), p);
    if (foot === gait.foot) {
      slipFoot[slipAt] = Math.hypot(p.x - gait.fx, p.z - gait.fz);
      slipGround[slipAt] = gait.frameDist;
      slipDt[slipAt] = gait.frameDt;
      slipAt = (slipAt + 1) % SLIP_N;
      slipCount = Math.min(SLIP_N, slipCount + 1);
    }
    gait.foot = foot; gait.fx = p.x; gait.fz = p.z;
  }
  /** The planted foot's travel over the last second of walking against the ground covered (0: planted). */
  function slipNow(): number {
    let foot = 0, ground = 0, t = 0;
    for (let i = 0; i < slipCount && t < 1; i++) {
      const k = (slipAt - 1 - i + SLIP_N) % SLIP_N;
      foot += slipFoot[k]!; ground += slipGround[k]!; t += slipDt[k]!;
    }
    return ground > 1e-3 ? foot / ground : 0;
  }
  // P-WORLDS.KG15: where a flight puts the camera behind the avatar (standing up, out of the door): its chest
  // (followTarget) and a camera 8.4 m out on the camera's own bearing, 3.4 m higher. The follow camera takes over at
  // the next step.
  const followPos = new THREE.Vector3(), followTarget = new THREE.Vector3();
  function followPose(): void {
    followTarget.set(av.x, av.y + 0.9, av.z);
    let bx = camera.position.x - av.x, bz = camera.position.z - av.z;
    const bl = Math.hypot(bx, bz);
    if (bl < 1e-3) { bx = -Math.sin(av.yaw); bz = -Math.cos(av.yaw); } else { bx /= bl; bz /= bl; }
    followPos.set(followTarget.x + bx * 8.4, followTarget.y + 3.4, followTarget.z + bz * 8.4);
  }
  // the follow camera's view middle (about the avatar's eyes, by its standing height), what blocks its view (the
  // house's shown solid parts and the trunks), and the floor under it
  const followHead = new THREE.Vector3(), camRay = new THREE.Raycaster();
  function camBlock(from: THREE.Vector3, dir: THREE.Vector3, far: number): number {
    camRay.set(from, dir);
    camRay.far = far;
    let best = Infinity;
    if (mode === "grove") { const h = camRay.intersectObjects(treePicks, false)[0]; if (h) best = h.distance; }
    for (const h of camRay.intersectObject(cabin.group, true)) {
      if (h.distance >= best) break;
      const m = (h.object as THREE.Mesh).material;
      if (!m || Array.isArray(m) || !m.visible || m.transparent || h.object instanceof THREE.InstancedMesh) continue;
      let shown = true;
      for (let p: THREE.Object3D | null = h.object; p && shown; p = p.parent) shown = p.visible; // the cutaway hides whole walls
      if (shown) { best = h.distance; break; }
    }
    return best;
  }
  const camFloor = (x: number, z: number): number => (mode === "cabin" ? cabin.floorY : groundY(roamWorld(), x, z));
  const turn = (from: number, to: number, k: number): number => {
    let d = ((to - from + Math.PI) % TAU + TAU) % TAU - Math.PI;
    d = Math.max(-k, Math.min(k, d));
    return from + d;
  };

  // ---- P-WORLDS.KG19 (ADR-0734): the Sasquatch (kgw_sasquatch_world): stepped each frame, its startle over the
  // avatar's pose and its camera shake around the render
  const sasq = createSasquatchWorld({
    scene, camera, kit, tier: init.tier, motion, island: islandStyle,
    house: { minX: -HX_FOOT, maxX: CABIN_WING_X, minZ: -HZ_FOOT, maxZ: PORCH.stepZ }, grove: GROVE, fireAt: FIRE_AT,
    roam: roamWorld, trunks: () => trunks.values(), ground: (x, z) => groundY(roamWorld(), x, z), seats: () => firePit.seats,
    cabin: () => cabin,
    avatarAt: (out) => { if (!avatar) return false; out.x = outdoor ? outdoor.x : av.x; out.z = outdoor ? outdoor.z : av.z; return true; },
    inCabin: () => mode === "cabin", seated: () => !!outdoor, avatarGroup: () => avatar?.group ?? null,
    startle: () => avatar?.react("stare", camera), avatarRun: () => gait.speeds.run,
    fireLit: () => firePit.lit, spitFood: () => !!spit?.foodMesh(), hunting: () => hunt.on, day: () => daylight.day(),
  });

  function frame(now: number): void {
    raf = requestAnimationFrame(frame);
    if (lost || document.hidden) { last = now; return; }
    acc += now - last;
    last = now;
    if (acc < frameMs - 1) return;
    // the time since the last frame drawn (a capped tier skips display frames; animation keeps real time)
    const dt = Math.min(0.1, acc / 1000);
    acc = 0;
    const t = (now - t0) / 1000;
    const anim = motion ? t : 0;
    if (fly.on) {
      fly.t = Math.min(1, fly.t + dt / fly.dur);
      const k = flyEase(fly.t);
      camera.position.lerpVectors(fly.p0, fly.p1, k);
      controls.target.lerpVectors(fly.t0, fly.t1, k);
      if (fly.t >= 1) { fly.on = false; controls.enabled = true; }
    }
    stepClimb(dt, anim); // P-WORLDS.KG11: before the avatar's step, which then only places it
    stepAvatar(dt);
    stepHuntPose(dt); // P-WORLDS.KG16: the hunter turns to the aim, the bow before it
    stepHarp(dt, t); // P-WORLDS.KG12: after the avatar is placed, before the controls
    stepEat(dt); // P-WORLDS.KG16
    if (spotsFor !== cabin) { spotsFor = cabin; spots = cabin.stations.map((s) => ({ id: s.id, x: s.stand.x, z: s.stand.z })); }
    avAt.x = av.x; avAt.z = av.z;
    const nowNear = mode === "cabin" ? nearestStation(avAt, spots) : null;
    if (nowNear !== near) { near = nowNear; ev.onNear(nowNear); }
    // P-WORLDS.KG15: on its feet (not seated, fishing, climbing, playing, nor a station framed) the follow camera
    // holds the avatar in the middle of the view
    const onFeet = !!avatar && !outdoor && !climb && !harp.on && !fly.on && !(mode === "cabin" && focused);
    followHead.set(av.x, av.y + 0.78 * (harp.standH > 0 ? harp.standH : 1.2), av.z);
    follow.before(dt, followHead, mode === "cabin" ? FOLLOW_CABIN : FOLLOW_GROVE, onFeet, motion);
    if (hunt.on && follow.on) controls.mouseButtons.LEFT = null; // P-WORLDS.KG16: the left button draws; the right turns
    if (mode === "cabin" && avatar && !fly.on && !focused && !follow.on) {
      // the camera keeps the avatar in view without taking the user's angle away (sideways into the wing too), unless
      // it frames a station
      tmpV.set(av.x, cabin.floorY + 0.7, av.z);
      const dx = tmpV.x - controls.target.x, dz = tmpV.z - controls.target.z;
      controls.target.x += dx * Math.min(1, dt * 4);
      controls.target.z += dz * Math.min(1, dt * 4);
      camera.position.x += dx * Math.min(1, dt * 4);
      camera.position.z += dz * Math.min(1, dt * 4);
    }
    controls.update();
    // a pan never takes the camera under the ground or off the edge of the world
    if (controls.target.y < 0.3) controls.target.y = 0.3;
    const reach = Math.hypot(controls.target.x, controls.target.z);
    if (reach > 80) { controls.target.x *= 80 / reach; controls.target.z *= 80 / reach; }
    if (follow.on && onFeet) follow.after(dt, camBlock, camFloor, motion); // KG15: in front of walls, over the ground
    else if (camera.position.y < 0.9) camera.position.y = 0.9;
    // KG15: a wall right behind it pulls the camera into the avatar's own head: it looks out of its eyes (the figure
    // hidden, as a third-person game goes first-person) rather than from inside the mesh
    if (avatar) avatar.group.visible = !(follow.on && onFeet && follow.shown < 0.6 * (harp.standH > 0 ? harp.standH : 1.2) + 0.4);
    updateHover();
    for (const m of veinMats) m.uniforms.time!.value = anim;
    if (leafMat) leafMat.uniforms.time!.value = anim;
    if (halos) (halos.material as THREE.ShaderMaterial).uniforms.time!.value = anim;
    if (hints) (hints.material as THREE.ShaderMaterial).uniforms.time!.value = t;
    fireflies.mat.uniforms.time!.value = anim;
    skyMat.uniforms.time!.value = anim;
    mistMat.uniforms.time!.value = anim;
    if (save.time === "auto" && t >= timeCheckAt) { timeCheckAt = t + TIME_CHECK_S; syncTime(); } // P-WORLDS.KG17
    if (grade) grade.uniforms.time!.value = t;
    lake?.update(t, motion);
    island?.update(t, dt, motion); // KG6
    palms?.update(t, motion);
    for (const r of revealed.values()) {
      r.group.position.set(r.base.x, r.base.y + Math.sin(t * 1.4 + r.spin) * 0.12, r.base.z);
      r.group.rotation.y = r.spin + anim * 0.5;
      r.part.update(t, dt, motion);
    }
    for (const p of placedObjs.values()) p.part.update(t, dt, motion);
    if (carry) carry.part.update(t, dt, motion);
    cabin.update(t, dt, motion);
    firePit.update(t, dt, motion); // P-WORLDS.KG7
    if (rodOn && outdoor) {
      // the hands a little in front of the chest; the tip 1.6 m out over the water and 1.2 m up
      const fx = Math.sin(outdoor.yaw), fz = Math.cos(outdoor.yaw);
      rodButt.set(outdoor.x + fx * 0.25, outdoor.y + 1.0, outdoor.z + fz * 0.25);
      rodTip.set(rodButt.x + fx * 1.6, rodButt.y + 1.2, rodButt.z + fz * 1.6);
      fishGfx.setRod(rodTip, rodButt);
    }
    fishGfx.update(t, dt, motion);
    spit?.update(t, dt, motion); // P-WORLDS.KG16
    sasq.update(t, dt); // P-WORLDS.KG19
    if (huntGfx?.group.visible) huntGfx.update(t, dt, motion);
    if (firePit.lit) firePit.setCrackleVolume(Math.max(0, Math.min(1, 1.25 - camera.position.distanceTo(FIRE_AT) / 26)));
    gators?.update(t, dt, motion);
    flora.update(t, motion);
    avatar?.update(t, dt, motion);
    applyGaitNow(); // P-WORLDS.KG15: the legs over the pose the figure just set
    stepHands(dt); // P-WORLDS.KG13: over the pose the figure just set, before the render
    sasq.afterAvatar(); // P-WORLDS.KG19: a thud's startle over all of it
    flight?.(dt);
    stepBloom(dt); // P-WORLDS.KG4
    stepFrames(dt); // P-WORLDS.KG5
    sasq.preRender(); // P-WORLDS.KG19: a thud's camera shake (motion only), taken off again after the render
    if (composer) composer.render(dt); else renderer.render(scene, camera);
    sasq.postRender();
    frames++;
    if (frames === 2) { canvas.style.opacity = "1"; ev.onFirstFrame(); }
  }
  raf = requestAnimationFrame(frame);

  // ---- P-WORLDS.KG4 (ADR-0710): crafted ideas grow in
  // Each new leaf scales up from nothing with a small overshoot, staggered, while sparks burst from it (one additive
  // Points draw, positions computed in the vertex shader from a start, a velocity and a delay, so nothing is allocated
  // per frame); the camera flies out to frame them. With motion off they simply appear and nothing bursts.
  const BLOOM_DUR = 3.4;
  let sprout: { idx: number[]; pos: THREE.Vector3[]; rot: THREE.Quaternion[]; scl: THREE.Vector3[]; t: number; burst: THREE.Points | null } | null = null;
  let bloomTotal = 0;
  const bloomM = new THREE.Matrix4();
  const bloomS = new THREE.Vector3();
  function endBloom(): void {
    const s = sprout;
    if (!s) return;
    if (leafMesh) {
      s.idx.forEach((i, k) => leafMesh!.setMatrixAt(i, bloomM.compose(s.pos[k]!, s.rot[k]!, s.scl[k]!)));
      leafMesh.instanceMatrix.needsUpdate = true;
    }
    if (s.burst) { scene.remove(s.burst); s.burst.geometry.dispose(); (s.burst.material as THREE.Material).dispose(); }
    sprout = null;
    highlight(selected);
  }
  function celebrateNow(ids: readonly string[]): void {
    if (!forest || !leafMesh) return;
    const idx = ids.map((id) => leafIds.indexOf(id)).filter((i) => i >= 0).slice(0, 48);
    if (!idx.length) return;
    endBloom();
    setModeNow("grove");
    bloomTotal += idx.length;
    const pos: THREE.Vector3[] = [], rot: THREE.Quaternion[] = [], scl: THREE.Vector3[] = [];
    for (const i of idx) {
      leafMesh.getMatrixAt(i, bloomM);
      const p = new THREE.Vector3(), q = new THREE.Quaternion(), s = new THREE.Vector3();
      bloomM.decompose(p, q, s);
      pos.push(p); rot.push(q); scl.push(s);
    }
    // the new leaves glow as hovered while they grow
    const st = leafMesh.geometry.getAttribute("aState") as THREE.InstancedBufferAttribute;
    for (const i of idx) st.setX(i, 1);
    st.needsUpdate = true;
    let burst: THREE.Points | null = null;
    if (motion) {
      const per = init.tier === "minimal" ? 10 : 26;
      const n = idx.length * per;
      const start = new Float32Array(n * 3), vel = new Float32Array(n * 3), delay = new Float32Array(n);
      for (let k = 0; k < idx.length; k++) {
        const p = pos[k]!;
        for (let j = 0; j < per; j++) {
          const o = k * per + j;
          start.set([p.x, p.y, p.z], o * 3);
          const a = hash01(`${k}`, j * 3) * TAU, up = 0.4 + hash01(`${k}`, j * 3 + 1) * 1.6, sp = 1.2 + hash01(`${k}`, j * 3 + 2) * 2.2;
          vel.set([Math.cos(a) * sp, up * 1.6, Math.sin(a) * sp], o * 3);
          delay[o] = k * 0.18;
        }
      }
      const g = new THREE.BufferGeometry();
      g.setAttribute("position", new THREE.BufferAttribute(start, 3));
      g.setAttribute("aVel", new THREE.BufferAttribute(vel, 3));
      g.setAttribute("aDelay", new THREE.BufferAttribute(delay, 1));
      const m = new THREE.ShaderMaterial({
        transparent: true, depthWrite: false, blending: THREE.AdditiveBlending,
        uniforms: { t: { value: 0 }, scale: { value: renderer.domElement.height * 0.6 }, color: { value: new THREE.Color(save.hue).lerp(new THREE.Color("#ffd76a"), 0.45) } },
        vertexShader: `attribute vec3 aVel; attribute float aDelay; uniform float t; uniform float scale; varying float vA;
          void main() { float tt = max(0.0, t - aDelay); vec3 p = position + aVel * tt - vec3(0.0, 1.8 * tt * tt, 0.0);
            vA = clamp(1.0 - tt / 1.5, 0.0, 1.0) * step(aDelay, t); vec4 mv = modelViewMatrix * vec4(p, 1.0);
            gl_PointSize = scale * 0.16 * (0.5 + 0.5 * vA) / -mv.z; gl_Position = projectionMatrix * mv; }`,
        fragmentShader: `uniform vec3 color; varying float vA;
          void main() { float r = length(gl_PointCoord - 0.5); float a = smoothstep(0.5, 0.0, r) * vA; gl_FragColor = vec4(color * a * 2.2, a); }`,
      });
      burst = new THREE.Points(g, m);
      burst.frustumCulled = false;
      scene.add(burst);
    }
    sprout = { idx, pos, rot, scl, t: 0, burst };
    // fly out to frame the new leaves (and the limbs and vines that reach them)
    const c = new THREE.Vector3();
    for (const p of pos) c.add(p);
    c.divideScalar(pos.length);
    let spread = 2;
    for (const p of pos) spread = Math.max(spread, p.distanceTo(c));
    const out = new THREE.Vector3(c.x, 0, c.z);
    if (out.lengthSq() < 1e-3) out.set(0, 0, 1);
    out.normalize();
    // far and high enough to show the whole canopy around them, even for a small new tree
    flyTo(c.clone().addScaledVector(out, 12 + spread * 1.8).add(new THREE.Vector3(0, 4.5 + spread * 0.6, 0)), c, 1.8);
    if (!motion) endBloom();
  }
  function stepBloom(dt: number): void {
    const s = sprout;
    if (!s || !leafMesh) return;
    s.t += dt;
    for (let k = 0; k < s.idx.length; k++) {
      const u = Math.min(1, Math.max(0, (s.t - 0.4 - k * 0.18) / 1.1));
      const back = 1 + 2.4 * Math.pow(u - 1, 3) + 1.4 * Math.pow(u - 1, 2); // ease out with a little overshoot
      leafMesh.setMatrixAt(s.idx[k]!, bloomM.compose(s.pos[k]!, s.rot[k]!, bloomS.copy(s.scl[k]!).multiplyScalar(Math.max(0.001, back))));
    }
    leafMesh.instanceMatrix.needsUpdate = true;
    if (s.burst) (s.burst.material as THREE.ShaderMaterial).uniforms.t!.value = s.t;
    if (s.t > BLOOM_DUR + s.idx.length * 0.18) endBloom();
  }

  // ---- P-WORLDS.KG5 (ADR-0711): pictures in the frames
  // Each frame's plane takes its picture as the material map (unlit, slightly dimmed so it sits in the room's light).
  // The digital frame cycles its playlist: fade out, swap, fade in. Textures load once per URL and are freed when the
  // list changes or the scene goes; a cabin rebuild (a style change) gets the maps back.
  const frameState = new Map<KgwStationId, { urls: string[]; tex: (THREE.Texture | null)[]; i: number; t: number; interval: number; fade: number; swapped: boolean }>();
  const texLoader = new THREE.TextureLoader();
  let framesFor: KgwCabin | null = null;
  const FRAME_LIT = 0.86;
  const FRAME_BLANK = new THREE.Color(0xe8dfcc).multiplyScalar(0.5);
  function frameMat(id: KgwStationId): THREE.MeshBasicMaterial | null {
    const f = cabin.frames.find((x) => x.id === id);
    return f ? (f.plane.material as THREE.MeshBasicMaterial) : null;
  }
  function showFrame(id: KgwStationId): void {
    const s = frameState.get(id), m = frameMat(id);
    if (!m) return;
    const tex = s ? s.tex[s.i] ?? null : null;
    m.map = tex;
    if (tex) m.color.setScalar(FRAME_LIT * (s ? 1 - s.fade : 1));
    else m.color.copy(FRAME_BLANK);
    m.needsUpdate = true;
  }
  function setFrameNow(id: KgwStationId, urls: readonly string[], interval: number): void {
    const old = frameState.get(id);
    if (old) for (const t of old.tex) t?.dispose();
    if (!urls.length) { frameState.delete(id); showFrame(id); return; }
    const s = { urls: [...urls], tex: urls.map(() => null as THREE.Texture | null), i: 0, t: 0, interval: Math.max(4, interval), fade: 0, swapped: false };
    frameState.set(id, s);
    urls.forEach((u, k) => texLoader.load(u, (tex) => {
      if (frameState.get(id) !== s) { tex.dispose(); return; }
      tex.colorSpace = THREE.SRGBColorSpace;
      tex.anisotropy = Math.min(4, renderer.capabilities.getMaxAnisotropy());
      s.tex[k] = tex;
      if (k === s.i) showFrame(id);
    }));
    showFrame(id);
  }
  function stepFrames(dt: number): void {
    if (framesFor !== cabin) { framesFor = cabin; for (const id of frameState.keys()) showFrame(id); }
    const s = frameState.get("digital");
    if (!s || s.urls.length < 2) return;
    s.t += dt;
    if (s.t < s.interval) return;
    const k = s.t - s.interval; // 0.4 s fading out, the swap, 0.4 s fading in
    if (!motion) { s.i = (s.i + 1) % s.urls.length; s.t = 0; s.fade = 0; }
    else if (k < 0.4) s.fade = k / 0.4;
    else {
      if (!s.swapped) { s.i = (s.i + 1) % s.urls.length; s.swapped = true; }
      s.fade = Math.max(0, 1 - (k - 0.4) / 0.4);
      if (k >= 0.8) { s.t = 0; s.fade = 0; s.swapped = false; }
    }
    showFrame("digital");
  }

  // ---- a treasure flying home
  let flight: ((dt: number) => void) | null = null;

  const onLost = (e: Event): void => { e.preventDefault(); lost = true; ev.onLost(); };
  canvas.addEventListener("webglcontextlost", onLost);

  // ---- thumbnails: the item drawn in a small studio into a render target, read back as a PNG
  const thumbs = new Map<string, string | null>();
  let studio: { scene: THREE.Scene; cam: THREE.PerspectiveCamera; rt: THREE.WebGLRenderTarget } | null = null;
  function thumbnail(item: string): string | null {
    if (thumbs.has(item)) return thumbs.get(item)!;
    if (lost) return null;
    const S = 128;
    if (!studio) {
      const s = new THREE.Scene();
      s.add(new THREE.HemisphereLight("#fff6e8", "#2a2236", 2.2));
      const d = new THREE.DirectionalLight("#ffffff", 1.6);
      d.position.set(2, 3, 4);
      s.add(d);
      const cam = new THREE.PerspectiveCamera(30, 1, 0.05, 20);
      studio = { scene: s, cam, rt: new THREE.WebGLRenderTarget(S, S, { samples: 4 }) };
    }
    const built = itemModel(item, 1);
    if (!built) { thumbs.set(item, null); return null; }
    built.holder.rotation.y = -0.5;
    studio.scene.add(built.holder);
    built.part.update(1, 0, false);
    studio.cam.position.set(0, 1.0, 2.6);
    studio.cam.lookAt(0, 0.42, 0);
    const prevTarget = renderer.getRenderTarget();
    renderer.setRenderTarget(studio.rt);
    renderer.setClearColor(0x000000, 0);
    renderer.clear();
    renderer.render(studio.scene, studio.cam);
    const px = new Uint8Array(S * S * 4);
    renderer.readRenderTargetPixels(studio.rt, 0, 0, S, S, px);
    renderer.setRenderTarget(prevTarget);
    renderer.setClearColor(0x000000, 1);
    studio.scene.remove(built.holder);
    built.part.dispose();
    const cv = document.createElement("canvas");
    cv.width = S; cv.height = S;
    const ctx = cv.getContext("2d");
    if (!ctx) { thumbs.set(item, null); return null; }
    const img = ctx.createImageData(S, S);
    // the target holds linear color, bottom row first: flip and encode to sRGB
    const enc = (v: number): number => Math.round(255 * Math.pow(Math.min(1, v / 255), 1 / 2.2));
    for (let y = 0; y < S; y++) for (let x = 0; x < S; x++) {
      const si = ((S - 1 - y) * S + x) * 4, di = (y * S + x) * 4;
      img.data[di] = enc(px[si]!); img.data[di + 1] = enc(px[si + 1]!); img.data[di + 2] = enc(px[si + 2]!); img.data[di + 3] = px[si + 3]!;
    }
    ctx.putImageData(img, 0, 0);
    const url = cv.toDataURL("image/png");
    thumbs.set(item, url);
    return url;
  }

  /** P-WORLDS.KG16: leafLabels' reused candidates and answer. */
  type LabelCand = KgwLeafLabel & { score: number; w: number; h: number };
  const labelPool: LabelCand[] = [], labelOut: KgwLeafLabel[] = [], labelP = new THREE.Vector3(), aimFrom = new THREE.Vector3();
  /** stationPoint's occlusion answers, per station, with when they were taken. */
  const pointSeen = new Map<KgwStationId, { at: number; clear: boolean }>();
  const project = (p: THREE.Vector3): { x: number; y: number; on: boolean } => {
    const r = canvas.getBoundingClientRect();
    // in front of the camera, measured in its own space (a point behind it can project inside the screen)
    const ahead = tmpV.copy(p).applyMatrix4(camera.matrixWorldInverse).z < -camera.near;
    tmpV.copy(p).project(camera);
    return { x: r.left + ((tmpV.x + 1) / 2) * r.width, y: r.top + ((1 - tmpV.y) / 2) * r.height, on: ahead && tmpV.z < 1 && Math.abs(tmpV.x) < 1 && Math.abs(tmpV.y) < 1 };
  };
  /** P-WORLDS.KG18 (ADR-0733): roastSight's answer (reused) and the point it names: over the food on the spit. */
  const roastOut: RoastSight = { x: 0, y: 0, on: false, avatar: Infinity, camera: Infinity, seated: false };
  const roastAt = new THREE.Vector3(FIRE_AT.x, SPIT_ROD_Y + 0.42, FIRE_AT.z);
  function roastSightNow(): RoastSight {
    const o = roastOut;
    if (mode !== "grove") { o.on = false; o.avatar = o.camera = Infinity; o.seated = false; return o; }
    o.seated = atFire();
    o.avatar = Math.hypot((outdoor ? outdoor.x : av.x) - FIRE_AT.x, (outdoor ? outdoor.z : av.z) - FIRE_AT.z);
    o.camera = camera.position.distanceTo(roastAt);
    const ahead = tmpV.copy(roastAt).applyMatrix4(camera.matrixWorldInverse).z < -camera.near;
    tmpV.copy(roastAt).project(camera);
    const r = canvas.getBoundingClientRect();
    o.x = r.left + ((tmpV.x + 1) / 2) * r.width;
    o.y = r.top + ((1 - tmpV.y) / 2) * r.height;
    o.on = ahead && tmpV.z < 1 && Math.abs(tmpV.x) < 0.98 && Math.abs(tmpV.y) < 0.98;
    return o;
  }

  const handle: KgwSceneHandle = {
    setWorld(f, list) {
      forest = f;
      groundMat?.setTrees(f.trees);
      island?.setTrees(f.trees); // KG6
      eggs = [...list];
      buildGrove(f);
      roamChanged(); // P-WORLDS.KG15: the trunks moved
    },
    setSave(next) {
      const prev = save;
      save = next;
      if (prev.style !== next.style) {
        scene.remove(cabin.group);
        for (const p of placedObjs.values()) p.part.dispose();
        placedObjs.clear();
        clearRack(); // P-WORLDS.KG10: the rods go back into the new cabin's rack below
        cabin.dispose();
        cabin = buildCabin(kit, { style: next.style, tier: init.tier });
        scene.add(cabin.group);
        drawRack();
        cabin.setCutaway(mode === "cabin");
        cabin.setDaylight(daylight.day()); // P-WORLDS.KG17
        focused = null;
        // P-WORLDS.KG7: the fire pit's stones and benches follow the style; a lit fire stays lit
        const wasLit = firePit.lit;
        scene.remove(firePit.group);
        firePit.dispose();
        firePit = createFirePit({ tier: init.tier, style: next.style });
        placeFirePit();
        if (wasLit) firePit.light(true);
        dropSpit(); // P-WORLDS.KG16: the spit and the animals follow the style (made again when next used)
        if (huntGfx && !hunt.on) { scene.remove(huntGfx.group, huntGfx.bow); huntGfx.dispose(); huntGfx = null; }
        // the flora's bark, leaves and grass follow the style (Florida mossier and greener, Ozarks browner)
        const old = flora;
        flora = createFlora({ tier: init.tier, style: floraStyle(next.style), hue: next.hue });
        flora.setLights(moonDir, warmPos, warmColor);
        buildGrass();
        if (forest) buildGrove(forest);
        old.dispose();
        roamChanged(); // P-WORLDS.KG15: the porch's dressing, the chimney and the fire pit's benches follow the style
        placeAvatar();
      }
      if (prev.gators !== next.gators) syncGators();
      fireflies.pts.visible = next.fireflies && daylight.look().fireflies; // KG17: only by night
      if (prev.time !== next.time) syncTime(true); // P-WORLDS.KG17 (ADR-0732)
      if (hints) hints.visible = next.hints;
      if (prev.flow !== next.flow) for (const m of veinMats) m.uniforms.speed!.value = FLOW_SPEED[next.flow];
      if (prev.style === next.style && (prev.hue !== next.hue || prev.byKind !== next.byKind)) recolor();
      if (prev.style !== next.style || prev.hue !== next.hue) cabin.setHue(next.hue);
      for (const id of [...revealed.keys()]) if (Object.prototype.hasOwnProperty.call(next.owned, id)) dropRevealed(id);
      if (Object.keys(prev.owned).length !== Object.keys(next.owned).length) { buildHints(); syncClimbProps(); } // KG11: a collected treasure leaves the climbed tree
      syncPlaced();
    },
    setAvatar(fig) {
      if (avatar) { scene.remove(avatar.group); avatar.dispose(); }
      avatar = fig;
      harp.fit = null; harp.atSet = false; harp.standH = 0; // P-WORLDS.KG12: the new figure is measured afresh
      harp.arms = null; harp.armsFor = null; harp.grip = 0; harp.props = []; harp.hidden.length = 0; // P-WORLDS.KG13: and its arms found afresh
      // P-WORLDS.KG15: the gait afresh (its legs found below), the walk's lean and the slip measure with it
      gait.rig = gait.found = null; gait.center.set(0, 0, 0); gait.for = null; gait.st = newGait(); gait.leaned = false; gait.foot = -1; gait.props = gait.carried = []; gait.stowed.length = 0;
      slipAt = 0; slipCount = 0;
      if (!fig) return;
      scene.add(fig.group);
      pose("idle", "scan", 0.25);
      av.moving = false;
      placeAvatar();
      // its standing height, once (a fresh figure is in its rest pose); the harmonica's fit is measured seated
      harp.standH = harmonicaFit(fig.group)?.height ?? 0;
      // KG15: its legs, by structure, in the same rest pose (its trunk's rest is what a walk holds it to; one that sits
      // in its idle pose is caught when a walk starts); its walk and run speeds from their length
      fig.group.updateMatrixWorld(true);
      gait.rig = gait.found = findGaitRig(fig.group, harp.standH > 0 ? harp.standH : 1);
      gait.props = gait.carried = carriedProps(fig.group, gait.rig, harp.standH > 0 ? harp.standH : 1); // put away while it walks
      const mid = hipMiddle(gait.rig, gait.center);
      if (mid) {
        mid.sub(fig.group.position).setY(0).applyAxisAngle(UP, -fig.group.rotation.y);
        placeAvatar();
      } else gait.center.set(0, 0, 0);
      gait.stowed.length = 0;
      gait.for = fig;
      gait.speeds = gaitSpeeds(gait.rig);
    },
    setMode: setModeNow,
    mode: () => mode,
    focusLeaf(id) {
      if (mode !== "grove") return;
      if (!id) { selected = null; highlight(null); flyTo(HOME_POS, HOME_TARGET); return; }
      focusLeafNow(id, true);
    },
    collectEgg(id, done) {
      const r = revealed.get(id);
      if (!r) { done(); return; }
      revealed.delete(id);
      const from = r.group.position.clone();
      const to = new THREE.Vector3(0, cabin.floorY + 4.5, 0);
      const mid = from.clone().lerp(to, 0.5).add(new THREE.Vector3(0, 6, 0));
      const curve = new THREE.QuadraticBezierCurve3(from, mid, to);
      let u = 0;
      const dur = motion ? 1.6 : 0.01;
      flight = (dt) => {
        u = Math.min(1, u + dt / dur);
        curve.getPoint(flyEase(u), r.group.position);
        r.group.scale.setScalar(1 - u * 0.8);
        r.group.rotation.y += dt * 6;
        if (u >= 1) {
          flight = null;
          grove.remove(r.group);
          r.part.dispose();
          done();
        }
      };
    },
    beginPlace(uid, item) {
      cancelPlaceNow();
      const p = placedObjs.get(uid);
      const r = p?.at.r ?? 0;
      const built = itemModel(item, 0.42);
      if (!built) return;
      if (p) { cabin.group.remove(p.holder); p.part.dispose(); placedObjs.delete(uid); }
      carry = { uid, item, holder: built.holder, part: built.part, r, ok: false, at: null };
      built.holder.visible = false;
      scene.add(built.holder);
      if (mode !== "cabin") setModeNow("cabin");
      cabin.setChestOpen(false);
    },
    cancelPlace: cancelPlaceNow,
    placing: () => carry?.uid ?? null,
    turnPlace(dir) {
      if (!carry) return;
      carry.r = (carry.r + dir * (Math.PI / 8) + TAU) % TAU;
      hoverAt.dirty = true;
      if (carry.at) carry.at = { ...carry.at, r: carry.r };
    },
    setWalk(fx, fz, run) { walkFx = fx; walkFz = fz; walkRun = run === true; },
    roamTo: (x, z) => roamNow(x, z, null), // P-WORLDS.KG15
    walkToTree, // P-WORLDS.KG15
    setChestOpen(open) { cabin.setChestOpen(open); },
    walkTo(id) {
      const st = cabin.stations.find((s) => s.id === id);
      if (!st || carry) return;
      if (mode !== "cabin") setModeNow("cabin");
      routeTo(st.stand.x, st.stand.z);
      av.face = st.face;
    },
    ringBell() { cabin.ringBell(); },
    near: () => near,
    focusStation(id) {
      if (mode !== "cabin") return;
      const st = id ? cabin.stations.find((s) => s.id === id) : undefined;
      if (!st) {
        focused = null;
        const t = new THREE.Vector3(av.x, cabin.floorY + 0.7, av.z - 0.8);
        flyTo(t.clone().add(CABIN_OFF), t, 0.9);
        return;
      }
      focused = st.id;
      // from behind the stand spot and above, so the avatar at work and the station are both in the frame
      const target = st.obj.getWorldPosition(new THREE.Vector3());
      const back = new THREE.Vector3(-Math.sin(st.face), 0, -Math.cos(st.face));
      flyTo(target.clone().addScaledVector(back, 2.8).add(new THREE.Vector3(0, 1.4, 0)), target, 0.9);
    },
    thumbnail,
    celebrate: celebrateNow, // P-WORLDS.KG4
    setFrame: setFrameNow, // P-WORLDS.KG5
    stationPoint(id) {
      if (mode !== "cabin") return null;
      const s = cabin.stations.find((x) => x.id === id);
      if (!s) return null;
      s.obj.getWorldPosition(tmpV).project(camera);
      if (tmpV.z >= 1 || Math.abs(tmpV.x) >= 1 || Math.abs(tmpV.y) >= 1) return null;
      const x = ((tmpV.x + 1) / 2) * canvas.clientWidth, y = ((1 - tmpV.y) / 2) * canvas.clientHeight;
      const now = performance.now(), seen = pointSeen.get(id);
      if (!seen || now - seen.at > 250) {
        ndc.set(tmpV.x, tmpV.y);
        ray.setFromCamera(ndc, camera);
        pointSeen.set(id, { at: now, clear: pickTagged()?.userData.kgwStation === id });
      }
      return pointSeen.get(id)!.clear ? { x, y } : null;
    },
    frameSlots: () => cabin.frames.map((f) => ({ id: f.id, aspect: f.aspect, px: f.px })),
    spot: (which) => (which === "fire" ? fireSeat() : which === "hunt" ? huntSpot() : fishSpot()),
    fire(on) { firePit.light(on); },
    fireLit: () => firePit.lit,
    fishGfx: () => fishGfx,
    setRod(on) { rodOn = on; if (!on) fishGfx.setRod(null); },
    setRack(rods) { // P-WORLDS.KG10
      const list = rods.slice(0, RACK_MAX);
      const key = JSON.stringify(list);
      if (key === rackKey) return;
      rackKey = key;
      rackRods = list.map((b) => ({ ...b }));
      drawRack();
    },
    setTackle(rod, lure) { fishGfx.setTackle(rod, lure); }, // P-WORLDS.KG10
    climbStart: startClimbNow, // P-WORLDS.KG11 (ADR-0716)
    climbInput(i) {
      climbIn.up = i.up;
      climbIn.down = i.down;
      if (i.left) climbIn.left = true; // edges wait for the next step
      if (i.right) climbIn.right = true;
    },
    climbStop() { stopClimbNow(true); },
    climbing: () => climb?.s ?? null,
    setCaches(found) { cachesFound = new Set(found); syncClimbProps(); },
    climbSense(on) { climbSenseOn = on; syncClimbProps(); },
    goOut(at) {
      if (!at) {
        harpOff(); // P-WORLDS.KG12
        if (climb) { stopClimbNow(true); return; } // KG11, KG15: down at the tree's foot
        standUpNow(); // P-WORLDS.KG15: on its feet where it is, not back to the porch
        return;
      }
      // KG15: on its feet in the Grove close by (a walk there just ended): it steps into the seat; else it is put there
      const near = !outdoor && !climb && mode === "grove" && motion && Math.hypot(at.pos[0] - av.x, at.pos[2] - av.z) < 3;
      const from = avatar?.group.position; // where its origin is drawn now (set off from av by gait.center)
      settle = near && from ? { x: from.x, y: from.y, z: from.z, yaw: av.yaw, t: 0 } : null;
      endClimb(); // P-WORLDS.KG11: going to the fire or the dock ends a climb
      if (mode !== "grove") setModeNow("grove");
      outdoor = { x: at.pos[0], y: at.pos[1], z: at.pos[2], yaw: at.yaw, act: at.act };
      av.walking = false; route.length = 0; routeAt = 0; arrive = null; // KG15: the walk there is over
      pose("working", at.act, 0.3);
      placeAvatar();
      if (!atFire()) harpOff(); // P-WORLDS.KG12: the harmonica stays only by the fire
      if (at.camera) flyTo(v3(at.camera.from), v3(at.camera.to), 1.4);
    },
    harmonica(on) { // P-WORLDS.KG12 (ADR-0717)
      if (!on) {
        if (!harp.on) return;
        harp.on = false; harp.hole = null; harp.pulse = 0;
        if (harpMesh) harpMesh.visible = false;
        if (avatar) { avatar.group.rotation.x = 0; avatar.setIntensity(0.3); }
        return;
      }
      if (harp.on || !avatar || !atFire()) return;
      harp.on = true; harp.hole = null; harp.pulse = 0; harp.slide = harp.slideTo = 0;
      harp.fitIn = 0.5;
      harpMeasure();
      ensureHarpMesh();
      acquireArms();
    },
    harpNote(n, breath01) {
      if (!harp.on) return;
      sasq.harp(n); // P-WORLDS.KG19: a friend at the fire hums along
      if (!n) { harp.hole = null; avatar?.setIntensity(0.3); return; }
      const hole = Math.round(n.hole);
      if (!(hole >= 1 && hole <= 10)) return;
      const b = typeof breath01 === "number" && Number.isFinite(breath01) ? Math.min(1, Math.max(0, breath01)) : 1;
      harp.hole = hole;
      harp.slideTo = holeX(hole);
      harp.dir = n.breath === "draw" ? -1 : 1;
      harp.pulse = motion ? Math.max(harp.pulse, b) : 0;
      avatar?.setIntensity(0.3 + 0.35 * b);
    },
    faceCam: faceCamNow,
    setLoad(level) {
      if (level === loadLevel) return;
      loadLevel = level;
      frameMs = 1000 / (level === 0 ? o.fps : Math.min(o.fps, level === 1 ? 30 : 20));
      if (bloom) bloom.enabled = level === 0;
      resize(); // the pixel ratio for the level
    },
    shot(pos, target) {
      fly.on = false;
      controls.enabled = true;
      camera.position.set(pos[0], pos[1], pos[2]);
      controls.target.set(target[0], target[1], target[2]);
      controls.update();
    },
    spit(v) {
      if (!v && !spit) return;
      ensureSpit().set(v);
    },
    cookCam(on) {
      if (!avatar || !atFire()) return;
      harp.cam = null;
      if (!on) { faceCamNow("fire"); harp.cam = null; return; }
      // from across the fire, facing the cook: the spit and its food in front, the avatar seated behind the flames
      const s = fireSeat(), w = v3(s.pos), back = w.clone().sub(FIRE_AT).setY(0).normalize(), side = new THREE.Vector3(back.z, 0, -back.x);
      const from = FIRE_AT.clone().addScaledVector(back, -2.2).addScaledVector(side, 0.45).setY(1.6);
      flyTo(from, FIRE_AT.clone().addScaledVector(back, 0.3).setY(0.92), 1.2);
    },
    roastSight: roastSightNow, // P-WORLDS.KG18 (ADR-0733)
    walkToSpot,
    eat() {
      if (!avatar || !atFire() || !spit || eat.on) return 0;
      const food = spit.detachFood();
      if (!food) return 0;
      // centered in a holder so it turns about its own middle; measured along the spit's axis (x) and across
      food.position.set(0, 0, 0);
      food.rotation.set(0, 0, 0);
      food.scale.set(1, 1, 1);
      food.updateMatrixWorld(true);
      const box = new THREE.Box3().setFromObject(food), c = box.getCenter(new THREE.Vector3()), size = box.getSize(new THREE.Vector3());
      food.position.copy(c).negate();
      const holder = new THREE.Group();
      holder.name = "kgw-eating";
      holder.add(food);
      scene.add(holder);
      harp.fitIn = 0.5;
      harpMeasure();
      if (!harp.arms) harp.armsFor = null; // looked for standing, or not yet: look again in the seated pose
      acquireArms();
      eat.on = true; eat.obj = holder; eat.t = 0; eat.fitIn = 0.5;
      eat.len = Math.max(0.05, size.x); eat.hh = Math.max(0.03, size.y);
      // no longer than about two faces' width (a roast is eaten a piece at a time, held like a cob)
      eat.base = Math.min(1, (2.1 * (harp.fit?.faceW ?? 0.12)) / eat.len);
      holder.scale.setScalar(eat.base);
      holder.visible = false;
      return EAT_S;
    },
    huntArea,
    hunt(on) {
      if (on === hunt.on) return;
      if (on) {
        if (mode !== "grove" || !avatar) return;
        if (outdoor) standUpNow();
        const g = ensureHuntGfx();
        hunt.on = true; hunt.draw = 0; hunt.yaw = av.yaw; hunt.armT = 0; hunt.armTries = 0;
        g.group.visible = true;
        if (!harp.fit) harpMeasure();
        acquireArms();
        follow.engage();
        // closer in behind the hunter (the follow camera keeps the distance as the user's zoom from here)
        const h = harp.standH > 0 ? harp.standH : 1.1;
        tmpV.set(av.x, av.y + 0.78 * h, av.z);
        const off = camera.position.clone().sub(tmpV), d = off.length();
        if (d > HUNT_CAM_D) {
          off.multiplyScalar(HUNT_CAM_D / d);
          off.y = Math.max(0.9 * h, Math.min(off.y, 0.45 * HUNT_CAM_D));
          camera.position.copy(tmpV).add(off);
        }
        return;
      }
      hunt.on = false; hunt.draw = 0;
      const g = huntGfx;
      if (g) {
        const rig = harp.arms;
        if (rig && harp.grip > 0) { cupHand(rig.l, g.bow.position, 0); cupHand(rig.r, g.bow.position, 0); }
        g.sync(null);
        g.group.visible = false;
        g.bow.visible = false;
      }
      harp.grip = 0;
      propsBack();
      if (follow.on) controls.mouseButtons.LEFT = THREE.MOUSE.ROTATE;
    },
    huntAim(clientX, clientY) {
      if (!hunt.on || !avatar) return null;
      const r = canvas.getBoundingClientRect();
      ndc.set(((clientX - r.left) / r.width) * 2 - 1, -((clientY - r.top) / r.height) * 2 + 1);
      ray.setFromCamera(ndc, camera);
      groundPlane.constant = 0;
      const ground = !!ray.ray.intersectPlane(groundPlane, groundAt) && groundAt.distanceTo(ray.ray.origin) < 60;
      // a point on the ground aims at the height of an animal standing there, not at its feet
      if (ground) groundAt.y += 0.45;
      else groundAt.copy(ray.ray.origin).addScaledVector(ray.ray.direction, 60);
      const h = harp.standH > 0 ? harp.standH : 1.1;
      aimFrom.set(av.x + Math.sin(av.yaw) * 0.3 * (h / 1.1), av.y + 0.66 * h, av.z + Math.cos(av.yaw) * 0.3 * (h / 1.1));
      hunt.dir.copy(groundAt).sub(aimFrom).normalize();
      hunt.yaw = Math.atan2(hunt.dir.x, hunt.dir.z);
      return { origin: [aimFrom.x, aimFrom.y, aimFrom.z], dir: [hunt.dir.x, hunt.dir.y, hunt.dir.z] };
    },
    huntView(v) {
      if (!huntGfx) return;
      huntGfx.sync(hunt.on ? v : null);
      hunt.draw = hunt.on && v ? v.draw : 0;
    },
    hunter: () => ({ x: av.x, z: av.z, moving: av.moving }),
    project3: (p) => {
      const behind = labelP.set(p[0], p[1], p[2]).applyMatrix4(camera.matrixWorldInverse).z >= -camera.near;
      const q = project(labelP.set(p[0], p[1], p[2]));
      const r = canvas.getBoundingClientRect(), cx = r.left + r.width / 2, cy = r.top + r.height / 2;
      // a point behind the camera projects mirrored: turn it back so its direction from the middle is the way to it
      if (behind) return { x: 2 * cx - q.x, y: 2 * cy - q.y, on: false };
      return { x: q.x, y: q.y, on: q.on && q.x >= r.left && q.x <= r.right && q.y >= r.top && q.y <= r.bottom };
    },
    leafLabels() {
      labelOut.length = 0;
      if (!forest || mode !== "grove" || !leafIds.length) return labelOut;
      const r = canvas.getBoundingClientRect(), z = cssZoom(host);
      let n = 0;
      for (const id of leafIds) {
        const l = forest.leaves.get(id);
        if (!l) continue;
        labelP.set(l.pos[0], l.pos[1], l.pos[2]);
        const d = camera.position.distanceTo(labelP), root = l.depth === 0;
        if (d > (root ? LABEL_FAR_ROOT : LABEL_FAR)) continue; // a tree's topic is named from anywhere in the world
        const p = project(labelP);
        if (!p.on) continue;
        const c = labelPool[n] ??= { id: "", name: "", x: 0, y: 0, root: false, alpha: 1, score: 0, w: 0, h: 0 };
        c.id = id; c.root = root;
        c.name = l.name.length > LABEL_CHARS ? `${l.name.slice(0, LABEL_CHARS - 1)}\u2026` : l.name;
        c.x = p.x; c.y = p.y;
        c.alpha = root ? 1 : Math.max(0.85, Math.min(1, 1.4 - d / LABEL_FAR));
        c.score = (c.root ? 10 : 0) + 3 * l.weight + 4 / (1 + d / 6);
        const font = (c.root ? 13.5 : 12) * z; // the label CSS's sizes, in client px under the text zoom
        c.w = c.name.length * font * 0.56 + 16 * z; c.h = (c.root ? 24 : 20) * z;
        n++;
      }
      const cands = labelPool.slice(0, n).sort((a, b) => b.score - a.score);
      for (const c of cands) {
        if (labelOut.length >= LABEL_MAX) break;
        const x0 = c.x - c.w / 2, y0 = c.y - c.h - 6 * z;
        if (x0 < r.left || x0 + c.w > r.right || y0 < r.top) continue;
        let clear = true;
        for (const o of labelOut as LabelCand[]) {
          const ox = o.x - o.w / 2, oy = o.y - o.h - 6 * z;
          if (x0 < ox + o.w && x0 + c.w > ox && y0 < oy + o.h && y0 + c.h > oy) { clear = false; break; }
        }
        if (clear) labelOut.push(c);
      }
      return labelOut;
    },
    probe() {
      const r = canvas.getBoundingClientRect();
      const inView = (p: { x: number; y: number; on: boolean }): boolean => p.on && p.x >= r.left && p.x <= r.right && p.y >= r.top && p.y <= r.bottom;
      const leaves = forest ? leafIds.map((id) => { const p = project(v3(forest!.leaves.get(id)!.pos)); return { id, x: p.x, y: p.y, on: inView(p) }; }) : [];
      const chestP = new THREE.Vector3();
      cabin.chest.getWorldPosition(chestP);
      chestP.y += 0.3;
      const cp = project(chestP);
      // a cabin floor point on screen; clear when a click there really walks to it (the same picks a click runs: no
      // station, chest or item under it, and the floor pick lands within 0.35 m, not on a table top or past a wall)
      const floorAt = (x: number, z: number): KgwFloorPoint => {
        const w = cabin.group.localToWorld(new THREE.Vector3(x, cabin.floorY, z)), p = project(w), n = w.project(camera);
        const on = inView(p);
        if (!on || mode !== "cabin") return { ...p, on, clear: false };
        ndc.set(n.x, n.y);
        ray.setFromCamera(ndc, camera);
        const s = pickTagged() ? null : pickSurface();
        return { ...p, on, clear: !!s && s.kind === "floor" && Math.hypot(s.point.x - x, s.point.z - z) < 0.35 };
      };
      // the clear floor point nearest the main room's center, on a 0.4 grid
      const taken = [...placedObjs.values()].map((p) => p.at);
      const cells: { x: number; z: number; d: number }[] = [];
      for (let x = cabin.bounds.minX + 0.4; x < cabin.bounds.maxX; x += 0.4) for (let z = cabin.bounds.minZ + 0.4; z < cabin.bounds.maxZ; z += 0.4) {
        if (canPlace({ x, y: cabin.floorY, z, s: "floor" }, taken, cabin.colliders, 0.6) && Math.hypot(x - av.x, z - av.z) >= 0.8) cells.push({ x, z, d: Math.hypot(x, z) });
      }
      cells.sort((a, b) => a.d - b.d);
      let spot: KgwFloorPoint | null = null;
      for (const c of cells) { const f = floorAt(c.x, c.z); if (f.clear) { spot = f; break; } }
      return {
        mode, frames, hovered, selected,
        leaves,
        floorSpot: spot,
        eggs: eggs.map((e) => {
          const rv = revealed.get(e.id);
          const p = project(rv ? rv.group.position : v3(e.pos));
          return { id: e.id, revealed: !!rv, x: p.x, y: p.y, on: inView(p) };
        }),
        chest: { x: cp.x, y: cp.y, on: inView(cp) },
        // clear: a click there picks this very station (the same pick a click runs; nothing opaque in front of it)
        stations: cabin.stations.map((s) => {
          const w = s.obj.getWorldPosition(new THREE.Vector3()), p = project(w), n = w.clone().project(camera);
          ndc.set(n.x, n.y);
          ray.setFromCamera(ndc, camera);
          const clear = mode === "cabin" && pickTagged()?.userData.kgwStation === s.id;
          const [ax, az] = resolveBody(s.stand.x - Math.sin(s.face) * 1.2, s.stand.z - Math.cos(s.face) * 1.2, BODY_R, cabin.bounds, cabin.colliders);
          return { id: s.id, x: p.x, y: p.y, on: inView(p), clear, approach: floorAt(ax, az), stand: floorAt(s.stand.x, s.stand.z) };
        }),
        // the doorway: its main-room side, the threshold or its wing side, whichever a click there walks to
        wingDoor: [-0.6, 0, 0.6].map((dx) => floorAt(cabin.wingDoor.x + dx, cabin.wingDoor.z)).find((f) => f.clear) ?? floorAt(cabin.wingDoor.x, cabin.wingDoor.z),
        near,
        rack: {
          rods: rackRods.length,
          meshes: rackMeshes.filter((m) => {
            let o: THREE.Object3D | null = m;
            while (o) { if (!o.visible) return false; if (o === scene) return true; o = o.parent; }
            return false;
          }).length,
        },
        bell: cabin.rings(),
        outdoor: outdoor ? { x: outdoor.x, y: outdoor.y, z: outdoor.z, act: outdoor.act } : null,
        fire: (() => { const f = firePit.probe(); return { lit: f.lit, heat: f.heat, crackle: f.crackle }; })(),
        island: islandStyle,
        spots: (() => {
          const at = (w: THREE.Vector3): { x: number; y: number; on: boolean } => { const p = project(w); return { ...p, on: inView(p) }; };
          const fishAt = islandStyle ? new THREE.Vector3(ISLAND.pier.x, ISLAND.pier.y + 0.03, ISLAND.pier.z1 - 1.2) : new THREE.Vector3(0, 0.36, LAKE.cz - LAKE.rz + 2.6);
          return { fire: at(FIRE_AT.clone().setY(0.35)), fish: at(fishAt), hunt: at(new THREE.Vector3(HUNT_AT.x, 0.3, HUNT_AT.z)) };
        })(),
        camp: { // P-WORLDS.KG16
          spit: spit ? spit.probe() : null,
          eating: eat.on ? Math.min(1, eat.t / EAT_S) : null,
          hunt: { on: hunt.on, bow: !!huntGfx?.bow.visible, draw: hunt.draw, held: hunt.on && harp.held, arms: !!harp.arms && harp.armsFor === avatar, gap: harp.handGap, gfx: huntGfx ? huntGfx.probe() : null },
        },
        sprout: { growing: sprout ? sprout.idx.length : 0, total: bloomTotal },
        frameArt: cabin.frames.map((f) => { const s = frameState.get(f.id); return { id: f.id, pictures: s?.urls.length ?? 0, showing: s?.i ?? -1, loaded: !!s && !!s.tex[s.i] }; }),
        // P-WORLDS.KG11: the avatar's height (on the floor, a seat or a tree); x/z are where it is while climbing
        // KG15: and its heading, the gait, the ground under it (the floor, the porch, the dock) and the activity set
        avatar: ((fig: KgwFigure | null) => {
          if (!fig) return null;
          // where it is drawn (on a branch, easing into a seat): the standing point of the placed figure
          const yc = Math.cos(fig.group.rotation.y), ys = Math.sin(fig.group.rotation.y);
          const x = fig.group.position.x + gait.center.x * yc + gait.center.z * ys, z = fig.group.position.z + gait.center.z * yc - gait.center.x * ys;
          const st = gait.st;
          return {
            x, y: fig.group.position.y, z, yaw: outdoor ? outdoor.yaw : av.yaw, moving: av.moving, speed: st.speed, run: st.run, mode,
            groundY: mode === "cabin" ? cabin.floorY : groundY(roamWorld(), x, z), activity: figAct,
            gait: { kind: gait.rig?.kind ?? "none", phase: st.phase, weight: st.weight, slip: slipNow(), bob: st.bob },
          };
        })(avatar),
        roam: (() => {
          const [fx, fz] = fireStand(), d = fishSpot().pos;
          return { door: { x: 0, z: DOOR_Z - 0.05 }, fire: { x: fx, z: fz }, dockEnd: { x: d[0], z: d[2] } };
        })(),
        cam: {
          follow: follow.on, dist: follow.dist, shown: follow.shown,
          pos: [camera.position.x, camera.position.y, camera.position.z], target: [controls.target.x, controls.target.y, controls.target.z],
        },
        climb: climb ? {
          tree: climb.s.tree, from: climb.s.from, to: climb.s.to, t: climb.s.t, height: climbHeight(climb.g, climb.s),
          choices: [...climbChoices(climb.g, climb.s)], choice: climb.s.choice,
        } : null,
        harmonica: { on: harp.on, cam: harp.cam, hole: harp.hole, flying: fly.on, hands: harp.held ? "held" : "none", handGap: harp.handGap }, // P-WORLDS.KG12, KG13
        placed: [...placedObjs.entries()].map(([uid, p]) => ({ uid, x: p.at.x, y: p.at.y, z: p.at.z })),
        quality: { tier: init.tier, reflector: o.reflector > 0, bloom: !!composer, pixelRatio: renderer.getPixelRatio() },
      };
    },
    resize,
    timeOfDay: () => ({ mode: save.time, day: daylight.day() }), // P-WORLDS.KG17 (ADR-0732)
    sasquatch: () => sasq, // P-WORLDS.KG19 (ADR-0734)
    onTimeOfDay(f) {
      timeListeners.add(f);
      return () => { timeListeners.delete(f); };
    },
    destroy() {
      cancelAnimationFrame(raf);
      ro.disconnect();
      canvas.removeEventListener("pointerdown", onDown);
      canvas.removeEventListener("pointerup", onUp);
      canvas.removeEventListener("pointermove", onMove);
      canvas.removeEventListener("pointerleave", onLeave);
      canvas.removeEventListener("webglcontextlost", onLost);
      controls.dispose();
      cancelPlaceNow();
      endClimb(); // P-WORLDS.KG11
      harpOff(); // P-WORLDS.KG12 (its geometry and materials go with the scene's below)
      harpLight?.dispose();
      harpLight = null;
      endBloom(); // P-WORLDS.KG4
      firePit.dispose(); // P-WORLDS.KG7 (its crackle's audio context closes with it)
      fishGfx.dispose();
      dropSpit(); // P-WORLDS.KG16
      if (eat.obj) eatOff();
      huntGfx?.dispose();
      huntGfx = null;
      sasq.dispose(); // P-WORLDS.KG19
      for (const s of frameState.values()) for (const t of s.tex) t?.dispose(); // P-WORLDS.KG5
      frameState.clear();
      clearGrove();
      for (const p of placedObjs.values()) p.part.dispose();
      placedObjs.clear();
      if (avatar) { avatar.dispose(); avatar = null; }
      clearRack(); // P-WORLDS.KG10
      cabin.dispose();
      gators?.dispose();
      grass?.dispose();
      flora.dispose();
      lake?.dispose();
      island?.dispose(); // KG6
      for (const g of geos) g.dispose();
      for (const m of mats) m.dispose();
      for (const t of texs) t.dispose();
      for (const obj of [decor]) obj.traverse((x) => { if (x instanceof THREE.InstancedMesh) x.dispose(); });
      if (studio) studio.rt.dispose();
      daylight.dispose(); // KG17: the prefiltered sky
      timeListeners.clear();
      grade?.dispose();
      bloom?.dispose();
      composer?.dispose();
      renderer.dispose();
      renderer.forceContextLoss();
      canvas.remove();
    },
  };
  syncPlaced();
  avatarHome();
  syncTime(true); // P-WORLDS.KG17: the night stays as built; a day (or auto in the daytime) turns now
  return handle;
}
