//! A live change reaches the `log` crate, which drops a line above its own
//! maximum level before tracing sees it. A test binary of its own, because
//! the `log` crate's maximum is global to the process.

use wmonad_comp::log::LiveFilter;

#[test]
fn a_live_change_moves_the_log_crates_maximum() {
    let live = LiveFilter::new("info".parse().expect("directives"));
    log::set_max_level(log::LevelFilter::Info);
    live.change(&"smithay.calloop=trace".parse().expect("change"))
        .expect("within the cap");
    assert_eq!(log::max_level(), log::LevelFilter::Trace);
    live.reset();
    assert_eq!(log::max_level(), log::LevelFilter::Info);
}
