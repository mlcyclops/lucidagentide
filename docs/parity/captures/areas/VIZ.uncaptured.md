# VIZ rows not in a manifest entry

Rows not listed in an entry's `rows` are not filmed one by one; the 16 entries cover the screens. This file lists what no entry can show.

## Needs a real provider, purchased world or add-on (QA engine has none)
VIZ-013 to VIZ-021, VIZ-024, VIZ-025, VIZ-027, VIZ-028, VIZ-820 to VIZ-864 (installed and purchased worlds, store receipts, world update badge, signed world import, world character kit).

## Needs engine state the scripted fake agent does not produce
VIZ-007 (fleet poll failure), VIZ-037 to VIZ-040 (frame-time governor on a slow GPU), VIZ-415 to VIZ-433 (live subagent census timings beyond the demo feed), VIZ-937 to VIZ-941 (gate scanner block), VIZ-946 (run error drops artifact).

## Sub-second or per-frame render detail, nothing separate on screen
Pose, easing and particle math rows (viz_anime_pose, viz_office_pose, viz_plasma_math, viz_throw_math, viz_director): VIZ-158 to VIZ-241 partly and VIZ-309 to VIZ-405 partly appear only as motion inside the Anime, Professional and Storm takes, with no control to film them alone.

## Needs an installed world
Customize look (VIZ-109 to VIZ-146 partly, VIZ-156 to VIZ-181, VIZ-247 to VIZ-300): the button shows only when a world is selected (`castable` at desktop/renderer/viz_view.ts:2090), and the QA engine has none installed.
