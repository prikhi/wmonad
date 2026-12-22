//! The headless backend against a real Wayland client in the same process.
//!
//! The client never blocks on a roundtrip, since the server runs in the
//! same thread: each exchange lets the server and then the client handle
//! what the other sent.

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

mod support;

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;

use wayland_client::protocol::{wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wmonad_comp::chords::ReservedAction;
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Level, Value};

/// xkb keycodes: the evdev code plus 8.
const LEFT_META: u32 = 133;
const LEFT_SHIFT: u32 = 50;
const KEY_Q: u32 = 24;
const KEY_A: u32 = 38;
const LEFT_CTRL: u32 = 37;
const KEY_ENTER: u32 = 36;
/// The same keys as `wl_keyboard` reports them: evdev codes.
const EVDEV_Q: u32 = 16;
const EVDEV_A: u32 = 30;
const EVDEV_LEFT_CTRL: u32 = 29;
const EVDEV_ENTER: u32 = 28;

/// What the test client has seen.
#[derive(Default)]
struct Seen {
    /// Every global: its name, interface and version.
    globals: Vec<(u32, String, u32)>,
    configured: bool,
    keys: Vec<u32>,
    released: Vec<u32>,
    /// The modifiers held now, as the last `modifiers` event gave them.
    mods_depressed: u32,
    /// Each pressed key with the modifiers held when it arrived.
    keys_with_mods: Vec<(u32, u32)>,
}

impl Seen {
    fn outputs(&self) -> usize {
        self.globals.iter().filter(|g| g.1 == "wl_output").count()
    }

    fn global(&self, interface: &str) -> (u32, u32) {
        self.globals
            .iter()
            .find(|g| g.1 == interface)
            .map_or_else(|| panic!("no {interface} global"), |g| (g.0, g.2))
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
            && caps.contains(wl_seat::Capability::Keyboard)
        {
            proxy.get_keyboard(qhandle, ());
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
            _ => {}
        }
    }
}

wayland_client::delegate_noop!(Seen: ignore wl_compositor::WlCompositor);
wayland_client::delegate_noop!(Seen: ignore wl_surface::WlSurface);
wayland_client::delegate_noop!(Seen: ignore xdg_toplevel::XdgToplevel);

/// A client connected to a headless compositor.
struct Client {
    conn: Connection,
    queue: EventQueue<Seen>,
    registry: wl_registry::WlRegistry,
    seen: Seen,
}

impl Client {
    fn connect(headless: &mut Headless) -> Self {
        let (server_end, client_end) = UnixStream::pair().expect("socket pair");
        headless.insert_client(server_end).expect("client inserted");
        let conn = Connection::from_socket(client_end).expect("connection");
        let queue = conn.new_event_queue::<Seen>();
        let registry = conn.display().get_registry(&queue.handle(), ());
        let mut client = Self {
            conn,
            queue,
            registry,
            seen: Seen::default(),
        };
        client.exchange(headless);
        client
    }

    /// Let the server and then the client handle what the other sent.
    fn exchange(&mut self, headless: &mut Headless) {
        for _ in 0..4 {
            self.conn.flush().expect("flush");
            headless.dispatch().expect("server dispatch");
            if let Some(guard) = self.queue.prepare_read() {
                // Nothing to read is fine; the next round tries again.
                guard.read().ok();
            }
            self.queue
                .dispatch_pending(&mut self.seen)
                .expect("client dispatch");
        }
    }

    fn bind<I: Proxy + 'static>(&self, interface: &str) -> I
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
    fn open_window(&mut self, headless: &mut Headless) -> xdg_toplevel::XdgToplevel {
        let compositor: wl_compositor::WlCompositor = self.bind("wl_compositor");
        let base: xdg_wm_base::XdgWmBase = self.bind("xdg_wm_base");
        let queue = self.queue.handle();
        let surface = compositor.create_surface(&queue, ());
        let xdg = base.get_xdg_surface(&surface, &queue, ());
        let toplevel = xdg.get_toplevel(&queue, ());
        surface.commit();
        self.exchange(headless);
        toplevel
    }
}

#[test]
fn starts_with_the_requested_outputs() {
    let mut headless = Headless::new(2).expect("headless");
    let client = Client::connect(&mut headless);
    assert_eq!(client.seen.outputs(), 2);
    assert_eq!(headless.outputs(), ["headless-1", "headless-2"]);
}

#[test]
fn outputs_can_be_plugged_and_unplugged() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    assert_eq!(client.seen.outputs(), 1);

    let added = headless.add_output();
    client.exchange(&mut headless);
    assert_eq!(added, "headless-2");
    assert_eq!(client.seen.outputs(), 2);

    assert!(headless.remove_output("headless-1"));
    client.exchange(&mut headless);
    assert_eq!(client.seen.outputs(), 1);
    assert_eq!(headless.outputs(), ["headless-2"]);
}

#[test]
fn unplugging_an_unknown_output_changes_nothing() {
    let mut headless = Headless::new(1).expect("headless");
    assert!(!headless.remove_output("headless-9"));
    assert_eq!(headless.outputs(), ["headless-1"]);
}

#[test]
fn a_toplevel_maps_and_gets_its_first_configure() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    assert_eq!(headless.windows(), 0);
    client.open_window(&mut headless);
    assert_eq!(headless.windows(), 1);
    assert!(client.seen.configured);
}

#[test]
fn reserved_chords_never_reach_the_focused_client() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let _seat: wl_seat::WlSeat = client.bind("wl_seat");
    client.exchange(&mut headless);
    client.open_window(&mut headless);

    // Positive control: a plain key reaches the window.
    assert_eq!(headless.key(KEY_A, true), None);
    assert_eq!(headless.key(KEY_A, false), None);

    // mod+q restarts the WM; mod+shift+q quits.
    assert_eq!(headless.key(LEFT_META, true), None);
    assert_eq!(headless.key(KEY_Q, true), Some(ReservedAction::RestartWm));
    assert_eq!(headless.key(KEY_Q, false), None);
    assert_eq!(headless.key(LEFT_SHIFT, true), None);
    let records = support::capture("info", || {
        assert_eq!(headless.key(KEY_Q, true), Some(ReservedAction::Quit));
    });
    let quit = records.last().expect("the quit chord is logged").draft();
    assert_eq!(
        (quit.level, quit.target.as_str()),
        (Level::Info, "comp.input")
    );
    assert!(quit.message.contains("quit chord"), "{}", quit.message);
    assert_eq!(headless.key(KEY_Q, false), None);
    client.exchange(&mut headless);

    assert!(client.seen.keys.contains(&EVDEV_A), "the plain key arrives");
    assert!(
        client.seen.released.contains(&EVDEV_A),
        "the plain key's release arrives"
    );
    assert!(
        !client.seen.released.contains(&EVDEV_Q),
        "a reserved chord's release reaches no client"
    );
    assert!(
        !client.seen.keys.contains(&EVDEV_Q),
        "a reserved chord's key reaches no client"
    );
}

#[test]
fn keys_held_when_focus_is_lost_are_released() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let _seat: wl_seat::WlSeat = client.bind("wl_seat");
    client.exchange(&mut headless);
    client.open_window(&mut headless);

    // Positive control: Enter pressed with Ctrl held carries Ctrl.
    headless.key(LEFT_CTRL, true);
    headless.key(KEY_ENTER, true);
    headless.key(KEY_ENTER, false);
    client.exchange(&mut headless);
    let (_, with_ctrl) = *client.seen.keys_with_mods.last().expect("Enter arrived");
    assert_ne!(with_ctrl, 0, "Enter with Ctrl held carries a modifier");

    // The host takes focus away while Ctrl is down; its release never
    // reaches the compositor.
    let records = support::capture("debug", || headless.focus_lost());
    let released = records
        .iter()
        .map(|r| r.draft())
        .find(|d| d.message == "releasing held keys")
        .expect("the release is logged");
    assert_eq!(released.level, Level::Debug);
    assert_eq!(released.target.as_str(), "comp.input");
    assert_eq!(released.fields, [("keys".to_owned(), Value::Uint(1))]);
    headless.key(KEY_ENTER, true);
    client.exchange(&mut headless);

    assert!(
        client.seen.released.contains(&EVDEV_LEFT_CTRL),
        "the client sees Ctrl released"
    );
    assert_eq!(
        client.seen.keys_with_mods.last(),
        Some(&(EVDEV_ENTER, 0)),
        "Enter after the focus loss carries no modifier"
    );
}

#[test]
fn a_chord_held_when_focus_is_lost_still_reaches_no_client() {
    let mut headless = Headless::new(1).expect("headless");
    let mut client = Client::connect(&mut headless);
    let _seat: wl_seat::WlSeat = client.bind("wl_seat");
    client.exchange(&mut headless);
    client.open_window(&mut headless);

    headless.key(LEFT_META, true);
    assert_eq!(headless.key(KEY_Q, true), Some(ReservedAction::RestartWm));
    headless.focus_lost();
    client.exchange(&mut headless);

    assert!(
        !client.seen.released.contains(&EVDEV_Q),
        "a reserved chord's release reaches no client, even at a focus loss"
    );
    // The chord key is forgotten: pressed again, it is a chord again.
    headless.key(LEFT_META, true);
    assert_eq!(headless.key(KEY_Q, true), Some(ReservedAction::RestartWm));
}

#[test]
fn waits_control_dump_state_lists_a_mapped_window() {
    let runtime = tempfile::tempdir().expect("runtime dir");
    let mut headless = Headless::new(1).expect("headless");
    let path = headless
        .listen_control(runtime.path(), OsStr::new("wayland-test"))
        .expect("control socket");
    let mut client = Client::connect(&mut headless);
    let toplevel = client.open_window(&mut headless);
    toplevel.set_app_id("stand-in".to_owned());
    toplevel.set_title("stand-in title".to_owned());
    client.exchange(&mut headless);

    let mut control = UnixStream::connect(path).expect("connect");
    control
        .write_all(b"{\"request\":\"dump-state\"}\n")
        .expect("write");
    headless.dispatch().expect("accept");
    headless.dispatch().expect("answer");
    let mut line = String::new();
    BufReader::new(control).read_line(&mut line).expect("reply");
    let reply: serde_json::Value = serde_json::from_str(&line).expect("JSON");
    let windows = reply["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 1, "{reply}");
    assert_eq!(windows[0]["app_id"], "stand-in");
    assert_eq!(windows[0]["title"], "stand-in title");
    assert!(windows[0]["geometry"]["width"].is_number(), "{reply}");
}
