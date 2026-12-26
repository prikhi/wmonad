//! A client's side of `zwp_linux_dmabuf_v1`: the buffer formats the
//! compositor says it can import.

use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_v1;

use super::Seen;

impl Dispatch<zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        event: zwp_linux_dmabuf_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            zwp_linux_dmabuf_v1::Event::Format { format } => state.dmabuf_formats.push(format),
            zwp_linux_dmabuf_v1::Event::Modifier { format, .. } => {
                state.dmabuf_formats.push(format);
            }
            _ => {}
        }
    }
}
