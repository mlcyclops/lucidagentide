# PLAY part sn: rows not captured

Group: the PLAY rows that cite `desktop/renderer/games/signal-garden.html`, `nebula-fusion.html` or
`chimney-rush.html` (210 rows). 137 of them are in entries of `PLAY.part-sn.manifest.json`; the 73 below are not.

All three games run inside the Preview's sandboxed iframe `#prevFrame`, which has an opaque origin. The harness
resolves targets in the top document only (CDP `Accessibility.queryAXTree` from the main document root, and
`DOM.querySelector` on the main document), so no control inside a game can be targeted by role and name, or by
selector. A take can focus the game (a click on the iframe's center, or Tab from the Preview path field) and send
keys to it. The click always lands on the center of the iframe.

## Harness: no target inside the opaque-origin iframe

- PLAY-235 Chimney Rush canvas HUD buttons (pause, mute, sack swap): canvas hit regions, mouse only.
- PLAY-241, PLAY-242, PLAY-243 Chimney Rush pause buttons Resume, Restart and Title: they are visible in the
  PLAY-CR-PAUSE clip but cannot be clicked. Their key equivalents (P and Enter resume, R restarts) are filmed
  there; Title has no key.
- PLAY-257, PLAY-258, PLAY-259 Chimney Rush Workshop tabs Reindeer, Sleigh Paint and Santa Suits: visible in the
  PLAY-CR-WORKSHOP clip, but they have no key binding and cannot be clicked.
- PLAY-262, PLAY-263, PLAY-264 Reindeer, sleigh paint and suit lists: they only show on the tabs above.
- PLAY-356 Signal Garden plot hover highlight: needs the pointer on a chosen canvas cell. The keyboard cursor
  highlight is filmed in PLAY-SG-PLANT.
- PLAY-917 Nebula Fusion tier name tooltip on a menu chain dot: hover on a dot inside the iframe.
- PLAY-238 Chimney Rush right-click suppressed on the canvas: the harness has no right-click step.
- PLAY-254 Chimney Rush game over stats grid: the game over panel is taller than the Preview, the stats sit below
  the fold (PLAY-CR-OVER still shows their top edge), and the harness cannot scroll inside the iframe.

## Not filmed before the stop order

- PLAY-342 Signal Garden wide 14x8 or tall 9x13 trail: every take shows the wide trail. The tall one is reachable
  through the Preview header's Device menu (APPA-152, `#prevDevice`, a main-document control) set to a phone
  portrait size. That entry was not written before the owner's stop order ended capture.

## Needs hardware or input the harness does not have

- PLAY-234 Chimney Rush touch input (hold left, tap right, touch hints): needs touch events.
- PLAY-236 Chimney Rush gamepad: needs a gamepad.
- PLAY-237 Chimney Rush auto-pause when the tab is hidden: needs the page hidden (visibilitychange). Window blur
  only clears held inputs, which shows nothing.

## Engine, audio or timing only, nothing to see on screen

- PLAY-239 Chimney Rush adaptive pixel ratio on slow frames.
- PLAY-292 Chimney Rush music and SFX: the takes have no sound track.
- PLAY-293 Chimney Rush progress persisted, PLAY-562 Nebula Fusion best and voyage persisted: storage across
  relaunches; every entry starts from a restored engine and a fresh page.
- PLAY-931 Signal Garden auto-send when the build countdown ends: happens in the PLAY-SG-GAMEOVER setup, off camera;
  the countdown itself is filmed in PLAY-SG-MIGRATION (row PLAY-930).

## Random or late game states a 5-20 s take did not reach

The games are played live (see the `live` reason on every entry) with keys only, and the harness cannot read game
state inside the opaque-origin frame to wait for an event. These states need minutes of skilled play, a lucky
drop, or a run that ends; the takes tried long off-camera setups (up to 150 drops in Nebula Fusion, 112 s of riding
in Chimney Rush, 130 s of migrations in Signal Garden) and did not reach them.

- Chimney Rush: PLAY-272 (mission card), PLAY-278 (PERFECT LANDING) and PLAY-285 (ski jump) do show in the kept
  PLAY-CR-RIDE take, but the route is random per run and a re-take may not show them, so that entry does not claim
  them. PLAY-275 (DAWN BREAKS banner) fires before the game over panel, inside the setup. Not reached: PLAY-279,
  PLAY-280, PLAY-281, PLAY-282, PLAY-283, PLAY-284, PLAY-286, PLAY-288, PLAY-290, PLAY-291, PLAY-836, PLAY-837.
- Signal Garden (missions 3-13, later migrations, the Rot Titan, victory, endless): PLAY-347, PLAY-366, PLAY-367,
  PLAY-368, PLAY-369, PLAY-373, PLAY-374, PLAY-375, PLAY-376, PLAY-377, PLAY-378, PLAY-383, PLAY-564, PLAY-567,
  PLAY-572 (STARSEED drops at 5 % per kill: it shows in the kept PLAY-SG-MIGRATION and PLAY-SG-WAVE2 takes but is
  not claimed for the same reason), PLAY-573, PLAY-574, PLAY-575, PLAY-921, PLAY-923, PLAY-935, PLAY-936, PLAY-937.
- Nebula Fusion (QUASAR and up, supernova, the well collapse and game over, the won screen): PLAY-549, PLAY-550,
  PLAY-551, PLAY-552, PLAY-559, PLAY-560, PLAY-561, PLAY-912, PLAY-913, PLAY-914, PLAY-915.
