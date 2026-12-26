# The Haskell package set with the wmonad package in it, and the builds
# against it.
_: {
  perSystem =
    { pkgs, lib, ... }:
    let
      # The Haskell package set with the wmonad package in it. Its build
      # adds -Werror, which the cabal file never sets.
      haskellPackages = pkgs.haskellPackages.extend (
        hself: hsuper: {
          # The model's never-empty map is written by hand, because the
          # strict one in nonempty-containers came in 0.4 and neither
          # nixpkgs nor Stackage LTS has that yet. The assertion fails
          # once this pin has it: then swap the module for the library.
          wmonad =
            assert lib.assertMsg (lib.versionOlder hsuper.nonempty-containers.version "0.4")
              "nixpkgs now has nonempty-containers ${hsuper.nonempty-containers.version}: replace WMonad.Core.NonEmptyMap with Data.Map.NonEmpty.Strict, then delete this assertion from nix/haskell.nix";
            # doBenchmark builds the benchmarks, so they keep compiling.
            # After the tests, each benchmark runs once, with no target
            # spread (`--stdev Infinity`), so one that cannot run fails the
            # build; its times mean nothing here.
            pkgs.haskell.lib.compose.overrideCabal
              (drv: {
                postCheck = (drv.postCheck or "") + ''
                  ./Setup bench wmonad-bench --benchmark-options='--stdev Infinity'
                '';
              })
              (
                pkgs.haskell.lib.compose.doBenchmark (
                  pkgs.haskell.lib.compose.appendConfigureFlag "--ghc-option=-Werror" (
                    hself.callCabal2nix "wmonad" ../haskell/wmonad { }
                  )
                )
              );
        }
      );

      # GHC with the wmonad package's dependencies, so cabal builds from
      # Nix and needs no Hackage download.
      ghcWithDeps = haskellPackages.ghcWithPackages (
        _:
        with haskellPackages.wmonad.getCabalDeps;
        libraryHaskellDepends ++ executableHaskellDepends ++ testHaskellDepends ++ benchmarkHaskellDepends
      );

      # GHC with the wmonad library, and the wmonad front door beside it:
      # what `just nested` runs, so the front door's plain ghc route finds
      # the library with nothing installed (#594).
      wmonad-trial = haskellPackages.ghcWithPackages (p: [ p.wmonad ]);

      # The example config builds through the front door against the
      # library, as `just nested` builds a config, so the file to copy
      # never falls behind the API.
      wmonad-example-minimal =
        pkgs.runCommand "wmonad-example-minimal"
          {
            nativeBuildInputs = [ wmonad-trial ];
          }
          ''
            export HOME=$TMPDIR/home XDG_STATE_HOME=$TMPDIR/state
            WMONAD_CONFIG_DIR=${../examples/minimal} wmonad build
            test -x "$XDG_STATE_HOME/wmonad/generations/1/wmonad"
            touch $out
          '';
    in
    {
      _module.args = {
        inherit haskellPackages ghcWithDeps wmonad-trial;
      };

      packages = {
        inherit (haskellPackages) wmonad;
        inherit wmonad-trial;
      };

      checks = {
        # Building a package runs its test suite.
        inherit (haskellPackages) wmonad;
        inherit wmonad-example-minimal;
      };
    };
}
