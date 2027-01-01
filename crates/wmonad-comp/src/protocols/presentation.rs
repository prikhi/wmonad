//! `wp_presentation`: when a client's frame was shown, on the monotonic
//! clock. A frame of an output also sends the frame callbacks that
//! `wl_surface` asks for, so both go out here.

use std::time::Duration;

use smithay::desktop::Window;
use smithay::desktop::utils::OutputPresentationFeedback;
use smithay::output::Output;
use smithay::reexports::wayland_protocols::wp::presentation_time::server::wp_presentation_feedback;
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::utils::{ClockSource as _, Monotonic};
use smithay::wayland::presentation::{PresentationState, Refresh};

use super::output::output_period;
use super::{Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `wp_presentation`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wp_presentation",
    2,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Stable,
);

/// Advertise the global on `display`, on the monotonic clock. The state is
/// only kept alive.
pub(crate) fn global(display: &DisplayHandle) -> PresentationState {
    PresentationState::new::<Comp>(display, Monotonic::ID as u32)
}

/// What became of a frame of an output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Frame {
    /// The frame was shown at the output's refresh at `due` on the
    /// compositor's clock: the headless pacing's slot, or the end of the
    /// nested backend's drawing. The nested frame timer keeps its frames a
    /// period or more apart; a redraw the host asks for itself, such as on
    /// an expose, can come sooner, as can the timer's frame after it, and
    /// share a count.
    Presented {
        /// When the frame's refresh was, on the compositor's clock.
        due: Duration,
    },
    /// The frame was not shown, such as one whose drawing failed.
    Discarded,
}

/// The output's refresh count at `due` on the compositor's clock, for a
/// refresh every `period`: it grows by one each period, so frames on
/// consecutive refreshes are one apart however late each was sent.
fn refresh_count(due: Duration, period: Duration) -> u64 {
    u64::try_from(due.as_nanos() / period.as_nanos().max(1)).unwrap_or(u64::MAX)
}

impl Comp {
    /// Tell each window that a frame of `output` passed: every surface of
    /// a window on it that asked for presentation feedback hears that the
    /// frame was presented, or discarded when it was not, and then every
    /// surface that asked for a frame callback gets one, so a client that
    /// waits for it before its next frame goes on drawing. A window on no
    /// output counts as on the first. The caller says what became of the
    /// frame: a frame with nothing new to draw counts as presented. A
    /// presented frame's refresh count is its refresh's on the
    /// compositor's clock, and its time is now, on the monotonic clock.
    #[expect(
        clippy::disallowed_methods,
        reason = "real time: Smithay's Clock::now, which moves onto the compositor's clock with #56"
    )]
    pub(crate) fn send_frames(&self, output: &Output, frame: Frame) {
        let mut feedback = OutputPresentationFeedback::new(output);
        for window in self.space.elements() {
            let primary = self.primary_output(window);
            let primary = &primary;
            window.take_presentation_feedback(
                &mut feedback,
                move |_, _| primary.clone(),
                |_, _| wp_presentation_feedback::Kind::empty(),
            );
        }
        if let Frame::Presented { due } = frame {
            let period = output_period(output);
            feedback.presented(
                self.clock.now(),
                Refresh::fixed(period),
                refresh_count(due, period),
                wp_presentation_feedback::Kind::empty(),
            );
        } else {
            feedback.discarded();
        }
        let now = self.time_clock.mono();
        for window in self.space.elements() {
            let primary = self.primary_output(window);
            let primary = &primary;
            // No throttle: a callback goes only to a window whose
            // primary output is the one presenting, never because
            // the frame is overdue on another output.
            window.send_frame(output, now, None, move |_, _| primary.clone());
        }
    }

    /// The output a window counts as on: its first output, or the
    /// first output when it is on none.
    fn primary_output(&self, window: &Window) -> Option<Output> {
        self.space
            .outputs_for_element(window)
            .into_iter()
            .next()
            .or_else(|| self.outputs.first().map(|first| first.output.clone()))
    }
}
