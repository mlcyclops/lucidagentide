# P-WORLDS.KG16: camp life (faster walks, advanced fishing, the spit roast, bow hunting, leaf labels)

Binding contract for ADR-0721. Shared types: `desktop/renderer/kgw_camp_types.ts` (import them; never redeclare).

## 1. What the owner asked for

1. The avatar walks too slowly when something is selected: a click on a target should get it there faster.
2. Fishing keeps today's easy rules as the default and gains an optional Advanced mode with real techniques.
3. A landed fish can be kept for the fire. At the lit fire pit it goes on a spit, sizzles while it roasts, comes off and
   is eaten; some meals hold a special item, which goes to the Chest of Wonders (and can be set out in the cabin).
4. Bow hunting in the woods behind the cabin: animals that wander, notice and flee; easy, forgiving aim by default;
   the game is kept for the fire and roasted the same way, with its own special finds.
5. A Show labels option that names the knowledge graph's leaves in the world, to make exploring easier.

## 2. Files and owners (one owner per file)

| File | Owner | What |
|---|---|---|
| `kgw_camp_types.ts` | integrator | shared types (written) |
| `kgw_fishing_model.ts`, `kgw_fishing_model.test.ts`, `kgw_fishing.ts`, `kgw_fishing_gfx.ts` | slice FISH | Advanced mode, keep or release |
| `kgw_cook.ts`, `kgw_cook.test.ts`, `kgw_cook_ui.ts`, `kgw_sound_camp.ts`, `kgw_sound.ts` (only: add `export` to `noise` and `glide`) | slice COOK | larder, cooking rules, finds, the cook panel, camp sounds |
| `kgw_spit.ts`, `kgw_spit.test.ts` | slice SPIT | the spit roast over the fire pit, food meshes, sizzle effects |
| `kgw_hunt_model.ts`, `kgw_hunt_model.test.ts`, `kgw_hunt.ts` | slice HUNT | hunting rules and the hunting HUD |
| `kgw_animals.ts`, `kgw_animals.test.ts`, `kgw_hunt_gfx.ts` | slice GAME | animal models, the bow, arrows, hunting effects |
| `kgw_props.ts` | slice PROPS | ten new find props (a separate list) |
| `kgw_scene.ts`, `kgw_view.ts`, `kgw_model.ts`, `kgw_points.ts`, `kgw_gait.ts`, `styles.css`, `ui_pref_keys.ts`, docs, demo | integrator | wiring, walking speed, labels, camera, CSS |

CSS: slices never edit `styles.css`. Each slice writes its rules to `local://kg16-css-<slice>.css` (lowercase slice
name); the integrator merges them. Use the existing world tokens (`--txt`, `--txt-2`, `--bg-2`, `--line`, `--accent`,
`--ease-out`) and the harmonica panel (`.kgw-harp`) and fishing panel (`.kgw-fish`) rules in `styles.css` as the
look to match. Class prefixes: `.kgw-cook-*`, `.kgw-hunt-*`, `.kgw-fish-*` (new rules only).

Rules for every file: first lines `// Copyright (c) 2026 TechLead 187 LLC` and `// SPDX-License-Identifier: BUSL-1.1`;
no U+2014 or U+2013 anywhere (use a hyphen with spaces, a comma, a colon or parentheses); every UI label stays on one
line (ellipsize, never wrap mid-word); no new `EventName`; Node or browser built-ins plus `three` only; `update()` and
per-frame paths allocate nothing; pure model files import no three.js and no DOM; every geometry, material and texture
a module makes is freed by its `dispose()`. Subagents do not run builds, tests or browsers: the integrator does.

## 3. Walking faster to a target (integrator)

A walk started by a click (a station, the fire, the dock, a tree, open ground, the woods) runs: the run blend eases to 1
while more than 3 m of route remain and back to a walk over the last 1.2 m, so the avatar arrives at a walk and the
gait's no-slide stride holds. Shift and the walk keys are unchanged. `gaitSpeeds`: run = 2.4 x walk (was 2.2).

## 4. Advanced fishing (slice FISH)

Easy stays exactly today's rules (a seeded simulation over the same random stream gives identical states with
`mode: "easy"`). Advanced is opt-in from a two-way switch in the fishing panel's header ("Easy" | "Advanced"), saved by
the owner through `prefs()` / `setPrefs()`.

Model (`kgw_fishing_model.ts`, pure, tested):
- `export type FishMode = "easy" | "advanced"; export type Technique = "float" | "twitch" | "slow-roll" | "bottom";`
- `export interface FishPrefs { readonly v: 1; readonly mode: FishMode; readonly technique: Technique; readonly drag: 1 | 2 | 3 | 4 | 5 }`,
  `DEFAULT_FISH_PREFS` (easy, float, 3), `parseFishPrefs(raw)`, `FISH_PREFS_KEY = "lucid.kgw.fishpro.v1"`.
- Aimed cast (advanced): the power bar sweeps up and down while held (period about 1.4 s) instead of filling once; the
  cast takes an `aim` in -1..1 (A and D, or the arrow keys, while charging). Each style has three hot spots (named
  structure: lily pads, a sunken log, a drop-off, a weed line, a coral head) at fixed (aim, distance). A bobber landing
  within 1.5 m of one shortens the wait (x0.6) and doubles the bite weight of species that like that structure.
- Techniques (advanced, chosen before the cast in a chip row): each species has a favored technique (by family: bass
  twitch, catfish bottom, trout and salmon slow roll, panfish float; extend sensibly for every species and style).
  While waiting the player works the lure: Twitch is a tap of Space on a pulse every 1.2 s (on beat within 0.18 s);
  Slow roll is holding Reel so the line creeps in at a steady pace (a pace band); Bottom is a tap every 3 s to lift it
  off the bottom; Float is still (no input, and a twitch spooks). `workQuality` 0..1 (a decaying score of good inputs)
  multiplies the favored species' bite weight up to x2.5 and shortens the wait.
- Hook set (advanced): the bite window is 0.9 s (easy 1.5 s); a strike in its first 0.35 s is `perfect` (the fish cannot
  throw the hook). Otherwise head shakes during the fight can throw the hook when slack passes a threshold: a new loss
  `"thrown"` (it costs no lure).
- Drag (advanced): 1..5 with `[` and `]`. Higher drag reels faster and builds tension faster; lower drag lets line slip
  when tension passes the safe band (the fish gains distance instead of the line snapping until tension is extreme).
- Side pressure (advanced): the hooked fish runs left or right (`run` -1..1, changes every 2 to 5 s). Steering the rod
  the other way (A and D) drains its stamina x1.8; steering with it raises tension x1.3.
- Reward: advanced catches weigh x1.15 on average and rare and legendary bite weights are x1.6. `FishCatch` gains
  optional `mode`, `technique`, `perfect` fields (`recordCatch` and `parseCatchLog` stay compatible).

Panel (`kgw_fishing.ts`): the Easy | Advanced switch, the technique chips and the drag control (advanced only), a
pulse ring for Twitch and a pace band for Slow roll, an aim needle on the cast bar, side-pressure arrows during the
fight, the hot spots named in the cue line ("Cast near the sunken log"). The cue line always says what to do next.
After a catch the catch card shows two buttons: "Keep for the fire" (primary) and "Let it go". Keep calls
`d.onKeep(c)`; a "full" answer shows "Your basket is full. Cook something first." and keeps the buttons.
New deps: `prefs(): FishPrefs`, `setPrefs(p: FishPrefs): void`, `onKeep(c: FishCatch): "kept" | "full"`;
`onCatch(c)` now receives the extended `FishCatch`. Monsters are not kept (their card has no Keep button).
Probe adds `mode`, `technique`, `drag`, `aim`, `hot: string | null` (the hot spot the bobber is near), `work` (0..1),
`kept: boolean | null` (the last card's choice).
Graphics (`kgw_fishing_gfx.ts`): the hot spots as faint ripple rings and a marker on the water in Advanced, the cast's
aim line while charging, the line bending with side pressure.

## 5. Cooking (slices COOK and SPIT)

`kgw_cook.ts` (pure, tested):
- Larder: `LARDER_KEY = "lucid.kgw.larder.v1"`, `LARDER_MAX = 12`, `interface LarderSave { v: 1; items: LarderItem[] }`,
  `parseLarder(raw): LarderSave` (never throws), `addFood(s, f: Omit<LarderItem, "id">, rand): { save; item | null }`
  (null when full), `takeFood(s, id): { save; item | null }`, `fishFood(c: FishCatch, style, now): Omit<LarderItem,"id"> | null`
  (null for monsters; name and rarity from SPECIES), `gameFood(species: GameSpecies, lb, style, now)`.
- Cooking: `newCook(food: LarderItem, o: { manual: boolean }): CookState`; `stepCook(s, dt, i: { lit: boolean; turn: boolean; raised: boolean }, rand)`
  (auto turns one turn per 6 s; manual turns only while `turn` is held; the sector facing the coals takes heat, its
  neighbors less; the cook time to "done" is about 18 s for a 1 lb fish, scaled by the cube root of weight, game x1.4;
  raised halves the heat; flare-ups happen only in manual mode, about every 8 to 14 s, last 1.5 s and triple the heat
  until raised); `doneness(s): { min; max; mean; grade: CookGrade }` with raw under 0.5 anywhere, rare under 0.85,
  perfect when every sector is in 0.9..1.3, done otherwise up to 1.6, charred when any sector passes 1.6;
  `spitView(s, lit): SpitView`; `takeOff(s): CookGrade`.
- Finds: `FIND_TABLE` (fish and game lists of `{ item: "p:<prop id>", rarity, species?: string[] }`), and
  `eatFind(food, grade, owned: ReadonlySet<string>, rand): { item: string; rarity } | null`. Chance: fish 0.22, game 0.3;
  rare food +0.15, legendary food always; perfect x1.5, charred x0.5, raw never. Rarity roll 55 / 30 / 12 / 3 percent
  (a legendary food shifts it one step up); within a rarity, items matching the species first, then items not owned yet.
  Fish finds: `p:old-key`, `p:red-bobber` (common); `p:silver-dollar`, `p:fishing-lure`, `p:brass-compass` (uncommon);
  `p:gold-ring`, `p:message-bottle`, `p:moon-pearl-oyster`, `p:pocket-watch` (rare); `p:golden-scale` (legendary).
  Game finds: `p:lucky-wishbone`, `p:acorn`, `p:pinecone` (common); `p:flint-arrowhead`, `p:turkey-fan` (turkey),
  `p:deer-antler` (deer) (uncommon); `p:boar-tusk` (boar), `p:geode` (rare); `p:golden-arrow`, `p:golden-acorn` (legendary).

`kgw_cook_ui.ts`: a panel at the bottom center (the harmonica panel's place and size, `max-height: 46%`), two columns:
the basket (the larder's items with a small fish or game glyph, name, weight, rarity; empty: "Nothing to cook yet.
Catch a fish or go hunting.") and the spit (a doneness strip of the 8 sectors, a big grade word, the cue line).
Phases: pick, cooking, ready (taken off), eating, result.
- Pick: choose an item, then "Put it on the spit" (disabled with "Light the fire first" and a Light the fire button when
  the fire is out).
- Cooking: "Turn it for me" switch (on by default: auto turn, no flare-ups); with it off, hold Turn (or Space) to turn
  and Raise (R) to lift the spit through flare-ups. "Take it off" (Enter) any time; the cue says "Almost there",
  "Perfect, take it off!", "It's burning!".
- Ready: the grade and "Eat it" (primary) or "Put it back in the basket" (raw only, keeps it).
- Eating: calls `d.onEat(food, grade)` which returns the eating's seconds; the panel waits, then calls
  `d.onEaten(food, grade)` which returns `{ find: { label: string; rarity: KgwRarity; blurb: string } | null; points: number }`.
- Result: "Delicious!" (or "A bit burnt, but tasty." / "Still warm.") and the find, "You found an Old Gold Ring inside!
  It is in your Chest of Wonders." with the rarity color, then "Cook another" and "Done".
Deps: `stage`, `larder(): LarderSave`, `setLarder(s)`, `lit(): boolean`, `light(): void`, `view(v: SpitView | null, dt)`
(the scene draws the spit each tick; null clears it), `onEat`, `onEaten`, `onClose()`, `prefs()/setPrefs()` for the
auto-turn switch (`{ v: 1; auto: boolean }`, `COOK_PREFS_KEY = "lucid.kgw.cookpro.v1"`). API like the harmonica
panel: `open()`, `close()`, `isOpen()`, `escape()`, `tick(dt)`, `probe(): { open; phase; food: string | null; grade; mean; auto; flare; sizzle }`.
Keys (capture phase, ignored while typing): Space turn (manual), R raise, Enter take off / eat. Esc goes through the
world's handler (escape()).

`kgw_sound_camp.ts`: `startSizzle(): { set(level: number): void; stop(): void } | null` (a looped filtered noise bed
with random pops, level 0..1, eased), `playBite()`, `playBowDraw(level)`, `playBowRelease()`, `playArrowHit(kind: "animal" | "ground" | "tree")`,
`playFlare()`, `playFind(rarity)`. Built on `soundContext()`, `noise()` and `glide()` from `kgw_sound.ts`.

`kgw_spit.ts` (slice SPIT): `createSpit(kit: WorldKit, o: { tier: PerfTier; style: KgwCabinStyle }): KgwSpit` where
`interface KgwSpit extends KgwPart { set(v: SpitView | null): void; foodMesh(): THREE.Object3D | null; detachFood(): THREE.Object3D | null; probe(): { food: string | null; angle: number; char: number; drips: number } }`.
Built in the fire pit's local frame (the pit's center at the origin, ground y 0; the stone ring's radius is 0.72, 0.8 on
the island; the flames rise to about 0.9): two forked green-wood uprights just outside the ring at x = +-0.95 (+-1.04 on
the island, past its coral rocks), a crossbar with a crank handle on the +x end, the spit rod at y 1.14 (y 1.34 raised,
notches visible on the uprights; amended from 1.0 and 1.22 after the real-UI check: lower, the food sat in the flames'
glare). The fire pit's light is a hand's width under the food, so the food's lighting is held under its own color (plus its
glow) and the browning always reads.
`set()` puts the food on the rod: a fish uses `fishGeometry(species, tier)` from `kgw_fish_meshes.ts` sized by
`fishLengthM(species, lb)` (head toward -x, skewered through, belly down); game is a dressed roast (a whole bird for
turkey and fowl, a haunch roast for deer, a rack roast for boar, a small whole roast for rabbit; no heads, no gore),
sized from the weight. Browning: a shader or per-vertex color that reads the 8 sectors about the rod's axis: raw
(the species' own colors, or pink and pale for game) to golden brown to dark char, with a glossy sheen while it
sizzles. Effects scale with `sizzle` and `flare`: fat drips falling into the coals with a small flash, steam and thin
smoke rising, a few sparks; a flare-up is a flame tongue licking up the food. The crank turns with `angle`.
`detachFood()` hands the cooked food mesh to the scene (for eating) and removes it from the spit. Triangle budget for
spit plus food plus effects: 6000 on full, 2500 on minimal.

## 6. Hunting (slices HUNT and GAME)

`kgw_hunt_model.ts` (pure, tested):
- `GAME: readonly GameDef[]` with `{ id: GameSpecies; name; rarity; lb: [min, max]; walk; flee; alertR; styles: FishStyle[]; spawnWeight }`:
  deer (uncommon, 90..180 lb, florida and ozarks), turkey (common, 10..24, florida and ozarks), rabbit (common, 2..4,
  all), boar (rare, 90..220, florida, ozarks and island), fowl (common, 2..4, island). A rare "trophy" chance (5%) for
  deer and boar: rarity "legendary", weight at the top of the range, scale 1.2.
- `newHunt(style, area: HuntArea, seed: number): HuntState`; `stepHunt(s, dt, hunter: { x; z; moving: boolean }, rand): HuntEvent[]`
  where `HuntEvent = { kind: "spawn" | "alert" | "flee" | "hit" | "miss" | "gone"; animal?: number; arrow?: number }`.
  Three to five animals at a time (respawn after 6 to 12 s out of the hunter's sight line, at least 14 m away); they
  graze and walk between points in the area, turn alert when the hunter comes within `alertR` while moving (half that
  standing still) or an arrow lands within 3 m, then flee away from the hunter at `flee` speed for 4 to 6 s and settle.
  A downed animal stays "down" 2.5 s, then "gone".
- Bow: `startDraw(s)`, `stepHunt` grows `draw` to 1 over 0.9 s while drawing; `loose(s, aim: { origin: Vec3; dir: Vec3 }, o: HuntOptions): ArrowView | null`
  (no shot under 0.15 draw); speed 18 + 20 x draw m/s, gravity 9.8; easy aim gives the arrow a homing nudge (at most
  6 degrees total) toward the locked target and hit capsules 1.5x (rabbits and fowl 1.8x).
- `aimAssist(s, aim, o): { dir: Vec3; target: number | null }`: with easy aim, a dir within 7 degrees of an animal's
  center (not down or gone) snaps two thirds of the way to it; the nearest such animal is the target.
- `pathOf(aim, draw, n): number[]` the predicted path as triples (until it falls under y 0 or 40 m).
- Hits: segment against each animal's capsule and head sphere (GAME_BODY scaled), the first along the path. A hit puts
  the animal down and emits "hit"; an arrow under y 0 or past 60 m is "stuck" (or removed past 60 m) with "miss".
- `HuntOptions { readonly v: 1; readonly easy: boolean; readonly path: boolean; readonly slow: boolean }`,
  `DEFAULT_HUNT_OPTIONS` (all true), `HUNT_PREFS_KEY = "lucid.kgw.huntpro.v1"`, `parseHuntOptions(raw)`.
  `slow`: while fully drawn time runs at 0.5 for at most 2 s (the HUD scales dt it passes to stepHunt and to the view).
- `huntView(s, aim, target, path): HuntView`.

`kgw_hunt.ts` (HUD): `createHunt(d: KgwHuntDeps): KgwHunt` with `open()`, `close()`, `isOpen()`, `escape()`,
`tick(dt)`, `probe()`. Deps: `stage`, `style()`, `area(): HuntArea`, `hunter(): { x; z; moving: boolean }`,
`aim(clientX, clientY): { origin: Vec3; dir: Vec3 } | null` (the scene's ray from the camera through the point, turned
into a shot from the bow), `project(p: Vec3): { x: number; y: number; on: boolean }` (stage pixels), `view(v: HuntView | null, dt)`
(the scene draws it), `onBag(a: { species: GameSpecies; name: string; lb: number; rarity: KgwRarity }): "kept" | "full"`,
`onClose()`, `options()/setOptions(o)`, `seed?: number`.
- The pointer moves a reticle over the stage (a crosshair that tightens as the bow draws and turns gold on a locked
  target); hold the left button or Space to draw, let go to shoot; right-drag still turns the camera (the scene's).
- A compact panel at the bottom center: the cue line ("Find an animal in the woods", "Hold to draw, let go to shoot",
  "Locked on: wild turkey", "It ran off. Wait for it to settle."), a draw meter, options as small switches (Easy aim,
  Arrow path, Slow motion), "Done" (Esc). A small tally (animals bagged this trip).
- A hit shows a card at the top center: "You bagged a wild turkey! 14.2 lb" with the rarity, "Added to your basket"
  (or "Your basket is full. Cook something first."), auto-hides after 4 s. Points come from the owner.
- Markers: an animal offscreen gets an edge arrow (from `project`) so the player can find it.
- Probe: `{ open; draw; drawing; animals: { id; species; state; x; z }[]; arrows: number; target: number | null; bagged: number; last: string | null }`.

`kgw_animals.ts` (slice GAME): `buildAnimal(kit: WorldKit, species: GameSpecies, o: { tier: PerfTier; style: FishStyle; seed: number }): KgwAnimal`
with `interface KgwAnimal { readonly group: THREE.Group; pose(a: AnimalView, t: number, dt: number, motion: boolean): void; dispose(): void; readonly tris: number }`.
Toon materials and ink outlines from the kit (as `kgw_gators.ts` does), built to GAME_BODY (length, height, capsule) so
the hit test matches what is seen; legs jointed and animated by ground speed (a walk and a gallop for deer and boar,
a hop for the rabbit, a strut for the birds), grazing (head down), alert (head up, ears and tail up, frozen), fleeing
(full speed gait, the deer's white tail up), down (it lies on its side, eases over in 0.6 s, then a soft sparkle and
it fades on "gone"; no blood). Deer: tan coat, white belly and throat, antlers on bucks (half of them). Turkey: bronze
body, fan tail that fans when alert, red wattle. Rabbit: brown-grey, white tail. Boar: dark bristly coat, tusks, a
crest. Fowl (island): a jungle fowl rooster, red and gold with a green tail. Budget per animal: 1800 triangles on full,
700 on minimal.

`kgw_hunt_gfx.ts` (slice GAME): `createHuntGfx(kit: WorldKit, o: { tier: PerfTier; style: FishStyle }): KgwHuntGfx` with
`interface KgwHuntGfx extends KgwPart { sync(v: HuntView | null): void; readonly bow: THREE.Group; setDraw(d: number): void; bowGrip(out: THREE.Vector3): THREE.Vector3; bowNock(out: THREE.Vector3): THREE.Vector3; probe(): { animals: number; arrows: number; path: boolean } }`.
It keeps one KgwAnimal per animal id (made on first sight, disposed on "gone"), arrows (shaft, fletching, a faint
trail while flying; stuck arrows stand where they landed and fade), a small burst of stars and leaves on a hit, the
dotted arrow path (camera-facing dots, fading with distance), a gold ring on the ground under the locked target. The
bow (a recurve, about 1.1 m for a 1.1 m avatar scaled by the scene) is a group the scene parents to the avatar: grip
at its origin, limbs along local +Y and -Y, the string on the -Z side; `setDraw(d)` pulls the string back to 0.45 m at
1 and bends the limbs; `bowGrip` and `bowNock` return the grip and the nock point in world space (for the hands).
Budget: the hunt effects 3000 triangles beyond the animals.

## 7. New find props (slice PROPS)

A second list in `kgw_props.ts`, `export const KGW_FIND_PROPS: readonly KgwPropDef[]`, kept out of `KGW_PROPS` so the
treasure eggs of existing forests do not change. `buildProp` builds these ids too, with the same normalization.
Ids (saved: never rename): `gold-ring` "Old Gold Ring" rare lake, `silver-dollar` "Old Silver Dollar" uncommon lake,
`message-bottle` "Message in a Bottle" rare lake, `golden-scale` "Golden Fish Scale" legendary lake, `flint-arrowhead`
"Flint Arrowhead" uncommon forest, `turkey-fan` "Turkey Feather Fan" uncommon forest, `lucky-wishbone` "Lucky Wishbone"
common forest, `boar-tusk` "Boar Tusk Charm" rare forest, `golden-arrow` "Golden Arrow" legendary forest,
`hunters-horn` "Hunter's Horn" rare forest (not in the find tables yet: a reward for ten animals bagged). Each with a
one-sentence blurb in the catalog's voice and its own small procedural model in the style of the existing builders.

## 8. Integrator wiring

- The fire card gains "Cook" (primary once the fire is lit and the basket holds something; the card says how many):
  the avatar stays seated, the camera frames the spit from across the fire with the cook seated behind the flames
  (`scene.cookCam(on)`), the cook panel opens; `view()` drives `scene.spit(v)`. Eating: the cooked food goes into the
  avatar's hands at its mouth (the KG13 hand hold, as the harmonica, at most about two faces wide), the camera comes to
  the face close-up (`faceCam("face")`), four bites shrink it over `EAT_S` (3.6 s), then back to the spit.
  `onEaten`: `eatFind` with the owned items, `grant()` into the chest with key `meal:<food id>:<kept at>`, points.
- The woods: a hunting stand behind the cabin (a stump, a bow leaning on it, a quiver, a straw target) is clickable like
  the fire pit; the avatar runs there and stands on its woods side; its card offers "Go hunting" and "Not now". Hunting
  mode: the bow in front of the chest within the arms' reach, held by both hands (the KG13 hold: the left at the grip,
  the right at the nock, looked for again a few times when the first look came mid-step), the follow camera pulled in to
  3.6 m behind, the left mouse button left to the HUD (the right still turns the camera; a click no longer walks), the
  walk keys still walk. The animals live in `HuntArea` (a 13 m disk centered 18 m behind the house, only past 5.5 m
  behind its back wall, away from the stand), drawn only while hunting. Ten animals bagged grant the Hunter's Horn.
- Points: `cook` (by grade), `find` (by rarity), `hunt` (by species, first of a species).
- Show labels (View menu, "Show labels", saved in `KgwSave.labels`, off by default): a DOM layer over the stage names
  the leaves the camera sees, the crown roots (each tree's topic) larger and named out to 140 m, other leaves within
  48 m, the most connected and nearest first, never overlapping (greedy by priority over estimated text boxes, at most
  60), fading a little with distance, hidden in the Cabin and while an activity panel is open; a click on a label opens
  its leaf.
- The world's hint line steps aside (visibility hidden) under the fishing, cooking and hunting panels, as it does under
  the harmonica.

## 9. Acceptance

Unit tests: easy fishing unchanged (seeded), advanced techniques, perfect strike, thrown hook, drag slip, side pressure,
prefs parsing; larder limits and parsing; cook timing, grades, flare-ups manual only, finds odds (seeded sweep within
2 points of the stated chances); hunt spawn inside the area, alert and flee, draw, assist cone, path, capsule hits,
easy versus expert hit radius; animal and spit triangle budgets per tier and dispose freeing everything; props build.
Real UI (`desktop/scripts/demo_p_worlds_kg16.mjs`, wide and narrow): a clicked walk runs, Advanced fishing lands a fish
and keeps it, the spit roast sizzles over the lit fire, the fish is eaten and a find reaches the chest, a hunt bags an
animal that is roasted and eaten, labels on and off, Esc back home.
