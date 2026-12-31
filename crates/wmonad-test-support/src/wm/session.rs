//! A compositor's WM session on one end of a socket pair, and a fake WM on
//! the other, with the event loop that runs the session.
//!
//! Also the window events a session tells its WM and the commands a WM
//! answers with.

use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use calloop::EventLoop;
use jiff::Timestamp;
use test_assert::assert_matches;
use wmonad_comp::wm::session::{Carried, SessionEnd, SessionReport, WmSession};
use wmonad_comp::wm::tap::{NoTap, Tap};
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::{Closed, Opened, Props, Raise};

use super::FakeWm;
use crate::clock::FakeClock;
use crate::turns::until_filled;

/// What a session reported, in order.
pub type Reports = Vec<SessionReport>;

/// The spawn number of a [`SessionRun`]'s WM: not the first WM's 0, so
/// a test sees the number reach what the session tells its tap.
pub const SPAWN: u32 = 7;

/// A session whose hello is done, its fake WM, and what it reported.
///
/// The session's clock stands at the Unix epoch until the test moves it.
#[derive(Debug)]
pub struct SessionRun {
    /// The loop that runs the session.
    pub event_loop: EventLoop<'static, Reports>,
    /// The compositor's side.
    pub session: WmSession<Reports>,
    /// The WM's side.
    pub wm: FakeWm,
    /// What the session reported, in order.
    pub reports: Reports,
    /// The clock that gives each cycle its `now`.
    pub clock: FakeClock,
}

impl SessionRun {
    /// A session with nothing read past its hello.
    ///
    /// # Panics
    ///
    /// When the event loop or the session cannot be made.
    #[must_use]
    #[track_caller]
    pub fn new() -> Self {
        Self::with_rest(Vec::new())
    }

    /// A session whose hello left `rest` unread.
    ///
    /// # Panics
    ///
    /// When the event loop or the session cannot be made.
    #[must_use]
    #[track_caller]
    pub fn with_rest(rest: Vec<u8>) -> Self {
        Self::tapped(rest, Rc::new(NoTap))
    }

    /// A session whose hello left `rest` unread, telling `tap` its bytes.
    ///
    /// # Panics
    ///
    /// When the event loop or the session cannot be made.
    #[must_use]
    #[track_caller]
    pub fn tapped(rest: Vec<u8>, tap: Rc<dyn Tap>) -> Self {
        let event_loop = EventLoop::try_new().expect("make an event loop");
        let (mut agreed, wm) = FakeWm::agreed(rest);
        agreed.spawn = SPAWN;
        let clock = FakeClock::at(Timestamp::UNIX_EPOCH);
        let session = WmSession::open(
            &event_loop.handle(),
            agreed,
            Arc::new(clock.clone()),
            tap,
            Carried::default(),
            |report, reports: &mut Reports| reports.push(report),
        )
        .expect("open the session");
        Self {
            event_loop,
            session,
            wm,
            reports: Vec::new(),
            clock,
        }
    }

    /// Answer `start` with no command, and wait until the session reported
    /// the answer.
    ///
    /// # Panics
    ///
    /// When the answer cannot be sent, or no report comes in time.
    #[track_caller]
    pub fn answer_empty(&mut self, start: &ManageStart) {
        let before = self.reports.len();
        self.wm.send_message(&ManageFinish {
            seq: start.seq,
            commands: Vec::new(),
            saved_state: None,
        });
        self.until_reports(before + 1);
    }

    /// Dispatch once, without waiting.
    ///
    /// # Panics
    ///
    /// When the dispatch fails.
    #[track_caller]
    pub fn turn(&mut self) {
        self.event_loop
            .dispatch(Some(Duration::ZERO), &mut self.reports)
            .expect("dispatch");
    }

    /// Dispatch until the session reported `count` times in all.
    ///
    /// # Panics
    ///
    /// When a dispatch fails, or the reports do not come in time.
    #[track_caller]
    pub fn until_reports(&mut self, count: usize) {
        let Self {
            event_loop,
            reports,
            ..
        } = self;
        until_filled("report", &mut None, |done| {
            event_loop
                .dispatch(Some(Duration::from_millis(50)), reports)
                .expect("dispatch");
            if reports.len() >= count {
                *done = Some(());
            }
        });
    }

    /// The session's end, once it came, as the last report.
    ///
    /// # Panics
    ///
    /// When a dispatch fails, or the end does not come in time.
    #[track_caller]
    pub fn ended(&mut self) -> &SessionEnd {
        let Self {
            event_loop,
            reports,
            ..
        } = self;
        until_filled("end of the session", &mut None, |done| {
            if matches!(reports.last(), Some(SessionReport::Ended(_))) {
                *done = Some(());
                return;
            }
            event_loop
                .dispatch(Some(Duration::from_millis(50)), reports)
                .expect("dispatch");
        });
        assert_matches!("the last report", self.reports.last(), Some(SessionReport::Ended(why)) => why)
    }
}

impl Default for SessionRun {
    fn default() -> Self {
        Self::new()
    }
}

/// The event that opens `window`, with no title and no app id.
#[must_use]
pub const fn opened(window: u64) -> Event {
    opened_titled(window, String::new())
}

/// The event that opens `window` with the title `title` and no app id.
#[must_use]
pub const fn opened_titled(window: u64, title: String) -> Event {
    Event::WindowOpened(Opened {
        window,
        props: Props {
            title,
            app_id: String::new(),
            x11: None,
        },
    })
}

/// The event that closes `window`.
#[must_use]
pub const fn closed(window: u64) -> Event {
    Event::WindowClosed(Closed { window })
}

/// The command that raises `window`.
#[must_use]
pub const fn raise(window: u64) -> Command {
    Command::Raise(Raise { window })
}
