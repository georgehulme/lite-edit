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
            libx11
            libxcb
          ];
        in
        {
          default = pkgs.mkShell {
            nativeBuildInputs = [ pkgs.pkg-config ];
            buildInputs = libs;
            shellHook = ''
              # GPUI loads Vulkan, Wayland and xkbcommon at runtime.
              export LD_LIBRARY_PATH="${pkgs.lib.makeLibraryPath libs}''${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"

              # WSL: Mesa's D3D12 driver gives hardware OpenGL. It needs the host GPU libraries
              # and, on some machines, the adapter name (e.g. MESA_D3D12_DEFAULT_ADAPTER_NAME=NVIDIA);
              # without one it falls back to llvmpipe (software).
              if [ -d /usr/lib/wsl/lib ]; then
                export LD_LIBRARY_PATH="$LD_LIBRARY_PATH:/usr/lib/wsl/lib"
                if [ -n "''${MESA_D3D12_DEFAULT_ADAPTER_NAME:-}" ]; then
                  export GALLIUM_DRIVER="''${GALLIUM_DRIVER:-d3d12}"
                fi
              fi
            '';
          };
        }
      );
    };
}
