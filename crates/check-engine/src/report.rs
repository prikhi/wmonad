//! The report of a run: each check's outcome, the text a person reads and
//! the exit code.

use std::fmt::{self, Write};

use crate::refusal::{CouldNotRun, Detail, Place, Refusal};
use crate::registry::Rules;

/// The exit code of a command line that cannot be parsed: `EX_USAGE` in
/// `sysexits.h`. It is not 2, so that 2 always means a check did not run.
pub const USAGE: u8 = 64;

/// How one check ended.
#[derive(Debug)]
pub enum Outcome {
    /// It refused nothing.
    Passed,
    /// It refused these, one or more.
    Refused(Vec<Refusal>),
    /// It could not run.
    CouldNotRun(CouldNotRun),
}

impl Outcome {
    /// The outcome of a check's result.
    #[must_use]
    pub fn of(result: Result<Vec<Refusal>, CouldNotRun>) -> Self {
        match result {
            Ok(found) if found.is_empty() => Self::Passed,
            Ok(found) => Self::Refused(found),
            Err(why) => Self::CouldNotRun(why),
        }
    }
}

/// One check of a run and how it ended.
#[derive(Debug)]
pub struct Checked {
    /// The check's name.
    pub name: &'static str,
    /// Its rules, named after its refusals.
    pub rules: Rules,
    /// How it ended.
    pub outcome: Outcome,
}

/// Every check of one run, in the order they ran.
#[derive(Debug)]
pub struct Report {
    checked: Vec<Checked>,
}

impl Report {
    /// The report of `checked`.
    #[must_use]
    pub const fn new(checked: Vec<Checked>) -> Self {
        Self { checked }
    }

    /// The checks, in the order they ran.
    #[must_use]
    pub fn checked(&self) -> &[Checked] {
        &self.checked
    }

    /// The exit code, one bit for each outcome: 0 when every check passed,
    /// 1 when one refused, 2 when one could not run, 3 for both.
    #[must_use]
    pub fn exit_code(&self) -> u8 {
        let any = |pick: fn(&Outcome) -> bool| self.checked.iter().any(|c| pick(&c.outcome));
        let refused = any(|o| matches!(o, Outcome::Refused(_)));
        let broken = any(|o| matches!(o, Outcome::CouldNotRun(_)));
        match (refused, broken) {
            (false, false) => 0,
            (true, false) => 1,
            (false, true) => 2,
            (true, true) => 3,
        }
    }

    /// The text a person reads: each refusal, each check's count and its
    /// rules, and a closing line that names the checks that refused and
    /// those that could not run. A run where every check passed shows
    /// nothing.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::new();
        let mut refused = Vec::new();
        let mut broken = Vec::new();
        for checked in &self.checked {
            match &checked.outcome {
                Outcome::Passed => {}
                Outcome::Refused(found) => {
                    for refusal in found {
                        render_refusal(&mut text, checked.name, refusal);
                    }
                    push(
                        &mut text,
                        format_args!("{} refused. Rules: {}\n\n", found.len(), checked.rules),
                    );
                    refused.push(checked.name);
                }
                Outcome::CouldNotRun(why) => {
                    push(
                        &mut text,
                        format_args!("{}: could not run: {why}\n\n", checked.name),
                    );
                    broken.push(checked.name);
                }
            }
        }
        let mut closing = Vec::new();
        if !refused.is_empty() {
            closing.push(format!("Refused: {}.", refused.join(", ")));
        }
        if !broken.is_empty() {
            closing.push(format!("Could not run: {}.", broken.join(", ")));
        }
        if !closing.is_empty() {
            push(&mut text, format_args!("{}\n", closing.join(" ")));
        }
        text
    }
}

/// Add `args` to `text`. Writing to a `String` cannot fail.
fn push(text: &mut String, args: fmt::Arguments<'_>) {
    text.write_fmt(args).unwrap_or_default();
}

/// One refusal: `check: place: what`, then its details, then the fix, both
/// indented, then a blank line.
fn render_refusal(text: &mut String, check: &str, refusal: &Refusal) {
    match refusal.place() {
        Place::Nowhere => {
            push(text, format_args!("{check}: {}\n", refusal.what()));
        }
        place => {
            push(text, format_args!("{check}: {place}: {}\n", refusal.what()));
        }
    }
    for detail in refusal.details() {
        render_detail(text, detail);
    }
    push(text, format_args!("    {}\n\n", refusal.fix()));
}

/// A detail, by its kind: a quote marked `>`, and a tool's output marked
/// `|`, each line indented.
fn render_detail(text: &mut String, detail: &Detail) {
    let (mark, body) = match detail {
        Detail::Quote(quoted) => ('>', quoted),
        Detail::ToolOutput(output) => ('|', output),
    };
    for line in body.trim_end().lines() {
        push(text, format_args!("    {mark} {line}\n"));
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;

    const RULES: Rules = Rules {
        file: "docs/rules.md",
        section: Some("Prose"),
    };

    fn checked(name: &'static str, outcome: Outcome) -> Checked {
        Checked {
            name,
            rules: RULES,
            outcome,
        }
    }

    fn refusal(line: usize) -> Refusal {
        Refusal::new(
            Place::Line("a.md".into(), line),
            "the line is wrong.",
            "Fix the line.",
        )
    }

    fn broken() -> Outcome {
        Outcome::CouldNotRun(CouldNotRun::from(io::Error::other("no git")))
    }

    #[test]
    fn exit_codes_hold_one_bit_for_each_outcome() {
        let code = |outcomes: Vec<Outcome>| {
            Report::new(outcomes.into_iter().map(|o| checked("c", o)).collect()).exit_code()
        };
        assert_eq!(code(vec![]), 0);
        assert_eq!(code(vec![Outcome::Passed]), 0);
        assert_eq!(
            code(vec![Outcome::Passed, Outcome::Refused(vec![refusal(1)])]),
            1
        );
        assert_eq!(code(vec![broken(), Outcome::Passed]), 2);
        assert_eq!(code(vec![Outcome::Refused(vec![refusal(1)]), broken()]), 3);
    }

    #[test]
    fn a_clean_run_shows_nothing() {
        let report = Report::new(vec![checked("a", Outcome::Passed)]);
        assert_eq!(report.render(), "");
    }

    #[test]
    fn refusals_show_with_their_count_rules_and_closing_line() {
        let report = Report::new(vec![
            checked("a", Outcome::Refused(vec![refusal(1), refusal(2)])),
            checked("b", Outcome::Passed),
            checked("c", broken()),
            checked("d", Outcome::Refused(vec![refusal(3)])),
        ]);
        assert_eq!(
            report.render(),
            "a: a.md:1: the line is wrong.\n    Fix the line.\n\n\
             a: a.md:2: the line is wrong.\n    Fix the line.\n\n\
             2 refused. Rules: docs/rules.md, \"Prose\"\n\n\
             c: could not run: no git\n\n\
             d: a.md:3: the line is wrong.\n    Fix the line.\n\n\
             1 refused. Rules: docs/rules.md, \"Prose\"\n\n\
             Refused: a, d. Could not run: c.\n"
        );
    }

    #[test]
    fn a_run_that_only_could_not_run_names_only_those() {
        let report = Report::new(vec![checked("c", broken())]);
        assert_eq!(
            report.render(),
            "c: could not run: no git\n\nCould not run: c.\n"
        );
    }

    #[test]
    fn each_kind_of_detail_has_its_own_mark() {
        let refused = Refusal::new(Place::Nowhere, "it is wrong.", "Fix it.")
            .with(Detail::Quote("one; two\nthree".to_owned()))
            .with(Detail::ToolOutput(
                "a.hs:1: Warning\n  Found: x\n\n".to_owned(),
            ));
        let report = Report::new(vec![checked("c", Outcome::Refused(vec![refused]))]);
        assert_eq!(
            report.render(),
            "c: it is wrong.\n    > one; two\n    > three\n    | a.hs:1: Warning\n    |   Found: x\n    Fix it.\n\n\
             1 refused. Rules: docs/rules.md, \"Prose\"\n\nRefused: c.\n"
        );
    }

    #[test]
    fn a_whole_file_shows_without_a_line() {
        let refused = Refusal::new(Place::File("x.md".into()), "bad.", "Fix.");
        let report = Report::new(vec![checked("c", Outcome::Refused(vec![refused]))]);
        assert_eq!(report.render().lines().next(), Some("c: x.md: bad."));
    }

    #[test]
    fn of_tells_the_three_outcomes_apart() {
        test_assert::assert_matches!("an empty result", Outcome::of(Ok(vec![])), Outcome::Passed);
        test_assert::assert_matches!(
            "a result with a refusal",
            Outcome::of(Ok(vec![refusal(1)])),
            Outcome::Refused(found) if found.len() == 1
        );
        test_assert::assert_matches!(
            "an error",
            Outcome::of(Err(CouldNotRun::from(io::Error::other("x")))),
            Outcome::CouldNotRun(_)
        );
    }
}
