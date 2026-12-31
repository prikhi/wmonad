//! The WM's saved state across WM restarts (`docs/architecture.md`,
//! section 4.4): the compositor keeps the newest state a WM saved within
//! the state cap, and hands it to the next WM in its first cycle only.

use test_assert::{assert_none, assert_ok, assert_that};
use wmonad_comp::headless::Headless;
use wmonad_proto::generated::session::{Event, ManageFinish, ManageStart, STATE_CAP};
use wmonad_test_support::client::Client;
use wmonad_test_support::clock::FakeClock;
use wmonad_test_support::turns::until_filled;
use wmonad_test_support::wm::FakeWm;

/// A headless compositor with one output, on a fake clock that no test
/// moves, so no cycle deadline passes while a WM's answer waits.
#[track_caller]
fn compositor() -> Headless {
    assert_ok!(
        "a headless compositor",
        Headless::with_clock(1, FakeClock::at(jiff::Timestamp::UNIX_EPOCH))
    )
}

/// Join a fake WM to `headless` and read its first cycle.
#[track_caller]
fn joined(headless: &mut Headless) -> (FakeWm, ManageStart) {
    let mut wm = FakeWm::join(headless);
    assert_ok!("the dispatch after the WM joined", headless.dispatch());
    let first = wm.read_message();
    (wm, first)
}

/// Answer `start` with no command, saving `state` when it holds one.
#[track_caller]
fn answer(headless: &mut Headless, wm: &mut FakeWm, start: &ManageStart, state: Option<Vec<u8>>) {
    wm.send_message(&ManageFinish {
        seq: start.seq,
        commands: Vec::new(),
        saved_state: state,
    });
    assert_ok!("the dispatch after the answer", headless.dispatch());
}

#[test]
fn waits_the_first_wm_gets_no_state_and_the_next_gets_the_newest_it_saved() {
    let mut headless = compositor();
    let (mut first_wm, first) = joined(&mut headless);
    assert_none!(
        "the state of the first WM's first cycle",
        first.saved_state.as_ref()
    );
    answer(&mut headless, &mut first_wm, &first, Some(vec![1, 1]));
    // A second state replaces the first: the newest is the one kept.
    let mut client = Client::connect(&mut headless);
    client.open_window(&mut headless);
    let second: ManageStart = first_wm.read_message();
    assert_none!("the state of a later cycle", second.saved_state.as_ref());
    answer(&mut headless, &mut first_wm, &second, Some(vec![2, 2, 2]));

    let (mut next_wm, next) = joined(&mut headless);
    assert_eq!(next.saved_state, Some(vec![2, 2, 2]));
    // The state goes out in the WM's first cycle only.
    answer(&mut headless, &mut next_wm, &next, None);
    client.open_window(&mut headless);
    let later: ManageStart = next_wm.read_message();
    assert_none!(
        "the state of the next WM's second cycle",
        later.saved_state.as_ref()
    );
}

#[test]
fn waits_a_state_over_the_cap_is_refused_and_the_one_before_reaches_the_next_wm() {
    let mut headless = compositor();
    let (mut first_wm, first) = joined(&mut headless);
    answer(&mut headless, &mut first_wm, &first, Some(vec![7]));
    let mut client = Client::connect(&mut headless);
    client.open_window(&mut headless);
    let second: ManageStart = first_wm.read_message();
    let over = usize::try_from(STATE_CAP).expect("the cap fits a usize") + 1;
    let big = ManageFinish {
        seq: second.seq,
        commands: Vec::new(),
        saved_state: Some(vec![0; over]),
    };
    // The answer is more than the socket holds, so the fake writes it
    // while the compositor turns and reads it.
    std::thread::scope(|scope| {
        let writing = scope.spawn(|| first_wm.send_message(&big));
        until_filled("the whole answer written", &mut None, |done| {
            assert_ok!("a dispatch", headless.dispatch());
            if writing.is_finished() {
                *done = Some(());
            }
        });
        writing.join().expect("the fake's write");
    });
    // Positive control: the next cycle starts, so the compositor read the
    // whole answer and took it, its state refused.
    client.open_window(&mut headless);
    let third: ManageStart = first_wm.read_message();
    assert_none!("the state of a later cycle", third.saved_state.as_ref());

    let (_next_wm, next) = joined(&mut headless);
    assert_eq!(next.saved_state, Some(vec![7]));
}

/// The ids of the windows that `start` says opened, in its order.
fn opened(start: &ManageStart) -> Vec<u64> {
    start
        .events
        .iter()
        .filter_map(|event| match event {
            Event::WindowOpened(opened) => Some(opened.window),
            _ => None,
        })
        .collect()
}

/// Connect `count` clients and open one window on each.
#[track_caller]
fn mapping(headless: &mut Headless, count: usize) -> Vec<Client> {
    (0..count)
        .map(|_| {
            let mut client = Client::connect(headless);
            client.open_window(headless);
            client
        })
        .collect()
}

/// A restart under load (issue #49): 25 windows map while no WM runs and
/// 25 more while the next WM's first cycle waits for its answer. The next
/// WM's first cycle names the window from before and the first 25, with
/// the state; its second names the other 25, with none.
#[test]
fn waits_windows_that_map_during_a_restart_reach_the_next_wm_beside_the_state() {
    let mut headless = compositor();
    let (mut first_wm, first) = joined(&mut headless);
    answer(&mut headless, &mut first_wm, &first, None);
    let _before = mapping(&mut headless, 1);
    let second: ManageStart = first_wm.read_message();
    let before = opened(&second);
    answer(&mut headless, &mut first_wm, &second, Some(vec![4, 9]));
    first_wm.close();
    drop(first_wm);
    assert_ok!("the dispatch after the WM left", headless.dispatch());

    let _while_none = mapping(&mut headless, 25);
    let (mut next_wm, next) = joined(&mut headless);
    let _while_first = mapping(&mut headless, 25);
    assert_eq!(next.saved_state, Some(vec![4, 9]));
    let in_first = opened(&next);
    assert_that!(
        "the windows the next WM's first cycle names",
        "the one from before and the 25 that mapped while no WM ran",
        &in_first,
        |ids| ids.len() == 26 && ids.contains(&before[0])
    );
    answer(&mut headless, &mut next_wm, &next, None);
    let later: ManageStart = next_wm.read_message();
    assert_none!(
        "the state of the next WM's second cycle",
        later.saved_state.as_ref()
    );
    let in_second = opened(&later);
    assert_that!(
        "the windows the next WM's second cycle names",
        "the 25 that mapped during its first cycle, none named before",
        &in_second,
        |ids| ids.len() == 25 && ids.iter().all(|id| !in_first.contains(id))
    );
}
