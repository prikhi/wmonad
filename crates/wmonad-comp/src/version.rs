//! The compositor's own versions, as `wmonad-compositor --version` and the
//! front door's `wmonad version` show them.

use wmonad_proto::generated::version;

/// The compositor's version.
pub const COMPOSITOR: &str = env!("CARGO_PKG_VERSION");

/// The compositor's version and the protocol version it speaks, as one
/// line, such as `wmonad-compositor 0.0.0, protocol 1.1`.
#[must_use]
pub fn line() -> String {
    format!(
        "wmonad-compositor {COMPOSITOR}, protocol {}.{}",
        version::MAJOR,
        version::MINOR
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_names_both_versions() {
        assert_eq!(
            line(),
            format!(
                "wmonad-compositor {}, protocol {}.{}",
                env!("CARGO_PKG_VERSION"),
                version::MAJOR,
                version::MINOR
            )
        );
    }
}
