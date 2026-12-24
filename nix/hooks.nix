# The git hooks, and the tools the pre-push hook's `just check-fast`
# runs.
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

      # The tools `just check-fast` runs, so the pre-push hook works
      # outside the dev shell too.
      checkFastTools = [
        pkgs.just
        config.treefmt.build.wrapper
        pkgs.markdownlint-cli2
        pkgs.typos
        pkgs.git
        ghcWithDeps
        pkgs.cabal-install
        haskellPackages.hlint
        rustToolchain
        pkgs.cargo-deny
        pkgs.cargo-geiger
        pkgs.cargo-mutants
        pkgs.cargo-nextest
        inputs'.jscpd.packages.jscpd
      ];
    in
    {
      _module.args = {
        inherit checkFastTools;
      };

      # The hooks that run xtask build it in CI's sandbox from the
      # vendored crates.
      pre-commit.settings.settings.rust.check.cargoDeps = rustPlatform.importCargoLock workspaceLock;

      pre-commit.settings.hooks = {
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
        commit-msg = {
          enable = true;
          name = "commit message";
          entry = xtaskHook "commit-msg";
          stages = [ "commit-msg" ];
        };
        prose = {
          enable = true;
          name = "plain-language prose";
          entry = xtaskHook "prose .";
          files = "\\.md$";
        };
        rule-history = {
          enable = true;
          name = "no history in rule files";
          entry = xtaskHook "rule-history";
          files = "^(AGENTS\\.md|docs/agents/.*\\.md)$";
        };
        adr = {
          enable = true;
          name = "ADR shape";
          entry = xtaskHook "adr";
          files = "^docs/adr/[0-9].*\\.md$";
        };
        property-caps = {
          enable = true;
          name = "property case caps";
          entry = xtaskHook "property-caps";
          files = "\\.(rs|hs)$";
        };
        unsafe-placement = {
          enable = true;
          name = "unsafe only in wmonad-backend";
          entry = xtaskHook "unsafe-placement";
          files = "^crates/";
          pass_filenames = false;
        };
        agent-files = {
          enable = true;
          name = "agent rule file lengths";
          entry = xtaskHook "agent-files";
          files = "^(AGENTS\\.md|CLAUDE\\.md|docs/agents/)";
          pass_filenames = false;
        };
        core-reexports = {
          enable = true;
          name = "the core stays private";
          entry = xtaskHook "core-reexports";
          files = "^haskell/wmonad/";
          pass_filenames = false;
        };
        internal-fences = {
          enable = true;
          name = "every Internal tree has its hlint fence";
          entry = xtaskHook "internal-fences";
          files = "^(haskell/|\\.hlint\\.yaml$)";
          pass_filenames = false;
        };
        no-em-dash = {
          enable = true;
          name = "no em-dashes in Markdown";
          entry = xtaskHook "no-em-dash";
          files = "\\.md$";
        };
        log-targets = {
          enable = true;
          name = "no log targets written by hand";
          entry = xtaskHook "log-targets";
          files = "^crates/.*\\.rs$";
        };
        console-places = {
          enable = true;
          name = "stdout and stderr only from console modules";
          entry = xtaskHook "console-places";
          files = "^crates/.*\\.rs$";
        };
        no-sleep = {
          enable = true;
          name = "no sleeps in tests";
          entry = xtaskHook "no-sleep";
          files = "^(crates|haskell)/";
        };
        hlint-core = {
          enable = true;
          name = "hlint: no clock or random source in the core";
          entry = "${lib.getExe haskellPackages.hlint} --hint=${../checks/hlint-core.yaml}";
          files = "^haskell/wmonad/core/.*\\.hs$";
        };
        hlint-runtime = {
          enable = true;
          name = "hlint: runtime threads through effectful";
          entry = "${lib.getExe haskellPackages.hlint} --hint=${../checks/hlint-runtime.yaml}";
          files = "^haskell/wmonad/runtime/.*\\.hs$";
        };
        check-fast = {
          enable = true;
          name = "just check-fast";
          entry = toString (
            pkgs.writeShellScript "pre-push-check-fast" ''
              export PATH=${lib.makeBinPath checkFastTools}:$PATH
              exec just check-fast
            ''
          );
          pass_filenames = false;
          always_run = true;
          stages = [ "pre-push" ];
        };
      };
    };
}
