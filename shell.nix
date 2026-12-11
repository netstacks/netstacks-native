# Linux build environment for NixOS (TorqOS included): the system libraries the
# GPUI build links or loads, which NixOS does not put on a global search path.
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
    xorg.libX11
    xorg.libxcb
    vulkan-loader
    libGL
  ];
  # GPUI opens these with dlopen at run time, so the linker never records them
  # and the shell has to say where they are.
  LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath (with pkgs; [
    wayland
    libxkbcommon
    vulkan-loader
    libGL
    fontconfig
    freetype
  ]);
}
