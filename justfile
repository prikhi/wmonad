# Recipes agents and CI run. A recipe whose code does not exist yet fails
# with a message saying so, never exits 0, so a stub can never read as a
# pass.

# List the recipes.
default:
    @just --list

# Format check, Markdown lint, spelling, rule files, prose, doc snippets,
# and the checks' own tests and mutation runs for what the branch changes
# (pre-push). The steps that always run share one time budget, and each
# step that runs only for some branches has its own, the mutation run's
# growing with the mutants in the diff (checks/test-budgets.toml).
check-fast:
    cargo run -q --locked -p xtask -- budget check-fast -- just _check-fast
    cargo run -q --locked -p xtask -- budget unsafe-crates -- cargo run -q --locked -p xtask -- unsafe-crates --since origin/master
    cargo run -q --locked -p xtask -- budget lint-settings -- just _lint-settings
    just _mutants-xtask

[private]
_check-fast:
    treefmt --ci
    markdownlint-cli2
    typos
    just copies
    cargo run -q --locked -p xtask -- rule-history
    cargo run -q --locked -p xtask -- prose .
    cargo run -q --locked -p xtask -- doc-snippets
    cargo run -q --locked -p xtask -- adr
    cargo run -q --locked -p xtask -- property-caps
    cargo run -q --locked -p xtask -- unsafe-placement
    cargo run -q --locked -p xtask -- agent-files
    cargo run -q --locked -p xtask -- no-em-dash
    cargo run -q --locked -p xtask -- core-reexports
    cargo run -q --locked -p xtask -- internal-fences
    cargo run -q --locked -p xtask -- changelog origin/master
    cargo run -q --locked -p xtask -- versions-lock origin/master
    cargo run -q --locked -p xtask -- no-sleep
    cargo run -q --locked -p xtask -- console-places
    cargo run -q --locked -p xtask -- log-targets
    hlint haskell/
    hlint --hint=checks/hlint-core.yaml haskell/wmonad/core
    hlint --hint=checks/hlint-runtime.yaml haskell/wmonad/runtime
    # The Haskell with -Werror, as the flake's build in CI has it, in a build
    # dir of its own so that `just test-hs` keeps its build.
    cabal build all --offline --enable-tests --ghc-options=-Werror --builddir=dist-newstyle/werror
    cargo clippy --workspace --all-targets --locked -- -D warnings
    # The examples in doc comments, which nextest does not run.
    cargo test --workspace --doc --locked
    cargo deny --offline check licenses bans sources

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
