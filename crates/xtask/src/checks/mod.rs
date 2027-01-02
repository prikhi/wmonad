//! The repository checks, one module each, and the registry that
//! `xtask check` runs them from (ADR 0037).

use check_engine::registry::Hook;
use check_engine::{Entry, Kind, Rules, Scope, refusals};

pub(crate) mod adr;
pub(crate) mod agent_files;
pub(crate) mod ast_grep;
pub(crate) mod banned_call_locations;
pub(crate) mod budget;
pub(crate) mod c_bindings;
pub(crate) mod changelog;
pub(crate) mod commit_msg;
pub(crate) mod core_reexports;
pub(crate) mod doc_snippets;
pub(crate) mod frozen_vectors;
pub(crate) mod hlint;
pub(crate) mod hooks_file;
pub(crate) mod internal_fences;
pub(crate) mod log_targets;
pub(crate) mod mutate_configs;
pub(crate) mod no_em_dash;
pub(crate) mod no_sleep;
pub(crate) mod outside;
pub(crate) mod property_caps;
pub(crate) mod prose;
pub(crate) mod rule_history;
pub(crate) mod unsafe_crates;
pub(crate) mod unsafe_placement;
pub(crate) mod versions_lock;

/// Where `xtask check --write-hooks` writes the hooks file, from the root.
pub(crate) use hooks_file::HOOKS_FILE;

/// Rules in a whole file.
const fn whole(file: &'static str) -> Rules {
    Rules {
        file,
        section: None,
    }
}

/// Rules in one section of a file.
const fn section(file: &'static str, section: &'static str) -> Rules {
    Rules {
        file,
        section: Some(section),
    }
}

/// A scope that takes the files `takes` matches.
const fn takes(takes: &'static str) -> Scope {
    Scope {
        takes,
        leaves_out: None,
    }
}

/// Every check, in the order `xtask check` runs them.
pub(crate) const REGISTRY: &[Entry] = &[
    Entry {
        name: "rule-history",
        description: "no history in rule files",
        rules: whole("docs/agents/maintaining-rules.md"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^(AGENTS\.md|docs/agents/.*\.md)$"),
            check: |input, files| refusals(rule_history::run(input, files)),
        },
    },
    Entry {
        name: "prose",
        description: "plain-language prose",
        rules: section("docs/agents/docs-style.md", "Which standard applies"),
        options: &[],
        kind: Kind::Files {
            scope: Scope {
                takes: r"(^|/)(AGENTS|README)\.md$|^docs/.*\.md$",
                leaves_out: Some("(^|/)snippets/|(^|/)[^/]*CLAUDE[^/]*$"),
            },
            check: |input, files| refusals(prose::run(input, files)),
        },
    },
    Entry {
        name: "adr",
        description: "ADR shape",
        rules: whole("docs/adr/README.md"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^docs/adr/[0-9].*\.md$"),
            check: |input, files| refusals(adr::run(input, files)),
        },
    },
    Entry {
        name: "property-caps",
        description: "property case caps",
        rules: section("docs/agents/testing.md", "Time budgets"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"\.(rs|hs)$"),
            check: |input, files| refusals(property_caps::run(input, files)),
        },
    },
    Entry {
        name: "no-em-dash",
        description: "no em-dashes in Markdown",
        rules: whole("docs/agents/docs-style.md"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"\.md$"),
            check: |input, files| refusals(no_em_dash::run(input, files)),
        },
    },
    Entry {
        name: "no-sleep",
        description: "no sleeps in tests",
        rules: section("docs/agents/testing.md", "Rules"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^crates/[^/]+/(src|tests)/.*\.rs$|^haskell/[^/]+/test/.*\.hs$"),
            check: |input, files| refusals(no_sleep::run(input, files)),
        },
    },
    Entry {
        name: "banned-call-locations",
        description: "banned calls only in the files the data file lists",
        rules: section("docs/architecture.md", "9. Logging and diagnostics"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(
                r"^crates/.*\.rs$|^clippy\.toml$|^checks/banned-call-locations\.toml$",
            )),
            check: |input, _| refusals(banned_call_locations::run(input.root)),
        },
    },
    Entry {
        name: "log-targets",
        description: "no log targets written by hand",
        rules: section("docs/agents/logging.md", "Rust"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^crates/.*\.rs$"),
            check: |input, files| refusals(log_targets::run(input, files)),
        },
    },
    Entry {
        name: "agent-files",
        description: "agent rule file lengths",
        rules: section("docs/agents/maintaining-rules.md", "When a file grows"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(r"^(AGENTS\.md|CLAUDE\.md|docs/agents/)")),
            check: |input, _| refusals(agent_files::run(input.root)),
        },
    },
    Entry {
        name: "core-reexports",
        description: "the core stays private",
        rules: section("docs/agents/haskell.md", "Layout"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes("^haskell/wmonad/")),
            check: |input, _| refusals(core_reexports::run(input.root)),
        },
    },
    Entry {
        name: "internal-fences",
        description: "every Internal tree has its hlint fence",
        rules: section("docs/agents/haskell.md", "Code"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(r"^(haskell/|\.hlint\.yaml$)")),
            check: |input, _| refusals(internal_fences::run(input.root)),
        },
    },
    Entry {
        name: "unsafe-placement",
        description: "unsafe only in wmonad-backend",
        rules: section("docs/agents/rust.md", "Crates"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes("^crates/")),
            check: |input, _| refusals(unsafe_placement::run(input.root)),
        },
    },
    Entry {
        name: "doc-snippets",
        description: "the Haskell in the docs for people typechecks",
        rules: section("docs/agents/docs-style.md", "Markdown"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(r"^(README\.md|docs/)")),
            check: |input, _| refusals(doc_snippets::run(input)),
        },
    },
    Entry {
        name: "unsafe-crates",
        description: "shipped crates depend only on listed crates with unsafe",
        rules: section("docs/agents/rust.md", "Third-party crates with `unsafe`"),
        options: &[unsafe_crates::REPORTS],
        kind: Kind::Tree {
            hook: Hook::Out(
                "a full run takes 26 s of cargo-geiger, and CI reads reports that Nix builds once",
            ),
            check: |input, base| refusals(unsafe_crates::run(input, base)),
        },
    },
    Entry {
        name: "c-bindings",
        description: "no C binding outside wmonad-backend's allowed set",
        rules: section("docs/agents/rust.md", "Rules"),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(
                r"^(Cargo\.toml|Cargo\.lock|crates/[^/]+/Cargo\.toml|checks/c-bindings\.toml)$",
            )),
            check: |input, _| refusals(c_bindings::run(input)),
        },
    },
    Entry {
        name: "changelog",
        description: "a branch users can see adds a changelog fragment",
        rules: section("docs/agents/commits-and-prs.md", "Changelog fragments"),
        options: &[],
        kind: Kind::Branch {
            check: |input, base| refusals(changelog::run(input.root, base)),
        },
    },
    Entry {
        name: "versions-lock",
        description: "no line of the protocol's versions lock changes or goes",
        rules: whole("docs/adr/0012-versions-and-one-protocol-version.md"),
        options: &[],
        kind: Kind::Branch {
            check: |input, base| refusals(versions_lock::run(input.root, base)),
        },
    },
    Entry {
        name: "frozen-vectors",
        description: "no vector under protocol/vectors changes or goes",
        rules: whole("docs/adr/0007-proto-schema-and-generated-cbor-codecs.md"),
        options: &[],
        kind: Kind::Branch {
            check: |input, base| refusals(frozen_vectors::run(input.root, base)),
        },
    },
    Entry {
        name: "commit-msg",
        description: "commit message",
        rules: section("docs/agents/commits-and-prs.md", "The commit message"),
        options: &[],
        kind: Kind::Message {
            check: |input, message| refusals(commit_msg::run(input.root, message)),
        },
    },
    Entry {
        name: "hooks-file",
        description: "the hooks file is what the registry writes",
        rules: section(
            "docs/adr/0037-the-checks-run-from-one-registry.md",
            "Generated hooks",
        ),
        options: &[],
        kind: Kind::Tree {
            hook: Hook::On(takes(r"^(nix/checks\.json$|crates/(xtask|check-engine)/)")),
            check: |input, _| refusals(hooks_file::run(input.root, REGISTRY)),
        },
    },
    Entry {
        name: "hlint-core",
        description: "hlint: no clock or random source in the core",
        rules: section("docs/agents/haskell.md", "Design"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^haskell/wmonad/core/.*\.hs$"),
            check: |input, files| refusals(hlint::core(input, files)),
        },
    },
    Entry {
        name: "hlint-runtime",
        description: "hlint: runtime threads through effectful",
        rules: section("docs/agents/haskell.md", "Design"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^haskell/wmonad/runtime/.*\.hs$"),
            check: |input, files| refusals(hlint::runtime(input, files)),
        },
    },
    Entry {
        name: "ast-grep-call-stack",
        description: "ast-grep: a Haskell test helper that asserts has HasCallStack",
        rules: section("docs/agents/testing.md", "Rules"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^haskell/[^/]+/test(-[^/]+)?/.*\.hs$"),
            check: |input, files| refusals(ast_grep::call_stack(input, files)),
        },
    },
    Entry {
        name: "ast-grep-fake-wm",
        description: "ast-grep: a compositor test starts a fake WM only from FakeWmProgram",
        rules: section("docs/agents/testing.md", "Rules"),
        options: &[],
        kind: Kind::Files {
            scope: takes(r"^crates/wmonad-(comp|compositor)/tests/.*\.rs$"),
            check: |input, files| refusals(ast_grep::fake_wm(input, files)),
        },
    },
    Entry {
        name: "ast-grep-smithay-boundary",
        description: "ast-grep: only a protocol's adapter names Smithay's protocol code",
        rules: whole("docs/adr/0043-each-wayland-protocol-is-one-adapter-that-declares-its-row.md"),
        options: &[],
        kind: Kind::Files {
            scope: Scope {
                takes: r"^crates/wmonad-comp/src/.*\.rs$",
                // The adapters, the backends with their shared session
                // setup, and the state that keeps Smithay's state structs.
                leaves_out: Some(
                    r"^crates/wmonad-comp/src/(protocols/.*|state\.rs|headless\.rs|nested\.rs|serve\.rs)$",
                ),
            },
            check: |input, files| refusals(ast_grep::smithay_boundary(input, files)),
        },
    },
];

// A mode's option that clashes stops the build here (ADR 0037).
const _: () = check_engine::registry::assert_options(REGISTRY);

#[cfg(test)]
mod tests {
    use std::path::Path;

    use check_engine::registry::Registry;
    use test_assert::assert_ok;

    use super::*;

    #[test]
    fn the_registry_can_run() {
        assert_ok!("the registry", Registry::new(REGISTRY));
    }

    /// Each check with a file, and whether its scope takes it.
    const SCOPE_CASES: &[(&str, &str, bool)] = &[
        ("rule-history", "AGENTS.md", true),
        ("rule-history", "docs/agents/rust.md", true),
        ("rule-history", "x/AGENTS.md", false),
        ("rule-history", "docs/adr/0001-x.md", false),
        ("prose", "AGENTS.md", true),
        ("prose", "crates/test-assert/README.md", true),
        ("prose", "docs/architecture.md", true),
        ("prose", "docs/agents/rust.md", true),
        ("prose", "docs/snippets/x.md", false),
        ("prose", "docs/CLAUDE.md", false),
        ("prose", "CLAUDE.local.md", false),
        ("prose", "CHANGELOG.md", false),
        ("prose", "notes.md", false),
        ("prose", "docs/page.txt", false),
        ("adr", "docs/adr/0037-x.md", true),
        ("adr", "docs/adr/README.md", false),
        ("property-caps", "crates/a/src/lib.rs", true),
        ("property-caps", "haskell/wmonad/test/A.hs", true),
        ("property-caps", "docs/a.md", false),
        ("no-em-dash", "x/y.md", true),
        ("no-em-dash", "x/y.rs", false),
        ("no-sleep", "crates/x/tests/a.rs", true),
        ("no-sleep", "crates/x/src/lib.rs", true),
        ("no-sleep", "haskell/x/test/ATest.hs", true),
        ("no-sleep", "haskell/x/src/A.hs", false),
        ("no-sleep", "crates/x/benches/a.rs", false),
        ("banned-call-locations", "crates/a/src/main.rs", true),
        ("banned-call-locations", "crates/a/tests/t.rs", true),
        ("banned-call-locations", "crates/a/src/console.rs", true),
        (
            "banned-call-locations",
            "crates/wmonad-comp/src/log/stderr.rs",
            true,
        ),
        ("banned-call-locations", "clippy.toml", true),
        (
            "banned-call-locations",
            "checks/banned-call-locations.toml",
            true,
        ),
        ("banned-call-locations", "crates/a/README.md", false),
        ("banned-call-locations", "docs/architecture.md", false),
        ("log-targets", "crates/a/src/lib.rs", true),
        ("log-targets", "crates/a/tests/b.rs", true),
        ("log-targets", "docs/a.rs.md", false),
        ("log-targets", "haskell/a/A.rs", false),
        ("hlint-core", "haskell/wmonad/core/WMonad/Core.hs", true),
        (
            "hlint-core",
            "haskell/wmonad/runtime/WMonad/Runtime.hs",
            false,
        ),
        (
            "hlint-runtime",
            "haskell/wmonad/runtime/WMonad/Runtime.hs",
            true,
        ),
        ("hlint-runtime", "haskell/wmonad/core/WMonad/Core.hs", false),
        (
            "ast-grep-call-stack",
            "haskell/wmonad/test/RunTest.hs",
            true,
        ),
        (
            "ast-grep-call-stack",
            "haskell/wmonad/test/WMonad/Test/Socket.hs",
            true,
        ),
        (
            "ast-grep-call-stack",
            "haskell/wmonad/test-assert/src/Test/Assert.hs",
            true,
        ),
        (
            "ast-grep-call-stack",
            "haskell/wmonad/core/WMonad/Core.hs",
            false,
        ),
        (
            "ast-grep-call-stack",
            "haskell/wmonad/test/Main.cabal",
            false,
        ),
        (
            "ast-grep-fake-wm",
            "crates/wmonad-comp/tests/supervisor.rs",
            true,
        ),
        (
            "ast-grep-fake-wm",
            "crates/wmonad-comp/tests/log_hub/jsonl.rs",
            true,
        ),
        (
            "ast-grep-fake-wm",
            "crates/wmonad-compositor/tests/control.rs",
            true,
        ),
        (
            "ast-grep-fake-wm",
            "crates/wmonad-compositor/src/main.rs",
            false,
        ),
        (
            "ast-grep-fake-wm",
            "crates/wmonad-test-support/src/wm.rs",
            false,
        ),
        ("ast-grep-fake-wm", "crates/wmonad-proto/tests/a.rs", false),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/apply.rs",
            true,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/wm/link.rs",
            true,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/protocols/seat.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/state.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/headless.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/nested.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/src/serve.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-comp/tests/globals.rs",
            false,
        ),
        (
            "ast-grep-smithay-boundary",
            "crates/wmonad-compositor/src/main.rs",
            false,
        ),
        ("agent-files", "AGENTS.md", true),
        ("agent-files", "CLAUDE.md", true),
        ("agent-files", "docs/agents/ref/a.md", true),
        ("agent-files", "docs/adr/0001-x.md", false),
        ("core-reexports", "haskell/wmonad/wmonad.cabal", true),
        ("core-reexports", "haskell/wmonad-status/A.hs", false),
        ("internal-fences", "haskell/wmonad/core/A.hs", true),
        ("internal-fences", ".hlint.yaml", true),
        ("internal-fences", "checks/hlint-core.yaml", false),
        ("unsafe-placement", "crates/wmonad-comp/src/lib.rs", true),
        ("unsafe-placement", "docs/agents/rust.md", false),
        ("doc-snippets", "docs/snippets/A.hs", true),
        ("doc-snippets", "README.md", true),
        ("doc-snippets", "crates/a/README.md", false),
        ("hooks-file", "nix/checks.json", true),
        ("hooks-file", "crates/xtask/src/checks/mod.rs", true),
        ("hooks-file", "crates/check-engine/src/hooks.rs", true),
        (
            "hooks-file",
            "crates/check-engine-test-support/src/lib.rs",
            false,
        ),
        ("c-bindings", "Cargo.toml", true),
        ("c-bindings", "Cargo.lock", true),
        ("c-bindings", "crates/wmonad-comp/Cargo.toml", true),
        ("c-bindings", "checks/c-bindings.toml", true),
        ("c-bindings", "crates/wmonad-comp/src/lib.rs", false),
        ("c-bindings", "checks/unsafe-crates.toml", false),
        ("c-bindings", "docs/agents/rust.md", false),
        ("hooks-file", "nix/checks.json.orig", false),
    ];

    #[test]
    fn each_check_takes_its_files_and_no_others() {
        let registry = Registry::new(REGISTRY).unwrap();
        // Every case that the registry answers the other way, all at once.
        let wrong: Vec<&(&str, &str, bool)> = SCOPE_CASES
            .iter()
            .filter(|&&(check, path, picked)| registry.picks(check, Path::new(path)) != picked)
            .collect();
        assert_eq!(wrong, Vec::<&(&str, &str, bool)>::new());
    }
}
