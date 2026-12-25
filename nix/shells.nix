# The dev shells.
_: {
  perSystem =
    {
      config,
      pkgs,
      lib,
      rustToolchain,
      compositorLibs,
      haskellPackages,
      ghcWithDeps,
      checkFastTools,
      ...
    }:
    let
      # The toolchain of rust-toolchain.toml with LLVM's coverage tools,
      # which `cargo llvm-cov` runs. The override replaces the components,
      # so it lists the file's own again. The builds and checks keep the
      # toolchain without them.
      devRustToolchain = rustToolchain.override {
        extensions = (lib.importTOML ../rust-toolchain.toml).toolchain.components ++ [
          "llvm-tools-preview"
        ];
      };
      # Libraries the nested backend loads at run time: winit's X11 and
      # Wayland clients, and EGL. EGL runs on Mesa from nixpkgs, because a
      # Nix binary cannot load the host's driver libraries; on a host
      # whose GPU Mesa does not drive, that is software rendering.
      nestedRuntimeLibs = [
        pkgs.libGL
        pkgs.libxkbcommon
        pkgs.wayland
        pkgs.libx11
        pkgs.libxcursor
        pkgs.libxrandr
        pkgs.libxi
        pkgs.libxcb
      ];
    in
    {
      # Just enough to mutate xtask, the check engine, its test support
      # and the test assertions: CI's pull request runs use it, so they
      # skip the dev shell's editors and Haskell tools.
      devShells = {
        mutants = pkgs.mkShell {
          packages = [
            rustToolchain
            pkgs.cargo-mutants
            pkgs.cargo-nextest
            pkgs.git
          ];
        };

        default = pkgs.mkShell {
          inputsFrom = [ config.pre-commit.devShell ];
          buildInputs = compositorLibs;
          LD_LIBRARY_PATH = lib.makeLibraryPath nestedRuntimeLibs;
          __EGL_VENDOR_LIBRARY_FILENAMES = "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json";
          packages = [
            # First, so it comes before the GHC that the Haskell tools pull
            # in.
            ghcWithDeps

            devRustToolchain
            pkgs.cargo-nextest
            pkgs.cargo-llvm-cov
            # setpriv, which the compositor tests' fake WMs run under.
            pkgs.util-linux
            pkgs.cargo-deny
            pkgs.cargo-insta
            pkgs.cargo-mutants

            pkgs.cabal-install
            haskellPackages.haskell-language-server
            haskellPackages.fourmolu
            haskellPackages.hlint
            haskellPackages.cabal-gild

            # Reads cargo's metadata in `just nested`.
            pkgs.jq

            # Merges the fragments in changelog.d/ into CHANGELOG.md.
            pkgs.python3Packages.towncrier

            pkgs.nixfmt
            pkgs.deadnix
            pkgs.statix
          ]
          # GHC comes first in the list above, with the package's dependencies.
          ++ lib.remove haskellPackages.ghc checkFastTools;
          shellHook = config.pre-commit.installationScript;
        };

        # mermaid-cli is large, so the docs tools stay out of the default
        # shell.
        docs = pkgs.mkShell {
          packages = [
            pkgs.mdbook
            pkgs.mermaid-cli
          ];
        };
      };
    };
}
