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
# Runs on macOS, Linux and Windows. On Windows run it from Git Bash (part of
# Git for Windows) or MSYS2; it builds the native Windows app with the MSVC
# toolchain. Under WSL it builds the Linux app instead. On NixOS (TorqOS) the
# script enters the Nix shell from shell.nix, which has the Linux libraries.
#
# First build: about 10-20 minutes (GPUI and its dependencies). After that, a
# change to our code rebuilds in under a minute.
# =============================================================================
set -euo pipefail

cd "$(dirname "$0")"

if [ -t 1 ]; then
    RED='\033[0;31m'; GREEN='\033[0;32m'; YELLOW='\033[1;33m'; CYAN='\033[0;36m'; NC='\033[0m'
else
    RED=''; GREEN=''; YELLOW=''; CYAN=''; NC=''
fi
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
        -h|--help) sed -n '3,/^# ===/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) die "unknown option: $arg (try --help)" ;;
    esac
done

# --- platform ----------------------------------------------------------------
# The data directory must match crates/nsn-store/src/paths.rs.
case "$(uname -s)" in
    Darwin)
        OS=macos
        DATA_DIR="$HOME/Library/Application Support/NetStacks Native" ;;
    Linux)
        OS=linux
        DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/netstacks-native" ;;
    MINGW*|MSYS*|CYGWIN*)
        OS=windows
        [ -n "${LOCALAPPDATA:-}" ] || die "LOCALAPPDATA is not set; run this from Git Bash or MSYS2"
        # Git Bash and MSYS2 hand us C:\Users\...; work with the POSIX form.
        if command -v cygpath >/dev/null 2>&1; then
            DATA_DIR="$(cygpath -u "$LOCALAPPDATA")/NetStacks Native"
        else
            DATA_DIR="${LOCALAPPDATA//\\//}/NetStacks Native"
        fi ;;
    *) die "unsupported platform: $(uname -s). This script runs on macOS, Linux and Windows (Git Bash or MSYS2)." ;;
esac
DATA_DIR_SHOWN="$DATA_DIR"
if [ "$OS" = windows ] && command -v cygpath >/dev/null 2>&1; then
    DATA_DIR_SHOWN="$(cygpath -w "$DATA_DIR")"
fi

if $LOGS; then
    latest=$(ls -t "$DATA_DIR"/logs/* 2>/dev/null | head -1 || true)
    [ -n "$latest" ] || die "no log files yet in $DATA_DIR_SHOWN/logs"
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
command -v git >/dev/null 2>&1 || die "git is not installed."

FEATURES=()
case "$OS" in
    macos)
        xcode-select -p >/dev/null 2>&1 || die "Xcode command-line tools are missing. Run: xcode-select --install"
        if ! xcrun -f metal >/dev/null 2>&1; then
            # No Metal compiler (no full Xcode): let GPUI compile its shaders at run time.
            FEATURES=(--features runtime-shaders)
        fi ;;
    linux)
        if [ -f /etc/NIXOS ] && [ -z "${IN_NIX_SHELL:-}" ]; then
            # NixOS keeps libraries out of the global search paths; shell.nix
            # provides them. Re-run this same command inside that shell.
            command -v nix-shell >/dev/null 2>&1 || die "nix-shell is missing; it is part of NixOS."
            # nix-shell sets SHELL to its own bash; keep the user's login shell
            # so the app's local-shell tabs open what their terminal opens.
            export NSN_LOGIN_SHELL="${SHELL:-}"
            say "Entering the Nix shell from shell.nix (Linux build libraries)"
            exec nix-shell --run "$(printf '%q ' "./$(basename "$0")" "$@")"
        fi
        command -v cc >/dev/null 2>&1 || die "No C compiler. Install build-essential (Debian/Ubuntu) or gcc gcc-c++ (Fedora)."
        command -v pkg-config >/dev/null 2>&1 || die "pkg-config is missing. Install pkg-config (Debian/Ubuntu) or pkgconf (Fedora)."
        missing=''
        for lib in fontconfig freetype2 xkbcommon xkbcommon-x11 wayland-client xcb libudev; do
            pkg-config --exists "$lib" 2>/dev/null || missing="$missing $lib"
        done
        if [ -n "$missing" ]; then
            warn "Missing Linux build libraries:$missing"
            if [ -f /etc/NIXOS ]; then
                warn "shell.nix should provide them; check that it evaluates: nix-shell --run true"
            elif command -v apt-get >/dev/null 2>&1; then
                warn "Install them: sudo apt install build-essential pkg-config clang cmake libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libfontconfig1-dev libfreetype-dev libx11-xcb-dev libudev-dev libvulkan1 mesa-vulkan-drivers libgl1-mesa-dev libegl1-mesa-dev"
            elif command -v dnf >/dev/null 2>&1; then
                warn "Install them: sudo dnf install gcc gcc-c++ clang cmake pkgconf libxkbcommon-devel libxkbcommon-x11-devel wayland-devel fontconfig-devel freetype-devel libxcb-devel systemd-devel vulkan-loader mesa-libGL-devel mesa-libEGL-devel"
            else
                warn "Install the development packages for them (README.md lists the Debian and Fedora names)."
            fi
            die "Linux build libraries are missing (see above)."
        fi ;;
    windows)
        # The MSVC toolchain needs link.exe from Visual Studio Build Tools. rustc
        # finds it through the VS installer, so a plain PATH check is not enough:
        # ask vswhere, which the installer always ships.
        host="$(rustc -vV | sed -n 's/^host: //p')"
        if [[ "$host" == *-msvc ]] && ! command -v link.exe >/dev/null 2>&1; then
            pf86="$(printenv 'ProgramFiles(x86)' 2>/dev/null || true)"
            [ -n "$pf86" ] || pf86='C:\Program Files (x86)'
            vswhere="${pf86//\\//}/Microsoft Visual Studio/Installer/vswhere.exe"
            if command -v cygpath >/dev/null 2>&1; then
                vswhere="$(cygpath -u "$vswhere")"
            fi
            msvc=''
            if [ -x "$vswhere" ]; then
                msvc="$("$vswhere" -latest -products '*' -requiresAny \
                    -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 \
                    -requires Microsoft.VisualStudio.Component.VC.Tools.ARM64 \
                    -property installationPath 2>/dev/null || true)"
            fi
            [ -n "$msvc" ] || die "The MSVC build tools are missing. Install Visual Studio Build Tools with the 'Desktop development with C++' workload from https://visualstudio.microsoft.com/visual-cpp-build-tools/ and run this again."
        fi ;;
esac

# --- update and clean --------------------------------------------------------
if $PULL; then
    say "Pulling the latest main"
    git pull --ff-only
fi

if $CLEAN; then
    if [ -d "$DATA_DIR" ]; then
        warn "This deletes $DATA_DIR_SHOWN (saved sessions, vault, host keys, clips, logs)."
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
printf "${GREEN}==>${NC} Data: %s\n" "$DATA_DIR_SHOWN"
printf "${GREEN}==>${NC} Logs: ./terminal-dev.sh --logs   Quit the app to return here.\n"
if [ "$OS" = macos ]; then
    # Run from inside a minimal app bundle so the Dock and the app switcher
    # show the NetStacks icon. The binary is hard-linked in (no extra disk),
    # and its output still comes to this terminal.
    cargo build --profile "$PROFILE" ${FEATURES[@]+"${FEATURES[@]}"}
    built="${CARGO_TARGET_DIR:-target}/$PROFILE"
    app="$built/NetStacks Native.app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp assets/icons/netstacks.icns "$app/Contents/Resources/"
    cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>NetStacks Native</string>
  <key>CFBundleIdentifier</key><string>com.netstacks.native.dev</string>
  <key>CFBundleExecutable</key><string>netstacks-native</string>
  <key>CFBundleIconFile</key><string>netstacks</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
    ln -f "$built/netstacks-native" "$app/Contents/MacOS/netstacks-native"
    exec "$app/Contents/MacOS/netstacks-native"
fi
if [ "$OS" = linux ]; then
    # The window names itself netstacks-native (its Wayland app_id and X11
    # class); the desktop finds the icon through a .desktop entry of that
    # name. Install a user-level one that points at this checkout, so the
    # panel, dock and app switcher show the NetStacks icon and the launcher
    # starts this script. Rewritten only when it changes.
    entry_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    entry="$entry_dir/netstacks-native.desktop"
    here="$(pwd)"
    wanted="$(sed -e "s|^Exec=.*|Exec=\"$here/terminal-dev.sh\"|" -e "s|^Icon=.*|Icon=$here/assets/icons/netstacks.png|" assets/icons/netstacks-native.desktop)"
    if [ "$(cat "$entry" 2>/dev/null)" != "$wanted" ]; then
        mkdir -p "$entry_dir"
        printf '%s\n' "$wanted" > "$entry"
        say "Installed the desktop entry (icon): $entry"
    fi
fi
[ -n "${NSN_LOGIN_SHELL:-}" ] && export SHELL="$NSN_LOGIN_SHELL"
exec cargo run --profile "$PROFILE" ${FEATURES[@]+"${FEATURES[@]}"}
