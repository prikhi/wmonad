//! The helpers do what their docs say.

use std::fs;
use std::path::PathBuf;

use check_engine::{
    CouldNotRun, Entry, Input, Kind, Outcome, Place, Program, Ran, Refusal, Rules, Runner, Scope,
};
use check_engine_test_support::{Scripted, at_line, run_one, tree};
use test_assert::{assert_err, assert_matches, assert_ok, assert_one};

#[test]
fn scripted_answers_in_order_and_records_each_call() {
    let runner = Scripted::new().exits(1, "out").ran(Ran {
        code: None,
        stdout: String::new(),
        stderr: "killed".to_owned(),
    });
    let first = Program::new("hlint", "/root").args(["a.hs"]);
    let second = Program::new("ghc", "/root");
    let one = assert_ok!("the first answer", runner.run(&first));
    let two = assert_ok!("the second answer", runner.run(&second));
    assert_eq!((one.code, one.stdout.as_str()), (Some(1), "out"));
    assert_eq!((two.code, two.stderr.as_str()), (None, "killed"));
    assert_eq!(runner.calls(), [first, second]);
}

#[test]
fn scripted_can_fail_to_start_a_program() {
    let runner = Scripted::new().cannot_start();
    let err = assert_err!(
        "the run of a program that cannot start",
        runner.run(&Program::new("hlint", "."))
    );
    assert_eq!(err.name, "hlint");
    assert_eq!(err.source.kind(), std::io::ErrorKind::NotFound);
}

#[test]
#[should_panic(expected = "the script has no answer left")]
fn scripted_with_no_answer_left_fails_the_test() {
    let runner = Scripted::new();
    runner
        .run(&Program::new("hlint", "."))
        .unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn tree_writes_each_file_under_the_root() {
    let dir = tree(&[("a.md", "one\n"), ("b/c/d.rs", "two\n")]);
    assert_eq!(
        fs::read_to_string(dir.path().join("a.md")).unwrap(),
        "one\n"
    );
    assert_eq!(
        fs::read_to_string(dir.path().join("b/c/d.rs")).unwrap(),
        "two\n"
    );
}

/// A check that refuses each file it gets, after it reads it.
fn each_file(input: &Input<'_>, files: &[PathBuf]) -> Result<Vec<Refusal>, CouldNotRun> {
    let mut found = Vec::new();
    for path in files {
        let text = fs::read_to_string(input.root.join(path))?;
        found.push(Refusal::new(Place::File(path.clone()), text.trim(), "fix"));
    }
    Ok(found)
}

const MARKDOWN: Entry = Entry {
    name: "md",
    description: "a check of Markdown",
    rules: Rules {
        file: "r.md",
        section: None,
    },
    options: &[],
    kind: Kind::Files {
        scope: Scope {
            takes: r"\.md$",
            leaves_out: Some("^skip/"),
        },
        check: each_file,
    },
};

#[test]
fn run_one_gives_the_check_only_its_scope_from_the_root() {
    let dir = tree(&[
        ("a.md", "in scope"),
        ("b.rs", "not Markdown"),
        ("skip/c.md", "left out"),
    ]);
    let report = run_one(
        &MARKDOWN,
        dir.path(),
        &Scripted::new(),
        &["a.md", "b.rs", "skip/c.md"],
    );
    let checked = assert_one!("the checks run", report.checked());
    assert_eq!(checked.name, "md");
    let refusals = assert_matches!(
        "the outcome",
        &checked.outcome,
        Outcome::Refused(found) => found
    );
    let only = assert_one!("the refusals", refusals);
    assert_eq!(only.place(), &Place::File("a.md".into()));
    assert_eq!(only.what(), "in scope");
}

#[test]
fn at_line_is_a_refusal_at_that_line_with_no_details() {
    let refusal = at_line("a/b.md", 3, "it is wrong.", "Fix it.");
    assert_eq!(refusal.place(), &Place::Line("a/b.md".into(), 3));
    assert_eq!((refusal.what(), refusal.fix()), ("it is wrong.", "Fix it."));
    assert_eq!(refusal.details(), []);
}

#[test]
fn a_rule_answers_every_call_past_the_script() {
    let runner = Scripted::new().exits(3, "first").answering(|program| Ran {
        code: Some(0),
        stdout: program.name.to_string_lossy().into_owned(),
        stderr: String::new(),
    });
    let first = assert_ok!("the scripted answer", runner.run(&Program::new("a", ".")));
    let second = assert_ok!("the rule's answer", runner.run(&Program::new("b", ".")));
    let third = assert_ok!("the rule's answer", runner.run(&Program::new("c", ".")));
    assert_eq!(
        [first.stdout, second.stdout, third.stdout],
        ["first", "b", "c"]
    );
}

#[test]
fn a_scripted_runner_shows_its_script_and_calls() {
    let runner = Scripted::new().exits(0, "out").answering(|_| Ran {
        code: Some(0),
        stdout: String::new(),
        stderr: String::new(),
    });
    let shown = format!("{runner:?}");
    test_assert::assert_starts_with!("the runner as shown", "Scripted { answers: RefCell", &shown);
    test_assert::assert_contains!("the runner as shown", "rule: Some(\"a rule\")", &shown);
}
