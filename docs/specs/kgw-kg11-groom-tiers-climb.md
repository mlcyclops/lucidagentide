# P-WORLDS.KG11 (ADR-0716): grooming while you forge, points and tiers, climbing the trees, rods that read from above

Binding contract for the builders. Read `AGENTS.md` first: invariants 3 (fail-closed), 5 (untrusted content delimited,
scanned, late), 8 (events use existing `EventName` values only: `harness/contracts.ts` is frozen, add NO event name),
11 (UI labels), "Writing style" (no U+2014 or U+2013), "Licensing" (BUSL-1.1 header on new files), and the two
keystones (the semantic-promotion gate). Read `docs/specs/kgw-kg10-tackle.md` (the tackle this builds on) and
ADR-0710, ADR-0714, ADR-0715. Everything visual is procedural. Pure modules take injected `rand` / `now`.

## 1. What the owner asked for

1. The rods in the rack read poorly from the overhead cabin view: make them legible from there.
2. Every time a lure or rod is forged, offer an optional KG grooming pass: an agent reviews the user's chat history
   in a folder or repo (or a newly picked folder, files, a URL, or one of their knowledge graphs) and finds missed
   connections and facts about the user, while the user keeps playing. At the end the forged lure or rod is
   presented first with a success fanfare (trumpets), then the proposed KG updates for the user to accept or reject.
3. A points system and player tiers that grant special capabilities and special lures and rods.
4. The avatar climbs the grove's trees with the up arrow, with guidance, and discovers treasures, lures and rods.

## 2. Files and owners (one writer per file)

| File | Owner | New / edit |
|---|---|---|
| `desktop/kgw_groom.ts`, `desktop/kgw_groom.test.ts`, `desktop/kgw_groom_job.ts`, `desktop/kgw_groom_job.test.ts`, `desktop/kgw_url_fetch.ts`, `desktop/kgw_url_fetch.test.ts`, `desktop/dev.ts` (groom routes only), `desktop/renderer/bridge.ts` (groom methods only), `desktop/scripts/fleet_demo/scripts/14_kgw_groom.json` | GroomServer | new / edit |
| `desktop/renderer/kgw_groom_offer.ts`, `kgw_groom_hud.ts`, `kgw_groom_review.ts`, `kgw_reveal.ts`, `kgw_sound.ts` (new sounds only), `kgw_groom.css` | GroomUI | new / edit |
| `desktop/renderer/kgw_points.ts`, `kgw_points.test.ts` | PointsModel | new |
| `desktop/renderer/kgw_tiers.ts`, `kgw_tiers.css` | PointsUI | new |
| `desktop/renderer/kgw_climb.ts`, `kgw_climb.test.ts` | ClimbModel | new |
| `desktop/renderer/kgw_scene.ts`, `kgw_cabin.ts` | SceneClimb | edit |
| `desktop/renderer/kgw_tackle_meshes.ts`, `kgw_tackle_meshes.test.ts` | TackleMeshes | edit |
| `desktop/renderer/kgw_tackle.ts`, `kgw_tackle.test.ts` | TackleModel | edit |
| `desktop/renderer/kgw_lure_bench.ts`, `kgw_rod_craft.ts` | ForgeHooks | edit |
| `desktop/renderer/kgw_fishing.ts` | FishingHud | edit |
| `desktop/renderer/kgw_view.ts`, `styles.css`, `DECISIONS.md`, `PROGRESS.md`, `Makefile`, `desktop/scripts/demo_p_worlds_kg11.mjs` | integrator | edit |

UI slices put CSS in their own `.css` file; the integrator moves it into `styles.css`.

## 3. Rods legible from above (TackleMeshes, SceneClimb)

- `kgw_tackle_meshes.ts`: `rodGeometry(b, tier, o?: { display?: boolean })`. With `display: true` (the rack): the
  blank radius x2.6, the handle and reel x1.6, a bright 3 cm band of the `wrap` color every 0.3 m, a 4 cm tip bead in
  the wrap color, and the reel's spool face in the wrap color, so each rod reads as a distinct colored stripe from
  4 to 9 m away. Default (no option) stays exactly as today. Display rods stay within 1800 triangles.
- `kgw_scene.ts` `drawRack`: display rods; lean them so a 3.6 m rod shows at least 0.7 of its length (spread the
  lean, let the tip pass the top bar toward the wall, but never through the wall or the roof); and a small warm spot
  light or a light emissive plank above the rack only on the `full` tier, so the rack is not in shadow from above.
  Verify by reasoning about the default cabin camera (`CABIN_OFF = (0, 5.2, 6.4)`).

## 4. Grooming (GroomServer server side)

### Sources and request
```ts
// desktop/renderer/bridge.ts (types exported from bridge.ts, mirrored on the server)
export type KgwGroomSource =
  | { kind: "folder"; path: string }          // a chat export folder or zip, a repo or a markdown folder (readKbSources)
  | { kind: "files"; paths: string[] }        // pdf, docx, md, markdown, txt, html, htm (the craft rules: 40 files, 25 MB)
  | { kind: "upload"; path: string }          // a file the browser build uploaded through /api/kgw/chat-file
  | { kind: "url"; url: string }              // one public http(s) page (kgw_url_fetch.ts)
  | { kind: "kg"; kgId: string };             // groom a knowledge graph against itself (its own pages as sources)
export type KgwGroomDepth = "standard" | "deep";        // standard: up to 40 documents; deep (a tier perk): up to 120
export interface KgwGroomStart { source: KgwGroomSource; kgId: string; depth: KgwGroomDepth; reason: "lure" | "rod" | "manual" }
export interface KgwGroomStatusView {
  jobId: string; state: "running" | "done" | "failed" | "cancelled";
  phase: "reading" | "thinking" | "screening" | "done";
  docs: number; total: number;                          // documents reviewed of those to review
  found: { links: number; facts: number; pages: number };
  withheld: number;                                     // proposals the scanner blocked
  startedAt: number; etaSec: number | null; error: string | null;
}
export interface KgwGroomProposals {
  jobId: string; kgId: string; kgName: string; source: string;   // source: a short human label (folder name, host, file count)
  links: { id: string; from: { id: string; title: string }; to: { id: string; title: string }; relation: string; why: string; cite: string }[];
  facts: { id: string; statement: string; why: string; cite: string }[];      // about the user, second person ("You ...")
  pages: { id: string; title: string; summary: string; why: string; cite: string; links: string[] }[];  // new pages, links to existing page ids
  withheld: number;
}
// bridge methods
kgwGroomStart(req: KgwGroomStart): Promise<{ jobId: string } | { error: string }>;
kgwGroomStatus(jobId: string): Promise<KgwGroomStatusView | null>;
kgwGroomCancel(jobId: string): Promise<{ ok: boolean }>;
kgwGroomResult(jobId: string): Promise<KgwGroomProposals | null>;
kgwGroomCommit(req: { jobId: string; accept: string[] }): Promise<{ links: number; facts: number; pages: number } | { error: string }>;
kgwGroomActive(): Promise<KgwGroomStatusView | null>;   // the running or last finished, uncommitted job (survives a world reopen)
```
Routes in `desktop/dev.ts` (UI token only, NOT in `AGENT_ROUTES`): `POST /api/kgw/groom`, `GET /api/kgw/groom/status?job=`,
`POST /api/kgw/groom/cancel`, `GET /api/kgw/groom/result?job=`, `POST /api/kgw/groom/commit`, `GET /api/kgw/groom/active`.
Refused with a one-line reason: an unknown or read-only target KG (`kgwTarget`), a missing source, under CUI lockdown
for `url` (find how `/api/kgw/music` refuses under lockdown and reuse it), a second groom while one runs.

### The pass (`desktop/kgw_groom.ts`, pure; `desktop/kgw_groom_job.ts`, the runner)
- Reading: reuse `readKbSources` (chat exports through the vendor adapters, markdown and repo walks), the craft
  attachment reader for files (`promptWithAttachments` or the function under it), `kgw_url_fetch.ts` for a URL, and
  `/api/kb/page` style reads for `kg`. Every document is scanned fail-closed (`scanAndDecideLarge(kbScanner(), text)`)
  before it reaches a prompt; a blocked document is skipped and counted in `withheld`.
- Thinking: one `backend.complete(GROOM_SYSTEM, user, { model, signal })` per document (the model `/api/kgw/draft` uses).
  `GROOM_SYSTEM` is a constant (frozen, no volatile bytes). The user message carries the target KG's page index (id
  and title, at most 400, highest degree first) and then the document inside `fenceUntrusted(...)` LAST. The model
  answers JSON `{ links: [{ from, to, relation, why }], facts: [{ statement, why }], pages: [{ key, title, summary, why, links }] }`
  where `from`/`to`/`links` are existing page ids or a `key` of a page proposed in the same answer.
- Screening: `parseGroom` validates shape and caps (per document at most 8 links, 5 facts, 3 pages; strings capped:
  relation 60, why 240, statement 200, title 120, summary 600), drops links to unknown ids, self links, links that
  already exist (`listLinks`), duplicates across documents (by from, to, relation lowercased), and re-scans every
  proposal text (a blocked one is withheld). Facts must be about the user and must not contain secrets (reuse the
  scanner; drop anything that looks like a credential, an email address, a phone number or a street address).
  `cite` is the document's label (conversation title, file name, URL host and path), never its text.
- The runner: one groom at a time (its own slot, independent of the batch ingest), cancel at document boundaries,
  progress after every document, ETA from the mean time per document, results kept in memory until committed or for
  24 hours. A per-document exception is counted and skipped (never fails the job unless every document failed).
- Commit: accepted links and pages go into the target compiled KG the way `commitDraft` stores crafted pages
  (re-scanned, `trustLabel: "untrusted"`, `sourcePath: kgw-groom:<sha16>`, changelog action `groomed`). Accepted facts
  go into the personal graph only because the user accepted each one: write them through the same path the user's
  own fact edits use (find it in `desktop/personal.ts` / `harness/personal/store.ts`), with provenance naming the
  groom job, and record the user's approval the way `harness/memory/promotion_gate.ts` expects (`approval_events`)
  if facts need it to be usable. Nothing is written without an explicit accept; nothing from a withheld proposal is
  ever offered. Unaccepted proposals are dropped.
- QA: add `desktop/scripts/fleet_demo/scripts/14_kgw_groom.json` so the scripted fake agent answers the groom prompt
  with a small valid proposal set (study how `11_kgw_draft.json` and `13_kb_compile.json` match their prompts).

### URL fetch (`desktop/kgw_url_fetch.ts`)
`safeFetchText(url, o?: { maxBytes?: number; timeoutMs?: number; resolve?: (host) => Promise<string[]>; fetch?: typeof fetch })`
returns `{ ok: true; text: string; title: string; finalUrl: string } | { ok: false; reason: string }`. Refuses: non
http(s) schemes, credentials in the URL, ports other than 80/443, hosts that resolve to loopback, private (RFC 1918,
fc00::/7), link-local, CGNAT, multicast or unspecified addresses (every resolved address is checked, and the
connection goes to a checked address), more than 3 redirects (each re-validated), bodies over 2 MB (default), content
types other than text/html, text/plain, text/markdown, application/json, 15 s (default). HTML becomes text (scripts,
styles and tags stripped, entities decoded, whitespace collapsed). Tests use the injected `resolve` and `fetch`.

## 5. Grooming in the world (GroomUI)

```ts
// kgw_groom_offer.ts
export interface KgwForged { kind: "lure" | "rod"; id: string; name: string; svg: string }   // svg from lureSvg / rodSvg
export interface KgwGroomOfferDeps {
  stage: HTMLElement;
  kgs(): Promise<{ id: string; name: string; readOnly: boolean }[]>;    // bridge.kbList, writable first
  lastSource(): KgwGroomSource | null; rememberSource(s: KgwGroomSource): void;
  depth(): KgwGroomDepth;                                                 // "deep" when the player's tier allows it
  start(req: KgwGroomStart): Promise<{ jobId: string } | { error: string }>;
  revealNow(item: KgwForged): void;                                       // "Just show me my lure": the reveal right away
  onStarted(item: KgwForged, jobId: string): void;
}
export function openGroomOffer(d: KgwGroomOfferDeps, item: KgwForged): { close(): void; isOpen(): boolean; escape(): boolean };
```
- A `.kgw-frame` dialog: "Your <name> is cooling on the anvil. While it cools, Lucid can groom your knowledge."
  Source choices: Last source (when remembered), Chat history folder or repo (folder picker: `bridge.pickFolder` in
  the desktop app, `pickFiles({ folder: true })` upload in the browser build), Pick files, A web page (URL input with
  one line on what is fetched), One of my graphs (list). Target graph select. Buttons: Groom while it cools (primary),
  Just show me my <lure|rod>. Data hooks `data-groom-*`.
```ts
// kgw_groom_hud.ts
export function createGroomHud(d: { stage: HTMLElement; poll(jobId: string): Promise<KgwGroomStatusView | null>; cancel(jobId: string): Promise<unknown>; onEnd(v: KgwGroomStatusView): void }):
  { watch(jobId: string, item: KgwForged | null): void; detach(): void; probe(): { jobId: string | null; state: string | null; docs: number; total: number } };
```
- A small pill at the top left of the stage (clear of the header, the fishing panel and the guide): the forged item's
  little svg, "Grooming: 12 of 40 documents, 7 finds, about 2 min left", a Cancel button; polls every 1.5 s, survives
  dialogs, keeps going while the user fishes or climbs; three missed polls show "Lost the grooming job" and stop.
```ts
// kgw_reveal.ts
export function showReveal(d: { stage: HTMLElement; motion: boolean }, item: KgwForged, o: { after?: { label: string; onClick(): void } }): { close(): void; isOpen(): boolean };
```
- A centered card over the world: rays and sparkles (CSS), the item's svg large, "Your <name> is ready!" and its kind,
  `playFanfare()` (a short brass trumpet fanfare synthesized on its own audio context, 2 to 3 s: a rising call of
  three notes and a held chord, sawtooth through a low-pass with vibrato), then the `after` button ("See what Lucid
  found (9)") or Close. Reduced motion: no rays animation.
```ts
// kgw_groom_review.ts
export function openGroomReview(d: { stage: HTMLElement; commit(accept: string[]): Promise<{ links: number; facts: number; pages: number } | { error: string }>; onDone(r: { links: number; facts: number; pages: number }): void }, p: KgwGroomProposals):
  { close(): void; isOpen(): boolean; escape(): boolean; probe(): { open: boolean; selected: number; total: number } };
```
- A `.kgw-frame` dialog: three sections (New connections: "A, relation, B" with why and cite; About you: statements
  with why and cite; New pages: title, summary, links), every row a checkbox (links and pages checked by default, facts
  UNchecked by default: the user opts in to facts about themselves), Select all / none per section, a footer count,
  Add the chosen ones (primary) and Not now. A withheld count line when > 0 ("3 finds were held back by the scanner").
  Every proposal text goes through `esc()`.
- `kgw_sound.ts`: add `playFanfare()` and `playTierUp()` (a bright two-chord brass sting); nothing else changes.

## 6. Points and tiers (PointsModel, PointsUI)

```ts
// kgw_points.ts (pure)
export type PointsEvent =
  | { kind: "catch"; rarity: KgwRarity; monster: boolean; first: boolean }
  | { kind: "forge-lure"; quality: number } | { kind: "craft-rod" }
  | { kind: "note" } | { kind: "secret" }
  | { kind: "treasure"; rarity: KgwRarity } | { kind: "cache" } | { kind: "crown"; tree: string }
  | { kind: "groom-done" } | { kind: "groom-accepted"; count: number };
export type TierId = "deckhand" | "angler" | "guide" | "captain" | "legend" | "leviathan-master";
export interface TierDef { id: TierId; label: string; min: number; perks: readonly PerkId[]; reward: TierReward | null; blurb: string }
export type PerkId = "pack-plus-one" | "bite-sense" | "climb-sense" | "deep-groom" | "leviathan-pair";
export type TierReward = { kind: "lure"; design: LureDesign; count: number } | { kind: "rod"; design: RodDesign };
export const TIERS: readonly TierDef[];
export interface PointsSave { v: 1; points: number; seen: string[]; log: { at: number; label: string; pts: number }[]; claimed: TierId[] }
export const POINTS_KEY = "lucid.kgw.points.v1";
export const DEFAULT_POINTS: PointsSave;
export function parsePoints(v: unknown): PointsSave;
export function pointsFor(e: PointsEvent): { pts: number; label: string };
export function award(s: PointsSave, e: PointsEvent, key: string, now: number): { save: PointsSave; pts: number; label: string; tierUp: TierDef | null };
export function tierOf(points: number): TierDef;
export function nextTier(points: number): TierDef | null;
export function perks(points: number): ReadonlySet<PerkId>;
export function unclaimed(s: PointsSave): TierDef[];      // reached tiers whose reward is not yet claimed
export function claim(s: PointsSave, id: TierId): PointsSave;
```
- Values: catch common 5, uncommon 10, rare 25, legendary 60, monster 250, first catch of a species +10; forge lure 15
  (+5 at quality >= 0.8); craft rod 20; note 30; secret 100; treasure common 10, uncommon 20, rare 40, legendary 80;
  cache 40; crown 25 (first time per tree); groom done 20; groom accepted 5 each, at most 100 per award.
- `key` makes an award idempotent (`seen`, capped at 4000 newest); `log` keeps the newest 50.
- Tiers: deckhand 0 (no perk), angler 150 (pack-plus-one; reward lure "Angler's Copper Spinner" x6), guide 400
  (bite-sense; reward rod "Guide's Ash Fly Rod", fly reel, light), captain 900 (climb-sense; reward lure "Captain's
  Deep Diver" crankbait large x5), legend 1800 (deep-groom; reward rod "Legend's Carbon Big-Game", x-heavy
  big-game, monster-strong), leviathan-master 3500 (leviathan-pair; reward lure "Moonbone Leviathan" x3). Reward
  ids are fixed (`lure:tier-<id>`, `rod:tier-<id>`) so a claim is granted once. Perks: pack-plus-one adds 1 lure to
  every forged pack; bite-sense shows the fish's size class on the bite; climb-sense makes treasures and tackle
  caches sparkle on the tree being climbed; deep-groom lets a groom read up to 120 documents; leviathan-pair forges
  Leviathan lures two at a time.
```ts
// kgw_tiers.ts
export function createTiers(d: { stage: HTMLElement; header: HTMLElement; points(): PointsSave; claim(id: TierId): void; motion: boolean }):
  { paint(): void; open(): void; close(): void; isOpen(): boolean; escape(): boolean; tierUp(t: TierDef): void; toast(pts: number, label: string): void; probe(): { open: boolean; points: number; tier: TierId } };
```
- A header chip (inserted into `header`, before the Chest button): a star, the points, the tier label, a thin progress
  bar to the next tier; its click opens the Tiers dialog (every tier, its points, perks in plain words, the reward with
  its svg, Claim when reached and unclaimed, the 10 newest awards). `toast(pts, label)`: a "+25 Rare catch" float near
  the chip (stacking, 1.6 s). `tierUp(t)`: a card with `playTierUp()`, the new tier, its perks and its reward with
  Claim.

## 7. Climbing (ClimbModel, SceneClimb)

```ts
// kgw_climb.ts (pure; imports types from kgw_model.ts)
export interface ClimbNode { id: string; pos: Vec3; parent: string | null; children: readonly string[]; leaf: string | null }
export interface ClimbGraph { tree: number; root: string; nodes: ReadonlyMap<string, ClimbNode> }
export function climbGraph(f: KgwForest, tree: number): ClimbGraph;   // "base:<tree>" -> "top:<tree>" (the trunk) -> leaves by parent, palms too
export interface ClimbState { tree: number; from: string; to: string; t: number; choice: number; moving: boolean }
export interface ClimbInput { up: boolean; down: boolean; left: boolean; right: boolean }   // up/down held; left/right edges
export type ClimbEvent = "arrive" | "fork" | "top" | "leaf" | "ground";
export function startClimb(g: ClimbGraph): ClimbState;                // at the base, facing the trunk
export function climbStep(g: ClimbGraph, s: ClimbState, i: ClimbInput, dt: number, speed?: number): { state: ClimbState; ev: ClimbEvent[]; at: string | null };
export function climbPos(g: ClimbGraph, s: ClimbState): Vec3;
export function climbChoices(g: ClimbGraph, s: ClimbState): readonly string[];  // where ↑ goes next from the current node
export function climbHeight(g: ClimbGraph, s: ClimbState): number;
export interface TackleCache { leaf: string; tree: number; kind: "lure" | "rod"; design: LureDesign | RodDesign; count: number }
export function tackleCaches(f: KgwForest): ReadonlyMap<string, TackleCache>;   // deterministic, one per tree (rod on every third)
```
- ↑ held climbs along the current segment toward `to` (speed 1.2 m/s on the trunk, 0.9 on limbs); at a node with
  several children ← / → cycle `choice` (event "fork" when arriving at one); ↑ continues to the chosen child; ↓ held
  climbs back toward the parent and finally the base ("ground"); "top" when reaching the trunk top, "leaf" when reaching
  a leaf node. Cache designs come from `hash01`-style determinism over leaf ids (cache lure ids `lure:cache-<hash8>`,
  rod ids `rod:cache-<hash8>`), with kid-friendly names.
- `kgw_scene.ts`:
  - `KgwSceneEvents.onTree?(tree: number)`: a click on a trunk in grove mode (tag trunk and palm meshes with
    `userData.kgwTree`).
  - Handle: `climbStart(tree: number): void` (avatar outdoors at the tree's base, camera follows from behind and above,
    `outdoor.act = "climb"`), `climbInput(i: ClimbInput): void`, `climbStop(): void` (back home, camera home),
    `climbing(): ClimbState | null`; `KgwSceneEvents.onClimb?(ev: ClimbEvent, at: string | null)`.
  - The scene owns the climb state and steps it in `frame()` with `climbStep`; the avatar is placed at `climbPos`
    (yaw along the segment, activity "dash" while moving, "scan" when still), the camera follows smoothly; the chosen
    next segment glows (a soft ring at the next node and a brighter limb), uncollected treasures on that tree and
    tackle caches show as small lit props at their leaves (a tackle box for a lure pack, a slim rod tube for a rod) and
    sparkle when `climbSense(on)` is set; `setCaches(found: ReadonlySet<string>)` hides found caches.
  - Probe: `climb: { tree, from, to, t, height, choices, choice } | null` and `avatar` gains `y`.
- Guidance (integrator, through the guide card and the prompt line): "Hold ↑ to climb. At a fork, ← and → pick the
  branch that glows. ↓ climbs down. Esc jumps down." Reaching a leaf with a treasure collects it; reaching a cache
  grants it (`grantLure` / `grantRod`) with the reveal card; the first top of each tree awards "crown" points.

## 8. Tackle additions (TackleModel)

```ts
export function grantLure(s: TackleSave, d: LureDesign, count: number): { save: TackleSave; fresh: boolean };  // idempotent by id: a known id adds nothing
export function grantRod(s: TackleSave, d: RodDesign): { save: TackleSave; fresh: boolean } | { error: string }; // rack full -> error
// forgeLure and restockLure gain o?: { bonus?: number; leviathanPack?: number } (bonus added to the pack, Leviathan pack size)
```

## 9. Forge hooks (ForgeHooks) and the fishing perk (FishingHud)

- `kgw_lure_bench.ts`, `kgw_rod_craft.ts`: deps gain optional `offerGroom?(item: KgwForged): boolean` and
  `perks?(): ReadonlySet<PerkId>`. After a successful forge or craft, when `offerGroom` returns true the dialog closes
  at once (the view runs the offer and the reveal); otherwise the existing done step shows. The lure bench passes
  `{ bonus: perks has "pack-plus-one" ? 1 : 0, leviathanPack: perks has "leviathan-pair" ? 2 : 1 }` to forge/restock
  and shows the pack size including the bonus.
- `kgw_fishing.ts`: deps gain optional `perks?(): ReadonlySet<PerkId>`; with "bite-sense", the bite cue adds the
  fish's size class ("A big one!", "A small nibble", "Something huge!") from the species about to bite. Since the
  species is picked at the strike, add a pure peek: call `pickSpecies` with a cloned seeded rand at the bite and keep
  that pick for the strike (so the hint is honest), or add `peekBite` in the model only if FishingHud cannot do it
  locally; do NOT edit `kgw_fishing_model.ts`.

## 10. Integration (integrator)

`kgw_view.ts`: points save, awards from catches, forges, notes, treasures, caches, crowns and grooms with toasts and
tier-up cards; tier rewards claimed into the tackle; the forge hooks open the groom offer; the HUD; the reveal then the
review; the leaf card's Climb this tree and a trunk click start a climb with the guide; ↑ ↓ ← → in grove mode while
climbing; Esc jumps down. Real-UI proof `desktop/scripts/demo_p_worlds_kg11.mjs`.
