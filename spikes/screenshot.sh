#!/usr/bin/env bash
# Take screenshots of one spike under Xvfb + openbox: the modal, the terminal
# mid-cat, and the table. Writes results/shot-<toolkit>-{modal,terminal,table}.png
set -uo pipefail
toolkit="${1:?usage: screenshot.sh <egui|gpui|slint>}"
cd "$(dirname "$0")"
bin="$PWD/spike-$toolkit/target/release/spike-$toolkit"
[ -x "$bin" ] || { echo "build first" >&2; exit 1; }
mkdir -p results
export LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
disp=:96
Xvfb $disp -screen 0 1280x800x24 >/dev/null 2>&1 & XPID=$!
export DISPLAY=$disp
sleep 1
openbox >/dev/null 2>&1 & WMPID=$!
sleep 1
# 1. modal (a11y mode opens with it showing)
SPIKE_MODE=a11y "$bin" >/dev/null 2>&1 & APP=$!
sleep 5
xdotool search --sync --name "NetStacks spike" windowactivate --sync 2>/dev/null; sleep 1
scrot -o "results/shot-$toolkit-modal.png"
xdotool key --clearmodifiers Escape; sleep 1
xdotool key --clearmodifiers ctrl+2; sleep 2
scrot -o "results/shot-$toolkit-table.png"
kill $APP; sleep 1
# 2. terminal while 100 MiB streams in
SPIKE_MODE=cat SPIKE_CAT_MB=100 "$bin" >/dev/null 2>&1 & APP=$!
sleep 3.5
xdotool search --sync --name "NetStacks spike" windowactivate --sync 2>/dev/null
scrot -o "results/shot-$toolkit-terminal.png"
wait $APP 2>/dev/null
kill $WMPID $XPID 2>/dev/null
ls -la results/shot-$toolkit-*.png
