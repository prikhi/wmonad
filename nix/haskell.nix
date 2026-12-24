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

      # The example config builds against the library, as a user's copy
      # of it would, so the file to copy never falls behind the API.
      wmonad-example-minimal =
        pkgs.runCommand "wmonad-example-minimal"
          {
            nativeBuildInputs = [ (haskellPackages.ghcWithPackages (p: [ p.wmonad ])) ];
          }
          ''
            ghc -threaded -outputdir build -o wmonad ${../examples/minimal/wmonad.hs}
            touch $out
          '';
    in
    {
      _module.args = {
        inherit haskellPackages ghcWithDeps;
      };

      packages = {
        inherit (haskellPackages) wmonad;
      };

      checks = {
        # Building a package runs its test suite.
        inherit (haskellPackages) wmonad;
        inherit wmonad-example-minimal;
      };
    };
}
