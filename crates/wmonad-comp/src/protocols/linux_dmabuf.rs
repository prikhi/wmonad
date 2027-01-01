//! `zwp_linux_dmabuf_v1`: buffers in GPU memory that a client shares with
//! the compositor. Only a backend that draws offers it, since a buffer is
//! imported into that backend's renderer: the backend gives its renderer's
//! formats and its import to [`Comp::offer_dmabuf`].

use std::fmt::Display;
use std::path::PathBuf;

use rustix::fs::{FileType, stat};
use smithay::backend::allocator::Format;
use smithay::backend::allocator::dmabuf::Dmabuf;
use smithay::wayland::dmabuf::{
    DmabufFeedback, DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier,
};
use tracing::{debug, warn};

use super::{Backends, Origin, Phase, Row, Scope};
use crate::state::Comp;

/// `zwp_linux_dmabuf_v1`'s row: version 6, the newest Smithay implements,
/// which Smithay advertises when the global carries a default feedback.
/// A backend whose renderer names no render node offers version 3
/// instead, as [`Comp::offer_dmabuf`] decides.
pub(crate) const ROW: Row = Row::smithay_for_every_client(
    "zwp_linux_dmabuf_v1",
    6,
    Scope::Session,
    Origin::WaylandProtocols,
    Phase::Stable,
)
.offered_by(Backends::Rendering);

/// Why a global is offered at version 3, with no default feedback.
/// A backend's render node lookup hands this over when an EGL step
/// gives no path, and the adapter adds a reason of its own when the
/// path it was given names no usable device. A variant that carries
/// error text holds the error's own text, so a warning says what
/// failed on another driver.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FallbackReason {
    /// EGL named no device for the display.
    NoDevice(Option<String>),
    /// The device gave no render node path.
    NoRenderNodePath(Option<String>),
    /// `stat` of the render node path failed, with the error's text.
    StatFailed(String),
    /// The render node path is not a character device.
    NotCharacterDevice,
    /// The renderer has no dmabuf formats.
    NoFormats,
    /// The default feedback could not be built, with the error's text.
    BuildFailed(String),
}

impl FallbackReason {
    /// The error's own text, when the reason came from a step that
    /// produced one.
    fn detail(&self) -> Option<&str> {
        match self {
            Self::NoDevice(detail) | Self::NoRenderNodePath(detail) => detail.as_deref(),
            Self::StatFailed(detail) | Self::BuildFailed(detail) => Some(detail),
            Self::NotCharacterDevice | Self::NoFormats => None,
        }
    }
}

impl Display for FallbackReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::NoDevice(_) => "no EGL device for the display",
            Self::NoRenderNodePath(_) => "the EGL device gave no render node path",
            Self::StatFailed(_) => "stat of the render node path failed",
            Self::NotCharacterDevice => "the render node path is not a character device",
            Self::NoFormats => "the renderer has no dmabuf formats",
            Self::BuildFailed(_) => "the default feedback could not be built",
        };
        f.write_str(text)
    }
}

/// The default feedback for `formats` on the render node `lookup`
/// names, with the path it used, or the formats back with the reason
/// no feedback can be made: the global is then offered at version 3,
/// with the formats. A `lookup` of `Err` is a backend's reason that
/// no path came.
fn default_feedback(
    lookup: Result<PathBuf, FallbackReason>,
    formats: Vec<Format>,
) -> Result<(DmabufFeedback, PathBuf), (Vec<Format>, FallbackReason)> {
    let path = match lookup {
        Ok(path) => path,
        Err(reason) => return Err((formats, reason)),
    };
    let stat = match stat(&path) {
        Ok(stat) => stat,
        Err(err) => {
            return Err((formats, FallbackReason::StatFailed(err.to_string())));
        }
    };
    if !FileType::from_raw_mode(stat.st_mode).is_char_device() {
        return Err((formats, FallbackReason::NotCharacterDevice));
    }
    if formats.is_empty() {
        return Err((formats, FallbackReason::NoFormats));
    }
    match DmabufFeedbackBuilder::new(stat.st_rdev, formats.iter().copied()).build() {
        Ok(feedback) => Ok((feedback, path)),
        Err(err) => Err((formats, FallbackReason::BuildFailed(err.to_string()))),
    }
}

/// Import a client's buffer into a backend's renderer: true when it took
/// it.
pub(crate) type Import = Box<dyn FnMut(&Dmabuf) -> bool>;

/// The global a backend that draws offers, with its import.
pub(crate) struct DmabufOffer {
    /// Kept alive for the global.
    _global: DmabufGlobal,
    import: Import,
}

/// The state every compositor keeps for the protocol, which makes no
/// global until a backend that draws offers one.
pub(crate) fn state() -> DmabufState {
    DmabufState::new()
}

impl Comp {
    /// Advertise the global with `formats`, and import each client buffer
    /// through `import`: a backend that draws gives its renderer's.
    /// With a default feedback for `lookup`'s render node, Smithay
    /// advertises version 6; else the global is offered at version 3
    /// with the formats, and the reason is logged. `lookup` is the
    /// backend's render node path, or its reason that none came.
    pub(crate) fn offer_dmabuf(
        &mut self,
        formats: impl IntoIterator<Item = Format>,
        lookup: Result<PathBuf, FallbackReason>,
        import: Import,
    ) {
        let formats: Vec<Format> = formats.into_iter().collect();
        let global = match default_feedback(lookup, formats) {
            Ok((feedback, path)) => {
                debug!(
                    path = %path.display(),
                    "offering dmabuf at version 6, with default feedback"
                );
                self.dmabuf_state
                    .create_global_with_default_feedback::<Self>(&self.display_handle, &feedback)
            }
            Err((formats, reason)) => {
                warn!(
                    reason = %reason,
                    detail = reason.detail(),
                    "offering dmabuf at version 3, with no default feedback"
                );
                self.dmabuf_state
                    .create_global::<Self>(&self.display_handle, formats)
            }
        };
        self.dmabuf = Some(DmabufOffer {
            _global: global,
            import,
        });
    }
}

impl DmabufHandler for Comp {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let imported = self
            .dmabuf
            .as_mut()
            .is_some_and(|offer| (offer.import)(&dmabuf));
        if !imported {
            debug!("refused a client's dmabuf, which the renderer could not import");
            notifier.failed();
        } else if let Err(err) = notifier.successful::<Self>() {
            warn!(%err, "could not make the buffer of an imported dmabuf");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStrExt as _;
    use std::os::unix::net::UnixStream;
    use std::path::PathBuf;
    use std::sync::Arc;

    use rustix::fs::{FileType, makedev, stat};
    use smithay::backend::allocator::{Fourcc, Modifier};
    use smithay::reexports::calloop::EventLoop;
    use test_assert::{
        assert_contains, assert_err, assert_matches, assert_ok, assert_one, assert_some,
    };
    use wayland_client::backend::WaylandError;
    use wayland_client::protocol::{wl_callback, wl_registry};
    use wayland_client::{Connection, Dispatch, QueueHandle};

    use super::{FallbackReason, ROW, default_feedback};
    use crate::chords::ReservedChords;
    use crate::clock::Clock;
    use crate::clock::fake::FakeClock;
    use crate::error::HeadlessError;
    use crate::log::capture::{at_level_with, capturing, field};
    use crate::log::{Draft, Level, Value};
    use crate::serve;
    use crate::state::{ClientState, Session};

    /// One dmabuf format, `Argb8888` with `modifier`.
    fn a_format(modifier: Modifier) -> smithay::backend::allocator::Format {
        smithay::backend::allocator::Format {
            code: Fourcc::Argb8888,
            modifier,
        }
    }

    /// A session to offer a global on.
    fn session() -> (EventLoop<'static, Session>, Session) {
        let clock: Arc<dyn Clock> = Arc::new(FakeClock::default());
        serve::start(ReservedChords::default(), HeadlessError::Wayland, clock)
            .expect("start a session")
    }

    /// The globals a client of `session` sees, as interface and version.
    /// A `wl_display.sync` round trip bounds the pumping: the client
    /// waits until the compositor answers it, so every global it
    /// announced before the sync has arrived.
    fn seen_globals(session: &mut Session) -> Vec<(String, u32)> {
        let (server, client) = UnixStream::pair().expect("a socket pair");
        session
            .display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .expect("insert the client");
        let conn = Connection::from_socket(client).expect("the Wayland connection");
        let mut queue = conn.new_event_queue::<Globals>();
        let _registry = conn.display().get_registry(&queue.handle(), ());
        let _sync = conn.display().sync(&queue.handle(), ());
        let mut globals = Globals::default();
        for _round in 0..16 {
            conn.flush().expect("flush the connection");
            session.dispatch_clients().expect("dispatch clients");
            if let Some(guard) = queue.prepare_read() {
                match guard.read() {
                    Err(WaylandError::Io(err)) if err.kind() == std::io::ErrorKind::WouldBlock => {}
                    Ok(_) => {}
                    Err(err) => panic!("read the connection: {err}"),
                }
            }
            queue
                .dispatch_pending(&mut globals)
                .expect("dispatch pending");
            if globals.synced {
                return globals.versions;
            }
        }
        panic!(
            "the sync callback's done never arrived after 16 rounds; globals seen: {:?}",
            globals.versions
        );
    }

    /// The globals one client of a session heard of.
    #[derive(Default)]
    struct Globals {
        /// Each global's interface and version.
        versions: Vec<(String, u32)>,
        /// Whether a `wl_display.sync` callback's `done` arrived.
        synced: bool,
    }

    impl Dispatch<wl_registry::WlRegistry, ()> for Globals {
        fn event(
            state: &mut Self,
            _: &wl_registry::WlRegistry,
            event: wl_registry::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            if let wl_registry::Event::Global {
                interface, version, ..
            } = event
            {
                state.versions.push((interface, version));
            }
        }
    }

    impl Dispatch<wl_callback::WlCallback, ()> for Globals {
        fn event(
            state: &mut Self,
            _: &wl_callback::WlCallback,
            event: wl_callback::Event,
            (): &(),
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
            state.synced = state.synced || matches!(event, wl_callback::Event::Done { .. });
        }
    }

    #[test]
    fn a_character_device_path_builds_feedback_for_its_device_and_formats() {
        // /dev/null is a character device in the check's sandbox, with
        // major 1 and minor 3.
        let formats = vec![a_format(Modifier::Linear), a_format(Modifier::Invalid)];
        let stat = assert_ok!("stat /dev/null", stat("/dev/null"));
        assert!(
            FileType::from_raw_mode(stat.st_mode).is_char_device(),
            "/dev/null is a character device"
        );
        let (feedback, path) = assert_ok!(
            "feedback for a character device path",
            default_feedback(Ok(PathBuf::from("/dev/null")), formats)
        );
        assert_eq!(path, PathBuf::from("/dev/null"), "the path it used");
        let expected = assert_ok!(
            "feedback built independently",
            smithay::wayland::dmabuf::DmabufFeedbackBuilder::new(
                makedev(1, 3),
                [a_format(Modifier::Linear), a_format(Modifier::Invalid)],
            )
            .build()
        );
        assert_eq!(feedback, expected);
        // Positive control: another format gives another feedback.
        let (other, _path) = assert_ok!(
            "feedback for a different format",
            default_feedback(
                Ok(PathBuf::from("/dev/null")),
                vec![a_format(Modifier::Invalid)],
            )
        );
        assert_ne!(feedback, other);
    }

    #[test]
    fn no_device_for_the_display_falls_back_and_keeps_the_formats() {
        // Duplicates included: the fallback keeps the list as given.
        let formats = vec![a_format(Modifier::Linear), a_format(Modifier::Linear)];
        assert_eq!(
            default_feedback(Err(FallbackReason::NoDevice(None)), formats.clone()),
            Err((formats, FallbackReason::NoDevice(None)))
        );
    }

    #[test]
    fn no_render_node_path_falls_back_and_keeps_the_formats() {
        let formats = vec![a_format(Modifier::Linear)];
        // The EGL error's text rides with the reason.
        let detail = "the EGL device gave no render node path, as EGL said".to_owned();
        assert_eq!(
            default_feedback(
                Err(FallbackReason::NoRenderNodePath(Some(detail.clone()))),
                formats.clone()
            ),
            Err((formats, FallbackReason::NoRenderNodePath(Some(detail))))
        );
    }

    #[test]
    fn a_missing_path_falls_back_with_a_stat_reason_and_keeps_the_formats() {
        let formats = vec![a_format(Modifier::Linear)];
        let (kept, reason) = assert_err!(
            "a missing path falls back",
            default_feedback(
                Ok(PathBuf::from("/dev/definitely-no-such-render-node")),
                formats.clone()
            )
        );
        assert_eq!(kept, formats, "the fallback keeps the formats");
        let detail = assert_matches!(
            "the stat reason carries the error's text",
            reason,
            FallbackReason::StatFailed(detail) => detail
        );
        assert_contains!(
            "the stat error's text",
            "No such file or directory",
            detail.as_str()
        );
        // A path that is not UTF-8 text also fails its stat, as a path.
        let non_text = PathBuf::from(std::ffi::OsStr::from_bytes(b"/dev/\xff"));
        let (kept, reason) = assert_err!(
            "a non-text path falls back",
            default_feedback(Ok(non_text), formats.clone())
        );
        assert_eq!(kept, formats, "the fallback keeps the formats");
        let detail = assert_matches!(
            "the non-text stat reason carries the error's text",
            reason,
            FallbackReason::StatFailed(detail) => detail
        );
        assert!(
            !detail.is_empty(),
            "the stat error's text is not empty: {detail}"
        );
    }

    #[test]
    fn a_regular_file_is_not_a_character_device() {
        let dir = assert_ok!("a scratch folder", tempfile::tempdir());
        let path = dir.path().join("not-a-device");
        assert_ok!("make a regular file", std::fs::File::create(&path));
        let formats = vec![a_format(Modifier::Linear)];
        assert_eq!(
            default_feedback(Ok(path), formats.clone()),
            Err((formats, FallbackReason::NotCharacterDevice))
        );
    }

    #[test]
    fn no_formats_falls_back_and_keeps_the_empty_list() {
        assert_eq!(
            default_feedback(Ok(PathBuf::from("/dev/null")), Vec::new()),
            Err((Vec::new(), FallbackReason::NoFormats))
        );
    }

    /// The one warning `offer_dmabuf` logs for `lookup` on a fresh
    /// session, with one format.
    fn warning_for(lookup: Result<PathBuf, FallbackReason>) -> Draft {
        capturing("warn", FakeClock::default(), |hub| {
            let (_event_loop, mut session) = session();
            session
                .comp
                .offer_dmabuf(vec![a_format(Modifier::Linear)], lookup, Box::new(|_| true));
            assert_one!(
                "one warning",
                at_level_with(
                    hub,
                    Level::Warn,
                    "offering dmabuf at version 3, with no default feedback"
                )
            )
        })
    }

    #[test]
    fn offering_with_no_device_warns_once_with_the_reason() {
        let warning = warning_for(Err(FallbackReason::NoDevice(None)));
        assert_eq!(warning.target.as_str(), "comp.protocols.linux_dmabuf");
        assert_eq!(
            field(&warning, "reason"),
            Some(&Value::Text("no EGL device for the display".to_owned()))
        );
        // No EGL text was given, so the warning carries no detail.
        assert_eq!(field(&warning, "detail"), None);
    }

    #[test]
    fn offering_with_an_egl_detail_warns_with_the_detail() {
        let warning = warning_for(Err(FallbackReason::NoRenderNodePath(Some(
            "None of the following EGL extensions is supported".to_owned(),
        ))));
        assert_eq!(
            field(&warning, "reason"),
            Some(&Value::Text(
                "the EGL device gave no render node path".to_owned()
            ))
        );
        assert_eq!(
            field(&warning, "detail"),
            Some(&Value::Text(
                "None of the following EGL extensions is supported".to_owned()
            ))
        );
    }

    /// The version a client sees for the dmabuf global when a fresh
    /// session offers it for `lookup`, with one format.
    fn dmabuf_version(lookup: Result<PathBuf, FallbackReason>) -> u32 {
        let (_event_loop, mut session) = session();
        session
            .comp
            .offer_dmabuf(vec![a_format(Modifier::Linear)], lookup, Box::new(|_| true));
        let seen = seen_globals(&mut session);
        let versions: Vec<u32> = seen
            .iter()
            .filter(|(interface, _)| interface == "zwp_linux_dmabuf_v1")
            .map(|(_, version)| *version)
            .collect();
        assert_one!("the dmabuf global", versions)
    }

    #[test]
    fn offering_with_a_render_node_advertises_the_row_version() {
        assert_eq!(
            dmabuf_version(Ok(PathBuf::from("/dev/null"))),
            6,
            "Smithay advertises 6 with default feedback"
        );
        assert_eq!(ROW.version, 6, "the row pins that version");
    }

    #[test]
    fn offering_with_a_render_node_logs_debug_with_the_render_node_path() {
        let record = capturing("debug", FakeClock::default(), |hub| {
            let (_event_loop, mut session) = session();
            session.comp.offer_dmabuf(
                vec![a_format(Modifier::Linear)],
                Ok(PathBuf::from("/dev/null")),
                Box::new(|_| true),
            );
            assert_one!(
                "one debug record for the default feedback",
                at_level_with(
                    hub,
                    Level::Debug,
                    "offering dmabuf at version 6, with default feedback"
                )
            )
        });
        assert_eq!(
            field(&record, "path"),
            Some(&Value::Text("/dev/null".to_owned()))
        );
    }

    #[test]
    fn offering_with_a_missing_path_warns_with_the_stat_detail() {
        let warning = warning_for(Ok(PathBuf::from("/dev/definitely-no-such-render-node")));
        assert_eq!(
            field(&warning, "reason"),
            Some(&Value::Text(
                "stat of the render node path failed".to_owned()
            ))
        );
        let detail = assert_some!("the warning's detail", field(&warning, "detail"));
        let text = assert_matches!("the warning's detail is text", detail, &Value::Text(ref text) => text.as_str());
        assert_contains!("the stat error's text", "No such file or directory", text);
    }

    #[test]
    fn offering_without_a_render_node_advertises_version_3() {
        assert_eq!(
            dmabuf_version(Err(FallbackReason::NoDevice(None))),
            3,
            "no default feedback is version 3"
        );
    }
}
