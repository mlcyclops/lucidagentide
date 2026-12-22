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
