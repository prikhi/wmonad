# Recipes agents and CI run. A recipe whose code does not exist yet fails
# with a message saying so, never exits 0, so a stub can never read as a
# pass.

# List the recipes.
default:
    @just --list

# Format check, Markdown lint, spelling, the registry's checks (`xtask
# check`: rule files, prose, doc snippets and the rest), and the checks'
# own tests and mutation runs for what the branch changes (pre-push). The
# registry's run has a time budget of its own, the other steps that always
# run share one, and the lint settings' run has its own
# (checks/test-budgets.toml). The mutation run has none here; CI's does.
check-fast:
    cargo run -q --locked -p xtask -- budget check-fast -- just _check-fast
    cargo run -q --locked -p xtask -- budget checks -- cargo run -q --locked -p xtask -- check --base origin/master
    cargo run -q --locked -p xtask -- budget lint-settings -- just _lint-settings
    just _mutants-xtask

[private]
_check-fast:
    treefmt --ci
    markdownlint-cli2
    typos
    just copies
    hlint haskell/
    # The Haskell with -Werror, as the flake's build in CI has it, in a build
    # dir of its own so that `just test-hs` keeps its build.
    cabal build all --offline --enable-tests --enable-benchmarks --ghc-options=-Werror --builddir=dist-newstyle/werror
    cargo clippy --workspace --all-targets --locked -- -D warnings
    # The examples in doc comments, which nextest does not run.
    cargo test --workspace --doc --locked
    # The licenses, bans and sources of the shipped crates. `--locked`
    # keeps `Cargo.lock` as it is; a locked crate missing from the cache,
    # such as one for another platform, is downloaded.
    cargo deny --locked check licenses bans sources

# The lint settings' table tests and their mutants, when the branch
# changes a setting, checks/ or what they depend on (CI asks the same).
[private]
_lint-settings:
    #!/usr/bin/env bash
    set -euo pipefail
    changed=$(cargo run -q --locked -p xtask -- lint-settings-changed origin/master)
    if [[ $changed == yes ]]; then
        bash checks/test-checks
        cargo run -q --locked -p xtask -- mutate-configs
    else
        echo "No lint setting changed since origin/master: skipped their tests and mutants."
    fi

# Mutation run over the lines changed against master in xtask, its check
# engine and the test assertions (ADR 0037): each mutant must make a test
# fail. Each mutant runs the tests of all four, since xtask's tests are the
# ones that see the engine's output. CI runs these on a pull request, and every mutant on master.
[private]
_mutants-xtask:
    #!/usr/bin/env bash
    set -euo pipefail
    diff=$(mktemp)
    trap 'rm -f "$diff"' EXIT
    git diff origin/master -- crates/xtask crates/check-engine crates/check-engine-test-support crates/test-assert >"$diff"
    if [[ -s $diff ]]; then
        # A quarter of the cores: 8 jobs ran 105 mutants in 65 s on 32
        # cores, against about 120 s for one, and 16 jobs in 85 s.
        jobs=$(( $(nproc) / 4 ))
        crates=(xtask check-engine check-engine-test-support test-assert)
        packages=() tests=()
        for crate in "${crates[@]}"; do
            packages+=(-p "$crate")
            tests+=(--test-package "$crate")
        done
        # No time budget here: on a machine that other lanes share, the
        # run's time follows their load. CI's run of the same mutants has
        # one (checks/test-budgets.toml).
        cargo mutants "${packages[@]}" "${tests[@]}" --test-tool nextest --in-diff "$diff" --jobs "$(( jobs > 0 ? jobs : 1 ))"
    fi

# Everything CI runs on master: the flake checks and every mutant.
check:
    nix flake check
    nix build --no-link .#wmonad-xtask-mutants .#lint-mutants

# List the copied code that jscpd finds in the Rust and the Haskell (ADR
# 0036, .jscpd.json). It fails on a copy, or on jscpd's switch-off comment
# in a tracked file (checks/copies).
copies:
    bash checks/copies

# Rust tests: cargo nextest, one crate or filter. A run that finds no test
# fails, so a mistyped filter never reads as a pass.
test-rust *filter:
    cargo run -q --locked -p xtask -- budget test-rust -- cargo nextest run --locked {{ filter }}

# Haskell tests: cabal test with a tasty pattern.
test-hs *pattern:
    # cabal runs a suite that does not use the main library before that
    # library is built, and then fails to find it.
    cabal build all --offline --enable-tests
    TASTY_PATTERN='{{ pattern }}' cargo run -q --locked -p xtask -- budget test-hs -- cabal test all --offline --test-show-details=direct

# Regenerate the codecs from protocol/ (ADR 0007): the Rust codecs in
# wmonad-proto and the Haskell ones in wmonad:runtime, those of the fixture
# schema, each schema's generators and round trips for the tests, and the
# protocol's line in protocol/versions.lock (ADR 0012). It also writes the
# keysym names of a config's keys from libxkbcommon's header, which the dev
# shell names in WMONAD_XKB_KEYSYMS (ADR 0032). The `wmonad-gen`
# flake check fails when the committed files differ from what this writes.
gen:
    cargo run -q --locked -p xtask -- gen

# The front door builds the config in ~/.config/wmonad, or in
# WMONAD_CONFIG_DIR, with the flake's GHC, which holds the wmonad library,
# so nothing needs installing. With no config it starts the stock WM;
# write one there, such as a copy of examples/minimal, and mod+q builds
# it. In the window, mod is Super+Alt, or MOD, such as alt or ctrl+alt,
# or else WMONAD_NESTED_MOD. Clients connect through the socket the
# compositor logs. From another terminal in the dev shell, `just log`
# reads the session's log and `just msg` sends it requests.
#
# When the kernel runs NVIDIA's driver, the compositor runs under nixGL's
# wrapper for that driver version (nix/nixgl.nix), so it draws on the GPU.
# The first run for a version downloads NVIDIA's installer.
# WMONAD_NESTED_GL=mesa skips the wrapper and draws with the dev shell's
# Mesa, which is the software renderer on NVIDIA. Other GPUs draw with
# that Mesa, the host GPU's own driver.
#
# Run wmonad nested in a window on your X11 session, with mod Super+Alt.
nested MOD="":
    #!/usr/bin/env bash
    set -euo pipefail
    mod={{ quote(MOD) }}
    if [[ -n $mod ]]; then
        export WMONAD_NESTED_MOD=$mod
    fi
    gl=${WMONAD_NESTED_GL:-auto}
    wrapper=()
    case $gl in
        auto)
            if [[ -e /proc/driver/nvidia/version ]]; then
                nixgl=$({{ just_executable() }} _nixgl-nvidia)
                wrapper=("$nixgl")
            fi
            ;;
        mesa) ;;
        *)
            echo "just nested: WMONAD_NESTED_GL is '$gl'. Set it to auto or mesa, or unset it." >&2
            exit 2
            ;;
    esac
    exec {{ just_executable() }} _trial "${wrapper[@]}" wmonad --nested

# Builds nixGL's wrapper for the NVIDIA driver version the kernel runs, and
# prints its path. It learns the installer's hash once for each version,
# and keeps it and a link to the wrapper in ~/.cache/wmonad/nvidia-driver,
# or under XDG_CACHE_HOME.
[private]
_nixgl-nvidia:
    #!/usr/bin/env bash
    set -euo pipefail
    fail() {
        echo "just nested: $1. Set WMONAD_NESTED_GL=mesa to draw with Mesa's software renderer instead." >&2
        exit 1
    }
    # The version stands between two spaces on each side, as in "Kernel
    # Module  550.54.14  " and in the open module's "Module for x86_64
    # 620.70.06  ". nixGL's own pattern, "Module  ", misses the second.
    version=$(sed -nE '1s/.*  ([0-9]+\.[0-9]+(\.[0-9]+)?)  .*/\1/p' /proc/driver/nvidia/version)
    [[ -n $version ]] || fail "found no driver version in /proc/driver/nvidia/version"
    cache=${XDG_CACHE_HOME:-$HOME/.cache}/wmonad/nvidia-driver
    driver=$cache/$version.json
    if [[ ! -s $driver ]]; then
        mkdir -p "$cache"
        printf '{"version":"%s"}\n' "$version" >"$cache/$version-version.json"
        url=$(nix eval --raw .#nixgl-nvidia-installer-url \
            --override-input nvidia-driver "path:$cache/$version-version.json") ||
            fail "could not read nixGL's installer URL for driver $version"
        echo "just nested: downloading NVIDIA's $version installer once, for nixGL." >&2
        hash=$(nix-prefetch-url --type sha256 "$url") || fail "could not download $url"
        printf '{"version":"%s","hash":"%s"}\n' "$version" "$hash" >"$driver.new"
        mv "$driver.new" "$driver"
    fi
    # The link keeps the wrapper from the store's garbage collection.
    nix build --out-link "$cache/$version-nixgl" .#nixgl-nvidia \
        --override-input nvidia-driver "path:$driver" ||
        fail "could not build nixGL's wrapper for driver $version (if NVIDIA changed its installer, remove $driver to learn its hash again)"
    # A wrapper for an older driver version is of no more use.
    for link in "$cache"/*-nixgl; do
        [[ $link == "$cache/$version-nixgl" ]] || rm -f "$link"
    done
    # The store path, not the link, which a run from another checkout can
    # point elsewhere while this one builds.
    echo "$(readlink -f "$cache/$version-nixgl")/bin/nixGLNvidia-$version"

# `wmonad log` is the compositor's own `log`, so this runs the compositor
# that `just nested` built, with every argument, such as `--follow` or
# `--last 5`, and builds it only if it is missing: the log stays readable
# while the checkout does not build, with the reader the session ran.
#
# Read the log of the session `just nested` runs, or of the last one.
[positional-arguments]
log *ARGS:
    #!/usr/bin/env bash
    set -euo pipefail
    target=$(cargo metadata --locked --no-deps --format-version 1 | jq -r .target_directory)
    if [[ ! -x $target/debug/wmonad-compositor ]]; then
        cargo build --locked -p wmonad-compositor
    fi
    exec "$target/debug/wmonad-compositor" log "$@"

# The front door sends the request, so this builds the trial as `just
# nested` does. From a terminal outside the session, `wmonad msg` finds
# the only running session, or set WAYLAND_DISPLAY to its display, which
# the compositor logs.
#
# Send a request to the session `just nested` runs, such as `log-level`.
[positional-arguments]
msg *ARGS:
    @{{ just_executable() }} _trial wmonad msg "$@"

# Run a command with the trial's `wmonad` and compositor on PATH: the
# flake's wmonad-trial, whose GHC holds the wmonad library, and the
# compositor this checkout builds.
[private]
[positional-arguments]
_trial +CMD:
    #!/usr/bin/env bash
    set -euo pipefail
    trial=$(nix build --no-link --print-out-paths .#wmonad-trial)
    cargo build --locked -p wmonad-compositor
    target=$(cargo metadata --locked --no-deps --format-version 1 | jq -r .target_directory)
    export PATH="$trial/bin:$target/debug:$PATH"
    # A GHC environment file of the user's, such as `cabal install --lib`
    # leaves, would hide the library from this GHC.
    export GHC_ENVIRONMENT=-
    exec "$@"

# Run every benchmark (docs/agents/benchmarks.md): each crate's
# benches/ and the Haskell package's wmonad-bench. A tango binary run with
# no command only lists its benchmarks, so the Rust ones run `solo`.
bench:
    cargo bench --locked --workspace --benches -- solo
    cabal bench all --offline

# Time 10000 manage cycles in MODE, core or wire, and print their
# percentiles (ADR 0040, haskell/wmonad/test/CycleTimes.hs). RTS takes the
# WM runtime's options, such as `+RTS -s -RTS` for the collector's summary.
cycle-times MODE="core" *RTS:
    #!/usr/bin/env bash
    set -euo pipefail
    cabal build --offline -v0 wmonad:test:wmonad-test
    exe=$(cabal list-bin --offline wmonad:test:wmonad-test)
    cd haskell/wmonad
    WMONAD_TEST_ROLE=cycle-times CYCLE_MODE='{{ MODE }}' "$exe" {{ RTS }}

# Compare the benchmarks with those of BASE (ADR 0039), through each
# tool's own comparison: tango's `compare` pairs each Rust bench binary
# with BASE's, and the Haskell benchmark reads BASE's run as its
# `--baseline`. Before those, the same comparisons of BASE against
# itself show this machine's noise. BASE is built in a worktree under
# the git folder, whose build folders stay between runs. Both sides'
# Rust is built with its code aligned, so its absolute times can differ
# a little from those of `just bench`. Fails only when a side cannot
# build or run, never on a slower benchmark.
bench-compare BASE:
    #!/usr/bin/env bash
    set -euo pipefail
    tree=$({{ just_executable() }} _base-tree '{{ BASE }}')
    trap 'git worktree remove --force "$tree"' EXIT
    out=${tree%/tree}
    base=$(git -C "$tree" rev-parse HEAD)
    # Both sides start every function they compile, and every block that
    # is not reached by falling through, on a 64-byte boundary, so where
    # code lands in a bench binary moves a row far less: a 1 ns row moved
    # 23-27% with code elsewhere in its binary, and under 1% built this
    # way (#587). The standard library comes precompiled, so its code is
    # not aligned. Release builds keep their normal layout. The branch
    # builds into a folder of this worktree's own git folder, so `just
    # bench` keeps its normal build, and no other worktree's newer build
    # can pass as this one's: cargo judges freshness by mtimes.
    export RUSTFLAGS='-C llvm-args=-align-all-functions=6 -C llvm-args=-align-all-nofallthru-blocks=6'
    # Each tree's Rust bench binaries, as "NAME PATH" lines in
    # $out/rust-SIDE: cargo names each one it builds on a line
    # "Executable benches/NAME.rs (PATH)". A failed build shows the end of
    # its log.
    binaries() {
        if ! cargo bench --locked --workspace --benches --no-run >"$out/build-$1.log" 2>&1; then
            echo "The $1's benchmarks did not build; the end of $out/build-$1.log:"
            tail -n 40 "$out/build-$1.log"
            return 1
        fi
        sed -n 's|^ *Executable benches/\(.*\)\.rs (\(.*\))$|\1 \2|p' "$out/build-$1.log" >"$out/rust-$1"
    }
    (cd "$tree" && CARGO_TARGET_DIR=$out/target binaries base)
    CARGO_TARGET_DIR=$(git rev-parse --absolute-git-dir)/compare-branch binaries branch
    # tango exits 1 when a benchmark is slower, marked `*`, and also when
    # it fails, such as when a benchmark panics or BASE has no tango
    # benchmarks. A failure prints an `Error:` line on stderr, as a Rust
    # `main` that returns an error does, and ends the run.
    compare() {
        local code=0
        "$1" compare "$2" </dev/null 2>"$out/stderr" || code=$?
        cat "$out/stderr" >&2
        if ((code == 1)) && ! grep -q '^Error: ' "$out/stderr"; then
            echo "A benchmark above is slower than $3."
        elif ((code != 0)); then
            exit "$code"
        fi
    }
    while read -r name binary; do
        echo "== Rust noise: $name of $base against itself"
        compare "$binary" "$binary" "in the other run of itself"
    done <"$out/rust-base"
    while read -r name binary; do
        echo "== Rust: $name against $base"
        candidate=$(sed -n "s|^$name ||p" "$out/rust-branch")
        if [[ -z $candidate ]]; then
            echo "The branch has no bench target $name."
            continue
        fi
        compare "$candidate" "$binary" "on $base"
    done <"$out/rust-base"
    # A bench target new on the branch has nothing to compare against:
    # show its own timings.
    while read -r name candidate; do
        if ! grep -q "^$name " "$out/rust-base"; then
            echo "== Rust: $name is new on the branch, against nothing"
            "$candidate" solo </dev/null
        fi
    done <"$out/rust-branch"
    hs_bench() {
        cabal bench --offline -v0 wmonad:bench:wmonad-bench "$@"
    }
    (cd "$tree" && hs_bench --builddir "$out/dist-newstyle" --benchmark-options="--csv $out/haskell.csv" >/dev/null)
    echo "== Haskell noise: wmonad-bench of $base against itself"
    (cd "$tree" && hs_bench --builddir "$out/dist-newstyle" --benchmark-options="--baseline $out/haskell.csv")
    echo "== Haskell: wmonad-bench against $base"
    hs_bench --benchmark-options="--baseline $out/haskell.csv"

# Compare what the tests cover with what they cover on BASE: `just
# coverage` runs in a worktree of BASE, as BASE's own recipe, and then
# here, and each side's totals are shown, with the per-line section
# after them when both sides ran. The worktree's build folders are
# those of `bench-compare`, and stay between runs.
coverage-compare BASE:
    #!/usr/bin/env bash
    set -euo pipefail
    tree=$({{ just_executable() }} _base-tree '{{ BASE }}')
    trap 'git worktree remove --force "$tree"' EXIT
    out=${tree%/tree}
    base=$(git -C "$tree" rev-parse HEAD)
    mkdir -p "$out/dist-newstyle"
    ln -s "$out/dist-newstyle" "$tree/dist-newstyle"
    # Each side's run goes to a log; a failed one shows the log's end.
    measure() {
        if ! {{ just_executable() }} coverage >"$out/coverage-$1.log" 2>&1; then
            echo "The $1's coverage did not run; the end of $out/coverage-$1.log:"
            tail -n 40 "$out/coverage-$1.log"
            return 1
        fi
    }
    # A side that cannot run, such as a BASE older than the recipe, leaves
    # the other side's totals to show, and the recipe fails at its end.
    base_ran=1 branch_ran=1
    (cd "$tree" && CARGO_TARGET_DIR=$out/target measure base) || base_ran=0
    measure branch || branch_ran=0
    # llvm-cov's summary ends in its TOTAL row: per regions, functions and
    # lines, the count, the missed and the cover. hpc's report is a few
    # lines of totals.
    totals() {
        awk '/^TOTAL/ { print "Rust: " $4 " of regions, " $7 " of functions, " $10 " of lines (" $9 " of " $8 " lines missed)" }
            /^Skipped profiles:/ && $3 > 0 { print "Rust: " $3 " profiles could not be merged and were skipped" }' "$1/coverage/rust.txt"
        echo "Haskell:"
        cat "$1/coverage/haskell.txt"
    }
    if ((base_ran)); then
        echo "== Coverage on $base"
        totals "$tree"
    fi
    if ((branch_ran)); then
        echo "== Coverage on this branch"
        totals .
    fi
    # The per-line part names the lines that differ. A side with no
    # per-line report says so on one line, and a real failure of the
    # part prints here and keeps the exit code of the totals above.
    if ((base_ran && branch_ran)); then
        if ! cargo run -q --locked -p xtask -- coverage-diff "$tree" "$base"; then
            echo "The per-line coverage comparison could not run; the totals above stand."
        fi
    fi
    ((base_ran && branch_ran))

# The report a pull request gets against BASE, as Markdown in FILE
# (docs/agents/benchmarks.md): `bench-compare` and
# `coverage-compare`, each as it printed. Its header names BASE and HEAD,
# the commit it reports on (CI passes the pull request's head, since it
# measures the merge commit). A part that cannot run says so and the
# report goes on, so this recipe fails only when FILE cannot be written.
pr-report BASE FILE HEAD="HEAD":
    #!/usr/bin/env bash
    set -uo pipefail
    base=$(git rev-parse --short --verify --quiet '{{ BASE }}^{commit}') || base='{{ BASE }}'
    head=$(git rev-parse --short --verify --quiet '{{ HEAD }}^{commit}') || head='{{ HEAD }}'
    # tango redraws its progress with carriage returns and clears each line
    # it rewrites with ESC [2K, even into a file.
    part() {
        local code=0
        echo '```text'
        {{ just_executable() }} "$1" '{{ BASE }}' 2>&1 | sed 's/\x1b\[[0-9;]*[A-Za-z]//g; s/\r//g' || code=$?
        echo '```'
        if ((code != 0)); then
            echo "\`just $1\` could not run (exit $code); its output is above."
        fi
    }
    {
        echo '<!-- wmonad-report -->'
        echo "## Benchmarks and coverage of $head against $base"
        echo
        echo "A signal for the reviewer, never a target. tango marks a row \`*\` past its noise threshold of 1% (its default); tasty-bench marks a row outside twice its spread. Each tool's noise section compares $base with itself on the same machine: a change no larger than the noise there is no change."
        echo
        echo '### Benchmarks'
        echo
        part bench-compare
        echo
        echo '### Coverage'
        echo
        part coverage-compare
    } >'{{ FILE }}'

# Check BASE out, detached, in the worktree compare-base/tree under the
# git folder, and print its path. The caller removes it when done; the
# build folders beside it, in compare-base/, stay.
[private]
_base-tree BASE:
    #!/usr/bin/env bash
    set -euo pipefail
    base=$(git rev-parse --verify '{{ BASE }}^{commit}')
    tree=$(git rev-parse --path-format=absolute --git-common-dir)/compare-base/tree
    mkdir -p "${tree%/tree}"
    git worktree remove --force "$tree" 2>/dev/null || true
    git worktree add --quiet --detach "$tree" "$base"
    echo "$tree"

# Measure what the tests cover (docs/agents/benchmarks.md):
# llvm-cov's summary of the Rust in coverage/rust.txt, its per-line
# report in coverage/rust.lcov, and hpc's of the Haskell libraries in
# coverage/haskell.txt, with its per-line report in
# coverage/haskell.lcov. Test code is left out.
coverage:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p coverage
    # Continuous mode keeps the counters of a child a test ends with a
    # signal, such as a fake WM the compositor ends with SIGTERM. A child
    # signaled while it still creates its profile leaves a partial file,
    # which the merge skips, as it would fail the whole run: such a child
    # has run almost nothing. cargo-llvm-cov warns for each file skipped,
    # and the summary ends with their count, so a loss that repeats shows
    # in `coverage-compare`.
    { cargo llvm-cov --continuous-mode --failure-mode all nextest --workspace --locked --summary-only --output-path coverage/rust.txt 2>&1 1>&3 | tee coverage/rust-stderr.txt >&2; } 3>&1
    skipped=$(grep -cE '^warning: .*\.profraw: ' coverage/rust-stderr.txt || true)
    # llvm-cov's summary ends with no newline.
    printf '\nSkipped profiles: %s\n' "$skipped" >>coverage/rust.txt
    # The per-line report reads the same profiles as the summary above, so
    # it costs no second test run. It runs after the skipped count, so its
    # own warnings stay out of coverage/rust-stderr.txt. A stale report
    # from an earlier run is removed first, and a failed report costs
    # only the per-line section: the totals above and the Haskell half
    # below go on without it.
    rm -f coverage/rust.lcov
    if ! cargo llvm-cov report --lcov --failure-mode all --output-path coverage/rust.lcov; then
        # A failed report may leave a partial file at its output
        # path. Remove it, so the comparison says this side has
        # no report, instead of reading the partial file.
        rm -f coverage/rust.lcov
        echo "coverage: the per-line Rust report could not be written; the totals and the Haskell half go on without it."
    fi
    # A program that a test starts, such as `wmonad version`, reads no
    # earlier tix file: reading one writes a warning to its stderr, which
    # the tests check.
    # The test programs link statically, and the libraries build the static
    # way too, whatever the cabal config says, so hpc writes and reads under
    # one way's folder, hpc/vanilla, on every machine. A cabal config whose
    # ghc-options hold -dynamic still breaks it: GHC then builds no static
    # objects for the libraries to link.
    options=(--offline --enable-tests --enable-coverage --disable-executable-dynamic --enable-library-vanilla --builddir=dist-newstyle/coverage --ghc-options=-with-rtsopts=--read-tix-file=no)
    # A test suite's coverage report reads every library of the package,
    # so all of them are built before the first suite runs.
    cabal build all "${options[@]}"
    shopt -s nullglob
    builds=(dist-newstyle/coverage/build/*/*/wmonad-*)
    if (( ${#builds[@]} != 1 )); then
        echo "coverage: expected one build of the package under dist-newstyle/coverage, found ${#builds[@]}; delete dist-newstyle/coverage and run it again" >&2
        exit 1
    fi
    build=${builds[0]}
    # Each run counts afresh: no tix file of an earlier run is summed.
    rm -rf "$build"/t/*/hpc/vanilla/tix
    cabal test all "${options[@]}"
    hpcdirs=() excludes=()
    mapfile -d '' dirs < <(find "$build" -type d -name mix -print0)
    for dir in "${dirs[@]}"; do
        hpcdirs+=(--hpcdir="$dir")
    done
    # The test suites are measured too: leave their own modules out.
    for unit in "$build"/t/*/build/*/*-tmp/extra-compilation-artifacts/hpc/vanilla/mix/*/; do
        excludes+=(--exclude="$(basename "$unit"):")
    done
    tix=$(mktemp --suffix=.tix)
    trap 'rm -f "$tix"' EXIT
    hpc sum --union "${excludes[@]}" "$build"/t/*/hpc/vanilla/tix/*.tix --output="$tix"
    # The per-line Haskell report reads the same summed tix file as
    # the totals below, so it costs no second test run. It reads only
    # the static way's mix folders, where the tix file came from:
    # hpc-codecov takes the first mix of a module it finds and never
    # checks its hash, so another way's copy, such as one left by an
    # older build, would give wrong lines. Its paths are physical, as
    # git's root is, so a checkout reached through a link keeps its
    # records. A stale report from an earlier run is removed first,
    # and a failed report costs only the per-line section: the totals
    # still print below.
    rm -f coverage/haskell.lcov
    hpc_codecov_args=()
    mapfile -d '' static_mix < <(find "$build" -type d -path '*/hpc/vanilla/mix' -print0)
    for dir in "${static_mix[@]}"; do
        hpc_codecov_args+=(--mix="$dir")
    done
    if ! hpc-codecov --format=lcov --src="$(pwd -P)/haskell/wmonad" --exclude=Paths_wmonad --out=coverage/haskell.lcov "${hpc_codecov_args[@]}" "$tix"; then
        rm -f coverage/haskell.lcov
        echo "coverage: the per-line Haskell report could not be written; the totals go on without it."
    fi
    hpc report "$tix" "${hpcdirs[@]}" >coverage/haskell.txt
    cat coverage/rust.txt coverage/haskell.txt

# Build the docs site.
docs:
    @just _not-built docs

# Walk the manual hardware checklist.
hw-test:
    @just _not-built hw-test

[private]
_not-built recipe:
    @echo "" >&2
    @echo "{{ recipe }}: not built yet: the code this recipe runs does not exist." >&2
    @echo "" >&2
    @echo "A task that needs it waits for the issue that builds it; ask in the issue" >&2
    @echo "if you cannot tell which one that is. See AGENTS.md, \"Commands\"." >&2
    @exit 1
