//! What a check reports when it refuses something.

/// One thing a check refuses: where it is, what is wrong and how to fix
/// it. Each check has its own refusal type.
pub(crate) trait Refusal {
    /// The check's name, as its subcommand spells it.
    const CHECK: &'static str;

    /// Text printed once after all the refusals, such as where the rules
    /// are.
    const TRAILER: &'static str = "";

    /// Where the problem is: a path, with a line number when there is one.
    /// Empty for a refusal about no one place.
    fn place(&self) -> String {
        String::new()
    }

    /// What is wrong, as a sentence.
    fn what(&self) -> String;

    /// How to fix it, as a sentence, naming the rule when there is one.
    fn fix(&self) -> String;

    /// The refusal as printed: a blank line, then `check: place: what`
    /// (or `check: what` with no place), then the fix, indented.
    fn show(&self) -> String {
        let place = self.place();
        if place.is_empty() {
            format!("\n{}: {}\n    {}", Self::CHECK, self.what(), self.fix())
        } else {
            format!(
                "\n{}: {place}: {}\n    {}",
                Self::CHECK,
                self.what(),
                self.fix()
            )
        }
    }

    /// Everything printed to stderr for these refusals: each one, a
    /// newline, then the trailer.
    fn stderr(refusals: &[Self]) -> String
    where
        Self: Sized,
    {
        format!("{}\n{}", report(refusals), Self::TRAILER)
    }
}

/// All of a check's refusals as one text, the way they go to stderr.
pub(crate) fn report<R: Refusal>(refusals: &[R]) -> String {
    refusals.iter().map(Refusal::show).collect()
}
