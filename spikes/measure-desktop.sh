#!/usr/bin/env bash
# Measure one spike on a real desktop (macOS or Linux with a display): binary
# size, cold start (median of 5, process creation included), idle RSS at 5 s,
# cat throughput and table scroll. Run from the spike's directory after
# `cargo build --release`. Usage: ../measure-desktop.sh egui|gpui|slint
set -euo pipefail
toolkit="${1:?usage: measure-desktop.sh <egui|gpui|slint>}"
cd "$(dirname "$0")/spike-$toolkit"
bin="target/release/spike-$toolkit"
[ -x "$bin" ] || { echo "build first: cargo build --release" >&2; exit 1; }
mkdir -p ../results
os="$(uname -s)"
now_ns() { if [ "$os" = Darwin ]; then perl -MTime::HiRes=time -e 'printf "%.0f\n", time*1e9'; else date +%s%N; fi; }
size() { if [ "$os" = Darwin ]; then stat -f %z "$1"; else stat -c %s "$1"; fi; }
rss_kb() { ps -o rss= -p "$1" | tr -d ' '; }
out="../results/$toolkit-$(hostname -s)-$(echo "$os" | tr 'A-Z' 'a-z')-$(uname -m).txt"
{
  echo "toolkit=$toolkit"
  echo "date=$(date -u +%FT%TZ)"
  echo "host=$(uname -srm) cpu=$(sysctl -n hw.ncpu 2>/dev/null || nproc) rustc=$(rustc --version | cut -d' ' -f2)"
  echo "renderer=real display, GPU"
  echo "binary_bytes=$(size "$bin")"
  echo "binary_mib=$(awk "BEGIN{printf \"%.1f\", $(size "$bin")/1048576}")"
  starts=()
  for i in 1 2 3 4 5; do
    v=$(SPIKE_MODE=idle SPIKE_EXIT_AFTER_SECS=1 SPIKE_T0=$(now_ns) "$bin" 2>/dev/null | sed -n 's/^SPIKE first_frame_ms=//p' | head -1)
    starts+=("${v:-NaN}")
  done
  echo "first_frame_ms_runs=${starts[*]}"
  echo "first_frame_ms_median=$(printf '%s\n' "${starts[@]}" | sort -n | sed -n 3p)"
  SPIKE_MODE=idle SPIKE_EXIT_AFTER_SECS=7 "$bin" >/dev/null 2>&1 & pid=$!
  sleep 5
  echo "idle_rss_kb_5s=$(rss_kb $pid)"
  wait $pid || true
  SPIKE_MODE=cat SPIKE_CAT_MB=100 "$bin" 2>/dev/null | grep '^SPIKE' | sed 's/^SPIKE //' | grep -v first_frame
  SPIKE_MODE=table "$bin" 2>/dev/null | grep '^SPIKE' | sed 's/^SPIKE //' | grep -v first_frame
} | tee "$out"
echo "wrote $out"
