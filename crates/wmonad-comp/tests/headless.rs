//! The headless backend against a real Wayland client in the same process.
//!
//! The client never blocks on a roundtrip, since the server runs in the
//! same thread: each exchange lets the server and then the client handle
//! what the other sent.

#![expect(
    clippy::expect_used,
    reason = "the test client's helpers are test code and should fail loudly"
)]

use std::os::unix::net::UnixStream;
use std::sync::Arc;

use serde_json::Value as Json;
use test_assert::{
    assert_contains, assert_elem, assert_not_elem, assert_ok, assert_one, assert_some, assert_that,
    hint,
};
use wayland_client::protocol::{wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wmonad_comp::chords::{BusyPolicy, ReservedAction};
use wmonad_comp::headless::Headless;
use wmonad_comp::log::{Hub, Level, LiveFilter, Location, Process, Value};
use wmonad_comp::wm::tap::Direction;
use wmonad_proto::generated::log::{
    Level as WireLevel, LogBatch, LogField, LogFilterSet, LogLocation, LogRecord as WireRecord,
    LogValue, Threshold,
};
use wmonad_proto::generated::outputs::{Connected, Rect};
use wmonad_proto::generated::session::{
    Command, Event, HelloAck, ManageFinish, ManageStart, SessionStart,
};
use wmonad_proto::generated::windows::SetGeometry;
use wmonad_proto::wire::Framed;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::control::Fixture;
use wmonad_test_support::keys::{A, ENTER, LEFT_CTRL, LEFT_META, LEFT_SHIFT, Q, chord};
use wmonad_test_support::log::{capture, field, of_target};
use wmonad_test_support::tap::RecordingTap;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::log::{filter_set, record};
use wmonad_test_support::wm::modes::{ModalWm, Mode};
use wmonad_test_support::wm::session::{closed, raise};
use wmonad_test_support::wm::{FakeWm, FakeWmProgram, frame_types, version};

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
    /// The size of each toplevel configure, in order.
    sizes: Vec<(i32, i32)>,
}

impl Seen {
    fn outputs(&self) -> usize {
        self.globals.iter().filter(|g| g.1 == "wl_output").count()
    }

    /// The name and version of the global of `interface`.
    #[track_caller]
    fn global(&self, interface: &str) -> (u32, u32) {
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
struct Client {
    conn: Connection,
    queue: EventQueue<Seen>,
    registry: wl_registry::WlRegistry,
    seen: Seen,
}

impl Client {
    /// A client the compositor has taken in, after its first exchange.
    #[track_caller]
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
    #[track_caller]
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

    /// Bind the global of `interface`.
    #[track_caller]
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
    #[track_caller]
    fn open_window(&mut self, headless: &mut Headless) -> xdg_toplevel::XdgToplevel {
        self.open_toplevel(headless, None)
    }

    /// Open one xdg toplevel of the app `app_id` and commit it.
    #[track_caller]
    fn open_app(&mut self, headless: &mut Headless, app_id: &str) -> xdg_toplevel::XdgToplevel {
        self.open_toplevel(headless, Some(app_id))
    }

    /// Open one xdg toplevel, of the app `app_id` when there is one, and
    /// commit it.
    #[track_caller]
    fn open_toplevel(
        &mut self,
        headless: &mut Headless,
        app_id: Option<&str>,
    ) -> xdg_toplevel::XdgToplevel {
        let compositor: wl_compositor::WlCompositor = self.bind("wl_compositor");
        let base: xdg_wm_base::XdgWmBase = self.bind("xdg_wm_base");
        let queue = self.queue.handle();
        let surface = compositor.create_surface(&queue, ());
        let xdg = base.get_xdg_surface(&surface, &queue, ());
        let toplevel = xdg.get_toplevel(&queue, ());
        if let Some(app_id) = app_id {
            toplevel.set_app_id(app_id.to_owned());
        }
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

/// A compositor with one output, and a client that bound the seat and
/// opened a window, which has the keyboard focus.
#[track_caller]
fn focused_window() -> (Headless, Client) {
    let mut headless = assert_ok!("the headless compositor", Headless::new(1));
    let mut client = Client::connect(&mut headless);
    let _seat: wl_seat::WlSeat = client.bind("wl_seat");
    client.exchange(&mut headless);
    client.open_window(&mut headless);
    (headless, client)
}

#[test]
fn reserved_chords_never_reach_the_focused_client() {
    let (mut headless, mut client) = focused_window();

    // Positive control: a plain key reaches the window.
    assert_eq!(headless.key(A.xkb(), true), None);
    assert_eq!(headless.key(A.xkb(), false), None);

    // mod+q restarts the WM; mod+shift+q quits.
    assert_eq!(
        chord(&mut headless, &[LEFT_META], Q),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue))
    );
    assert_eq!(headless.key(LEFT_META.xkb(), true), None);
    assert_eq!(headless.key(LEFT_SHIFT.xkb(), true), None);
    let records = capture("info", || {
        assert_eq!(headless.key(Q.xkb(), true), Some(ReservedAction::Quit));
    });
    let quit = assert_some!("the last record after the quit chord", records.last()).draft();
    assert_eq!(
        (quit.level, quit.target.as_str()),
        (Level::Info, "comp.input")
    );
    assert_contains!("the quit record's message", "quit chord", &quit.message);
    assert_eq!(headless.key(Q.xkb(), false), None);
    client.exchange(&mut headless);

    // The plain key and its release arrive.
    assert_elem!(
        "the keys the client saw pressed",
        &A.evdev(),
        &client.seen.keys
    );
    assert_elem!(
        "the keys the client saw released",
        &A.evdev(),
        &client.seen.released
    );
    // A reserved chord's key and its release reach no client.
    assert_not_elem!(
        "the keys the client saw released",
        &Q.evdev(),
        &client.seen.released
    );
    assert_not_elem!(
        "the keys the client saw pressed",
        &Q.evdev(),
        &client.seen.keys
    );
}

#[test]
fn keys_held_when_focus_is_lost_are_released() {
    let (mut headless, mut client) = focused_window();

    // Positive control: Enter pressed with Ctrl held carries Ctrl.
    headless.key(LEFT_CTRL.xkb(), true);
    headless.key(ENTER.xkb(), true);
    headless.key(ENTER.xkb(), false);
    client.exchange(&mut headless);
    let (_, with_ctrl) = *assert_some!(
        "the last key the client saw, Enter with its modifiers",
        client.seen.keys_with_mods.last()
    );
    assert_ne!(with_ctrl, 0, "Enter with Ctrl held carries a modifier");

    // The host takes focus away while Ctrl is down; its release never
    // reaches the compositor.
    let records = capture("debug", || headless.focus_lost());
    let released = assert_some(
        &hint!("the record of the held keys' release, among").with(format_args!("{records:?}")),
        records
            .iter()
            .map(|r| r.draft())
            .find(|d| d.message == "releasing held keys"),
    );
    assert_eq!(released.level, Level::Debug);
    assert_eq!(released.target.as_str(), "comp.input");
    assert_eq!(released.fields, [("keys".to_owned(), Value::Uint(1))]);
    headless.key(ENTER.xkb(), true);
    client.exchange(&mut headless);

    assert_elem!(
        "the keys the client saw released",
        &LEFT_CTRL.evdev(),
        &client.seen.released
    );
    assert_eq!(
        client.seen.keys_with_mods.last(),
        Some(&(ENTER.evdev(), 0)),
        "Enter after the focus loss carries no modifier"
    );
}

#[test]
fn a_chord_held_when_focus_is_lost_still_reaches_no_client() {
    let (mut headless, mut client) = focused_window();

    // A plain key held beside the chord, for the positive control below.
    headless.key(A.xkb(), true);
    headless.key(LEFT_META.xkb(), true);
    assert_eq!(
        headless.key(Q.xkb(), true),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue))
    );
    headless.focus_lost();
    client.exchange(&mut headless);

    // Positive control: the window had the focus, so the plain key's
    // release reached it at the focus loss.
    assert_elem!(
        "the keys the client saw released",
        &A.evdev(),
        &client.seen.released
    );
    // A reserved chord's release reaches no client, even at a focus loss.
    assert_not_elem!(
        "the keys the client saw released",
        &Q.evdev(),
        &client.seen.released
    );
    // The chord key is forgotten: pressed again, it is a chord again.
    headless.key(LEFT_META.xkb(), true);
    assert_eq!(
        headless.key(Q.xkb(), true),
        Some(ReservedAction::RestartWm(BusyPolicy::Queue))
    );
}

#[test]
fn waits_control_dump_state_lists_a_mapped_window() {
    let mut fixture = Fixture::new();
    let mut client = Client::connect(&mut fixture.headless);
    let toplevel = client.open_window(&mut fixture.headless);
    toplevel.set_app_id("stand-in".to_owned());
    toplevel.set_title("stand-in title".to_owned());
    client.exchange(&mut fixture.headless);

    let window = dumped_window(&mut fixture);
    assert_eq!(window["app_id"], "stand-in");
    assert_eq!(window["title"], "stand-in title");
    assert_that(
        &hint!("the width of the window in the reply").with(&window),
        &hint!("a number"),
        &window["geometry"]["width"],
        Json::is_number,
    );
}

/// Join a fake WM to the compositor: the compositor's end of its socket
/// runs the manage cycle, and the fake plays the WM.
#[track_caller]
fn join_fake_wm(headless: &mut Headless) -> FakeWm {
    FakeWm::join(headless, FakeClock::at(jiff::Timestamp::UNIX_EPOCH))
}

/// A fake WM that joined `headless`, and the first message it read: the
/// log filter when a live filter is set, else the first `ManageStart`.
#[track_caller]
fn joined<M: Framed>(headless: &mut Headless) -> (FakeWm, M) {
    let mut wm = join_fake_wm(headless);
    assert_ok!("the dispatch after the WM joined", headless.dispatch());
    let first = wm.read_message();
    (wm, first)
}

/// The first output of a headless compositor, as the WM hears it.
fn first_output() -> Event {
    Event::OutputConnected(Connected {
        output: "headless-1".to_owned(),
        rect: Rect {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080,
        },
    })
}

/// The id the WM heard of in a `WindowOpened` event.
#[track_caller]
fn opened_id(event: &Event) -> u64 {
    test_assert::assert_matches!("the event", event, Event::WindowOpened(opened) => opened.window)
}

#[test]
fn waits_a_joined_wm_hears_the_outputs_then_a_window_and_its_commands_apply() {
    let mut fixture = Fixture::new();
    let (mut wm, first) = joined::<ManageStart>(&mut fixture.headless);
    assert_eq!(first.events, vec![first_output()]);
    wm.send_message(&ManageFinish {
        seq: first.seq,
        commands: Vec::new(),
    });

    let mut client = Client::connect(&mut fixture.headless);
    client.open_window(&mut fixture.headless);
    let second: ManageStart = wm.read_message();
    let window = opened_id(assert_one(
        &hint!("the events of the second cycle"),
        &second.events,
    ));
    wm.send_message(&ManageFinish {
        seq: second.seq,
        commands: vec![
            Command::SetGeometry(SetGeometry {
                window,
                rect: Rect {
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 200,
                },
            }),
            raise(window),
        ],
    });
    client.exchange(&mut fixture.headless);
    assert_eq!(client.seen.sizes.last(), Some(&(300, 200)));

    let placed = dumped_window(&mut fixture);
    assert_eq!(
        (&placed["geometry"]["x"], &placed["geometry"]["y"]),
        (&Json::from(10), &Json::from(20))
    );
}

#[test]
fn waits_a_wm_that_joins_late_hears_every_open_window_first() {
    let mut fixture = Fixture::new();
    let mut client = Client::connect(&mut fixture.headless);
    client.open_window(&mut fixture.headless);
    let (_wm, first) = joined::<ManageStart>(&mut fixture.headless);
    assert_eq!(first.events.len(), 2, "the events: {:?}", first.events);
    assert_eq!(first.events[0], first_output());
    assert_eq!(opened_id(&first.events[1]), 1);
}

#[test]
fn waits_a_closed_window_is_reported_and_its_id_never_comes_back() {
    let OneWindow {
        mut fixture,
        mut wm,
        mut client,
        toplevel,
        opened,
        id,
    } = one_window_opened();
    wm.send_message(&ManageFinish {
        seq: opened.seq,
        commands: Vec::new(),
    });
    toplevel.destroy();
    client.exchange(&mut fixture.headless);
    let close: ManageStart = wm.read_message();
    assert_eq!(close.events, vec![closed(id)]);
    wm.send_message(&ManageFinish {
        seq: close.seq,
        commands: Vec::new(),
    });
    client.open_window(&mut fixture.headless);
    let reopened: ManageStart = wm.read_message();
    let next = opened_id(assert_one(
        &hint!("the events of the second open"),
        &reopened.events,
    ));
    assert_eq!(next, id + 1);
}

/// A compositor whose fake WM answered its first cycle, a client, and one
/// window the client opened, which the WM has not answered yet.
struct OneWindow {
    fixture: Fixture,
    wm: FakeWm,
    client: Client,
    toplevel: xdg_toplevel::XdgToplevel,
    /// The `ManageStart` that told the WM of the window.
    opened: ManageStart,
    /// The window's id.
    id: u64,
}

/// Open one client window under a fake WM whose first cycle is answered.
#[track_caller]
fn one_window_opened() -> OneWindow {
    let mut fixture = Fixture::new();
    let (mut wm, first) = joined::<ManageStart>(&mut fixture.headless);
    wm.send_message(&ManageFinish {
        seq: first.seq,
        commands: Vec::new(),
    });
    let mut client = Client::connect(&mut fixture.headless);
    let toplevel = client.open_window(&mut fixture.headless);
    let opened: ManageStart = wm.read_message();
    let id = opened_id(assert_one(&hint!("the events of the open"), &opened.events));
    OneWindow {
        fixture,
        wm,
        client,
        toplevel,
        opened,
        id,
    }
}

/// The one window of the compositor's state.
#[track_caller]
fn dumped_window(fixture: &mut Fixture) -> Json {
    let windows = Json::from(dumped_windows(fixture));
    let all = windows.as_array().map_or(&[][..], Vec::as_slice);
    assert_one(&hint!("the windows of the reply").with(&windows), all).clone()
}

/// The windows of the compositor's state, back to front.
#[track_caller]
fn dumped_windows(fixture: &mut Fixture) -> Vec<Json> {
    let mut control = fixture.connect();
    let reply = control.ask(&mut fixture.headless, r#"{"request":"dump-state"}"#);
    assert_some(
        &hint!("the windows, as an array, of the reply").with(&reply),
        reply.get("windows").and_then(Json::as_array),
    )
    .clone()
}

/// Answer the cycle the fake WM reads next with `commands`, and return its
/// events.
#[track_caller]
fn answer(wm: &mut FakeWm, commands: Vec<Command>) -> Vec<Event> {
    let start: ManageStart = wm.read_message();
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands,
    });
    start.events
}

/// A command to place `window` at `x`, 0.
const fn place(window: u64, x: i32) -> Command {
    place_at(window, x, 0)
}

/// A command to place `window` at `x`, `y`.
const fn place_at(window: u64, x: i32, y: i32) -> Command {
    Command::SetGeometry(SetGeometry {
        window,
        rect: Rect {
            x,
            y,
            width: 100,
            height: 100,
        },
    })
}

#[test]
fn waits_a_window_the_wm_places_keeps_its_place_in_the_stack() {
    let mut fixture = Fixture::new();
    let mut wm = join_fake_wm(&mut fixture.headless);
    fixture.headless.dispatch().expect("dispatch");
    answer(&mut wm, Vec::new());
    let mut client = Client::connect(&mut fixture.headless);
    client.open_window(&mut fixture.headless);
    let first = opened_id(assert_one(
        &hint!("the first open"),
        &answer(&mut wm, Vec::new()),
    ));
    client.open_window(&mut fixture.headless);
    let second: ManageStart = wm.read_message();
    let other = opened_id(assert_one(&hint!("the second open"), &second.events));
    // The first window goes on top, then the second is only moved.
    wm.send_message(&ManageFinish {
        seq: second.seq,
        commands: vec![place(first, 500), raise(first), place(other, 0)],
    });
    client.exchange(&mut fixture.headless);
    let windows = dumped_windows(&mut fixture);
    let top = assert_some(&hint!("the top window"), windows.last());
    assert_eq!(top["geometry"]["x"], 500, "the windows: {windows:?}");
}

/// A window id the compositor of a test never gives out: ids go out from
/// 1, so 0 and one far past them are never given.
const NEVER_GIVEN: u64 = 999;

#[test]
fn waits_commands_for_a_window_that_closed_during_the_cycle_log_at_debug() {
    let OneWindow {
        mut fixture,
        mut wm,
        mut client,
        toplevel,
        opened,
        id,
    } = one_window_opened();
    // The window closes while the WM decides on its opening.
    toplevel.destroy();
    client.exchange(&mut fixture.headless);
    let records = capture("debug", || {
        wm.send_message(&ManageFinish {
            seq: opened.seq,
            commands: vec![
                place(id, 0),
                raise(id),
                place(NEVER_GIVEN, 0),
                raise(NEVER_GIVEN),
                place(0, 0),
                // The id the next window would get.
                place(id + 1, 0),
            ],
        });
        client.exchange(&mut fixture.headless);
    });
    let levels: Vec<(Level, Option<&Value>)> = of_target(&records, "comp.wm.link")
        .into_iter()
        .filter(|draft| draft.message.contains("the WM"))
        .map(|draft| (draft.level, field(draft, "win")))
        .collect();
    let (closed, never, zero, next) = (
        Value::Uint(id),
        Value::Uint(NEVER_GIVEN),
        Value::Uint(0),
        Value::Uint(id + 1),
    );
    assert_eq!(
        levels,
        vec![
            (Level::Debug, Some(&closed)),
            (Level::Debug, Some(&closed)),
            (Level::Warn, Some(&never)),
            (Level::Warn, Some(&never)),
            (Level::Warn, Some(&zero)),
            (Level::Warn, Some(&next)),
        ]
    );
}

/// Each window's left edge, as the compositor's state has it.
#[track_caller]
fn left_edges(fixture: &mut Fixture) -> Vec<i64> {
    dumped_windows(fixture)
        .iter()
        .map(|window| {
            assert_some(
                &hint!("the left edge of the window").with(window),
                window["geometry"]["x"].as_i64(),
            )
        })
        .collect()
}

#[test]
fn waits_a_modal_wm_on_time_lays_out_real_windows_in_columns() {
    let mut fixture = Fixture::new();
    let mut wm = ModalWm::new(join_fake_wm(&mut fixture.headless));
    fixture.headless.dispatch().expect("dispatch");
    wm.serve(Mode::OnTime);
    let mut client = Client::connect(&mut fixture.headless);
    client.open_app(&mut fixture.headless, "term");
    wm.serve(Mode::OnTime);
    client.open_app(&mut fixture.headless, "term");
    wm.serve(Mode::OnTime);
    client.exchange(&mut fixture.headless);
    assert_eq!(left_edges(&mut fixture), [0, 960]);
    // The windows' own sizes stay their buffers' until they draw again,
    // so the configure carries the column's width.
    assert_eq!(client.seen.sizes.last(), Some(&(960, 1080)));
    insta::assert_snapshot!(fixture.headless.snapshot());
}

#[test]
fn waits_a_destroyed_toplevel_leaves_the_space() {
    let mut fixture = Fixture::new();
    let mut client = Client::connect(&mut fixture.headless);
    let toplevel = client.open_window(&mut fixture.headless);
    toplevel.destroy();
    client.exchange(&mut fixture.headless);
    assert_eq!(dumped_windows(&mut fixture), Vec::<Json>::new());
}

#[test]
fn waits_a_wm_that_joins_ends_the_session_of_the_one_before() {
    let mut fixture = Fixture::new();
    // The old WM reads its cycle and is replaced before it answers.
    let (mut old, unanswered) = joined::<ManageStart>(&mut fixture.headless);
    assert_eq!(unanswered.events, vec![first_output()]);
    let mut new = join_fake_wm(&mut fixture.headless);
    fixture.headless.dispatch().expect("dispatch");
    old.read_end();
    assert_eq!(answer(&mut new, Vec::new()), vec![first_output()]);
}

#[test]
fn waits_a_supervised_wm_joins_and_gets_its_first_cycle() {
    let mut headless = Headless::new(1).expect("start the headless compositor");
    let folder = tempfile::tempdir().expect("a scratch folder");
    let record = folder.path().join("sent");
    let program = FakeWmProgram::hello_recording(vec![version(1, 0)], &record);
    headless.supervise_wm(program.command());
    // The answer to the hello, the session start, then the first cycle.
    let wanted = [
        HelloAck::FRAME_TYPE,
        SessionStart::FRAME_TYPE,
        ManageStart::FRAME_TYPE,
    ];
    until_filled("first cycle of the supervised WM", &mut None, |got| {
        headless.dispatch().expect("dispatch");
        let sent = std::fs::read(&record).unwrap_or_default();
        if frame_types(&sent).starts_with(&wanted) {
            *got = Some(());
        }
    });
}

#[test]
fn waits_a_wm_that_breaks_the_protocol_is_ended_and_started_again() {
    // The fake ignores the end of its socket, so it exits only when the
    // compositor ends it. Each start and each end adds a line: three
    // starts, each ended.
    let mut headless = Headless::new(1).expect("start the headless compositor");
    let folder = tempfile::tempdir().expect("a scratch folder");
    let log = folder.path().join("log");
    let program = FakeWmProgram::hello_then_garbage(vec![version(1, 0)], &log);
    headless.supervise_wm(program.command());
    let ended = ["started", "ended"].repeat(3);
    until_filled(
        "third end of the WM that breaks the protocol",
        &mut None,
        |third| {
            headless.dispatch().expect("dispatch");
            let lines: Vec<String> = std::fs::read_to_string(&log)
                .unwrap_or_default()
                .lines()
                .map(str::to_owned)
                .collect();
            if lines == ended {
                *third = Some(());
            }
        },
    );
}

#[test]
fn waits_the_tap_hears_every_byte_between_the_compositor_and_its_wm() {
    let mut headless = Headless::new(1).expect("start the headless compositor");
    let tap = std::rc::Rc::new(RecordingTap::default());
    let folder = tempfile::tempdir().expect("a scratch folder");
    let record = folder.path().join("sent");
    let versions = vec![version(1, 0)];
    let program = FakeWmProgram::hello_recording(versions.clone(), &record);
    headless.supervise_wm(program.command());
    // Set after the supervisor started: the hello and the session must
    // still reach the same tap.
    headless.set_wm_tap(std::rc::Rc::<RecordingTap>::clone(&tap));
    let wanted = [
        HelloAck::FRAME_TYPE,
        SessionStart::FRAME_TYPE,
        ManageStart::FRAME_TYPE,
    ];
    until_filled(
        "first cycle, as the WM and the tap both saw it",
        &mut None,
        |got| {
            headless.dispatch().expect("dispatch");
            let received = std::fs::read(&record).unwrap_or_default();
            if frame_types(&received).starts_with(&wanted) && received == tap.moved(Direction::ToWm)
            {
                *got = Some(());
            }
        },
    );
    assert_eq!(tap.moved(Direction::FromWm), FakeWm::hello_bytes(versions));
}

/// A compositor listening on its control socket, with a live log filter
/// of `directives` and a log hub, as the binary starts them.
#[track_caller]
fn logging_fixture(directives: &str) -> (Fixture, Arc<Hub>) {
    let mut fixture = Fixture::new();
    fixture.headless.set_log_filter(LiveFilter::new(
        directives.parse().expect("the directives parse"),
    ));
    let hub = Hub::new(FakeClock::at(jiff::Timestamp::UNIX_EPOCH));
    fixture.headless.set_log_hub(Arc::clone(&hub));
    (fixture, hub)
}

#[test]
fn waits_wm_log_a_joined_wm_gets_the_filter_before_its_first_cycle_and_on_each_change() {
    let (mut fixture, _hub) = logging_fixture("info,wm.layout=debug,comp.input=trace");
    let (mut wm, first) = joined::<LogFilterSet>(&mut fixture.headless);
    assert_eq!(
        first,
        filter_set(1, Threshold::Info, &[("wm.layout", Threshold::Debug)])
    );
    let start: ManageStart = wm.read_message();
    assert_eq!(start.events, vec![first_output()]);

    let mut control = fixture.connect();
    control.ask(
        &mut fixture.headless,
        r#"{"request":"log-level","set":"user=trace"}"#,
    );
    let changed: LogFilterSet = wm.read_message();
    assert_eq!(
        changed,
        filter_set(
            2,
            Threshold::Info,
            &[("wm.layout", Threshold::Debug), ("user", Threshold::Trace)]
        )
    );
    control.ask(
        &mut fixture.headless,
        r#"{"request":"log-level","reset":true}"#,
    );
    let reset: LogFilterSet = wm.read_message();
    assert_eq!(
        reset,
        filter_set(3, Threshold::Info, &[("wm.layout", Threshold::Debug)])
    );
}

#[test]
fn waits_wm_log_a_batch_reaches_the_hub_with_a_warning_for_its_dropped_records() {
    let (mut fixture, hub) = logging_fixture("info");
    let (mut wm, _filter) = joined::<LogFilterSet>(&mut fixture.headless);
    let start: ManageStart = wm.read_message();
    let info = |target: &str, message: &str| WireRecord {
        fields: vec![LogField {
            name: "windows".to_owned(),
            value: LogValue::Uint(1),
        }],
        event: Some(start.seq),
        windows: vec![1],
        location: Some(LogLocation {
            file: "src/Config.hs".to_owned(),
            line: 12,
        }),
        ..record(WireLevel::Info, target, message)
    };
    // Made under an older filter than the one the WM was sent: still
    // merged.
    wm.send_message(&LogBatch {
        records: vec![
            info("wm.layout", "laid out"),
            info("user", "hello"),
            info("comp.input", "posing"),
        ],
        dropped: 3,
        filter_generation: 0,
    });
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: Vec::new(),
    });
    let records = until_filled("the WM's records in the hub", &mut None, |done| {
        fixture.headless.dispatch().expect("dispatch");
        let ring = hub.ring();
        if ring.len() >= 5 {
            *done = Some(ring);
        }
    });
    let shown: Vec<(Process, Level, &str, &str)> = records
        .iter()
        .map(|r| {
            let d = r.draft();
            (r.process(), d.level, d.target.as_str(), d.message.as_str())
        })
        .collect();
    assert_eq!(
        shown,
        [
            (Process::Wm, Level::Info, "wm.layout", "laid out"),
            (Process::Wm, Level::Info, "user", "hello"),
            (Process::Wm, Level::Info, "wm", "posing"),
            (
                Process::Comp,
                Level::Warn,
                "comp.wm.log",
                "the WM dropped log records: its queue was full"
            ),
            (
                Process::Comp,
                Level::Warn,
                "comp.wm.log",
                "the WM logged under targets outside wm and user; they show under wm with wm_target"
            ),
        ]
    );
    let first = records[0].draft();
    assert_eq!(first.fields, [("windows".to_owned(), Value::Uint(1))]);
    assert_eq!(
        (first.event, first.windows.as_slice()),
        (Some(start.seq), &[1][..])
    );
    assert_eq!(
        first.location,
        Some(Location {
            file: "src/Config.hs".into(),
            line: 12
        })
    );
    assert_eq!(
        records[2].draft().fields[0],
        ("wm_target".to_owned(), Value::Text("comp.input".to_owned()))
    );
    assert_eq!(
        records[3].draft().fields,
        [("dropped".to_owned(), Value::Uint(3))]
    );
    assert_eq!(
        records[4].draft().fields,
        [("records".to_owned(), Value::Uint(1))]
    );
}

#[test]
fn waits_wm_log_a_wm_that_joins_after_a_change_gets_the_filter_as_it_is_now() {
    let (mut fixture, _hub) = logging_fixture("info");
    let mut control = fixture.connect();
    control.ask(
        &mut fixture.headless,
        r#"{"request":"log-level","set":"wm=trace"}"#,
    );
    let (_wm, first) = joined::<LogFilterSet>(&mut fixture.headless);
    // Generation 1: the first filter sent to any WM, whatever the live
    // filter's changes before it.
    assert_eq!(
        first,
        filter_set(1, Threshold::Info, &[("wm", Threshold::Trace)])
    );
}

#[test]
fn waits_wm_stderr_of_a_supervised_wm_reaches_the_hub() {
    let (mut fixture, hub) = logging_fixture("info");
    fixture
        .headless
        .supervise_wm(FakeWmProgram::writes("", "it broke\n", 1).command());
    until_filled("the WM's stderr line in the hub", &mut None, |got| {
        fixture.headless.dispatch().expect("dispatch");
        if hub.ring().iter().any(|record| {
            record.draft().target.as_str() == "wm.stderr" && record.draft().message == "it broke"
        }) {
            *got = Some(());
        }
    });
}

#[test]
fn snapshot_shows_each_output_before_any_window() {
    let headless = Headless::new(2).expect("headless");
    insta::assert_snapshot!(headless.snapshot());
}

/// A compositor with `outputs` outputs and a fake WM that joined, where a
/// client opened a window of each of `apps` in order (`None` sets no app
/// id), and the WM answered the second window's cycle with what `commands`
/// makes of the two windows' ids. The client keeps the windows open.
#[track_caller]
fn two_placed(
    outputs: u32,
    apps: [Option<&str>; 2],
    commands: impl FnOnce(u64, u64) -> Vec<Command>,
) -> (Headless, Client) {
    let mut headless = Headless::new(outputs).expect("headless");
    let mut wm = join_fake_wm(&mut headless);
    headless.dispatch().expect("dispatch");
    answer(&mut wm, Vec::new());
    let mut client = Client::connect(&mut headless);
    client.open_toplevel(&mut headless, apps[0]);
    let first = opened_id(assert_one(
        &hint!("the events of the first window's cycle"),
        &answer(&mut wm, Vec::new()),
    ));
    client.open_toplevel(&mut headless, apps[1]);
    let start: ManageStart = wm.read_message();
    let second = opened_id(assert_one(
        &hint!("the events of the second window's cycle"),
        &start.events,
    ));
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: commands(first, second),
    });
    client.exchange(&mut headless);
    (headless, client)
}

#[test]
fn waits_snapshot_places_a_window_inside_its_output_and_shows_one_on_none_apart() {
    // The first on the second output, the second beyond every output.
    let (headless, _client) = two_placed(2, [Some("second"), None], |first, unnamed| {
        vec![place(first, 1920 + 40), place(unnamed, 5000)]
    });
    insta::assert_snapshot!(headless.snapshot());
}

#[test]
fn waits_snapshot_lists_windows_in_reading_order_not_in_opening_order() {
    let (headless, _client) = two_placed(1, [Some("right"), Some("left")], |right, left| {
        vec![place(right, 500), place(left, 0)]
    });
    insta::assert_snapshot!(headless.snapshot());
}

#[test]
fn waits_snapshot_lists_windows_top_to_bottom_before_left_to_right() {
    let (headless, _client) = two_placed(1, [Some("low"), Some("high")], |low, high| {
        vec![place_at(low, 0, 300), place_at(high, 500, 0)]
    });
    insta::assert_snapshot!(headless.snapshot());
}

#[test]
fn waits_snapshot_lists_windows_at_one_place_from_the_bottom_of_the_stack() {
    let (headless, _client) = two_placed(1, [Some("raised"), Some("under")], |raised, under| {
        vec![place(raised, 0), place(under, 0), raise(raised)]
    });
    insta::assert_snapshot!(headless.snapshot());
}
