{
  description = "lite-edit development shell";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs =
    { nixpkgs, ... }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
      ];
      forEachSystem = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
    in
    {
      # Provides the native libraries GPUI and the renderer need. The Rust toolchain is
      # deliberately not pinned here: use the one on your PATH (rustup).
      devShells = forEachSystem (
        pkgs:
        let
          libs = with pkgs; [
            fontconfig
            freetype
            libGL
            libxkbcommon
            vulkan-loader
            wayland
            xorg.libX11
            xorg.libxcb
          ];
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = libs;
            # GPUI loads Vulkan, Wayland and xkbcommon at runtime.
            LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath libs;
          };
        }
      );
    };
}
