//! The refresh periods of the outputs the compositor makes up itself: the
//! nested window, and the virtual outputs of the headless backend. Their
//! `wl_output` side is in `crate::protocols::output`.

use std::time::Duration;

/// Refresh rate of a made-up output, in millihertz.
pub(crate) const REFRESH_MHZ: i32 = 60_000;

/// One refresh period of an output that refreshes `refresh_mhz` times in
/// 1000 seconds, or of a made-up output when it names no rate.
pub(crate) fn frame_period(refresh_mhz: i32) -> Duration {
    const NANOS_MHZ: u64 = 1_000_000_000_000;
    match u64::try_from(refresh_mhz) {
        Ok(mhz) if mhz > 0 => Duration::from_nanos(NANOS_MHZ / mhz),
        _ => frame_period(REFRESH_MHZ),
    }
}

/// One refresh period of a made-up output, such as a headless one.
pub(crate) fn made_up_frame_period() -> Duration {
    frame_period(REFRESH_MHZ)
}
