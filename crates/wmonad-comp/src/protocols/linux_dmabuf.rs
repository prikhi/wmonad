//! `zwp_linux_dmabuf_v1`: buffers in GPU memory that a client shares with
//! the compositor. Only a backend that draws offers it, since a buffer is
//! imported into that backend's renderer. The backend gives its
//! renderer's formats, its render node lookup and its import to
//! [`Comp::offer_dmabuf`].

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
/// gives no path. The adapter adds a reason of its own when the path
/// it was given names no usable device. A variant that carries error
/// text holds the error's own text, so a warning says what failed on
/// another driver.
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
/// names, with the path it used. Or the formats back with the reason
/// no feedback can be made. The global is then offered at version 3,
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
    /// advertises version 6. Else the global is offered at version 3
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
    use std::panic;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use rustix::fs::{FileType, makedev, stat};
    use smithay::backend::allocator::{Fourcc, Modifier};
    use test_assert::{
        assert_contains, assert_err, assert_matches, assert_ok, assert_one, assert_some,
        assert_that,
    };
    use wmonad_test_support::client::Client;

    use super::{FallbackReason, ROW, default_feedback};
    use crate::clock::fake::FakeClock;
    use crate::log::capture::{at_level_with, capturing, field};
    use crate::log::{Draft, Level, Value};
    use crate::serve::test_session;
    use crate::state::ClientState;

    /// One dmabuf format, `Argb8888` with `modifier`.
    fn a_format(modifier: Modifier) -> smithay::backend::allocator::Format {
        smithay::backend::allocator::Format {
            code: Fourcc::Argb8888,
            modifier,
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
        let (kept_non_text, reason_non_text) = assert_err!(
            "a non-text path falls back",
            default_feedback(Ok(non_text), formats.clone())
        );
        assert_eq!(kept_non_text, formats, "the fallback keeps the formats");
        let detail_non_text = assert_matches!(
            "the non-text stat reason carries the error's text",
            reason_non_text,
            FallbackReason::StatFailed(detail_text) => detail_text
        );
        assert!(
            !detail_non_text.is_empty(),
            "the stat error's text is not empty: {detail_non_text}"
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
    #[track_caller]
    fn warning_for(lookup: Result<PathBuf, FallbackReason>) -> Draft {
        let drafts = capturing("warn", FakeClock::default(), |hub| {
            let (_event_loop, mut session) = test_session();
            session
                .comp
                .offer_dmabuf(vec![a_format(Modifier::Linear)], lookup, Box::new(|_| true));
            at_level_with(
                hub,
                Level::Warn,
                "offering dmabuf at version 3, with no default feedback",
            )
        });
        assert_one!("one warning", drafts)
    }

    #[test]
    fn warning_for_names_the_calling_test_when_no_warning_came() {
        // nextest runs each test in a process of its own, so the hook is
        // this test's alone.
        let places: Arc<Mutex<Option<(String, u32)>>> = Arc::default();
        let heard = Arc::clone(&places);
        panic::set_hook(Box::new(move |info| {
            if let Some(at) = info.location() {
                *heard.lock().expect("the places") = Some((at.file().to_owned(), at.line()));
            }
        }));
        let here = line!();
        let outcome = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            // A render node builds the default feedback, so no warning
            // is logged and warning_for's assertion must fail.
            drop(warning_for(Ok(PathBuf::from("/dev/null"))));
        }));
        let _hook = panic::take_hook();
        let end = line!();
        assert_err!("warning_for with no warning to take", outcome);
        let place = places.lock().expect("the places").clone();
        let (file, line) = assert_some!("the warning_for failure's place", place);
        assert_eq!(file, file!(), "where the warning_for failure was");
        assert_that!(
            "the warning_for failure's line",
            "a line inside this test",
            &line,
            |line| (here..end).contains(line)
        );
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
    #[track_caller]
    fn dmabuf_version(lookup: Result<PathBuf, FallbackReason>) -> u32 {
        let (_event_loop, mut session) = test_session();
        session
            .comp
            .offer_dmabuf(vec![a_format(Modifier::Linear)], lookup, Box::new(|_| true));
        let (server, client_end) = UnixStream::pair().expect("a socket pair");
        session
            .display
            .handle()
            .insert_client(server, Arc::new(ClientState::default()))
            .expect("insert the client");
        let client = Client::from_socket(client_end, || session.dispatch_clients());
        client.seen().global("zwp_linux_dmabuf_v1").1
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
        let drafts = capturing("debug", FakeClock::default(), |hub| {
            let (_event_loop, mut session) = test_session();
            session.comp.offer_dmabuf(
                vec![a_format(Modifier::Linear)],
                Ok(PathBuf::from("/dev/null")),
                Box::new(|_| true),
            );
            at_level_with(
                hub,
                Level::Debug,
                "offering dmabuf at version 6, with default feedback",
            )
        });
        let record = assert_one!("one debug record for the default feedback", drafts);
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
        let text = assert_matches!("the warning's detail is text", detail, Value::Text(text) => text.as_str());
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
