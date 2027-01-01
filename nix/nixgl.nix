# nixGL's NVIDIA wrapper, which `just nested` runs the compositor under. A
# Nix-built program cannot load the host's driver libraries, so without it
# the nested compositor draws with Mesa's software renderer on NVIDIA.
# nixGL builds the driver's user-space libraries from NVIDIA's installer
# for the version the host's kernel module runs, against the flake's
# nixpkgs, so they match the compositor's own libraries.
#
# The wrapper here adds one setting nixGL's own script does not: it puts
# `__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS` on the external platform folders
# of nixpkgs' `egl-wayland` and `egl-wayland2`, keeping any value already
# set after them. nixGL's NVIDIA build has no external platform folder of
# its own, so without this a Nix-built Wayland client of the session
# finds no NVIDIA Wayland platform and draws with Mesa's software
# renderer, even though the compositor itself draws on the GPU.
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
      # nixGL's NVIDIA wrapper for `version` and `sha256`, with
      # `__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS` set to the external
      # platform folders of nixpkgs' `egl-wayland` and `egl-wayland2`
      # before it runs, so Nix-built Wayland clients of the session
      # find NVIDIA's Wayland platform. The program keeps nixGL's
      # name, bin/nixGLNvidia-VERSION, so `just nested` runs it as
      # before.
      nixglNvidia =
        {
          version,
          sha256,
        }:
        let
          inner = (nixgl.nvidiaPackages { inherit version sha256; }).nixGLNvidia;
        in
        pkgs.writeShellScriptBin "nixGLNvidia-${version}" ''
          export __EGL_EXTERNAL_PLATFORM_CONFIG_DIRS=${pkgs.egl-wayland}/share/egl/egl_external_platform.d:${pkgs.egl-wayland2}/share/egl/egl_external_platform.d''${__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS:+:$__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS}
          exec ${inner}/bin/nixGLNvidia-${version} "$@"
        '';
      missing = throw "nix/nvidia-driver.json names no driver: run `just nested`, which overrides it";
      version = driver.version or missing;
    in
    {
      # A driver that does not exist: only evaluated, never fetched.
      checks.nixgl-patched =
        builtins.seq
          (nixglNvidia {
            version = "0.0.0";
            sha256 = lib.fakeHash;
          }).drvPath
          nixglSrc;

      legacyPackages = {
        # The wrapper, bin/nixGLNvidia-VERSION.
        nixgl-nvidia = nixglNvidia {
          inherit version;
          sha256 = driver.hash or missing;
        };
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
