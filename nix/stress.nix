# The stress list: the tests a pull request adds or changes, which the Rust
# and Haskell test builds run many times over after their normal run
# (docs/agents/testing.md, "Stress runs"). It comes from the flake input
# stress-tests: nix/stress-tests, which lists none, unless CI overrides it.
{ inputs, ... }:
{
  perSystem =
    { lib, ... }:
    let
      entries = lib.filter (line: line != "" && !lib.hasPrefix "#" line) (
        lib.splitString "\n" (builtins.readFile inputs.stress-tests)
      );
      known = line: lib.hasPrefix "rust " line || lib.hasPrefix "haskell " line;
      of = kind: map (lib.removePrefix "${kind} ") (lib.filter (lib.hasPrefix "${kind} ") entries);
    in
    {
      _module.args.stressTests =
        assert lib.assertMsg (lib.all known entries)
          "the stress list holds a line that starts with neither 'rust ' nor 'haskell ': ${
            lib.concatStringsSep ", " (lib.filter (line: !known line) entries)
          }";
        {
          rust = of "rust";
          haskell = of "haskell";
          # The runs of each test, and the loop's cap in seconds.
          runs = 30;
          capSeconds = 120;
        };
    };
}
