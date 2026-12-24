# The formatters, which treefmt runs over the tree.
_: {
  perSystem =
    { rustToolchain, haskellPackages, ... }:
    {
      treefmt = {
        projectRootFile = "flake.nix";
        programs = {
          rustfmt = {
            enable = true;
            package = rustToolchain;
          };
          fourmolu = {
            enable = true;
            package = haskellPackages.fourmolu;
          };
          cabal-gild = {
            enable = true;
            package = haskellPackages.cabal-gild;
          };
          nixfmt.enable = true;
        };
      };
    };
}
