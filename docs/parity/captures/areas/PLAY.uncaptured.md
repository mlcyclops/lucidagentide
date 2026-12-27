
<!-- part dg -->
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

<!-- part gc -->
# PLAY part gc: rows not captured

Group: every PLAY row citing `games/silent-fathom.html`, `games/chroma-cadence.html` or a `desktop/renderer/guides/*.html` guide, plus the provider-card guide links PLAY-011 to PLAY-015 and PLAY-833. Entries: `PLAY.part-gc.manifest.json`. Output: `/home/alex/laparity-captures/PLAY/gc`.

## Needs the Electron shell (native open-in-browser)

- PLAY-694: Guide "Anthropic Claude plans, from Free to Enterprise": external links (5 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-704: Guide "Azure OpenAI: same models, your tenant": external links (3 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-718: Guide "Choosing a provider: start here": external links (12 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-737: Guide "Google Gemini plans for small businesses": external links (8 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-751: Guide "GitHub Copilot plans: one bill, three frontier vendors": external links (3 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-765: Guide "OpenAI and ChatGPT plans, decoded": external links (7 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-780: Guide "Open-weight and regional providers, eyes open": external links (5 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-791: Guide "Perplexity plans: a LUCID field guide": external links (3 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-820: Guide "TypeSafe & Jev": external links (15 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.
- PLAY-832: Guide "xAI Grok plans: a LUCID field guide": external links (5 unique). Reason: needs Electron shell (native open-in-browser): the guide's external links leave the app through the desktop shell; they also sit inside the opaque-origin Preview iframe, which the harness cannot target.

## Needs a build flavor

- PLAY-015: Danger toast "Guide unavailable" / "The bundled guide could not be resolved. Reinstall or rebuild the app." (...). Reason: needs a build flavor: a build whose bundled guide file is missing (the engine's /api/guides cannot resolve it); every guide resolves in this checkout.
- PLAY-833: Advisor guide fail state: toast "Guide unavailable" / "The bundled guide could not be resolved. Reinstall or (...). Reason: needs a build flavor: a build whose bundled guide file is missing (the engine's /api/guides cannot resolve it); every guide resolves in this checkout.

## Needs hardware

- PLAY-433: Silent Fathom: touch: left half virtual joystick, right half ping. Reason: needs hardware: touch input (virtual joystick and the PING button only appear on a touch device); the harness drives mouse and keyboard.
- PLAY-434: Silent Fathom: PING button on touch. Reason: needs hardware: touch input (virtual joystick and the PING button only appear on a touch device); the harness drives mouse and keyboard.

## Audio only, nothing on screen

- PLAY-519: Chroma Cadence: combo adds music layers. Reason: audio only, nothing on screen: combo tiers add music layers in Web Audio; the combo multiplier is filmed in PLAY-CHROMA-RUN.
- PLAY-947: Silent Fathom audio fades out on pause and back in on resume. Reason: audio only, nothing on screen: the fade is a gain ramp on the Web Audio bus; the pause overlay itself is filmed in PLAY-FATHOM-DIVE.

## Harness limitation

- PLAY-429: Silent Fathom: menu best line "BEST n · ZONE z". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-440: Silent Fathom: zone 2 "DROWNED CATHEDRAL". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-441: Silent Fathom: zone 3 "THE MINE BELT". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-442: Silent Fathom: zone 4 "LEVIATHAN'S DEN". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-443: Silent Fathom: zone 5 "THE SILENT FATHOM". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-449: Silent Fathom: collect black-box recorder +150. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-450: Silent Fathom: message "All recorders recovered: reach the exit trench". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-451: Silent Fathom: exit label "EXIT: DESCEND" or "LOCKED · n RECORDERS LEFT". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-452: Silent Fathom: zone clear bonus 400 + 100 per hull + quiet bonus, +1 hull. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-454: Silent Fathom: hazard mine: "MINE DETONATION" damage. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-455: Silent Fathom: hazard rock scrape: "HULL SHATTERED ON THE ROCKS". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-457: Silent Fathom: game over "HULL BREACH" with cause, SCORE, REACHED zone, best, DIVE AGAIN, Enter/R. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-458: Silent Fathom: win "SURFACED" FINAL SCORE + best, DIVE AGAIN. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-459: Silent Fathom: best score persisted locally. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-508: Chroma Cadence: AUDIO SYNC: +n ms button opens sync dialog. Reason: harness limitation: the control is a button inside the opaque-origin Preview iframe with no keyboard shortcut from the menu (Enter and Space start the song), and the harness cannot target elements inside that iframe; a click on the Iframe target lands at its centre (the PULSE difficulty button).
- PLAY-509: Chroma Cadence: AUDIO SYNC dialog manual offset slider -200..200 ms. Reason: harness limitation: the control is a button inside the opaque-origin Preview iframe with no keyboard shortcut from the menu (Enter and Space start the song), and the harness cannot target elements inside that iframe; a click on the Iframe target lands at its centre (the PULSE difficulty button).
- PLAY-510: Chroma Cadence: tap test: START TAP TEST, tap Space/click on 8 ticks, shows "Offset: n ms (k taps)". Reason: harness limitation: the control is a button inside the opaque-origin Preview iframe with no keyboard shortcut from the menu (Enter and Space start the song), and the harness cannot target elements inside that iframe; a click on the Iframe target lands at its centre (the PULSE difficulty button).
- PLAY-511: Chroma Cadence: DONE (ESC) closes sync. Reason: harness limitation: the control is a button inside the opaque-origin Preview iframe with no keyboard shortcut from the menu (Enter and Space start the song), and the harness cannot target elements inside that iframe; a click on the Iframe target lands at its centre (the PULSE difficulty button).
- PLAY-525: Chroma Cadence: APPLY SYNC button suggested from timing. Reason: harness limitation: needs a song played on the beat to the end (TRACK CLEAR); the harness cannot read the canvas to time hits and the song seed is random per launch, so a scripted run always fails (CHROMA DEPLETED, filmed in PLAY-CHROMA-RUN).
- PLAY-527: Chroma Cadence: best per difficulty and offset persisted. Reason: harness limitation: needs a song played on the beat to the end (TRACK CLEAR); the harness cannot read the canvas to time hits and the song seed is random per launch, so a scripted run always fails (CHROMA DEPLETED, filmed in PLAY-CHROMA-RUN).
- PLAY-586: Silent Fathom: float "+150 RECORDER" on pickup. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-862: Chroma Cadence combo milestone banners "COMBO 25 + SHIMMER HATS", "COMBO 50 + ECHO TRAILS", "+ OCTAVE LEAD", (...). Reason: harness limitation: needs a song played on the beat to the end (TRACK CLEAR); the harness cannot read the canvas to time hits and the song seed is random per launch, so a scripted run always fails (CHROMA DEPLETED, filmed in PLAY-CHROMA-RUN).
- PLAY-863: Chroma Cadence section banners "VERSE", "CHORUS", "BRIDGE · HALF-TIME", "FINAL CHORUS", "OUTRO", sky hue (...). Reason: harness limitation: needs a song played on the beat to the end (TRACK CLEAR); the harness cannot read the canvas to time hits and the song seed is random per launch, so a scripted run always fails (CHROMA DEPLETED, filmed in PLAY-CHROMA-RUN).
- PLAY-869: Chroma Cadence after APPLY SYNC, results line "SYNC SET TO +n ms. RETRY TO FEEL IT.". Reason: harness limitation: needs a song played on the beat to the end (TRACK CLEAR); the harness cannot read the canvas to time hits and the song seed is random per launch, so a scripted run always fails (CHROMA DEPLETED, filmed in PLAY-CHROMA-RUN).
- PLAY-940: Silent Fathom mine blast stuns leviathans in range for 3.5s and chain-fuses nearby mines. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-942: Silent Fathom leviathan bite cause "TORN APART BY A LEVIATHAN" with knockback; it backs off 1.5s. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-943: Silent Fathom game over cause falls back to "LOST TO THE DARK"; REACHED line reads "ZONE n: name". Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.
- PLAY-944: Silent Fathom recorder sonar blips: positional chime with a cyan pulse that grows stronger as you approach. Reason: harness limitation: the game runs in the opaque-origin Preview iframe, so its buttons cannot be targeted by role or selector (a click on the Iframe target lands at its centre only), `key` presses release at once (no key hold, so the sub cannot be steered), and the zone map is reseeded from the clock on every run, so a scripted route cannot reach this state.

## APP rows on these screens, not captured

- APPA-569: "Guide unavailable" danger toast. Reason: needs a build flavor: a build whose bundled guide file is missing; every guide resolves in this checkout.

<!-- part gg -->
# PLAY part gg: rows not captured

Group: PLAY rows citing `desktop/renderer/games/gobble-getaway.html`, `gravity-gambit.html` and `skyhook.html` (216 rows). Manifest: `PLAY.part-gg.manifest.json`. Every other row of the group is in some entry's `rows`.

## Harness limitation: in-game control inside the Preview iframe cannot be targeted or activated (role/name lookup does not reach the sandboxed opaque-origin frame; a `click` on the frame lands only at its center; Enter/Space on a focused in-game button is swallowed by the game's own keydown handler). The same action by its keyboard shortcut is filmed in the entry named.

- PLAY-108: Title button "Start the getaway" starts a normal run (Enter on title, PLAY-GOBBLE-RUN)
- PLAY-110: Title button "Feed Store" with kernel bank chip opens the shop (B on title, PLAY-GOBBLE-SHOP)
- PLAY-129: Canvas pause button (top right) pauses the run (P, PLAY-GOBBLE-PAUSE)
- PLAY-135: Pause button "Resume" (P / Enter resume, PLAY-GOBBLE-PAUSE)
- PLAY-136: Pause button "Restart" (R restart, PLAY-GOBBLE-PAUSE)
- PLAY-137: Pause button "Title" returns to title screen (no key equivalent while paused; T from game over, PLAY-GOBBLE-OVER)
- PLAY-147: Game over button "Hop again" retries same mode (Enter, PLAY-GOBBLE-OVER-KEYS)
- PLAY-148: Game over button "Daily Hunt" (H, PLAY-GOBBLE-DAILY / PLAY-GOBBLE-DAILY-BEST)
- PLAY-149: Game over button "Feed Store" (B, PLAY-GOBBLE-OVER-KEYS)
- PLAY-162: Feed Store button "Play" starts a run (Enter in the store, PLAY-GOBBLE-SHOP)
- PLAY-163: Feed Store button "Back" returns to previous screen (Escape in the store, PLAY-GOBBLE-SHOP and PLAY-GOBBLE-OVER-KEYS)
- PLAY-297: Menu button "DROP IN" starts a run (Enter / Space on the menu, PLAY-SKYHOOK-RUN)
- PLAY-299: Menu button "REROLL (R)" picks a new random cavern seed (R on the menu, PLAY-SKYHOOK-MENU)

## Harness limitation: the step set has no pointer drag, right-click, touch or key hold (a `key` step is press and release in one go, too short for a game loop that reads held keys). A `hold` step (keyboard.down, settle, keyboard.up) and a `drag` step would cover the key and mouse rows; Gravity aim/power is also reachable via `aim()` with an eval step.

- PLAY-126: Swipe on canvas (28 px drag or 22 px release) hops in swipe direction (swipe = pointer drag)
- PLAY-127: On-screen touch arrow buttons (left, right, down) appear after first touch and sidestep/back-hop (touch-only buttons appear after a touch event)
- PLAY-128: First touch shows touch hint for 5 s (touch hint needs a touch pointer)
- PLAY-131: Right-click context menu suppressed on canvas (right-click)
- PLAY-313: Browser context menu suppressed (right-click)
- PLAY-305: Hold Space (or mouse/touch) to latch grapple to nearest crystal anchor; release to fly (Space must be held to keep the grapple latched; a press only latches for one frame)
- PLAY-306: W or Up arrow reels rope in (W/Up must be held while latched)
- PLAY-307: S or Down arrow lets rope out (S/Down must be held while latched)
- PLAY-308: A/D or Left/Right arrows give faint air drift (A/D must be held in the air)
- PLAY-480: Gravity Gambit: aim Left/Right or A/D (aim keys must be held; a press does not span a game frame)
- PLAY-481: Gravity Gambit: power Up/Down or W/S (power keys must be held)
- PLAY-482: Gravity Gambit: Shift fine aim (1/5 speed) (Shift must be held with an aim key)
- PLAY-483: Gravity Gambit: drag and release slingshot launch (drag and release on the field)

## Needs hardware

- PLAY-132: Gamepad: D-pad or left stick hops, A hops forward, Start/Select pauses; A/Start resumes, starts from title, retries on game over (gamepad)

## Needs an OS setting the manifest cannot set (prefers-reduced-motion is not emulated by any step)

- PLAY-843: Gobble Getaway reduced motion: with prefers-reduced-motion on, screen shake, flashes and DOM confetti are off and blinking and weather particles are toned down

## Audio only: the capture records video, no sound

- PLAY-208: Music and sound effects (hops, squelch, decoy, near miss, buy, click; pardon music)
- PLAY-339: Sound effects (latch, dash, shard, graze, crumble, death, UI)
- PLAY-847: Skyhook generated adaptive music: pad chords, bass, arpeggio plucks and hats; intensity rises with speed and surge, ducks to near silence while dying and on the run over screen
- PLAY-848: Skyhook danger audio: rumble, rising noise riser and square bass pulse that grow as the Cascade closes in
- PLAY-849: Skyhook zone change chime when a new zone banner appears

## Engine-only, nothing distinct on screen

- PLAY-845: Gobble Getaway lowers render resolution and particle count automatically when frames are slow; the canvas resizes with the window (internal canvas resolution and particle budget; the resize half is shown by PLAY-SKYHOOK-DEVICE for Skyhook only)

## Needs the Electron shell (native open-in-browser): the Preview iframe sandbox has no allow-same-origin, so localStorage throws and progress lives only in memory until the game is reopened (filmed for Skyhook in PLAY-SKYHOOK-OVER-MENU). Persistence across launches exists only when the game runs full size in the browser.

- PLAY-207: Progress persisted locally (best score, row, daily best, kernels, perks, wardrobe, missions)
- PLAY-498: Gravity Gambit: best strokes per sector persisted and unlocks

## Harness limitation: needs reactive live play or a scripted game hook. Steps are blind presses at fixed times while the world is random and runs in real time, so a scripted run cannot steer to these events. Every row here is reachable through the games' own test hooks (`window.__gobbleGetaway` warp/givePower/giveChicks/setStars/completeMission/setSeed, gobble-getaway.html:3892; `window.__skyhook` seed/autopilot, skyhook.html:1739; Gravity Gambit `solve()`/`aim()`, gravity-gambit.html:1445-1470; precedent desktop/scripts/demo_p_game_1.mjs) once the harness gains a step that evaluates script inside the #prevFrame execution context. The manifest step set has no such step today.

- PLAY-144: Game over missions list animates completed missions (check mark) and refills new ones
- PLAY-145: Game over rank row updates and "FLOCK RANK UP! RANK N, KERNELS xM. UNLOCKED: ..." message
- PLAY-146: Game over next unlock hint: "Next unlock: <item>" or "You can afford the <item>! Visit the Feed Store." or "Everything you can unlock is yours. Rank up for more!" (unlock hint sits below the fold of the game over box at this panel height and was not scrolled into view)
- PLAY-165: HUD "POINTS xM" multiplier line
- PLAY-166: HUD flock icons and "FLOCK n/8"
- PLAY-170: HUD bar "PRESIDENTIAL PARDON N.Ns" (blinks near end) and "GOBBLE CHAIN xN"
- PLAY-171: HUD bar "FEATHER DASH: 2-TILE HOPS" with hops left
- PLAY-172: HUD bar "GRAVY BOOTS" timer, "GRAVY BOOTS RUNNING OUT!" blink, toast "Gravy Boots are wearing off!"
- PLAY-173: HUD bar "DECOY TURKEY" timer
- PLAY-179: Near miss "WHOOSH! +25" when a vehicle passes close
- PLAY-180: Lost chick pickup joins flock (+25% points each, max 8, "FLOCK FULL +100"), takes a hit ("CHICK TO THE RESCUE!")
- PLAY-181: Chick Gate lane: bank flock "FLOCK BANKED xN!" with points and kernels
- PLAY-182: Presidential Pardon scroll: banner "PRESIDENTIAL PARDON!", farmers flee; gobble farmers for 200/400/800/1600
- PLAY-183: Farmers chase on sight (7 named farmers with lines like "Dinner time!"); tall corn hides you ("HIDDEN")
- PLAY-184: Power-up Feather Dash: next 6 hops leap 2 tiles; "DASH OVER" when spent
- PLAY-185: Power-up Decoy Turkey: farmers chase decoy ("DECOY DEPLOYED!", "HEY, IT IS WOOD!")
- PLAY-186: Power-up Gravy Boots: walk across gravy 9 s ("GRAVY BOOTS!")
- PLAY-187: Spare Feather perk absorbs a hit ("SPARE FEATHER!")
- PLAY-188: Lucky Wishbone revive banner "LUCKY WISHBONE!"
- PLAY-191: Lane type: gravy river with floating pies and bread rafts; sink or swept off edge
- PLAY-193: Zone: The Kitchen (ovens blast sideways, rolling pins), intro callout
- PLAY-194: Zone: Train tracks (bell, flashing lights, Harvest Express), "TRACKS CLEARED +50"
- PLAY-195: Zone: Combine harvester, "NOT THRESHED +40"
- PLAY-196: Zone: Frozen pond, slide until blocked, "POND CROSSED +80"
- PLAY-197: Zone: Football field, linebackers "HUT!" and tackle, "TOUCHDOWN!" bonus
- PLAY-198: Zone: Parade street, floats and falling balloons, "PARADE CROSSED +150"
- PLAY-200: Weather events "RAINY DAY" and "FIRST SNOW!"
- PLAY-201: Day progression: 12 rows per day, Thanksgiving banner "HAPPY THANKSGIVING!" +1000
- PLAY-202: Black Friday rounds: "BLACK FRIDAY: ROUND N" banner, points x(1+N), doorbuster lanes
- PLAY-204: Head Start banner "<date>: HEAD START"
- PLAY-205: Mission system: 20 mission types (reach row, score, survive day, kernels, chicks, gobble, near misses, etc.); each completion gives a star and kernels (missions list and progress are shown (PLAY-GOBBLE-TITLE, PAUSE, OVER) but no mission completes in a scripted run)
- PLAY-206: Flock Rank: 1 rank per 3 stars, kernels multiplier +10% per rank, unlocks gated perks/items
- PLAY-841: Gobble Getaway new-day banner "<date>" with "N DAYS TO THANKSGIVING  +250" points
- PLAY-842: Gobble Getaway music adds layers as you advance, each with a toast: "♪ Rhythm guitar joins in", "♪ Banjo rolls kick in", "♪ Washboard and spoons", "♪ The fiddler arrives", "♪ Tin whistle! Full hoedown" (music layer toasts start after many rows)
- PLAY-844: Gobble Getaway screen shake and colored screen flash on hits and big events (hit shake and flash are a few frames; not distinguishable in the takes)
- PLAY-325: HUD "FLOW xN   (xM)" multiplier line
- PLAY-329: Flow: clean swings (held over 0.32 s) build FLOW with "FLOW xN" popup
- PLAY-330: Magnetic anchors give a speed kick "MAG BOOST"
- PLAY-331: Crumbling anchors shake and break after about 1 s of latch, dropping the rope
- PLAY-332: Ember shards: magnet pull, "+N" popup scaled by flow, speed and surge; combo sound
- PLAY-334: Surge at full meter: "SURGE" slow-mo burst, double shard value, slows Cascade
- PLAY-336: Falling into the abyss ends run (death by the Cascade is what the random cavern gives a hands-off run; abyss death needs steering)
- PLAY-850: Skyhook scraping cave rock does not kill: throws sparks, plays a scrape sound and adds friction that slows the player
- PLAY-461: Gravity Gambit: title progress line "PROGRESS: n / 10 SECTORS CLEARED" or "ALL SECTORS CLEARED · BEST TOTAL" (title progress line appears only after a sector is cleared)
- PLAY-491: Gravity Gambit: toast "VAPORIZED" on star hit
- PLAY-492: Gravity Gambit: toast "IMPACT: PROBE LOST"
- PLAY-495: Gravity Gambit: sector won overlay with golf label (HOLE IN ONE!/ALBATROSS/EAGLE/BIRDIE/PAR/BOGEY/DOUBLE BOGEY/+n OVER) and stats (default aim at sector 1 misses the wormhole (GATE +300 then SIGNAL LOST in PLAY-GRAVITY-AIM); aim needs held keys or a drag)
- PLAY-496: Gravity Gambit: won: NEXT SECTOR (Enter/Space), RETRY, SECTORS (needs the won overlay)
- PLAY-497: Gravity Gambit: final "FLIGHT LOG COMPLETE" stats; PLAY AGAIN, SECTORS, TITLE (needs all ten sectors cleared)
- PLAY-907: Gravity Gambit won overlay tag "WORMHOLE CAPTURE" with "LAUNCHES n · PAR p", "GATE BONUS +n", "NEW SECTOR BEST!" or "SECTOR BEST n" (needs the won overlay)
- PLAY-908: Gravity Gambit on the last sector the NEXT SECTOR button reads "MISSION DEBRIEF" and opens the final log (needs sector 10 cleared)
- PLAY-909: Gravity Gambit final log rows "SECTORS CLEARED THIS RUN n / 10", "TOTAL LAUNCHES n · COURSE PAR p", "GATE BONUS BANKED +n", "ALL-TIME BEST TOTAL n (+d vs par)" (needs sector 10 cleared)
- PLAY-911: Gravity Gambit screen shake and color flash on launch, crash, star vaporize and wormhole capture (launch shake and flash not distinguishable in the takes)

<!-- part sn -->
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

<!-- part ta -->
# PLAY part ta: rows not filmed

Group: the Games popover and agent arcade strip (app.ts, mascot_game.ts), the Trainer (trainer.html) and the
Trivia Wire (trivia.ts, trivia_news.ts, trivia_roles.ts, trivia_bank.ts). PLAY-011 to PLAY-015 and PLAY-833 cite
app.ts but are guide links; the gc part (guides) owns them.

| Row | Reason |
| --- | --- |
| PLAY-004 | Needs the Electron shell: the Games popover shows the Browser button only when `bridge.canRevealPath()` is true, which needs the native shell. In the capture renderer the button is absent (PLAY-GAMES-MENU shows the popover without it). |
| PLAY-006 | Needs the Electron shell: the "opened in your browser" toast follows a native open-in-browser call. Outside the shell the same click shows the PLAY-007 warning instead (filmed in PLAY-ARCADE-STRIP). |
| PLAY-008 | Needs a build flavor: the "Arcade unavailable" toast needs a build whose bundled game files are missing. The QA engine serves every game. |
| PLAY-593 | Needs an OS setting the harness does not set: the Trainer's reduced-motion rule follows the OS `prefers-reduced-motion`, and the capture runs with motion on. |
| PLAY-608 | Engine-less mode: offline coverage raising and its toast only run when trainer.html has no backend. Every capture runs against the QA engine, so the trainer is always live. |
| PLAY-617 | Engine-less mode, same as PLAY-608: the embedded offline sample renders only without a backend. The live sample (PLAY-TRAINER-SAMPLE) is the engine-served equivalent. |
| PLAY-629 | Engine-only, nothing on screen: the trainer's model auto-pick runs on the engine when the distiller starts. |
| PLAY-657 | Harness limitation: the step set has no mouse-wheel step, so wheel scrubbing over the ticker cannot be driven. |
| PLAY-658 | Harness limitation: the step set has no right-click step, so the right-click hide and its "Trivia Wire hidden" toast cannot be driven. |
| PLAY-661 | Engine-only timing with nothing distinct on screen: a parked question is skipped after 45 s with no visible score change; the result looks the same as the next question arriving. |
| PLAY-662 | Engine-only: the no-repeat shuffle shows only across a full bank of 100 questions. |
| PLAY-663 | Persistence across an app restart; each capture entry restores a clean engine snapshot, so a restart with kept points cannot be filmed. |
| PLAY-665 | Needs an OS setting the harness does not set: reduced-motion trivia behaviour follows `prefers-reduced-motion`. |
| PLAY-666 | Needs a generated pack with markup in it, which needs a real model run (PLAY-674 Recycle); the QA engine has no real provider. |
| PLAY-668 | Needs real network and the executive INTEL feed: headlines are fetched live from GovCon sources. No real provider or network call is allowed in captures. |
| PLAY-677 | Needs a real provider: "Use built-in" appears only after a generated pack exists, and generating one needs a real model run. |
| PLAY-834 | Needs real network, same as PLAY-668: INTEL headline lines only exist when the live feed returns items. |
