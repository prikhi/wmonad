//! How a joined WM's end is told: one record of what happened to each
//! joined WM, and one function that says which diagnostic, if any, its end
//! raises.
//!
//! The compositor adds to the record as things happen: a planned restart
//! asked, a fault it saw in the WM's session, the WM's connection closing
//! or failing, the wait after that passing, the WM's exit. The first of
//! them that settles the end decides it, and the rest add nothing: so a
//! WM's end raises at most one diagnostic, and nothing of one WM's end
//! reaches the next WM, which gets a record of its own.

use std::process::ExitStatus;

/// What happened to one joined WM, in the order the compositor learns it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// A planned restart, as mod+q asks, ended it.
    pub(crate) planned: bool,
    /// The compositor saw a fault in the WM's session, in the user's words.
    pub(crate) fault: Option<String>,
    /// The WM's connection closed or failed, in the user's words.
    pub(crate) closed: Option<String>,
    /// The wait after the connection closed passed with the WM alive.
    pub(crate) wait_passed: bool,
    /// How the WM exited, once the supervisor reaped it.
    pub(crate) exit: Option<ExitStatus>,
}

/// What a WM's end comes to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Not settled yet: the compositor waits for more.
    Pending,
    /// A planned restart: no failure, so no diagnostic.
    Planned,
    /// The compositor stops the WM, for what it saw: WMONAD-0004.
    Stopped(String),
    /// The WM exited by itself: WMONAD-0001.
    Exited(ExitStatus),
}

/// What `facts` come to. A planned restart outranks the rest, a fault the
/// compositor saw comes next, then a closed connection whose wait passed,
/// and an exit last: an exit within the wait after a close is the WM's own.
pub(crate) fn verdict(facts: &Facts) -> Verdict {
    if facts.planned {
        return Verdict::Planned;
    }
    if let Some(saw) = &facts.fault {
        return Verdict::Stopped(saw.clone());
    }
    if let (Some(saw), true) = (&facts.closed, facts.wait_passed) {
        return Verdict::Stopped(saw.clone());
    }
    facts.exit.map_or(Verdict::Pending, Verdict::Exited)
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    /// An exit with status `code`.
    fn exit(code: i32) -> ExitStatus {
        ExitStatus::from_raw(code << 8)
    }

    /// What the compositor saw of a closed connection.
    fn saw() -> String {
        "the WM closed its connection to the compositor".to_owned()
    }

    /// A fault the compositor saw.
    fn fault() -> String {
        "the WM sent a message the compositor could not read".to_owned()
    }

    /// The stop for what the compositor saw.
    fn stopped(text: String) -> Verdict {
        Verdict::Stopped(text)
    }

    /// An end by the signal `signal`.
    fn killed(signal: i32) -> ExitStatus {
        ExitStatus::from_raw(signal)
    }

    /// The paths of a WM's end with no closed connection, each with its
    /// name, what happened and what it comes to.
    fn plain_paths() -> Vec<(&'static str, Facts, Verdict)> {
        vec![
            ("nothing yet", Facts::default(), Verdict::Pending),
            (
                "an exit by itself",
                Facts {
                    exit: Some(exit(3)),
                    ..Facts::default()
                },
                Verdict::Exited(exit(3)),
            ),
            (
                "a kill from outside",
                Facts {
                    exit: Some(killed(9)),
                    ..Facts::default()
                },
                Verdict::Exited(killed(9)),
            ),
        ]
    }

    /// The paths of a WM's end after its connection closed, or that a
    /// fault or a planned restart decides.
    fn later_paths() -> Vec<(&'static str, Facts, Verdict)> {
        vec![
            (
                "a closed connection, waiting",
                Facts {
                    closed: Some(saw()),
                    ..Facts::default()
                },
                Verdict::Pending,
            ),
            (
                "a closed connection, then an exit within the wait",
                Facts {
                    closed: Some(saw()),
                    exit: Some(killed(15)),
                    ..Facts::default()
                },
                Verdict::Exited(killed(15)),
            ),
            (
                "a closed connection whose wait passed",
                Facts {
                    closed: Some(saw()),
                    wait_passed: true,
                    ..Facts::default()
                },
                stopped(saw()),
            ),
            (
                "a closed connection whose wait passed, then the stop's exit",
                Facts {
                    closed: Some(saw()),
                    wait_passed: true,
                    exit: Some(exit(7)),
                    ..Facts::default()
                },
                stopped(saw()),
            ),
            (
                "a fault the compositor saw",
                Facts {
                    fault: Some(fault()),
                    ..Facts::default()
                },
                stopped(fault()),
            ),
            (
                "a fault, then the stop's exit",
                Facts {
                    fault: Some(fault()),
                    exit: Some(killed(15)),
                    ..Facts::default()
                },
                stopped(fault()),
            ),
            (
                "a planned restart",
                Facts {
                    planned: true,
                    ..Facts::default()
                },
                Verdict::Planned,
            ),
            (
                "a planned restart, then its closed connection and its wait",
                Facts {
                    planned: true,
                    closed: Some(saw()),
                    wait_passed: true,
                    ..Facts::default()
                },
                Verdict::Planned,
            ),
            (
                "a planned restart, then its exit",
                Facts {
                    planned: true,
                    exit: Some(killed(15)),
                    ..Facts::default()
                },
                Verdict::Planned,
            ),
        ]
    }

    #[test]
    fn every_path_of_a_wms_end_comes_to_one_verdict() {
        for (name, facts, expected) in plain_paths().into_iter().chain(later_paths()) {
            assert_eq!(verdict(&facts), expected, "{name}");
        }
    }
}
