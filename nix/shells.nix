# The dev shells.
_: {
  perSystem =
    {
      config,
      pkgs,
      lib,
      rustToolchain,
      craneLib,
      craneArgs,
      compositorLibs,
      nestedRuntimeLibs,
      mesaEglVendor,
      xkbKeysymsHeader,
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
    in
    {
      # Just enough to mutate xtask, the check engine, its test support
      # and the test assertions: CI's pull request runs use it, so they
      # skip the dev shell's editors and Haskell tools. Its cargo never
      # reaches the network: it reads the crates the flake vendors for its
      # checks, through a cargo home whose config replaces crates.io and
      # each git source with them. They are store paths, which CI's store
      # cache keeps.
      devShells = {
        mutants = pkgs.mkShell {
          packages = [
            rustToolchain
            pkgs.cargo-mutants
            pkgs.cargo-nextest
            pkgs.git
          ];
          CARGO_NET_OFFLINE = "true";
          shellHook = ''
            export CARGO_HOME="''${TMPDIR:-/tmp}/wmonad-mutants-cargo-home"
            mkdir -p "$CARGO_HOME"
            ln -sfn ${craneLib.vendorCargoDeps craneArgs}/config.toml "$CARGO_HOME/config.toml"
          '';
        };

        default = pkgs.mkShell {
          inputsFrom = [ config.pre-commit.devShell ];
          buildInputs = compositorLibs;
          LD_LIBRARY_PATH = lib.makeLibraryPath nestedRuntimeLibs;
          __EGL_VENDOR_LIBRARY_FILENAMES = mesaEglVendor;
          # The keysym header that `just gen` reads.
          WMONAD_XKB_KEYSYMS = xkbKeysymsHeader;
          packages = [
            # First, so it comes before the GHC that the Haskell tools pull
            # in.
            ghcWithDeps

            devRustToolchain
            pkgs.cargo-nextest
            pkgs.cargo-llvm-cov
            # setpriv, which the compositor tests' fake WMs run under.
            pkgs.util-linux
            # The virtual X server the nested compositor's test draws on.
            pkgs.xvfb
            pkgs.cargo-deny
            pkgs.cargo-insta
            pkgs.cargo-mutants

            pkgs.cabal-install
            haskellPackages.haskell-language-server
            haskellPackages.fourmolu
            haskellPackages.hlint
            haskellPackages.cabal-gild
            # The per-line Haskell report of `just coverage`.
            haskellPackages.hpc-codecov

            # Reads cargo's metadata in `just nested`, `just log` and `just msg`.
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
