# PLAY part dg: rows not filmed

Group: every PLAY row whose location cites `desktop/renderer/games/deck-guard.html`, `deck-guard-holiday.html` or
`brick-brigade.html` (179 rows). 110 are in the `rows` of an entry in `PLAY.part-dg.manifest.json`; the 69 below are
not, each with its reason.

How the games are driven, and why that limits what can be filmed: every game runs inside the Preview panel's
sandboxed iframe (`#prevFrame`, title "Your app preview", opaque origin). The harness resolves role and name through
the main document's accessibility tree and the CSS fallback through the main document, so no control inside the game
is reachable (`PLAY-PROBE-A` in the probe run failed with `target not found: {"role":"button","name":"Scramble"}`). A
click on the iframe lands at its center and focuses the game; after that, `key` steps reach the game. Each `key` step
is a tap (key down and up at once), and a `hover` can only put the pointer at the iframe's center. So a take can start,
pause, resume and restart a game and toggle its sound, but it cannot fly the jet, steer the carrier, or press any
button other than the overlay's primary one (the games bind Enter and Space to it). The takes are live, since the
virtual clock does not reach the iframe (a frame-stepped probe showed a frozen black canvas).

## Controls inside the game the harness cannot press

The iframe's buttons are unreachable by role and name, and the center click does not land on them (checked in the
title screen at the desktop, phone portrait, phone landscape and tablet landscape device sizes).

- PLAY-058: Deck the Halls Workshop screen. Reached only through the title's Workshop button.
- PLAY-059: Workshop interceptor cards. Inside the Workshop screen.
- PLAY-060: Workshop upgrade rows. Inside the Workshop screen.
- PLAY-061: Workshop jet trails. Inside the Workshop screen.
- PLAY-062: Deck the Halls Missions screen. Reached only through the title's Missions button.
- PLAY-103: Daily Siege run. Started only by the Daily Siege button (the button itself is filmed in PLAY-DECKHALLS-TITLE).
- PLAY-395: Brick Brigade carrier follows the pointer. The pointer can only go to the iframe center, where the carrier
  already sits, so no movement shows.
- PLAY-068: Deck the Halls jet follows the mouse; touch and pen drag it. The pointer can only go to the iframe center,
  and the jet stayed in its spot above the workshop in every take, so no following shows. Touch and pen need hardware.

## Held keys

A `key` step presses and releases in the same moment, so the game sees no held direction and nothing moves.

- PLAY-019: Deck Guard arrow keys and WASD fly the jet.
- PLAY-070: Deck the Halls arrow keys and WASD fly the jet.
- PLAY-396: Brick Brigade Left/Right and A/D move the carrier.

## Needs hardware

- PLAY-069: Deck the Halls touch NET button. Appears only after a touch event.
- PLAY-077: Deck the Halls gamepad controls. Needs a connected gamepad.

## Audio, nothing on screen

- PLAY-884: Deck Guard synthesized music and sound effects.
- PLAY-885: Deck the Halls synthesized carol.
- PLAY-886: Deck the Halls kill chimes in the carol's chord.

## Needs an OS setting, a build route or a slow machine

- PLAY-067: Deck the Halls honors prefers-reduced-motion. Needs the OS reduced-motion setting; the harness has no step
  that sets it.
- PLAY-065: Deck the Halls saves prefs and progress to localStorage. Inside the Preview sandbox it uses its in-memory
  fallback, so nothing survives a relaunch; persistence needs the game opened in a browser through the Electron shell's
  Browser route.
- PLAY-903: Deck the Halls lowers its pixel ratio after about 3 s of slow frames. Needs a slow machine, and the change is
  not distinguishable on screen.

## Needs a game state the harness cannot steer into

The jet or carrier cannot be steered (see above), so these states only come by chance or need a won or lost run. In
every Deck Guard and Deck the Halls take the parked jet kept the carrier alive (HULL 10 at wave 6 in
PLAY-DECKGUARD-LATEWAVE, HULL 10 at wave 8 in PLAY-DECKHALLS-LATEWAVE), so no game over came. Brick Brigade loses its
balls within about 30 s with the carrier fixed at the center, so it never clears wave 1.

- PLAY-035: Deck Guard game over screen. The run never lost its hull or jets.
- PLAY-036: Deck Guard victory screen. Needs all 13 missions, including Baba Yaga Prime.
- PLAY-037: Deck Guard endless mode. Follows victory.
- PLAY-046: Deck Guard boss Baba Yaga Prime. Final mission; not reached.
- PLAY-880: Deck Guard Prime boss health bar and phase texts. Final mission; not reached.
- PLAY-051: Deck Guard jet death texts. The jet was never hit in any take.
- PLAY-874: Deck Guard JETS chip bump on losing a jet. The jet was never hit.
- PLAY-872: Deck Guard vehicle damage and "VEHICLE LOST". Not seen in any take.
- PLAY-873: Deck Guard island hit with "HULL -n". Hull fell from 10 to 7 during the off-camera setup of
  PLAY-DECKGUARD-MIDRUN, not on camera.
- PLAY-875: Deck Guard diver callouts. Not seen in any take.
- PLAY-043: Deck Guard deck miniguns firing and overheating. Not identifiable in the takes.
- PLAY-879: Deck Guard minigun "COOLING" text. Not seen in any take.
- PLAY-045: Deck Guard scouts, divers and shootable bombs. Not identifiable in the takes.
- PLAY-882: Deck Guard screen shake and color flash. Not distinguishable in the takes.
- PLAY-095: Deck the Halls bosses on waves 4, 8 and 12. Wave 8 in PLAY-DECKHALLS-LATEWAVE showed no boss during the take.
- PLAY-901: Deck the Halls boss attack labels. No boss on camera.
- PLAY-096: Deck the Halls endless modifiers after wave 8. Not reached.
- PLAY-891: Deck the Halls endless modifier name under the Candy counter. Not reached.
- PLAY-100: Deck the Halls game over screen with Candy count-up. The run never lost.
- PLAY-102: Deck the Halls victory screen. Needs all 13 missions.
- PLAY-888: Deck the Halls HULL chip turns red at 3 or less. Hull stayed at 10.
- PLAY-894: Deck the Halls jet loss texts. The jet was never hit.
- PLAY-896: Deck the Halls "FROZEN!" from ice shards. Not seen in any take.
- PLAY-897: Deck the Halls "ELF RESCUED!". Elves fell on camera ("CATCH!") but none was caught.
- PLAY-898: Deck the Halls "ELITE DOWN!". Not seen in any take.
- PLAY-899: Deck the Halls turret texts. Not seen in any take.
- PLAY-086: Deck the Halls "NEW!" callouts. Not identifiable in the takes.
- PLAY-398: Brick Brigade Army troop rescue (FORTIFY). Needs the falling troop caught on the carrier.
- PLAY-399: Brick Brigade Navy troop rescue (FLEET). Needs a catch.
- PLAY-400: Brick Brigade Air Force troop rescue (AIR STRIKE). Needs a catch.
- PLAY-401: Brick Brigade Marines troop rescue (BREACH). Needs a catch.
- PLAY-576: Brick Brigade "HELP!" over a hit troop cell. Not seen in any take.
- PLAY-580: Brick Brigade "TROOP SPOTTED". Appears for the rescue missions from mission 4 on; not reached.
- PLAY-861: Brick Brigade branch cries. Shown with "TROOP SPOTTED"; not reached.
- PLAY-581: Brick Brigade "MISSED" when a troop falls past. Not seen in any take.
- PLAY-411: Brick Brigade wave 2 HARBOR. Needs wave 1 cleared.
- PLAY-412: Brick Brigade wave 3 AIRFIELD. Needs wave 2 cleared.
- PLAY-413: Brick Brigade wave 4 BEACHHEAD. Needs wave 3 cleared.
- PLAY-414: Brick Brigade wave 5 THE FORTRESS. Needs wave 4 cleared.
- PLAY-415: Brick Brigade "WAVE CLEARED" banner. Needs a wave cleared.
- PLAY-417: Brick Brigade reward SUPPLY BONUS. Needs mission 1 (12 bricks) done; the balls were lost first.
- PLAY-418: Brick Brigade reward SANDBAG LINE. Needs a troop caught.
- PLAY-419: Brick Brigade reward DRONE SWEEP. Needs a chain of 4 in one volley credited as a mission (mission 3).
- PLAY-420: Brick Brigade reward EXTRA LIFE. Needs mission 4.
- PLAY-421: Brick Brigade sandbag barrier. Needs SANDBAG LINE.
- PLAY-578: Brick Brigade "SAVED" by a sandbag. Needs SANDBAG LINE.
- PLAY-427: Brick Brigade victory screen. Needs all 13 missions.
- PLAY-860: Brick Brigade victory body text. Needs victory.
- PLAY-856: Brick Brigade endless waves. Follows victory.
- PLAY-857: Brick Brigade endless goal chip. Follows victory.
