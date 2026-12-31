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

/// `refresh_mhz` when it names a rate, or a made-up output's rate when
/// it names none.
pub(crate) const fn usable_refresh(refresh_mhz: i32) -> i32 {
    if refresh_mhz > 0 {
        refresh_mhz
    } else {
        REFRESH_MHZ
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{frame_period, usable_refresh};

    #[test]
    fn usable_refresh_keeps_a_positive_rate_and_makes_up_the_rest() {
        assert_eq!(usable_refresh(144_000), 144_000);
        assert_eq!(usable_refresh(1), 1);
        assert_eq!(usable_refresh(0), 60_000);
        assert_eq!(usable_refresh(-120_000), 60_000);
    }

    #[test]
    fn frame_period_makes_up_a_rate_that_names_none() {
        assert_eq!(frame_period(144_000), Duration::from_nanos(6_944_444));
        assert_eq!(frame_period(60_000), Duration::from_nanos(16_666_666));
        assert_eq!(frame_period(0), Duration::from_nanos(16_666_666));
        assert_eq!(frame_period(-1), Duration::from_nanos(16_666_666));
    }
}
