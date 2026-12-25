# The git hooks, and the tools `just check-fast` runs.
_: {
  perSystem =
    {
      config,
      pkgs,
      lib,
      inputs',
      rustToolchain,
      workspaceLock,
      haskellPackages,
      ghcWithDeps,
      ...
    }:
    let
      rustPlatform = pkgs.makeRustPlatform {
        cargo = rustToolchain;
        rustc = rustToolchain;
      };

      # Run an xtask check from a git hook, built from the working tree.
      xtaskHook =
        check:
        toString (
          pkgs.writeShellScript "xtask-${lib.replaceStrings [ " " ] [ "-" ] check}" ''
            export PATH=${lib.makeBinPath checkFastTools}:$PATH
            exec cargo run -q --locked -p xtask -- ${check} "$@"
          ''
        );

      # The tools `just check-fast` runs: the dev shell holds them, and
      # the commit hooks that run xtask put them on their PATH, so those
      # work outside the dev shell too.
      checkFastTools = [
        pkgs.just
        config.treefmt.build.wrapper
        pkgs.markdownlint-cli2
        pkgs.typos
        pkgs.git
        ghcWithDeps
        pkgs.cabal-install
        haskellPackages.hlint
        pkgs.ast-grep
        rustToolchain
        pkgs.cargo-deny
        pkgs.cargo-geiger
        pkgs.cargo-mutants
        pkgs.cargo-nextest
        inputs'.jscpd.packages.jscpd
      ];
      # One hook per entry that the check registry lists in checks.json
      # (`xtask check --write-hooks`, ADR 0037). The kind decides how prek
      # calls it: a Files check gets the staged files in its scope, a Tree
      # check runs once when one of them is staged, a Message check gets
      # the commit message.
      hookOfKind = {
        files = { };
        tree.pass_filenames = false;
        message.stages = [ "commit-msg" ];
      };
      registryHook =
        entry:
        {
          enable = true;
          name = entry.description;
          entry = xtaskHook "check ${entry.name}";
        }
        // lib.optionalAttrs (entry.files != null) { inherit (entry) files; }
        // lib.optionalAttrs (entry.exclude != null) { excludes = [ entry.exclude ]; }
        // hookOfKind.${entry.kind}
          or (throw "nix/checks.json: ${entry.name} is a ${entry.kind} check, which no hook runs");
      registryHooks = lib.listToAttrs (
        map (entry: lib.nameValuePair entry.name (registryHook entry)) (lib.importJSON ./checks.json)
      );
      # The hooks of tools outside the registry, which git-hooks.nix
      # provides or which run a whole recipe.
      handWrittenHooks = {
        treefmt = {
          enable = true;
          package = config.treefmt.build.wrapper;
        };
        hlint = {
          enable = true;
          package = haskellPackages.hlint;
        };
        deadnix.enable = true;
        statix.enable = true;
        actionlint.enable = true;
        markdownlint-cli2 = {
          enable = true;
          name = "markdownlint-cli2";
          entry = lib.getExe pkgs.markdownlint-cli2;
          files = "\\.md$";
        };
        typos = {
          enable = true;
          excludes = [ "^COPYING$" ];
        };
        check-fast = {
          enable = true;
          name = "just check-fast";
          # The branch's dev shell as it is at the push, not as it was when
          # this hook was installed, so a merge that changes the tools takes
          # effect at once.
          entry = toString (
            pkgs.writeShellScript "pre-push-check-fast" ''
              exec nix develop --command just check-fast
            ''
          );
          pass_filenames = false;
          always_run = true;
          stages = [ "pre-push" ];
        };
      };
    in
    {
      _module.args = {
        inherit checkFastTools;
      };

      # The hooks that run xtask build it in CI's sandbox from the
      # vendored crates.
      pre-commit.settings.settings.rust.check.cargoDeps = rustPlatform.importCargoLock workspaceLock;

      pre-commit.settings.hooks =
        let
          clashes = lib.attrNames (lib.intersectAttrs registryHooks handWrittenHooks);
        in
        assert lib.assertMsg (clashes == [ ])
          "nix/hooks.nix: a hand-written hook has the name of a registry entry: ${lib.concatStringsSep ", " clashes}. Rename the hook, or drop it and let the registry's entry run.";
        registryHooks // handWrittenHooks;
    };
}
