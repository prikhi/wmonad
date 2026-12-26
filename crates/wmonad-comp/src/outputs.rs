//! Outputs the compositor makes up itself: the nested window, and the
//! virtual outputs of the headless backend, which can come and go.

use std::time::Duration;

use smithay::output::{Mode, Output, PhysicalProperties, Subpixel};
use smithay::reexports::wayland_server::backend::GlobalId;
use smithay::utils::{Physical, Size, Transform};

use crate::state::Comp;

/// Refresh rate of a made-up output, in millihertz.
const REFRESH_MHZ: i32 = 60_000;

/// One refresh period of an output that refreshes `refresh_mhz` times in
/// 1000 seconds, or of a made-up output when it names no rate.
pub(crate) fn frame_period(refresh_mhz: i32) -> Duration {
    const NANOS_MHZ: u64 = 1_000_000_000_000;
    match u64::try_from(refresh_mhz) {
        Ok(mhz) if mhz > 0 => Duration::from_nanos(NANOS_MHZ / mhz),
        _ => frame_period(REFRESH_MHZ),
    }
}

/// One refresh period of a made-up output, such as a headless one.
pub(crate) fn made_up_frame_period() -> Duration {
    frame_period(REFRESH_MHZ)
}

/// An output this compositor created, with its `wl_output` global.
pub(crate) struct VirtualOutput {
    pub(crate) output: Output,
    global: GlobalId,
}

impl Comp {
    /// Add an output of `size` to the right of the others, and advertise
    /// it to clients.
    pub(crate) fn add_output(
        &mut self,
        name: &str,
        size: Size<i32, Physical>,
        transform: Transform,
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
            refresh: REFRESH_MHZ,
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

    /// Tell each window that a frame of `output` passed: every surface of
    /// it that asked for a frame callback gets one, so a client that waits
    /// for it before its next frame goes on drawing.
    pub(crate) fn send_frames(&self, output: &Output) {
        let now = self.started.elapsed();
        for window in self.space.elements() {
            window.send_frame(output, now, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
    }

    /// Change the size of an existing output, and tell the WM.
    pub(crate) fn resize_output(&self, output: &Output, size: Size<i32, Physical>) {
        output.change_current_state(
            Some(Mode {
                size,
                refresh: REFRESH_MHZ,
            }),
            None,
            None,
            None,
        );
        self.output_placed(&output.name());
    }
}
