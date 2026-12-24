{
  description = "wmonad: a Haskell-configured Wayland tiling window manager";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
    flake-parts = {
      url = "github:hercules-ci/flake-parts";
      inputs.nixpkgs-lib.follows = "nixpkgs";
    };
    rust-overlay = {
      url = "github:oxalica/rust-overlay";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    treefmt-nix = {
      url = "github:numtide/treefmt-nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    git-hooks = {
      url = "github:cachix/git-hooks.nix";
      inputs.nixpkgs.follows = "nixpkgs";
    };
    # Builds the Cargo workspace in steps Nix caches one by one. A build
    # tool only: nothing of it ships.
    crane.url = "github:ipetkov/crane";
    # Finds copied code in the Rust and the Haskell (ADR 0036). A check
    # tool only: nothing of it ships. It brings its own Rust toolchain, so
    # a bump of ours does not rebuild it.
    jscpd = {
      url = "github:kucherenko/jscpd/v5.4.4";
      inputs.nixpkgs.follows = "nixpkgs";
      inputs.crane.follows = "crane";
    };
  };

  outputs =
    inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [ "x86_64-linux" ];

      imports = [
        inputs.treefmt-nix.flakeModule
        inputs.git-hooks.flakeModule
      ];

      perSystem =
        {
          config,
          pkgs,
          lib,
          system,
          inputs',
          ...
        }:
        let
          rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ./rust-toolchain.toml;
          # The workspace's locked crates, for every build from Nix.
          workspaceLock = {
            lockFile = ./Cargo.lock;
            outputHashes."smithay-0.7.0" = "sha256-19kKXUdS/dTRBUkJJoyauS6znT0I7uQcozA5VeNTyo8=";
          };

          rustPlatform = pkgs.makeRustPlatform {
            cargo = rustToolchain;
            rustc = rustToolchain;
          };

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
                  "nixpkgs now has nonempty-containers ${hsuper.nonempty-containers.version}: replace WMonad.Core.NonEmptyMap with Data.Map.NonEmpty.Strict, then delete this assertion from flake.nix";
                pkgs.haskell.lib.compose.appendConfigureFlag "--ghc-option=-Werror" (
                  hself.callCabal2nix "wmonad" ./haskell/wmonad { }
                );
            }
          );

          # Libraries the compositor links against.
          compositorLibs = [ pkgs.libxkbcommon ];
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

          # The Cargo workspace's sources, for every Rust build below.
          rustSrc = lib.fileset.unions [
            ./Cargo.toml
            ./Cargo.lock
            ./clippy.toml
            ./crates
            ./.config/nextest.toml
            # The codec generator's tests read the protocol schema.
            ./protocol
          ];

          # Cargo builds through crane: the dependencies are built once per
          # Cargo.lock change, in the dev profile that `cargo test`, `cargo
          # run` and cargo-mutants use, and every Rust check starts from them.
          craneLib = (inputs.crane.mkLib pkgs).overrideToolchain rustToolchain;
          craneArgs = {
            pname = "wmonad-crates";
            version = "0.0.0";
            src = lib.fileset.toSource {
              root = ./.;
              fileset = rustSrc;
            };
            strictDeps = true;
            buildInputs = compositorLibs;
            cargoExtraArgs = "--workspace --locked";
            CARGO_PROFILE = "dev";
          };
          cargoArtifacts = craneLib.buildDepsOnly craneArgs;
          # A check's own build output is only a pass, so it stores no target
          # directory.
          craneCheckArgs = craneArgs // {
            inherit cargoArtifacts;
            doInstallCargoArtifacts = false;
          };

          # The workspace's tests, with the committed lock file. A run that
          # finds no test fails.
          wmonad-crates = craneLib.cargoNextest (
            craneCheckArgs
            // {
              # The xtask checks' tests make git repositories, and the fake
              # WMs run under util-linux's setpriv.
              nativeCheckInputs = [
                pkgs.git
                pkgs.util-linux
              ];
              # winit turns on wayland-client's run-time loading of
              # libwayland-client, which the headless tests' client uses.
              preCheck = ''
                export LD_LIBRARY_PATH=${lib.makeLibraryPath [ pkgs.wayland ]}
              '';
            }
          );

          # The examples in the crates' doc comments, which nextest does not
          # run: one that stops compiling fails, and so does a
          # `compile_fail` one that compiles.
          wmonad-doc-tests = craneLib.cargoDocTest craneCheckArgs;

          # Licenses, banned crates and sources of the shipped dependencies
          # (deny.toml), checked offline against the vendored crates.
          wmonad-deny = craneLib.cargoDeny (
            craneArgs
            // {
              pname = "wmonad";
              src = lib.fileset.toSource {
                root = ./.;
                fileset = lib.fileset.unions [
                  rustSrc
                  ./deny.toml
                ];
              };
              cargoExtraArgs = "";
            }
          );

          # The repository checks alone, for CI steps outside the flake
          # checks and for the check-scripts check.
          xtask = craneLib.buildPackage (
            craneArgs
            // {
              inherit cargoArtifacts;
              pname = "xtask";
              cargoExtraArgs = "--locked -p xtask";
              doCheck = false;
            }
          );

          # Mutation run over the xtask checks, their engine and the test
          # assertions (ADR 0037): a mutant no test catches is code whose
          # tests cannot fail. CI builds it on master; a pull
          # request mutates only its own lines (.github/workflows/ci.yml). It
          # mutates in place, so each build reuses the target directory and
          # its dependencies.
          wmonad-xtask-mutants = craneLib.mkCargoDerivation (
            craneCheckArgs
            // {
              pname = "wmonad-xtask-mutants";
              # Each mutant recompiles xtask. Crane turns incremental builds
              # off; on, each rebuild redoes only what the mutant changed.
              CARGO_BUILD_INCREMENTAL = "true";
              nativeBuildInputs = [
                pkgs.cargo-mutants
                pkgs.cargo-nextest
                pkgs.git
              ];
              buildPhaseCargoCommand = ''
                cargo mutants -p xtask -p check-engine -p check-engine-test-support -p test-assert --test-package xtask --test-package check-engine --test-package check-engine-test-support --test-package test-assert --test-tool nextest --in-place
              '';
            }
          );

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
                cd ${./.}
                bash checks/copies
                touch $out
              '';

          # The docs meet their plain-language standard, and the Haskell in
          # the docs for people matches snippet files that typecheck.
          wmonad-xtask-docs =
            pkgs.runCommand "wmonad-xtask-docs"
              {
                src = lib.fileset.toSource {
                  root = ./.;
                  fileset = lib.fileset.unions [
                    ./docs
                    ./README.md
                    ./AGENTS.md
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

          # The example config builds against the library, as a user's copy
          # of it would, so the file to copy never falls behind the API.
          wmonad-example-minimal =
            pkgs.runCommand "wmonad-example-minimal"
              {
                nativeBuildInputs = [ (haskellPackages.ghcWithPackages (p: [ p.wmonad ])) ];
              }
              ''
                ghc -threaded -outputdir build -o wmonad ${./examples/minimal/wmonad.hs}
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
                  root = ./.;
                  fileset = ./.;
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
          # docs/agents/rust.md lists them (`xtask unsafe-crates`).
          wmonad-unsafe-crates =
            pkgs.runCommand "wmonad-unsafe-crates"
              {
                src = lib.fileset.toSource {
                  root = ./.;
                  fileset = lib.fileset.unions [
                    (lib.fileset.fileFilter (file: file.name == "Cargo.toml") ./crates)
                    ./docs/agents/rust.md
                  ];
                };
              }
              ''
                cd $src
                ${xtask}/bin/xtask unsafe-crates --reports ${unsafe-reports} .
                touch $out
              '';

          # The workspace's clippy lints (Cargo.toml), every warning an error.
          wmonad-clippy = craneLib.cargoClippy (
            craneCheckArgs
            // {
              pname = "wmonad";
              cargoClippyExtraArgs = "--all-targets -- -D warnings";
            }
          );

          # The tools `just check-fast` runs, so the pre-push hook works
          # outside the dev shell too.
          # Run an xtask check from a git hook, built from the working tree.
          xtaskHook =
            check:
            toString (
              pkgs.writeShellScript "xtask-${lib.replaceStrings [ " " ] [ "-" ] check}" ''
                export PATH=${lib.makeBinPath checkFastTools}:$PATH
                exec cargo run -q --locked -p xtask -- ${check} "$@"
              ''
            );

          # GHC with the wmonad package's dependencies, so cabal builds from
          # Nix and needs no Hackage download.
          ghcWithDeps = haskellPackages.ghcWithPackages (
            _:
            with haskellPackages.wmonad.getCabalDeps;
            libraryHaskellDepends ++ executableHaskellDepends ++ testHaskellDepends
          );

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
                cp -r ${./checks} checks && chmod -R u+w checks
                # The lint settings the table tests read from the root.
                cp ${./Cargo.toml} Cargo.toml && cp ${./clippy.toml} clippy.toml
                cp ${./deny.toml} deny.toml
                cp ${./.hlint.yaml} .hlint.yaml
                cp ${./.jscpd.json} .jscpd.json
                ${script}
                touch $out
              '';

          # The mutation run that turns each lint setting off, so a setting no
          # test needs fails. CI builds it on master, and on a pull request
          # when `xtask lint-settings-changed` says yes.
          lint-mutants = lintTable "lint-mutants" "${xtask}/bin/xtask mutate-configs .";
        in
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ inputs.rust-overlay.overlays.default ];
          };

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
              entry = "${lib.getExe haskellPackages.hlint} --hint=${./checks/hlint-core.yaml}";
              files = "^haskell/wmonad/core/.*\\.hs$";
            };
            hlint-runtime = {
              enable = true;
              name = "hlint: runtime threads through effectful";
              entry = "${lib.getExe haskellPackages.hlint} --hint=${./checks/hlint-runtime.yaml}";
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

          packages = {
            inherit
              wmonad-crates
              xtask
              wmonad-xtask-mutants
              lint-mutants
              ;
            inherit (haskellPackages) wmonad;
          };

          checks = {
            # Building a package runs its test suite.
            inherit
              wmonad-crates
              wmonad-clippy
              wmonad-deny
              wmonad-doc-tests
              wmonad-gen
              wmonad-copies
              wmonad-example-minimal
              wmonad-unsafe-crates
              wmonad-xtask-docs
              ;
            inherit (haskellPackages) wmonad;

            # The table tests of the lint settings.
            check-scripts = lintTable "check-scripts" "bash checks/test-checks";

          };

          # Just enough to mutate xtask: CI's pull request runs use it, so they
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

                rustToolchain
                pkgs.cargo-nextest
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
    };
}
