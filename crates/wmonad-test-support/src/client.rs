//! A Wayland client of the headless compositor in the same process, for
//! tests that open windows and press keys, and a client program of it
//! that runs as a child process.
//!
//! The client never blocks on a roundtrip, since the server runs in the
//! same thread: each exchange lets the server and then the client handle
//! what the other sent.

use std::os::fd::AsRawFd as _;
use std::os::unix::net::UnixStream;
use std::process::Command;

use rustix::io::{FdFlags, fcntl_setfd};
use test_assert::{assert_some, hint};
use wayland_client::protocol::{wl_compositor, wl_keyboard, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle, WEnum};
use wayland_protocols::xdg::shell::client::{xdg_surface, xdg_toplevel, xdg_wm_base};
use wmonad_comp::headless::Headless;

use crate::process::Running;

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
#[derive(Debug)]
pub struct Client {
    conn: Connection,
    queue: EventQueue<Seen>,
    registry: wl_registry::WlRegistry,
    seen: Seen,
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
    ///
    /// # Panics
    ///
    /// When either side fails to dispatch.
    #[track_caller]
    pub fn exchange(&mut self, headless: &mut Headless) {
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
