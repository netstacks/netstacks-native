#!/usr/bin/env bash
# Run a spike under Xvfb + openbox with accessibility enabled, drive it with
# xdotool, and capture what Orca (a real screen reader) would speak, from its
# debug log. Linux only. Usage: orca-test.sh <toolkit>
set -uo pipefail
toolkit="${1:?usage: orca-test.sh <egui|gpui|slint>}"
cd "$(dirname "$0")"
./a11y-reset.sh
bin="$PWD/spike-$toolkit/target/release/spike-$toolkit"
[ -x "$bin" ] || { echo "build first" >&2; exit 1; }
mkdir -p results
log="$PWD/results/orca-$toolkit.log"
export LIBGL_ALWAYS_SOFTWARE=1 VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
export BIN="$bin" LOG="$log"
dbus-run-session -- bash -c '
set -u
Xvfb :97 -screen 0 1280x800x24 >/dev/null 2>&1 & XPID=$!
export DISPLAY=:97
sleep 1
openbox >/dev/null 2>&1 & WMPID=$!
busctl --user set-property org.a11y.Bus /org/a11y/bus org.a11y.Status IsEnabled b true
gsettings set org.gnome.desktop.interface toolkit-accessibility true 2>/dev/null || true
rm -f "$LOG"
orca --replace --debug-file="$LOG" >/dev/null 2>&1 & ORCA=$!
sleep 4
SPIKE_MODE=a11y "$BIN" >/dev/null 2>&1 & APP=$!
sleep 6
xdotool search --sync --name "NetStacks spike" windowactivate --sync 2>/dev/null
sleep 2
# modal is open: Tab to Trust, Shift+Tab back to Cancel, Escape cancels
for k in Tab shift+Tab Escape; do xdotool key --clearmodifiers $k; sleep 1.5; done
# switch to table, move selection
for k in ctrl+2 Down Down Down; do xdotool key --clearmodifiers $k; sleep 1.5; done
# reopen modal with the button: Tab to it from the tab strip, Enter
sleep 1
kill $APP 2>/dev/null; sleep 1
kill $ORCA $WMPID $XPID 2>/dev/null
' 2>&1 | grep -v '^dbus-daemon\|^SpiRegistry' 
echo "--- Orca spoke (from $log):"
grep -a -E "SPEECH OUTPUT|BRAILLE LINE" "$log" 2>/dev/null | sed 's/^.*SPEECH OUTPUT: /SPEECH: /;s/^.*BRAILLE LINE: /BRAILLE: /' | head -60
echo "--- lines in log: $(wc -l < "$log" 2>/dev/null)"
