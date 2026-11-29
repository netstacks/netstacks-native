#!/usr/bin/env bash
# Measure one spike: binary size, cold start (median of 5), idle RSS at 5 s,
# cat throughput, table scroll frame time. Linux + Xvfb + Mesa software only.
set -euo pipefail
toolkit="${1:?usage: measure.sh <egui|gpui|slint>}"
cd "$(dirname "$0")"
bin="spike-$toolkit/target/release/spike-$toolkit"
[ -x "$bin" ] || { echo "build first: (cd spike-$toolkit && cargo build --release)" >&2; exit 1; }
mkdir -p results
out="results/$toolkit.txt"
export LIBGL_ALWAYS_SOFTWARE=1
export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.x86_64.json
XVFB=(xvfb-run -a -s "-screen 0 1280x800x24")

{
  echo "toolkit=$toolkit"
  echo "date=$(date -u +%FT%TZ)"
  echo "host=$(uname -srm) cpu=$(nproc) rustc=$(rustc --version | cut -d' ' -f2)"
  echo "renderer=Xvfb + Mesa llvmpipe/lavapipe (software)"
  echo "binary_bytes=$(stat -c %s "$bin")"
  echo "binary_mib=$(awk "BEGIN{printf \"%.1f\", $(stat -c %s "$bin")/1048576}")"

  # Cold start: median of 5, process creation included (SPIKE_T0 set at exec).
  starts=()
  for i in 1 2 3 4 5; do
    t0=$(date +%s%N)
    v=$(SPIKE_MODE=idle SPIKE_EXIT_AFTER_SECS=1 SPIKE_T0=$t0 "${XVFB[@]}" "$bin" 2>/dev/null | sed -n 's/^SPIKE first_frame_ms=//p' | head -1)
    starts+=("${v:-NaN}")
  done
  echo "first_frame_ms_runs=${starts[*]}"
  echo "first_frame_ms_median=$(printf '%s\n' "${starts[@]}" | sort -n | sed -n 3p)"

  # Idle RSS at 5 s (sampled from outside), and the process's own numbers.
  SPIKE_MODE=idle SPIKE_EXIT_AFTER_SECS=7 "${XVFB[@]}" "$bin" > results/.idle.$toolkit 2>/dev/null &
  sleep 5
  pid=$(pgrep -n -f "^$bin\$|/spike-$toolkit\$" || true)
  if [ -n "$pid" ]; then
    echo "idle_rss_kb_5s=$(awk '/VmRSS/{print $2}' /proc/$pid/status)"
    echo "idle_threads_5s=$(awk '/Threads/{print $2}' /proc/$pid/status)"
  else
    echo "idle_rss_kb_5s=NaN"
  fi
  wait || true
  grep '^SPIKE' results/.idle.$toolkit | sed 's/^SPIKE /idle_/' || true

  # Terminal throughput.
  SPIKE_MODE=cat SPIKE_CAT_MB=100 "${XVFB[@]}" "$bin" 2>/dev/null | grep '^SPIKE' | sed 's/^SPIKE //' | grep -v first_frame
  # Table scroll.
  SPIKE_MODE=table "${XVFB[@]}" "$bin" 2>/dev/null | grep '^SPIKE' | sed 's/^SPIKE //' | grep -v first_frame
} | tee "$out"
rm -f results/.idle.$toolkit
