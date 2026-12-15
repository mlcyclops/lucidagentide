# Lucid Agent Worlds: author guide

A Lucid Agent World is a purchasable add-on pack for the Visualize view (ADR-0648). It brings its own cast (the hub
is the boss, agents are the fleet lanes, subagents are the helpers), stages, sky, ambient particles, three
throwables, a storm, a commit set piece and user options. It ships as a signed `.lplugin.zip` of kind `world`,
is sold like a premium plugin (a one-time purchase; the price lives in the add-on price book, `BD/PRICING.md` in
TechLead187/lucidagentIDEaddon), and installs through the same gates as every plugin.

## 1. The contract

`desktop/renderer/viz_world_api.ts` is the frozen contract (`WORLD_API_VERSION = 2`). A world is ONE ES module whose
default export is:

```ts
import type { DefineWorld } from "<path to>/viz_world_api.ts";

const defineWorld: DefineWorld = (host) => {
  const { THREE, kit } = host;
  return {
    apiVersion: 2,
    id: "christmas",              // the package id without "world-"
    label: "Christmas",
    tagline: "Santa runs the workshop, elves build, reindeer fly the helpers",
    throws: [/* exactly three WorldThrow */],
    storm: { label: "Blizzard", tip: "...", icon: "<svg path data, 24x24>" },
    options: [/* WorldOption: color, select or toggle */],
    environment: { light, paintSky, fog, edges: { style, colorA, colorB }, chargeColor, createAmbient },
    castRoles: { subagent: "creature" },  // optional (v2): roles that are not people; the rest are "human"
    createFigure(o) { /* WorldFigure: feet at origin, facing +Z, about kit.FIGURE_HEIGHT tall; o.appearance (v2) */ },
    createStage(o) { /* optional WorldStage inside kit.CELL */ },
    createProjectile(kind, flat) { /* WorldProjectile */ },
    createStorm(ctx) { /* WorldStorm; update returns false when over */ },
  };
};
export default defineWorld;
```

Rules:

- Never import `three` at runtime. Use `host.THREE` and the helpers in `host.kit` (toon, ink, outline,
  roundedBox, merge, canvasTexture, drawEmblem, random, noise1, ease). Type-only imports (`import type`) are fine.
- No other package imports either: the renderer resolves no bare specifiers. Bundle what you need.
- Pick variants from `o.seed` and `kit.random(seed)`, never `Math.random()`, so a node looks the same every time.
- Draw people from `o.appearance` (below), never from seed bits, and never lock a role (the hub, the helpers) to one
  presentation, skin or hair.
- Honor `motion: false` (reduced motion), `flat` (the 2D map) and `detail` (full, reduced, minimal).
- Dispose every geometry, material and texture you create in `dispose()`.
- A world has no network or file access: its manifest declares no permissions and no csp, and the engine refuses one
  that does. Static files it needs (textures) go in `assets/` and load same-origin from
  `/worlds/<id>/<version>/assets/...` (types: .js, .json, .png, .webp, .svg, .jpg, .ktx2).

### Casting (contract v2, ADR-0649)

The host casts the fleet (`desktop/renderer/viz_cast.ts`) and passes every human figure `o.appearance`:

| field | values |
| --- | --- |
| `presentation` | `"feminine"`, `"masculine"` or `"neutral"` |
| `body` | `0` to `3`, slight to broad, independent of presentation |
| `skin`, `skinIndex`, `skinBand` | a `#rrggbb` tone from a 10-step ramp light to deep (`SKIN_RAMP`), its index 0 to 9, and `"light"`, `"medium"` or `"dark"` |
| `hair` | a style id that suits the presentation: `short buzz curls coils afro puffs locs braids long wavy bob pixie bun ponytail headscarf hijab` (`HAIR_STYLES`); draw your nearest style for an id you do not model |
| `hairColor` | a `#rrggbb` natural color, black to platinum (`HAIR_COLORS`) |
| `face` | `0` to `7`, a face variant the world interprets |

- Balance: hub, agents and subagents take slots of one sequence in the order they appear, so any 6 figures in a row
  hold at least 2 feminine and 2 masculine and span light, medium and dark skin. Different fleets start at different
  points of it.
- Stability: a node keeps its appearance for the session, as other nodes come and go and when options change; picking
  another world recasts.
- `castRoles` (optional, per role `"human"` or `"creature"`, default human): a creature role (reindeer, doves, a
  walking pin, farm animals) gets no `appearance` and takes no slot, so it does not skew the balance.
- `o.seed` (and the stage's seed) is the node's id hash run through a 32-bit mixer, so every bit range varies between
  nearby ids. v1 modules (`apiVersion: 1`) still load and get this mixed seed too, which is why installed v1 packs
  stopped rolling one look for the whole demo fleet without an update. They simply ignore `appearance`.

### Build sites and mini games (contract v2, ADR-0653)

Agents build at a site beside their stage while their subagents work: a `subagent` spawn adds scaffold pieces (one
per subagent), a settled tool locks one in with a flash, a failed tool flickers it red, and the turn's `done` or a git
commit reveals the build. The host draws the scaffolding (`kit.scaffold`); a world only says where and how.

```ts
buildSites: [{ roles: ["agent"], anchor: [0.95, -0.5, 0], style: "panels", color: "#ffd166", label: "Workbench" }],
miniGames: [{ id: "scorekeeper", label: "Bowling scorekeeper", brief: "Build a bowling scorekeeper as ONE self-contained HTML file ... End with the file in one fenced html block." }],
```

- `buildSites` (optional): the first site whose `roles` include the node's role (default hub and agent) is used.
  `anchor` is in cell units from the node's center (x right, y up, z front; default `[0.95, -0.5, 0]`, beside the
  stage on its floor), `style` is `"wireframe" | "holo" | "panels"` (default `"holo"`), `color` a `#rrggbb` (default
  your edge `colorA`). A malformed field falls back to its default; no site at all gives the default holo ring.
- `miniGames` (optional, at most three): the node panel of Main or a lane lists them under Mini game. Starting one
  sends `brief` to that agent as an ordinary task through the panel's own send path. Only that run's output can become
  an artifact: its last fenced `html` block (or a whole `<!doctype html>` document), at most 256 KB. Without
  `miniGames` the host offers its own two (a target-tap and a memory-cards game).
- `sample` (optional, per template; P-WORLDS.BUILD2): a ready-made, playable example of what the brief produces, ONE
  whole HTML document (`<!doctype html><html>...</html>`, inline CSS and JS, no network, no external assets) of at
  most 64 KB. A malformed sample is dropped and the template stays. The panel row then shows Play sample next to
  Build, and the `?vizDemo=1` builds end in your samples in turn (without any, in the host's two). A sample is
  labeled Sample and passes the same gate and sandbox as an agent-built artifact; being in a signed pack does not
  make it trusted. Draw on a canvas that fills the frame at any size: the popup's game area is 16:10 and resizable.
- The artifact shows as a chip over the node. Its popup first sends it through the engine's security gate (the
  scanner, fail-closed: a block or a scan that cannot run means it is never shown, and the popup says why), labels it
  Untrusted, and runs nothing until Play. Play loads it in an iframe with `sandbox="allow-scripts"` (never
  `allow-same-origin`) from an engine-served frame whose CSP is `default-src 'none'; script-src 'unsafe-inline';
  style-src 'unsafe-inline'`, which holds the artifact in a `srcdoc` child: inline script and style run, no network,
  no storage, no access to LUCID. Keep holds it on the node for the session; Discard drops it.
- `kit.scaffold({ style, color, tier, flat, seed })` returns the same scaffolding as a prop (`addPieces`, `lockIn`,
  `fail`, `reveal`, `reset`, `restore`, `update`, `dispose`); its piece, beam, panel and ring counts follow the tier.

### Tray reactions (contract v2, ADR-0690)

The throw tray has a chevron at its left end that folds out a reactions group: Celebrate (confetti and a cheer), Wave
(everyone waves at the viewer, one after another), Coffee break (a stretch and a sip) and Dance (a few beats in sync).
A reaction is a broadcast: every figure plays it, staggered left to right on screen, and each gets a light host
effect (confetti, a greeting ring, steam, a beat pulse). Each button has its own cooldown. Every world gets the four
built-ins with no change; two optional additions let a world make them its own:

```ts
reactions: [
  { kind: "carol", base: "celebrate", label: "Carols", tip: "The workshop sings a carol.", icon: "<svg path data, 24x24>" },
  { kind: "cocoa", base: "coffee", label: "Cocoa break", tip: "A mug of cocoa by the fire.", icon: "..." },
],
// on your WorldFigure:
perform(kind, camera) { /* a short layer over the activity that hands back by itself, like react(); never setState */ },
```

- `reactions` (optional, at most four): each takes the slot of its `base` (`"celebrate" | "wave" | "coffee" |
  "dance"`) and the host's effect for it; a slot you leave out stays the built-in. One reaction per base; `kind` is
  unique, not `"storm"`, not one of your throwable kinds, and a built-in reaction kind only for its own base. `icon`
  is plain SVG path data like a throwable's.
- `perform(kind, camera)` (optional): the host calls it with your kind, or with the built-in base for a slot you left
  to the host. Keep it short (2 to 4 seconds) and let the figure's state show again when it ends. Without `perform`
  the host makes the figure turn and look at the viewer (`react("stare")`) under its effect, so every installed world
  already reacts. Under reduced motion the host calls neither: the cells flash the reaction's color instead.
- The host only sends the kinds your tray offers (like throwables), so `perform` never hears another world's kind.

### Knowledge World avatars (P-WORLDS.5, ADR-0736)

The Knowledge World lets the user walk as any world's lead, crew, sidekick or helper: `createFigure` with the roles
Visualize uses (hub, agent, subagent under a hub, subagent under an agent), in the idle state. The host finds the
limbs in the figure's own tree by structure, never by name, to walk it, sit it by the fire and put the harmonica,
the food or the bow in its hands. What it needs from a figure:

- Feet at the group's origin, facing +Z with +X its left, about `kit.FIGURE_HEIGHT` tall (helpers may be smaller).
- A jointed rig like the shared biped rig (`kit.character`): joints are non-mesh objects (groups), each limb a chain
  of joints hanging along -Y, the meshes dressing them. Arms: two mirrored shoulder, elbow and hand chains under the
  mouth. Legs: two mirrored hip, knee and foot chains reaching the ground. A four-legged creature: two such leg pairs
  at the same height, the front pair at +Z. A creature without arms plays hands-free.
- A face from the face kit (the 256 by 168 canvas on a mesh with texture coordinates) or a head joint rising above
  the shoulders, so the mouth is found. Nothing opaque in front of both the painted eyes and the mouth (a hat brim
  pulled down, a mask).
- Props parented under the hand joint (a clipboard, a bat): the host puts them away while the hands hold something.
- Companions and furniture (a dog on a lead, a bike, a desk, a jet) as separate branches of the group beside the
  body, never hung from the body's joints: the host puts them away while the figure walks. A figure seated in its
  rest or idle pose (both thighs forward over a seat mesh) rides along without a walk.

Check a world while you write it, from its source folder (no package, engine or browser):

```sh
bun tools/world_kgw_check.ts --src path/to/worlds/<key> [--src ...] [--variants N] [--json]
bun tools/world_kgw_check.ts --root path/to/worlds --states        # every U.S. state folder
```

It bundles `src/index.ts` like the packer, builds each avatar with the real host kit (several seeds, appearances and
tiers), runs its idle, finds the arms, mouth and legs the way the scene does, solves the hands onto the harmonica and
walks and runs it, then prints one row per avatar (legs, arms, mouth, height as a multiple of `FIGURE_HEIGHT`, the
planted foot's slip) and a reason for every WARN or FAIL. It exits 1 when anything FAILs (a figure that throws,
floats or sinks, faces -Z, hides its face or slides its feet).

## 2. Source layout

```
world-christmas/
  world.json        { "id": "world-christmas", "version": "1.0.0", "name": "Christmas",
                      "description": "Santa's workshop ...", "apiVersion": 2 }
  src/index.ts      the default export above
  assets/           optional: textures and data, copied as is
```

`id` is `world-<key>` (lowercase letters, digits, dashes). `version` is `MAJOR.MINOR.PATCH`; raise it for every
release, since the store offers Update only for a strictly newer version.

## 3. Build and sign

```sh
bun tools/build_world.ts --src path/to/world-christmas --out dist [--key ~/.omp/keys/lucid-plugin-publisher.key]
```

The tool bundles `src/index.ts` with Bun.build (ESM, browser, minified, one file) into `world.js`, keeping `three`
external so a runtime import of it is caught: the build FAILS when the bundle imports `three` or any other bare
specifier. It copies `assets/`, writes `LICENSE` (the LUCID Premium Plugin License) and `lucid-plugin.json`
(`kind: "world"`, `tier: "premium"`, `section: "civilian"`, `entry: { "module": "world.js" }`, `apiVersion`, and the
sha256 of every payload file), then signs and zips through `tools/build_plugin.ts`, which re-reads the zip through the
installer's own gate. Output: `dist/<id>-<version>.lplugin.zip`.

A world is premium, so it is never built unsigned. The publisher key is created once with
`bun tools/build_plugin.ts --init-key`; it never goes in a repo.

## 4. Try it locally

Plugins drawer, Premium tab, Lucid Agent Worlds, **Import world file**: pick the zip. The engine
(`POST /api/worlds/import`) requires kind `world` and a valid publisher signature, then runs every store gate
(manifest, hashes, signature, security scan). The world then appears in Visualize's style picker. Whether this account
may use it is checked there against the store entitlement (cached for 30 days, so offline machines keep working; with
no store configured it is allowed).

Before a release, run the package through the real-UI QA harness against an isolated QA engine (P-WORLDS.2):

```sh
bun desktop/scripts/fleet_demo/start_qa_fleet.mjs 7821        # isolated engine, temp home and data root
# Chrome or Edge with --remote-debugging-port=9333 and a fresh --user-data-dir, opened on the URL below
LUCID_DEMO_BROWSER_URL=http://127.0.0.1:9333 LUCID_DEMO_URL="http://127.0.0.1:7821/?vizDemo=1" \
LUCID_DEMO_WORLDS="dist/world-<key>-1.0.0.lplugin.zip;..." LUCID_DEMO_OUT=<dir> node desktop/scripts/demo_p_worlds_2.mjs
```

Per package it imports, draws, throws all three throwables, fires the storm, waits for a commit set piece, sets every
option value and plays the sample mini game, failing on any page error, and saves stills to `<dir>/<key>/`. It
uninstalls every world on the engine first, so never point it at your own instance. Without the two attach variables
it boots its own engine and browser. `LUCID_DEMO_FILM=1` also records the 106 s short the card media is cut from
(section 5, step 4).

## 5. Upload and price (private repo)

In `lucidagentIDEaddon/entitlements` (see its README, "Lucid Agent Worlds"):

1. Upload: `bun run scripts/upload_packs.ts --src dist --only world-<key>` (try `--dry-run` first). It lands at
   `plugins/world-<key>.lplugin.zip` in the private bucket with its version as metadata.
2. Price: add the world's row to the add-on price book (`BD/PRICING.md`, one-time), then create it in Stripe with the
   add-on's `scripts/stripe_setup.ts --kind plugin`, which makes the product and the `PLG-WORLD-<KEY>-OTF` price. No
   price is written in this repository (ADR-0811).
3. Catalog: the world's row in `catalog.json`, `functions/src/catalog.ts` and the website buy catalog, plus its card in
   `desktop/renderer/plugin_catalog.ts` (group "Lucid Agent Worlds", the same lookup key). The card has no price of its
   own: the Plugins drawer reads Stripe's price at runtime from the add-on `getPrices` callable.
4. Card media: the card plays `desktop/renderer/assets/plugins/world-<key>-loop.mp4` over `world-<key>-poster.webp`
   (720x406 H.264, no audio, under 900 KB; poster 720x405 webp). Build both from the world's filmed short with
   `plugin-media/_build/build_worlds.py build <key>` (outside the repo; tuning in `worlds.json`). Rebuild the two
   pack collages (`build bundle-patron bundle-sponsor`) when releasing worlds, not while preparing Coming next release previews. Live pack media must depict the released catalog.

The two World Packs (Patron Class `bundle-patron`, Sponsor `bundle-sponsor`, ADR-0661) sit above the worlds on the
Premium tab. A pack installs nothing: it unlocks worlds, which then install from their own cards. Sponsor's Buy asks
for 6 worlds first, and its credits show as **Use a credit** on the worlds the account does not own.

After purchase the IDE's store path (Google sign-in, getEntitlement, getPackDownload signed URL,
`/api/plugins/install-from-url`) installs it unchanged.

## 6. Keeping purchases (ADR-0662)

Every store install and world import is recorded in `<dataRoot>/plugin-ledger.json` with a signed backup in
`<dataRoot>/plugin-backups/`. At engine start a recorded item whose folder is missing or damaged moves to
`plugins-quarantine/` and reinstalls from its backup through every install gate; anything the backup cannot fix
reinstalls from the store when the account owns it (Plugins, Installed, **Restore purchases** runs the same pass).
`GET /api/plugins/health` shows the state; `POST /api/plugins/restore {id?}` heals one item or all.

## 7. Offline moves

An installed world keeps its original signed package beside the install
(`plugins/<id>/<id>-<version>.lplugin.zip`). **Export** on its card downloads exactly those bytes
(`GET /api/worlds/export?id=...`), and **Import world file** installs them on another machine with no internet. The
signature, hashes and scan are checked again there.

## 8. Updates (ADR-0685)

Publish a new version of a world as a new signed package with a higher `version`; the store reports it as the
entitlement's `latestVersion`. A signed-in user who owns the world then sees one "World updates available" notice
(once per world and version), a dot on the Worlds button, and **Update** on the world's row in the Worlds menu. Update
installs the new package through the same verified store path as a purchase, and Visualize switches to it at once.

## Engine routes

| Route | What it does |
| --- | --- |
| `GET /api/worlds` | `{ worlds: InstalledWorld[] }`, each with its same-origin module URL |
| `GET /worlds/<id>/<version>/<path>` | a file of the current version, listed in the signed manifest, no token (a dynamic `import()` cannot send one), loopback only |
| `POST /api/worlds/import` | raw package bytes (sent with a JSON content type, as the origin guard requires), header `x-lucid-filename` |
| `GET /api/worlds/export?id=` | the kept signed package as an attachment |
| `POST /api/worlds/uninstall` | `{ id }` removes the world |
| `GET/POST /api/worlds/update-notices` | `{ announced: ["<id>@<version>"] }`: the world updates already announced (ADR-0685), kept in the engine settings; POST replaces the list (sanitized, newest 200) |
| `POST /api/viz/artifact` | `{ html }` runs a build artifact through the security gate (fail-closed); `{ ok: true, id, trust: "untrusted" }` or `{ ok: false, reason, trust: "quarantined" }` (a block is audited) |
| `GET /api/viz/artifact/frame?id=&t=` | the passed artifact's sandboxed frame (its own CSP, the artifact in a `srcdoc` child); UI token only, as a query param |
| `POST /api/viz/artifact/discard` | `{ id }` drops a passed artifact (they also expire after 30 minutes) |

A world is never started by the plugin runtime; starting one is refused.

## Next-release state worlds (P-WORLDS.3, P-WORLDS.4, P-WORLDS.5)

New York, Pennsylvania, Illinois, Ohio, Georgia, North Carolina, Michigan, New Jersey, Virginia and Washington (P-WORLDS.3), Arizona, Tennessee, Massachusetts, Indiana, Missouri, Maryland, Colorado, Wisconsin, Minnesota and South Carolina (P-WORLDS.4, ADR-0704: Census Vintage 2025 ranks 14 to 23), and Alabama, Louisiana, Kentucky, Oregon, Oklahoma, Connecticut, Utah, Nevada, Iowa and Arkansas (P-WORLDS.5, ADR-0736: ranks 24 to 33) have separate source folders in the private add-on repository. Their desktop and website cards say **Coming next release**. They are excluded from Sponsor picks and cannot be bought or redeemed until their packages are published and release availability is enabled. A successful local build or QA import is not a store launch.

Build with `tools/build_world.ts`, then run `desktop/scripts/demo_p_worlds_2.mjs` with `LUCID_DEMO_WORLDS` listing the signed packages. It captures the actual scenes, exercises their options and sample games, and optionally films the source for their card media. `desktop/scripts/demo_p_worlds_3.mjs`, `demo_p_worlds_4.mjs` and `demo_p_worlds_5.mjs` separately prove the upcoming drawer cards against an isolated engine, in wide/narrow and light/dark layouts. Without the publisher key, sign QA packages with a throwaway key (`bun tools/build_plugin.ts --init-key --key <tmp path>` inside a scratch worktree, which bakes that key into the worktree's trust root) and run the engine from that worktree; never commit the baked key.

The public site and README distinguish v2.7.2-beta.2 screenshots from these upcoming previews. Beta.2 downloads do not contain the new worlds or Comparison Shopping skill set. See ADR-0703 for release state and the original shopping implementation's provenance.

### State worlds roadmap

The remaining 17 states follow in Census Vintage 2025 order. Each seed below stays clear of the 33 state worlds and the themed packs already written (no surfing, skiing, rafting, wheat, bison, dinosaurs, diamonds, balloons, tall ships, northern lights or fall foliage again).

P-WORLDS.6 (ranks 34 to 43):

- Kansas: Air Capital hangar riveters building prop planes, sunflower fields and a Flint Hills prairie burn crew.
- Mississippi: paddlewheel riverboat pilots, blues guitar luthiers and magnolia gardeners on the Gulf Coast.
- New Mexico: green chile roasters, adobe plasterers, white-sand dune sledders and radio dish array technicians.
- Idaho: potato harvesters, star garnet hunters, trout hatchery keepers and Sawtooth pack llama guides.
- Nebraska: sandhill crane counters on the Platte, rail yard switch crews and center-pivot irrigation techs.
- West Virginia: glass marble makers, gorge bridge riggers and spring ramp foragers in the hollows.
- Hawaii: volcano observatory scientists, taro farmers, outrigger canoe paddlers and lei makers.
- New Hampshire: summit weather observers in the wind, granite carvers and moose-crossing road crews.
- Maine: lobster boat crews, wild blueberry rakers, wooden boatbuilders and a puffin island.
- Montana: fly-fishing guides, glacier rangers, log cabin builders and bear-aware trail crews.

P-WORLDS.7 (ranks 44 to 50):

- Rhode Island: jewelry casters, cliff-walk mansion gardeners, a diner car grill and a harbor sail loft.
- Delaware: pumpkin catapult builders, horseshoe crab beach counters and boardwalk chemists.
- South Dakota: gold mine hoist operators, corn-mosaic muralists and Black Hills prairie dog towns.
- North Dakota: honey beekeepers, sugar beet harvesters, durum pasta millers and lefse bakers.
- Alaska: sled dog mushers, bush pilots on floats, salmon smokehouse keepers and glacier boat captains.
- Vermont: maple sugar makers, dairy ice cream churners, cheddar cave agers and teddy bear stitchers.
- Wyoming: geyser basin rangers, sheep wagon herders and elk refuge sleigh drivers.

Per-world checklist:

1. Fork the closest shipped state world in the add-on repo (`worlds/<key>/`, own `world-<key>` id).
2. Rewrite every theme file: cast, regions, throws, storm, commit set piece, sample game.
3. `tsc --noEmit -p worlds` clean.
4. `bun tools/world_kgw_check.ts --src <add-on>/worlds/<key>` with 0 FAIL. The Knowledge World avatar check is required for every new pack, state or not (see "Knowledge World avatars").
5. Dev-signed package build with `tools/build_world.ts`.
6. `desktop/scripts/demo_p_worlds_2.mjs` scenes, options and sample game, then film the card source.
7. KG13/KG15 avatar sweeps in the Knowledge World.
8. Coming next release card in `desktop/renderer/plugin_catalog.ts` and `desktop/renderer/assets/plugins/world-<key>-loop.mp4` plus `-poster.webp`, with the catalog tests and a `demo_p_worlds_<n>.mjs` card proof.
9. Release cut: sign with the publisher key, upload the package, create the Stripe price for `PLG-WORLD-<KEY>-OTF`, then enable availability.
