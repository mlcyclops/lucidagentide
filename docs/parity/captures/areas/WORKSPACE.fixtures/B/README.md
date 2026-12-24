# WORKSPACE part B fixtures

Pages the Preview path field opens in the part-B entries (WORKSPACE-B-*). The manifest types their absolute path
under this folder, so the capture must run from this worktree
(`/home/alex/projects/personal/lucidagentide-wt/parity-captures`). A clone elsewhere regenerates the manifest after
changing `F` in `gen.mjs`.

| File | Used by | What it does |
| --- | --- | --- |
| pick.html | PICK-MODE, PICK-CLICK, PICK-SHORTCUT, PICK-STOPS, NEWCHAT-PREVIEW, PATH-QUOTED | three plan cards; buttons count page clicks (stays 0 while Pick swallows them); the third button has `data-testid="pay\nnow"` (a newline in the value makes the rendered selector unparseable, so the card title says "not confirmed unique"); `#trap` throws from getBoundingClientRect ("That element could not be read") |
| photo.png | PICK-IMAGE | an image: Pick refuses it |
| driven.html | CAP-DRIVEN | canvas with a deterministic `window.lucidRenderAt` |
| sampled.html | CAP-SAMPLED | canvas animated on its own clock, no hook |
| random.html | CAP-RANDOM | `lucidRenderAt` uses Math.random: second pass differs from the baseline |
| nocanvas.html, bigedge.html, throws.html, heavy.html | CAP-LIMITS | no canvas; 3000 px canvas; hook throws after 500 ms; 760x760 noise frames (60 x about 1.7 MB, over the 64 MB pass limit) |
| deaf.html | CAP-DEAF | a capture-phase message listener stops every message before the bridge (injected at the end of body) sees it |
| wide.html, wide.svg | ZOOM-WIDE | 1920x1080 page and 1800x600 SVG for Fit and panning |
| gen.mjs | all | writes `../../WORKSPACE.part-B.manifest.json` |

Commands, from the worktree root:

```sh
node docs/parity/captures/areas/WORKSPACE.fixtures/B/gen.mjs
node desktop/scripts/parity_capture/cli.mjs validate --manifest docs/parity/captures/areas/WORKSPACE.part-B.manifest.json
/tmp/ws_run.sh /home/alex/laparity-captures/WORKSPACE/stills-B "$PWD/docs/parity/captures/areas/WORKSPACE.part-B.manifest.json" --only WORKSPACE-B-PICK-EMPTY
```

The agent-driven entries (CHIP-*, LANE-MD-NOTAB, NEWCHAT-PREVIEW) prompt the scripted fake agent with "Build a Lucid
Agent World mini game: penalty shootout" (desktop/scripts/fleet_demo/scripts/07_penalty_shootout_game.json), whose
`create` of games/penalty-shootout/index.html drives the preview curtain. The page exists on disk from engine start
(desktop/scripts/fleet_demo/start_qa_fleet.mjs:97-104); the fake agent writes nothing itself.
