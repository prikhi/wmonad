# The Rust toolchain, the Cargo workspace's builds through crane, and the
# checks that build or test the crates.
{ inputs, ... }:
{
  perSystem =
    {
      pkgs,
      lib,
      wmonad-trial,
      stressTests,
      ...
    }:
    let
      rustToolchain = pkgs.rust-bin.fromRustupToolchainFile ../rust-toolchain.toml;
      # Smithay's git checkout, as Cargo.lock pins it, and the hash of that
      # checkout. With the hash, Nix fetches it as a store path that the
      # store's cache keeps, not at evaluation time into a cache outside
      # the store. A bump of Smithay changes the hash, and a stale one fails
      # the fetch.
      smithay = lib.findFirst (
        package: package.name == "smithay"
      ) (throw "Cargo.lock has no smithay") (lib.importTOML ../Cargo.lock).package;
      smithayHash = "sha256-19kKXUdS/dTRBUkJJoyauS6znT0I7uQcozA5VeNTyo8=";
      # The workspace's locked crates, for every build from Nix.
      workspaceLock = {
        lockFile = ../Cargo.lock;
        outputHashes."smithay-${smithay.version}" = smithayHash;
      };

      # Libraries the compositor links against.
      compositorLibs = [ pkgs.libxkbcommon ];

      # The header whose keysyms `xtask gen` writes as the keysym names of a
      # config's keys (ADR 0032), from the libxkbcommon the compositor links.
      xkbKeysymsHeader = "${pkgs.libxkbcommon.dev}/include/xkbcommon/xkbcommon-keysyms.h";

      # Libraries the nested backend loads at run time: winit's X11 and
      # Wayland clients, and EGL. winit's X11 connection opens libX11,
      # libX11-xcb, libXi and libXfixes, and fails without any of them.
      # EGL runs on Mesa from nixpkgs, because a Nix binary cannot load
      # the host's driver libraries; on a host whose GPU Mesa does not
      # drive, that is software rendering. On NVIDIA, `just nested` puts
      # nixGL's build of the host driver first (nix/nixgl.nix).
      nestedRuntimeLibs = [
        pkgs.libGL
        pkgs.libxkbcommon
        pkgs.wayland
        pkgs.libx11
        pkgs.libxcursor
        pkgs.libxrandr
        pkgs.libxi
        pkgs.libxfixes
        pkgs.libxcb
      ];
      # Mesa's EGL, which the nested backend draws with.
      mesaEglVendor = "${pkgs.mesa}/share/glvnd/egl_vendor.d/50_mesa.json";

      # The Cargo workspace's sources, for every Rust build below.
      rustSrc = lib.fileset.unions [
        ../Cargo.toml
        ../Cargo.lock
        ../clippy.toml
        ../crates
        # The unsafe-crates check's tests read the real allow list.
        ../checks/unsafe-crates.toml
        ../.config/nextest.toml
        # The codec generator's tests read the protocol schema.
        ../protocol
        # The compositor's tests read the real front door's output for a
        # check that finds a hundred errors, which the Haskell tests write.
        ../haskell/wmonad/test/golden/build-json-check-found-errors.txt
      ];

      # Cargo builds through crane: the dependencies are built once per
      # Cargo.lock change, in the dev profile that `cargo test`, `cargo
      # run` and cargo-mutants use, and every Rust check starts from them.
      craneLib = (inputs.crane.mkLib pkgs).overrideToolchain rustToolchain;
      craneArgs = {
        pname = "wmonad-crates";
        version = "0.0.0";
        src = lib.fileset.toSource {
          root = ../.;
          fileset = rustSrc;
        };
        strictDeps = true;
        buildInputs = compositorLibs;
        cargoExtraArgs = "--workspace --locked";
        CARGO_PROFILE = "dev";
        outputHashes.${smithay.source} = smithayHash;
      };
      cargoArtifacts = craneLib.buildDepsOnly craneArgs;
      # A check's own build output is only a pass, so it stores no target
      # directory.
      craneCheckArgs = craneArgs // {
        inherit cargoArtifacts;
        doInstallCargoArtifacts = false;
      };

      # The stress list's Rust tests, run again and again in the same build
      # after the normal run (nix/stress.nix): up to the set number of runs,
      # and no new run once the cap has passed. Each run uses nextest's
      # stress profile, which ends a test after 30 s, so a test that hangs
      # fails there. A listed test that is ignored runs nowhere and is
      # skipped.
      stressRust = lib.optionalString (stressTests.rust != [ ]) ''
        echo "stress: ${toString (lib.length stressTests.rust)} Rust tests, ${toString stressTests.runs} runs each, a ${toString stressTests.capSeconds} s cap"
        filter=${
          lib.escapeShellArg (lib.concatMapStringsSep " | " (name: "test(/(^|::)${name}$/)") stressTests.rust)
        }
        nextest_args=(''${CARGO_PROFILE:+--cargo-profile "$CARGO_PROFILE"} --workspace --locked -E "$filter")
        count=$(cargo nextest list "''${nextest_args[@]}" --message-format oneline | wc -l)
        if [ "$count" -eq 0 ]; then
          echo "stress: none of the listed Rust tests runs here"
        else
          run=0
          start=$SECONDS
          while [ "$run" -lt ${toString stressTests.runs} ] && [ $((SECONDS - start)) -lt ${toString stressTests.capSeconds} ]; do
            run=$((run + 1))
            if ! cargo nextest run "''${nextest_args[@]}" --profile stress --no-tests=fail >stress.log 2>&1; then
              cat stress.log
              echo "stress: Rust run $run of ${toString stressTests.runs} failed"
              exit 1
            fi
          done
          echo "stress: $count Rust tests ran $run times, every run passed"
        fi
      '';

      # The workspace's tests, with the committed lock file. A run that
      # finds no test fails.
      wmonad-crates = craneLib.cargoNextest (
        craneCheckArgs
        // {
          # The xtask checks' tests make git repositories, the fake WMs
          # run under util-linux's setpriv, and the nested compositor's
          # test draws on Xvfb and on the headless compositor.
          nativeCheckInputs = [
            pkgs.git
            pkgs.util-linux
            pkgs.xvfb
          ];
          # winit turns on wayland-client's run-time loading of
          # libwayland-client, which the headless tests' client uses, and
          # the nested test's compositor loads X11 and Mesa's EGL.
          preCheck = ''
            export LD_LIBRARY_PATH=${lib.makeLibraryPath nestedRuntimeLibs}
            export __EGL_VENDOR_LIBRARY_FILENAMES=${mesaEglVendor}
          '';
          # tango's benchmarks cannot run under nextest (ADR 0039), so
          # each bench binary runs once here (`solo -s 1`), and one that
          # cannot run fails the check. A run that finds no binary fails.
          postCheck = stressRust + ''
            cargo test --workspace --locked --benches --no-run 2>&1 |
              sed -n 's|^ *Executable benches/.*\.rs (\(.*\))$|\1|p' >bench-binaries
            test -s bench-binaries
            while read -r bench; do
              "$bench" solo -s 1 </dev/null
            done <bench-binaries
          '';
        }
      );

      # The M0 demo with the real pieces (#601): the real front door builds
      # examples/minimal with the flake's GHC, a real foot opens on the
      # headless compositor, and mod+q rebuilds and restarts the WM. The
      # test is ignored in the other runs, which have neither foot nor
      # that GHC; the fake WMs and the front door run under setpriv, and
      # foot finds DejaVu through its fonts' config.
      wmonad-demo-m0 = craneLib.cargoNextest (
        craneCheckArgs
        // {
          pname = "wmonad-demo-m0";
          src = lib.fileset.toSource {
            root = ../.;
            fileset = lib.fileset.unions [
              rustSrc
              ../examples/minimal
            ];
          };
          cargoExtraArgs = "--locked -p wmonad-comp --test demo_m0";
          cargoNextestExtraArgs = "--run-ignored only -E 'test(=waits_demo_m0_with_the_real_front_door_the_example_config_and_foot)'";
          nativeCheckInputs = [
            pkgs.foot
            pkgs.util-linux
            wmonad-trial
          ];
          FONTCONFIG_FILE = pkgs.makeFontsConf { fontDirectories = [ pkgs.dejavu_fonts ]; };
        }
      );

      # The real `wmonad msg` client against the real compositor binary:
      # `version`, `log-level`, a refused `log-level`, `log-level --reset`
      # and `settled` through the front door, so a control field renamed
      # on one side fails here. The test is ignored in the other runs,
      # which lack the front door on `PATH`. It lives in
      # `wmonad-compositor`, where `CARGO_BIN_EXE_wmonad-compositor` names
      # the binary; `wmonad-demo-m0` runs only `wmonad-comp`'s `demo_m0`.
      # The compositor runs under setpriv, from util-linux.
      wmonad-msg-real = craneLib.cargoNextest (
        craneCheckArgs
        // {
          pname = "wmonad-msg-real";
          cargoExtraArgs = "--locked -p wmonad-compositor --test msg_real";
          cargoNextestExtraArgs = "--run-ignored only -E 'test(=waits_wmonad_msg_prints_version_log_level_refusal_reset_and_settled_replies)'";
          nativeCheckInputs = [
            pkgs.util-linux
            wmonad-trial
          ];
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
            root = ../.;
            fileset = lib.fileset.unions [
              rustSrc
              ../deny.toml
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

      # The workspace's clippy lints (Cargo.toml), every warning an error.
      wmonad-clippy = craneLib.cargoClippy (
        craneCheckArgs
        // {
          pname = "wmonad";
          cargoClippyExtraArgs = "--all-targets -- -D warnings";
        }
      );
    in
    {
      _module.args = {
        inherit
          rustToolchain
          workspaceLock
          compositorLibs
          nestedRuntimeLibs
          mesaEglVendor
          xkbKeysymsHeader
          craneLib
          craneArgs
          xtask
          ;
      };

      packages = {
        inherit wmonad-crates xtask wmonad-xtask-mutants;
      };

      checks = {
        inherit
          wmonad-crates
          wmonad-demo-m0
          wmonad-msg-real
          wmonad-clippy
          wmonad-deny
          wmonad-doc-tests
          ;
      };
    };
}
