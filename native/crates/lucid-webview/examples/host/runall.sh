#!/bin/bash
# Every spike scenario, one after another (they share :91 and port 8765). Run from this folder.
set -u
for r in "child-hide SHARED=1" "child-ignore SHARED=1 COVER=ignore" "child-mask SHARED=1 COVER=mask" "window-hide SHARED=1 MODE=window" "n1 N=1" "n3 N=3" "n1-nocomp N=1 WEBKIT_DISABLE_COMPOSITING_MODE=1"; do
  env/run.sh ./drive.sh $r >/dev/null 2>&1
done
env/run.sh ./drive-wayland.sh wayland-child >/dev/null 2>&1
env/run.sh ./drive-wayland.sh wayland-window MODE=window >/dev/null 2>&1
env/run.sh ./drive-xwayland.sh xwayland-child SHARED=1 >/dev/null 2>&1
