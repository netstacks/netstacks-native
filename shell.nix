# Linux build environment for NixOS (TorqOS included): the system libraries the
# GPUI build and the serial backend link or load, which NixOS does not put on a
# global search path.
# ./terminal-dev.sh enters this shell by itself; `nix-shell` enters it by hand.
# Rust is not provided here: rustup's pinned toolchain (rust-toolchain.toml)
# is used, as on every other platform.
{ pkgs ? import <nixpkgs> { } }:
pkgs.mkShell {
  nativeBuildInputs = with pkgs; [ pkg-config clang cmake ];
  buildInputs = with pkgs; [
    fontconfig
    freetype
    libxkbcommon
    wayland
    # Current nixpkgs renamed these to the top level and warns on the old
    # xorg.* names; older channels only have the old names.
    (pkgs.libx11 or pkgs.xorg.libX11)
    (pkgs.libxcb or pkgs.xorg.libxcb)
    vulkan-loader
    libGL
    mesa
    # serialport enumerates serial devices through libudev on Linux.
    udev
  ];
  # GPUI opens these with dlopen at run time, so the linker never records them
  # and the shell has to say where they are.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    mesa
    fontconfig
    freetype
  ]);
  # NixOS publishes the machine's GPU drivers under /run/opengl-driver, but they
  # are built against the running system's glibc. When this channel is older
  # than the system (TorqOS tracks ahead of it), those drivers want a newer
  # glibc than the one a binary from this shell is linked to, the Vulkan loader
  # cannot load any of them, and GPUI quits with "No GPU adapters found". Point
  # the loader at this channel's own mesa, which does match: it drives the same
  # kernel modules through the same stable ioctl interface.
  VK_DRIVER_FILES = "${pkgs.mesa}/share/vulkan/icd.d";
}
