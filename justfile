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
# run share one, and each step that runs only for some branches has its
# own, the mutation run's growing with the mutants in the diff
# (checks/test-budgets.toml).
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
        # The budget grows with the mutants in the diff (checks/test-budgets.toml).
        count=$(cargo mutants "${packages[@]}" --in-diff "$diff" --list | wc -l)
        cargo run -q --locked -p xtask -- budget mutants --units "$count" -- \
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
# protocol's line in protocol/versions.lock (ADR 0012). The `wmonad-gen`
# flake check fails when the committed files differ from what this writes.
gen:
    cargo run -q --locked -p xtask -- gen

# Run the compositor nested in a window on your X11 session. Clients
# connect through the socket it logs.
nested:
    cargo run --locked -p wmonad-compositor -- --nested

# Run every benchmark (docs/agents/testing.md, "Measuring"): each crate's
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
# the git folder, whose build folders stay between runs. Fails only when
# a side cannot build or run, never on a slower benchmark.
bench-compare BASE:
    #!/usr/bin/env bash
    set -euo pipefail
    tree=$({{ just_executable() }} _base-tree '{{ BASE }}')
    trap 'git worktree remove --force "$tree"' EXIT
    out=${tree%/tree}
    base=$(git -C "$tree" rev-parse HEAD)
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
    binaries branch
    # Each benchmark runs for 1 s, not tango's 100 ms, with its outlier
    # filter on: one interrupt in a short sample swung a fast row by tens of
    # percent on CI. tango exits 1 when a benchmark is slower, marked `*`,
    # and also when it fails, such as when a benchmark panics or BASE has no tango
    # benchmarks. A failure prints an `Error:` line on stderr, as a Rust
    # `main` that returns an error does, and ends the run.
    compare() {
        local code=0
        "$1" compare "$2" -t 1 -o </dev/null 2>"$out/stderr" || code=$?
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
# here, and each side's totals are shown. The worktree's build folders
# are those of `bench-compare`, and stay between runs.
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
        awk '/^TOTAL/ { print "Rust: " $4 " of regions, " $7 " of functions, " $10 " of lines (" $9 " of " $8 " lines missed)" }' "$1/coverage/rust.txt"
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
    ((base_ran && branch_ran))

# The report a pull request gets against BASE, as Markdown in FILE
# (docs/agents/testing.md, "Measuring"): what `bench-compare` and
# `coverage-compare` found that moved, with their full tables folded
# below (ADR 0039). Its header names BASE and HEAD,
# the commit it reports on (CI passes the pull request's head, since it
# measures the merge commit). A part that cannot run says so and the
# report goes on, so this recipe fails only when FILE cannot be written.
pr-report BASE FILE HEAD="HEAD":
    #!/usr/bin/env bash
    set -uo pipefail
    base=$(git rev-parse --short --verify --quiet '{{ BASE }}^{commit}') || base='{{ BASE }}'
    head=$(git rev-parse --short --verify --quiet '{{ HEAD }}^{commit}') || head='{{ HEAD }}'
    parts=$(mktemp -d)
    trap 'rm -rf "$parts"' EXIT
    # Each part's output, cleaned: tango redraws its progress with carriage
    # returns and clears each line it rewrites with ESC [2K, even into a
    # file. A part that cannot run says so at its end.
    run() {
        local code=0
        {{ just_executable() }} "$1" '{{ BASE }}' 2>&1 | sed 's/\x1b\[[0-9;]*[A-Za-z]//g; s/\r//g' >"$parts/$1" || code=$?
        if ((code != 0)); then
            echo "\`just $1\` could not run (exit $code); its output is in the tables below." >>"$parts/$1.failed"
        fi
    }
    run bench-compare
    run coverage-compare
    # The benchmarks that moved: a Rust row whose change is past the
    # largest change of its binary in the noise pass, either way; a new
    # bench target; a Haskell row that tasty-bench marks slower or faster
    # than its baseline. A row that floods the log hub on its own thread
    # swings with the machine more than any change can show, so it counts
    # neither as noise nor as a move.
    moved() {
        awk '
            function abs(x) { return x < 0 ? -x : x }
            /^== Rust noise: / { mode = "noise"; bin = $4; next }
            /^== Rust: .* is new on the branch/ { mode = "new"; bin = $3; news[bin] = 1; next }
            /^== Rust: / { mode = "branch"; bin = $3; next }
            /^== Haskell: / { mode = "haskell"; next }
            /^== / { mode = ""; next }
            /^[^ ].*\[.*\][ \t]+[+-][0-9.]+%/ {
                if ($1 ~ /beside_a_flood/) next
                change = $NF; gsub(/[%*]/, "", change); change += 0
                if (mode == "noise" && abs(change) > noise[bin]) noise[bin] = abs(change)
                if (mode == "branch") { rows++; rbin[rows] = bin; rname[rows] = $1; rchange[rows] = change }
                next
            }
            mode == "haskell" && /: +OK/ { name = $0; sub(/:.*/, "", name); gsub(/^ +/, "", name); next }
            mode == "haskell" && /(slower|faster) than baseline/ { line = $0; gsub(/^ +/, "", line); hs[++hsn] = name ": " line; next }
            END {
                for (r = 1; r <= rows; r++) {
                    if (abs(rchange[r]) > noise[rbin[r]]) {
                        printf "- Rust `%s` `%s`: %+.2f%%, past its noise of %.2f%%\n", rbin[r], rname[r], rchange[r], noise[rbin[r]]
                        shown++
                    }
                }
                for (b in news) { printf "- Rust `%s`: new on the branch, timed alone\n", b; shown++ }
                for (h = 1; h <= hsn; h++) { printf "- Haskell %s\n", hs[h]; shown++ }
                if (!shown) print "No benchmark moved past its noise."
            }
        ' "$parts/bench-compare"
    }
    # The coverage lines that differ between the two sides.
    covered() {
        awk '
            /^== Coverage on this branch/ { side = 2; n = 0; next }
            /^== Coverage on / { side = 1; n = 0; next }
            side && NF { lines[side, ++n] = $0; count[side] = n }
            END {
                if (!count[1] || !count[2]) { print "Only one side ran; see the tables below."; exit }
                for (i = 1; i <= count[2]; i++) {
                    if (lines[1, i] != lines[2, i]) { printf "- base `%s`, branch `%s`\n", lines[1, i], lines[2, i]; shown++ }
                }
                if (!shown) print "Coverage is the same on both sides."
            }
        ' "$parts/coverage-compare"
    }
    tables() {
        echo "<details><summary>The tables of \`just $1\`</summary>"
        echo
        echo '```text'
        cat "$parts/$1"
        echo '```'
        echo
        echo '</details>'
        cat "$parts/$1.failed" 2>/dev/null
    }
    {
        echo '<!-- wmonad-report -->'
        echo "## Benchmarks and coverage of $head against $base"
        echo
        echo "A signal for the reviewer, never a target. Each benchmark tool first compares $base with itself on the same machine; only a change past that noise is listed."
        echo
        echo '### Benchmarks'
        echo
        moved
        echo
        tables bench-compare
        echo
        echo '### Coverage'
        echo
        covered
        echo
        tables coverage-compare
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

# Measure what the tests cover (docs/agents/testing.md, "Measuring"):
# llvm-cov's summary of the Rust in coverage/rust.txt, and hpc's of the
# Haskell libraries in coverage/haskell.txt. Test code is left out.
coverage:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p coverage
    cargo llvm-cov nextest --workspace --locked --summary-only --output-path coverage/rust.txt
    # A program that a test starts, such as `wmonad version`, reads no
    # earlier tix file: reading one writes a warning to its stderr, which
    # the tests check.
    # The test programs link statically, whatever the cabal config says, so
    # hpc writes under one way's folder, hpc/vanilla, on every machine.
    options=(--offline --enable-tests --enable-coverage --disable-executable-dynamic --builddir=dist-newstyle/coverage --ghc-options=-with-rtsopts=--read-tix-file=no)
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
