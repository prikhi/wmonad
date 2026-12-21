//! What a check reports when it refuses something.

use std::fmt;

/// One thing a check refuses: where it is, what is wrong and how to fix
/// it. Each check has its own refusal type.
pub(crate) trait Refusal {
    /// The check's name, as its subcommand spells it.
    const CHECK: &'static str;

    /// Text printed once after all the refusals, such as where the rules
    /// are.
    const TRAILER: &'static str = "";

    /// Where the problem is: a path, with a line number when there is one.
    fn place(&self) -> String;

    /// What is wrong, as a sentence.
    fn what(&self) -> String;

    /// How to fix it, as a sentence, naming the rule when there is one.
    fn fix(&self) -> String;
}

/// A refusal printed the way the checks print them: a blank line, then
/// `check: place: what`, then the fix, indented.
#[derive(Debug)]
pub(crate) struct Shown<'a, R>(pub(crate) &'a R);

impl<R: Refusal> fmt::Display for Shown<'_, R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let r = self.0;
        write!(
            f,
            "\n{}: {}: {}\n    {}",
            R::CHECK,
            r.place(),
            r.what(),
            r.fix()
        )
    }
}

/// All of a check's refusals as one text, the way they go to stderr.
pub(crate) fn report<R: Refusal>(refusals: &[R]) -> String {
    refusals.iter().map(|r| Shown(r).to_string()).collect()
}
