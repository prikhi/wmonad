//! A backend with no screen: virtual outputs that tests add and remove,
//! and input that tests inject.

use crate::log::{Hub, LiveFilter};
use std::ffi::OsStr;
use std::fmt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use smithay::backend::input::{InputTime, KeyState};
use smithay::reexports::calloop::generic::Generic;
use smithay::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay::reexports::calloop::{EventLoop, Interest, Mode, PostAction};
use smithay::reexports::wayland_server::{Client, Display};
use smithay::utils::Transform;
use smithay::wayland::socket::ListeningSocketSource;
use tracing::{info, warn};

use crate::chords::{ReservedAction, ReservedChords};
use crate::control::{self, ControlError, ControlSocket};
use crate::error::{BackendError, HeadlessError};
use crate::log::{Clock, FloodPolicy};
use crate::outputs::made_up_frame_period;
use crate::state::{ClientState, Comp, Session};
use crate::wm::exchange::Agreed;
use crate::wm::supervisor::WmCommand;
use crate::wm::tap::Tap;

/// The size of every virtual output, in pixels.
const OUTPUT_SIZE: (i32, i32) = (1920, 1080);

/// A running compositor with virtual outputs and no screen.
pub struct Headless {
    event_loop: EventLoop<'static, Session>,
    session: Session,
    next_output: u32,
    control: Option<ControlSocket>,
}

impl fmt::Debug for Headless {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Headless")
            .field("outputs", &self.outputs())
            .field("windows", &self.windows())
            .finish_non_exhaustive()
    }
}

impl Headless {
    /// Start a compositor with `outputs` virtual outputs, named
    /// `headless-1` upward.
    ///
    /// # Errors
    ///
    /// Fails when the event loop, the display or the keyboard cannot be set
    /// up.
    pub fn new(outputs: u32) -> Result<Self, HeadlessError> {
        let event_loop = EventLoop::try_new().map_err(BackendError::EventLoop)?;
        let display =
            Display::new().map_err(|e| HeadlessError::Wayland(std::io::Error::other(e)))?;
        let comp = Comp::new(&display, event_loop.get_signal(), ReservedChords::default())
            .map_err(BackendError::Keyboard)?;
        let mut headless = Self {
            event_loop,
            session: Session { display, comp },
            next_output: 1,
            control: None,
        };
        for _ in 0..outputs {
            headless.add_output();
        }
        Ok(headless)
    }

    /// Let the control socket's `log-level` request show and change this
    /// filter: the process's live log filter, which the binary starts. Set
    /// it before a WM joins: a WM is sent the filter at its join and at each
    /// change through the control socket, not when it is set here.
    pub fn set_log_filter(&mut self, filter: LiveFilter) {
        self.session.comp.log_filter = Some(filter);
    }

    /// Let the WM's log records join this hub: the process's log hub,
    /// which the binary starts.
    pub fn set_log_hub(&mut self, hub: Arc<Hub>) {
        self.session.comp.log_hub = Some(hub);
    }

    /// Run the manage cycle with a WM that joined on `agreed`: it hears
    /// every output and window, then each change, and its commands apply.
    /// `clock` gives each cycle its `now`, on the clock the WM's session
    /// start came from.
    pub fn join_wm(&mut self, agreed: Agreed, clock: impl Clock + Clone) {
        let handle = self.event_loop.handle();
        self.session.comp.join_wm(&handle, agreed, clock, None);
    }

    /// Match the reserved chords of `table` from now on, in place of the
    /// default ones, as a config that binds them will.
    pub fn set_reserved_chords(&mut self, table: ReservedChords) {
        self.session.comp.chords = table;
    }

    /// Give the flood guard of each WM that joins from now on `policy`, in
    /// place of the default.
    pub const fn set_flood_policy(&mut self, policy: FloodPolicy) {
        self.session.comp.wm.log.flood_policy = policy;
    }

    /// Let `tap` hear every byte between the compositor and its WMs from
    /// now on, for every WM, whether its supervisor started before or
    /// after, as the flight recorder will.
    pub fn set_wm_tap(&mut self, tap: Rc<dyn Tap>) {
        self.session.comp.wm.tap.set(tap);
    }

    /// Start the WM `command` runs, keep it supervised, and run the manage
    /// cycle with it once it joins, as [`Headless::join_wm`] does. With a
    /// log hub and a log filter set, the WM's stdout and stderr join the
    /// hub as `wm.stderr` lines; else they are this process's.
    pub fn supervise_wm(&mut self, command: WmCommand) {
        let handle = self.event_loop.handle();
        self.session
            .comp
            .supervise_wm(&handle, command, false, None);
    }

    /// [`Headless::supervise_wm`], with `build` as the front door whose
    /// `build --json` rebuilds the config on a restart, before the WM that
    /// built starts.
    pub fn supervise_wm_rebuilt_by(&mut self, command: WmCommand, build: PathBuf) {
        let handle = self.event_loop.handle();
        self.session
            .comp
            .supervise_wm(&handle, command, false, Some(build));
    }

    /// Plug in one more virtual output, and return its name.
    pub fn add_output(&mut self) -> String {
        let name = format!("headless-{}", self.next_output);
        self.next_output += 1;
        self.session
            .comp
            .add_output(&name, OUTPUT_SIZE.into(), Transform::Normal);
        info!(output = %name, "output added");
        name
    }

    /// Unplug the output called `name`. Returns false when it does not
    /// exist.
    pub fn remove_output(&mut self, name: &str) -> bool {
        let removed = self.session.comp.remove_output(name);
        if removed {
            info!(output = %name, "output removed");
        }
        removed
    }

    /// The names of the outputs, in the order they were added.
    #[must_use]
    pub fn outputs(&self) -> Vec<String> {
        self.session
            .comp
            .outputs
            .iter()
            .map(|o| o.output.name())
            .collect()
    }

    /// The text snapshot of what the compositor holds: each output, then
    /// the windows on it, with their places and the keyboard focus. The
    /// format is `snapshot`'s, in this crate.
    #[must_use]
    pub fn snapshot(&self) -> String {
        crate::snapshot::snapshot(&self.session.comp)
    }

    /// How many client windows are mapped.
    #[must_use]
    pub fn windows(&self) -> usize {
        self.session.comp.space.elements().count()
    }

    /// Connect a client over one end of a socket pair.
    ///
    /// # Errors
    ///
    /// Fails when the display cannot take the connection.
    pub fn insert_client(&mut self, stream: UnixStream) -> Result<Client, HeadlessError> {
        self.session
            .display
            .handle()
            .insert_client(stream, Arc::new(ClientState::default()))
            .map_err(HeadlessError::Wayland)
    }

    /// Listen for control clients at `<runtime_dir>/wmonad/<display>.sock`,
    /// in place of any control socket this compositor had, and return the
    /// socket's path. [`Headless::dispatch`] serves the clients.
    ///
    /// # Errors
    ///
    /// Fails when `runtime_dir` is not absolute, when `display` cannot be
    /// part of a file name, or when the directory or the socket cannot be
    /// made.
    pub fn listen_control(
        &mut self,
        runtime_dir: &Path,
        display: &OsStr,
    ) -> Result<PathBuf, ControlError> {
        self.control = None;
        let socket = control::listen(&self.event_loop.handle(), runtime_dir, display)?;
        let path = socket.path().to_owned();
        self.control = Some(socket);
        Ok(path)
    }

    /// Handle every pending client request and send the replies, without
    /// waiting.
    ///
    /// # Errors
    ///
    /// Fails when reading from or writing to a client fails.
    pub fn dispatch(&mut self) -> Result<(), HeadlessError> {
        self.event_loop
            .dispatch(Some(Duration::ZERO), &mut self.session)
            .map_err(BackendError::EventLoop)?;
        self.session
            .dispatch_clients()
            .map_err(HeadlessError::Wayland)?;
        self.session.turn_ended();
        Ok(())
    }

    /// Press or release the key with this xkb keycode (the evdev code
    /// plus 8). Returns the reserved chord's action when the press is one;
    /// that key then never reaches a client.
    pub fn key(&mut self, keycode: u32, pressed: bool) -> Option<ReservedAction> {
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        let comp = &mut self.session.comp;
        let action = comp.key(keycode.into(), state, InputTime::now());
        if let Some(action) = action {
            comp.act(action);
        }
        action
    }

    /// Act as the nested backend does when its window loses the host's
    /// focus: release every key the keyboard holds.
    pub fn focus_lost(&mut self) {
        self.session.comp.release_held_keys(InputTime::now());
    }

    /// Listen on a new Wayland socket and its control socket, run until the
    /// quit chord or a quit request, and return. Each refresh of the
    /// virtual outputs, every client that asked for a frame callback gets
    /// one, as from a real output's repaint, so clients that wait for it
    /// before they draw again keep drawing, and every presentation feedback
    /// it asked for says the frame was presented.
    ///
    /// # Errors
    ///
    /// Fails when a socket cannot be created or the event loop fails.
    pub fn run(mut self) -> Result<(), HeadlessError> {
        let socket = ListeningSocketSource::new_auto()
            .map_err(|e| HeadlessError::Wayland(std::io::Error::other(e)))?;
        let name = socket.socket_name().to_os_string();
        let handle = self.event_loop.handle();
        handle
            .insert_source(socket, |stream, (), session| {
                let data = Arc::new(ClientState::default());
                if let Err(err) = session.display.handle().insert_client(stream, data) {
                    warn!(%err, "could not accept a client");
                }
            })
            .map_err(|e| BackendError::EventLoop(e.error))?;
        self.control =
            Some(control::listen_in_session(&handle, &name).map_err(BackendError::Control)?);
        let poll = self
            .session
            .display
            .backend()
            .poll_fd()
            .try_clone_to_owned()
            .map_err(HeadlessError::Wayland)?;
        handle
            .insert_source(
                Generic::new(poll, Interest::READ, Mode::Level),
                |_, _, session| {
                    session.dispatch_clients()?;
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|e| BackendError::EventLoop(e.error))?;
        let period = made_up_frame_period();
        handle
            .insert_source(Timer::from_duration(period), move |_, (), session| {
                let comp = &session.comp;
                for output in &comp.outputs {
                    comp.send_frames(&output.output, true);
                }
                TimeoutAction::ToDuration(period)
            })
            .map_err(|e| BackendError::EventLoop(e.error))?;
        info!(socket = ?name, "headless compositor listening");
        self.event_loop
            .run(None, &mut self.session, Session::turn_ended)
            .map_err(BackendError::EventLoop)?;
        Ok(())
    }
}
