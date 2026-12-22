# Parity bench: electron (driver electron)

Run 2026-12-22T05:26:42.700Z to 2026-12-22T06:27:21.557Z, 10 runs, 2 warmups.

## Startup

| metric | unit | n | min | median | p95 | max | p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| startup.warm.window_shown_ms | ms | 10 | 2240 | 2301 | 2337 | 2337 | 2337 |
| startup.warm.engine_ready_ms | ms | 10 | 1352 | 1404 | 1428 | 1428 | 1428 |
| startup.warm.first_paint_ms | ms | 10 | 2100.15 | 2152.95 | 2203.42 | 2203.42 | 2203.42 |
| startup.warm.interactive_ms | ms | 10 | 2243.3 | 2394.1 | 2479.6 | 2479.6 | 2479.6 |
| startup.cold.window_shown_ms | ms | 10 | 2501 | 2580 | 2706 | 2706 | 2706 |
| startup.cold.engine_ready_ms | ms | 10 | 1579 | 1599 | 1651 | 1651 | 1651 |
| startup.cold.first_paint_ms | ms | 10 | 2375.35 | 2431.39 | 2557.72 | 2557.72 | 2557.72 |
| startup.cold.interactive_ms | ms | 10 | 2532.8 | 2643.3 | 2706.1 | 2706.1 | 2706.1 |

## Idle

| metric | unit | n | min | median | p95 | max | p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| idle.rss_kb | kB | 10 | 1651184 | 1683312 | 1689636 | 1689636 | 1689636 |
| idle.pss_kb | kB | 10 | 1201534 | 1228224 | 1235385 | 1235385 | 1235385 |
| idle.cpu_pct | percent | 10 | 8.23 | 8.75 | 10.45 | 10.45 | 10.45 |
| idle.threads | count | 10 | 225 | 239 | 243 | 243 | 243 |
| idle.processes | count | 10 | 11 | 11 | 11 | 11 | 11 |
| idle.voluntary_ctx_switches_per_s | per_s | 10 | 1251.92 | 1309.98 | 1355.69 | 1355.69 | 1355.69 |

## Views

| metric | unit | n | min | median | p95 | max | p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| view.viz-3d-anime.open_ms | ms | 10 | 163.8 | 164.2 | 198 | 198 | 198 |
| view.viz-3d-anime.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.viz-3d-anime.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.viz-3d-anime.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.viz-3d-anime.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.viz-3d-anime.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.viz-3d-anime.pss_open_delta_kb | kB | 10 | 435768 | 462024 | 501251 | 501251 | 501251 |
| view.viz-3d-anime.pss_close_delta_kb | kB | 10 | 437904 | 454484 | 488763 | 488763 | 488763 |
| view.viz-3d-anime.cpu_pct | percent | 10 | 52.83 | 54.62 | 56.23 | 56.23 | 56.23 |
| view.viz-3d-anime.gpu_cpu_pct | percent | 10 | 16.35 | 17.04 | 17.84 | 17.84 | 17.84 |
| view.viz-3d-professional.open_ms | ms | 10 | 65.6 | 82.4 | 98.3 | 98.3 | 98.3 |
| view.viz-3d-professional.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.viz-3d-professional.frame_p95_ms | ms | 10 | 16.7 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.viz-3d-professional.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.viz-3d-professional.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.viz-3d-professional.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.viz-3d-professional.pss_open_delta_kb | kB | 10 | 13021 | 25799 | 50077 | 50077 | 50077 |
| view.viz-3d-professional.pss_close_delta_kb | kB | 10 | -86842 | -84528 | -79962 | -79962 | -79962 |
| view.viz-3d-professional.cpu_pct | percent | 10 | 33.17 | 33.69 | 36.68 | 36.68 | 36.68 |
| view.viz-3d-professional.gpu_cpu_pct | percent | 10 | 11.86 | 12.17 | 12.96 | 12.96 | 12.96 |
| view.viz-2d.open_ms | ms | 10 | 64.1 | 65.6 | 82.4 | 82.4 | 82.4 |
| view.viz-2d.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.viz-2d.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.viz-2d.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.viz-2d.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.viz-2d.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.viz-2d.pss_open_delta_kb | kB | 10 | 49546 | 52085 | 61024 | 61024 | 61024 |
| view.viz-2d.pss_close_delta_kb | kB | 10 | -14560 | 1388 | 3559 | 3559 | 3559 |
| view.viz-2d.cpu_pct | percent | 10 | 32.9 | 34.59 | 37.96 | 37.96 | 37.96 |
| view.viz-2d.gpu_cpu_pct | percent | 10 | 11.96 | 12.26 | 13.35 | 13.35 | 13.35 |
| view.knowledge-world.open_ms | ms | 10 | 431.9 | 498.3 | 531.6 | 531.6 | 531.6 |
| view.knowledge-world.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.knowledge-world.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.knowledge-world.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.knowledge-world.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.knowledge-world.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.knowledge-world.pss_open_delta_kb | kB | 10 | 109711 | 128653 | 131098 | 131098 | 131098 |
| view.knowledge-world.pss_close_delta_kb | kB | 10 | 4610 | 5580 | 103608 | 103608 | 103608 |
| view.knowledge-world.cpu_pct | percent | 10 | 38.57 | 39.17 | 40.16 | 40.16 | 40.16 |
| view.knowledge-world.gpu_cpu_pct | percent | 10 | 14.25 | 14.55 | 15.05 | 15.05 | 15.05 |
| view.fleet-orbit.open_ms | ms | 10 | 29.1 | 31.5 | 31.9 | 31.9 | 31.9 |
| view.fleet-orbit.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.fleet-orbit.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.fleet-orbit.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.fleet-orbit.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.fleet-orbit.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.fleet-orbit.pss_open_delta_kb | kB | 10 | 11337 | 12039 | 12615 | 12615 | 12615 |
| view.fleet-orbit.pss_close_delta_kb | kB | 10 | -101930 | 22359 | 27669 | 27669 | 27669 |
| view.fleet-orbit.cpu_pct | percent | 10 | 17.15 | 18.04 | 20.44 | 20.44 | 20.44 |
| view.fleet-orbit.gpu_cpu_pct | percent | 10 | 7.18 | 7.48 | 8.18 | 8.18 | 8.18 |
| view.fleet-grid.open_ms | ms | 10 | 12.4 | 15.5 | 15.8 | 15.8 | 15.8 |
| view.fleet-grid.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.fleet-grid.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.fleet-grid.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.fleet-grid.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.fleet-grid.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.fleet-grid.pss_open_delta_kb | kB | 10 | 400 | 2496 | 4652 | 4652 | 4652 |
| view.fleet-grid.pss_close_delta_kb | kB | 10 | -1012 | 4517 | 14047 | 14047 | 14047 |
| view.fleet-grid.cpu_pct | percent | 10 | 8.97 | 9.87 | 16.35 | 16.35 | 16.35 |
| view.fleet-grid.gpu_cpu_pct | percent | 10 | 3.59 | 4.09 | 7.18 | 7.18 | 7.18 |
| view.arcade-skyhook.open_ms | ms | 10 | 60.5 | 65.3 | 81.8 | 81.8 | 81.8 |
| view.arcade-skyhook.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.arcade-skyhook.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.arcade-skyhook.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.arcade-skyhook.frames | count | 10 | 600 | 600 | 601 | 601 | 601 |
| view.arcade-skyhook.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.arcade-skyhook.pss_open_delta_kb | kB | 10 | 46575 | 53703 | 60243 | 60243 | 60243 |
| view.arcade-skyhook.pss_close_delta_kb | kB | 10 | 58943 | 78248 | 88207 | 88207 | 88207 |
| view.arcade-skyhook.cpu_pct | percent | 10 | 49.69 | 51.72 | 54.03 | 54.03 | 54.03 |
| view.arcade-skyhook.gpu_cpu_pct | percent | 10 | 16.25 | 17.35 | 18.14 | 18.14 | 18.14 |
| view.arcade-nebula-fusion.open_ms | ms | 10 | 27.1 | 43.9 | 60.9 | 60.9 | 60.9 |
| view.arcade-nebula-fusion.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.arcade-nebula-fusion.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.arcade-nebula-fusion.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.arcade-nebula-fusion.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.arcade-nebula-fusion.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.arcade-nebula-fusion.pss_open_delta_kb | kB | 10 | 11395 | 17497 | 19069 | 19069 | 19069 |
| view.arcade-nebula-fusion.pss_close_delta_kb | kB | 10 | 23097 | 32336 | 35917 | 35917 | 35917 |
| view.arcade-nebula-fusion.cpu_pct | percent | 10 | 18.85 | 19.84 | 21.34 | 21.34 | 21.34 |
| view.arcade-nebula-fusion.gpu_cpu_pct | percent | 10 | 9.27 | 9.57 | 10.17 | 10.17 | 10.17 |
| view.arcade-chroma-cadence.open_ms | ms | 10 | 31.1 | 31.2 | 40.8 | 40.8 | 40.8 |
| view.arcade-chroma-cadence.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.arcade-chroma-cadence.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.arcade-chroma-cadence.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.arcade-chroma-cadence.frames | count | 10 | 600 | 600 | 600 | 600 | 600 |
| view.arcade-chroma-cadence.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.arcade-chroma-cadence.pss_open_delta_kb | kB | 10 | -14206 | 12193 | 14778 | 14778 | 14778 |
| view.arcade-chroma-cadence.pss_close_delta_kb | kB | 10 | -78430 | -46105 | 3486 | 3486 | 3486 |
| view.arcade-chroma-cadence.cpu_pct | percent | 10 | 21.53 | 22.22 | 31.5 | 31.5 | 31.5 |
| view.arcade-chroma-cadence.gpu_cpu_pct | percent | 10 | 11.16 | 11.76 | 16.95 | 16.95 | 16.95 |
| view.chat-transcript.open_ms | ms | 10 | 30.6 | 31.1 | 31.5 | 31.5 | 31.5 |
| view.chat-transcript.frame_median_ms | ms | 10 | 16.7 | 16.7 | 16.7 | 16.7 | 16.7 |
| view.chat-transcript.frame_p95_ms | ms | 10 | 16.7 | 16.7 | 16.8 | 16.8 | 16.8 |
| view.chat-transcript.frame_p99_ms | ms | 10 | 16.8 | 16.8 | 16.8 | 16.8 | 16.8 |
| view.chat-transcript.frames | count | 10 | 600 | 600 | 601 | 601 | 601 |
| view.chat-transcript.dropped_frames | count | 10 | 0 | 0 | 0 | 0 | 0 |
| view.chat-transcript.pss_open_delta_kb | kB | 10 | 175055 | 261390 | 454323 | 454323 | 454323 |
| view.chat-transcript.pss_close_delta_kb | kB | 10 | 341593 | 391805 | 612514 | 612514 | 612514 |
| view.chat-transcript.cpu_pct | percent | 10 | 65.56 | 66.49 | 67.94 | 67.94 | 67.94 |
| view.chat-transcript.gpu_cpu_pct | percent | 10 | 10.07 | 10.27 | 10.66 | 10.66 | 10.66 |

## Input

| metric | unit | n | min | median | p95 | max | p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| input.key_to_paint_ms | ms | 10 | 9 | 10.7 | 11.6 | 11.6 | 11.6 |

## Scroll

| metric | unit | n | min | median | p95 | max | p99 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| scroll.frame_median_ms | ms | 10 | 33.3 | 33.3 | 33.3 | 33.3 | 33.3 |
| scroll.frame_p95_ms | ms | 10 | 33.4 | 33.4 | 33.4 | 33.4 | 33.4 |
| scroll.frame_p99_ms | ms | 10 | 33.4 | 50 | 50.1 | 50.1 | 50.1 |
| scroll.frames | count | 10 | 373 | 381 | 387 | 387 | 387 |
| scroll.dropped_frames | count | 10 | 215 | 220 | 227 | 227 | 227 |

## Run

| field | value |
| --- | --- |
| offline | true |
| refreshHz | 60 |
| droppedFrameThresholdMs | 25 |
| definition frameSource | requestAnimationFrame callback timestamps in the document that owns the view (main-thread frame start at vsync while the page is visible; not display presentation time); intervals between consecutive callbacks. |
| definition keyToPaint | From the keydown event timestamp (browser process, created from the CDP key event) to a MessageChannel message posted inside the next animation frame, so after that frame's main-thread work; excludes raster, GPU and scan-out; checks the character was in the textarea. |
| definition firstMeaningfulPaint | Page clock: requestAnimationFrame timestamp of the first animation frame after the main view (composer visible, five rail buttons, session list) was first present, caught by a DOM observer installed at document start; main-thread frame start, not display presentation; independent of when the driver attached. |
| definition interactive | Timestamp of the input event produced by a real key press (CDP Input.dispatchKeyEvent after a real click) in the main composer on a primed profile; the driver polls every 10 ms and then needs a click and a key dispatch, so it can read late by the poll interval plus a few CDP round trips (single-digit to low tens of ms); no first-run dialogs are in a measured launch. |

## Cold start eviction

| run | warmup | cached before | cached after |
| --- | --- | --- | --- |
| 0 | true | 0.29 | 0 |
| 1 | true | 0.29 | 0 |
| 2 | false | 0.29 | 0 |
| 3 | false | 0.29 | 0 |
| 4 | false | 0.29 | 0 |
| 5 | false | 0.29 | 0 |
| 6 | false | 0.29 | 0 |
| 7 | false | 0.29 | 0 |
| 8 | false | 0.29 | 0 |
| 9 | false | 0.29 | 0 |
| 10 | false | 0.29 | 0 |
| 11 | false | 0.29 | 0 |

## Host

| field | value |
| --- | --- |
| hostname | fw-omarchy |
| cpuModel | AMD RYZEN AI MAX+ 395 w/ Radeon 8060S |
| cores | 32 |
| ramBytes | 134297141248 |
| gpu | Advanced Micro Devices, Inc. [AMD/ATI] Strix Halo [Radeon Graphics / Radeon 8050S Graphics / Radeon 8060S Graphics] (rev c1) |
| gpuDriver | amdgpu |
| kernel | 7.2.15-4-omarchy |
| os | Omarchy |
| displayServer | wayland |
| compositor | Hyprland |
| resolution | 1920x1080 |
| refreshHz | 60 |
| powerProfile | performance |

## App

| field | value |
| --- | --- |
| cmd | `desktop/release/linux-unpacked/lucidagentide-desktop` |
| installDir | desktop/release/linux-unpacked |
| installedBytes | 2223000930 |
| package desktop/release/LucidAgent-x86_64.AppImage | 745243487 |
| meta.commit | 161d2523 |
| meta.appVersion | 2.8.2-beta.4 |
| meta.electron | 44.5.1 |
| meta.bun | 1.4.4 |
| meta.electronBuilder | 25.1.8 |
| meta.buildCommand | cd desktop && bun run dist:linux (same steps; packaging step: electron-builder --linux AppImage deb --publish never) |
| window | 1440x900 verified, native Wayland |

## Views

| id | label | evidence |
| --- | --- | --- |
| viz-3d-anime | Visualize, 3D, Anime style (demo feed) | desktop/renderer/viz_scene.ts three.js scene; render loop requestAnimationFrame at desktop/renderer/viz_view.ts:2398; feed desktop/renderer/viz_view.ts:914 (?vizDemo=1) |
| viz-3d-professional | Visualize, 3D, Professional style (demo feed) | desktop/renderer/viz_scene.ts (same scene, Professional look); loop desktop/renderer/viz_view.ts:2398 |
| viz-2d | Visualize, 2D map (demo feed) | desktop/renderer/viz_view.ts:1103 (2D toggle), canvas loop desktop/renderer/viz_view.ts:2398 |
| knowledge-world | Knowledge World, 3D grove (demo feed) | desktop/renderer/kgw_scene.ts three.js scene, desktop/renderer/kgw_view.ts:1775 (?kgwDemo=1); canvas .kgw-canvas |
| fleet-orbit | Fleet Orbit (hub and spokes, no agents) | desktop/renderer/orbit_canvas.ts (canvas .orbit-cv), desktop/renderer/fleet_orbit.ts:212 rAF loop; opened by #ctFleet when localStorage lucid.fleetHome.v1 is orbit (fleet_orbit.ts:108) |
| fleet-grid | Fleet grid (DOM lane cards, no agents) | desktop/renderer/fleet_grid.ts (DOM, no canvas; the lane cards repaint on a poll); opened by #ctFleet when lucid.fleetHome.v1 is grid |
| arcade-skyhook | Arcade: Skyhook | desktop/arcade_games.ts:16, desktop/renderer/games/skyhook.html canvas game inside the sandboxed Preview iframe #prevFrame |
| arcade-nebula-fusion | Arcade: Nebula Fusion | desktop/arcade_games.ts:7, desktop/renderer/games/nebula-fusion.html canvas game inside the Preview iframe #prevFrame |
| arcade-chroma-cadence | Arcade: Chroma Cadence | desktop/arcade_games.ts:13, desktop/renderer/games/chroma-cadence.html canvas game inside the Preview iframe #prevFrame |
| chat-transcript | Long chat transcript (400 rendered messages, at rest) | desktop/renderer/app.ts #chat list, tail page of 400 messages (desktop/dev.ts:5897 /api/session); the scroll phase of the bench drives this same view |

## Notes

- INVALID: the view.viz-3d-anime, view.viz-3d-professional and view.viz-2d rows. The views phase restored the template once, so every launch after the first warm-up started in the 2D view with the Professional style the warm-up left behind; viz-3d-professional measured the 2D map and viz-3d-anime started from the same wrong settings. Re-measure these rows on frmwrk with the fixed bench before comparing them.
- Views phase: the views of one launch are opened one after another. A view's memory deltas are taken against the memory just before it opened, so pss_close_delta_kb of a view includes whatever earlier views of the same launch left behind and depends on the catalog order.
- The window is floated and resized right after the compositor maps it, while the app is still painting. That is the same for every app measured, but first_paint and interactive include the effect.
- Idle numbers are taken with the automation client detached; the app's debugging port, if any, stays open.

## Skipped

Nothing skipped.
