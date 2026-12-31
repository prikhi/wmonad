//! `wl_output`: the outputs the compositor makes up itself, the nested
//! window and the headless backend's virtual outputs, each with a global
//! of its own. Smithay's output manager also makes the
//! `zxdg_output_manager_v1` global, whose row is in [`super::xdg_output`].

use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{Logical, Physical, Rectangle, Size, Transform};
use smithay::wayland::output::{OutputHandler, OutputManagerState};

use std::time::Duration;

use super::{Origin, Phase, Row, Scope};
use crate::held::HeldOutput;
use crate::outputs::{frame_period, usable_refresh};
use crate::state::Comp;

/// `wl_output`'s row.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "wl_output",
    4,
    Scope::EachOutput,
    Origin::Wayland,
    Phase::Stable,
);

/// Make the output manager with its `zxdg_output_manager_v1` global on
/// `display`; each output adds its own `wl_output`.
pub(crate) fn global(display: &DisplayHandle) -> OutputManagerState {
    OutputManagerState::new_with_xdg_output::<Comp>(display)
}

impl OutputHandler for Comp {}

/// An output this compositor created, with its `wl_output` global.
pub(crate) struct VirtualOutput {
    pub(crate) output: Output,
    global: GlobalId,
}

/// The refresh rate of `output`'s current mode, in millihertz, or a
/// made-up output's rate when it has no mode or its mode names none.
pub(crate) fn current_refresh(output: &Output) -> i32 {
    usable_refresh(output.current_mode().map_or(0, |mode| mode.refresh))
}

/// One refresh period of `output`, as its current mode gives it, or
/// of a made-up output when it has no mode or its mode names no rate.
pub(crate) fn output_period(output: &Output) -> Duration {
    frame_period(current_refresh(output))
}

/// An output named `name` with no mode yet, made up by wmonad rather than
/// read from a screen.
pub(crate) fn virtual_output(name: &str) -> Output {
    Output::new(
        name.to_owned(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "wmonad".into(),
            model: "virtual".into(),
            serial_number: String::new(),
        },
    )
}

impl Comp {
    /// Add an output of `size` that refreshes `refresh_mhz` times in 1000
    /// seconds to the right of the others, and advertise it to clients. A
    /// rate of zero or less becomes a made-up output's rate.
    pub(crate) fn add_output(
        &mut self,
        name: &str,
        size: Size<i32, Physical>,
        transform: Transform,
        refresh_mhz: i32,
    ) -> Output {
        let output = virtual_output(name);
        let global = output.create_global::<Self>(&self.display_handle);
        let x = self
            .space
            .outputs()
            .filter_map(|o| self.space.output_geometry(o))
            .map(|g| g.loc.x + g.size.w)
            .max()
            .unwrap_or(0);
        let mode = Mode {
            size,
            refresh: usable_refresh(refresh_mhz),
        };
        output.change_current_state(Some(mode), Some(transform), None, Some((x, 0).into()));
        output.set_preferred(mode);
        self.space.map_output(&output, (x, 0));
        self.outputs.push(VirtualOutput {
            output: output.clone(),
            global,
        });
        self.output_placed(name);
        output
    }

    /// Remove the output called `name` and withdraw its global. Returns
    /// false when no such output exists.
    pub(crate) fn remove_output(&mut self, name: &str) -> bool {
        let Some(index) = self.outputs.iter().position(|o| o.output.name() == name) else {
            return false;
        };
        let gone = self.outputs.remove(index);
        self.space.unmap_output(&gone.output);
        self.display_handle.remove_global::<Self>(gone.global);
        true
    }

    /// Change the size of an existing output, keeping its refresh rate,
    /// and tell the WM.
    pub(crate) fn resize_output(&self, output: &Output, size: Size<i32, Physical>) {
        output.change_current_state(
            Some(Mode {
                size,
                refresh: current_refresh(output),
            }),
            None,
            None,
            None,
        );
        self.output_placed(&output.name());
    }

    /// The names of the outputs, in the order the compositor added them.
    pub(crate) fn output_names(&self) -> Vec<String> {
        self.outputs.iter().map(|o| o.output.name()).collect()
    }

    /// The place of the output called `name` in the global space, while it
    /// is in the space.
    pub(crate) fn output_place(&self, name: &str) -> Option<Rectangle<i32, Logical>> {
        let output = self.outputs.iter().find(|o| o.output.name() == name)?;
        self.space.output_geometry(&output.output)
    }

    /// Each output, in the order the compositor added them.
    pub(crate) fn held_outputs(&self) -> Vec<HeldOutput> {
        self.outputs
            .iter()
            .map(|virtual_output| {
                let output = &virtual_output.output;
                HeldOutput {
                    name: output.name(),
                    place: self.space.output_geometry(output),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use smithay::output::Mode;
    use smithay::utils::{Physical, Size, Transform};

    use crate::chords::ReservedChords;
    use crate::clock::Clock;
    use crate::clock::fake::FakeClock;
    use crate::error::HeadlessError;
    use crate::serve;
    use crate::state::Session;

    fn session() -> Session {
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::default());
        let (_event_loop, session) =
            serve::start(ReservedChords::default(), HeadlessError::Wayland, clock)
                .expect("start a session");
        session
    }

    fn refresh_of(output: &smithay::output::Output) -> i32 {
        output.current_mode().expect("a mode").refresh
    }

    #[test]
    fn current_refresh_and_output_period_read_the_mode_and_make_up_the_rest() {
        use std::time::Duration;

        use super::{current_refresh, output_period, virtual_output};
        let bare = virtual_output("bare");
        assert_eq!(current_refresh(&bare), 60_000, "no mode");
        assert_eq!(output_period(&bare), Duration::from_nanos(16_666_666));
        for (refresh, expected, period) in [
            (144_000, 144_000, 6_944_444),
            (0, 60_000, 16_666_666),
            (-5_000, 60_000, 16_666_666),
        ] {
            bare.change_current_state(
                Some(Mode {
                    size: Size::<i32, Physical>::from((1920, 1080)),
                    refresh,
                }),
                None,
                None,
                None,
            );
            assert_eq!(current_refresh(&bare), expected, "a mode at {refresh} mHz");
            assert_eq!(output_period(&bare), Duration::from_nanos(period));
        }
    }

    #[test]
    fn add_output_keeps_a_positive_rate_and_falls_back_for_zero_or_less() {
        let mut session = session();
        for (index, (given, expected)) in [
            (144_000, 144_000),
            (60_000, 60_000),
            (0, 60_000),
            (-1, 60_000),
            (-120_000, 60_000),
        ]
        .into_iter()
        .enumerate()
        {
            let output = session.comp.add_output(
                &format!("output-{index}"),
                Size::<i32, Physical>::from((1920, 1080)),
                Transform::Normal,
                given,
            );
            assert_eq!(refresh_of(&output), expected, "rate {given} mHz");
        }
    }

    #[test]
    fn resize_output_keeps_the_refresh_and_changes_the_size() {
        let mut session = session();
        let output = session.comp.add_output(
            "fast",
            Size::<i32, Physical>::from((1920, 1080)),
            Transform::Normal,
            144_000,
        );
        session
            .comp
            .resize_output(&output, Size::<i32, Physical>::from((800, 600)));
        let mode = output.current_mode().expect("a mode after the resize");
        assert_eq!(mode.size, Size::<i32, Physical>::from((800, 600)));
        assert_eq!(mode.refresh, 144_000, "a resize keeps the refresh");
    }

    #[test]
    fn resize_output_falls_back_when_the_mode_names_no_rate() {
        let mut session = session();
        let output = session.comp.add_output(
            "unrated",
            Size::<i32, Physical>::from((1920, 1080)),
            Transform::Normal,
            144_000,
        );
        for bad in [0, -5_000] {
            output.change_current_state(
                Some(Mode {
                    size: Size::<i32, Physical>::from((1920, 1080)),
                    refresh: bad,
                }),
                None,
                None,
                None,
            );
            session
                .comp
                .resize_output(&output, Size::<i32, Physical>::from((800, 600)));
            assert_eq!(
                refresh_of(&output),
                60_000,
                "a mode at {bad} mHz falls back"
            );
        }
    }
}
