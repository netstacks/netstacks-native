#!/usr/bin/env bash
# =============================================================================
# NetStacks Native: dev script
#
# Builds the app from this checkout and runs it. There is no hot reload; run
# it again after pulling or changing code. Only the parts that changed rebuild.
#
# Usage: ./terminal-dev.sh [--pull] [--clean] [--release] [--logs] [--sweep]
#   --pull     git pull (fast-forward only) before building
#   --clean    delete the app's local data first (store, vault, logs);
#              asks before deleting
#   --release  full release build: slower to build, what the test build ships
#   --logs     print the newest log file and exit
#   --sweep    delete build output to reclaim disk; the next build is a full
#              rebuild
#
# First build: about 10-20 minutes (GPUI and its dependencies). After that, a
# change to our code rebuilds in under a minute.
# =============================================================================
set -euo pipefail

cd "$(dirname "$0")"

RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; CYAN='\033[0;36m'; NC='\033[0m'
say()  { printf "${CYAN}==>${NC} %s\n" "$*"; }
warn() { printf "${YELLOW}!!${NC} %s\n" "$*"; }
die()  { printf "${RED}xx${NC} %s\n" "$*" >&2; exit 1; }

PULL=false; CLEAN=false; PROFILE=dev-app; LOGS=false; SWEEP=false
for arg in "$@"; do
    case "$arg" in
        --pull) PULL=true ;;
        --clean) CLEAN=true ;;
        --release) PROFILE=release ;;
        --logs) LOGS=true ;;
        --sweep) SWEEP=true ;;
        -h|--help) sed -n '3,19p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $arg (try --help)" ;;
    esac
done

case "$(uname -s)" in
    Darwin) DATA_DIR="$HOME/Library/Application Support/NetStacks Native" ;;
    Linux)  DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/netstacks-native" ;;
    *) die "this script supports macOS and Linux" ;;
esac

if $LOGS; then
    latest=$(ls -t "$DATA_DIR"/logs/* 2>/dev/null | head -1 || true)
    [ -n "$latest" ] || die "no log files yet in $DATA_DIR/logs"
    say "$latest"
    cat "$latest"
    exit 0
fi

if $SWEEP; then
    say "Deleting build output (target/)"
    cargo clean
    exit 0
fi

# --- prerequisites -----------------------------------------------------------
command -v cargo >/dev/null 2>&1 || die "Rust is not installed. Install it from https://rustup.rs, then run this again."
if [ "$(uname -s)" = Darwin ]; then
    xcode-select -p >/dev/null 2>&1 || die "Xcode command-line tools are missing. Run: xcode-select --install"
fi

FEATURES=()
if [ "$(uname -s)" = Darwin ] && ! xcrun -f metal >/dev/null 2>&1; then
    # No Metal compiler (no full Xcode): let GPUI compile its shaders at run time.
    FEATURES=(--features runtime-shaders)
fi

# --- update and clean --------------------------------------------------------
if $PULL; then
    say "Pulling the latest main"
    git pull --ff-only
fi

if $CLEAN; then
    if [ -d "$DATA_DIR" ]; then
        warn "This deletes $DATA_DIR (saved sessions, vault, host keys, clips, logs)."
        read -r -p "Type yes to delete: " answer
        [ "$answer" = yes ] || die "not deleted"
        rm -rf "$DATA_DIR"
        say "Deleted local data"
    else
        say "No local data to delete"
    fi
fi

# --- build and run -----------------------------------------------------------
say "Building ($PROFILE${FEATURES:+, runtime shaders})  $(git rev-parse --short HEAD) on $(git rev-parse --abbrev-ref HEAD)"
printf "${GREEN}==>${NC} Data: %s\n" "$DATA_DIR"
printf "${GREEN}==>${NC} Logs: ./terminal-dev.sh --logs   Quit the app to return here.\n"
exec cargo run --profile "$PROFILE" ${FEATURES[@]+"${FEATURES[@]}"}
