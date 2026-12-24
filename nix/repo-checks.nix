# The repository checks that read the tree as a whole: copies, the docs,
# the generated codecs, the crates' `unsafe` and the lint settings.
_: {
  perSystem =
    {
      pkgs,
      lib,
      inputs',
      rustToolchain,
      craneLib,
      craneArgs,
      xtask,
      haskellPackages,
      ...
    }:
    let
      # No code is copied, and no comment switches the copy detector off
      # (ADR 0036, checks/copies), in the tracked files as the flake sees
      # them.
      wmonad-copies =
        pkgs.runCommand "wmonad-copies"
          {
            nativeBuildInputs = [
              inputs'.jscpd.packages.jscpd
              pkgs.bash
            ];
          }
          ''
            cd ${../.}
            bash checks/copies
            touch $out
          '';

      # The docs meet their plain-language standard, and the Haskell in
      # the docs for people matches snippet files that typecheck.
      wmonad-xtask-docs =
        pkgs.runCommand "wmonad-xtask-docs"
          {
            src = lib.fileset.toSource {
              root = ../.;
              fileset = lib.fileset.unions [
                ../docs
                ../README.md
                ../AGENTS.md
              ];
            };
            nativeBuildInputs = [ haskellPackages.ghc ];
          }
          ''
            cd $src
            ${xtask}/bin/xtask prose . README.md AGENTS.md $(find docs -name '*.md')
            ${xtask}/bin/xtask doc-snippets .
            touch $out
          '';

      # The committed codecs are what `xtask gen` writes from the schemas:
      # generating them again with the same formatters changes nothing.
      # It reads the whole tracked tree, so no list of the generator's
      # folders can fall behind the generator.
      wmonad-gen =
        pkgs.runCommand "wmonad-gen"
          {
            src = lib.fileset.toSource {
              root = ../.;
              fileset = ../.;
            };
            nativeBuildInputs = [
              rustToolchain
              haskellPackages.fourmolu
            ];
          }
          ''
            cp -r $src work && chmod -R u+w work && cd work
            ${xtask}/bin/xtask gen
            if ! diff -r $src .; then
              echo "The committed codecs differ from what \`just gen\` writes: run it and commit the result."
              exit 1
            fi
            touch $out
          '';

      # cargo-geiger's count of the `unsafe` in every crate each
      # workspace crate builds with, one `<crate>.json` per crate. It
      # reads crane's stand-in sources, so only a manifest or the lock
      # file change it.
      unsafe-reports = craneLib.mkCargoDerivation (
        craneArgs
        // {
          pname = "wmonad-unsafe-reports";
          src = craneLib.mkDummySrc craneArgs;
          cargoArtifacts = null;
          doInstallCargoArtifacts = false;
          nativeBuildInputs = [ pkgs.cargo-geiger ];
          buildPhaseCargoCommand = ''
            mkdir -p $out
            for manifest in crates/*/Cargo.toml; do
              name=$(basename "$(dirname "$manifest")")
              cargo geiger --manifest-path "$PWD/$manifest" --offline \
                --output-format Json >"$out/$name.json"
            done
          '';
          installPhaseCommand = "";
        }
      );

      # A shipped crate's direct dependencies contain no `unsafe` unless
      # docs/agents/rust.md lists them (`xtask check unsafe-crates`).
      wmonad-unsafe-crates =
        pkgs.runCommand "wmonad-unsafe-crates"
          {
            src = lib.fileset.toSource {
              root = ../.;
              fileset = lib.fileset.unions [
                (lib.fileset.fileFilter (file: file.name == "Cargo.toml") ../crates)
                ../docs/agents/rust.md
              ];
            };
          }
          ''
            cd $src
            ${xtask}/bin/xtask check unsafe-crates --reports ${unsafe-reports}
            touch $out
          '';

      # The lint settings' table tests, from a root that holds the
      # settings, then `script`.
      lintTable =
        name: script:
        pkgs.runCommand name
          {
            nativeBuildInputs = [
              pkgs.bash
              pkgs.git
              haskellPackages.ghc
              haskellPackages.hlint
              rustToolchain
              pkgs.cargo-deny
              inputs'.jscpd.packages.jscpd
            ];
          }
          ''
            cp -r ${../checks} checks && chmod -R u+w checks
            # The lint settings the table tests read from the root.
            cp ${../Cargo.toml} Cargo.toml && cp ${../clippy.toml} clippy.toml
            cp ${../deny.toml} deny.toml
            cp ${../.hlint.yaml} .hlint.yaml
            cp ${../.jscpd.json} .jscpd.json
            ${script}
            touch $out
          '';

      # The mutation run that turns each lint setting off, so a setting no
      # test needs fails. CI builds it on master, and on a pull request
      # when `xtask lint-settings-changed` says yes.
      lint-mutants = lintTable "lint-mutants" "${xtask}/bin/xtask mutate-configs .";
    in
    {
      packages = {
        inherit lint-mutants;
      };

      checks = {
        inherit
          wmonad-gen
          wmonad-copies
          wmonad-unsafe-crates
          wmonad-xtask-docs
          ;

        # The table tests of the lint settings.
        check-scripts = lintTable "check-scripts" "bash checks/test-checks";
      };
    };
}
