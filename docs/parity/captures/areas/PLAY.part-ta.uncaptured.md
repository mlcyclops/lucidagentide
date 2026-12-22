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
