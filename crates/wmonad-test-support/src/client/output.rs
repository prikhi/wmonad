//! A client's side of `wl_output` and `zxdg_output_manager_v1`: what it
//! hears of each output.

use wayland_client::protocol::wl_output;
use wayland_client::{Connection, Dispatch, QueueHandle, WEnum};
use wayland_protocols::xdg::xdg_output::zv1::client::{
    zxdg_output_manager_v1 as xdg_output_manager, zxdg_output_v1 as xdg_output,
};

use super::{Client, Seen};

/// What a client heard of one output it bound.
#[derive(Debug)]
pub struct HeardOutput {
    /// Its `wl_output`.
    pub output: wl_output::WlOutput,
    /// The name `wl_output` gave it.
    pub name: Option<String>,
    /// The size of its current mode, in physical pixels.
    pub mode: Option<(i32, i32)>,
    /// The refresh of its current mode, in millihertz.
    pub refresh: Option<i32>,
    /// How many times its `done` came, each closing a batch of its state.
    pub done: usize,
    /// Its place in the global space, as its xdg output gave it.
    pub logical_position: Option<(i32, i32)>,
    /// Its size in the global space, as its xdg output gave it.
    pub logical_size: Option<(i32, i32)>,
}

impl Client {
    /// Bind every `wl_output` global, in the order the compositor
    /// advertised them, and hear of each from then on in
    /// [`Seen::outputs_heard`].
    #[must_use]
    pub fn bind_outputs(&mut self) -> Vec<wl_output::WlOutput> {
        let first = self.seen.outputs_heard.len();
        let bound: Vec<HeardOutput> = self
            .seen
            .globals
            .iter()
            .filter(|g| g.1 == "wl_output")
            .enumerate()
            .map(|(offset, &(name, _, version))| HeardOutput {
                output: self.registry.bind::<wl_output::WlOutput, usize, Seen>(
                    name,
                    version.min(4),
                    &self.queue.handle(),
                    first + offset,
                ),
                name: None,
                mode: None,
                refresh: None,
                done: 0,
                logical_position: None,
                logical_size: None,
            })
            .collect();
        let outputs = bound.iter().map(|heard| heard.output.clone()).collect();
        self.seen.outputs_heard.extend(bound);
        outputs
    }

    /// Ask the xdg output manager for the xdg output of each output this
    /// client bound, so their places come into [`Seen::outputs_heard`].
    #[track_caller]
    pub fn ask_xdg_outputs(&self) {
        let manager: xdg_output_manager::ZxdgOutputManagerV1 = self.bind("zxdg_output_manager_v1");
        for (index, heard) in self.seen.outputs_heard.iter().enumerate() {
            manager.get_xdg_output(&heard.output, &self.queue.handle(), index);
        }
    }
}

impl Dispatch<wl_output::WlOutput, usize> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        data: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(heard) = state.outputs_heard.get_mut(*data) else {
            return;
        };
        match event {
            wl_output::Event::Name { name } => heard.name = Some(name),
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                refresh,
            } if flags.contains(wl_output::Mode::Current) => {
                heard.mode = Some((width, height));
                heard.refresh = Some(refresh);
            }
            wl_output::Event::Done => heard.done += 1,
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(Seen: ignore xdg_output_manager::ZxdgOutputManagerV1);

impl Dispatch<xdg_output::ZxdgOutputV1, usize> for Seen {
    fn event(
        state: &mut Self,
        _: &xdg_output::ZxdgOutputV1,
        event: xdg_output::Event,
        data: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let Some(heard) = state.outputs_heard.get_mut(*data) else {
            return;
        };
        match event {
            xdg_output::Event::LogicalPosition { x, y } => heard.logical_position = Some((x, y)),
            xdg_output::Event::LogicalSize { width, height } => {
                heard.logical_size = Some((width, height));
            }
            _ => {}
        }
    }
}
