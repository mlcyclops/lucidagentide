# P-WORLDS.KG10 (ADR-0715): lures, rods, the rod rack, detailed fish and the leviathan lure

Binding contract for the builders. Read `AGENTS.md` (no em dashes anywhere, BUSL-1.1 SPDX header on every new file,
UI rule 11 on labels) and ADR-0713 / ADR-0714 in `DECISIONS.md` first. Everything is procedural: no downloaded models,
textures or fonts. Pure modules take an injected `rand` / `now` and never touch the DOM or three.js.

## 1. What the owner asked for

1. More detailed 3D fish.
2. Lure packs the user customizes, equips, uses, and loses when the line is cut (or snaps, or a predator takes the fish).
3. A workshop activity at the workbench for forging and customizing lures, with a name the user types or an auto name
   they can change.
4. Lure types catch different fish.
5. A secret lure (the Leviathan lure), unlocked by five clues found around the world, that can hook the monsters: a
   giant alligator (Florida), a Goliath grouper and a tiger shark (Island), the Loch Ness Monster (Ozarks).
6. Custom fishing poles made at the crafting table, and a rod rack in the cabin that shows the collected rods.

## 2. Files and owners (one writer per file)

| File | Owner | New / edit |
|---|---|---|
| `desktop/renderer/kgw_tackle.ts`, `kgw_tackle.test.ts` | TackleModel | new |
| `desktop/renderer/kgw_fishing_model.ts`, `kgw_fishing_model.test.ts` | TackleModel | edit |
| `desktop/renderer/kgw_fish_meshes.ts`, `kgw_fish_meshes.test.ts` | FishMeshes | new |
| `desktop/renderer/kgw_tackle_meshes.ts`, `kgw_tackle_meshes.test.ts` | TackleMeshes | new |
| `desktop/renderer/kgw_fishing_gfx.ts` | FishingGfx | edit |
| `desktop/renderer/kgw_interact.ts`, `kgw_interact.test.ts`, `kgw_cabin.ts`, `kgw_scene.ts` | RackScene | edit |
| `desktop/renderer/kgw_lure_bench.ts`, `kgw_bench.ts`, `kgw_lure_bench.css` | LureWorkshop | new / edit |
| `desktop/renderer/kgw_rod_craft.ts`, `kgw_rack.ts`, `kgw_craft.ts`, `kgw_rods.css` | RodCraft | new / edit |
| `desktop/renderer/kgw_fishing.ts`, `kgw_fishing_hud.css` | FishingHud | edit / new |
| `desktop/renderer/kgw_view.ts`, `styles.css`, `DECISIONS.md`, `PROGRESS.md`, `Makefile`, `desktop/scripts/demo_p_worlds_kg10.mjs` | integrator | edit |

CSS: each UI slice writes its rules into its own `kgw_*.css` file listed above (same conventions as the `.kgw-frame`
and `.kgw-fish` rules in `styles.css`: CSS variables `--txt`, `--txt-3`, `--line`, `--line-strong`, `--amber`,
`--accent`, `rgb(var(--amber-rgb) / .1)`). The integrator moves them into `styles.css`. Builders never edit
`styles.css` or `kgw_view.ts`.

## 3. The tackle model (`kgw_tackle.ts`, pure)

```ts
// no three, no DOM

export type LureKind = "spinner" | "crankbait" | "spoon" | "jig" | "popper" | "soft-worm" | "fly" | "leviathan";
export type LurePattern = "solid" | "stripe" | "spots" | "scale" | "tiger" | "glitter";
export type LureSize = "small" | "medium" | "large";
export type LureHooks = "single" | "treble" | "weedless";
export type LureFinish = "matte" | "metal" | "glow";
export interface LureBuild { kind: LureKind; body: number; accent: number; pattern: LurePattern; size: LureSize; hooks: LureHooks; finish: LureFinish }
export interface LureDesign { id: string; name: string; build: LureBuild; quality: number; made: number }
export interface LureKindDef { kind: LureKind; label: string; blurb: string; depth: "top" | "mid" | "deep"; secret: boolean; likes: readonly string[] }
export const LURE_KINDS: readonly LureKindDef[];          // 8 kinds, leviathan last with secret: true
export const LURE_SWATCHES: readonly { id: string; label: string; hex: number }[]; // 12 paint colors
export interface LureMods { waitK: number; biteWindowK: number; sizeBias: number; rareBias: number; snapK: number; glow: boolean }
export const NEUTRAL_LURE: LureMods;                      // { waitK 1, biteWindowK 1, sizeBias 0, rareBias 0, snapK 1, glow false }
export function lureMods(b: LureBuild | null, quality: number): LureMods;
export function lureAffinity(kind: LureKind | null, speciesId: string): number;

export type RodBlank = "bamboo" | "fiberglass" | "graphite" | "carbon" | "driftwood";
export type RodPower = "light" | "medium" | "heavy" | "x-heavy";
export type RodAction = "slow" | "moderate" | "fast";
export type RodHandle = "cork" | "foam" | "wood" | "wrap";
export type RodReel = "spincast" | "spinning" | "baitcast" | "fly" | "big-game";
export interface RodBuild { blank: RodBlank; lengthM: number; power: RodPower; action: RodAction; handle: RodHandle; reel: RodReel; color: number; wrap: number }
export interface RodDesign { id: string; name: string; build: RodBuild; made: number }
export interface RodMods { castK: number; tensionK: number; reelK: number; maxLb: number }
export function rodMods(b: RodBuild): RodMods;
export const ROD_LENGTH_MIN = 1.8, ROD_LENGTH_MAX = 3.6;  // meters, 0.1 steps
export const STARTER_ROD: RodDesign;   // id "rod:starter", "Grandpa's cane pole": bamboo 2.4 m medium slow cork spincast
export const STARTER_LURE: LureDesign; // id "lure:starter", "Old silver spinner": spinner, silver body, solid, medium, treble, metal, quality 0.5
export const STARTER_PACK = 5;

export type ClueId = "dock-carving" | "fire-story" | "bell-echo" | "book-scrap" | "bench-drawer";
export interface ClueDef { id: ClueId; title: string; text: string }
export const CLUES: readonly ClueDef[];  // 5, in the order a player tends to meet them; each text hints at another clue

export interface TackleSave {
  v: 1;
  lures: LureDesign[];               // designs, newest last, <= LURES_MAX; the starter is always present
  packs: Record<string, number>;     // lure id -> lures left, 0..99
  rods: RodDesign[];                 // crafted rods, <= RACK_MAX - 1 (the starter takes one slot and is implicit)
  lure: string | null;               // equipped lure id
  rod: string;                       // equipped rod id ("rod:starter" by default)
  clues: ClueId[];                   // found, no duplicates, in CLUES order
  secret: boolean;                   // all five clues found: the Leviathan lure can be forged
  forged: number;                    // lure forgings done (restocks included)
}
export const TACKLE_KEY = "lucid.kgw.tackle.v1";
export const RACK_MAX = 12, LURES_MAX = 40, PACK_MAX = 99, NAME_MAX = 32;
export const DEFAULT_TACKLE: TackleSave;   // starter lure with STARTER_PACK, starter rod, lure "lure:starter"
export function parseTackle(v: unknown): TackleSave;   // object or JSON; tolerant: junk dropped, never throws
export function cleanName(raw: string): string | null; // trim, strip control chars, collapse spaces, 1..NAME_MAX else null
export function autoLureName(b: LureBuild, n?: number): string; // deterministic per build; n = reroll index
export function autoRodName(b: RodBuild, n?: number): string;
export function forgeQuality(strikes: readonly number[]): number; // hammer strikes, each 0..1 (1 = dead center) -> 0..1
export function packSize(quality: number): number;               // 3..6
export function forgeLure(s: TackleSave, b: LureBuild, name: string, quality: number, now: number): { save: TackleSave; id: string } | { error: string };
export function restockLure(s: TackleSave, id: string, quality: number): { save: TackleSave; added: number } | { error: string };
export function renameLure(s: TackleSave, id: string, name: string): TackleSave | { error: string };
export function discardLure(s: TackleSave, id: string): TackleSave; // never the starter
export function equipLure(s: TackleSave, id: string | null): TackleSave;
export function equippedLure(s: TackleSave): { design: LureDesign; count: number } | null; // null: none equipped or 0 left
export function loseLure(s: TackleSave): { save: TackleSave; lost: LureDesign | null; left: number };
export function craftRod(s: TackleSave, b: RodBuild, name: string, now: number): { save: TackleSave; id: string } | { error: string };
export function renameRod(s: TackleSave, id: string, name: string): TackleSave | { error: string };
export function retireRod(s: TackleSave, id: string): TackleSave;   // never the starter; re-equips the starter if needed
export function equipRod(s: TackleSave, id: string): TackleSave;
export function equippedRod(s: TackleSave): RodDesign;
export function findClue(s: TackleSave, id: ClueId): { save: TackleSave; fresh: boolean; unlocked: boolean };
export function tackleFor(s: TackleSave): FishTackle;  // from kgw_fishing_model.ts
```

Rules:
- Colors are `0xRRGGBB` numbers. Ids: `lure:<8 hex>` / `rod:<8 hex>` from FNV-1a of the build JSON, the name and `now`.
- `forgeLure` refuses: a bad name, `kind: "leviathan"` while `!s.secret`, the lure list full. It adds the design, sets
  its pack to `packSize(quality)`, increments `forged`, equips it when nothing usable is equipped. The Leviathan lure
  forges a pack of 1 whatever the quality.
- `loseLure` takes one from the equipped lure's pack (the starter too). At 0 the design stays (restock at the bench)
  and fishing falls back to a bare hook (`tackleFor` gives `lure: null`, `NEUTRAL_LURE`).
- Lure kinds and what they like (species ids from `kgw_fishing_model.ts`): spinner (bass, trout, walleye, crappie),
  crankbait (bass, walleye, snapper, grouper), spoon (trout, mahi, tarpon, snapper), jig (crappie, catfish, grouper,
  walleye, bonefish), popper (largemouth, bluegill, redear, mahi, gar), soft-worm (bass, bluegill, catfish, redear,
  goggle-eye), fly (trout, bluegill, goggle-eye, bonefish, parrotfish). `lureAffinity` is 3 for a liked species,
  1 otherwise, 0 for a monster unless the kind is leviathan; a null kind (bare hook) gives 1 to every normal species.
  The legendary of each style gets 1.5 from every non-secret kind (any lure can catch it, none is the key).
- `lureMods`: small size waitK 0.8 sizeBias -0.25; large waitK 1.25 sizeBias +0.3 rareBias +0.15; treble biteWindowK
  1.3; weedless snapK 1.15 (more forgiving); metal finish rareBias +0.05; glow finish sets `glow: true` (the fishing
  model shortens the wait x0.85 at night); quality q multiplies biteWindowK by (0.9 + 0.3 q). Keep every value finite
  and documented in the header.
- `rodMods`: length 1.8..3.6 maps castK 0.85..1.3 (fast action +0.05, slow -0.05); power light/medium/heavy/x-heavy
  gives tensionK 1.15/1.0/0.85/0.72 (lower is more forgiving) and maxLb 25/80/400/5000 (x-heavy also needs a
  baitcast or big-game reel to reach 5000, else 400); reel reelK spincast 0.9, spinning 1.0, baitcast 1.1, fly 0.85,
  big-game 1.25. Blank adds flavor: carbon reelK +0.05, bamboo castK -0.05, driftwood maxLb x0.8.
- Clue order and where each is found (the view and the HUD call `findClue`):
  `bell-echo` ring the cabin bell three times within four seconds; `fire-story` sit by a lit fire pit for twelve
  seconds (the world is always night); `dock-carving` land a fish at night once five fish are in the catch log (the
  view gates it; the lantern shows letters carved in the dock post); `book-scrap` land any
  legendary fish (a scrap of an old map in its belly); `bench-drawer` forge three lure packs (the workbench drawer
  sticks open on an old sketch). Each clue's text is a short riddle that points at one not yet found; the last one
  found says the Leviathan lure can now be forged at the workbench.

## 4. The fishing model (`kgw_fishing_model.ts`, additions only; every current test must still pass)

```ts
export type FishFamily = "bass" | "sunfish" | "crappie" | "catfish" | "gar" | "trout" | "walleye" | "snapper" | "parrotfish"
  | "grouper" | "mahi" | "bonefish" | "tarpon" | "marlin" | "gator" | "shark" | "nessie";
// FishSpecies gains: readonly family: FishFamily; readonly monster?: true; readonly lengthM: [number, number] (min, max)
export interface FishTackle { lure: LureKind | null; mods: LureMods; rod: RodMods }
export const BARE: FishTackle;   // lure null, NEUTRAL_LURE, rod { castK 1, tensionK 1, reelK 1, maxLb Infinity }: exactly today's rules
export const MONSTERS: Readonly<Record<FishStyle, readonly FishSpecies[]>>;
//   florida: "king-gator" "Old Bonesnap" (a giant alligator) 400..1100 lb, fight 1, family gator
//   island:  "goliath-grouper" "Goliath grouper" 150..700 lb, family grouper; "tiger-shark" "Tiger shark" 300..1200 lb, family shark
//   ozarks:  "loch-ness" "The Loch Ness Monster" 2000..4800 lb, family nessie
export const MONSTER_CHANCE = 0.4; // with the leviathan lure, a bite is a monster this often
export function lostLure(loss: FishLoss | null): boolean; // cut, snap, taken
```

- `speciesById` and `parseCatchLog` / `recordCatch` know the monsters; the weight cap rises from 2000 to 10000 lb.
- `pickSpecies(style, rand, charge = 0.5, tackle: FishTackle = BARE)`: weight x `lureAffinity`, rare and legendary
  weights x (1 + rareBias); with the leviathan lure a roll under `MONSTER_CHANCE` picks one of the style's monsters.
- `weighFish(f, rand, sizeBias = 0)`: the skew exponent is `1.7 - 0.8 * sizeBias` clamped to 0.6..2.4.
- `cast(s, charge, rand, o: { dusk?: boolean; night?: boolean; tackle?: FishTackle })`: stores `tackle` on the state
  (new field `tackle: FishTackle`, `newFishing` sets `BARE`); the wait x `mods.waitK` (x0.85 more for a glow finish
  at night); the distance x `rod.castK`, capped at `LINE_MAX - 2`.
- The bite window is `BITE_WINDOW * mods.biteWindowK` (new state field `biteWindow`).
- `hook`: a monster never draws a predator. New event `"overpowered"` (once per fight) when a monster's `lb > rod.maxLb`.
- `fight`: the tension rate x `rod.tensionK`, the snap hold x `mods.snapK`, the reel speed x `rod.reelK`; when the
  fish is a monster heavier than `rod.maxLb` its bursts pull 0.35 harder (a light rod almost always snaps on one);
  `maxLb` does not apply to normal fish, so the starter rod lands every normal species as today.
- Import direction: `kgw_fishing_model.ts` imports values from `kgw_tackle.ts`; `kgw_tackle.ts` imports only types
  from `kgw_fishing_model.ts` (no runtime cycle). The monster ids are listed in `kgw_tackle.ts` for `lureAffinity`.
- The starter rod is medium power (not light), so today's play is unchanged with it.
- Monsters fight longer: their rest is half as long and their swim 1.3x.

## 5. Meshes

### `kgw_fish_meshes.ts` (three.js geometry only)
```ts
export function fishGeometry(speciesId: string, tier: PerfTier): THREE.BufferGeometry; // cached by caller
export function fishLengthM(speciesId: string, lb: number): number;
export const FISH_TRI_BUDGET: Readonly<Record<"full" | "minimal", number>>; // normal fish 3200 / 900; monsters x3
```
- Model space: the fish's length is 1.0 along +z, head at +z, back up (+y), centered on its middle; non-indexed,
  attributes `position`, `normal`, `color` (vertex colors; no uvs, no textures). The caller scales by `fishLengthM`.
- Built from a family profile: a lofted body (cross sections along z, laterally compressed per family), dorsal (spiny
  and soft where the family has them), anal, pelvic and pectoral fins, a tail shaped by family (forked: snapper,
  mahi, tarpon, marlin, trout slightly; rounded: catfish, grouper, gar), eyes with a dark pupil, a gill line, mouth
  shape (bass's big jaw, gar's long snout, marlin's bill, catfish's barbels, parrotfish's beak), and per species
  color: back to belly gradient, stripes, spots, bars or the sheen drawn as vertex colors on a body fine enough to
  carry them. Species with the same family differ by palette and markings (`SPECIES` colors are the base).
- Monsters: `king-gator` (a full alligator: armored back with scutes, legs, tail, open jaw with teeth),
  `goliath-grouper` (massive, mottled), `tiger-shark` (stripes, five gill slits, heterocercal tail),
  `loch-ness` (plesiosaur: long neck, small head, four flippers, humped back, mossy green).
- An unknown id returns a generic perch-shaped fish colored gray; never throws.

### `kgw_tackle_meshes.ts` (three.js geometry only)
```ts
export function lureGeometry(b: LureBuild, tier: PerfTier): THREE.BufferGeometry; // length ~0.08 m along +z, line eye at origin, hook below
export function rodGeometry(b: RodBuild, tier: PerfTier): THREE.BufferGeometry;   // butt at origin, tip at (0, b.lengthM, 0)
export function rackGeometry(tier: PerfTier): THREE.BufferGeometry;               // a floor-standing rack, RACK_MAX slots
export function rackSlot(i: number): { x: number; y: number; z: number };          // rack-local butt position of slot i
export const RACK_SIZE: { w: number; h: number; d: number };
export function lureSvg(b: LureBuild): string;  // a side view for the UI (inline SVG string, fills from the build)
export function rodSvg(b: RodBuild): string;    // a horizontal drawing for the UI
```
- Same attribute rules (non-indexed, `position`, `normal`, `color`). Each lure kind has its own silhouette (spinner
  blade on a clevis, crankbait lip, spoon, jig head with skirt, popper cupped face, soft worm segments, fly hackle and
  wing, leviathan: a carved bone and moonstone lure with glow-colored eyes). Patterns are vertex colors; metal and glow
  finishes set colors only (the material is the scene's job). Rods: tapered blank, handle by type, reel by type,
  guides along the blank and thread wraps in `wrap` color. Budgets: a lure <= 600 triangles full, a rod <= 1400.
- `lureSvg` / `rodSvg` are pure string builders (no DOM), safe to inline (numbers only, no user text).

## 6. Fishing three.js (`kgw_fishing_gfx.ts`)

Interface changes (the HUD and the scene are updated by their owners to match):
```ts
lift(speciesId: string, color: number, size01: number, lb: number): void; // replaces lift(color, size01)
setTackle(rod: RodBuild | null, lure: LureBuild | null): void;            // the rod's look and the lure at the line end
```
- The lifted catch uses `fishGeometry` (cached per species and tier), scaled by `fishLengthM(speciesId, lb)` but
  shown at most 0.9 m long on the line (bigger fish are lifted at that size and flop harder). A monster is not lifted:
  it surfaces beside the dock for `LIFT_T + 2` s (rising, rolling, a big splash) at full scale clamped to 4 m.
- While hooked and within 35% of the way in, the fish shows just under the surface (its mesh, darkened, a slow tail
  sway), heading toward the rod.
- `setTackle`: the rod blank is drawn from `rodGeometry` (length and colors), and the lure hangs 0.25 m under the
  bobber (or at the line end when reeled close), from `lureGeometry`. `null` rod: the current plain rod.

## 7. The cabin (RackScene)

- `kgw_interact.ts`: `KgwStationId` gains `"rack"`; `KGW_STATIONS` gains `{ id: "rack", label: "Rod rack", verb:
  "Look at your rods", radius: TABLE_R, blurb: "The rods you made, standing ready." }`.
- `kgw_cabin.ts`: a floor-standing rod rack (from `rackGeometry`) as `station("rack", ...)` with a pick box, in a
  clear spot of the workshop wing (not blocking the walk graph, the bell, the frames or the window; the front right
  crate may move). Return its group so the scene can fill slots.
- `kgw_scene.ts`: `KgwSceneHandle` gains `setRack(rods: RodBuild[]): void` (draws up to `RACK_MAX` rods in the slots,
  the starter included, rebuilt only when the list changes) and `setTackle(rod: RodBuild | null, lure: LureBuild |
  null): void` (forwards to `fishGfx.setTackle`). Rods use the cabin's vertex-color material path.

## 8. UI

### Workbench lure workshop (`kgw_lure_bench.ts`, LureWorkshop)
```ts
export interface KgwLureBenchDeps { stage: HTMLElement; tackle(): TackleSave; setTackle(s: TackleSave): void; onForged(id: string): void; onClue(id: ClueId): void; now(): number }
export interface KgwLureBench { open(): void; close(): void; isOpen(): boolean; escape(): boolean; probe(): KgwLureBenchProbe }
export interface KgwLureBenchProbe { open: boolean; step: "box" | "kind" | "heat" | "paint" | "rig" | "name" | "done" | null; kind: LureKind | null; strikes: number[]; quality: number | null; name: string; packs: number }
export function createLureBench(d: KgwLureBenchDeps): KgwLureBench;
```
- A world dialog in the `.kgw-frame` shell, `data-lure-*` hooks. Steps:
  1. **Lure box**: every design with `lureSvg`, its name, kind, pack count, Equip, Restock (forge more: goes to the
     heat step for that design), Rename, Discard; a New lure button; the Old notes panel listing found clues (titles
     and texts) and how many of five are found.
  2. **Kind**: the 8 kinds as tiles with blurb and the fish each likes (names from `speciesById`); the Leviathan tile
     shows locked ("???", "Find the five old notes") until `secret`.
  3. **Heat and hammer**: a heat bar that sweeps; press Strike (or Space) three times as it crosses the glowing center;
     each strike's accuracy 0..1 shows as a spark; `forgeQuality` and `packSize` are shown ("Makes a pack of 5").
     With motion reduced the bar steps instead of sweeping.
  4. **Paint**: body and accent swatches (`LURE_SWATCHES`), pattern, finish; live `lureSvg` preview.
  5. **Rig**: size and hooks with one plain line each on what they change.
  6. **Name**: a text input pre-filled with `autoLureName(build)`, a Reroll button (`n + 1`), the user may type any
     name (`cleanName` validation, one-line error); Forge.
  7. **Done**: "Clang! A pack of N <name>." with Equip it / Back to the lure box. When `forged` reaches 3 the first
     time, `onClue("bench-drawer")`.
- `kgw_bench.ts`: the menu gains `{ id: "lures", label: "Forge lures" }` after Forge something; `KgwBenchDeps`
  gains `lures(): void`, called on that action (the bench card closes or stays per the bench's own pattern).

### Crafting table rods and the rack (`kgw_rod_craft.ts`, `kgw_rack.ts`, RodCraft)
```ts
export interface KgwRodCraftDeps { stage: HTMLElement; tackle(): TackleSave; setTackle(s: TackleSave): void; onCrafted(id: string): void; now(): number }
export interface KgwRodCraft { open(): void; close(): void; isOpen(): boolean; escape(): boolean; probe(): { open: boolean; step: string | null; build: RodBuild | null; name: string } }
export function createRodCraft(d: KgwRodCraftDeps): KgwRodCraft;
export interface KgwRackDeps { stage: HTMLElement; tackle(): TackleSave; setTackle(s: TackleSave): void; craft(): void }
export interface KgwRack { open(): void; close(): void; isOpen(): boolean; escape(): boolean; probe(): { open: boolean; rods: number; equipped: string } }
export function createRack(d: KgwRackDeps): KgwRack;
```
- Rod craft dialog: blank, length slider (0.1 m steps), power, action, handle, reel, blank color and wrap color
  swatches, a live `rodSvg` preview and a stats readout from `rodMods` in words and bars (Cast, Gentle on the line,
  Reel speed, Biggest fish, with "Strong enough for a monster" when maxLb >= 1000); name with `autoRodName` and Reroll;
  Craft (refused with one line when the rack is full). Done card: Equip it / Craft another.
- `kgw_craft.ts`: its first step gains `{ id: "rods", label: "Craft a fishing pole" }`; `KgwCraftDeps` gains
  `rods(): void`.
- Rack dialog: every rod (starter first) with `rodSvg`, name, power and reel, Equipped badge, Equip, Rename (inline,
  `cleanName`), Retire (not the starter, confirm inline), and Craft a new rod (calls `craft()`); `n of 12` count.

### Fishing HUD (`kgw_fishing.ts`, FishingHud)
- `KgwFishingDeps` gains `tackle(): TackleSave; setTackle(s: TackleSave): void; onClue(id: ClueId): void; night(): boolean`.
- A tackle row under the header: the equipped rod's name and the equipped lure (its `lureSvg`, name, `xN left`, or
  "Bare hook" when none), with a Change button opening a small picker (lures with packs > 0, equip on click; rods
  are changed at the rack, the row says so in its title).
- `cast` passes `{ tackle: tackleFor(save), night: d.night() }`; on the cast and on any tackle change call
  `gfx.setTackle(equippedRod(s).build, equippedLure(s)?.design.build ?? null)`.
- On a loss where `lostLure(loss)`: `loseLure`, save, and the cue says "The line took your <name>. N left." (or
  "That was your last <name>. Forge more at the workbench.").
- `overpowered` event: the cue warns "This fish is too strong for your <rod name>!".
- Landing: `gfx.lift(f.id, f.color, size01, lb)`; a monster gets its own catch card (big title, the weight, "Legend
  of the deep") and a sound; `night()` true -> `onClue("dock-carving")`; a non-monster legendary -> `onClue("book-scrap")`.
- The catch book gains a Monsters section per place: caught monsters with count and best weight, others as a dark
  silhouette with "?" and one line: without the secret "Old anglers whisper of a lure that wakes the deep." and with
  it "The Leviathan lure can wake it."

## 9. Integration (integrator)

`kgw_view.ts` loads and saves `TACKLE_KEY` through `uiPrefs` (debounced like the catch log), wires the lure bench
into the bench, the rod craft into the craft table, the rack station, `scene.setRack` and `scene.setTackle`, and the
clue triggers it owns (`bell-echo`, `fire-story`). A found clue shows the guide card with its title and text.
Real-UI proof: `desktop/scripts/demo_p_worlds_kg10.mjs` (wide and narrow).
