//! `wl_output`: the outputs the compositor makes up itself, the nested
//! window and the headless backend's virtual outputs, each with a global
//! of its own. Smithay's output manager also makes the
//! `zxdg_output_manager_v1` global, whose row is in [`super::xdg_output`].

use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::wayland_server::DisplayHandle;
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{Logical, Physical, Rectangle, Size, Transform};
use smithay::wayland::output::{OutputHandler, OutputManagerState};

use super::{Origin, Phase, Row, Scope};
use crate::held::HeldOutput;
use crate::outputs::REFRESH_MHZ;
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
        let output = Output::new(
            name.to_owned(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "wmonad".into(),
                model: "virtual".into(),
                serial_number: String::new(),
            },
        );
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
            refresh: if refresh_mhz > 0 {
                refresh_mhz
            } else {
                REFRESH_MHZ
            },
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
        // A mode without a rate is not a refresh a client can pace by.
        let refresh = match output.current_mode().map(|mode| mode.refresh) {
            Some(refresh) if refresh > 0 => refresh,
            _ => REFRESH_MHZ,
        };
        output.change_current_state(Some(Mode { size, refresh }), None, None, None);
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
