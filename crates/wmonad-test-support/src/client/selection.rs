//! A client's side of the two selections: the clipboard
//! (`wl_data_device_manager`) and the primary selection
//! (`zwp_primary_selection_device_manager_v1`). Both work alike, so a test
//! of one runs for the other through [`Selection`].

use std::fmt::Debug;
use std::os::fd::{BorrowedFd, OwnedFd};

use wayland_client::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source, wl_seat,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1 as primary_manager,
    zwp_primary_selection_device_v1 as primary_device,
    zwp_primary_selection_offer_v1 as primary_offer,
    zwp_primary_selection_source_v1 as primary_source,
};

use super::{Client, Seen};

/// What a client has seen of one selection.
#[derive(Debug)]
pub struct SelectionSeen<O> {
    /// Each offer the compositor made, with the MIME types it offered.
    pub offers: Vec<(O, Vec<String>)>,
    /// The selection's offer, as the last `selection` event named it: None
    /// when there is none.
    pub selection: Option<O>,
    /// Each request to send this client's selection: the MIME type and the
    /// end of a pipe to write it to, oldest first.
    pub sends: Vec<(String, OwnedFd)>,
}

impl<O> Default for SelectionSeen<O> {
    fn default() -> Self {
        Self {
            offers: Vec::new(),
            selection: None,
            sends: Vec::new(),
        }
    }
}

impl<O: PartialEq> SelectionSeen<O> {
    /// The MIME types of the selection's offer: None when there is no
    /// selection.
    #[must_use]
    pub fn types(&self) -> Option<&[String]> {
        let selection = self.selection.as_ref()?;
        self.offers
            .iter()
            .find(|(offer, _)| offer == selection)
            .map(|(_, mimes)| mimes.as_slice())
    }

    /// Note the MIME type `mime` that `offer` offers.
    fn offered(&mut self, offer: &O, mime: String) {
        if let Some((_, mimes)) = self.offers.iter_mut().find(|(known, _)| known == offer) {
            mimes.push(mime);
        }
    }
}

/// One of the two selections, as a test drives it.
pub trait Selection {
    /// The selection's offer, which a reader receives from.
    type Offer: Proxy + PartialEq + Clone + Debug;
    /// A client's device of the selection on its seat.
    type Device;
    /// A source of the selection, which its owner offers.
    type Source;

    /// The device of `client` on its seat.
    fn device(client: &Client) -> Self::Device;
    /// A source of `client` that offers `mime`.
    fn source(client: &Client, mime: &str) -> Self::Source;
    /// Make `source` the selection, or clear it.
    fn set(device: &Self::Device, source: Option<&Self::Source>);
    /// Ask `offer`'s owner to write the selection as `mime` into `fd`.
    fn receive(offer: &Self::Offer, mime: &str, fd: BorrowedFd<'_>);
    /// What a client has seen of the selection.
    fn seen(seen: &Seen) -> &SelectionSeen<Self::Offer>;
    /// What a client has seen of the selection, to change.
    fn seen_mut(seen: &mut Seen) -> &mut SelectionSeen<Self::Offer>;
}

/// The clipboard, of `wl_data_device_manager`.
#[derive(Clone, Copy, Debug)]
pub struct Clipboard;

/// The primary selection, of `zwp_primary_selection_device_manager_v1`.
#[derive(Clone, Copy, Debug)]
pub struct Primary;

impl Selection for Clipboard {
    type Offer = wl_data_offer::WlDataOffer;
    type Device = wl_data_device::WlDataDevice;
    type Source = wl_data_source::WlDataSource;

    fn device(client: &Client) -> Self::Device {
        let seat: wl_seat::WlSeat = client.bind("wl_seat");
        let manager: wl_data_device_manager::WlDataDeviceManager =
            client.bind("wl_data_device_manager");
        manager.get_data_device(&seat, &client.queue_handle(), ())
    }

    fn source(client: &Client, mime: &str) -> Self::Source {
        let manager: wl_data_device_manager::WlDataDeviceManager =
            client.bind("wl_data_device_manager");
        let source = manager.create_data_source(&client.queue_handle(), ());
        source.offer(mime.to_owned());
        source
    }

    fn set(device: &Self::Device, source: Option<&Self::Source>) {
        device.set_selection(source, 0);
    }

    fn receive(offer: &Self::Offer, mime: &str, fd: BorrowedFd<'_>) {
        offer.receive(mime.to_owned(), fd);
    }

    fn seen(seen: &Seen) -> &SelectionSeen<Self::Offer> {
        &seen.clipboard
    }

    fn seen_mut(seen: &mut Seen) -> &mut SelectionSeen<Self::Offer> {
        &mut seen.clipboard
    }
}

impl Selection for Primary {
    type Offer = primary_offer::ZwpPrimarySelectionOfferV1;
    type Device = primary_device::ZwpPrimarySelectionDeviceV1;
    type Source = primary_source::ZwpPrimarySelectionSourceV1;

    fn device(client: &Client) -> Self::Device {
        let seat: wl_seat::WlSeat = client.bind("wl_seat");
        let manager: primary_manager::ZwpPrimarySelectionDeviceManagerV1 =
            client.bind("zwp_primary_selection_device_manager_v1");
        manager.get_device(&seat, &client.queue_handle(), ())
    }

    fn source(client: &Client, mime: &str) -> Self::Source {
        let manager: primary_manager::ZwpPrimarySelectionDeviceManagerV1 =
            client.bind("zwp_primary_selection_device_manager_v1");
        let source = manager.create_source(&client.queue_handle(), ());
        source.offer(mime.to_owned());
        source
    }

    fn set(device: &Self::Device, source: Option<&Self::Source>) {
        device.set_selection(source, 0);
    }

    fn receive(offer: &Self::Offer, mime: &str, fd: BorrowedFd<'_>) {
        offer.receive(mime.to_owned(), fd);
    }

    fn seen(seen: &Seen) -> &SelectionSeen<Self::Offer> {
        &seen.primary
    }

    fn seen_mut(seen: &mut Seen) -> &mut SelectionSeen<Self::Offer> {
        &mut seen.primary
    }
}

impl Client {
    /// Take the requests to send this client's selection `S` that came so
    /// far, oldest first.
    pub fn take_sends<S: Selection>(&mut self) -> Vec<(String, OwnedFd)> {
        std::mem::take(&mut S::seen_mut(&mut self.seen).sends)
    }
}

wayland_client::delegate_noop!(Seen: ignore wl_data_device_manager::WlDataDeviceManager);
wayland_client::delegate_noop!(Seen: ignore primary_manager::ZwpPrimarySelectionDeviceManagerV1);

impl Dispatch<wl_data_device::WlDataDevice, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                state.clipboard.offers.push((id, Vec::new()))
            }
            wl_data_device::Event::Selection { id } => state.clipboard.selection = id,
            _ => {}
        }
    }

    event_created_child!(Seen, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<primary_device::ZwpPrimarySelectionDeviceV1, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &primary_device::ZwpPrimarySelectionDeviceV1,
        event: primary_device::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            primary_device::Event::DataOffer { offer } => {
                state.primary.offers.push((offer, Vec::new()));
            }
            primary_device::Event::Selection { id } => state.primary.selection = id,
            _ => {}
        }
    }

    event_created_child!(Seen, primary_device::ZwpPrimarySelectionDeviceV1, [
        primary_device::EVT_DATA_OFFER_OPCODE => (primary_offer::ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for Seen {
    fn event(
        state: &mut Self,
        proxy: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_offer::Event::Offer { mime_type } = event {
            state.clipboard.offered(proxy, mime_type);
        }
    }
}

impl Dispatch<primary_offer::ZwpPrimarySelectionOfferV1, ()> for Seen {
    fn event(
        state: &mut Self,
        proxy: &primary_offer::ZwpPrimarySelectionOfferV1,
        event: primary_offer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let primary_offer::Event::Offer { mime_type } = event {
            state.primary.offered(proxy, mime_type);
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_data_source::Event::Send { mime_type, fd } = event {
            state.clipboard.sends.push((mime_type, fd));
        }
    }
}

impl Dispatch<primary_source::ZwpPrimarySelectionSourceV1, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &primary_source::ZwpPrimarySelectionSourceV1,
        event: primary_source::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let primary_source::Event::Send { mime_type, fd } = event {
            state.primary.sends.push((mime_type, fd));
        }
    }
}
