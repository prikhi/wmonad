# nixGL's NVIDIA wrapper, which `just nested` runs the compositor under. A
# Nix-built program cannot load the host's driver libraries, so without it
# the nested compositor draws with Mesa's software renderer on NVIDIA.
# nixGL builds the driver's user-space libraries from NVIDIA's installer
# for the version the host's kernel module runs, against the flake's
# nixpkgs, so they match the compositor's own libraries.
#
# The version and the installer's hash come from the nvidia-driver input,
# which `just nested` overrides. The wrapper is a legacy package, so `nix
# flake check` never evaluates it with the default input, which names no
# driver. The check nixgl-patched evaluates it for a made-up driver
# instead, which fetches nothing: a flake update that breaks the patch or
# nixGL's evaluation against nixpkgs fails CI, not the next `just nested`.
# A break in the driver's build itself still shows first there.
{ inputs, ... }:
{
  perSystem =
    { system, lib, ... }:
    let
      driver = lib.importJSON inputs.nvidia-driver;
      # NVIDIA's libraries are unfree. Only this instance allows them.
      pkgs = import inputs.nixpkgs {
        inherit system;
        config.allowUnfree = true;
      };
      # nixGL overrides nixpkgs' NVIDIA package with `kernel = null`, which
      # today's nixpkgs no longer takes. Once nixGL drops or changes that
      # line, the patch stops applying and the build fails: drop the patch
      # then.
      nixglSrc = pkgs.applyPatches {
        name = "nixgl-patched";
        src = inputs.nixgl;
        patches = [ ./nixgl-no-kernel.patch ];
      };
      nixgl = import "${nixglSrc}/default.nix" {
        inherit pkgs;
        enable32bits = false;
      };
      # A driver that does not exist: only evaluated, never fetched.
      madeUp = nixgl.nvidiaPackages {
        version = "0.0.0";
        sha256 = lib.fakeHash;
      };
      missing = throw "nix/nvidia-driver.json names no driver: run `just nested`, which overrides it";
      version = driver.version or missing;
    in
    {
      checks.nixgl-patched = builtins.seq madeUp.nixGLNvidia.drvPath nixglSrc;

      legacyPackages = {
        # The wrapper, bin/nixGLNvidia-VERSION.
        nixgl-nvidia =
          (nixgl.nvidiaPackages {
            inherit version;
            sha256 = driver.hash or missing;
          }).nixGLNvidia;
        # The URL of the installer that nixgl-nvidia fetches. It needs the
        # version alone, so `just nested` reads it to learn the hash.
        nixgl-nvidia-installer-url =
          lib.head
            (nixgl.nvidiaPackages {
              inherit version;
              sha256 = lib.fakeHash;
            }).nvidiaDrivers.src.urls;
      };
    };
}
