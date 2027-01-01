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
# set after them, or NVIDIA's default when none was set. The variable
# replaces that default, so dropping it would take NVIDIA's own `xcb`,
# `xlib` and `gbm` platforms with it. The default is
# `/etc/egl/egl_external_platform.d:/usr/share/egl/egl_external_platform.d`,
# the string both the host's `libEGL_nvidia.so.0` and nixGL's NVIDIA
# build name in their own code. nixGL's NVIDIA build has no external
# platform folder of its own, so without this a Nix-built Wayland client
# of the session finds no NVIDIA Wayland platform and draws with Mesa's
# software renderer, even though the compositor itself draws on the GPU.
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
      # The wrapper around `inner`, bin/nixGLNvidia-VERSION, with
      # `__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS` set to the external
      # platform folders of nixpkgs' `egl-wayland` and `egl-wayland2`
      # before it runs, so Nix-built Wayland clients of the session
      # find NVIDIA's Wayland platform. A value already set follows
      # them, and NVIDIA's default does when none was set, since the
      # variable replaces that default. The program keeps nixGL's
      # name, so `just nested` runs it as before.
      wrapper =
        {
          version,
          inner,
        }:
        pkgs.writeShellScriptBin "nixGLNvidia-${version}" ''
          export __EGL_EXTERNAL_PLATFORM_CONFIG_DIRS=${pkgs.egl-wayland}/share/egl/egl_external_platform.d:${pkgs.egl-wayland2}/share/egl/egl_external_platform.d:''${__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS:-/etc/egl/egl_external_platform.d:/usr/share/egl/egl_external_platform.d}
          exec ${inner}/bin/nixGLNvidia-${version} "$@"
        '';
      # nixGL's NVIDIA wrapper for `version` and `sha256`.
      nixglNvidia =
        {
          version,
          sha256,
        }:
        let
          inner = (nixgl.nvidiaPackages { inherit version sha256; }).nixGLNvidia;
        in
        wrapper { inherit version inner; };
      # A stand-in for nixGL's wrapper, for the nixgl-wrapper check:
      # a program that prints the variable the wrapper sets and each
      # argument it was given on its own `arg=` line, so the check
      # can run the wrapper without a GPU or a driver and see what
      # the wrapper passed on.
      standIn = pkgs.writeShellScriptBin "nixGLNvidia-0.0.0" ''
        ${pkgs.coreutils}/bin/printenv __EGL_EXTERNAL_PLATFORM_CONFIG_DIRS
        for arg in "$@"; do
          ${pkgs.coreutils}/bin/printf 'arg=%s\n' "$arg"
        done
      '';
      # The wrapper around the stand-in, for the nixgl-wrapper check.
      testWrapper = wrapper {
        version = "0.0.0";
        inner = standIn;
      };
      missing = throw "nix/nvidia-driver.json names no driver: run `just nested`, which overrides it";
      version = driver.version or missing;
    in
    {
      # A driver that does not exist: only evaluated, never fetched.
      checks = {
        nixgl-patched =
          builtins.seq
            (nixglNvidia {
              version = "0.0.0";
              sha256 = lib.fakeHash;
            }).drvPath
            nixglSrc;

        # The wrapper sets the variable as the comment above says:
        # the two nixpkgs folders, then a value already set, or
        # NVIDIA's default when none was set. It passes its
        # arguments on, one with a space in it. It runs the same
        # wrapper around a stand-in that prints the variable and
        # each argument, so no GPU or driver build is needed, and
        # fails when the export is gone or wrong or the arguments
        # do not reach the program.
        nixgl-wrapper =
          pkgs.runCommand "nixgl-wrapper"
            {
              nativeBuildInputs = [ pkgs.coreutils ];
            }
            ''
              test -d ${pkgs.egl-wayland}/share/egl/egl_external_platform.d
              test -d ${pkgs.egl-wayland2}/share/egl/egl_external_platform.d
              base=${pkgs.egl-wayland}/share/egl/egl_external_platform.d:${pkgs.egl-wayland2}/share/egl/egl_external_platform.d
              expected_for() {
                printf '%s\narg=%s\narg=%s\narg=%s' "$1" wmonad --nested 'a b'
              }
              expected=$(expected_for "$base:/etc/egl/egl_external_platform.d:/usr/share/egl/egl_external_platform.d")
              actual=$(env -u __EGL_EXTERNAL_PLATFORM_CONFIG_DIRS ${testWrapper}/bin/nixGLNvidia-0.0.0 wmonad --nested 'a b')
              if [ "$actual" != "$expected" ]; then
                echo "with the variable unset: got $actual, expected $expected" >&2
                exit 1
              fi
              expected=$(expected_for "$base:/already/set")
              actual=$(__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS=/already/set ${testWrapper}/bin/nixGLNvidia-0.0.0 wmonad --nested 'a b')
              if [ "$actual" != "$expected" ]; then
                echo "with the variable set: got $actual, expected $expected" >&2
                exit 1
              fi
              expected=$(expected_for "$base:/etc/egl/egl_external_platform.d:/usr/share/egl/egl_external_platform.d")
              actual=$(__EGL_EXTERNAL_PLATFORM_CONFIG_DIRS= ${testWrapper}/bin/nixGLNvidia-0.0.0 wmonad --nested 'a b')
              if [ "$actual" != "$expected" ]; then
                echo "with the variable empty: got $actual, expected $expected" >&2
                exit 1
              fi
              touch $out
            '';
      };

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
