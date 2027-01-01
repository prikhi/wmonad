//! Wayland clients of a compositor, for tests that open windows and press
//! keys.
//!
//! The test's own client connects to the headless compositor in the same
//! process, or to a compositor in another process by its socket's path. A
//! client program, such as a real terminal, runs as a child process of the
//! headless compositor's test.
//!
//! With the headless compositor the client never blocks on a roundtrip,
//! since the server runs in the same thread: each exchange lets the server
//! and then the client handle what the other sent. With a compositor in
//! another process, a round trip waits for it, up to the wait it is given.

use std::os::fd::{AsRawFd as _, OwnedFd};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use rustix::io::{FdFlags, fcntl_setfd};
use test_assert::{assert_ok, assert_some, hint};
use wayland_client::DispatchError;
use wayland_client::backend::WaylandError;
use wayland_client::backend::protocol::ProtocolError;
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_offer, wl_keyboard, wl_pointer, wl_registry,
    wl_seat, wl_shm, wl_shm_pool, wl_subcompositor, wl_subsurface, wl_surface,
};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::presentation_time::client::{wp_presentation, wp_presentation_feedback};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1;
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wmonad_comp::headless::Headless;

use crate::clock::RealDeadline;
use crate::process::{Running, readable};
use crate::socket::connect_at;

mod dmabuf;
mod output;
mod popup;
mod selection;

pub use output::HeardOutput;
pub use popup::OpenPopup;
pub use selection::{Clipboard, Primary, Selection, SelectionSeen};

/// A window that [`Client::open_drawn_window`] opened and drew.
#[derive(Debug)]
pub struct DrawnWindow {
    /// Its surface, which shows its buffer.
    pub surface: wl_surface::WlSurface,
    /// Its xdg toplevel.
    pub toplevel: xdg_toplevel::XdgToplevel,
}

/// What a presentation feedback said of a frame that was presented.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presented {
    /// When the frame was presented, on the clock the compositor named.
    pub time: Duration,
    /// How long one refresh of the output takes; zero when unknown.
    pub refresh: Duration,
    /// The output's refresh count at that frame.
    pub seq: u64,
}

/// What the test client has seen.
#[derive(Debug, Default)]
pub struct Seen {
    /// Every global: its name, interface and version.
    pub globals: Vec<(u32, String, u32)>,
    /// Whether a configure of its xdg surface came.
    pub configured: bool,
    /// Each key pressed, as its evdev code, in order.
    pub keys: Vec<u32>,
    /// Each key released, in order.
    pub released: Vec<u32>,
    /// The modifiers held now, as the last `modifiers` event gave them.
    pub mods_depressed: u32,
    /// Each pressed key with the modifiers held when it arrived.
    pub keys_with_mods: Vec<(u32, u32)>,
    /// The size of each toplevel configure, in order.
    pub sizes: Vec<(i32, i32)>,
    /// How many frame callbacks came: each says the compositor drew a
    /// frame after the commit that asked for it.
    pub frames: usize,
    /// How many of the client's own `wl_display.sync` round trips the
    /// compositor answered: [`Client::from_socket`]'s and
    /// [`Client::roundtrip_within`]'s.
    pub roundtrips: usize,
    /// The time, in milliseconds, of each frame callback's `done`, in
    /// the order they came.
    pub frame_times: Vec<u32>,
    /// What it has seen of the primary selection.
    pub primary: SelectionSeen<ZwpPrimarySelectionOfferV1>,
    /// What it has seen of the clipboard.
    pub clipboard: SelectionSeen<wl_data_offer::WlDataOffer>,
    /// The clock the compositor's presentation times are on, as its
    /// `wp_presentation` global named it.
    pub presentation_clock: Option<u32>,
    /// How many presentation feedbacks said their frame was presented.
    pub presented: usize,
    /// What the last feedback that said its frame was presented told.
    pub last_presented: Option<Presented>,
    /// What each feedback that said its frame was presented told,
    /// oldest first.
    pub presented_frames: Vec<Presented>,
    /// How many presentation feedbacks said their frame was discarded.
    pub discarded: usize,
    /// What it heard of each output that [`Client::bind_outputs`] bound,
    /// in the order of the binding.
    pub outputs_heard: Vec<HeardOutput>,
    /// The place each popup configure gave, relative to the popup's
    /// parent: x, y, width and height, in order.
    pub popup_places: Vec<(i32, i32, i32, i32)>,
    /// The token of each reposition the compositor answered, in order.
    pub popup_repositions: Vec<u32>,
    /// Each buffer format the compositor said it imports as a dmabuf, as a
    /// fourcc code, once for each `format` or `modifier` event.
    pub dmabuf_formats: Vec<u32>,
    /// Each pixel format `wl_shm` said it takes, in order.
    pub shm_formats: Vec<wl_shm::Format>,
    /// The surface that has the keyboard, as the last `enter` or `leave`
    /// of the keyboard said.
    pub keyboard_focus: Option<wl_surface::WlSurface>,
    /// Each pointer button pressed on one of its surfaces, as its evdev
    /// code, in order.
    pub buttons: Vec<u32>,
    /// Each pointer button released, in order.
    pub buttons_released: Vec<u32>,
    /// How many pointer motions its surfaces heard.
    pub motions: usize,
    /// The surface the pointer is over, as the last `enter` or `leave`
    /// of the pointer said.
    pub pointer_focus: Option<wl_surface::WlSurface>,
    /// The surface the pointer was over at each button press, in order.
    pub pressed_on: Vec<Option<wl_surface::WlSurface>>,
}

impl Seen {
    /// How many outputs it sees.
    #[must_use]
    pub fn outputs(&self) -> usize {
        self.globals.iter().filter(|g| g.1 == "wl_output").count()
    }

    /// The name and version of the global of `interface`.
    ///
    /// # Panics
    ///
    /// When it saw no global of `interface`.
    #[must_use]
    #[track_caller]
    pub fn global(&self, interface: &str) -> (u32, u32) {
        let (name, _, version) = assert_some(
            &hint!("the global of").with(format_args!("{interface} among {:?}", self.globals)),
            self.globals.iter().find(|g| g.1 == interface),
        );
        (*name, *version)
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => state.globals.push((name, interface, version)),
            wl_registry::Event::GlobalRemove { name } => state.globals.retain(|g| g.0 != name),
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for Seen {
    fn event(
        _: &mut Self,
        proxy: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            proxy.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, ()> for Seen {
    fn event(
        state: &mut Self,
        proxy: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            proxy.ack_configure(serial);
            state.configured = true;
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Seen {
    fn event(
        _: &mut Self,
        proxy: &wl_seat::WlSeat,
        event: wl_seat::Event,
        (): &(),
        _: &Connection,
        qhandle: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Keyboard) {
                proxy.get_keyboard(qhandle, ());
            }
            if caps.contains(wl_seat::Capability::Pointer) {
                proxy.get_pointer(qhandle, ());
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Key {
                key,
                state: WEnum::Value(pressed),
                ..
            } => match pressed {
                wl_keyboard::KeyState::Pressed => {
                    state.keys.push(key);
                    state.keys_with_mods.push((key, state.mods_depressed));
                }
                _ => state.released.push(key),
            },
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => {
                state.mods_depressed = mods_depressed;
            }
            wl_keyboard::Event::Enter { surface, .. } => state.keyboard_focus = Some(surface),
            wl_keyboard::Event::Leave { .. } => state.keyboard_focus = None,
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Motion { .. } => state.motions += 1,
            wl_pointer::Event::Enter { surface, .. } => state.pointer_focus = Some(surface),
            wl_pointer::Event::Leave { .. } => state.pointer_focus = None,
            wl_pointer::Event::Button {
                button,
                state: WEnum::Value(pressed),
                ..
            } => match pressed {
                wl_pointer::ButtonState::Pressed => {
                    state.buttons.push(button);
                    state.pressed_on.push(state.pointer_focus.clone());
                }
                _ => state.buttons_released.push(button),
            },
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data } = event {
            state.frames += 1;
            state.frame_times.push(callback_data);
        }
    }
}

/// The user data of the `wl_display.sync` callback of the client's own
/// round trips, whose `done` counts in [`Seen::roundtrips`], not as a frame.
#[derive(Debug)]
struct RoundTrip;

impl Dispatch<wl_callback::WlCallback, RoundTrip> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        event: wl_callback::Event,
        _: &RoundTrip,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            state.roundtrips += 1;
        }
    }
}

wayland_client::delegate_noop!(Seen: ignore wp_viewporter::WpViewporter);
wayland_client::delegate_noop!(Seen: ignore wl_subcompositor::WlSubcompositor);
wayland_client::delegate_noop!(Seen: ignore wl_subsurface::WlSubsurface);

impl Dispatch<wp_presentation::WpPresentation, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wp_presentation::WpPresentation,
        event: wp_presentation::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.presentation_clock = Some(clk_id);
        }
    }
}

impl Dispatch<wp_presentation_feedback::WpPresentationFeedback, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wp_presentation_feedback::Event::Presented {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
                refresh,
                seq_hi,
                seq_lo,
                ..
            } => {
                state.presented += 1;
                let presented = Presented {
                    time: Duration::from_secs((u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo))
                        + Duration::from_nanos(u64::from(tv_nsec)),
                    refresh: Duration::from_nanos(u64::from(refresh)),
                    seq: (u64::from(seq_hi) << 32) | u64::from(seq_lo),
                };
                state.presented_frames.push(presented);
                state.last_presented = Some(presented);
            }
            wp_presentation_feedback::Event::Discarded => state.discarded += 1,
            _ => {}
        }
    }
}
wayland_client::delegate_noop!(Seen: ignore wp_viewport::WpViewport);

impl Dispatch<wl_shm::WlShm, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &wl_shm::WlShm,
        event: wl_shm::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_shm::Event::Format {
            format: WEnum::Value(format),
        } = event
        {
            state.shm_formats.push(format);
        }
    }
}
wayland_client::delegate_noop!(Seen: ignore wl_shm_pool::WlShmPool);
wayland_client::delegate_noop!(Seen: ignore wl_buffer::WlBuffer);
wayland_client::delegate_noop!(Seen: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Seen: ignore wl_surface::WlSurface);
impl Dispatch<xdg_toplevel::XdgToplevel, ()> for Seen {
    fn event(
        state: &mut Self,
        _: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let xdg_toplevel::Event::Configure { width, height, .. } = event {
            state.sizes.push((width, height));
        }
    }
}

/// A client connected to a headless compositor.
#[derive(Debug)]
pub struct Client {
    conn: Connection,
    queue: EventQueue<Seen>,
    registry: wl_registry::WlRegistry,
    seen: Seen,
    /// The buffers its drawn windows show, kept alive with their memory.
    buffers: Vec<(OwnedFd, wl_shm_pool::WlShmPool, wl_buffer::WlBuffer)>,
}

/// Why one round of an exchange did not finish, kept apart by step
/// so each caller can name the step that failed in its own words.
enum RoundFailure<E> {
    /// Flushing what the client sent failed.
    Flush(WaylandError),
    /// The server's turn failed.
    Server(E),
    /// Reading what the server sent failed, other than nothing
    /// being ready.
    Read(WaylandError),
    /// Dispatching what the server sent failed.
    Dispatch(DispatchError),
}

impl Client {
    /// What it has seen so far.
    #[must_use]
    pub const fn seen(&self) -> &Seen {
        &self.seen
    }

    /// A client the compositor has taken in, after its first exchange.
    ///
    /// # Panics
    ///
    /// When the compositor refuses it or the connection fails.
    #[must_use]
    #[track_caller]
    pub fn connect(headless: &mut Headless) -> Self {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        headless.insert_client(server_end).expect("client inserted");
        let mut client = Self::on(client_end);
        client.exchange(headless);
        client
    }

    /// A client on `socket`, which has asked for the globals.
    #[track_caller]
    fn on(socket: UnixStream) -> Self {
        let conn = assert_ok!("the Wayland connection", Connection::from_socket(socket));
        let queue = conn.new_event_queue::<Seen>();
        let registry = conn.display().get_registry(&queue.handle(), ());
        Self {
            conn,
            queue,
            registry,
            seen: Seen::default(),
            buffers: Vec::new(),
        }
    }

    /// A client on `socket`, whose other end the caller has given
    /// to the compositor, after a `wl_display.sync` round trip.
    ///
    /// `pump` lets the compositor side handle what the client sends.
    /// This function calls `pump` once in each round until the sync
    /// callback's `done` arrives. The globals announced before the
    /// sync have then arrived.
    ///
    /// # Panics
    ///
    /// When the connection fails, when `pump` fails, or when the
    /// sync callback's `done` has not arrived after 16 rounds.
    #[must_use]
    #[track_caller]
    pub fn from_socket(socket: UnixStream, mut pump: impl FnMut() -> std::io::Result<()>) -> Self {
        let mut client = Self::on(socket);
        client
            .conn
            .display()
            .sync(&client.queue.handle(), RoundTrip);
        for _round in 0..16 {
            match client.one_round(&mut pump, false) {
                Ok(()) => {}
                Err(RoundFailure::Flush(err)) => {
                    assert_ok!("the flush", Result::<(), _>::Err(err));
                }
                Err(RoundFailure::Server(err)) => {
                    assert_ok!("the compositor's dispatch", Result::<(), _>::Err(err));
                }
                Err(RoundFailure::Read(err)) => panic!("read the connection: {err}"),
                Err(RoundFailure::Dispatch(err)) => {
                    assert_ok!("the client's dispatch", Result::<(), _>::Err(err));
                }
            }
            if client.seen.roundtrips > 0 {
                return client;
            }
        }
        panic!(
            "the sync callback's done never arrived after 16 rounds; globals seen: {:?}",
            client.seen.globals
        );
    }

    /// A client of the compositor in another process whose Wayland socket
    /// is at `path`, once it has seen the globals, which its first round
    /// trip brings, waiting up to `wait` for them
    /// ([`Client::roundtrip_within`]).
    ///
    /// # Panics
    ///
    /// At the deadline, naming the connection and its wait, with the
    /// frames seen so far, or when the connection fails.
    #[must_use]
    #[track_caller]
    pub fn connect_to_waiting(path: &Path, wait: Duration) -> Self {
        let socket = assert_ok!("the connection to the socket", connect_at(path));
        let mut client = Self::on(socket);
        client.round_trip_by(
            RealDeadline::after(wait),
            &format!(
                "the Wayland connection to {} waited {wait:?} for the globals",
                path.display()
            ),
        );
        client
    }

    /// Wait up to `wait` until the compositor in another process has
    /// handled what the client sent, and handle what it sent back: a
    /// `wl_display.sync` whose `done` comes after the events of every
    /// request sent before it, handled as [`Client::wait_until`] handles
    /// them.
    ///
    /// # Panics
    ///
    /// At the deadline, naming the round trip, with the frames seen so
    /// far, or when the connection fails.
    #[track_caller]
    pub fn roundtrip_within(&mut self, wait: Duration) {
        self.round_trip_by(
            RealDeadline::after(wait),
            &format!("the round trip waited {wait:?}"),
        );
    }

    /// The round trip behind [`Client::roundtrip_within`], ending at
    /// `deadline`, whose message starts with `what`.
    #[track_caller]
    fn round_trip_by(&mut self, deadline: RealDeadline, what: &str) {
        let answered = self.seen.roundtrips + 1;
        let _sync = self.conn.display().sync(&self.queue.handle(), RoundTrip);
        self.handle_until(deadline, what, |seen| seen.roundtrips >= answered);
    }

    /// Handle what the compositor in another process sends until `done`
    /// holds for what the client has seen, waiting up to `wait`.
    ///
    /// # Panics
    ///
    /// At the deadline, with the frames seen so far, or when the
    /// connection fails.
    #[track_caller]
    pub fn wait_until(&mut self, wait: Duration, done: impl Fn(&Seen) -> bool) {
        self.handle_until(
            RealDeadline::after(wait),
            &format!("the client waited {wait:?}"),
            done,
        );
    }

    /// The wait behind [`Client::wait_until`] and the round trips,
    /// ending at `deadline`: its message starts with `what`, which says
    /// what waited and how long.
    #[track_caller]
    fn handle_until(&mut self, deadline: RealDeadline, what: &str, done: impl Fn(&Seen) -> bool) {
        loop {
            assert_ok!(
                "the client's dispatch",
                self.queue.dispatch_pending(&mut self.seen)
            );
            if done(&self.seen) {
                return;
            }
            let left = deadline.left();
            assert!(!left.is_zero(), "{what}; frames seen: {}", self.seen.frames);
            assert_ok!("the flush", self.conn.flush());
            if let Some(guard) = self.queue.prepare_read()
                && readable(&guard.connection_fd(), left)
            {
                assert_ok!("the client's read", guard.read());
            }
        }
    }

    /// Open one xdg toplevel on the compositor in another process, wait
    /// for its configure, then show a buffer at the configured size (or
    /// `fallback` when the compositor leaves the size to the client) and
    /// ask for a frame callback, as a terminal draws its first frame. Its
    /// two round trips wait up to `wait` in all
    /// ([`Client::roundtrip_within`]).
    ///
    /// # Panics
    ///
    /// When the buffer's memory cannot be made, the connection fails, or
    /// the compositor has not answered by the deadline, naming the round
    /// trip and `wait`, with the frames seen so far.
    #[track_caller]
    pub fn open_drawn_window(&mut self, fallback: (i32, i32), wait: Duration) -> DrawnWindow {
        let deadline = RealDeadline::after(wait);
        let (surface, toplevel) = self.create_toplevel(None);
        self.round_trip_by(
            deadline,
            &format!(
                "the window open's first round trip, for its configure, waited to the open's deadline of {wait:?}"
            ),
        );
        self.draw_first_buffer(&surface, fallback);
        self.round_trip_by(
            deadline,
            &format!(
                "the window open's second round trip, for its first buffer, waited to the open's deadline of {wait:?}"
            ),
        );
        DrawnWindow { surface, toplevel }
    }

    /// [`Client::open_drawn_window`] on `headless` in this process: the
    /// toplevel, its first configure and its first buffer go through
    /// [`Client::exchange`].
    ///
    /// # Panics
    ///
    /// When the buffer's memory cannot be made, or the connection fails.
    #[track_caller]
    pub fn open_drawn_window_in(
        &mut self,
        headless: &mut Headless,
        fallback: (i32, i32),
    ) -> DrawnWindow {
        let (surface, toplevel) = self.create_toplevel(None);
        self.exchange(headless);
        self.draw_first_buffer(&surface, fallback);
        self.exchange(headless);
        DrawnWindow { surface, toplevel }
    }

    /// Show a buffer of the size its last configure asked for, or of
    /// `fallback`, on `surface`, and ask for a frame callback.
    #[track_caller]
    fn draw_first_buffer(&mut self, surface: &wl_surface::WlSurface, fallback: (i32, i32)) {
        let (width, height) = match self.seen.sizes.last() {
            Some(&(width, height)) if width > 0 && height > 0 => (width, height),
            _ => fallback,
        };
        self.show_buffer(surface, width, height);
    }

    /// Open one xdg toplevel of the app `app_id` on the headless
    /// compositor, and show a buffer of `width` by `height` in it, so
    /// that it takes up room and the pointer can be over it.
    ///
    /// # Panics
    ///
    /// When the buffer's memory cannot be made, or either side fails to
    /// dispatch.
    #[track_caller]
    pub fn open_drawn_app(
        &mut self,
        headless: &mut Headless,
        app_id: &str,
        (width, height): (i32, i32),
    ) -> DrawnWindow {
        let (surface, toplevel) = self.create_toplevel(Some(app_id));
        self.exchange(headless);
        self.show_buffer(&surface, width, height);
        self.exchange(headless);
        DrawnWindow { surface, toplevel }
    }

    /// Show a new buffer of `width` by `height` in `window`, as a client
    /// does once a configure asks for a new size, and let the compositor
    /// see it.
    ///
    /// # Panics
    ///
    /// When the buffer's memory cannot be made, or either side fails to
    /// dispatch.
    #[track_caller]
    pub fn draw_at_size(
        &mut self,
        headless: &mut Headless,
        window: &DrawnWindow,
        (width, height): (i32, i32),
    ) {
        self.show_buffer(&window.surface, width, height);
        self.exchange(headless);
    }

    /// Show a new buffer of `width` by `height` on `surface`, with a
    /// frame callback asked for, and commit it.
    #[track_caller]
    fn show_buffer(&mut self, surface: &wl_surface::WlSurface, width: i32, height: i32) {
        let stride = width * 4;
        let bytes = stride * height;
        let memory = assert_ok!(
            "the buffer's memory",
            rustix::fs::memfd_create("wmonad-test-buffer", rustix::fs::MemfdFlags::CLOEXEC)
        );
        let size = assert_ok!("the buffer's size in bytes", u64::try_from(bytes));
        assert_ok!("the buffer's size", rustix::fs::ftruncate(&memory, size));
        let shm: wl_shm::WlShm = self.bind("wl_shm");
        let queue = self.queue.handle();
        let pool = shm.create_pool(std::os::fd::AsFd::as_fd(&memory), bytes, &queue, ());
        let buffer = pool.create_buffer(
            0,
            width,
            height,
            stride,
            wl_shm::Format::Xrgb8888,
            &queue,
            (),
        );
        surface.attach(Some(&buffer), 0, 0);
        surface.damage_buffer(0, 0, width, height);
        surface.frame(&queue, ());
        surface.commit();
        self.buffers.push((memory, pool, buffer));
    }

    /// Draw `window`'s next frame on the compositor in another process: its
    /// whole buffer again, with a frame callback asked for, as a client
    /// does once the last frame's callback came.
    ///
    /// # Panics
    ///
    /// When the connection fails.
    #[track_caller]
    pub fn draw_next_frame(&mut self, window: &DrawnWindow) {
        window.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
        window.surface.frame(&self.queue.handle(), ());
        window.surface.commit();
        assert_ok!("the flush", self.conn.flush());
    }

    /// Let the server and then the client handle what the other sent.
    ///
    /// # Panics
    ///
    /// When either side fails to dispatch.
    #[track_caller]
    pub fn exchange(&mut self, headless: &mut Headless) {
        assert_ok!("the client's dispatch", self.try_exchange(headless));
    }

    /// [`Client::exchange`], with the client's failure to dispatch, such as
    /// a protocol error the compositor sent, given back.
    ///
    /// # Errors
    ///
    /// When the client fails to dispatch what the compositor sent.
    ///
    /// # Panics
    ///
    /// When the compositor fails to dispatch.
    #[track_caller]
    pub fn try_exchange(&mut self, headless: &mut Headless) -> Result<(), DispatchError> {
        for _ in 0..4 {
            match self.one_round(|| headless.dispatch(), true) {
                Ok(()) => {}
                Err(RoundFailure::Server(err)) => {
                    assert_ok!("the server's dispatch", Result::<(), _>::Err(err));
                }
                Err(RoundFailure::Flush(err) | RoundFailure::Read(err)) => {
                    return Err(DispatchError::Backend(err));
                }
                Err(RoundFailure::Dispatch(err)) => return Err(err),
            }
        }
        Ok(())
    }

    /// One round of an exchange: flush what the client sent, let the
    /// server take its turn through `server`, read what it sent back
    /// and dispatch it.
    ///
    /// The server's turn returns its error instead of asserting on it,
    /// so the caller asserts it in its own body and the failure names
    /// the caller's caller. When `tolerate_flush_error` holds, a flush
    /// error on a connection a protocol error already ended is left to
    /// the dispatch below, which reports the error; otherwise a flush
    /// error is returned at once.
    ///
    /// # Errors
    ///
    /// When flushing what the client sent fails, when the server's
    /// turn fails, when reading what the compositor sent fails for a
    /// reason other than nothing being ready, or when dispatching what
    /// the compositor sent fails.
    fn one_round<E>(
        &mut self,
        mut server: impl FnMut() -> Result<(), E>,
        tolerate_flush_error: bool,
    ) -> Result<(), RoundFailure<E>> {
        // A connection that a protocol error ended cannot flush; the
        // dispatch below reports the error.
        if let Err(err) = self.conn.flush()
            && !(tolerate_flush_error && self.conn.protocol_error().is_some())
        {
            return Err(RoundFailure::Flush(err));
        }
        server().map_err(RoundFailure::Server)?;
        if let Some(guard) = self.queue.prepare_read() {
            match guard.read() {
                // Nothing to read is fine; the next round tries again.
                Err(WaylandError::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(err) => return Err(RoundFailure::Read(err)),
                Ok(_) => {}
            }
        }
        self.queue
            .dispatch_pending(&mut self.seen)
            .map(|_| ())
            .map_err(RoundFailure::Dispatch)
    }

    /// The handle that a request which makes an object, such as
    /// `create_surface`, takes, so that the object's events reach this
    /// client's [`Seen`].
    #[must_use]
    pub fn queue_handle(&self) -> QueueHandle<Seen> {
        self.queue.handle()
    }

    /// The protocol error the compositor ended this client's connection
    /// with, if it did.
    #[must_use]
    pub fn protocol_error(&self) -> Option<ProtocolError> {
        self.conn.protocol_error()
    }

    /// Bind the global of `interface`.
    ///
    /// # Panics
    ///
    /// When it saw no global of `interface`.
    #[must_use]
    #[track_caller]
    pub fn bind<I: Proxy + 'static>(&self, interface: &str) -> I
    where
        Seen: Dispatch<I, ()>,
    {
        let (name, version) = self.seen.global(interface);
        self.registry.bind::<I, (), Seen>(
            name,
            version.min(I::interface().version),
            &self.queue.handle(),
            (),
        )
    }

    /// Open one xdg toplevel and commit it, as a terminal does.
    #[track_caller]
    pub fn open_window(&mut self, headless: &mut Headless) -> xdg_toplevel::XdgToplevel {
        self.open_toplevel(headless, None)
    }

    /// Open one xdg toplevel of the app `app_id` and commit it.
    #[track_caller]
    pub fn open_app(&mut self, headless: &mut Headless, app_id: &str) -> xdg_toplevel::XdgToplevel {
        self.open_toplevel(headless, Some(app_id))
    }

    /// Open one xdg toplevel, of the app `app_id` when there is one, and
    /// commit it.
    #[track_caller]
    pub fn open_toplevel(
        &mut self,
        headless: &mut Headless,
        app_id: Option<&str>,
    ) -> xdg_toplevel::XdgToplevel {
        let (_, toplevel) = self.create_toplevel(app_id);
        self.exchange(headless);
        toplevel
    }

    /// Make one xdg toplevel, of the app `app_id` when there is one, and
    /// commit its surface with no buffer, as a client asks for its first
    /// configure.
    #[track_caller]
    fn create_toplevel(
        &self,
        app_id: Option<&str>,
    ) -> (wl_surface::WlSurface, xdg_toplevel::XdgToplevel) {
        let (surface, _, toplevel) = self.create_xdg_toplevel(app_id);
        (surface, toplevel)
    }

    /// [`Client::create_toplevel`], with the toplevel's xdg surface too.
    #[track_caller]
    fn create_xdg_toplevel(
        &self,
        app_id: Option<&str>,
    ) -> (
        wl_surface::WlSurface,
        xdg_surface::XdgSurface,
        xdg_toplevel::XdgToplevel,
    ) {
        let (surface, xdg) = self.create_xdg_surface();
        let toplevel = xdg.get_toplevel(&self.queue.handle(), ());
        if let Some(app_id) = app_id {
            toplevel.set_app_id(app_id.to_owned());
        }
        surface.commit();
        (surface, xdg, toplevel)
    }

    /// A new surface and its xdg surface, with no role yet.
    #[track_caller]
    fn create_xdg_surface(&self) -> (wl_surface::WlSurface, xdg_surface::XdgSurface) {
        let compositor: wl_compositor::WlCompositor = self.bind("wl_compositor");
        let base: xdg_wm_base::XdgWmBase = self.bind("xdg_wm_base");
        let queue = self.queue.handle();
        let surface = compositor.create_surface(&queue, ());
        let xdg = base.get_xdg_surface(&surface, &queue, ());
        (surface, xdg)
    }
}

/// Start `command` as a client program of the compositor in this
/// process, such as a real terminal, and guard it.
///
/// The program gets its end of a socket pair as `WAYLAND_SOCKET`, which
/// libwayland-client takes before `WAYLAND_DISPLAY`, so the compositor
/// needs no listening socket. That end can be inherited from the moment
/// it is made until the program has started, so a child that another
/// thread of this process starts meanwhile inherits it too; nextest runs
/// each test in a process of its own.
///
/// # Panics
///
/// When the compositor refuses the connection or the program cannot
/// start.
#[must_use]
#[track_caller]
pub fn start_program(headless: &mut Headless, mut command: Command) -> Running {
    let (server_end, client_end) = UnixStream::pair().expect("socket pair");
    headless.insert_client(server_end).expect("client inserted");
    fcntl_setfd(&client_end, FdFlags::empty()).expect("let the program inherit its end");
    command
        .env("WAYLAND_SOCKET", client_end.as_raw_fd().to_string())
        .env_remove("WAYLAND_DISPLAY");
    Running::new(command.spawn().expect("start the client program"))
}
