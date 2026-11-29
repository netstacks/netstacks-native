#!/usr/bin/env bash
# Kill leftover Orca and speech-dispatcher processes (exact comm names; comm is truncated to 15 chars).
for n in orca speech-dispatch sd_dummy sd_espeak-ng sd_generic; do pkill -x "$n" 2>/dev/null; done
sleep 1
rm -rf "/run/user/$(id -u)/speech-dispatcher"
