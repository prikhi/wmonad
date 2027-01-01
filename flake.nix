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
    # The tests the test builds run many times over (nix/stress.nix). It is
    # a file in this repository that lists none, so a build that does not
    # override it runs each test once. CI overrides it on a pull request
    # with the pull request's own list (--override-input stress-tests).
    stress-tests = {
      url = "path:./nix/stress-tests";
      flake = false;
    };
    # Runs `just nested` with the host's NVIDIA driver (nix/nixgl.nix). A
    # dev tool only: nothing of it ships. Its own flake would bring a second
    # nixpkgs, so the flake reads its Nix files instead.
    nixgl = {
      url = "github:nix-community/nixGL";
      flake = false;
    };
    # The NVIDIA driver that nix/nixgl.nix builds for. It is a file in this
    # repository that names none, since a flake takes no arguments. `just
    # nested` overrides it with the host driver's version and installer
    # hash (--override-input nvidia-driver).
    nvidia-driver = {
      url = "path:./nix/nvidia-driver.json";
      flake = false;
    };
  };

  outputs =
    inputs@{ flake-parts, ... }:
    flake-parts.lib.mkFlake { inherit inputs; } {
      systems = [ "x86_64-linux" ];

      imports = [
        inputs.treefmt-nix.flakeModule
        inputs.git-hooks.flakeModule
        ./nix/stress.nix
        ./nix/rust.nix
        ./nix/haskell.nix
        ./nix/repo-checks.nix
        ./nix/format.nix
        ./nix/hooks.nix
        ./nix/shells.nix
        ./nix/nixgl.nix
      ];

      perSystem =
        { system, ... }:
        {
          _module.args.pkgs = import inputs.nixpkgs {
            inherit system;
            overlays = [ inputs.rust-overlay.overlays.default ];
          };
        };
    };
}
