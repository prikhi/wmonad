//! A fake WM that answers each manage cycle in a mode the test picks.
//!
//! The modes are on time, late, out of order, wrong and never. A test that drives the cycle
//! picks one mode per cycle, as the deadline tests and the cycle's state
//! machine do (`docs/architecture.md`, section 11).

use std::collections::{BTreeSet, VecDeque};

use wmonad_proto::generated::log::LogFilterSet;
use wmonad_proto::generated::outputs::Rect;
use wmonad_proto::generated::session::{Command, Event, ManageFinish, ManageStart};
use wmonad_proto::generated::windows::SetGeometry;
use wmonad_proto::wire::Framed as _;

use super::{FakeAnswer, FakeWm, WM_ROLE, version};

/// Play a WM on this process's stdin, when this test binary was started
/// as one. Whether it played one.
///
/// [`super::FakeWmProgram::this_test`] starts it so, with [`WM_ROLE`] set.
/// It says hello at version 1.0, then answers every cycle on time with
/// the column layout until the compositor closes the socket.
///
/// # Panics
///
/// When the compositor refuses the hello, or a frame does not come whole
/// within the read bound.
#[must_use]
#[track_caller]
pub fn serve_as_wm() -> bool {
    if std::env::var_os(WM_ROLE).is_none() {
        return false;
    }
    let mut wm = FakeWm::on_stdin();
    wm.send(&FakeWm::hello_bytes(vec![version(1, 0)]));
    let answer = wm.read_answer();
    assert!(
        matches!(answer, FakeAnswer::Ack(..)),
        "the compositor refused the fake WM: {answer:?}"
    );
    ModalWm::new(wm).serve_until_closed();
    true
}

/// A window id the compositor never gives: it counts its ids up from 1.
pub const UNKNOWN_WINDOW: u64 = u64::MAX;

/// Where a wrong answer places [`UNKNOWN_WINDOW`].
const UNKNOWN_RECT: Rect = Rect {
    x: 0,
    y: 0,
    width: 100,
    height: 100,
};

/// How the fake answers one cycle. Each answer but a wrong one carries
/// the fake's layout ([`ModalWm::layout`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// At once.
    OnTime,
    /// Only at [`ModalWm::release`], or after the next out-of-order one.
    Late,
    /// At once, followed by every answer held back, oldest first: so a
    /// newer cycle's answer comes before an older one's.
    OutOfOrder,
    /// At once, with one more command: one that places
    /// [`UNKNOWN_WINDOW`], a window the compositor never opened.
    Wrong,
    /// Never.
    Silent,
}

/// A fake WM that learns the outputs and windows from the cycles it
/// serves, lays the windows out, and answers each cycle in a [`Mode`].
#[derive(Debug)]
pub struct ModalWm {
    wm: FakeWm,
    /// The first output it heard of: its name and rectangle.
    screen: Option<(String, Rect)>,
    /// The ids of the open windows.
    windows: BTreeSet<u64>,
    /// The answers held back, oldest first.
    held: VecDeque<ManageFinish>,
    /// The state the next answer saves, as a WM saves its state.
    saving: Option<Vec<u8>>,
}

impl ModalWm {
    /// The fake `wm`, knowing no output and no window yet.
    #[must_use]
    pub const fn new(wm: FakeWm) -> Self {
        Self {
            wm,
            screen: None,
            windows: BTreeSet::new(),
            held: VecDeque::new(),
            saving: None,
        }
    }

    /// Save `state` with the next answer, as a WM sends its state when it
    /// changes.
    pub fn save(&mut self, state: Vec<u8>) {
        self.saving = Some(state);
    }

    /// The fake underneath, for what the modes do not cover.
    pub const fn wm(&mut self) -> &mut FakeWm {
        &mut self.wm
    }

    /// Read the next cycle, learn its events, answer it as `mode` says,
    /// and return it. A log filter that comes before it is read and
    /// dropped.
    ///
    /// # Panics
    ///
    /// When no `ManageStart` comes whole within the read bound, or a write
    /// fails.
    #[track_caller]
    pub fn serve(&mut self, mode: Mode) -> ManageStart {
        let start = self.wm.read_start();
        self.learn(&start.events);
        let mut answer = ManageFinish {
            seq: start.seq,
            commands: self.layout(),
            saved_state: self.saving.take(),
        };
        match mode {
            Mode::OnTime => self.wm.send_message(&answer),
            Mode::Late => self.held.push_back(answer),
            Mode::OutOfOrder => {
                self.wm.send_message(&answer);
                self.release();
            }
            Mode::Wrong => {
                answer.commands.push(Command::SetGeometry(SetGeometry {
                    window: UNKNOWN_WINDOW,
                    rect: UNKNOWN_RECT,
                }));
                self.wm.send_message(&answer);
            }
            Mode::Silent => {}
        }
        start
    }

    /// Answer every cycle on time until the compositor closes the socket,
    /// as a WM that runs its whole session does, and drop each log filter
    /// it is sent.
    ///
    /// # Panics
    ///
    /// When a frame does not come whole within the read bound, or a write
    /// fails.
    #[track_caller]
    pub fn serve_until_closed(&mut self) {
        while self.wm.wait_for_more() {
            if self.wm.next_frame_type() == ManageStart::FRAME_TYPE {
                self.serve(Mode::OnTime);
            } else {
                drop(self.wm.read_message::<LogFilterSet>());
            }
        }
    }

    /// Send every answer held back, oldest first.
    ///
    /// # Panics
    ///
    /// When a write fails.
    #[track_caller]
    pub fn release(&mut self) {
        while let Some(answer) = self.held.pop_front() {
            self.wm.send_message(&answer);
        }
    }

    /// The commands that lay out the open windows: side by side in
    /// columns of equal width across the first output it heard of, in the
    /// order of their ids. None before it heard of an output.
    ///
    /// # Panics
    ///
    /// Never: an edge lies inside the output, whose size fits both types.
    #[must_use]
    #[track_caller]
    pub fn layout(&self) -> Vec<Command> {
        let Some((_, screen)) = &self.screen else {
            return Vec::new();
        };
        let count = u64::try_from(self.windows.len()).expect("a count of windows");
        let edge = |column: u64| {
            let edge = u64::from(screen.width) * column / count;
            u32::try_from(edge).expect("an edge inside the output")
        };
        self.windows
            .iter()
            .zip(0..)
            .map(|(&window, column)| {
                let (left, right) = (edge(column), edge(column + 1));
                Command::SetGeometry(SetGeometry {
                    window,
                    rect: Rect {
                        x: screen.x + i32::try_from(left).expect("an edge inside the output"),
                        y: screen.y,
                        width: right - left,
                        height: screen.height,
                    },
                })
            })
            .collect()
    }

    /// Keep what `events` say of the outputs and windows.
    fn learn(&mut self, events: &[Event]) {
        for event in events {
            match event {
                Event::OutputConnected(connected) => match &mut self.screen {
                    Some((name, rect)) if *name == connected.output => *rect = connected.rect,
                    Some(_) => {}
                    None => self.screen = Some((connected.output.clone(), connected.rect)),
                },
                Event::WindowOpened(opened) => {
                    self.windows.insert(opened.window);
                }
                Event::WindowClosed(closed) => {
                    self.windows.remove(&closed.window);
                }
                Event::ClockChanged(_)
                | Event::WindowChanged(_)
                | Event::PointerEntered(_)
                | Event::PointerClicked(_)
                | Event::PointerEnteredOutput(_)
                | Event::PointerClickedOutput(_)
                | Event::SpawnFailed(_) => {}
            }
        }
    }
}

impl FakeWm {
    /// The next `ManageStart`, past the log filters that come before it.
    #[track_caller]
    fn read_start(&mut self) -> ManageStart {
        loop {
            let (number, length) = self.whole_frame();
            if number != LogFilterSet::FRAME_TYPE {
                return self.read_message();
            }
            self.input.drain(..length);
        }
    }
}
